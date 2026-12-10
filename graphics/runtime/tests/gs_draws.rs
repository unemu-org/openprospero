// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Legacy geometry-shader draws (S35 batch 15) on the host Vulkan device: authored
//! gfx701 ES, GS and VS copy shaders (`support/gs/draw_*.s`) against the same triangles
//! drawn by a plain VS. The fixed-function state is `support/draw_fixture.rs`'s 64x64
//! RGBA8 target with a constant-colour PS. No private captures or title bytes.
use opgpu_drawstate::{
    regs::reg,
    state::{self, DrawKind, DrawPacket, Missing, PacketState},
};
use opgpu_pm4::{header::pkt3, opcode, words::to_bytes, ShadowRegs, Window};
use opgpu_runtime::{
    dump::{self, Dump, Record},
    *,
};

const CTX: u32 = 2;
const CODE: u64 = 0x1_0000_4000;
const ES: u64 = CODE;
const GS: u64 = CODE + 0x400;
const VS: u64 = CODE + 0x800;
const PS: u64 = CODE + 0xc00;
const IB: u64 = 0x1_0000_8000;
const DATA: u64 = 0x1_0001_0000;
const TABLE: u64 = DATA;
const VB: u64 = DATA + 0x100;
const REF_VB: u64 = DATA + 0x2000;
const TARGET: u64 = 0x1_0002_0000;
const ESGS: u64 = 0x1_0008_0000;
const GSVS: u64 = 0x1_0008_4000;
const PAGE: usize = 16384;

fn words(f: fn() -> Vec<u32>) -> Vec<u8> {
    to_bytes(&f())
}
fn draw_es() -> Vec<u32> {
    include!("support/gs/draw_es.inc")
}
fn draw_gs_quad() -> Vec<u32> {
    include!("support/gs/draw_gs_quad.inc")
}
fn draw_gs_tri() -> Vec<u32> {
    include!("support/gs/draw_gs_tri.inc")
}
fn draw_copy_quad() -> Vec<u32> {
    include!("support/gs/draw_copy_quad.inc")
}
fn draw_copy_tri() -> Vec<u32> {
    include!("support/gs/draw_copy_tri.inc")
}
fn draw_ref_vs() -> Vec<u32> {
    include!("support/gs/draw_ref_vs.inc")
}
fn draw_ref_vs_pos1() -> Vec<u32> {
    include!("support/gs/draw_ref_vs_pos1.inc")
}
/// mov v0,.5; mov v1,1; mov v2,0; mov v3,1; exp mrt0; end (`draw_fixture.rs`).
const PS_CODE: [u32; 7] = [
    0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
];

/// A V#: base, stride, swizzle, records and word 3 (`0x24fac`: XYZW, FLOAT, 32 bits).
fn vsharp(va: u64, stride: u32, swizzle: bool, records: u32, word3: u32) -> [u32; 4] {
    [
        va as u32,
        (va >> 32) as u32 | stride << 16 | u32::from(swizzle) << 31,
        records,
        word3,
    ]
}

/// A legacy GS pipeline: GS code, copy shader, VGT_GS_MAX_VERT_OUT, input primitive.
struct Pipeline {
    gs: fn() -> Vec<u32>,
    copy: fn() -> Vec<u32>,
    max_vert: u32,
}

/// One draw of `count` vertices of primitive `prim` from `vertices` through `pipeline`,
/// or, with `None`, the reference VS drawing `reference` as a triangle list.
fn scene(
    pipeline: Option<&Pipeline>,
    prim: u32,
    vertices: &[[f32; 4]],
    reference: &[[f32; 4]],
) -> Dump {
    scene_with(pipeline, prim, vertices, reference, &[], draw_ref_vs)
}

/// [`scene`] with `tweak` register writes after the authored state and `reference_vs`
/// as the plain VS.
fn scene_with(
    pipeline: Option<&Pipeline>,
    prim: u32,
    vertices: &[[f32; 4]],
    reference: &[[f32; 4]],
    tweak: &[(u32, u32)],
    reference_vs: fn() -> Vec<u32>,
) -> Dump {
    scene_sized(
        pipeline,
        prim,
        vertices,
        reference,
        tweak,
        reference_vs,
        PAGE,
    )
}

/// [`scene_with`] with `target_bytes` of target memory (up to 384 KiB) at `TARGET`.
fn scene_sized(
    pipeline: Option<&Pipeline>,
    prim: u32,
    vertices: &[[f32; 4]],
    reference: &[[f32; 4]],
    tweak: &[(u32, u32)],
    reference_vs: fn() -> Vec<u32>,
    target_bytes: usize,
) -> Dump {
    scene_ps(
        pipeline,
        prim,
        vertices,
        reference,
        tweak,
        reference_vs,
        target_bytes,
        &PS_CODE,
    )
}

