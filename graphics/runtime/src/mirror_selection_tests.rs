// SPDX-License-Identifier: BSD-2-Clause
//! Host-only range-index tests; probes supply synthetic device addresses.
use super::*;
use crate::{Map, PageImages, GPU_WRITE};

fn map(va: u64, size: u64, attr: u32, backing: u32) -> Map {
    Map {
        va,
        size,
        attr,
        backing,
        backing_offset: 0,
    }
}

fn fixture() -> (Mappings, PageImages, Mirror) {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(1, map(0, 4 * PAGE as u64, GPU_READ, 1)).unwrap();
    maps.map(1, map(8 * PAGE as u64, PAGE as u64, GPU_WRITE, 2))
        .unwrap();
    let mut backing = PageImages::default();
    for id in [1, 2] {
        backing.insert(id, 0, vec![id as u8; 4 * PAGE]).unwrap();
    }
    let mirror = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |_, off, _| Some(0x80000000 + off),
        |_, _| panic!("fallback"),
    )
    .unwrap_or_else(|_| panic!("mirror operation"));
    (maps, backing, mirror)
}

fn seed(m: &mut Mirror, backing: &impl Backing, ranges: &[(u64, u64)]) {
    m.refresh_pieces(backing, Some(ranges), &mut MirrorStats::default())
        .unwrap_or_else(|_| panic!("mirror operation"));
    assert!(m.import_selection(&normalized(ranges)).is_some());
}

#[test]
fn indexed_import_coverage_matches_page_walk_with_holes_copies_and_authority_changes() {
    let (mut maps, backing, _) = fixture();
    let page = PAGE as u64;
    let mut m = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |_, off, _| (off != page).then_some(0x80000000 + off),
        |_, _| {},
    )
    .unwrap_or_else(|_| panic!("mirror"));
    for mutation in 0..3 {
        if mutation == 1 {
            maps.unmap(1, 2 * page, page).unwrap();
        }
        if mutation == 2 {
            maps.attr(1, 0, page, GPU_WRITE).unwrap();
        }
        if mutation != 0 {
            m.refresh_ranges(&maps, &backing, 1, None, &mut MirrorStats::default())
                .unwrap_or_else(|_| panic!("refresh"));
        }
        for n in 0..512 {
            let lo = n * 73 % (10 * page);
            let hi = lo + n * 97 % (6 * page);
            let ranges = [(lo, hi), (3 * page, 4 * page)];
            let fast = m.imports_cover(&ranges);
            let index = m.import_index.take();
            let walked = m.imports_cover(&ranges);
            m.import_index = index;
            assert_eq!(fast, walked, "mutation={mutation} ranges={ranges:?}");
        }
        assert!(
            !m.imports_cover(&[(0, 2 * page)]),
            "copied or revoked page cannot certify"
        );
        assert!(
            !m.imports_cover(&[(3 * page, 9 * page)]),
            "catalogue holes cannot be skipped"
        );
        assert!(m.imports_cover(&[(3 * page, 4 * page)]));
    }
}

struct NoPayloadAccess;
impl Backing for NoPayloadAccess {
    fn revision(&self) -> Option<u64> {
        panic!("guest revision on import hit")
    }
    fn generation(&self, _: u32, _: u64, _: usize) -> Result<Option<u64>, String> {
        panic!("guest generation on import hit")
    }
    fn check(&self, _: u32, _: u64, _: usize, _: bool) -> Result<(), String> {
        panic!("backing check on import hit")
    }
    fn read(&self, _: u32, _: u64, _: &mut [u8]) -> Result<(), String> {
        panic!("guest read on import hit")
    }
    fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
        panic!("guest write on import hit")
    }
}

