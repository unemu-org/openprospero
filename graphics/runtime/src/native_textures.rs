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
    pub tiling_us: u64,
    pub refresh_us: u64,
    /// Cumulative native selections of (instruction, resource, sampler) pairs
    /// across plan() calls, including synchronous replay after a deferred fault.
    /// Translation and pipeline compilation have separate cache counters.
    pub native_sites: u64,
    /// Cumulative software selections across the same planning calls.
    pub software_sites: u64,
    pub fallbacks: BTreeMap<&'static str, u64>,
}
#[derive(Default)]
pub struct Cache {
    entries: HashMap<(u32, Vec<u32>), Entry>,
    pub stats: NativeTextureStats,
}
struct Entry {
    spans: Vec<(u32, u64, usize, Option<u64>)>,
    raw: Vec<u8>,
    data: Arc<TextureData>,
}
static NEXT_TEXTURE: AtomicU64 = AtomicU64::new(1);
impl Cache {
    pub fn plan(
        &mut self,
        images: &BTreeMap<usize, Bindings>,
        p: &Program,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        supported: impl Fn(i32, bool, u32, u32) -> bool,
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
                        let native_format = opgpu_vulkan::texture_format(format.bits, 4, 4)
                            .ok_or("native_vulkan_format")?;
                        let modes = opgpu_gcn::interp::texture::Sampler::decode(s.words())
                            .expect("admitted sampler");
                        let sampler = TextureSampler {
                            // Native reads fetch raw component bits. Both point
                            // and linear use nearest; GFX7 weights run in SPIR-V.
                            linear: false,
                            address: [
                                modes.clamp[0],
                                if r.descriptor().rsrc_type() == 8 {
                                    2
                                } else {
                                    modes.clamp[1]
                                },
                            ],
                            border: modes.border,
                            integer: true,
                        };
                        let t = r.descriptor();
                        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
                        if !supported(native_format, sampler.linear, t.width(), height) {
                            return Err("native_device_format");
                        }
                        let data = if let Some(result) = snapshots.get(r.words()) {
                            if result.is_ok() {
                                self.stats.snapshot_hits += 1;
                                self.stats.hits += 1;
                            }
                            result.clone()?
                        } else {
                            let result = self.get(maps, backing, ctx, r, native_format);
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
                        Ok((slot as u32, format.sample_type()))
                    })();
                    match result {
                        Ok(v) => {
                            routes.insert((site, ri, si), v);
                            self.stats.native_sites += 1;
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
    fn get(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &Resource,
        format: i32,
    ) -> Result<Arc<TextureData>, &'static str> {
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
            let entry = entry.unwrap();
            let data = entry.data.clone();
            self.entries.insert(key, entry);
            self.stats.hits += 1;
            self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
            return Ok(data);
        }
        let (mut raw, old_data) = match entry {
            Some(entry) => (entry.raw, Some(entry.data)),
            None => (vec![0; size], None),
        };
        let changed = maps
            .read_changed(backing, ctx, surface.base, &mut raw)
            .map_err(|_| "native_partial_mapping")?;
        if !changed {
            if let Some(data) = old_data {
                self.entries.insert(
                    key,
                    Entry {
                        spans,
                        raw,
                        data: data.clone(),
                    },
                );
                self.stats.hits += 1;
                self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
                return Ok(data);
            }
        }
        self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
        let tiling_started = std::time::Instant::now();
        let t = r.descriptor();
        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
        let element = surface.levels[0].layout.surface().element_bytes as usize;
        let mut pixels = vec![0; t.width() as usize * height as usize * element];
        surface.levels[0]
            .layout
            .detile(&raw, t.width(), height, 1, &mut pixels)
            .map_err(|_| "native_detile")?;
        let (bits, components) = r.component_layout();
        if components < 4 {
            let width = bits as usize / 8;
            let one = match t.num_format() {
                0 => ((1u64 << bits) - 1) as u32,
                1 => (1u32 << (bits - 1)) - 1,
                4 | 5 => 1,
                7 => {
                    if bits == 16 {
                        0x3c00
                    } else {
                        1f32.to_bits()
                    }
                }
                _ => unreachable!("native number format"),
            };
            let expanded_len = t.width() as usize * height as usize * width * 4;
            if expanded_len > 64 * 1024 * 1024 {
                return Err("native_texture_budget");
            }
            let mut expanded = vec![0; expanded_len];
            for (source, dest) in pixels
                .chunks_exact(element)
                .zip(expanded.chunks_exact_mut(width * 4))
            {
                dest[..element].copy_from_slice(source);
                dest[3 * width..4 * width].copy_from_slice(&one.to_le_bytes()[..width]);
            }
            pixels = expanded;
        }
        if t.num_format() == 7 {
            if pixels.chunks_exact(bits as usize / 8).any(|b| {
                let v = if bits == 16 {
                    u16::from_le_bytes(b.try_into().unwrap()) as u32
                } else {
                    u32::from_le_bytes(b.try_into().unwrap())
                };
                let (exp, mant) = if bits == 16 {
                    (v & 0x7c00, v & 0x3ff)
                } else {
                    (v & 0x7f800000, v & 0x7fffff)
                };
                exp == if bits == 16 { 0x7c00 } else { 0x7f800000 } || (exp == 0 && mant != 0)
            }) {
                return Err("native_float_special");
            }
        }
        self.stats.tiling_us += tiling_started.elapsed().as_micros() as u64;
        let data = Arc::new(TextureData {
            id: NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed),
            width: t.width(),
            height,
            format,
            pixels: pixels.into(),
        });
        // Bound idle CPU snapshots; descriptors/draws own their immutable data.
        if self.entries.len() > 256
            || self.entries.values().map(|e| e.raw.len()).sum::<usize>() > 128 * 1024 * 1024
        {
            self.entries.clear();
        }
        self.stats.detiles += 1;
        self.stats.bytes_detiled += data.pixels.len() as u64;
        self.entries.insert(
            key,
            Entry {
                spans,
                raw,
                data: data.clone(),
            },
        );
        Ok(data)
    }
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
                1,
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
            assert_eq!(backing.reads.get() - before, usize::from(!tracked));
            backing.write(1, 0, &[99]).unwrap();
            let (_, third) = cache.plan(&images, &p, &maps, &backing, 1, |_, _, _, _| true);
            assert_eq!(cache.stats.native_sites, 6);
            assert_ne!(third[0].data.id, first[0].data.id);
            assert_eq!(third[0].data.pixels[0], 99);
            assert_eq!(
                first[0].data.pixels[0], 17,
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
        let format = opgpu_vulkan::texture_format(8, 4, 0).unwrap();
        let first = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_eq!(
            cache.get(&maps, &pages, 1, &r, format).unwrap().id,
            first.id
        );
        pages.write(1, 0, &[31, 32, 33, 34]).unwrap();
        let second = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(&first.pixels[..4], &[17; 4]);
        assert_eq!(&second.pixels[..4], &[31, 32, 33, 34]);
        // The same mapped write path used by target publication, via another VA.
        maps.write(&mut pages, 1, 0x20000, &[41, 42, 43, 44])
            .unwrap();
        let third = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_ne!(second.id, third.id);
        assert_eq!(&third.pixels[..4], &[41, 42, 43, 44]);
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
        let f = opgpu_vulkan::texture_format(8, 4, 0).unwrap();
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
