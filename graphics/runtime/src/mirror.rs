// SPDX-License-Identifier: BSD-2-Clause
//! Read-only shader VA mirror. Translation metadata follows MAP authority;
//! per-draw residency uses stable copy slots without changing the shader ABI.
use crate::{
    draw::{skip, DrawError},
    Backing, Mappings, GPU_READ,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) const PAGE: usize = 4096;
const TAIL: usize = 16384;
pub(crate) const ROOT_BYTES: usize = 262144;
// The second half of each L2 holds pointers to exact byte-coverage masks.
pub(crate) const COVERAGE_OFFSET: usize = 131072;
pub(crate) const L2_BYTES: usize = 262144;
pub(crate) const MIRROR_BUDGET: usize = 256 * 1024 * 1024;
pub(crate) const METADATA_BUDGET: usize = 64 * 1024 * 1024;
pub(crate) const LAUNCH_BUDGET: usize = 16 * 1024 * 1024;
// Bound both the CPU catalogue and shader metadata, independently of copies.
const MAX_CATALOGUE_PAGES: usize = 1 << 20;
const MASK_BYTES: usize = PAGE / 8;
#[path = "mirror_import_index.rs"]
mod import_index;
use import_index::{ImportedRangeIndex, ImportedSelection, INDEX_BUDGET};
#[cfg(test)]
#[path = "mirror_selection_tests.rs"]
mod selection_tests;
pub(crate) const DEFERRED_HEAP_BYTES: usize = MIRROR_BUDGET + METADATA_BUDGET + LAUNCH_BUDGET;

pub(crate) fn heap_size(
    extent: usize,
    launch_bytes: usize,
    defer: bool,
) -> Result<usize, DrawError> {
    if launch_bytes > LAUNCH_BUDGET || extent > DEFERRED_HEAP_BYTES {
        return skip("skipped_shader_mirror_launch_budget");
    }
    Ok(if defer { DEFERRED_HEAP_BYTES } else { extent })
}

#[derive(Clone, Copy, Default, Debug)]
pub struct MirrorStats {
    /// Additional diagnostics only; never used to decide freshness.
    pub profile_comparisons: bool,
    pub compared_pieces: u64,
    pub generation_reused_pieces: u64,
    pub imported_checked_pieces: u64,
    /// Logical imported pieces certified by the bounded range index. This
    /// certifies only address layout, never a clean guest-memory generation.
    pub layout_reused_pieces: u64,
    /// Actual fallback iterations, separate from logical selection counters.
    pub residency_walk_pages: u64,
    pub refresh_walk_pieces: u64,
    pub certification_hits: u64,
    pub certification_misses: u64,
    pub certification_miss_index_unavailable: u64,
    /// At least one selected page is copied or not yet resident.
    pub certification_miss_not_imported: u64,
    pub index_authority_resets: u64,
    /// Gauge for the most recent bounded certification attempt.
    pub last_normalized_ranges: usize,
    /// Translation metadata rebuilds, never ordinary residency changes.
    pub rebuilds: u64,
    pub rebuild_missing: u64,
    pub rebuild_ctx: u64,
    pub rebuild_maps: u64,
    pub rebuild_layout: u64,
    pub refreshed_bytes: u64,
    pub reused_bytes: u64,
    pub checked_pieces: u64,
    pub changed_pieces: u64,
    pub changed_entering: u64,
    pub changed_revalidated: u64,
    pub bounded_draws: u64,
    pub wide_draws: u64,
    pub imported_bytes: u64,
    pub residency_checked_pages: u64,
    pub residency_entered_pages: u64,
    pub residency_left_pages: u64,
    /// Storage for the most recently admitted draw.
    pub metadata_bytes: u64,
    pub copied_payload_bytes: u64,
    pub launch_bytes: u64,
}
#[derive(Clone)]
struct Piece {
    id: u32,
    off: u64,
    va: u64,
    // CPU payload offset for copies; page-relative offset for imports.
    offset: usize,
    len: usize,
    version: Option<u64>,
    loaded: bool,
}
struct PageInfo {
    va: u64,
    entry: usize,
    mask: Option<usize>,
}
#[derive(Clone)]
struct ResidentPage {
    slot: Option<usize>,
    pieces: Vec<Piece>,
    last_used: u64,
}
/// Free extents are indexed by address and size. A run uses an adjacent
/// neighbour's slot when possible, otherwise the smallest fitting extent.
#[derive(Clone)]
struct CopySlots {
    limit: usize,
    high_water: usize,
    free: BTreeMap<usize, usize>,
    sizes: BTreeSet<(usize, usize)>,
}
impl CopySlots {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            high_water: 0,
            free: [(0, limit)].into(),
            sizes: [(limit, 0)].into(),
        }
    }
    fn remove_free(&mut self, at: usize) -> usize {
        let len = self.free.remove(&at).unwrap();
        self.sizes.remove(&(len, at));
        len
    }
    fn insert_free(&mut self, at: usize, len: usize) {
        if len != 0 {
            self.free.insert(at, len);
            self.sizes.insert((len, at));
        }
    }
    fn available(&self, at: usize, len: usize) -> bool {
        self.free
            .range(..=at)
            .next_back()
            .is_some_and(|(&lo, &n)| at + len <= lo + n)
    }
    fn claim(&mut self, at: usize, len: usize) {
        let (&lo, &n) = self.free.range(..=at).next_back().unwrap();
        assert!(at + len <= lo + n);
        self.remove_free(lo);
        self.insert_free(lo, at - lo);
        self.insert_free(at + len, lo + n - at - len);
        self.high_water = self.high_water.max(at + len);
    }
    fn release(&mut self, mut at: usize, mut len: usize) {
        if let Some((&lo, &n)) = self
            .free
            .range(..at)
            .next_back()
            .filter(|(lo, n)| **lo + **n == at)
        {
            self.remove_free(lo);
            at = lo;
            len += n;
        }
        if let Some(n) = self.free.get(&(at + len)).copied() {
            self.remove_free(at + len);
            len += n;
        }
        self.insert_free(at, len);
    }
    fn allocate(&mut self, len: usize, preferred: Option<usize>) -> Vec<usize> {
        if let Some(at) = preferred.filter(|&at| self.available(at, len)) {
            self.claim(at, len);
            return (at..at + len).collect();
        }
        if let Some(&(n, at)) = self.sizes.range((len, 0)..).next() {
            debug_assert!(n >= len);
            self.claim(at, len);
            return (at..at + len).collect();
        }
        // Fragmentation cannot refuse an admitted draw: use ordered extents
        // when no single free run is large enough. Existing slots never move.
        let mut slots = Vec::with_capacity(len);
        while slots.len() < len {
            let (&at, &n) = self.free.first_key_value().unwrap();
            let n = n.min(len - slots.len());
            self.claim(at, n);
            slots.extend(at..at + n);
        }
        slots
    }
}

type Span = (u64, u64, usize, Option<u64>);
type SharedLayout = Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>>;
/// Host mirrors for the two most recent drawing contexts, oldest first.
/// Device heaps follow these exact retention slots (draw.rs).
#[derive(Default)]
pub(crate) struct Cache {
    entries: Vec<(u32, Option<Mirror>)>,
}
impl Cache {
    pub fn contexts(&self) -> Vec<u32> {
        self.entries.iter().map(|e| e.0).collect()
    }

    pub fn refresh_cached(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        if self.entries.iter().any(|&(id, _)| id == ctx) {
            return Mirror::refresh_cached(self.entry(ctx), maps, backing, ctx, ranges, stats, gpu);
        }
        // Admit a new context before evicting a coherent retained mirror.
        let mut mirror = None;
        let changed = Mirror::refresh_cached(&mut mirror, maps, backing, ctx, ranges, stats, gpu)?;
        *self.entry(ctx) = mirror;
        Ok(changed)
    }

    pub fn entry(&mut self, ctx: u32) -> &mut Option<Mirror> {
        if let Some(at) = self.entries.iter().position(|&(id, _)| id == ctx) {
            let entry = self.entries.remove(at);
            self.entries.push(entry);
        } else {
            if self.entries.len() == 2 {
                self.entries.remove(0);
            }
            self.entries.push((ctx, None));
        }
        &mut self.entries.last_mut().unwrap().1
    }

    pub fn remove(&mut self, ctx: u32) {
        self.entries.retain(|&(id, _)| id != ctx);
    }
}
struct ResidencyPlan {
    entering: Vec<(u64, Option<u64>, Vec<Piece>)>,
    needed_copies: BTreeSet<u64>,
    wide: bool,
    certified: Option<ImportedSelection>,
    // One pin per import window the probe returned addresses in.
    pins: Vec<opgpu_vulkan::ImportPin>,
}
pub(crate) struct BufferTable {
    bases: [Option<u64>; crate::buffer_ranges::SLOTS],
    aliases: Vec<(u64, u64)>,
    pub words: [u32; crate::buffer_ranges::TABLE_WORDS],
    pub bytes: Arc<[u8]>,
}

pub(crate) struct Mirror {
    ctx: u32,
    maps: Arc<Vec<crate::Map>>,
    pages: Vec<PageInfo>,
    residents: BTreeMap<u64, ResidentPage>,
    selected: Vec<u64>,
    wide_imports_complete: bool,
    known_copies: BTreeSet<u64>,
    slots: CopySlots,
    lru: BTreeSet<(u64, u64)>,
    epoch: u64,
    data_start: usize,
    copy_pieces: BTreeSet<(u64, usize)>,
    spans: BTreeMap<u64, Span>,
    // Exact keys only; scoped to this mirror's MAP authority and span layout.
    buffer_tables: Vec<BufferTable>,
    pub metadata_bytes: usize,
    pub copied_bytes: usize,
    by_backing: BTreeMap<(u32, u64), BTreeSet<(u64, usize)>>,
    revision: Option<u64>,
    readable: u64,
    imported_readable: u64,
    imported_pieces: u64,
    base: Option<u64>,
    pub bytes: Vec<u8>,
    // Only immutable root and coverage fixups. Resident copy entries are
    // relocated through their slots; imports always retain absolute BDAs.
    pub addresses: Vec<(usize, usize)>,
    imported: BTreeMap<usize, (u64, u64)>,
    // Every import window an `imported` entry (and so a span, buffer table or
    // uploaded table word) points into, by window base address, with its
    // page count. The device never releases a pinned window.
    import_windows: BTreeMap<u64, (opgpu_vulkan::ImportPin, usize)>,
    shared_layout: SharedLayout,
    // Scoped to immutable MAP identity, context and exact shared layout.
    import_index: Option<ImportedRangeIndex>,
    normalized_ranges: Vec<(u64, u64)>,
}
impl Mirror {
    /// The current selected pages are direct GPU readers of guest backing.
    /// Copied pages need host completion before consuming an earlier output.
    pub(crate) fn imports_cover(&self, ranges: &[(u64, u64)]) -> bool {
        if let Some(index) = &self.import_index {
            return ranges.iter().all(|&(lo, hi)| {
                let first_page = lo / PAGE as u64;
                let end_page = hi.div_ceil(PAGE as u64);
                if first_page >= end_page {
                    return true;
                }
                let first = self
                    .pages
                    .partition_point(|p| p.va / (PAGE as u64) < first_page);
                let Some(end) = usize::try_from(end_page - first_page)
                    .ok()
                    .and_then(|n| first.checked_add(n))
                    .filter(|&end| end <= self.pages.len())
                else {
                    return false;
                };
                // Counting imported readable pieces alone would skip holes.
                // Exact page endpoints plus catalogue cardinality prove there
                // are no omitted pages before using the residency rank proof.
                self.pages[first].va / PAGE as u64 == first_page
                    && self.pages[end - 1].va / PAGE as u64 == end_page - 1
                    && index.covers_pages(first, end)
            });
        }
        ranges.iter().all(|&(lo, hi)| {
            (lo / PAGE as u64..hi.div_ceil(PAGE as u64))
                .all(|page| self.imported.contains_key(&((page * PAGE as u64) as usize)))
        })
    }
    /// Host offsets, with an exclusive limit for aligned four-byte accesses.
    /// A zero limit means unresolved. The actual GPU VA is always rechecked;
    /// hints derived from conditional/dynamic descriptors cannot grant access.
    pub fn cached_buffer_table(
        &mut self,
        bases: &[Option<u64>; crate::buffer_ranges::SLOTS],
        aliases: &[(u64, u64)],
    ) -> (&BufferTable, bool) {
        if let Some(at) = self
            .buffer_tables
            .iter()
            .position(|t| t.bases == *bases && t.aliases == aliases)
        {
            return (&self.buffer_tables[at], true);
        }
        let words = self.buffer_table(bases, aliases);
        // Bounded per mirror, independent of title or draw count.
        if self.buffer_tables.len() == 8 {
            self.buffer_tables.remove(0);
        }
        self.buffer_tables.push(BufferTable {
            bases: *bases,
            aliases: aliases.to_vec(),
            bytes: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            words,
        });
        (self.buffer_tables.last().unwrap(), false)
    }

    pub fn buffer_table(
        &self,
        bases: &[Option<u64>; crate::buffer_ranges::SLOTS],
        aliases: &[(u64, u64)],
    ) -> [u32; crate::buffer_ranges::TABLE_WORDS] {
        let mut words = [0; crate::buffer_ranges::TABLE_WORDS];
        for (out, base) in words.chunks_exact_mut(6).zip(bases) {
            let range = base.and_then(|base| {
                self.spans
                    .range(..=base)
                    .next_back()
                    .map(|(_, span)| span)
                    .filter(|s| base < s.1)
            });
            let range = range.and_then(|&(mut lo, mut hi, mut offset, mut imported)| {
                let base = base.unwrap();
                let original = lo;
                for &(a, b) in aliases {
                    if a >= hi || b <= lo {
                        continue;
                    }
                    if b <= base {
                        lo = lo.max(b);
                    } else if a > base {
                        hi = hi.min(a);
                    } else {
                        return None;
                    }
                }
                offset += (lo - original) as usize;
                imported = imported.map(|address| address + lo - original);
                (hi <= 1u64 << 40).then_some((lo, hi, offset, imported))
            });
            let values = if let Some((lo, hi, offset, imported)) = range {
                // The shader adds the root heap address. Wrapping subtraction
                // retains that ABI for imported, absolute device addresses.
                let value = imported.map_or(offset as u64, |address| {
                    address.wrapping_sub(self.base.unwrap_or(0))
                });
                [lo, (hi - lo).saturating_sub(3), value]
            } else {
                [0; 3]
            };
            for (pair, value) in out.chunks_exact_mut(2).zip(values) {
                pair.copy_from_slice(&[value as u32, (value >> 32) as u32]);
            }
        }
        words
    }
    #[cfg(test)]
    pub fn refresh(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        stats: &mut MirrorStats,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        self.refresh_ranges(maps, backing, ctx, None, stats)
    }
    #[cfg(test)]
    pub fn refresh_ranges(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        self.refresh_imported(maps, backing, ctx, ranges, stats, None)
    }

    /// Admission failures leave the last coherent cache available. Other faults
    /// may follow partial CPU refreshes and therefore discard the GPU baseline.
    pub fn refresh_cached(
        cache: &mut Option<Self>,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        if let Some(mirror) = cache {
            let result = mirror.refresh_imported(maps, backing, ctx, ranges, stats, gpu);
            if result.as_ref().is_err_and(|error| {
                !matches!(
                    error,
                    DrawError::Skip(
                        "skipped_shader_mirror_budget" | "skipped_shader_mirror_metadata_budget"
                    )
                )
            }) {
                *cache = None;
            }
            result
        } else {
            let mut mirror = Self::layout_metadata(maps, ctx)?;
            mirror.shared_layout = gpu.and_then(|_| backing.shared_regions());
            mirror.record_missing_shared_layout(gpu);
            let normalized = ranges.map(normalized);
            let ranges = normalized.as_deref();
            let plan = mirror.plan_imported(backing, ranges, gpu, stats)?;
            let certified = plan.certified;
            mirror.commit_residency(plan, stats);
            mirror.refresh_selected(backing, ranges, certified, stats)?;
            mirror.normalized_ranges = normalized.unwrap_or_default();
            let changed = vec![(0, mirror.bytes.len())];
            *cache = Some(mirror);
            stats.rebuilds += 1;
            stats.rebuild_missing += 1;
            Ok(changed)
        }
    }

    pub fn refresh_imported(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let shared_layout = gpu.and_then(|_| backing.shared_regions());
        self.refresh_layout(maps, backing, ctx, ranges, stats, (gpu, shared_layout))
    }

    fn refresh_layout(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
        import: (Option<&opgpu_vulkan::Vk>, SharedLayout),
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let mut scratch = std::mem::take(&mut self.normalized_ranges);
        if let Some(ranges) = ranges {
            normalize_into(ranges, &mut scratch);
        }
        let result = self.refresh_layout_normalized(
            maps,
            backing,
            ctx,
            ranges.map(|_| scratch.as_slice()),
            stats,
            import,
        );
        self.normalized_ranges = scratch;
        result
    }

