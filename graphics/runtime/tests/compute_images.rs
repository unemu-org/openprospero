// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Authored gfx701 storage-image kernels (S35 batch 7). Encodings were checked
//! with Homebrew LLVM 23.1.2 `llvm-mc -arch=amdgcn -mcpu=gfx701 -show-encoding`;
//! nothing is extracted from a title. Texel placement is checked against the
//! tiling crate's bulk detile path, element bytes against hand-derived values.
//! These tests run without Vulkan or unemups4.
use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
use opgpu_runtime::{draw::DrawEngine, *};
use opgpu_surface::{mip, resolve, Shape};
use opgpu_tiling::{RowSize, Tables};

const IB: u64 = 0x10000;
const CODE: u64 = 0x20000;
const BUF: u64 = 0x30000;
const OUT: u64 = 0x38000;
const LABEL: u64 = 0x3f000;
const IMG: u64 = 0x100000;
const END: u32 = 0xbf810000;
const WAIT: u32 = 0xbf8c0f70;

#[derive(Default)]
struct Capture {
    events: Vec<Event>,
}
impl Sink for Capture {
    fn event(&mut self, e: Event) {
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}
struct Time;
impl clock::Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        0
    }
}

fn packet(words: &mut Vec<u32>, op: u8, body: &[u32]) {
    words.push(pkt3(op, (body.len() - 1) as u16, false) | 2);
    words.extend(body);
}
fn sh(words: &mut Vec<u32>, index: u32, values: &[u32]) {
    let mut body = vec![index - 0x2c00];
    body.extend(values);
    packet(words, op::SET_SH_REG, &body);
}
/// 16 VGPRs, 24 SGPRs; `tid` thread-ID VGPRs; TGID X/Y when `groups`.
fn launch(words: &mut Vec<u32>, threads: [u32; 3], users: &[u32], tid: u32, groups: bool) {
    sh(words, 0x2e07, &threads);
    sh(words, 0x2e0c, &[(CODE >> 8) as u32, 0]);
    let tgid = if groups { 3 << 7 } else { 0 };
    sh(
        words,
        0x2e12,
        &[3 | 2 << 6, (users.len() as u32) << 1 | tgid | tid << 11],
    );
    sh(words, 0x2e40, users);
}
fn direct(words: &mut Vec<u32>, grid: [u32; 3]) {
    packet(words, op::DISPATCH_DIRECT, &[grid[0], grid[1], grid[2], 5]);
}
fn label(words: &mut Vec<u32>, value: u32) {
    packet(
        words,
        op::EVENT_WRITE_EOP,
        &[0x514, LABEL as u32, 1 << 29, value, 0],
    );
}
fn vsharp(va: u64, stride: u32, records: u32) -> [u32; 4] {
    [
        va as u32,
        (va >> 32) as u32 | stride << 16,
        records,
        0x24fac,
    ]
}

/// MIMG with UNORM set (ISA table 8.7: required for stores), srsrc in SGPRs.
fn mimg(op: u32, dmask: u32, da: bool, vaddr: u32, vdata: u32, srsrc: u32) -> [u32; 2] {
    [
        0xf000_0000 | op << 18 | 1 << 12 | u32::from(da) << 14 | dmask << 8,
        vaddr | vdata << 8 | (srsrc / 4) << 16,
    ]
}
const LOAD: u32 = 0;
const LOAD_MIP: u32 = 1;
const STORE: u32 = 8;
const STORE_MIP: u32 = 9;
/// MUBUF dwordx4 IDXEN, SOFFSET = 0.
fn buffer(store: bool, vdata: u32, vaddr: u32, srsrc: u32) -> [u32; 2] {
    [
        0xe000_2000 | if store { 30 } else { 14 } << 18,
        0x8000_0000 | (srsrc / 4) << 16 | vdata << 8 | vaddr,
    ]
}
fn mov(v: u32, value: u32) -> [u32; 2] {
    [0x7e0002ff | v << 17, value]
}
/// v6 = v1 * 8 + v0 (+ v2 * 64 with `layered`).
fn index(layered: bool) -> Vec<u32> {
    let mut code = vec![0x340c0283, 0x4a0c0106];
    if layered {
        code.extend([0x340e0486, 0x4a0c0f06]);
    }
    code
}

#[test]
fn encodings_match_llvm_gfx701() {
    assert_eq!(mimg(STORE, 15, false, 0, 2, 0), [0xf0201f00, 0x00000200]);
    assert_eq!(mimg(STORE, 9, false, 0, 2, 0), [0xf0201900, 0x00000200]);
    assert_eq!(mimg(STORE, 15, true, 0, 3, 0), [0xf0205f00, 0x00000300]);
    assert_eq!(
        mimg(STORE_MIP, 15, false, 0, 2, 0),
        [0xf0241f00, 0x00000200]
    );
    assert_eq!(mimg(LOAD, 15, false, 0, 2, 0), [0xf0001f00, 0x00000200]);
    assert_eq!(mimg(LOAD_MIP, 15, false, 0, 2, 0), [0xf0041f00, 0x00000200]);
    assert_eq!(buffer(false, 2, 6, 8), [0xe0382000, 0x80020206]);
    assert_eq!(buffer(true, 2, 6, 8), [0xe0782000, 0x80020206]);
}

struct Image {
    t: [u32; 8],
    surface: opgpu_surface::Resolved,
    map_bytes: u64,
}

#[allow(clippy::too_many_arguments)]
fn image(
    dfmt: u32,
    nfmt: u32,
    size: [u32; 2],
    tile: u32,
    ty: u32,
    slices: u32,
    view: (u32, u32),
    levels: u32,
    sel: [u32; 4],
) -> Image {
    let tables = Tables::liverpool(RowSize::Kib2);
    let element = opgpu_surface::format::image_element(dfmt).unwrap();
    let chain = mip::chain(
        &tables,
        &mip::ChainInput {
            tile_index: tile as u8,
            element,
            base_pitch: size[0],
            height: size[1],
            shape: Shape::Array(slices),
            levels,
            pow2_pad: levels > 1,
        },
    )
    .unwrap();
    let pitch = chain[0].pitch;
    let t = [
        (IMG >> 8) as u32,
        dfmt << 20 | nfmt << 26,
        (size[0] - 1) | (size[1] - 1) << 14,
        sel[0]
            | sel[1] << 3
            | sel[2] << 6
            | sel[3] << 9
            | (levels - 1) << 16
            | tile << 20
            | u32::from(levels > 1) << 25
            | ty << 28,
        (slices - 1) | (pitch - 1) << 13,
        view.0 | view.1 << 13,
        0,
        0,
    ];
    let surface = resolve::image(&tables, &ImageRsrc(t)).unwrap();
    let map_bytes = surface.bytes.next_multiple_of(4096) + 4096;
    Image {
        t,
        surface,
        map_bytes,
    }
}
const RGBA: [u32; 4] = [4, 5, 6, 7];