/// [`scene_sized`] with the pixel shader `ps`.
#[allow(clippy::too_many_arguments)]
fn scene_ps(
    pipeline: Option<&Pipeline>,
    prim: u32,
    vertices: &[[f32; 4]],
    reference: &[[f32; 4]],
    tweak: &[(u32, u32)],
    reference_vs: fn() -> Vec<u32>,
    target_bytes: usize,
    ps: &[u32],
) -> Dump {
    let mut code = vec![0; PAGE];
    let mut put = |va: u64, bytes: Vec<u8>| {
        let at = (va - CODE) as usize;
        code[at..at + bytes.len()].copy_from_slice(&bytes);
    };
    put(ES, words(draw_es));
    put(PS, to_bytes(ps));
    let (vs, count) = match pipeline {
        Some(p) => {
            put(GS, words(p.gs));
            put(VS, words(p.copy));
            (VS, vertices.len() as u32)
        }
        None => {
            put(VS, words(reference_vs));
            (VS, reference.len() as u32)
        }
    };
    let max_vert = pipeline.map_or(1, |p| p.max_vert);
    let itemsize = 4 * max_vert;
    let mut table = Vec::new();
    // ES write: swizzled, ELEMENT_SIZE 4 bytes, INDEX_STRIDE 64, ADD_TID (radeonsi).
    table.extend(vsharp(
        ESGS,
        0,
        true,
        PAGE as u32,
        0x24fac | 1 << 19 | 3 << 21 | 1 << 23,
    ));
    // GS read: linear.
    table.extend(vsharp(ESGS, 0, false, PAGE as u32, 0x24fac));
    // GS write: STRIDE 4 * itemsize, ELEMENT_SIZE 4, INDEX_STRIDE 16, ADD_TID, 64 records.
    table.extend(vsharp(
        GSVS,
        4 * itemsize,
        true,
        64,
        0x24fac | 1 << 19 | 1 << 21 | 1 << 23,
    ));
    // Copy-shader read: linear.
    table.extend(vsharp(GSVS, 0, false, PAGE as u32, 0x24fac));
    table.extend(vsharp(VB, 16, false, vertices.len() as u32, 0x24fac));
    table.extend(vsharp(REF_VB, 16, false, reference.len() as u32, 0x24fac));
    let mut data = vec![0; PAGE];
    let mut write = |va: u64, bytes: Vec<u8>| {
        let at = (va - DATA) as usize;
        data[at..at + bytes.len()].copy_from_slice(&bytes);
    };
    write(TABLE, to_bytes(&table));
    let floats =
        |v: &[[f32; 4]]| -> Vec<u8> { v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect() };
    write(VB, floats(vertices));
    write(REF_VB, floats(reference));

    let mut regs = ShadowRegs::new();
    let mut set = |r: u32, v: &[u32]| {
        regs.write(r, v.iter().copied()).unwrap();
    };
    for (r, v) in [
        (0xa083, 0xffff),
        (reg::SPI_SHADER_PGM_LO_VS, (vs >> 8) as u32),
        (reg::SPI_SHADER_PGM_HI_VS, (vs >> 40) as u32),
        (reg::SPI_SHADER_PGM_RSRC1_VS, 0x002c0001),
        (reg::SPI_SHADER_PGM_RSRC2_VS, 2 << 1),
        (reg::SPI_SHADER_USER_DATA_VS_0, TABLE as u32),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 1, (TABLE >> 32) as u32),
        (reg::SPI_SHADER_PGM_LO_PS, (PS >> 8) as u32),
        (reg::SPI_SHADER_PGM_HI_PS, (PS >> 40) as u32),
        (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0000),
        (reg::SPI_SHADER_PGM_RSRC2_PS, 0),
        (reg::SPI_SHADER_POS_FORMAT, 4),
        (reg::SPI_SHADER_COL_FORMAT, 9),
        (reg::CB_COLOR_CONTROL, 0xcc0010),
        (reg::CB_TARGET_MASK, 15),
        (reg::CB_SHADER_MASK, 15),
        (reg::CB_COLOR0_BASE, (TARGET >> 8) as u32),
        (reg::CB_COLOR0_PITCH, 7),
        (reg::CB_COLOR0_SLICE, 63),
        (reg::CB_COLOR0_INFO, 0x8828),
        (reg::CB_COLOR0_ATTRIB, 8),
        (reg::PA_CL_VPORT_XSCALE, 32f32.to_bits()),
        (reg::PA_CL_VPORT_XOFFSET, 32f32.to_bits()),
        (reg::PA_CL_VPORT_YSCALE, (-32f32).to_bits()),
        (reg::PA_CL_VPORT_YOFFSET, 32f32.to_bits()),
        (reg::PA_CL_VPORT_ZSCALE, 0.5f32.to_bits()),
        (reg::PA_CL_VPORT_ZOFFSET, 0.5f32.to_bits()),
        (reg::PA_CL_VTE_CNTL, 0x43f),
        (0xa2f9, 0x2d),
        (reg::PA_SC_VPORT_ZMAX_0, 1f32.to_bits()),
        (reg::PA_SC_SCREEN_SCISSOR_BR, 64 | (64 << 16)),
        (reg::PA_SC_WINDOW_SCISSOR_TL, 0x80000000),
        (reg::PA_SC_WINDOW_SCISSOR_BR, 64 | (64 << 16)),
        (reg::PA_SC_GENERIC_SCISSOR_TL, 0x80000000),
        (reg::PA_SC_GENERIC_SCISSOR_BR, 64 | (64 << 16)),
    ] {
        set(r, &[v]);
    }
    if pipeline.is_some() {
        // ES real, GS on, VS copy shader; GS_SCENARIO_G, CUT_128, write optimizations.
        set(reg::VGT_SHADER_STAGES_EN, &[0xb0]);
        set(reg::VGT_PRIMITIVE_TYPE, &[prim]);
        set(
            reg::SPI_SHADER_PGM_LO_ES,
            &[(ES >> 8) as u32, (ES >> 40) as u32],
        );
        set(reg::SPI_SHADER_PGM_RSRC1_ES, &[3 | 2 << 6, 2 << 1]);
        set(
            reg::SPI_SHADER_USER_DATA_ES_0,
            &[TABLE as u32, (TABLE >> 32) as u32],
        );
        set(
            reg::SPI_SHADER_PGM_LO_GS,
            &[(GS >> 8) as u32, (GS >> 40) as u32],
        );
        set(reg::SPI_SHADER_PGM_RSRC1_GS, &[3 | 2 << 6, 2 << 1]);
        set(
            reg::SPI_SHADER_USER_DATA_GS_0,
            &[TABLE as u32, (TABLE >> 32) as u32],
        );
        set(reg::VGT_GS_MODE, &[0x180033]);
        set(reg::VGT_GS_OUT_PRIM_TYPE, &[2]);
        set(reg::VGT_GS_MAX_VERT_OUT, &[max_vert]);
        set(reg::VGT_GS_INSTANCE_CNT, &[0]);
        set(reg::VGT_ESGS_RING_ITEMSIZE, &[4]);
        set(reg::VGT_GSVS_RING_ITEMSIZE, &[itemsize]);
        set(reg::VGT_GS_VERT_ITEMSIZE, &[4, 0, 0, 0]);
        set(reg::VGT_PRIMITIVEID_EN, &[0]);
    } else {
        set(reg::VGT_SHADER_STAGES_EN, &[0]);
        set(reg::VGT_PRIMITIVE_TYPE, &[4]);
    }
    for &(r, v) in tweak {
        set(r, &[v]);
    }
    let packet = DrawPacket {
        kind: DrawKind::Auto,
        count,
        initiator: 2,
        predicate: false,
    };
    // All remaining inputs are explicitly authored zeros, as in draw_fixture.rs.
    for _ in 0..3 {
        let d = state::derive(
            &regs,
            &PacketState {
                num_instances: Some(1),
                ..Default::default()
            },
            packet,
        );
        for m in d.missing {
            if let Missing::Reg(r) = m {
                regs.write(r, [0]).unwrap();
            }
        }
    }
    let mut ib = vec![pkt3(opcode::NUM_INSTANCES, 0, false), 1];
    for window in Window::ALL {
        for (r, v) in regs.iter(window) {
            let (op, base) = match window {
                Window::Context => (opcode::SET_CONTEXT_REG, 0xa000),
                Window::Sh => (opcode::SET_SH_REG, 0x2c00),
                Window::Uconfig => (opcode::SET_UCONFIG_REG, 0xc000),
                Window::Config => (opcode::SET_CONFIG_REG, 0x2000),
            };
            ib.extend([pkt3(op, 1, false), r - base, v]);
        }
    }
    ib.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), count, 2]);
    ib.extend([
        pkt3(opcode::EVENT_WRITE_EOP, 4, false),
        0x514,
        (IB + 8192) as u32,
        ((IB + 8192) >> 32) as u32 | (2 << 29) | (2 << 24),
        0x1234,
        0,
    ]);
    let mut ib_page = vec![0; PAGE];
    ib_page[..ib.len() * 4].copy_from_slice(&to_bytes(&ib));
    let mut records = vec![Record::Message(dump::create_message(CTX, 1, 1))];
    for (id, (va, bytes)) in [
        (CODE, code),
        (IB, ib_page),
        (DATA, data),
        (TARGET, vec![17; target_bytes]),
        (ESGS, vec![0x5a; PAGE]),
        (GSVS, vec![0x5a; PAGE]),
    ]
    .into_iter()
    .enumerate()
    {
        records.push(Record::Message(dump::map_message(
            CTX,
            &Map {
                va,
                size: bytes.len() as u64,
                attr: GPU_READ | GPU_WRITE,
                backing: id as u32,
                backing_offset: 0,
            },
            2,
        )));
        records.push(Record::Page {
            id: id as u32,
            offset: 0,
            bytes,
        });
    }
    records.push(Record::Message(dump::submit_message(
        &Submit {
            ctx: CTX,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: IB,
                dwords: ib.len() as u32,
                kind: 0,
            }],
        },
        3,
    )));
    Dump { records }
}

