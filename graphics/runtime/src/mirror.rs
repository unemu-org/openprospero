// SPDX-License-Identifier: BSD-2-Clause
//! Read-only shader VA mirror. The 8d word walk is followed by exact MAP-byte
//! coverage, so fragmented permissions never become full-page permissions.
use crate::{
    draw::{skip, DrawError},
    Backing, Mappings, GPU_READ,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PAGE: usize = 4096;
const TAIL: usize = 16384;
pub(crate) const ROOT_BYTES: usize = 262144;
// The first half is the ordinary 8d L2 table. The second half holds pointers
// to 512-byte read-coverage bitmaps; zero means a fully readable page.
pub(crate) const COVERAGE_OFFSET: usize = 131072;
const L2_BYTES: usize = 262144;
pub(crate) const MIRROR_BUDGET: usize = 256 * 1024 * 1024;
const MASK_BYTES: usize = PAGE / 8;

#[derive(Clone, Copy, Default, Debug)]
pub struct MirrorStats {
    pub rebuilds: u64,
    pub refreshed_bytes: u64,
    pub reused_bytes: u64,
    pub checked_pieces: u64,
    pub changed_pieces: u64,
    pub bounded_draws: u64,
    pub wide_draws: u64,
    pub imported_bytes: u64,
}
struct Piece {
    id: u32,
    off: u64,
    va: u64,
    offset: usize,
    len: usize,
    version: Option<u64>,
    loaded: bool,
}
pub(crate) struct Mirror {
    ctx: u32,
    maps: Vec<crate::Map>,
    pieces: Vec<Piece>,
    spans: Vec<(u64, u64, usize)>,
    by_backing: BTreeMap<(u32, u64), Vec<usize>>,
    revision: Option<u64>,
    readable: u64,
    base: Option<u64>,
    pub bytes: Vec<u8>,
    pub addresses: Vec<(usize, usize)>,
    imported: BTreeMap<usize, (u64, u64)>,
    shared_layout: Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>>,
}
impl Mirror {
    /// Host offsets, with an exclusive limit for aligned four-byte accesses.
    /// A zero limit means unresolved. The actual GPU VA is always rechecked;
    /// hints derived from conditional/dynamic descriptors cannot grant access.
    pub fn buffer_table(
        &self,
        bases: &[Option<u64>; crate::buffer_ranges::SLOTS],
        aliases: &[(u64, u64)],
    ) -> Vec<u32> {
        bases
            .iter()
            .flat_map(|base| {
                let range = base.and_then(|base| {
                    let i = self.spans.partition_point(|s| s.0 <= base);
                    i.checked_sub(1)
                        .and_then(|i| self.spans.get(i))
                        .filter(|s| base < s.1)
                });
                let range = range.and_then(|&(mut lo, mut hi, mut offset)| {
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
                    (hi <= 1u64 << 40).then_some((lo, hi, offset))
                });
                let values = if let Some((lo, hi, offset)) = range {
                    let imported = self
                        .imported
                        .range(..=offset)
                        .next_back()
                        .filter(|(start, _)| offset < **start + PAGE)
                        .map(|(start, (_, address))| address + (offset - start) as u64);
                    // The shader adds the root heap address. Wrapping subtraction
                    // retains that ABI for imported, absolute device addresses.
                    let value = imported.map_or(offset as u64, |address| {
                        address.wrapping_sub(self.base.unwrap_or(0))
                    });
                    [lo, (hi - lo).saturating_sub(3), value]
                } else {
                    [0; 3]
                };
                values
                    .into_iter()
                    .flat_map(|v| [v as u32, (v >> 32) as u32])
            })
            .collect()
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
    /// Ranges are a complete conservative read set, never descriptor hints.
    /// None is the explicit full-MAP fallback for an unbounded shader. Pages
    /// outside a bounded set retain cached bytes, but are refreshed before a
    /// later draw can use them, even if that draw has the same backing revision.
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
    pub fn refresh_imported(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        if self.ctx != ctx || self.maps != maps.entries(ctx)? {
            let mut next = Self::layout(maps, ctx)?;
            next.bind_imports(backing, gpu)?;
            next.refresh_pieces(backing, ranges, stats)?;
            if let Some(base) = self.base {
                next.relocate(base);
            }
            // Layout changes can move guest pages over the former launch tail.
            // Compare only the old immutable prefix: GPU status and launch
            // uploads invalidate every byte at and beyond its end, even if the
            // canonical CPU bytes happen to match the new zero-filled page.
            let valid = self.bytes.len() - TAIL;
            let mut changed: Vec<(usize, usize)> = Vec::new();
            let mut append = |at: usize, len: usize| {
                if let Some(last) = changed.last_mut().filter(|p| p.0 + p.1 == at) {
                    last.1 += len;
                } else {
                    changed.push((at, len));
                }
            };
            for (i, bytes) in next.bytes.chunks(PAGE).enumerate() {
                let at = i * PAGE;
                if at + bytes.len() > valid {
                    // The old launch area and newly exposed storage have no
                    // trusted GPU baseline, even when canonical bytes are zero.
                    append(at, bytes.len());
                } else if self.bytes.get(at..at + bytes.len()) != Some(bytes) {
                    // Initial sparse uploads are small. Rebuilding a MAP must
                    // not stage an entire table/data page for a few changed
                    // pointers or instructions in the immutable mirror prefix.
                    for (word, new) in bytes.chunks_exact(4).enumerate() {
                        let off = at + word * 4;
                        if self.bytes[off..off + 4] != *new {
                            append(off, 4);
                        }
                    }
                }
            }
            *self = next;
            stats.rebuilds += 1;
            return Ok(changed);
        }
        let mut changed = self.bind_imports(backing, gpu)?;
        changed.extend(self.refresh_pieces(backing, ranges, stats)?);
        Ok(changed)
    }
    fn bind_imports(
        &mut self,
        backing: &impl Backing,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let layout = if gpu.is_some() {
            backing.shared_regions()
        } else {
            None
        };
        if let Some(gpu) = gpu {
            if layout.is_none() {
                gpu.record_host_import_fallback("no_shared_region_table", 0);
            }
        }
        let equal = match (&layout, &self.shared_layout) {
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
        };
        if equal {
            return Ok(Vec::new());
        }
        let gpu = if layout.is_some() { gpu } else { None };
        let mut next = BTreeMap::new();
        let mut index = 0;
        while index < self.pieces.len() {
            let page_offset = self.pieces[index].offset / PAGE * PAGE;
            let end = self.pieces[index..]
                .partition_point(|p| p.offset / PAGE * PAGE == page_offset)
                + index;
            let mut physical = None;
            let mut compatible = gpu.is_some();
            for p in &self.pieces[index..end] {
                if backing.check(p.id, p.off, p.len, false).is_err() {
                    // Admission is an optimization probe, not a new speculative
                    // guest read. Only the proven read set may fault a draw.
                    compatible = false;
                    if let Some(gpu) = gpu {
                        gpu.record_host_import_fallback("shader_backing_hole", p.len);
                    }
                    continue;
                }
                let import = gpu.and_then(|gpu| match backing.shared_region(p.id, p.off, p.len) {
                    Some(region) => gpu.import_shared(&region),
                    None => {
                        gpu.record_host_import_fallback("backing_range_unavailable", p.len);
                        None
                    }
                });
                if let Some(import) = import {
                    let base = import
                        .address()
                        .checked_sub((p.offset - page_offset) as u64);
                    if base.is_none() || base.is_some_and(|b| b & (PAGE as u64 - 1) != 0) {
                        compatible = false;
                        gpu.unwrap()
                            .record_host_import_fallback("shader_frame_alignment", p.len);
                    }
                    if physical.is_some_and(|old| Some(old) != base) {
                        compatible = false;
                        gpu.unwrap()
                            .record_host_import_fallback("shader_page_fragments", p.len);
                    }
                    physical = base;
                } else {
                    compatible = false;
                }
            }
            if compatible {
                let p = &self.pieces[index];
                let va = p.va - (p.offset - page_offset) as u64;
                let root = self
                    .addresses
                    .iter()
                    .find(|(at, _)| *at == (va >> 26) as usize * 8)
                    .unwrap()
                    .1;
                let entry = root + ((va >> 12) & 16383) as usize * 8;
                next.insert(page_offset, (entry as u64, physical.unwrap()));
            }
            index = end;
        }
        let mut changed = Vec::new();
        for (&page, &(entry, _)) in &self.imported {
            if !next.contains_key(&page) {
                // A replaced physical table may lose importability without any
                // process MAP changes. Force the ordinary page to refresh.
                for p in self
                    .pieces
                    .iter_mut()
                    .filter(|p| p.offset / PAGE * PAGE == page)
                {
                    p.loaded = false;
                    p.version = None;
                }
                let value = self.base.unwrap_or(0) + page as u64 + 1;
                self.bytes[entry as usize..entry as usize + 8]
                    .copy_from_slice(&value.to_le_bytes());
                changed.push((entry as usize, 8));
            }
        }
        for (&_, &(entry, address)) in &next {
            let value = (address | 1).to_le_bytes();
            if self.bytes[entry as usize..entry as usize + 8] != value {
                self.bytes[entry as usize..entry as usize + 8].copy_from_slice(&value);
                changed.push((entry as usize, 8));
            }
        }
        if self.imported != next {
            self.revision = None;
        }
        self.imported = next;
        self.shared_layout = layout;
        // Restrict hints to ranges with one translation. Mirror payload and
        // imported addresses must never be combined into a contiguous span.
        self.spans.clear();
        for p in &self.pieces {
            let page = p.offset / PAGE * PAGE;
            let merge = self.spans.last().is_some_and(|last| {
                if last.1 != p.va || last.2 + (last.1 - last.0) as usize != p.offset {
                    return false;
                }
                let previous = self
                    .imported
                    .get(&(last.2 / PAGE * PAGE))
                    .map(|(_, address)| address + (last.2 % PAGE) as u64 + (last.1 - last.0));
                let current = self
                    .imported
                    .get(&page)
                    .map(|(_, address)| address + (p.offset % PAGE) as u64);
                previous == current
            });
            if merge {
                self.spans.last_mut().unwrap().1 += p.len as u64;
            } else {
                self.spans.push((p.va, p.va + p.len as u64, p.offset));
            }
        }
        Ok(changed)
    }
    fn refresh_pieces(
        &mut self,
        backing: &impl Backing,
        ranges: Option<&[(u64, u64)]>,
        stats: &mut MirrorStats,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let revision = backing.revision();
        if ranges.is_none() && revision.is_some() && revision == self.revision {
            stats.reused_bytes += self.readable;
            return Ok(Vec::new());
        }
        let dirty = if ranges.is_none() {
            self.revision.and_then(|v| backing.changes_since(v))
        } else {
            None
        };
        let candidates: Vec<usize> = if let Some(ranges) = ranges {
            let mut indices = BTreeSet::new();
            for &(lo, hi) in ranges {
                let start = self.pieces.partition_point(|p| p.va + p.len as u64 <= lo);
                for (i, _) in self
                    .pieces
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take_while(|(_, p)| p.va < hi)
                {
                    indices.insert(i);
                }
            }
            indices.into_iter().collect()
        } else if let Some(dirty) = dirty {
            let mut indices = BTreeSet::new();
            for (id, lo, hi) in dirty {
                for (_, pieces) in self
                    .by_backing
                    .range((id, lo / PAGE as u64)..(id, hi.div_ceil(PAGE as u64)))
                {
                    indices.extend(pieces.iter().copied());
                }
            }
            indices.into_iter().collect()
        } else {
            (0..self.pieces.len()).collect()
        };
        let mut changed = Vec::new();
        for index in candidates {
            let piece = &mut self.pieces[index];
            stats.checked_pieces += 1;
            if self.imported.contains_key(&(piece.offset / PAGE * PAGE)) {
                stats.imported_bytes += piece.len as u64;
                continue;
            }
            let version = backing
                .generation(piece.id, piece.off, piece.len)
                .map_err(|e| crate::Fault::address(piece.va, piece.len as u64, e))?;
            if piece.loaded && version.is_some() && version == piece.version {
                stats.reused_bytes += piece.len as u64;
                continue;
            }
            backing
                .check(piece.id, piece.off, piece.len, false)
                .map_err(|e| crate::Fault::address(piece.va, piece.len as u64, e))?;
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
            }
            stats.refreshed_bytes += piece.len as u64;
            piece.version = version;
            piece.loaded = true;
        }
        // A partial refresh cannot advance the global "all pieces current"
        // revision: a subsequent draw may need a previously unselected page.
        if ranges.is_none() {
            self.revision = revision;
        }
        Ok(changed)
    }

    pub fn relocate(&mut self, base: u64) -> Vec<(usize, usize)> {
        // Layout rebuilds relocate the new table before replacing this mirror;
        // bind_imports writes changed entries using the current base itself.
        // A reused heap therefore needs neither a pointer walk nor a temporary
        // set containing every imported page on each draw.
        if self.base == Some(base) {
            return Vec::new();
        }
        let mut changed = Vec::new();
        let imported_entries: BTreeSet<_> = self.imported.values().map(|v| v.0 as usize).collect();
        for &(at, value) in &self.addresses {
            if imported_entries.contains(&at) {
                continue;
            }
            let bytes = (base + value as u64).to_le_bytes();
            if self.bytes[at..at + 8] != bytes {
                self.bytes[at..at + 8].copy_from_slice(&bytes);
                changed.push((at, 8));
            }
        }
        self.base = Some(base);
        changed
    }

    #[cfg(test)]
    pub fn build(maps: &Mappings, backing: &impl Backing, ctx: u32) -> Result<Self, DrawError> {
        let mut mirror = Self::layout(maps, ctx)?;
        mirror.refresh_pieces(backing, None, &mut MirrorStats::default())?;
        Ok(mirror)
    }

    pub fn layout(maps: &Mappings, ctx: u32) -> Result<Self, DrawError> {
        // Lay out all readable MAPs so genuine dynamic reads retain their exact
        // page walk. Only the proven read set is populated before each draw.
        // Keep segments at their actual offsets; do not round a MAP's permission.
        let mut pages: BTreeMap<u64, Vec<(usize, usize)>> = BTreeMap::new();
        for m in maps.entries(ctx)?.iter().filter(|m| m.attr & GPU_READ != 0) {
            let end = m.va + m.size;
            let mut page = m.va & !(PAGE as u64 - 1);
            while page < end {
                pages.entry(page).or_default().push((
                    (m.va.max(page) - page) as usize,
                    (end.min(page + PAGE as u64) - page) as usize,
                ));
                if pages.len() > MIRROR_BUDGET / PAGE {
                    return skip("skipped_shader_mirror_budget");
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
        let data_start = ROOT_BYTES + roots.len() * L2_BYTES;
        let mask_start = data_start + pages.len() * PAGE;
        let size = mirror_size(pages.len(), roots.len(), partial);
        if size > MIRROR_BUDGET {
            return skip("skipped_shader_mirror_budget");
        }
        let mut bytes = vec![0; size];
        let mut addresses = Vec::new();
        let mut pieces = Vec::new();
        let mut tables = BTreeMap::new();
        for (i, root) in roots.into_iter().enumerate() {
            let offset = ROOT_BYTES + i * L2_BYTES;
            tables.insert(root, offset);
            addresses.push((root as usize * 8, offset));
        }
        let mut mask_at = mask_start;
        for (i, (va, spans)) in pages.into_iter().enumerate() {
            let offset = data_start + i * PAGE;
            let entry = tables[&(va >> 26)] + ((va >> 12) & 16383) as usize * 8;
            // READ only, even if a guest MAP is also writable. The additional
            // coverage check in GraphicsAbi::mem_word is mandatory on this table.
            addresses.push((entry, offset + 1));
            let partial = !full(&spans);
            if partial {
                addresses.push((entry + COVERAGE_OFFSET, mask_at));
            }
            for (lo, hi) in spans {
                let mut dst = offset + lo;
                for (id, off, len) in maps.read_segments(ctx, va + lo as u64, hi - lo)? {
                    pieces.push(Piece {
                        id,
                        off,
                        va: va + (dst - offset) as u64,
                        offset: dst,
                        len,
                        version: None,
                        loaded: false,
                    });
                    dst += len;
                }
                if partial {
                    set_coverage(&mut bytes[mask_at..mask_at + MASK_BYTES], lo, hi);
                }
            }
            if partial {
                mask_at += MASK_BYTES;
            }
        }
        let mut by_backing: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (i, p) in pieces.iter().enumerate() {
            for page in p.off / PAGE as u64..(p.off + p.len as u64).div_ceil(PAGE as u64) {
                by_backing.entry((p.id, page)).or_default().push(i);
            }
        }
        let readable = pieces.iter().map(|p| p.len as u64).sum();
        let mut spans: Vec<(u64, u64, usize)> = Vec::new();
        for p in &pieces {
            if let Some(last) = spans
                .last_mut()
                .filter(|s| s.1 == p.va && s.2 + (s.1 - s.0) as usize == p.offset)
            {
                last.1 += p.len as u64;
            } else {
                spans.push((p.va, p.va + p.len as u64, p.offset));
            }
        }

        Ok(Self {
            bytes,
            addresses,
            pieces,
            spans,
            ctx,
            maps: maps.entries(ctx)?.to_vec(),
            by_backing,
            revision: None,
            readable,
            base: None,
            imported: BTreeMap::new(),
            shared_layout: None,
        })
    }
}

/// Count all metadata, byte-coverage masks and the fault/launch tail before
/// allocation. The caller also accounts for its bounded expanded index stream.
fn mirror_size(pages: usize, roots: usize, partial: usize) -> usize {
    (ROOT_BYTES + roots * L2_BYTES + pages * PAGE + partial * MASK_BYTES).next_multiple_of(TAIL)
        + TAIL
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
            "unchanged generation does not read A"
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
            let maps = &runtime.mappings;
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
                let (reads, _) = read_set(maps, &backing, 2, &d, &programs, &subs, &[])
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
                for p in &bounded.pieces {
                    if reads.bounded().is_none_or(|ranges| {
                        ranges
                            .iter()
                            .any(|&(lo, hi)| p.va < hi && lo < p.va + p.len as u64)
                    }) {
                        assert_eq!(
                            &bounded.bytes[p.offset..p.offset + p.len],
                            &full.bytes[p.offset..p.offset + p.len],
                            "submit {submit} draw {draws} va={:#x}",
                            p.va
                        );
                    }
                }
                draws += 1;
            }
            eprintln!("volatile mirror submit={submit} draws={draws} before_bytes={} after_bytes={} bounded={} wide={} reasons={reasons:?}", old.refreshed_bytes, new.refreshed_bytes, new.bounded_draws, new.wide_draws);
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
        let frame = fixup(at)? & !(super::PAGE - 1);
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
        maps.map(1, mapping(0x8000, PAGE as u64, GPU_READ, 2))
            .unwrap();
        let mut backing = PageImages::default();
        backing.insert(1, 0, vec![7; 9]).unwrap();
        backing.insert(2, 0, vec![9; PAGE]).unwrap();
        let mut mirror = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        assert!(!mirror.relocate(0x100000).is_empty());

        // Seed the absolute page entry written by bind_imports, without a GPU.
        let root = ROOT_BYTES;
        let entry = root + (0x8000 >> 12) * 8;
        let page = mirror.addresses.iter().find(|p| p.0 == entry).unwrap().1 - 1;
        let imported = 0x80000001u64;
        mirror.imported.insert(page, (entry as u64, imported & !1));
        mirror.bytes[entry..entry + 8].copy_from_slice(&imported.to_le_bytes());
        mirror.shared_layout = Some(Vec::new());
        let bytes = mirror.bytes.clone();
        assert!(mirror.relocate(0x100000).is_empty());
        assert_eq!(mirror.bytes, bytes);

        // Moving the heap relocates roots, fallback pages and coverage masks,
        // while the imported address remains absolute.
        assert!(!mirror.relocate(0x200000).is_empty());
        for &(at, value) in &mirror.addresses {
            let expected = if at == entry {
                imported
            } else {
                0x200000 + value as u64
            };
            assert_eq!(&mirror.bytes[at..at + 8], &expected.to_le_bytes());
        }
        // Losing importability updates the entry immediately at the same base;
        // no later relocation walk is needed to repair it.
        let changed = mirror
            .bind_imports(&backing, None)
            .unwrap_or_else(|_| panic!("unbind"));
        assert_eq!(changed, vec![(entry, 8)]);
        assert!(mirror.relocate(0x200000).is_empty());
        assert_eq!(
            &mirror.bytes[entry..entry + 8],
            &(0x200000 + page as u64 + 1).to_le_bytes()
        );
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
    fn measured_s24_layouts_fit_the_new_bound_including_all_partial_masks() {
        for (pages, roots) in [(11906, 8), (11650, 8), (11394, 8), (11266, 7)] {
            assert!(mirror_size(pages * 4, roots, 0) > 128 * 1024 * 1024);
            // Even one mask on every page, plus maximum admitted index data,
            // fits. The measured maps coalesce to mostly full pages.
            assert!(mirror_size(pages * 4, roots, pages * 4) + 65536 * 3 * 4 < MIRROR_BUDGET);
        }
        assert_eq!(mirror_size(11906 * 4, 8, 0), 197443584);
        assert!(mirror_size(16384 * 4, 1, 0) > MIRROR_BUDGET);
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
        let mirror =
            Mirror::build(&runtime.mappings, &backing, 2).unwrap_or_else(|_| panic!("mirror"));
        let elapsed = start.elapsed();
        let readable: Vec<_> = runtime
            .mappings
            .entries(2)
            .unwrap()
            .iter()
            .filter(|m| m.attr & GPU_READ != 0)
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
            page_set.iter().map(|page| page >> 12).collect::<BTreeSet<_>>().len()
        );
    }
    #[test]
    fn mirror_checks_budget_before_reading_backing() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 32769 * PAGE as u64, GPU_READ, 0))
            .unwrap();
        assert!(matches!(
            Mirror::build(&maps, &PageImages::default(), 1),
            Err(DrawError::Skip("skipped_shader_mirror_budget"))
        ));
    }
}
