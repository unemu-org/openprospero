// SPDX-License-Identifier: BSD-2-Clause
//! Snapshot-cache demotion (S35 ln29, docs/research/s35-texture-thrash.md):
//! past the CPU byte bound an entry drops its snapshot bytes but keeps its
//! immutable version, so an unchanged texture keeps its id (the Vulkan cache
//! key) and is not read, detiled, converted or uploaded again.
use super::*;
use crate::{Map, PageImages, GPU_READ, GPU_WRITE};

const SIDE: u32 = 1024;
const SURFACE: u64 = SIDE as u64 * SIDE as u64 * 4;

/// Generations on or off; the bytes are the same `PageImages`.
struct Pages {
    pages: PageImages,
    tracked: bool,
}
impl Backing for Pages {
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
        self.pages.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
        self.pages.write(id, off, data)
    }
}

/// `count` linear 1024x1024 RGBA8 UNORM textures, each in its own 4 MiB of
/// backing 1, every byte 17. Expanded to RGBA32F one entry charges 24 MiB
/// (raw 4, linear 4, pixels 16), so six exceed `ENTRY_BYTES`.
fn textures(count: u64, tracked: bool, width: u32) -> (Mappings, Pages, Vec<Resource>) {
    let surface = u64::from(width) * u64::from(SIDE) * 4;
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    let mut pages = PageImages::default();
    let mut resources = Vec::new();
    for k in 0..count {
        let va = 0x1000_0000 + k * surface;
        maps.map(
            1,
            Map {
                va,
                size: surface,
                attr: GPU_READ | GPU_WRITE,
                backing: 1,
                backing_offset: k * surface,
            },
        )
        .unwrap();
        pages
            .insert(1, k * surface, vec![17; surface as usize])
            .unwrap();
        resources.push(
            Resource::new(&[
                (va >> 8) as u32,
                10 << 20,
                (width - 1) | (SIDE - 1) << 14,
                4 | 5 << 3 | 6 << 6 | 7 << 9 | 8 << 20 | 9 << 28,
                (width - 1) << 13,
                0,
                0,
                0,
            ])
            .unwrap(),
        );
    }
    (maps, Pages { pages, tracked }, resources)
}

/// Expanded row `y` of a 1024-wide RGBA32F version.
fn row(data: &TextureData, y: usize) -> &[u8] {
    let n = SIDE as usize * 16;
    &data.pixels[y * n..(y + 1) * n]
}
fn zero_row() -> Vec<u8> {
    vec![0; SIDE as usize * 16]
}
fn seventeen_row() -> Vec<u8> {
    (17f32 / 255.).to_le_bytes().repeat(SIDE as usize * 4)
}

fn charged(cache: &Cache) -> usize {
    cache.entries.values().map(Entry::charge).sum()
}

