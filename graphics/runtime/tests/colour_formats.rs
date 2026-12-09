// SPDX-License-Identifier: BSD-2-Clause
//! S35 colour targets: batch 3a (R8 UNORM, R16 FLOAT, R16G16 UNORM, R32 FLOAT,
//! R16G16B16A16 FLOAT; R16 FLOAT also through 32_R / 32_AR exports), batch 3b
//! (B10G11R11 UFLOAT, A2B10G10R10 UNORM, R32G32 FLOAT, R32G32B32A32 FLOAT) and
//! R16G16 FLOAT. Authored fixtures only: the synthetic half-screen triangle of
//! `draw_fixture` with per-format CB state and a pixel shader that exports
//! distinct per-channel sentinels (HDR values above 1 for floats) through each
//! admitted SPI_SHADER_COL_FORMAT.
#[path = "support/draw_fixture.rs"]
mod fixture;
#[path = "support/narrow_float.rs"]
mod narrow_float;
use narrow_float::{b10g11r11_bytes, half_bits, truncated};
use opgpu_drawstate::{
    regs::{enums, reg},
    state::{derive, DrawKind, DrawPacket, PacketState},
};
use opgpu_pm4::{header::pkt3, opcode};
use opgpu_runtime::{
    clock::Clock,
    draw::{DrawEngine, GpuMode},
    dump::{self, Dump, Record},
    Event, Ib, Log, PageImages, Runtime, Sink, Submit,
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
const TARGET_BYTES: usize = 65536;
/// Covered (lower-left half) and uncovered texels of the 64x64 target.
const COVERED: (usize, usize) = (2, 60);
const UNCOVERED: (usize, usize) = (60, 2);

#[derive(Clone, Copy, Debug)]
enum Export {
    /// Four 32-bit VGPRs, `en` components enabled.
    Full(u32),
    /// v_cvt_pkrtz_f16_f32 pairs, compressed export.
    Fp16,
    /// v_cvt_pknorm_u16_f32 pairs, compressed export.
    Unorm16,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    format: u32,
    number: u32,
    col_format: u32,
    export: Export,
    round_mode: bool,
}

const FLOAT_SENTINELS: [f32; 4] = [3.25, -1.5, 1000.0, 0.625];
const UNORM_SENTINELS: [f32; 4] = [0.25, 0.75, 0.5, 1.0];
/// B10G11R11: B must be exact in a 5-bit mantissa (1000 is not); G is
/// negative and becomes 0 in an unsigned float (Vulkan "Unsigned 11-Bit
/// Floating-Point Numbers").
const UFLOAT_SENTINELS: [f32; 4] = [3.25, -1.5, 2.5, 0.625];
/// A2B10G10R10: no rounding ties at 10 or 2 bits (0.5 * 1023 is one).
const UNORM10_SENTINELS: [f32; 4] = [0.25, 0.75, 0.125, 0.4];

fn sentinels(case: Case) -> [f32; 4] {
    use enums::{color_format as c, surface_number as n};
    match (case.format, case.number) {
        (c::COLOR_10_11_11, _) => UFLOAT_SENTINELS,
        (c::COLOR_2_10_10_10, _) => UNORM10_SENTINELS,
        (_, n::NUMBER_FLOAT) => FLOAT_SENTINELS,
        _ => UNORM_SENTINELS,
    }
}

/// Exact unsigned float with `mantissa` bits and a 5-bit exponent (bias 15).
fn ufloat(v: f32, mantissa: u32) -> u32 {
    if v <= 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    assert!(
        (1..31).contains(&exp) && bits & ((1 << (23 - mantissa)) - 1) == 0,
        "inexact sentinel {v}"
    );
    (exp as u32) << mantissa | (bits & 0x7fffff) >> (23 - mantissa)
}

fn b10g11r11([r, g, b, _]: [f32; 4]) -> Vec<u8> {
    (ufloat(r, 6) | ufloat(g, 6) << 11 | ufloat(b, 5) << 22)
        .to_le_bytes()
        .to_vec()
}

fn a2b10g10r10([r, g, b, a]: [u32; 4]) -> Vec<u8> {
    (r | g << 10 | b << 20 | a << 30).to_le_bytes().to_vec()
}

fn ps(values: [f32; 4], export: Export) -> Vec<u32> {
    let mut words = Vec::new();
    for (i, v) in values.into_iter().enumerate() {
        // v_mov_b32 v[i], literal
        words.extend([0x7e0002ff | (i as u32) << 17, v.to_bits()]);
    }
    let pack = |op: u32| {
        // VOP2 op v0, v0, v1 and op v1, v2, v3.
        [
            op << 25 | 1 << 9 | 0x100,
            op << 25 | 1 << 17 | 3 << 9 | 0x102,
        ]
    };
    match export {
        Export::Full(en) => words.extend([0xf8001800 | en, 0x03020100]),
        Export::Fp16 => {
            words.extend(pack(47)); // v_cvt_pkrtz_f16_f32
            words.extend([0xf8001c0f, 0x00000100]);
        }
        Export::Unorm16 => {
            words.extend(pack(46)); // v_cvt_pknorm_u16_f32
            words.extend([0xf8001c0f, 0x00000100]);
        }
    }
    words.push(0xbf810000); // s_endpgm
    words
}

/// Exact binary16 encoding of an authored normal value (or zero).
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

fn mask(col_format: u32) -> u32 {
    use enums::spi_shader_ex_format as e;
    // Mesa ac_get_cb_shader_mask.
    match col_format {
        e::SPI_SHADER_32_R => 0x1,
        e::SPI_SHADER_32_GR => 0x3,
        e::SPI_SHADER_32_AR => 0x9,
        _ => 0xf,
    }
}

fn info(format: u32, number: u32, round_mode: bool) -> u32 {
    // Mesa ac_init_cb_surface: BLEND_CLAMP for normalized types, SWAP_STD.
    let clamp = number == enums::surface_number::NUMBER_UNORM;
    format << 2 | number << 8 | u32::from(clamp) << 15 | u32::from(round_mode) << 18
}

fn dump(case: Case, extra: &[(u32, u32)]) -> Dump {
    let mut regs = vec![
        (
            reg::CB_COLOR0_INFO,
            info(case.format, case.number, case.round_mode),
        ),
        (reg::SPI_SHADER_COL_FORMAT, case.col_format),
        (reg::CB_SHADER_MASK, mask(case.col_format)),
        (DB_ALPHA_TO_MASK, 0),
    ];
    regs.extend_from_slice(extra);
    let mut dump = fixture::fixture_with(TARGET_BYTES, &regs);
    let code: Vec<u8> = ps(sentinels(case), case.export)
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    assert!(code.len() <= 256);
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

fn registers(case: Case, extra: &[(u32, u32)]) -> opgpu_pm4::ShadowRegs {
    let mut r = Runtime::default();
    dump(case, extra)
        .replay(
            &mut r,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
    r.state(fixture::CTX).unwrap().regs.clone()
}

fn refusal(case: Case, extra: &[(u32, u32)]) -> Option<&'static str> {
    let (packets, packet) = packets();
    DrawEngine::state_refusal(&registers(case, extra), &packets, packet)
}

/// Both residency modes, GPU (batched, imported where possible) and CPU tiling.
const PATHS: [(GpuMode, bool); 4] = [
    (GpuMode::Faithful, false),
    (GpuMode::Faithful, true),
    (GpuMode::Resident, false),
    (GpuMode::Resident, true),
];

/// Execute on the GPU; returns linear texels and the texel size.
fn execute(dump: &Dump, (mode, cpu_tiling): (GpuMode, bool), draws: u64) -> (Vec<u8>, usize) {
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
    assert_eq!(
        (summaries[0].executed_draws, summaries[0].skipped_draws),
        (draws, 0),
        "{mode:?} cpu_tiling={cpu_tiling} {:?}",
        runtime.lane.draws.as_ref().unwrap().refusals
    );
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
    // Resident mode keeps the result GPU-owned until a host consumer.
    runtime
        .lane
        .draws
        .as_mut()
        .unwrap()
        .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
        .unwrap();
    let s = runtime.state(fixture::CTX).unwrap();
    let (packets, packet) = packets();
    let d = derive(&s.regs, &packets, packet);
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &d.targets[0],
    )
    .unwrap();
    let texel = surface.format.element.bytes as usize;
    assert!(surface.bytes as usize <= TARGET_BYTES);
    let mut tiled = vec![0; surface.bytes as usize];
    runtime
        .device
        .mappings
        .read(&pages, fixture::CTX, fixture::TARGET, &mut tiled)
        .unwrap();
    let mut pixels = vec![0; 64 * 64 * texel];
    surface.levels[0]
        .layout
        .detile(&tiled, 64, 64, 1, &mut pixels)
        .unwrap();
    (pixels, texel)
}

fn texel(pixels: &[u8], bytes: usize, (x, y): (usize, usize)) -> &[u8] {
    &pixels[(y * 64 + x) * bytes..(y * 64 + x + 1) * bytes]
}

fn expected(case: Case) -> Vec<u8> {
    use enums::color_format as c;
    let [r, g, b, a] = FLOAT_SENTINELS;
    match case.format {
        // 0.25 * 255 = 63.75 and 0.25/0.75 * 65535: round to nearest.
        c::COLOR_8 => vec![64],
        c::COLOR_16_16 if case.number == enums::surface_number::NUMBER_UNORM => [16384u16, 49151]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
        c::COLOR_16 => half(r).to_le_bytes().to_vec(),
        c::COLOR_32 => r.to_le_bytes().to_vec(),
        c::COLOR_16_16_16_16 => [r, g, b, a]
            .into_iter()
            .flat_map(|v| half(v).to_le_bytes())
            .collect(),
        c::COLOR_16_16 if case.number == enums::surface_number::NUMBER_FLOAT => [r, g]
            .into_iter()
            .flat_map(|v| half(v).to_le_bytes())
            .collect(),
        c::COLOR_10_11_11 => b10g11r11(UFLOAT_SENTINELS),
        // 0.25 * 1023 = 255.75, 0.75 * 1023 = 767.25, 0.125 * 1023 =
        // 127.875, 0.4 * 3 = 1.2 (also through binary16: 0.39990234).
        c::COLOR_2_10_10_10 => a2b10g10r10([256, 767, 128, 1]),
        c::COLOR_32_32 => [r, g].into_iter().flat_map(f32::to_le_bytes).collect(),
        c::COLOR_32_32_32_32 => [r, g, b, a]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect(),
        _ => unreachable!(),
    }
}

fn cases() -> Vec<Case> {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    let case = |format, number, col_format, export, round_mode| Case {
        format,
        number,
        col_format,
        export,
        round_mode,
    };
    vec![
        case(
            c::COLOR_8,
            n::NUMBER_UNORM,
            e::SPI_SHADER_32_R,
            Export::Full(1),
            false,
        ),
        case(
            c::COLOR_8,
            n::NUMBER_UNORM,
            e::SPI_SHADER_FP16_ABGR,
            Export::Fp16,
            false,
        ),
        case(
            c::COLOR_8,
            n::NUMBER_UNORM,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            false,
        ),
        case(
            c::COLOR_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_FP16_ABGR,
            Export::Fp16,
            true,
        ),
        case(
            c::COLOR_16_16,
            n::NUMBER_UNORM,
            e::SPI_SHADER_32_GR,
            Export::Full(3),
            false,
        ),
        case(
            c::COLOR_16_16,
            n::NUMBER_UNORM,
            e::SPI_SHADER_UNORM16_ABGR,
            Export::Unorm16,
            false,
        ),
        case(
            c::COLOR_16_16,
            n::NUMBER_UNORM,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            false,
        ),
        case(
            c::COLOR_32,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_R,
            Export::Full(1),
            true,
        ),
        case(
            c::COLOR_32,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_AR,
            Export::Full(9),
            false,
        ),
        case(
            c::COLOR_32,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            false,
        ),
        case(
            c::COLOR_16_16_16_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_FP16_ABGR,
            Export::Fp16,
            true,
        ),
        // R16G16 FLOAT (Little Nightmares): Mesa exports FP16_ABGR.
        case(
            c::COLOR_16_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_FP16_ABGR,
            Export::Fp16,
            true,
        ),
        // Batch 3b. Narrow float targets other than packed FP16 need GCN
        // rounding (see half_target_rounding_is_never_delegated_to_vulkan).
        case(
            c::COLOR_2_10_10_10,
            n::NUMBER_UNORM,
            e::SPI_SHADER_FP16_ABGR,
            Export::Fp16,
            false,
        ),
        case(
            c::COLOR_2_10_10_10,
            n::NUMBER_UNORM,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            false,
        ),
        case(
            c::COLOR_32_32,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_GR,
            Export::Full(3),
            true,
        ),
        case(
            c::COLOR_32_32,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            false,
        ),
        case(
            c::COLOR_32_32_32_32,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            true,
        ),
        // Narrow float targets converted by the shader with GCN ROUND_TRUNCATE
        // (ROUND_MODE=1, Mesa's value for float formats). Appended: the
        // indices above are named by other tests.
        // S35 ln10: Little Nightmares exports 32_R to R16 FLOAT (Mesa's 32_R /
        // 32_AR blend exports of COLOR_16 SWAP_STD).
        case(
            c::COLOR_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_R,
            Export::Full(1),
            true,
        ),
        case(
            c::COLOR_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_AR,
            Export::Full(9),
            true,
        ),
        case(
            c::COLOR_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            true,
        ),
        case(
            c::COLOR_16_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            true,
        ),
        case(
            c::COLOR_16_16_16_16,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            true,
        ),
        case(
            c::COLOR_10_11_11,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_FP16_ABGR,
            Export::Fp16,
            true,
        ),
        case(
            c::COLOR_10_11_11,
            n::NUMBER_FLOAT,
            e::SPI_SHADER_32_ABGR,
            Export::Full(15),
            true,
        ),
    ]
}

/// The admitted cases whose target is a narrow float (16F or 11/11/10).
fn narrow(case: &Case) -> bool {
    use enums::{color_format as c, surface_number as n};
    case.number == n::NUMBER_FLOAT
        && matches!(
            case.format,
            c::COLOR_16 | c::COLOR_16_16 | c::COLOR_16_16_16_16 | c::COLOR_10_11_11
        )
}

/// Dump of `case` whose shader exports `values` instead of the sentinels.
fn dump_values(case: Case, values: [f32; 4], extra: &[(u32, u32)]) -> Dump {
    let mut d = dump(case, extra);
    let code: Vec<u8> = ps(values, case.export)
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    page_mut(&mut d, 0)[256..256 + code.len()].copy_from_slice(&code);
    d
}

/// Inputs whose binary16 truncation differs from round-to-nearest, plus
/// overflow, the denormal range, underflow and an infinity.
const HALF_INEXACT: [[f32; 4]; 3] = [
    // 1 + 3 * 2^-12: RTZ 0x3c00, nearest 0x3c01 (review 1); 0.1; -0.1.
    [1.000_732_421_875, 0.1, -0.1, 3.25],
    // 65519 and 70000 truncate to 65504 (nearest: 65504 / infinity); 1e9.
    [65519.0, 70000.0, -1.0e9, f32::INFINITY],
    // 3e-6 = 50.33 binary16 denormal quanta; 1e-8 is below the smallest
    // denormal; -2.5e-7 = -4.19 quanta.
    [3.0e-6, 1.0e-8, -2.5e-7, 1000.1],
];

#[test]
fn truncation_oracle_matches_the_review_example() {
    assert_eq!(half_bits(1.000_732_421_875), 0x3c00);
    assert_eq!(1.000_732_4f32.to_bits(), 0x3f80_1800);
    assert_eq!(half_bits(70000.0), 0x7bff);
    assert_eq!(half_bits(-1.0e9), 0xfbff);
    assert_eq!(half_bits(3.0e-6), 50);
    assert_eq!(half_bits(1.0e-8), 0);
    assert_eq!(half_bits(-2.5e-7), 0x8004);
    assert_eq!(half_bits(3.25), half(3.25));
    assert_eq!(truncated(70000.0, 6, None), (30 << 6) | 63);
    assert_eq!(truncated(-3.0, 6, None), 0);
}

/// Little Nightmares (S35 ln10/ln12): R16 FLOAT target, CB_COLOR0_INFO
/// 0x00040708 = FORMAT COLOR_16 (2), NUMBER_TYPE FLOAT (7), ROUND_MODE
/// (bit 18) = 1 = ROUND_TRUNCATE, no BLEND_CLAMP, SPI_SHADER_32_R, blending
/// off. The shader truncates the export to binary16, so the draw is admitted;
/// ROUND_BY_HALF stays a named refusal, blended or not. Blending under
/// ROUND_TRUNCATE is admitted with the accepted one-ulp gap (ADR-019
/// amendment 2026-12-08).
#[test]
fn little_nightmares_r16f_32_r_with_round_truncate_is_admitted() {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    let ln = Case {
        format: c::COLOR_16,
        number: n::NUMBER_FLOAT,
        col_format: e::SPI_SHADER_32_R,
        export: Export::Full(1),
        round_mode: true,
    };
    assert_eq!(info(ln.format, ln.number, true), 0x0004_0708);
    for col_format in [e::SPI_SHADER_32_R, e::SPI_SHADER_32_AR] {
        let case = Case { col_format, ..ln };
        let col = (reg::SPI_SHADER_COL_FORMAT, col_format);
        assert_eq!(
            refusal(case, &[col, (reg::CB_COLOR0_INFO, 0x0004_0708)]),
            None
        );
        assert_eq!(
            refusal(case, &[col, (reg::CB_COLOR0_INFO, 0x0000_0708)]),
            Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
        );
        let one_one = (reg::CB_BLEND0_CONTROL, 1 << 30 | 1 | 1 << 8);
        assert_eq!(
            refusal(case, &[col, (reg::CB_COLOR0_INFO, 0x0004_0708), one_one]),
            None
        );
        assert_eq!(
            refusal(case, &[col, (reg::CB_COLOR0_INFO, 0x0000_0708), one_one]),
            Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
        );
    }
    // 32_R carries no alpha: effective alpha-to-mask stays refused.
    assert_eq!(
        refusal(ln, &[(DB_ALPHA_TO_MASK, 1)]),
        Some("skipped_target_alpha_to_mask")
    );
}

/// GCN ROUND_TRUNCATE of 32-bit exports into binary16 (LN's R16F/32_R
/// state, and every 16F target with 32_ABGR) and into the unsigned
/// 11/11/10-bit floats, with values whose truncation differs from
/// round-to-nearest. The attachment receives the truncated values exactly.
#[test]
#[ignore = "requires headless Vulkan; GCN ROUND_TRUNCATE of narrow float exports"]
fn narrow_float_exports_truncate_like_gcn_round_mode_1() {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    let r16f = Case {
        format: c::COLOR_16,
        number: n::NUMBER_FLOAT,
        col_format: e::SPI_SHADER_32_R,
        export: Export::Full(1),
        round_mode: true,
    };
    let rgba16f = Case {
        format: c::COLOR_16_16_16_16,
        col_format: e::SPI_SHADER_32_ABGR,
        export: Export::Full(15),
        ..r16f
    };
    let ufloat = Case {
        format: c::COLOR_10_11_11,
        ..rgba16f
    };
    let ufloat_values = [
        // 1 + 3 * 2^-8 -> 1; 3.3 -> 3.28125; 0.7 -> 0.6875 (5-bit B).
        [1.011_718_8, 3.3, 0.7, 0.0],
        // Overflow to the largest finite 11/10-bit values; 1e-5 = 10.49
        // denormal quanta of 2^-20; a negative value stores 0.
        [70000.0, 1.0e-5, -3.0, 0.0],
    ];
    for path in PATHS {
        for values in HALF_INEXACT {
            // LN: R16F, CB_COLOR0_INFO 0x40708, 32_R.
            let d = dump_values(r16f, values, &[(reg::CB_COLOR0_INFO, 0x0004_0708)]);
            let (pixels, bytes) = execute(&d, path, 1);
            assert_eq!(
                texel(&pixels, bytes, COVERED),
                half_bits(values[0]).to_le_bytes(),
                "{path:?} {values:?}"
            );
            let (pixels, bytes) = execute(&dump_values(rgba16f, values, &[]), path, 1);
            let want: Vec<u8> = values
                .into_iter()
                .flat_map(|v| half_bits(v).to_le_bytes())
                .collect();
            assert_eq!(texel(&pixels, bytes, COVERED), want, "{path:?} {values:?}");
            assert!(
                texel(&pixels, bytes, UNCOVERED).iter().all(|&b| b == 17),
                "{path:?}"
            );
        }
        for values in ufloat_values {
            for (col_format, export) in [
                (e::SPI_SHADER_32_ABGR, Export::Full(15)),
                (e::SPI_SHADER_FP16_ABGR, Export::Fp16),
            ] {
                let case = Case {
                    col_format,
                    export,
                    ..ufloat
                };
                let (pixels, bytes) = execute(&dump_values(case, values, &[]), path, 1);
                // v_cvt_pkrtz truncates to binary16 first; truncating that
                // again to 6/5 bits equals truncating the f32 directly.
                assert_eq!(
                    texel(&pixels, bytes, COVERED),
                    b10g11r11_bytes(values),
                    "{path:?} {case:?} {values:?}"
                );
            }
        }
    }
}

/// Narrow-float conversion needs ROUND_TRUNCATE (ROUND_BY_HALF has no
/// established tie rule). Unblended, the shader converts exactly; blended,
/// the host blend converts within one ulp (accepted gap, ADR-019 amendment
/// 2026-12-08), so blending needs ROUND_TRUNCATE even for packed exports.
#[test]
fn narrow_float_conversion_needs_round_truncate() {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    let blend = (reg::CB_BLEND0_CONTROL, 1 << 30 | 1 | 1 << 8);
    for format in [
        c::COLOR_16,
        c::COLOR_16_16,
        c::COLOR_16_16_16_16,
        c::COLOR_10_11_11,
    ] {
        for round_mode in [false, true] {
            let packed = Case {
                format,
                number: n::NUMBER_FLOAT,
                col_format: e::SPI_SHADER_FP16_ABGR,
                export: Export::Fp16,
                round_mode,
            };
            let full = Case {
                col_format: e::SPI_SHADER_32_ABGR,
                export: Export::Full(15),
                ..packed
            };
            // Packed halves need no conversion into a 16F target. Every
            // other narrow conversion (e.g. 1.000732421875: 0x3c00 truncated,
            // 0x3c01 rounded, host unspecified) is done by the shader for
            // ROUND_TRUNCATE only; ROUND_BY_HALF stays refused.
            let converts = format == c::COLOR_10_11_11;
            let want = |rounds: bool| {
                (rounds && !round_mode).then_some("skipped_CB_COLOR0_INFO_ROUND_MODE")
            };
            assert_eq!(refusal(packed, &[]), want(converts), "{packed:?}");
            assert_eq!(refusal(full, &[]), want(true), "{full:?}");
            // A blend result is converted after the shader, even for packed
            // exports: admitted with ROUND_TRUNCATE (host blend converts),
            // refused with ROUND_BY_HALF.
            for case in [packed, full] {
                assert_eq!(refusal(case, &[blend]), want(true), "{case:?}");
            }
        }
    }
}

#[test]
fn rgba16f_force_destination_alpha_is_refused_when_blending() {
    let case = cases()[10];
    let force = (reg::CB_COLOR0_ATTRIB, 8 | 1 << 17);
    // DST_ALPHA/ZERO: RGB=1 and stored destination alpha=0 must yield 1
    // with the override, not the 0 Vulkan would produce from stored alpha.
    for blend in [
        1 << 30 | 6,
        1 << 30 | 7,
        1 << 30 | 10,
        // Separate alpha factors must not bypass the refusal either.
        1 << 30 | 1 << 29 | 1 | 6 << 16,
    ] {
        assert_eq!(
            refusal(case, &[force, (reg::CB_BLEND0_CONTROL, blend)]),
            Some("skipped_CB_COLOR0_ATTRIB_FORCE_DST_ALPHA_1"),
            "blend={blend:#x}"
        );
    }
    // No blend and BLEND_BYPASS make the override immaterial.
    assert_eq!(refusal(case, &[force]), None);
    assert_eq!(
        refusal(
            case,
            &[
                force,
                (reg::CB_BLEND0_CONTROL, 1 << 30 | 6),
                (
                    reg::CB_COLOR0_INFO,
                    info(case.format, case.number, true) | 1 << 16
                ),
            ]
        ),
        None
    );
}

#[test]
fn effective_alpha_to_mask_is_refused_for_every_export() {
    // Start with 32_AR: carrying alpha used to bypass admission entirely.
    for case in std::iter::once(cases()[8]).chain(cases()) {
        for disable in [false, true] {
            for enabled in [false, true] {
                let extra = [
                    (DB_ALPHA_TO_MASK, 0xaa00 | u32::from(enabled)),
                    (reg::DB_SHADER_CONTROL, u32::from(disable) << 11),
                ];
                assert_eq!(
                    refusal(case, &extra),
                    if enabled && !disable {
                        Some("skipped_target_alpha_to_mask")
                    } else {
                        None
                    },
                    "{case:?} enabled={enabled} disable={disable}"
                );
            }
        }
    }
}

#[test]
fn unknown_alpha_to_mask_requires_the_shader_disable_override() {
    for case in cases() {
        for disable in [false, true] {
            let known = registers(case, &[(reg::DB_SHADER_CONTROL, u32::from(disable) << 11)]);
            let mut regs = opgpu_pm4::ShadowRegs::new();
            for window in opgpu_pm4::Window::ALL {
                for (r, v) in known.iter(window) {
                    if r != DB_ALPHA_TO_MASK {
                        regs.write(r, [v]).unwrap();
                    }
                }
            }
            assert_eq!(regs.get(DB_ALPHA_TO_MASK), None);
            let (packets, packet) = packets();
            assert_eq!(
                DrawEngine::state_refusal(&regs, &packets, packet),
                if disable {
                    None
                } else {
                    Some("skipped_target_alpha_to_mask")
                },
                "{case:?} disable={disable}"
            );
        }
    }
}

#[test]
fn rgba8_admission_keeps_its_existing_behavior() {
    use enums::{color_format as c, spi_shader_ex_format as e};
    for col_format in [e::SPI_SHADER_FP16_ABGR, e::SPI_SHADER_32_ABGR] {
        let case = Case {
            format: c::COLOR_8_8_8_8,
            number: 0,
            col_format,
            export: Export::Full(15),
            round_mode: false,
        };
        for swap in [0, 1] {
            assert_eq!(
                refusal(
                    case,
                    &[
                        (
                            reg::CB_COLOR0_INFO,
                            info(case.format, 0, false) | swap << 11
                        ),
                        (DB_ALPHA_TO_MASK, 1),
                        (reg::CB_COLOR0_ATTRIB, 8 | 1 << 17),
                        (reg::CB_BLEND0_CONTROL, 1 << 30 | 6),
                    ]
                ),
                None
            );
        }
        assert_eq!(
            refusal(
                Case {
                    round_mode: true,
                    ..case
                },
                &[]
            ),
            Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
        );
    }
}

#[test]
fn review1_refusals_preserve_target_bytes_and_completion() {
    use enums::spi_shader_ex_format as e;
    // ROUND_BY_HALF: 32-bit exports into a half target are refused.
    let half = Case {
        col_format: e::SPI_SHADER_32_ABGR,
        export: Export::Full(15),
        round_mode: false,
        ..cases()[3]
    };
    let forced = [
        (reg::CB_COLOR0_ATTRIB, 8 | 1 << 17),
        (reg::CB_BLEND0_CONTROL, 1 << 30 | 6),
    ];
    let masked = [(DB_ALPHA_TO_MASK, 1)];
    for (case, extra, reason) in [
        (half, &[][..], "skipped_CB_COLOR0_INFO_ROUND_MODE"),
        (
            cases()[10],
            &forced[..],
            "skipped_CB_COLOR0_ATTRIB_FORCE_DST_ALPHA_1",
        ),
        (cases()[8], &masked[..], "skipped_target_alpha_to_mask"),
    ] {
        for (mode, cpu_tiling) in PATHS {
            let mut runtime = Runtime::default();
            let mut engine = DrawEngine::default();
            engine.mode = mode;
            engine.cpu_tiling = cpu_tiling;
            runtime.lane.draws = Some(engine);
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump(case, extra)
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert_eq!(
                (summaries[0].executed_draws, summaries[0].skipped_draws),
                (0, 1)
            );
            assert_eq!(
                runtime.lane.draws.as_ref().unwrap().refusals.get(reason),
                Some(&1)
            );
            assert!(matches!(
                out.events.as_slice(),
                [
                    Event::Label { value: 0x1234, .. },
                    Event::SubmitComplete { .. }
                ]
            ));
            let mut bytes = vec![0; TARGET_BYTES];
            runtime
                .device
                .mappings
                .read(&pages, fixture::CTX, fixture::TARGET, &mut bytes)
                .unwrap();
            assert!(
                bytes.iter().all(|&b| b == 17),
                "{reason} {mode:?} cpu_tiling={cpu_tiling}"
            );
        }
    }
}

#[test]
fn batch_formats_and_export_formats_are_admitted() {
    for case in cases() {
        assert_eq!(refusal(case, &[]), None, "{case:?}");
    }
}

#[test]
fn colour_target_refusals_are_named() {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    let r8 = cases()[0];
    let r8_full = cases()[2];
    let r16f = cases()[3];
    let r32f_r = cases()[7];
    // Formats without a Vulkan layout and unadmitted number types stay
    // refused (11_11_10 and 10_10_10_2 put R in the high bits).
    for (format, number) in [
        (c::COLOR_11_11_10, n::NUMBER_FLOAT),
        (c::COLOR_10_10_10_2, n::NUMBER_UNORM),
        (c::COLOR_10_11_11, n::NUMBER_UNORM),
        (c::COLOR_2_10_10_10, n::NUMBER_FLOAT),
        (c::COLOR_32_32, n::NUMBER_UNORM),
        (c::COLOR_32_32_32_32, n::NUMBER_UINT),
        (c::COLOR_16_16, n::NUMBER_SNORM),
        (c::COLOR_16, n::NUMBER_UNORM),
        (c::COLOR_8, n::NUMBER_SRGB),
    ] {
        let case = Case {
            format,
            number,
            ..r8_full
        };
        // The coarse key is split into named sub-reasons that keep it as a
        // prefix (S35 MRT targets).
        let want = if number == n::NUMBER_SRGB {
            "skipped_target_format_or_blend_srgb"
        } else if matches!(format, c::COLOR_11_11_10 | c::COLOR_10_10_10_2) {
            "skipped_target_format_or_blend_format"
        } else {
            "skipped_target_format_or_blend_number_type"
        };
        assert_eq!(refusal(case, &[]), Some(want), "{case:?}");
    }
    // A non-STD swap on a new format.
    assert_eq!(
        refusal(
            r8_full,
            &[(reg::CB_COLOR0_INFO, info(c::COLOR_8, 0, false) | 1 << 11)]
        ),
        Some("skipped_target_format_or_blend_comp_swap")
    );
    // sRGB on a format other than 8_8_8_8 (accepted gap covers only RGBA8).
    assert_eq!(
        refusal(
            r8_full,
            &[(reg::CB_COLOR0_INFO, info(c::COLOR_8, 6, false))]
        ),
        Some("skipped_target_format_or_blend_srgb")
    );
    // CB_COLOR_CONTROL other than CB_NORMAL + ROP3 COPY on a single target.
    for (control, reason) in [
        (0x00cc_0018, "skipped_target_format_or_blend_degamma"),
        (0x0066_0010, "skipped_target_format_or_blend_rop3"),
    ] {
        assert_eq!(
            refusal(r8_full, &[(reg::CB_COLOR_CONTROL, control)]),
            Some(reason),
            "{control:#x}"
        );
    }
    // Export formats the target cannot take.
    for (case, col) in [
        (r8_full, e::SPI_SHADER_UNORM16_ABGR),
        (r8_full, e::SPI_SHADER_32_GR),
        (r16f, e::SPI_SHADER_32_GR),
        (r16f, e::SPI_SHADER_SNORM16_ABGR),
        (r32f_r, e::SPI_SHADER_FP16_ABGR),
    ] {
        assert_eq!(
            refusal(case, &[(reg::SPI_SHADER_COL_FORMAT, col)]),
            Some("skipped_target_export_format"),
            "{case:?} col={col:#x}"
        );
    }
    // An export format for unbound slot 1 is an MRT draw whose mrt1 export
    // has no attachment (tests/mrt.rs).
    assert_eq!(
        refusal(
            r32f_r,
            &[(reg::SPI_SHADER_COL_FORMAT, 0x10 | e::SPI_SHADER_32_R)]
        ),
        None
    );
    // ROUND_TRUNCATE stays refused on UNORM; packed unblended FP16 needs no rounding.
    assert_eq!(
        refusal(r8_full, &[(reg::CB_COLOR0_INFO, info(c::COLOR_8, 0, true))]),
        Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
    );
    assert_eq!(refusal(r16f, &[]), None);
    // Effective alpha-to-mask is refused with and without exported alpha.
    assert_eq!(
        refusal(r32f_r, &[(DB_ALPHA_TO_MASK, 1)]),
        Some("skipped_target_alpha_to_mask")
    );
    assert_eq!(
        refusal(cases()[8], &[(DB_ALPHA_TO_MASK, 1)]),
        Some("skipped_target_alpha_to_mask")
    );
    // Blending: BLEND_CLAMP must match Vulkan's fixed-point/float clamping.
    let enable = 1 << 30;
    let one_one = enable | 1 | 1 << 8;
    assert_eq!(refusal(r8, &[(reg::CB_BLEND0_CONTROL, one_one)]), None);
    assert_eq!(
        refusal(
            r8,
            &[
                (reg::CB_BLEND0_CONTROL, one_one),
                (reg::CB_COLOR0_INFO, info(c::COLOR_8, 0, false) & !(1 << 15)),
            ]
        ),
        Some("skipped_CB_COLOR0_INFO_BLEND_CLAMP")
    );
    assert_eq!(
        refusal(
            cases()[9],
            &[
                (reg::CB_BLEND0_CONTROL, one_one),
                (reg::CB_COLOR0_INFO, info(c::COLOR_32, 7, true) | 1 << 15),
            ]
        ),
        Some("skipped_CB_COLOR0_INFO_BLEND_CLAMP")
    );
    // UNORM16 exports do not blend (Mesa switches to 32-bit exports).
    assert_eq!(
        refusal(cases()[5], &[(reg::CB_BLEND0_CONTROL, one_one)]),
        Some("skipped_target_export_blend")
    );
    assert_eq!(
        refusal(cases()[4], &[(reg::CB_BLEND0_CONTROL, one_one)]),
        None
    );
    // SRC_ALPHA / ONE_MINUS_SRC_ALPHA without an exported alpha.
    let src_alpha = enable | 4 | 5 << 8;
    assert_eq!(
        refusal(r32f_r, &[(reg::CB_BLEND0_CONTROL, src_alpha)]),
        Some("skipped_target_export_source_alpha")
    );
    assert_eq!(
        refusal(cases()[9], &[(reg::CB_BLEND0_CONTROL, src_alpha)]),
        None
    );
    // DST_ALPHA on a target without alpha needs FORCE_DST_ALPHA_1.
    let dst_alpha = enable | 6 | 7 << 8;
    assert_eq!(
        refusal(r8_full, &[(reg::CB_BLEND0_CONTROL, dst_alpha)]),
        Some("skipped_target_destination_alpha")
    );
    assert_eq!(
        refusal(
            r8_full,
            &[
                (reg::CB_BLEND0_CONTROL, dst_alpha),
                (reg::CB_COLOR0_ATTRIB, 8 | 1 << 17),
            ]
        ),
        None
    );
    // Half-target blending needs ROUND_TRUNCATE (the host blend converts
    // within one ulp, accepted gap); ROUND_BY_HALF stays refused.
    assert_eq!(
        refusal(cases()[10], &[(reg::CB_BLEND0_CONTROL, dst_alpha)]),
        None
    );
    assert_eq!(
        refusal(
            Case {
                round_mode: false,
                ..cases()[10]
            },
            &[(reg::CB_BLEND0_CONTROL, dst_alpha)]
        ),
        Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
    );
}

#[test]
#[ignore = "requires headless Vulkan; per-format authored sentinels through every admitted export format"]
fn batch_formats_render_exact_sentinels() {
    for path in PATHS {
        for case in cases() {
            let (pixels, bytes) = execute(&dump(case, &[]), path, 1);
            assert_eq!(bytes, expected(case).len(), "{case:?}");
            assert_eq!(
                texel(&pixels, bytes, COVERED),
                expected(case),
                "{path:?} {case:?}"
            );
            assert!(
                texel(&pixels, bytes, UNCOVERED).iter().all(|&b| b == 17),
                "{path:?} {case:?} uncovered texel changed"
            );
            // Outside the triangle every texel keeps its original bytes.
            let changed = (0..64 * 64)
                .filter(|i| pixels[i * bytes..(i + 1) * bytes].iter().any(|&b| b != 17))
                .count();
            assert!(
                changed > 0 && changed < 64 * 64,
                "{path:?} {case:?} changed={changed}"
            );
        }
    }
}

/// ONE/ONE blending against an authored uniform guest texel: LOAD of typed
/// texels, R32 float blending without clamp (HDR sums), UNORM clamping at 1.
/// Narrow-float blending is not exact (the host blend converts within one
/// ulp): `little_nightmares_rgba16f_blends_within_one_ulp`.
#[test]
#[ignore = "requires headless Vulkan; typed LOAD and blend per format"]
fn batch_formats_blend_with_loaded_texels() {
    use enums::{color_format as c, spi_shader_ex_format as e};
    let enable_one_one = 1 << 30 | 1 | 1 << 8;
    for path in PATHS {
        for case in cases()
            .into_iter()
            .filter(|c| c.col_format == e::SPI_SHADER_32_ABGR && !narrow(c))
        {
            // Base texel: UNORM channels 64 (R8) or 16384 (RG16); floats 1.5.
            let floats =
                |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|v| v.to_le_bytes()).collect() };
            let (base, want): (Vec<u8>, Vec<u8>) = match case.format {
                c::COLOR_8 => (vec![64], vec![128]),
                // 256/1023 + (0.25, 0.75, 0.125): 511.75, saturated, 383.875;
                // 1/3 + 0.4 = 2.2 at 2 bits.
                c::COLOR_2_10_10_10 => (
                    a2b10g10r10([256, 256, 256, 1]),
                    a2b10g10r10([512, 1023, 384, 2]),
                ),
                c::COLOR_32_32 => (floats(&[1.5, 1.5]), floats(&[4.75, 0.])),
                c::COLOR_32_32_32_32 => (floats(&[1.5; 4]), floats(&[4.75, 0., 1001.5, 2.125])),
                c::COLOR_16_16 => (
                    [16384u16, 16384]
                        .into_iter()
                        .flat_map(u16::to_le_bytes)
                        .collect(),
                    // 16384 + 16383.75 rounds to 32768; G saturates.
                    [32768u16, 65535]
                        .into_iter()
                        .flat_map(u16::to_le_bytes)
                        .collect(),
                ),
                c::COLOR_32 => (
                    1.5f32.to_le_bytes().to_vec(),
                    4.75f32.to_le_bytes().to_vec(),
                ),
                _ => unreachable!(),
            };
            let mut d = dump(case, &[(reg::CB_BLEND0_CONTROL, enable_one_one)]);
            // A uniform texel is layout independent: the tiled image is the
            // same repeated element.
            for chunk in page_mut(&mut d, 2).chunks_exact_mut(base.len()) {
                chunk.copy_from_slice(&base);
            }
            let (pixels, bytes) = execute(&d, path, 1);
            assert_eq!(texel(&pixels, bytes, COVERED), want, "{path:?} {case:?}");
            assert_eq!(texel(&pixels, bytes, UNCOVERED), base, "{path:?} {case:?}");
        }
    }
}

