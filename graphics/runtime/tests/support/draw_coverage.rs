// SPDX-License-Identifier: BSD-2-Clause
//! Public authored fixtures for op-xe1.25 step 2; no external capture needed.
use super::*;
use opgpu_drawstate::{regs::reg, state::DrawPacket};
use opgpu_runtime::dump::{self, Dump, Record};

fn anisotropic_fixture(ratio: u32, stripes: bool) -> Dump {
    let mut dump = textured_fixture(false, 8);
    let sampler = [
        2 | 2 << 3 | 1 << 12 | ratio << 9 | (ratio >> 1) << 16 | ratio << 21,
        if ratio == 0 { 0 } else { (ratio + 6) << 24 },
        3 << 20 | 3 << 22,
        0,
    ];
    page_mut(&mut dump, 0)[3104..3120].copy_from_slice(&opgpu_pm4::words::to_bytes(&sampler));
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0);
    if stripes {
        // Eight texels per pixel horizontally, one vertically. A genuine 8:1
        // footprint must average alternating texels, rather than point-fetch
        // every eighth texel. Stay far from clamp edges in the pixel checks.
        for (n, u) in [0f32, 8., 0., 8.].into_iter().enumerate() {
            let at = 4096 + n * 32 + 16;
            page_mut(&mut dump, 0)[at..at + 4].copy_from_slice(&u.to_le_bytes());
        }
        let texture = page_mut(&mut dump, 3);
        for y in 0..64 {
            for x in 0..64 {
                let at = (y * 64 + x) * 4;
                texture[at..at + 4].copy_from_slice(if x % 2 == 0 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 0, 255, 255]
                });
            }
        }
    }
    dump
}

// The fixture's negative viewport Y reverses texture V, and CB comp_swap=1
// publishes BGRA bytes. These are interior points in four constant regions.
const ANISO_POINTS: [(u32, u32, [u8; 4]); 4] = [
    (8, 8, [255, 0, 0, 255]),
    (55, 8, [255, 255, 255, 255]),
    (8, 55, [0, 0, 255, 255]),
    (55, 55, [0, 255, 0, 255]),
];

fn sampler_filter_fixture(ratio: u32, xy: [u32; 2], scale: f32, tile: u32) -> Dump {
    let mut dump = textured_fixture(false, tile);
    // A ratio-only disable leaves the old anisotropic tuning fields intact.
    let tuning = if ratio == 0 { 4 } else { ratio };
    let sampler = [
        2 | 2 << 3 | 1 << 12 | ratio << 9 | (tuning >> 1) << 16 | tuning << 21,
        0,
        xy[0] << 20 | xy[1] << 22,
        0,
    ];
    page_mut(&mut dump, 0)[3104..3120].copy_from_slice(&opgpu_pm4::words::to_bytes(&sampler));
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0);
    for (n, uv) in [[0f32, 0.], [scale, 0.], [0., scale], [scale, scale]]
        .into_iter()
        .enumerate()
    {
        let at = 4096 + n * 32 + 16;
        page_mut(&mut dump, 0)[at..at + 8].copy_from_slice(&opgpu_pm4::words::to_bytes(&[
            (uv[0] + 0.013).to_bits(),
            (uv[1] + 0.019).to_bits(),
        ]));
    }
    let words: Vec<_> = page_mut(&mut dump, 0)[3072..3104]
        .chunks_exact(4)
        .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
        .collect();
    let resource = opgpu_gcn_spirv::image::Resource::new(&words).unwrap();
    let texture = page_mut(&mut dump, 3);
    for y in 0..64 {
        for x in 0..64 {
            let at = resource.surface().levels[0].layout.offset(x, y, 0) as usize;
            texture[at..at + 4].copy_from_slice(&[
                (x % 8 * 255 / 7) as u8,
                (y % 8 * 255 / 7) as u8,
                ((x + y) % 8 * 255 / 7) as u8,
                255,
            ]);
        }
    }
    dump
}

fn ordinary_sampler_reference(mut dump: Dump) -> Dump {
    let page = page_mut(&mut dump, 0);
    let word = u32::from_le_bytes(page[3112..3116].try_into().unwrap());
    page[3104..3108].copy_from_slice(&(2u32 | 2 << 3 | 1 << 12).to_le_bytes());
    page[3112..3116].copy_from_slice(&(word & !((2 << 20) | (2 << 22))).to_le_bytes());
    dump
}

#[test]
fn inactive_anisotropy_matches_ordinary_cpu_sampling_and_shader_structure() {
    for ratio in 0..=4 {
        for mag in 0..if ratio == 0 { 4 } else { 2 } {
            for min in 0..if ratio == 0 { 4 } else { 2 } {
                let dump = sampler_filter_fixture(ratio, [mag, min], 4., 14);
                let reference = ordinary_sampler_reference(dump.clone());
                let (runtime, pages, states) = rectangle_capture_states(&dump);
                let (base, ram, draws) = rectangle_capture_states(&reference);
                let d = states.last().unwrap();
                let expected =
                    draw_probe::colours(&base.device.mappings, &ram, draws.last().unwrap());
                let got = draw_probe::colours(&runtime.device.mappings, &pages, d);
                assert_eq!(
                    got.points
                        .iter()
                        .map(|p| (p.xy, p.rgba.map(f32::to_bits)))
                        .collect::<Vec<_>>(),
                    expected
                        .points
                        .iter()
                        .map(|p| (p.xy, p.rgba.map(f32::to_bits)))
                        .collect::<Vec<_>>(),
                    "ratio={ratio} mag={mag} min={min}"
                );
                let modules = compile_key_modules_profile(&runtime, &pages, d, true);
                let baseline =
                    compile_key_modules_profile(&base, &ram, draws.last().unwrap(), true);
                assert_eq!(
                    modules[1].0, baseline[1].0,
                    "effective filter modes must share shader structure"
                );
                validate(&modules[1].0, "ordinary-ratio-normalization");
            }
        }
    }
}