#[derive(Default)]
struct Capture;
impl Sink for Capture {
    fn event(&mut self, _: Event) {}
    fn log(&mut self, _: Log) {}
}
struct Time;
impl clock::Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        0
    }
}

/// The target after the draw, and the submit summary.
fn render(d: &Dump, mode: draw::GpuMode) -> (Vec<u8>, Summary) {
    render_sized(d, mode, PAGE)
}

/// [`render`] reading `bytes` of target memory.
fn render_sized(d: &Dump, mode: draw::GpuMode, bytes: usize) -> (Vec<u8>, Summary) {
    let mut r = Runtime::default();
    let mut engine = draw::DrawEngine::default();
    engine.mode = mode;
    r.lane.draws = Some(engine);
    let mut p = PageImages::default();
    let sum = d.replay(&mut r, &mut p, &mut Time, &mut Capture).unwrap()[0];
    // Resident mode publishes the target at the next dependency; this is one.
    r.lane
        .draws
        .as_mut()
        .unwrap()
        .flush(&r.device.mappings, &mut p)
        .unwrap();
    let mut out = vec![0; bytes];
    r.device.mappings.read(&p, CTX, TARGET, &mut out).unwrap();
    (out, sum)
}

fn same_as_reference(
    pipeline: &Pipeline,
    prim: u32,
    vertices: &[[f32; 4]],
    reference: &[[f32; 4]],
) {
    for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
        let (expected, sum) = render(&scene(None, 4, &[], reference), mode);
        assert_eq!(sum.executed_draws, 1);
        assert_ne!(expected, vec![17; PAGE]);
        let (actual, sum) = render(&scene(Some(pipeline), prim, vertices, reference), mode);
        assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0), "{mode:?}");
        let differ = actual
            .chunks(4)
            .zip(expected.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(differ, 0, "{mode:?}: {differ} pixels differ");
    }
}

#[test]
#[ignore = "requires host Vulkan; GS point-to-quad expansion over two GS waves against plain VS quads"]
fn point_to_quad_matches_plain_triangles() {
    // 70 points (a 64-lane GS wave and a 6-lane one) on a 10 x 7 grid of 4 x 4 pixel quads.
    let px = 2.0 / 64.0;
    let points: Vec<[f32; 4]> = (0..70)
        .map(|i| {
            let (x, y) = ((i % 10) as f32, (i / 10) as f32);
            [
                -1.0 + (3.0 + 6.0 * x) * px,
                -1.0 + (3.0 + 6.0 * y) * px,
                2.0 * px,
                1.0,
            ]
        })
        .collect();
    let mut reference = Vec::new();
    for p in &points {
        let (x, y, s) = (p[0], p[1], p[2]);
        let v = [
            [x - s, y - s],
            [x + s, y - s],
            [x - s, y + s],
            [x + s, y + s],
        ];
        for k in [0, 1, 2, 1, 3, 2] {
            reference.push([v[k][0], v[k][1], 0.0, 1.0]);
        }
    }
    let pipeline = Pipeline {
        gs: draw_gs_quad,
        copy: draw_copy_quad,
        max_vert: 4,
    };
    same_as_reference(&pipeline, 1, &points, &reference);
}

#[test]
#[ignore = "requires host Vulkan; GS triangle passthrough against the same plain VS triangles"]
fn triangle_passthrough_matches_plain_triangles() {
    let triangles: Vec<[f32; 4]> = [
        [-1.0, -1.0],
        [1.0, -1.0],
        [-1.0, 1.0],
        [0.25, 0.25],
        [0.75, 0.5],
        [0.5, 0.9],
    ]
    .iter()
    .map(|v| [v[0], v[1], 0.0, 1.0])
    .collect();
    let pipeline = Pipeline {
        gs: draw_gs_tri,
        copy: draw_copy_tri,
        max_vert: 3,
    };
    same_as_reference(&pipeline, 4, &triangles, &triangles);
}

/// Also export the loaded position as PARAM0, giving every vertex a distinct varying.
fn with_position_param(mut code: Vec<u32>) -> Vec<u32> {
    let end = code.len() - 1;
    code.splice(end..end, [0xf800020f, 0x07060504]); // exp param0 v4, v5, v6, v7
    code
}

fn flat_copy_tri() -> Vec<u32> {
    with_position_param(draw_copy_tri())
}

fn flat_copy_quad() -> Vec<u32> {
    with_position_param(draw_copy_quad())
}

fn flat_ref_vs() -> Vec<u32> {
    with_position_param(draw_ref_vs())
}