fn setup(words: &[u32], code: &[u32], img: &Image, attr: u32) -> (Runtime, PageImages, Submit) {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    r.lane.draws = Some(DrawEngine::default());
    let mut p = PageImages::default();
    p.insert(1, 0, vec![0xa5; 0x30000]).unwrap();
    p.write(1, 0, &to_bytes(words)).unwrap();
    p.write(1, 0x10000, &to_bytes(code)).unwrap();
    p.insert(2, 0, vec![0xa5; img.map_bytes as usize]).unwrap();
    for (va, backing, off, len, attr) in [
        (IB, 1, 0, 0x8000, GPU_READ | GPU_WRITE),
        (CODE, 1, 0x10000, code.len() as u64 * 4, GPU_READ),
        (BUF, 1, 0x18000, 0x8000, GPU_READ | GPU_WRITE),
        (OUT, 1, 0x20000, 0x7000, GPU_READ | GPU_WRITE),
        (LABEL, 1, 0x27000, 64, GPU_READ | GPU_WRITE),
        (IMG, 2, 0, img.map_bytes, attr),
    ] {
        r.device
            .mappings
            .map(
                1,
                Map {
                    va,
                    size: len,
                    attr,
                    backing,
                    backing_offset: off,
                },
            )
            .unwrap();
    }
    let s = Submit {
        ctx: 1,
        queue: 0,
        submit_id: 9,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: IB,
            dwords: words.len() as u32,
            kind: 0,
        }],
    };
    (r, p, s)
}
fn read(r: &Runtime, p: &PageImages, va: u64, n: usize) -> Vec<u8> {
    let mut bytes = vec![0; n];
    r.device.mappings.read(p, 1, va, &mut bytes).unwrap();
    bytes
}
fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| u32::from_le_bytes(*v))
        .collect()
}
fn submit(r: &mut Runtime, p: &mut PageImages, s: &Submit) -> (Result<Summary, Fault>, Capture) {
    let mut c = Capture::default();
    let result = r.submit(s, p, &mut Time, &mut c);
    (result, c)
}
fn completed(c: &Capture) -> bool {
    c.events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. }))
}
/// Element bytes of level 0 / `slice`, through the tiling crate's bulk detiler.
fn linear(img: &Image, memory: &[u8], slice: u32) -> Vec<u8> {
    let l = &img.surface.levels[0];
    let size = img.surface.format.element.bytes as usize;
    let (w, h) = (l.pitch, l.height);
    let mut out = vec![0; w as usize * h as usize * size * l.slices as usize];
    l.layout
        .detile(&memory[l.offset as usize..], w, h, l.slices, &mut out)
        .unwrap();
    let plane = w as usize * h as usize * size;
    out[slice as usize * plane..][..plane].to_vec()
}
fn texel(img: &Image, plane: &[u8], x: u32, y: u32) -> Vec<u8> {
    let size = img.surface.format.element.bytes as usize;
    let at = (y as usize * img.surface.levels[0].pitch as usize + x as usize) * size;
    plane[at..at + size].to_vec()
}

/// Copy 8x8 register quadruples from BUF into the image, then (second dispatch)
/// copy the image back to OUT through IMAGE_LOAD.
fn round_trip(img: &Image, input: &[[u32; 4]]) -> (Runtime, PageImages, Vec<[u32; 4]>) {
    let mut users = img.t.to_vec();
    users.extend(vsharp(BUF, 16, 64));
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &users, 1, false);
    direct(&mut w, [1, 1, 1]);
    // Same kernel shape; the second dispatch's V# names OUT.
    sh(&mut w, 0x2e48, &vsharp(OUT, 16, 64));
    sh(&mut w, 0x2e0c, &[((CODE + 0x100) >> 8) as u32, 0]);
    direct(&mut w, [1, 1, 1]);
    label(&mut w, 0x600d);
    let mut code = index(false);
    code.extend(buffer(false, 2, 6, 8));
    code.push(WAIT);
    code.extend(mimg(STORE, 15, false, 0, 2, 0));
    code.push(END);
    code.resize(64, 0xbf800000);
    code.extend(index(false));
    code.extend(mimg(LOAD, 15, false, 0, 2, 0));
    code.push(WAIT);
    code.extend(buffer(true, 2, 6, 8));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, img, GPU_READ | GPU_WRITE);
    let data: Vec<u32> = input.iter().flatten().copied().collect();
    p.write(1, 0x18000, &to_bytes(&data)).unwrap();
    let (result, c) = submit(&mut r, &mut p, &s);
    assert_eq!(result.unwrap().executed_dispatches, 2);
    assert!(completed(&c));
    assert_eq!(words(&read(&r, &p, LABEL, 4)), [0x600d]);
    let out = words(&read(&r, &p, OUT, 64 * 16));
    let out = out.as_chunks::<4>().0.to_vec();
    (r, p, out)
}

fn unorm(n: u32, max: u32) -> u32 {
    (n as f32 / max as f32).to_bits()
}

