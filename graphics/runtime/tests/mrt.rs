// SPDX-License-Identifier: BSD-2-Clause
//! S35 multiple render targets. Authored fixtures only: the half-screen
//! triangle of `draw_fixture`, with up to eight 64x64 targets at
//! `TARGET + slot * SLOT_BYTES` (each filled with 17) and a pixel shader that
//! exports a distinct authored sentinel set to every `mrtK`.
//!
//! Rules under test (Mesa ac_nir_lower_ps_late.c, radeonsi si_state.c):
//! `mrtK` is the K-th slot whose SPI_SHADER_COL_FORMAT nibble is not ZERO;
//! a slot writes the components enabled in both its CB_TARGET_MASK and
//! CB_SHADER_MASK nibbles; every slot has its own format and blend control.
#[path = "support/draw_fixture.rs"]
mod fixture;
#[path = "support/narrow_float.rs"]
mod narrow_float;
use opgpu_drawstate::{
    catalog::{cb_blend_control, cb_color},
    regs::{enums, reg},
    state::{derive, DrawKind, DrawPacket, PacketState},
};
use opgpu_runtime::{
    clock::Clock,
    draw::{DrawEngine, GpuMode},
    dump::{Dump, Record},
    Event, Log, PageImages, Runtime, Sink,
};