#[test]
fn imported_selection_hits_preserve_counters_without_payload_or_residency_work() {
    let (maps, mut backing, mut m) = fixture();
    let page = PAGE as u64;
    let ranges = [(0, page), (2 * page, 3 * page)];
    seed(&mut m, &backing, &ranges);
    // Neither a changed guest revision nor untracked external writes affect
    // physical address selection. No content-generation assertion is made.
    backing.write(1, 0, &[99; 4]).unwrap();
    let bytes = m.bytes.clone();
    let equivalent = [ranges[1], ranges[0], ranges[0]];
    let mut stats = MirrorStats {
        profile_comparisons: true,
        ..Default::default()
    };
    assert!(m
        .refresh_ranges(&maps, &NoPayloadAccess, 1, Some(&equivalent), &mut stats)
        .unwrap_or_else(|_| panic!("mirror operation"))
        .is_empty());
    assert_eq!(stats.checked_pieces, 2);
    assert_eq!(stats.imported_checked_pieces, 2);
    assert_eq!(stats.layout_reused_pieces, 2);
    assert_eq!(stats.imported_bytes, 2 * page);
    assert_eq!(stats.residency_checked_pages, 2);
    assert_eq!(
        (
            stats.rebuilds,
            stats.residency_entered_pages,
            stats.refreshed_bytes,
            stats.compared_pieces
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(m.bytes, bytes);
}

#[test]
fn every_map_authority_change_reconstructs_import_certification() {
    let page = PAGE as u64;
    for change in [
        "map",
        "unmap",
        "attr_loss",
        "attr_gain",
        "attr_equal",
        "backing_id",
        "backing_offset",
        "recreate",
    ] {
        let (mut maps, backing, mut m) = fixture();
        let ranges = [(0, page)];
        seed(&mut m, &backing, &ranges);
        seed(&mut m, &backing, &[(2 * page, 3 * page)]);
        match change {
            "map" => maps.map(1, map(5 * page, page, GPU_READ, 2)).unwrap(),
            "unmap" => maps.unmap(1, 0, page).unwrap(),
            "attr_loss" => maps.attr(1, 0, page, GPU_WRITE).unwrap(),
            "attr_gain" => maps.attr(1, 8 * page, page, GPU_READ).unwrap(),
            // Exact table equality must still invalidate the selection cache.
            "attr_equal" => maps.attr(1, 0, 4 * page, GPU_READ).unwrap(),
            "backing_id" | "backing_offset" => {
                maps.unmap(1, 0, page).unwrap();
                let mut next = map(
                    0,
                    page,
                    GPU_READ,
                    if change == "backing_id" { 2 } else { 1 },
                );
                if change == "backing_offset" {
                    next.backing_offset = page;
                }
                maps.map(1, next).unwrap();
            }
            "recreate" => {
                let old = maps.entries(1).unwrap().to_vec();
                maps.destroy(1).unwrap();
                assert!(m
                    .refresh_ranges(
                        &maps,
                        &backing,
                        1,
                        Some(&ranges),
                        &mut MirrorStats::default()
                    )
                    .is_err());
                maps.create(1).unwrap();
                for entry in old {
                    maps.map(1, entry).unwrap();
                }
            }
            _ => unreachable!(),
        }
        let mut stats = MirrorStats::default();
        m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("mirror operation"));
        assert_eq!(stats.index_authority_resets, 1, "{change}");
        assert!(
            Arc::ptr_eq(&m.maps, &maps.shared_entries(1).unwrap()),
            "{change}"
        );
        // Unchanged compatible committed imports are indexed anew, including
        // unrelated selections never queried under the replacement authority.
        assert!(
            m.import_selection(&[(2 * page, 3 * page)]).is_some(),
            "{change}"
        );
        if change == "attr_equal" || change == "recreate" {
            assert_eq!(stats.rebuilds, 0, "{change}");
            assert_eq!(stats.layout_reused_pieces, 1, "{change}");
        }
        if change == "backing_id" || change == "backing_offset" {
            assert!(!m.imported.contains_key(&0));
            assert_eq!(stats.refreshed_bytes, page);
        }
    }
}

fn shared_layout() -> SharedLayout {
    Some(vec![(
        1,
        0,
        opgpu_vulkan::SharedRegion {
            file: Arc::new(std::fs::File::open("/dev/null").unwrap().into()),
            region_offset: 0,
            region_len: 65536,
            offset: 0,
            len: 1,
        },
    )])
}

#[test]
fn exact_import_layout_identity_reuses_and_every_layout_field_invalidates() {
    let ranges = [(0, PAGE as u64)];
    for change in [
        "same",
        "file",
        "id",
        "base",
        "region_offset",
        "region_len",
        "offset",
        "len",
        "add",
        "order",
        "remove",
        "disable",
        "enable",
    ] {
        let (maps, backing, mut m) = fixture();
        m.shared_layout = shared_layout();
        if change == "order" {
            let mut other = m.shared_layout.as_ref().unwrap()[0].clone();
            other.1 = PAGE as u64;
            m.shared_layout.as_mut().unwrap().push(other);
        }
        seed(&mut m, &backing, &ranges);
        let mut next = m.shared_layout.clone();
        let entry = &mut next.as_mut().unwrap()[0];
        match change {
            "same" => {}
            "file" => entry.2.file = shared_layout().unwrap().remove(0).2.file,
            "id" => entry.0 = 2,
            "base" => entry.1 = 4096,
            "region_offset" => entry.2.region_offset = 4096,
            "region_len" => entry.2.region_len = 32768,
            "offset" => entry.2.offset = 4096,
            "len" => entry.2.len = 2,
            "add" => {
                let entry = entry.clone();
                next.as_mut().unwrap().push(entry);
            }
            "order" => next.as_mut().unwrap().swap(0, 1),
            "remove" => next.as_mut().unwrap().clear(),
            "disable" => next = None,
            "enable" => m.shared_layout = None,
            _ => unreachable!(),
        }
        let mut stats = MirrorStats::default();
        // Exercise the production validation/rebuild path with synthetic
        // imported BDAs. A changed layout falls back to checked host copies.
        m.refresh_layout(&maps, &backing, 1, Some(&ranges), &mut stats, (None, next))
            .unwrap_or_else(|_| panic!("mirror operation"));
        if change == "same" {
            assert_eq!(stats.layout_reused_pieces, 1);
            assert_eq!(stats.rebuilds, 0);
        } else {
            assert_eq!(stats.layout_reused_pieces, 0, "{change}");
            assert_eq!(stats.rebuild_layout, 1, "{change}");
            assert!(m.imported.is_empty(), "{change}");
            assert!(m.import_selection(&ranges).is_none(), "{change}");
            assert_eq!(stats.index_authority_resets, 1, "{change}");
            assert_eq!(stats.refreshed_bytes, PAGE as u64, "{change}");
        }
    }
}

#[test]
fn context_removal_and_different_context_never_share_cached_selections() {
    let (mut maps, backing, mut m) = fixture();
    let ranges = [(0, PAGE as u64)];
    seed(&mut m, &backing, &ranges);
    maps.create(2).unwrap();
    maps.map(2, map(0, PAGE as u64, GPU_READ, 2)).unwrap();
    let mut stats = MirrorStats::default();
    m.refresh_ranges(&maps, &backing, 2, Some(&ranges), &mut stats)
        .unwrap_or_else(|_| panic!("mirror operation"));
    assert_eq!((stats.layout_reused_pieces, stats.rebuild_ctx), (0, 1));
    let (_, backing, mut m) = fixture();
    seed(&mut m, &backing, &ranges);
    let mut cache = Cache {
        entries: vec![(1, Some(m))],
    };
    cache.remove(1);
    assert!(cache.entries.is_empty());
    cache
        .refresh_cached(&maps, &backing, 1, Some(&ranges), &mut stats, None)
        .unwrap_or_else(|_| panic!("mirror operation"));
    assert!(cache
        .entry(1)
        .as_ref()
        .unwrap()
        .import_selection(&ranges)
        .is_none());
}

struct Untracked(PageImages);
impl Backing for Untracked {
    fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
        self.0.check(id, off, len, write)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.0.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.0.write(id, off, bytes)
    }
}