/// Read PARAM0 through the ordinary PS interpolation instructions. FLAT_SHADE in
/// SPI_PS_INPUT_CNTL selects its provoking corner for every component.
fn flat_ps(dump: &mut Dump) {
    let ps = [
        0xbefc0380, // s_mov_b32 m0, 0
        0xc8100000, 0xc8110001, // v_interp_p1/p2_f32 v4, v0/v1, attr0.x
        0xc8140100, 0xc8150101, // v5, attr0.y
        0xc8180200, 0xc8190201, // v6, attr0.z
        0xc81c0300, 0xc81d0301, // v7, attr0.w
        0xf800180f, 0x07060504, // exp mrt0 v4, v5, v6, v7 done vm
        0xbf810000,
    ];
    for r in &mut dump.records {
        if let Record::Page { id: 0, bytes, .. } = r {
            let at = (PS - CODE) as usize;
            bytes[at..at + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
            return;
        }
    }
    panic!("missing code page");
}

fn flat_state(last: bool) -> [(u32, u32); 8] {
    [
        (reg::PA_SU_SC_MODE_CNTL, u32::from(last) << 19),
        (reg::SPI_VS_OUT_CONFIG, 0),
        (reg::SPI_PS_INPUT_ENA, 2),
        (reg::SPI_PS_INPUT_ADDR, 2),
        (reg::SPI_PS_IN_CONTROL, 1),
        (reg::SPI_PS_INPUT_CNTL_0, 1 << 10),
        (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0001),
        (reg::SPI_SHADER_PGM_RSRC2_PS, 0),
    ]
}

#[test]
fn flat_copy_fixture_shaders_validate_without_gpu() {
    for (copy, max_vert) in [(flat_copy_tri as fn() -> Vec<u32>, 3), (flat_copy_quad, 4)] {
        let pipeline = Pipeline {
            gs: draw_gs_tri,
            copy,
            max_vert,
        };
        let mut dump = scene_with(
            Some(&pipeline),
            4,
            &[[0.0; 4]; 3],
            &[],
            &flat_state(true),
            flat_ref_vs,
        );
        flat_ps(&mut dump);
        let mut r = Runtime::default();
        let mut pages = PageImages::default();
        dump.replay(&mut r, &mut pages, &mut Time, &mut Capture)
            .unwrap();
        let mut regs = r.state(CTX).unwrap().regs.clone();
        regs.write(reg::VGT_SHADER_STAGES_EN, [0]).unwrap();
        let d = state::derive(
            &regs,
            &PacketState {
                num_instances: Some(1),
                ..Default::default()
            },
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
        );
        for shader in &d.shaders {
            let program = draw::read_program(&r.device.mappings, &pages, CTX, shader.addr).unwrap();
            assert_eq!(draw::DrawEngine::program_refusal(&program), None);
            let mut abi = shader::GraphicsAbi::new(
                shader.clone(),
                d.launch(shader.stage).unwrap(),
                d.io.col_format,
                true,
            )
            .with_io(d.io);
            let spv = opgpu_gcn_spirv::compile(&program, &mut abi).unwrap();
            let path = std::env::temp_dir().join(format!(
                "s35-esgs-flat-{}-{max_vert}-{:?}.spv",
                std::process::id(),
                shader.stage
            ));
            std::fs::write(&path, to_bytes(&spv)).unwrap();
            let result = std::process::Command::new("spirv-val")
                .args(["--target-env", "vulkan1.1"])
                .arg(&path)
                .output()
                .unwrap();
            std::fs::remove_file(path).unwrap();
            assert!(
                result.status.success(),
                "{:?}: {}",
                shader.stage,
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
}

#[test]
#[ignore = "requires host Vulkan; GS copy PARAM0 flat shading, first/last and even/odd strip triangles"]
fn flat_copy_varyings_match_plain_triangles() {
    let triangle = [
        [-0.75, -0.75, 0.25, 1.0],
        [0.75, -0.75, 0.5, 1.0],
        [0.0, 0.75, 0.75, 1.0],
    ];
    let point = [[0.25, 0.25, 0.25, 1.0]];
    let quad = [
        [0.0, 0.0, 0.0, 1.0],
        [0.5, 0.0, 0.0, 1.0],
        [0.0, 0.5, 0.0, 1.0],
        // Odd strip triangle with its first/last provoking vertices in list order.
        [0.5, 0.0, 0.0, 1.0],
        [0.5, 0.5, 0.0, 1.0],
        [0.0, 0.5, 0.0, 1.0],
    ];
    for last in [false, true] {
        let tweak = flat_state(last);
        // For last provoking, the odd strip triangle must end in emitted vertex 3.
        let mut quad_ref = quad;
        if last {
            quad_ref[3..].rotate_right(1);
        }
        for (pipeline, prim, input, reference) in [
            (
                Pipeline {
                    gs: draw_gs_tri,
                    copy: flat_copy_tri,
                    max_vert: 3,
                },
                4,
                triangle.as_slice(),
                triangle.as_slice(),
            ),
            (
                Pipeline {
                    gs: draw_gs_quad,
                    copy: flat_copy_quad,
                    max_vert: 4,
                },
                1,
                point.as_slice(),
                quad_ref.as_slice(),
            ),
        ] {
            for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
                let mut expected = scene_with(None, 4, &[], reference, &tweak, flat_ref_vs);
                flat_ps(&mut expected);
                let (expected, sum) = render(&expected, mode);
                assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0));
                assert_ne!(expected, vec![17; PAGE]);
                if prim == 4 {
                    // BGRA8 target: the triangle centre must use c2 of vertex 0 or 2.
                    let pixel = &expected[(32 * 64 + 32) * 4..(32 * 64 + 33) * 4];
                    assert_eq!(
                        pixel,
                        if last {
                            &[191, 191, 0, 255]
                        } else {
                            &[64, 0, 0, 255]
                        }
                    );
                }
                let mut actual = scene_with(Some(&pipeline), prim, input, &[], &tweak, flat_ref_vs);
                flat_ps(&mut actual);
                let (actual, sum) = render(&actual, mode);
                assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0));
                assert_eq!(actual, expected, "prim={prim} last={last} {mode:?}");
            }
        }
    }
}

/// The engine's refusal and the guest bytes of the target and both rings afterwards.
fn refusal(d: &Dump) -> (Vec<&'static str>, Vec<u8>) {
    refusal_in_mode(d, draw::GpuMode::Faithful)
}

fn refusal_in_mode(d: &Dump, mode: draw::GpuMode) -> (Vec<&'static str>, Vec<u8>) {
    let mut r = Runtime::default();
    let mut engine = draw::DrawEngine::default();
    engine.mode = mode;
    r.lane.draws = Some(engine);
    let mut p = PageImages::default();
    let sum = d.replay(&mut r, &mut p, &mut Time, &mut Capture).unwrap()[0];
    assert_eq!((sum.executed_draws, sum.skipped_draws), (0, 1));
    let reasons = r
        .lane
        .draws
        .as_ref()
        .unwrap()
        .refusals
        .keys()
        .copied()
        .collect();
    let mut bytes = vec![0; 3 * PAGE];
    for (n, va) in [TARGET, ESGS, GSVS].into_iter().enumerate() {
        r.device
            .mappings
            .read(&p, CTX, va, &mut bytes[n * PAGE..(n + 1) * PAGE])
            .unwrap();
    }
    (reasons, bytes)
}

