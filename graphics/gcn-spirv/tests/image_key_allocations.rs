// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Cache-hit key construction must retain the pre-split allocation profile.
use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_gcn_spirv::image::Resource;
use opgpu_tiling::ArrayMode;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct CountedSystem;

thread_local! {
    static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
}

fn record_allocation() {
    let _ = ALLOCATIONS.try_with(|n| {
        if let Some(count) = n.get() {
            n.set(Some(count + 1));
        }
    });
}

// Delegate every operation unchanged; count only on the measuring test thread.
unsafe impl GlobalAlloc for CountedSystem {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_allocation();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_allocation();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        record_allocation();
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountedSystem = CountedSystem;

fn counted(f: impl FnOnce() -> Vec<u32>) -> (Vec<u32>, usize) {
    ALLOCATIONS.with(|n| n.set(Some(0)));
    let result = std::hint::black_box(f());
    let count = ALLOCATIONS.with(|n| n.replace(None).unwrap());
    (result, count)
}

/// The original non-split key, including its four-word stack array per level.
fn previous_key(r: &Resource) -> Vec<u32> {
    let mut raw = [0; 8];
    raw[..r.words().len()].copy_from_slice(r.words());
    let t = ImageRsrc(raw);
    let (bits, components) = r.component_layout();
    let mut key = vec![
        r.words().len() as u32,
        t.rsrc_type(),
        bits,
        components,
        t.num_format(),
        t.last_level(),
    ];
    key.extend(t.dst_sel());
    for level in &r.surface().levels {
        let l = level.layout;
        let (width, height) = match l.tile_mode().array_mode {
            ArrayMode::LinearGeneral | ArrayMode::LinearAligned => (1, 1),
            ArrayMode::Tiled1dThin1 => (8, 8),
            _ => (l.pitch_align(), l.height_align()),
        };
        let bytes = u64::from(width) * u64::from(height) * u64::from(l.surface().element_bytes);
        let base = |x: u32, y: u32| {
            (u64::from(y / height) * u64::from(l.surface().pitch / width) + u64::from(x / width))
                * bytes
        };
        let support = |axis| {
            (0..14).fold(0, |mask, b| {
                let (x, y) = if axis == 0 { (1 << b, 0) } else { (0, 1 << b) };
                mask | (u32::from(l.offset(x, y, 0) != base(x, y)) << b)
            })
        };
        key.extend([
            width.trailing_zeros(),
            height.trailing_zeros(),
            support(0),
            support(1),
        ]);
    }
    key
}

#[test]
fn non_split_resource_keys_keep_previous_words_and_allocation_counts() {
    let mut checked = 0;
    for tile in [2, 8, 9, 10, 13, 14, 27, 28] {
        for (dfmt, nf) in [(1, 0), (2, 0), (4, 7), (10, 0), (12, 7), (14, 7)] {
            for last in [0, 2] {
                for words in [4, 8] {
                    let raw = [
                        0x1000,
                        dfmt << 20 | nf << 26,
                        1023 | 511 << 14,
                        4 | 5 << 3
                            | 6 << 6
                            | 7 << 9
                            | last << 16
                            | tile << 20
                            | u32::from(last != 0) << 25
                            | 9 << 28,
                        1023 << 13,
                        0,
                        0,
                        0,
                    ];
                    // Rotated 128-bit layouts are outside tiling admission.
                    if dfmt == 14 && matches!(tile, 27 | 28) {
                        assert!(Resource::new(&raw[..words]).is_err());
                        continue;
                    }
                    let r = Resource::new(&raw[..words]).unwrap();
                    if r.surface().levels.iter().any(|l| {
                        l.layout.macro_geometry().is_some_and(|g| {
                            g.tile_split_bytes < 64 * l.layout.surface().element_bytes
                        })
                    }) {
                        continue;
                    }
                    let (expected, previous_allocations) = counted(|| previous_key(&r));
                    // Repeat the cache-hit path after admission, without compiling.
                    for _ in 0..3 {
                        let (key, allocations) = counted(|| r.structural_key());
                        assert_eq!(key, expected, "tile={tile} format={dfmt} last={last}");
                        assert_eq!(
                            allocations, previous_allocations,
                            "tile={tile} format={dfmt} last={last} words={words}"
                        );
                    }
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 176);
}