#[test]
fn native_anisotropic_min_and_mag_filters_translate_independently() {
    let mut samplers = std::collections::HashSet::new();
    for mag in 2u32..4 {
        for min in 2..4 {
            let dump = sampler_filter_fixture(2, [mag, min], 4., 8);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            let d = states.last().unwrap();
            let shader = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
            let program =
                opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
                    .unwrap();
            let images = opgpu_runtime::textures::discover(
                &runtime.device.mappings,
                &pages,
                2,
                shader,
                &program,
                &[],
            )
            .unwrap();
            let mut cache = opgpu_runtime::native_textures::Cache::default();
            let (_, bindings) = cache.plan(
                &images,
                &program,
                &runtime.device.mappings,
                &pages,
                2,
                |_, _, _, _| true,
            );
            assert_eq!(bindings.len(), 1);
            let sampler = bindings[0].sampler;
            assert_eq!(
                (sampler.max_anisotropy, sampler.mag_linear, sampler.linear),
                (4, mag & 1 != 0, min & 1 != 0)
            );
            samplers.insert(sampler);
            let modules = compile_key_modules_profile(&runtime, &pages, d, true);
            validate(&modules[1].0, "independent-anisotropic-filters");
        }
    }
    assert_eq!(
        samplers.len(),
        4,
        "sampler cache identities must retain both filters"
    );
    for xy in [[0, 2], [2, 0], [1, 3], [3, 1]] {
        assert_refusal_preserves_pixels_and_eop(
            sampler_filter_fixture(2, xy, 1., 8),
            "sampler mixed anisotropic/isotropic filters",
        );
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; all 1:1 XY aliases and inactive ratios, min/mag selection, linear and macro tiled textures"]
fn gpu_sampler_inactive_anisotropy_matches_ordinary_pixels() {
    let mut engine = Default::default();
    let mut failures = Vec::new();
    for tile in [8, 14] {
        for scale in [0.25f32, 4.] {
            for ratio in 0..=4 {
                for mag in 0..if ratio == 0 { 4 } else { 2 } {
                    for min in 0..if ratio == 0 { 4 } else { 2 } {
                        let dump = sampler_filter_fixture(ratio, [mag, min], scale, tile);
                        let (expected, next) =
                            hybrid_run_pixels(ordinary_sampler_reference(dump.clone()), engine);
                        let (got, next) = hybrid_run_pixels(dump, next);
                        engine = next;
                        let changed = got.iter().zip(&expected).filter(|(a, b)| a != b).count();
                        if changed != 0 {
                            failures.push(format!("tile={tile} scale={scale} ratio={ratio} mag={mag} min={min}: {changed} bytes"));
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; all four native anisotropic nearest/linear min/mag combinations"]
fn gpu_sampler_independent_anisotropic_min_mag_filters() {
    let mut engine = Default::default();
    for mag in 2u32..4 {
        for min in 2..4 {
            let mut dump = anisotropic_fixture(2, false);
            page_mut(&mut dump, 0)[3112..3116]
                .copy_from_slice(&(mag << 20 | min << 22).to_le_bytes());
            let (pixels, next) = hybrid_run_pixels(dump, engine);
            engine = next;
            assert!(engine.native_texture_stats().native_sites > 0);
            for (x, y, expected) in ANISO_POINTS {
                let at = ((y * 64 + x) * 4) as usize;
                assert_eq!(
                    &pixels[at..at + 4],
                    &expected,
                    "mag={mag} min={min} {x},{y}"
                );
            }
        }
    }
}

#[test]
fn anisotropy_profile_maps_ratios_and_emits_explicit_quad_gradients() {
    use opgpu_gcn_spirv::rspirv::{
        dr::Operand,
        spirv::{ImageOperands, Op},
    };
    for (ratio, tuning) in
        (0..=4).flat_map(|ratio| [(ratio, None), (ratio, Some([0, 0])), (ratio, Some([7, 63]))])
    {
        let mut dump = anisotropic_fixture(ratio, false);
        // ADR-019's accepted threshold/bias gap must retain the guest ratio
        // through admission, native sampler planning and shader lowering.
        if let Some([threshold, bias]) = tuning {
            let page = page_mut(&mut dump, 0);
            let word = u32::from_le_bytes(page[3104..3108].try_into().unwrap());
            let word = (word & !((7 << 16) | (63 << 21))) | threshold << 16 | bias << 21;
            page[3104..3108].copy_from_slice(&word.to_le_bytes());
        }
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let shader = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
        let program =
            opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
                .unwrap();
        let bindings = opgpu_runtime::textures::discover(
            &runtime.device.mappings,
            &pages,
            2,
            shader,
            &program,
            &[],
        )
        .unwrap();
        let mut cache = opgpu_runtime::native_textures::Cache::default();
        let (routes, native) = cache.plan(
            &bindings,
            &program,
            &runtime.device.mappings,
            &pages,
            2,
            |_, _, _, _| true,
        );
        assert_eq!(native.len(), 1);
        assert_eq!(routes.len(), 1);
        assert_eq!(
            native[0].sampler.max_anisotropy,
            if ratio == 0 { 0 } else { 1 << ratio }
        );
        assert_eq!(native[0].sampler.linear, ratio != 0);
        assert_eq!(native[0].sampler.mag_linear, ratio != 0);
        let modules = compile_key_modules_profile(&runtime, &pages, d, true);
        let module = opgpu_gcn_spirv::rspirv::dr::load_words(&modules[1].0).unwrap();
        assert_eq!(
            module.all_inst_iter().any(|i| {
                i.class.opcode == Op::ImageSampleExplicitLod
                && i.operands.iter().any(
                    |o| matches!(o, Operand::ImageOperands(v) if v.contains(ImageOperands::GRAD))
                )
            }),
            ratio != 0
        );
        for (words, _) in modules {
            validate(&words, "native-anisotropic-gradients");
        }
    }
    // Independently check the pixel oracle using the CPU's ordinary point
    // sampler. Anisotropy cannot change these constant regions at unit scale.
    let mut dump = anisotropic_fixture(0, false);
    page_mut(&mut dump, 0)[3104..3120].copy_from_slice(&opgpu_pm4::words::to_bytes(&[
        2 | 2 << 3 | 1 << 12,
        0,
        0,
        0,
    ]));
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let queries = ANISO_POINTS.map(|(x, y, _)| [x, y]);
    let cpu = draw_probe::colours_at(
        &runtime.device.mappings,
        &pages,
        states.last().unwrap(),
        Some(&queries),
    );
    assert_eq!(cpu.points.len(), 4);
    for (x, y, expected) in ANISO_POINTS {
        let p = cpu.points.iter().find(|p| p.xy == [x, y]).unwrap();
        let bgra = [2, 1, 0, 3].map(|k| (p.rgba[k] * 255.).round() as u8);
        assert_eq!(bgra, expected, "CPU pixel oracle {x},{y}");
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; native anisotropic samplers, quad gradients and minified stripe pixel checks"]
fn gpu_anisotropic_sampling_ratios_and_minified_footprint() {
    for ratio in 0..=4 {
        let (pixels, engine) =
            hybrid_run_pixels(anisotropic_fixture(ratio, false), Default::default());
        assert!(engine.native_texture_stats().native_sites > 0);
        for (x, y, expected) in ANISO_POINTS {
            let (x, y) = (x as usize, y as usize);
            assert_eq!(
                &pixels[(y * 64 + x) * 4..(y * 64 + x + 1) * 4],
                &expected,
                "ratio={ratio} at {x},{y}"
            );
        }
    }
    let (pixels, _) = hybrid_run_pixels(anisotropic_fixture(3, true), Default::default());
    // Vulkan deliberately leaves the anisotropic tap kernel implementation
    // dependent. Check the footprint's mean with a bounded tolerance rather
    // than pretending its individual taps are a GFX7 bit-exact oracle.
    for (x, y) in [(2, 8), (3, 16), (4, 32), (5, 48)] {
        let p = &pixels[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
        assert!(
            (i32::from(p[0]) - 128).abs() <= 20 && (i32::from(p[2]) - 128).abs() <= 20,
            "footprint at {x},{y}: {p:?}"
        );
        assert_eq!((p[1], p[3]), (0, 255));
    }
}

/// An 8x anisotropic, mip-point sampler over a four-level RGBA8 chain
/// (S35 ln25). Texture coordinates span `scale` texels per pixel on both axes,
/// so the footprint is isotropic and selects level log2(scale), clamped to
/// the last level. Levels past zero are constant (`CHAIN_COLOURS`), so the
/// implementation-dependent tap kernel cannot change the expected pixel.
fn anisotropic_chain_fixture(scale: f32) -> Dump {
    let mut dump = super::textured_chain_fixture(false, 8, 64, 64, 4);
    let ratio = 3;
    let sampler = [
        2 | 2 << 3 | 1 << 12 | ratio << 9 | (ratio >> 1) << 16 | ratio << 21,
        (15 * 256) << 12 | (ratio + 6) << 24,
        3 << 20 | 3 << 22 | 1 << 26,
        0,
    ];
    page_mut(&mut dump, 0)[3104..3120].copy_from_slice(&opgpu_pm4::words::to_bytes(&sampler));
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0);
    for (n, uv) in [[0f32, 0.], [scale, 0.], [0., scale], [scale, scale]]
        .into_iter()
        .enumerate()
    {
        let at = 4096 + n * 32 + 16;
        page_mut(&mut dump, 0)[at..at + 8].copy_from_slice(&opgpu_pm4::words::to_bytes(&[
            uv[0].to_bits(),
            uv[1].to_bits(),
        ]));
    }
    dump
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; anisotropic sampling selects levels of a native RGBA8 mip chain"]
fn gpu_anisotropic_mip_chain_selects_the_footprint_level() {
    for (scale, level) in [(2f32, 1usize), (4., 2), (8., 3), (32., 3)] {
        let (pixels, engine) =
            hybrid_run_pixels(anisotropic_chain_fixture(scale), Default::default());
        assert!(engine.native_texture_stats().native_sites > 0);
        // CB comp_swap=1 publishes BGRA bytes.
        let [r, g, b, a] = super::CHAIN_COLOURS[level];
        for (x, y) in [(8usize, 8usize), (40, 20), (20, 50), (55, 55)] {
            assert_eq!(
                &pixels[(y * 64 + x) * 4..(y * 64 + x + 1) * 4],
                &[b, g, r, a],
                "scale={scale} at {x},{y}"
            );
        }
    }
}

fn state_refusal(dump: &Dump) -> Option<&'static str> {
    let (regs, packets, draw) = rectangle_capture_snapshots(dump).2.pop().unwrap();
    opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw)
}

fn rect_count_fixture(count: u32) -> Dump {
    let mut dump = rect_fixture(false, false);
    use opgpu_pm4::{header::pkt3, opcode};
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        words[at + 1] = count;
    });
    let complete = count / 3 * 3;
    let vertices = page_mut(&mut dump, 0)[512..560].repeat((complete / 3) as usize);
    page_mut(&mut dump, 0)[512..512 + vertices.len()].copy_from_slice(&vertices);
    // Trailing vertices have no valid descriptor records: expansion must drop
    // them, rather than invoking the VS and then discarding its exports.
    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 2, complete);
    dump
}

#[test]
fn incomplete_rectangles_are_empty_before_shader_or_attachment_reads() {
    for count in [1, 2] {
        let mut dump = rect_count_fixture(count);
        // Deliberately invalid programs prove no device or shader fetch occurs.
        edit_register(&mut dump, reg::SPI_SHADER_PGM_LO_VS, 0xdead0000);
        assert_refusal_preserves_pixels_and_eop(dump, "skipped_empty_draw");
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; complete RECTLIST triples render and trailing vertices are never fetched"]
fn gpu_rectlist_ignores_incomplete_trailing_vertices() {
    let expected = execute_synthetic_pixels(rect_count_fixture(3));
    for count in [4, 5, 6, 7, 8] {
        assert_eq!(
            execute_synthetic_pixels(rect_count_fixture(count)),
            expected,
            "count={count}"
        );
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; RECTLIST coverage is independent of face culling and facing bits"]
fn gpu_rectlist_never_face_culls() {
    let expected = execute_synthetic_pixels(rect_fixture(false, false));
    for state in 0..8 {
        let mut dump = rect_fixture(false, false);
        inject_setup_context(&mut dump, &[(reg::PA_SU_SC_MODE_CNTL, state)]);
        assert_eq!(
            execute_synthetic_pixels(dump),
            expected,
            "SU_SC_MODE_CNTL={state}"
        );
    }
}

#[test]
fn rectlist_nonflat_interp_mov_is_refused_before_gpu_work() {
    // One parameter export, three MOV selectors; the P0/P10/P20 basis must not
    // change to v3/negative deltas on the second synthesized triangle.
    for selector in 0..3u32 {
        let mut dump = rect_fixture(true, false);
        inject_setup_context(&mut dump, &[(reg::SPI_PS_INPUT_CNTL_0 + 1, 0)]);
        let mut words: Vec<u32> = page_mut(&mut dump, 0)[256..512]
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let at = words.iter().position(|&w| (w >> 26) == 0x32).unwrap();
        words[at] = (words[at] & !((3 << 16) | 255)) | (2 << 16) | selector;
        page_mut(&mut dump, 0)[256..512].copy_from_slice(&opgpu_pm4::words::to_bytes(&words));
        assert_refusal_preserves_pixels_and_eop(dump, "skipped_rectangle_interp_mov_nonflat");
    }
}

#[test]
fn rectlist_state_gate_defers_varying_budget_to_actual_host_limits() {
    for flat_count in [2, 3] {
        let mut dump = rect_fixture(true, false);
        inject_setup_context(
            &mut dump,
            &[
                (reg::SPI_VS_OUT_CONFIG, 6),
                (reg::SPI_PS_IN_CONTROL, 5),
                (
                    reg::SPI_PS_INPUT_CNTL_0,
                    if flat_count == 3 { 1 << 10 } else { 0 },
                ),
                (reg::SPI_PS_INPUT_CNTL_0 + 1, 1 | (1 << 10)),
                (reg::SPI_PS_INPUT_CNTL_0 + 2, 2 | (1 << 10)),
                (reg::SPI_PS_INPUT_CNTL_0 + 3, 3),
                (reg::SPI_PS_INPUT_CNTL_0 + 4, 0),
            ],
        );
        // The fixed-function gate has no host device. Interface capacity is
        // checked against its reported limits during execution.
        assert_eq!(state_refusal(&dump), None);
    }
}

#[test]
fn forced_blend_optimizations_refuse_only_when_blending_is_active() {
    for shift in [20, 23] {
        for mode in 0..8 {
            for (enable, bypass) in [(true, false), (false, false), (true, true)] {
                let mut dump = fixture::fixture();
                edit_register(
                    &mut dump,
                    reg::CB_COLOR0_INFO,
                    0x8828 | mode << shift | if bypass { 1 << 16 } else { 0 },
                );
                edit_register(
                    &mut dump,
                    reg::CB_BLEND0_CONTROL,
                    if enable { 0x65010504 } else { 0 },
                );
                let reason = state_refusal(&dump);
                assert_eq!(
                    reason,
                    if enable && !bypass && mode >= 2 {
                        Some("skipped_CB_COLOR0_INFO_BLEND_OPT")
                    } else {
                        None
                    },
                    "shift={shift} mode={mode}"
                );
                if reason.is_none() {
                    compile_frame(dump);
                }
            }
        }
    }
    let mut dump = fixture::fixture();
    edit_register(&mut dump, reg::CB_COLOR0_INFO, 0x8828 | (7 << 23));
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0x65010504);
    assert_eq!(
        state_refusal(&dump),
        Some("skipped_CB_COLOR0_INFO_BLEND_OPT")
    );
    assert_refusal_preserves_pixels_and_eop(dump, "skipped_CB_COLOR0_INFO_BLEND_OPT");
}

#[test]
#[ignore = "requires Vulkan; FORCE_OPT_DISABLE preserves ordinary blend output"]
fn gpu_force_blend_opt_disable_executes() {
    let mut baseline = fixture::fixture();
    edit_register(&mut baseline, reg::CB_BLEND0_CONTROL, 0x65010504);
    let expected = execute_synthetic_pixels(baseline.clone());
    for bits in [1 << 20, 1 << 23, (1 << 20) | (1 << 23)] {
        let mut dump = baseline.clone();
        edit_register(&mut dump, reg::CB_COLOR0_INFO, 0x8828 | bits);
        assert_eq!(execute_synthetic_pixels(dump), expected);
    }
}

fn z_only_with_unmapped_stencil(control: u32) -> Dump {
    let mut dump = d32s8(control);
    dump.records.retain(|record| match record {
        Record::Page { id: 5, .. } => false,
        Record::Message(m)
            if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 5u32.to_le_bytes() =>
        {
            false
        }
        _ => true,
    });
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_STENCIL_READ_BASE, 0xdead0001),
            (reg::DB_STENCIL_WRITE_BASE, 0xbeef0001),
            (reg::DB_STENCIL_INFO, 1 | (31 << 20)), // unused, unsupported tile index
        ],
    );
    dump
}

#[test]
fn inactive_stencil_layout_and_bases_do_not_affect_z_only_admission() {
    for control in [0x76, 0x36] {
        assert_eq!(state_refusal(&z_only_with_unmapped_stencil(control)), None);
    }
    assert_eq!(
        state_refusal(&z_only_with_unmapped_stencil(0x777)),
        Some("skipped_stencil_separate_read_write_planes")
    );
    let (source, packets, draw) = rectangle_capture_snapshots(&z_only_with_unmapped_stencil(0x76))
        .2
        .pop()
        .unwrap();
    let mut regs = opgpu_pm4::ShadowRegs::new();
    for window in opgpu_pm4::Window::ALL {
        for (r, value) in source.iter(window) {
            if ![
                reg::DB_STENCIL_INFO,
                reg::DB_STENCIL_READ_BASE,
                reg::DB_STENCIL_WRITE_BASE,
            ]
            .contains(&r)
            {
                regs.write(r, [value]).unwrap();
            }
        }
    }
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
        None,
        "unused stencil registers need not be written"
    );
    regs.write(reg::DB_DEPTH_CONTROL, [0x777]).unwrap();
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
        Some("skipped_missing_depth_target_state"),
        "an enabled stencil test still requires its format"
    );
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; Z-only draws with a declared S8 plane never resolve or read unmapped stencil"]
fn gpu_z_only_ignores_unmapped_stencil() {
    let expected = execute_synthetic_pixels(fixture::fixture());
    assert_eq!(
        execute_synthetic_pixels(z_only_with_unmapped_stencil(0x76)),
        expected
    );
    assert!(execute_synthetic_pixels(z_only_with_unmapped_stencil(0x36))
        .iter()
        .all(|&b| b == 17));
    // Keep a dirty colour attachment before entering the DB path. This forces
    // the colour/depth alias check, which must also ignore the dormant S8 VA.
    for control in [0x76, 0x36] {
        use opgpu_pm4::{header::pkt3, opcode};
        let mut dump = z_only_with_unmapped_stencil(control);
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            words.splice(
                at..at,
                [
                    pkt3(opcode::SET_CONTEXT_REG, 1, false),
                    reg::DB_DEPTH_CONTROL - 0xa000,
                    0,
                    pkt3(opcode::DRAW_INDEX_AUTO, 1, false),
                    3,
                    2,
                    pkt3(opcode::SET_CONTEXT_REG, 1, false),
                    reg::DB_DEPTH_CONTROL - 0xa000,
                    control,
                ],
            );
        });
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summary = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert_eq!(
            (summary[0].executed_draws, summary[0].skipped_draws),
            (2, 0)
        );
        assert_label_and_interrupt(&out);
        let d = captured_state(&runtime);
        let surface = opgpu_surface::resolve::color_target(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &d.targets[0],
        )
        .unwrap();
        let mut tiled = vec![0; surface.bytes as usize];
        runtime
            .device
            .mappings
            .read(&pages, 2, surface.base, &mut tiled)
            .unwrap();
        let mut pixels = vec![0; 64 * 64 * 4];
        surface.levels[0]
            .layout
            .detile(&tiled, 64, 64, 1, &mut pixels)
            .unwrap();
        assert_eq!(
            pixels, expected,
            "retained colour then Z-only control={control:x}"
        );
    }
}

#[test]
fn both_pixel_centers_admit_without_relaxing_round_or_quantization() {
    for center in [0, 1] {
        let mut dump = fractional_edge_fixture();
        edit_register(&mut dump, 0xa2f9, 0x2c | center);
        assert_eq!(state_refusal(&dump), None);
        compile_frame(dump);
        for round in [0, 1, 3] {
            let mut dump = fixture::fixture();
            edit_register(&mut dump, 0xa2f9, 0x28 | round << 1 | center);
            assert_eq!(
                state_refusal(&dump),
                Some("skipped_PA_SU_VTX_CNTL_ROUND_MODE")
            );
        }
        for quant in [0, 1, 2, 3, 4, 6, 7] {
            let mut dump = fixture::fixture();
            edit_register(&mut dump, 0xa2f9, quant << 3 | 4 | center);
            assert_eq!(
                state_refusal(&dump),
                Some("skipped_PA_SU_VTX_CNTL_QUANT_MODE")
            );
        }
    }
}

fn clear_draw(bits: u32) -> Dump {
    let mut dump = d32s8(match bits {
        1 => 0x776,
        2 => 0x773,
        _ => 0x777,
    });
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_RENDER_CONTROL, bits),
            (reg::DB_DEPTH_CLEAR, 0.75f32.to_bits()),
            (reg::DB_STENCIL_CLEAR, 0x1a5), // only CLEAR[7:0] is significant
            (reg::DB_STENCIL_CONTROL, 0),   // KEEP differs from a clear to 0xa5
            (reg::PA_SC_GENERIC_SCISSOR_TL, 0x8000_0000 | 16 | (16 << 16)),
            (reg::PA_SC_GENERIC_SCISSOR_BR, 48 | (48 << 16)),
        ],
    );
    dump
}

#[test]
fn unconditional_draw_clears_admit_and_compile_but_unknown_forms_refuse() {
    for bits in [1, 2, 3] {
        let dump = clear_draw(bits);
        assert_eq!(state_refusal(&dump), None, "clear bits={bits}");
        compile_frame(dump);
    }
    for (register, value, reason) in [
        (
            reg::DB_DEPTH_CONTROL,
            0x737,
            "skipped_depth_clear_conditional_test",
        ),
        (
            reg::DB_DEPTH_CONTROL,
            0x777 | 128,
            "skipped_depth_clear_conditional_test",
        ), // BF func=NEVER
        (
            reg::DB_DEPTH_CONTROL,
            0x773,
            "skipped_depth_clear_without_writable_target",
        ),
        (
            reg::DB_DEPTH_VIEW,
            1 << 24,
            "skipped_depth_clear_read_only_view",
        ),
        (
            reg::DB_DEPTH_VIEW,
            1 << 25,
            "skipped_depth_clear_read_only_view",
        ),
        (
            reg::DB_DEPTH_CLEAR,
            f32::NAN.to_bits(),
            "skipped_depth_clear_value_range",
        ),
        (
            reg::DB_DEPTH_CLEAR,
            1.01f32.to_bits(),
            "skipped_depth_clear_value_range",
        ),
        (
            reg::DB_STENCILREFMASK,
            0x000f_ff2a,
            "skipped_stencil_clear_write_mask",
        ),
        (
            reg::DB_SHADER_CONTROL,
            1 << 12,
            "skipped_depth_clear_shader_order",
        ),
        (reg::DB_RENDER_CONTROL, 4, "skipped_depth_render_control"),
        (0xa003, 1 << 16, "skipped_depth_clear_render_override"),
        (0xa004, 1 << 9, "skipped_depth_clear_render_override"),
    ] {
        let mut dump = clear_draw(3);
        inject_setup_context(&mut dump, &[(register, value)]);
        assert_refusal_preserves_pixels_and_eop(dump, reason);
    }
}

#[test]
fn htile_has_a_distinct_refusal_before_any_surface_access() {
    let mut dump = d32s8(0x777);
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_Z_INFO, 3 | (5 << 20) | (1 << 29)),
            (reg::DB_HTILE_DATA_BASE, 0x12340),
            (reg::DB_HTILE_SURFACE, 0),
        ],
    );
    assert_refusal_preserves_pixels_and_eop(dump, "skipped_htile_combined_z_stencil");
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; covered clears honor scissor, clip, cull, color kill and depth-only publication"]
fn gpu_draw_depth_stencil_clears() {
    for bits in [1, 2, 3] {
        for mode in [0, 1, 2, 3, 4, 5] {
            let mut dump = clear_draw(bits);
            let color_target = rectangle_capture_states(&dump).2[0].targets[0];
            inject_setup_context(
                &mut dump,
                &[
                    (
                        0xa003,
                        (1 << 7) | (1 << 8) | if mode == 1 { 1 << 10 } else { 0 },
                    ),
                    (0xa004, (1 << 5) | (1 << 6)), // first-clear EXPCLEAR optimizations disabled
                    (reg::PA_SU_SC_MODE_CNTL, if mode == 2 { 3 } else { 0 }), // cull both faces
                    (reg::CB_TARGET_MASK, if mode == 3 { 0 } else { 15 }),
                ],
            );
            if mode == 4 {
                // Clear depth is in range, but geometry lies outside Z clipping.
                // Replacing vertex Z instead of fragment depth would clear it.
                for vertex in 0..3 {
                    let at = 512 + vertex * 16 + 8;
                    page_mut(&mut dump, 0)[at..at + 4].copy_from_slice(&2f32.to_le_bytes());
                }
            }
            if mode == 5 {
                // Same shader/layout, different clear registers in one submit.
                // Exercise translation caching and ordered retained DB state.
                use opgpu_pm4::{header::pkt3, opcode};
                edit_fixture_ib(&mut dump, |words| {
                    let at = words
                        .iter()
                        .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                        .unwrap()
                        + 3;
                    words.splice(
                        at..at,
                        [
                            pkt3(opcode::SET_CONTEXT_REG, 1, false),
                            reg::DB_DEPTH_CLEAR - 0xa000,
                            0.125f32.to_bits(),
                            pkt3(opcode::SET_CONTEXT_REG, 1, false),
                            reg::DB_STENCIL_CLEAR - 0xa000,
                            0x5a,
                            pkt3(opcode::DRAW_INDEX_AUTO, 1, false),
                            3,
                            2,
                        ],
                    );
                });
            }
            let (_, _, states) = rectangle_capture_states(&dump);
            let target = states[0].depth.target.unwrap();
            let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
            let z = opgpu_surface::resolve::depth_plane(&tables, &target).unwrap();
            let s = opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap();
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(Default::default());
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert_eq!(
                (summaries[0].executed_draws, summaries[0].skipped_draws),
                (if mode == 5 { 2 } else { 1 }, 0)
            );
            assert_label_and_interrupt(&out);
            let mut depth = vec![0; z.bytes as usize];
            let mut stencil = vec![0; s.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, z.base, &mut depth)
                .unwrap();
            runtime
                .device
                .mappings
                .read(&pages, 2, s.base, &mut stencil)
                .unwrap();
            let color = opgpu_surface::resolve::color_target(&tables, &color_target).unwrap();
            let mut tiled = vec![0; color.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, color.base, &mut tiled)
                .unwrap();
            let mut pixels = vec![0; 64 * 64 * 4];
            color.levels[0]
                .layout
                .detile(&tiled, 64, 64, 1, &mut pixels)
                .unwrap();
            for (x, y, covered) in [
                (24, 40, true),
                (40, 24, false),
                (8, 55, false),
                (55, 8, false),
                (16, 47, true),
                (15, 47, false),
                (16, 48, false),
            ] {
                let covered = covered && !matches!(mode, 2 | 4);
                let at = z.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    f32::from_le_bytes(depth[at..at + 4].try_into().unwrap()),
                    if covered && bits & 1 != 0 {
                        if mode == 5 {
                            0.125
                        } else {
                            0.75
                        }
                    } else {
                        0.25
                    },
                    "bits={bits} mode={mode} xy=({x},{y})"
                );
                let at = s.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    stencil[at],
                    if covered && bits & 2 != 0 {
                        if mode == 5 {
                            0x5a
                        } else {
                            0xa5
                        }
                    } else {
                        7
                    },
                    "bits={bits} mode={mode} xy=({x},{y})"
                );
                let at = (y as usize * 64 + x as usize) * 4;
                assert_eq!(
                    &pixels[at..at + 4],
                    if covered && matches!(mode, 0 | 5) {
                        &[0, 255, 128, 255]
                    } else {
                        &[17; 4]
                    }
                );
            }
        }
    }
}