#[test]
fn imported_hits_do_not_pin_or_certify_inactive_copied_pages() {
    let (maps, backing, _) = fixture();
    let mut backing = Untracked(backing);
    let page = PAGE as u64;
    let mut m = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |_, off, _| (off != page).then_some(0x80000000 + off),
        |_, _| {},
    )
    .unwrap_or_else(|_| panic!("mirror operation"));
    let imports = [(0, page)];
    let copies = [(page, 2 * page)];
    seed(&mut m, &backing, &imports);
    let mut stats = MirrorStats {
        profile_comparisons: true,
        ..Default::default()
    };
    for value in [10, 11] {
        backing.write(1, page, &[value; 4]).unwrap();
        m.refresh_ranges(&maps, &backing, 1, Some(&imports), &mut stats)
            .unwrap_or_else(|_| panic!("mirror operation"));
        assert!(m.selected.is_empty());
        m.refresh_ranges(&maps, &backing, 1, Some(&copies), &mut stats)
            .unwrap_or_else(|_| panic!("mirror operation"));
        let p = &m.residents[&page].pieces[0];
        assert_eq!(&m.bytes[p.offset..p.offset + 4], &[value; 4]);
        assert!(m.import_selection(&copies).is_none());
    }
    assert_eq!(stats.layout_reused_pieces, 2);
    assert_eq!(stats.compared_pieces, 2);
    // A mixed range must still visit and freshly compare the copied piece.
    m.refresh_ranges(&maps, &backing, 1, Some(&[(0, 2 * page)]), &mut stats)
        .unwrap_or_else(|_| panic!("mirror operation"));
    assert_eq!(stats.compared_pieces, 3);
    assert_eq!(stats.layout_reused_pieces, 2);
}