    fn refresh_layout_normalized(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
        import: (Option<&opgpu_vulkan::Vk>, SharedLayout),
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let (gpu, shared_layout) = import;
        let entries = maps.shared_entries(ctx)?;
        let authority_changed = self.ctx != ctx
            || !Arc::ptr_eq(&self.maps, &entries)
            || !same_shared_layout(&self.shared_layout, &shared_layout);
        if authority_changed {
            stats.index_authority_resets += 1;
        }
        let rebuild_reason = if self.ctx != ctx {
            Some("ctx")
        } else if !Arc::ptr_eq(&self.maps, &entries) && self.maps != entries {
            Some("maps")
        } else if !same_shared_layout(&self.shared_layout, &shared_layout) {
            Some("layout")
        } else {
            None
        };
        if let Some(reason) = rebuild_reason {
            let mut next = Self::layout_metadata(maps, ctx)?;
            next.shared_layout = shared_layout;
            if self.ctx == ctx && same_shared_layout(&self.shared_layout, &next.shared_layout) {
                next.inherit_residents(self);
            }
            // Finish admission before taking the coherent payload/baseline.
            let plan = next.plan_imported(backing, ranges, gpu, stats)?;
            let certified = plan.certified;
            if let Some(base) = self.base {
                next.relocate(base);
            }
            let metadata_end = self
                .metadata_bytes
                .max(next.metadata_bytes)
                .next_multiple_of(TAIL);
            let mut metadata = std::mem::take(&mut next.bytes);
            metadata.resize(metadata_end, 0);
            let valid = self.bytes.len() - TAIL;
            let old_tail = valid;
            let mut changed = Vec::new();
            for (i, bytes) in metadata.chunks(PAGE).enumerate() {
                let at = i * PAGE;
                // Metadata is canonical, including nonresident sentinels. One
                // span per changed page bounds uploads while avoiding unchanged
                // prefixes/suffixes on small permission or pointer updates.
                if at + bytes.len() > valid {
                    changed.push((at, bytes.len()));
                } else if self.bytes.get(at..at + bytes.len()) != Some(bytes) {
                    let mut words = bytes
                        .chunks_exact(4)
                        .zip(self.bytes[at..at + bytes.len()].chunks_exact(4));
                    let first = words.clone().position(|(new, old)| new != old).unwrap();
                    let last = words.rposition(|(new, old)| new != old).unwrap();
                    changed.push((at + first * 4, (last - first + 1) * 4));
                }
            }
            // The copy arena's offsets never depend on table/mask counts. Move
            // the byte vector itself, retaining every trusted payload byte;
            // compare/upload only metadata and actual refresh deltas.
            next.bytes = std::mem::take(&mut self.bytes);
            if next.bytes.len() < metadata_end + TAIL {
                next.bytes.resize(metadata_end + TAIL, 0);
            }
            next.bytes[..metadata_end].copy_from_slice(&metadata);
            changed.push((old_tail, next.bytes.len() - old_tail));
            stats.residency_left_pages += (self.residents.len() - next.residents.len()) as u64;
            changed.extend(next.commit_residency(plan, stats));
            *self = next;
            stats.rebuilds += 1;
            match reason {
                "ctx" => stats.rebuild_ctx += 1,
                "maps" => stats.rebuild_maps += 1,
                "layout" => stats.rebuild_layout += 1,
                _ => unreachable!(),
            }
            changed.extend(self.refresh_selected(backing, ranges, certified, stats)?);
            return Ok(changed);
        }
        // Equal-valued authority replacement can retain exact geometry, but
        // reconstruct counts from committed residents under the new authority.
        if authority_changed {
            if let Some(index) = &mut self.import_index {
                index.clear_residency();
                for &va in self.imported.keys() {
                    let page = self
                        .pages
                        .binary_search_by_key(&(va as u64), |p| p.va)
                        .unwrap();
                    index.update(page, true);
                }
            }
        }
        self.maps = entries;
        let plan = self.plan_imported(backing, ranges, gpu, stats)?;
        let certified = plan.certified;
        let mut changed = self.commit_residency(plan, stats);
        changed.extend(self.refresh_selected(backing, ranges, certified, stats)?);
        Ok(changed)
    }

    fn inherit_residents(&mut self, old: &Self) {
        self.epoch = old.epoch;
        self.slots = CopySlots::new(old.slots.limit);
        for (&va, resident) in &old.residents {
            if self.pages.binary_search_by_key(&va, |p| p.va).is_err() {
                continue;
            }
            let pieces = self.page_pieces(va);
            if !pieces
                .iter()
                .zip(&resident.pieces)
                .all(|(a, b)| (a.id, a.off, a.va, a.len) == (b.id, b.off, b.va, b.len))
                || pieces.len() != resident.pieces.len()
            {
                continue;
            }
            let entry = self.page(va).entry;
            if let Some(slot) = resident.slot {
                self.slots.claim(slot, 1);
                self.known_copies.insert(va);
                self.bytes[entry..entry + 8]
                    .copy_from_slice(&((self.data_start + slot * PAGE) as u64 | 1).to_le_bytes());
            } else {
                let address = old.imported[&(va as usize)].1;
                self.imported.insert(va as usize, (entry as u64, address));
                let pin = window_pin(&old.import_windows, address).cloned();
                self.pin_import_page(address, pin.as_ref());
                self.bytes[entry..entry + 8].copy_from_slice(&(address | 1).to_le_bytes());
            }
            self.add_resident(va, resident.clone());
        }
        self.slots.high_water = old.slots.high_water;
        self.copied_bytes = self.lru.len() * PAGE;
        self.wide_imports_complete =
            self.imported.len() + self.known_copies.len() == self.pages.len();
    }

    #[cfg(test)]
    fn select_imported(
        &mut self,
        backing: &impl Backing,
        ranges: Option<&[(u64, u64)]>,
        gpu: Option<&opgpu_vulkan::Vk>,
        stats: &mut MirrorStats,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let normalized = ranges.map(normalized);
        let plan = self.plan_imported(backing, normalized.as_deref(), gpu, stats)?;
        Ok(self.commit_residency(plan, stats))
    }

    fn plan_imported(
        &self,
        backing: &impl Backing,
        ranges: Option<&[(u64, u64)]>,
        gpu: Option<&opgpu_vulkan::Vk>,
        stats: &mut MirrorStats,
    ) -> Result<ResidencyPlan, DrawError> {
        let gpu = gpu.filter(|_| self.shared_layout.is_some());
        if ranges.is_none()
            && gpu.is_none_or(|gpu| !gpu.supports_host_import())
            && self.pages.len() - self.imported.len() > self.slots.limit
        {
            return skip("skipped_shader_mirror_budget");
        }
        // Pin each window once per plan, never per page: a probed page's
        // address enters this mirror only together with its window's pin.
        let mut pins: Vec<opgpu_vulkan::ImportPin> = Vec::new();
        let mut plan = self.plan_with_probe(
            ranges,
            |id, off, len| {
                let gpu = gpu?;
                if backing.check(id, off, len, false).is_err() {
                    gpu.record_host_import_fallback("shader_backing_hole", len);
                    return None;
                }
                let Some(region) = backing.shared_region(id, off, len) else {
                    gpu.record_host_import_fallback("backing_range_unavailable", len);
                    return None;
                };
                let import = gpu.import_shared(&region)?;
                // The plan carries a pin for every window it returns, even
                // one this mirror holds now: the commit may drop this
                // mirror's last page of that window before adding new ones.
                let held = pins.last().is_some_and(|p| p.contains(import.address()))
                    || pins.iter().any(|p| p.contains(import.address()));
                if !held {
                    pins.push(gpu.pin_import(&import)?);
                }
                Some(import.address())
            },
            |reason, len| {
                if let Some(gpu) = gpu {
                    gpu.record_host_import_fallback(reason, len);
                }
            },
            stats,
        )?;
        plan.pins = pins;
        Ok(plan)
    }

    fn page(&self, va: u64) -> &PageInfo {
        &self.pages[self.pages.binary_search_by_key(&va, |p| p.va).unwrap()]
    }

    fn selected_pages(&self, ranges: Option<&[(u64, u64)]>) -> Vec<u64> {
        let Some(ranges) = ranges else {
            return self.pages.iter().map(|p| p.va).collect();
        };
        let mut selected = Vec::new();
        for &(lo, hi) in ranges {
            let first = self.pages.partition_point(|p| p.va + PAGE as u64 <= lo);
            for page in self.pages[first..].iter().take_while(|p| p.va < hi) {
                if selected.last() == Some(&page.va) {
                    continue;
                }
                // Reads exclusively in a permission hole select no payload.
                let covered = page.mask.is_none_or(|mask| {
                    let low = lo.saturating_sub(page.va).min(PAGE as u64) as usize;
                    let high = (hi - page.va).min(PAGE as u64) as usize;
                    (low..high).any(|byte| self.bytes[mask + byte / 8] & (1 << (byte % 8)) != 0)
                });
                if covered {
                    selected.push(page.va);
                }
            }
        }
        selected
    }

    fn page_pieces(&self, va: u64) -> Vec<Piece> {
        let first = self.maps.partition_point(|m| m.va + m.size <= va);
        self.maps[first..]
            .iter()
            .take_while(|m| m.va < va + PAGE as u64)
            .filter(|m| m.attr & GPU_READ != 0)
            .map(|m| {
                let lo = m.va.max(va);
                let hi = (m.va + m.size).min(va + PAGE as u64);
                Piece {
                    id: m.backing,
                    off: m.backing_offset + lo - m.va,
                    va: lo,
                    offset: (lo - va) as usize,
                    len: (hi - lo) as usize,
                    version: None,
                    loaded: false,
                }
            })
            .collect()
    }