/// The same guest bytes drawn as R32 FLOAT, then reinterpreted as R16G16
/// UNORM and blended (ONE/ONE) in the same submit. The second target must
/// reload the first target's published bits, never reuse its typed image.
#[test]
#[ignore = "requires headless Vulkan; format-alias reload between two draws"]
fn format_alias_reload_reads_published_bits() {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    let first = Case {
        format: c::COLOR_32,
        number: n::NUMBER_FLOAT,
        col_format: e::SPI_SHADER_32_R,
        export: Export::Full(3),
        round_mode: false,
    };
    for path in PATHS {
        // The R32 FLOAT draw uses the UNORM sentinels: R = 0.25 = 0x3e800000.
        let mut d = dump(first, &[]);
        let values: Vec<u8> = ps(UNORM_SENTINELS, Export::Full(3))
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        page_mut(&mut d, 0)[256..256 + values.len()].copy_from_slice(&values);
        edit_ib(&mut d, |words| {
            let draw = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            let mut second = Vec::new();
            for (r, v) in [
                (
                    reg::CB_COLOR0_INFO,
                    info(c::COLOR_16_16, n::NUMBER_UNORM, false),
                ),
                (reg::SPI_SHADER_COL_FORMAT, e::SPI_SHADER_32_GR),
                (reg::CB_SHADER_MASK, 3),
                (reg::CB_BLEND0_CONTROL, 1 << 30 | 1 | 1 << 8),
            ] {
                second.extend([pkt3(opcode::SET_CONTEXT_REG, 1, false), r - 0xa000, v]);
            }
            second.extend_from_slice(&words[draw..draw + 3]);
            words.splice(draw + 3..draw + 3, second);
        });
        let (pixels, bytes) = execute(&d, path, 2);
        assert_eq!(bytes, 4);
        // dst R16 = 0x0000, G16 = 0x3e80 (16000); + (0.25, 0.75) * 65535.
        let want: Vec<u8> = [16384u16, 65151]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(texel(&pixels, bytes, COVERED), want, "{path:?}");
        assert_eq!(texel(&pixels, bytes, UNCOVERED), [17; 4], "{path:?}");
    }
}

