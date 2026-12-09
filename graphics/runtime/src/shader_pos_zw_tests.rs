// SPDX-License-Identifier: BSD-2-Clause
//! `POS_Z_FLOAT` / `POS_W_FLOAT` launch inputs (S35, `docs/research/s35-ps-pos-zw.md`).
//! Authored shaders only. The GPU test draws a tilted perspective triangle and
//! compares the raw POS_Z / POS_W VGPRs with the GCN definitions: window depth
//! interpolated linearly in screen space, and the perspective-interpolated clip W.
use super::*;
use opgpu_gcn_spirv::{
    rspirv::{binary::Assemble, dr::Operand, spirv::*},
    Spv,
};

/// PERSP_CENTER (v0, v1), POS_Z_FLOAT (v2), POS_W_FLOAT (v3).
const ENA: u32 = 0xc02;
/// exp mrt0 v2, v3, v2, v3 done vm.
const EXPORT_ZW: [u32; 2] = [0xf800_180f, 0x0302_0302];

fn zw_abi(ena: u32, addr: u32) -> GraphicsAbi {
    let shader = Shader {
        stage: Stage::Ps,
        addr: 0x4000,
        rsrc1: 0x002c_0000 | 7 | (3 << 6),
        rsrc2: 13 << 1,
        user_data: vec![0; 13],
    };
    let launch = launch::pixel(shader.rsrc1, shader.rsrc2, ena, addr).unwrap();
    GraphicsAbi::new(shader, launch, 9, true)
}

/// The same launch with one interpolated parameter, so the PS is not `no_params`.
fn zw_abi_params(ena: u32) -> GraphicsAbi {
    let mut a = zw_abi(ena, ena);
    a.no_params = false;
    a.with_io(opgpu_drawstate::state::ShaderIo {
        vs_out_config: 0,
        pos_format: 4,
        ps_input_ena: ena,
        ps_input_addr: ena,
        ps_in_control: 1,
        baryc_cntl: 0,
        z_format: 0,
        col_format: 9,
        ps_input_cntl: [0; 32],
        primitive_id_en: 0,
    })
}

fn zw_code() -> Vec<u32> {
    let mut code = EXPORT_ZW.to_vec();
    code.push(END);
    code
}

#[test]
fn pos_z_and_pos_w_compile_from_fragcoord() {
    let c = build(&zw_code(), &mut zw_abi(ENA, ENA));
    use opgpu_gcn_spirv::rspirv::dr::load_words;
    let module = load_words(&c.words).unwrap();
    let ops: Vec<_> = module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .map(|i| i.class.opcode)
        .collect();
    // 1 / FragCoord.w gives POS_W; FragCoord.z is passed through.
    assert_eq!(ops.iter().filter(|&&o| o == Op::FDiv).count(), 1);
    assert!(module
        .annotations
        .iter()
        .any(|a| a.operands.contains(&Operand::BuiltIn(BuiltIn::FragCoord))));
}

#[test]
fn other_launch_groups_keep_named_refusals() {
    // POS_Z (v0), POS_W (v1), FRONT_FACE (v2), ANCILLARY (v3), POS_FIXED_PT (v4).
    let ena = (1 << 10) | (1 << 11) | (1 << 12) | (1 << 13) | (1 << 15);
    for (reg, refusal) in [
        (3, "PS system input (ANCILLARY)"),
        (4, "PS system input (POS_FIXED_PT)"),
    ] {
        // v_mov_b32 v4, v{reg}; exp mrt0 v4..v7.
        let code = vec![0x7e08_0300 | reg, 0xf800_180f, 0x0404_0404, END];
        let p = Program::build(&code, Kind::Shader).unwrap();
        let mut a = zw_abi_params(ena);
        let e = compile_full_shape(&p, &BTreeMap::new(), &mut a, &Options::default())
            .err()
            .expect("refused");
        assert!(format!("{e:?}").contains(refusal), "{e:?}");
    }
    // POS_Z (v0) and POS_W (v1) still compile in that packing, with and
    // without interpolated parameters.
    let code = vec![0xf800_180f, 0x0001_0100, END];
    build(&code, &mut zw_abi(ena, ena));
    build(&code, &mut zw_abi_params(ena));
}