#[test]
fn copy_draw_refusals_are_named_and_leave_memory_untouched() {
    let quad = Pipeline {
        gs: draw_gs_quad,
        copy: draw_copy_quad,
        max_vert: 4,
    };
    let point = [[0.0, 0.0, 0.1, 1.0]];
    let untouched = [vec![17; PAGE], vec![0x5a; 2 * PAGE]].concat();
    for (tweak, reason) in [
        (
            vec![(reg::VGT_GS_OUT_PRIM_TYPE, 0)],
            "skipped_gs_copy_output_prim",
        ),
        (
            vec![(reg::VGT_GS_OUT_PRIM_TYPE, 1)],
            "skipped_gs_copy_output_prim",
        ),
        // USE_VTX_RENDER_TARGET_INDX with a copy shader that never exports POS1:
        // found by the CPU copy-shader run, before any ring store is replayed.
        (
            vec![
                (reg::SPI_SHADER_POS_FORMAT, 0x44),
                (reg::PA_CL_VS_OUT_CNTL, MISC_LAYER),
                (DB_ALPHA_TO_MASK, 0),
            ],
            "skipped_gs_layer_missing",
        ),
        // Additional misc-vector exports (point size) keep the generic refusal.
        (
            vec![
                (reg::SPI_SHADER_POS_FORMAT, 0x44),
                (reg::PA_CL_VS_OUT_CNTL, MISC_LAYER | 1 << 16),
                (DB_ALPHA_TO_MASK, 0),
            ],
            "skipped_PA_CL_VS_OUT_CNTL_exports",
        ),
        // The full layer-only register combination with a multi-slice view.
        (
            vec![
                (reg::SPI_SHADER_POS_FORMAT, 0x44),
                (reg::PA_CL_VS_OUT_CNTL, MISC_LAYER | 1 << 24),
                (reg::CB_COLOR0_VIEW, 3 << 13),
                (DB_ALPHA_TO_MASK, 0),
            ],
            "skipped_gs_layer_missing",
        ),
        (
            vec![(reg::PA_CL_VS_OUT_CNTL, 1 << 16)],
            "skipped_PA_CL_VS_OUT_CNTL_exports",
        ),
        // The GS emits four vertices; two are allowed. Found only by running it.
        (
            vec![
                (reg::VGT_GS_MAX_VERT_OUT, 2),
                (reg::VGT_GSVS_RING_ITEMSIZE, 8),
            ],
            "skipped_gs_max_vert_out_exceeded",
        ),
        // A fast-cleared target: the CMASK expansion comes after the GS draw's
        // own refusals (its CMASK is unmapped, so an earlier expansion would
        // fault instead of naming the refusal).
        (
            [vec![(reg::VGT_GS_OUT_PRIM_TYPE, 0)], fast_cleared_target()].concat(),
            "skipped_gs_copy_output_prim",
        ),
    ] {
        let dump = scene_with(Some(&quad), 1, &point, &[], &tweak, draw_ref_vs);
        for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
            let (reasons, bytes) = refusal_in_mode(&dump, mode);
            assert_eq!(reasons, [reason]);
            assert!(
                bytes == untouched,
                "{reason} {mode:?}: guest memory changed"
            );
        }
    }
}

#[test]
fn gs_draw_is_skipped_by_name_without_a_draw_engine() {
    let pipeline = Pipeline {
        gs: draw_gs_tri,
        copy: draw_copy_tri,
        max_vert: 3,
    };
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    let sum = scene(Some(&pipeline), 4, &[[0.0; 4]; 3], &[])
        .replay(&mut r, &mut p, &mut Time, &mut Capture)
        .unwrap()[0];
    assert_eq!((sum.executed_draws, sum.skipped_draws), (0, 1));
}

/// `PA_CL_VS_OUT_CNTL` `VS_OUT_MISC_VEC_ENA` (bit 21) | `USE_VTX_RENDER_TARGET_INDX`
/// (bit 18), Mesa `gfx7.json`.
const MISC_LAYER: u32 = 1 << 21 | 1 << 18;
/// `DB_ALPHA_TO_MASK`: written 0, so the MRT route's alpha-to-mask rule admits it.
const DB_ALPHA_TO_MASK: u32 = 0xa2dc;

fn plain_triangles() -> Vec<[f32; 4]> {
    [
        [-1.0, -1.0],
        [1.0, -1.0],
        [-1.0, 1.0],
        [0.25, 0.25],
        [0.75, 0.5],
        [0.5, 0.9],
    ]
    .iter()
    .map(|v| [v[0], v[1], 0.0, 1.0])
    .collect()
}

#[test]
#[ignore = "requires host Vulkan; a VS exporting POS1 with PA_CL_VS_OUT_CNTL 0 draws like a POS0-only VS"]
fn unused_pos1_export_renders_like_pos0_only() {
    let triangles = plain_triangles();
    for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
        let (expected, sum) = render(&scene(None, 4, &[], &triangles), mode);
        assert_eq!(sum.executed_draws, 1);
        assert_ne!(expected, vec![17; PAGE]);
        let pos1 = scene_with(
            None,
            4,
            &[],
            &triangles,
            &[(reg::SPI_SHADER_POS_FORMAT, 0x44)],
            draw_ref_vs_pos1,
        );
        let (actual, sum) = render(&pos1, mode);
        assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0), "{mode:?}");
        assert!(actual == expected, "{mode:?}: POS1 changed the pixels");
    }
}

#[test]
fn consumed_or_invalid_pos1_is_refused_by_name() {
    let triangles = plain_triangles();
    let untouched = [vec![17; PAGE], vec![0x5a; 2 * PAGE]].concat();
    for (tweak, reason) in [
        (
            vec![
                (reg::SPI_SHADER_POS_FORMAT, 0x44),
                (reg::PA_CL_VS_OUT_CNTL, MISC_LAYER),
            ],
            "skipped_PA_CL_VS_OUT_CNTL_exports",
        ),
        // Clip distances 0-3 in the CCDIST0 vector (POS2).
        (
            vec![
                (reg::SPI_SHADER_POS_FORMAT, 0x444),
                (reg::PA_CL_VS_OUT_CNTL, 1 << 22 | 0xf),
            ],
            "skipped_PA_CL_VS_OUT_CNTL_exports",
        ),
        // POS1_EXPORT_FORMAT 5 is not an SPI_SHADER_FORMAT value.
        (
            vec![(reg::SPI_SHADER_POS_FORMAT, 0x54)],
            "skipped_unknown_draw_state",
        ),
        // POS0 must stay 4COMP.
        (
            vec![(reg::SPI_SHADER_POS_FORMAT, 0x42)],
            "skipped_graphics_io",
        ),
    ] {
        let d = scene_with(None, 4, &[], &triangles, &tweak, draw_ref_vs_pos1);
        let (reasons, bytes) = refusal(&d);
        assert_eq!(reasons, [reason]);
        assert!(bytes == untouched, "{reason}: guest memory changed");
    }
}