struct Time;
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000
    }
}
#[derive(Default)]
struct Output {
    events: Vec<Event>,
}
impl Sink for Output {
    fn event(&mut self, e: Event) {
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}

const DB_ALPHA_TO_MASK: u32 = 0xa2dc;
const SLOT_BYTES: usize = 65536;
const COVERED: (usize, usize) = (2, 60);
const UNCOVERED: (usize, usize) = (60, 2);
const BLEND_ONE_ONE: u32 = 1 << 30 | 1 | 1 << 8;

#[derive(Clone, Copy, Debug)]
enum Export {
    /// Four 32-bit VGPRs.
    Full,
    /// v_cvt_pkrtz_f16_f32 pairs, compressed.
    Fp16,
}

/// One bound slot of a fixture.
#[derive(Clone, Copy, Debug)]
struct Slot {
    slot: usize,
    format: u32,
    number: u32,
    swap: u32,
    /// SPI_SHADER_COL_FORMAT nibble (0 = no export).
    col_format: u32,
    blend: u32,
    target_mask: u32,
    shader_mask: u32,
}

fn slot(slot: usize, format: u32, number: u32, col_format: u32) -> Slot {
    Slot {
        slot,
        format,
        number,
        swap: 0,
        col_format,
        blend: 0,
        target_mask: 15,
        shader_mask: 15,
    }
}

fn rgba8(n: usize) -> Slot {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    Slot {
        swap: 1, // SWAP_ALT: B, G, R, A in memory.
        ..slot(n, c::COLOR_8_8_8_8, s::NUMBER_UNORM, e::SPI_SHADER_32_ABGR)
    }
}
fn rgba16f(n: usize) -> Slot {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    slot(
        n,
        c::COLOR_16_16_16_16,
        s::NUMBER_FLOAT,
        e::SPI_SHADER_FP16_ABGR,
    )
}
fn r32f(n: usize) -> Slot {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    Slot {
        shader_mask: 1,
        ..slot(n, c::COLOR_32, s::NUMBER_FLOAT, e::SPI_SHADER_32_R)
    }
}
fn rg32f(n: usize) -> Slot {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    slot(n, c::COLOR_32_32, s::NUMBER_FLOAT, e::SPI_SHADER_32_ABGR)
}

fn rgba32f(n: usize) -> Slot {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    slot(
        n,
        c::COLOR_32_32_32_32,
        s::NUMBER_FLOAT,
        e::SPI_SHADER_32_ABGR,
    )
}

fn info(s: &Slot) -> u32 {
    // Mesa ac_init_cb_surface: BLEND_CLAMP for normalized types.
    let clamp = s.number == enums::surface_number::NUMBER_UNORM;
    s.format << 2 | s.number << 8 | s.swap << 11 | u32::from(clamp) << 15
}

/// Distinct per-export sentinels: no rounding ties at 8 bits, exact in
/// binary16 and float32.
fn sentinels(k: usize) -> [f32; 4] {
    [
        [0.25, 0.75, 0.125, 1.0],
        [3.25, -1.5, 1000.0, 0.625],
        [-2.5, 6.0, 0.375, 12.0],
        [1.75, 0.5, -0.25, 3.0],
    ][k % 4]
}

/// Exports in compaction order: `mrtK` for K = 0.. of the listed kinds.
fn ps(exports: &[Export]) -> Vec<u32> {
    let values: Vec<_> = (0..exports.len()).map(sentinels).collect();
    ps_values(exports, &values)
}

/// `ps` with authored values for every export.
fn ps_values(exports: &[Export], values: &[[f32; 4]]) -> Vec<u32> {
    let mut words = Vec::new();
    for (k, export) in exports.iter().enumerate() {
        for (i, v) in values[k].into_iter().enumerate() {
            // v_mov_b32 v[i], literal
            words.extend([0x7e0002ff | (i as u32) << 17, v.to_bits()]);
        }
        let done = u32::from(k + 1 == exports.len()) << 11;
        let target = (k as u32) << 4;
        match export {
            Export::Full => words.extend([0xf8001000 | done | target | 15, 0x03020100]),
            Export::Fp16 => {
                // v_cvt_pkrtz_f16_f32 v0, v0, v1 and v1, v2, v3.
                words.extend([
                    47 << 25 | 1 << 9 | 0x100,
                    47 << 25 | 1 << 17 | 3 << 9 | 0x102,
                ]);
                words.extend([0xf8001400 | done | target | 15, 0x00000100]);
            }
        }
    }
    words.push(0xbf810000); // s_endpgm
    words
}

fn dump(slots: &[Slot], exports: &[Export], extra: &[(u32, u32)]) -> Dump {
    let mut regs = vec![(DB_ALPHA_TO_MASK, 0)];
    let (mut col, mut target, mut shader) = (0, 0, 0);
    for s in slots {
        let n = s.slot;
        col |= s.col_format << (4 * n);
        target |= s.target_mask << (4 * n);
        shader |= s.shader_mask << (4 * n);
        regs.extend([
            (
                cb_color(reg::CB_COLOR0_BASE, n),
                ((fixture::TARGET + (n * SLOT_BYTES) as u64) >> 8) as u32,
            ),
            (cb_color(reg::CB_COLOR0_PITCH, n), 7),
            (cb_color(reg::CB_COLOR0_SLICE, n), 63),
            (cb_color(reg::CB_COLOR0_INFO, n), info(s)),
            (cb_color(reg::CB_COLOR0_ATTRIB, n), 8),
            (cb_blend_control(n), s.blend),
        ]);
    }
    regs.extend([
        (reg::SPI_SHADER_COL_FORMAT, col),
        (reg::CB_TARGET_MASK, target),
        (reg::CB_SHADER_MASK, shader),
    ]);
    // A slot 0 that is not listed is unbound (COLOR_INVALID).
    if !slots.iter().any(|s| s.slot == 0) {
        regs.push((reg::CB_COLOR0_INFO, 0));
    }
    regs.extend_from_slice(extra);
    let mut dump = fixture::fixture_with(8 * SLOT_BYTES, &regs);
    let code: Vec<u8> = ps(exports).into_iter().flat_map(u32::to_le_bytes).collect();
    assert!(256 + code.len() <= 16384);
    page_mut(&mut dump, 0)[256..256 + code.len()].copy_from_slice(&code);
    dump
}

fn page_mut(dump: &mut Dump, id: u32) -> &mut Vec<u8> {
    dump.records
        .iter_mut()
        .find_map(|r| match r {
            Record::Page {
                id: actual, bytes, ..
            } if *actual == id => Some(bytes),
            _ => None,
        })
        .unwrap()
}

/// Fill slot `n`'s guest bytes with a repeated texel.
fn fill(dump: &mut Dump, n: usize, texel: &[u8]) {
    for chunk in
        page_mut(dump, 2)[n * SLOT_BYTES..(n + 1) * SLOT_BYTES].chunks_exact_mut(texel.len())
    {
        chunk.copy_from_slice(texel);
    }
}

fn packets() -> (PacketState, DrawPacket) {
    (
        PacketState {
            num_instances: Some(1),
            ..Default::default()
        },
        DrawPacket {
            kind: DrawKind::Auto,
            count: 3,
            initiator: 2,
            predicate: false,
        },
    )
}

fn refusal(dump: &Dump) -> Option<&'static str> {
    let mut r = Runtime::default();
    dump.replay(
        &mut r,
        &mut PageImages::default(),
        &mut Time,
        &mut Output::default(),
    )
    .unwrap();
    let (packets, packet) = packets();
    DrawEngine::state_refusal(&r.state(fixture::CTX).unwrap().regs, &packets, packet)
}

const PATHS: [(GpuMode, bool); 4] = [
    (GpuMode::Faithful, false),
    (GpuMode::Faithful, true),
    (GpuMode::Resident, false),
    (GpuMode::Resident, true),
];