fn d32s8(control: u32) -> Dump {
    let mut dump = setup_depth_fixture(control, true);
    let stencil = 0x1_0008_0000u64;
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_Z_INFO, 3 | (5 << 20)),
            (reg::DB_STENCIL_INFO, 1 | (5 << 20)),
            (reg::DB_STENCIL_READ_BASE, (stencil >> 8) as u32),
            (reg::DB_STENCIL_WRITE_BASE, (stencil >> 8) as u32),
            (reg::DB_STENCIL_CONTROL, 3 << 4), // replace with TESTVAL on pass
            (reg::DB_STENCILREFMASK, 0x01ff_ff2a),
            (reg::DB_STENCILREFMASK_BF, 0x01ff_ff63),
        ],
    );
    for record in &mut dump.records {
        match record {
            Record::Message(m)
                if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 4u32.to_le_bytes() =>
            {
                m[28..36].copy_from_slice(&16384u64.to_le_bytes());
            }
            Record::Page { id: 4, bytes, .. } => *bytes = 0.25f32.to_le_bytes().repeat(4096),
            _ => (),
        }
    }
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: stencil,
            size: 4096,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 5,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 5,
        offset: 0,
        bytes: vec![7; 4096],
    });
    dump.records.push(submit);
    dump
}

pub(super) fn d32_only_fixture(control: u32) -> Dump {
    let mut dump = d32s8(control);
    inject_setup_context(
        &mut dump,
        &[(reg::DB_STENCIL_INFO, 0), (reg::CB_TARGET_MASK, 0)],
    );
    dump
}

/// Separate prefix-only, successful-suffix and faulting-suffix executions.
pub(super) fn depth_fault_prefix_fixtures(stencil: bool) -> [Dump; 3] {
    let prefix = if stencil {
        d32s8(0x00700777) // ALWAYS, Z write, stencil REPLACE with 42
    } else {
        d32_only_fixture(0x76)
    };
    fault_prefix_from(prefix)
}

fn fault_prefix_from(mut prefix: Dump) -> [Dump; 3] {
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    // The suffix uses early Z/S tests and exports MRT0 BEFORE its checked buffer
    // read. Its intact VS rasterizes the same triangle, writing Z=.75 / S=99
    // before the PS can fault. The export stays live through the fault epilogue
    // too. An invalid position or discarded fragment cannot hide stale output.
    let ps = [
        0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xe0300000,
        0x80000400, // buffer_load_dword v4, off, s[0:3], 0
        0xbf8c0f70, 0xbf810000,
    ];
    page_mut(&mut prefix, 0)[768..768 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
    let suffix = |fault| {
        let mut dump = prefix.clone();
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            let mut extra = words[at..at + 3].to_vec();
            for (r, value) in [
                (reg::DB_SHADER_CONTROL, 1 << 12), // DEPTH_BEFORE_SHADER
                (reg::PA_CL_VPORT_ZSCALE, 0.25f32.to_bits()),
                (reg::PA_CL_VPORT_ZOFFSET, 0.75f32.to_bits()),
                (reg::DB_STENCILREFMASK, 0x01ff_ff63),
                (reg::DB_STENCILREFMASK_BF, 0x01ff_ff63),
            ] {
                extra.extend([pkt3(opcode::SET_CONTEXT_REG, 1, false), r - 0xa000, value]);
            }
            for (r, value) in [
                (reg::SPI_SHADER_PGM_LO_PS, (0x1_0000_4300u64 >> 8) as u32),
                (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0001), // v4 is used
                (reg::SPI_SHADER_PGM_RSRC2_PS, 8),          // four user SGPRs
                (
                    reg::SPI_SHADER_USER_DATA_PS_0,
                    if fault { 0xdead0000 } else { 0x4200 },
                ),
                (reg::SPI_SHADER_USER_DATA_PS_0 + 1, 1),
                (reg::SPI_SHADER_USER_DATA_PS_0 + 2, 4),
                // DATA_FORMAT=32. INVALID (zero) is an unbound V# even for
                // buffer_load_dword: it returns zero without translating VA.
                (reg::SPI_SHADER_USER_DATA_PS_0 + 3, 0x20000000 | (4 << 15)),
            ] {
                extra.extend([pkt3(opcode::SET_SH_REG, 1, false), r - 0x2c00, value]);
            }
            extra.extend_from_slice(&words[at..at + 3]);
            words.splice(at..at + 3, extra);
        });
        dump
    };
    let completed = suffix(false);
    let faulting = suffix(true);
    [prefix, completed, faulting]
}

pub(super) fn depth_fixture_outputs<'a>(dump: &Dump, memory: &'a [Vec<u8>]) -> Vec<&'a [u8]> {
    dump.records
        .iter()
        .filter_map(|r| match r {
            Record::Page { id, .. } => Some(*id),
            _ => None,
        })
        .zip(memory)
        .filter(|(id, _)| matches!(id, 2 | 4 | 5))
        .map(|(_, bytes)| bytes.as_slice())
        .collect()
}

pub(super) fn assert_depth_fixture_samples(
    dump: &Dump,
    memory: &[Vec<u8>],
    z: f32,
    stencil: Option<u8>,
) {
    let (_, _, states) = rectangle_capture_states(dump);
    let target = states[0].depth.target.unwrap();
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let page = |id| {
        dump.records
            .iter()
            .filter_map(|r| match r {
                Record::Page { id, .. } => Some(*id),
                _ => None,
            })
            .zip(memory)
            .find(|(i, _)| *i == id)
            .unwrap()
            .1
    };
    let depth = opgpu_surface::resolve::depth_plane(&tables, &target).unwrap();
    for (x, y, expected) in [(8, 55, z), (55, 8, 0.25)] {
        let at = depth.levels[0].layout.offset(x, y, 0) as usize;
        assert_eq!(&page(4)[at..at + 4], &expected.to_le_bytes());
    }
    if let Some(s) = stencil {
        let surface = opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap();
        for (x, y, expected) in [(8, 55, s), (55, 8, 7)] {
            assert_eq!(
                page(5)[surface.levels[0].layout.offset(x, y, 0) as usize],
                expected
            );
        }
    }
}

#[test]
fn depth_fault_suffix_fixtures_admit_and_compile() {
    for stencil in [false, true] {
        for (index, dump) in depth_fault_prefix_fixtures(stencil).into_iter().enumerate() {
            for (regs, packets, draw) in rectangle_capture_snapshots(&dump).2 {
                assert_eq!(
                    opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
                    None
                );
            }
            assert_fault_suffix_access(&dump, index == 2);
            compile_frame(dump);
        }
        let mut unbound = depth_fault_prefix_fixtures(stencil)[2].clone();
        edit_fixture_ib(&mut unbound, |words| {
            let at = words
                .iter()
                .rposition(|&w| w == reg::SPI_SHADER_USER_DATA_PS_0 + 3 - 0x2c00)
                .unwrap();
            assert_eq!(words[at + 1], 0x20000000 | (4 << 15));
            words[at + 1] = 0x20000000; // The original broken fixture.
        });
        assert_fault_suffix_access(&unbound, false);
    }
}

// Execute the actual authored VS/PS and descriptor through the independent CPU
// interpreter. Admission/compilation alone cannot prove a fixture ever accesses
// the bad address (an unbound or out-of-range V# legally suppresses the load).
fn assert_fault_suffix_access(dump: &Dump, fault: bool) {
    use opgpu_drawstate::Stage;
    use opgpu_gcn::interp::{self, Env, MemFault, Memory, Wave};
    struct Mem<'a>(&'a opgpu_runtime::Mappings, &'a PageImages);
    impl Memory for Mem<'_> {
        fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
            self.0.read(self.1, 2, va, out).map_err(|_| MemFault)
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
    }
    let (runtime, pages, states) = rectangle_capture_states(dump);
    let d = states.last().unwrap();
    draw_probe::vertex_memory(&runtime.device.mappings, &pages, d);
    let ps = d.shader(Stage::Ps).unwrap();
    let launch = d.launch(Stage::Ps).unwrap();
    let program =
        opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, ps.addr).unwrap();
    let mut wave = Wave {
        exec: 1,
        sgprs: launch.rsrc1.sgprs as usize,
        vgprs: launch.rsrc1.vgprs as usize,
        mode: u32::from(launch.rsrc1.float_mode)
            | u32::from(launch.rsrc1.dx10_clamp) << 8
            | u32::from(launch.rsrc1.ieee_mode) << 9,
        ..Default::default()
    };
    let n = launch.user_sgprs as usize;
    wave.sgpr[..n].copy_from_slice(&ps.user_data[..n]);
    let result = interp::run(
        &mut wave,
        &program,
        &mut Env {
            code_va: ps.addr,
            subroutines: &Default::default(),
            memory: &mut Mem(&runtime.device.mappings, &pages),
            images: None,
            max_instructions: 100,
            memtime: 0,
        },
    );
    if fault {
        assert!(
            matches!(
                result,
                Err(opgpu_gcn::interp::InterpError::Memory {
                    va: 0x1_dead_0000,
                    len: 4,
                    ..
                })
            ),
            "faulting suffix must access its unmapped buffer, got {:?}",
            result.err()
        );
    } else {
        assert!(result.is_ok(), "valid suffix: {:?}", result.err());
    }
}

const HTILE_VA: u64 = 0x1_000a_0000;
const HTILE_EXPANDED: u32 = 0xfffc_000f;