/// RGBA8 target registers for a `pitch` x `height` surface on tile slot `tile`, viewing
/// slices `first..=last` (`CB_COLOR0_VIEW`).
/// CMASK fast clear on the RGBA8 target (tiled, tile slot 13), with its CMASK in
/// unmapped memory: any CMASK access faults.
fn fast_cleared_target() -> Vec<(u32, u32)> {
    vec![
        (reg::CB_COLOR0_INFO, 0x8828 | 1 << 13),
        (reg::CB_COLOR0_ATTRIB, 13),
        (reg::CB_COLOR0_CMASK, 0x0dea_d000),
        (
            opgpu_drawstate::catalog::index("CB_COLOR0_CMASK_SLICE").unwrap(),
            7,
        ),
        (reg::CB_COLOR0_CLEAR_WORD0, 0x8040_2010),
        (reg::CB_COLOR0_CLEAR_WORD1, 0),
    ]
}

fn target_state(tile: u32, pitch: u32, height: u32, first: u32, last: u32) -> Vec<(u32, u32)> {
    vec![
        (reg::CB_COLOR0_PITCH, pitch / 8 - 1),
        (reg::CB_COLOR0_SLICE, pitch * height / 64 - 1),
        (reg::CB_COLOR0_VIEW, first | last << 13),
        (reg::CB_COLOR0_ATTRIB, tile),
    ]
}

fn parent_layout(tile: u32, pitch: u32, height: u32) -> opgpu_tiling::Layout {
    opgpu_tiling::Layout::new(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        opgpu_tiling::Surface {
            tile_index: tile as u8,
            element_bytes: 4,
            pitch,
            height,
        },
    )
    .unwrap()
}

/// Triangle `i` in cell `i` of an 8 x 8 grid of 8 x 8 pixel cells, its legs 2..7 pixels
/// long by `i`, so that cells moved to the wrong place do not match by chance.
fn cell_triangle(i: usize) -> [[f32; 2]; 3] {
    let px = 2.0 / 64.0;
    let (x, y) = ((i % 8) as f32 * 8.0, (i / 8 % 8) as f32 * 8.0);
    let at = |dx: f32, dy: f32| [-1.0 + (x + dx) * px, -1.0 + (y + dy) * px];
    let (w, h) = ((2 + i % 6) as f32, (2 + i / 6 % 6) as f32);
    [at(1.0, 1.0), at(1.0 + w, 1.0), at(1.0, 1.0 + h)]
}

/// Every element of slice `slice` of `actual` equals element of slice 0 of `expected`.
fn assert_slice(l: &opgpu_tiling::Layout, actual: &[u8], slice: u32, expected: &[u8], what: &str) {
    let s = l.surface();
    for y in 0..s.height {
        for x in 0..s.pitch {
            let (a, b) = (l.offset(x, y, slice) as usize, l.offset(x, y, 0) as usize);
            assert_eq!(actual[a..a + 4], expected[b..b + 4], "{what}: ({x},{y})");
        }
    }
}

/// The 1D (slot 13) and 2D (slot 14, per-slice bank rotation) RGBA8 surfaces.
const SLICED: [(u32, u32, u32); 2] = [(13, 64, 64), (14, 128, 64)];

#[test]
#[ignore = "requires host Vulkan; a one-slice CB view renders like slice 0 into its own slice only"]
fn one_slice_views_render_like_slice_zero() {
    let triangles: Vec<[f32; 4]> = (0..10)
        .flat_map(cell_triangle)
        .map(|v| [v[0], v[1], 0.0, 1.0])
        .collect();
    for (tile, pitch, height) in SLICED {
        let l = parent_layout(tile, pitch, height);
        let slice = l.slice_bytes() as usize;
        for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
            let zero = target_state(tile, pitch, height, 0, 0);
            let one = scene_sized(None, 4, &[], &triangles, &zero, draw_ref_vs, slice);
            let (expected, sum) = render_sized(&one, mode, slice);
            assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0));
            assert_ne!(expected, vec![17; slice]);
            for first in [1, 3] {
                let view = target_state(tile, pitch, height, first, first);
                let d = scene_sized(None, 4, &[], &triangles, &view, draw_ref_vs, 4 * slice);
                let (actual, sum) = render_sized(&d, mode, 4 * slice);
                assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0), "{mode:?}");
                let what = format!("slot {tile} slice {first} {mode:?}");
                assert_slice(&l, &actual, first, &expected, &what);
                for other in (0..4).filter(|&z| z != first) {
                    let range = other as usize * slice..(other as usize + 1) * slice;
                    assert!(
                        actual[range].iter().all(|&b| b == 17),
                        "{what}: slice {other}"
                    );
                }
            }
        }
    }
}

/// The draw state after replaying `d`, for the static gate.
fn replayed_state(d: &Dump, count: u32) -> (ShadowRegs, PacketState, DrawPacket) {
    let mut r = Runtime::default();
    let mut pages = PageImages::default();
    d.replay(&mut r, &mut pages, &mut Time, &mut Capture)
        .unwrap();
    (
        r.state(CTX).unwrap().regs.clone(),
        PacketState {
            num_instances: Some(1),
            ..Default::default()
        },
        DrawPacket {
            kind: DrawKind::Auto,
            count,
            initiator: 2,
            predicate: false,
        },
    )
}

#[test]
fn slice_views_are_admitted_or_refused_by_name() {
    let triangles = plain_triangles();
    let (tile, pitch, height) = SLICED[0];
    let mut cases = vec![
        (target_state(tile, pitch, height, 2, 2), None),
        (target_state(tile, pitch, height, 5, 5), None),
        // Several slices require unsupported layered rendering.
        (
            target_state(tile, pitch, height, 0, 3),
            Some("skipped_target_slice_view"),
        ),
    ];
    // A CB slice stride the layout does not have (73 rows of 64; the 1D layout pads to 80).
    let mut stride = target_state(tile, 64, 64, 2, 2);
    stride[1].1 = 73 - 1;
    cases.push((stride, Some("skipped_target_slice_layout")));
    for (tweak, reason) in cases {
        let d = scene_with(None, 4, &[], &triangles, &tweak, draw_ref_vs);
        let (regs, packets, packet) = replayed_state(&d, 6);
        assert_eq!(
            draw::DrawEngine::state_refusal(&regs, &packets, packet),
            reason,
            "{tweak:x?}"
        );
    }
}

/// [`draw_copy_tri`] that also exports POS1 = (0, 0, dword 2 of the vertex, 0): the
/// vertex's Z bits are its render-target layer (GFX6-8 misc vector, Mesa
/// `ac_nir_export_position`). Hand-encoded gfx701 words, as `PS_CODE`:
/// `v_mov_b32 v1, 0`; `exp pos0 v4, v5, v6, v7`; `exp pos1 v1, v1, v6, v1 done`.
fn layer_copy_tri() -> Vec<u32> {
    let mut code = draw_copy_tri();
    let end = code.len() - 3;
    assert_eq!(code[end..], [0xf80008cf, 0x07060504, 0xbf810000]);
    code.splice(
        end..,
        [
            0x7e020280, 0xf80000cf, 0x07060504, 0xf80008df, 0x01060101, 0xbf810000,
        ],
    );
    code
}