#[test]
fn store_load_round_trips_per_format_linear_and_tiled() {
    // (data format, num format, components, register value of component c of texel i)
    type Gen = fn(usize, usize) -> u32;
    let formats: [(u32, u32, usize, Gen); 12] = [
        (10, 0, 4, |i, c| {
            unorm(((i * 31 + c * 50) % 256) as u32, 255)
        }), // RGBA8 UNORM
        // RGBA8 SNORM: n / 127 for n in -127..=127, exact in both directions.
        (10, 1, 4, |i, c| {
            ((((i * 7 + c * 40) % 255) as f32 - 127.0) / 127.0).to_bits()
        }),
        (10, 4, 4, |i, c| ((i * 13 + c) % 256) as u32), // RGBA8 UINT
        (12, 7, 4, |i, c| {
            ((i as f32 - 20.0) * 0.25 + c as f32).to_bits()
        }), // RGBA16F
        (12, 5, 4, |i, c| ((i as i32 - 32) * 100 - c as i32) as u32), // RGBA16 SINT
        (5, 7, 2, |i, c| (i as f32 * 0.5 + c as f32 * 8.0).to_bits()), // RG16F
        (4, 7, 1, |i, _| (i as f32 * 1.0e-3 - 0.03).to_bits()), // R32F
        (4, 4, 1, |i, _| 0x8000_0001u32.wrapping_mul(i as u32 + 3)), // R32UI
        (2, 0, 1, |i, _| unorm((i * 1021) as u32, 65535)), // R16 UNORM
        (14, 7, 4, |i, c| ((i * 4 + c) as f32 * 3.5 - 7.0).to_bits()), // RGBA32F
        (6, 7, 3, |i, c| ((i % 32) as f32 * 0.5 + c as f32).to_bits()), // R11G11B10F
        (3, 0, 2, |i, c| unorm(((i * 3 + c * 128) % 256) as u32, 255)), // RG8 UNORM
    ];
    for (dfmt, nfmt, comps, gen) in formats {
        for tile in [8, 13, 14] {
            let img = image(dfmt, nfmt, [8, 8], tile, 9, 1, (0, 0), 1, RGBA);
            let input: Vec<[u32; 4]> = (0..64)
                .map(|i| std::array::from_fn(|c| gen(i, c)))
                .collect();
            let (_, _, out) = round_trip(&img, &input);
            let integer = matches!(nfmt, 4 | 5);
            for (i, (got, sent)) in out.iter().zip(&input).enumerate() {
                let expected: [u32; 4] = std::array::from_fn(|c| {
                    if c < comps {
                        sent[c]
                    } else if c == 3 {
                        if integer {
                            1
                        } else {
                            1f32.to_bits()
                        }
                    } else {
                        0
                    }
                });
                assert_eq!(
                    *got, expected,
                    "dfmt={dfmt} nfmt={nfmt} tile={tile} texel={i}"
                );
            }
        }
    }
}

#[test]
fn l2_memory_type_bits_do_not_move_the_image() {
    // Little Nightmares compute T#s carry word1[7:0] = 0x40 with MTYPE[1:0] = 3
    // (ln17). word1[7:6] is the L2 memory type, so the image is the mapping at
    // the 40-bit base; nothing is mapped at bit 46 or 47
    // (docs/research/s35-tsharp-address.md).
    let input: Vec<[u32; 4]> = (0..64u32).map(|i| [i, i + 1, i + 2, i + 3]).collect();
    for hi in [0x40, 0x80, 0xc0] {
        for tile in [8, 13] {
            let mut img = image(10, 4, [8, 8], tile, 9, 1, (0, 0), 1, RGBA);
            img.t[1] |= hi | 3 << 30;
            let (r, p, out) = round_trip(&img, &input);
            assert_eq!(out, input, "word1[7:0]={hi:#x} tile={tile}");
            let memory = read(&r, &p, IMG, img.surface.bytes as usize);
            let plane = linear(&img, &memory, 0);
            for (i, sent) in input.iter().enumerate() {
                let (x, y) = (i as u32 % 8, i as u32 / 8);
                let bytes: Vec<u8> = sent.iter().map(|&c| c as u8).collect();
                assert_eq!(
                    texel(&img, &plane, x, y),
                    bytes,
                    "word1[7:0]={hi:#x} tile={tile}"
                );
            }
        }
    }
}

#[test]
fn element_bytes_and_placement_are_exact() {
    // Hand-derived element encodings, placed through the bulk detiler.
    let one = 1f32.to_bits();
    let half = 0.5f32.to_bits();
    let quarter = 0.25f32.to_bits();
    let cases: [(u32, u32, [u32; 4], &[u8]); 5] = [
        (10, 0, [one, half, 0, quarter], &[0xff, 0x80, 0x00, 0x40]),
        (
            12,
            7,
            [one, half, (-2f32).to_bits(), 0x7f80_0000],
            &[0x00, 0x3c, 0x00, 0x38, 0x00, 0xc0, 0x00, 0x7c],
        ),
        // R11 = G11 = 1.0 (exp 15 << 6), B10 = 0.5 (exp 14 << 5); alpha ignored.
        (6, 7, [one, one, half, one], &{
            (15u32 << 6 | 15 << 17 | 14 << 27).to_le_bytes()
        }),
        (4, 4, [0xdeadbeef, 1, 2, 3], &[0xef, 0xbe, 0xad, 0xde]),
        // UNORM saturates, NaN is zero, 127.5 rounds to even: 2.0, -1, NaN, 0.5.
        (
            10,
            0,
            [2f32.to_bits(), (-1f32).to_bits(), f32::NAN.to_bits(), half],
            &[0xff, 0, 0, 0x80],
        ),
    ];
    for (dfmt, nfmt, value, bytes) in cases {
        for tile in [8, 13] {
            let img = image(dfmt, nfmt, [8, 8], tile, 9, 1, (0, 0), 1, RGBA);
            let input: Vec<[u32; 4]> = (0..64)
                .map(|i| if i == 8 * 5 + 3 { value } else { [0; 4] })
                .collect();
            let (r, p, _) = round_trip(&img, &input);
            let memory = read_image(&r, &p, &img);
            let plane = linear(&img, &memory, 0);
            assert_eq!(texel(&img, &plane, 3, 5), bytes, "dfmt={dfmt} tile={tile}");
            assert!(texel(&img, &plane, 4, 5).iter().all(|b| *b == 0));
        }
    }
}

fn read_image(r: &Runtime, p: &PageImages, img: &Image) -> Vec<u8> {
    let mut bytes = vec![0; img.map_bytes as usize];
    r.device.mappings.read(p, 1, IMG, &mut bytes).unwrap();
    bytes
}

#[test]
fn partial_dmask_stores_zero_and_loads_fill_only_selected_vgprs() {
    let img = image(10, 0, [8, 8], 13, 9, 1, (0, 0), 1, RGBA);
    let mut users = img.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &users, 1, false);
    direct(&mut w, [1, 1, 1]);
    // DMASK 1001: R from v2 and A from v3; G and B are written as zero.
    let mut code = index(false);
    code.extend(mov(2, 1f32.to_bits()));
    code.extend(mov(3, 0.5f32.to_bits()));
    code.extend(mov(4, 0x11111111));
    code.extend(mov(5, 0x22222222));
    code.extend(mimg(STORE, 0b1001, false, 0, 2, 0));
    // DMASK 0110 reads G and B into v2 and v3; v4 and v5 keep their values.
    code.extend(mimg(LOAD, 0b0110, false, 0, 2, 0));
    code.push(WAIT);
    code.extend(buffer(true, 2, 6, 8));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let (result, _) = submit(&mut r, &mut p, &s);
    result.unwrap();
    let memory = read_image(&r, &p, &img);
    let plane = linear(&img, &memory, 0);
    for y in 0..8 {
        for x in 0..8 {
            assert_eq!(texel(&img, &plane, x, y), [0xff, 0, 0, 0x80]);
        }
    }
    let out = words(&read(&r, &p, OUT, 64 * 16));
    for v in out.as_chunks::<4>().0 {
        assert_eq!(*v, [0, 0, 0x11111111, 0x22222222]);
    }
}