/// Linear texels of every slot (64x64, by slot) after the submit, or the
/// draw's refusal.
fn run(dump: &Dump, (mode, cpu_tiling): (GpuMode, bool)) -> Result<Vec<(Vec<u8>, usize)>, String> {
    let mut runtime = Runtime::default();
    let mut engine = DrawEngine::default();
    engine.mode = mode;
    engine.cpu_tiling = cpu_tiling;
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    let refusals = &runtime.lane.draws.as_ref().unwrap().refusals;
    if summaries[0].executed_draws != 1 {
        return Err(format!("{refusals:?}"));
    }
    assert!(
        matches!(
            out.events.as_slice(),
            [
                Event::Label { value: 0x1234, .. },
                Event::SubmitComplete { .. }
            ]
        ),
        "{:?}",
        out.events
    );
    runtime
        .lane
        .draws
        .as_mut()
        .unwrap()
        .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
        .unwrap();
    let s = runtime.state(fixture::CTX).unwrap();
    let mut regs = s.regs.clone();
    let mut slots = Vec::new();
    for n in 0..8 {
        // Read every slot as the guest laid it out, bound or not.
        let info = regs.get(cb_color(reg::CB_COLOR0_INFO, n)).unwrap_or(0);
        if info & (0x1f << 2) == 0 {
            slots.push((Vec::new(), 0));
            continue;
        }
        regs.write(reg::CB_TARGET_MASK, [15 << (4 * n)]).unwrap();
        let (packets, packet) = packets();
        let d = derive(&regs, &packets, packet);
        let surface = opgpu_surface::resolve::color_target(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &d.targets[0],
        )
        .unwrap();
        let texel = surface.format.element.bytes as usize;
        assert!(surface.bytes as usize <= SLOT_BYTES);
        let mut tiled = vec![0; surface.bytes as usize];
        runtime
            .device
            .mappings
            .read(&pages, fixture::CTX, surface.base, &mut tiled)
            .unwrap();
        let mut pixels = vec![0; 64 * 64 * texel];
        surface.levels[0]
            .layout
            .detile(&tiled, 64, 64, 1, &mut pixels)
            .unwrap();
        slots.push((pixels, texel));
    }
    Ok(slots)
}

fn texel(slot: &(Vec<u8>, usize), (x, y): (usize, usize)) -> &[u8] {
    let (pixels, bytes) = slot;
    &pixels[(y * 64 + x) * bytes..(y * 64 + x + 1) * bytes]
}

fn half(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    if v == 0.0 {
        return sign;
    }
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    assert!(
        (1..31).contains(&exp) && bits & 0x1fff == 0,
        "inexact sentinel {v}"
    );
    sign | (exp as u16) << 10 | ((bits >> 13) & 0x3ff) as u16
}
fn halves(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|&v| half(v).to_le_bytes()).collect()
}
fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// RGBA8 SWAP_ALT bytes (B, G, R, A) of export 0's sentinels.
const RGBA8_MRT0: [u8; 4] = [32, 191, 64, 255];

#[test]
fn mrt_states_are_admitted_or_named() {
    use enums::spi_shader_ex_format as e;
    let full = [Export::Full; 4];
    // Mixed formats, gaps, per-slot blend, masks.
    for slots in [
        vec![rgba8(0), rgba16f(1), r32f(2)],
        vec![rgba8(0), rg32f(3)],
        vec![rgba16f(2)],
        vec![
            rgba8(0),
            Slot {
                blend: BLEND_ONE_ONE,
                target_mask: 7,
                ..rgba32f(1)
            },
        ],
    ] {
        assert_eq!(refusal(&dump(&slots, &full, &[])), None, "{slots:?}");
    }
    let named = |slots: &[Slot], extra: &[(u32, u32)]| refusal(&dump(slots, &full, extra));
    // An attached slot without an export format.
    assert_eq!(
        named(
            &[
                rgba8(0),
                Slot {
                    col_format: 0,
                    ..rgba16f(1)
                }
            ],
            &[]
        ),
        Some("skipped_mrt_target_without_export")
    );
    // Each slot keeps the single-target export rules.
    assert_eq!(
        named(
            &[
                rgba8(0),
                Slot {
                    col_format: e::SPI_SHADER_32_R,
                    ..rgba16f(1)
                }
            ],
            &[]
        ),
        Some("skipped_target_export_format")
    );
    assert_eq!(
        named(
            &[
                Slot {
                    col_format: e::SPI_SHADER_32_GR,
                    ..rgba8(0)
                },
                rgba16f(1)
            ],
            &[]
        ),
        Some("skipped_target_export_format")
    );
    // Dual-source blend factors stay refused on any slot.
    assert_eq!(
        named(
            &[
                rgba8(0),
                Slot {
                    blend: 1 << 30 | 15,
                    ..rgba16f(1)
                }
            ],
            &[]
        ),
        Some("skipped_blend_dual_source")
    );
    // Alpha-to-mask has no multi-attachment path.
    assert_eq!(
        named(&[rgba8(0), rgba16f(1)], &[(DB_ALPHA_TO_MASK, 1)]),
        Some("skipped_mrt_alpha_to_mask")
    );
    // Every bound slot masked off: nothing to draw into.
    assert_eq!(
        named(
            &[
                Slot {
                    shader_mask: 0,
                    ..rgba8(0)
                },
                Slot {
                    shader_mask: 0,
                    ..rgba16f(1)
                }
            ],
            &[]
        ),
        Some("skipped_mrt_no_written_target")
    );
    // BLEND_CLAMP per slot.
    assert_eq!(
        named(
            &[
                rgba8(0),
                Slot {
                    blend: BLEND_ONE_ONE,
                    ..rgba32f(1)
                }
            ],
            &[(
                cb_color(reg::CB_COLOR0_INFO, 1),
                info(&rgba32f(1)) | 1 << 15
            )]
        ),
        Some("skipped_CB_COLOR0_INFO_BLEND_CLAMP")
    );
}