#[test]
fn unchanged_textures_past_the_byte_bound_keep_their_version_while_vulkan_holds_it() {
    let (maps, mut pages, resources) = textures(8, true, SIDE);
    let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
    let mut cache = Cache::default();
    // The Vulkan cache keeps each uploaded version's pixels (Image::pixels).
    let mut vulkan = Vec::new();
    let mut first = Vec::new();
    for r in &resources {
        let data = cache.get(&maps, &pages, 1, r, expanded).unwrap();
        vulkan.push(data.pixels.clone());
        first.push(data);
    }
    assert_eq!(cache.stats.detiles, 8);
    assert_eq!(cache.stats.demotions, 3, "five entries fit 128 MiB");
    assert_eq!(cache.stats.evictions, 0);
    assert!(charged(&cache) <= ENTRY_BYTES);

    // Repeat use: every texture is a generation hit with its old id, the
    // Vulkan cache key. Nothing is read, detiled, converted or uploaded.
    let (detiles, converted, checked) = (
        cache.stats.detiles,
        cache.stats.converted_bytes,
        cache.stats.checked_bytes,
    );
    for (r, old) in resources.iter().zip(&first) {
        let again = cache.get(&maps, &pages, 1, r, expanded).unwrap();
        assert_eq!(again.id, old.id);
        assert!(Arc::ptr_eq(&again.pixels, &old.pixels));
    }
    assert_eq!(cache.stats.detiles, detiles);
    assert_eq!(cache.stats.converted_bytes, converted);
    assert_eq!(cache.stats.checked_bytes, checked);
    assert_eq!(cache.stats.identity_hits, 3);
    assert_eq!(cache.stats.generation_hits, 8);

    // A guest write to a demoted texture refreshes it in full. Row 0 is one
    // 4 KiB block, now all zero: a diff against the dropped (zero-filled)
    // snapshot would call that block and row unchanged and keep 17/255.
    pages.write(1, 0, &[0; 4096]).unwrap();
    let written = cache
        .get(&maps, &pages, 1, &resources[0], expanded)
        .unwrap();
    assert_ne!(written.id, first[0].id);
    assert_eq!(
        written.allocation, first[0].allocation,
        "in-place Vulkan update"
    );
    assert_eq!(row(&written, 0), zero_row(), "row 0 is the guest's zeros");
    assert_eq!(row(&written, 1), seventeen_row(), "row 1 is unchanged");
    assert_eq!(&first[0].pixels[..4], &(17f32 / 255.).to_le_bytes());
    assert_eq!(cache.stats.detiles, detiles + 1);
    // The demoted entry is identified by its reason in the diagnostic.
    assert!(charged(&cache) <= ENTRY_BYTES);
}

#[test]
fn versions_the_vulkan_cache_dropped_are_bounded_at_submit_end_and_reconverted() {
    let (maps, pages, resources) = textures(8, true, SIDE);
    let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
    let mut cache = Cache::default();
    cache.preparation_profile = Some(Default::default());
    let (mut vulkan, mut held) = (Vec::new(), Vec::new());
    for r in &resources {
        let data = cache.get(&maps, &pages, 1, r, expanded).unwrap();
        held.push(data.pixels.clone());
        vulkan.push(data);
    }
    cache.end_submit();
    assert_eq!(
        cache.stats.evictions, 0,
        "shared versions cost no CPU bytes"
    );
    assert!(cache.demoted);
    // The Vulkan cache evicts every image: the demoted entries' pixels are
    // now CPU-only and charged again, so submit end restores the bound.
    drop(held);
    let ids: Vec<_> = vulkan.iter().map(|d| (d.id, d.allocation)).collect();
    drop(vulkan);
    assert!(charged(&cache) > ENTRY_BYTES);
    cache.end_submit();
    assert!(charged(&cache) <= ENTRY_BYTES);
    assert!(cache.stats.evictions > 0);
    // Reuse: kept entries (full or demoted with CPU pixels) still hit; an
    // evicted one is read and converted again, with the correct texels.
    let detiles = cache.stats.detiles;
    let mut reconverted = 0;
    for (r, (id, _)) in resources.iter().zip(&ids) {
        let data = cache.get(&maps, &pages, 1, r, expanded).unwrap();
        reconverted += u64::from(data.id != *id);
        assert_eq!(&data.pixels[..4], &(17f32 / 255.).to_le_bytes());
    }
    assert_eq!(cache.stats.detiles - detiles, reconverted);
    assert!(reconverted > 0);
    assert!(charged(&cache) <= ENTRY_BYTES);
    // OPGPU_PROFILE_SYNC diagnostic: refreshes by reason and shape.
    let new = &cache.stats.refreshes["new df10/nf0 1024x1024 l1 f109"];
    assert_eq!(new[0], 8 + reconverted);
    assert_eq!(new[1], (8 + reconverted) * SURFACE * 4);
}

