// SPDX-License-Identifier: BSD-2-Clause
//! Reproducible address/run proof, real-GPU byte differential, and timestamp A/B.
use super::*;
use opgpu_tiling::{element_index, RowSize, Surface, Tables};

fn random(seed: &mut u64) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed as u32
}
fn layout(row: RowSize, slot: u8, e: u32, w: u32, h: u32, extra: u32) -> Layout {
    let tables = Tables::liverpool(row);
    let probe = Layout::new(
        &tables,
        Surface {
            tile_index: slot,
            element_bytes: e,
            pitch: 4096,
            height: 4096,
        },
    )
    .unwrap();
    Layout::new(
        &tables,
        Surface {
            pitch: w.next_multiple_of(probe.pitch_align()) + extra * probe.pitch_align(),
            height: h.next_multiple_of(probe.height_align()) + extra * probe.height_align(),
            ..probe.surface()
        },
    )
    .unwrap()
}
fn plans() -> Vec<TransferPlan> {
    let mut seed = 0xd7c2_9b14_e62f_8031;
    let mut plans = Vec::new();
    for row in [RowSize::Kib2, RowSize::Kib4] {
        for slot in [0, 1, 2, 3, 4, 5, 8, 9, 10, 13, 14, 27, 28] {
            for e in [1, 2, 4, 8, 16] {
                if e == 16 && matches!(slot, 27 | 28) {
                    continue;
                }
                // Alternate cropped words (fallback) and complete packed rows.
                let w = (1 + random(&mut seed) % 257).next_multiple_of(if slot % 2 == 0 {
                    4
                } else {
                    1
                });
                let h = 1 + random(&mut seed) % 137;
                let slices = 1 + random(&mut seed) % 3;
                let l = layout(row, slot, e, w, h, random(&mut seed) % 2);
                let mut p = TransferPlan::new(l, w, h, slices).unwrap();
                p.swap_rb = e == 4 && random(&mut seed) & 1 != 0;
                plans.push(p);
            }
        }
    }
    // Colour views of slices SLICE_START.. (Layout::slice_view): a 2D view rotates its
    // banks from the first slice (FIRST_SLICE), the others are the parent layout.
    for slot in [0, 4, 10, 13, 14, 28] {
        for e in [2, 4, 8] {
            for first in [1, 3, 6, 21] {
                let w = 1 + random(&mut seed) % 129;
                let h = 1 + random(&mut seed) % 67;
                let parent = layout(RowSize::Kib2, slot, e, w, h, 0);
                let Some((_, view)) = parent.slice_view(first) else {
                    continue;
                };
                assert_eq!(view.first_slice() != 0, parent.macro_geometry().is_some());
                plans.push(TransferPlan::new(view, w, h, 1 + first % 2).unwrap());
            }
        }
    }
    plans
}
fn inverse(plan: &TransferPlan) -> [(u32, u32); 64] {
    let mut xy = [(0, 0); 64];
    for y in 0..8 {
        for x in 0..8 {
            xy[element_index(
                plan.layout.micro_order(),
                plan.layout.surface().element_bytes,
                x,
                y,
            )
            .unwrap() as usize] = (x, y);
        }
    }
    xy
}

