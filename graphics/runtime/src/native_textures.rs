// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! CPU snapshot/detile cache. Physical spans and backing generations, rather
//! than a virtual address alone, determine whether a native image stays valid.
use crate::shader::NativeBindings;
use crate::{Backing, Mappings};
use opgpu_gcn::cfg::Program;
use opgpu_gcn_spirv::image::{native_format, Bindings, Resource};
use opgpu_vulkan::{TextureBinding, TextureData, TextureSampler};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextureMode {
    #[default]
    Hybrid,
    Software,
}
#[derive(Clone, Debug, Default)]
pub struct NativeTextureStats {
    pub detiles: u64,
    pub hits: u64,
    pub snapshot_hits: u64,
    pub bytes_detiled: u64,
    pub checked_bytes: u64,
    pub changed_blocks: u64,
    pub converted_bytes: u64,
    pub generation_hits: u64,
    pub evictions: u64,
    pub tiling_us: u64,
    pub refresh_us: u64,
    /// Cumulative native selections of (instruction, resource, sampler) pairs
    /// across plan() calls, including synchronous replay after a deferred fault.
    /// Translation and pipeline compilation have separate cache counters.
    pub native_sites: u64,
    pub bounded_sites: u64,
    /// Cumulative software selections across the same planning calls.
    pub software_sites: u64,
    pub fallbacks: BTreeMap<&'static str, u64>,
}
#[derive(Default)]
pub struct Cache {
    pub gpu_tiling: bool,
    entries: HashMap<(u32, Vec<u32>), Entry>,
    pub stats: NativeTextureStats,
    clock: u64,
}
struct Entry {
    used: u64,
    spans: Vec<(u32, u64, usize, Option<u64>)>,
    raw: Vec<u8>,
    linear: Vec<u8>,
    data: Arc<TextureData>,
}
static NEXT_TEXTURE: AtomicU64 = AtomicU64::new(1);
impl Cache {
    pub(crate) fn discard_import_views(&mut self) {
        self.entries
            .retain(|_, e| e.data.tiled.as_ref().is_none_or(|t| t.imported.is_none()));
    }