#[test]
fn same_dispatch_loads_forward_earlier_stores() {
    let img = image(4, 7, [8, 8], 8, 9, 1, (0, 0), 1, RGBA);
    let mut users = img.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &users, 1, false);
    direct(&mut w, [1, 1, 1]);
    let mut code = index(false);
    code.extend(mov(2, 3.25f32.to_bits()));
    code.extend(mimg(STORE, 1, false, 0, 2, 0));
    code.extend(mov(2, 0));
    code.extend(mimg(LOAD, 15, false, 0, 2, 0));
    code.push(WAIT);
    code.extend(buffer(true, 2, 6, 8));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    submit(&mut r, &mut p, &s).0.unwrap();
    for v in words(&read(&r, &p, OUT, 64 * 16)).as_chunks::<4>().0 {
        assert_eq!(*v, [3.25f32.to_bits(), 0, 0, 1f32.to_bits()]);
    }
}

#[test]
fn one_d_loads_and_stores_use_only_the_descriptor_address_span() {
    for da in [false, true] {
        for mip in [false, true] {
            for r128 in [false, true] {
                let img = image(4, 4, [64, 1], 8, 8, 1, (0, 0), 2, RGBA);
                let mut users = img.t.to_vec();
                users.extend(vsharp(OUT, 16, 8));
                let mut w = Vec::new();
                // Only X is supplied by SPI. The last register of the printed
                // 2D span stays undefined, even for DA and _mip instructions.
                launch(&mut w, [8, 1, 1], &users, 0, false);
                direct(&mut w, [1, 1, 1]);
                label(&mut w, 0x600d);
                let mut code = Vec::new();
                if da {
                    code.extend(mov(1, 0));
                }
                if mip {
                    code.extend(mov(1 + u32::from(da), 1));
                }
                for v in 5..8 {
                    code.extend(mov(v, 0));
                }
                // This first load is the review reproduction: VADDR v0,
                // VDATA v4, DMASK 1, with no earlier image store.
                for (op, data) in [
                    (if mip { LOAD_MIP } else { LOAD }, 4),
                    (if mip { STORE_MIP } else { STORE }, 0),
                ] {
                    let mut inst = mimg(op, 1, da, 0, data, 0);
                    inst[0] |= u32::from(r128) << 15;
                    code.extend(inst);
                }
                code.push(WAIT);
                code.extend(buffer(true, 4, 0, 8));
                code.push(END);
                let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
                let level = usize::from(mip);
                let l = &img.surface.levels[level];
                for x in 0..8 {
                    p.write(
                        2,
                        l.offset + l.layout.offset(x, 0, 0),
                        &to_bytes(&[0x5100 + x]),
                    )
                    .unwrap();
                }
                let (result, c) = submit(&mut r, &mut p, &s);
                assert_eq!(result.unwrap().executed_dispatches, 1);
                assert!(completed(&c));
                assert_eq!(words(&read(&r, &p, LABEL, 4)), [0x600d]);
                let out = words(&read(&r, &p, OUT, 8 * 16));
                for (x, v) in out.as_chunks::<4>().0.iter().enumerate() {
                    assert_eq!(*v, [0x5100 + x as u32, 0, 0, 0]);
                    let va = IMG + l.offset + l.layout.offset(x as u32, 0, 0);
                    assert_eq!(words(&read(&r, &p, va, 4)), [x as u32]);
                }
            }
        }
    }
}

