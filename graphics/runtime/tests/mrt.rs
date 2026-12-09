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
    let mut d = dump(slots, exports, &depth_regs(control));
    map_depth(&mut d, depth);
    d
}

/// DB registers of a 64x64 D16 depth buffer at `DEPTH`.
fn depth_regs(control: u32) -> [(u32, u32); 9] {
    [
        (reg::DB_DEPTH_CONTROL, control),
        (reg::DB_Z_INFO, 1 | (5 << 20)),
        (reg::DB_STENCIL_INFO, 0),
        (reg::DB_DEPTH_INFO, 0xc20),
        (reg::DB_Z_READ_BASE, (DEPTH >> 8) as u32),
        (reg::DB_Z_WRITE_BASE, (DEPTH >> 8) as u32),
        (reg::DB_DEPTH_SIZE, 7 | (7 << 11)),
        (reg::DB_DEPTH_SLICE, 63),
        (reg::DB_DEPTH_VIEW, 0),
    ]
}

/// Map the D16 plane (page 3, uniform `depth`) before the submit of `d`.
fn map_depth(d: &mut Dump, depth: u16) {
    use opgpu_runtime::{dump, Map, GPU_READ, GPU_WRITE};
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

// --- S35 MRT targets: Little Nightmares' GBuffer (docs/research/s35-mrt-targets.md) ---

const FAST_CLEAR: u32 = 1 << 13;
const ROUND_MODE: u32 = 1 << 18;
const BLEND_CLAMP: u32 = 1 << 15;
/// CMASK of slot `n` (2 KiB, 64x64 tile index 13, 8 pipes) inside the
/// unbound slot 7's bytes, aligned to `Cmask::base_align` (2 KiB).
fn cmask_va(n: usize) -> u64 {
    fixture::TARGET + (7 * SLOT_BYTES + n * 2048) as u64
}
const CMASK_BYTES: usize = 2048;
/// The fixture's shader page is at 0x1_0000_4000 (draw_fixture.rs); six FP16
/// exports (292+ bytes) do not fit between its PS at +256 and its vertex
/// positions at +512, so LN programs live at +1024.
const LN_PS_VA: u64 = 0x1_0000_4000 + 1024;

/// Little Nightmares' GBuffer pass (ln24 `draw refusal state`): six slots,
/// `SPI_SHADER_COL_FORMAT=0x444444` (FP16_ABGR everywhere), blend off,
/// `CB_TARGET_MASK=CB_SHADER_MASK=0xffffff`. Slot 0 COLOR_16_16_16_16 FLOAT
/// (ROUND_MODE), slot 1 COLOR_2_10_10_10 UNORM, slots 2..5 COLOR_8_8_8_8
/// SWAP_ALT; LN's slot 3 is NUMBER_SRGB, `srgb=false` makes it UNORM.
fn ln_gbuffer(srgb: bool) -> Vec<Slot> {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as s};
    let bgra8 = |n| Slot {
        col_format: e::SPI_SHADER_FP16_ABGR,
        ..rgba8(n)
    };
    vec![
        rgba16f(0),
        slot(
            1,
            c::COLOR_2_10_10_10,
            s::NUMBER_UNORM,
            e::SPI_SHADER_FP16_ABGR,
        ),
        bgra8(2),
        Slot {
            number: if srgb {
                s::NUMBER_SRGB
            } else {
                s::NUMBER_UNORM
            },
            ..bgra8(3)
        },
        bgra8(4),
        bgra8(5),
    ]
}

/// LN's CB_COLORn_INFO words: `info` plus BLEND_CLAMP on every slot that LN
/// sets it on (normalized and sRGB), ROUND_MODE on slot 0 and, optionally,
/// FAST_CLEAR. Equal to ln24's 0x42730/0xa024/0xa828/0xae28 when `fast_clear`.
fn ln_infos(slots: &[Slot], fast_clear: bool) -> Vec<(u32, u32)> {
    slots
        .iter()
        .map(|s| {
            let mut word = info(s) | u32::from(fast_clear) * FAST_CLEAR;
            if s.number == enums::surface_number::NUMBER_FLOAT {
                word |= ROUND_MODE;
            } else {
                word |= BLEND_CLAMP;
            }
            (cb_color(reg::CB_COLOR0_INFO, s.slot), word)
        })
        .collect()
}

#[test]
fn ln_gbuffer_infos_equal_the_ln24_registers() {
    let words: Vec<_> = ln_infos(&ln_gbuffer(true), true)
        .into_iter()
        .map(|(_, w)| w)
        .collect();
    assert_eq!(
        words,
        [0x42730, 0xa024, 0xa828, 0xae28, 0xa828, 0xa828],
        "ln24 opgpu-backend.log refusal state"
    );
}