/// Window positions on the subpixel grid; clip coordinates exact in f32.
const TRIANGLE: [([f32; 2], f32, f32); 3] = [
    // (framebuffer x/y, z_ndc, clip w)
    ([4., 4.], 0.125, 1.0),
    ([60., 8.], 0.75, 4.0),
    ([8., 62.], 0.4375, 2.5),
];
const SIZE: u32 = 64;

fn clip(v: ([f32; 2], f32, f32)) -> [f32; 4] {
    let ([x, y], z, w) = v;
    let ndc = |p: f32| p / (SIZE as f32 / 2.) - 1.;
    [ndc(x) * w, ndc(y) * w, z * w, w]
}

fn triangle_vertex() -> Vec<u32> {
    let mut s = Spv::new();
    let vertex = s.global(s.t.u32, StorageClass::Input);
    s.b.decorate(
        vertex,
        Decoration::BuiltIn,
        [Operand::BuiltIn(BuiltIn::VertexIndex)],
    );
    let f4 = s.b.type_vector(s.t.f32, 4);
    let position = s.global(f4, StorageClass::Output);
    s.b.decorate(
        position,
        Decoration::BuiltIn,
        [Operand::BuiltIn(BuiltIn::Position)],
    );
    let ty = s.b.type_function(s.t.void, []);
    let main =
        s.b.begin_function(s.t.void, None, FunctionControl::NONE, ty)
            .unwrap();
    s.b.begin_block(None).unwrap();
    let index = s.load(s.t.u32, vertex).unwrap();
    let mut components = [0; 4];
    for (axis, out) in components.iter_mut().enumerate() {
        let mut value = s.f32c(clip(TRIANGLE[0])[axis].to_bits());
        for (n, v) in TRIANGLE.iter().enumerate().skip(1) {
            let k = s.u32c(n as u32);
            let yes = s.cmp(Op::IEqual, index, k).unwrap();
            let c = s.f32c(clip(*v)[axis].to_bits());
            value = s.select(s.t.f32, yes, c, value).unwrap();
        }
        *out = value;
    }
    let value = s.b.composite_construct(f4, None, components).unwrap();
    s.store(position, value).unwrap();
    s.b.ret().unwrap();
    s.b.end_function().unwrap();
    s.b.entry_point(ExecutionModel::Vertex, main, "main", [vertex, position]);
    s.b.module().assemble()
}

#[test]
fn authored_triangle_vertex_validates_without_a_gpu() {
    validate(&triangle_vertex());
    for v in TRIANGLE {
        // Every clip coordinate is exact, so the host snaps nothing.
        let c = clip(v);
        assert_eq!(
            f64::from(c[0]),
            f64::from(v.0[0] / 32. - 1.) * f64::from(v.2)
        );
    }
}

/// `(z, w)` the GCN definitions give at the pixel centre, if inside with margin.
fn expected(x: u32, y: u32) -> Option<(f64, f64)> {
    let p = [f64::from(x) + 0.5, f64::from(y) + 0.5];
    let v: Vec<[f64; 2]> = TRIANGLE
        .iter()
        .map(|t| [f64::from(t.0[0]), f64::from(t.0[1])])
        .collect();
    let area = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])
    };
    let total = area(v[0], v[1], v[2]);
    let bary = [
        area(p, v[1], v[2]) / total,
        area(v[0], p, v[2]) / total,
        area(v[0], v[1], p) / total,
    ];
    if bary.iter().any(|&b| b < 0.01) {
        return None;
    }
    let z: f64 = (0..3).map(|i| bary[i] * f64::from(TRIANGLE[i].1)).sum();
    let inv_w: f64 = (0..3).map(|i| bary[i] / f64::from(TRIANGLE[i].2)).sum();
    Some((z, 1. / inv_w))
}