// Direct transcription of fast_tile_offset. The CPU oracle below is Layout,
// whose independent AddrLib goldens are exercised by the tiling crate's suite.
fn fast_offset(k: &[u32; 20], p: &TransferPlan, x: u32, y: u32, z: u32, mut el: u32) -> u32 {
    let [_, e, kind, bw, bh, banks, aspect, split_bytes, pipe_cfg, ..] = *k;
    let s = p.layout.surface();
    if kind == 0 {
        return ((z * s.height + y) * s.pitch + x) * e;
    }
    if kind == 1 {
        return z * s.pitch * s.height * e + ((y >> 3) * (s.pitch >> 3) + (x >> 3)) * 64 * e + el;
    }
    let tile_bytes = (64 * e).min(split_bytes);
    let per_tile = (64 * e / split_bytes).max(1);
    let split = el >> split_bytes.trailing_zeros();
    el &= split_bytes - 1;
    let mp = 64 * bw * aspect;
    let mh = 8 * bh * banks / aspect;
    let macro_bytes = tile_bytes * (mp / 8) * (mh / 8) / (8 * banks);
    let per_row = s.pitch >> mp.trailing_zeros();
    let macro_off =
        ((y >> mh.trailing_zeros()) * per_row + (x >> mp.trailing_zeros())) * macro_bytes;
    let slice_bytes = per_row * (s.height >> mh.trailing_zeros()) * macro_bytes;
    let tile_off = (((y >> 3) & (bh - 1)) * bw + ((x >> 6) & (bw - 1))) * tile_bytes;
    let total = slice_bytes * (split + per_tile * z) + macro_off + el + tile_off;
    let bit = |v: u32, n: u32| (v >> n) & 1u32;
    let (tx, ty) = (x >> 3, y >> 3);
    let pipe = if pipe_cfg == 0 {
        (bit(tx, 0) ^ bit(ty, 0) ^ bit(tx, 1))
            | ((bit(tx, 1) ^ bit(ty, 1)) << 1)
            | ((bit(tx, 2) ^ bit(ty, 2)) << 2)
    } else {
        (bit(tx, 1) ^ bit(ty, 0) ^ bit(tx, 2))
            | ((bit(tx, 0) ^ bit(ty, 1)) << 1)
            | ((bit(tx, 2) ^ bit(ty, 2)) << 2)
    };
    let tx = x >> (6 + bw.trailing_zeros());
    let ty = y >> (3 + bh.trailing_zeros());
    let bank = match banks {
        16 => {
            (bit(tx, 0) ^ bit(ty, 3))
                | ((bit(tx, 1) ^ bit(ty, 2) ^ bit(ty, 3)) << 1)
                | ((bit(tx, 2) ^ bit(ty, 1)) << 2)
                | ((bit(tx, 3) ^ bit(ty, 0)) << 3)
        }
        8 => {
            (bit(tx, 0) ^ bit(ty, 2))
                | ((bit(tx, 1) ^ bit(ty, 1) ^ bit(ty, 2)) << 1)
                | ((bit(tx, 2) ^ bit(ty, 0)) << 2)
        }
        4 => (bit(tx, 0) ^ bit(ty, 1)) | ((bit(tx, 1) ^ bit(ty, 0)) << 1),
        _ => bit(tx, 0) ^ bit(ty, 0),
    };
    let bank = (bank ^ ((banks / 2 - 1) * (z + k[19])) ^ ((banks / 2 + 1) * split)) & (banks - 1);
    (total & 255) | (pipe << 8) | (bank << 11) | ((total >> 8) << (11 + banks.trailing_zeros()))
}
#[test]
fn micro_tile_runs_match_addrlib_layout_and_frame_boundaries() {
    let mut checked = 0usize;
    for p in plans() {
        let k = p.key(0).unwrap();
        if k[2] == 0 {
            continue;
        }
        let e = k[1];
        let run = k[7].min(256).min(64 * e);
        assert!(run.is_power_of_two() && 64 * e / run <= 16);
        let xy = inverse(&p);
        for z in 0..p.slices {
            for ty in (0..p.height).step_by(8) {
                for tx in (0..p.width).step_by(8) {
                    for local in 0..64 * e {
                        let base = fast_offset(&k, &p, tx, ty, z, local & !(run - 1));
                        let (x, y) = xy[(local / e) as usize];
                        let expected = p.layout.offset(tx + x, ty + y, z) + u64::from(local % e);
                        assert_eq!(
                            u64::from(base + (local & (run - 1))),
                            expected,
                            "{p:?} local={local}"
                        );
                        // A tagged source run may be replaced by a direct address only
                        // if its entire payload stays in the same logical 4 KiB page.
                        if local % run == 0 {
                            for first in [0, 4, 252, 256, 4092] {
                                let off = first + base;
                                let single = (off & 4095) + run <= 4096;
                                assert_eq!(single, off / 4096 == (off + run - 1) / 4096);
                            }
                        }
                        checked += 1;
                    }
                }
            }
        }
    }
    eprintln!("micro-tile address/run bytes checked={checked}");
    assert!(checked > 1_000_000);
}