/// The ln24 GBuffer state, sRGB slot 3 included, is admitted under the
/// accepted sRGB gap (ADR-019 amendment 2026-12-09), also with LN's ATTRIB,
/// FAST_CLEAR and partial write masks. Blending into an sRGB slot, sRGB on a
/// format other than 8_8_8_8 and a reversed swap keep named refusals, as do
/// the other split sub-reasons of `skipped_target_format_or_blend`.
#[test]
fn ln_gbuffer_routes_and_named_refusals() {
    use enums::surface_number as s;
    let fp16 = [Export::Fp16; 6];
    let named = |slots: &[Slot], extra: &[(u32, u32)]| {
        let mut regs = ln_infos(slots, true);
        regs.extend_from_slice(extra);
        refusal(&dump(slots, &fp16, &regs))
    };
    let ln = ln_gbuffer(true);
    assert_eq!(named(&ln, &[]), None);
    assert_eq!(named(&ln_gbuffer(false), &[]), None);
    // LN's ATTRIB (tile index 14) on every slot.
    let attrib: Vec<_> = (0..6)
        .map(|n| (cb_color(reg::CB_COLOR0_ATTRIB, n), 0x1ce))
        .collect();
    assert_eq!(named(&ln, &attrib), None);
    // Partial write masks (CB_TARGET_MASK) on the packed, the sRGB and an
    // RGBA8 slot.
    let mut partial = ln.clone();
    partial[1].target_mask = 5;
    partial[3].target_mask = 0xa;
    partial[4].target_mask = 7;
    assert_eq!(named(&partial, &[]), None);
    // sRGB on every 8_8_8_8 slot, SWAP_STD or SWAP_ALT, is admitted.
    for n in 2..6 {
        for swap in [0, 1] {
            let mut slots = ln.clone();
            slots[n].number = s::NUMBER_SRGB;
            slots[n].swap = swap;
            assert_eq!(named(&slots, &[]), None, "slot {n} swap {swap}");
        }
    }
    // Blending into an sRGB slot stays refused (one-code gap is unblended).
    for blend in [BLEND_ONE_ONE, 1 << 30 | 1 << 8] {
        let mut slots = ln.clone();
        slots[3].blend = blend;
        assert_eq!(
            named(&slots, &[]),
            Some("skipped_target_format_or_blend_srgb_blend"),
            "{blend:#x}"
        );
    }
    // A blending UNORM slot beside the unblended sRGB slot is fine.
    let mut slots = ln.clone();
    slots[2].blend = BLEND_ONE_ONE;
    assert_eq!(named(&slots, &[]), None);
    // sRGB on a format the gap does not cover.
    for n in [0, 1] {
        let mut slots = ln.clone();
        slots[n].number = s::NUMBER_SRGB;
        assert_eq!(
            named(&slots, &[]),
            Some("skipped_target_format_or_blend_srgb"),
            "slot {n}"
        );
    }
    // sRGB 8_8_8_8 with a reversed swap.
    let mut slots = ln.clone();
    slots[3].swap = 2;
    assert_eq!(
        named(&slots, &[]),
        Some("skipped_target_format_or_blend_comp_swap")
    );
    // ROUND_MODE=1 (truncate) on the sRGB slot: no host rounding control.
    assert_eq!(
        named(
            &ln,
            &[(cb_color(reg::CB_COLOR0_INFO, 3), 0xae28 | ROUND_MODE)]
        ),
        Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
    );
    // A swap the format is not admitted with (COLOR_2_10_10_10 SWAP_ALT).
    let mut slots = ln.clone();
    slots[1].swap = 1;
    assert_eq!(
        named(&slots, &[]),
        Some("skipped_target_format_or_blend_comp_swap")
    );
    // A number type the format is not admitted with.
    let mut slots = ln.clone();
    slots[0].number = s::NUMBER_UNORM;
    assert_eq!(
        named(&slots, &[]),
        Some("skipped_target_format_or_blend_number_type")
    );
    // A format without host storage (COLOR_10_10_10_2, the reversed layout).
    let mut slots = ln.clone();
    slots[1].format = enums::color_format::COLOR_10_10_10_2;
    assert_eq!(
        named(&slots, &[]),
        Some("skipped_target_format_or_blend_format")
    );
    // CB_COLOR_CONTROL other than CB_NORMAL + ROP3 COPY.
    for (control, reason) in [
        (0x00cc_0018, "skipped_target_format_or_blend_degamma"),
        (0x0088_0010, "skipped_target_format_or_blend_rop3"),
        (0x01cc_0010, "skipped_target_format_or_blend_color_control"),
    ] {
        assert_eq!(
            named(&ln, &[(reg::CB_COLOR_CONTROL, control)]),
            Some(reason),
            "{control:#x}"
        );
    }
}

fn unorm(v: f32, bits: u32) -> u32 {
    let scaled = v.clamp(0.0, 1.0) * ((1u32 << bits) - 1) as f32;
    assert_ne!(
        scaled.fract(),
        0.5,
        "rounding tie in the authored value {v}"
    );
    scaled.round() as u32
}

/// IEC 61966-2-1 linear-to-sRGB encode in f64 (the Khronos Data Format
/// "sRGB EOTF^-1"), clamped to [0,1], as an unrounded 8-bit code.
fn srgb_code_exact(linear: f64) -> f64 {
    let l = linear.clamp(0.0, 1.0);
    let e = if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    e * 255.0
}
/// The reference 8-bit sRGB code (round to nearest).
fn srgb_code(linear: f64) -> u8 {
    srgb_code_exact(linear).round() as u8
}

/// binary16 bits to f64 (finite inputs only).
fn half_value(bits: u16) -> f64 {
    let exp = i32::from(bits >> 10 & 0x1f);
    let man = f64::from(bits & 0x3ff);
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    assert!(exp < 31);
    sign * if exp == 0 {
        man * 2f64.powi(-24)
    } else {
        (1.0 + man / 1024.0) * 2f64.powi(exp - 15)
    }
}