fn edit_ib(dump: &mut Dump, edit: impl FnOnce(&mut Vec<u32>)) {
    let Some(Record::Message(message)) = dump.records.pop() else {
        panic!("submit");
    };
    let (
        _,
        opgpu_vhost::proto::Message::Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            packets,
        },
    ) = opgpu_vhost::proto::Message::parse(&message)
        .unwrap()
        .unwrap()
    else {
        panic!("submit");
    };
    let ib = &packets[0];
    let mut words: Vec<_> = page_mut(dump, 1)[..ib.dwords as usize * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    edit(&mut words);
    let bytes = opgpu_pm4::words::to_bytes(&words);
    page_mut(dump, 1)[..bytes.len()].copy_from_slice(&bytes);
    dump.records.push(Record::Message(dump::submit_message(
        &Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            flags: 0,
            ibs: vec![Ib {
                va: ib.va,
                dwords: words.len() as u32,
                kind: ib.kind,
            }],
        },
        3,
    )));
}

fn rgba16f() -> Case {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    // Mesa's RGBA16F programming: FP16_ABGR exports, ROUND_MODE=1.
    Case {
        format: c::COLOR_16_16_16_16,
        number: n::NUMBER_FLOAT,
        col_format: e::SPI_SHADER_FP16_ABGR,
        export: Export::Fp16,
        round_mode: true,
    }
}

