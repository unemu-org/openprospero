// SPDX-License-Identifier: BSD-2-Clause
//! Read-only accounting for refused draws, including retained import probes.
use crate::{buffer_ranges::ReadSet, mirror::PAGE, Backing, Map, GPU_READ};
use opgpu_vulkan::SharedImportStatus;
use std::collections::BTreeSet;

pub(crate) fn should_report(refusals: u64) -> bool {
    (1..=64).contains(&refusals) || (refusals != 0 && refusals.is_multiple_of(1000))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PageCounts {
    pub imported: u64,
    pub eligible_unknown: u64,
    pub copy: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub readable_bytes: u64,
    pub readable_pages: u64,
    pub read_bytes: Option<u64>,
    pub read_pages: Option<u64>,
    pub readable: PageCounts,
    // Bounded readable pages, or all readable pages for a wide/None read set.
    pub selected: PageCounts,
    pub metadata_bytes: u64,
    pub l2_tables: usize,
    pub selected_l2_tables: usize,
}
impl Summary {
    /// Payload storage in 4 KiB copy slots, excluding tables, coverage masks,
    /// launch data and indices. Unknown imports give a range, not a promise.
    pub fn copy_bytes(&self) -> (u64, u64) {
        (
            self.selected.copy * PAGE as u64,
            (self.selected.copy + self.selected.eligible_unknown) * PAGE as u64,
        )
    }
}

pub(crate) struct FragmentImport {
    file: usize,
    offset: u64,
    status: SharedImportStatus,
}

pub(crate) fn inspect(
    maps: &[Map],
    reads: &ReadSet,
    backing: &impl Backing,
    gpu: Option<&opgpu_vulkan::Vk>,
) -> Summary {
    summarize(maps, reads, |m, va, len| {
        let gpu = gpu?;
        let off = m.backing_offset + (va - m.va);
        // Match mirror admission without faulting the draw or reading bytes.
        backing.check(m.backing, off, len, false).ok()?;
        let region = backing.shared_region(m.backing, off, len)?;
        Some(FragmentImport {
            file: std::sync::Arc::as_ptr(&region.file) as usize,
            offset: region.offset,
            status: gpu.shared_import_status(&region),
        })
    })
}

#[derive(Default)]
struct PageAdmission {
    physical: Option<(usize, u64)>,
    address: Option<u64>,
    unknown: bool,
    copy: bool,
    selected: bool,
    covered_bytes: u64,
}
impl PageAdmission {
    fn add(&mut self, fragment: Option<FragmentImport>, within: u64) {
        let Some(fragment) = fragment else {
            self.copy = true;
            return;
        };
        let Some(base) = fragment.offset.checked_sub(within) else {
            self.copy = true;
            return;
        };
        let physical = (fragment.file, base);
        if self.physical.is_some_and(|old| old != physical) || base % PAGE as u64 != 0 {
            self.copy = true;
        }
        self.physical = Some(physical);
        match fragment.status {
            SharedImportStatus::Copy => self.copy = true,
            SharedImportStatus::EligibleUnknown => self.unknown = true,
            SharedImportStatus::Imported { address } => {
                let address = address.checked_sub(within);
                if address.is_none_or(|a| a % PAGE as u64 != 0)
                    || self.address.is_some_and(|a| Some(a) != address)
                {
                    self.copy = true;
                }
                self.address = address;
            }
        }
    }
    fn count(&self, counts: &mut PageCounts) {
        if self.copy {
            counts.copy += 1;
        } else if self.unknown {
            counts.eligible_unknown += 1;
        } else {
            counts.imported += 1;
        }
    }
}

fn union(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (lo, hi) in ranges.into_iter().filter(|(lo, hi)| lo < hi) {
        if let Some(last) = merged.last_mut().filter(|r| lo <= r.1) {
            last.1 = last.1.max(hi);
        } else {
            merged.push((lo, hi));
        }
    }
    merged
}

fn summarize(
    maps: &[Map],
    reads: &ReadSet,
    mut probe: impl FnMut(&Map, u64, usize) -> Option<FragmentImport>,
) -> Summary {
    let ranges = reads.bounded().map(|r| union(r.to_vec()));
    let read_pages = ranges.as_ref().map(|r| {
        union(
            r.iter()
                .map(|&(lo, hi)| (lo / PAGE as u64, hi.div_ceil(PAGE as u64)))
                .collect(),
        )
    });
    let mut summary = Summary {
        read_bytes: ranges
            .as_ref()
            .map(|r| r.iter().map(|(lo, hi)| hi - lo).sum()),
        read_pages: read_pages
            .as_ref()
            .map(|r| r.iter().map(|(lo, hi)| hi - lo).sum()),
        ..Summary::default()
    };
    let mut roots = BTreeSet::new();
    let mut selected_roots = BTreeSet::new();
    let mut finish = |page: u64, admission: &PageAdmission| {
        summary.readable_pages += 1;
        if admission.covered_bytes != PAGE as u64 {
            summary.metadata_bytes += (PAGE / 8) as u64;
        }
        admission.count(&mut summary.readable);
        roots.insert(page >> 26);
        if admission.selected {
            admission.count(&mut summary.selected);
            selected_roots.insert(page >> 26);
        }
    };
    // MAPs are sorted and non-overlapping. Stream page fragments so a 3 GiB
    // aperture never allocates a diagnostic mirror or a per-page catalogue.
    let mut current = None;
    let mut admission = PageAdmission::default();
    for m in maps.iter().filter(|m| m.attr & GPU_READ != 0) {
        summary.readable_bytes += m.size;
        let mut va = m.va;
        let end = m.va + m.size;
        while va < end {
            let page = va / PAGE as u64 * PAGE as u64;
            if current != Some(page) {
                if let Some(old) = current {
                    finish(old, &admission);
                }
                current = Some(page);
                admission = PageAdmission::default();
            }
            let hi = end.min(page + PAGE as u64);
            // A read in an unreadable hole does not select unrelated readable
            // fragments on the same page. Raw read-set counts above retain it.
            admission.selected |= ranges.as_ref().is_none_or(|ranges| {
                let n = ranges.partition_point(|r| r.1 <= va);
                ranges.get(n).is_some_and(|r| r.0 < hi)
            });
            admission.covered_bytes += hi - va;
            admission.add(probe(m, va, (hi - va) as usize), va - page);
            va = hi;
        }
    }
    if let Some(page) = current {
        finish(page, &admission);
    }
    summary.l2_tables = roots.len();
    summary.metadata_bytes +=
        (crate::mirror::ROOT_BYTES + roots.len() * crate::mirror::L2_BYTES) as u64;
    summary.selected_l2_tables = selected_roots.len();
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_reports_first_64_then_every_thousandth() {
        let reports: Vec<_> = (0..=2001).filter(|&n| should_report(n)).collect();
        assert_eq!(reports, (1..=64).chain([1000, 2000]).collect::<Vec<_>>());
    }

    #[test]
    fn summary_counts_unique_pages_fragments_unknown_imports_and_bounded_copies() {
        let page = PAGE as u64;
        let far = 1 << 26;
        let map = |va, size, backing, attr| Map {
            va,
            size,
            backing,
            attr,
            backing_offset: va,
        };
        let maps = vec![
            map(0, page / 2, 1, GPU_READ),
            map(page / 2, page / 2, 1, GPU_READ),
            map(page, page, 2, GPU_READ),
            map(2 * page, page, 3, GPU_READ),
            map(3 * page, page, 4, GPU_READ),
            map(4 * page, page, 5, crate::GPU_WRITE),
            // Two partial readable fragments with incompatible physical pages.
            map(far, 4, 1, GPU_READ),
            map(far + 8, 4, 2, GPU_READ),
        ];
        let probe = |m: &Map, va, _| match m.backing {
            3 => None,
            _ => Some(FragmentImport {
                file: m.backing as usize,
                offset: va,
                status: match m.backing {
                    1 => SharedImportStatus::Imported {
                        address: va + 0x1000,
                    },
                    2 => SharedImportStatus::EligibleUnknown,
                    _ => SharedImportStatus::Copy, // Cached failure/ineligible.
                },
            }),
        };
        let mut reads = ReadSet::default();
        // Overlaps and two disjoint reads on the same page count only once.
        reads.ranges = vec![
            (0, 8),
            (4, 12),
            (16, 20),
            (page, page + 4),
            (2 * page, 2 * page + 4),
            (far, far + 12),
            (far + page, far + page + 4),
        ];
        let summary = summarize(&maps, &reads, probe);
        assert_eq!(summary.readable_bytes, 4 * page + 8);
        assert_eq!(summary.readable_pages, 5);
        assert_eq!(summary.read_bytes, Some(40));
        assert_eq!(summary.read_pages, Some(5)); // Includes an unmapped read page.
        assert_eq!(
            summary.readable,
            PageCounts {
                imported: 1,
                eligible_unknown: 1,
                copy: 3
            }
        );
        assert_eq!(
            summary.selected,
            PageCounts {
                imported: 1,
                eligible_unknown: 1,
                copy: 2
            }
        );
        assert_eq!((summary.l2_tables, summary.selected_l2_tables), (2, 2));
        assert_eq!(
            summary.metadata_bytes,
            (crate::mirror::ROOT_BYTES + 2 * crate::mirror::L2_BYTES + PAGE / 8) as u64
        );
        assert_eq!(summary.copy_bytes(), (2 * page, 3 * page));

        reads.wide_reasons.insert("dynamic_address");
        let wide = summarize(&maps, &reads, probe);
        assert_eq!((wide.read_bytes, wide.read_pages), (None, None));
        assert_eq!(wide.selected, wide.readable);
        assert_eq!(wide.copy_bytes(), (3 * page, 4 * page));
        let empty = summarize(&maps, &ReadSet::default(), probe);
        assert_eq!((empty.read_bytes, empty.read_pages), (Some(0), Some(0)));
        assert_eq!(empty.copy_bytes(), (0, 0));

        let hole = ReadSet {
            ranges: vec![(far + 4, far + 8)],
            ..ReadSet::default()
        };
        let hole = summarize(&maps, &hole, probe);
        assert_eq!((hole.read_bytes, hole.read_pages), (Some(4), Some(1)));
        assert_eq!(hole.selected, PageCounts::default());
        assert_eq!(hole.copy_bytes(), (0, 0));
    }

    #[test]
    fn summary_counts_the_entire_large_map_but_only_copies_selected_pages() {
        let size = 3 * 1024 * 1024 * 1024;
        let maps = [Map {
            va: 0,
            size,
            attr: GPU_READ,
            backing: 0,
            backing_offset: 0,
        }];
        let reads = ReadSet {
            ranges: vec![(0, 4), (size - 4, size)],
            ..ReadSet::default()
        };
        let summary = summarize(&maps, &reads, |_, _, _| None);
        assert_eq!(summary.readable_bytes, size);
        assert_eq!(summary.readable_pages, size / PAGE as u64);
        assert_eq!((summary.read_bytes, summary.read_pages), (Some(8), Some(2)));
        assert_eq!((summary.l2_tables, summary.selected_l2_tables), (48, 2));
        assert_eq!(
            summary.metadata_bytes,
            (crate::mirror::ROOT_BYTES + 48 * crate::mirror::L2_BYTES) as u64
        );
        assert_eq!(summary.copy_bytes(), (8192, 8192));
    }
}