/// [`layer_copy_tri`] with POS1 enabling only X and Y: no layer.
fn layer_copy_tri_xy() -> Vec<u32> {
    let mut code = layer_copy_tri();
    let at = code.len() - 3;
    code[at] = 0xf80008d3;
    code
}

/// The triangle at `v` with its layer in every vertex's Z bits.
fn layered(v: [[f32; 2]; 3], layer: [u32; 3]) -> Vec<[f32; 4]> {
    (0..3)
        .map(|n| [v[n][0], v[n][1], f32::from_bits(layer[n]), 1.0])
        .collect()
}

/// The registers of a layered copy draw into the 64 x 64 RGBA8 target on tile `tile`
/// with the view `first..=last`.
fn layered_state(tile: u32, pitch: u32, height: u32, first: u32, last: u32) -> Vec<(u32, u32)> {
    let mut state = target_state(tile, pitch, height, first, last);
    state.extend([
        (reg::SPI_SHADER_POS_FORMAT, 0x44),
        (reg::PA_CL_VS_OUT_CNTL, MISC_LAYER | 1 << 24),
        (DB_ALPHA_TO_MASK, 0),
    ]);
    state
}

const LAYER_TRI: Pipeline = Pipeline {
    gs: draw_gs_tri,
    copy: layer_copy_tri,
    max_vert: 3,
};

#[test]
fn layered_copy_refusals_are_named_and_leave_memory_untouched() {
    let (tile, pitch, height) = SLICED[0];
    let cell = |i| cell_triangle(i);
    let untouched = [vec![17; PAGE], vec![0x5a; 2 * PAGE]].concat();
    let xy = Pipeline {
        gs: draw_gs_tri,
        copy: layer_copy_tri_xy,
        max_vert: 3,
    };
    let in_range = [layered(cell(0), [0; 3]), layered(cell(1), [1; 3])].concat();
    for (pipeline, vertices, tweak, reason) in [
        // Layer 2 of a two-slice view, in the second triangle.
        (
            &LAYER_TRI,
            [layered(cell(0), [1; 3]), layered(cell(1), [2; 3])].concat(),
            layered_state(tile, pitch, height, 0, 1),
            "skipped_gs_layer_range",
        ),
        // A one-slice view admits layer 0 only (GCN past SLICE_MAX is unknown).
        (
            &LAYER_TRI,
            in_range.clone(),
            layered_state(tile, pitch, height, 2, 2),
            "skipped_gs_layer_range",
        ),
        // Vulkan needs one Layer per primitive; GCN's pick is not established.
        (
            &LAYER_TRI,
            layered(cell(0), [0, 0, 1]),
            layered_state(tile, pitch, height, 0, 3),
            "skipped_gs_layer_varying",
        ),
        // The layer is POS1.z: a 2COMP POS1 has none.
        (
            &LAYER_TRI,
            in_range.clone(),
            [
                layered_state(tile, pitch, height, 0, 3),
                vec![(reg::SPI_SHADER_POS_FORMAT, 0x24)],
            ]
            .concat(),
            "skipped_gs_layer_pos_format",
        ),
        // POS1 is exported without Z.
        (
            &xy,
            in_range.clone(),
            layered_state(tile, pitch, height, 0, 3),
            "skipped_gs_layer_export",
        ),
        // A fast-cleared target, also on a one-slice view: refused before any
        // CMASK access (`layer_limit`; the expansion resolves one slice only).
        (
            &LAYER_TRI,
            in_range.clone(),
            [
                layered_state(tile, pitch, height, 0, 3),
                fast_cleared_target(),
            ]
            .concat(),
            "skipped_gs_layer_fast_clear",
        ),
        (
            &LAYER_TRI,
            layered(cell(0), [0; 3]),
            [
                layered_state(tile, pitch, height, 0, 0),
                fast_cleared_target(),
            ]
            .concat(),
            "skipped_gs_layer_fast_clear",
        ),
        // More than four parameters may take the stored-corner route.
        (
            &LAYER_TRI,
            in_range.clone(),
            [
                layered_state(tile, pitch, height, 0, 3),
                vec![(reg::SPI_VS_OUT_CONFIG, 4 << 1)],
                (0..5).map(|n| (reg::SPI_PS_INPUT_CNTL_0 + n, n)).collect(),
                vec![
                    (reg::SPI_PS_INPUT_ENA, 2),
                    (reg::SPI_PS_INPUT_ADDR, 2),
                    (reg::SPI_PS_IN_CONTROL, 5),
                ],
            ]
            .concat(),
            "skipped_gs_layer_vertex_route",
        ),
    ] {
        let dump = scene_sized(
            Some(pipeline),
            4,
            &vertices,
            &[],
            &tweak,
            draw_ref_vs,
            4 * PAGE,
        );
        for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
            let (reasons, bytes) = refusal_in_mode(&dump, mode);
            assert_eq!(reasons, [reason], "{mode:?}");
            assert!(
                bytes == untouched,
                "{reason} {mode:?}: guest memory changed"
            );
        }
    }
}

#[test]
fn layered_copy_shader_validates_and_keeps_other_modules() {
    let dump = scene_sized(
        Some(&LAYER_TRI),
        4,
        &layered(cell_triangle(0), [1; 3]),
        &[],
        &layered_state(SLICED[0].0, SLICED[0].1, SLICED[0].2, 0, 3),
        draw_ref_vs,
        4 * PAGE,
    );
    let mut r = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut r, &mut pages, &mut Time, &mut Capture)
        .unwrap();
    let mut regs = r.state(CTX).unwrap().regs.clone();
    regs.write(reg::VGT_SHADER_STAGES_EN, [0]).unwrap();
    let d = state::derive(
        &regs,
        &PacketState {
            num_instances: Some(1),
            ..Default::default()
        },
        DrawPacket {
            kind: DrawKind::Auto,
            count: 3,
            initiator: 2,
            predicate: false,
        },
    );
    for shader in &d.shaders {
        let program = draw::read_program(&r.device.mappings, &pages, CTX, shader.addr).unwrap();
        let abi = || {
            shader::GraphicsAbi::new(
                shader.clone(),
                d.launch(shader.stage).unwrap(),
                d.io.col_format,
                true,
            )
            .with_io(d.io)
        };
        let plain = opgpu_gcn_spirv::compile(&program, &mut abi()).unwrap();
        // The flag off emits the module of an ordinary draw, word for word.
        let off = opgpu_gcn_spirv::compile(&program, &mut abi().with_layer(false)).unwrap();
        assert_eq!(plain, off, "{:?}", shader.stage);
        let mut layered_abi = abi().with_layer(true);
        let spv = opgpu_gcn_spirv::compile(&program, &mut layered_abi).unwrap();
        // A pixel shader ignores the flag.
        assert_eq!(spv == plain, shader.stage == state::Stage::Ps);
        let path = std::env::temp_dir().join(format!(
            "s35-gs-layer-{}-{:?}.spv",
            std::process::id(),
            shader.stage
        ));
        std::fs::write(&path, to_bytes(&spv)).unwrap();
        let result = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.1"])
            .arg(&path)
            .output()
            .unwrap();
        let dis = std::process::Command::new("spirv-dis")
            .arg(&path)
            .output()
            .unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(
            result.status.success(),
            "{:?}: {}",
            shader.stage,
            String::from_utf8_lossy(&result.stderr)
        );
        let text = String::from_utf8_lossy(&dis.stdout);
        assert_eq!(
            text.contains("BuiltIn Layer"),
            shader.stage == state::Stage::Vs,
            "{text}"
        );
    }
}