#[test]
#[ignore = "requires headless Vulkan; authored POS_Z/POS_W draw against the GCN formulas"]
fn pos_z_and_pos_w_match_gcn_definitions_on_a_perspective_triangle() {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan for the authored POS_Z/W draw");
    let format = opgpu_vulkan::ColourFormat::Rgba32Float;
    assert!(gpu.supports_colour(format, false), "RGBA32F target");
    let mut a = zw_abi(ENA, ENA);
    let compiled = build(&zw_code(), &mut a);
    let vs = triangle_vertex();
    const L2: usize = 262144;
    const CONTROL: usize = 2 * L2;
    let mut heap = gpu.heap(CONTROL + 16384).unwrap();
    let aligned = heap.aligned_offset();
    let base = heap.address() + aligned as u64;
    let mut memory = vec![0u8; CONTROL + 16384];
    memory[..8].copy_from_slice(&(base + L2 as u64).to_le_bytes());
    let parameters: Vec<_> = a
        .runtime_words()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    memory[CONTROL + 128..CONTROL + 128 + parameters.len()].copy_from_slice(&parameters);
    heap.write(aligned, &memory).unwrap();
    let mut push = [0u8; 96];
    for (at, address) in [
        (0, base),
        (8, base + CONTROL as u64),
        (24, base + CONTROL as u64 + 64),
        (72, 0x4000),
        (88, base + CONTROL as u64 + 128),
    ] {
        push[at..at + 8].copy_from_slice(&address.to_le_bytes());
    }
    let info = opgpu_vulkan::Draw {
        profile_key: 0,
        guest_key: 0,
        raster_discard: false,
        pipeline_fallback: Some(crate::spill::register_array),
        vs: &vs,
        ps: &compiled.words,
        push: &push,
        width: SIZE,
        height: SIZE,
        viewport: [0., 0., SIZE as f32, SIZE as f32],
        depth: [0., 1.],
        scissor: [0, 0, SIZE, SIZE],
        cull: 0,
        clockwise: false,
        write_mask: 15,
        count: 3,
        instances: 1,
        blend: Default::default(),
        blend_constants: [0.; 4],
        depth_buffer: None,
        textures: [&[], &[]],
    };
    gpu.set_deferred(true);
    gpu.begin_submit();
    let mut pixels = vec![0u8; (SIZE * SIZE * 16) as usize];
    gpu.load_target_format(format, SIZE, SIZE, &pixels).unwrap();
    gpu.draw_resident(&info).unwrap();
    let result = gpu.finish_batch(&mut pixels).unwrap();
    assert!(result.flags.iter().all(|&f| f == 0), "authored draw fault");
    let texel = |x: u32, y: u32, c: usize| {
        let at = ((y * SIZE + x) * 16) as usize + c * 4;
        f32::from_le_bytes(pixels[at..at + 4].try_into().unwrap())
    };
    let (mut inside, mut z_err, mut w_err) = (0, 0f64, 0f64);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let Some((z, w)) = expected(x, y) else {
                continue;
            };
            inside += 1;
            let (gz, gw) = (f64::from(texel(x, y, 0)), f64::from(texel(x, y, 1)));
            // Both channels repeat in B/A: the export reached the target unchanged.
            assert_eq!(texel(x, y, 2).to_bits(), texel(x, y, 0).to_bits());
            assert_eq!(texel(x, y, 3).to_bits(), texel(x, y, 1).to_bits());
            z_err = z_err.max((gz - z).abs());
            w_err = w_err.max(((gw - w) / w).abs());
        }
    }
    eprintln!(
        "pos_zw device={} inside={inside} max_abs_z_err={z_err:e} max_rel_w_err={w_err:e}",
        gpu.name
    );
    assert!(inside > 600, "{inside} covered pixels");
    // Host interpolation precision only; a wrong mapping (W vs 1/W, z_ndc vs
    // clip z, a sample offset) is off by orders of magnitude more.
    assert!(z_err < 1e-5, "POS_Z max abs error {z_err:e}");
    assert!(w_err < 1e-5, "POS_W max rel error {w_err:e}");
}
