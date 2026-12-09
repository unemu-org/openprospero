// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! CPU snapshot/detile cache. Physical spans and backing generations, rather
//! than a virtual address alone, determine whether a native image stays valid.
use crate::shader::{NativeBindings, NativeReasons};
use crate::{Backing, Mappings};
use opgpu_gcn::cfg::Program;
use opgpu_gcn_spirv::image::{
    hardware_sampling_reason, native_format_reason, Bindings, NativeReason, Resource, SampleType,
};
use opgpu_vulkan::{TextureBinding, TextureData, TextureSampler};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};

// Bound each source snapshot and actual resident image, not a hypothetical
// RGBA32 expansion. 64 MiB admits a 4096x4096 RGBA8 atlas without multiplying
// its footprint by four. Keep the guard for real expansions/oversized images:
// several immutable versions and upload buffers can be alive during a submit.
use opgpu_vulkan::MAX_NATIVE_TEXTURE_BYTES;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum BudgetCheck {
    SurfaceBytes,
    ExpandedBytes,
    PlanOutputBytes,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct BudgetShape {
    check: BudgetCheck,
    surface_bytes: u64,
    snapshot_bytes: u64,
    width: u32,
    height: u32,
    levels: u32,
    data_format: u32,
    num_format: u32,
    expanded_bytes: usize,
    plan_output_bytes: usize,
}
impl BudgetShape {
    fn new(r: &Resource, format: i32, check: BudgetCheck) -> Self {
        let t = r.descriptor();
        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
        let (bits, _) = r.component_layout();
        let expanded_bytes = t.width() as usize
            * height as usize
            * 4
            * if matches!(t.num_format(), 4 | 5) {
                bits as usize / 8
            } else {
                4
            };
        Self {
            check,
            surface_bytes: r.surface().bytes,
            snapshot_bytes: r.surface().levels[0].size,
            width: t.width(),
            height,
            levels: t.last_level() + 1,
            data_format: t.data_format(),
            num_format: t.num_format(),
            expanded_bytes,
            plan_output_bytes: image_bytes(r, format),
        }
    }
    fn line(&self) -> String {
        format!("opgpu phase=native_texture_budget check={:?} surface_bytes={} snapshot_bytes={} width={} height={} levels={} data_format={} num_format={} expanded_bytes={} plan_output_bytes={} limit_bytes={}",
            self.check, self.surface_bytes, self.snapshot_bytes, self.width, self.height, self.levels,
            self.data_format, self.num_format, self.expanded_bytes, self.plan_output_bytes,
            MAX_NATIVE_TEXTURE_BYTES)
    }
    fn record(self) {
        // Repeated fallback draws must not flood the log. Only aggregate shape
        // numbers form this key; no guest address, descriptor words or pixels.
        static SEEN: OnceLock<Mutex<HashSet<BudgetShape>>> = OnceLock::new();
        let mut seen = SEEN.get_or_init(Default::default).lock().unwrap();
        if !seen.contains(&self) {
            if seen.len() >= 256 {
                seen.clear();
            }
            seen.insert(self);
            eprintln!("{}", self.line());
        }
    }
}

fn raw_storage(r: &Resource, format: i32) -> bool {
    let (bits, components) = r.component_layout();
    opgpu_vulkan::texture_format(bits, components, 4) == Some(format)
}

fn compact_storage(r: &Resource, format: i32) -> bool {
    let (bits, components) = r.component_layout();
    raw_storage(r, format)
        || opgpu_vulkan::texture_format(bits, components, r.descriptor().num_format())
            == Some(format)
}

fn image_bytes(r: &Resource, format: i32) -> usize {
    let t = r.descriptor();
    let (bits, components) = r.component_layout();
    let texel = if compact_storage(r, format) {
        components as usize * bits as usize / 8
    } else {
        4 * if matches!(t.num_format(), 4 | 5) {
            bits as usize / 8
        } else {
            4
        }
    };
    t.width() as usize
        * if t.rsrc_type() == 8 {
            1
        } else {
            t.height() as usize
        }
        * texel
}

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
    pub imported_generation_hits: u64,
    pub imported_tracked_versions: u64,
    pub imported_untracked_versions: u64,
    pub evictions: u64,
    pub tiling_us: u64,
    pub refresh_us: u64,
    /// Cumulative native selections of (instruction, resource, sampler) pairs
    /// across plan() calls, including synchronous replay after a deferred fault.
    /// Translation and pipeline compilation have separate cache counters.
    pub native_sites: u64,
    /// Hardware samples using compact storage because exact expansion exceeds the budget.
    /// Subset of native_sites, counted on cache hits too.
    pub compact_native_sites: u64,
    pub bounded_sites: u64,
    /// Cumulative software selections across the same planning calls.
    pub software_sites: u64,
    pub fallbacks: BTreeMap<&'static str, u64>,
    /// Entries demoted under the byte bound: snapshot bytes dropped, version
    /// and allocation kept (S35 ln29).
    pub demotions: u64,
    /// Generation hits served by a demoted entry: no read, detile, conversion
    /// or upload. A subset of `generation_hits`.
    pub identity_hits: u64,
    /// OPGPU_PROFILE_SYNC only: detiles by reason (new, changed, untracked,
    /// demoted) and shape (guest formats, size, levels, host format), each with
    /// [count, output bytes]. At most 64 shapes plus "other".
    pub refreshes: BTreeMap<String, [u64; 2]>,
}
#[derive(Default)]
pub struct Cache {
    pub gpu_tiling: bool,
    pub preparation_profile: Option<Arc<opgpu_vulkan::PreparationProfile>>,
    entries: HashMap<(u32, Vec<u32>, i32), Entry>,
    // Descriptor + immutable producer identity. Bounded metadata only; no RAM
    // snapshots and no freshness proof is cached here.
    resident_views: BTreeMap<(u32, Vec<u32>, i32), Arc<TextureData>>,
    pub stats: NativeTextureStats,
    clock: u64,
    /// Some entry may be demoted; `end_submit` re-checks the byte bound.
    demoted: bool,
    /// Vulkan `image_evictions` at the last `rebound`.
    vulkan_evictions: u64,
}
/// CPU bytes the snapshot cache keeps (`Entry::charge`), and its entry count.
/// Demoted entries are small, so the count admits more than the bytes would.
const ENTRY_BYTES: usize = 128 * 1024 * 1024;
const ENTRY_LIMIT: usize = 1024;
struct Entry {
    used: u64,
    spans: Vec<(u32, u64, usize, Option<u64>)>,
    raw: Vec<u8>,
    linear: Vec<u8>,
    data: Arc<TextureData>,
    /// The snapshot bytes (`raw`, `linear`) were dropped under the byte bound
    /// (S35 ln29, docs/research/s35-texture-thrash.md). Only the generation
    /// proof and the immutable version remain: the entry serves a generation
    /// hit (`unchanged`) or lends its allocation to a full refresh, and is
    /// never diffed against.
    demoted: bool,
}
impl Entry {
    fn unchanged(&self, spans: &[(u32, u64, usize, Option<u64>)]) -> bool {
        !spans.is_empty() && spans.iter().all(|s| s.3.is_some()) && self.spans == spans
    }
    /// CPU bytes only this entry keeps alive. A demoted entry's pixels cost
    /// nothing while another owner holds them: the Vulkan image of the same
    /// version keeps `pixels` and charges them to its own budget
    /// (`Image::retained_bytes`). A full entry is charged as before.
    fn charge(&self) -> usize {
        let pixels = if self.demoted && Arc::strong_count(&self.data.pixels) > 1 {
            0
        } else {
            self.data.pixels.len()
        };
        self.raw.len() + self.linear.len() + pixels
    }
    /// CPU-converted versions only: a GPU-tiled version shares its pixels
    /// with its own `TiledData` and keeps the old eviction.
    fn demotable(&self) -> bool {
        !self.demoted && self.data.tiled.is_none()
    }
    fn refresh_reason(entry: Option<&Self>) -> &'static str {
        match entry {
            None => "new",
            Some(e) if e.demoted => "demoted",
            Some(e) if e.spans.iter().any(|s| s.3.is_none()) => "untracked",
            Some(_) => "changed",
        }
    }
}
static NEXT_TEXTURE: AtomicU64 = AtomicU64::new(1);
impl Cache {
    /// Bound the snapshot cache before inserting `incoming` charged bytes.
    /// Past `ENTRY_LIMIT` the least recently used entry is evicted. Past
    /// `ENTRY_BYTES` the least recently used charged entry is demoted when it
    /// can be (its snapshot bytes go, its version and allocation stay), and
    /// evicted otherwise. Without demotable entries this is the old LRU bound.
    fn make_room(&mut self, incoming: usize) {
        let mut retained = self.entries.values().map(Entry::charge).sum::<usize>();
        loop {
            let over_count = self.entries.len() >= ENTRY_LIMIT;
            if !over_count && retained + incoming <= ENTRY_BYTES {
                break;
            }
            let Some(key) = self
                .entries
                .iter()
                .filter(|(_, e)| over_count || e.charge() > 0)
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            let entry = self.entries.get_mut(&key).unwrap();
            let before = entry.charge();
            if !over_count && entry.demotable() {
                entry.raw = Vec::new();
                entry.linear = Vec::new();
                entry.demoted = true;
                self.demoted = true;
                self.stats.demotions += 1;
                retained -= before - entry.charge();
            } else {
                self.entries.remove(&key);
                retained -= before;
                self.stats.evictions += 1;
            }
        }
    }
    /// Whether any entry is demoted (draws then call `rebound`).
    pub(crate) fn has_demoted(&self) -> bool {
        self.demoted
    }
    /// Before a draw's planning, while demoted entries exist: when the Vulkan
    /// cache evicted images since the last call (`image_evictions`, submit-end
    /// or within-submit trims), demoted entries may now own those pixels
    /// alone. Re-apply the byte bound then, and only then.
    pub(crate) fn rebound(&mut self, vulkan_evictions: u64) {
        if self.demoted && vulkan_evictions != self.vulkan_evictions {
            self.vulkan_evictions = vulkan_evictions;
            self.make_room(0);
        }
    }
    /// Submit end, after the Vulkan cache's trim: a demoted entry whose
    /// version the Vulkan cache dropped now keeps those pixels alone. Enforce
    /// the byte bound again. Nothing runs unless an entry was demoted.
    pub(crate) fn end_submit(&mut self) {
        if self.demoted {
            self.make_room(0);
            self.demoted = self.entries.values().any(|e| e.demoted);
        }
    }
    /// OPGPU_PROFILE_SYNC only: count one refresh (a detile) by reason and
    /// shape. Bounded to 64 shapes; the rest count under "other".
    fn note_refresh(&mut self, r: &Resource, format: i32, levels: u32, why: &str, bytes: usize) {
        if self.preparation_profile.is_none() {
            return;
        }
        let t = r.descriptor();
        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
        let mut key = format!(
            "{why} df{}/nf{} {}x{} l{levels} f{format}",
            t.data_format(),
            t.num_format(),
            t.width(),
            height
        );
        if self.stats.refreshes.len() >= 64 && !self.stats.refreshes.contains_key(&key) {
            key = "other".into();
        }
        let count = self.stats.refreshes.entry(key).or_default();
        count[0] += 1;
        count[1] += bytes as u64;
    }
    fn reuse_resident_view(
        &mut self,
        ctx: u32,
        r: &Resource,
        mut data: Arc<TextureData>,
    ) -> Arc<TextureData> {
        let key = (ctx, r.words().to_vec(), data.format);
        if let Some(old) = self.resident_views.get(&key) {
            if old.tiled.as_ref().and_then(|t| t.retained).is_some()
                && old.tiled.as_ref().map(|t| (t.retained, t.native))
                    == data.tiled.as_ref().map(|t| (t.retained, t.native))
            {
                return old.clone();
            }
            Arc::make_mut(&mut data).allocation = old.allocation;
        }
        if self.resident_views.len() >= 64 {
            self.resident_views.clear();
        }
        self.resident_views.insert(key, data.clone());
        data
    }
    pub(crate) fn discard_import_views(&mut self) {
        self.entries
            .retain(|_, e| e.data.tiled.as_ref().is_none_or(|t| t.imported.is_none()));
    }
    /// Before import windows are released: no cached texture may keep an
    /// imported range, including the bounded resident-view descriptors.
    pub(crate) fn discard_imported(&mut self) {
        self.discard_import_views();
        self.resident_views
            .retain(|_, d| d.tiled.as_ref().is_none_or(|t| t.imported.is_none()));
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
        let (routes, bindings, _) =
            self.plan_imported_with_reasons(images, p, maps, backing, ctx, supported, gpu);
        (routes, bindings)
    }
    pub fn plan_imported_with_reasons(
        &mut self,
        images: &BTreeMap<usize, Bindings>,
        p: &Program,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        supported: impl Fn(i32, bool, u32, u32) -> bool,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> (NativeBindings, Vec<TextureBinding>, NativeReasons) {
        self.plan_resident_with_reasons(images, p, maps, backing, ctx, supported, gpu, |_, _| None)
    }
    pub(crate) fn plan_resident_with_reasons(
        &mut self,
        images: &BTreeMap<usize, Bindings>,
        p: &Program,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        supported: impl Fn(i32, bool, u32, u32) -> bool,
        gpu: Option<&opgpu_vulkan::Vk>,
        mut resident: impl FnMut(&Resource, i32) -> Option<Arc<TextureData>>,
    ) -> (NativeBindings, Vec<TextureBinding>, NativeReasons) {
        let mut routes = NativeBindings::new();
        let mut reasons = NativeReasons::new();
        let mut bindings: Vec<TextureBinding> = Vec::new();
        // One descriptor snapshot per draw, shared by repeated sample sites.
        // This table never survives plan(): an untracked guest store between
        // draws must be freshly observed, even without MAP/DIRTY notifications.
        let mut snapshots =
            HashMap::<(Vec<u32>, i32), Result<Arc<TextureData>, NativeReason>>::new();
        for (&site, b) in images {
            let Some((_, i)) = p.insts.iter().find(|(o, _)| *o == site) else {
                for ri in 0..b.resources.len() {
                    for si in 0..b.samplers.len().max(1) {
                        reasons.insert((site, ri, si), NativeReason::DescriptorUnresolved);
                    }
                }
                continue;
            };
            for (ri, r) in b.resources.iter().enumerate() {
                let samplers: Vec<_> = if b.samplers.is_empty() {
                    vec![(0, None)]
                } else {
                    b.samplers
                        .iter()
                        .enumerate()
                        .map(|(si, s)| (si, Some(s)))
                        .collect()
                };
                for (si, s) in samplers {
                    let result = (|| {
                        if r.shaped() {
                            // Arrays, cubes, volumes and BASE_LEVEL views: the
                            // hardware route only. Plain 1D/2D T#s never take this
                            // branch (a TYPE/BASE_LEVEL match only).
                            return self.plan_shaped(
                                i,
                                r,
                                s,
                                (maps, backing, ctx),
                                &supported,
                                gpu,
                                &mut snapshots,
                                &mut bindings,
                            );
                        }
                        if r.host_format().is_some() {
                            // BCn/2_10_10_10: native host format only. The common
                            // formats below never take this branch (format match only).
                            return self.plan_host(
                                i,
                                r,
                                s,
                                (maps, backing, ctx),
                                &supported,
                                &mut snapshots,
                                &mut bindings,
                            );
                        }
                        if opgpu_gcn_spirv::image::native_depth_sampling(i, r, s) {
                            return self.plan_depth_sampling(
                                i,
                                r,
                                s.unwrap(),
                                (maps, backing, ctx),
                                &supported,
                                &mut snapshots,
                                &mut bindings,
                            );
                        }
                        let format = native_format_reason(i, r, s)?;
                        // An anisotropic sample that may select a level past
                        // zero binds the whole chain (S35 ln25); every other
                        // admitted form reads level zero only.
                        if let Some(s) = s.filter(|s| {
                            opgpu_gcn::interp::texture::Sampler::anisotropy(s.words())
                                .expect("admitted sampler")
                                != 0
                                && opgpu_gcn_spirv::image::host_sampler_levels(r, Some(s)).0 != 0
                        }) {
                            return self.plan_anisotropic_chain(
                                r,
                                s,
                                (maps, backing, ctx),
                                &supported,
                                &mut snapshots,
                                &mut bindings,
                            );
                        }
                        let expanded_format = opgpu_vulkan::texture_format(
                            if matches!(format.number, 4 | 5) {
                                format.bits
                            } else {
                                32
                            },
                            4,
                            if matches!(format.number, 4 | 5) { 4 } else { 7 },
                        )
                        .ok_or(NativeReason::VulkanFormat)?;
                        let modes = opgpu_gcn::interp::texture::Sampler::decode_native(
                            s.map_or([0; 4], |s| s.words()),
                        )
                        .expect("admitted sampler");
                        let max_anisotropy = opgpu_gcn::interp::texture::Sampler::anisotropy(
                            s.map_or([0; 4], |s| s.words()),
                        )
                        .expect("admitted sampler");
                        let t = r.descriptor();
                        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
                        let semantic_reason = hardware_sampling_reason(i, r, s);
                        let linear = modes.xy.contains(&1);
                        let guest_format = opgpu_vulkan::texture_format(
                            format.bits,
                            format.components,
                            format.number,
                        );
                        let expanded_fits =
                            image_bytes(r, expanded_format) <= MAX_NATIVE_TEXTURE_BYTES;
                        let exact_expanded = expanded_fits
                            && supported(
                                expanded_format,
                                max_anisotropy != 0 && linear,
                                t.width(),
                                height,
                            );
                        // Preserve pre-compact exact conversion and GCN filtering whenever
                        // the expanded image fits. ASSUMED: only over-budget images may
                        // use compact native UNORM hardware filtering at storage
                        // precision (up to 1 LSB/channel against the GCN model), rather
                        // than software sampling at roughly 100x the GPU cost.
                        let compact_native = !expanded_fits
                            && format.number == 0
                            && semantic_reason.is_none()
                            && guest_format
                                .is_some_and(|f| supported(f, linear, t.width(), height));
                        let gradient = i.name().split('_').any(|p| matches!(p, "d" | "cd" | "cl"))
                            && opgpu_gcn_spirv::image::native_gradient_reason(i, r, s).is_none();
                        let hardware = compact_native || max_anisotropy != 0 || gradient;
                        let compact_hybrid = if exact_expanded || hardware {
                            None
                        } else {
                            // Hybrid reads preserve exact GCN conversion and filtering,
                            // including when expansion is unsupported by this device.
                            (format.number == 7)
                                .then_some(guest_format)
                                .flatten()
                                .filter(|&f| supported(f, false, t.width(), height))
                                .or_else(|| {
                                    opgpu_vulkan::texture_format(format.bits, format.components, 4)
                                        .filter(|&f| {
                                            (format.bits < 32 || matches!(format.number, 4 | 5))
                                                && supported(f, false, t.width(), height)
                                        })
                                })
                        };
                        let mut native_format = if compact_native {
                            guest_format.unwrap()
                        } else {
                            compact_hybrid.unwrap_or(expanded_format)
                        };
                        if !exact_expanded && !hardware && semantic_reason.is_none() {
                            reasons.insert(
                                (site, ri, si),
                                if expanded_fits {
                                    NativeReason::DeviceCapability
                                } else {
                                    NativeReason::TextureBudget
                                },
                            );
                        }
                        // Use the producer's exact raw bits. The Raw shader keeps
                        // GCN conversion, swizzle and filtering, including borders.
                        let native_view = if !hardware && format.bits == 8 && format.components == 4
                        {
                            opgpu_vulkan::texture_format(8, 4, 4)
                                .filter(|&f| supported(f, false, t.width(), height))
                                .and_then(|f| {
                                    resident(r, f).filter(|data| {
                                        data.tiled.as_ref().is_some_and(|t| t.native)
                                    })
                                })
                        } else {
                            None
                        };
                        if let Some(data) = &native_view {
                            native_format = data.format;
                        }
                        let sampler = TextureSampler {
                            compare: None,
                            max_anisotropy,
                            linear: hardware && modes.xy[1] == 1,
                            mag_linear: hardware && modes.xy[0] == 1,
                            address: [
                                if matches!(modes.clamp[0], 0 | 1 | 2 | 6) {
                                    modes.clamp[0]
                                } else {
                                    2
                                },
                                if r.descriptor().rsrc_type() == 8 {
                                    2
                                } else {
                                    if matches!(modes.clamp[1], 0 | 1 | 2 | 6) {
                                        modes.clamp[1]
                                    } else {
                                        2
                                    }
                                },
                                2,
                            ],
                            border: modes.border,
                            integer: raw_storage(r, native_format)
                                || matches!(format.number, 4 | 5),
                            max_level: 0,
                            mip_linear: false,
                        };
                        if !supported(
                            native_format,
                            sampler.linear || sampler.mag_linear,
                            t.width(),
                            height,
                        ) {
                            return Err(NativeReason::DeviceCapability);
                        }
                        let snapshot_key = (r.words().to_vec(), native_format);
                        let data = if let Some(result) = snapshots.get(&snapshot_key) {
                            if result.is_ok() {
                                self.stats.snapshot_hits += 1;
                                self.stats.hits += 1;
                            }
                            result.clone()?
                        } else {
                            let result = if let Some(data) =
                                native_view.or_else(|| resident(r, native_format))
                            {
                                Ok(self.reuse_resident_view(ctx, r, data))
                            } else {
                                self.get_imported(maps, backing, ctx, r, native_format, gpu)
                            };
                            snapshots.insert(snapshot_key, result.clone());
                            result?
                        };
                        let slot = if let Some(slot) = bindings
                            .iter()
                            .position(|b| b.data.id == data.id && b.sampler == sampler)
                        {
                            slot
                        } else {
                            if bindings.len() >= 16 {
                                return Err(NativeReason::DescriptorLimit);
                            }
                            bindings.push(TextureBinding { data, sampler });
                            bindings.len() - 1
                        };
                        Ok((
                            slot as u32,
                            if compact_native {
                                SampleType::CompactNativeFloat
                            } else if hardware {
                                match format.number {
                                    4 => SampleType::NativeUint,
                                    5 => SampleType::NativeSint,
                                    _ => SampleType::NativeFloat,
                                }
                            } else if raw_storage(r, native_format) {
                                SampleType::Raw
                            } else if bindings[slot].data.bounded && !sampler.integer {
                                SampleType::FloatBounded
                            } else {
                                format.sample_type()
                            },
                        ))
                    })();
                    match result {
                        Ok(v) => {
                            routes.insert((site, ri, si), v);
                            self.stats.native_sites += 1;
                            self.stats.compact_native_sites +=
                                u64::from(v.1 == SampleType::CompactNativeFloat);
                            self.stats.bounded_sites += u64::from(matches!(
                                v.1,
                                SampleType::FloatBounded | SampleType::Raw
                            ));
                        }
                        Err(why) => {
                            self.stats.software_sites += 1;
                            reasons.insert((site, ri, si), why);
                            *self.stats.fallbacks.entry(why.label()).or_default() += 1;
                        }
                    }
                }
            }
        }
        (routes, bindings, reasons)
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
            .map_err(NativeReason::label)
    }
    fn get_imported(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &Resource,
        format: i32,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Arc<TextureData>, NativeReason> {
        if let Some(profile) = self.preparation_profile.clone() {
            let hits = self.stats.hits;
            let result = self.get_imported_inner(maps, backing, ctx, r, format, gpu);
            if result.is_ok() {
                profile.count(
                    if self.stats.hits != hits {
                        opgpu_vulkan::PrepCounter::NativeCacheHits
                    } else {
                        opgpu_vulkan::PrepCounter::NativeCacheMisses
                    },
                    1,
                );
            }
            return result;
        }
        self.get_imported_inner(maps, backing, ctx, r, format, gpu)
    }
    fn get_imported_inner(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &Resource,
        format: i32,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Arc<TextureData>, NativeReason> {
        self.clock += 1;
        let used = self.clock;
        let refresh_started = std::time::Instant::now();
        let surface = r.surface();
        // Admission guarantees mip zero for every native/hybrid fetch. Snapshot
        // only its padded surface: unused mips must not exhaust its budget or
        // enlarge an imported transfer beyond the base-level plan's footprint.
        let size =
            usize::try_from(surface.levels[0].size).map_err(|_| NativeReason::TextureExtent)?;
        if size > MAX_NATIVE_TEXTURE_BYTES {
            BudgetShape::new(r, format, BudgetCheck::SurfaceBytes).record();
            return Err(NativeReason::TextureBudget);
        }
        if !self.gpu_tiling && image_bytes(r, format) > MAX_NATIVE_TEXTURE_BYTES {
            BudgetShape::new(r, format, BudgetCheck::ExpandedBytes).record();
            return Err(NativeReason::TextureBudget);
        }
        // Partial/protected allocations remain software: do not fault or read
        // guest padding merely because the active sample could use native hardware.
        let segments = maps
            .read_segments(ctx, surface.base, size)
            .map_err(|_| NativeReason::PartialMapping)?;
        let spans = segments
            .into_iter()
            .map(|(id, off, n)| backing.generation(id, off, n).map(|v| (id, off, n, v)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| NativeReason::BackingGeneration)?;
        let key = (ctx, r.words().to_vec(), format);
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
            if let Some(import) = gpu
                .and_then(|gpu| {
                    crate::draw::import_range(maps, backing, gpu, ctx, surface.base, size, false)
                        .ok()
                        .flatten()
                })
                .filter(|import| {
                    if import.is_word_aligned() {
                        true
                    } else {
                        // Upload a checked CPU snapshot instead of making an image
                        // sample software merely because host import is unaligned.
                        gpu.unwrap()
                            .record_host_import_fallback("native_device_address_alignment", size);
                        false
                    }
                })
            {
                if let Some(entry) = self.entries.get_mut(&key).filter(|entry| {
                    entry.unchanged(&spans)
                        && entry
                            .data
                            .tiled
                            .as_ref()
                            .is_some_and(|t| t.imported == Some(import))
                }) {
                    entry.used = used;
                    self.stats.hits += 1;
                    self.stats.generation_hits += 1;
                    self.stats.imported_generation_hits += 1;
                    self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
                    return Ok(entry.data.clone());
                }
                if spans.iter().all(|s| s.3.is_some()) {
                    self.stats.imported_tracked_versions += 1;
                } else {
                    self.stats.imported_untracked_versions += 1;
                }
                let old = self.entries.remove(&key);
                let mut data =
                    gpu_texture_data(r, format, &[], old.as_ref().map(|e| e.data.as_ref()))?;
                Arc::get_mut(&mut data)
                    .unwrap()
                    .tiled
                    .as_mut()
                    .unwrap()
                    .imported = Some(import);
                // READ: Backing::generation certifies all bytes or returns None.
                // Untracked imports still expand anew in each command interval;
                // no byte scan or submit-wide clean epoch certifies their contents.
                if self.entries.len() >= ENTRY_LIMIT {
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
                        spans,
                        raw: Vec::new(),
                        linear: Vec::new(),
                        data: data.clone(),
                        demoted: false,
                    },
                );
                self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
                self.stats.detiles += 1;
                return Ok(data);
            }
        }
        // Remove while refreshing: an error or failed native-format check
        // cannot leave new raw bytes paired with an old immutable host image.
        let entry = self.entries.remove(&key);
        if entry.as_ref().is_some_and(|entry| {
            entry.unchanged(&spans)
                && entry.data.tiled.is_some() == self.gpu_tiling
                && entry
                    .data
                    .tiled
                    .as_ref()
                    .is_none_or(|t| t.imported.is_none())
        }) {
            let mut entry = entry.unwrap();
            entry.used = used;
            let data = entry.data.clone();
            self.stats.identity_hits += u64::from(entry.demoted);
            self.entries.insert(key, entry);
            self.stats.hits += 1;
            self.stats.generation_hits += 1;
            self.stats.refresh_us += refresh_started.elapsed().as_micros() as u64;
            return Ok(data);
        }
        let why = Entry::refresh_reason(entry.as_ref());
        let (mut raw, mut linear, old_data, demoted) = match entry {
            Some(entry) => (entry.raw, entry.linear, Some(entry.data), entry.demoted),
            None => (vec![0; size], Vec::new(), None, false),
        };
        raw.resize(size, 0);
        let old_data = old_data.filter(|d| {
            d.tiled.is_some() == self.gpu_tiling
                && d.tiled.as_ref().is_none_or(|t| t.imported.is_none())
        });
        // A demoted entry has no snapshot bytes to diff against: refresh in
        // full, as for a new key, but keep its allocation so the Vulkan cache
        // updates that image in place.
        let allocation = old_data.as_ref().map(|d| d.allocation);
        let old_data = old_data.filter(|_| !demoted);
        let mut dirty = vec![old_data.is_none(); size.div_ceil(4096)];
        for (block, bytes) in raw.chunks_mut(4096).enumerate() {
            let changed = maps
                .read_changed(backing, ctx, surface.base + (block * 4096) as u64, bytes)
                .map_err(|_| NativeReason::PartialMapping)?;
            dirty[block] |= changed;
            if let Some(profile) = &self.preparation_profile {
                profile.count(opgpu_vulkan::PrepCounter::TextureFreshnessPieces, 1);
            }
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
                        demoted: false,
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
            self.make_room(raw.len() + data.pixels.len());
            self.stats.detiles += 1;
            self.note_refresh(r, format, 1, why, data.pixels.len());
            self.entries.insert(
                key,
                Entry {
                    used,
                    spans,
                    raw,
                    linear: Vec::new(),
                    data: data.clone(),
                    demoted: false,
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
            .map_err(|_| NativeReason::TilingLayout)?;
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
                    demoted: false,
                },
            );
            self.stats.hits += 1;
            self.stats.tiling_us += tiling_started.elapsed().as_micros() as u64;
            return Ok(data);
        }
        let (bits, components) = r.component_layout();
        let integer = matches!(t.num_format(), 4 | 5);
        let compact = compact_storage(r, format);
        let width = bits as usize / 8;
        let out_component = if integer || compact { width } else { 4 };
        let out_components = if compact { components as usize } else { 4 };
        let row_bytes = t.width() as usize * out_component * out_components;
        let expanded_len = row_bytes * height as usize;
        debug_assert_eq!(expanded_len, image_bytes(r, format));
        let mut pixels = old_data
            .as_ref()
            .map(|d| d.pixels.clone())
            .unwrap_or_else(|| vec![0; expanded_len].into());
        let dest = Arc::make_mut(&mut pixels);
        let lookup = if compact {
            None
        } else {
            converted_lookup(bits, t.num_format())
        };
        let one = if integer { 1 } else { 1f32.to_bits() };
        for (y, changed) in rows.into_iter().enumerate() {
            if !changed {
                continue;
            }
            let source =
                &linear[y * t.width() as usize * element..(y + 1) * t.width() as usize * element];
            if compact && t.num_format() != 7 {
                dest[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(source);
                self.stats.converted_bytes += row_bytes as u64;
                continue;
            }
            if !compact && bits == 8 && components == 4 && lookup.is_some() {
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
            for (source, dest) in source.chunks_exact(element).zip(
                dest[y * row_bytes..(y + 1) * row_bytes]
                    .chunks_exact_mut(out_component * out_components),
            ) {
                dest.fill(0);
                if !compact {
                    dest[3 * out_component..4 * out_component]
                        .copy_from_slice(&one.to_le_bytes()[..out_component]);
                }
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
                            return Err(NativeReason::FloatSpecial);
                        }
                    }
                    let value = if integer || compact {
                        raw
                    } else if let Some(table) = lookup {
                        table[raw as usize]
                    } else {
                        opgpu_gcn::interp::texture::component(raw, bits, t.num_format() as u8)
                            .map_err(|_| NativeReason::Conversion)?
                    };
                    dest[k * out_component..(k + 1) * out_component]
                        .copy_from_slice(&value.to_le_bytes()[..out_component]);
                }
            }
            self.stats.converted_bytes += row_bytes as u64;
        }
        self.stats.tiling_us += tiling_started.elapsed().as_micros() as u64;
        let id = NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed);
        let allocation = allocation.unwrap_or(id);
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
            levels: 1,
            pixels,
            tiled: None,
            shape: opgpu_vulkan::TextureShape::PLAIN,
        });
        // Bound idle CPU snapshots; descriptors/draws own their immutable data.
        self.make_room(raw.len() + linear.len() + data.pixels.len());
        self.stats.detiles += 1;
        self.note_refresh(r, format, 1, why, data.pixels.len());
        self.entries.insert(
            key,
            Entry {
                used,
                spans,
                raw,
                linear,
                data: data.clone(),
                demoted: false,
            },
        );
        Ok(data)
    }
}