fn htile_fixture(clear_tag: bool, clear_draw_bits: bool) -> Dump {
    let mut dump = if clear_draw_bits {
        clear_draw(3)
    } else {
        d32s8(0x00700777)
    };
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let probe = opgpu_tiling::Layout::new(
        &tables,
        opgpu_tiling::Surface {
            tile_index: 0,
            element_bytes: 4,
            pitch: 256,
            height: 256,
        },
    )
    .unwrap();
    let b = probe.macro_geometry().unwrap().banks;
    let depth_info = 0xc40
        | b.bank_width.trailing_zeros() << 13
        | b.bank_height.trailing_zeros() << 15
        | b.macro_aspect.trailing_zeros() << 17
        | (b.banks.trailing_zeros() - 1) << 19;
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_Z_INFO, 0xa0000003),
            (reg::DB_STENCIL_INFO, 0x20000001),
            (reg::DB_DEPTH_INFO, depth_info),
            (reg::DB_DEPTH_SIZE, 31 | 31 << 11),
            (reg::DB_DEPTH_SLICE, 1023),
            (reg::DB_Z_READ_BASE, (0x1_0010_0000u64 >> 8) as u32),
            (reg::DB_Z_WRITE_BASE, (0x1_0010_0000u64 >> 8) as u32),
            (reg::DB_STENCIL_READ_BASE, (0x1_0020_0000u64 >> 8) as u32),
            (reg::DB_STENCIL_WRITE_BASE, (0x1_0020_0000u64 >> 8) as u32),
            (reg::DB_DEPTH_CLEAR, 0.75f32.to_bits()),
            (reg::DB_HTILE_DATA_BASE, (HTILE_VA >> 8) as u32),
            (reg::DB_HTILE_SURFACE, 8),
        ],
    );
    let (_, _, states) = rectangle_capture_states(&dump);
    let t = states[0].depth.target.unwrap();
    let z = opgpu_surface::resolve::depth_plane(&tables, &t).unwrap();
    let s = opgpu_surface::resolve::stencil_plane(&tables, &t).unwrap();
    for record in &mut dump.records {
        match record {
            Record::Message(m) if m[6..8] == 0x20u16.to_le_bytes() => {
                let id = u32::from_le_bytes(m[40..44].try_into().unwrap());
                if id == 4 || id == 5 {
                    m[20..28]
                        .copy_from_slice(&(if id == 4 { z.base } else { s.base }).to_le_bytes());
                    m[28..36]
                        .copy_from_slice(&(if id == 4 { z.bytes } else { s.bytes }).to_le_bytes());
                }
            }
            Record::Page { id: 4, bytes, .. } => {
                *bytes = 0.25f32.to_le_bytes().repeat(z.bytes as usize / 4)
            }
            Record::Page { id: 5, bytes, .. } => *bytes = vec![7; s.bytes as usize],
            _ => (),
        }
    }
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: HTILE_VA,
            size: 16384,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 6,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 6,
        offset: 0,
        bytes: (if clear_tag {
            (0x2fffu32 << 4) | (0x2fff << 18)
        } else {
            HTILE_EXPANDED
        })
        .to_le_bytes()
        .repeat(4096),
    });
    dump.records.push(submit);
    dump
}

#[test]
fn z_only_htile_layout_admits_with_separate_stencil_and_compiles() {
    for clear_tag in [false, true] {
        for clear_draw in [false, true] {
            let dump = htile_fixture(clear_tag, clear_draw);
            assert_eq!(state_refusal(&dump), None);
            compile_frame(dump);
        }
    }
    for (register, value, reason) in [
        (reg::DB_HTILE_SURFACE, 1, "skipped_htile_surface_mode"),
        (reg::DB_HTILE_SURFACE, 4, "skipped_htile_surface_mode"),
        (reg::DB_HTILE_SURFACE, 1 << 16, "skipped_htile_surface_mode"),
        (reg::DB_STENCIL_INFO, 1, "skipped_htile_combined_z_stencil"),
        (
            reg::DB_HTILE_DATA_BASE,
            (HTILE_VA >> 8) as u32 | 1,
            "skipped_htile_base_swizzle",
        ),
    ] {
        let mut dump = htile_fixture(false, false);
        inject_setup_context(&mut dump, &[(register, value)]);
        assert_refusal_preserves_pixels_and_eop(dump, reason);
    }
}

#[test]
#[ignore = "requires Vulkan; Z_READ_ONLY retains depth tests and preserves D32 and uniform cleared HTILE bytes"]
fn gpu_z_read_only_view_preserves_depth_and_htile() {
    for htile in [false, true] {
        for func in [3, 6] {
            // GFX7 ZFUNC: 3 = LEQUAL, 6 = GEQUAL, against fragment Z=.5.
            let mut dump = if htile {
                htile_fixture(true, false)
            } else {
                d32s8(0x36)
            };
            inject_setup_context(
                &mut dump,
                &[
                    (reg::DB_DEPTH_CONTROL, 6 | (func << 4)),
                    (
                        reg::DB_DEPTH_VIEW,
                        opgpu_drawstate::regs::fields::db_depth_view::Z_READ_ONLY.mask(),
                    ),
                ],
            );
            assert_eq!(state_refusal(&dump), None);
            let (_, _, states) = rectangle_capture_states(&dump);
            let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
            let target = states[0].depth.target.unwrap();
            let depth = opgpu_surface::resolve::depth_plane(&tables, &target).unwrap();
            let originals: Vec<_> = dump
                .records
                .iter()
                .filter_map(|r| match r {
                    Record::Page { id, bytes, .. } if *id == 4 || (htile && *id == 6) => {
                        Some((if *id == 4 { depth.base } else { HTILE_VA }, bytes.clone()))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(originals.len(), if htile { 2 } else { 1 });
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(Default::default());
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert_eq!(
                (summaries[0].executed_draws, summaries[0].skipped_draws),
                (1, 0)
            );
            assert_label_and_interrupt(&out);
            for (va, original) in originals {
                let mut actual = vec![0; original.len()];
                runtime
                    .device
                    .mappings
                    .read(&pages, 2, va, &mut actual)
                    .unwrap();
                assert_eq!(actual, original, "htile={htile} func={func} va={va:x}");
            }
            let cb = opgpu_surface::resolve::color_target(&tables, &states[0].targets[0]).unwrap();
            let mut pixels = vec![0; cb.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, cb.base, &mut pixels)
                .unwrap();
            let passes = if htile { func == 3 } else { func == 6 };
            for (x, y, covered) in [(8, 55, true), (55, 8, false)] {
                let at = cb.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    &pixels[at..at + 4],
                    if passes && covered {
                        &[0, 255, 128, 255]
                    } else {
                        &[17; 4]
                    },
                    "htile={htile} func={func} at={x},{y}"
                );
            }
        }
    }
}

/// Little Nightmares' Z_16 shadow map (S35 ln19/ln21 refusal lines), the
/// 256x256 surface: DB_Z_INFO 0xa0000001 (Z_16, tile index 0,
/// TILE_SURFACE_ENABLE, ZRANGE_PRECISION), DB_STENCIL_INFO 0x20000000 (no
/// stencil, Z-only HTILE), DB_HTILE_SURFACE 8, DB_DEPTH_CONTROL 0x736 (Z
/// LEQUAL + write). The fixture's draw writes Z=0.5 over its rectangle; RAM
/// holds 0.25 (0x4000), which a cleared HTILE hides. `htile: None` is the
/// reference: the same surface without metadata, RAM filled with the clear's
/// UNORM16 code.
fn z16_shadow_fixture(clear: f32, htile: Option<u32>, colour: bool) -> Dump {
    let mut dump = setup_depth_fixture(0x736, colour);
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let probe = opgpu_tiling::Layout::new(
        &tables,
        opgpu_tiling::Surface {
            tile_index: 0,
            element_bytes: 2,
            pitch: 256,
            height: 256,
        },
    )
    .unwrap();
    let b = probe.macro_geometry().unwrap().banks;
    let depth_info = 0xc40
        | b.bank_width.trailing_zeros() << 13
        | b.bank_height.trailing_zeros() << 15
        | b.macro_aspect.trailing_zeros() << 17
        | (b.banks.trailing_zeros() - 1) << 19;
    inject_setup_context(
        &mut dump,
        &[
            (
                reg::DB_Z_INFO,
                if htile.is_some() {
                    0xa000_0001
                } else {
                    0x8000_0001
                },
            ),
            (reg::DB_STENCIL_INFO, 0x2000_0000),
            (reg::DB_DEPTH_INFO, depth_info),
            (reg::DB_DEPTH_SIZE, 0xf81f),
            (reg::DB_DEPTH_SLICE, 0x3ff),
            (reg::DB_DEPTH_CLEAR, clear.to_bits()),
            (reg::DB_HTILE_DATA_BASE, (HTILE_VA >> 8) as u32),
            (reg::DB_HTILE_SURFACE, 8),
        ],
    );
    let (_, _, states) = rectangle_capture_states(&dump);
    let z = opgpu_surface::resolve::depth_plane(&tables, &states[0].depth.target.unwrap()).unwrap();
    assert_eq!(
        (z.bytes, z.levels[0].layout.surface().element_bytes),
        (131072, 2)
    );
    let fill = match htile {
        Some(_) => 0x4000,
        None => z16_reference_code(clear),
    };
    for record in &mut dump.records {
        match record {
            Record::Message(m)
                if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 4u32.to_le_bytes() =>
            {
                m[20..28].copy_from_slice(&z.base.to_le_bytes());
                m[28..36].copy_from_slice(&z.bytes.to_le_bytes());
            }
            Record::Page { id: 4, bytes, .. } => {
                *bytes = fill.to_le_bytes().repeat(z.bytes as usize / 2)
            }
            _ => (),
        }
    }
    if let Some(word) = htile {
        let submit = dump.records.pop().unwrap();
        dump.records.push(Record::Message(dump::map_message(
            2,
            &opgpu_runtime::Map {
                va: HTILE_VA,
                size: 16384,
                attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                backing: 6,
                backing_offset: 0,
            },
            2,
        )));
        dump.records.push(Record::Page {
            id: 6,
            offset: 0,
            bytes: word.to_le_bytes().repeat(4096),
        });
        dump.records.push(submit);
    }
    dump
}

/// The exact UNORM16 codes the fixture uses (0.0 and 1.0 only).
fn z16_reference_code(clear: f32) -> u16 {
    assert!(
        clear == 0.0 || clear == 1.0,
        "only exact clears have a reference"
    );
    if clear == 1.0 {
        0xffff
    } else {
        0
    }
}

/// HTILE words of a ZMASK=0 tile whose HiZ bounds are MINZ = MAXZ = the clear
/// (Mesa HTILE_Z_CLEAR_REG, 14-bit bounds).
fn z16_clear_word(clear: f32) -> u32 {
    let hiz = (clear * 0x3fff as f32) as u32;
    hiz << 4 | hiz << 18
}

#[test]
fn z16_shadow_htile_admits_and_compiles_and_refuses_inexact_clears() {
    for clear in [1.0f32, 0.0] {
        for htile in [Some(z16_clear_word(clear)), Some(HTILE_EXPANDED), None] {
            for colour in [false, true] {
                let dump = z16_shadow_fixture(clear, htile, colour);
                assert_eq!(state_refusal(&dump), None, "{clear} {htile:?}");
                compile_frame(dump);
            }
        }
    }
    // A clear whose UNORM16 code depends on the DB's rounding is never
    // guessed at; expanded metadata does not read the register at all.
    for clear in [0.5f32, 0.75, 1.0 / 65535.0] {
        assert_refusal_preserves_pixels_and_eop(
            z16_shadow_fixture(clear, Some(z16_clear_word(clear)), true),
            "skipped_htile_clear_value_z16_rounding",
        );
    }
    // Compressed tiles keep their refusal on Z_16 as on Z_32.
    assert_refusal_preserves_pixels_and_eop(
        z16_shadow_fixture(1.0, Some(0x5), true),
        "skipped_htile_compressed_zmask",
    );
}

/// Guest memory after replaying `dump` with one engine configuration: the
/// Z_16 plane, the HTILE words (if mapped) and the colour target.
fn z16_shadow_run(
    dump: &Dump,
    mode: opgpu_runtime::draw::GpuMode,
    immediate_htile: bool,
    cpu_depth_tiling: bool,
) -> (Vec<u8>, Option<Vec<u8>>, Vec<u8>) {
    let (_, _, states) = rectangle_capture_states(dump);
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let z = opgpu_surface::resolve::depth_plane(&tables, &states[0].depth.target.unwrap()).unwrap();
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.mode = mode;
    engine.immediate_htile = immediate_htile;
    engine.cpu_depth_stencil_tiling = cpu_depth_tiling;
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    let engine = runtime.lane.draws.as_mut().unwrap();
    assert_eq!(
        (summaries[0].executed_draws, summaries[0].skipped_draws),
        (1, 0),
        "{:?}",
        engine.refusals
    );
    assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
    assert_label_and_interrupt(&out);
    // Resident mode keeps the result GPU-owned until a host consumer.
    engine
        .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
        .unwrap();
    let read = |va: u64, n: usize| {
        let mut bytes = vec![0; n];
        runtime
            .device
            .mappings
            .read(&pages, 2, va, &mut bytes)
            .unwrap();
        bytes
    };
    let htile = states[0]
        .depth
        .target
        .unwrap()
        .htile()
        .then(|| read(HTILE_VA, 16384));
    (
        read(z.base, z.bytes as usize),
        htile,
        read(fixture::TARGET, 16384),
    )
}

#[test]
#[ignore = "requires Vulkan; Z_16 shadow draws on cleared Z-only HTILE match an explicitly filled D16 plane (CPU detile reference)"]
fn gpu_z16_shadow_htile_matches_the_filled_plane_reference() {
    use opgpu_runtime::draw::GpuMode;
    let (_, _, states) = rectangle_capture_states(&z16_shadow_fixture(1.0, None, true));
    let z = opgpu_surface::resolve::depth_plane(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].depth.target.unwrap(),
    )
    .unwrap();
    let pixel = |plane: &[u8], x: u32, y: u32| {
        let at = z.levels[0].layout.offset(x, y, 0) as usize;
        u16::from_le_bytes(plane[at..at + 2].try_into().unwrap())
    };
    for clear in [1.0f32, 0.0] {
        let code = z16_reference_code(clear);
        // LEQUAL: fragment 0.5 passes against 1.0 and fails against 0.0.
        let passes = clear == 1.0;
        for colour in [true, false] {
            // CPU reference: no metadata, RAM holds the clear code, depth
            // tiling on the CPU.
            let (reference, none, reference_colour) = z16_shadow_run(
                &z16_shadow_fixture(clear, None, colour),
                GpuMode::Faithful,
                true,
                true,
            );
            assert!(none.is_none());
            let mut written = 0;
            for (i, p) in reference.as_chunks::<2>().0.iter().enumerate() {
                let p = u16::from_le_bytes(*p);
                if p != code {
                    assert!(passes, "clear={clear} element {i}: {p:#x}");
                    assert!((i32::from(p) - 0x8000).abs() <= 1, "element {i}: {p:#x}");
                    written += 1;
                }
            }
            assert_eq!(written > 0, passes, "clear={clear} colour={colour}");
            assert_eq!(pixel(&reference, 55, 8), code);
            assert_eq!(pixel(&reference, 200, 200), code);
            if !passes {
                assert_eq!(pixel(&reference, 8, 55), code);
            }
            let at = {
                let (_, _, baseline) = rectangle_capture_states(&fixture::fixture());
                opgpu_surface::resolve::color_target(
                    &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                    &baseline[0].targets[0],
                )
                .unwrap()
                .levels[0]
                    .layout
                    .offset(8, 55, 0) as usize
            };
            assert_eq!(
                &reference_colour[at..at + 4],
                if passes && colour {
                    &[0, 255, 128, 255]
                } else {
                    &[17; 4]
                },
                "clear={clear} colour={colour}"
            );
            // Every HTILE path: deferred and per-draw, GPU and CPU depth
            // tiling, faithful and resident.
            for (mode, immediate, cpu) in [
                (GpuMode::Faithful, false, false),
                (GpuMode::Faithful, true, false),
                (GpuMode::Faithful, true, true),
                (GpuMode::Resident, false, false),
            ] {
                let case = format!(
                    "clear={clear} colour={colour} {mode:?} immediate={immediate} cpu={cpu}"
                );
                let (plane, htile, colour_bytes) = z16_shadow_run(
                    &z16_shadow_fixture(clear, Some(z16_clear_word(clear)), colour),
                    mode,
                    immediate,
                    cpu,
                );
                assert!(
                    plane == reference,
                    "{case}: Z_16 plane differs from the reference"
                );
                assert_eq!(
                    htile.unwrap(),
                    HTILE_EXPANDED.to_le_bytes().repeat(4096),
                    "{case}: metadata"
                );
                assert!(colour_bytes == reference_colour, "{case}: colour");
            }
        }
    }
}

fn separate_nonwriting_depth_fixture(d32_stencil: bool, read_only_view: bool) -> Dump {
    use opgpu_drawstate::regs::fields::db_depth_view;
    use opgpu_pm4::{header::pkt3, opcode};
    // GEQUAL passes fragment Z=.5 against the read plane's .25.
    let control = if read_only_view { 0x66 } else { 0x62 };
    let mut dump = if d32_stencil {
        d32s8(control | 0x00700701)
    } else {
        setup_depth_fixture(control, true)
    };
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_Z_WRITE_BASE, 0x0100_2000),
            (reg::DB_STENCIL_WRITE_BASE, 0x0100_2200),
            (
                reg::DB_DEPTH_VIEW,
                if read_only_view {
                    db_depth_view::Z_READ_ONLY.mask()
                } else {
                    0
                } | if d32_stencil {
                    db_depth_view::STENCIL_READ_ONLY.mask()
                } else {
                    0
                },
            ),
        ],
    );
    // Read planes have no write permission; neither write base has a MAP.
    for record in &mut dump.records {
        if let Record::Message(m) = record {
            if m[6..8] == 0x20u16.to_le_bytes()
                && [4u32.to_le_bytes(), 5u32.to_le_bytes()].contains(&m[40..44].try_into().unwrap())
            {
                m[36..40].copy_from_slice(&opgpu_runtime::GPU_READ.to_le_bytes());
            }
        }
    }
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        // Reuse ResidentDepth before the EOP flush publishes this batch.
        words.splice(at..at, [pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    });
    dump
}