    fn plan_with_probe(
        &self,
        ranges: Option<&[(u64, u64)]>,
        mut probe: impl FnMut(u32, u64, usize) -> Option<u64>,
        mut fallback: impl FnMut(&'static str, usize),
        stats: &mut MirrorStats,
    ) -> Result<ResidencyPlan, DrawError> {
        if let Some(ranges) = ranges {
            stats.last_normalized_ranges = ranges.len();
            if let Some(selection) = self.import_selection(ranges) {
                stats.certification_hits += 1;
                // Retain logical counter semantics while avoiding catalogue and
                // resident-tree walks. commit_residency still clears old copy pins.
                stats.residency_checked_pages += selection.pages;
                return Ok(ResidencyPlan {
                    entering: Vec::new(),
                    needed_copies: BTreeSet::new(),
                    wide: false,
                    certified: Some(selection),
                    pins: Vec::new(),
                });
            }
            stats.certification_misses += 1;
            if self.import_index.is_none() {
                stats.certification_miss_index_unavailable += 1;
            } else {
                stats.certification_miss_not_imported += 1;
            }
        }
        if ranges.is_none() && self.known_copies.len() > self.slots.limit {
            return skip("skipped_shader_mirror_budget");
        }
        let selected = if ranges.is_none() && self.wide_imports_complete {
            // Imported pages never leave residency. Only copies need selection,
            // pinning or freshness work after the first complete wide probe.
            self.known_copies.iter().copied().collect()
        } else {
            self.selected_pages(ranges)
        };
        stats.residency_checked_pages += selected.len() as u64;
        stats.residency_walk_pages += selected.len() as u64;
        let mut entering = Vec::new();
        let mut needed_copies = BTreeSet::new();
        for va in selected {
            if let Some(resident) = self.residents.get(&va) {
                if resident.slot.is_some() {
                    needed_copies.insert(va);
                }
            } else {
                let pieces = self.page_pieces(va);
                let mut physical = None;
                let mut compatible = !self.known_copies.contains(&va);
                if compatible {
                    for p in &pieces {
                        if let Some(address) = probe(p.id, p.off, p.len) {
                            let base = address.checked_sub(p.offset as u64);
                            if base.is_none_or(|b| b % PAGE as u64 != 0) {
                                compatible = false;
                                fallback("shader_frame_alignment", p.len);
                            }
                            if physical.is_some_and(|old| Some(old) != base) {
                                compatible = false;
                                fallback("shader_page_fragments", p.len);
                            }
                            physical = base;
                        } else {
                            compatible = false;
                        }
                    }
                }
                let address = if compatible { physical } else { None };
                if address.is_none() {
                    needed_copies.insert(va);
                }
                entering.push((va, address, pieces));
            }
            if needed_copies.len() > self.slots.limit {
                return skip("skipped_shader_mirror_budget");
            }
        }
        Ok(ResidencyPlan {
            entering,
            needed_copies,
            wide: ranges.is_none(),
            certified: None,
            pins: Vec::new(),
        })
    }

    #[cfg(test)]
    fn select_with_probe(
        &mut self,
        ranges: Option<&[(u64, u64)]>,
        probe: impl FnMut(u32, u64, usize) -> Option<u64>,
        fallback: impl FnMut(&'static str, usize),
        stats: &mut MirrorStats,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let normalized = ranges.map(normalized);
        let plan = self.plan_with_probe(normalized.as_deref(), probe, fallback, stats)?;
        Ok(self.commit_residency(plan, stats))
    }

    fn commit_residency(
        &mut self,
        plan: ResidencyPlan,
        stats: &mut MirrorStats,
    ) -> Vec<(usize, usize)> {
        if plan.entering.is_empty() && self.selected.iter().eq(plan.needed_copies.iter()) {
            // These pages are already newer than every inactive LRU entry;
            // another use of the identical set cannot change victim ordering.
            self.wide_imports_complete |=
                plan.wide || self.imported.len() + self.known_copies.len() == self.pages.len();
            return Vec::new();
        }
        let mut changed = Vec::new();
        let new_copies = plan
            .entering
            .iter()
            .filter(|(_, address, _)| address.is_none())
            .count();
        let excess = (self.lru.len() + new_copies).saturating_sub(self.slots.limit);
        let victims: Vec<_> = self
            .lru
            .iter()
            .filter(|(_, va)| !plan.needed_copies.contains(va))
            .take(excess)
            .map(|&(_, va)| va)
            .collect();
        assert_eq!(victims.len(), excess);
        for va in victims {
            self.remove_resident(va);
            let entry = self.page(va).entry;
            self.bytes[entry..entry + 8].copy_from_slice(&1u64.to_le_bytes());
            changed.push((entry, 8));
            stats.residency_left_pages += 1;
        }
        let mut assignments = BTreeMap::new();
        let copy_vas: Vec<_> = plan
            .entering
            .iter()
            .filter(|(_, address, _)| address.is_none())
            .map(|p| p.0)
            .collect();
        let mut start = 0;
        while start < copy_vas.len() {
            let mut end = start + 1;
            while end < copy_vas.len() && copy_vas[end] == copy_vas[end - 1] + PAGE as u64 {
                end += 1;
            }
            let preferred = copy_vas[start]
                .checked_sub(PAGE as u64)
                .and_then(|va| self.residents.get(&va))
                .and_then(|p| p.slot)
                .map(|s| s + 1)
                .filter(|&at| self.slots.available(at, end - start))
                .or_else(|| {
                    self.residents
                        .get(&(copy_vas[end - 1] + PAGE as u64))
                        .and_then(|p| p.slot)
                        .and_then(|s| s.checked_sub(end - start))
                        .filter(|&at| self.slots.available(at, end - start))
                });
            for (&va, slot) in copy_vas[start..end]
                .iter()
                .zip(self.slots.allocate(end - start, preferred))
            {
                assignments.insert(va, slot);
            }
            start = end;
        }
        let old_tail = self.bytes.len() - TAIL;
        if self.slots.high_water != 0 {
            let size =
                (self.data_start + self.slots.high_water * PAGE).next_multiple_of(TAIL) + TAIL;
            if size > self.bytes.len() {
                self.bytes.resize(size, 0);
            }
        }
        self.epoch += 1;
        let entering_count = plan.entering.len();
        for (va, address, mut pieces) in plan.entering {
            let entry = self.page(va).entry;
            let slot = if let Some(address) = address {
                self.imported.insert(va as usize, (entry as u64, address));
                let pin = plan.pins.iter().find(|p| p.contains(address));
                self.pin_import_page(address, pin);
                self.bytes[entry..entry + 8].copy_from_slice(&(address | 1).to_le_bytes());
                None
            } else {
                let slot = assignments[&va];
                let offset = self.data_start + slot * PAGE;
                self.bytes[offset..offset + PAGE].fill(0);
                for p in &mut pieces {
                    p.offset += offset;
                }
                let frame = self.base.unwrap_or(0) + offset as u64 + 1;
                self.bytes[entry..entry + 8].copy_from_slice(&frame.to_le_bytes());
                self.known_copies.insert(va);
                changed.push((offset, PAGE));
                Some(slot)
            };
            changed.push((entry, 8));
            self.add_resident(
                va,
                ResidentPage {
                    slot,
                    pieces,
                    last_used: self.epoch,
                },
            );
        }
        for &va in &plan.needed_copies {
            let resident = self.residents.get_mut(&va).unwrap();
            self.lru.remove(&(resident.last_used, va));
            resident.last_used = self.epoch;
            self.lru.insert((resident.last_used, va));
        }
        if self.bytes.len() - TAIL > old_tail {
            changed.push((old_tail, self.bytes.len() - old_tail));
        }
        stats.residency_entered_pages += entering_count as u64;
        self.copied_bytes = self.lru.len() * PAGE;
        let selected = plan.needed_copies.into_iter().collect::<Vec<_>>();
        if selected != self.selected {
            self.selected = selected;
        }
        self.wide_imports_complete |=
            plan.wide || self.imported.len() + self.known_copies.len() == self.pages.len();
        // An unselected cached page may be stale, so only a full refresh can
        // certify a global revision. Retaining piece versions is independent.
        if entering_count != 0 || excess != 0 {
            self.revision = None;
        }
        changed
    }

    fn spans_contiguous(a: &Span, b: &Span) -> bool {
        a.1 == b.0
            && match (a.3, b.3) {
                (Some(x), Some(y)) => x + a.1 - a.0 == y,
                (None, None) => a.2 + (a.1 - a.0) as usize == b.2,
                _ => false,
            }
    }
    fn insert_span(&mut self, mut span: Span) {
        self.buffer_tables.clear();
        if let Some((&lo, previous)) = self
            .spans
            .range(..span.0)
            .next_back()
            .filter(|(_, previous)| Self::spans_contiguous(previous, &span))
        {
            let previous = *previous;
            self.spans.remove(&lo);
            span = (previous.0, span.1, previous.2, previous.3);
        }
        if let Some((&lo, next)) = self
            .spans
            .range(span.0..)
            .next()
            .filter(|(_, next)| Self::spans_contiguous(&span, next))
        {
            span.1 = next.1;
            self.spans.remove(&lo);
        }
        self.spans.insert(span.0, span);
    }
    fn remove_spans(&mut self, lo: u64, hi: u64) {
        self.buffer_tables.clear();
        let first = self
            .spans
            .range(..=lo)
            .next_back()
            .map_or(lo, |(&at, _)| at);
        let keys: Vec<_> = self
            .spans
            .range(first..hi)
            .filter(|(_, span)| span.1 > lo)
            .map(|(&at, _)| at)
            .collect();
        for at in keys {
            let span = self.spans.remove(&at).unwrap();
            if span.0 < lo {
                self.spans.insert(span.0, (span.0, lo, span.2, span.3));
            }
            if span.1 > hi {
                let delta = hi - span.0;
                self.spans.insert(
                    hi,
                    (
                        hi,
                        span.1,
                        span.2 + delta as usize,
                        span.3.map(|a| a + delta),
                    ),
                );
            }
        }
    }
    /// Count one imported page against its window, taking `pin` if this
    /// mirror does not hold the window yet. Fixture probes without a device
    /// have no pins and nothing to keep alive.
    fn pin_import_page(&mut self, address: u64, pin: Option<&opgpu_vulkan::ImportPin>) {
        if let Some(base) = window_pin(&self.import_windows, address).map(|p| p.address()) {
            self.import_windows.get_mut(&base).unwrap().1 += 1;
        } else if let Some(pin) = pin.filter(|p| p.contains(address)) {
            self.import_windows.insert(pin.address(), (pin.clone(), 1));
        }
    }
    fn unpin_import_page(&mut self, address: u64) {
        let Some(base) = window_pin(&self.import_windows, address).map(|p| p.address()) else {
            return;
        };
        let count = &mut self.import_windows.get_mut(&base).unwrap().1;
        *count -= 1;
        if *count == 0 {
            self.import_windows.remove(&base);
        }
    }
    #[cfg(test)]
    pub(crate) fn pinned_import_windows(&self) -> Vec<(u64, usize)> {
        self.import_windows
            .values()
            .map(|(p, n)| (p.window(), *n))
            .collect()
    }
    fn add_resident(&mut self, va: u64, resident: ResidentPage) {
        let imported = self.imported.get(&(va as usize)).map(|p| p.1);
        if imported.is_some() {
            let page = self.pages.binary_search_by_key(&va, |p| p.va).unwrap();
            if let Some(index) = &mut self.import_index {
                index.update(page, true);
            }
        }
        for (index, p) in resident.pieces.iter().enumerate() {
            self.readable += p.len as u64;
            if imported.is_some() {
                self.imported_readable += p.len as u64;
                self.imported_pieces += 1;
            } else {
                self.copy_pieces.insert((va, index));
                for page in p.off / PAGE as u64..(p.off + p.len as u64).div_ceil(PAGE as u64) {
                    self.by_backing
                        .entry((p.id, page))
                        .or_default()
                        .insert((va, index));
                }
            }
            self.insert_span((
                p.va,
                p.va + p.len as u64,
                p.offset,
                imported.map(|a| a + p.va - va),
            ));
        }
        if resident.slot.is_some() {
            self.lru.insert((resident.last_used, va));
        }
        self.residents.insert(va, resident);
    }
    fn remove_resident(&mut self, va: u64) {
        let resident = self.residents.remove(&va).unwrap();
        let imported = self.imported.remove(&(va as usize));
        if let Some((_, address)) = imported {
            self.unpin_import_page(address);
        }
        let imported = imported.is_some();
        if imported {
            let page = self.pages.binary_search_by_key(&va, |p| p.va).unwrap();
            if let Some(index) = &mut self.import_index {
                index.update(page, false);
            }
            self.wide_imports_complete = false;
        }
        self.remove_spans(va, va + PAGE as u64);
        for (index, p) in resident.pieces.iter().enumerate() {
            self.readable -= p.len as u64;
            if imported {
                self.imported_readable -= p.len as u64;
                self.imported_pieces -= 1;
            } else {
                self.copy_pieces.remove(&(va, index));
                for page in p.off / PAGE as u64..(p.off + p.len as u64).div_ceil(PAGE as u64) {
                    let key = (p.id, page);
                    let set = self.by_backing.get_mut(&key).unwrap();
                    set.remove(&(va, index));
                    if set.is_empty() {
                        self.by_backing.remove(&key);
                    }
                }
            }
        }
        if let Some(slot) = resident.slot {
            self.slots.release(slot, 1);
            self.lru.remove(&(resident.last_used, va));
        }
    }

    #[cfg(test)]
    fn refresh_pieces(
        &mut self,
        backing: &impl Backing,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let normalized = ranges.map(normalized);
        let ranges = normalized.as_deref();
        let certified = ranges.and_then(|r| self.import_selection(r));
        self.refresh_selected(backing, ranges, certified, stats)
    }

    fn refresh_selected(
        &mut self,
        backing: &impl Backing,
        ranges: Option<&[(u64, u64)]>,
        certified: Option<ImportedSelection>,
        stats: &mut MirrorStats,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        if let Some(selection) = certified {
            stats.checked_pieces += selection.pieces;
            stats.imported_bytes += selection.bytes;
            stats.layout_reused_pieces += selection.pieces;
            if stats.profile_comparisons {
                stats.imported_checked_pieces += selection.pieces;
            }
            return Ok(Vec::new());
        }
        // Only a full refresh of copied payload consumes the aggregate proof.
        // Imported bytes are read directly by the GPU; bounded copies already
        // query their own generations below. A speculative revision query can
        // otherwise force a tracker roundtrip for an entirely imported submit.
        let revision = if ranges.is_none() && !self.copy_pieces.is_empty() {
            backing.revision()
        } else {
            None
        };
        if ranges.is_none() {
            // Stable imported pages need no CPU walk or generation check.
            stats.imported_bytes += self.imported_readable;
            stats.checked_pieces += self.imported_pieces;
            if stats.profile_comparisons {
                stats.imported_checked_pieces += self.imported_pieces;
            }
            if revision.is_some() && revision == self.revision {
                if stats.profile_comparisons {
                    stats.generation_reused_pieces += self.copy_pieces.len() as u64;
                }
                stats.reused_bytes += self.readable - self.imported_readable;
                return Ok(Vec::new());
            }
        }
        let dirty = if ranges.is_none() && !self.copy_pieces.is_empty() {
            self.revision.and_then(|v| backing.changes_since(v))
        } else {
            None
        };
        let candidates: Vec<(u64, usize)> = if let Some(ranges) = ranges {
            let mut pieces = BTreeSet::new();
            for &(lo, hi) in ranges {
                for (&va, resident) in self.residents.range(lo / PAGE as u64 * PAGE as u64..hi) {
                    for (index, p) in resident.pieces.iter().enumerate() {
                        if p.va + p.len as u64 > lo && p.va < hi {
                            pieces.insert((va, index));
                        }
                    }
                }
            }
            pieces.into_iter().collect()
        } else if let Some(dirty) = dirty {
            let mut pieces = BTreeSet::new();
            for (id, lo, hi) in dirty {
                for (_, selected) in self
                    .by_backing
                    .range((id, lo / PAGE as u64)..(id, hi.div_ceil(PAGE as u64)))
                {
                    pieces.extend(selected.iter().copied());
                }
            }
            pieces.into_iter().collect()
        } else {
            self.copy_pieces.iter().copied().collect()
        };
        stats.refresh_walk_pieces += candidates.len() as u64;
        let mut changed = Vec::new();
        for (va, index) in candidates {
            let piece = &mut self.residents.get_mut(&va).unwrap().pieces[index];
            stats.checked_pieces += 1;
            if self.imported.contains_key(&(va as usize)) {
                if stats.profile_comparisons {
                    stats.imported_checked_pieces += 1;
                }
                stats.imported_bytes += piece.len as u64;
                continue;
            }
            let version = backing
                .generation(piece.id, piece.off, piece.len)
                .map_err(|e| crate::Fault::address(piece.va, piece.len as u64, e))?;
            if piece.loaded && version.is_some() && version == piece.version {
                if stats.profile_comparisons {
                    stats.generation_reused_pieces += 1;
                }
                stats.reused_bytes += piece.len as u64;
                continue;
            }
            backing
                .check(piece.id, piece.off, piece.len, false)
                .map_err(|e| crate::Fault::address(piece.va, piece.len as u64, e))?;
            if stats.profile_comparisons {
                stats.compared_pieces += 1;
            }
            if backing
                .read_changed(
                    piece.id,
                    piece.off,
                    &mut self.bytes[piece.offset..piece.offset + piece.len],
                )
                .map_err(|e| crate::Fault::address(piece.va, piece.len as u64, e))?
            {
                changed.push((piece.offset, piece.len));
                stats.changed_pieces += 1;
                if piece.loaded {
                    stats.changed_revalidated += 1;
                } else {
                    stats.changed_entering += 1;
                }
            }
            stats.refreshed_bytes += piece.len as u64;
            piece.version = version;
            piece.loaded = true;
        }
        if ranges.is_none() {
            self.revision = revision;
        }
        Ok(changed)
    }

    fn import_selection(&self, ranges: &[(u64, u64)]) -> Option<ImportedSelection> {
        self.import_index.as_ref()?.query(ranges)
    }

    pub fn relocate(&mut self, base: u64) -> Vec<(usize, usize)> {
        if self.base == Some(base) {
            return Vec::new();
        }
        self.buffer_tables.clear();
        let mut changed = Vec::new();
        for &(at, value) in &self.addresses {
            let bytes = (base + value as u64).to_le_bytes();
            if self.bytes[at..at + 8] != bytes {
                self.bytes[at..at + 8].copy_from_slice(&bytes);
                changed.push((at, 8));
            }
        }
        for &(_, va) in &self.lru {
            let resident = &self.residents[&va];
            let at = self.page(va).entry;
            let frame = base + (self.data_start + resident.slot.unwrap() * PAGE) as u64 + 1;
            if self.bytes[at..at + 8] != frame.to_le_bytes() {
                self.bytes[at..at + 8].copy_from_slice(&frame.to_le_bytes());
                changed.push((at, 8));
            }
        }
        self.base = Some(base);
        changed
    }

    #[cfg(test)]
    fn pieces(&self) -> impl Iterator<Item = &Piece> {
        self.residents.values().flat_map(|p| &p.pieces)
    }

    #[cfg(test)]
    pub fn build(maps: &Mappings, backing: &impl Backing, ctx: u32) -> Result<Self, DrawError> {
        let mut mirror = Self::layout(maps, ctx)?;
        mirror.refresh_pieces(backing, None, &mut MirrorStats::default())?;
        Ok(mirror)
    }
    #[cfg(test)]
    pub fn layout(maps: &Mappings, ctx: u32) -> Result<Self, DrawError> {
        Self::layout_with_probe(maps, ctx, None, |_, _, _| None, |_, _| {})
    }
    #[cfg(test)]
    pub(crate) fn layout_with_probe(
        maps: &Mappings,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        probe: impl FnMut(u32, u64, usize) -> Option<u64>,
        fallback: impl FnMut(&'static str, usize),
    ) -> Result<Self, DrawError> {
        let mut mirror = Self::layout_metadata(maps, ctx)?;
        mirror.select_with_probe(ranges, probe, fallback, &mut MirrorStats::default())?;
        Ok(mirror)
    }
    #[cfg(test)]
    pub fn layout_imported(
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Self, DrawError> {
        let mut mirror = Self::layout_metadata(maps, ctx)?;
        mirror.shared_layout = gpu.and_then(|_| backing.shared_regions());
        mirror.record_missing_shared_layout(gpu);
        mirror.select_imported(backing, ranges, gpu, &mut MirrorStats::default())?;
        Ok(mirror)
    }

    fn record_missing_shared_layout(&self, gpu: Option<&opgpu_vulkan::Vk>) {
        if self.shared_layout.is_none() {
            if let Some(gpu) = gpu {
                gpu.record_host_import_fallback("no_shared_region_table", 0);
            }
        }
    }

    fn layout_metadata(maps: &Mappings, ctx: u32) -> Result<Self, DrawError> {
        Self::layout_metadata_with_index_budget(maps, ctx, INDEX_BUDGET)
    }

    fn layout_metadata_with_index_budget(
        maps: &Mappings,
        ctx: u32,
        index_budget: usize,
    ) -> Result<Self, DrawError> {
        let entries = maps.shared_entries(ctx)?;
        // Count the union of page/root intervals without expanding apertures.
        // Refuse pathological catalogues before allocating even their entries.
        let (mut page_end, mut root_end) = (0, 0);
        let (mut page_count, mut root_count) = (0, 0);
        for m in entries.iter().filter(|m| m.attr & GPU_READ != 0) {
            let end = m.va + m.size;
            let hi = end.div_ceil(PAGE as u64);
            page_count += hi - (m.va / PAGE as u64).max(page_end);
            page_end = hi;
            let hi = end.div_ceil(1 << 26);
            root_count += hi - (m.va >> 26).max(root_end);
            root_end = hi;
        }
        if page_count > MAX_CATALOGUE_PAGES as u64
            || ROOT_BYTES as u64 + root_count * L2_BYTES as u64 > METADATA_BUDGET as u64
        {
            return skip("skipped_shader_mirror_metadata_budget");
        }
        let mut pages: BTreeMap<u64, Vec<(usize, usize)>> = BTreeMap::new();
        for m in entries.iter().filter(|m| m.attr & GPU_READ != 0) {
            let end = m.va + m.size;
            let mut page = m.va / PAGE as u64 * PAGE as u64;
            while page < end {
                pages.entry(page).or_default().push((
                    (m.va.max(page) - page) as usize,
                    (end.min(page + PAGE as u64) - page) as usize,
                ));
                if pages.len() > MAX_CATALOGUE_PAGES {
                    return skip("skipped_shader_mirror_metadata_budget");
                }
                page += PAGE as u64;
            }
        }
        let roots: BTreeSet<_> = pages.keys().map(|va| va >> 26).collect();
        let full = |spans: &[(usize, usize)]| {
            let mut end = 0;
            for &(lo, hi) in spans {
                if lo != end {
                    return false;
                }
                end = hi;
            }
            end == PAGE
        };
        let partial = pages.values().filter(|spans| !full(spans)).count();
        let mask_start = ROOT_BYTES + roots.len() * L2_BYTES;
        let metadata_bytes = mask_start + partial * MASK_BYTES;
        if metadata_bytes > METADATA_BUDGET {
            return skip("skipped_shader_mirror_metadata_budget");
        }
        // Copy offsets stay fixed through every admitted metadata shape. The
        // GPU heap already reserves this bounded metadata arena; only copies
        // require materializing its padding in the canonical CPU byte vector.
        let data_start = METADATA_BUDGET;
        let bytes = vec![0; metadata_bytes.next_multiple_of(TAIL) + TAIL];
        let mut mirror = Self {
            ctx,
            maps: entries,
            pages: Vec::with_capacity(pages.len()),
            residents: BTreeMap::new(),
            selected: Vec::new(),
            wide_imports_complete: false,
            known_copies: BTreeSet::new(),
            slots: CopySlots::new(MIRROR_BUDGET / PAGE),
            lru: BTreeSet::new(),
            epoch: 0,
            data_start,
            copy_pieces: BTreeSet::new(),
            spans: BTreeMap::new(),
            buffer_tables: Vec::new(),
            metadata_bytes,
            copied_bytes: 0,
            by_backing: BTreeMap::new(),
            revision: None,
            readable: 0,
            imported_readable: 0,
            imported_pieces: 0,
            base: None,
            bytes,
            addresses: Vec::new(),
            imported: BTreeMap::new(),
            import_windows: BTreeMap::new(),
            shared_layout: None,
            import_index: pages
                .values()
                .try_fold(0usize, |n, spans| n.checked_add(spans.len()))
                .and_then(|pieces| ImportedRangeIndex::new(pages.len(), pieces, index_budget)),
            normalized_ranges: Vec::new(),
        };
        let mut tables = BTreeMap::new();
        for (i, root) in roots.into_iter().enumerate() {
            let offset = ROOT_BYTES + i * L2_BYTES;
            tables.insert(root, offset);
            mirror.addresses.push((root as usize * 8, offset));
        }
        let mut mask_at = mask_start;
        for (va, spans) in pages {
            if let Some(index) = &mut mirror.import_index {
                index.push(va, &spans, mirror.pages.len());
            }
            let entry = tables[&(va >> 26)] + ((va >> 12) & 16383) as usize * 8;
            // Unreachable pages retain permission/coverage metadata, but no BDA.
            mirror.bytes[entry..entry + 8].copy_from_slice(&1u64.to_le_bytes());
            let mask = if !full(&spans) {
                mirror.addresses.push((entry + COVERAGE_OFFSET, mask_at));
                for (lo, hi) in spans {
                    set_coverage(&mut mirror.bytes[mask_at..mask_at + MASK_BYTES], lo, hi);
                }
                mask_at += MASK_BYTES;
                Some(mask_at - MASK_BYTES)
            } else {
                None
            };
            mirror.pages.push(PageInfo { va, entry, mask });
        }
        Ok(mirror)
    }
}

fn normalized(ranges: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut result = Vec::new();
    normalize_into(ranges, &mut result);
    result
}

fn normalize_into(ranges: &[(u64, u64)], result: &mut Vec<(u64, u64)>) {
    result.clear();
    result.extend(ranges.iter().copied().filter(|&(lo, hi)| lo < hi));
    result.sort_unstable();
    let mut count = 0;
    for i in 0..result.len() {
        let (lo, hi) = result[i];
        if count != 0 && lo <= result[count - 1].1 {
            result[count - 1].1 = result[count - 1].1.max(hi);
        } else {
            result[count] = (lo, hi);
            count += 1;
        }
    }
    result.truncate(count);
}

fn window_pin(
    windows: &BTreeMap<u64, (opgpu_vulkan::ImportPin, usize)>,
    address: u64,
) -> Option<&opgpu_vulkan::ImportPin> {
    windows
        .range(..=address)
        .next_back()
        .map(|(_, (pin, _))| pin)
        .filter(|pin| pin.contains(address))
}

fn same_shared_layout(a: &SharedLayout, b: &SharedLayout) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|((id, lo, a), (other, base, b))| {
                    id == other
                        && lo == base
                        && a.region_offset == b.region_offset
                        && a.region_len == b.region_len
                        && a.offset == b.offset
                        && a.len == b.len
                        && std::sync::Arc::ptr_eq(&a.file, &b.file)
                })
        }
        _ => false,
    }
}