#[test]
fn imported_selection_counts_exact_fragments_and_permission_holes() {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(1, map(3, 9, GPU_READ, 1)).unwrap();
    maps.map(1, map(16, 8, GPU_READ, 2)).unwrap();
    let mut m = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |id, _, _| Some(0x80000000 + if id == 1 { 3 } else { 16 }),
        |_, _| {},
    )
    .unwrap_or_else(|_| panic!("mirror operation"));
    let ranges = [(3, 4), (16, 17)];
    seed(&mut m, &PageImages::default(), &ranges);
    let mut stats = MirrorStats::default();
    m.refresh_ranges(&maps, &NoPayloadAccess, 1, Some(&ranges), &mut stats)
        .unwrap_or_else(|_| panic!("mirror operation"));
    assert_eq!(
        (
            stats.layout_reused_pieces,
            stats.residency_checked_pages,
            stats.imported_bytes
        ),
        (2, 1, 17)
    );
    seed(&mut m, &PageImages::default(), &[(12, 16)]);
    let mut stats = MirrorStats::default();
    m.refresh_ranges(&maps, &NoPayloadAccess, 1, Some(&[(12, 16)]), &mut stats)
        .unwrap_or_else(|_| panic!("mirror operation"));
    assert_eq!(
        (
            stats.checked_pieces,
            stats.residency_checked_pages,
            stats.imported_bytes
        ),
        (0, 0, 0)
    );
}