/// A PS that reads the render-target index from ANCILLARY (v2 with SPI_PS_INPUT_ENA
/// 0x2020, the LN ln30 extract, `docs/research/s35-ps-ancillary.md`) and exports
/// (0.5, 1, 0.2 * layer, 1). Hand-encoded gfx701 words:
/// `v_bfe_u32 v2, v2, 16, 11`; `v_cvt_f32_u32 v4, v2`; `v_mul_f32 v4, 0.2, v4`;
/// `v_mov_b32 v5, 1.0`; `v_mov_b32 v6, 0.5`; `v_mov_b32 v7, 1.0`;
/// `exp mrt0 v6, v5, v4, v7 done vm`; `s_endpgm`.
const ANCILLARY_PS: [u32; 11] = [
    0xd290_0002,
    0x022d_2102,
    0x7e08_0d02,
    0x1008_08ff,
    0x3e4c_cccd,
    0x7e0a_02f2,
    0x7e0c_02f0,
    0x7e0e_02f2,
    0xf800_180f,
    0x0704_0506,
    0xbf81_0000,
];

#[test]
#[ignore = "requires host Vulkan; a layered draw's PS reads each triangle's layer from ANCILLARY"]
fn layered_pixel_shader_reads_its_layer_from_ancillary() {
    let layer_of = |i: usize| (i % 3) as u32;
    let vertices: Vec<[f32; 4]> = (0..70)
        .flat_map(|i| layered(cell_triangle(i), [layer_of(i); 3]))
        .collect();
    let (tile, pitch, height) = SLICED[1];
    let l = parent_layout(tile, pitch, height);
    let slice = l.slice_bytes() as usize;
    let mut state = layered_state(tile, pitch, height, 0, 3);
    state.extend([
        (reg::SPI_PS_INPUT_ENA, 0x2020),
        (reg::SPI_PS_INPUT_ADDR, 0x2020),
        // Eight VGPRs (v0..v7).
        (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c_0001),
    ]);
    for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
        let d = scene_ps(
            Some(&LAYER_TRI),
            4,
            &vertices,
            &[],
            &state,
            draw_ref_vs,
            4 * slice,
            &ANCILLARY_PS,
        );
        let (actual, sum) = render_sized(&d, mode, 4 * slice);
        assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0), "{mode:?}");
        for layer in 0..3u32 {
            let reference: Vec<[f32; 4]> = (0..70)
                .filter(|&i| layer_of(i) == layer)
                .flat_map(cell_triangle)
                .map(|v| [v[0], v[1], 0.0, 1.0])
                .collect();
            let one = scene_sized(
                None,
                4,
                &[],
                &reference,
                &target_state(tile, pitch, height, 0, 0),
                draw_ref_vs,
                slice,
            );
            // The plain PS exports (0.5, 1, 0, 1): its one zero byte per covered
            // texel is the third channel, 0.2 * layer in UNORM8 here.
            let (mut expected, _) = render_sized(&one, mode, slice);
            let value = (0.2f32 * layer as f32 * 255.0).round() as u8;
            let mut covered = 0;
            for texel in expected.chunks_exact_mut(4) {
                if texel != [17; 4] {
                    let zero = texel.iter().position(|&b| b == 0).unwrap();
                    texel[zero] = value;
                    covered += 1;
                }
            }
            assert!(covered > 0);
            assert_slice(
                &l,
                &actual,
                layer,
                &expected,
                &format!("layer {layer} {mode:?}"),
            );
        }
        assert!(
            actual[3 * slice..].iter().all(|&b| b == 17),
            "{mode:?}: slice 3 changed"
        );
    }
}

#[test]
#[ignore = "requires host Vulkan; one layered GS draw over several GS waves writes each triangle into the slice its copy shader selects"]
fn layered_copy_draw_writes_each_primitive_to_its_layer() {
    // 70 triangles in 64 cells (the last six reuse cells on another layer), layer i % 3
    // of a four-slice view: slice 3 stays untouched. A 64-lane GS wave and a 6-lane one,
    // so the second wave's layers come from the cumulative journal.
    let layer_of = |i: usize| (i % 3) as u32;
    let vertices: Vec<[f32; 4]> = (0..70)
        .flat_map(|i| layered(cell_triangle(i), [layer_of(i); 3]))
        .collect();
    for (tile, pitch, height) in SLICED {
        let l = parent_layout(tile, pitch, height);
        let slice = l.slice_bytes() as usize;
        for mode in [draw::GpuMode::Faithful, draw::GpuMode::Resident] {
            let d = scene_sized(
                Some(&LAYER_TRI),
                4,
                &vertices,
                &[],
                &layered_state(tile, pitch, height, 0, 3),
                draw_ref_vs,
                4 * slice,
            );
            let (actual, sum) = render_sized(&d, mode, 4 * slice);
            assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0), "{mode:?}");
            for layer in 0..3u32 {
                let reference: Vec<[f32; 4]> = (0..70)
                    .filter(|&i| layer_of(i) == layer)
                    .flat_map(cell_triangle)
                    .map(|v| [v[0], v[1], 0.0, 1.0])
                    .collect();
                let one = scene_sized(
                    None,
                    4,
                    &[],
                    &reference,
                    &target_state(tile, pitch, height, 0, 0),
                    draw_ref_vs,
                    slice,
                );
                let (expected, sum) = render_sized(&one, mode, slice);
                assert_eq!((sum.executed_draws, sum.skipped_draws), (1, 0));
                assert_ne!(expected, vec![17; slice]);
                let what = format!("slot {tile} layer {layer} {mode:?}");
                assert_slice(&l, &actual, layer, &expected, &what);
            }
            assert!(
                actual[3 * slice..].iter().all(|&b| b == 17),
                "slot {tile} {mode:?}: slice 3 changed"
            );
        }
    }
}