    pub fn plan(
        &mut self,
        images: &BTreeMap<usize, Bindings>,
        p: &Program,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        supported: impl Fn(i32, bool, u32, u32) -> bool,
    ) -> (NativeBindings, Vec<TextureBinding>) {
        self.plan_imported(images, p, maps, backing, ctx, supported, None)
    }
    pub fn plan_imported(
        &mut self,
        images: &BTreeMap<usize, Bindings>,
        p: &Program,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        supported: impl Fn(i32, bool, u32, u32) -> bool,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> (NativeBindings, Vec<TextureBinding>) {
        let mut routes = NativeBindings::new();
        let mut bindings: Vec<TextureBinding> = Vec::new();
        // One descriptor snapshot per draw, shared by repeated sample sites.
        // This table never survives plan(): an untracked guest store between
        // draws must be freshly observed, even without MAP/DIRTY notifications.
        let mut snapshots = HashMap::<Vec<u32>, Result<Arc<TextureData>, &'static str>>::new();
        for (&site, b) in images {
            let Some((_, i)) = p.insts.iter().find(|(o, _)| *o == site) else {
                continue;
            };
            for (ri, r) in b.resources.iter().enumerate() {
                if b.samplers.is_empty() {
                    let why = native_format(i, r, None).unwrap_err();
                    self.stats.software_sites += 1;
                    *self.stats.fallbacks.entry(why).or_default() += 1;
                }
                for (si, s) in b.samplers.iter().enumerate() {
                    let result = (|| {
                        let format = native_format(i, r, Some(s))?;
                        let native_format = opgpu_vulkan::texture_format(
                            if matches!(format.number, 4 | 5) {
                                format.bits
                            } else {
                                32
                            },
                            4,
                            if matches!(format.number, 4 | 5) { 4 } else { 7 },
                        )
                        .ok_or("native_vulkan_format")?;
                        let modes = opgpu_gcn::interp::texture::Sampler::decode_native(s.words())
                            .expect("admitted sampler");
                        let max_anisotropy =
                            opgpu_gcn::interp::texture::Sampler::anisotropy(s.words())
                                .expect("admitted sampler");
                        let sampler = TextureSampler {
                            max_anisotropy,
                            // Point fetches and component gathers bypass hardware
                            // interpolation; GFX7 weights run in SPIR-V.
                            linear: max_anisotropy != 0 && modes.xy[1] == 1,
                            mag_linear: max_anisotropy != 0 && modes.xy[0] == 1,
                            address: [
                                modes.clamp[0],
                                if r.descriptor().rsrc_type() == 8 {
                                    2
                                } else {
                                    modes.clamp[1]
                                },
                            ],
                            border: modes.border,
                            integer: matches!(format.number, 4 | 5),
                        };
                        let t = r.descriptor();
                        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
                        if !supported(
                            native_format,
                            sampler.linear || sampler.mag_linear,
                            t.width(),
                            height,
                        ) {
                            return Err("native_device_format");
                        }
                        let data = if let Some(result) = snapshots.get(r.words()) {
                            if result.is_ok() {
                                self.stats.snapshot_hits += 1;
                                self.stats.hits += 1;
                            }
                            result.clone()?
                        } else {
                            let result =
                                self.get_imported(maps, backing, ctx, r, native_format, gpu);
                            snapshots.insert(r.words().to_vec(), result.clone());
                            result?
                        };
                        let slot = if let Some(slot) = bindings
                            .iter()
                            .position(|b| b.data.id == data.id && b.sampler == sampler)
                        {
                            slot
                        } else {
                            if bindings.len() >= 16 {
                                return Err("native_descriptor_limit");
                            }
                            bindings.push(TextureBinding { data, sampler });
                            bindings.len() - 1
                        };
                        Ok((
                            slot as u32,
                            if bindings[slot].data.bounded && !sampler.integer {
                                opgpu_gcn_spirv::image::SampleType::FloatBounded
                            } else {
                                format.sample_type()
                            },
                        ))
                    })();
                    match result {
                        Ok(v) => {
                            routes.insert((site, ri, si), v);
                            self.stats.native_sites += 1;
                            self.stats.bounded_sites +=
                                u64::from(v.1 == opgpu_gcn_spirv::image::SampleType::FloatBounded);
                        }
                        Err(why) => {
                            self.stats.software_sites += 1;
                            *self.stats.fallbacks.entry(why).or_default() += 1;
                        }
                    }
                }
            }
        }
        (routes, bindings)
    }
    #[cfg(test)]
    fn get(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &Resource,
        format: i32,
    ) -> Result<Arc<TextureData>, &'static str> {
        self.get_imported(maps, backing, ctx, r, format, None)
    }
    fn get_imported(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &Resource,
        format: i32,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Arc<TextureData>, &'static str> {
        self.clock += 1;
        let used = self.clock;
        let refresh_started = std::time::Instant::now();
        let surface = r.surface();
        let size = usize::try_from(surface.bytes).map_err(|_| "native_texture_extent")?;
        if size > 64 * 1024 * 1024 {
            return Err("native_texture_budget");
        }
        // Partial/protected allocations remain software: do not fault or read
        // guest padding merely because the active sample could use native hardware.
        let segments = maps
            .read_segments(ctx, surface.base, size)
            .map_err(|_| "native_partial_mapping")?;
        if self.gpu_tiling {
            if let Some(gpu) = gpu {
                if r.descriptor().num_format() == 7 {
                    gpu.record_host_import_fallback("native_float_validation", size);
                } else if !size.is_multiple_of(4) {
                    gpu.record_host_import_fallback("native_extent_alignment", size);
                }
            }
        }
        if self.gpu_tiling && r.descriptor().num_format() != 7 && size.is_multiple_of(4) {
            if let Some(import) = gpu.and_then(|gpu| {
                crate::draw::import_range(maps, backing, gpu, ctx, surface.base, size, false)
                    .ok()
                    .flatten()
            }) {
                if !import.is_word_aligned() {
                    gpu.unwrap()
                        .record_host_import_fallback("native_device_address_alignment", size);
                    return Err("native_import_alignment");
                }
                let key = (ctx, r.words().to_vec());
                let old = self.entries.remove(&key);
                let mut data =
                    gpu_texture_data(r, format, &[], old.as_ref().map(|e| e.data.as_ref()))?;
                Arc::get_mut(&mut data)
                    .unwrap()
                    .tiled
                    .as_mut()
                    .unwrap()
                    .imported = Some(import);
                // Retain the stable allocation identity; content is freshly read
                // by GPU expansion in this command interval, never CPU-scanned.
                if self.entries.len() >= 256 {
                    let oldest = self
                        .entries
                        .iter()
                        .min_by_key(|(_, e)| e.used)
                        .unwrap()
                        .0
                        .clone();
                    self.entries.remove(&oldest);
                    self.stats.evictions += 1;
                }
                self.entries.insert(
                    key,
                    Entry {
                        used,
                        spans: Vec::new(),
                        raw: Vec::new(),
                        linear: Vec::new(),
                        data: data.clone(),
                    },
                );
                self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
                self.stats.detiles += 1;
                return Ok(data);
            }
        }
        let spans = segments
            .into_iter()
            .map(|(id, off, n)| backing.generation(id, off, n).map(|v| (id, off, n, v)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "native_backing_generation")?;
        let key = (ctx, r.words().to_vec());
        // Remove while refreshing: an error or failed native-format check
        // cannot leave new raw bytes paired with an old immutable host image.
        let entry = self.entries.remove(&key);
        if entry
            .as_ref()
            .is_some_and(|entry| spans.iter().all(|s| s.3.is_some()) && entry.spans == spans)
        {
            let mut entry = entry.unwrap();
            entry.used = used;
            let data = entry.data.clone();
            self.entries.insert(key, entry);
            self.stats.hits += 1;
            self.stats.generation_hits += 1;
            self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
            return Ok(data);
        }
        let (mut raw, mut linear, old_data) = match entry {
            Some(entry) => (entry.raw, entry.linear, Some(entry.data)),
            None => (vec![0; size], Vec::new(), None),
        };
        raw.resize(size, 0);
        let old_data = old_data.filter(|d| {
            d.tiled.is_some() == self.gpu_tiling
                && d.tiled.as_ref().is_none_or(|t| t.imported.is_none())
        });
        let mut dirty = vec![old_data.is_none(); size.div_ceil(4096)];
        for (block, bytes) in raw.chunks_mut(4096).enumerate() {
            let changed = maps
                .read_changed(backing, ctx, surface.base + (block * 4096) as u64, bytes)
                .map_err(|_| "native_partial_mapping")?;
            dirty[block] |= changed;
            self.stats.checked_bytes += bytes.len() as u64;
            self.stats.changed_blocks += u64::from(dirty[block]);
        }
        if !dirty.iter().any(|v| *v) {
            if let Some(data) = old_data {
                self.entries.insert(
                    key,
                    Entry {
                        used,
                        spans,
                        raw,
                        linear,
                        data: data.clone(),
                    },
                );
                self.stats.hits += 1;
                self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
                return Ok(data);
            }
        }
        self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
        if self.gpu_tiling {
            let data = gpu_texture_data(r, format, &raw, old_data.as_deref())?;
            let incoming = raw.len() + data.pixels.len();
            let mut retained = self
                .entries
                .values()
                .map(|e| e.raw.len() + e.linear.len() + e.data.pixels.len())
                .sum::<usize>();
            while !self.entries.is_empty()
                && (self.entries.len() >= 256 || retained + incoming > 128 * 1024 * 1024)
            {
                let key = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.used)
                    .unwrap()
                    .0
                    .clone();
                let e = self.entries.remove(&key).unwrap();
                retained -= e.raw.len() + e.linear.len() + e.data.pixels.len();
                self.stats.evictions += 1;
            }
            self.stats.detiles += 1;
            self.entries.insert(
                key,
                Entry {
                    used,
                    spans,
                    raw,
                    linear: Vec::new(),
                    data: data.clone(),
                },
            );
            return Ok(data);
        }
        let tiling_started = std::time::Instant::now();
        let t = r.descriptor();
        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
        let element = surface.levels[0].layout.surface().element_bytes as usize;
        linear.resize(t.width() as usize * height as usize * element, 0);
        let (copied, mut rows) = surface.levels[0]
            .layout
            .detile_changed(&raw, t.width(), height, 1, &mut linear, &dirty)
            .map_err(|_| "native_detile")?;
        if old_data.is_none() {
            rows.fill(true);
        }
        self.stats.bytes_detiled += copied as u64;
        if !rows.iter().any(|v| *v) {
            let data = old_data.unwrap();
            self.entries.insert(
                key,
                Entry {
                    used,
                    spans,
                    raw,
                    linear,
                    data: data.clone(),
                },
            );
            self.stats.hits += 1;
            self.stats.tiling_us += tiling_started.elapsed().as_micros() as u64;
            return Ok(data);
        }
        let (bits, components) = r.component_layout();
        let integer = matches!(t.num_format(), 4 | 5);
        let width = bits as usize / 8;
        let out_component = if integer { width } else { 4 };
        let row_bytes = t.width() as usize * out_component * 4;
        let expanded_len = row_bytes * height as usize;
        if expanded_len > 64 * 1024 * 1024 {
            return Err("native_texture_budget");
        }
        let mut pixels = old_data
            .as_ref()
            .map(|d| d.pixels.clone())
            .unwrap_or_else(|| vec![0; expanded_len].into());
        let dest = Arc::make_mut(&mut pixels);
        let lookup = normalized_lookup(bits, t.num_format());
        let one = if integer { 1 } else { 1f32.to_bits() };
        for (y, changed) in rows.into_iter().enumerate() {
            if !changed {
                continue;
            }
            let source =
                &linear[y * t.width() as usize * element..(y + 1) * t.width() as usize * element];
            if bits == 8 && components == 4 && lookup.is_some() {
                let table = lookup.unwrap();
                for (raw, dest) in source
                    .iter()
                    .zip(dest[y * row_bytes..(y + 1) * row_bytes].chunks_exact_mut(4))
                {
                    dest.copy_from_slice(&table[*raw as usize].to_le_bytes());
                }
                self.stats.converted_bytes += row_bytes as u64;
                continue;
            }
            for (source, dest) in source
                .chunks_exact(element)
                .zip(dest[y * row_bytes..(y + 1) * row_bytes].chunks_exact_mut(out_component * 4))
            {
                dest.fill(0);
                dest[3 * out_component..4 * out_component]
                    .copy_from_slice(&one.to_le_bytes()[..out_component]);
                for k in 0..components as usize {
                    let mut raw = [0; 4];
                    raw[..width].copy_from_slice(&source[k * width..(k + 1) * width]);
                    let raw = u32::from_le_bytes(raw);
                    if t.num_format() == 7 {
                        let (exp, mant, mask) = if bits == 16 {
                            (raw & 0x7c00, raw & 0x3ff, 0x7c00)
                        } else {
                            (raw & 0x7f800000, raw & 0x7fffff, 0x7f800000)
                        };
                        if exp == mask || (exp == 0 && mant != 0) {
                            return Err("native_float_special");
                        }
                    }
                    let value = if integer {
                        raw
                    } else if let Some(table) = lookup {
                        table[raw as usize]
                    } else {
                        opgpu_gcn::interp::texture::component(raw, bits, t.num_format() as u8)
                            .map_err(|_| "native_conversion")?
                    };
                    dest[k * out_component..(k + 1) * out_component]
                        .copy_from_slice(&value.to_le_bytes()[..out_component]);
                }
            }
            self.stats.converted_bytes += row_bytes as u64;
        }
        self.stats.tiling_us += tiling_started.elapsed().as_micros() as u64;
        let id = NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed);
        let allocation = old_data.as_ref().map_or(id, |d| d.allocation);
        let bounded = t.num_format() != 7
            || bits == 16
            || pixels.chunks_exact(4).all(|b| {
                let abs = u32::from_le_bytes(b.try_into().unwrap()) & 0x7fffffff;
                abs == 0 || ((2f32.powi(-30).to_bits())..=2f32.powi(30).to_bits()).contains(&abs)
            });
        let data = Arc::new(TextureData {
            id,
            allocation,
            bounded,
            width: t.width(),
            height,
            format,
            pixels,
            tiled: None,
        });
        // Bound idle CPU snapshots; descriptors/draws own their immutable data.
        let mut retained = self
            .entries
            .values()
            .map(|e| e.raw.len() + e.linear.len() + e.data.pixels.len())
            .sum::<usize>();
        let incoming = raw.len() + linear.len() + data.pixels.len();
        while !self.entries.is_empty()
            && (self.entries.len() >= 256 || retained + incoming > 128 * 1024 * 1024)
        {
            let key = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.used)
                .unwrap()
                .0
                .clone();
            let old = self.entries.remove(&key).unwrap();
            retained -= old.raw.len() + old.linear.len() + old.data.pixels.len();
            self.stats.evictions += 1;
        }
        self.stats.detiles += 1;
        self.entries.insert(
            key,
            Entry {
                used,
                spans,
                raw,
                linear,
                data: data.clone(),
            },
        );
        Ok(data)
    }
}