#[test]
fn new_ranges_certify_without_fifo_warmup_and_reuse_normalization_storage() {
    let (maps, _, mut m) = fixture();
    let bytes = m.bytes.clone();
    let mut stats = MirrorStats {
        profile_comparisons: true,
        ..Default::default()
    };
    for i in 0..256 {
        let ranges = [(i * 32, i * 32 + PAGE as u64 + 4), (0, 1), (0, 0)];
        m.refresh_ranges(&maps, &NoPayloadAccess, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("churn"));
        assert_eq!(stats.certification_hits, i + 1);
        assert_eq!(stats.last_normalized_ranges, if i == 0 { 1 } else { 2 });
        assert_eq!(stats.certification_misses, 0);
        assert_eq!(stats.residency_entered_pages, 0);
    }
    assert_eq!(m.bytes, bytes);
    assert_eq!(
        (stats.residency_walk_pages, stats.refresh_walk_pieces),
        (0, 0)
    );
    let pointer = m.normalized_ranges.as_ptr();
    let capacity = m.normalized_ranges.capacity();
    m.refresh_ranges(&maps, &NoPayloadAccess, 1, Some(&[(33, 35)]), &mut stats)
        .unwrap_or_else(|_| panic!("scratch reuse"));
    assert_eq!(m.normalized_ranges.as_ptr(), pointer);
    assert_eq!(m.normalized_ranges.capacity(), capacity);
    assert_eq!(stats.last_normalized_ranges, 1);
    let many: Vec<_> = (0..5000).map(|i| (i * 3, i * 3 + 1)).collect();
    m.refresh_ranges(&maps, &NoPayloadAccess, 1, Some(&many), &mut stats)
        .unwrap_or_else(|_| panic!("large range union"));
    assert_eq!(stats.last_normalized_ranges, 5000);
    assert_eq!(stats.certification_hits, 258);
}

#[test]
fn imported_selection_title_shaped_batch_host_cost() {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(1, map(0, 8192 * PAGE as u64, GPU_READ, 1))
        .unwrap();
    let construction = std::time::Instant::now();
    let mut m = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |_, off, _| Some(0x80000000 + off),
        |_, _| {},
    )
    .unwrap_or_else(|_| panic!("mirror operation"));
    let construction = construction.elapsed();
    let index_bytes = m.import_index.as_ref().unwrap().storage_bytes();
    let backing = PageImages::default();
    let mut walk_stats = MirrorStats::default();
    let index = m.import_index.take();
    let start = std::time::Instant::now();
    for i in 0..22 {
        m.refresh_ranges(
            &maps,
            &backing,
            1,
            Some(&[(i * PAGE as u64, (i + 5788) * PAGE as u64)]),
            &mut walk_stats,
        )
        .unwrap_or_else(|_| panic!("mirror operation"));
    }
    let miss = start.elapsed();
    m.import_index = index;
    let start = std::time::Instant::now();
    let mut stats = MirrorStats::default();
    for i in 0..22 {
        assert!(m
            .refresh_ranges(
                &maps,
                &NoPayloadAccess,
                1,
                Some(&[(i * PAGE as u64 + 4, (i + 5788) * PAGE as u64 - 4)]),
                &mut stats
            )
            .unwrap_or_else(|_| panic!("mirror operation"))
            .is_empty());
    }
    let hit = start.elapsed();
    assert_eq!(stats.certification_hits, 22);
    assert_eq!(
        (stats.residency_walk_pages, stats.refresh_walk_pieces),
        (0, 0)
    );
    assert_eq!(
        (
            walk_stats.residency_walk_pages,
            walk_stats.refresh_walk_pieces
        ),
        (127336, 127336)
    );
    assert_eq!(stats.certification_misses, 0);
    assert_eq!(stats.layout_reused_pieces, 127336);
    assert_eq!(stats.checked_pieces, 127336);
    assert_eq!(stats.residency_checked_pages, 127336);
    eprintln!(
        "import_range_index_host N=8192 P=8192 R=1 pieces=127336 draws=22 walk_us={} query_us={} construction_us={} index_bytes={} walk_pages={} walk_pieces={} query_walk_pages=0 query_walk_pieces=0 copied_bytes=0",
        miss.as_micros(),
        hit.as_micros(),
        construction.as_micros(),
        index_bytes,
        walk_stats.residency_walk_pages,
        walk_stats.refresh_walk_pieces,
    );
}