#[test]
fn separate_nonwriting_depth_planes_admit_and_compile_without_a_device() {
    for d32_stencil in [false, true] {
        for read_only_view in [false, true] {
            let dump = separate_nonwriting_depth_fixture(d32_stencil, read_only_view);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            assert_eq!(states.len(), 2);
            for d in &states {
                let target = d.depth.target.unwrap();
                assert_ne!(target.z_read_base, target.z_write_base);
                for base in [target.z_write_base, target.stencil_write_base] {
                    assert!(runtime
                        .device
                        .mappings
                        .read(&pages, 2, u64::from(base) << 8, &mut [0])
                        .is_err());
                }
            }
            assert_eq!(state_refusal(&dump), None);
            compile_frame(dump);
        }
    }
}

#[test]
#[ignore = "requires Vulkan; batched D16/D32/S8 reads with separate unmapped write bases and resident reuse"]
fn gpu_nonwriting_depth_planes_use_read_bases_in_batches() {
    for d32_stencil in [false, true] {
        for read_only_view in [false, true] {
            let dump = separate_nonwriting_depth_fixture(d32_stencil, read_only_view);
            let (initial, initial_pages, states) = rectangle_capture_states(&dump);
            let target = states[0].depth.target.unwrap();
            let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
            let depth = opgpu_surface::resolve::depth_plane(&tables, &target).unwrap();
            let mut planes = vec![(u64::from(target.z_read_base) << 8, depth.bytes as usize)];
            if d32_stencil {
                let stencil = opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap();
                planes.push((
                    u64::from(target.stencil_read_base) << 8,
                    stencil.bytes as usize,
                ));
            }
            let originals: Vec<_> = planes
                .into_iter()
                .map(|(base, len)| {
                    let mut bytes = vec![0; len];
                    initial
                        .device
                        .mappings
                        .read(&initial_pages, 2, base, &mut bytes)
                        .unwrap();
                    (base, bytes)
                })
                .collect();
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(Default::default());
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert_eq!(
                (
                    summaries[0].executed_draws,
                    summaries[0].skipped_draws,
                    summaries[0].faults
                ),
                (2, 0, 0),
                "d32_stencil={d32_stencil} read_only_view={read_only_view}"
            );
            assert_label_and_interrupt(&out);
            for (base, original) in originals {
                let mut actual = vec![0; original.len()];
                runtime
                    .device
                    .mappings
                    .read(&pages, 2, base, &mut actual)
                    .unwrap();
                assert_eq!(actual, original, "read plane {base:x}");
            }
            let phases = runtime.lane.draws.as_ref().unwrap().phase_stats();
            assert_eq!(phases.queued_draws, 2);
            assert!(phases.render_passes > 0);
            let cb = opgpu_surface::resolve::color_target(&tables, &states[0].targets[0]).unwrap();
            let mut colour = vec![0; cb.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, cb.base, &mut colour)
                .unwrap();
            for (x, y, covered) in [(8, 55, true), (55, 8, false)] {
                let at = cb.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    &colour[at..at + 4],
                    if covered {
                        &[0, 255, 128, 255]
                    } else {
                        &[17; 4]
                    }
                );
            }
        }
    }
}

#[test]
#[ignore = "requires Vulkan; STENCIL_READ_ONLY preserves S8 and both overlapping primitives test original stencil"]
fn gpu_stencil_read_only_view_preserves_overlapping_tests() {
    use opgpu_pm4::{header::pkt3, opcode};
    for clockwise in [false, true] {
        let mut dump = d32s8(1 | 128 | (2 << 8) | (2 << 20)); // EQ, both faces; Z off.
        inject_setup_context(
            &mut dump,
            &[
                (
                    reg::DB_DEPTH_VIEW,
                    opgpu_drawstate::regs::fields::db_depth_view::STENCIL_READ_ONLY.mask(),
                ),
                (reg::DB_STENCIL_CONTROL, (5 << 4) | (5 << 16)), // INCR on pass.
                (reg::DB_STENCILREFMASK, 0x01ff_ff07),
                (reg::DB_STENCILREFMASK_BF, 0x01ff_ff07),
                (reg::PA_SU_SC_MODE_CNTL, if clockwise { 4 } else { 0 }),
                (reg::CB_BLEND0_CONTROL, 0x4000_0101), // ONE + ONE.
            ],
        );
        // Two identical triangles in one draw. A stencil write would make the
        // second EQ test fail, leaving the additive red channel below 255.
        let triangle = page_mut(&mut dump, 0)[512..560].to_vec();
        page_mut(&mut dump, 0)[560..608].copy_from_slice(&triangle);
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 2, 6);
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            words[at + 1] = 6;
        });
        assert_eq!(state_refusal(&dump), None);
        let (_, _, states) = rectangle_capture_states(&dump);
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let stencil =
            opgpu_surface::resolve::stencil_plane(&tables, &states[0].depth.target.unwrap())
                .unwrap();
        let cb = opgpu_surface::resolve::color_target(&tables, &states[0].targets[0]).unwrap();
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert_eq!(
            (summaries[0].executed_draws, summaries[0].skipped_draws),
            (1, 0)
        );
        assert_label_and_interrupt(&out);
        let mut actual = vec![0; stencil.bytes as usize];
        runtime
            .device
            .mappings
            .read(&pages, 2, stencil.base, &mut actual)
            .unwrap();
        assert_eq!(actual, vec![7; stencil.bytes as usize]);
        let mut pixels = vec![0; cb.bytes as usize];
        runtime
            .device
            .mappings
            .read(&pages, 2, cb.base, &mut pixels)
            .unwrap();
        for (x, y, covered) in [(8, 55, true), (55, 8, false)] {
            let at = cb.levels[0].layout.offset(x, y, 0) as usize;
            assert_eq!(
                &pixels[at..at + 4],
                if covered {
                    &[17, 255, 255, 255]
                } else {
                    &[17; 4]
                }
            );
        }
    }
}

// One submit: covered Z/S clear, colour read with the same DB state, then
// another colour read after HTILE is disabled. The last two draws share CB;
// with HTILE they cross immediate -> deferred execution without a target change.
fn depth_clear_then_colour_fixture(htile: bool, depth_only: bool) -> Dump {
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = if htile {
        htile_fixture(false, true)
    } else {
        clear_draw(3)
    };
    let colour_info = rectangle_capture_states(&dump).2[0].targets[0].info;
    edit_register(&mut dump, 0xa2f9, 0x2c); // PIX_CENTER=0, round/quant unchanged
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0);
    if depth_only {
        inject_setup_context(
            &mut dump,
            &[(reg::CB_COLOR0_INFO, 0), (reg::CB_TARGET_MASK, 0)],
        );
    }
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let mut next = Vec::new();
        for (register, value) in [
            (reg::CB_COLOR0_INFO, colour_info),
            (reg::CB_TARGET_MASK, 15),
            (reg::DB_RENDER_CONTROL, 0),
            (reg::DB_DEPTH_CONTROL, 0x00700732), // LEQUAL, Z read only, stencil off
            (reg::PA_SC_GENERIC_SCISSOR_TL, 0x8000_0000),
            (reg::PA_SC_GENERIC_SCISSOR_BR, 64 | (64 << 16)),
        ] {
            next.extend([
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                register - 0xa000,
                value,
            ]);
        }
        next.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
        if htile {
            next.extend([
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                reg::DB_Z_INFO - 0xa000,
                0xa0000003 & !(1 << 29), // same planes, no HTILE read/materialization
            ]);
        }
        next.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
        words.splice(at..at, next);
    });
    dump
}

#[test]
fn depth_only_htile_clear_then_colour_admits_and_compiles_without_a_device() {
    for htile in [false, true] {
        for depth_only in [false, true] {
            let dump = depth_clear_then_colour_fixture(htile, depth_only);
            let (_, _, snapshots) = rectangle_capture_snapshots(&dump);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            assert_eq!(states.len(), 3);
            assert_eq!(states[0].targets.is_empty(), depth_only);
            assert_eq!(states[0].depth.render_control, 3);
            assert_eq!(states[0].depth.target.unwrap().z_format(), 3);
            assert_eq!(states[0].depth.target.unwrap().stencil_format(), 1);
            assert_eq!(states[1].targets.len(), 1);
            assert_eq!(states[1].targets, states[2].targets);
            assert_eq!(
                states[1].depth.target.unwrap().z_info & (1 << 29) != 0,
                htile
            );
            assert_eq!(states[2].depth.target.unwrap().z_info & (1 << 29), 0);
            // Validate complete guest plane allocations independently of GPU
            // readback. Private colour scratch has no corresponding guest MAP.
            let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
            let db = states[0].depth.target.unwrap();
            for plane in [
                opgpu_surface::resolve::depth_plane(&tables, &db).unwrap(),
                opgpu_surface::resolve::stencil_plane(&tables, &db).unwrap(),
                opgpu_surface::resolve::color_target(&tables, &states[1].targets[0]).unwrap(),
            ] {
                runtime
                    .device
                    .mappings
                    .check_write(&pages, 2, plane.base, plane.bytes as usize)
                    .unwrap();
            }
            if htile {
                runtime
                    .device
                    .mappings
                    .check_write(&pages, 2, HTILE_VA, 16384)
                    .unwrap();
            }
            for (regs, packets, packet) in snapshots {
                assert_eq!(regs.get(0xa2f9).unwrap() & 1, 0);
                assert_eq!(
                    opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
                    None
                );
            }
            compile_frame(dump);
        }
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; depth-only Z/S clear, HTILE immediate-to-deferred LOAD and same-submit colour publication"]
fn gpu_depth_only_clear_then_colour_retained_load() {
    for htile in [false, true] {
        for depth_only in [false, true] {
            let dump = depth_clear_then_colour_fixture(htile, depth_only);
            let (_, _, states) = rectangle_capture_states(&dump);
            let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
            let db = states[0].depth.target.unwrap();
            let z = opgpu_surface::resolve::depth_plane(&tables, &db).unwrap();
            let s = opgpu_surface::resolve::stencil_plane(&tables, &db).unwrap();
            let cb = opgpu_surface::resolve::color_target(&tables, &states[1].targets[0]).unwrap();
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(Default::default());
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap_or_else(|e| panic!("htile={htile} depth_only={depth_only}: {e:?}"));
            assert_eq!(
                (
                    summaries[0].executed_draws,
                    summaries[0].skipped_draws,
                    summaries[0].faults
                ),
                (3, 0, 0),
                "htile={htile} depth_only={depth_only}"
            );
            assert_label_and_interrupt(&out);
            let mut depth = vec![0; z.bytes as usize];
            let mut stencil = vec![0; s.bytes as usize];
            let mut colour = vec![0; cb.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, z.base, &mut depth)
                .unwrap();
            runtime
                .device
                .mappings
                .read(&pages, 2, s.base, &mut stencil)
                .unwrap();
            runtime
                .device
                .mappings
                .read(&pages, 2, cb.base, &mut colour)
                .unwrap();
            for (x, y, cleared) in [
                (24, 40, true),
                (8, 55, false),
                (55, 8, false),
                (40, 24, false),
            ] {
                let at = z.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    f32::from_le_bytes(depth[at..at + 4].try_into().unwrap()),
                    if cleared { 0.75 } else { 0.25 },
                    "depth htile={htile} depth_only={depth_only} {x},{y}"
                );
                let at = s.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(stencil[at], if cleared { 0xa5 } else { 7 });
                let at = cb.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    &colour[at..at + 4],
                    if cleared {
                        &[0, 255, 128, 255]
                    } else {
                        &[17; 4]
                    },
                    "colour htile={htile} depth_only={depth_only} {x},{y}"
                );
            }
            if htile {
                let mut metadata = vec![0; 16384];
                runtime
                    .device
                    .mappings
                    .read(&pages, 2, HTILE_VA, &mut metadata)
                    .unwrap();
                assert_eq!(metadata, HTILE_EXPANDED.to_le_bytes().repeat(4096));
            }
            // Both paths really reached deferred execution; a silent switch
            // to synchronous drawing would hide the missing-LOAD regression.
            assert!(
                runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .phase_stats()
                    .render_passes
                    > 0
            );
        }
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; fast-clear depth, covered Z/S clears, guest plane and HTILE publication"]
fn gpu_htile_expansion_and_covered_depth_stencil_clears() {
    for clear_tag in [false, true] {
        for clear_draw in [false, true] {
            let dump = htile_fixture(clear_tag, clear_draw);
            let (_, _, states) = rectangle_capture_states(&dump);
            let t = states[0].depth.target.unwrap();
            let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
            let z = opgpu_surface::resolve::depth_plane(&tables, &t).unwrap();
            let s = opgpu_surface::resolve::stencil_plane(&tables, &t).unwrap();
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(Default::default());
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert_eq!(
                (
                    summaries[0].executed_draws,
                    summaries[0].skipped_draws,
                    summaries[0].faults
                ),
                (1, 0, 0)
            );
            assert_label_and_interrupt(&out);
            let mut depth = vec![0; z.bytes as usize];
            let mut stencil = vec![0; s.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, z.base, &mut depth)
                .unwrap();
            runtime
                .device
                .mappings
                .read(&pages, 2, s.base, &mut stencil)
                .unwrap();
            let initial = if clear_tag { 0.75f32 } else { 0.25 };
            for (x, y) in [(8, 55), (55, 8), (24, 40), (40, 24)] {
                let covered =
                    y > x && (!clear_draw || ((16..48).contains(&x) && (16..48).contains(&y)));
                let expected = if covered {
                    if clear_draw {
                        0.75f32
                    } else {
                        0.5
                    }
                } else {
                    initial
                };
                let at = z.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    f32::from_le_bytes(depth[at..at + 4].try_into().unwrap()),
                    expected,
                    "clear_tag={clear_tag} clear_draw={clear_draw} {x},{y}"
                );
                let at = s.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    stencil[at],
                    if covered {
                        if clear_draw {
                            0xa5
                        } else {
                            42
                        }
                    } else {
                        7
                    }
                );
            }
            let mut metadata = vec![0; 16384];
            runtime
                .device
                .mappings
                .read(&pages, 2, HTILE_VA, &mut metadata)
                .unwrap();
            assert_eq!(metadata, HTILE_EXPANDED.to_le_bytes().repeat(4096));
        }
    }
}