/// `v_cvt_pkrtz_f16_f32` of a linear value in [0, 1]: binary16, rounded
/// toward zero (also the GCN export; both sides convert identically).
fn rtz_half(v: f32) -> f64 {
    if v < 2f32.powi(-14) {
        (f64::from(v) * 2f64.powi(24)).floor() / 2f64.powi(24)
    } else {
        f64::from(f32::from_bits(v.to_bits() & !0x1fff))
    }
}

/// The FP16 export itself (GCN and host alike) moves the reference sRGB
/// code of a 32-bit linear value in [0, 1] by at most one, over 2^22 + 1
/// evenly spaced values (107,651 move by one); combined with the
/// host encode (`srgb_slot_encodes_every_fp16_value_within_one_code`) the
/// gap is measured against the binary16 value GCN's CB receives.
#[test]
fn fp16_export_rounding_moves_the_reference_srgb_code_by_at_most_one() {
    let mut moved = 0;
    for i in 0..=(1u32 << 22) {
        let v = i as f32 / (1u32 << 22) as f32;
        let d = srgb_code(rtz_half(v)).abs_diff(srgb_code(f64::from(v)));
        assert!(d <= 1, "{v}");
        moved += usize::from(d == 1);
    }
    assert_eq!(moved, 107_651);
}

/// Authored FP16-exact values, no 8/10/2-bit rounding ties, clamping on
/// both sides.
const LN_VALUES: [[f32; 4]; 6] = [
    [3.25, -1.5, 1000.0, 0.625],
    [1.5, -0.25, 0.0625, 0.375],
    [0.25, 0.75, 0.125, 1.0],
    [0.375, 0.625, 0.0625, 0.875],
    [2.0, -1.0, 0.3125, 0.1875],
    [0.9375, 0.03125, 0.6875, 0.4375],
];

/// The GCN CB model of one LN slot: an FP16_ABGR export (already binary16,
/// exact for LN_VALUES) stored as binary16 bits (16F: no conversion), or
/// clamped to [0,1] and rounded to nearest into UNORM (ROUND_MODE=0, i.e.
/// round-by-half; Vulkan "should round to nearest" and keeps exact
/// integers). For an sRGB slot R, G and B hold the reference sRGB code
/// (`srgb_code`; the accepted gap allows one code either way, checked by
/// `within_gap`) and alpha the exact linear UNORM value. `old` is the texel
/// before the draw; `mask` the effective CB_TARGET_MASK & CB_SHADER_MASK
/// nibble (bit 0 = R).
fn ln_model(n: usize, srgb: bool, old: &[u8], mask: u32) -> Vec<u8> {
    let v = LN_VALUES[n];
    match n {
        0 => (0..4)
            .flat_map(|i| {
                if mask >> i & 1 != 0 {
                    half(v[i]).to_le_bytes()
                } else {
                    [old[2 * i], old[2 * i + 1]]
                }
            })
            .collect(),
        1 => {
            let fields = [(0, 10), (10, 10), (20, 10), (30, 2)];
            let mut word = u32::from_le_bytes(old.try_into().unwrap());
            for (i, (shift, bits)) in fields.into_iter().enumerate() {
                if mask >> i & 1 != 0 {
                    let m = ((1u32 << bits) - 1) << shift;
                    word = word & !m | unorm(v[i], bits) << shift;
                }
            }
            word.to_le_bytes().to_vec()
        }
        _ => {
            // SWAP_ALT: B, G, R, A in memory.
            let mut out = old.to_vec();
            for (byte, i) in [(0, 2), (1, 1), (2, 0), (3, 3)] {
                if mask >> i & 1 != 0 {
                    out[byte] = if srgb && n == 3 && i < 3 {
                        srgb_code(f64::from(v[i]))
                    } else {
                        unorm(v[i], 8) as u8
                    };
                }
            }
            out
        }
    }
}

/// BGRA bytes `got` against the model `want` for an sRGB slot: B, G, R
/// within one code (accepted gap), A exact.
fn within_gap(got: &[u8], want: &[u8]) -> bool {
    got.len() == 4 && (0..3).all(|b| got[b].abs_diff(want[b]) <= 1) && got[3] == want[3]
}

/// A dump of the LN-like GBuffer. With `fast_clear` every slot uses tile
/// index 13 and a CMASK in which every tile is CLEARED, with per-slot clear
/// words `clear(n)`. `code` replaces the pixel shader (at `LN_PS_VA`);
/// `extra` adds registers.
fn ln_dump_with(slots: &[Slot], fast_clear: bool, code: &[u32], extra: &[(u32, u32)]) -> Dump {
    ln_dump_without(slots, fast_clear, code, extra, &[])
}

/// `ln_dump_with` without the registers in `without` (never written).
fn ln_dump_without(
    slots: &[Slot],
    fast_clear: bool,
    code: &[u32],
    extra: &[(u32, u32)],
    without: &[u32],
) -> Dump {
    use opgpu_drawstate::catalog::index;
    let mut regs = ln_infos(slots, fast_clear);
    if fast_clear {
        let slice = index("CB_COLOR0_CMASK_SLICE").unwrap();
        for s in slots {
            let n = s.slot;
            let (lo, hi) = clear(n);
            regs.extend([
                (cb_color(reg::CB_COLOR0_ATTRIB, n), 13),
                (cb_color(reg::CB_COLOR0_CMASK, n), (cmask_va(n) >> 8) as u32),
                (cb_color(slice, n), 7),
                (cb_color(reg::CB_COLOR0_CLEAR_WORD0, n), lo),
                (cb_color(reg::CB_COLOR0_CLEAR_WORD1, n), hi),
            ]);
        }
    }
    regs.push((reg::SPI_SHADER_PGM_LO_PS, (LN_PS_VA >> 8) as u32));
    regs.extend_from_slice(extra);
    regs.retain(|(r, _)| !without.contains(r));
    let mut d = dump(slots, &[Export::Fp16], &regs);
    let code: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
    page_mut(&mut d, 0)[1024..1024 + code.len()].copy_from_slice(&code);
    if fast_clear {
        let start = 7 * SLOT_BYTES;
        page_mut(&mut d, 2)[start..start + 6 * CMASK_BYTES].fill(0);
    }
    d
}

