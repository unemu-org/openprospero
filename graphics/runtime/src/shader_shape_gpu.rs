// SPDX-License-Identifier: BSD-2-Clause
//! Optional GPU costs for the authored shape cases. Driver timestamps cover a
//! six-vertex fullscreen draw at the bead's extent, excluding CPU compilation.
use super::*;
use opgpu_gcn_spirv::{
    rspirv::{binary::Assemble, dr::Operand, spirv::*},
    Spv,
};
use std::sync::Arc;

pub(super) fn fullscreen_vertex() -> Vec<u32> {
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
    let lo = s.f32c((-1f32).to_bits());
    let hi = s.f32c(1f32.to_bits());
    let mut xy = [lo; 2];
    for (axis, vertices) in [[1, 4, 5], [2, 3, 5]].iter().enumerate() {
        for &i in vertices {
            let k = s.u32c(i);
            let yes = s.cmp(Op::IEqual, index, k).unwrap();
            xy[axis] = s.select(s.t.f32, yes, hi, xy[axis]).unwrap();
        }
    }
    let zero = s.f32c(0);
    let value =
        s.b.composite_construct(f4, None, [xy[0], xy[1], zero, hi])
            .unwrap();
    s.store(position, value).unwrap();
    s.b.ret().unwrap();
    s.b.end_function().unwrap();
    s.b.entry_point(ExecutionModel::Vertex, main, "main", [vertex, position]);
    s.b.module().assemble()
}

#[test]
fn authored_fullscreen_vertex_validates_without_a_gpu() {
    let words = fullscreen_vertex();
    validate(&words);
    assert_eq!(SpirvShape::from_words(&words).unwrap().loops, 0);
}

fn costs(
    gpu: &opgpu_vulkan::Vk,
    vs: &[u32],
    name: &str,
    compiled: &Compilation,
    abi: &GraphicsAbi,
    spill: bool,
    scalar: u32,
) {
    costs_with_textures(gpu, vs, name, compiled, abi, spill, scalar, None)
}

#[allow(clippy::too_many_arguments)]
fn costs_with_textures(
    gpu: &opgpu_vulkan::Vk,
    vs: &[u32],
    name: &str,
    compiled: &Compilation,
    abi: &GraphicsAbi,
    spill: bool,
    scalar: u32,
    provided: Option<&[opgpu_vulkan::TextureBinding]>,
) {
    const WIDTH: u32 = 1920;
    const HEIGHT: u32 = 1088;
    const L2: usize = 262144;
    const DATA: usize = 524288;
    const CONTROL: usize = 1048576;
    let mut heap = gpu.heap(2 * CONTROL).unwrap();
    let aligned = heap.aligned_offset();
    let base = heap.address() + aligned as u64;
    let mut memory = vec![0u8; 2 * CONTROL];
    memory[..8].copy_from_slice(&(base + L2 as u64).to_le_bytes());
    // One fully readable guest range at 0x10000..0x50000. Zero coverage entries
    // mean complete pages. Metadata/pixels are synthetic and process-local.
    for page in 0..64usize {
        let at = L2 + (16 + page) * 8;
        let entry = (base + (DATA + page * 4096) as u64) | 1;
        memory[at..at + 8].copy_from_slice(&entry.to_le_bytes());
    }
    for rgba in memory[DATA..DATA + 262144].chunks_exact_mut(4) {
        rgba.copy_from_slice(&[128, 64, 32, 255]);
    }
    let mut user = [0u32; 13];
    user[12] = scalar;
    if let Some(b) = abi.images.values().next() {
        user[..8].copy_from_slice(b.resources[0].words());
        user[8..12].copy_from_slice(&b.samplers[0].words());
    } else if compiled.shape.lowering.buffer_sites != 0 {
        user[..4].copy_from_slice(&[0x10000, 0, 16384, 4 | 5 << 3 | 6 << 6 | 7 << 9 | 10 << 15]);
    }
    for (i, word) in user.iter().enumerate() {
        memory[CONTROL + 64 + i * 4..CONTROL + 68 + i * 4].copy_from_slice(&word.to_le_bytes());
    }
    let parameters: Vec<_> = abi
        .runtime_words()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    memory[CONTROL + 128..CONTROL + 128 + parameters.len()].copy_from_slice(&parameters);
    heap.write(aligned, &memory).unwrap();
    let mut push = [0u8; 96];
    for (offset, address) in [
        (0, base),
        (8, base + CONTROL as u64),
        (24, base + CONTROL as u64 + 64),
        (72, 0x4000),
        (88, base + CONTROL as u64 + 128),
    ] {
        push[offset..offset + 8].copy_from_slice(&address.to_le_bytes());
    }
    let textures = if abi.native_images.is_empty() {
        Vec::new()
    } else {
        let pixels: Vec<_> = (0..64 * 64)
            .flat_map(|_| [128f32 / 255., 64f32 / 255., 32f32 / 255., 1.])
            .flat_map(|v| v.to_le_bytes())
            .collect();
        vec![opgpu_vulkan::TextureBinding {
            data: Arc::new(opgpu_vulkan::TextureData {
                id: u64::MAX, // reserved for this immutable benchmark image
                allocation: u64::MAX,
                bounded: true,
                width: 64,
                height: 64,
                format: opgpu_vulkan::texture_format(32, 4, 7).unwrap(),
                levels: 1,
                pixels: pixels.into(),
                tiled: None,
                shape: opgpu_vulkan::TextureShape::PLAIN,
            }),
            sampler: opgpu_vulkan::TextureSampler {
                compare: None,
                max_anisotropy: 0,
                linear: false,
                mag_linear: false,
                address: [2; 3],
                border: 0,
                integer: false,
                max_level: 0,
                mip_linear: false,
            },
        }]
    };
    let alternate;
    let ps = if spill {
        alternate = crate::spill::register_array(&compiled.words).unwrap();
        &alternate
    } else {
        &compiled.words
    };
    let key = fingerprint(ps);
    let info = opgpu_vulkan::Draw {
        profile_key: key,
        guest_key: 0,
        raster_discard: false,
        pipeline_fallback: Some(crate::spill::register_array),
        vs,
        ps,
        push: &push,
        width: WIDTH,
        height: HEIGHT,
        viewport: [0., 0., WIDTH as f32, HEIGHT as f32],
        depth: [0., 1.],
        scissor: [0, 0, WIDTH, HEIGHT],
        cull: 0,
        clockwise: false,
        write_mask: 15,
        count: 6,
        instances: 1,
        blend: Default::default(),
        blend_constants: [0.; 4],
        depth_buffer: None,
        textures: [&[], provided.unwrap_or(&textures)],
    };
    let mut pixels = vec![0u8; WIDTH as usize * HEIGHT as usize * 4];
    let mut samples = Vec::new();
    let before_spills = gpu.pipeline_stats().spill_attempts;
    for pass in 0..6 {
        gpu.begin_submit();
        gpu.load_target(WIDTH, HEIGHT, &pixels).unwrap();
        heap.write(aligned + CONTROL, &[0; 4]).unwrap();
        let before = gpu.phase_stats().gpu_draw_ns;
        gpu.draw_resident(&info).unwrap();
        let result = gpu.finish_batch(&mut pixels).unwrap();
        assert!(
            result.flags.iter().all(|&f| f == 0),
            "{name}: synthetic draw fault"
        );
        let ns = gpu.phase_stats().gpu_draw_ns - before;
        assert!(ns > 0, "GPU timestamps unavailable");
        if pass >= 3 {
            samples.push(ns);
        }
    }
    samples.sort_unstable();
    eprintln!("synthetic_gpu_routes case={name} native_sample_sites={} compact_native_sites={} hybrid_sample_sites={} software_sample_sites={}", compiled.shape.lowering.native_samples, compiled.shape.lowering.compact_native_sites, compiled.shape.lowering.hybrid_samples, compiled.shape.lowering.software_samples);
    eprintln!("synthetic_gpu case={name} profile_key={key:016x} extent={WIDTH}x{HEIGHT} vertices=6 spirv_bytes={} requested_spill={spill} driver_spill_attempts={} warmup=3 measured=3 median_gpu_ns={}", ps.len() * 4, gpu.pipeline_stats().spill_attempts - before_spills, samples[1]);
}