fn gpu_texture_data(
    r: &Resource,
    format: i32,
    raw: &[u8],
    old: Option<&TextureData>,
) -> Result<Arc<TextureData>, &'static str> {
    let t = r.descriptor();
    let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
    let (bits, components) = r.component_layout();
    let integer = matches!(t.num_format(), 4 | 5);
    if opgpu_gcn::interp::texture::component(0, bits, t.num_format() as u8).is_err() {
        return Err("native_conversion");
    }
    let mut bounded = true;
    // Native floating formats retain exactly the old special-value fallback.
    // Only visible components count: padding must not change admission.
    if t.num_format() == 7 {
        for y in 0..height {
            for x in 0..t.width() {
                let at = r.surface().levels[0].layout.offset(x, y, 0) as usize;
                for c in 0..components as usize {
                    let at = at + c * (bits as usize / 8);
                    let mut bytes = [0; 4];
                    bytes[..bits as usize / 8].copy_from_slice(&raw[at..at + bits as usize / 8]);
                    let value = u32::from_le_bytes(bytes);
                    let (exp, mant, mask) = if bits == 16 {
                        (value & 0x7c00, value & 0x3ff, 0x7c00)
                    } else {
                        (value & 0x7f800000, value & 0x7fffff, 0x7f800000)
                    };
                    if exp == mask || (exp == 0 && mant != 0) {
                        return Err("native_float_special");
                    }
                    if bits == 32 {
                        let abs = value & 0x7fffffff;
                        bounded &= abs == 0
                            || (2f32.powi(-30).to_bits()..=2f32.powi(30).to_bits()).contains(&abs);
                    }
                }
            }
        }
    }
    let lookup: Arc<[u32]> = if !integer && bits < 32 {
        if let Some(table) = normalized_lookup(bits, t.num_format()) {
            Arc::from(table)
        } else {
            use std::sync::OnceLock;
            static HALF: OnceLock<Arc<[u32]>> = OnceLock::new();
            HALF.get_or_init(|| {
                (0..65536)
                    .map(|v| opgpu_gcn::interp::texture::component(v, 16, 7).unwrap())
                    .collect::<Vec<_>>()
                    .into()
            })
            .clone()
        }
    } else {
        Arc::from([])
    };
    let mut plan =
        opgpu_vulkan::TransferPlan::new(r.surface().levels[0].layout, t.width(), height, 1)
            .map_err(|_| "native_texture_extent")?;
    plan.conversion = Some(opgpu_vulkan::TransferConversion {
        bits,
        components,
        integer,
        lookup: !lookup.is_empty(),
    });
    if plan.output_bytes() > 64 * 1024 * 1024 {
        return Err("native_texture_budget");
    }
    let id = NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed);
    let pixels: Arc<[u8]> = Arc::from(raw);
    let tiled = Some(opgpu_vulkan::TiledData {
        plan,
        bytes: pixels.clone(),
        imported: None,
        lookup,
    });
    Ok(Arc::new(TextureData {
        id,
        allocation: old.map_or(id, |d| d.allocation),
        bounded,
        width: t.width(),
        height,
        format,
        pixels,
        tiled,
    }))
}