fn ln_dump(slots: &[Slot], fast_clear: bool) -> Dump {
    let values: Vec<_> = LN_VALUES.to_vec();
    ln_dump_with(
        slots,
        fast_clear,
        &ps_values(&[Export::Fp16; 6], &values),
        &[],
    )
}

/// Clear words: the bytes the CB writes into a cleared tile. On GCN they are
/// the element's memory bits, for sRGB already encoded (radeonsi
/// si_set_clear_color packs with util_pack_color in the surface format).
fn clear(n: usize) -> (u32, u32) {
    (0x8040_2010 + n as u32, 0x3c00_3800 + n as u32)
}
fn clear_texel(n: usize, bytes: usize) -> Vec<u8> {
    let (lo, hi) = clear(n);
    (u64::from(lo) | u64::from(hi) << 32).to_le_bytes()[..bytes].to_vec()
}

/// Guest bytes at `va` after replaying `d` on `path` (published).
fn guest_bytes(d: &Dump, path: (GpuMode, bool), va: u64, len: usize) -> (u64, Vec<u8>) {
    let mut runtime = Runtime::default();
    let mut engine = DrawEngine::default();
    engine.mode = path.0;
    engine.cpu_tiling = path.1;
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let summaries = d
        .replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    runtime
        .lane
        .draws
        .as_mut()
        .unwrap()
        .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
        .unwrap();
    let mut bytes = vec![0; len];
    runtime
        .device
        .mappings
        .read(&pages, fixture::CTX, va, &mut bytes)
        .unwrap();
    (summaries[0].executed_draws, bytes)
}

/// Little Nightmares' GBuffer configuration: six attachments of four formats,
/// FP16 exports into 16F, 10:10:10:2 UNORM, BGRA8 UNORM and (LN's slot 3)
/// BGRA8 sRGB, blend off, full and partial write masks, with and without
/// CMASK fast clear. Every covered texel equals the GCN CB model bit for bit,
/// except the sRGB slot's R, G, B, which are within one code of the f64
/// reference (accepted gap; alpha exact). Uncovered texels keep the old bytes
/// or, when fast-cleared, the clear words unchanged (also on the sRGB slot:
/// the expansion writes the guest's encoded words, never through the host
/// encode).
#[test]
#[ignore = "requires headless Vulkan; LN six-target GBuffer against the CB model"]
fn ln_gbuffer_six_targets_match_the_cb_model() {
    for srgb in [false, true] {
        let full = ln_gbuffer(srgb);
        let mut partial = full.clone();
        partial[0].target_mask = 0xb;
        partial[1].target_mask = 5;
        partial[3].target_mask = 0xa;
        partial[4].target_mask = 7;
        for path in PATHS {
            for (slots, fast_clear) in [
                (&full, false),
                (&partial, false),
                (&full, true),
                (&partial, true),
            ] {
                let d = ln_dump(slots, fast_clear);
                let out = run(&d, path)
                    .unwrap_or_else(|e| panic!("{path:?} srgb={srgb} {fast_clear}: {e}"));
                for s in slots.iter() {
                    let n = s.slot;
                    let bytes = out[n].1;
                    let old = if fast_clear {
                        clear_texel(n, bytes)
                    } else {
                        vec![17; bytes]
                    };
                    let mask = s.target_mask & s.shader_mask;
                    let want = ln_model(n, srgb, &old, mask);
                    let ok = |p: &[u8]| {
                        if srgb && n == 3 {
                            within_gap(p, &want)
                        } else {
                            p == want
                        }
                    };
                    let got = texel(&out[n], COVERED);
                    assert!(
                        ok(got),
                        "{path:?} srgb={srgb} fast_clear={fast_clear} slot {n} mask {mask:#x}: {got:?} vs {want:?}"
                    );
                    assert_eq!(
                        texel(&out[n], UNCOVERED),
                        old,
                        "{path:?} srgb={srgb} fast_clear={fast_clear} slot {n} outside"
                    );
                    // Every pixel is either drawn (one value) or old/clear.
                    let pixels = &out[n].0;
                    assert!(pixels.chunks_exact(bytes).all(|p| p == old || p == got));
                }
                if fast_clear {
                    let (_, tags) = guest_bytes(&d, path, cmask_va(0), 6 * CMASK_BYTES);
                    assert!(tags.iter().all(|&b| b == 0xff), "{path:?} CMASK expanded");
                }
            }
        }
    }
}