#[test]
fn batched_expansion_owns_each_visible_pixel_once() {
    // Exercise every partial micro-tile/group width, split planes, orders,
    // padded pitches/heights and slices against the independent CPU layout.
    for row in [RowSize::Kib2, RowSize::Kib4] {
        for slot in [0, 1, 2, 3, 4, 5, 8, 9, 10, 13, 14, 27, 28] {
            for width in 1..=65 {
                let mut p =
                    TransferPlan::new(layout(row, slot, 4, width, 11, 1), width, 11, 2).unwrap();
                p.conversion = Some(TransferConversion {
                    bits: 8,
                    components: 4,
                    integer: false,
                    lookup: true,
                });
                let k = p.key(2).unwrap();
                let (profile, groups) = dispatch_profile(&p, &k, 2, 16, DispatchMode::Optimized);
                if k[2] == 0 {
                    assert_eq!(profile, 0);
                    continue;
                }
                assert_eq!(profile, 2);
                assert_eq!(groups, [width.div_ceil(32), 2, 2]);
                let run = k[7].min(256);
                assert!(run >= 64 && 4 * 256 / run <= 16);
                let xy = inverse(&p);
                let mut owners = vec![0u8; (width * 11 * 2) as usize];
                for z in 0..groups[2] {
                    for gy in 0..groups[1] {
                        for gx in 0..groups[0] {
                            for lane in 0..64 {
                                let tx = gx * 32 + (lane >> 4) * 8;
                                if tx >= width {
                                    continue;
                                }
                                let local = (lane & 15) * 16;
                                assert_eq!(local / run, (local + 15) / run);
                                let base = fast_offset(&k, &p, tx, gy * 8, z, local & !(run - 1));
                                for j in 0..4 {
                                    let (x, y) = xy[(local / 4 + j) as usize];
                                    let (x, y) = (tx + x, gy * 8 + y);
                                    assert_eq!(
                                        u64::from(base + (local & (run - 1)) + j * 4),
                                        p.layout.offset(x, y, z)
                                    );
                                    if x < width && y < 11 {
                                        owners[((z * 11 + y) * width + x) as usize] += 1;
                                    }
                                }
                            }
                        }
                    }
                }
                assert!(owners.iter().all(|&n| n == 1), "{p:?}");
                // The vector output profile must fall back for word-only BDA alignment.
                assert_eq!(dispatch_profile(&p, &k, 2, 4, DispatchMode::Optimized).0, 0);
            }
        }
    }
    for slot in [0, 5, 9, 14, 27, 28] {
        let p = TransferPlan::new(layout(RowSize::Kib2, slot, 1, 32, 9, 0), 32, 9, 1).unwrap();
        let k = p.key(1).unwrap();
        assert_eq!(
            dispatch_profile(&p, &k, 1, 16, DispatchMode::Optimized).0,
            0
        );
        if k[2] != 0 {
            assert_eq!(dispatch_profile(&p, &k, 1, 16, DispatchMode::RoundOne).0, 1);
            assert_eq!(
                dispatch_profile(&p, &k, 0, 16, DispatchMode::Optimized).0,
                1
            );
        }
    }
}