#[test]
fn untracked_demoted_entries_never_hit_but_keep_their_allocation() {
    let (maps, mut pages, resources) = textures(8, false, SIDE);
    let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
    let mut cache = Cache::default();
    cache.preparation_profile = Some(Default::default());
    let mut vulkan = Vec::new();
    for r in &resources {
        let data = cache.get(&maps, &pages, 1, r, expanded).unwrap();
        vulkan.push((data.pixels.clone(), data));
    }
    assert_eq!(cache.stats.demotions, 3);
    // No generation proves a demoted texture unchanged, and it kept no bytes
    // to compare: it is refreshed, into the same allocation.
    pages.write(1, 0, &[0; 4096]).unwrap();
    let detiles = cache.stats.detiles;
    let again = cache
        .get(&maps, &pages, 1, &resources[0], expanded)
        .unwrap();
    assert_ne!(again.id, vulkan[0].1.id);
    assert_eq!(again.allocation, vulkan[0].1.allocation);
    assert_eq!(row(&again, 0), zero_row());
    assert_eq!(row(&again, 1), seventeen_row());
    assert_eq!(cache.stats.detiles, detiles + 1);
    assert_eq!(cache.stats.identity_hits, 0);
    assert_eq!(
        cache.stats.refreshes["demoted df10/nf0 1024x1024 l1 f109"],
        [1, SURFACE * 4]
    );
    // A full untracked entry is still compared byte for byte and hits.
    let last = cache
        .get(&maps, &pages, 1, &resources[7], expanded)
        .unwrap();
    assert_eq!(last.id, vulkan[7].1.id);
}

#[test]
fn packed_snapshots_demote_and_hit_the_same_way() {
    // 2048x1024 RGBA8 packed: raw 8 MiB plus pixels 8 MiB per entry.
    let (maps, mut pages, resources) = textures(10, true, 2 * SIDE);
    let format = opgpu_vulkan::texture_format(8, 4, 4).unwrap();
    let mut cache = Cache::default();
    let mut first = Vec::new();
    let mut vulkan = Vec::new();
    for r in &resources {
        let data = cache.get_packed(&maps, &pages, 1, r, format).unwrap();
        vulkan.push(data.pixels.clone());
        first.push(data);
    }
    assert_eq!(cache.stats.demotions, 2);
    assert_eq!(cache.stats.evictions, 0);
    let detiles = cache.stats.detiles;
    for (r, old) in resources.iter().zip(&first) {
        assert_eq!(
            cache.get_packed(&maps, &pages, 1, r, format).unwrap().id,
            old.id
        );
    }
    assert_eq!(cache.stats.detiles, detiles);
    assert_eq!(cache.stats.identity_hits, 2);
    pages.write(1, 4, &[0; 4]).unwrap();
    let written = cache
        .get_packed(&maps, &pages, 1, &resources[0], format)
        .unwrap();
    assert_ne!(written.id, first[0].id);
    assert_eq!(written.allocation, first[0].allocation);
    assert_eq!(&written.pixels[..8], &[17, 17, 17, 17, 0, 0, 0, 0]);
    assert_eq!(cache.stats.detiles, detiles + 1);
}

#[test]
fn vulkan_evictions_inside_a_submit_rebound_demoted_pixels_before_the_next_draw() {
    let (maps, pages, resources) = textures(8, true, SIDE);
    let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
    let mut cache = Cache::default();
    let mut held = Vec::new();
    for r in &resources {
        held.push(
            cache
                .get(&maps, &pages, 1, r, expanded)
                .unwrap()
                .pixels
                .clone(),
        );
    }
    assert!(cache.has_demoted());
    // All-hit draws: no insert, so make_room never runs on its own.
    for r in &resources {
        cache.get(&maps, &pages, 1, r, expanded).unwrap();
    }
    // A Vulkan trim drops the three demoted versions' images.
    held.drain(..3);
    assert!(charged(&cache) > ENTRY_BYTES);
    // Unchanged eviction count: no scan, no change.
    cache.rebound(0);
    assert!(charged(&cache) > ENTRY_BYTES);
    // The next draw sees new Vulkan evictions and restores the bound.
    cache.rebound(3);
    assert!(charged(&cache) <= ENTRY_BYTES);
    let evictions = cache.stats.evictions;
    assert!(evictions > 0);
    cache.rebound(3);
    assert_eq!(cache.stats.evictions, evictions);
    // Entries whose pixels Vulkan still holds keep their versions.
    let detiles = cache.stats.detiles;
    for r in &resources[3..] {
        cache.get(&maps, &pages, 1, r, expanded).unwrap();
    }
    assert_eq!(cache.stats.detiles, detiles);
}