#[test]
#[ignore = "CPU-only import coverage microbenchmark; run in release mode with --nocapture"]
fn indexed_import_coverage_hot_benchmark() {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(1, map(0, 8192 * PAGE as u64, GPU_READ, 1))
        .unwrap();
    let mut m = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |_, off, _| Some(0x80000000 + off),
        |_, _| {},
    )
    .unwrap_or_else(|_| panic!("mirror"));
    let mut index = m.import_index.take();
    let mut timings = Vec::new();
    for fast in [false, true] {
        if fast {
            m.import_index = index.take();
        }
        let start = std::time::Instant::now();
        for _ in 0..64 {
            for i in 0..22 {
                let ranges = std::hint::black_box([(i * PAGE as u64, (i + 5788) * PAGE as u64)]);
                assert!(std::hint::black_box(&m).imports_cover(&ranges));
            }
        }
        timings.push(start.elapsed().as_nanos() / 64);
    }
    eprintln!(
        "import_coverage_bench submits=64 draws=22 pages_per_draw=5788 walked_us={:.3} indexed_us={:.3}",
        timings[0] as f64 / 1000.0, timings[1] as f64 / 1000.0
    );
}

fn random(state: &mut u64) -> u64 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    *state >> 16
}

#[test]
fn randomized_range_index_matches_catalogue_and_piece_walks() {
    let page = PAGE as u64;
    let mut rng = 0xabcdef123456789;
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    // Partial pages, fragments, adjacent distinct MAPs, permission holes,
    // whole missing pages, a multi-page piece and the end of the VA domain.
    for i in 0..64 {
        let base = i * 2 * page;
        let split = 20 + random(&mut rng) % 1000;
        maps.map(1, map(base + 3, split - 3, GPU_READ, 1)).unwrap();
        maps.map(1, map(base + split, 17, GPU_READ, 2)).unwrap();
        maps.map(1, map(base + split + 20, 3, GPU_WRITE, 3))
            .unwrap();
        maps.map(1, map(base + split + 30, page - split - 35, GPU_READ, 1))
            .unwrap();
    }
    maps.map(1, map(130 * page, 3 * page, GPU_READ, 1)).unwrap();
    maps.map(1, map((1 << 40) - page + 1, page - 1, GPU_READ, 1))
        .unwrap();
    let backing = PageImages::default();
    for mode in 0..3 {
        let mut m = Mirror::layout_metadata(&maps, 1).unwrap_or_else(|_| panic!("geometry"));
        // Install authored committed residents; backing offsets deliberately
        // alias, while each imported page has one compatible synthetic base.
        for (ordinal, p) in m
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| (i, p.va))
            .collect::<Vec<_>>()
        {
            if mode == 2 && ordinal % 3 == 0 {
                continue;
            }
            let pieces = m.page_pieces(p);
            let slot = if mode == 1 && ordinal % 2 == 0 {
                // Counts/oracle only: no copy payload is read in this mode.
                Some(ordinal)
            } else {
                let entry = m.page(p).entry;
                m.imported
                    .insert(p as usize, (entry as u64, 0x8000000000 + p));
                None
            };
            m.add_resident(
                p,
                ResidentPage {
                    slot,
                    pieces,
                    last_used: 0,
                },
            );
        }
        let mut cases = vec![
            vec![],
            vec![(0, u64::MAX)],
            vec![(0, 3)],
            vec![(3, 4), (5, 6)],
            vec![(page, 2 * page)],
            vec![((1 << 40) - 1, 1 << 40)],
            vec![(u64::MAX, u64::MAX)],
        ];
        for _ in 0..1000 {
            let mut ranges = Vec::new();
            for _ in 0..random(&mut rng) % 16 {
                let lo = random(&mut rng) % (135 * page);
                let hi = lo + random(&mut rng) % (4 * page);
                ranges.push((lo, hi));
                if random(&mut rng) % 3 == 0 {
                    ranges.push((lo, hi));
                }
            }
            ranges.reverse();
            cases.push(ranges);
        }
        for ranges in cases {
            let ranges = normalized(&ranges);
            let pages = m.selected_pages(Some(&ranges));
            let all_imported = pages
                .iter()
                .all(|va| m.residents.contains_key(va) && m.imported.contains_key(&(*va as usize)));
            let result = m.import_selection(&ranges);
            assert_eq!(
                result.is_some(),
                all_imported,
                "mode={mode} ranges={ranges:?}"
            );
            if let Some(result) = result {
                // Force the existing candidate walk, bypassing certification.
                let mut old = MirrorStats::default();
                m.refresh_selected(&backing, Some(&ranges), None, &mut old)
                    .unwrap_or_else(|_| panic!("old import walk"));
                assert_eq!(
                    result,
                    ImportedSelection {
                        pages: pages.len() as u64,
                        pieces: old.checked_pieces,
                        bytes: old.imported_bytes,
                    },
                    "mode={mode} ranges={ranges:?}"
                );
            }
        }
    }
}