#[test]
fn one_d_address_at_the_end_of_the_vgpr_allocation_is_valid() {
    let img = image(4, 4, [64, 1], 8, 8, 1, (0, 0), 1, RGBA);
    let mut w = Vec::new();
    launch(&mut w, [8, 1, 1], &img.t, 0, false);
    direct(&mut w, [1, 1, 1]);
    label(&mut w, 0x600d);
    // v15 is the last allocated VGPR; v16 is neither read nor required.
    let mut code = vec![0x7e1e0300]; // v_mov_b32 v15, v0
    code.extend(mimg(STORE, 1, false, 15, 0, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let (result, c) = submit(&mut r, &mut p, &s);
    result.unwrap();
    assert!(completed(&c));
    let plane = linear(&img, &read_image(&r, &p, &img), 0);
    for x in 0..8 {
        assert_eq!(words(&texel(&img, &plane, x, 0)), [x]);
    }
}

#[test]
fn two_d_coordinates_still_require_definite_initialization() {
    for da in [false, true] {
        for mip in [false, true] {
            for store in [false, true] {
                let img = image(4, 4, [64, 1], 8, 9, 1, (0, 0), 2, RGBA);
                let mut users = img.t.to_vec();
                users.extend(vsharp(OUT, 16, 64));
                let mut code = Vec::new();
                // The refusal helper supplies v0/v1. Leave the word a 2D view
                // reads last undefined: the mip id, or else y. The DA slice
                // word of a 2D view is ignored (see the test below), so it is
                // defined here only to isolate the mip word.
                let addr = if mip { 0 } else { 1 };
                if da && mip {
                    code.extend(mov(2, 0));
                }
                code.extend(mov(4, 42));
                let op = match (store, mip) {
                    (false, false) => LOAD,
                    (false, true) => LOAD_MIP,
                    (true, false) => STORE,
                    (true, true) => STORE_MIP,
                };
                code.extend(mimg(op, 1, da, addr, 4, 0));
                let missing = if mip {
                    addr + 2 + u32::from(da)
                } else {
                    addr + 1
                };
                refused(
                    &img,
                    &code,
                    &users,
                    &format!("undefined initial register v{missing}"),
                    GPU_READ | GPU_WRITE,
                    true,
                );
            }
        }
    }
}

#[test]
fn da_store_on_a_two_d_view_ignores_the_unwritten_slice_word() {
    // ln14 submit 1967 (`ShaderClear` 0x884bff100): TIDIG_COMP_CNT 1 loads only
    // v0/v1, the store has DA set and vaddr v0, and the T# is a plain 2D view.
    // The slice word v2 is never written; a 2D T# ignores it (ISA 8.2.5), so
    // the dispatch runs and writes texel (x, y).
    let img = image(4, 4, [8, 8], 8, 9, 1, (0, 0), 1, RGBA);
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &img.t, 1, false);
    direct(&mut w, [1, 1, 1]);
    label(&mut w, 0x600d);
    let mut code = index(false); // v6 = y * 8 + x; v2 stays undefined
    code.extend(mimg(STORE, 1, true, 0, 6, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let (result, c) = submit(&mut r, &mut p, &s);
    assert_eq!(result.unwrap().executed_dispatches, 1);
    assert!(completed(&c));
    assert_eq!(words(&read(&r, &p, LABEL, 4)), [0x600d]);
    let plane = linear(&img, &read_image(&r, &p, &img), 0);
    for y in 0..8 {
        for x in 0..8 {
            assert_eq!(words(&texel(&img, &plane, x, y)), [y * 8 + x], "({x},{y})");
        }
    }
    // The same for store_mip: x, y, ignored slice, mip id 0 in v3.
    let mut code = index(false);
    code.extend(mov(3, 0));
    code.extend(mimg(STORE_MIP, 1, true, 0, 6, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let (result, c) = submit(&mut r, &mut p, &s);
    result.unwrap();
    assert!(completed(&c));
    let plane = linear(&img, &read_image(&r, &p, &img), 0);
    assert_eq!(words(&texel(&img, &plane, 5, 3)), [29]);
}

#[test]
fn store_data_written_under_a_bounds_check_exec_is_defined_for_its_lanes() {
    // S35 ln17: every compute image_store of the run has DA clear, and the
    // static proof refused `ShaderClear` (0x884bff100, TIDIG_COMP_CNT 1, eight
    // VGPRs) at "image_store at dword 26: undefined initial register v2". The
    // shape that produces it: the data VGPRs are written after an EXEC
    // narrowing and stored under that same EXEC.
    let img = image(4, 4, [8, 8], 8, 9, 1, (0, 0), 1, RGBA);
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &img.t, 1, false);
    direct(&mut w, [1, 1, 1]);
    label(&mut w, 0x600d);
    let mut code = vec![0x7da80084]; // v_cmpx_gt_u32 exec, 4, v0: x < 4
    code.extend(mov(2, 0x1234));
    code.extend(mimg(STORE, 1, false, 0, 2, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let before = linear(&img, &read_image(&r, &p, &img), 0);
    let (result, c) = submit(&mut r, &mut p, &s);
    assert_eq!(result.unwrap().executed_dispatches, 1);
    assert!(completed(&c));
    let plane = linear(&img, &read_image(&r, &p, &img), 0);
    for y in 0..8 {
        for x in 0..8 {
            let expected = if x < 4 {
                0x1234u32.to_le_bytes().to_vec()
            } else {
                texel(&img, &before, x, y)
            };
            assert_eq!(texel(&img, &plane, x, y), expected, "({x},{y})");
        }
    }
    // Re-enabling every lane before the store leaves lanes 4..7 undefined.
    let mut code = vec![0x7da80084];
    code.extend(mov(2, 0x1234));
    code.push(0xbefe04c1); // s_mov_b64 exec, -1
    code.extend(mimg(STORE, 1, false, 0, 2, 0));
    refused(
        &img,
        &code,
        &img.t,
        "undefined initial register v2",
        GPU_READ | GPU_WRITE,
        false,
    );
}

#[test]
fn array_views_still_require_the_da_slice_word() {
    // A layered view reads the slice word under DA, also when the view holds a
    // single slice (its value is read, then range-checked against the view).
    for view in [(0, 3), (2, 2)] {
        let img = image(4, 4, [8, 8], 8, 13, 4, view, 1, RGBA);
        let mut users = img.t.to_vec();
        users.extend(vsharp(OUT, 16, 64));
        let code = mimg(STORE, 1, true, 0, 6, 0).to_vec();
        refused(
            &img,
            &code,
            &users,
            "undefined initial register v2",
            GPU_READ | GPU_WRITE,
            true,
        );
    }
}

#[test]
fn image_address_proof_precedes_load_results_and_joins_all_paths() {
    let img = image(4, 4, [64, 1], 8, 9, 1, (0, 0), 1, RGBA);
    let mut users = img.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    let load = mimg(LOAD, 1, false, 1, 2, 0);
    // v2 is both the missing coordinate and this load's destination. The load
    // cannot supply its own input, including through a loop backedge.
    for mut code in [Vec::new(), vec![0xbf060000, 0xbf840002, mov(2, 0)[0], 0]] {
        // The second case takes the path that defines v2, but the other CFG
        // predecessor does not. It must still fail the conservative must-proof.
        code.extend(load);
        refused(
            &img,
            &code,
            &users,
            "undefined initial register v2",
            GPU_READ | GPU_WRITE,
            true,
        );
    }
    let code = [load.to_vec(), vec![0xbf82fffd]].concat(); // branch back to load
    refused(
        &img,
        &code,
        &users,
        "undefined initial register v2",
        GPU_READ | GPU_WRITE,
        true,
    );
}

#[test]
fn image_coordinate_checks_follow_shader_written_descriptors_on_every_iteration() {
    let img = image(4, 4, [64, 1], 8, 9, 1, (0, 0), 1, RGBA);
    let mut users = img.t.to_vec();
    users.extend(vsharp(OUT, 16, 8));
    let mut w = Vec::new();
    launch(&mut w, [8, 1, 1], &users, 0, false);
    direct(&mut w, [1, 1, 1]);
    label(&mut w, 0x600d);
    let mut code = Vec::new();
    for v in 4..8 {
        code.extend(mov(v, 42));
    }
    code.extend(buffer(true, 4, 0, 8));
    // The launch T# is 2D, but the shader changes it to 1D before the store.
    code.extend([0xbe8303ff, (img.t[3] & 0x0fff_ffff) | 8 << 28]); // s_mov_b32 s3
    let loop_at = code.len();
    code.extend(mimg(STORE, 1, false, 0, 4, 0));
    let store_end = code.len();
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let (result, c) = submit(&mut r, &mut p, &s);
    result.unwrap();
    assert!(completed(&c));
    let plane = linear(&img, &read_image(&r, &p, &img), 0);
    for x in 0..8 {
        assert_eq!(words(&texel(&img, &plane, x, 0)), [42]);
    }

    // Run that same instruction again with a 2D T#. v1 is still undefined.
    // The successful first iteration must not bypass the check or publish its
    // image stores, the earlier buffer stores, or the completion label.
    code.truncate(store_end);
    code.extend([0xbe8303ff, img.t[3]]);
    let back = loop_at as i16 - (code.len() as i16 + 1);
    code.push(0xbf820000 | u32::from(back as u16));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let image_before = read_image(&r, &p, &img);
    let out_before = read(&r, &p, OUT, 8 * 16);
    let (result, c) = submit(&mut r, &mut p, &s);
    assert!(format!("{:?}", result.unwrap_err()).contains("undefined initial register v1"));
    assert!(!completed(&c));
    assert_eq!(read_image(&r, &p, &img), image_before);
    assert_eq!(read(&r, &p, OUT, 8 * 16), out_before);
    assert_eq!(words(&read(&r, &p, LABEL, 4)), [0xa5a5a5a5]);
}

#[test]
fn out_of_range_stores_drop_and_loads_return_zero() {
    // 6x5 view inside an 8x8-thread group; mip id 1 beyond a single-level view.
    let img = image(10, 0, [6, 5], 13, 9, 1, (0, 0), 1, RGBA);
    let mut users = img.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    users.extend(vsharp(OUT + 0x1000, 16, 64));
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &users, 1, false);
    direct(&mut w, [1, 1, 1]);
    let mut code = index(false);
    code.extend(mov(2, 1f32.to_bits()));
    code.extend(mov(3, 1f32.to_bits()));
    code.extend(mov(4, 1f32.to_bits()));
    code.extend(mov(5, 1f32.to_bits()));
    code.extend(mimg(STORE, 15, false, 0, 2, 0));
    // store_mip/load_mip with mip 1: v[0:2] = x, y, mip.
    code.extend(mov(2, 1));
    code.extend(mov(8, 0));
    code.extend(mov(9, 0));
    code.extend(mov(10, 0));
    code.extend(mov(11, 0));
    code.extend(mimg(STORE_MIP, 15, false, 0, 8, 0));
    code.extend(mimg(LOAD_MIP, 15, false, 0, 8, 0));
    code.extend(mimg(LOAD, 15, false, 0, 2, 0));
    code.push(WAIT);
    code.extend(buffer(true, 2, 6, 8));
    code.extend(buffer(true, 8, 6, 12));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let before = read_image(&r, &p, &img);
    submit(&mut r, &mut p, &s).0.unwrap();
    let memory = read_image(&r, &p, &img);
    let plane = linear(&img, &memory, 0);
    let l = &img.surface.levels[0];
    for y in 0..l.height {
        for x in 0..l.pitch {
            let expected = if x < 6 && y < 5 {
                vec![0xff; 4]
            } else {
                vec![0xa5; 4]
            };
            assert_eq!(texel(&img, &plane, x, y), expected, "({x},{y})");
        }
    }
    // Nothing outside the surface (the mapped guard page) changed.
    let end = img.surface.bytes as usize;
    assert_eq!(memory[end..], before[end..]);
    let out = words(&read(&r, &p, OUT, 64 * 16));
    let mip = words(&read(&r, &p, OUT + 0x1000, 64 * 16));
    for (i, (v, m)) in out
        .as_chunks::<4>()
        .0
        .iter()
        .zip(mip.as_chunks::<4>().0)
        .enumerate()
    {
        let inside = i % 8 < 6 && i / 8 < 5;
        let one = 1f32.to_bits();
        assert_eq!(*v, if inside { [one; 4] } else { [0; 4] }, "texel {i}");
        assert_eq!(*m, [0; 4], "mip texel {i}");
    }
}

/// The LN `ShaderClear` shape: 8x8x1 threads, TGID X/Y, a scalar loop over the
/// view's slices storing through a 2D-array RGBA16F T# with DA set.
fn clear_kernel() -> Vec<u32> {
    vec![
        0x8f0c8309, 0x4a00000c, 0x8f0d830a, 0x4a02020d, 0x7e1002f2, 0x7e1202f0, 0x7e1402ff,
        0x3e800000, 0x7e1602f4, 0xbe8e0380, 0x7e04020e, 0xf0205f00, 0x00000800, 0x800e810e,
        0xbf0a080e, 0xbf85fffa, END,
    ]
}
fn clear(img: &Image, slices: u32, grid: [u32; 2]) -> (Runtime, PageImages, Vec<u8>) {
    let mut users = img.t.to_vec();
    users.push(slices);
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &users, 1, true);
    direct(&mut w, [grid[0], grid[1], 1]);
    label(&mut w, 7);
    let (mut r, mut p, s) = setup(&w, &clear_kernel(), img, GPU_READ | GPU_WRITE);
    let before = read_image(&r, &p, img);
    let (result, c) = submit(&mut r, &mut p, &s);
    assert_eq!(result.unwrap().executed_dispatches, 1);
    assert!(completed(&c));
    (r, p, before)
}
const CLEAR: [u8; 8] = [0x00, 0x3c, 0x00, 0x38, 0x00, 0x34, 0x00, 0x40];

#[test]
fn array_clear_covers_every_view_slice() {
    // ln12 submit 1967: 128x128 RGBA16F, TYPE 13, six slices, tiling 13, 16x16 groups.
    let img = image(12, 7, [128, 128], 13, 13, 6, (0, 5), 1, RGBA);
    let (r, p, _) = clear(&img, 6, [16, 16]);
    let memory = read_image(&r, &p, &img);
    for slice in 0..6 {
        let plane = linear(&img, &memory, slice);
        for y in 0..128 {
            for x in 0..128 {
                assert_eq!(texel(&img, &plane, x, y), CLEAR, "slice {slice} ({x},{y})");
            }
        }
    }
}

#[test]
fn single_slice_view_writes_base_array_and_drops_later_slices() {
    // ln12 submit 1968: the same image kind viewed as slice 5 only. The kernel's
    // view-relative slice 0 is BASE_ARRAY 5; relative slice 1 is out of range.
    let img = image(12, 7, [128, 128], 13, 13, 6, (5, 5), 1, RGBA);
    let (r, p, before) = clear(&img, 2, [1, 1]);
    let memory = read_image(&r, &p, &img);
    for slice in 0..6 {
        let plane = linear(&img, &memory, slice);
        let old = linear(&img, &before, slice);
        for y in 0..128 {
            for x in 0..128 {
                let expected = if slice == 5 && x < 8 && y < 8 {
                    CLEAR.to_vec()
                } else {
                    texel(&img, &old, x, y)
                };
                assert_eq!(
                    texel(&img, &plane, x, y),
                    expected,
                    "slice {slice} ({x},{y})"
                );
            }
        }
    }
    // ln12 submit 1966: a 1x1 RGBA8 UNORM TYPE 9 view; DA's slice index is ignored.
    let img = image(10, 0, [1, 1], 14, 9, 1, (0, 0), 1, RGBA);
    let (r, p, _) = clear(&img, 3, [1, 1]);
    let memory = read_image(&r, &p, &img);
    let plane = linear(&img, &memory, 0);
    // 1.0, 0.5, 0.25, 2.0 -> 255, 128, 64, 255 (saturated).
    assert_eq!(texel(&img, &plane, 0, 0), [0xff, 0x80, 0x40, 0xff]);
    assert_eq!(texel(&img, &plane, 1, 0), [0xa5; 4]);
}

#[test]
fn layered_round_trip_through_loads() {
    let img = image(12, 7, [8, 8], 13, 13, 4, (1, 3), 1, RGBA);
    let mut users = img.t.to_vec();
    users.extend(vsharp(BUF, 16, 192));
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 3], &users, 2, false);
    direct(&mut w, [1, 1, 1]);
    sh(&mut w, 0x2e48, &vsharp(OUT, 16, 192));
    sh(&mut w, 0x2e0c, &[((CODE + 0x100) >> 8) as u32, 0]);
    direct(&mut w, [1, 1, 1]);
    let mut code = index(true);
    code.extend(buffer(false, 8, 6, 8));
    code.extend(mimg(STORE, 15, true, 0, 8, 0));
    code.push(END);
    code.resize(64, 0xbf800000);
    code.extend(index(true));
    code.extend(mimg(LOAD, 15, true, 0, 8, 0));
    code.extend(buffer(true, 8, 6, 8));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let input: Vec<u32> = (0..192 * 4)
        .map(|i| ((i as f32) * 0.5 - 100.0).to_bits())
        .collect();
    p.write(1, 0x18000, &to_bytes(&input)).unwrap();
    submit(&mut r, &mut p, &s).0.unwrap();
    assert_eq!(words(&read(&r, &p, OUT, 192 * 16)), input);
    let memory = read_image(&r, &p, &img);
    // Relative slices 0..2 are absolute slices 1..3; slice 0 is untouched.
    assert!(linear(&img, &memory, 0).iter().all(|b| *b == 0xa5));
    let plane = linear(&img, &memory, 3);
    let texel_bytes = texel(&img, &plane, 2, 1);
    let first = (2 * 64 + 8 + 2) * 4;
    let half = |v: u32| {
        let h = (f32::from_bits(v) as f64) as f32;
        // All inputs are multiples of 0.5 below 2048: exact in f16.
        let bits = h.to_bits();
        let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        if h == 0.0 {
            (bits >> 16) as u16 & 0x8000
        } else {
            ((bits >> 16) & 0x8000) as u16 | (exp as u16) << 10 | ((bits >> 13) & 0x3ff) as u16
        }
    };
    let expected: Vec<u8> = (0..4)
        .flat_map(|c| half(input[first + c]).to_le_bytes())
        .collect();
    assert_eq!(texel_bytes, expected);
}

#[test]
fn swizzled_views_store_through_the_inverse_permutation() {
    // BGRA view of 8_8_8_8 (DST_SEL Z,Y,X,W): shader R lands in memory byte 2.
    let img = image(10, 0, [8, 8], 8, 9, 1, (0, 0), 1, [6, 5, 4, 7]);
    let input: Vec<[u32; 4]> = (0..64)
        .map(|_| [unorm(1, 255), unorm(2, 255), unorm(3, 255), unorm(4, 255)])
        .collect();
    let (r, p, out) = round_trip(&img, &input);
    let memory = read_image(&r, &p, &img);
    assert_eq!(texel(&img, &linear(&img, &memory, 0), 7, 7), [3, 2, 1, 4]);
    assert_eq!(out, input);
}

/// Runs `code` after a prologue that stores initialized v[8:11] to OUT, so a
/// refusal must also roll back an earlier store of the same dispatch.
fn refused(img: &Image, code: &[u32], users: &[u32], reason: &str, attr: u32, prologue: bool) {
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], users, 1, false);
    direct(&mut w, [1, 1, 1]);
    label(&mut w, 0x1abe1);
    let mut full = index(false);
    if prologue {
        for v in 8..12 {
            full.extend(mov(v, 0x5157_0000 | v));
        }
        full.extend(buffer(true, 8, 6, 8));
    }
    full.extend(code);
    full.push(END);
    let (mut r, mut p, s) = setup(&w, &full, img, attr);
    let image_before = read_image(&r, &p, img);
    let out_before = read(&r, &p, OUT, 64 * 16);
    let (result, c) = submit(&mut r, &mut p, &s);
    let e = result.unwrap_err();
    assert!(format!("{e:?}").contains(reason), "{reason}: {e:?}");
    assert!(!completed(&c));
    assert_eq!(read_image(&r, &p, img), image_before);
    assert_eq!(read(&r, &p, OUT, 64 * 16), out_before);
    assert_eq!(words(&read(&r, &p, LABEL, 4)), [0xa5a5a5a5]);
}