fn set_coverage(mask: &mut [u8], mut lo: usize, hi: usize) {
    while lo < hi && !lo.is_multiple_of(8) {
        mask[lo / 8] |= 1 << (lo % 8);
        lo += 1;
    }
    let end = hi / 8 * 8;
    if lo < end {
        mask[lo / 8..end / 8].fill(255);
        lo = end;
    }
    while lo < hi {
        mask[lo / 8] |= 1 << (lo % 8);
        lo += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_WRITE};

    fn refresh_context(
        cache: &mut Cache,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        stats: &mut MirrorStats,
    ) -> Vec<(usize, usize)> {
        cache
            .refresh_cached(maps, backing, ctx, None, stats, None)
            .unwrap_or_else(|_| panic!("refresh context {ctx}"))
    }

    fn context_fixture() -> (Mappings, PageImages) {
        let mut maps = Mappings::default();
        let mut backing = PageImages::default();
        for ctx in 1..=3 {
            maps.create(ctx).unwrap();
            maps.map(ctx, mapping(0x4000, super::PAGE as u64, GPU_READ, ctx))
                .unwrap();
            backing
                .insert(ctx, 0, vec![ctx as u8; super::PAGE])
                .unwrap();
        }
        (maps, backing)
    }

    struct ContextBacking {
        pages: PageImages,
        tracked: bool,
    }
    impl Backing for ContextBacking {
        fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, len, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, data)
        }
        fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
            if self.tracked {
                self.pages.generation(id, off, len)
            } else {
                Ok(None)
            }
        }
        fn revision(&self) -> Option<u64> {
            self.tracked.then(|| self.pages.revision()).flatten()
        }
        fn changes_since(&self, revision: u64) -> Option<Vec<(u32, u64, u64)>> {
            self.tracked
                .then(|| self.pages.changes_since(revision))
                .flatten()
        }
    }

    #[test]
    fn two_context_mirrors_revalidate_cpu_writes_without_rebuilds_or_entering_pages() {
        for tracked in [false, true] {
            let (maps, pages) = context_fixture();
            let mut backing = ContextBacking { pages, tracked };
            let mut cache = Cache::default();
            let mut stats = MirrorStats::default();
            refresh_context(&mut cache, &maps, &backing, 1, &mut stats);
            refresh_context(&mut cache, &maps, &backing, 2, &mut stats);
            let entered = stats.residency_entered_pages;
            for value in 10..14 {
                // A's page changes while B is the drawing context. No MAP,
                // label, DIRTY signal or inferred epoch certifies A as clean.
                backing.write(1, 0, &[value; 4]).unwrap();
                assert!(refresh_context(&mut cache, &maps, &backing, 2, &mut stats).is_empty());
                let dirty = refresh_context(&mut cache, &maps, &backing, 1, &mut stats);
                assert_eq!(dirty.iter().map(|p| p.1).sum::<usize>(), super::PAGE);
                assert_eq!(
                    word(cache.entry(1).as_ref().unwrap(), 0x4000, false),
                    Some([value; 4])
                );
                assert!(refresh_context(&mut cache, &maps, &backing, 2, &mut stats).is_empty());
            }
            assert_eq!(stats.rebuilds, 2);
            assert_eq!(stats.rebuild_missing, 2);
            assert_eq!(stats.rebuild_ctx, 0);
            assert_eq!(stats.residency_entered_pages, entered);
            assert_eq!(stats.residency_left_pages, 0);
            assert_eq!(stats.changed_revalidated, 4);
        }
    }

    #[test]
    fn inactive_context_mirror_sees_other_context_cp_and_dma_stores() {
        use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
        struct Sink;
        impl crate::Sink for Sink {
            fn event(&mut self, _: crate::Event) {}
            fn log(&mut self, _: crate::Log) {}
        }
        for tracked in [false, true] {
            let mut runtime = crate::Runtime::default();
            let mut pages = PageImages::default();
            for ctx in [1, 2] {
                runtime.create(ctx).unwrap();
                runtime
                    .device
                    .mappings
                    .map(
                        ctx,
                        mapping(0x4000, super::PAGE as u64, GPU_READ | GPU_WRITE, 1),
                    )
                    .unwrap();
            }
            // Different metadata extents and payload offsets, sharing only the
            // physical destination. B's command/source pages are not A's MAPs.
            runtime
                .device
                .mappings
                .map(1, mapping(1 << 26, super::PAGE as u64, GPU_READ, 4))
                .unwrap();
            runtime
                .device
                .mappings
                .map(2, mapping(0x8000, super::PAGE as u64, GPU_READ, 2))
                .unwrap();
            runtime
                .device
                .mappings
                .map(2, mapping(0xc000, super::PAGE as u64, GPU_READ, 3))
                .unwrap();
            for id in 1..=4 {
                pages.insert(id, 0, vec![id as u8; super::PAGE]).unwrap();
            }
            let mut backing = ContextBacking { pages, tracked };
            let mut cache = Cache::default();
            let mut stats = MirrorStats::default();
            for ctx in [1, 2] {
                refresh_context(
                    &mut cache,
                    &runtime.device.mappings,
                    &backing,
                    ctx,
                    &mut stats,
                );
            }
            assert_ne!(
                cache.entries[0].1.as_ref().unwrap().metadata_bytes,
                cache.entries[1].1.as_ref().unwrap().metadata_bytes
            );
            let entered = stats.residency_entered_pages;
            for (opcode, body, expected) in [
                (
                    op::WRITE_DATA,
                    vec![1 << 8, 0x4000, 0, 0x12345678],
                    [0x12345678u32, 0x01010101],
                ),
                (
                    op::EVENT_WRITE_EOP,
                    vec![0x514, 0x4000, 2 << 29, 0xabcdef01, 0x23456789],
                    [0xabcdef01, 0x23456789],
                ),
                (
                    op::DMA_DATA,
                    vec![0x60000000, 0xc000, 0, 0x4000, 0, 8],
                    [0x03030303, 0x03030303],
                ),
            ] {
                let mut words = vec![pkt3(opcode, (body.len() - 1) as u16, false)];
                words.extend(body);
                backing.write(2, 0, &to_bytes(&words)).unwrap();
                let summary = runtime
                    .submit(
                        &crate::Submit {
                            ctx: 2,
                            queue: 0,
                            submit_id: 1,
                            flip_token: 0,
                            flags: 0,
                            ibs: vec![crate::Ib {
                                va: 0x8000,
                                dwords: words.len() as u32,
                                kind: 0,
                            }],
                        },
                        &mut backing,
                        &mut crate::clock::HostClock::default(),
                        &mut Sink,
                    )
                    .unwrap();
                if opcode == op::DMA_DATA {
                    assert_eq!(summary.dma_memory, 1);
                }
                refresh_context(
                    &mut cache,
                    &runtime.device.mappings,
                    &backing,
                    2,
                    &mut stats,
                );
                let changed = refresh_context(
                    &mut cache,
                    &runtime.device.mappings,
                    &backing,
                    1,
                    &mut stats,
                );
                assert_eq!(changed.iter().map(|p| p.1).sum::<usize>(), super::PAGE);
                let mirror = cache.entry(1).as_ref().unwrap();
                for (index, value) in expected.into_iter().enumerate() {
                    assert_eq!(
                        word(mirror, 0x4000 + index as u64 * 4, false),
                        Some(value.to_le_bytes())
                    );
                }
            }
            assert_eq!(stats.rebuilds, 2);
            assert_eq!(stats.rebuild_ctx, 0);
            assert_eq!(stats.residency_entered_pages, entered);
        }
    }

    #[test]
    fn two_context_bounded_and_full_refreshes_keep_independent_revisions() {
        let (mut maps, pages) = context_fixture();
        maps.map(1, mapping(0x8000, super::PAGE as u64, GPU_READ, 2))
            .unwrap();
        let mut backing = ContextBacking {
            pages,
            tracked: true,
        };
        let mut cache = Cache::default();
        let mut stats = MirrorStats::default();
        Mirror::refresh_cached(
            cache.entry(1),
            &maps,
            &backing,
            1,
            Some(&[(0x4000, 0x4004)]),
            &mut stats,
            None,
        )
        .unwrap_or_else(|_| panic!("initial bounded A"));
        refresh_context(&mut cache, &maps, &backing, 2, &mut stats);
        let entered = stats.residency_entered_pages;
        for (id, value) in [(2, 42), (1, 73)] {
            backing.write(id, 0, &[value; 4]).unwrap();
            refresh_context(&mut cache, &maps, &backing, 2, &mut stats);
            let excluded = if id == 2 { 0x4000 } else { 0x8000 };
            let revision = cache.entry(1).as_ref().unwrap().revision;
            Mirror::refresh_cached(
                cache.entry(1),
                &maps,
                &backing,
                1,
                Some(&[(excluded, excluded + 4)]),
                &mut stats,
                None,
            )
            .unwrap_or_else(|_| panic!("bounded A"));
            assert_eq!(cache.entry(1).as_ref().unwrap().revision, revision);
            refresh_context(&mut cache, &maps, &backing, 2, &mut stats);
            let dirty = refresh_context(&mut cache, &maps, &backing, 1, &mut stats);
            assert!(!dirty.is_empty());
            let mirror = cache.entry(1).as_ref().unwrap();
            assert_eq!(mirror.revision, backing.revision());
            assert_eq!(
                word(mirror, u64::from(id) * 0x4000, false),
                Some([value; 4])
            );
        }
        assert_eq!(stats.rebuilds, 2);
        assert_eq!(stats.rebuild_ctx, 0);
        assert_eq!(stats.residency_entered_pages, entered + 1);
    }

    #[test]
    fn one_context_budget_refusal_preserves_both_coherent_mirrors() {
        let (mut maps, mut backing) = context_fixture();
        let mut cache = Cache::default();
        let mut stats = MirrorStats::default();
        for ctx in [1, 2] {
            refresh_context(&mut cache, &maps, &backing, ctx, &mut stats);
        }
        let a = cache.entry(1).as_mut().unwrap();
        // Exercise production admission with one copy slot rather than
        // allocating 256 MiB of payload to cross the real per-mirror bound.
        a.slots = CopySlots::new(1);
        a.slots.claim(0, 1);
        let a_bytes = a.bytes.as_ptr();
        let b_bytes = cache.entry(2).as_ref().unwrap().bytes.as_ptr();
        maps.map(1, mapping(0x8000, super::PAGE as u64, GPU_READ, 3))
            .unwrap();
        assert!(matches!(
            Mirror::refresh_cached(cache.entry(1), &maps, &backing, 1, None, &mut stats, None),
            Err(DrawError::Skip("skipped_shader_mirror_budget"))
        ));
        assert_eq!(cache.entry(1).as_ref().unwrap().bytes.as_ptr(), a_bytes);
        assert!(refresh_context(&mut cache, &maps, &backing, 2, &mut stats).is_empty());
        let b = cache.entry(2).as_ref().unwrap();
        assert_eq!(b.bytes.as_ptr(), b_bytes);
        assert_eq!(word(b, 0x4000, false), Some([2; 4]));
        assert_eq!(stats.rebuilds, 2);
        assert_eq!(stats.rebuild_ctx, 0);
        backing.write(2, 0, &[77; 4]).unwrap();
        assert!(!refresh_context(&mut cache, &maps, &backing, 2, &mut stats).is_empty());
        assert_eq!(
            word(cache.entry(2).as_ref().unwrap(), 0x4000, false),
            Some([77; 4])
        );
        Mirror::refresh_cached(
            cache.entry(1),
            &maps,
            &backing,
            1,
            Some(&[(0x4000, 0x4004)]),
            &mut stats,
            None,
        )
        .unwrap_or_else(|_| panic!("bounded retry"));
        assert_eq!(
            word(cache.entry(1).as_ref().unwrap(), 0x4000, false),
            Some([1; 4])
        );
        assert_eq!(stats.rebuild_maps, 1);
    }

    #[test]
    fn refused_third_context_preserves_both_warm_mirrors() {
        let (mut maps, mut backing) = context_fixture();
        let mut cache = Cache::default();
        let mut stats = MirrorStats::default();
        for ctx in [1, 2] {
            refresh_context(&mut cache, &maps, &backing, ctx, &mut stats);
        }
        let pointers: Vec<_> = cache
            .entries
            .iter()
            .map(|(ctx, mirror)| (*ctx, mirror.as_ref().unwrap().bytes.as_ptr()))
            .collect();
        maps.map(3, mapping(0x8000, MIRROR_BUDGET as u64, GPU_READ, 4))
            .unwrap();
        assert!(matches!(
            cache.refresh_cached(&maps, &backing, 3, None, &mut stats, None),
            Err(DrawError::Skip("skipped_shader_mirror_budget"))
        ));
        assert_eq!(
            cache
                .entries
                .iter()
                .map(|(ctx, mirror)| (*ctx, mirror.as_ref().unwrap().bytes.as_ptr()))
                .collect::<Vec<_>>(),
            pointers
        );
        let entered = stats.residency_entered_pages;
        for ctx in [1, 2] {
            assert!(refresh_context(&mut cache, &maps, &backing, ctx, &mut stats).is_empty());
            backing.write(ctx, 0, &[70 + ctx as u8; 4]).unwrap();
            assert!(!refresh_context(&mut cache, &maps, &backing, ctx, &mut stats).is_empty());
            assert_eq!(
                word(cache.entry(ctx).as_ref().unwrap(), 0x4000, false),
                Some([70 + ctx as u8; 4])
            );
        }
        assert_eq!(stats.rebuilds, 2);
        assert_eq!(stats.rebuild_ctx, 0);
        assert_eq!(stats.residency_entered_pages, entered);
    }

    #[test]
    fn third_context_evicts_the_least_recent_drawing_context() {
        let (maps, backing) = context_fixture();
        let mut cache = Cache::default();
        let mut stats = MirrorStats::default();
        for ctx in [1, 2, 1, 3] {
            refresh_context(&mut cache, &maps, &backing, ctx, &mut stats);
        }
        assert_eq!(
            cache.entries.iter().map(|p| p.0).collect::<Vec<_>>(),
            [1, 3]
        );
        assert!(refresh_context(&mut cache, &maps, &backing, 1, &mut stats).is_empty());
        assert_eq!(stats.rebuilds, 3);
        refresh_context(&mut cache, &maps, &backing, 2, &mut stats);
        assert_eq!(stats.rebuild_missing, 4);
        assert_eq!(stats.rebuild_ctx, 0);
        assert_eq!(
            cache.entries.iter().map(|p| p.0).collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn inactive_context_map_and_layout_changes_rebuild_only_its_mirror() {
        let (mut maps, mut backing) = context_fixture();
        let mut cache = Cache::default();
        let mut stats = MirrorStats::default();
        for ctx in [1, 2] {
            refresh_context(&mut cache, &maps, &backing, ctx, &mut stats);
        }
        let slot = cache.entry(1).as_ref().unwrap().residents[&0x4000].slot;
        backing.insert(4, 0, vec![44; super::PAGE]).unwrap();
        maps.map(1, mapping(0x8000, super::PAGE as u64, GPU_READ, 4))
            .unwrap();
        assert!(refresh_context(&mut cache, &maps, &backing, 2, &mut stats).is_empty());
        refresh_context(&mut cache, &maps, &backing, 1, &mut stats);
        assert_eq!(stats.rebuild_maps, 1);
        assert_eq!(stats.residency_entered_pages, 3);
        let mirror = cache.entry(1).as_mut().unwrap();
        assert_eq!(mirror.residents[&0x4000].slot, slot);
        assert_eq!(word(mirror, 0x4000, false), Some([1; 4]));
        assert_eq!(word(mirror, 0x8000, false), Some([44; 4]));
        mirror.shared_layout = Some(Vec::new());
        assert!(refresh_context(&mut cache, &maps, &backing, 2, &mut stats).is_empty());
        refresh_context(&mut cache, &maps, &backing, 1, &mut stats);
        assert_eq!(stats.rebuild_layout, 1);
        // READ (Mirror::refresh_imported): changed shared layouts do not
        // inherit residents; both of this context's pages enter again.
        assert_eq!(stats.residency_entered_pages, 5);
        assert_eq!(stats.rebuild_ctx, 0);
        assert_eq!(stats.rebuilds, 4);
    }

    #[test]
    fn rebuild_reasons_count_only_the_first_changed_condition() {
        let mut maps = Mappings::default();
        let mut backing = crate::PageImages::default();
        for ctx in [1, 2] {
            maps.create(ctx).unwrap();
            maps.map(
                ctx,
                crate::Map {
                    va: u64::from(ctx) * 0x4000,
                    size: PAGE as u64,
                    attr: crate::GPU_READ,
                    backing: ctx,
                    backing_offset: 0,
                },
            )
            .unwrap();
            backing.insert(ctx, 0, vec![ctx as u8; PAGE]).unwrap();
        }
        let mut cache = None;
        let mut stats = MirrorStats::default();
        Mirror::refresh_cached(&mut cache, &maps, &backing, 1, None, &mut stats, None)
            .unwrap_or_else(|_| panic!("initial mirror"));
        assert_eq!(stats.rebuild_missing, 1);
        // All three conditions differ. Context must win over MAPs and layout.
        cache.as_mut().unwrap().shared_layout = Some(Vec::new());
        Mirror::refresh_cached(&mut cache, &maps, &backing, 2, None, &mut stats, None)
            .unwrap_or_else(|_| panic!("context switch"));
        assert_eq!(
            (stats.rebuild_ctx, stats.rebuild_maps, stats.rebuild_layout),
            (1, 0, 0)
        );
        // MAPs must win when both MAP permissions and the import layout differ.
        maps.attr(2, 0x8000, PAGE as u64, crate::GPU_READ | crate::GPU_WRITE)
            .unwrap();
        cache.as_mut().unwrap().shared_layout = Some(Vec::new());
        Mirror::refresh_cached(&mut cache, &maps, &backing, 2, None, &mut stats, None)
            .unwrap_or_else(|_| panic!("MAP change"));
        assert_eq!(
            (stats.rebuild_ctx, stats.rebuild_maps, stats.rebuild_layout),
            (1, 1, 0)
        );
        cache.as_mut().unwrap().shared_layout = Some(Vec::new());
        Mirror::refresh_cached(&mut cache, &maps, &backing, 2, None, &mut stats, None)
            .unwrap_or_else(|_| panic!("layout change"));
        assert_eq!(
            (stats.rebuild_ctx, stats.rebuild_maps, stats.rebuild_layout),
            (1, 1, 1)
        );
        assert_eq!(
            stats.rebuilds,
            stats.rebuild_missing + stats.rebuild_ctx + stats.rebuild_maps + stats.rebuild_layout
        );
        backing.write(2, 0, &[99; 4]).unwrap();
        let before = stats.changed_revalidated;
        Mirror::refresh_cached(&mut cache, &maps, &backing, 2, None, &mut stats, None)
            .unwrap_or_else(|_| panic!("payload change"));
        assert_eq!(stats.changed_revalidated - before, 1);
        assert_eq!(
            stats.changed_pieces,
            stats.changed_entering + stats.changed_revalidated
        );
    }
    // Existing public fixtures retain 16 KiB guest mappings. Translation
    // granules are an internal ABI choice and must not change their coverage.
    const PAGE: usize = 16384;

    #[test]
    fn partial_refresh_never_advances_unselected_generations_or_skips_new_pages() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        let mut backing = PageImages::default();
        for id in 1..=3 {
            maps.map(
                1,
                mapping(u64::from(id) * PAGE as u64, PAGE as u64, GPU_READ, id),
            )
            .unwrap();
            backing.insert(id, 0, vec![id as u8; PAGE]).unwrap();
        }
        let mut m = Mirror::layout(&maps, 1).unwrap_or_else(|_| panic!("layout"));
        let mut stats = MirrorStats::default();
        m.refresh_ranges(&maps, &backing, 1, Some(&[(0x4000, 0x4004)]), &mut stats)
            .unwrap_or_else(|_| panic!("A"));
        assert_eq!(stats.refreshed_bytes, super::PAGE as u64);
        assert_eq!(word(&m, 0x4000, false), Some([1; 4]));
        // The backing revision stays unchanged, but this page was never loaded.
        m.refresh_ranges(&maps, &backing, 1, Some(&[(0x8000, 0x8004)]), &mut stats)
            .unwrap_or_else(|_| panic!("B"));
        assert_eq!(word(&m, 0x8000, false), Some([2; 4]));
        backing.write(2, 0, &[9; 4]).unwrap();
        let before = stats.refreshed_bytes;
        m.refresh_ranges(&maps, &backing, 1, Some(&[(0x4000, 0x4004)]), &mut stats)
            .unwrap_or_else(|_| panic!("A again"));
        assert_eq!(
            stats.refreshed_bytes, before,
            "inactive cached payload retains its loaded generation"
        );
        m.refresh_ranges(&maps, &backing, 1, Some(&[(0x8000, 0x8004)]), &mut stats)
            .unwrap_or_else(|_| panic!("new B"));
        assert_eq!(word(&m, 0x8000, false), Some([9; 4]));
        // Full fallback also loads every page omitted by partial refreshes.
        m.refresh_ranges(&maps, &backing, 1, None, &mut stats)
            .unwrap_or_else(|_| panic!("full"));
        assert_eq!(word(&m, 0xc000, false), Some([3; 4]));
        backing.write(3, 0, &[7; 4]).unwrap();
        m.refresh_ranges(&maps, &backing, 1, Some(&[(0x4000, 0x4004)]), &mut stats)
            .unwrap_or_else(|_| panic!("partial after full"));
        m.refresh_ranges(&maps, &backing, 1, None, &mut stats)
            .unwrap_or_else(|_| panic!("full after partial"));
        assert_eq!(word(&m, 0xc000, false), Some([7; 4]));
    }

    #[test]
    fn untracked_backing_is_reread_without_a_map_label_or_dirty_signal() {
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
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for id in 1..=3 {
            maps.map(
                1,
                mapping(u64::from(id) * PAGE as u64, PAGE as u64, GPU_READ, id),
            )
            .unwrap();
        }
        let mut backing = Untracked(PageImages::default());
        for id in 1..=3 {
            backing.0.insert(id, 0, vec![id as u8; PAGE]).unwrap();
        }
        let mut m = Mirror::layout(&maps, 1).unwrap_or_else(|_| panic!("layout"));
        let ranges = [(0x4000, 0x4004), (0x8000, 0x8004)];
        let mut stats = MirrorStats::default();
        m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("first"));
        backing.write(1, 0, &[11; 4]).unwrap();
        backing.write(2, 0, &[22; 4]).unwrap();
        backing.write(3, 0, &[33; 4]).unwrap();
        let changed = m
            .refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("next"));
        assert_eq!(changed.iter().map(|p| p.1).sum::<usize>(), 2 * super::PAGE);
        assert_eq!(stats.refreshed_bytes, 4 * super::PAGE as u64);
        assert_eq!(word(&m, 0x4000, false), Some([11; 4]));
        assert_eq!(word(&m, 0x8000, false), Some([22; 4]));
        let unchanged = m
            .refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("equal"));
        assert!(
            unchanged.is_empty(),
            "unchanged bytes must not be uploaded again"
        );
        assert_eq!(
            stats.refreshed_bytes,
            6 * super::PAGE as u64,
            "unknown generations are never guessed clean"
        );
        m.refresh_ranges(&maps, &backing, 1, Some(&[(0xc000, 0xc004)]), &mut stats)
            .unwrap_or_else(|_| panic!("later resource"));
        assert_eq!(word(&m, 0xc000, false), Some([33; 4]));
    }

    #[test]
    #[ignore = "optional OPGPU_CAPTURE_DIR (Dane r25 default); compare full and bounded volatile refreshes of captured draw states, no GPU"]
    fn private_setup_read_sets_reduce_volatile_refresh_without_gpu() {
        use crate::draw::{read_program, read_set, read_subroutine};
        use opgpu_gcn::cfg::Terminator;
        struct Volatile<'a>(&'a PageImages);
        impl Backing for Volatile<'_> {
            fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
                self.0.check(id, off, n, w)
            }
            fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
                self.0.read(id, off, out)
            }
            fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
                unreachable!()
            }
        }
        let Some(paths) = crate::private_capture::frames("OPGPU_CAPTURE_DIR") else {
            return;
        };
        for path in paths {
            let submit = path.file_name().unwrap().to_string_lossy();
            let dump = crate::dump::Dump::decode(&std::fs::read(&path).unwrap()).unwrap();
            let (runtime, pages, states) = crate::capture_states::rectangle_capture_states(&dump);
            let backing = Volatile(&pages);
            let maps = &runtime.device.mappings;
            let mut full = Mirror::layout(maps, 2).unwrap_or_else(|_| panic!("full layout"));
            let mut bounded = Mirror::layout(maps, 2).unwrap_or_else(|_| panic!("bounded layout"));
            let (mut old, mut new) = (MirrorStats::default(), MirrorStats::default());
            let mut reasons = BTreeMap::new();
            let mut draws = 0;
            for d in states {
                if d.targets.is_empty() && !d.depth.depth_test() {
                    continue;
                }
                let programs: Vec<_> = d
                    .shaders
                    .iter()
                    .map(|s| read_program(maps, &backing, 2, s.addr).unwrap())
                    .collect();
                let subs: Vec<BTreeMap<_, _>> = d
                    .shaders
                    .iter()
                    .zip(&programs)
                    .map(|(s, p)| {
                        p.blocks
                            .iter()
                            .filter_map(|b| {
                                if let Terminator::Call { target, .. } = b.term {
                                    let va = s.user_pointer(target as usize).unwrap();
                                    Some((va, read_subroutine(maps, &backing, 2, va).unwrap()))
                                } else {
                                    None
                                }
                            })
                            .collect()
                    })
                    .collect();
                let (reads, _, _) = read_set(
                    maps,
                    &backing,
                    2,
                    &d,
                    &programs.iter().collect::<Vec<_>>(),
                    &subs.iter().collect::<Vec<_>>(),
                    &[],
                )
                .unwrap_or_else(|_| panic!("read set"));
                for &why in &reads.wide_reasons {
                    *reasons.entry(why).or_insert(0u64) += 1;
                }
                if reads.wide_reasons.is_empty() {
                    new.bounded_draws += 1;
                } else {
                    new.wide_draws += 1;
                }
                full.refresh_ranges(maps, &backing, 2, None, &mut old)
                    .unwrap_or_else(|_| panic!("full refresh"));
                bounded
                    .refresh_ranges(maps, &backing, 2, reads.bounded(), &mut new)
                    .unwrap_or_else(|_| panic!("bounded refresh"));
                for p in bounded.pieces() {
                    if reads.bounded().is_none_or(|ranges| {
                        ranges
                            .iter()
                            .any(|&(lo, hi)| p.va < hi && lo < p.va + p.len as u64)
                    }) {
                        assert_eq!(
                            &bounded.bytes[p.offset..p.offset + p.len],
                            {
                                let other = full.pieces().find(|q| q.va == p.va).unwrap();
                                &full.bytes[other.offset..other.offset + p.len]
                            },
                            "submit {submit} draw {draws} va={:#x}",
                            p.va
                        );
                    }
                }
                draws += 1;
            }
            eprintln!(
                "volatile mirror submit={submit} draws={draws} before_bytes={} after_bytes={} bounded={} wide={} reasons={reasons:?}",
                old.refreshed_bytes, new.refreshed_bytes, new.bounded_draws, new.wide_draws
            );
            assert!(draws > 0);
            assert_eq!(
                new.wide_draws, 0,
                "all captured resource addresses must be proven, not dropped"
            );
            assert!(
                new.refreshed_bytes < old.refreshed_bytes,
                "bounded discovery must reduce the real capture's refresh"
            );
        }
    }
    fn mapping(va: u64, size: u64, attr: u32, backing: u32) -> Map {
        Map {
            va,
            size,
            attr,
            backing,
            backing_offset: 0,
        }
    }
    // CPU oracle for the graphics ABI's exact word lookup, after address fixups.
    fn word(m: &Mirror, va: u64, write: bool) -> Option<[u8; 4]> {
        if va >= 1 << 40 || !va.is_multiple_of(4) || write {
            return None;
        }
        let fixup = |at| m.addresses.iter().find(|(a, _)| *a == at).map(|(_, v)| *v);
        let l2 = fixup((va >> 26) as usize * 8)?;
        let at = l2 + ((va >> 12) & 16383) as usize * 8;
        let resident = m
            .residents
            .get(&(va / super::PAGE as u64 * super::PAGE as u64))?;
        let frame = m.data_start + resident.slot? * super::PAGE;
        let off = (va & (super::PAGE as u64 - 1)) as usize;
        if let Some(mask) = fixup(at + COVERAGE_OFFSET) {
            for i in off..off + 4 {
                if m.bytes[mask + i / 8] & (1 << (i % 8)) == 0 {
                    return None;
                }
            }
        }
        Some(m.bytes[frame + off..frame + off + 4].try_into().unwrap())
    }
    #[test]
    fn cached_buffer_tables_follow_descriptors_aliases_spans_and_heap_base() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0x4000, PAGE as u64, GPU_READ, 1))
            .unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![31; PAGE]).unwrap();
        let mut mirror = Mirror::build(&maps, &pages, 1).ok().unwrap();
        let mut bases = [None; crate::buffer_ranges::SLOTS];
        bases[0] = Some(0x4010);
        let check = |m: &mut Mirror, bases: &_, aliases: &[(u64, u64)], hit| {
            let expected = m.buffer_table(bases, aliases);
            let (table, cached) = m.cached_buffer_table(bases, aliases);
            assert_eq!(table.words, expected);
            let encoded: Vec<_> = expected.iter().flat_map(|w| w.to_le_bytes()).collect();
            assert_eq!(table.bytes.as_ref(), encoded);
            assert_eq!(cached, hit);
        };
        check(&mut mirror, &bases, &[], false);
        check(&mut mirror, &bases, &[], true);
        let retained = mirror.cached_buffer_table(&bases, &[]).0.bytes.clone();
        assert!(Arc::ptr_eq(
            &retained,
            &mirror.cached_buffer_table(&bases, &[]).0.bytes
        ));
        let retained_words = mirror.buffer_table(&bases, &[]);
        // Exact alias changes cannot reuse an earlier writable span hint.
        check(&mut mirror, &bases, &[(0x4000, 0x4020)], false);
        assert_eq!(
            &mirror
                .cached_buffer_table(&bases, &[(0x4000, 0x4020)])
                .0
                .words[..6],
            &[0; 6]
        );
        bases[1] = Some(0x4030);
        check(&mut mirror, &bases, &[], false);
        check(&mut mirror, &bases, &[], true);
        mirror.relocate(0x100000);
        check(&mut mirror, &bases, &[], false);
        mirror.relocate(0x100000);
        check(&mut mirror, &bases, &[], true);
        mirror.remove_spans(0x4000, 0x5000);
        check(&mut mirror, &bases, &[], false);
        assert!(mirror
            .cached_buffer_table(&bases, &[])
            .0
            .words
            .iter()
            .all(|&v| v == 0));
        // Reused copy slots / changed import BDAs invalidate the same cache.
        mirror.insert_span((0x4000, 0x5000, 0, Some(0x800000)));
        check(&mut mirror, &bases, &[], false);
        let old = mirror.cached_buffer_table(&bases, &[]).0.words;
        mirror.relocate(0x200000);
        check(&mut mirror, &bases, &[], false);
        assert_ne!(mirror.cached_buffer_table(&bases, &[]).0.words, old);
        let encoded: Vec<_> = retained_words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        assert_eq!(
            retained.as_ref(),
            encoded,
            "pending uploads keep their original table after invalidation"
        );
        // New MAP authority constructs a new mirror with no inherited tables.
        maps.unmap(1, 0x4000, PAGE as u64).unwrap();
        let mut replacement = Mirror::build(&maps, &pages, 1).ok().unwrap();
        check(&mut replacement, &bases, &[], false);
        assert!(replacement
            .cached_buffer_table(&bases, &[])
            .0
            .words
            .iter()
            .all(|&v| v == 0));
    }

    #[test]
    fn resolved_spans_match_exact_walk_across_maps_holes_permissions_and_aliases() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0x4000, PAGE as u64, GPU_READ, 1))
            .unwrap();
        maps.map(1, mapping(0x8000, PAGE as u64, GPU_READ, 2))
            .unwrap();
        maps.map(1, mapping(0x10004, 20, GPU_READ, 3)).unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![31; PAGE]).unwrap();
        pages.insert(2, 0, vec![61; PAGE]).unwrap();
        pages.insert(3, 0, vec![93; 20]).unwrap();
        let mut mirror = Mirror::build(&maps, &pages, 1).ok().unwrap();
        let mut bases = [None; crate::buffer_ranges::SLOTS];
        bases[0] = Some(0x4010);
        bases[4] = Some(0x10004);
        bases[8] = Some(0xe000);
        let table = mirror.buffer_table(&bases, &[]);
        let decode = |slot: usize| -> Vec<u64> {
            table[slot * 6..slot * 6 + 6]
                .chunks_exact(2)
                .map(|w| u64::from(w[0]) | (u64::from(w[1]) << 32))
                .collect()
        };
        for slot in [0, 4, 8] {
            let t = decode(slot);
            for va in [
                0x3ffc,
                0x4000,
                0x7ffc,
                0x8000,
                0xbffc,
                0xc000,
                0xe000,
                0x10000,
                0x10004,
                0x10014,
                0x10018,
                1u64 << 40,
            ] {
                let delta = va.wrapping_sub(t[0]);
                if delta < t[1] {
                    let at = t[2] as usize + delta as usize;
                    assert_eq!(
                        Some(mirror.bytes[at..at + 4].try_into().unwrap()),
                        word(&mirror, va, false)
                    );
                } else if slot == 0 && (0x4000..0xc000).contains(&va) {
                    panic!("lost contiguous MAP span");
                }
            }
        }
        assert_eq!(decode(8), [0; 3]);
        bases[12] = Some(0x8000);
        bases[16] = Some(0x8010);
        let clipped = mirror.buffer_table(&bases, &[(0x8000, 0x8004)]);
        assert_eq!(&clipped[2..4], &[0x4000 - 3, 0]);
        assert_eq!(&clipped[12 * 6..12 * 6 + 6], &[0; 6]);
        assert_eq!(&clipped[16 * 6..16 * 6 + 2], &[0x8004, 0]);
        maps.attr(1, 0x4000, PAGE as u64, GPU_WRITE).unwrap();
        mirror
            .refresh(&maps, &pages, 1, &mut MirrorStats::default())
            .ok()
            .unwrap();
        assert_eq!(&mirror.buffer_table(&bases, &[])[..6], &[0; 6]);
    }
    #[test]
    fn incremental_revisions_refresh_only_dirty_physical_aliases_and_rebuild_permissions() {
        use std::cell::Cell;
        struct Tracked {
            pages: PageImages,
            reads: Cell<u64>,
        }
        impl Backing for Tracked {
            fn revision(&self) -> Option<u64> {
                self.pages.revision()
            }
            fn changes_since(&self, v: u64) -> Option<Vec<(u32, u64, u64)>> {
                self.pages.changes_since(v)
            }
            fn generation(&self, id: u32, off: u64, n: usize) -> Result<Option<u64>, String> {
                self.pages.generation(id, off, n)
            }
            fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
                self.pages.check(id, off, n, w)
            }
            fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
                self.reads.set(self.reads.get() + out.len() as u64);
                self.pages.read(id, off, out)
            }
            fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
                self.pages.write(id, off, data)
            }
        }
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0x4000, PAGE as u64, GPU_READ, 1))
            .unwrap();
        maps.map(1, mapping(0x8000, PAGE as u64, GPU_READ, 1))
            .unwrap();
        maps.map(1, mapping(0xc000, PAGE as u64, GPU_READ, 2))
            .unwrap();
        let mut backing = Tracked {
            pages: PageImages::default(),
            reads: Cell::new(0),
        };
        backing.pages.insert(1, 0, vec![1; PAGE]).unwrap();
        backing.pages.insert(2, 0, vec![2; PAGE]).unwrap();
        let mut mirror = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        backing.reads.set(0);
        let mut stats = MirrorStats::default();
        assert!(mirror
            .refresh(&maps, &backing, 1, &mut stats)
            .unwrap_or_else(|_| panic!("refresh"))
            .is_empty());
        assert_eq!(backing.reads.get(), 0);
        backing.write(1, 4, &[9; 4]).unwrap();
        let dirty = mirror
            .refresh(&maps, &backing, 1, &mut stats)
            .unwrap_or_else(|_| panic!("refresh"));
        assert_eq!(dirty.len(), 2);
        assert_eq!(backing.reads.get(), 2 * super::PAGE as u64);
        assert_eq!(word(&mirror, 0x4004, false), Some([9; 4]));
        assert_eq!(word(&mirror, 0x8004, false), Some([9; 4]));
        assert_eq!(word(&mirror, 0xc004, false), Some([2; 4]));
        maps.attr(1, 0x4007, 1, GPU_WRITE).unwrap();
        mirror
            .refresh(&maps, &backing, 1, &mut stats)
            .unwrap_or_else(|_| panic!("refresh"));
        assert_eq!(word(&mirror, 0x4004, false), None);
        assert_eq!(word(&mirror, 0x8004, false), Some([9; 4]));
        // A fresh backing reusing IDs/offsets never aliases the old generations.
        let mut fresh = PageImages::default();
        fresh.insert(1, 0, vec![3; PAGE]).unwrap();
        fresh.insert(2, 0, vec![4; PAGE]).unwrap();
        mirror
            .refresh(&maps, &fresh, 1, &mut stats)
            .unwrap_or_else(|_| panic!("refresh"));
        assert_eq!(word(&mirror, 0x8004, false), Some([3; 4]));
    }
    #[test]
    fn relocation_reuses_base_and_preserves_import_rebinding() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0x4003, 9, GPU_READ, 1)).unwrap();
        maps.map(1, mapping(0x8000, super::PAGE as u64, GPU_READ, 2))
            .unwrap();
        let mut backing = PageImages::default();
        backing.insert(1, 0, vec![7; 9]).unwrap();
        backing.insert(2, 0, vec![9; super::PAGE]).unwrap();
        let imported = 0x80000000u64;
        let mut mirror = Mirror::layout_with_probe(
            &maps,
            1,
            None,
            |id, _, _| (id == 2).then_some(imported),
            |_, _| {},
        )
        .unwrap_or_else(|_| panic!("mirror"));
        assert_eq!(mirror.copied_bytes, super::PAGE);
        mirror
            .refresh_pieces(&backing, None, &mut MirrorStats::default())
            .unwrap_or_else(|_| panic!("refresh"));
        assert!(!mirror.relocate(0x100000).is_empty());
        let entry = mirror.imported[&0x8000].0 as usize;
        let bytes = mirror.bytes.clone();
        assert!(mirror.relocate(0x100000).is_empty());
        assert_eq!(mirror.bytes, bytes);
        assert!(!mirror.relocate(0x200000).is_empty());
        assert_eq!(
            &mirror.bytes[entry..entry + 8],
            &(imported | 1).to_le_bytes()
        );
        for &(at, value) in &mirror.addresses {
            assert_eq!(
                &mirror.bytes[at..at + 8],
                &(0x200000 + value as u64).to_le_bytes()
            );
        }
        // Losing the shared table rebuilds copy residency at the same heap base.
        mirror.shared_layout = Some(Vec::new());
        let changed = mirror
            .refresh(&maps, &backing, 1, &mut MirrorStats::default())
            .unwrap_or_else(|_| panic!("unbind"));
        assert!(!changed.is_empty());
        assert!(mirror.imported.is_empty());
        assert_eq!(mirror.copied_bytes, 2 * super::PAGE);
        assert!(mirror.relocate(0x200000).is_empty());
        assert_eq!(word(&mirror, 0x8000, false), Some([9; 4]));
    }

    #[test]
    fn map_rebuild_batches_nonresident_sentinels_by_metadata_page() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            mapping(super::PAGE as u64, super::PAGE as u64, GPU_READ, 1),
        )
        .unwrap();
        let mut backing = PageImages::default();
        backing.insert(1, 0, vec![0x5a; super::PAGE]).unwrap();
        let mut mirror = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        mirror.relocate(0x4000);
        // A copied payload materializes the canonical arena beyond metadata;
        // new tables therefore lie within the old vector, the old word-diff path.
        let mut gpu = mirror.bytes.clone();
        let old_metadata = mirror.metadata_bytes;
        let added_pages = 32_768;
        maps.map(
            1,
            mapping(
                2 * super::PAGE as u64,
                added_pages * super::PAGE as u64,
                GPU_READ,
                2,
            ),
        )
        .unwrap();
        let mut stats = MirrorStats::default();
        let changes = mirror
            .refresh_ranges(
                &maps,
                &backing,
                1,
                Some(&[(super::PAGE as u64, super::PAGE as u64 + 4)]),
                &mut stats,
            )
            .unwrap_or_else(|_| panic!("bounded rebuild"));
        assert_eq!(stats.rebuild_maps, 1);
        assert_eq!(mirror.residents.len(), 1);
        assert_eq!(mirror.copied_bytes, super::PAGE);
        let metadata_end = old_metadata
            .max(mirror.metadata_bytes)
            .next_multiple_of(TAIL);
        // One range per changed metadata page, plus the old launch tail.
        assert!(
            changes.len() <= metadata_end / super::PAGE + 1,
            "{} ranges",
            changes.len()
        );
        let changed_pages = gpu[..metadata_end]
            .chunks(super::PAGE)
            .zip(mirror.bytes[..metadata_end].chunks(super::PAGE))
            .filter(|(old, new)| old != new)
            .count();
        let metadata_ranges: Vec<_> = changes
            .iter()
            .copied()
            .filter(|&(at, _)| at < metadata_end)
            .collect();
        assert_eq!(metadata_ranges.len(), changed_pages);
        assert!(metadata_ranges
            .iter()
            .all(|&(at, n)| n <= super::PAGE && at / super::PAGE == (at + n - 1) / super::PAGE));
        assert!(
            metadata_ranges.iter().map(|&(_, n)| n).sum::<usize>() <= changed_pages * super::PAGE
        );
        for p in &mirror.pages[1..] {
            assert_eq!(&mirror.bytes[p.entry..p.entry + 8], &1u64.to_le_bytes());
        }
        // Reconstruct metadata independently with the same bounded selection.
        let mut expected = Mirror::layout_imported(
            &maps,
            &backing,
            1,
            Some(&[(super::PAGE as u64, super::PAGE as u64 + 4)]),
            None,
        )
        .unwrap_or_else(|_| panic!("reference layout"));
        expected.relocate(0x4000);
        assert_eq!(
            &mirror.bytes[..metadata_end],
            &expected.bytes[..metadata_end]
        );
        // Applying only reported ranges must reproduce all canonical bytes,
        // including the unchanged resident payload and the reset launch tail.
        let tail = gpu.len() - TAIL;
        gpu[tail..].fill(0xa5);
        for (at, n) in changes {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(gpu, mirror.bytes);
        assert_eq!(word(&mirror, super::PAGE as u64, false), Some([0x5a; 4]));
    }

    #[test]
    fn layout_rebuild_uploads_changes_and_never_reuses_former_launch_bytes() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        let mut backing = PageImages::default();
        for id in 1..=3 {
            maps.map(
                1,
                mapping(u64::from(id) * PAGE as u64, PAGE as u64, GPU_READ, id),
            )
            .unwrap();
            backing.insert(id, 0, vec![0; PAGE]).unwrap();
        }
        let mut mirror = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        mirror.relocate(0x4000);
        let initial = mirror.bytes.len();
        let mut gpu = mirror.bytes.clone();
        gpu.resize(initial + PAGE, 0);
        let mut stats = MirrorStats::default();
        let mut copied = initial;
        maps.unmap(1, 3 * PAGE as u64, PAGE as u64).unwrap();
        for pass in 0..2 {
            if pass == 1 {
                maps.map(1, mapping(3 * PAGE as u64, PAGE as u64, GPU_READ, 3))
                    .unwrap();
            }
            let old_tail = mirror.bytes.len() - PAGE;
            gpu[old_tail..old_tail + PAGE].fill(0xa5); // status / launch writes
            let changes = mirror
                .refresh(&maps, &backing, 1, &mut stats)
                .unwrap_or_else(|_| panic!("refresh"));
            assert!(mirror.relocate(0x4000).is_empty());
            for (at, n) in changes {
                gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
                copied += n;
            }
            assert_eq!(&gpu[..mirror.bytes.len()], &mirror.bytes);
            assert_eq!(
                word(&mirror, 3 * PAGE as u64, false),
                if pass == 0 { None } else { Some([0; 4]) }
            );
        }
        assert!(
            copied < initial * 2,
            "rebuild must preserve unchanged GPU pages: {copied}"
        );
        backing.write(1, 4, &[9; 4]).unwrap();
        let changes = mirror
            .refresh(&maps, &backing, 1, &mut stats)
            .unwrap_or_else(|_| panic!("refresh"));
        assert_eq!(changes.len(), 1);
        for (at, n) in changes {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(&gpu[..mirror.bytes.len()], &mirror.bytes);
    }

    #[test]
    fn context_permissions_aliases_partial_bytes_and_top_page_are_exact() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.create(2).unwrap();
        let top = (1u64 << 40) - PAGE as u64;
        maps.map(1, mapping(top, PAGE as u64, GPU_READ, 1)).unwrap();
        maps.map(2, mapping(top, PAGE as u64, GPU_READ, 2)).unwrap();
        maps.map(1, mapping(0x4003, 9, GPU_READ, 3)).unwrap();
        maps.map(1, mapping(0x400c, 4, GPU_WRITE, 4)).unwrap();
        maps.map(1, mapping(0x4010, 8, GPU_READ | GPU_WRITE, 3))
            .unwrap();
        // Adjacent readable fragments, backed by different byte ranges, share a
        // word only when *every* byte has read permission. Include a backing offset.
        maps.map(1, mapping(0x5000, 2, GPU_READ, 3)).unwrap();
        let mut adjacent = mapping(0x5002, 2, GPU_READ, 3);
        adjacent.backing_offset = 6;
        maps.map(1, adjacent).unwrap();
        let mut backing = PageImages::default();
        backing.insert(1, 0, vec![0xa5; PAGE]).unwrap();
        backing.insert(2, 0, vec![0x5a; PAGE]).unwrap();
        backing.insert(3, 0, (1..=9).collect()).unwrap();
        // No backing for GPU_WRITE-only mapping: the mirror must never read it.
        let a = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        let b = Mirror::build(&maps, &backing, 2).unwrap_or_else(|_| panic!("mirror"));
        assert_eq!(word(&a, top, false), Some([0xa5; 4]));
        assert_eq!(word(&b, top, false), Some([0x5a; 4]));
        assert_eq!(word(&a, (1 << 40) - 4, false), Some([0xa5; 4]));
        assert_eq!(word(&a, 1 << 40, false), None);
        assert_eq!(word(&a, 0x4000, false), None);
        assert_eq!(word(&a, 0x4004, false), Some([2, 3, 4, 5]));
        assert_eq!(word(&a, 0x4008, false), Some([6, 7, 8, 9]));
        assert_eq!(word(&a, 0x400c, false), None);
        assert_eq!(word(&a, 0x4010, false), Some([1, 2, 3, 4]));
        assert_eq!(word(&a, 0x4014, false), Some([5, 6, 7, 8]));
        assert_eq!(word(&a, 0x4018, false), None);
        assert_eq!(word(&a, 0x5000, false), Some([1, 2, 7, 8]));
        assert_eq!(word(&a, 0x5004, false), None);
        assert_eq!(word(&a, 0x4004, true), None);
        assert_eq!(word(&b, 0x4004, false), None);
        // ATTR revocation and UNMAP are reflected by a new mirror, never cached.
        maps.attr(1, 0x4007, 1, GPU_WRITE).unwrap();
        maps.unmap(1, 0x4017, 1).unwrap();
        let c = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        assert_eq!(word(&c, 0x4004, false), None);
        assert_eq!(word(&c, 0x4014, false), None);
    }
    #[test]
    fn measured_s24_layouts_fit_separate_metadata_copy_and_heap_bounds() {
        for (pages, roots) in [(11906, 8), (11650, 8), (11394, 8), (11266, 7)] {
            let copies = pages * 4 * super::PAGE;
            let metadata = ROOT_BYTES + roots * L2_BYTES + pages * 4 * MASK_BYTES;
            assert!(copies > 128 * 1024 * 1024 && copies < MIRROR_BUDGET);
            assert!(metadata < METADATA_BUDGET);
            assert!(METADATA_BUDGET + copies + TAIL + 65536 * 3 * 4 < DEFERRED_HEAP_BYTES);
        }
    }
    #[test]
    #[ignore = "requires OPGPU_RECT_FRAME; CPU MAP/mirror timing, no GPU"]
    fn private_rectangle_mirror_profile() {
        struct Clock;
        impl crate::clock::Clock for Clock {
            fn elapsed_ns(&mut self) -> u128 {
                1000000
            }
        }
        struct Sink;
        impl crate::Sink for Sink {
            fn event(&mut self, _: crate::Event) {}
            fn log(&mut self, _: crate::Log) {}
        }
        let Some(file) =
            crate::private_capture::file("OPGPU_RECT_FRAME", "draw-textures-06.opgpdump")
        else {
            return;
        };
        let dump = crate::dump::Dump::decode(&std::fs::read(file).unwrap()).unwrap();
        let mut runtime = crate::Runtime::default();
        let mut backing = crate::PageImages::default();
        let begin = std::time::Instant::now();
        dump.replay(&mut runtime, &mut backing, &mut Clock, &mut Sink)
            .unwrap();
        let setup = begin.elapsed();
        let start = std::time::Instant::now();
        let mirror = Mirror::build(&runtime.device.mappings, &backing, 2)
            .unwrap_or_else(|_| panic!("mirror"));
        let elapsed = start.elapsed();
        let readable: Vec<_> = runtime
            .device
            .mappings
            .entries(2)
            .unwrap()
            .iter()
            .filter(|m| m.attr & GPU_READ != 0)
            .cloned()
            .collect();
        let page_set: BTreeSet<_> = readable
            .iter()
            .flat_map(|m| (m.va / PAGE as u64)..((m.va + m.size - 1) / PAGE as u64 + 1))
            .collect();
        eprintln!(
            "private capture: setup_us={} mirror_us={} bytes={} readable_maps={} readable_bytes={} mirrored_pages={} roots={}",
            setup.as_micros(),
            elapsed.as_micros(),
            mirror.bytes.len(),
            readable.len(),
            readable.iter().map(|m| m.size).sum::<u64>(),
            page_set.len(),
            page_set
                .iter()
                .map(|page| page >> 12)
                .collect::<BTreeSet<_>>()
                .len()
        );
    }
    struct PatternBacking {
        size: u64,
        value: u8,
        reads: std::cell::Cell<u64>,
    }
    impl Backing for PatternBacking {
        fn check(&self, id: u32, off: u64, len: usize, _: bool) -> Result<(), String> {
            if id == 1
                && off
                    .checked_add(len as u64)
                    .is_some_and(|hi| hi <= self.size)
            {
                Ok(())
            } else {
                Err("synthetic backing hole".into())
            }
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.check(id, off, out.len(), false)?;
            self.reads.set(self.reads.get() + out.len() as u64);
            out.fill(self.value ^ (off / super::PAGE as u64) as u8);
            Ok(())
        }
        fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
            unreachable!()
        }
    }

    #[test]
    fn three_gib_map_keeps_all_translation_metadata_but_only_bounded_payload() {
        let size = 3 * 1024 * 1024 * 1024;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, size, GPU_READ, 1)).unwrap();
        let backing = PatternBacking {
            size,
            value: 53,
            reads: Default::default(),
        };
        let ranges = [(0, 4), (size - 4, size)];
        let mut m = Mirror::layout_imported(&maps, &backing, 1, Some(&ranges), None)
            .unwrap_or_else(|_| panic!("bounded layout"));
        assert_eq!(m.copied_bytes, 2 * super::PAGE);
        assert_eq!(m.metadata_bytes, ROOT_BYTES + 48 * L2_BYTES);
        assert_eq!(m.bytes.len(), METADATA_BUDGET + 2 * TAIL);
        // Every readable page still has its MAP-derived READ entry. There are
        // no copy slots or fast spans for the proven unreachable middle pages.
        for root in 0..48 {
            let table = ROOT_BYTES + root * L2_BYTES;
            for entry in m.bytes[table..table + COVERAGE_OFFSET].chunks_exact(8) {
                assert_eq!(u64::from_le_bytes(entry.try_into().unwrap()) & 3, 1);
            }
        }
        assert_eq!(m.spans.len(), 2);
        assert_eq!(backing.reads.get(), 0);
        m.refresh_pieces(&backing, Some(&ranges), &mut MirrorStats::default())
            .unwrap_or_else(|_| panic!("bounded refresh"));
        assert_eq!(backing.reads.get(), 2 * super::PAGE as u64);
        assert_eq!(word(&m, 0, false), Some([53; 4]));
        assert_eq!(word(&m, size - 4, false), Some([53 ^ 255; 4]));
        assert_eq!(word(&m, 1 << 26, false), None); // Not resident, not a zero payload.
        let mut stats = MirrorStats::default();
        // A wide read set cannot reuse this sparse layout or silently bind zero.
        assert!(matches!(
            m.refresh_ranges(&maps, &backing, 1, None, &mut stats),
            Err(DrawError::Skip("skipped_shader_mirror_budget"))
        ));
        assert_eq!(backing.reads.get(), 2 * super::PAGE as u64);
        // A failed wide admission leaves the previous bounded mirror coherent.
        assert_eq!(m.copied_bytes, 2 * super::PAGE);
        assert_eq!(word(&m, 0, false), Some([53; 4]));
    }

    #[test]
    fn changing_bounded_sets_evict_payload_instead_of_accumulating_their_union() {
        let window = 129 * 1024 * 1024;
        let size = 2 * window;
        assert!(size > MIRROR_BUDGET as u64);
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, size, GPU_READ, 1)).unwrap();
        let mut backing = PatternBacking {
            size,
            value: 7,
            reads: Default::default(),
        };
        let mut m = Mirror::layout_imported(&maps, &backing, 1, Some(&[]), None)
            .unwrap_or_else(|_| panic!("empty layout"));
        let mut stats = MirrorStats::default();
        for (pass, lo) in [0, window, 0].into_iter().enumerate() {
            backing.value = pass as u8 + 17; // Ordinary untracked guest writes.
            let hi = lo + window;
            m.refresh_ranges(&maps, &backing, 1, Some(&[(lo, hi)]), &mut stats)
                .unwrap_or_else(|_| panic!("draw {pass}"));
            assert_eq!(
                m.copied_bytes,
                if pass == 0 {
                    window as usize
                } else {
                    MIRROR_BUDGET
                }
            );
            assert!(m.bytes.len() <= DEFERRED_HEAP_BYTES);
            assert_eq!(word(&m, lo, false), Some([backing.value; 4]));
            // Inactive pages may stay cached; only pressure evicts their slots.
            assert!(m.copied_bytes <= MIRROR_BUDGET);
        }
        assert_eq!(backing.reads.get(), 3 * window);
        // The same selected page set is a cache hit despite range order,
        // duplicates, or exact sub-page endpoints changing.
        let before = stats.rebuilds;
        m.refresh_ranges(
            &maps,
            &backing,
            1,
            Some(&[
                (super::PAGE as u64, window),
                (0, 4),
                (0, super::PAGE as u64),
            ]),
            &mut stats,
        )
        .unwrap_or_else(|_| panic!("same pages"));
        assert_eq!(stats.rebuilds, before);
        drop(m);
        // Exactly 256 MiB of copies is admitted even with metadata and tail on
        // top. No backing payload needs to be read to make this decision.
        let m =
            Mirror::layout_imported(&maps, &backing, 1, Some(&[(0, MIRROR_BUDGET as u64)]), None)
                .unwrap_or_else(|_| panic!("exact copy budget"));
        assert_eq!(m.copied_bytes, MIRROR_BUDGET);
        assert!(m.bytes.len() > MIRROR_BUDGET);
    }

    #[test]
    fn imported_frames_have_no_copy_slots_and_fast_spans_respect_every_boundary() {
        let page = super::PAGE as u64;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 7 * page, GPU_READ, 1)).unwrap();
        let ranges = [(0, 4 * page), (5 * page, 7 * page)];
        let import = 0x80000000;
        let mut m = Mirror::layout_with_probe(
            &maps,
            1,
            Some(&ranges),
            |_, off, _| match off / page {
                1 => Some(import),
                2 => Some(import + page),
                3 => Some(import + 9 * page),
                _ => None,
            },
            |_, _| {},
        )
        .unwrap_or_else(|_| panic!("mixed layout"));
        assert_eq!(m.copied_bytes, 3 * super::PAGE);
        assert_eq!(m.imported.len(), 3);
        let backing = PatternBacking {
            size: 7 * page,
            value: 17,
            reads: Default::default(),
        };
        let mut stats = MirrorStats::default();
        m.refresh_pieces(&backing, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("refresh"));
        assert_eq!(backing.reads.get(), 3 * page);
        assert_eq!(stats.imported_bytes, 3 * page);
        m.relocate(0x100000);
        assert_eq!(
            m.spans.values().map(|s| (s.0, s.1)).collect::<Vec<_>>(),
            [
                (0, page),
                (page, 3 * page),
                (3 * page, 4 * page),
                (5 * page, 7 * page)
            ]
        );
        let mut bases = [None; crate::buffer_ranges::SLOTS];
        for (i, base) in [0, page, 3 * page, 4 * page, 5 * page]
            .into_iter()
            .enumerate()
        {
            bases[i] = Some(base);
        }
        let table = m.buffer_table(&bases, &[]);
        let decode = |i: usize, field: usize| {
            let at = i * 6 + field * 2;
            u64::from(table[at]) | (u64::from(table[at + 1]) << 32)
        };
        assert_eq!(decode(0, 1), page - 3);
        assert_eq!(decode(1, 1), 2 * page - 3);
        assert_eq!(decode(1, 2).wrapping_add(0x100000), import);
        assert_eq!(decode(2, 1), page - 3);
        assert_eq!(&table[3 * 6..4 * 6], &[0; 6]);
        assert_eq!(decode(4, 1), 2 * page - 3);
        let clipped = m.buffer_table(&bases, &[(2 * page, 2 * page + 4)]);
        assert_eq!(
            u64::from(clipped[8]) | (u64::from(clipped[9]) << 32),
            page - 3
        );
        for (&va, &(entry, address)) in &m.imported {
            assert_eq!(
                &m.bytes[entry as usize..entry as usize + 8],
                &(address | 1).to_le_bytes(),
                "va={va:#x}"
            );
        }
    }

    #[test]
    fn unknown_reads_import_all_pages_before_budgeting_the_remaining_copies() {
        let page = super::PAGE;
        let size = MIRROR_BUDGET + 3 * page;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, size as u64, GPU_READ, 1)).unwrap();
        let mut m = Mirror::layout_with_probe(
            &maps,
            1,
            None,
            |_, off, _| (off < (size - page) as u64).then_some(0x100000000 + off),
            |_, _| {},
        )
        .unwrap_or_else(|_| panic!("import-first wide layout"));
        assert_eq!(m.copied_bytes, page);
        assert_eq!(m.pieces().count(), size / page);
        assert_eq!(m.imported.len(), size / page - 1);
        assert_eq!(m.addresses.len(), size.div_ceil(1 << 26));
        assert_eq!(m.bytes.len(), METADATA_BUDGET + 2 * TAIL);
        let backing = PatternBacking {
            size: size as u64,
            value: 37,
            reads: Default::default(),
        };
        let mut stats = MirrorStats::default();
        m.refresh_pieces(&backing, None, &mut stats)
            .unwrap_or_else(|_| panic!("wide refresh"));
        assert_eq!(stats.refreshed_bytes, page as u64);
        assert_eq!(stats.imported_bytes, (size - page) as u64);
        assert_eq!(backing.reads.get(), page as u64);
        assert_eq!(word(&m, (size - page) as u64, false), Some([37 ^ 2; 4]));
        assert_eq!(m.copy_pieces.len(), 1);
        let selection = m.selected.as_ptr();
        let spans = m.spans.len();
        for attempt in 1..=8 {
            let dirty = m
                .refresh_ranges(&maps, &backing, 1, None, &mut stats)
                .unwrap_or_else(|_| panic!("cached imported wide draw"));
            assert!(dirty.is_empty());
            assert_eq!(m.selected.as_ptr(), selection);
            assert_eq!(m.spans.len(), spans);
            assert_eq!(stats.residency_checked_pages, attempt);
        }
        assert_eq!(stats.imported_bytes, 9 * (size - page) as u64);
        assert_eq!(backing.reads.get(), 9 * page as u64);
    }

    #[test]
    fn partial_imports_keep_exact_coverage_and_incompatible_fragments_copy() {
        let page = super::PAGE as u64;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(3, 9, GPU_READ, 1)).unwrap();
        maps.map(1, mapping(12, 4, GPU_WRITE, 1)).unwrap();
        maps.map(1, mapping(16, 8, GPU_READ, 2)).unwrap();
        maps.map(1, mapping(page + 3, 9, GPU_READ, 1)).unwrap();
        let import = 0x80000000;
        let mut reasons = Vec::new();
        let m = Mirror::layout_with_probe(
            &maps,
            1,
            None,
            |id, _, _| {
                // The first page has incompatible fragments; the second is a
                // permitted partial import with exact byte coverage, as before.
                Some(import + if id == 1 { 3 } else { page + 16 })
            },
            |reason, _| reasons.push(reason),
        )
        .unwrap_or_else(|_| panic!("partial imports"));
        assert_eq!(m.copied_bytes, super::PAGE);
        assert_eq!(m.imported.len(), 1);
        assert!(reasons.contains(&"shader_page_fragments"));
        for va in [0, page] {
            let mask = m
                .addresses
                .iter()
                .find(|(at, _)| *at == ROOT_BYTES + (va / page) as usize * 8 + COVERAGE_OFFSET)
                .unwrap()
                .1;
            for byte in 0..super::PAGE {
                let readable = (3..12).contains(&byte) || (va == 0 && (16..24).contains(&byte));
                assert_eq!(m.bytes[mask + byte / 8] & (1 << (byte % 8)) != 0, readable);
            }
        }
        // ATTR, UNMAP and a new physical MAP invalidate sparse residency as
        // well as coverage, even if their containing page remains selected.
        let backing = PatternBacking {
            size: 2 * page,
            value: 71,
            reads: Default::default(),
        };
        let ranges = [(page, page + 16)];
        let mut m = Mirror::layout_imported(&maps, &backing, 1, Some(&ranges), None)
            .unwrap_or_else(|_| panic!("sparse partial"));
        let mut stats = MirrorStats::default();
        m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("initial"));
        assert_eq!(word(&m, page + 4, false), Some([71; 4]));
        maps.attr(1, page + 7, 1, GPU_WRITE).unwrap();
        m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("ATTR"));
        assert_eq!(word(&m, page + 4, false), None);
        maps.unmap(1, page + 3, 9).unwrap();
        m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("UNMAP"));
        assert_eq!(m.copied_bytes, 0);
        let mut remap = mapping(page + 3, 9, GPU_READ, 1);
        remap.backing_offset = page;
        maps.map(1, remap).unwrap();
        m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("remap"));
        assert_eq!(word(&m, page + 4, false), Some([71 ^ 1; 4]));
    }

    struct CountedPages {
        pages: PageImages,
        reads: std::cell::Cell<usize>,
    }
    impl Backing for CountedPages {
        fn revision(&self) -> Option<u64> {
            self.pages.revision()
        }
        fn changes_since(&self, v: u64) -> Option<Vec<(u32, u64, u64)>> {
            self.pages.changes_since(v)
        }
        fn generation(&self, id: u32, off: u64, n: usize) -> Result<Option<u64>, String> {
            self.pages.generation(id, off, n)
        }
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.pages.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.reads.set(self.reads.get() + out.len());
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, data)
        }
    }

    #[test]
    #[ignore = "requires admitted Vulkan host import; a mirror pins its import windows until it drops"]
    fn mirror_pins_keep_import_windows_until_the_mirror_drops() {
        use std::os::fd::OwnedFd;
        struct Shared {
            file: Arc<OwnedFd>,
            size: u64,
        }
        impl Shared {
            fn region(&self, off: u64, n: usize) -> opgpu_vulkan::SharedRegion {
                opgpu_vulkan::SharedRegion {
                    file: self.file.clone(),
                    region_offset: 0,
                    region_len: self.size,
                    offset: off,
                    len: n,
                }
            }
        }
        impl Backing for Shared {
            fn revision(&self) -> Option<u64> {
                None
            }
            fn changes_since(&self, _: u64) -> Option<Vec<(u32, u64, u64)>> {
                None
            }
            fn check(&self, id: u32, off: u64, n: usize, _: bool) -> Result<(), String> {
                assert_eq!(id, 1);
                assert!(off + n as u64 <= self.size);
                Ok(())
            }
            fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
                Some(vec![(1, 0, self.region(0, 1))])
            }
            fn shared_region(
                &self,
                _: u32,
                off: u64,
                n: usize,
            ) -> Option<opgpu_vulkan::SharedRegion> {
                Some(self.region(off, n))
            }
            fn read(&self, _: u32, _: u64, out: &mut [u8]) -> Result<(), String> {
                out.fill(0);
                Ok(())
            }
            fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
                unreachable!()
            }
        }
        let gpu = opgpu_vulkan::Vk::new().unwrap();
        if !gpu.supports_host_import() {
            eprintln!("SKIP unsupported host import platform");
            return;
        }
        let size = 32 * super::PAGE as u64;
        #[cfg(target_os = "linux")]
        let file: OwnedFd = {
            use std::os::fd::FromRawFd;
            let fd = unsafe {
                libc::memfd_create(
                    c"opgpu-mirror-pins".as_ptr(),
                    libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
                )
            };
            assert!(fd >= 0);
            let file = unsafe { OwnedFd::from_raw_fd(fd) };
            assert_eq!(unsafe { libc::ftruncate(fd, size as libc::off_t) }, 0);
            let seals = libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) }, 0);
            file
        };
        #[cfg(not(target_os = "linux"))]
        let file: OwnedFd = {
            let path =
                std::env::temp_dir().join(format!("opgpu-mirror-pins-{}", std::process::id()));
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            std::fs::remove_file(path).unwrap();
            file.set_len(size).unwrap();
            file.into()
        };
        let backing = Shared {
            file: Arc::new(file),
            size,
        };
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, size, GPU_READ, 1)).unwrap();
        let mut m = Mirror::layout_imported(&maps, &backing, 1, None, Some(&gpu))
            .unwrap_or_else(|_| panic!("wide import"));
        assert_eq!(m.imported.len(), 32);
        let pinned = m.pinned_import_windows();
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].1, 32);
        let window = pinned[0].0;
        let age = |gpu: &opgpu_vulkan::Vk| {
            for _ in 0..opgpu_vulkan::IMPORT_RELEASE_AGE {
                gpu.end_submit();
            }
            gpu.override_memory_scale_for_tests(1);
        };
        age(&gpu);
        assert!(!gpu.import_release_pending(), "the mirror pins its window");
        assert_eq!(gpu.release_idle_import_windows().windows, 0);
        // An UNMAP rebuild inherits the remaining imported pages and pins.
        maps.unmap(1, size / 2, size / 2).unwrap();
        let mut stats = MirrorStats::default();
        m.refresh_imported(&maps, &backing, 1, None, &mut stats, Some(&gpu))
            .unwrap_or_else(|_| panic!("unmap rebuild"));
        assert_eq!(stats.rebuild_maps, 1);
        assert_eq!(m.pinned_import_windows(), vec![(window, 16)]);
        age(&gpu);
        assert_eq!(gpu.release_idle_import_windows().windows, 0);
        drop(m);
        assert!(gpu.import_release_pending());
        let released = gpu.release_idle_import_windows();
        assert_eq!(released.windows, 1);
        assert_eq!(gpu.host_import_stats().regions, 0);
        // A new mirror re-imports and pins a fresh window.
        let m = Mirror::layout_imported(&maps, &backing, 1, None, Some(&gpu))
            .unwrap_or_else(|_| panic!("re-import"));
        let again = m.pinned_import_windows();
        assert_eq!(again.len(), 1);
        assert_ne!(again[0].0, window);
        assert_eq!(again[0].1, 16);
        gpu.override_memory_scale_for_tests(1_000_000);
    }

    #[test]
    fn wide_imports_survive_bounded_switches_without_probes_l2_writes_or_uploads() {
        use std::{cell::Cell, os::fd::OwnedFd};
        struct ImportOracle {
            file: Arc<OwnedFd>,
            size: u64,
            checks: Cell<usize>,
            regions: Cell<usize>,
            imports: Cell<usize>,
        }
        impl Backing for ImportOracle {
            fn revision(&self) -> Option<u64> {
                panic!("a fully imported mirror has no generation consumer")
            }
            fn changes_since(&self, _: u64) -> Option<Vec<(u32, u64, u64)>> {
                panic!("an old copy revision cannot trigger an imported-only harvest")
            }
            fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
                assert_eq!(id, 1);
                assert!(!w);
                assert!(off + n as u64 <= self.size);
                self.checks.set(self.checks.get() + 1);
                Ok(())
            }
            fn shared_region(
                &self,
                _: u32,
                off: u64,
                n: usize,
            ) -> Option<opgpu_vulkan::SharedRegion> {
                self.regions.set(self.regions.get() + 1);
                Some(opgpu_vulkan::SharedRegion {
                    file: self.file.clone(),
                    region_offset: 0,
                    region_len: self.size,
                    offset: off,
                    len: n,
                })
            }
            fn read(&self, _: u32, _: u64, _: &mut [u8]) -> Result<(), String> {
                panic!("import must not copy")
            }
            fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
                unreachable!()
            }
        }
        let size = 3 * 1024 * 1024 * 1024;
        let path =
            std::env::temp_dir().join(format!("opgpu-mirror-import-oracle-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(size).unwrap();
        let backing = ImportOracle {
            file: Arc::new(file.into()),
            size,
            checks: Cell::new(0),
            regions: Cell::new(0),
            imports: Cell::new(0),
        };
        let probe = |id, off, len| {
            backing.check(id, off, len, false).unwrap();
            let region = backing.shared_region(id, off, len).unwrap();
            backing.imports.set(backing.imports.get() + 1);
            // Headless oracle: aligned BDAs with a gap at every import window.
            Some(0x1000_0000_0000 + region.offset + (region.offset >> 28) * super::PAGE as u64)
        };
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, size, GPU_READ, 1)).unwrap();
        let mut m =
            Mirror::layout_with_probe(&maps, 1, None, probe, |_, _| panic!("import fallback"))
                .unwrap_or_else(|_| panic!("initial wide import"));
        let pages = (size / super::PAGE as u64) as usize;
        assert_eq!(backing.checks.get(), pages);
        assert_eq!(backing.regions.get(), pages);
        assert_eq!(backing.imports.get(), pages);
        assert_eq!(m.imported.len(), pages);
        assert!(m.wide_imports_complete);
        assert_eq!(m.copied_bytes, 0);
        // A previous copied selection can leave an aggregate revision behind.
        m.revision = Some(42);
        let pointer = m.bytes.as_ptr();
        let reads = [(0, 4), (size - 4, size)];
        let mut stats = MirrorStats::default();
        let mut elapsed = 0;
        let mut uploads = 0;
        let mut l2_writes = 0;
        for pass in 0..32 {
            let ranges = if pass % 2 == 0 {
                Some(&reads[..])
            } else {
                None
            };
            let start = std::time::Instant::now();
            let mut dirty = m
                .select_with_probe(ranges, probe, |_, _| panic!("reprobe fallback"), &mut stats)
                .unwrap_or_else(|_| panic!("switch"));
            dirty.extend(
                m.refresh_pieces(&backing, ranges, &mut stats)
                    .unwrap_or_else(|_| panic!("refresh")),
            );
            elapsed += start.elapsed().as_nanos();
            l2_writes += dirty
                .iter()
                .filter(|&&(at, _)| at < m.metadata_bytes)
                .count();
            uploads += dirty.len();
            assert!(dirty.is_empty());
            assert_eq!(m.bytes.as_ptr(), pointer);
        }
        assert_eq!(
            (
                backing.checks.get(),
                backing.regions.get(),
                backing.imports.get()
            ),
            (pages, pages, pages)
        );
        assert_eq!(m.imported.len(), pages);
        assert_eq!(stats.refreshed_bytes, 0);
        assert_eq!(stats.residency_checked_pages, 32); // Two bounded pages, zero wide import checks.
        assert_eq!(stats.residency_entered_pages, 0);
        assert_eq!(stats.residency_left_pages, 0);
        assert_eq!((l2_writes, uploads), (0, 0));
        eprintln!(
            "import_switch_cpu map_bytes={size} switches=32 warm_probes=0 l2_writes={l2_writes} uploads={uploads} warm_ns={elapsed}"
        );
    }

    #[test]
    fn bounded_imports_can_complete_wide_admission_without_a_second_catalogue_walk() {
        let page = super::PAGE as u64;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 2 * page, GPU_READ, 1)).unwrap();
        let mut m = Mirror::layout_with_probe(
            &maps,
            1,
            Some(&[(0, 2 * page)]),
            |_, off, _| Some(0x80000000 + off),
            |_, _| panic!("fallback"),
        )
        .unwrap_or_else(|_| panic!("bounded imports"));
        assert!(m.wide_imports_complete);
        let mut stats = MirrorStats::default();
        assert!(m
            .select_with_probe(
                None,
                |_, _, _| panic!("reprobe"),
                |_, _| panic!("fallback"),
                &mut stats
            )
            .unwrap_or_else(|_| panic!("wide"))
            .is_empty());
        assert_eq!(stats.residency_checked_pages, 0);
    }

    #[test]
    fn inactive_copies_reuse_loaded_bytes_and_pressure_evicts_the_least_recent_unpinned_pages() {
        let page = super::PAGE as u64;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 8 * page, GPU_READ, 1)).unwrap();
        let mut backing = CountedPages {
            pages: PageImages::default(),
            reads: Default::default(),
        };
        backing
            .pages
            .insert(1, 0, vec![17; 8 * super::PAGE])
            .unwrap();
        let mut m = Mirror::layout_metadata(&maps, 1).unwrap_or_else(|_| panic!("metadata"));
        m.slots = CopySlots::new(4); // Exercise the production allocator under a small budget.
        let mut stats = MirrorStats::default();
        for range in [(0, 2 * page), (2 * page, 4 * page)] {
            m.refresh_ranges(&maps, &backing, 1, Some(&[range]), &mut stats)
                .unwrap_or_else(|_| panic!("populate"));
        }
        let slot = m.residents[&0].slot;
        let read_bytes = backing.reads.get();
        let dirty = m
            .refresh_ranges(&maps, &backing, 1, Some(&[(0, 2 * page)]), &mut stats)
            .unwrap_or_else(|_| panic!("reenter inactive copy"));
        assert!(dirty.is_empty());
        assert_eq!(backing.reads.get(), read_bytes);
        assert_eq!(m.residents[&0].slot, slot);
        assert_eq!(stats.residency_left_pages, 0);
        m.refresh_ranges(
            &maps,
            &backing,
            1,
            Some(&[(4 * page, 6 * page)]),
            &mut stats,
        )
        .unwrap_or_else(|_| panic!("pressure"));
        assert!(m.residents.contains_key(&0));
        assert!(m.residents.contains_key(&page));
        assert!(!m.residents.contains_key(&(2 * page)));
        assert!(!m.residents.contains_key(&(3 * page)));
        assert_eq!(m.copied_bytes, 4 * super::PAGE);
        assert_eq!(stats.residency_left_pages, 2);
        let read_bytes = backing.reads.get();
        assert!(m
            .refresh_ranges(&maps, &backing, 1, Some(&[(0, 2 * page)]), &mut stats)
            .unwrap_or_else(|_| panic!("reuse pinned survivors"))
            .is_empty());
        assert_eq!(backing.reads.get(), read_bytes);
        backing.write(1, 0, &[91; 4]).unwrap();
        assert!(!m
            .refresh_ranges(&maps, &backing, 1, Some(&[(0, 2 * page)]), &mut stats)
            .unwrap_or_else(|_| panic!("guest write"))
            .is_empty());
        assert_eq!(word(&m, 0, false), Some([91; 4]));
    }

    #[test]
    fn contiguous_slot_runs_survive_churn_and_unrelated_new_root_keeps_loaded_payload() {
        let page = super::PAGE as u64;
        let base = 2 << 26;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(base, 8 * page, GPU_READ, 1)).unwrap();
        let mut backing = CountedPages {
            pages: PageImages::default(),
            reads: Default::default(),
        };
        backing
            .pages
            .insert(1, 0, vec![53; 8 * super::PAGE])
            .unwrap();
        let mut m = Mirror::layout_metadata(&maps, 1).unwrap_or_else(|_| panic!("metadata"));
        m.slots = CopySlots::new(4);
        let mut stats = MirrorStats::default();
        m.refresh_ranges(
            &maps,
            &backing,
            1,
            Some(&[(base, base + 4 * page)]),
            &mut stats,
        )
        .unwrap_or_else(|_| panic!("initial run"));
        let reads = [(base + 4 * page, base + 8 * page)];
        m.refresh_ranges(&maps, &backing, 1, Some(&reads), &mut stats)
            .unwrap_or_else(|_| panic!("churn"));
        let slots: Vec<_> = (4..8)
            .map(|i| m.residents[&(base + i * page)].slot.unwrap())
            .collect();
        assert_eq!(slots, [0, 1, 2, 3]);
        assert_eq!(
            m.spans.values().map(|s| (s.0, s.1)).collect::<Vec<_>>(),
            reads
        );
        m.relocate(0x10000000);
        let pointer = m.bytes.as_ptr();
        let before = backing.reads.get();
        // A lower root moves the old L2 metadata, but cannot move copy slots.
        // No backing is supplied for this proven-unreachable new MAP.
        maps.map(1, mapping(0, page, GPU_READ, 2)).unwrap();
        let dirty = m
            .refresh_ranges(&maps, &backing, 1, Some(&reads), &mut stats)
            .unwrap_or_else(|_| panic!("unrelated MAP"));
        assert_eq!(backing.reads.get(), before);
        assert_eq!(m.bytes.as_ptr(), pointer);
        assert_eq!(
            (4..8)
                .map(|i| m.residents[&(base + i * page)].slot.unwrap())
                .collect::<Vec<_>>(),
            slots
        );
        let payload = m.data_start..m.data_start + m.slots.high_water * super::PAGE;
        assert!(
            dirty
                .iter()
                .all(|&(at, n)| at + n <= payload.start || at >= payload.end),
            "unchanged payload uploaded"
        );
        assert_eq!(word(&m, base + 4 * page, false), Some([53; 4]));
        assert_eq!(stats.reused_bytes, 4 * page);
        assert_eq!(stats.rebuilds, 1);
    }

    #[test]
    fn reused_slots_split_fast_spans_at_noncontiguous_copy_frames() {
        let page = super::PAGE as u64;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 3 * page, GPU_READ, 1)).unwrap();
        let mut m = Mirror::layout_imported(
            &maps,
            &PageImages::default(),
            1,
            Some(&[(0, 4), (2 * page, 2 * page + 4)]),
            None,
        )
        .unwrap_or_else(|_| panic!("initial"));
        let slot = m.residents[&(2 * page)].slot;
        m.select_with_probe(
            Some(&[(0, 3 * page)]),
            |_, _, _| None,
            |_, _| {},
            &mut MirrorStats::default(),
        )
        .unwrap_or_else(|_| panic!("grow"));
        assert_eq!(m.residents[&(2 * page)].slot, slot);
        assert_eq!(
            m.spans.values().map(|s| (s.0, s.1)).collect::<Vec<_>>(),
            [(0, page), (page, 2 * page), (2 * page, 3 * page)]
        );
    }

    #[test]
    fn metadata_catalogue_and_heap_capacity_have_explicit_fixed_bounds() {
        let page = super::PAGE as u64;
        for catalogue in [true, false] {
            let mut maps = Mappings::default();
            maps.create(1).unwrap();
            if catalogue {
                maps.map(
                    1,
                    mapping(0, (MAX_CATALOGUE_PAGES as u64 + 1) * page, GPU_READ, 1),
                )
                .unwrap();
            } else {
                // Few pages spread over enough roots to exceed 64 MiB, even
                // with no resident payload and before allocating L2 tables.
                for root in 0..METADATA_BUDGET / L2_BYTES {
                    maps.map(1, mapping((root as u64) << 26, page, GPU_READ, 1))
                        .unwrap();
                }
            }
            assert!(matches!(
                Mirror::layout_imported(&maps, &PageImages::default(), 1, Some(&[]), None),
                Err(DrawError::Skip("skipped_shader_mirror_metadata_budget"))
            ));
        }
        for extent in [
            ROOT_BYTES + TAIL,
            257 * 1024 * 1024,
            MIRROR_BUDGET + METADATA_BUDGET,
            DEFERRED_HEAP_BYTES,
        ] {
            assert_eq!(
                heap_size(extent, LAUNCH_BUDGET, true).ok(),
                Some(DEFERRED_HEAP_BYTES)
            );
            assert_eq!(heap_size(extent, LAUNCH_BUDGET, false).ok(), Some(extent));
        }
        assert_eq!(DEFERRED_HEAP_BYTES, 336 * 1024 * 1024);
        assert!(matches!(
            heap_size(DEFERRED_HEAP_BYTES + 1, TAIL, true),
            Err(DrawError::Skip("skipped_shader_mirror_launch_budget"))
        ));
        assert!(matches!(
            heap_size(ROOT_BYTES + TAIL, LAUNCH_BUDGET + 1, true),
            Err(DrawError::Skip("skipped_shader_mirror_launch_budget"))
        ));
    }

    #[test]
    fn metadata_refusal_preserves_cache_but_partial_backing_failure_discards_it() {
        let page = super::PAGE as u64;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 2 * page, GPU_READ, 1)).unwrap();
        let mut backing = PageImages::default();
        backing.insert(1, 0, vec![17; super::PAGE]).unwrap();
        let mut cache = None;
        let mut stats = MirrorStats::default();
        Mirror::refresh_cached(
            &mut cache,
            &maps,
            &backing,
            1,
            Some(&[(0, 4)]),
            &mut stats,
            None,
        )
        .unwrap_or_else(|_| panic!("first draw"));
        let pointer = cache.as_ref().unwrap().bytes.as_ptr();
        let mut huge = Mappings::default();
        huge.create(1).unwrap();
        huge.map(
            1,
            mapping(0, (MAX_CATALOGUE_PAGES as u64 + 1) * page, GPU_READ, 1),
        )
        .unwrap();
        assert!(matches!(
            Mirror::refresh_cached(
                &mut cache,
                &huge,
                &backing,
                1,
                Some(&[(0, 4)]),
                &mut stats,
                None
            ),
            Err(DrawError::Skip("skipped_shader_mirror_metadata_budget"))
        ));
        assert_eq!(cache.as_ref().unwrap().bytes.as_ptr(), pointer);
        assert_eq!(stats.rebuilds, 1);
        assert!(Mirror::refresh_cached(
            &mut cache,
            &maps,
            &backing,
            1,
            Some(&[(0, 4)]),
            &mut stats,
            None
        )
        .unwrap_or_else(|_| panic!("reuse"))
        .is_empty());
        // A fault after residency/bytes may have changed must lose its trusted
        // GPU baseline. Only preflighted admission refusals preserve the cache.
        assert!(Mirror::refresh_cached(
            &mut cache,
            &maps,
            &backing,
            1,
            Some(&[(0, 2 * page)]),
            &mut stats,
            None
        )
        .is_err());
        assert!(cache.is_none());
        backing.insert(1, page, vec![53; super::PAGE]).unwrap();
        let dirty = Mirror::refresh_cached(
            &mut cache,
            &maps,
            &backing,
            1,
            Some(&[(0, 2 * page)]),
            &mut stats,
            None,
        )
        .unwrap_or_else(|_| panic!("recovery"));
        assert_eq!(dirty, [(0, cache.as_ref().unwrap().bytes.len())]);
    }

    #[test]
    fn mirror_checks_budget_before_reading_backing() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 65537 * super::PAGE as u64, GPU_READ, 0))
            .unwrap();
        assert!(matches!(
            Mirror::build(&maps, &PageImages::default(), 1),
            Err(DrawError::Skip("skipped_shader_mirror_budget"))
        ));
    }
}

#[cfg(test)]
mod interval_import_tests {
    use super::*;
    #[test]
    fn pending_output_requires_every_consumed_page_to_be_imported() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            crate::Map {
                va: 0x4000,
                size: 3 * PAGE as u64,
                attr: crate::GPU_READ,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut pages = crate::PageImages::default();
        pages.insert(1, 0, vec![0; 3 * PAGE]).unwrap();
        let mirror = Mirror::build(&maps, &pages, 1).unwrap_or_else(|_| panic!("fixture mirror"));
        assert!(!mirror.imports_cover(&[(0x4000, 0x4004)]));
        let mirror = Mirror::layout_with_probe(
            &maps,
            1,
            Some(&[(0x4000, 0x6000)]),
            |_, off, _| Some(0x1000 + off),
            |_, _| {},
        )
        .unwrap_or_else(|_| panic!("fixture imports"));
        assert!(mirror.imports_cover(&[(0x4001, 0x6000)]));
        assert!(!mirror.imports_cover(&[(0x5fff, 0x6001)]));
        assert!(mirror.imports_cover(&[]));
    }
}