/// Pixel shader for the sRGB sweep (assembled with LLVM `llvm-mc
/// -mcpu=gfx701`): from the pixel position (v2, v3; SPI_PS_INPUT_ENA 0x302)
/// it forms `idx = y * 64 + x + base` and exports, to `mrt3`, the binary16
/// values `min(idx + c * 4096, 0x3c00)` for R, G, B (c = 0, 1, 2) and R's
/// value again as alpha. Every other slot gets its LN_VALUES constant.
fn srgb_sweep_ps(base: u32) -> Vec<u32> {
    let mut words = vec![
        0x7e08_0f02, // v_cvt_u32_f32 v4, v2
        0x7e0a_0f03, // v_cvt_u32_f32 v5, v3
        0x340a_0a86, // v_lshlrev_b32 v5, 6, v5
        0x4a08_0b04, // v_add_i32 v4, vcc, v4, v5
        0x4a08_08ff,
        base, // v_add_i32 v4, vcc, base, v4
        0x4a0a_08ff,
        0x1000, // v_add_i32 v5, vcc, 0x1000, v4
        0x4a0c_08ff,
        0x2000, // v_add_i32 v6, vcc, 0x2000, v4
        0x2608_08ff,
        0x3c00, // v_min_u32 v4, 0x3c00, v4
        0x260a_0aff,
        0x3c00, // v_min_u32 v5, 0x3c00, v5
        0x260c_0cff,
        0x3c00,      // v_min_u32 v6, 0x3c00, v6
        0x7e08_1704, // v_cvt_f32_f16 v4, v4
        0x7e0a_1705, // v_cvt_f32_f16 v5, v5
        0x7e0c_1706, // v_cvt_f32_f16 v6, v6
    ];
    for (k, v) in LN_VALUES.iter().enumerate() {
        let done = u32::from(k == 5) << 11;
        let target = (k as u32) << 4;
        if k == 3 {
            // v_cvt_pkrtz_f16_f32 v0, v4, v5 and v1, v6, v4.
            words.extend([0x5e00_0b04, 0x5e02_0906]);
        } else {
            for (i, x) in v.iter().enumerate() {
                words.extend([0x7e0002ff | (i as u32) << 17, x.to_bits()]);
            }
            words.extend([
                47 << 25 | 1 << 9 | 0x100,
                47 << 25 | 1 << 17 | 3 << 9 | 0x102,
            ]);
        }
        words.extend([0xf8001400 | done | target | 15, 0x00000100]);
    }
    words.push(0xbf810000); // s_endpgm
    words
}

/// Every binary16 value in [0,1] (bits 0..=0x3c00), exported as FP16 into
/// the sRGB slot 3 of Little Nightmares' six-target configuration (two
/// full-screen RECTLIST draws of 64x64 pixels x 3 channels): the host's sRGB
/// encode stays within one code of the f64 IEC 61966-2-1 reference applied to
/// the exported binary16 value, which is also what GCN's CB receives, and
/// alpha (linear) is exact. The values on both sides of each of the 255 code
/// boundaries are among them and are checked by name.
#[test]
#[ignore = "requires headless Vulkan; sRGB encode of every FP16 value in [0,1] in the LN GBuffer"]
fn srgb_slot_encodes_every_fp16_value_within_one_code() {
    let slots = ln_gbuffer(true);
    let mut codes = vec![None; 0x3c01];
    for path in PATHS {
        codes.iter_mut().for_each(|c| *c = None);
        for base in [0, 12288] {
            let d = ln_dump_with(
                &slots,
                false,
                &srgb_sweep_ps(base),
                &[
                    (reg::SPI_PS_INPUT_ENA, 0x302),
                    (reg::SPI_PS_INPUT_ADDR, 0x302),
                    (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c_0001),
                    (reg::VGT_PRIMITIVE_TYPE, 17),
                ],
            );
            let out = run(&d, path).unwrap_or_else(|e| panic!("{path:?} base={base}: {e}"));
            for idx in 0..4096u32 {
                // SWAP_ALT: B, G, R, A.
                let p = texel(&out[3], ((idx % 64) as usize, (idx / 64) as usize));
                for (c, byte) in [(0, 2), (1, 1), (2, 0)] {
                    let bits = (idx + c * 4096 + base).min(0x3c00) as usize;
                    let code = p[byte];
                    if let Some(prev) = codes[bits] {
                        assert_eq!(prev, code, "{path:?} bits {bits:#x} differs between pixels");
                    }
                    codes[bits] = Some(code);
                }
                let alpha = half_value((idx + base).min(0x3c00) as u16);
                // 0.5 * 255 = 127.5 is the only rounding tie among binary16
                // values (2k+1)/510; its tie rule is outside this check.
                if alpha == 0.5 {
                    assert!(matches!(p[3], 127 | 128), "{path:?} alpha tie");
                    continue;
                }
                assert_eq!(
                    u32::from(p[3]),
                    unorm(alpha as f32, 8),
                    "{path:?} alpha of {alpha}"
                );
            }
            // The other slots still receive their constants exactly.
            for n in [0, 1, 2, 4, 5] {
                let bytes = out[n].1;
                assert!(out[n]
                    .0
                    .chunks_exact(bytes)
                    .all(|p| p == ln_model(n, true, &vec![17; bytes], 15)));
            }
        }
        let mut off_by_one = 0;
        for (bits, code) in codes.iter().enumerate() {
            let code = code.unwrap_or_else(|| panic!("{path:?} bits {bits:#x} not covered"));
            let reference = srgb_code(half_value(bits as u16));
            let diff = code.abs_diff(reference);
            assert!(
                diff <= 1,
                "{path:?} {bits:#x} ({}) -> {code}, reference {reference}",
                half_value(bits as u16)
            );
            off_by_one += usize::from(diff == 1);
        }
        // Both neighbours of every code boundary, by name.
        let mut straddling = 0;
        for k in 0..255u32 {
            let boundary = f64::from(k) + 0.5;
            let below = (0..=0x3c00u16)
                .rev()
                .find(|&b| srgb_code_exact(half_value(b)) < boundary)
                .unwrap();
            for bits in [below, below + 1] {
                let code = codes[usize::from(bits)].unwrap();
                assert!(
                    code.abs_diff(srgb_code(half_value(bits))) <= 1,
                    "{path:?} boundary {k}: {bits:#x} -> {code}"
                );
                straddling += 1;
            }
        }
        assert_eq!(straddling, 510);
        eprintln!(
            "{path:?}: {} binary16 values, {off_by_one} one code from the reference, 0 further",
            codes.len()
        );
    }
}