fn rgba32f() -> Case {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    Case {
        format: c::COLOR_32_32_32_32,
        number: n::NUMBER_FLOAT,
        col_format: e::SPI_SHADER_32_ABGR,
        export: Export::Full(15),
        round_mode: true,
    }
}

/// Little Nightmares blend controls, decoded against CB_BLEND0_CONTROL
/// (gfx7.json): ENABLE (30), SEPARATE_ALPHA_BLEND (29), COLOR_SRCBLEND
/// [4:0], COLOR_DESTBLEND [12:8], ALPHA_SRCBLEND [20:16], ALPHA_DESTBLEND
/// [28:24], ADD everywhere:
/// - 0x60060008: colour DST_COLOR/ZERO, alpha DST_ALPHA/ZERO (modulate);
/// - 0x61010101: colour ONE/ONE, alpha ONE/ONE (additive);
/// - 0x60010101: colour ONE/ONE, alpha ONE/ZERO.
const LN_BLENDS: [(u32, [f32; 4]); 3] = [
    // (3.25, -1.5, 1000, 0.625) * 1.5.
    (0x6006_0008, [4.875, -2.25, 1500.0, 0.9375]),
    (0x6101_0101, [4.75, 0.0, 1001.5, 2.125]),
    (0x6001_0101, [4.75, 0.0, 1001.5, 0.625]),
];