fn data_and_store() -> Vec<u32> {
    let mut code = Vec::new();
    for v in 2..6 {
        code.extend(mov(v, 1f32.to_bits()));
    }
    code.extend(mimg(STORE, 15, false, 0, 2, 0));
    code
}

#[test]
fn instruction_refusals_are_named_and_publish_nothing() {
    let ok = image(10, 0, [8, 8], 13, 9, 1, (0, 0), 1, RGBA);
    let mut users = ok.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    let mut data = Vec::new();
    for v in 2..6 {
        data.extend(mov(v, 0));
    }
    for (op, reason) in [
        (32, "image_sample at dword"),
        (17, "compute image atomics are unsupported"),
        (14, "compute image operation is unsupported"),
        (10, "compute image operation is unsupported"), // image_store_pck
        (2, "compute image operation is unsupported"),  // image_load_pck
    ] {
        let code = [data.clone(), mimg(op, 1, false, 0, 2, 0).to_vec()].concat();
        refused(&ok, &code, &users, reason, GPU_READ | GPU_WRITE, true);
    }
    let code = [data.clone(), mimg(STORE, 0, false, 0, 2, 0).to_vec()].concat();
    let reason = "image DMASK 0 is unsupported";
    refused(&ok, &code, &users, reason, GPU_READ | GPU_WRITE, true);
    // The T# needs eight initialized SGPRs; four user SGPRs are not enough.
    let reason = "undefined initial register s4";
    refused(
        &ok,
        &data_and_store(),
        &ok.t[..4],
        reason,
        GPU_READ | GPU_WRITE,
        false,
    );
    // Store data registers must be initialized.
    let code = mimg(STORE, 15, false, 0, 2, 0).to_vec();
    let reason = "undefined initial register v2";
    refused(&ok, &code, &users, reason, GPU_READ | GPU_WRITE, true);
}