/// The ln24 GBuffer with blending on its sRGB slot and FAST_CLEAR with
/// cleared CMASKs is refused by name before any target or CMASK access: no
/// slot is expanded, no pixel or tag changes.
#[test]
#[ignore = "requires headless Vulkan; blended sRGB slot is refused without expanding"]
fn blended_srgb_slot_is_refused_without_expanding() {
    let mut slots = ln_gbuffer(true);
    slots[3].blend = BLEND_ONE_ONE;
    let d = ln_dump(&slots, true);
    for path in PATHS {
        let err = run(&d, path).unwrap_err();
        assert!(
            err.contains("skipped_target_format_or_blend_srgb_blend"),
            "{path:?} {err}"
        );
        assert!(page_bytes_untouched(&d, path, 0..6), "{path:?}");
        let (executed, tags) = guest_bytes(&d, path, cmask_va(0), 6 * CMASK_BYTES);
        assert_eq!(executed, 0);
        assert!(tags.iter().all(|&b| b == 0), "{path:?}");
    }
}

/// A CMASK that shares bytes with another attached target is refused before
/// any expansion.
#[test]
#[ignore = "requires headless Vulkan; MRT CMASK aliasing another target"]
fn mrt_cmask_aliasing_another_target_is_refused() {
    use enums::spi_shader_ex_format as e;
    let slots = [
        Slot {
            col_format: e::SPI_SHADER_FP16_ABGR,
            ..rgba8(0)
        },
        Slot {
            col_format: e::SPI_SHADER_FP16_ABGR,
            ..rgba8(1)
        },
    ];
    let mut regs = ln_infos(&slots, false);
    regs.extend([
        (
            cb_color(reg::CB_COLOR0_INFO, 0),
            info(&slots[0]) | BLEND_CLAMP | FAST_CLEAR,
        ),
        (cb_color(reg::CB_COLOR0_ATTRIB, 0), 13),
        // Slot 0's CMASK inside slot 1's pixels.
        (
            cb_color(reg::CB_COLOR0_CMASK, 0),
            ((fixture::TARGET + SLOT_BYTES as u64) >> 8) as u32,
        ),
        (
            cb_color(
                opgpu_drawstate::catalog::index("CB_COLOR0_CMASK_SLICE").unwrap(),
                0,
            ),
            7,
        ),
        (cb_color(reg::CB_COLOR0_CLEAR_WORD0, 0), 0),
        (cb_color(reg::CB_COLOR0_CLEAR_WORD1, 0), 0),
    ]);
    let d = dump(&slots, &[Export::Fp16; 2], &regs);
    for path in PATHS {
        let err = run(&d, path).unwrap_err();
        assert!(err.contains("skipped_cmask_plane_alias"), "{path:?} {err}");
        assert!(page_bytes_untouched(&d, path, 0..2), "{path:?}");
    }
}

// --- Review debt op-al4 / op-ko2: a refused fast-cleared MRT draw writes nothing ---

/// Page `id` of the dump as authored.
fn page(d: &Dump, id: u32) -> &[u8] {
    d.records
        .iter()
        .find_map(|r| match r {
            Record::Page {
                id: actual, bytes, ..
            } if *actual == id => Some(bytes.as_slice()),
            _ => None,
        })
        .unwrap()
}

/// Every guest byte the draw could reach after replaying `d` on `path`
/// (published): the shader page, the target page with every slot and CMASK,
/// and the depth page when there is one, by page id. The IB page is left
/// out: its EOP label is written whether or not the draw runs.
fn guest_pages(d: &Dump, path: (GpuMode, bool)) -> Vec<(u32, Vec<u8>)> {
    use opgpu_runtime::Backing;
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
    [0, 2, 3]
        .into_iter()
        .filter(|&id| {
            d.records
                .iter()
                .any(|r| matches!(r, Record::Page { id: actual, .. } if *actual == id))
        })
        .map(|id| {
            let mut bytes = vec![0; page(d, id).len()];
            pages.read(id, 0, &mut bytes).unwrap();
            (id, bytes)
        })
        .collect()
}

/// The pages `guest_pages` reads, as authored.
fn authored_pages(d: &Dump) -> Vec<(u32, Vec<u8>)> {
    [0, 2, 3]
        .into_iter()
        .filter(|&id| {
            d.records
                .iter()
                .any(|r| matches!(r, Record::Page { id: actual, .. } if *actual == id))
        })
        .map(|id| (id, page(d, id).to_vec()))
        .collect()
}