/// RGBA8, RGBA16F and R32F (blended ONE/ONE onto loaded 1.5) in slots
/// 0..2: every slot receives its own export in its own format. Blending on a
/// half-float slot needs ROUND_TRUNCATE and is within one ulp, not exact
/// (`mrt_per_slot_cb_rules`, `blended_half_slot_beside_truncated_slot`).
#[test]
#[ignore = "requires headless Vulkan; MRT with mixed formats and per-slot blend"]
fn mixed_formats_and_per_slot_blend() {
    let slots = [
        rgba8(0),
        rgba16f(1),
        Slot {
            blend: BLEND_ONE_ONE,
            ..r32f(2)
        },
    ];
    let exports = [Export::Full, Export::Fp16, Export::Full];
    for path in PATHS {
        let mut d = dump(&slots, &exports, &[]);
        fill(&mut d, 1, &halves(&[1.5; 4]));
        fill(&mut d, 2, &floats(&[1.5]));
        let out = run(&d, path).unwrap();
        assert_eq!(texel(&out[0], COVERED), RGBA8_MRT0, "{path:?}");
        assert_eq!(texel(&out[1], COVERED), halves(&sentinels(1)), "{path:?}");
        // -2.5 + 1.5.
        assert_eq!(texel(&out[2], COVERED), floats(&[-1.0]), "{path:?}");
        assert_eq!(texel(&out[0], UNCOVERED), [17; 4], "{path:?}");
        assert_eq!(texel(&out[1], UNCOVERED), halves(&[1.5; 4]), "{path:?}");
        assert_eq!(texel(&out[2], UNCOVERED), floats(&[1.5]), "{path:?}");
        // Slots 3..7 are unbound and untouched.
        assert!(out[3..].iter().all(|(p, _)| p.is_empty()));
        assert!(page_bytes_untouched(&d, path, 3..8));
    }
}

fn b10g11r11(n: usize) -> Slot {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    slot(
        n,
        c::COLOR_10_11_11,
        s::NUMBER_FLOAT,
        e::SPI_SHADER_FP16_ABGR,
    )
}

/// CB_COLOR*_INFO of a slot with ROUND_MODE (bit 18) set or clear.
fn round_mode(s: &Slot, on: bool) -> (u32, u32) {
    (
        cb_color(reg::CB_COLOR0_INFO, s.slot),
        info(s) | u32::from(on) << 18,
    )
}