#[test]
#[ignore = "requires headless Vulkan and OPGPU_GPU_TIMESTAMPS=1; authored shaders only"]
fn synthetic_shape_gpu_costs() {
    assert!(
        std::env::var_os("OPGPU_GPU_TIMESTAMPS").is_some(),
        "set OPGPU_GPU_TIMESTAMPS=1"
    );
    let gpu =
        opgpu_vulkan::Vk::new().expect("headless Vulkan for authored shader cost measurements");
    eprintln!("synthetic_gpu device={}", gpu.name);
    gpu.set_deferred(true);
    let vs = fullscreen_vertex();
    for (name, last, linear, candidates, hybrid, count) in [
        ("software_point", 0, false, 1, false, 1),
        ("software_linear", 0, true, 1, false, 1),
        ("software_four_mips", 3, true, 1, false, 1),
        ("software_four_candidates", 0, true, 4, false, 1),
        ("software_four_sites", 0, true, 1, false, 4),
        ("hybrid_linear", 0, true, 1, true, 1),
    ] {
        let (code, sites) = image_code(count);
        let mut a = image_abi(&sites, last, linear, candidates, hybrid);
        let c = build(&code, &mut a);
        costs(&gpu, &vs, name, &c, &a, false, 0);
    }
    let mut atlas = routes::atlas_case();
    for name in ["native_atlas", "hybrid_atlas"] {
        if name == "hybrid_atlas" {
            // Mixed min/mag forces the exact hybrid contract. Mip-disabled
            // sampling still selects the same linear mag filter at mip zero.
            let mut sampler = atlas.bindings.samplers[0].words();
            sampler[2] &= !(1 << 22);
            atlas.bindings.samplers[0] = Sampler::new(sampler).unwrap();
        }
        let (compiled, a, textures) = routes::compile_case_tiling(&atlas, true, true);
        assert_eq!(
            compiled.shape.lowering.native_samples,
            usize::from(name == "native_atlas")
        );
        assert_eq!(
            compiled.shape.lowering.hybrid_samples,
            usize::from(name == "hybrid_atlas")
        );
        assert_eq!(compiled.shape.lowering.software_samples, 0);
        assert_eq!(
            compiled.shape.lowering.compact_native_sites,
            usize::from(name == "native_atlas")
        );
        assert_eq!(
            textures[0].data.tiled.as_ref().unwrap().plan.output_bytes(),
            67108864
        );
        costs_with_textures(&gpu, &vs, name, &compiled, &a, false, 0, Some(&textures));
    }
    for (name, code, scalar) in [
        ("loop_4", loop_code(4, false), 0.01f32.to_bits()),
        ("loop_64", loop_code(64, false), 0.01f32.to_bits()),
        ("straight_line_64", loop_code(64, true), 0.01f32.to_bits()),
        ("duplicated_tail", tail_code(), 1),
    ] {
        let mut a = abi();
        let c = build(&code, &mut a);
        costs(&gpu, &vs, name, &c, &a, false, scalar);
        if name == "straight_line_64" {
            costs(&gpu, &vs, "register_array_spill", &c, &a, true, scalar);
        }
    }
}