/// The LN GBuffer (UNORM slot 3) with every slot fast-cleared, plus `extra`
/// registers and without the registers in `without`.
fn ln_fast_clear(extra: &[(u32, u32)], without: &[u32]) -> Dump {
    let values: Vec<_> = LN_VALUES.to_vec();
    ln_dump_without(
        &ln_gbuffer(false),
        true,
        &ps_values(&[Export::Fp16; 6], &values),
        extra,
        without,
    )
}

/// Every refusal-capable rule of a fast-cleared MRT draw is checked for
/// every slot before the first write (review s35-mrt-review1 P2-1 and
/// P2-2). Each case is refused by name, not by a fault, and leaves every
/// guest byte as authored: no slot is expanded, no CMASK tag changes. Each
/// case refuses after slots 0..3 have passed, so an expansion of those
/// slots before the refusal would show. CPU only: every refusal comes
/// before the device is needed.
#[test]
fn refused_fast_clear_mrt_draws_leave_every_byte_unchanged() {
    let slot_base = |n: usize| ((fixture::TARGET + (n * SLOT_BYTES) as u64) >> 8) as u32;
    let plain_info = |n: usize| {
        let s = ln_gbuffer(false)[n];
        ln_infos(&[s], false)[0]
    };
    let mut cases = Vec::new();
    // P2-1: slot 4's CMASK holds bytes that are neither CLEARED nor EXPANDED.
    let mut d = ln_fast_clear(&[], &[]);
    let at = 7 * SLOT_BYTES + 4 * CMASK_BYTES;
    page_mut(&mut d, 2)[at..at + CMASK_BYTES].fill(0x3c);
    cases.push(("skipped_cmask_compressed", d));
    // P2-1: slot 4's CLEAR_WORD0/1 were never written.
    cases.push((
        "skipped_cmask_clear_word_missing",
        ln_fast_clear(
            &[],
            &[
                cb_color(reg::CB_COLOR0_CLEAR_WORD0, 4),
                cb_color(reg::CB_COLOR0_CLEAR_WORD1, 4),
            ],
        ),
    ));
    // P2-2 (a): slots 4 and 5 on one base, both fast-cleared with different
    // clear words.
    cases.push((
        "skipped_mrt_target_overlap",
        ln_fast_clear(&[(cb_color(reg::CB_COLOR0_BASE, 5), slot_base(4))], &[]),
    ));
    // P2-2 (b): slot 5 without FAST_CLEAR is a 1 GiB plane, past the
    // 128 MiB target rule and past its mapping.
    cases.push((
        "skipped_target_metadata_or_extent",
        ln_fast_clear(
            &[
                plain_info(5),
                (cb_color(reg::CB_COLOR0_PITCH, 5), 16384 / 8 - 1),
                (cb_color(reg::CB_COLOR0_SLICE, 5), 16384 * 16384 / 64 - 1),
            ],
            &[],
        ),
    ));
    // P2-2 (b): slot 5 without FAST_CLEAR in unmapped memory.
    cases.push((
        "skipped_mrt_target_overlap",
        ln_fast_clear(
            &[
                plain_info(5),
                (
                    cb_color(reg::CB_COLOR0_BASE, 5),
                    (0x2_0000_0000u64 >> 8) as u32,
                ),
            ],
            &[],
        ),
    ));
    // Review 2 P2-1: slot 0 bound (CB_TARGET_MASK) but unattached
    // (CB_SHADER_MASK nibble 0), without FAST_CLEAR, under run()'s
    // first-bound-slot rule: a 1 GiB plane, then an MSAA layout.
    // Slot 0 keeps its export format, so the PS's mrt0 still lands there.
    let unattached_slot_0 = [plain_info(0), (reg::CB_SHADER_MASK, 0x00ff_fff0)];
    cases.push((
        "skipped_target_metadata_or_extent",
        ln_fast_clear(
            &[
                &unattached_slot_0[..],
                &[
                    (cb_color(reg::CB_COLOR0_PITCH, 0), 16384 / 8 - 1),
                    (cb_color(reg::CB_COLOR0_SLICE, 0), 16384 * 16384 / 64 - 1),
                ],
            ]
            .concat(),
            &[],
        ),
    ));
    cases.push((
        "skipped_target_layout",
        ln_fast_clear(
            &[
                &unattached_slot_0[..],
                &[(cb_color(reg::CB_COLOR0_ATTRIB, 0), 13 | 1 << 12)],
            ]
            .concat(),
            &[],
        ),
    ));
    // Every CMASK already EXPANDED (the pre-pass returns after reading the
    // tags) and a 1 GiB slot 5: run() still refuses, nothing is written.
    let mut d = ln_fast_clear(
        &[
            plain_info(5),
            (cb_color(reg::CB_COLOR0_PITCH, 5), 16384 / 8 - 1),
            (cb_color(reg::CB_COLOR0_SLICE, 5), 16384 * 16384 / 64 - 1),
        ],
        &[],
    );
    page_mut(&mut d, 2)[7 * SLOT_BYTES..7 * SLOT_BYTES + 6 * CMASK_BYTES].fill(0xff);
    cases.push(("skipped_target_metadata_or_extent", d));
    // Slot 5's CMASK on slot 4's: an expansion of slot 4 would hide slot
    // 5's cleared tiles.
    cases.push((
        "skipped_cmask_plane_alias",
        ln_fast_clear(
            &[(cb_color(reg::CB_COLOR0_CMASK, 5), (cmask_va(4) >> 8) as u32)],
            &[],
        ),
    ));
    // Slot 4's CMASK inside slot 5's pixels (the existing plane rule).
    cases.push((
        "skipped_cmask_plane_alias",
        ln_fast_clear(&[(cb_color(reg::CB_COLOR0_CMASK, 4), slot_base(5))], &[]),
    ));
    // Slot 4's CMASK on the depth buffer (zero: a uniform fast clear).
    let mut extra = depth_regs(1 << 1 | 1 << 4).to_vec();
    extra.push((cb_color(reg::CB_COLOR0_CMASK, 4), (DEPTH >> 8) as u32));
    let mut d = ln_fast_clear(&extra, &[]);
    map_depth(&mut d, 0);
    cases.push(("skipped_cmask_plane_alias", d));
    for (reason, d) in &cases {
        for path in PATHS {
            let err = run(d, path).unwrap_err();
            assert!(err.contains(reason), "{path:?} {reason}: {err}");
            let pages = guest_pages(d, path);
            assert!(
                pages == authored_pages(d),
                "{path:?} {reason}: guest memory changed"
            );
        }
    }
}