#[test]
fn cold_admission_removal_and_failed_planning_preserve_exact_import_counts() {
    let page = PAGE as u64;
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(1, map(0, 3 * page, GPU_READ, 1)).unwrap();
    let mut m = Mirror::layout_metadata(&maps, 1).unwrap_or_else(|_| panic!("layout"));
    let mut stats = MirrorStats {
        profile_comparisons: true,
        ..Default::default()
    };
    let ranges = [(0, page)];
    assert!(m.import_selection(&ranges).is_none());
    let plan = m
        .plan_with_probe(
            Some(&ranges),
            |_, off, _| Some(0x80000000 + off),
            |_, _| {},
            &mut stats,
        )
        .unwrap_or_else(|_| panic!("plan"));
    assert!(
        m.import_selection(&ranges).is_none(),
        "probe cannot establish residency"
    );
    assert!(plan.certified.is_none());
    m.commit_residency(plan, &mut stats);
    assert_eq!(m.import_selection(&ranges).unwrap().pages, 1);
    assert_eq!(stats.certification_misses, 1);
    assert_eq!(stats.certification_miss_not_imported, 1);
    m.slots = CopySlots::new(0);
    assert!(m
        .plan_with_probe(
            Some(&[(0, 3 * page)]),
            |_, off, _| (off != 2 * page).then_some(0x80000000 + off),
            |_, _| {},
            &mut stats
        )
        .is_err());
    assert!(
        m.import_selection(&[(page, 2 * page)]).is_none(),
        "failed plan must not publish successful probe"
    );
    assert_eq!(m.import_selection(&ranges).unwrap().pages, 1);
    m.remove_resident(0);
    assert!(m.import_selection(&ranges).is_none());
    assert!(!m.wide_imports_complete);
    m.select_with_probe(
        Some(&ranges),
        |_, off, _| Some(0x80000000 + off),
        |_, _| {},
        &mut stats,
    )
    .unwrap_or_else(|_| panic!("readmission"));
    assert_eq!(m.import_selection(&ranges).unwrap().pages, 1);
}