/// GNM's null pixel shader (PS address 0) with every colour write off: the
/// draw is a depth/stencil-only draw (S35 ln18, Little Nightmares'
/// `ShaderClear`: RECTLIST, CB_TARGET_MASK 0, DB_SHADER_CONTROL 0).
fn null_ps(mut dump: Dump) -> Dump {
    edit_register(&mut dump, reg::SPI_SHADER_PGM_LO_PS, 0);
    edit_register(&mut dump, reg::SPI_SHADER_PGM_HI_PS, 0);
    inject_setup_context(&mut dump, &[(reg::CB_TARGET_MASK, 0)]);
    dump
}

/// The same draw as one RECTLIST rectangle; the fixture's three corners span
/// the whole 64x64 target, so the generic scissor decides coverage.
fn as_rectlist(mut dump: Dump) -> Dump {
    use opgpu_pm4::{header::pkt3, opcode};
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        words.splice(
            at..at,
            [
                pkt3(opcode::SET_UCONFIG_REG, 1, false),
                reg::VGT_PRIMITIVE_TYPE - 0xc000,
                17,
            ],
        );
    });
    dump
}

/// The ln18 register state: stencil test ALWAYS with REPLACE on every outcome,
/// full masks, Z test off, STENCIL_CLEAR_ENABLE only.
fn ln18_stencil_clear(dump: &mut Dump) {
    inject_setup_context(
        dump,
        &[
            (reg::DB_DEPTH_CONTROL, 0x771),
            (reg::DB_STENCIL_CONTROL, 0x333),
            (reg::DB_STENCILREFMASK, 0xffff_ffff),
            (reg::DB_RENDER_CONTROL, 2),
            (reg::DB_SHADER_CONTROL, 0),
        ],
    );
}

#[test]
fn null_ps_depth_stencil_clears_admit_and_colour_or_ps_state_refuse_by_name() {
    for bits in [1, 2, 3] {
        for rect in [false, true] {
            let dump = null_ps(clear_draw(bits));
            let dump = if rect { as_rectlist(dump) } else { dump };
            let (_, _, states) = rectangle_capture_states(&dump);
            assert!(states[0].null_ps && states[0].targets.is_empty());
            assert_eq!(state_refusal(&dump), None, "bits={bits} rect={rect}");
        }
    }
    let mut dump = as_rectlist(null_ps(htile_fixture(true, true)));
    ln18_stencil_clear(&mut dump);
    assert_eq!(state_refusal(&dump), None);
    // Stale PS interpolation/export registers are not PS state of a null PS.
    for (register, value) in [
        (reg::SPI_SHADER_COL_FORMAT, 0),
        (reg::SPI_PS_IN_CONTROL, 0x3f),
        (reg::SPI_SHADER_Z_FORMAT, 4),
    ] {
        let mut dump = null_ps(clear_draw(3));
        inject_setup_context(&mut dump, &[(register, value)]);
        assert_eq!(state_refusal(&dump), None, "register={register:#x}");
    }
    for (register, value, reason) in [
        // No PS exports colour: an enabled CB target is not guessed.
        (reg::CB_TARGET_MASK, 15, "skipped_null_ps_colour_output"),
        (reg::DB_SHADER_CONTROL, 1, "skipped_null_ps_shader_control"), // Z export
        // EXEC_ON_NOOP
        (
            reg::DB_SHADER_CONTROL,
            1 << 10,
            "skipped_null_ps_shader_control",
        ),
        // The clear contracts of the guest-PS path still apply.
        (
            reg::DB_STENCILREFMASK,
            0x000f_ff2a,
            "skipped_stencil_clear_write_mask",
        ),
        (
            reg::DB_DEPTH_CONTROL,
            0x737,
            "skipped_depth_clear_conditional_test",
        ),
    ] {
        let mut dump = null_ps(clear_draw(3));
        inject_setup_context(&mut dump, &[(register, value)]);
        assert_refusal_preserves_pixels_and_eop(dump, reason);
    }
    // No DB output either: the existing refusal, never a read of VA 0.
    let mut dump = null_ps(clear_draw(3));
    inject_setup_context(
        &mut dump,
        &[(reg::DB_RENDER_CONTROL, 0), (reg::DB_DEPTH_CONTROL, 0)],
    );
    assert_refusal_preserves_pixels_and_eop(dump, "skipped_no_output_contract");
}

#[test]
fn null_fragment_modules_validate() {
    for clear in [None, Some(0.75f32.to_bits())] {
        let words = opgpu_runtime::shader::null_fragment(clear);
        validate(&words, &format!("null-fragment-{clear:?}"));
        let words = opgpu_runtime::spill::register_array(&words).unwrap();
        validate(&words, &format!("null-fragment-{clear:?}-spill"));
    }
}