/// A fast-cleared single target whose CMASK lies on the depth buffer is
/// refused before the CMASK is written into the depth plane.
#[test]
fn single_target_cmask_on_depth_is_refused_without_writes() {
    let slots = [Slot {
        col_format: enums::spi_shader_ex_format::SPI_SHADER_FP16_ABGR,
        ..rgba8(0)
    }];
    let mut regs = ln_infos(&slots, true);
    regs.extend(depth_regs(1 << 1 | 1 << 4));
    regs.extend([
        (cb_color(reg::CB_COLOR0_ATTRIB, 0), 13),
        (reg::CB_COLOR0_CMASK, (DEPTH >> 8) as u32),
        (
            opgpu_drawstate::catalog::index("CB_COLOR0_CMASK_SLICE").unwrap(),
            7,
        ),
        (reg::CB_COLOR0_CLEAR_WORD0, 0x8040_2010),
        (reg::CB_COLOR0_CLEAR_WORD1, 0),
    ]);
    let mut d = dump(&slots, &[Export::Fp16], &regs);
    map_depth(&mut d, 0);
    for path in PATHS {
        let err = run(&d, path).unwrap_err();
        assert!(err.contains("skipped_cmask_plane_alias"), "{path:?} {err}");
        assert!(guest_pages(&d, path) == authored_pages(&d), "{path:?}");
    }
}

/// Fast-cleared MRT slots with CMASKs in different states expand exactly:
/// slot 2's cleared tiles (a mixed CMASK) take its clear words and its
/// expanded tiles keep their bytes, slot 4 (every tile expanded) is not
/// touched, slot 5 (uniform fast clear) is filled; the draw then renders over
/// them. Every tag reads EXPANDED afterwards.
#[test]
#[ignore = "requires headless Vulkan; MRT expansion of mixed, expanded and uniform CMASKs"]
fn mixed_cmask_states_expand_exactly_across_slots() {
    use opgpu_surface::cmask::Cmask;
    use opgpu_tiling::PipeConfig;
    let codec = Cmask::new(PipeConfig::P8_32x32_16x16, 64, 64).unwrap();
    let slots = ln_gbuffer(false);
    let mut d = ln_fast_clear(&[], &[]);
    let tags = |n: usize| 7 * SLOT_BYTES + n * CMASK_BYTES;
    // Slot 2: expanded except the tiles at (56, 0) (uncovered) and (0, 56)
    // (covered by the triangle).
    {
        let p = page_mut(&mut d, 2);
        p[tags(2)..tags(2) + CMASK_BYTES].fill(0xff);
        for (x, y) in [(56, 0), (0, 56)] {
            let (at, shift) = codec.nibble(x, y);
            p[tags(2) + at] &= !(0xf << shift);
        }
        p[tags(4)..tags(4) + CMASK_BYTES].fill(0xff);
        // Slots 0, 1 and 3 stay uniform fast clears, as does slot 5.
    }
    for path in PATHS {
        let out = run(&d, path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        for s in &slots {
            let n = s.slot;
            let bytes = out[n].1;
            let drawn = ln_model(n, false, &[0; 8][..bytes], 0xf);
            let covered = texel(&out[n], COVERED);
            assert_eq!(covered, drawn, "{path:?} slot {n} covered");
            let at = |x: usize, y: usize| texel(&out[n], (x, y)).to_vec();
            match n {
                2 => {
                    // Cleared tile outside the triangle: clear words.
                    assert_eq!(at(60, 2), clear_texel(2, bytes), "{path:?}");
                    // Expanded tile outside the triangle: authored bytes.
                    assert_eq!(at(UNCOVERED.0, UNCOVERED.1 + 8), vec![17; bytes]);
                    assert_eq!(at(40, 2), vec![17; bytes], "{path:?}");
                }
                4 => assert_eq!(at(UNCOVERED.0, UNCOVERED.1), vec![17; bytes], "{path:?}"),
                _ => assert_eq!(
                    at(UNCOVERED.0, UNCOVERED.1),
                    clear_texel(n, bytes),
                    "{path:?} slot {n}"
                ),
            }
        }
        let (_, tags) = guest_bytes(&d, path, cmask_va(0), 6 * CMASK_BYTES);
        assert!(tags.iter().all(|&b| b == 0xff), "{path:?} CMASK expanded");
    }
}