/// The title uses these blends on RGBA16F with ROUND_TRUNCATE: admitted
/// with the accepted one-ulp gap of the host blend's final conversion
/// (owner decision 2026-12-08, option A), for packed and 32-bit exports.
/// ROUND_BY_HALF stays refused. The same controls are admitted on a 32-bit
/// float target. The RGB write mask needs no rounding.
#[test]
fn little_nightmares_blends_and_write_mask_are_admitted() {
    use enums::spi_shader_ex_format as e;
    let full = Case {
        col_format: e::SPI_SHADER_32_ABGR,
        export: Export::Full(15),
        ..rgba16f()
    };
    for (blend, _) in LN_BLENDS {
        for case in [rgba16f(), full] {
            let control = (reg::CB_BLEND0_CONTROL, blend);
            assert_eq!(refusal(case, &[control]), None, "{blend:#x} {case:?}");
            let by_half = Case {
                round_mode: false,
                ..case
            };
            assert_eq!(
                refusal(by_half, &[control]),
                Some("skipped_CB_COLOR0_INFO_ROUND_MODE"),
                "{blend:#x} {case:?}"
            );
        }
        assert_eq!(
            refusal(rgba32f(), &[(reg::CB_BLEND0_CONTROL, blend)]),
            None,
            "{blend:#x}"
        );
    }
    assert_eq!(refusal(rgba16f(), &[(reg::CB_TARGET_MASK, 7)]), None);
}