/// The single-target CB rules apply to every MRT slot separately:
/// narrow-float ROUND_MODE (ROUND_TRUNCATE only: shader truncation, or the
/// host blend's conversion within one ulp when the slot blends),
/// FORCE_DST_ALPHA_1, BLEND_CLAMP (also on RGBA8 slots)
/// and the effective alpha-to-mask rule (unwritten = unknown).
#[test]
fn mrt_per_slot_cb_rules() {
    use enums::spi_shader_ex_format as e;
    let full = [Export::Full; 4];
    let named = |slots: &[Slot], extra: &[(u32, u32)]| refusal(&dump(slots, &full, extra));
    let rounded = Slot {
        col_format: e::SPI_SHADER_32_ABGR,
        ..rgba16f(1)
    };
    // 32-bit export into a half slot: ROUND_TRUNCATE admitted (the shader
    // truncates), ROUND_BY_HALF refused, on slot 1 only.
    assert_eq!(
        named(&[rgba8(0), rounded], &[round_mode(&rounded, true)]),
        None
    );
    assert_eq!(
        named(&[rgba8(0), rounded], &[round_mode(&rounded, false)]),
        Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
    );
    // Packed FP16 into a half slot needs no conversion in either mode.
    assert_eq!(named(&[rgba8(0), rgba16f(1)], &[]), None);
    // 11/11/10 always converts: ROUND_TRUNCATE only.
    let small = b10g11r11(2);
    assert_eq!(
        named(&[rgba8(0), rgba16f(1), small], &[round_mode(&small, true)]),
        None
    );
    assert_eq!(
        named(&[rgba8(0), rgba16f(1), small], &[]),
        Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
    );
    // Blending a narrow-float slot converts after the shader, in the host
    // blend (one-ulp accepted gap): ROUND_TRUNCATE admitted, ROUND_BY_HALF
    // refused, for packed and 32-bit exports and for 11/11/10, per slot.
    for blended in [
        Slot {
            blend: BLEND_ONE_ONE,
            ..rgba16f(1)
        },
        Slot {
            blend: BLEND_ONE_ONE,
            ..rounded
        },
        Slot {
            blend: BLEND_ONE_ONE,
            ..b10g11r11(1)
        },
    ] {
        for on in [false, true] {
            assert_eq!(
                named(&[rgba8(0), blended], &[round_mode(&blended, on)]),
                (!on).then_some("skipped_CB_COLOR0_INFO_ROUND_MODE"),
                "{blended:?} round_mode={on}"
            );
        }
        // One blended slot beside an unblended truncated slot: each slot is
        // checked under its own ROUND_MODE.
        let other = Slot { slot: 2, ..rounded };
        assert_eq!(
            named(
                &[rgba8(0), blended, other],
                &[round_mode(&blended, true), round_mode(&other, true)]
            ),
            None
        );
        assert_eq!(
            named(
                &[rgba8(0), blended, other],
                &[round_mode(&blended, true), round_mode(&other, false)]
            ),
            Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
        );
    }
    // Dual-source factors on a blended half slot keep their own name.
    let dual = Slot {
        blend: 1 << 30 | 15,
        ..rgba16f(1)
    };
    assert_eq!(
        named(&[rgba8(0), dual], &[round_mode(&dual, true)]),
        Some("skipped_blend_dual_source")
    );
    // FORCE_DST_ALPHA_1 on a blended alpha slot (DST_ALPHA/ZERO).
    let dst_alpha = Slot {
        blend: 1 << 30 | 6,
        ..rgba32f(1)
    };
    let force = |n: usize| (cb_color(reg::CB_COLOR0_ATTRIB, n), 8 | 1 << 17);
    assert_eq!(named(&[rgba8(0), dst_alpha], &[]), None);
    assert_eq!(
        named(&[rgba8(0), dst_alpha], &[force(1)]),
        Some("skipped_CB_COLOR0_ATTRIB_FORCE_DST_ALPHA_1")
    );
    // Also on an RGBA8 slot of an MRT draw (a single RGBA8 target keeps its
    // historical admission).
    let rgba8_blended = Slot {
        blend: 1 << 30 | 6,
        ..rgba8(0)
    };
    assert_eq!(
        named(&[rgba8_blended, rgba32f(1)], &[force(0)]),
        Some("skipped_CB_COLOR0_ATTRIB_FORCE_DST_ALPHA_1")
    );
    assert_eq!(
        named(
            &[
                Slot {
                    blend: BLEND_ONE_ONE,
                    ..rgba8(0)
                },
                rgba32f(1)
            ],
            &[(
                cb_color(reg::CB_COLOR0_INFO, 0),
                info(&rgba8(0)) & !(1 << 15)
            )]
        ),
        Some("skipped_CB_COLOR0_INFO_BLEND_CLAMP")
    );
    // Alpha-to-mask: the shader override admits an enabled mask; an
    // unwritten DB_ALPHA_TO_MASK is unknown and refused unless overridden.
    let slots = [rgba8(0), rgba32f(1)];
    assert_eq!(
        named(
            &slots,
            &[(DB_ALPHA_TO_MASK, 1), (reg::DB_SHADER_CONTROL, 1 << 11)]
        ),
        None
    );
    for disable in [false, true] {
        let mut r = Runtime::default();
        dump(
            &slots,
            &full,
            &[(reg::DB_SHADER_CONTROL, u32::from(disable) << 11)],
        )
        .replay(
            &mut r,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
        let known = &r.state(fixture::CTX).unwrap().regs;
        let mut regs = opgpu_pm4::ShadowRegs::new();
        for window in opgpu_pm4::Window::ALL {
            for (reg, v) in known.iter(window) {
                if reg != DB_ALPHA_TO_MASK {
                    regs.write(reg, [v]).unwrap();
                }
            }
        }
        let (packets, packet) = packets();
        assert_eq!(
            DrawEngine::state_refusal(&regs, &packets, packet),
            (!disable).then_some("skipped_mrt_alpha_to_mask"),
            "disable={disable}"
        );
    }
}

/// GCN ROUND_TRUNCATE per slot: R16F with a 32_R export (Little
/// Nightmares' state), RGBA16F with 32_ABGR and B10G11R11 with FP16_ABGR,
/// all ROUND_MODE=1, with values whose truncation differs from
/// round-to-nearest. Each slot receives its own truncated export.
#[test]
#[ignore = "requires headless Vulkan; per-slot GCN ROUND_TRUNCATE of narrow float exports"]
fn narrow_slots_truncate_like_gcn_round_mode_1() {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    use narrow_float::{b10g11r11_bytes, half_bits};
    let r16f = Slot {
        shader_mask: 1,
        ..slot(0, c::COLOR_16, s::NUMBER_FLOAT, e::SPI_SHADER_32_R)
    };
    let half4 = Slot {
        col_format: e::SPI_SHADER_32_ABGR,
        ..rgba16f(1)
    };
    let small = b10g11r11(2);
    let slots = [r16f, half4, small];
    let exports = [Export::Full, Export::Full, Export::Fp16];
    let values = [
        // 1 + 3 * 2^-12 -> 1.0 (nearest: 1 + 2^-10).
        [1.000_732_421_875, 0.0, 0.0, 0.0],
        [0.1, -70000.0, 3.0e-6, 1000.1],
        // 1 + 3 * 2^-8 -> 1; 3.3 -> 3.28125; 0.7 -> 0.6875 (5-bit B).
        [1.011_718_75, 3.3, 0.7, 0.0],
    ];
    let extra = [
        round_mode(&r16f, true),
        round_mode(&half4, true),
        round_mode(&small, true),
    ];
    assert_eq!(extra[0].1, 0x0004_0708, "Little Nightmares' CB_COLOR0_INFO");
    for path in PATHS {
        let mut d = dump(&slots, &exports, &extra);
        let code: Vec<u8> = ps_values(&exports, &values)
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        page_mut(&mut d, 0)[256..256 + code.len()].copy_from_slice(&code);
        let out = run(&d, path).unwrap();
        assert_eq!(
            texel(&out[0], COVERED),
            half_bits(values[0][0]).to_le_bytes(),
            "{path:?}"
        );
        let want: Vec<u8> = values[1]
            .into_iter()
            .flat_map(|v| half_bits(v).to_le_bytes())
            .collect();
        assert_eq!(texel(&out[1], COVERED), want, "{path:?}");
        assert_eq!(
            texel(&out[2], COVERED),
            b10g11r11_bytes(values[2]),
            "{path:?}"
        );
        for slot in &out[..3] {
            assert!(texel(slot, UNCOVERED).iter().all(|&b| b == 17), "{path:?}");
        }
    }
}

/// Owner decision 2026-12-08 (option A), per slot: slot 0 is LN's unblended
/// R16F/32_R (the shader truncates: bit-exact), slot 1 an RGBA16F/32_ABGR
/// slot blended ONE/ONE onto a loaded destination (the shader exports full
/// precision, the host blend converts: within one binary16 ulp of the f32
/// sum followed by truncation). Both ROUND_MODE=1.
#[test]
#[ignore = "requires headless Vulkan; blended and unblended narrow-float slots in one draw"]
fn blended_half_slot_beside_truncated_slot() {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    use narrow_float::half_bits;
    let r16f = Slot {
        shader_mask: 1,
        ..slot(0, c::COLOR_16, s::NUMBER_FLOAT, e::SPI_SHADER_32_R)
    };
    let blended = Slot {
        col_format: e::SPI_SHADER_32_ABGR,
        blend: BLEND_ONE_ONE,
        ..rgba16f(1)
    };
    let slots = [r16f, blended];
    let exports = [Export::Full, Export::Full];
    let values = [
        [1.000_732_421_875, 0.0, 0.0, 0.0],
        [1.000_732_421_875, 0.1, -0.1, 1000.1],
    ];
    // Stored destination of slot 1: 1.5 and 0.30004883 (0x34cd), twice.
    let dst_bits: [u16; 4] = [0x3e00, 0x34cd, 0x3e00, 0x34cd];
    let dst = [1.5f32, 0.300_048_828_125, 1.5, 0.300_048_828_125];
    assert!(dst.iter().zip(dst_bits).all(|(v, b)| half_bits(*v) == b));
    let base: Vec<u8> = dst_bits.into_iter().flat_map(u16::to_le_bytes).collect();
    let extra = [round_mode(&r16f, true), round_mode(&blended, true)];
    let ordered = |h: u16| {
        let m = i32::from(h & 0x7fff);
        if h & 0x8000 != 0 {
            -m
        } else {
            m
        }
    };
    for path in PATHS {
        let mut d = dump(&slots, &exports, &extra);
        let code: Vec<u8> = ps_values(&exports, &values)
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        page_mut(&mut d, 0)[256..256 + code.len()].copy_from_slice(&code);
        fill(&mut d, 1, &base);
        let out = run(&d, path).unwrap();
        // Unblended: exact truncation (0x3c00, nearest would be 0x3c01).
        assert_eq!(texel(&out[0], COVERED), 0x3c00u16.to_le_bytes(), "{path:?}");
        let got = texel(&out[1], COVERED);
        for i in 0..4 {
            let g = u16::from_le_bytes([got[2 * i], got[2 * i + 1]]);
            let want = half_bits(values[1][i] + dst[i]);
            assert!(
                ordered(g).abs_diff(ordered(want)) <= 1,
                "{path:?} channel {i}: got {g:#06x} want {want:#06x}"
            );
        }
        assert!(
            texel(&out[0], UNCOVERED).iter().all(|&b| b == 17),
            "{path:?}"
        );
        assert_eq!(texel(&out[1], UNCOVERED), base, "{path:?}");
    }
}

/// Gaps: slot 1 unbound with no export format (mrt1 goes to slot 2); slot 1
/// unbound with an export format (mrt1 is discarded, mrt2 goes to slot 2);
/// only slot 2 bound (mrt0 goes to slot 2).
#[test]
#[ignore = "requires headless Vulkan; MRT slot gaps and export compaction"]
fn gaps_follow_export_compaction() {
    use enums::spi_shader_ex_format as e;
    for path in PATHS {
        // 0 and 2 bound, 1 unbound without export: mrt0 -> 0, mrt1 -> 2.
        let d = dump(&[rgba8(0), rg32f(2)], &[Export::Full; 2], &[]);
        let out = run(&d, path).unwrap();
        assert_eq!(texel(&out[0], COVERED), RGBA8_MRT0, "{path:?}");
        assert_eq!(texel(&out[2], COVERED), floats(&[3.25, -1.5]), "{path:?}");
        assert!(out[1].0.is_empty());

        // Slot 1 has an export format but no target: mrt1 is discarded.
        let unbound = Slot {
            target_mask: 0,
            col_format: e::SPI_SHADER_32_ABGR,
            ..rgba8(1)
        };
        let d = dump(&[rgba8(0), unbound, rg32f(2)], &[Export::Full; 3], &[]);
        let out = run(&d, path).unwrap();
        assert_eq!(texel(&out[0], COVERED), RGBA8_MRT0, "{path:?}");
        assert_eq!(
            texel(&out[1], COVERED),
            [17; 4],
            "{path:?} unbound slot written"
        );
        assert_eq!(texel(&out[2], COVERED), floats(&[-2.5, 6.0]), "{path:?}");

        // Only slot 2 bound.
        let d = dump(&[rgba16f(2)], &[Export::Fp16], &[]);
        let out = run(&d, path).unwrap();
        assert_eq!(
            texel(&out[2], COVERED),
            halves(&[0.25, 0.75, 0.125, 1.0]),
            "{path:?}"
        );
        assert!(page_bytes_untouched(&d, path, 0..2));
    }
}

/// CB_TARGET_MASK and CB_SHADER_MASK per slot: slot 0 writes R and G only,
/// slot 1 alpha only, slot 2 nothing (no attachment, guest bytes untouched).
#[test]
#[ignore = "requires headless Vulkan; per-slot target and shader masks"]
fn target_and_shader_masks_per_slot() {
    for path in PATHS {
        let slots = [
            Slot {
                target_mask: 3,
                ..rgba16f(0)
            },
            Slot {
                shader_mask: 8,
                ..rgba16f(1)
            },
            Slot {
                shader_mask: 0,
                ..rgba16f(2)
            },
        ];
        let d = dump(&slots, &[Export::Fp16; 3], &[]);
        let out = run(&d, path).unwrap();
        let mut want = halves(&[0.25, 0.75]);
        want.extend([17; 4]);
        assert_eq!(texel(&out[0], COVERED), want, "{path:?}");
        let mut want = vec![17; 6];
        want.extend(halves(&[0.625]));
        assert_eq!(texel(&out[1], COVERED), want, "{path:?}");
        assert_eq!(texel(&out[2], COVERED), [17; 8], "{path:?}");
    }
}

/// Memory and extent rules checked when the draw runs.
#[test]
#[ignore = "requires headless Vulkan; MRT overlap and extent refusals"]
fn overlapping_or_mismatched_targets_are_refused() {
    for path in PATHS {
        // Slot 1 at slot 0's address.
        let d = dump(
            &[rgba8(0), rgba8(1)],
            &[Export::Full; 2],
            &[(
                cb_color(reg::CB_COLOR0_BASE, 1),
                (fixture::TARGET >> 8) as u32,
            )],
        );
        let err = run(&d, path).unwrap_err();
        assert!(err.contains("skipped_mrt_target_overlap"), "{path:?} {err}");
        // Slot 1 is 32 pixels wide; the 64-pixel scissor reaches past it.
        let d = dump(
            &[rgba8(0), rgba8(1)],
            &[Export::Full; 2],
            &[
                (cb_color(reg::CB_COLOR0_PITCH, 1), 3),
                (cb_color(reg::CB_COLOR0_SLICE, 1), 31),
            ],
        );
        let err = run(&d, path).unwrap_err();
        assert!(err.contains("skipped_mrt_target_extent"), "{path:?} {err}");
        // A shader that does not export to an attached slot.
        let d = dump(&[rgba8(0), rgba8(1)], &[Export::Full], &[]);
        let err = run(&d, path).unwrap_err();
        assert!(
            err.contains("skipped_graphics_export_sequence"),
            "{path:?} {err}"
        );
    }
}

/// Whether the guest bytes of `slots` still hold the fixture's 17 after a
/// run on `path`.
fn page_bytes_untouched(d: &Dump, path: (GpuMode, bool), slots: std::ops::Range<usize>) -> bool {
    let mut runtime = Runtime::default();
    let mut engine = DrawEngine::default();
    engine.mode = path.0;
    engine.cpu_tiling = path.1;
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    d.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    runtime
        .lane
        .draws
        .as_mut()
        .unwrap()
        .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
        .unwrap();
    let mut bytes = vec![0; slots.len() * SLOT_BYTES];
    runtime
        .device
        .mappings
        .read(
            &pages,
            fixture::CTX,
            fixture::TARGET + (slots.start * SLOT_BYTES) as u64,
            &mut bytes,
        )
        .unwrap();
    bytes.iter().all(|&b| b == 17)
}

const DEPTH: u64 = 0x1_0010_0000;

/// The same MRT draw with a D16 depth buffer (uniform `depth`) at `DEPTH`.
fn with_depth(slots: &[Slot], exports: &[Export], control: u32, depth: u16) -> Dump {
    use opgpu_runtime::{dump, Map, GPU_READ, GPU_WRITE};
    let mut d = dump(
        slots,
        exports,
        &[
            (reg::DB_DEPTH_CONTROL, control),
            (reg::DB_Z_INFO, 1 | (5 << 20)),
            (reg::DB_STENCIL_INFO, 0),
            (reg::DB_DEPTH_INFO, 0xc20),
            (reg::DB_Z_READ_BASE, (DEPTH >> 8) as u32),
            (reg::DB_Z_WRITE_BASE, (DEPTH >> 8) as u32),
            (reg::DB_DEPTH_SIZE, 7 | (7 << 11)),
            (reg::DB_DEPTH_SLICE, 63),
            (reg::DB_DEPTH_VIEW, 0),
        ],
    );
    let submit = d.records.pop().unwrap();
    d.records.push(Record::Message(dump::map_message(
        fixture::CTX,
        &Map {
            va: DEPTH,
            size: 8192,
            attr: GPU_READ | GPU_WRITE,
            backing: 3,
            backing_offset: 0,
        },
        2,
    )));
    // Uniform, so independent of the tiled address permutation.
    d.records.push(Record::Page {
        id: 3,
        offset: 0,
        bytes: depth.to_le_bytes().repeat(4096),
    });
    d.records.push(submit);
    d
}

/// Depth testing and depth writes reach every colour attachment of an MRT
/// draw: LESS against 0.75 passes and against 0.25 fails (fragment depth
/// 0.5); ALWAYS with Z_WRITE stores the fragment depth.
#[test]
#[ignore = "requires headless Vulkan; MRT with a D16 depth attachment"]
fn depth_test_and_write_apply_to_every_target() {
    let slots = [rgba8(0), rgba16f(1)];
    let exports = [Export::Full, Export::Fp16];
    let z_less = 1 << 1 | 1 << 4;
    let z_always_write = 1 << 1 | 1 << 2 | 7 << 4;
    for path in PATHS {
        let d = with_depth(&slots, &exports, z_less, 0xc000);
        assert_eq!(refusal(&d), None);
        let out = run(&d, path).unwrap();
        assert_eq!(texel(&out[0], COVERED), RGBA8_MRT0, "{path:?}");
        assert_eq!(
            texel(&out[1], COVERED),
            halves(&[3.25, -1.5, 1000.0, 0.625]),
            "{path:?}"
        );

        let out = run(&with_depth(&slots, &exports, z_less, 0x4000), path).unwrap();
        assert_eq!(
            texel(&out[0], COVERED),
            [17; 4],
            "{path:?} depth-failed write"
        );
        assert_eq!(
            texel(&out[1], COVERED),
            [17; 8],
            "{path:?} depth-failed write"
        );

        let d = with_depth(&slots, &exports, z_always_write, 0x4000);
        let (out, depth) = run_with_depth(&d, path);
        assert_eq!(texel(&out[0], COVERED), RGBA8_MRT0, "{path:?}");
        let written = depth
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]));
        let changed: Vec<_> = written.filter(|&z| z != 0x4000).collect();
        assert!(
            !changed.is_empty()
                && changed.len() < 64 * 64
                && changed.iter().all(|z| (32700..32800).contains(z)),
            "{path:?} depth {:?}",
            &changed[..changed.len().min(4)]
        );
    }
}

/// `run` plus the raw D16 plane at `DEPTH` after the submit.
fn run_with_depth(d: &Dump, path: (GpuMode, bool)) -> (Vec<(Vec<u8>, usize)>, Vec<u8>) {
    let out = run(d, path).unwrap();
    let mut runtime = Runtime::default();
    let mut engine = DrawEngine::default();
    engine.mode = path.0;
    engine.cpu_tiling = path.1;
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    d.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    runtime
        .lane
        .draws
        .as_mut()
        .unwrap()
        .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
        .unwrap();
    let mut depth = vec![0; 8192];
    runtime
        .device
        .mappings
        .read(&pages, fixture::CTX, DEPTH, &mut depth)
        .unwrap();
    (out, depth)
}