fn normalized_lookup(bits: u32, number: u32) -> Option<&'static [u32]> {
    use std::sync::OnceLock;
    static TABLES: [OnceLock<Vec<u32>>; 4] = [const { OnceLock::new() }; 4];
    if !matches!(number, 0 | 1) || !matches!(bits, 8 | 16) {
        return None;
    }
    let index = (usize::from(bits == 16) * 2) + number as usize;
    Some(TABLES[index].get_or_init(|| {
        (0..1u32 << bits)
            .map(|raw| opgpu_gcn::interp::texture::component(raw, bits, number as u8).unwrap())
            .collect()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};
    #[test]
    fn repeated_sites_share_one_snapshot_but_untracked_next_draw_is_refreshed() {
        use std::cell::Cell;
        struct Counted {
            pages: PageImages,
            reads: Cell<usize>,
            tracked: bool,
        }
        impl Backing for Counted {
            fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
                self.pages.check(id, off, n, w)
            }
            fn generation(&self, id: u32, off: u64, n: usize) -> Result<Option<u64>, String> {
                if self.tracked {
                    self.pages.generation(id, off, n)
                } else {
                    Ok(None)
                }
            }
            fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
                self.reads.set(self.reads.get() + 1);
                self.pages.read(id, off, out)
            }
            fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
                self.pages.write(id, off, data)
            }
        }
        let p = Program::build(
            &[0xf0800f00, 0x00000400, 0xf0800f00, 0x00000400, 0xbf810000],
            opgpu_gcn::cfg::Kind::Shader,
        )
        .unwrap();
        for tracked in [false, true] {
            let (maps, pages, resource) = setup();
            let mut backing = Counted {
                pages,
                reads: Cell::new(0),
                tracked,
            };
            let b = Bindings {
                resources: vec![resource],
                samplers: vec![opgpu_gcn_spirv::image::Sampler::new([2 | 2 << 3, 0, 0, 0]).unwrap()],
            };
            let images = BTreeMap::from([(0, b.clone()), (2, b)]);
            let mut cache = Cache::default();
            let (_, first) = cache.plan(&images, &p, &maps, &backing, 1, |_, _, _, _| true);
            assert_eq!(cache.stats.native_sites, 2);
            assert_eq!(first.len(), 1);
            assert_eq!(
                backing.reads.get(),
                4,
                "duplicate sites must not copy the same surface twice"
            );
            assert_eq!(cache.stats.snapshot_hits, 1);
            let before = backing.reads.get();
            let (_, second) = cache.plan(&images, &p, &maps, &backing, 1, |_, _, _, _| true);
            assert_eq!(
                cache.stats.native_sites, 4,
                "cache hits still count selections"
            );
            assert_eq!(second[0].data.id, first[0].data.id);
            assert_eq!(backing.reads.get() - before, 4 * usize::from(!tracked));
            backing.write(1, 0, &[99]).unwrap();
            let (_, third) = cache.plan(&images, &p, &maps, &backing, 1, |_, _, _, _| true);
            assert_eq!(cache.stats.native_sites, 6);
            assert_ne!(third[0].data.id, first[0].data.id);
            assert_eq!(&third[0].data.pixels[..4], &(99f32 / 255.).to_le_bytes());
            assert_eq!(
                &first[0].data.pixels[..4],
                &(17f32 / 255.).to_le_bytes(),
                "prepared image versions are immutable"
            );
        }
    }
    fn setup() -> (Mappings, PageImages, Resource) {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            Map {
                va: 0x10000,
                size: 16384,
                attr: GPU_READ | GPU_WRITE,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        maps.map(
            1,
            Map {
                va: 0x20000,
                size: 16384,
                attr: GPU_READ | GPU_WRITE,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![17; 16384]).unwrap();
        let r = Resource::new(&[
            0x100,
            10 << 20,
            63 | 63 << 14,
            4 | 5 << 3 | 6 << 6 | 7 << 9 | 8 << 20 | 9 << 28,
            63 << 13,
            0,
            0,
            0,
        ])
        .unwrap();
        (maps, pages, r)
    }
    #[test]
    fn generations_guest_aliases_and_published_writeback_invalidate_immutable_versions() {
        let (maps, mut pages, r) = setup();
        let mut cache = Cache::default();
        let format = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
        let first = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_eq!(
            cache.get(&maps, &pages, 1, &r, format).unwrap().id,
            first.id
        );
        let copied = cache.stats.bytes_detiled;
        let converted = cache.stats.converted_bytes;
        pages.write(1, 0, &[31, 32, 33, 34]).unwrap();
        let second = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(first.allocation, second.allocation);
        assert!(cache.stats.bytes_detiled - copied <= 64 * 4);
        assert_eq!(cache.stats.converted_bytes - converted, 64 * 16);
        assert_eq!(&first.pixels[16..], &second.pixels[16..]);
        assert_eq!(&first.pixels[..4], &(17f32 / 255.).to_le_bytes());
        assert_eq!(&second.pixels[..4], &(31f32 / 255.).to_le_bytes());
        // The same mapped write path used by target publication, via another VA.
        maps.write(&mut pages, 1, 0x20000, &[41, 42, 43, 44])
            .unwrap();
        let third = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_ne!(second.id, third.id);
        assert_eq!(&third.pixels[..4], &(41f32 / 255.).to_le_bytes());
        assert_eq!(cache.stats.detiles, 3);
    }
    #[test]
    fn untracked_backing_is_compared_and_protected_mapping_keeps_software() {
        struct Untracked(PageImages);
        impl Backing for Untracked {
            fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
                self.0.check(id, off, n, w)
            }
            fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
                self.0.read(id, off, out)
            }
            fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
                self.0.write(id, off, data)
            }
        }
        let (mut maps, pages, r) = setup();
        let mut pages = Untracked(pages);
        let mut cache = Cache::default();
        let f = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
        let first = cache.get(&maps, &pages, 1, &r, f).unwrap();
        assert_eq!(cache.get(&maps, &pages, 1, &r, f).unwrap().id, first.id);
        pages.write(1, 0, &[99]).unwrap();
        assert_ne!(cache.get(&maps, &pages, 1, &r, f).unwrap().id, first.id);
        maps.attr(1, 0x10000, 16384, GPU_WRITE).unwrap();
        assert_eq!(
            cache.get(&maps, &pages, 1, &r, f).unwrap_err(),
            "native_partial_mapping"
        );
    }
}