/// Discovery: an unreadable VS or PS program address skips the draw by name,
/// with the address in its detail, and the submit's label still publishes.
/// Without discovery the same submit fails with the address fault.
#[test]
fn discovery_skips_a_draw_whose_program_address_is_unmapped() {
    for register in [reg::SPI_SHADER_PGM_LO_VS, reg::SPI_SHADER_PGM_LO_PS] {
        for discovery in [false, true] {
            let mut dump = fixture::fixture();
            edit_register(&mut dump, register, 0xdead00);
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(Default::default());
            if discovery {
                let mut inventory = opgpu_runtime::inventory::Inventory::default();
                inventory.enable_discovery();
                runtime.inventory = Some(inventory);
            }
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let result = dump.replay(&mut runtime, &mut pages, &mut Time, &mut out);
            if !discovery {
                assert!(
                    matches!(
                        result,
                        Err(opgpu_runtime::Fault::BadAddress { va: 0xdead0000, .. })
                    ),
                    "{result:?}"
                );
                continue;
            }
            let summaries = result.unwrap();
            assert_eq!(
                (summaries[0].executed_draws, summaries[0].skipped_draws),
                (0, 1)
            );
            assert_label_and_interrupt(&out);
            let summary = runtime.inventory.as_ref().unwrap().summary();
            let reason = summary["skipped"]["records"][0]["signature"]["reason"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(
                reason.starts_with("skipped_shader_program_unreadable: ")
                    && reason.contains("program va=0xdead0000 unreadable"),
                "{reason}"
            );
        }
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; null-PS depth/stencil-only clears run with a host fragment stage"]
fn gpu_null_ps_depth_stencil_clears() {
    // (bits, rect, ln18 state, HTILE clear tag)
    let mut cases = Vec::new();
    for bits in [1, 2, 3] {
        for rect in [false, true] {
            cases.push((bits, rect, false, false));
        }
    }
    cases.push((2, true, true, false));
    cases.push((2, true, true, true));
    for (bits, rect, ln18, clear_tag) in cases {
        let label = format!("bits={bits} rect={rect} ln18={ln18} clear_tag={clear_tag}");
        let mut dump = null_ps(htile_fixture(clear_tag, true));
        if ln18 {
            ln18_stencil_clear(&mut dump);
        } else {
            inject_setup_context(
                &mut dump,
                &[
                    (reg::DB_RENDER_CONTROL, bits),
                    (
                        reg::DB_DEPTH_CONTROL,
                        match bits {
                            1 => 0x776,
                            2 => 0x773,
                            _ => 0x777,
                        },
                    ),
                ],
            );
        }
        let dump = if rect { as_rectlist(dump) } else { dump };
        let (_, _, states) = rectangle_capture_states(&dump);
        let t = states[0].depth.target.unwrap();
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let z = opgpu_surface::resolve::depth_plane(&tables, &t).unwrap();
        let s = opgpu_surface::resolve::stencil_plane(&tables, &t).unwrap();
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(
            (
                summaries[0].executed_draws,
                summaries[0].skipped_draws,
                summaries[0].faults
            ),
            (1, 0, 0),
            "{label}: {:?}",
            runtime.lane.draws.as_ref().unwrap().refusals
        );
        assert_label_and_interrupt(&out);
        let mut depth = vec![0; z.bytes as usize];
        let mut stencil = vec![0; s.bytes as usize];
        let mut metadata = vec![0; 16384];
        let maps = &runtime.device.mappings;
        maps.read(&pages, 2, z.base, &mut depth).unwrap();
        maps.read(&pages, 2, s.base, &mut stencil).unwrap();
        maps.read(&pages, 2, HTILE_VA, &mut metadata).unwrap();
        // A draw that tests or writes Z leaves HTILE expanded (the plane
        // holds every logical depth). The ln18 draw never touches Z: a
        // cleared tag stays, and the plane keeps its stale bytes behind it.
        let untouched_tag = ln18 && clear_tag;
        assert_eq!(
            metadata,
            if untouched_tag {
                (0x2fffu32 << 4) | (0x2fff << 18)
            } else {
                HTILE_EXPANDED
            }
            .to_le_bytes()
            .repeat(4096),
            "{label}"
        );
        let initial = if clear_tag && !untouched_tag {
            0.75f32
        } else {
            0.25
        };
        for (x, y) in [
            (24, 40),
            (40, 24),
            (8, 55),
            (55, 8),
            (16, 47),
            (15, 47),
            (16, 48),
            (47, 16),
        ] {
            let scissor = (16..48).contains(&x) && (16..48).contains(&y);
            let covered = scissor && (rect || y > x);
            let at = z.levels[0].layout.offset(x, y, 0) as usize;
            assert_eq!(
                f32::from_le_bytes(depth[at..at + 4].try_into().unwrap()),
                if covered && bits & 1 != 0 && !ln18 {
                    0.75
                } else {
                    initial
                },
                "depth {label} xy=({x},{y})"
            );
            let at = s.levels[0].layout.offset(x, y, 0) as usize;
            assert_eq!(
                stencil[at],
                if covered && bits & 2 != 0 { 0xa5 } else { 7 },
                "stencil {label} xy=({x},{y})"
            );
        }
    }
}

#[test]
fn measured_blends_decode_and_ignore_inactive_alpha() {
    use opgpu_vulkan::BlendState;
    // Vulkan factor encodings: ONE=1, SRC_ALPHA=6, INV_SRC_ALPHA=7.
    for (word, src, dst, alpha_src, alpha_dst) in [
        (0x45040504, 6, 7, 6, 7),
        (0x45010501, 1, 7, 1, 7),
        (0x41040104, 6, 1, 6, 1),
        (0x65010504, 6, 7, 1, 7),
        (0x40000504, 6, 7, 6, 7),
    ] {
        let blend = BlendState::decode(word, false).unwrap().0;
        assert_eq!(blend.blend_enable, 1);
        assert_eq!(
            (
                blend.src_color_blend_factor.as_raw(),
                blend.dst_color_blend_factor.as_raw()
            ),
            (src, dst)
        );
        assert_eq!(
            (
                blend.src_alpha_blend_factor.as_raw(),
                blend.dst_alpha_blend_factor.as_raw()
            ),
            (alpha_src, alpha_dst)
        );
        assert_eq!(
            (blend.color_blend_op.as_raw(), blend.alpha_blend_op.as_raw()),
            (0, 0)
        );
    }
    for (gfx, vk) in [
        (0, 0),
        (1, 1),
        (2, 2),
        (3, 3),
        (4, 6),
        (5, 7),
        (6, 8),
        (7, 9),
        (8, 4),
        (9, 5),
        (10, 14),
        (13, 10),
        (14, 11),
        (19, 12),
        (20, 13),
    ] {
        let b = BlendState::decode(0x4000_0100 | gfx, false).unwrap().0;
        assert_eq!(b.src_color_blend_factor.as_raw(), vk);
    }
    for (gfx, vk) in [(0, 0), (1, 1), (2, 3), (3, 4), (4, 2)] {
        assert_eq!(
            BlendState::decode(0x4000_0101 | gfx << 5, false)
                .unwrap()
                .0
                .color_blend_op
                .as_raw(),
            vk
        );
    }
    for word in [0xffff_ffff, 0x4000_010f] {
        assert_eq!(BlendState::decode(word, true).unwrap().0.blend_enable, 0);
    }
    assert_eq!(
        BlendState::decode(0x3fff_ffff, false)
            .unwrap()
            .0
            .blend_enable,
        0
    );
    assert!(matches!(
        BlendState::decode(0x4000_010f, false),
        Err("skipped_blend_dual_source")
    ));
    assert!(matches!(
        BlendState::decode(0x4000_011f, false),
        Err("skipped_blend_reserved_factor")
    ));
    assert!(matches!(
        BlendState::decode(0x4000_01e1, false),
        Err("skipped_blend_reserved_combine")
    ));
}

#[test]
fn stencil_decodes_faces_masks_and_operation_operand() {
    use opgpu_vulkan::StencilState;
    let front = 0x01ab_cd2a;
    let back = 0x015a_a563;
    let both = StencilState::decode(
        1 | 128 | 2 << 8 | 5 << 20,
        3 << 4 | 8 << 8 | 7 << 12 | 5 << 16 | 6 << 20,
        front,
        back,
    )
    .unwrap();
    assert!(both.enabled);
    assert_eq!(
        (
            both.front.compare_op.as_raw(),
            both.front.reference,
            both.front.compare_mask,
            both.front.write_mask
        ),
        (2, 42, 205, 171)
    );
    assert_eq!(
        (
            both.back.compare_op.as_raw(),
            both.back.reference,
            both.back.compare_mask,
            both.back.write_mask
        ),
        (5, 99, 165, 90)
    );
    assert_eq!(
        (
            both.front.fail_op.as_raw(),
            both.front.pass_op.as_raw(),
            both.front.depth_fail_op.as_raw()
        ),
        (0, 2, 6)
    );
    assert_eq!(
        (
            both.back.fail_op.as_raw(),
            both.back.pass_op.as_raw(),
            both.back.depth_fail_op.as_raw()
        ),
        (5, 3, 4)
    );
    let one = StencilState::decode(1 | 2 << 8, 3 << 4 | 15 << 12, front, 0).unwrap();
    assert_eq!(one.back.reference, one.front.reference);
    assert_eq!(one.back.compare_op, one.front.compare_op);
    assert!(
        !StencilState::decode(0x00700736, u32::MAX, 0, 0)
            .unwrap()
            .enabled
    );
    assert!(StencilState::decode(1, 10, front, back).is_err());
    assert!(StencilState::decode(1, 5, 0x02ff_ff00, back).is_err());
}

#[test]
fn d32s8_measured_states_resolve_both_liverpool_planes_and_compile() {
    for control in [0x00700736, 0x00700732, 0x00700777, 0x00700771] {
        let dump = d32s8(control);
        let (_, _, snapshots) = rectangle_capture_snapshots(&dump);
        let (regs, packets, packet) = snapshots.last().unwrap();
        let d = opgpu_drawstate::state::derive(regs, packets, *packet);
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::state_refusal(
                regs,
                packets,
                DrawPacket {
                    kind: d.draw.kind,
                    count: d.draw.count,
                    initiator: d.draw.initiator,
                    predicate: false,
                }
            ),
            None,
            "control={control:x}"
        );
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let z = opgpu_surface::resolve::depth_plane(&tables, &d.depth.target.unwrap()).unwrap();
        let s = opgpu_surface::resolve::stencil_plane(&tables, &d.depth.target.unwrap()).unwrap();
        assert_eq!((z.bytes, s.bytes), (16384, 4096));
        assert_eq!(
            (
                z.levels[0].layout.surface().element_bytes,
                s.levels[0].layout.surface().element_bytes
            ),
            (4, 1)
        );
        compile_frame(dump);
    }
}

#[test]
fn invalid_depth_and_stencil_disable_tests_even_when_control_enables_them() {
    for control in [0x00700736, 0x00700737, 0x0070073f] {
        let mut dump = fixture::fixture();
        inject_setup_context(
            &mut dump,
            &[
                (reg::DB_DEPTH_CONTROL, control),
                (reg::DB_Z_INFO, 0),
                (reg::DB_STENCIL_INFO, 0),
                (reg::DB_STENCIL_CONTROL, u32::MAX),
            ],
        );
        let (_, _, snapshots) = rectangle_capture_snapshots(&dump);
        let (regs, packets, packet) = snapshots.last().unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::state_refusal(regs, packets, *packet),
            None
        );
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; Z_INVALID/STENCIL_INVALID disable enabled tests and bounds without touching stale bases"]
fn gpu_invalid_depth_and_stencil_pass_all_fragments() {
    let expected = execute_synthetic_pixels(fixture::fixture());
    for control in [0x00700736, 0x00700737, 0x0070073f] {
        let mut dump = fixture::fixture();
        inject_setup_context(
            &mut dump,
            &[
                (reg::DB_DEPTH_CONTROL, control),
                (reg::DB_Z_INFO, 0),
                (reg::DB_STENCIL_INFO, 0),
                (reg::DB_Z_READ_BASE, 0xdead0000),
                (reg::DB_Z_WRITE_BASE, 0xbeef0000),
                (reg::DB_STENCIL_READ_BASE, 0xfeed0000),
                (reg::DB_STENCIL_WRITE_BASE, 0xbad00000),
                (reg::DB_STENCIL_CONTROL, 0x00ff_ffff),
            ],
        );
        assert_eq!(
            execute_synthetic_pixels(dump),
            expected,
            "control={control:x}"
        );
    }
}

pub(super) fn rect_fixture(flat: bool, last: bool) -> Dump {
    let mut dump = if flat {
        rectangle_fixture(false, true, false, false)
    } else {
        fixture::fixture()
    };
    use opgpu_pm4::{header::pkt3, opcode};
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        words[at + 1] = 3;
        words.splice(
            at..at,
            [
                pkt3(opcode::SET_UCONFIG_REG, 1, false),
                reg::VGT_PRIMITIVE_TYPE - 0xc000,
                17,
            ],
        );
    });
    inject_setup_context(
        &mut dump,
        &[(reg::PA_SU_SC_MODE_CNTL, if last { 1 << 19 } else { 0 })],
    );
    dump
}

#[test]
fn rectlist_vertex_and_fragment_modules_validate() {
    for flat in [false, true] {
        for last in [false, true] {
            let dump = rect_fixture(flat, last);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            let d = states.last().unwrap();
            assert_eq!(d.primitive_type, 17);
            for shader in &d.shaders {
                let program = opgpu_runtime::draw::read_program(
                    &runtime.device.mappings,
                    &pages,
                    2,
                    shader.addr,
                )
                .unwrap();
                let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
                    shader.clone(),
                    d.launch(shader.stage).unwrap(),
                    d.io.col_format,
                    true,
                )
                .with_io(d.io)
                .with_rectlist(true, last);
                let mut subs = std::collections::BTreeMap::new();
                for block in &program.blocks {
                    if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                        let va = shader.user_pointer(target as usize).unwrap();
                        subs.insert(
                            va,
                            opgpu_runtime::draw::read_subroutine(
                                &runtime.device.mappings,
                                &pages,
                                2,
                                va,
                            )
                            .unwrap(),
                        );
                    }
                }
                let words =
                    opgpu_gcn_spirv::compile_full(&program, &subs, &mut abi, &Default::default())
                        .unwrap();
                validate(&words, &format!("rect-{:?}-{flat}-{last}", shader.stage));
            }
        }
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; measured blend words, constants, subtraction, min/max, RGBA and BGRA pixels"]
fn gpu_gfx7_blend_equations() {
    // Constant fragment = RGBA(.5,1,0,1). Use an authored alpha=.5 to
    // distinguish every measured equation, plus constant factors and MIN/MAX.
    for swap in [0, 1] {
        for (word, rgba) in [
            (
                0x45040504,
                [
                    0.5 * 0.5 + 17. / 255. * 0.5,
                    0.5 + 17. / 255. * 0.5,
                    17. / 255. * 0.5,
                    0.25 + 17. / 255. * 0.5,
                ],
            ),
            (
                0x45010501,
                [
                    0.5 + 17. / 255. * 0.5,
                    1.,
                    17. / 255. * 0.5,
                    0.5 + 17. / 255. * 0.5,
                ],
            ),
            (
                0x41040104,
                [
                    0.25 + 17. / 255.,
                    0.5 + 17. / 255.,
                    17. / 255.,
                    0.25 + 17. / 255.,
                ],
            ),
            (
                0x40000121,
                [0.5 - 17. / 255., 1. - 17. / 255., 0., 0.5 - 17. / 255.],
            ),
            (0x40000141, [17. / 255., 17. / 255., 0., 17. / 255.]),
            (0x40000161, [0.5, 1., 17. / 255., 0.5]),
            (0x4000000d, [0.125, 0.5, 0., 0.375]),
        ] {
            let mut dump = fixture::fixture();
            // v3=.5 instead of 1 in the authored constant PS.
            page_mut(&mut dump, 0)[256 + 3 * 4..256 + 4 * 4]
                .copy_from_slice(&0x7e0602f0u32.to_le_bytes());
            edit_register(&mut dump, reg::CB_COLOR0_INFO, 0x8028 | swap << 11);
            edit_register(&mut dump, reg::CB_BLEND0_CONTROL, word);
            inject_setup_context(
                &mut dump,
                &[
                    (reg::CB_BLEND_RED, 0.25f32.to_bits()),
                    (reg::CB_BLEND_GREEN, 0.5f32.to_bits()),
                    (reg::CB_BLEND_BLUE, 1f32.to_bits()),
                    (reg::CB_BLEND_ALPHA, 0.75f32.to_bits()),
                ],
            );
            let pixels = execute_synthetic_pixels(dump);
            let actual = &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4];
            let order = if swap == 1 {
                [2, 1, 0, 3]
            } else {
                [0, 1, 2, 3]
            };
            for (actual, n) in actual.iter().zip(order) {
                assert!(
                    (f32::from(*actual) - rgba[n] * 255.).abs() <= 1.,
                    "word={word:x} swap={swap} actual={actual} expected={rgba:?}"
                );
            }
            assert_eq!(&pixels[(8 * 64 + 55) * 4..(8 * 64 + 56) * 4], &[17; 4]);
        }
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; D32+S8 depth comparisons, stencil outcomes, face selection and plane readback"]
fn gpu_d32s8_depth_and_stencil_outcomes() {
    for (control, stencil_ops, expected_z, expected_s, colour) in [
        (0x00700736, 0, 0.25, 7, false),       // LEQUAL fails .5 > .25
        (0x00700732, 0, 0.25, 7, false),       // read-only LEQUAL
        (0x00700776, 0, 0.5, 7, true),         // ALWAYS writes Z, S disabled
        (0x00700772, 0, 0.25, 7, true),        // ALWAYS read-only
        (0x00700777, 3 << 4, 0.5, 42, true),   // stencil pass REPLACE_TEST
        (0x00700737, 3 << 8, 0.25, 42, false), // depth fail stencil op
        (0x00700077, 3, 0.25, 42, false),      // stencil NEVER prevents Z/color
        (0x00700771, 3 << 4, 0.25, 42, true),  // stencil only
    ] {
        for clockwise in [false, true] {
            let mut dump = d32s8(control);
            inject_setup_context(
                &mut dump,
                &[
                    (reg::DB_STENCIL_CONTROL, stencil_ops),
                    (reg::PA_SU_SC_MODE_CNTL, if clockwise { 4 } else { 0 }),
                ],
            );
            let (_, _, states) = rectangle_capture_states(&dump);
            let target = states[0].depth.target.unwrap();
            let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
            let z = opgpu_surface::resolve::depth_plane(&tables, &target).unwrap();
            let s = opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap();
            // Replay from a fresh runtime so tests exercise batching/publication.
            let mut runtime = Runtime::default();
            let mut pages = PageImages::default();
            runtime.lane.draws = Some(Default::default());
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert_eq!(
                (summaries[0].executed_draws, summaries[0].skipped_draws),
                (1, 0)
            );
            assert_label_and_interrupt(&out);
            let mut depth = vec![0; z.bytes as usize];
            let mut stencil = vec![0; s.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, z.base, &mut depth)
                .unwrap();
            runtime
                .device
                .mappings
                .read(&pages, 2, s.base, &mut stencil)
                .unwrap();
            for (x, y, covered) in [(8, 55, true), (55, 8, false)] {
                let at = z.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(
                    f32::from_le_bytes(depth[at..at + 4].try_into().unwrap()),
                    if covered { expected_z } else { 0.25 }
                );
                let at = s.levels[0].layout.offset(x, y, 0) as usize;
                assert_eq!(stencil[at], if covered { expected_s } else { 7 });
            }
            let cb = opgpu_surface::resolve::color_target(&tables, &states[0].targets[0]).unwrap();
            let mut c = vec![0; cb.bytes as usize];
            runtime
                .device
                .mappings
                .read(&pages, 2, cb.base, &mut c)
                .unwrap();
            let at = cb.levels[0].layout.offset(8, 55, 0) as usize;
            assert_eq!(
                &c[at..at + 4],
                if colour {
                    &[0, 255, 128, 255]
                } else {
                    &[17; 4]
                },
                "control={control:x}"
            );
        }
    }
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; RECTLIST synthesized corner, single coverage and flat first/last parameter"]
fn gpu_rectlist_coverage_and_flat_parameters() {
    let pixels = execute_synthetic_pixels(rect_fixture(false, false));
    assert!(pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == [0, 255, 128, 255]));
    for last in [false, true] {
        let pixels = execute_synthetic_pixels(rect_fixture(true, last));
        // The original provoking corner is shared by both output triangles.
        // Blue uses the flat colour export; red remains interpolated position.
        let a = &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4];
        let b = &pixels[(8 * 64 + 55) * 4..(8 * 64 + 56) * 4];
        assert_eq!(a[0], b[0], "flat differs across synthesized triangle");
        assert!((i16::from(a[0]) - if last { 136 } else { 8 }).abs() <= 1);
    }
}

fn large_draw(indexed: bool, parameterized: bool, count: u32) -> Dump {
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = if parameterized {
        rectangle_fixture(false, false, false, false)
    } else {
        fixture::fixture()
    };
    let stride = if parameterized { 32 } else { 16 };
    let vertices_va = 0x1_000c_0000u64;
    // Keep the IB beyond the largest (100254 * 32-byte) vertex allocation.
    let index_va = 0x1_0040_0000u64;
    let source = page_mut(&mut dump, 0)[512..512 + stride * 3].to_vec();
    assert!(count >= 3 && count.is_multiple_of(3));
    let mut bytes = source.repeat((count / 3) as usize);
    bytes.resize(bytes.len().next_multiple_of(4096), 0);
    let vertices = bytes;
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = if indexed {
            vec![
                pkt3(opcode::INDEX_TYPE, 0, false),
                1,
                pkt3(opcode::DRAW_INDEX_2, 4, false),
                count,
                index_va as u32,
                (index_va >> 32) as u32,
                count,
                0,
            ]
        } else {
            vec![pkt3(opcode::DRAW_INDEX_AUTO, 1, false), count, 2]
        };
        words.splice(at..at + 3, draw);
        let at = words
            .iter()
            .position(|&w| {
                w == pkt3(
                    if indexed {
                        opcode::DRAW_INDEX_2
                    } else {
                        opcode::DRAW_INDEX_AUTO
                    },
                    if indexed { 4 } else { 1 },
                    false,
                )
            })
            .unwrap();
        words.splice(
            at..at,
            [
                pkt3(opcode::SET_UCONFIG_REG, 1, false),
                reg::VGT_PRIMITIVE_TYPE - 0xc000,
                4,
            ],
        );
    });
    inject_setup_context(
        &mut dump,
        &[
            (reg::VGT_INDX_OFFSET, 0),
            (reg::VGT_MULTI_PRIM_IB_RESET_EN, 0),
            // Every triangle covers the same pixels. The parameterized parent
            // exports alpha=.5 and enables blending, so repeating it 33418
            // times legitimately differs from blending the reference once.
            // Replace the target on each hit: this comparison isolates count,
            // 32-bit vertex IDs, and the direct/cached parameter paths.
            (reg::CB_BLEND0_CONTROL, 0),
        ],
    );
    edit_register(
        &mut dump,
        reg::SPI_SHADER_USER_DATA_VS_0,
        vertices_va as u32,
    );
    edit_register(
        &mut dump,
        reg::SPI_SHADER_USER_DATA_VS_0 + 1,
        1 | ((stride as u32) << 16),
    );
    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 2, count);
    let submit = dump.records.pop().unwrap();
    let mut add_input = |va, id, bytes: Vec<u8>| {
        dump.records.push(Record::Message(dump::map_message(
            2,
            &opgpu_runtime::Map {
                va,
                size: bytes.len() as u64,
                attr: opgpu_runtime::GPU_READ,
                backing: id,
                backing_offset: 0,
            },
            2,
        )));
        dump.records.push(Record::Page {
            id,
            offset: 0,
            bytes,
        });
    };
    add_input(vertices_va, 6, vertices);
    if indexed {
        // Unique 32-bit IDs exercise both IB values and export-buffer offsets
        // across 65536, rather than only repeating indices 0,1,2.
        let mut bytes: Vec<_> = (0..count).flat_map(u32::to_le_bytes).collect();
        bytes.resize(bytes.len().next_multiple_of(4096), 0);
        add_input(index_va, 7, bytes);
    }
    dump.records.push(submit);
    dump
}