struct Fixture<'a> {
    // Retain both the payload and translation table until queue completion.
    _source: Buffer<'a>,
    _frames: Buffer<'a>,
    _lut: Buffer<'a>,
    dst: Buffer<'a>,
    dispatch: SurfaceDispatch,
    output: usize,
    dst_offset: usize,
}
impl<'a> Fixture<'a> {
    fn new(
        gpu: &'a Vk,
        p: &TransferPlan,
        direction: u32,
        source: &[u8],
        baseline: &[u8],
        lookup: &[u32],
        first: Option<usize>,
        mode: DispatchMode,
    ) -> Self {
        Self::with_dst_offset(gpu, p, direction, source, baseline, lookup, first, mode, 0)
    }
    fn with_dst_offset(
        gpu: &'a Vk,
        p: &TransferPlan,
        direction: u32,
        source: &[u8],
        baseline: &[u8],
        lookup: &[u32],
        first: Option<usize>,
        mode: DispatchMode,
        dst_offset: usize,
    ) -> Self {
        let usage =
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let n = source.len().next_multiple_of(4);
        let pages = (first.unwrap_or(0) + n).div_ceil(4096);
        // Reversed frames with a poison gap between each pair. Even adjacent
        // virtual pages never imply adjacent physical/device addresses.
        let mut src =
            Buffer::new(gpu, if first.is_some() { pages * 8192 } else { n }, usage).unwrap();
        let mut frames = Buffer::new(gpu, ((pages + 1) * 8).max(8), usage).unwrap();
        let address = if let Some(first) = first {
            let mut physical = vec![0xb9; pages * 8192];
            for (i, &v) in source.iter().enumerate() {
                let off = first + i;
                physical[(pages - 1 - off / 4096) * 8192 + off % 4096] = v;
            }
            // The shader may read the last padded word, just as production does.
            for i in source.len()..n {
                let off = first + i;
                physical[(pages - 1 - off / 4096) * 8192 + off % 4096] = 0;
            }
            src.write(0, &physical).unwrap();
            let entries = std::iter::once(first as u64)
                .chain((0..pages).map(|i| src.address() + ((pages - 1 - i) * 8192) as u64));
            frames
                .write(0, &entries.flat_map(u64::to_le_bytes).collect::<Vec<_>>())
                .unwrap();
            frames.address() | 1
        } else {
            src.write(0, &vec![0; n]).unwrap();
            src.write(0, source).unwrap();
            src.address()
        };
        let output = if direction == 1 {
            p.tiled_bytes()
        } else {
            p.output_bytes()
        };
        let mut dst =
            Buffer::new(gpu, dst_offset + output.next_multiple_of(4) + 16, usage).unwrap();
        dst.write(0, &vec![0xa5; dst_offset + output.next_multiple_of(4) + 16])
            .unwrap();
        if !baseline.is_empty() {
            dst.write(dst_offset, baseline).unwrap();
        }
        let mut lut = Buffer::new(gpu, (lookup.len() * 4).max(4), usage).unwrap();
        if !lookup.is_empty() {
            lut.write(
                0,
                &lookup
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
        let dispatch = gpu
            .surface_dispatch_impl(
                p,
                direction,
                address,
                dst.address() + dst_offset as u64,
                lut.address(),
                mode,
            )
            .unwrap();
        Self {
            _source: src,
            _frames: frames,
            _lut: lut,
            dst,
            dispatch,
            output,
            dst_offset,
        }
    }
    fn read(&mut self) -> Vec<u8> {
        let mut data = vec![0; self.dst_offset + self.output.next_multiple_of(4) + 16];
        self.dst.read(0, &mut data).unwrap();
        assert!(
            data[..self.dst_offset].iter().all(|&v| v == 0xa5),
            "output prefix overwritten"
        );
        assert!(
            data[self.dst_offset + self.output.next_multiple_of(4)..]
                .iter()
                .all(|&v| v == 0xa5),
            "output guard overwritten"
        );
        data[self.dst_offset..self.dst_offset + self.output].to_vec()
    }
}
fn bytes(seed: &mut u64, n: usize) -> Vec<u8> {
    (0..n).map(|_| random(seed) as u8).collect()
}
#[test]
#[ignore = "requires Vulkan compute; seeded byte differential, original/fast/CPU and non-contiguous 4 KiB frames"]
fn gpu_randomized_transfers_and_expansion_match_reference() {
    let gpu = Vk::new().unwrap();
    let _queue = gpu.submission.lock().unwrap();
    let mut seed = 0xe18c_7a63_4025_b9df;
    let mut count = 0;
    for (case, p) in plans().into_iter().enumerate() {
        let linear = bytes(&mut seed, p.linear_bytes());
        let baseline = bytes(&mut seed, p.tiled_bytes());
        let mut expected_tile = baseline.clone();
        p.layout
            .tile(&linear, p.width, p.height, p.slices, &mut expected_tile)
            .unwrap();
        // The public CPU permutation has no RGBA swap flag.
        if p.swap_rb {
            let mut swapped = linear.clone();
            for word in swapped.chunks_exact_mut(4) {
                word.swap(0, 2);
            }
            p.layout
                .tile(&swapped, p.width, p.height, p.slices, &mut expected_tile)
                .unwrap();
        }
        let mut expected_linear = vec![0; p.linear_bytes()];
        p.layout
            .detile(&baseline, p.width, p.height, p.slices, &mut expected_linear)
            .unwrap();
        if p.swap_rb {
            for word in expected_linear.chunks_exact_mut(4) {
                word.swap(0, 2);
            }
        }
        for (direction, source, dest, expected) in [
            (0, baseline.as_slice(), &[][..], expected_linear.as_slice()),
            (
                1,
                linear.as_slice(),
                baseline.as_slice(),
                expected_tile.as_slice(),
            ),
        ] {
            // Alternate direct and deliberately page-crossing tagged inputs.
            let first = if case % 3 == 0 {
                None
            } else {
                Some([4, 252, 256, 4092][case % 4])
            };
            let mut old = Fixture::new(
                &gpu,
                &p,
                direction,
                source,
                dest,
                &[],
                first,
                DispatchMode::Reference,
            );
            let mut new = Fixture::new(
                &gpu,
                &p,
                direction,
                source,
                dest,
                &[],
                first,
                DispatchMode::Optimized,
            );
            gpu.commands(|d, cmd| {
                old.dispatch.record(d, cmd);
                new.dispatch.record(d, cmd);
            })
            .unwrap();
            assert_eq!(
                old.read(),
                expected,
                "original case={case} direction={direction} {p:?}"
            );
            assert_eq!(
                new.read(),
                expected,
                "fast case={case} direction={direction} {p:?}"
            );
            count += 1;
        }
        // Every byte/half/word component size, 1/2/4 components, raw integer
        // packing and interpreter lookup results, on both address modes.
        let e = p.layout.surface().element_bytes;
        let bits = [8, 16, 32][case % 3];
        let components = e * 8 / bits;
        if matches!(components, 1 | 2 | 4) && e * 8 == bits * components {
            let mut p = p.clone();
            p.swap_rb = false;
            let integer = case % 2 == 0;
            let lookup: Vec<_> = if !integer && bits < 32 {
                (0..1u32 << bits)
                    .map(|v| opgpu_gcn::interp::texture::component(v, bits, 0).unwrap())
                    .collect()
            } else {
                vec![]
            };
            p.conversion = Some(TransferConversion {
                bits,
                components,
                integer,
                lookup: !lookup.is_empty(),
            });
            let mut raw = vec![0; p.linear_bytes()];
            p.layout
                .detile(&baseline, p.width, p.height, p.slices, &mut raw)
                .unwrap();
            let mut expected = Vec::new();
            for pixel in raw.chunks_exact(e as usize) {
                let mut values = [0, 0, 0, if integer { 1 } else { 1f32.to_bits() }];
                for (c, b) in pixel.chunks_exact(bits as usize / 8).enumerate() {
                    let mut v = [0; 4];
                    v[..b.len()].copy_from_slice(b);
                    let v = u32::from_le_bytes(v);
                    values[c] = if lookup.is_empty() {
                        v
                    } else {
                        lookup[v as usize]
                    };
                }
                for v in values {
                    expected.extend_from_slice(
                        &v.to_le_bytes()[..if integer { bits as usize / 8 } else { 4 }],
                    );
                }
            }
            for first in [None, Some(4092)] {
                let mut old = Fixture::new(
                    &gpu,
                    &p,
                    2,
                    &baseline,
                    &[],
                    &lookup,
                    first,
                    DispatchMode::Reference,
                );
                let mut new = Fixture::new(
                    &gpu,
                    &p,
                    2,
                    &baseline,
                    &[],
                    &lookup,
                    first,
                    DispatchMode::Optimized,
                );
                gpu.commands(|d, cmd| {
                    old.dispatch.record(d, cmd);
                    new.dispatch.record(d, cmd);
                })
                .unwrap();
                assert_eq!(old.read(), expected, "original expansion case={case}");
                assert_eq!(new.read(), expected, "fast expansion case={case}");
                count += 1;
            }
        }
    }
    eprintln!("randomized compute differential profiles={count}");
}

#[test]
#[ignore = "requires Vulkan compute; round-two batched RGBA8 and independent D32/S8 old/round-one/new/CPU differential"]
fn gpu_randomized_batched_expansion_and_s8_stores_match_reference() {
    let gpu = Vk::new().unwrap();
    let _queue = gpu.submission.lock().unwrap();
    let mut seed = 0x63f0_eda1_523b_947c;
    let mut count = 0;
    for row in [RowSize::Kib2, RowSize::Kib4] {
        for slot in [0, 1, 2, 3, 4, 5, 8, 9, 10, 13, 14, 27, 28] {
            for (case, width) in [1, 7, 8, 9, 31, 32, 33, 65].into_iter().enumerate() {
                let height = 1 + random(&mut seed) % 21;
                let slices = 1 + random(&mut seed) % 3;
                let mut p = TransferPlan::new(
                    layout(row, slot, 4, width, height, random(&mut seed) % 2),
                    width,
                    height,
                    slices,
                )
                .unwrap();
                // Include exact UNORM/SNORM/scaled lookup tables and arbitrary
                // table bits (NaNs included), plus the non-lookup profile.
                let lut: Vec<_> = match case % 5 {
                    0..=2 => (0..256)
                        .map(|v| {
                            opgpu_gcn::interp::texture::component(v, 8, [0, 1, 2][case % 5])
                                .unwrap()
                        })
                        .collect(),
                    3 => (0..256).map(|_| random(&mut seed)).collect(),
                    _ => vec![],
                };
                p.conversion = Some(TransferConversion {
                    bits: 8,
                    components: 4,
                    integer: false,
                    lookup: !lut.is_empty(),
                });
                let tiled = bytes(&mut seed, p.tiled_bytes());
                let mut linear = vec![0; p.linear_bytes()];
                p.layout
                    .detile(&tiled, width, height, slices, &mut linear)
                    .unwrap();
                let expected: Vec<_> = linear
                    .iter()
                    .flat_map(|&v| {
                        if lut.is_empty() {
                            u32::from(v)
                        } else {
                            lut[v as usize]
                        }
                        .to_le_bytes()
                    })
                    .collect();
                // Offsets cover vector alignment and both crossing/non-crossing
                // runs in fragmented physical frames. One mode also checks the
                // destination alignment fallback and its prefix guard.
                for first in [None, Some([4, 12, 252, 256, 4080, 4092][case % 6])] {
                    for mode in [
                        DispatchMode::Reference,
                        DispatchMode::RoundOne,
                        DispatchMode::Optimized,
                    ] {
                        let mut fixture = Fixture::new(&gpu, &p, 2, &tiled, &[], &lut, first, mode);
                        gpu.commands(|d, cmd| fixture.dispatch.record(d, cmd))
                            .unwrap();
                        assert_eq!(
                            fixture.read(),
                            expected,
                            "RGBA8 {row:?} slot={slot} width={width} first={first:?}"
                        );
                        count += 1;
                    }
                }
                let mut fallback = Fixture::with_dst_offset(
                    &gpu,
                    &p,
                    2,
                    &tiled,
                    &[],
                    &lut,
                    Some(4092),
                    DispatchMode::Optimized,
                    4,
                );
                gpu.commands(|d, cmd| fallback.dispatch.record(d, cmd))
                    .unwrap();
                assert_eq!(
                    fallback.read(),
                    expected,
                    "word-aligned destination fallback"
                );
                count += 1;
            }
        }
        for depth_slot in 0..=5 {
            for width in [4, 12, 32, 65, 128] {
                let height = 1 + random(&mut seed) % 37;
                let z = layout(row, depth_slot, 4, width, height, 1);
                let s = layout(row, (random(&mut seed) % 6) as u8, 1, width, height, 1);
                let p = TransferPlan::depth_planes(z, Some(s), width, height).unwrap();
                let linear = bytes(&mut seed, p.linear_bytes());
                let baseline = bytes(&mut seed, p.tiled_bytes());
                let mut expected = baseline.clone();
                let depth_linear = (width * height * 4) as usize;
                let depth_tiled = z.size_bytes(1) as usize;
                z.tile(
                    &linear[..depth_linear],
                    width,
                    height,
                    1,
                    &mut expected[..depth_tiled],
                )
                .unwrap();
                s.tile(
                    &linear[depth_linear..],
                    width,
                    height,
                    1,
                    &mut expected[depth_tiled..],
                )
                .unwrap();
                for mode in [
                    DispatchMode::Reference,
                    DispatchMode::RoundOne,
                    DispatchMode::Optimized,
                ] {
                    let mut fixture =
                        Fixture::new(&gpu, &p, 1, &linear, &baseline, &[], None, mode);
                    gpu.commands(|d, cmd| fixture.dispatch.record(d, cmd))
                        .unwrap();
                    assert_eq!(
                        fixture.read(),
                        expected,
                        "D32/S8 {row:?} depth_slot={depth_slot} width={width}"
                    );
                    count += 1;
                }
            }
        }
    }
    eprintln!("round-two randomized compute differential profiles={count}");
    assert_eq!(count, 1636);
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}
// Timestamp the dispatch itself, after allocations, CPU input generation and
// pipeline compilation. Alternate A/B order to limit clock/thermal bias.
fn benchmark(gpu: &Vk, name: &str, old: &SurfaceDispatch, new: &SurfaceDispatch) -> (f64, f64) {
    assert!(gpu.timestamp_bits > 0, "compute queue has no timestamps");
    let per = if old.stencil.is_some() { 2 } else { 1 };
    let mut timer = gpu.surface_timer(2 * per).unwrap();
    let mut times = [Vec::new(), Vec::new()];
    for sample in 0..49 {
        timer.roles.clear();
        let order = if sample % 2 == 0 { [0, 1] } else { [1, 0] };
        gpu.commands(|d, cmd| {
            timer.reset(d, cmd);
            for i in order {
                [old, new][i].record_timed(d, cmd, Some(&mut timer));
            }
        })
        .unwrap();
        let mut ticks = vec![0u64; (4 * per) as usize];
        unsafe {
            gpu.device
                .get_query_pool_results(timer.pool, 0, &mut ticks, vk::QueryResultFlags::TYPE_64)
                .unwrap();
        }
        let mask = u64::MAX >> (64 - gpu.timestamp_bits);
        if sample >= 8 {
            for (slot, i) in order.into_iter().enumerate() {
                let start = slot * per as usize * 2;
                let ns: u64 = ticks[start..start + per as usize * 2]
                    .chunks_exact(2)
                    .map(|pair| pair[1].wrapping_sub(pair[0]) & mask)
                    .sum();
                times[i].push(ns as f64 * gpu.limits.timestamp_period as f64 / 1e6);
            }
        }
    }
    let a = median(&mut times[0]);
    let b = median(&mut times[1]);
    eprintln!(
        "tiling_bench surface={name} old_ms={a:.6} new_ms={b:.6} speedup={:.3} samples=41",
        a / b
    );
    (a, b)
}
#[test]
#[ignore = "requires Mac MoltenVK GPU timestamps; 1920x1088 original/fast transfer and HTILE A/B microbenchmark"]
fn gpu_tiling_timestamp_microbenchmark() {
    let gpu = Vk::new().unwrap();
    let _queue = gpu.submission.lock().unwrap();
    let mut seed = 0x5134_31ca_efab_9267;
    for (name, slot, e) in [("colour", 14, 4), ("depth_d32", 0, 4), ("stencil_s8", 0, 1)] {
        let l = layout(RowSize::Kib2, slot, e, 1920, 1088, 0);
        let p = TransferPlan::new(l, 1920, 1088, 1).unwrap();
        let linear = bytes(&mut seed, p.linear_bytes());
        let tiled = bytes(&mut seed, p.tiled_bytes());
        for (direction, source, baseline) in [
            (0, tiled.as_slice(), &[][..]),
            (1, linear.as_slice(), tiled.as_slice()),
        ] {
            for first in [None, Some(256)] {
                let mut old = Fixture::new(
                    &gpu,
                    &p,
                    direction,
                    source,
                    baseline,
                    &[],
                    first,
                    DispatchMode::Reference,
                );
                let mut new = Fixture::new(
                    &gpu,
                    &p,
                    direction,
                    source,
                    baseline,
                    &[],
                    first,
                    DispatchMode::Optimized,
                );
                benchmark(
                    &gpu,
                    &format!(
                        "{name}_{}_{}",
                        ["detile", "tile"][direction as usize],
                        if first.is_some() { "frames" } else { "direct" }
                    ),
                    &old.dispatch,
                    &new.dispatch,
                );
                assert_eq!(old.read(), new.read(), "benchmark output {name}");
                if name == "stencil_s8" && direction == 1 {
                    let mut round_one = Fixture::new(
                        &gpu,
                        &p,
                        direction,
                        source,
                        baseline,
                        &[],
                        first,
                        DispatchMode::RoundOne,
                    );
                    benchmark(
                        &gpu,
                        &format!(
                            "stencil_s8_tile_{}_round1",
                            if first.is_some() { "frames" } else { "direct" }
                        ),
                        &round_one.dispatch,
                        &new.dispatch,
                    );
                    assert_eq!(round_one.read(), new.read());
                }
            }
        }
    }
    // Both address kinds, split/non-split runs, exact lookup/raw expansion,
    // and aligned/word-only/cross-page sources for the new vector-load path.
    for (name, slot) in [("rgba8", 14), ("rgba8_split64", 0), ("rgba8_micro", 13)] {
        let mut p = TransferPlan::new(layout(RowSize::Kib2, slot, 4, 1920, 1088, 0), 1920, 1088, 1)
            .unwrap();
        let tiled = bytes(&mut seed, p.tiled_bytes());
        for lookup in [true, false] {
            p.conversion = Some(TransferConversion {
                bits: 8,
                components: 4,
                integer: false,
                lookup,
            });
            let lut: Vec<_> = if lookup {
                (0..256)
                    .map(|v| opgpu_gcn::interp::texture::component(v, 8, 0).unwrap())
                    .collect()
            } else {
                vec![]
            };
            for first in [None, Some(256), Some(4092)] {
                let label = format!(
                    "{name}_expand_{}{}",
                    match first {
                        None => "direct",
                        Some(256) => "frames",
                        _ => "crossing",
                    },
                    if lookup { "" } else { "_raw" }
                );
                let mut old = Fixture::new(
                    &gpu,
                    &p,
                    2,
                    &tiled,
                    &[],
                    &lut,
                    first,
                    DispatchMode::Reference,
                );
                let mut round_one = Fixture::new(
                    &gpu,
                    &p,
                    2,
                    &tiled,
                    &[],
                    &lut,
                    first,
                    DispatchMode::RoundOne,
                );
                let mut new = Fixture::new(
                    &gpu,
                    &p,
                    2,
                    &tiled,
                    &[],
                    &lut,
                    first,
                    DispatchMode::Optimized,
                );
                benchmark(&gpu, &label, &old.dispatch, &new.dispatch);
                benchmark(
                    &gpu,
                    &format!("{label}_round1"),
                    &round_one.dispatch,
                    &new.dispatch,
                );
                assert_eq!(old.read(), new.read(), "{label}");
                assert_eq!(round_one.read(), new.read(), "{label} round1");
            }
        }
    }
    let z = layout(RowSize::Kib2, 0, 4, 1920, 1088, 0);
    let s = layout(RowSize::Kib2, 0, 1, 1920, 1088, 0);
    let p = TransferPlan::depth_planes(z, Some(s), 1920, 1088).unwrap();
    let linear = bytes(&mut seed, p.linear_bytes());
    let tiled = bytes(&mut seed, p.tiled_bytes());
    for (direction, source, baseline) in [
        (0, tiled.as_slice(), &[][..]),
        (1, linear.as_slice(), tiled.as_slice()),
    ] {
        let mut old = Fixture::new(
            &gpu,
            &p,
            direction,
            source,
            baseline,
            &[],
            None,
            DispatchMode::Reference,
        );
        let mut new = Fixture::new(
            &gpu,
            &p,
            direction,
            source,
            baseline,
            &[],
            None,
            DispatchMode::Optimized,
        );
        benchmark(
            &gpu,
            &format!("depth_d32_s8_{}", ["detile", "tile"][direction as usize]),
            &old.dispatch,
            &new.dispatch,
        );
        assert_eq!(old.read(), new.read());
        if direction == 1 {
            let mut round_one = Fixture::new(
                &gpu,
                &p,
                direction,
                source,
                baseline,
                &[],
                None,
                DispatchMode::RoundOne,
            );
            benchmark(
                &gpu,
                "depth_d32_s8_tile_round1",
                &round_one.dispatch,
                &new.dispatch,
            );
            assert_eq!(round_one.read(), new.read());
        }
    }
    // Actual HTILE metadata expansion is a Vulkan fill, outside the existing
    // gpu_surface expand timer (which measures texture component expansion).
    // Measure the admitted clear path's full D32 fill and metadata fill too.
    let p = TransferPlan::new(layout(RowSize::Kib2, 0, 4, 1920, 1088, 0), 1920, 1088, 1).unwrap();
    let metadata = p.layout.surface().pitch.next_multiple_of(512) as usize
        * p.layout.surface().height.next_multiple_of(512) as usize
        / 16;
    let usage = vk::BufferUsageFlags::TRANSFER_DST;
    let mut dst = Buffer::new(&gpu, p.tiled_bytes() + metadata, usage).unwrap();
    let timer = gpu.surface_timer(1).unwrap();
    let mut samples = Vec::new();
    for sample in 0..49 {
        gpu.commands(|d, cmd| unsafe {
            timer.reset(d, cmd);
            d.cmd_write_timestamp(cmd, vk::PipelineStageFlags::TOP_OF_PIPE, timer.pool, 0);
            d.cmd_fill_buffer(
                cmd,
                dst.buffer,
                0,
                p.tiled_bytes() as u64,
                0.75f32.to_bits(),
            );
            d.cmd_fill_buffer(
                cmd,
                dst.buffer,
                p.tiled_bytes() as u64,
                metadata as u64,
                0xfffc_000f,
            );
            d.cmd_write_timestamp(cmd, vk::PipelineStageFlags::BOTTOM_OF_PIPE, timer.pool, 1);
        })
        .unwrap();
        let mut ticks = [0u64; 2];
        unsafe {
            gpu.device
                .get_query_pool_results(timer.pool, 0, &mut ticks, vk::QueryResultFlags::TYPE_64)
                .unwrap();
        }
        if sample >= 8 {
            samples.push(
                (ticks[1].wrapping_sub(ticks[0]) & (u64::MAX >> (64 - gpu.timestamp_bits))) as f64
                    * gpu.limits.timestamp_period as f64
                    / 1e6,
            );
        }
    }
    let ms = median(&mut samples);
    eprintln!("tiling_bench surface=htile_d32_clear_and_metadata_fill old_ms={ms:.6} new_ms={ms:.6} unchanged=true samples=41");
    let mut actual = vec![0; p.tiled_bytes() + metadata];
    dst.read(0, &mut actual).unwrap();
    assert!(actual[..p.tiled_bytes()]
        .chunks_exact(4)
        .all(|b| b == 0.75f32.to_bits().to_le_bytes()));
    assert!(actual[p.tiled_bytes()..]
        .chunks_exact(4)
        .all(|b| b == 0xfffc_000fu32.to_le_bytes()));
}