#[test]
#[ignore = "requires headless Vulkan; Little Nightmares blend controls against loaded texels"]
fn little_nightmares_blends_render_exact_values() {
    let base: Vec<u8> = [1.5f32; 4].into_iter().flat_map(f32::to_le_bytes).collect();
    for path in PATHS {
        for (blend, want) in LN_BLENDS {
            let mut d = dump(rgba32f(), &[(reg::CB_BLEND0_CONTROL, blend)]);
            for chunk in page_mut(&mut d, 2).chunks_exact_mut(base.len()) {
                chunk.copy_from_slice(&base);
            }
            let (pixels, bytes) = execute(&d, path, 1);
            let want: Vec<u8> = want.into_iter().flat_map(f32::to_le_bytes).collect();
            assert_eq!(texel(&pixels, bytes, COVERED), want, "{path:?} {blend:#x}");
            assert_eq!(
                texel(&pixels, bytes, UNCOVERED),
                base,
                "{path:?} {blend:#x}"
            );
        }
    }
}

/// Binary16 bits as f32 (every binary16 value is exact in f32).
fn half_value(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (exp, m) = (i32::from((h >> 10) & 31), f32::from(h & 0x3ff));
    sign * match exp {
        0 => m * 2f32.powi(-24),
        31 if m == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + m / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// Distance in binary16 encodings (adjacent finite values are 1 apart;
/// +0 and -0 coincide).
fn half_ulps(a: u16, b: u16) -> u32 {
    let ordered = |h: u16| {
        let m = i32::from(h & 0x7fff);
        if h & 0x8000 != 0 {
            -m
        } else {
            m
        }
    };
    ordered(a).abs_diff(ordered(b))
}

/// GCN reference of an LN blend control: the f32 blend of the (unrounded
/// 32-bit, or v_cvt_pkrtz-truncated FP16) source with the stored
/// destination, then ROUND_TRUNCATE to binary16.
fn ln_reference(blend: u32, src: [f32; 4], dst: [f32; 4]) -> [u16; 4] {
    let [r, g, b, a] = match blend {
        // DST_COLOR/ZERO, alpha DST_ALPHA/ZERO.
        0x6006_0008 => [0, 1, 2, 3].map(|i| src[i] * dst[i]),
        // ONE/ONE, alpha ONE/ONE.
        0x6101_0101 => [0, 1, 2, 3].map(|i| src[i] + dst[i]),
        // ONE/ONE, alpha ONE/ZERO.
        0x6001_0101 => [src[0] + dst[0], src[1] + dst[1], src[2] + dst[2], src[3]],
        _ => unreachable!(),
    };
    [r, g, b, a].map(half_bits)
}

/// Little Nightmares' three RGBA16F blend controls with ROUND_TRUNCATE,
/// through packed FP16 and 32-bit exports, with inexact sources against an
/// inexact stored destination. The host blend performs the final binary16
/// conversion, which Vulkan leaves undefined: every channel must lie within
/// one binary16 ulp of GCN's f32 blend followed by truncation (accepted
/// gap, ADR-019 amendment 2026-12-08). Uncovered texels keep their bytes.
#[test]
#[ignore = "requires headless Vulkan; Little Nightmares RGBA16F blends within one ulp"]
fn little_nightmares_rgba16f_blends_within_one_ulp() {
    use enums::spi_shader_ex_format as e;
    // Stored destination: 1.5, 0.30004883 (0x34cd), -2, 0.70019531 (0x399a).
    let dst_bits: [u16; 4] = [0x3e00, 0x34cd, 0xc000, 0x399a];
    let dst = dst_bits.map(half_value);
    let base: Vec<u8> = dst_bits.into_iter().flat_map(u16::to_le_bytes).collect();
    let sources = [
        // 1 + 3 * 2^-12 (truncates to 1, nearest 1 + 2^-10); 0.1; 3.3; 0.7.
        [1.000_732_421_875, 0.1, 3.3, 0.7],
        [-0.1, 1000.1, 3.0e-6, 0.333],
        [-1.4999, 0.7, 2.000_976_6, 1.000_1],
    ];
    let full = Case {
        col_format: e::SPI_SHADER_32_ABGR,
        export: Export::Full(15),
        ..rgba16f()
    };
    let (mut exact, mut off) = (0, 0);
    for path in PATHS {
        for (blend, _) in LN_BLENDS {
            for case in [rgba16f(), full] {
                for values in sources {
                    // FP16_ABGR: v_cvt_pkrtz truncates the source in the shader.
                    let src = match case.export {
                        Export::Fp16 => values.map(|v| half_value(half_bits(v))),
                        _ => values,
                    };
                    let want = ln_reference(blend, src, dst);
                    let mut d = dump_values(case, values, &[(reg::CB_BLEND0_CONTROL, blend)]);
                    for chunk in page_mut(&mut d, 2).chunks_exact_mut(base.len()) {
                        chunk.copy_from_slice(&base);
                    }
                    let (pixels, bytes) = execute(&d, path, 1);
                    let got: Vec<u16> = texel(&pixels, bytes, COVERED)
                        .chunks_exact(2)
                        .map(|b| u16::from_le_bytes([b[0], b[1]]))
                        .collect();
                    for (i, (&g, w)) in got.iter().zip(want).enumerate() {
                        let ulps = half_ulps(g, w);
                        assert!(
                            ulps <= 1,
                            "{path:?} {blend:#x} {case:?} {values:?} channel {i}: \
                             got {g:#06x} want {w:#06x} ({ulps} ulps)"
                        );
                        if ulps == 0 {
                            exact += 1;
                        } else {
                            off += 1;
                        }
                    }
                    assert_eq!(texel(&pixels, bytes, UNCOVERED), base, "{path:?}");
                }
            }
        }
    }
    eprintln!("LN RGBA16F blends: {exact} channels exact, {off} one ulp off");
}

/// CB_TARGET_MASK = 7 writes R, G and B; the loaded alpha stays.
#[test]
#[ignore = "requires headless Vulkan; RGB-only colour write mask"]
fn rgb_write_mask_keeps_loaded_alpha() {
    for path in PATHS {
        let (pixels, bytes) = execute(&dump(rgba16f(), &[(reg::CB_TARGET_MASK, 7)]), path, 1);
        let mut want = expected(rgba16f());
        want[6..8].copy_from_slice(&[17, 17]);
        assert_eq!(texel(&pixels, bytes, COVERED), want, "{path:?}");
        assert_eq!(texel(&pixels, bytes, UNCOVERED), [17; 8], "{path:?}");
    }
}

/// sRGB RGBA8 single target, Mesa's programming: FP16_ABGR exports.
fn srgb8(swap: u32) -> (Case, [(u32, u32); 1]) {
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};
    (
        Case {
            format: c::COLOR_8_8_8_8,
            number: n::NUMBER_SRGB,
            col_format: e::SPI_SHADER_FP16_ABGR,
            export: Export::Fp16,
            round_mode: false,
        },
        [(
            reg::CB_COLOR0_INFO,
            info(c::COLOR_8_8_8_8, n::NUMBER_SRGB, false) | swap << 11,
        )],
    )
}

/// Accepted gap (ADR-019 amendment 2026-12-09): unblended sRGB RGBA8 single
/// targets are admitted with either swap, also with 32-bit exports; blending
/// stays a named refusal, and so do ROUND_MODE=1 and the reversed swaps.
#[test]
fn srgb_single_targets_are_admitted_unblended() {
    use enums::spi_shader_ex_format as e;
    for swap in [0, 1] {
        let (case, info) = srgb8(swap);
        assert_eq!(refusal(case, &info), None, "swap {swap}");
        let full = Case {
            col_format: e::SPI_SHADER_32_ABGR,
            export: Export::Full(15),
            ..case
        };
        assert_eq!(refusal(full, &info), None, "swap {swap} 32_ABGR");
        let mut blended = info.to_vec();
        blended.push((reg::CB_BLEND0_CONTROL, 1 << 30 | 1 | 1 << 8));
        assert_eq!(
            refusal(case, &blended),
            Some("skipped_target_format_or_blend_srgb_blend"),
            "swap {swap}"
        );
        assert_eq!(
            refusal(case, &[(reg::CB_COLOR0_INFO, info[0].1 | 1 << 18)]),
            Some("skipped_CB_COLOR0_INFO_ROUND_MODE")
        );
    }
    for swap in [2, 3] {
        let (case, info) = srgb8(swap);
        assert_eq!(
            refusal(case, &info),
            Some("skipped_target_format_or_blend_comp_swap")
        );
    }
}

/// IEC 61966-2-1 linear-to-sRGB encode in f64, as an 8-bit code.
fn srgb_code(linear: f64) -> u8 {
    let l = linear.clamp(0.0, 1.0);
    let e = if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (e * 255.0).round() as u8
}

/// A first draw through one number type (sRGB or UNORM) of RGBA8, then a
/// second draw on the same bytes through the other that writes only alpha
/// (CB_TARGET_MASK=8). The second draw must reload the first draw's
/// published raw bytes and publish them unchanged: R, G, B equal what the
/// first draw alone stores, on every path, never decoded or re-encoded.
/// A single sRGB draw with an alpha-only mask likewise keeps the loaded R,
/// G, B bytes (17), and the sRGB codes are within one of the reference.
#[test]
#[ignore = "requires headless Vulkan; sRGB/UNORM alias reloads keep raw bytes"]
fn srgb_and_unorm_aliases_keep_raw_bytes() {
    use enums::{color_format as c, surface_number as n};
    // FP16-exact, no 8-bit rounding ties in either encoding.
    let values = [0.25f32, 0.75, 0.125, 0.375];
    let alpha = (0.375f32 * 255.0).round() as u8;
    let code: Vec<u8> = ps(values, Export::Fp16)
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    for path in PATHS {
        for swap in [0u32, 1] {
            let (case, srgb_info) = srgb8(swap);
            let srgb_info = srgb_info[0].1;
            let unorm_info = info(c::COLOR_8_8_8_8, n::NUMBER_UNORM, false) | swap << 11;
            // Memory position of R, G, B, A.
            let at = |i: usize| if swap == 0 { i } else { [2, 1, 0, 3][i] };
            for (first, second) in [(srgb_info, unorm_info), (unorm_info, srgb_info)] {
                let base = |second_draw: bool| {
                    let mut d = dump(case, &[(reg::CB_COLOR0_INFO, first)]);
                    page_mut(&mut d, 0)[256..256 + code.len()].copy_from_slice(&code);
                    if second_draw {
                        edit_ib(&mut d, |words| {
                            let draw = words
                                .iter()
                                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                                .unwrap();
                            let mut extra = Vec::new();
                            for (r, v) in [(reg::CB_COLOR0_INFO, second), (reg::CB_TARGET_MASK, 8)]
                            {
                                extra.extend([
                                    pkt3(opcode::SET_CONTEXT_REG, 1, false),
                                    r - 0xa000,
                                    v,
                                ]);
                            }
                            extra.extend_from_slice(&words[draw..draw + 3]);
                            words.splice(draw + 3..draw + 3, extra);
                        });
                    }
                    d
                };
                let (one, bytes) = execute(&base(false), path, 1);
                let (two, _) = execute(&base(true), path, 2);
                let alone = texel(&one, bytes, COVERED).to_vec();
                for i in 0..3 {
                    let want = if first == srgb_info {
                        srgb_code(f64::from(values[i]))
                    } else {
                        (values[i] * 255.0).round() as u8
                    };
                    assert!(
                        alone[at(i)].abs_diff(want) <= u8::from(first == srgb_info),
                        "{path:?} swap={swap} component {i}: {alone:?}"
                    );
                }
                assert_eq!(alone[at(3)], alpha, "{path:?} swap={swap}");
                assert_eq!(
                    texel(&two, bytes, COVERED),
                    alone,
                    "{path:?} swap={swap} first={first:#x}: second draw changed R, G, B"
                );
                assert_eq!(texel(&two, bytes, UNCOVERED), [17; 4], "{path:?}");
            }
            // One sRGB draw, alpha only: R, G, B keep the loaded 17s.
            let mut d = dump(
                case,
                &[(reg::CB_COLOR0_INFO, srgb_info), (reg::CB_TARGET_MASK, 8)],
            );
            page_mut(&mut d, 0)[256..256 + code.len()].copy_from_slice(&code);
            let (pixels, bytes) = execute(&d, path, 1);
            let mut want = [17u8; 4];
            want[at(3)] = alpha;
            assert_eq!(
                texel(&pixels, bytes, COVERED),
                want,
                "{path:?} swap={swap} alpha-only sRGB draw"
            );
        }
    }
}