#[test]
fn descriptor_refusals_are_named_and_publish_nothing() {
    let ok = image(10, 0, [8, 8], 13, 9, 1, (0, 0), 1, RGBA);
    let patched = |word: usize, mask: u32, value: u32| {
        let mut img = image(10, 0, [8, 8], 13, 9, 1, (0, 0), 1, RGBA);
        img.t[word] = img.t[word] & !mask | value;
        img
    };
    let ty = 0xf000_0000;
    for (img, reason) in [
        (
            patched(3, ty, 12 << 28),
            "compute 1D-array images are unsupported (batch 5)",
        ),
        (
            patched(3, ty, 11 << 28),
            "compute cube images are unsupported (batch 5)",
        ),
        (
            patched(3, ty, 10 << 28),
            "compute 3D images are unsupported (batch 5)",
        ),
        (
            patched(3, ty, 14 << 28),
            "compute MSAA images are unsupported",
        ),
        (
            image(9, 0, [8, 8], 13, 9, 1, (0, 0), 1, RGBA),
            "compute image packed DATA_FORMAT/NUM_FORMAT is unsupported",
        ),
        (
            patched(1, 0x3ff << 20, 13 << 20 | 7 << 26),
            "compute image 96-bit DATA_FORMAT is unsupported",
        ),
        (
            image(10, 9, [8, 8], 13, 9, 1, (0, 0), 1, RGBA),
            "compute image NUM_FORMAT at this component width",
        ),
        (
            image(10, 2, [8, 8], 13, 9, 1, (0, 0), 1, RGBA),
            "image store NUM_FORMAT at this component width",
        ),
        (
            image(10, 0, [8, 8], 13, 9, 1, (0, 0), 1, [4, 5, 6, 1]),
            "compute image store DST_SEL is not a permutation",
        ),
        (
            image(10, 0, [8, 8], 13, 9, 1, (0, 0), 1, [4, 4, 6, 7]),
            "compute image store DST_SEL is not a permutation",
        ),
        (
            patched(5, !0, 1 | 2 << 13),
            "compute image BASE_ARRAY/LAST_ARRAY outside DEPTH",
        ),
        (
            patched(3, 0xf000, 1 << 12),
            "compute image nonzero BASE_LEVEL",
        ),
        (
            patched(1, 0xff, 1),
            "compute image range exceeds the 40-bit guest VA space",
        ),
        // The L2 memory type in word1[7:6] does not hide address bits 45:40.
        (
            patched(1, 0xff, 0xc0 | 0x20),
            "compute image range exceeds the 40-bit guest VA space",
        ),
    ] {
        let mut users = img.t.to_vec();
        users.extend(vsharp(OUT, 16, 64));
        refused(
            &img,
            &data_and_store(),
            &users,
            reason,
            GPU_READ | GPU_WRITE,
            true,
        );
    }
    // A read-only image mapping faults the store through the MAP contract.
    let mut users = ok.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    refused(&ok, &data_and_store(), &users, "", GPU_READ, true);
}