pub(crate) fn gpu_texture_data(
    r: &Resource,
    format: i32,
    raw: &[u8],
    old: Option<&TextureData>,
) -> Result<Arc<TextureData>, NativeReason> {
    let t = r.descriptor();
    let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
    let (bits, components) = r.component_layout();
    let integer = matches!(t.num_format(), 4 | 5);
    if opgpu_gcn::interp::texture::component(0, bits, t.num_format() as u8).is_err() {
        return Err(NativeReason::Conversion);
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
                        return Err(NativeReason::FloatSpecial);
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
    let compact = compact_storage(r, format);
    let lookup: Arc<[u32]> = if !compact && !integer && bits < 32 {
        if let Some(table) = converted_lookup(bits, t.num_format()) {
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
            .map_err(|_| NativeReason::TransferLayout)?;
    plan.conversion = (!compact).then_some(opgpu_vulkan::TransferConversion {
        bits,
        components,
        integer,
        lookup: !lookup.is_empty(),
    });
    if plan.output_bytes() > MAX_NATIVE_TEXTURE_BYTES {
        BudgetShape::new(r, format, BudgetCheck::PlanOutputBytes).record();
        return Err(NativeReason::TextureBudget);
    }
    let id = NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed);
    // Empty bytes are supplied only for an imported, non-float source.
    debug_assert!(raw.is_empty() || raw.len() == plan.tiled_bytes());
    let pixels: Arc<[u8]> = Arc::from(raw);
    let tiled = Some(opgpu_vulkan::TiledData {
        native: false,
        retained: None,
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
        levels: 1,
        pixels,
        tiled,
        shape: opgpu_vulkan::TextureShape::PLAIN,
    }))
}

fn converted_lookup(bits: u32, number: u32) -> Option<&'static [u32]> {
    use std::sync::OnceLock;
    static TABLES: [OnceLock<Vec<u32>>; 10] = [const { OnceLock::new() }; 10];
    if !matches!(number, 0 | 1 | 2 | 3 | 6) || !matches!(bits, 8 | 16) {
        return None;
    }
    let number_slot = if number == 6 { 4 } else { number as usize };
    let index = usize::from(bits == 16) * 5 + number_slot;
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
    fn identity_requires_descriptor_format_context_and_exact_physical_generations() {
        let (mut maps, mut pages, r) = setup();
        let mut cache = Cache::default();
        cache.gpu_tiling = true;
        let format = opgpu_vulkan::texture_format(8, 4, 4).unwrap();
        let first = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_eq!(
            cache.get(&maps, &pages, 1, &r, format).unwrap().id,
            first.id
        );
        let key = (1, r.words().to_vec(), format);
        let entry = &cache.entries[&key];
        let spans = entry.spans.clone();
        assert!(entry.unchanged(&spans));
        assert!(!entry.unchanged(&[]));
        for field in 0..4 {
            let mut changed = spans.clone();
            match field {
                0 => changed[0].0 += 1,
                1 => changed[0].1 += 4,
                2 => changed[0].2 -= 4,
                _ => changed[0].3 = Some(changed[0].3.unwrap() + 1),
            }
            assert!(!entry.unchanged(&changed));
        }
        let mut unknown = spans;
        unknown[0].3 = None;
        assert!(!entry.unchanged(&unknown));
        let mut words = r.words().to_vec();
        words[3] ^= 1; // Component selection is part of the descriptor key.
        let descriptor = Resource::new(&words).unwrap();
        assert_ne!(
            cache.get(&maps, &pages, 1, &descriptor, format).unwrap().id,
            first.id
        );
        let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
        assert_ne!(
            cache.get(&maps, &pages, 1, &r, expanded).unwrap().id,
            first.id
        );
        maps.create(2).unwrap();
        maps.map(
            2,
            Map {
                va: 0x10000,
                size: 16384,
                attr: GPU_READ | GPU_WRITE,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        assert_ne!(
            cache.get(&maps, &pages, 2, &r, format).unwrap().id,
            first.id
        );
        // Equal bytes with a changed generation must miss the generation key.
        pages.write(1, 0, &[17]).unwrap();
        let changed = vec![(1, 0, 16384, pages.generation(1, 0, 16384).unwrap())];
        assert!(!cache.entries[&key].unchanged(&changed));
        let hits = cache.stats.generation_hits;
        cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert_eq!(cache.stats.generation_hits, hits);
        // Switching transfer routes cannot return the old GPU snapshot.
        cache.gpu_tiling = false;
        let cpu = cache.get(&maps, &pages, 1, &r, format).unwrap();
        assert!(cpu.tiled.is_none());
        assert_ne!(cpu.id, first.id);
    }

    #[test]
    fn budget_checks_log_only_decisive_shape_and_keep_real_expansion_bounded() {
        let (maps, pages, r) = setup();
        let mut words = r.words().to_vec();
        words[2] = 4095 | 4095 << 14;
        words[4] = 4095 << 13;
        let atlas = Resource::new(&words).unwrap();
        let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
        let compact = opgpu_vulkan::texture_format(8, 4, 4).unwrap();
        let mut cache = Cache::default();
        assert_eq!(
            cache
                .get_imported(&maps, &pages, 1, &atlas, expanded, None)
                .unwrap_err(),
            NativeReason::TextureBudget
        );
        assert_eq!(
            gpu_texture_data(&atlas, expanded, &[], None).unwrap_err(),
            NativeReason::TextureBudget
        );
        for check in [BudgetCheck::ExpandedBytes, BudgetCheck::PlanOutputBytes] {
            let shape = BudgetShape::new(&atlas, expanded, check);
            assert_eq!(shape.surface_bytes, 67108864);
            assert_eq!(shape.expanded_bytes, 268435456);
            assert_eq!(shape.plan_output_bytes, 268435456);
            assert_eq!(shape.line(), format!("opgpu phase=native_texture_budget check={check:?} surface_bytes=67108864 snapshot_bytes=67108864 width=4096 height=4096 levels=1 data_format=10 num_format=0 expanded_bytes=268435456 plan_output_bytes=268435456 limit_bytes=67108864"));
        }
        assert_eq!(
            BudgetShape::new(&atlas, compact, BudgetCheck::ExpandedBytes).plan_output_bytes,
            MAX_NATIVE_TEXTURE_BYTES
        );
        words[2] = 4095 | 8191 << 14;
        let oversized = Resource::new(&words).unwrap();
        assert_eq!(
            cache
                .get_imported(&maps, &pages, 1, &oversized, compact, None)
                .unwrap_err(),
            NativeReason::TextureBudget
        );
        let shape = BudgetShape::new(&oversized, compact, BudgetCheck::SurfaceBytes);
        assert_eq!(shape.surface_bytes, 134217728);
        assert_eq!(shape.plan_output_bytes, 134217728);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn compact_and_expanded_views_have_separate_immutable_cache_entries() {
        let (maps, pages, r) = setup();
        let compact = opgpu_vulkan::texture_format(8, 4, 4).unwrap();
        let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
        let mut cache = Cache::default();
        let a = cache.get(&maps, &pages, 1, &r, compact).unwrap();
        let b = cache.get(&maps, &pages, 1, &r, expanded).unwrap();
        assert_ne!(a.id, b.id);
        assert_ne!(a.allocation, b.allocation);
        assert_eq!(a.pixels.len(), 64 * 64 * 4);
        assert_eq!(b.pixels.len(), 64 * 64 * 16);
        assert_eq!(&a.pixels[..4], &[17; 4]);
        assert_eq!(&b.pixels[..4], &(17f32 / 255.).to_le_bytes());
        assert_eq!(cache.get(&maps, &pages, 1, &r, compact).unwrap().id, a.id);
        assert_eq!(cache.get(&maps, &pages, 1, &r, expanded).unwrap().id, b.id);
    }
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
    pub(super) fn setup() -> (Mappings, PageImages, Resource) {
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
    #[test]
    fn native_producer_plan_keeps_raw_conversion_and_upload_fallbacks() {
        let (maps, pages, resource) = setup();
        let p = Program::build(
            &[0xf0800f00, 0x00000400, 0xbf810000],
            opgpu_gcn::cfg::Kind::Shader,
        )
        .unwrap();
        let images = BTreeMap::from([(
            0,
            Bindings {
                resources: vec![resource],
                samplers: vec![opgpu_gcn_spirv::image::Sampler::new([2 | 2 << 3, 0, 0, 0]).unwrap()],
            },
        )]);
        let raw_format = opgpu_vulkan::texture_format(8, 4, 4).unwrap();
        let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
        let mut cache = Cache::default();
        let make_native = |r: &Resource, format| {
            if format != raw_format {
                return None;
            }
            // The producer/mapping and Vk layout proofs are tested separately.
            let mut data = gpu_texture_data(r, format, &[], None).unwrap();
            Arc::make_mut(&mut data).tiled.as_mut().unwrap().native = true;
            Some(data)
        };
        let (routes, bindings, _) = cache.plan_resident_with_reasons(
            &images,
            &p,
            &maps,
            &pages,
            1,
            |_, _, _, _| true,
            None,
            make_native,
        );
        assert_eq!(routes[&(0, 0, 0)].1, SampleType::Raw);
        assert!(bindings[0].sampler.integer);
        assert!(bindings[0].data.tiled.as_ref().unwrap().native);
        assert!(bindings[0].data.pixels.is_empty());
        assert_eq!(cache.stats.bytes_detiled, 0);
        // Missing/stale/mismatched native producer falls through to the exact
        // existing expanded upload, with the original format and sample type.
        for raw_supported in [true, false] {
            let (_, fallback, _) = cache.plan_resident_with_reasons(
                &images,
                &p,
                &maps,
                &pages,
                1,
                |f, _, _, _| raw_supported || f != raw_format,
                None,
                |_, _| None,
            );
            assert_eq!(fallback[0].data.format, expanded);
            assert!(!fallback[0].data.pixels.is_empty());
            assert!(!fallback[0].data.tiled.as_ref().is_some_and(|t| t.native));
        }
        // Lack of raw sampled-format support must not request a native view.
        let (_, fallback, _) = cache.plan_resident_with_reasons(
            &images,
            &p,
            &maps,
            &pages,
            1,
            |f, _, _, _| f != raw_format,
            None,
            |r, f| {
                assert_ne!(f, raw_format);
                make_native(r, f)
            },
        );
        assert_eq!(fallback[0].data.format, expanded);
    }
}

#[cfg(test)]
#[path = "native_texture_write_tracker_tests.rs"]
mod write_tracker_tests;

#[cfg(test)]
#[path = "native_texture_demotion_tests.rs"]
mod demotion_tests;

#[path = "native_textures_host.rs"]
mod host;