#[test]
fn repeated_translucent_triangles_explain_large_draw_mismatch() {
    let dump = rectangle_fixture(false, false, false, false);
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let mut triangle = states[0].clone();
    triangle.primitive_type = 4;
    triangle.draw.count = 3;
    assert!(triangle.targets[0].blend_enabled());
    assert_eq!(triangle.targets[0].blend, 0x65010504);
    let queries = [[0, 1], [0, 2]];
    let stats = draw_probe::colours_at(&runtime.device.mappings, &pages, &triangle, Some(&queries));
    assert_eq!(stats.points.len(), 2);
    for (point, (once, repeated)) in stats.points.iter().zip([
        ([133, 9, 10, 136], [249, 2, 4, 255]),
        ([131, 9, 12, 136], [245, 2, 8, 255]),
    ]) {
        assert_eq!(point.rgba[3], 0.5);
        // SRC_ALPHA/INV_SRC_ALPHA for RGB, ONE/INV_SRC_ALPHA for alpha.
        // The closed form demonstrates the reported pixels without a GPU;
        // it is not a model of per-fragment framebuffer rounding.
        let bgra_after = |hits: i32| {
            let keep = (1.0 - point.rgba[3]).powi(hits);
            [2, 1, 0, 3].map(|channel| {
                let limit = if channel == 3 {
                    1.0
                } else {
                    point.rgba[channel]
                };
                ((limit + (17.0 / 255.0 - limit) * keep) * 255.0).round() as u8
            })
        };
        assert_eq!(bgra_after(1), once, "pixel {:?}", point.xy);
        assert_eq!(bgra_after(100254 / 3), repeated, "pixel {:?}", point.xy);
    }
}

#[test]
fn large_auto_and_indexed_fixtures_have_bounded_mapped_inputs() {
    use opgpu_drawstate::{descriptor::BufferRsrc, state::DrawKind, Stage};
    let queries = [[0, 1], [0, 2], [16, 48]];
    for indexed in [false, true] {
        for parameterized in [false, true] {
            let dump = large_draw(indexed, parameterized, 100254);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            let d = &states[0];
            assert_eq!(d.draw.count, 100254);
            assert_eq!(d.primitive_type, 4);
            assert!(!d.targets[0].blend_enabled());
            assert_eq!(matches!(d.draw.kind, DrawKind::Index2 { .. }), indexed);
            let descriptor = BufferRsrc(
                d.shader(Stage::Vs).unwrap().user_data[..4]
                    .try_into()
                    .unwrap(),
            );
            assert_eq!(descriptor.num_records(), 100254);
            assert_eq!(descriptor.stride(), if parameterized { 32 } else { 16 });
            let stride = descriptor.stride() as usize;
            let mut source = vec![0; stride * 3];
            runtime
                .device
                .mappings
                .read(&pages, 2, descriptor.base(), &mut source)
                .unwrap();
            // Cross the old 16-bit boundary and include the final vertex.
            for id in [0u32, 65535, 65536, 65537, 65538, 100253] {
                let mut vertex = vec![0; stride];
                runtime
                    .device
                    .mappings
                    .read(
                        &pages,
                        2,
                        descriptor.base() + u64::from(id) * stride as u64,
                        &mut vertex,
                    )
                    .unwrap();
                let start = (id % 3) as usize * stride;
                assert_eq!(vertex, source[start..start + stride]);
                if let Some(va) = d.draw.first_index_addr() {
                    let mut index = [0; 4];
                    runtime
                        .device
                        .mappings
                        .read(&pages, 2, va + u64::from(id) * 4, &mut index)
                        .unwrap();
                    assert_eq!(u32::from_le_bytes(index), id);
                }
            }
            let reference_dump = large_draw(indexed, parameterized, 3);
            let (reference_runtime, reference_pages, reference_states) =
                rectangle_capture_states(&reference_dump);
            assert!(!reference_states[0].targets[0].blend_enabled());
            let reference = draw_probe::colours_at(
                &reference_runtime.device.mappings,
                &reference_pages,
                &reference_states[0],
                Some(&queries),
            );
            assert_eq!(reference.points.len(), queries.len());
            // Interpret actual guest fetch/VS/PS code for triangles on either
            // side of 65536 and at the end, without interpreting all 100254 IDs.
            for first in [0u32, 65535, 65538, 100251] {
                let mut triangle = d.clone();
                triangle.draw.count = 3;
                if let Some(va) = d.draw.first_index_addr() {
                    triangle.draw.kind = DrawKind::Index2 {
                        index_addr: va + u64::from(first) * 4,
                        max_size: 3,
                    };
                } else {
                    triangle.index_offset = first;
                }
                let stats = draw_probe::colours_at(
                    &runtime.device.mappings,
                    &pages,
                    &triangle,
                    Some(&queries),
                );
                assert_eq!(stats.points.len(), reference.points.len());
                for (actual, expected) in stats.points.iter().zip(&reference.points) {
                    assert_eq!(actual.xy, expected.xy);
                    assert_eq!(
                        actual.rgba, expected.rgba,
                        "indexed={indexed} parameterized={parameterized} first={first}"
                    );
                }
            }
            compile_frame(dump);
        }
    }
}
fn assert_large_draw_matches_reference(indexed: bool, parameterized: bool) {
    let (expected, reference_stats) =
        execute_synthetic_pixels_with_stats(large_draw(indexed, parameterized, 3));
    let (actual, large_stats) =
        execute_synthetic_pixels_with_stats(large_draw(indexed, parameterized, 100254));
    assert_eq!(reference_stats.vertex_prepasses, 0);
    assert_eq!(large_stats.vertex_prepasses, u64::from(parameterized),
        "indexed={indexed} parameterized={parameterized}: expected large parameterized draw to use the export prepass");
    assert_eq!(actual.len(), expected.len());
    let differing_bytes = actual.iter().zip(&expected).filter(|(a, b)| a != b).count();
    let first = actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .enumerate()
        .find(|(_, (a, b))| a != b);
    assert_eq!(differing_bytes, 0,
        "indexed={indexed} parameterized={parameterized}: first differing BGRA pixel (index, (actual, expected))={first:?}");
}

// Independent libtest cases ensure a failure cannot suppress later combinations.
#[test]
#[ignore = "requires Vulkan/MoltenVK; 100254 auto vertices, position only"]
fn gpu_large_auto_and_indexed_draws_auto_position_only() {
    assert_large_draw_matches_reference(false, false);
}
#[test]
#[ignore = "requires Vulkan/MoltenVK; 100254 auto vertices and parameter export prepass"]
fn gpu_large_auto_and_indexed_draws_auto_parameterized() {
    assert_large_draw_matches_reference(false, true);
}
#[test]
#[ignore = "requires Vulkan/MoltenVK; 100254 unique 32-bit indices, position only"]
fn gpu_large_auto_and_indexed_draws_indexed_position_only() {
    assert_large_draw_matches_reference(true, false);
}
#[test]
#[ignore = "requires Vulkan/MoltenVK; 100254 unique 32-bit indices and parameter export prepass"]
fn gpu_large_auto_and_indexed_draws_indexed_parameterized() {
    assert_large_draw_matches_reference(true, true);
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; separate front/back stencil references must swap when facing changes"]
fn gpu_stencil_backface_references() {
    let mut results = Vec::new();
    for clockwise in [false, true] {
        let mut dump = d32s8(0x007007f7);
        inject_setup_context(
            &mut dump,
            &[
                (reg::DB_STENCIL_CONTROL, (3 << 4) | (3 << 16)),
                (reg::PA_SU_SC_MODE_CNTL, if clockwise { 4 } else { 0 }),
            ],
        );
        let (_, _, states) = rectangle_capture_states(&dump);
        let stencil = opgpu_surface::resolve::stencil_plane(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &states[0].depth.target.unwrap(),
        )
        .unwrap();
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summary = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert_eq!(
            (summary[0].executed_draws, summary[0].skipped_draws),
            (1, 0)
        );
        assert_label_and_interrupt(&out);
        let mut bytes = vec![0; stencil.bytes as usize];
        runtime
            .device
            .mappings
            .read(&pages, 2, stencil.base, &mut bytes)
            .unwrap();
        results.push(bytes[stencil.levels[0].layout.offset(8, 55, 0) as usize]);
        assert_eq!(bytes[stencil.levels[0].layout.offset(55, 8, 0) as usize], 7);
    }
    results.sort_unstable();
    assert_eq!(results, [42, 99]);
}

#[test]
#[ignore = "requires Vulkan; CPU/GPU D32/S8 guest bytes, labels, HTILE words and valid-prefix recovery"]
fn gpu_depth_stencil_publication_matches_cpu_including_htile_and_fault_prefix() {
    use opgpu_runtime::Backing;
    fn run(
        dump: &Dump,
        cpu: bool,
    ) -> (
        Option<opgpu_runtime::Fault>,
        opgpu_runtime::Summary,
        Vec<Vec<u8>>,
        Vec<Event>,
        opgpu_vulkan::SurfaceStats,
        opgpu_vulkan::PhaseStats,
    ) {
        let mut runtime = Runtime::default();
        let mut engine = opgpu_runtime::draw::DrawEngine::default();
        engine.cpu_depth_stencil_tiling = cpu;
        engine.disable_host_import = true;
        runtime.lane.draws = Some(engine);
        let mut pages = PageImages::default();
        let mut output = Output::default();
        let error = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut output)
            .err();
        let memory = dump
            .records
            .iter()
            .filter_map(|r| {
                if let Record::Page { id, offset, bytes } = r {
                    let mut out = vec![0; bytes.len()];
                    pages.read(*id, *offset, &mut out).unwrap();
                    Some(out)
                } else {
                    None
                }
            })
            .collect();
        let engine = runtime.lane.draws.as_ref().unwrap();
        (
            error,
            runtime.last_summary,
            memory,
            output.events,
            engine.surface_stats(),
            engine.phase_stats(),
        )
    }
    let mut fixtures = vec![d32s8(0x00700777)];
    for clear_tag in [false, true] {
        for clear_draw in [false, true] {
            fixtures.push(htile_fixture(clear_tag, clear_draw));
        }
    }
    for htile in [false, true] {
        for depth_only in [false, true] {
            fixtures.push(depth_clear_then_colour_fixture(htile, depth_only));
        }
    }
    for read_only_view in [false, true] {
        fixtures.push(separate_nonwriting_depth_fixture(true, read_only_view));
    }
    let [prefix, completed, faulting] = depth_fault_prefix_fixtures(true);
    fixtures.push(completed.clone());
    fixtures.push(faulting);
    for (index, dump) in fixtures.iter().enumerate() {
        let cpu = run(dump, true);
        let gpu = run(dump, false);
        assert_eq!(gpu.0, cpu.0, "fixture {index}: fault");
        assert_eq!(gpu.1, cpu.1, "fixture {index}: summary");
        assert_eq!(
            gpu.2, cpu.2,
            "fixture {index}: all guest bytes including HTILE and padding"
        );
        assert_eq!(gpu.3, cpu.3, "fixture {index}: labels and interrupts");
        assert!(
            gpu.5.fence_waits <= cpu.5.fence_waits,
            "fixture {index}: no added waits"
        );
        assert!(gpu.4.depth_detile_bytes > 0, "fixture {index}: GPU LOAD");
        assert_eq!(cpu.4.depth_detile_bytes, 0);
        assert_eq!(cpu.4.stencil_detile_bytes, 0);
        if index == fixtures.len() - 1 {
            for (cpu_tiling, recovered) in [(true, &cpu), (false, &gpu)] {
                let reference = run(&prefix, cpu_tiling);
                let suffix = run(&completed, cpu_tiling);
                assert_eq!(reference.0, None);
                assert_eq!(suffix.0, None);
                assert_depth_fixture_samples(&prefix, &reference.2, 0.5, Some(42));
                assert_depth_fixture_samples(&completed, &suffix.2, 0.75, Some(99));
                assert_ne!(
                    depth_fixture_outputs(&prefix, &reference.2),
                    depth_fixture_outputs(&completed, &suffix.2)
                );
                assert!(
                    matches!(&recovered.0, Some(opgpu_runtime::Fault::BadPacket { reason, .. }) if reason.contains("Memory")),
                    "expected GPU shader memory fault: {:?}",
                    recovered.0
                );
                assert_eq!(recovered.5.recovery_waits, 1);
                assert_eq!(recovered.1.executed_draws, 1);
                assert_eq!(recovered.1.skipped_draws, 0);
                assert!(
                    matches!(recovered.3.as_slice(), [Event::Error { .. }]),
                    "fault must withhold EOP and submit completion"
                );
                // Shader and IB bytes differ between fixtures; compare every
                // output byte, including all untouched plane/padding bytes.
                assert_eq!(
                    depth_fixture_outputs(dump, &recovered.2),
                    depth_fixture_outputs(&prefix, &reference.2),
                    "cpu_tiling={cpu_tiling}: speculative suffix survived recovery"
                );
            }
        }
    }
}

#[path = "htile_deferred.rs"]
pub(crate) mod htile_deferred;