#[test]
fn optional_index_budget_overflow_and_disabled_index_keep_the_old_path() {
    assert!(ImportedRangeIndex::new(usize::MAX, 0, INDEX_BUDGET).is_none());
    assert!(ImportedRangeIndex::new(1, usize::MAX, INDEX_BUDGET).is_none());
    assert!(ImportedRangeIndex::new(1, 1024, 100).is_none());
    assert!(
        ImportedRangeIndex::new(MAX_CATALOGUE_PAGES, MAX_CATALOGUE_PAGES * 3, INDEX_BUDGET)
            .is_none()
    );
    let (maps, backing, mut m) = fixture();
    let ranges = [(3, 5), (9, 10), (PAGE as u64, PAGE as u64 + 2)];
    let mut indexed = MirrorStats::default();
    m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut indexed)
        .unwrap_or_else(|_| panic!("indexed"));
    assert_eq!(indexed.certification_hits, 1);
    assert!(m.import_index.as_ref().unwrap().storage_bytes() <= INDEX_BUDGET);
    m.import_index = None;
    let mut fallback = MirrorStats::default();
    m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut fallback)
        .unwrap_or_else(|_| panic!("fallback"));
    assert_eq!(fallback.certification_miss_index_unavailable, 1);
    assert_eq!(fallback.layout_reused_pieces, 0);
    assert_eq!(indexed.checked_pieces, fallback.checked_pieces);
    assert_eq!(indexed.imported_bytes, fallback.imported_bytes);
    assert_eq!(
        indexed.residency_checked_pages,
        fallback.residency_checked_pages
    );
}

#[test]
fn incompatible_import_fragments_never_certify_and_context_eviction_drops_index() {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(1, map(3, 4, GPU_READ, 1)).unwrap();
    maps.map(1, map(10, 4, GPU_READ, 2)).unwrap();
    let m = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |id, _, _| Some(if id == 1 { 0x80000003 } else { 0x9000000a }),
        |_, _| {},
    )
    .unwrap_or_else(|_| panic!("fragment fallback"));
    assert!(m.import_selection(&[(3, 4)]).is_none());
    assert!(m.imported.is_empty());
    let (_, _, imported) = fixture();
    let mut cache = Cache {
        entries: vec![(1, Some(imported))],
    };
    cache.entry(2);
    cache.entry(3);
    assert_eq!(cache.contexts(), vec![2, 3]);
    assert!(cache.entry(1).is_none());
}

#[test]
fn fragmented_geometry_over_budget_keeps_admission_counters_and_faults() {
    let page = PAGE as u64;
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    for i in 0..32 {
        let mut entry = map(i * 8, 4, GPU_READ, 1);
        entry.backing_offset = i * 8;
        maps.map(1, entry).unwrap();
    }
    maps.map(1, map(page, page, GPU_READ, 2)).unwrap();
    let mut indexed = Mirror::layout_metadata(&maps, 1).unwrap_or_else(|_| panic!("layout"));
    let mut fallback = Mirror::layout_metadata_with_index_budget(&maps, 1, 128)
        .unwrap_or_else(|_| panic!("optional budget must not refuse draw"));
    assert!(indexed.import_index.is_some());
    assert!(fallback.import_index.is_none());
    let mut backing = PageImages::default();
    backing.insert(2, 0, vec![7; PAGE]).unwrap();
    let ranges = [(0, 4), (page, page + 4)];
    let mut results = Vec::new();
    for m in [&mut indexed, &mut fallback] {
        m.select_with_probe(
            Some(&ranges),
            |id, off, _| (id == 1).then_some(0x80000000 + off),
            |_, _| {},
            &mut MirrorStats::default(),
        )
        .unwrap_or_else(|_| panic!("admission"));
        let mut stats = MirrorStats::default();
        m.refresh_ranges(&maps, &backing, 1, Some(&ranges), &mut stats)
            .unwrap_or_else(|_| panic!("mixed refresh"));
        results.push((
            stats.checked_pieces,
            stats.imported_bytes,
            stats.refreshed_bytes,
            stats.residency_checked_pages,
        ));
    }
    assert_eq!(results[0], results[1]);
    // Missing copied backing must fault identically with or without an index.
    let empty = PageImages::default();
    let mut faults = Vec::new();
    for m in [&mut indexed, &mut fallback] {
        let error = m
            .refresh_ranges(&maps, &empty, 1, Some(&ranges), &mut MirrorStats::default())
            .err()
            .expect("missing copied backing");
        match error {
            DrawError::Fault(fault) => faults.push(format!("{fault:?}")),
            _ => panic!("expected address fault"),
        }
    }
    assert_eq!(faults[0], faults[1]);
}
