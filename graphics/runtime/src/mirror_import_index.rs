// SPDX-License-Identifier: BSD-2-Clause
//! Layout and committed import residency only; never guest content freshness.

pub(super) const INDEX_BUDGET: usize = 64 * 1024 * 1024;

struct ReadablePiece {
    lo: u64,
    hi: u64,
    // Inclusive byte prefix, preserving separate adjacent MAP fragments.
    bytes: u64,
    page: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ImportedSelection {
    pub pages: u64,
    pub pieces: u64,
    pub bytes: u64,
}

pub(super) struct ImportedRangeIndex {
    pieces: Vec<ReadablePiece>,
    // Fenwick counts over catalogue ordinals (at most 2^20 pages).
    // Every compatible fragment imports with one base, or the page copies.
    imported: Vec<u32>,
}

impl ImportedRangeIndex {
    pub fn new(pages: usize, pieces: usize, budget: usize) -> Option<Self> {
        let tree_len = pages.checked_add(1)?;
        let bytes = pieces
            .checked_mul(std::mem::size_of::<ReadablePiece>())?
            .checked_add(tree_len.checked_mul(std::mem::size_of::<u32>())?)?;
        if bytes > budget {
            return None;
        }
        let mut geometry = Vec::new();
        let mut imported = Vec::new();
        geometry.try_reserve_exact(pieces).ok()?;
        imported.try_reserve_exact(tree_len).ok()?;
        // Include actual capacities in the optional optimization budget.
        if geometry
            .capacity()
            .checked_mul(std::mem::size_of::<ReadablePiece>())?
            .checked_add(
                imported
                    .capacity()
                    .checked_mul(std::mem::size_of::<u32>())?,
            )?
            > budget
        {
            return None;
        }
        imported.resize(tree_len, 0);
        Some(Self {
            pieces: geometry,
            imported,
        })
    }

    pub fn push(&mut self, va: u64, spans: &[(usize, usize)], page: usize) {
        for &(lo, hi) in spans {
            let bytes = self.pieces.last().map_or(0, |p| p.bytes) + (hi - lo) as u64;
            self.pieces.push(ReadablePiece {
                lo: va + lo as u64,
                hi: va + hi as u64,
                bytes,
                page,
            });
        }
    }

    /// Called exactly once for each authoritative import addition/removal.
    pub fn update(&mut self, page: usize, add: bool) {
        let mut at = page + 1;
        while at < self.imported.len() {
            if add {
                self.imported[at] += 1;
            } else {
                self.imported[at] -= 1;
            }
            at += at & at.wrapping_neg();
        }
    }

    pub fn clear_residency(&mut self) {
        self.imported.fill(0);
    }

    fn rank(&self, mut end: usize) -> u64 {
        let mut count = 0;
        while end != 0 {
            count += self.imported[end] as u64;
            end &= end - 1;
        }
        count
    }
    /// Catalogue ordinals only. The caller separately proves that the selected
    /// catalogue contains every virtual page, including pages without reads.
    pub fn covers_pages(&self, first: usize, end: usize) -> bool {
        end < self.imported.len()
            && first <= end
            && self.rank(end) - self.rank(first) == (end - first) as u64
    }

    /// Input must be normalized. Union piece ordinals, then page ordinals:
    /// disjoint byte ranges can touch the same piece or different fragments
    /// of one page. Counters include whole intersecting pieces, just as the walk.
    pub fn query(&self, ranges: &[(u64, u64)]) -> Option<ImportedSelection> {
        let mut selected = ImportedSelection::default();
        let (mut piece_end, mut page_end) = (0, 0);
        for &(lo, hi) in ranges {
            let first = self.pieces.partition_point(|p| p.hi <= lo).max(piece_end);
            let end = self.pieces.partition_point(|p| p.lo < hi);
            if first >= end {
                continue;
            }
            selected.pieces += (end - first) as u64;
            selected.bytes += self.pieces[end - 1].bytes
                - first.checked_sub(1).map_or(0, |i| self.pieces[i].bytes);
            let first_page = self.pieces[first].page.max(page_end);
            let end_page = self.pieces[end - 1].page + 1;
            if first_page < end_page {
                let pages = (end_page - first_page) as u64;
                if self.rank(end_page) - self.rank(first_page) != pages {
                    return None;
                }
                selected.pages += pages;
            }
            piece_end = end;
            page_end = end_page;
        }
        Some(selected)
    }

    #[cfg(test)]
    pub fn storage_bytes(&self) -> usize {
        self.pieces.capacity() * std::mem::size_of::<ReadablePiece>()
            + self.imported.capacity() * std::mem::size_of::<u32>()
    }
}