#[test]
fn unmapped_texels_fault_the_whole_dispatch() {
    // Map only the first page of a larger tiled surface: the wave's earlier buffer
    // store and its in-range image stores roll back with the fault.
    let mut img = image(14, 7, [64, 64], 13, 9, 1, (0, 0), 1, RGBA);
    assert!(img.surface.bytes > 8192);
    img.map_bytes = 4096;
    let mut users = img.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    // Rows 0, 8, .., 56: v_lshlrev_b32 v1, 3, v1 before the store.
    let mut code = vec![0x34020283];
    code.extend(data_and_store());
    refused(&img, &code, &users, "", GPU_READ | GPU_WRITE, true);
}

#[test]
fn store_mip_addresses_the_named_level() {
    // Two levels: 16x8 and 8x4. Threads write level 1 at (x, y) < (8, 4) only.
    let img = image(4, 4, [16, 8], 13, 9, 1, (0, 0), 2, RGBA);
    let mut users = img.t.to_vec();
    users.extend(vsharp(OUT, 16, 64));
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &users, 1, false);
    direct(&mut w, [1, 1, 1]);
    let mut code = index(false);
    code.extend(mov(2, 1));
    code.extend([0x7e100306]); // v_mov_b32 v8, v6
    code.extend(mov(10, 0));
    code.extend(mov(11, 0));
    code.extend(mimg(STORE_MIP, 1, false, 0, 8, 0));
    code.extend(mimg(LOAD_MIP, 1, false, 0, 9, 0));
    code.push(WAIT);
    code.extend(buffer(true, 8, 6, 8));
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    let before = read_image(&r, &p, &img);
    submit(&mut r, &mut p, &s).0.unwrap();
    let memory = read_image(&r, &p, &img);
    let l = &img.surface.levels[1];
    let mut plane = vec![0; (l.pitch * l.height * 4) as usize];
    l.layout
        .detile(
            &memory[l.offset as usize..],
            l.pitch,
            l.height,
            1,
            &mut plane,
        )
        .unwrap();
    for y in 0..l.height {
        for x in 0..l.pitch {
            let at = ((y * l.pitch + x) * 4) as usize;
            let expected = if x < 8 && y < 4 {
                y * 8 + x
            } else {
                0xa5a5a5a5
            };
            assert_eq!(words(&plane[at..at + 4]), [expected], "({x},{y})");
        }
    }
    // Level 0 is untouched.
    let l0 = &img.surface.levels[0];
    let range = l0.offset as usize..(l0.offset + l0.size) as usize;
    assert_eq!(memory[range.clone()], before[range]);
    let out = words(&read(&r, &p, OUT, 64 * 16));
    for (i, v) in out.as_chunks::<4>().0.iter().enumerate() {
        let inside = i % 8 < 8 && i / 8 < 4;
        assert_eq!(v[1], if inside { i as u32 } else { 0 }, "texel {i}");
    }
}

#[test]
fn r128_descriptor_stores_with_implicit_pitch() {
    // 64x2 RGBA8 linear-aligned: WIDTH is already the AddrLib pitch.
    let img = image(10, 0, [64, 2], 8, 9, 1, (0, 0), 1, RGBA);
    assert_eq!(img.surface.levels[0].pitch, 64);
    let users = img.t[..4].to_vec();
    let mut w = Vec::new();
    launch(&mut w, [8, 8, 1], &users, 1, false);
    direct(&mut w, [1, 1, 1]);
    let mut code = Vec::new();
    for v in 2..6 {
        code.extend(mov(v, 1f32.to_bits()));
    }
    let mut store = mimg(STORE, 15, false, 0, 2, 0);
    store[0] |= 1 << 15; // R128
    code.extend(store);
    code.push(END);
    let (mut r, mut p, s) = setup(&w, &code, &img, GPU_READ | GPU_WRITE);
    submit(&mut r, &mut p, &s).0.unwrap();
    let memory = read_image(&r, &p, &img);
    let plane = linear(&img, &memory, 0);
    for y in 0..2 {
        for x in 0..64 {
            let expected = if x < 8 { [0xff; 4] } else { [0xa5; 4] };
            assert_eq!(texel(&img, &plane, x, y), expected, "({x},{y})");
        }
    }
}
