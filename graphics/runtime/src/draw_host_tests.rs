// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
use super::*;
use crate::PageImages;
use std::cell::Cell;

#[test]
fn pending_serial_bounds_cover_sealed_prefixes_active_tails_and_skipped_gaps() {
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let d = &states[0];
    let pending = |serial| Pending {
        serial,
        ctx: fixture::CTX,
        regs: Default::default(),
        packets: PacketState::default(),
        packet: DrawPacket {
            kind: d.draw.kind,
            count: d.draw.count,
            initiator: d.draw.initiator,
            predicate: d.draw.predicate,
        },
        key: (fixture::CTX, "auto", 4, 3, 1),
        textured: false,
        refusals: Default::default(),
        depth_write: false,
        z_write: false,
        stencil_write: false,
    };
    let target = resident_fixture(0);
    let mut engine = DrawEngine::default();
    assert_eq!(engine.pending_serial_bounds(), None);
    engine.pending.push(pending(2));
    assert_eq!(engine.pending_serial_bounds(), Some((2, 2)));
    for serial in [2, 4, 7] {
        engine.intervals.push(DrawInterval {
            target: target.clone(),
            depth: None,
            pending: std::mem::take(&mut engine.pending),
            reason: "acquire_mem",
            keep_native: false,
            outputs: [None, None],
            submitted: false,
            gpu_writes: None,
            spans: Vec::new(),
        });
        assert_eq!(engine.pending_serial_bounds(), Some((2, serial)));
        engine
            .pending
            .push(pending(serial + if serial == 2 { 2 } else { 3 }));
    }
    assert_eq!(engine.pending_serial_bounds(), Some((2, 10)));
    engine.intervals.clear();
    assert_eq!(engine.pending_serial_bounds(), Some((10, 10)));
    engine.pending.clear();
    assert_eq!(engine.pending_serial_bounds(), None);
}

#[test]
fn wait_attribution_preserves_exact_code_pointer_and_index_dependency_cuts() {
    let (maps, mut backing, engine, mut d) = shader_host_read_fixture(false, true);
    write_shader_words(&mut backing, 0, &[0xbf81_0000]);
    assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    d.shaders[0].addr = SHADER_TEST_ALIAS + SHADER_TEST_DIRTY;
    assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    d.shaders[0].addr = SHADER_TEST_VA;
    d.shaders[0].user_data = vec![(SHADER_TEST_ALIAS + SHADER_TEST_DIRTY) as u32, 0];
    assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    d.shaders.clear();
    for (addr, expected) in [
        (SHADER_TEST_ALIAS + SHADER_TEST_DIRTY, true),
        (SHADER_TEST_ALIAS + SHADER_TEST_DIRTY + 256, false),
    ] {
        d.draw.kind = DrawKind::Index2 {
            index_addr: addr,
            max_size: 3,
        };
        d.draw.count = 3;
        d.draw.index_type = 0;
        assert_eq!(
            engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d),
            expected
        );
    }
}

fn mirror_word(mirror: &Mirror, va: u64) -> [u8; 4] {
    let mut bases = [None; crate::buffer_ranges::SLOTS];
    bases[0] = Some(va);
    let table = mirror.buffer_table(&bases, &[]);
    let lo = u64::from(table[0]) | (u64::from(table[1]) << 32);
    let limit = u64::from(table[2]) | (u64::from(table[3]) << 32);
    assert!(va >= lo && va - lo < limit);
    let offset = u64::from(table[4]) | (u64::from(table[5]) << 32);
    let at = (offset + va - lo) as usize;
    mirror.bytes[at..at + 4].try_into().unwrap()
}

#[test]
fn destroy_and_authority_revocation_drop_only_the_retired_context_mirror() {
    struct Sink;
    impl crate::Sink for Sink {
        fn event(&mut self, _: crate::Event) {}
        fn log(&mut self, _: crate::Log) {}
    }
    for (ty, size, remaining_attr) in [
        (0x11, 0, 0),
        (0x21, 8192, 0),
        (0x22, 8192, crate::GPU_WRITE),
        (0x22, 8192, crate::GPU_READ),
        (0x21, 4096, 0),
        (0x22, 4096, crate::GPU_WRITE),
        (0x22, 4096, crate::GPU_READ),
    ] {
        let mut runtime = crate::Runtime::default();
        let mut pages = PageImages::default();
        let mut engine = DrawEngine::default();
        for ctx in [1, 2] {
            runtime.create(ctx).unwrap();
            for off in [0, 4096] {
                runtime
                    .device
                    .mappings
                    .map(
                        ctx,
                        crate::Map {
                            va: 0x4000 + off,
                            size: 4096,
                            attr: crate::GPU_READ | crate::GPU_WRITE,
                            backing: ctx,
                            backing_offset: off,
                        },
                    )
                    .unwrap();
            }
            pages.insert(ctx, 0, vec![ctx as u8; 8192]).unwrap();
            Mirror::refresh_cached(
                engine.mirrors.entry(ctx),
                &runtime.device.mappings,
                &pages,
                ctx,
                None,
                &mut engine.mirror_stats,
                None,
            )
            .unwrap_or_else(|_| panic!("prime mirror"));
        }
        engine.uploaded.insert(if size == 4096 { 2 } else { 1 }, 7);
        runtime.lane.draws = Some(engine);
        // A failed mutation and an ATTR that preserves GPU authority must
        // retain the coherent mirror. Only confirmed revocation invalidates it.
        for (change, len, attr) in [
            (0x21, 8193u64, None),
            (0x22, 4096, Some(crate::GPU_READ | crate::GPU_WRITE)),
        ] {
            let mut body = 1u32.to_le_bytes().to_vec();
            body.extend(0x4000u64.to_le_bytes());
            body.extend(len.to_le_bytes());
            if let Some(attr) = attr {
                body.extend(attr.to_le_bytes());
            }
            let result = crate::dump::execute_message(
                &mut runtime,
                &mut pages,
                &crate::dump::message(change, 9, &body),
                &mut crate::clock::HostClock::default(),
                &mut Sink,
            );
            assert_eq!(result.is_err(), change == 0x21);
            assert!(runtime
                .lane
                .draws
                .as_mut()
                .unwrap()
                .mirrors
                .entry(1)
                .is_some());
        }
        let mut body = 1u32.to_le_bytes().to_vec();
        if ty != 0x11 {
            body.extend(0x4000u64.to_le_bytes());
            body.extend((size as u64).to_le_bytes());
        }
        if ty == 0x22 {
            body.extend(remaining_attr.to_le_bytes());
        }
        crate::dump::execute_message(
            &mut runtime,
            &mut pages,
            &crate::dump::message(ty, 10, &body),
            &mut crate::clock::HostClock::default(),
            &mut Sink,
        )
        .unwrap();
        let engine = runtime.lane.draws.as_mut().unwrap();
        assert!(engine.mirrors.entry(1).is_none());
        assert!(engine.mirrors.entry(2).is_some());
        assert_eq!(
            engine.uploaded,
            if size == 4096 {
                BTreeMap::from([(2, 7)])
            } else {
                BTreeMap::new()
            }
        );
        if size == 4096 {
            assert!(runtime
                .device
                .mappings
                .entries(1)
                .unwrap()
                .iter()
                .any(|map| { map.va == 0x5000 && map.attr & crate::GPU_READ != 0 }));
            let rebuilds = engine.mirror_stats.rebuild_missing;
            Mirror::refresh_cached(
                engine.mirrors.entry(1),
                &runtime.device.mappings,
                &pages,
                1,
                None,
                &mut engine.mirror_stats,
                None,
            )
            .unwrap_or_else(|_| panic!("rebuild after partial revocation"));
            assert_eq!(engine.mirror_stats.rebuild_missing, rebuilds + 1);
        }
        if ty == 0x11 {
            runtime.create(1).unwrap();
            let engine = runtime.lane.draws.as_mut().unwrap();
            assert!(
                engine.mirrors.entry(1).is_none(),
                "recycled context ID must be cold"
            );
            assert!(!engine.uploaded.contains_key(&1));
            // Match the GPU lifecycle fixture: destroy/create keeps physical
            // backing alive. Reset it in place and restore the new context's
            // mappings before its first mirror admission, without reinserting
            // overlapping page images.
            pages.write(1, 0, &vec![0x91; 8192]).unwrap();
            for off in [0, 4096] {
                runtime
                    .device
                    .mappings
                    .map(
                        1,
                        crate::Map {
                            va: 0x4000 + off,
                            size: 4096,
                            attr: crate::GPU_READ | crate::GPU_WRITE,
                            backing: 1,
                            backing_offset: off,
                        },
                    )
                    .unwrap();
            }
            let rebuilds = engine.mirror_stats.rebuild_missing;
            let changed = engine
                .mirrors
                .refresh_cached(
                    &runtime.device.mappings,
                    &pages,
                    1,
                    None,
                    &mut engine.mirror_stats,
                    None,
                )
                .unwrap_or_else(|_| panic!("recreated context admission"));
            let mirror = engine.mirrors.entry(1).as_ref().unwrap();
            assert_eq!(changed, [(0, mirror.bytes.len())]);
            assert_eq!(mirror_word(mirror, 0x4000), [0x91; 4]);
            assert_eq!(engine.mirror_stats.rebuild_missing, rebuilds + 1);
            assert!(engine.mirrors.entry(2).is_some());
        }
    }
}

#[test]
fn rectlist_interp_mov_compiler_guard_preserves_flat_selectors() {
    use crate::shader::GraphicsAbi;
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let d = &states[0];
    for selector in 0..3 {
        let program = Program::build(
            &[
                0xbefc0380,            // s_mov_b32 m0,0
                0xc8020000 | selector, // v_interp_mov_f32 v0,selector,attr0.x
                0x7e0202f2,
                0x7e040280,
                0x7e0602f2,
                0xf800180f,
                0x03020100,
                0xbf810000,
            ],
            Kind::Shader,
        )
        .unwrap();
        for flat in [false, true] {
            let mut io = d.io;
            io.ps_in_control = 1;
            io.vs_out_config = 0;
            io.ps_input_cntl[0] = if flat { 1 << 10 } else { 0 };
            let mut abi = GraphicsAbi::new(
                d.shader(Stage::Ps).unwrap().clone(),
                d.launch(Stage::Ps).unwrap(),
                io.col_format,
                false,
            )
            .with_io(io)
            .with_rectlist(true, false);
            let result = opgpu_gcn_spirv::compile(&program, &mut abi);
            if flat {
                assert!(result.is_ok(), "flat selector={selector}: {result:?}");
            } else {
                assert!(
                    matches!(
                        result,
                        Err(opgpu_gcn_spirv::CompileError::Abi {
                            error: opgpu_gcn_spirv::AbiError::Unsupported(
                                "RECTLIST non-flat VINTRP MOV coefficients"
                            ),
                            ..
                        })
                    ),
                    "selector={selector}: {result:?}"
                );
            }
        }
    }
}

#[test]
fn rectlist_complete_triples_bound_expansion_and_index_reads() {
    let (runtime, mut pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut maps = runtime.device.mappings;
    let mut d = states[0].clone();
    d.primitive_type = 17;
    for count in 0..9 {
        d.draw.count = count;
        let want: Vec<_> = (0..count / 3)
            .flat_map(|n| [n * 3, n * 3 + 1, n * 3 + 2, n * 3, n * 3 + 1, n * 3 + 2])
            .collect();
        assert_eq!(
            draw_vertex_count(&d).unwrap_or_else(|_| panic!("count")),
            (count / 3) * 6
        );
        assert_eq!(
            triangle_vertices(&maps, &pages, fixture::CTX, &d).unwrap_or_else(|_| panic!("auto")),
            want
        );
    }
    // Only the three complete indices are mapped. An unused tail read crosses
    // straight into a hole, even though the packet advertises five indices.
    let va = 0x80000;
    pages
        .insert(
            100,
            0,
            [10u32, 11, 12]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect(),
        )
        .unwrap();
    maps.map(
        fixture::CTX,
        crate::Map {
            va,
            size: 12,
            attr: crate::GPU_READ,
            backing: 100,
            backing_offset: 0,
        },
    )
    .unwrap();
    d.draw.kind = DrawKind::Index2 {
        index_addr: va,
        max_size: 5,
    };
    d.draw.index_type = 1;
    for count in [3, 4, 5] {
        d.draw.count = count;
        assert_eq!(
            triangle_vertices(&maps, &pages, fixture::CTX, &d)
                .unwrap_or_else(|_| panic!("indexed count={count}")),
            [10, 11, 12, 10, 11, 12]
        );
    }
    for count in [1, 2] {
        d.draw.count = count;
        d.draw.kind = DrawKind::Index2 {
            index_addr: 0xdead0000,
            max_size: 2,
        };
        assert!(triangle_vertices(&maps, &pages, fixture::CTX, &d)
            .unwrap_or_else(|_| panic!("empty"))
            .is_empty());
    }
    for mode in 0..8 {
        d.raster.su_sc_mode_cntl = mode;
        assert_eq!(raster_cull(&d), 0);
        d.primitive_type = 4;
        assert_eq!(raster_cull(&d), mode & 3);
        d.primitive_type = 17;
    }
}

#[test]
fn z_only_depth_frame_reads_and_writes_no_stencil_plane() {
    let (runtime, mut pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut maps = runtime.device.mappings;
    let mut d = states[0].clone();
    d.depth.depth_control = 0x76;
    d.depth.target = Some(state::DepthTarget {
        z_info: 3 | (5 << 20),
        stencil_info: 1 | (31 << 20),
        depth_info: 0xc20,
        z_read_base: 0x600,
        z_write_base: 0x600,
        stencil_read_base: 0xdead0001,
        stencil_write_base: 0xbeef0001,
        size: 7 | (7 << 11),
        slice: 63,
        view: 0,
        htile_base: 0,
    });
    assert!(!stencil_used(&d));
    assert_eq!(depth_format(&d), opgpu_vulkan::DepthFormat::D32);
    let surface = resolve_depth(&d)
        .unwrap_or_else(|_| panic!("unused stencil layout must not be resolved"))
        .unwrap();
    let bytes = 0.25f32.to_le_bytes().repeat(surface.bytes as usize / 4);
    maps.map(
        fixture::CTX,
        crate::Map {
            va: surface.base,
            size: surface.bytes,
            attr: crate::GPU_READ | crate::GPU_WRITE,
            backing: 100,
            backing_offset: 0,
        },
    )
    .unwrap();
    pages.insert(100, 0, bytes).unwrap();
    let mut host = HostStats::default();
    let mut frame = DepthFrame::load(
        &maps,
        &pages,
        fixture::CTX,
        &d,
        surface.clone(),
        None,
        64,
        64,
        &mut host,
        false,
        None,
    )
    .unwrap_or_else(|_| panic!("load"));
    assert!(frame.stencil.is_none());
    assert_eq!(frame.pixels.len(), 64 * 64 * 4);
    let mut result = frame.pixels.clone();
    result[..4].copy_from_slice(&0.75f32.to_le_bytes());
    frame
        .store(&maps, &mut pages, fixture::CTX, &result, &mut host, None)
        .unwrap_or_else(|_| panic!("store"));
    assert_eq!(host.target_written_bytes, surface.bytes);
    d.depth.depth_control |= 1;
    assert!(stencil_used(&d));
    assert_eq!(depth_format(&d), opgpu_vulkan::DepthFormat::D32S8);
    assert!(
        resolve_depth(&d).is_err(),
        "active stencil must validate the same unusable plane"
    );
}

#[test]
fn pixel_center_translation_is_in_window_space_for_both_y_directions() {
    let (runtime, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
    let mut d = states[0].clone();
    for (yscale, origin, extent) in [(-32., 64., -64.), (32., 0., 64.)] {
        d.viewport.yscale = yscale;
        for (center, offset) in [(0, 0.5), (1, 0.)] {
            regs.write(0xa2f9, [0x2c | center]).unwrap();
            assert_eq!(
                raster_viewport(&regs, &d).unwrap_or_else(|_| panic!("viewport")),
                [offset, origin + offset, 64., extent]
            );
            // A half-pixel shift must not modify clip coordinates or scissors.
            assert_eq!(effective_scissor(&d), effective_scissor(&states[0]));
        }
    }
}

#[test]
fn depth_storage_budget_and_htile_refusals_are_independent_and_diagnostic() {
    let (runtime, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = states[0].clone();
    let regs = &runtime.state(fixture::CTX).unwrap().regs;
    d.depth.depth_control = 0x777;
    d.depth.target = Some(state::DepthTarget {
        z_info: 3 | (5 << 20),
        stencil_info: 1 | (5 << 20),
        depth_info: 0xc20,
        z_read_base: 0x1000,
        z_write_base: 0x1000,
        stencil_read_base: 0x2000,
        stencil_write_base: 0x2000,
        size: 1023 | (1023 << 11),
        slice: 1024 * 1024 - 1,
        view: 0,
        htile_base: 0x3000,
    });
    let surface = resolve_depth(&d)
        .unwrap_or_else(|_| panic!("256 MiB expanded plane should fit"))
        .unwrap();
    assert_eq!(surface.bytes, DEPTH_PLANE_BUDGET);
    let t = d.depth.target.as_mut().unwrap();
    t.size = 1023 | (1024 << 11);
    t.slice = 1024 * 1025 - 1;
    assert!(matches!(
        resolve_depth(&d),
        Err(DrawError::Skip("skipped_depth_target_resource_budget"))
    ));
    let signature =
        refusal_summary::draw_signature(2, "skipped_depth_target_resource_budget", regs, &d)
            .unwrap();
    assert!(signature.contains("z_bytes=268697600"));
    assert!(signature.contains("z_over_128mib=true"));
    assert!(signature.contains("z_over_budget=true"));
    assert!(signature.contains("htile=false"));
    d.depth.target.as_mut().unwrap().z_info |= 1 << 29;
    assert!(matches!(
        htile::Layout::resolve(regs, &d),
        Err(DrawError::Skip("skipped_htile_combined_z_stencil"))
    ));
    let signature =
        refusal_summary::draw_signature(2, "skipped_depth_target_htile", regs, &d).unwrap();
    assert!(signature.contains("htile=true htile_base=0x300000"));
    assert!(signature.contains("z_over_budget=true"));
    assert!(signature
        .contains("z_metadata=Metadata { cmask_fast_clear: false, fmask: false, htile: true }"));
}

#[test]
fn draw_clear_stencil_uses_clear_value_and_records_writes_on_both_faces() {
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = states[0].clone();
    d.depth.depth_control = 0x007007f7;
    d.depth.render_control = 3;
    d.depth.stencil_clear = 0x1a5;
    d.depth.stencil_ref_mask = 0x00ff_ff2a;
    d.depth.stencil_ref_mask_bf = 0x00ff_ff63;
    d.depth.target = Some(state::DepthTarget {
        z_info: 3,
        stencil_info: 1,
        depth_info: 0,
        z_read_base: 0,
        z_write_base: 0,
        stencil_read_base: 0,
        stencil_write_base: 0,
        size: 0,
        slice: 0,
        view: 0,
        htile_base: 0,
    });
    let state = stencil_state(&d).unwrap_or_else(|_| panic!("clear stencil"));
    assert!(state.enabled && stencil_writes(&d) && db_writes(&d));
    for face in [state.front, state.back] {
        assert_eq!(face.reference, 0xa5);
        assert_eq!(face.write_mask, 255);
        assert_eq!(face.pass_op.as_raw(), 2); // VkStencilOp::REPLACE
        assert_eq!(face.compare_op.as_raw(), 7); // ALWAYS
        assert_eq!(face.fail_op.as_raw(), 0);
        assert_eq!(face.depth_fail_op.as_raw(), 0);
    }
    d.depth.render_control = 0;
    assert!(!stencil_writes(&d), "ordinary KEEP must not become a clear");
}

#[test]
fn rectangle_export_coefficients_cover_two_triangles_and_preserve_winding() {
    let source = [[2., 3., 0.2, 1.], [6., 3., 0.4, 2.], [2., 8., 0.6, 3.]];
    let expanded = crate::shader::RECT_CORNERS.map(|weights| {
        std::array::from_fn::<_, 4, _>(|k| {
            (0..3)
                .map(|n| f32::from(weights[n]) * source[n][k])
                .sum::<f32>()
        })
    });
    assert_eq!(&expanded[..3], &source);
    assert_eq!(expanded[3], [6., 8., 0.8, 4.]);
    let area = |v: &[[f32; 4]]| {
        (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[1][1] - v[0][1]) * (v[2][0] - v[0][0])
    };
    assert_eq!(area(&expanded[..3]), 20.);
    assert_eq!(area(&expanded[3..]), 20.);
    let (runtime, pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = states[0].clone();
    d.primitive_type = 17;
    d.index_offset = 0x8000_0000;
    let ids = triangle_vertices(&runtime.device.mappings, &pages, fixture::CTX, &d)
        .unwrap_or_else(|_| panic!("rect indices"));
    assert_eq!(
        ids,
        [
            0x8000_0000,
            0x8000_0001,
            0x8000_0002,
            0x8000_0000,
            0x8000_0001,
            0x8000_0002
        ]
    );
    d.primitive_type = 4;
    for kind in [
        DrawKind::Auto,
        DrawKind::Index2 {
            index_addr: 0,
            max_size: 100254,
        },
    ] {
        d.draw.kind = kind;
        d.draw.count = 100254;
        assert_eq!(draw_vertex_count(&d).ok(), Some(100254));
        d.draw.count = u32::MAX;
        assert!(matches!(
            draw_vertex_count(&d),
            Err(DrawError::Skip("skipped_geometry_resource_budget"))
        ));
        // An impossible indexed request is rejected before reading address 0.
        assert!(matches!(
            triangle_vertices(&runtime.device.mappings, &pages, fixture::CTX, &d),
            Err(DrawError::Skip("skipped_geometry_resource_budget"))
        ));
    }
    for (primitive, count, expanded) in [(4, 5, 3), (6, 5, 9), (17, 8, 12)] {
        d.primitive_type = primitive;
        d.draw.count = count;
        assert_eq!(draw_vertex_count(&d).ok(), Some(expanded));
    }
}

#[test]
fn rectangle_precompute_cached_and_direct_exports_validate_for_position_and_flat_io() {
    use crate::shader::{GraphicsAbi, VertexMode};
    use opgpu_gcn_spirv::rspirv::binary::Assemble;
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let d = &states[0];
    let program = Program::build(
        &[
            0xe00c2000, 0x80000400, 0xbf8c0f70, 0xf80008cf, 0x07060504, 0xf800020f, 0x07060504,
            0xbf810000,
        ],
        Kind::Shader,
    )
    .unwrap();
    for parameters in [false, true] {
        let mut io = d.io;
        io.ps_in_control = u32::from(parameters);
        io.ps_input_cntl[0] = 1 << 10;
        for mode in [
            VertexMode::Direct,
            VertexMode::Precompute,
            VertexMode::Cached,
        ] {
            let mut abi = GraphicsAbi::new(
                d.shader(Stage::Vs).unwrap().clone(),
                d.launch(Stage::Vs).unwrap(),
                io.col_format,
                true,
            )
            .with_io(io)
            .with_rectlist(true, true)
            .with_vertex_mode(mode);
            let words = if mode == VertexMode::Cached {
                abi.cached_vertex_module().unwrap()
            } else {
                opgpu_gcn_spirv::compile(&program, &mut abi).unwrap()
            };
            let module = opgpu_gcn_spirv::rspirv::dr::load_words(&words).unwrap();
            assert_eq!(module.assemble(), words);
            let path = std::env::temp_dir().join(format!(
                "rect-export-{parameters}-{mode:?}-{}.spv",
                std::process::id()
            ));
            std::fs::write(
                &path,
                words
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let out = std::process::Command::new("spirv-val")
                .args(["--target-env", "vulkan1.1"])
                .arg(&path)
                .output()
                .unwrap();
            let _ = std::fs::remove_file(path);
            assert!(
                out.status.success(),
                "parameters={parameters} mode={mode:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

#[test]
fn d32_s8_cropped_roundtrip_preserves_padding_and_checks_both_writes_first() {
    for gpu_tiled in [false, true] {
        let (runtime, mut pages, states) =
            crate::capture_states::rectangle_capture_states(&fixture::fixture());
        let mut maps = runtime.device.mappings;
        let mut d = states[0].clone();
        d.depth.depth_control = 0x777;
        d.depth.stencil_control = 3 << 4;
        d.depth.stencil_ref_mask = 0x01ff_ff2a;
        d.depth.target = Some(state::DepthTarget {
            z_info: 3 | (5 << 20),
            stencil_info: 1 | (5 << 20),
            depth_info: 0xc20,
            z_read_base: 0x600,
            z_write_base: 0x600,
            stencil_read_base: 0x800,
            stencil_write_base: 0x800,
            size: 15 | (7 << 11),
            slice: 127,
            view: 0,
            htile_base: 0,
        });
        let depth = resolve_depth(&d)
            .unwrap_or_else(|_| panic!("depth"))
            .unwrap();
        let stencil = resolve_stencil(&d).unwrap_or_else(|_| panic!("stencil"));
        let zbytes: Vec<_> = (0..depth.bytes).map(|n| (n ^ (n >> 8)) as u8).collect();
        let sbytes: Vec<_> = (0..stencil.bytes).map(|n| (n ^ (n >> 5)) as u8).collect();
        for (id, base, bytes) in [
            (100, depth.base, zbytes.clone()),
            (101, stencil.base, sbytes.clone()),
        ] {
            maps.map(
                fixture::CTX,
                crate::Map {
                    va: base,
                    size: bytes.len() as u64,
                    attr: crate::GPU_READ | crate::GPU_WRITE,
                    backing: id,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(id, 0, bytes).unwrap();
        }
        let mut host = HostStats::default();
        let mut frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            depth.clone(),
            None,
            64,
            32,
            &mut host,
            gpu_tiled,
            None,
        )
        .unwrap_or_else(|_| panic!("load"));
        assert_eq!(frame.gpu_tiled, gpu_tiled);
        assert_eq!(host.cpu_depth_tiling_control, u64::from(!gpu_tiled));
        assert_eq!(host.cpu_depth_tiling_plan, 0);
        assert_eq!(
            frame.pixels.len(),
            if gpu_tiled {
                (depth.bytes + stencil.bytes) as usize
            } else {
                64 * 32 * 5
            }
        );
        let (x, y) = (11, 17);
        let z_at = depth.levels[0].layout.offset(x, y, 0) as usize;
        let s_at = stencil.levels[0].layout.offset(x, y, 0) as usize;
        let linear = if gpu_tiled {
            z_at
        } else {
            (y as usize * 64 + x as usize) * 4
        };
        let stencil_at = if gpu_tiled {
            depth.bytes as usize + s_at
        } else {
            64 * 32 * 4 + y as usize * 64 + x as usize
        };
        assert_eq!(&frame.pixels[linear..linear + 4], &zbytes[z_at..z_at + 4]);
        assert_eq!(frame.pixels[stencil_at], sbytes[s_at]);
        let mut result = frame.pixels.clone();
        result[linear..linear + 4].copy_from_slice(&0.75f32.to_le_bytes());
        result[stencil_at] = 93;
        maps.attr(fixture::CTX, stencil.base, stencil.bytes, crate::GPU_READ)
            .unwrap();
        assert!(frame
            .store(&maps, &mut pages, fixture::CTX, &result, &mut host, None)
            .is_err());
        let mut actual = vec![0; zbytes.len()];
        maps.read(&pages, fixture::CTX, depth.base, &mut actual)
            .unwrap();
        assert_eq!(
            actual, zbytes,
            "stencil permission failure cannot partially publish depth"
        );
        maps.attr(
            fixture::CTX,
            stencil.base,
            stencil.bytes,
            crate::GPU_READ | crate::GPU_WRITE,
        )
        .unwrap();
        frame
            .store(&maps, &mut pages, fixture::CTX, &result, &mut host, None)
            .unwrap_or_else(|_| panic!("store"));
        let mut want = zbytes;
        want[z_at..z_at + 4].copy_from_slice(&0.75f32.to_le_bytes());
        maps.read(&pages, fixture::CTX, depth.base, &mut actual)
            .unwrap();
        assert_eq!(actual, want);
        let mut actual = vec![0; sbytes.len()];
        let mut want = sbytes;
        want[s_at] = 93;
        maps.read(&pages, fixture::CTX, stencil.base, &mut actual)
            .unwrap();
        assert_eq!(actual, want);
        assert_eq!(host.target_written_bytes, depth.bytes + stencil.bytes);
        d.depth.target.as_mut().unwrap().z_info |= 1 << 2;
        assert!(resolve_depth(&d).is_err());
        assert!(resolve_stencil(&d).is_err());
    }
}

#[path = "../tests/support/draw_fixture.rs"]
mod fixture;

struct Counted {
    pages: PageImages,
    tracked: bool,
    change_queries: Cell<usize>,
    reads: Cell<usize>,
    writes: Vec<(u64, usize)>,
    publishes: usize,
    forbidden_read: Option<(u32, u64, u64)>,
}
impl Backing for Counted {
    fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
        if self.tracked {
            self.pages.generation(id, off, len)
        } else {
            Ok(None)
        }
    }
    fn revision(&self) -> Option<u64> {
        self.tracked.then(|| self.pages.revision()).flatten()
    }
    fn changes_since(&self, revision: u64) -> Option<Vec<(u32, u64, u64)>> {
        self.change_queries.set(self.change_queries.get() + 1);
        self.tracked
            .then(|| self.pages.changes_since(revision))
            .flatten()
    }
    fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
        self.pages.check(id, off, len, write)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        if let Some((pending_id, lo, hi)) = self.forbidden_read {
            assert!(
                id != pending_id || off >= hi || off + out.len() as u64 <= lo,
                "read pending GPU bytes: id={id} off={off:#x} len={}",
                out.len()
            );
        }
        self.reads.set(self.reads.get() + out.len());
        self.pages.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.writes.push((off, bytes.len()));
        self.pages.write(id, off, bytes)
    }
    fn publish(&mut self) -> Result<(), String> {
        self.publishes += 1;
        Ok(())
    }
}
fn setup(swap: u32) -> (Mappings, Counted, Resident) {
    let (runtime, pages, draws) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let surface = opgpu_surface::resolve::color_target(
        &Tables::liverpool(RowSize::Kib2),
        &draws.last().unwrap().targets[0],
    )
    .unwrap();
    let baseline = vec![17; surface.bytes as usize];
    let resident = Resident {
        input_epoch: None,
        imported: None,
        result: None,
        ctx: fixture::CTX,
        colour: true,
        deferred: false,
        gpu_tiled: false,
        surface,
        comp_swap: swap,
        baseline_pixels: baseline.clone(),
        baseline,
        aliases: Vec::new(),
        colour_alias_count: 0,
        dirty: true,
        versions: Vec::new(),
        revision: None,
    };
    (
        runtime.device.mappings,
        Counted {
            pages,
            tracked: true,
            change_queries: Cell::new(0),
            reads: Cell::new(0),
            writes: Vec::new(),
            publishes: 0,
            forbidden_read: None,
        },
        resident,
    )
}

#[test]
fn retained_target_reload_separates_immediate_htile_and_deferred_draws() {
    let (_, _, mut resident) = setup(1);
    for colour in [false, true] {
        resident.colour = colour;
        for deferred in [false, true] {
            resident.deferred = deferred;
            assert!(resident.reusable(fixture::CTX, &resident.surface, 1, colour, deferred));
            // An immediate HTILE clear/read can share CB with the next draw
            // after HTILE is disabled. Surface equality cannot supply that
            // deferred batch's LOAD; publish then create a new resident.
            assert!(!resident.reusable(fixture::CTX, &resident.surface, 1, colour, !deferred));
            assert!(!resident.reusable(fixture::CTX, &resident.surface, 1, !colour, deferred));
        }
    }
}

#[test]
fn refused_immediate_draws_do_not_count_before_index_admission() {
    let (runtime, mut pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let regs = &runtime.state(fixture::CTX).unwrap().regs;
    let mut d = states[0].clone();
    d.draw.initiator = 0;
    let mut engine = DrawEngine::default();
    for max_size in [2, 3] {
        d.draw.kind = DrawKind::Index2 {
            index_addr: 0xdead0000,
            max_size,
        };
        let result = engine.run(&runtime.device.mappings, &mut pages, fixture::CTX, regs, &d);
        if max_size == 2 {
            assert!(matches!(
                result,
                Err(DrawError::Skip("skipped_index_extent"))
            ));
        } else {
            assert!(matches!(result, Err(DrawError::Fault(_))));
        }
        assert_eq!(engine.immediate_draws, 0);
        assert_eq!(engine.native_attempts, 0);
        assert!(engine.gpu.is_none());
    }
}

#[test]
fn every_instance_count_reaches_index_admission_but_zero_count_stays_empty() {
    let (runtime, mut pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let regs = &runtime.state(fixture::CTX).unwrap().regs;
    for instances in [0, 1, 2, 64] {
        let d = state::derive(
            regs,
            &PacketState {
                num_instances: Some(instances),
                ..Default::default()
            },
            DrawPacket {
                kind: DrawKind::Index2 {
                    index_addr: 0xdead0000,
                    max_size: 2,
                },
                count: 3,
                initiator: 0,
                predicate: false,
            },
        );
        // Keep all the fixture's shader/target state; only replace its draw.
        let mut fixture_draw = states[0].clone();
        fixture_draw.draw = d.draw;
        let mut engine = DrawEngine::default();
        // NUM_INSTANCES > 1 is a draw class since S35 ln21 (instanced VS/PS).
        let expected = "skipped_index_extent";
        assert!(matches!(
            engine.run(&runtime.device.mappings, &mut pages, fixture::CTX, regs, &fixture_draw),
            Err(DrawError::Skip(reason)) if reason == expected
        ));
        fixture_draw.draw.count = 0;
        assert!(matches!(
            engine.run(
                &runtime.device.mappings,
                &mut pages,
                fixture::CTX,
                regs,
                &fixture_draw
            ),
            Err(DrawError::Skip("skipped_empty_draw"))
        ));
        assert!(engine.gpu.is_none());
    }
}

#[test]
fn instanced_draws_read_only_the_step_rates_their_vs_loads() {
    use opgpu_drawstate::regs::reg;
    let (runtime, mut pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let base = runtime.state(fixture::CTX).unwrap().regs.clone();
    let vs = states[0]
        .shaders
        .iter()
        .position(|s| s.stage == Stage::Vs)
        .unwrap();
    let index_draw = |d: &mut DrawState, instances| {
        d.draw.instances = instances;
        d.draw.kind = DrawKind::Index2 {
            index_addr: 0xdead0000,
            max_size: 2,
        };
        d.draw.initiator = 0;
    };
    // VGPR_COMP_CNT 0 (v0 only): no step rate register is read.
    let mut d = states[0].clone();
    index_draw(&mut d, 8);
    assert_eq!(instance_step_rates(&base, &d).unwrap(), Some([1, 1]));
    index_draw(&mut d, 1);
    assert_eq!(instance_step_rates(&base, &d).unwrap(), None);
    // VGPR_COMP_CNT 1 (v1 = InstanceID / VGT_INSTANCE_STEP_RATE_0).
    let mut d = states[0].clone();
    d.shaders[vs].rsrc1 |= 1 << 24;
    index_draw(&mut d, 8);
    let mut regs = base.clone();
    for (rate, expected) in [
        (None, Err("skipped_instance_step_rate_missing")),
        (Some(0), Err("skipped_instance_step_rate_zero")),
        (Some(3), Ok(Some([3, 1]))),
    ] {
        if let Some(rate) = rate {
            regs.write(VGT_INSTANCE_STEP_RATE_0, [rate]).unwrap();
        }
        assert_eq!(
            instance_step_rates(&regs, &d).map_err(|e| match e {
                DrawError::Skip(r) => r,
                e => panic!("{e:?}"),
            }),
            expected
        );
        // The refusal comes before any shader read or device creation.
        let mut engine = DrawEngine::default();
        let result = engine.run(&runtime.device.mappings, &mut pages, fixture::CTX, &regs, &d);
        match expected {
            Err(reason) => assert!(matches!(result, Err(DrawError::Skip(r)) if r == reason)),
            Ok(_) => assert!(matches!(
                result,
                Err(DrawError::Skip("skipped_index_extent"))
            )),
        }
        assert!(engine.gpu.is_none());
    }
    // v2 is InstanceID / VGT_INSTANCE_STEP_RATE_1 only while PRIMITIVEID_EN is
    // clear; with primitive ids enabled the second rate is not read.
    let mut d = states[0].clone();
    d.shaders[vs].rsrc1 |= 3 << 24;
    index_draw(&mut d, 8);
    d.missing.retain(|m| *m != Missing::Reg(reg::VGT_PRIMITIVEID_EN));
    d.io.primitive_id_en = 0;
    let mut regs = base.clone();
    regs.write(VGT_INSTANCE_STEP_RATE_0, [2]).unwrap();
    assert!(matches!(
        instance_step_rates(&regs, &d),
        Err(DrawError::Skip("skipped_instance_step_rate_missing"))
    ));
    regs.write(VGT_INSTANCE_STEP_RATE_1, [5]).unwrap();
    assert_eq!(instance_step_rates(&regs, &d).unwrap(), Some([2, 5]));
    d.io.primitive_id_en = 1;
    let mut regs = base.clone();
    regs.write(VGT_INSTANCE_STEP_RATE_0, [2]).unwrap();
    assert_eq!(instance_step_rates(&regs, &d).unwrap(), Some([2, 1]));
}

#[test]
fn instanced_draws_bound_every_instances_exports() {
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = states[0].clone();
    d.primitive_type = 4;
    d.draw.count = 6;
    d.draw.instances = 32400;
    assert_eq!(draw_vertex_count(&d).unwrap(), 6);
    // 64 MiB / 84 bytes per export: 798915 exports over all instances.
    d.draw.instances = 798915 / 6;
    assert_eq!(draw_vertex_count(&d).unwrap(), 6);
    d.draw.instances = 798915 / 6 + 1;
    assert!(matches!(
        draw_vertex_count(&d),
        Err(DrawError::Skip("skipped_geometry_resource_budget"))
    ));
    d.draw.instances = u32::MAX;
    assert!(matches!(
        draw_vertex_count(&d),
        Err(DrawError::Skip("skipped_geometry_resource_budget"))
    ));
}

#[test]
fn huge_instanced_geometry_is_refused_before_any_guest_read_or_device() {
    let (runtime, mut pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let regs = &runtime.state(fixture::CTX).unwrap().regs;
    for primitive in [4, 6, 17] {
        for count in [u32::MAX - 2, u32::MAX - 1, u32::MAX] {
            for instances in [1, 2, u32::MAX - 1, u32::MAX] {
                let mut d = states[0].clone();
                d.primitive_type = primitive;
                d.draw.count = count;
                d.draw.instances = instances;
                for stride in [16, 80, 288, MAX_VERTEX_RECORD_BYTES, usize::MAX] {
                    assert!(matches!(
                        prepass_budget(&d, stride, true),
                        Err(DrawError::Skip("skipped_geometry_resource_budget"))
                    ));
                }
                // No readable MAPs: even index/shader reads would fail here.
                let mut engine = DrawEngine::default();
                assert!(matches!(
                    engine.run(&Mappings::default(), &mut pages, fixture::CTX, regs, &d),
                    Err(DrawError::Skip("skipped_geometry_resource_budget"))
                ));
                assert!(engine.gpu.is_none());
                assert_eq!(engine.native_attempts, 0);
                assert_eq!(engine.immediate_draws, 0);
            }
        }
    }
}

#[test]
fn geometry_and_prepass_budgets_include_expansion_instances_and_record_size() {
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    for (primitive, input, output) in [(4, 6, 6u32), (6, 4, 6), (17, 3, 6)] {
        let mut d = states[0].clone();
        d.primitive_type = primitive;
        d.draw.count = input;
        for stride in [80, 96, 288, MAX_VERTEX_RECORD_BYTES] {
            let limit = (GEOMETRY_BUDGET - u64::from(input) * 4)
                / (u64::from(output) * (stride as u64 + 4));
            for (instances, accepted) in [(limit, true), (limit + 1, false)] {
                d.draw.instances = instances as u32;
                assert_eq!(prepass_budget(&d, stride, true).is_ok(), accepted);
                if stride == 80 {
                    assert_eq!(draw_vertex_count(&d).is_ok(), accepted);
                } else if !accepted {
                    assert!(matches!(
                        prepass_budget(&d, stride, true),
                        Err(DrawError::Skip("skipped_varying_storage_budget"))
                    ));
                    assert!(matches!(
                        prepass_budget(&d, stride, false),
                        Err(DrawError::Skip("skipped_geometry_resource_budget"))
                    ));
                }
            }
        }
        d.draw.instances = 2;
        // Reject the stride before adding record-index bytes to it.
        for stride in [MAX_VERTEX_RECORD_BYTES + 1, usize::MAX - 3, usize::MAX] {
            assert!(matches!(
                prepass_budget(&d, stride, true),
                Err(DrawError::Skip("skipped_varying_storage_budget"))
            ));
            assert!(matches!(
                prepass_budget(&d, stride, false),
                Err(DrawError::Skip("skipped_geometry_resource_budget"))
            ));
        }
    }
}

#[test]
fn instanced_vertex_modules_validate_and_single_instance_modules_do_not_change() {
    use crate::shader::{GraphicsAbi, Instancing, VertexMode};
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let d = &states[0];
    // buffer_load_format_xyzw v[4:7], v1, s[0:3] idxen; the same into v[8:11]
    // with v3; s_waitcnt; exp pos0 v[4:7] done; exp param0 v[8:11]; s_endpgm.
    let program = Program::build(
        &[
            0xe00c2000, 0x80000401, 0xe00c2000, 0x80000803, 0xbf8c0f70, 0xf80008cf, 0x07060504,
            0xf800020f, 0x0b0a0908, 0xbf810000,
        ],
        Kind::Shader,
    )
    .unwrap();
    let mut shader = d.shader(Stage::Vs).unwrap().clone();
    // VGPR_COMP_CNT 3 (v0..v3), 12 VGPRs.
    shader.rsrc1 = (shader.rsrc1 & !(3 << 24 | 0x3f)) | 3 << 24 | 2;
    let launch = opgpu_drawstate::launch::vertex(shader.rsrc1, shader.rsrc2, Some(0)).unwrap();
    // One PS parameter: the corner interface, which the export cache needs.
    let mut io = d.io;
    io.ps_in_control = 1;
    io.ps_input_cntl[0] = 0;
    let abi = |mode, rates: Option<[u32; 2]>| {
        let mut abi = GraphicsAbi::new(shader.clone(), launch.clone(), io.col_format, true)
            .with_io(io)
            .with_vertex_mode(mode);
        if let Some(rates) = rates {
            abi = abi.with_instancing(rates);
        }
        abi
    };
    let compile = |mode, rates| {
        let mut a = abi(mode, rates);
        if mode == VertexMode::Cached {
            a.cached_vertex_module().unwrap()
        } else {
            opgpu_gcn_spirv::compile(&program, &mut a).unwrap()
        }
    };
    for mode in [
        VertexMode::Direct,
        VertexMode::Precompute,
        VertexMode::Cached,
    ] {
        let single = compile(mode, None);
        for rates in [[1, 1], [4, 1]] {
            let words = compile(mode, Some(rates));
            assert_ne!(words, single, "{mode:?} {rates:?}");
            let path = std::env::temp_dir().join(format!(
                "instanced-{mode:?}-{}-{}.spv",
                rates[0],
                std::process::id()
            ));
            std::fs::write(
                &path,
                words
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let out = std::process::Command::new("spirv-val")
                .args(["--target-env", "vulkan1.1"])
                .arg(&path)
                .output()
                .unwrap();
            let _ = std::fs::remove_file(path);
            assert!(
                out.status.success(),
                "mode={mode:?} rates={rates:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        // Instancing is a structural input of instanced keys only.
        let key = abi(mode, None).compilation_key();
        assert_ne!(key, abi(mode, Some([1, 1])).compilation_key());
        assert_ne!(
            abi(mode, Some([1, 1])).compilation_key(),
            abi(mode, Some([4, 1])).compilation_key()
        );
        assert!(!abi(mode, None).specialization_fields().contains_key("instancing"));
        assert!(abi(mode, Some([2, 1])).specialization_fields().contains_key("instancing"));
    }
    // A single-instance key hashes exactly as before the field existed.
    assert_eq!(
        crate::shader::key_fingerprint(&Instancing(None)),
        crate::shader::key_fingerprint(&())
    );
}

#[test]
fn refusal_without_commands_preserves_unpublished_immediate_colour() {
    // Idle does not mean disposable: an earlier immediate draw can still own
    // colour bytes awaiting publication, without a native SurfaceResult.
    for mode in [GpuMode::Faithful, GpuMode::Resident] {
        let (maps, mut backing, resident) = setup(1);
        let mut engine = DrawEngine::default();
        engine.mode = mode;
        engine.resident = Some(resident);
        let regs = opgpu_pm4::ShadowRegs::new();
        let d = state::derive(
            &regs,
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 0,
                initiator: 2,
                predicate: false,
            },
        );
        assert!(matches!(
            engine.run(&maps, &mut backing, fixture::CTX, &regs, &d),
            Err(DrawError::Skip("skipped_empty_draw"))
        ));
        assert!(engine.resident.as_ref().unwrap().dirty);
        assert!(engine.pending.is_empty());
        assert!(backing.writes.is_empty());
    }
}

fn assert_submit_forgets_dropped_surfaces(contexts: &[u32]) {
    let (maps, mut backing, _) = setup(1);
    let mut engine = DrawEngine::default();
    for &ctx in contexts {
        engine.begin_submit();
        assert!(engine.last_dropped_surface.is_none());
        // A clean resident can be dropped without a Vulkan device or readback.
        let (_, _, mut resident) = setup(1);
        resident.dirty = false;
        resident.ctx = ctx;
        engine.resident = Some(resident);
        engine.flush_for("submit_end", &maps, &mut backing).unwrap();
        assert_eq!(engine.last_dropped_surface.as_ref().unwrap().0, ctx);
        engine.end_submit();
    }
    assert_eq!(engine.clean_drops, contexts.len() as u64);
    assert_eq!(engine.reloads_same_surface, 0);
}

#[test]
fn consecutive_submits_forget_the_previous_dropped_surface() {
    assert_submit_forgets_dropped_surfaces(&[fixture::CTX; 3]);
}

#[test]
fn interleaved_context_submits_forget_the_previous_dropped_surface() {
    assert_submit_forgets_dropped_surfaces(&[fixture::CTX, fixture::CTX + 1, fixture::CTX]);
}

fn assert_reloads_stay_within_submits(contexts: &[u32]) {
    let (mut runtime, mut pages, snapshots) =
        crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
    let (regs, packets, packet) = &snapshots[0];
    let maps = runtime
        .device
        .mappings
        .entries(fixture::CTX)
        .unwrap()
        .to_vec();
    for &ctx in contexts {
        if ctx != fixture::CTX && runtime.device.mappings.entries(ctx).is_err() {
            runtime.device.mappings.create(ctx).unwrap();
            for map in &maps {
                runtime.device.mappings.map(ctx, map.clone()).unwrap();
            }
        }
    }
    let mut engine = DrawEngine::default();
    let mut drawn_contexts = BTreeSet::new();
    for (submit, &ctx) in contexts.iter().enumerate() {
        engine.begin_submit();
        for load in 0..2 {
            let entered = engine.mirror_stats.residency_entered_pages;
            let warm = !drawn_contexts.insert(ctx);
            assert_eq!(
                engine
                    .execute(
                        &runtime.device.mappings,
                        &mut pages,
                        ctx,
                        regs,
                        packets,
                        *packet
                    )
                    .unwrap(),
                "draw_executed"
            );
            assert_eq!(engine.mirror_stats.rebuild_ctx, 0);
            assert_eq!(engine.mirror_stats.rebuilds, drawn_contexts.len() as u64);
            if warm {
                assert_eq!(engine.mirror_stats.residency_entered_pages, entered);
            }
            // The first LOAD is fresh; only the second, after a publication
            // in this same submit, is a reload. Counters remain cumulative.
            assert_eq!(engine.target_loads, (submit * 2 + load + 1) as u64);
            assert_eq!(engine.reloads_same_surface, (submit + load) as u64);
            engine
                .flush_for("guest_label", &runtime.device.mappings, &mut pages)
                .unwrap();
        }
        engine.end_submit();
    }
    assert_eq!(engine.immediate_draws, 0);
}

#[test]
#[ignore = "requires headless Vulkan; target LOAD/reload counts across submit boundaries"]
fn consecutive_submits_count_only_reloads_within_each_submit() {
    assert_reloads_stay_within_submits(&[fixture::CTX; 3]);
}

#[test]
#[ignore = "requires headless Vulkan; target LOAD/reload counts across context switches"]
fn interleaved_context_submits_count_only_reloads_within_each_submit() {
    assert_reloads_stay_within_submits(&[fixture::CTX, fixture::CTX + 1, fixture::CTX]);
}

#[test]
#[ignore = "requires headless Vulkan; two host mirrors with shared-heap switches and CPU vertex writes"]
fn interleaved_context_mirrors_upload_fresh_vertices_to_the_shared_heap() {
    assert_interleaved_context_vertex_writes(None);
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; retained mirrors see WRITE_DATA, EOP and DMA_DATA through the shared heap"]
fn interleaved_context_mirrors_upload_cp_and_dma_vertex_writes() {
    for opcode in [
        opgpu_pm4::opcode::WRITE_DATA,
        opgpu_pm4::opcode::EVENT_WRITE_EOP,
        opgpu_pm4::opcode::DMA_DATA,
    ] {
        assert_interleaved_context_vertex_writes(Some(opcode));
    }
}

fn assert_interleaved_context_vertex_writes(writer: Option<u8>) {
    let (mut runtime, mut pages, snapshots) =
        crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
    let (regs, packets, packet) = &snapshots[0];
    let other = fixture::CTX + 1;
    runtime.create(other).unwrap();
    for map in runtime
        .device
        .mappings
        .entries(fixture::CTX)
        .unwrap()
        .to_vec()
    {
        runtime.device.mappings.map(other, map).unwrap();
    }
    // B's command and DMA source MAPs also give it a different heap layout.
    for (va, id) in [(0x4000, 4), (0x8000, 5)] {
        runtime
            .device
            .mappings
            .map(
                other,
                crate::Map {
                    va,
                    size: 16384,
                    attr: crate::GPU_READ,
                    backing: id,
                    backing_offset: 0,
                },
            )
            .unwrap();
        pages.insert(id, 0, vec![0; 16384]).unwrap();
    }
    let mut engine = DrawEngine {
        disable_host_import: true,
        force_vertex_prepass: true,
        ..Default::default()
    };
    let mut baseline = Vec::new();
    let mut entered = 0;
    for (index, ctx) in [fixture::CTX, other, fixture::CTX].into_iter().enumerate() {
        if index == 2 {
            // Authored fixture vertices: move all three off screen while B
            // owns the shared heap. A's cached payload must be revalidated.
            if let Some(opcode) = writer {
                use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
                struct Sink;
                impl crate::Sink for Sink {
                    fn event(&mut self, _: crate::Event) {}
                    fn log(&mut self, _: crate::Log) {}
                }
                let mut commands = Vec::new();
                if opcode == op::DMA_DATA {
                    let mut vertices = vec![0; 48];
                    pages.read(0, 512, &mut vertices).unwrap();
                    for vertex in 0..3 {
                        vertices[vertex * 16..vertex * 16 + 4]
                            .copy_from_slice(&(-4f32).to_le_bytes());
                    }
                    pages.write(5, 0, &vertices).unwrap();
                    commands.extend([pkt3(opcode, 5, false), 0x60000000, 0x8000, 0, 0x4200, 1, 48]);
                } else {
                    for vertex in 0..3 {
                        let va = 0x4200 + vertex * 16;
                        if opcode == op::WRITE_DATA {
                            commands.extend([
                                pkt3(opcode, 3, false),
                                1 << 8,
                                va,
                                1,
                                (-4f32).to_bits(),
                            ]);
                        } else {
                            commands.extend([
                                pkt3(opcode, 4, false),
                                0x514,
                                va,
                                1 | (1 << 29),
                                (-4f32).to_bits(),
                                0,
                            ]);
                        }
                    }
                }
                pages.write(4, 0, &to_bytes(&commands)).unwrap();
                // Keep the real engine attached while the executor flushes and
                // publishes the CP store, as it does in the live runtime.
                runtime.lane.draws = Some(engine);
                runtime
                    .submit(
                        &crate::Submit {
                            ctx: other,
                            queue: 0,
                            submit_id: 7,
                            flip_token: 0,
                            flags: 0,
                            ibs: vec![crate::Ib {
                                va: 0x4000,
                                dwords: commands.len() as u32,
                                kind: 0,
                            }],
                        },
                        &mut pages,
                        &mut crate::clock::HostClock::default(),
                        &mut Sink,
                    )
                    .unwrap();
                engine = runtime.lane.draws.take().unwrap();
            } else {
                for vertex in 0..3 {
                    pages
                        .write(0, 512 + vertex * 16, &(-4f32).to_le_bytes())
                        .unwrap();
                }
            }
            pages.write(2, 0, &vec![17; 16384]).unwrap();
        }
        engine.begin_submit();
        assert_eq!(
            engine
                .execute(
                    &runtime.device.mappings,
                    &mut pages,
                    ctx,
                    regs,
                    packets,
                    *packet
                )
                .unwrap(),
            "draw_executed"
        );
        engine
            .flush_for("submit_end", &runtime.device.mappings, &mut pages)
            .unwrap();
        engine.end_submit();
        let mut target = vec![0; 16384];
        pages.read(2, 0, &mut target).unwrap();
        if index == 0 {
            assert_ne!(target, vec![17; 16384]);
            baseline = target;
        } else if index == 1 {
            assert_eq!(target, baseline);
            entered = engine.mirror_stats.residency_entered_pages;
        } else {
            assert_eq!(
                target,
                vec![17; 16384],
                "stale A vertices would redraw the triangle"
            );
            assert_eq!(engine.mirror_stats.residency_entered_pages, entered);
        }
    }
    assert_eq!(engine.mirror_stats.rebuilds, 2);
    assert_eq!(engine.mirror_stats.rebuild_ctx, 0);
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; a retained mirror sees the other context's GPU render-target publication"]
fn interleaved_context_mirrors_refresh_gpu_publication_on_the_next_draw() {
    let (mut runtime, mut pages, snapshots) =
        crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
    let (regs, packets, packet) = &snapshots[0];
    let other = fixture::CTX + 1;
    runtime.create(other).unwrap();
    for map in runtime
        .device
        .mappings
        .entries(fixture::CTX)
        .unwrap()
        .to_vec()
    {
        runtime.device.mappings.map(other, map).unwrap();
    }
    pages.insert(4, 0, vec![44; 4096]).unwrap();
    runtime
        .device
        .mappings
        .map(
            other,
            crate::Map {
                va: 0x4000,
                size: 4096,
                attr: crate::GPU_READ,
                backing: 4,
                backing_offset: 0,
            },
        )
        .unwrap();
    let mut engine = DrawEngine {
        disable_host_import: true,
        force_vertex_prepass: true,
        ..Default::default()
    };
    let mut previous = vec![17; 16384];
    let mut publication = None;
    let mut entered = 0;
    for (index, ctx) in [fixture::CTX, other, fixture::CTX].into_iter().enumerate() {
        if index == 1 {
            // Authored fixture PS: change mov v0,.5 to mov v0,1, so B's
            // completed render publishes different bytes over A's old payload.
            pages.write(0, 256, &0x7e0002f2u32.to_le_bytes()).unwrap();
        }
        engine.begin_submit();
        assert_eq!(
            engine
                .execute(
                    &runtime.device.mappings,
                    &mut pages,
                    ctx,
                    regs,
                    packets,
                    *packet
                )
                .unwrap(),
            "draw_executed"
        );
        if let Some((offset, expected)) = publication {
            assert_eq!(
                mirror_word(
                    engine.mirrors.entry(ctx).as_ref().unwrap(),
                    fixture::TARGET + offset as u64
                ),
                expected
            );
            assert_eq!(engine.mirror_stats.residency_entered_pages, entered);
        }
        engine
            .flush_for("submit_end", &runtime.device.mappings, &mut pages)
            .unwrap();
        engine.end_submit();
        let mut target = vec![0; 16384];
        pages.read(2, 0, &mut target).unwrap();
        if index == 1 {
            let offset = target
                .as_chunks::<4>()
                .0
                .iter()
                .zip(previous.as_chunks::<4>().0)
                .position(|(a, b)| a != b)
                .expect("B must publish a changed GPU pixel")
                * 4;
            let expected: [u8; 4] = target[offset..offset + 4].try_into().unwrap();
            assert_ne!(
                mirror_word(
                    engine.mirrors.entry(fixture::CTX).as_ref().unwrap(),
                    fixture::TARGET + offset as u64
                ),
                expected
            );
            publication = Some((offset, expected));
            entered = engine.mirror_stats.residency_entered_pages;
        } else if index == 2 {
            assert_eq!(target, previous);
        }
        previous = target;
    }
    assert_eq!(engine.mirror_stats.rebuilds, 2);
    assert_eq!(engine.mirror_stats.rebuild_ctx, 0);
}

fn sampled_counter_fixture() -> (crate::Runtime, PageImages, opgpu_pm4::ShadowRegs, DrawState) {
    let (runtime, mut pages, _) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
    // Authored gfx701: sample a constant coordinate using T# in s[0:7]
    // and S# in s[8:11], then export the sampled colour.
    let code = [
        0xbefe0a7e, 0x7e000280, 0x7e020280, 0xf0800f00, 0x00400400, 0xbf8c0f70, 0xf800080f,
        0x07060504, 0xbf810000,
    ];
    let shader_va = 0x1_0000_4000;
    runtime
        .device
        .mappings
        .write(
            &mut pages,
            fixture::CTX,
            shader_va + 256,
            &opgpu_pm4::words::to_bytes(&code),
        )
        .unwrap();
    let descriptor = [
        ((shader_va + 8192) >> 8) as u32,
        10 << 20,
        0,
        0xfac | 8 << 20 | 9 << 28,
        63 << 13,
        0,
        0,
        0,
        2 | 2 << 3 | 1 << 12,
        0,
        0,
        0,
    ];
    runtime
        .device
        .mappings
        .write(
            &mut pages,
            fixture::CTX,
            shader_va + 8192,
            &[255, 0, 0, 255],
        )
        .unwrap();
    regs.write(reg::SPI_SHADER_PGM_RSRC1_PS, [0x002c0042])
        .unwrap();
    regs.write(reg::SPI_SHADER_PGM_RSRC2_PS, [24]).unwrap();
    regs.write(reg::SPI_SHADER_USER_DATA_PS_0, descriptor)
        .unwrap();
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
    (runtime, pages, regs, d)
}

#[test]
fn sampled_counter_fixture_reaches_late_index_admission_without_vulkan() {
    let (runtime, mut pages, regs, mut d) = sampled_counter_fixture();
    d.draw.initiator = 0;
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0xdead0000,
        max_size: 2,
    };
    for mode in [
        crate::native_textures::TextureMode::Hybrid,
        crate::native_textures::TextureMode::Software,
    ] {
        let mut engine = DrawEngine::default();
        engine.texture_mode = mode;
        match engine.run(
            &runtime.device.mappings,
            &mut pages,
            fixture::CTX,
            &regs,
            &d,
        ) {
            Err(DrawError::Skip("skipped_index_extent")) => (),
            Err(DrawError::Skip(why)) => panic!("unexpected refusal: {why}"),
            Err(DrawError::Fault(error)) => panic!("unexpected fault: {error:?}"),
            Ok(()) => panic!("undersized index extent admitted"),
        }
        assert_eq!(
            engine.native_texture_stats().native_sites,
            u64::from(mode == crate::native_textures::TextureMode::Hybrid)
        );
        assert_eq!(engine.translation_stats().compiled, 2);
        assert_eq!(engine.immediate_draws, 0);
    }
}

fn retained_untracked_colour_preparation(textured: bool, submitted: bool) {
    let (mut runtime, pages, mut regs, mut d) = sampled_counter_fixture();
    if !textured {
        let (plain, _, draws) =
            crate::capture_states::rectangle_capture_states(&fixture::fixture());
        regs = plain.state(fixture::CTX).unwrap().regs.clone();
        d = draws[0].clone();
        runtime = plain;
    }
    let (_, mut backing, mut resident) = setup(1);
    if textured {
        backing.pages = pages;
    }
    backing.tracked = false; // Same contract as READ_TAGS' LabelPages and untracked imports.
    resident.deferred = true;
    resident.aliases = runtime
        .device
        .mappings
        .read_aliases(
            fixture::CTX,
            resident.surface.base,
            resident.surface.bytes as usize,
        )
        .unwrap();
    resident.colour_alias_count = resident.aliases.len();
    let mut engine = DrawEngine::default();
    engine.batching = true;
    if submitted {
        let spans = runtime
            .device
            .mappings
            .write_segments(fixture::CTX, resident.surface.base, resident.baseline.len())
            .unwrap();
        engine.intervals.push(DrawInterval {
            target: resident.clone(),
            depth: None,
            pending: vec![],
            reason: "acquire_mem",
            keep_native: false,
            outputs: [None, None],
            spans,
            submitted: true,
            gpu_writes: None,
        });
    }
    engine.resident = Some(resident);
    // Model a queued owner whose baseline would be stale as draw input. Stop
    // each following preparation at index admission, before allocating Vulkan.
    engine.pending.push(Pending {
        serial: 1,
        ctx: fixture::CTX,
        regs: regs.clone(),
        packets: PacketState::default(),
        packet: DrawPacket {
            kind: d.draw.kind,
            count: d.draw.count,
            initiator: d.draw.initiator,
            predicate: d.draw.predicate,
        },
        key: (fixture::CTX, "auto", 4, 3, 1),
        textured,
        refusals: Default::default(),
        depth_write: false,
        z_write: false,
        stencil_write: false,
    });
    d.draw.initiator = 0;
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0xdead0000,
        max_size: 2,
    };
    let maps = &runtime.device.mappings;
    let mut guarded = DrawBacking::new(
        &mut backing,
        engine.pending_physical(maps).unwrap(),
        engine.in_flight_physical(),
    );
    let source = 0x1_0000_4000; // The READ_TAGS regression's non-attachment source.
    assert!(!engine.needs_host_read(source, 92));
    maps.read(&guarded, fixture::CTX, source, &mut [0; 92])
        .unwrap();
    if submitted {
        let result = engine.run_inner(
            maps,
            &mut guarded,
            fixture::CTX,
            &regs,
            &d,
            engine.preparation_epoch.begin(),
        );
        assert!(matches!(result, Err(DrawError::Fault(_))));
        assert!(guarded.blocked());
        assert_eq!(guarded.blocked_consumer(), "baseline_in_flight");
        assert!(
            engine.gpu.is_none(),
            "baseline must unwind before GPU admission"
        );
        engine.cancel_failed_draw(maps, guarded.inner).unwrap();
        assert!(
            engine.intervals[0].submitted,
            "cancellation must preserve the prior prefix"
        );
        // A completed join refreshes the same guard before preparation retries.
        engine.intervals.clear();
        guarded.reset(
            engine.pending_physical(maps).unwrap(),
            engine.in_flight_physical(),
        );
    }
    for _ in 0..2 {
        assert!(matches!(
            engine.run_inner(
                maps,
                &mut guarded,
                fixture::CTX,
                &regs,
                &d,
                engine.preparation_epoch.begin()
            ),
            Err(DrawError::Skip("skipped_index_extent"))
        ));
        assert!(!guarded.blocked(), "CPU-baseline comparison is not a LOAD");
        assert_eq!(engine.sync_points, 0);
        assert_eq!(engine.pending.len(), 1);
        assert!(engine.gpu.is_none());
    }
    assert_eq!(
        engine.native_texture_stats().native_sites,
        if textured {
            2 + u64::from(submitted)
        } else {
            0
        }
    );
    assert!(guarded.inner.writes.is_empty());
    assert_eq!(guarded.inner.publishes, 0);
    // Only comparison is allowed: a fresh attachment/index/texture snapshot of
    // the exact same bytes still requires publication.
    assert!(maps
        .read(&guarded, fixture::CTX, fixture::TARGET, &mut [0; 4])
        .is_err());
}

#[test]
fn retained_untracked_colour_comparison_keeps_nonattachment_read_tags_preparation_batched() {
    retained_untracked_colour_preparation(false, false);
}

#[test]
fn retained_untracked_colour_comparison_does_not_repeat_texture_planning() {
    retained_untracked_colour_preparation(true, false);
}

#[test]
fn pending_baseline_comparison_detects_cpu_edits_and_preserves_snapshot_and_permission_barriers() {
    let (mut maps, mut backing, resident) = setup(1);
    backing.tracked = false;
    let pending = maps
        .write_segments(fixture::CTX, resident.surface.base, resident.baseline.len())
        .unwrap()
        .into_iter()
        .map(|(id, off, len)| (id, off, off + len as u64))
        .collect();
    let guarded = DrawBacking::new(&mut backing, pending, vec![]);
    assert!(guarded
        .baseline_unchanged(&maps, fixture::CTX, fixture::TARGET, &resident.baseline)
        .unwrap());
    guarded.inner.pages.write(2, 0, &[99]).unwrap();
    assert!(!guarded
        .baseline_unchanged(&maps, fixture::CTX, fixture::TARGET, &resident.baseline)
        .unwrap());
    assert!(!guarded.blocked());
    assert!(guarded
        .baseline_unchanged(&maps, fixture::CTX, 0xdead0000, &[0; 4])
        .is_err());
    assert!(maps
        .read(&guarded, fixture::CTX, fixture::TARGET, &mut [0; 4])
        .is_err());
    assert!(guarded.blocked());
    maps.attr(
        fixture::CTX,
        fixture::TARGET,
        resident.surface.bytes,
        crate::GPU_WRITE,
    )
    .unwrap();
    assert!(guarded
        .baseline_unchanged(&maps, fixture::CTX, fixture::TARGET, &resident.baseline)
        .is_err());
}

#[test]
#[ignore = "requires headless Vulkan; recursive native-to-software texture fallback"]
fn recursive_software_texture_fallback_counts_one_immediate_draw() {
    let (runtime, mut pages, regs, d) = sampled_counter_fixture();
    let mut engine = DrawEngine::default();
    engine.force_native_texture_fallback = true;
    engine
        .run(
            &runtime.device.mappings,
            &mut pages,
            fixture::CTX,
            &regs,
            &d,
        )
        .unwrap_or_else(|_| panic!("software texture fallback draw"));
    assert_eq!(
        engine
            .native_texture_stats()
            .fallbacks
            .get("native_device_format"),
        Some(&1)
    );
    assert_eq!(
        engine.texture_mode,
        crate::native_textures::TextureMode::Hybrid
    );
    assert_eq!(engine.native_attempts, 1);
    assert_eq!(engine.immediate_draws, 1);
}

#[test]
fn immediate_depth_only_flush_discards_scratch_without_colour_readback() {
    // Immediate DB draws publish depth/stencil/HTILE before marking scratch
    // dirty. No pending draw or retained depth remains at this flush boundary.
    // Leaving gpu=None makes this a direct regression for accidental readback:
    // the old flush attempted to read a full image into an empty buffer here.
    for reason in [
        "htile_visibility",
        "attachment_switch",
        "renderer_dependency",
    ] {
        let (maps, mut backing, mut resident) = setup(1);
        resident.colour = false;
        resident.baseline.clear();
        resident.baseline_pixels.clear();
        let mut engine = DrawEngine::default();
        engine.resident = Some(resident);
        assert!(engine.pending.is_empty());
        assert!(engine.depth_resident.is_none());
        engine.flush_for(reason, &maps, &mut backing).unwrap();
        assert!(engine.resident.is_none());
        assert!(engine.depth_resident.is_none());
        assert!(engine.pending.is_empty());
        assert_eq!(engine.sync_points, 1);
        assert_eq!(engine.target_readbacks, 0);
        assert_eq!(backing.reads.get(), 0);
        assert!(backing.writes.is_empty());
        assert_eq!(backing.publishes, 0);
    }
}

#[test]
fn dirty_flush_counts_its_reason_once_and_clean_flush_counts_one_drop() {
    let (maps, mut backing, mut resident) = setup(1);
    // An immediate depth-only resident needs no Vulkan readback at publication.
    resident.colour = false;
    resident.baseline.clear();
    resident.baseline_pixels.clear();
    let mut engine = DrawEngine::default();
    engine.resident = Some(resident);
    engine.flush_for("dma_data", &maps, &mut backing).unwrap();
    engine.flush_for("dma_data", &maps, &mut backing).unwrap();
    assert_eq!(engine.sync_points, 1);
    assert_eq!(engine.sync_reasons, BTreeMap::from([("dma_data", 1)]));
    assert_eq!(engine.clean_drops, 0);

    let (_, _, mut resident) = setup(1);
    resident.dirty = false;
    engine.resident = Some(resident);
    engine
        .flush_for("guest_label", &maps, &mut backing)
        .unwrap();
    engine
        .flush_for("guest_label", &maps, &mut backing)
        .unwrap();
    assert_eq!(engine.clean_drops, 1);
    assert_eq!(engine.sync_points, 1);
    assert_eq!(engine.sync_reasons, BTreeMap::from([("dma_data", 1)]));
    assert_eq!(
        engine.sync_reasons.values().sum::<u64>(),
        engine.sync_points
    );
}

#[test]
fn unchanged_publication_preserves_guest_edits_without_read_tile_or_store() {
    let (maps, mut backing, resident) = setup(1);
    backing.pages.write(2, 101, &[99]).unwrap(); // Ordinary guest CPU store since LOAD.
    let pixels = resident.baseline_pixels.clone();
    let mut engine = DrawEngine::default();
    engine
        .publish_target(&maps, &mut backing, resident, pixels)
        .unwrap();
    assert_eq!(backing.reads.get(), 0);
    assert!(backing.writes.is_empty());
    assert_eq!(backing.publishes, 1);
    assert_eq!(engine.host.unchanged_publications, 1);
    assert_eq!(engine.host.tiling_us, 0);
    let mut byte = [0];
    backing.pages.read(2, 101, &mut byte).unwrap();
    assert_eq!(byte, [99]);
}

#[test]
fn changed_publication_writes_only_differences_and_preserves_cpu_winner() {
    for swap in [0, 1] {
        let (maps, mut backing, resident) = setup(swap);
        backing.pages.write(2, 1, &[88]).unwrap();
        let mut pixels = resident.baseline_pixels.clone();
        pixels[..4].copy_from_slice(&[1, 2, 3, 4]);
        let mut engine = DrawEngine::default();
        engine
            .publish_target(&maps, &mut backing, resident, pixels)
            .unwrap();
        let mut actual = vec![0; 16384];
        backing.pages.read(2, 0, &mut actual).unwrap();
        assert_eq!(
            &actual[..4],
            if swap == 0 {
                &[3, 88, 1, 4]
            } else {
                &[1, 88, 3, 4]
            }
        );
        assert!(actual[4..].iter().all(|&b| b == 17));
        assert_eq!(backing.writes, [(0, 256)]);
        assert_eq!(engine.host.target_written_bytes, 256);
        assert_eq!(backing.publishes, 1);
    }
}

#[test]
fn inactive_context_mirror_refreshes_other_context_target_publication() {
    for bounded in [false, true] {
        check_inactive_context_publication(true, bounded);
    }
}

#[test]
fn untracked_inactive_context_mirror_refreshes_other_context_target_publication() {
    for bounded in [false, true] {
        check_inactive_context_publication(false, bounded);
    }
}

fn check_inactive_context_publication(tracked: bool, bounded: bool) {
    let (mut maps, mut backing, resident) = setup(1);
    backing.tracked = tracked;
    let other = fixture::CTX + 1;
    maps.create(other).unwrap();
    for map in maps.entries(fixture::CTX).unwrap().to_vec() {
        maps.map(other, map).unwrap();
    }
    // The retained context has its own metadata and payload layout.
    backing.pages.insert(4, 0, vec![44; 4096]).unwrap();
    maps.map(
        other,
        crate::Map {
            va: 0x4000,
            size: 4096,
            attr: crate::GPU_READ,
            backing: 4,
            backing_offset: 0,
        },
    )
    .unwrap();
    let mut engine = DrawEngine::default();
    for ctx in [other, fixture::CTX] {
        engine
            .mirrors
            .refresh_cached(&maps, &backing, ctx, None, &mut engine.mirror_stats, None)
            .unwrap_or_else(|_| panic!("prime mirror"));
    }
    let entered = engine.mirror_stats.residency_entered_pages;
    let revision = backing.pages.revision().unwrap();
    assert_eq!(backing.revision(), tracked.then_some(revision));
    let mut pixels = resident.baseline_pixels.clone();
    pixels[..4].copy_from_slice(&[1, 2, 3, 4]);
    // Exercise the actual CPU-wins render-target writeback path, without a
    // Vulkan device: the pixels here stand for a completed GPU readback.
    engine
        .publish_target(&maps, &mut backing, resident, pixels)
        .unwrap();
    assert_eq!(backing.publishes, 1);
    let published = backing.pages.revision().unwrap();
    assert!(
        published > revision,
        "publication must advance the backing revision"
    );
    assert_eq!(backing.revision(), tracked.then_some(published));
    if tracked {
        assert_eq!(
            backing.changes_since(revision),
            backing.pages.changes_since(revision)
        );
        assert!(!backing.changes_since(revision).unwrap().is_empty());
    }
    assert_eq!(
        mirror_word(
            engine.mirrors.entry(other).as_ref().unwrap(),
            fixture::TARGET
        ),
        [17; 4]
    );
    let queries = backing.change_queries.get();
    let ranges = [(fixture::TARGET, fixture::TARGET + 4)];
    engine
        .mirrors
        .refresh_cached(
            &maps,
            &backing,
            other,
            bounded.then_some(ranges.as_slice()),
            &mut engine.mirror_stats,
            None,
        )
        .unwrap_or_else(|_| panic!("refresh after publication"));
    assert_eq!(
        mirror_word(
            engine.mirrors.entry(other).as_ref().unwrap(),
            fixture::TARGET
        ),
        [1, 2, 3, 4]
    );
    assert_eq!(
        backing.change_queries.get() - queries,
        usize::from(tracked && !bounded)
    );
    if bounded {
        // Bounded refreshes leave the full-refresh revision unchanged: the
        // next full refresh must still consult changes_since for this context.
        let queries = backing.change_queries.get();
        engine
            .mirrors
            .refresh_cached(&maps, &backing, other, None, &mut engine.mirror_stats, None)
            .unwrap_or_else(|_| panic!("full refresh after bounded publication"));
        assert_eq!(backing.change_queries.get() - queries, usize::from(tracked));
        assert_eq!(
            mirror_word(
                engine.mirrors.entry(other).as_ref().unwrap(),
                fixture::TARGET
            ),
            [1, 2, 3, 4]
        );
    }
    assert_eq!(engine.mirror_stats.rebuilds, 2);
    assert_eq!(engine.mirror_stats.rebuild_ctx, 0);
    assert_eq!(engine.mirror_stats.residency_entered_pages, entered);
}

#[test]
fn unchanged_publication_still_checks_destination_permissions() {
    for attr in [0, crate::GPU_READ, crate::GPU_WRITE] {
        let (mut maps, mut backing, resident) = setup(1);
        let pixels = resident.baseline_pixels.clone();
        maps.attr(fixture::CTX, fixture::TARGET, 16384, attr)
            .unwrap();
        assert!(DrawEngine::default()
            .publish_target(&maps, &mut backing, resident, pixels)
            .is_err());
        assert!(backing.writes.is_empty());
        assert_eq!(backing.publishes, 0);
    }
}

#[test]
fn normal_verbosity_keeps_named_refusal_counters_without_formatted_catalogues() {
    let (runtime, mut pages, _) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
    regs.write(reg::CB_TARGET_MASK, [0]).unwrap();
    let mut engine = DrawEngine::default();
    let reason = engine
        .execute(
            &runtime.device.mappings,
            &mut pages,
            fixture::CTX,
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
        )
        .unwrap();
    assert_eq!(reason, "skipped_no_output_contract");
    assert_eq!(engine.refusals[reason], 1);
    assert!(
        engine.reported.is_empty()
            && engine.inventory.is_empty()
            && engine.reported_maps.is_empty()
    );
    assert_eq!(engine.host.log_us, 0);
    assert!(
        engine.gpu.is_none(),
        "this regression must never need Vulkan"
    );
}

/// A depth or stencil clear enable is DB output: without targets and with its
/// test off the draw is refused by the clear's own named reason, never as a
/// draw without output (S35 ln10 hypothesis for skipped_no_output_contract).
#[test]
fn clear_enables_without_tests_are_named_clear_refusals_not_missing_output() {
    let (runtime, mut pages, _) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    for (render_control, want) in [
        (1, "skipped_depth_clear_without_writable_target"),
        (2, "skipped_stencil_clear_without_writable_target"),
        (0, "skipped_no_output_contract"),
    ] {
        let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
        regs.write(reg::CB_TARGET_MASK, [0]).unwrap();
        regs.write(reg::DB_RENDER_CONTROL, [render_control])
            .unwrap();
        regs.write(reg::DB_DEPTH_CONTROL, [0]).unwrap();
        let packets = PacketState {
            num_instances: Some(1),
            ..Default::default()
        };
        let packet = DrawPacket {
            kind: DrawKind::Auto,
            count: 3,
            initiator: 2,
            predicate: false,
        };
        let d = state::derive(&regs, &packets, packet);
        assert_eq!(db_output(&d), render_control != 0);
        assert!(!db_active(&d));
        let reason = DrawEngine::default()
            .execute(
                &runtime.device.mappings,
                &mut pages,
                fixture::CTX,
                &regs,
                &packets,
                packet,
            )
            .unwrap();
        assert_eq!(reason, want, "DB_RENDER_CONTROL={render_control}");
    }
}

#[test]
fn refusal_state_key_excludes_markers_and_names_shaders_masks_and_formats() {
    let (runtime, _, draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
    regs.write(reg::CB_TARGET_MASK, [0]).unwrap();
    regs.write(reg::CB_SHADER_MASK, [0xf]).unwrap();
    let mut d = draws.last().unwrap().clone();
    d.depth.render_control = 0x10;
    let mut summaries = refusal_summary::Summaries::default();
    let words = |w: &[u32]| opgpu_pm4::words::to_bytes(w);
    let push = |name: &[u8]| {
        let mut bytes = words(&[0x6875_0001]);
        bytes.extend_from_slice(name);
        bytes.resize(bytes.len().next_multiple_of(4) + 4, 0);
        bytes
    };
    for body in [push(b"Frame"), push(b"DecompressDepth"), words(&[0x1234])] {
        summaries.note_nop(3, opgpu_pm4::Words::new(&body).unwrap());
    }
    // Another context's markers stay separate.
    summaries.note_nop(2, opgpu_pm4::Words::new(&push(b"Compositor")).unwrap());
    assert!(refusal_summary::draw_state_signature(3, "skipped_draw_class", &regs, &d).is_none());
    assert_eq!(summaries.marker(3), "Frame/DecompressDepth");
    let line = refusal_summary::draw_state_signature(3, "skipped_depth_render_control", &regs, &d)
        .unwrap();
    assert!(line.starts_with(
        "draw refusal state ctx=3 reason=skipped_depth_render_control ps=present null_ps=false cb_target_mask=0x0 cb_shader_mask=0xf cb_mode=1"
    ), "{line}");
    for field in [
        " db_render_control=0x10 ",
        &format!(" db_depth_control={:#x} ", d.depth.depth_control),
        &format!(" stages_en={:#x} ", d.stages_en.0),
        &format!(" pos_format={:#x} ", d.io.pos_format),
        &format!(" col_format={:#x} ", d.io.col_format),
        &format!(" ps_inputs={} ", d.io.ps_inputs()),
        &format!(" Ps={:#x}", d.shaders[1].addr),
    ] {
        assert!(line.contains(field), "{field} in {line}");
    }
    summaries.note_nop(3, opgpu_pm4::Words::new(&words(&[0x6875_0002])).unwrap());
    assert_eq!(summaries.marker(3), "Frame");
    summaries.note_nop(3, opgpu_pm4::Words::new(&words(&[0x6875_0002])).unwrap());
    summaries.note_nop(3, opgpu_pm4::Words::new(&words(&[0x6875_0002])).unwrap());
    assert_eq!(summaries.marker(3), "-");
    assert_eq!(summaries.marker(2), "Compositor");
}

/// Celeste's single RGBA8 target compiles the historical pixel shader: no
/// export rounding, so its shader compilation key and module are unchanged.
#[test]
fn rgba8_targets_need_no_export_rounding() {
    let (_, _, draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let d = draws.last().unwrap();
    assert_eq!(
        colour::target_storage(&d.targets[0]),
        Some(opgpu_vulkan::ColourFormat::Bgra8)
    );
    assert_eq!(colour::export_rounding(d), crate::shader::EXPORT_ROUND_NONE);
}

/// Narrow-float blending (owner decision 2026-12-08, option A): a blending
/// narrow-float slot exports full precision (GCN blends the unrounded
/// source; the host blend converts), an unblended one keeps the shader's
/// truncation. The per-slot rounding nibble, and so the pixel shader's
/// compilation key, tells them apart; single target and MRT slots alike.
#[test]
fn blended_narrow_float_slots_export_unrounded() {
    use crate::shader::{GraphicsAbi, EXPORT_ROUND_UFLOAT_11_11_10_TRUNCATE as UFLOAT};
    use crate::shader::{EXPORT_ROUND_HALF_TRUNCATE as HALF, EXPORT_ROUND_NONE as NONE};
    use opgpu_drawstate::regs::enums::{
        color_format as c, spi_shader_ex_format as e, surface_number as n,
    };
    let (_, _, draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let base = draws.last().unwrap().clone();
    let info = |format: u32| format << 2 | n::NUMBER_FLOAT << 8 | 1 << 18;
    let one_one = 1 << 30 | 1 | 1 << 8;
    let key = |d: &DrawState| {
        GraphicsAbi::new(
            d.shader(Stage::Ps).unwrap().clone(),
            d.launch(Stage::Ps).unwrap(),
            d.io.col_format,
            true,
        )
        .with_export_rounding(colour::export_rounding(d))
        .compilation_key()
    };
    // Single RGBA16F target with a 32_ABGR export.
    let mut single = base.clone();
    single.targets[0].info = info(c::COLOR_16_16_16_16);
    single.targets[0].blend = 0;
    single.io.col_format = e::SPI_SHADER_32_ABGR;
    assert_eq!(colour::export_rounding(&single), HALF);
    let mut blended = single.clone();
    blended.targets[0].blend = one_one;
    assert_eq!(colour::export_rounding(&blended), NONE);
    assert_ne!(key(&single), key(&blended));
    // BLEND_BYPASS disables blending: the shader truncates again.
    let mut bypass = blended.clone();
    bypass.targets[0].info |= 1 << 16;
    assert_eq!(colour::export_rounding(&bypass), HALF);
    assert_eq!(key(&single), key(&bypass));
    // MRT: per slot. Slot 1 RGBA16F/32_ABGR, slot 2 B10G11R11/FP16.
    let mut mrt = single.clone();
    mrt.targets[0].info = base.targets[0].info;
    let mut half = single.targets[0];
    half.slot = 1;
    let mut small = half;
    small.slot = 2;
    small.info = info(c::COLOR_10_11_11);
    mrt.targets.extend([half, small]);
    mrt.io.col_format =
        e::SPI_SHADER_32_ABGR | e::SPI_SHADER_32_ABGR << 4 | e::SPI_SHADER_FP16_ABGR << 8;
    assert!(colour::is_mrt(&mrt));
    assert_eq!(colour::export_rounding(&mrt), HALF << 4 | UFLOAT << 8);
    let unblended_key = key(&mrt);
    mrt.targets[1].blend = one_one;
    assert_eq!(colour::export_rounding(&mrt), UFLOAT << 8);
    let half_blended_key = key(&mrt);
    mrt.targets[2].blend = one_one;
    assert_eq!(colour::export_rounding(&mrt), NONE);
    assert_ne!(unblended_key, half_blended_key);
    assert_ne!(half_blended_key, key(&mrt));
    // Blending an RGBA8 slot changes nothing (it never rounds).
    mrt.targets[0].blend = one_one;
    assert_eq!(colour::export_rounding(&mrt), NONE);
}

/// MRT refusals come from per-slot rules whose reason does not name the
/// slot: every refusal of an MRT draw gets the state line with one entry per
/// bound slot (format, CB state, export nibble, effective write mask) and the
/// alpha-to-mask state; single-target colour refusals keep their old lines.
#[test]
fn refusal_state_line_covers_mrt_refusals_per_slot() {
    let (runtime, _, draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let regs = runtime.state(fixture::CTX).unwrap().regs.clone();
    let mut d = draws.last().unwrap().clone();
    assert!(refusal_summary::draw_state_signature(
        3,
        "skipped_CB_COLOR0_INFO_ROUND_MODE",
        &regs,
        &d
    )
    .is_none());
    let mut second = d.targets[0].clone();
    second.slot = 1;
    second.attrib = 8 | 1 << 17;
    d.targets.push(second);
    d.io.col_format = 0x49;
    for reason in [
        "skipped_CB_COLOR0_INFO_ROUND_MODE",
        "skipped_mrt_alpha_to_mask",
    ] {
        let line = refusal_summary::draw_state_signature(3, reason, &regs, &d).unwrap();
        assert!(
            line.starts_with(&format!("draw refusal state ctx=3 reason={reason} ")),
            "{line}"
        );
        for field in [
            " col_format=0x49 ".to_string(),
            format!(" db_shader_control={:#x}", d.depth.shader_control),
            format!(
                " [slot=0 format={} number_type={} comp_swap={} info={:#x} attrib={:#x} blend={:#x} export=0x9 ",
                d.targets[0].format(),
                d.targets[0].number_type(),
                d.targets[0].comp_swap(),
                d.targets[0].info,
                d.targets[0].attrib,
                d.targets[0].blend,
            ),
            format!(" [slot=1 format={} ", d.targets[0].format()),
            " attrib=0x20008 ".to_string(),
            " export=0x4 ".to_string(),
        ] {
            assert!(line.contains(&field), "{field:?} not in {line}");
        }
    }
}

#[test]
fn compact_refusal_signatures_include_decisive_draw_target_and_depth_fields() {
    let (runtime, _, draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let regs = &runtime.state(fixture::CTX).unwrap().regs;
    let mut d = draws.last().unwrap().clone();
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x1000,
        max_size: 20,
    };
    d.draw.initiator = 7;
    d.draw.count = 17;
    d.draw.instances = 2;
    d.draw.predicate = true;
    d.primitive_type = 6;
    let signature = refusal_summary::draw_signature(3, "skipped_draw_class", regs, &d).unwrap();
    assert_eq!(signature, "draw refusal ctx=3 reason=skipped_draw_class kind=index2 initiator=0x7 count=17 instances=2 primitive_type=6 predicate=true");
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x2000,
        max_size: 40,
    };
    assert_eq!(
        Some(signature.clone()),
        refusal_summary::draw_signature(3, "skipped_draw_class", regs, &d)
    );
    d.draw.predicate = false;
    assert_ne!(
        Some(signature),
        refusal_summary::draw_signature(3, "skipped_draw_class", regs, &d)
    );

    let mut target = d.targets[0];
    target.info = (10 << 2) | (1 << 8) | (2 << 11) | (1 << 18);
    target.view = 0;
    target.blend = 0x65010504;
    d.targets = vec![target, state::ColorTarget { slot: 3, ..target }];
    d.blend.color_control = 0xcc0010;
    assert_eq!(refusal_summary::draw_signature(3, "skipped_target_format_or_blend", regs, &d).unwrap(),
        "draw refusal ctx=3 reason=skipped_target_format_or_blend targets=2 [slot=0 format=10 number_type=1 comp_swap=2 slices=(0, 1) info=0x00041128 blend=0x65010504] [slot=3 format=10 number_type=1 comp_swap=2 slices=(0, 1) info=0x00041128 blend=0x65010504] color_control=0x00cc0010");

    d.depth.depth_control = 0x12;
    d.depth.render_control = 3;
    d.depth.target = Some(state::DepthTarget {
        z_info: 3,
        stencil_info: 1,
        depth_info: 0,
        z_read_base: 5,
        z_write_base: 6,
        stencil_read_base: 7,
        stencil_write_base: 7,
        size: 0,
        slice: 0,
        view: 0,
        htile_base: 0,
    });
    for reason in ["skipped_depth_stencil", "skipped_depth_target_format"] {
        assert_eq!(refusal_summary::draw_signature(3, reason, regs, &d).unwrap(),
            format!("draw refusal ctx=3 reason={reason} depth_control=0x00000012 render_control=0x00000003 target=present z_format=3 stencil_format=1 slices=(0, 1) z_read_write_equal=false stencil_read_write_equal=true"));
    }
    d.depth.target = None;
    let signature = refusal_summary::draw_signature(
        3,
        "skipped_depth_stencil",
        &opgpu_pm4::ShadowRegs::default(),
        &d,
    )
    .unwrap();
    assert!(signature.ends_with("target=none z_format=None stencil_format=None slices=None z_read_write_equal=None stencil_read_write_equal=None"));
}

#[test]
fn vertex_export_prepass_validates_and_preserves_the_raster_interface() {
    use crate::shader::{GraphicsAbi, VertexMode};
    use opgpu_gcn_spirv::{
        compile_full,
        rspirv::{
            dr::{load_words, Operand},
            spirv::{ExecutionModel, Op, StorageClass},
        },
    };
    let (runtime, pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let d = states.last().unwrap();
    let vs = d.shader(Stage::Vs).unwrap();
    // Authored base VS plus a PARAM export of the same fetched float4.
    let program = Program::build(
        &[
            0xe00c2000, 0x80000400, 0xbf8c0f70, 0xf80008cf, 0x07060504, 0xf800020f, 0x07060504,
            0xbf810000,
        ],
        Kind::Shader,
    )
    .unwrap();
    let mut io = d.io;
    io.ps_in_control = 1;
    io.ps_input_cntl[0] = 0;
    let make = |mode| {
        GraphicsAbi::new(
            vs.clone(),
            d.launch(Stage::Vs).unwrap(),
            d.io.col_format,
            true,
        )
        .with_io(io)
        .with_vertex_mode(mode)
    };
    let mut cache = cache::Translations::default();
    let subs = BTreeMap::new();
    let direct = cache
        .compile(&program, &subs, &mut make(VertexMode::Direct))
        .unwrap();
    let producer = cache
        .compile(&program, &subs, &mut make(VertexMode::Precompute))
        .unwrap();
    let consumer = cache
        .compile(&program, &subs, &mut make(VertexMode::Cached))
        .unwrap();
    assert_eq!(
        cache.stats.compiled, 3,
        "execution mode must be part of the translation key"
    );
    assert_eq!(
        consumer.as_ref(),
        make(VertexMode::Cached).cached_vertex_module().unwrap()
    );
    for (name, words, model) in [
        ("direct", &direct, ExecutionModel::Vertex),
        ("producer", &producer, ExecutionModel::GLCompute),
        ("consumer", &consumer, ExecutionModel::Vertex),
    ] {
        let module = load_words(words).unwrap();
        assert_eq!(
            module.entry_points[0].operands[0],
            Operand::ExecutionModel(model)
        );
        let path =
            std::env::temp_dir().join(format!("opgpu-vertex-{name}-{}.spv", std::process::id()));
        std::fs::write(
            &path,
            words
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let output = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.1"])
            .arg(&path)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(path);
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        if model == ExecutionModel::GLCompute {
            assert!(module
                .types_global_values
                .iter()
                .all(|i| i.class.opcode != Op::Variable
                    || i.operands.first() != Some(&Operand::StorageClass(StorageClass::Output))));
        }
    }
    let interface = |words: &[u32]| {
        let module = load_words(words).unwrap();
        module
            .types_global_values
            .iter()
            .filter(|i| {
                i.class.opcode == Op::Variable
                    && i.operands.first() == Some(&Operand::StorageClass(StorageClass::Output))
            })
            .map(|i| {
                module
                    .annotations
                    .iter()
                    .filter(|a| a.operands.first() == Some(&Operand::IdRef(i.result_id.unwrap())))
                    .map(|a| a.operands[1..].to_vec())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(interface(&direct), interface(&consumer));
    // The fragment module is compiled with the same ABI; no interpolation or
    // texture instruction is changed by selecting the vertex execution mode.
    let ps = d.shader(Stage::Ps).unwrap();
    let p = read_program(&runtime.device.mappings, &pages, fixture::CTX, ps.addr).unwrap();
    let mut abi = GraphicsAbi::new(
        ps.clone(),
        d.launch(Stage::Ps).unwrap(),
        d.io.col_format,
        true,
    )
    .with_io(d.io);
    assert!(compile_full(&p, &subs, &mut abi, &Default::default()).is_ok());
}

#[test]
fn held_depth_flush_without_colour_publishes_full_extent_and_clears_aliases() {
    let (maps, mut backing, _) = setup(1);
    let target = state::DepthTarget {
        z_info: 1 | (5 << 20),
        stencil_info: 0,
        depth_info: 0xc20,
        z_read_base: (fixture::TARGET >> 8) as u32,
        z_write_base: (fixture::TARGET >> 8) as u32,
        stencil_read_base: 0,
        stencil_write_base: 0,
        size: 15 | (7 << 11),
        slice: 127,
        view: 0,
        htile_base: 0,
    };
    let surface =
        opgpu_surface::resolve::depth_plane(&Tables::liverpool(RowSize::Kib2), &target).unwrap();
    assert_eq!(surface.bytes, 16384);
    let pixels: Vec<u8> = (0..8192u16).flat_map(u16::to_le_bytes).collect();
    let depth = ResidentDepth {
        input_epoch: None,
        htile_provenance: None,
        aliases: maps
            .read_aliases(fixture::CTX, surface.base, surface.bytes as usize)
            .unwrap(),
        ctx: fixture::CTX,
        read_base: surface.base,
        frame: DepthFrame {
            attachment: None,
            htile: None,
            stencil: None,
            write_depth: true,
            write_stencil: false,
            source: None,
            plane_sources: Vec::new(),
            result: None,
            gpu_tiled: false,
            surface,
            tiled: vec![17; 16384],
            pixels: vec![17; 16384],
            width: 128,
            height: 64,
        },
        versions: Vec::new(),
        revision: None,
        dirty: true,
    };
    let mut engine = DrawEngine::default();
    engine.held_depth = Some((depth, pixels.clone()));
    assert!(engine.needs_host_read(fixture::TARGET + 16380, 4));
    engine
        .flush_for("submit_completion", &maps, &mut backing)
        .unwrap();
    assert!(engine.held_depth.is_none());
    assert!(!engine.needs_host_read(fixture::TARGET, 16384));
    let mut tiled = vec![0; 16384];
    maps.read(&backing, fixture::CTX, fixture::TARGET, &mut tiled)
        .unwrap();
    let surface =
        opgpu_surface::resolve::depth_plane(&Tables::liverpool(RowSize::Kib2), &target).unwrap();
    let mut actual = vec![0; 16384];
    surface.levels[0]
        .layout
        .detile(&tiled, 128, 64, 1, &mut actual)
        .unwrap();
    assert_eq!(
        actual, pixels,
        "cropped consumers must not truncate the eventual publication"
    );
    assert_eq!(engine.host.target_written_bytes, 16384);
    let stores = backing.writes.len();
    engine
        .flush_for("guest_label", &maps, &mut backing)
        .unwrap();
    assert_eq!(backing.writes.len(), stores);
}

#[test]
fn sparse_mirror_initialization_clears_unknown_bytes_and_rebuilds_revoked_maps() {
    let (runtime, pages, _) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut maps = runtime.device.mappings;
    let mut mirror =
        Mirror::build(&maps, &pages, fixture::CTX).unwrap_or_else(|_| panic!("mirror build"));
    mirror.relocate(0x10000);
    let size = mirror.bytes.len();
    assert!(
        size > 400000,
        "reproduce the enlarged 4 KiB mirror's initial-upload regression"
    );
    let mut gpu = vec![0xa5; size + 16384];
    let apply = |gpu: &mut [u8], mirror: &Mirror, dirty: Vec<(usize, usize)>| {
        let dirty = upload_ranges(dirty, mirror.bytes.len());
        let (uploads, clears) = sparse_mirror_ranges(&mirror.bytes, &dirty);
        for &(at, n) in &clears {
            gpu[at..at + n].fill(0);
        }
        for &(at, n) in &uploads {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(&gpu[..mirror.bytes.len()], &mirror.bytes);
        (
            uploads.iter().map(|p| p.1).sum::<usize>(),
            clears.iter().map(|p| p.1).sum::<usize>(),
        )
    };
    let (uploaded, cleared) = apply(&mut gpu, &mirror, vec![(0, size)]);
    assert_eq!(
        uploaded + cleared,
        size,
        "account for every initialized byte"
    );
    assert!(
        uploaded < 400000,
        "original renderer gate remains strict: {uploaded}"
    );
    assert!(
        cleared > 400000,
        "zero metadata and placeholders never enter staging"
    );
    let mut stats = crate::mirror::MirrorStats::default();
    let dirty = mirror
        .refresh(&maps, &pages, fixture::CTX, &mut stats)
        .unwrap_or_else(|_| panic!("mirror refresh"));
    assert!(dirty.is_empty());
    let fault = size - 16384;
    gpu[fault..size].fill(0xa5); // prior GPU status and CPU launch uploads
    let (second_upload, second_clear) = apply(&mut gpu, &mirror, vec![(fault, 16384)]);
    assert_eq!((second_upload, second_clear), (0, 16384));
    assert!(uploaded + second_upload < 400000);
    eprintln!("sparse_mirror_cpu initial_bytes={size} staged_bytes={uploaded} gpu_clear_bytes={cleared} unchanged_staged_bytes={second_upload} unchanged_gpu_clear_bytes={second_clear}");
    // Revocation and relocation can turn old nonzero pointers into zeros.
    // Clearing dirty ranges must revoke those addresses on recycled GPU memory.
    maps.attr(fixture::CTX, fixture::TARGET, 16384, crate::GPU_WRITE)
        .unwrap();
    let mut dirty = mirror
        .refresh(&maps, &pages, fixture::CTX, &mut stats)
        .unwrap_or_else(|_| panic!("mirror refresh"));
    assert_eq!(stats.rebuilds, 1);
    assert_eq!(stats.rebuild_maps, 1);
    assert_eq!(
        (
            stats.rebuild_missing,
            stats.rebuild_ctx,
            stats.rebuild_layout
        ),
        (0, 0, 0)
    );
    dirty.extend(mirror.relocate(0x20000));
    dirty.push((mirror.bytes.len() - 16384, 16384));
    apply(&mut gpu, &mirror, dirty);
    let mut denied = [0; 4];
    assert!(maps
        .read(&pages, fixture::CTX, fixture::TARGET, &mut denied)
        .is_err());
}

#[test]
fn sparse_mirror_shrink_and_remap_preserve_tail_bytes_and_incremental_upload_bound() {
    let (runtime, mut pages, _) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut maps = runtime.device.mappings;
    let high = 0x1_0003_0000;
    let shader = 0x1_0000_4000;
    maps.map(
        fixture::CTX,
        crate::Map {
            va: high,
            size: 16384,
            attr: crate::GPU_READ,
            backing: 3,
            backing_offset: 0,
        },
    )
    .unwrap();
    pages.insert(3, 0, vec![0; 16384]).unwrap();
    // Match the renderer fixture's bounded shader inputs: the vertex allocation
    // and the scalar word in the high zero page, without loading target/IB data.
    let inputs = [(shader + 512, shader + 560), (high + 88, high + 92)];
    let mut mirror = Mirror::layout(&maps, fixture::CTX).unwrap_or_else(|_| panic!("layout"));
    let mut stats = crate::mirror::MirrorStats::default();
    mirror
        .refresh_ranges(&maps, &pages, fixture::CTX, Some(&inputs), &mut stats)
        .unwrap_or_else(|_| panic!("inputs"));
    mirror.relocate(0x1234_0001_0000);
    let initial = mirror.bytes.len();
    let mut gpu = vec![0xa5; initial + 16384];
    let mut uploaded = 0;
    let mut first_upload = 0;
    let mut former_tail = 0;
    for pass in 0..3 {
        let mut dirty = if pass == 0 {
            vec![(0, initial)]
        } else {
            if pass == 1 {
                maps.unmap(fixture::CTX, high, 16384).unwrap();
                pages.write(0, 256, &0xbe820380u32.to_le_bytes()).unwrap();
            } else {
                pages.insert(4, 0, vec![0; 16384]).unwrap();
                maps.map(
                    fixture::CTX,
                    crate::Map {
                        va: high,
                        size: 16384,
                        attr: crate::GPU_READ,
                        backing: 4,
                        backing_offset: 0,
                    },
                )
                .unwrap();
                pages.write(0, 256, &0xc0010100u32.to_le_bytes()).unwrap();
            }
            let reads = if pass == 1 { &inputs[..1] } else { &inputs[..] };
            mirror
                .refresh_ranges(&maps, &pages, fixture::CTX, Some(reads), &mut stats)
                .unwrap_or_else(|_| panic!("refresh"))
        };
        dirty.extend(mirror.relocate(0x1234_0001_0000));
        let fault = mirror.bytes.len() - 16384;
        dirty.push((fault, 16384));
        let dirty = upload_ranges(dirty, mirror.bytes.len());
        let (uploads, clears) = sparse_mirror_ranges(&mirror.bytes, &dirty);
        let staged = uploads.iter().map(|p| p.1).sum::<usize>();
        let cleared = clears.iter().map(|p| p.1).sum::<usize>();
        for &(at, n) in &clears {
            gpu[at..at + n].fill(0);
        }
        for &(at, n) in &uploads {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(
            &gpu[..mirror.bytes.len()],
            &mirror.bytes,
            "complete device bytes pass={pass}"
        );
        if pass == 2 {
            assert_eq!(
                &gpu[former_tail + 88..former_tail + 92],
                &[0; 4],
                "remapped guest page inherited launch SGPRs"
            );
        }
        uploaded += staged;
        if pass == 0 {
            first_upload = uploaded;
        }
        eprintln!("sparse_remap_cpu pass={pass} mirror_bytes={} staged_bytes={staged} clear_bytes={cleared} total_uploaded={uploaded} first_upload={first_upload}",mirror.bytes.len());
        former_tail = fault;
        // Exact poison from the Metal regression: PS launch SGPR2 at tail+88.
        gpu[fault + 88..fault + 92].copy_from_slice(&0x11223344u32.to_le_bytes());
    }
    assert!(
        uploaded < first_upload * 2,
        "original reused-heap bound: uploaded={uploaded} first_upload={first_upload}"
    );
    assert!(uploaded < 400000, "original resident submit upload bound");
}

#[test]
fn host_fetch_guard_includes_held_depth_without_resident_colour() {
    let (mut maps, backing, resident) = setup(1);
    let (id, off, _) = maps
        .read_segments(fixture::CTX, resident.surface.base, 8192)
        .unwrap()[0];
    maps.map(
        fixture::CTX,
        crate::Map {
            va: 0x800000,
            size: 8192,
            attr: crate::GPU_READ,
            backing: id,
            backing_offset: off,
        },
    )
    .unwrap();
    let (_, _, mut draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = draws.pop().unwrap();
    let mut engine = DrawEngine::default();
    // State left by a refused consumer after a deferred depth handoff.
    engine.held_depth = Some((
        ResidentDepth {
            input_epoch: None,
            htile_provenance: None,
            ctx: fixture::CTX,
            read_base: 0x800000,
            frame: DepthFrame {
                attachment: None,
                htile: None,
                stencil: None,
                write_depth: true,
                write_stencil: false,
                source: None,
                plane_sources: Vec::new(),
                result: None,
                gpu_tiled: false,
                surface: resident.surface,
                tiled: vec![],
                pixels: vec![],
                width: 64,
                height: 64,
            },
            versions: vec![],
            revision: None,
            aliases: vec![(0x800000, 0x802000)],
            dirty: true,
        },
        vec![],
    ));
    assert!(engine.resident.is_none());
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x800100,
        max_size: 3,
    };
    d.draw.count = 3;
    d.draw.index_type = 0;
    assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x802000,
        max_size: 3,
    };
    assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    d.draw.kind = DrawKind::Auto;
    d.shaders[0].addr = 0x800100;
    assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    engine.held_depth = None;
    assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
}

#[test]
fn three_gib_ring_selections_keep_metadata_slots_and_only_upload_differing_pages() {
    use crate::mirror::{MirrorStats, PAGE};
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(
        1,
        crate::Map {
            va: 0,
            size: 3 * 1024 * 1024 * 1024,
            attr: crate::GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let (a, b, common) = (20 * PAGE as u64, 200 * PAGE as u64, 100 * PAGE as u64);
    let mut backing = PageImages::default();
    for (va, value) in [(a, 17), (b, 53), (common, 91)] {
        backing.insert(1, va, vec![value; PAGE]).unwrap();
    }
    let mut cache = None;
    let mut stats = MirrorStats::default();
    let mut gpu = Vec::new();
    let mut common_slot = None;
    let mut rotating_slots = std::collections::BTreeMap::new();
    let mut staged = 0;
    let mut transfers = 0;
    let (mut cold_refresh_us, mut warm_refresh_us) = (0, 0);
    let offset = |m: &Mirror, va| {
        let mut bases = [None; crate::buffer_ranges::SLOTS];
        bases[0] = Some(va);
        let words = m.buffer_table(&bases, &[]);
        u64::from(words[4]) | (u64::from(words[5]) << 32)
    };
    for pass in 0..33 {
        let rotating = if pass % 2 == 0 { a } else { b };
        let ranges = [(rotating, rotating + 4), (common, common + 4)];
        let before = stats.refreshed_bytes;
        let start = std::time::Instant::now();
        let mut dirty = Mirror::refresh_cached(
            &mut cache,
            &maps,
            &backing,
            1,
            Some(&ranges),
            &mut stats,
            None,
        )
        .unwrap_or_else(|_| panic!("draw {pass}"));
        let elapsed = start.elapsed().as_micros();
        if pass == 0 {
            cold_refresh_us = elapsed;
        } else {
            warm_refresh_us += elapsed;
        }
        let mirror = cache.as_mut().unwrap();
        dirty.extend(mirror.relocate(0x10000000));
        assert_eq!(
            stats.rebuilds, 1,
            "ring allocation must never rebuild metadata"
        );
        assert_eq!(
            mirror.copied_bytes,
            if pass == 0 { 2 * PAGE } else { 3 * PAGE }
        );
        let stable = offset(mirror, common);
        let recycled = offset(mirror, rotating);
        assert_eq!(*common_slot.get_or_insert(stable), stable);
        assert_eq!(
            *rotating_slots.entry(rotating).or_insert(recycled),
            recycled
        );
        let dirty = upload_ranges(dirty, mirror.bytes.len());
        let (uploads, clears) = sparse_mirror_ranges(&mirror.bytes, &dirty);
        gpu.resize(mirror.bytes.len(), 0xa5);
        for &(at, n) in &clears {
            gpu[at..at + n].fill(0);
        }
        for &(at, n) in &uploads {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(gpu, mirror.bytes, "complete simulated heap draw={pass}");
        if pass != 0 {
            assert!(clears.is_empty());
            assert_eq!(
                uploads.len(),
                if pass == 1 { 2 } else { 0 },
                "cache misses alone upload payload and L2"
            );
            assert_eq!(
                uploads.iter().map(|p| p.1).sum::<usize>(),
                if pass == 1 { PAGE + 8 } else { 0 }
            );
            assert_eq!(
                stats.refreshed_bytes - before,
                if pass == 1 { PAGE as u64 } else { 0 },
                "re-entering cached pages retains loaded generations"
            );
            assert!(uploads
                .iter()
                .all(|&(at, n)| at + n <= stable as usize || at >= stable as usize + PAGE));
            transfers += uploads.len();
            staged += uploads.iter().map(|p| p.1).sum::<usize>();
        }
        if pass == 8 {
            // Exercise the same cache helper used by the draw path. Wide
            // admission must not evict slots, invalidate versions or lose the
            // heap's trusted upload baseline, even on repeated refusals.
            let pointer = mirror.bytes.as_ptr();
            for _ in 0..3 {
                assert!(matches!(
                    Mirror::refresh_cached(&mut cache, &maps, &backing, 1, None, &mut stats, None),
                    Err(DrawError::Skip("skipped_shader_mirror_budget"))
                ));
                assert_eq!(cache.as_ref().unwrap().bytes.as_ptr(), pointer);
                assert_eq!(cache.as_ref().unwrap().bytes, gpu);
            }
            let dirty = Mirror::refresh_cached(
                &mut cache,
                &maps,
                &backing,
                1,
                Some(&ranges),
                &mut stats,
                None,
            )
            .unwrap_or_else(|_| panic!("resume cache"));
            assert!(
                dirty.is_empty(),
                "resuming the refused cache must upload nothing"
            );
        }
    }
    assert_eq!(transfers, 2);
    assert_eq!(staged, PAGE + 8);
    assert_eq!(stats.rebuilds, 1);
    assert_eq!(stats.rebuild_missing, 1);
    assert_eq!(
        (stats.rebuild_ctx, stats.rebuild_maps, stats.rebuild_layout),
        (0, 0, 0)
    );
    assert_eq!(stats.changed_entering, 3);
    assert_eq!(stats.changed_revalidated, 0);
    assert_eq!(
        stats.changed_pieces,
        stats.changed_entering + stats.changed_revalidated
    );
    assert_eq!(stats.residency_entered_pages, 3);
    assert_eq!(stats.residency_left_pages, 0);
    assert!(
        stats.residency_checked_pages <= 70,
        "each bounded admission checks only its two selected pages"
    );
    eprintln!("ring_residency_cpu draws=33 metadata_rebuilds=1 warm_uploads={transfers} warm_upload_bytes={staged} cold_refresh_us={cold_refresh_us} warm_refresh_us={warm_refresh_us}");
}

#[test]
fn residency_growth_invalidates_former_launch_tail_without_metadata_rebuild() {
    use crate::mirror::{MirrorStats, PAGE};
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(
        1,
        crate::Map {
            va: 0,
            size: 8 * PAGE as u64,
            attr: crate::GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let mut pages = PageImages::default();
    pages.insert(1, 0, vec![0; 8 * PAGE]).unwrap();
    let mut cache = None;
    let mut stats = MirrorStats::default();
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &pages,
        1,
        Some(&[(0, 4)]),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("initial"));
    let m = cache.as_mut().unwrap();
    m.relocate(0x10000000);
    let former_tail = m.bytes.len() - 16384;
    let mut gpu = m.bytes.clone();
    gpu[former_tail..].fill(0xa5);
    let dirty = Mirror::refresh_cached(
        &mut cache,
        &maps,
        &pages,
        1,
        Some(&[(0, 5 * PAGE as u64)]),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("grow resident slots"));
    let m = cache.as_ref().unwrap();
    assert!(m.bytes.len() - 16384 > former_tail);
    assert_eq!(stats.rebuilds, 1);
    let dirty = upload_ranges(dirty, m.bytes.len());
    let (uploads, clears) = sparse_mirror_ranges(&m.bytes, &dirty);
    gpu.resize(m.bytes.len(), 0xa5);
    for (at, n) in clears {
        gpu[at..at + n].fill(0);
    }
    for (at, n) in uploads {
        gpu[at..at + n].copy_from_slice(&m.bytes[at..at + n]);
    }
    assert_eq!(gpu, m.bytes);
}

#[test]
fn profile_mirror_counts_comparisons_separately_from_generation_reuse() {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(
        1,
        crate::Map {
            va: 0x4000,
            size: 4096,
            attr: crate::GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let mut backing = Counted {
        pages: PageImages::default(),
        tracked: true,
        change_queries: Cell::new(0),
        reads: Cell::new(0),
        writes: Vec::new(),
        publishes: 0,
        forbidden_read: None,
    };
    backing.pages.insert(1, 0, vec![17; 4096]).unwrap();
    let mut cache = None;
    let mut stats = crate::mirror::MirrorStats {
        profile_comparisons: true,
        ..Default::default()
    };
    let selected = [(0x4000, 0x5000)];
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &backing,
        1,
        Some(&selected),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("initial mirror"));
    assert_eq!(stats.compared_pieces, 1);
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &backing,
        1,
        Some(&selected),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("tracked reuse"));
    assert_eq!(stats.compared_pieces, 1);
    assert_eq!(stats.generation_reused_pieces, 1);
    backing.tracked = false;
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &backing,
        1,
        Some(&selected),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("untracked compare"));
    assert_eq!(stats.compared_pieces, 2);
    let reads = backing.reads.get();
    stats.profile_comparisons = false;
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &backing,
        1,
        Some(&selected),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("unprofiled compare"));
    assert_eq!(stats.compared_pieces, 2);
    assert!(
        backing.reads.get() > reads,
        "profiling must not control freshness"
    );
}

// Authored AMD GFX7 instructions and shared-backing aliases, no captured code.
const SHADER_TEST_VA: u64 = 0x600000;
const SHADER_TEST_ALIAS: u64 = 0x900000;
const SHADER_TEST_DIRTY: u64 = 0x1000;

fn shader_host_read_fixture(
    held_depth: bool,
    dirty: bool,
) -> (Mappings, Counted, DrawEngine, DrawState) {
    let (mut maps, mut backing, mut resident) = setup(1);
    for va in [SHADER_TEST_VA, SHADER_TEST_ALIAS] {
        maps.map(
            fixture::CTX,
            crate::Map {
                va,
                size: 0x4000,
                attr: crate::GPU_READ | crate::GPU_WRITE,
                backing: 99,
                backing_offset: 0,
            },
        )
        .unwrap();
    }
    backing.pages.insert(99, 0, vec![0; 0x4000]).unwrap();
    backing.forbidden_read = dirty.then_some((99, SHADER_TEST_DIRTY, SHADER_TEST_DIRTY + 0x100));
    resident.aliases = maps
        .read_aliases(fixture::CTX, SHADER_TEST_VA + SHADER_TEST_DIRTY, 0x100)
        .unwrap();
    resident.dirty = dirty;
    resident.surface.base = SHADER_TEST_VA + SHADER_TEST_DIRTY;
    resident.surface.bytes = 0x100;
    let mut engine = DrawEngine::default();
    if held_depth {
        assert!(dirty, "held depth is pending publication");
        engine.held_depth = Some((
            ResidentDepth {
                input_epoch: None,
                htile_provenance: None,
                ctx: fixture::CTX,
                read_base: SHADER_TEST_VA + SHADER_TEST_DIRTY,
                frame: DepthFrame {
                    attachment: None,
                    htile: None,
                    stencil: None,
                    write_depth: true,
                    write_stencil: false,
                    source: None,
                    plane_sources: Vec::new(),
                    result: None,
                    gpu_tiled: false,
                    surface: resident.surface,
                    tiled: vec![],
                    pixels: vec![],
                    width: 64,
                    height: 64,
                },
                versions: vec![],
                revision: None,
                aliases: resident.aliases,
                dirty: true,
            },
            vec![],
        ));
    } else {
        engine.resident = Some(resident);
    }
    let (_, _, mut draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = draws.pop().unwrap();
    d.shaders = vec![state::Shader {
        stage: Stage::Ps,
        addr: SHADER_TEST_VA,
        rsrc1: 0x42,
        rsrc2: 0,
        user_data: vec![],
    }];
    (maps, backing, engine, d)
}
fn write_shader_words(backing: &mut Counted, offset: u64, words: &[u32]) {
    let bytes: Vec<_> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    backing.pages.write(99, offset, &bytes).unwrap();
}

#[test]
fn shader_ending_at_dirty_attachment_needs_no_host_read_including_physical_alias() {
    for held in [false, true] {
        for va in [SHADER_TEST_VA, SHADER_TEST_ALIAS] {
            let (maps, mut backing, engine, mut d) = shader_host_read_fixture(held, true);
            // Three dwords forces the next geometric prefix to cross the alias.
            let offset = SHADER_TEST_DIRTY - 12;
            write_shader_words(&mut backing, offset, &[0xbf800000, 0xbf800000, 0xbf810000]);
            d.shaders[0].addr = va + offset;
            assert!(engine.needs_host_read(d.shaders[0].addr, 16384));
            assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
            // The actual draw/inventory reader must also avoid speculative reads
            // of pending bytes after the guard has proved the code is current.
            let p = engine
                .read_current_program(
                    &maps,
                    &backing,
                    fixture::CTX,
                    d.shaders[0].addr,
                    Kind::Shader,
                )
                .unwrap();
            assert_eq!(p.extent(), 3);
        }
    }
}

#[test]
fn shader_code_or_inline_literal_entering_pending_attachment_keeps_host_read_cut() {
    for held in [false, true] {
        for words in [
            vec![0xbf800000, 0xbf800000, 0xbf810000], // end is pending
            vec![0xbe8003ff, 0x12345678, 0xbf810000], // literal is pending
            vec![0xbf840002, 0xbf810000, 0xbf800000, 0xbf810000], // branch past first end
        ] {
            let (maps, mut backing, engine, mut d) = shader_host_read_fixture(held, true);
            let current = if words[0] == 0xbe8003ff { 4 } else { 8 };
            let offset = SHADER_TEST_DIRTY - current;
            write_shader_words(&mut backing, offset, &words);
            d.shaders[0].addr = SHADER_TEST_ALIAS + offset;
            assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
        }
    }
}

#[test]
fn translation_time_scalar_load_after_shader_end_keeps_host_read_cut() {
    for held in [false, true] {
        for (load, data_offset) in [
            (0xc0020100, SHADER_TEST_DIRTY),
            (0xc0820100, SHADER_TEST_DIRTY - 8),
        ] {
            let (maps, mut backing, engine, mut d) = shader_host_read_fixture(held, true);
            let offset = SHADER_TEST_DIRTY - 256;
            // mov s0,literal; mov s1,0; scalar load; image op; end.
            // No user-data pointer windows: the address comes from code.
            let words = [
                0xbe8003ff,
                (SHADER_TEST_ALIAS + data_offset) as u32,
                0xbe810380,
                load,
                0xf0800f00,
                2 << 21,
                0xbf810000,
            ];
            write_shader_words(&mut backing, offset, &words);
            d.shaders[0].addr = SHADER_TEST_VA + offset;
            let p = engine
                .read_current_program(
                    &maps,
                    &backing,
                    fixture::CTX,
                    d.shaders[0].addr,
                    Kind::Shader,
                )
                .unwrap();
            // Descriptor admission must stop before the first pending word.
            assert!(crate::textures::needs_host_read(
                &maps,
                &backing,
                fixture::CTX,
                &d.shaders[0],
                &p,
                &mut |va, len| engine.needs_host_read(va, len)
            ));
            assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
        }
    }
}

#[test]
fn clean_attachment_does_not_cut_shader_reads() {
    let (maps, mut backing, engine, mut d) = shader_host_read_fixture(false, false);
    let offset = SHADER_TEST_DIRTY - 4;
    write_shader_words(&mut backing, offset, &[0xbf800000, 0xbf810000]);
    d.shaders[0].addr = SHADER_TEST_ALIAS + offset;
    assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    assert_eq!(
        engine
            .read_current_program(
                &maps,
                &backing,
                fixture::CTX,
                d.shaders[0].addr,
                Kind::Shader
            )
            .unwrap()
            .extent(),
        2
    );
}

#[test]
fn fetch_subroutine_uses_current_extent_and_keeps_separate_user_pointer_window() {
    for held in [false, true] {
        for (offset, blocked) in [
            (SHADER_TEST_DIRTY - 8, false),
            (SHADER_TEST_DIRTY - 4, true),
        ] {
            let (maps, mut backing, engine, mut d) = shader_host_read_fixture(held, true);
            write_shader_words(&mut backing, 0, &[0xbe862104, 0xbf810000]); // swappc s[6:7],s[4:5]; end
            write_shader_words(&mut backing, offset, &[0xbf800000, 0xbe802006]); // nop; setpc s[6:7]
            let shader = &mut d.shaders[0];
            shader.rsrc2 = 6 << 1;
            shader.user_data = vec![0, 0, 0, 0, (SHADER_TEST_ALIAS + offset) as u32, 0];
            assert_eq!(
                engine.needs_shader_host_read(&maps, &backing, fixture::CTX, shader),
                blocked
            );
            // The existing 16 KiB user-data pointer category stays conservative.
            assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
        }
    }
}

#[test]
fn pc_relative_buffer_hint_skips_pending_data_without_host_read_cut() {
    for held in [false, true] {
        let (maps, mut backing, engine, mut d) = shader_host_read_fixture(held, true);
        let offset = SHADER_TEST_DIRTY - 16;
        // getpc s[0:1]; load s4,PC+12; end. Only the buffer-hint
        // analyzer follows this PC-relative read; GPU feedback orders the data.
        write_shader_words(&mut backing, offset, &[0xbe801f00, 0xc0020103, 0xbf810000]);
        d.shaders[0].addr = SHADER_TEST_ALIAS + offset;
        assert_eq!(
            engine
                .read_current_program(
                    &maps,
                    &backing,
                    fixture::CTX,
                    d.shaders[0].addr,
                    Kind::Shader
                )
                .unwrap()
                .extent(),
            3
        );
        assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
        let p = engine
            .read_current_program(
                &maps,
                &backing,
                fixture::CTX,
                d.shaders[0].addr,
                Kind::Shader,
            )
            .unwrap();
        let hints = crate::buffer_ranges::analyze(
            &maps,
            &backing,
            fixture::CTX,
            &d.shaders[0],
            &p,
            &BTreeMap::new(),
            &engine.active_pending_aliases(),
        );
        assert!(hints
            .reads
            .ranges
            .iter()
            .any(|&(lo, hi)| lo <= SHADER_TEST_ALIAS + SHADER_TEST_DIRTY
                && hi > SHADER_TEST_ALIAS + SHADER_TEST_DIRTY));
    }
}

#[test]
fn shader_starting_in_pending_bytes_never_uses_stale_endpgm_to_avoid_cut() {
    for held in [false, true] {
        let (maps, mut backing, engine, mut d) = shader_host_read_fixture(held, true);
        write_shader_words(&mut backing, SHADER_TEST_DIRTY, &[0xbf810000]);
        d.shaders[0].addr = SHADER_TEST_ALIAS + SHADER_TEST_DIRTY;
        assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    }
}

#[test]
fn refused_handoff_texture_consumer_retries_before_native_snapshot() {
    // Also audit resident colour and a second VA for the same physical bytes.
    for (held, both) in [(false, false), (true, false), (true, true)] {
        let (maps, mut backing, mut engine, _) = shader_host_read_fixture(held, true);
        if both {
            let (_, _, mut resident) = setup(1);
            resident.aliases = maps
                .read_aliases(
                    fixture::CTX,
                    resident.surface.base,
                    resident.surface.bytes as usize,
                )
                .unwrap();
            engine.resident = Some(resident);
        }
        let (_, _, regs, mut d) = sampled_counter_fixture();
        let descriptor = [
            ((SHADER_TEST_ALIAS + SHADER_TEST_DIRTY) >> 8) as u32,
            10 << 20,
            0,
            0xfac | 8 << 20 | 9 << 28,
            63 << 13,
            0,
            0,
            0,
        ];
        let mut words = vec![0xbefe0a7e]; // WQM
        for (reg, word) in descriptor.into_iter().enumerate() {
            words.extend([0xbe8003ff | (reg as u32) << 16, word]);
        }
        words.extend([
            0x7e000280, 0x7e020280, // integer coordinates (0,0)
            0xf0000f00, 0x00000400, // image_load v[4:7],v[0:1],s[0:7]
            0xbf8c0f70, 0xf800080f, 0x07060504, 0xbf810000,
        ]);
        let offset = SHADER_TEST_DIRTY - words.len() as u64 * 4;
        write_shader_words(&mut backing, offset, &words);
        let ps = d.shaders.iter_mut().find(|s| s.stage == Stage::Ps).unwrap();
        ps.addr = SHADER_TEST_VA + offset;
        ps.user_data.clear();
        ps.rsrc2 = 0;
        engine.disable_host_import = true;
        // A refused handoff leaves no resident colour; no scalar CPU read or
        // user pointer should accidentally publish the held depth for C.
        assert_eq!(engine.resident.is_none(), held && !both);
        assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
        assert!(matches!(
            engine.run(&maps, &mut backing, fixture::CTX, &regs, &d),
            Err(DrawError::Skip("retry_resident_feedback"))
        ));
        assert_eq!(engine.native_texture_stats().native_sites, 0);
        assert_eq!(engine.native_texture_stats().checked_bytes, 0);
    }
}

#[test]
fn hidden_buffer_scalar_read_keeps_gpu_feedback_without_a_host_cut() {
    for held in [false, true] {
        let (maps, mut backing, engine, mut d) = shader_host_read_fixture(held, true);
        // Same two scalar loads as resident_feedback_fixture: current V# table,
        // followed by a pending target word. No image admission consumes it.
        write_shader_words(&mut backing, 0, &[0xc0800100, 0xc2820100, 0xbf810000]);
        maps.write(
            &mut backing,
            fixture::CTX,
            0x1_0000_4600,
            &opgpu_pm4::words::to_bytes(&[
                (SHADER_TEST_ALIAS + SHADER_TEST_DIRTY) as u32,
                0,
                16,
                0x20000000 | (14 << 15) | (7 << 12) | 0xfac,
            ]),
        )
        .unwrap();
        d.shaders[0].user_data = vec![0x4600, 1];
        d.shaders[0].rsrc2 = 4;
        assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
        let p = engine
            .read_current_program(
                &maps,
                &backing,
                fixture::CTX,
                d.shaders[0].addr,
                Kind::Shader,
            )
            .unwrap();
        let hints = crate::buffer_ranges::analyze(
            &maps,
            &backing,
            fixture::CTX,
            &d.shaders[0],
            &p,
            &BTreeMap::new(),
            &engine.active_pending_aliases(),
        );
        assert!(hints
            .reads
            .ranges
            .iter()
            .any(|&(lo, hi)| lo <= SHADER_TEST_ALIAS + SHADER_TEST_DIRTY
                && hi > SHADER_TEST_ALIAS + SHADER_TEST_DIRTY));
    }
}

#[test]
fn physical_draw_read_barrier_covers_both_pending_owners_and_cross_context_aliases() {
    let (mut maps, mut backing, mut engine, _) = shader_host_read_fixture(true, true);
    let (_, _, mut resident) = setup(1);
    resident.aliases = maps
        .read_aliases(
            fixture::CTX,
            resident.surface.base,
            resident.surface.bytes as usize,
        )
        .unwrap();
    engine.resident = Some(resident);
    maps.create(3).unwrap();
    maps.map(
        3,
        crate::Map {
            va: 0x10000,
            size: 0x4000,
            attr: crate::GPU_READ,
            backing: 99,
            backing_offset: 0,
        },
    )
    .unwrap();
    // Completeness must come from actual publication destinations, not a
    // cached set of readable VAs in either owner's original context.
    engine.resident.as_mut().unwrap().aliases.clear();
    engine.held_depth.as_mut().unwrap().0.aliases.clear();
    let physical = engine.pending_physical(&maps).unwrap();
    let before = backing.reads.get();
    assert!(backing
        .generation(99, SHADER_TEST_DIRTY, 4)
        .unwrap()
        .is_some());
    let guarded = DrawBacking::new(&mut backing, physical, vec![]);
    assert_eq!(
        guarded.generation(99, SHADER_TEST_DIRTY, 4).unwrap(),
        None,
        "native texture freshness cannot reuse a pre-publication generation"
    );
    assert!(guarded
        .aliases(&maps, 3)
        .unwrap()
        .contains(&(0x11000, 0x11100)));
    for (ctx, va) in [
        (fixture::CTX, fixture::TARGET),
        (fixture::CTX, SHADER_TEST_VA + SHADER_TEST_DIRTY),
        (fixture::CTX, SHADER_TEST_ALIAS + SHADER_TEST_DIRTY),
        (3, 0x11000),
    ] {
        let mut out = [0x5a; 4];
        assert!(maps.read(&guarded, ctx, va, &mut out).is_err());
        assert!(maps.read_changed(&guarded, ctx, va, &mut out).is_err());
        assert_eq!(
            out, [0x5a; 4],
            "blocked snapshot must not supply stale bytes"
        );
    }
    assert!(guarded.blocked());
    assert_eq!(guarded.inner.reads.get(), before);
}

#[test]
fn mirror_omits_pending_physical_bytes_then_refreshes_them_after_publication() {
    let (maps, mut backing, engine, _) = shader_host_read_fixture(true, true);
    backing.tracked = false;
    let physical = engine.pending_physical(&maps).unwrap();
    let mut guarded = DrawBacking::new(&mut backing, physical, vec![]);
    let mut bytes = vec![0x5a; 0x120];
    guarded
        .mirror()
        .read_changed(99, SHADER_TEST_DIRTY - 0x10, &mut bytes)
        .unwrap();
    assert_eq!(&bytes[..0x10], &[0; 0x10]);
    assert_eq!(&bytes[0x10..0x110], &[0x5a; 0x100]);
    assert_eq!(&bytes[0x110..], &[0; 0x10]);
    assert!(!guarded.blocked());
    let selected = [(
        SHADER_TEST_ALIAS + SHADER_TEST_DIRTY,
        SHADER_TEST_ALIAS + SHADER_TEST_DIRTY + 4,
    )];
    let mut cache = None;
    let mut stats = crate::mirror::MirrorStats::default();
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &guarded.mirror(),
        fixture::CTX,
        Some(&selected),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("pending mirror"));
    guarded.inner.forbidden_read = None;
    guarded
        .inner
        .pages
        .write(99, SHADER_TEST_DIRTY, &[1, 2, 3, 4])
        .unwrap();
    guarded.reset(vec![], vec![]);
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &guarded.mirror(),
        fixture::CTX,
        Some(&selected),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("published mirror"));
    assert_eq!(
        mirror_word(
            cache.as_ref().unwrap(),
            SHADER_TEST_ALIAS + SHADER_TEST_DIRTY
        ),
        [1, 2, 3, 4]
    );
}

#[test]
fn physical_barrier_tracks_later_depth_writes_after_a_read_only_load() {
    let (maps, mut backing, mut engine, d) = shader_host_read_fixture(true, true);
    let (mut depth, _) = engine.held_depth.take().unwrap();
    // The resident frame's LOAD flags stay read-only until flush recovery.
    depth.frame.write_depth = false;
    engine.depth_resident = Some(depth);
    engine.pending.push(Pending {
        serial: 1,
        ctx: fixture::CTX,
        regs: opgpu_pm4::ShadowRegs::new(),
        packets: PacketState::default(),
        packet: DrawPacket {
            kind: d.draw.kind,
            count: d.draw.count,
            initiator: d.draw.initiator,
            predicate: d.draw.predicate,
        },
        key: (fixture::CTX, "auto", 4, 3, 1),
        textured: false,
        refusals: Default::default(),
        depth_write: true,
        z_write: true,
        stencil_write: false,
    });
    let physical = engine.pending_physical(&maps).unwrap();
    let guarded = DrawBacking::new(&mut backing, physical, vec![]);
    assert!(maps
        .read(
            &guarded,
            fixture::CTX,
            SHADER_TEST_ALIAS + SHADER_TEST_DIRTY,
            &mut [0; 4]
        )
        .is_err());
    assert!(guarded.blocked());
}

pub(super) fn resident_fixture(swap: u32) -> Resident {
    setup(swap).2
}

/// A sliced target and an ordinary slice-0 target at different VAs naming the
/// same physical bytes. The other bound target uses two MAP fragments and may
/// overlap all, part, or none of those bytes.
fn slice_alias_state(
    tile: u32,
    first: u32,
    delta: i64,
) -> (Mappings, PageImages, DrawState, state::ColorTarget) {
    const ALIAS: u64 = 0x1_000a_0000;
    const ZERO: u64 = 0x1_000c_0000;
    let (_, _, mut draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = draws.remove(0);
    let pitch = if tile == 14 { 128 } else { 64 };
    let stride = u64::from(pitch) * 64 * 4;
    let mut target = d.targets[0];
    target.attrib = tile;
    target.pitch = pitch / 8 - 1;
    target.slice = pitch - 1;
    target.view = first | first << 13;
    let mut maps = Mappings::default();
    maps.create(fixture::CTX).unwrap();
    for (va, offset, size) in [
        (target.addr(), 0, 5 * stride),
        (ZERO, u64::from(first) * stride, stride),
        (
            ALIAS,
            (i64::from(first) * stride as i64 + delta) as u64,
            4096,
        ),
        (
            ALIAS + 4096,
            (i64::from(first) * stride as i64 + delta) as u64 + 4096,
            stride - 4096,
        ),
    ] {
        maps.map(
            fixture::CTX,
            crate::Map {
                va,
                size,
                attr: crate::GPU_READ | crate::GPU_WRITE,
                backing: 3,
                backing_offset: offset,
            },
        )
        .unwrap();
    }
    let mut pages = PageImages::default();
    pages.insert(3, 0, vec![17; (5 * stride) as usize]).unwrap();
    d.targets = vec![
        target,
        state::ColorTarget {
            slot: 1,
            base: (ALIAS >> 8) as u32,
            view: 0,
            ..target
        },
    ];
    d.blend.shader_mask = 0xff;
    d.io.col_format = 0x99;
    let zero = state::ColorTarget {
        base: (ZERO >> 8) as u32,
        view: 0,
        ..target
    };
    (maps, pages, d, zero)
}

#[test]
fn one_slice_residency_identity_includes_bank_rotation() {
    let (_, _, d, _) = slice_alias_state(14, 1, 0);
    let surface =
        opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), &d.targets[0])
            .unwrap();
    let mut resident = resident_fixture(1);
    resident.surface = surface.clone();
    for deferred in [false, true] {
        resident.deferred = deferred;
        assert!(resident.reusable(resident.ctx, &surface, 1, resident.colour, deferred));
        // Hold VA, byte range, view metadata and dimensions equal. Only bank
        // rotation distinguishes these physical interpretations of the bytes.
        let mut other = surface.clone();
        other.levels[0].layout = opgpu_tiling::Layout::new(
            &Tables::liverpool(RowSize::Kib2),
            surface.levels[0].layout.surface(),
        )
        .unwrap();
        assert_eq!(surface.levels[0].layout.first_slice(), 1);
        assert_eq!(other.levels[0].layout.first_slice(), 0);
        assert!(!resident.reusable(resident.ctx, &other, 1, resident.colour, deferred));
    }
}

#[test]
fn one_slice_mrt_aliases_follow_slice_zero_overlap_rules() {
    for tile in [13, 14] {
        let stride = if tile == 14 { 32768 } else { 16384 };
        for first in [1, 3] {
            for (delta, overlaps) in [(0, true), (stride - 256, true), (-stride, false)] {
                let (maps, _, mut d, zero) = slice_alias_state(tile, first, delta);
                let sliced = d.targets[0];
                for mode in [GpuMode::Faithful, GpuMode::Resident] {
                    let engine = DrawEngine {
                        mode,
                        ..Default::default()
                    };
                    for target in [sliced, zero] {
                        d.targets[0] = target;
                        colour::validate_mrt(&d, Some(0), false).unwrap();
                        match engine.mrt_targets(&maps, fixture::CTX, &d, None, None) {
                            Err(DrawError::Skip("skipped_mrt_target_overlap")) if overlaps => (),
                            Ok(targets) if !overlaps => assert_eq!(targets.len(), 2),
                            _ => panic!("tile={tile} first={first} delta={delta} {mode:?}"),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn one_slice_texture_aliases_follow_slice_zero_feedback_rules() {
    let program = Program::build(&[0xc0c00900, 0xf0000f00, 0, 0xbf810000], Kind::Shader).unwrap();
    let shader = state::Shader {
        stage: Stage::Ps,
        addr: 0x400,
        rsrc1: 0x42,
        rsrc2: 10 << 1,
        user_data: vec![0, 0, 0, 0, 0, 0, 0, 0, 0x10000, 0],
    };
    for tile in [13, 14] {
        let stride = if tile == 14 { 32768 } else { 16384 };
        let pitch = if tile == 14 { 128 } else { 64 };
        for first in [1, 3] {
            for (delta, overlaps) in [(0, true), (stride - 256, true), (-stride, false)] {
                let (mut maps, mut pages, d, zero) = slice_alias_state(tile, first, delta);
                maps.map(
                    fixture::CTX,
                    crate::Map {
                        va: 0x10000,
                        size: 4096,
                        attr: crate::GPU_READ,
                        backing: 9,
                        backing_offset: 0,
                    },
                )
                .unwrap();
                let descriptor: [u32; 8] = [
                    d.targets[1].base,
                    10 << 20,
                    (pitch - 1) | 63 << 14,
                    0xfac | tile << 20 | 9 << 28,
                    (pitch - 1) << 13,
                    0,
                    0,
                    0,
                ];
                pages
                    .insert(9, 0, opgpu_pm4::words::to_bytes(&descriptor))
                    .unwrap();
                assert!(crate::textures::discover(
                    &maps,
                    &pages,
                    fixture::CTX,
                    &shader,
                    &program,
                    &[]
                )
                .is_ok());
                for mode in [GpuMode::Faithful, GpuMode::Resident] {
                    let mut physical = Vec::new();
                    for target in [d.targets[0], zero] {
                        let mut resident = resident_fixture(1);
                        resident.surface = opgpu_surface::resolve::color_target(
                            &Tables::liverpool(RowSize::Kib2),
                            &target,
                        )
                        .unwrap();
                        let engine = DrawEngine {
                            mode,
                            resident: Some(resident),
                            ..Default::default()
                        };
                        let spans = engine.pending_physical(&maps).unwrap();
                        if physical.is_empty() {
                            physical = spans.clone();
                        }
                        assert_eq!(spans, physical);
                        let aliases = engine.pending_aliases(&maps, fixture::CTX);
                        let found = crate::textures::discover(
                            &maps,
                            &pages,
                            fixture::CTX,
                            &shader,
                            &program,
                            &aliases,
                        );
                        assert_eq!(
                            matches!(found, Err(crate::textures::Error::Resident)),
                            overlaps,
                            "tile={tile} first={first} delta={delta} {mode:?}: {found:?}"
                        );
                        assert_eq!(
                            engine.needs_memory_read(
                                &maps,
                                fixture::CTX,
                                d.targets[1].addr(),
                                stride as u64
                            ),
                            overlaps
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn completed_resident_shader_extent_and_reads_use_physical_pending_bytes() {
    for held in [false, true] {
        let (mut maps, mut backing, mut engine, mut d) = shader_host_read_fixture(held, true);
        engine.mode = GpuMode::Resident;
        if held {
            let (mut depth, _) = engine.held_depth.take().unwrap();
            depth.frame.tiled = vec![0; depth.frame.surface.bytes as usize];
            engine.park_depth(depth, &maps, &mut backing).unwrap();
        } else {
            let mut colour = engine.resident.take().unwrap();
            colour.baseline.truncate(colour.surface.bytes as usize);
            engine.park_colour(colour, &maps, &mut backing).unwrap();
        }
        maps.create(3).unwrap();
        maps.map(
            3,
            crate::Map {
                va: 0x10000,
                size: 0x4000,
                attr: crate::GPU_READ,
                backing: 99,
                backing_offset: 0,
            },
        )
        .unwrap();
        let offset = SHADER_TEST_DIRTY - 12;
        write_shader_words(&mut backing, offset, &[0xbf800000, 0xbf800000, 0xbf810000]);
        d.shaders[0].addr = 0x10000 + offset;
        let guarded = DrawBacking::new(
            &mut backing,
            engine.pending_physical(&maps).unwrap(),
            engine.in_flight_physical(),
        );
        assert!(!engine.needs_draw_host_read(&maps, &guarded, 3, &d));
        assert_eq!(
            engine
                .read_current_program(&maps, &guarded, 3, d.shaders[0].addr, Kind::Shader)
                .unwrap()
                .extent(),
            3
        );
        assert!(!guarded.blocked(), "program ends before pending bytes");
        let reads = guarded.inner.reads.get();
        let mut bytes = [0x5a; 4];
        assert!(maps.read(&guarded, 3, 0x11000, &mut bytes).is_err());
        assert_eq!(bytes, [0x5a; 4]);
        assert_eq!(guarded.inner.reads.get(), reads);
        assert!(guarded.blocked());
        // A terminator or literal inside the version must never be inspected
        // as stale guest code to discover a shorter program.
        for words in [
            vec![0xbf800000, 0xbf810000],
            vec![0xbe8003ff, 17, 0xbf810000],
        ] {
            write_shader_words(guarded.inner, SHADER_TEST_DIRTY - 4, &words);
            d.shaders[0].addr = 0x10000 + SHADER_TEST_DIRTY - 4;
            assert!(engine.needs_draw_host_read(&maps, &*guarded.inner, 3, &d));
        }
        // Current code can construct a descriptor address without any user
        // pointer. Its exact scalar load still needs completed-version bytes.
        let offset = SHADER_TEST_DIRTY - 256;
        write_shader_words(
            guarded.inner,
            offset,
            &[
                0xbe8003ff,
                0x11000,
                0xbe810380,
                0xc0020100,
                0xf0800f00,
                2 << 21,
                0xbf810000,
            ],
        );
        d.shaders[0].addr = 0x10000 + offset;
        assert!(engine.needs_draw_host_read(&maps, &*guarded.inner, 3, &d));
    }
}

#[test]
fn resident_user_pointer_does_not_restore_the_blanket_shader_window() {
    let (maps, mut backing, mut engine, mut d) = shader_host_read_fixture(false, true);
    write_shader_words(
        &mut backing,
        SHADER_TEST_DIRTY - 8,
        &[0xbf800000, 0xbf810000],
    );
    d.shaders[0].addr = SHADER_TEST_ALIAS + SHADER_TEST_DIRTY - 8;
    d.shaders[0].rsrc2 = 4;
    d.shaders[0].user_data = vec![(SHADER_TEST_ALIAS + SHADER_TEST_DIRTY) as u32, 0];
    assert!(engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
    engine.mode = GpuMode::Resident;
    assert!(!engine.needs_draw_host_read(&maps, &backing, fixture::CTX, &d));
}

#[test]
fn completed_depth_barrier_tracks_write_destinations_and_only_written_planes() {
    for (z_write, stencil_write) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut maps, mut backing, mut engine, mut d) = shader_host_read_fixture(true, true);
        engine.mode = GpuMode::Resident;
        d.depth.depth_control = 0x00700773;
        d.depth.target = Some(state::DepthTarget {
            z_info: 3 | (2 << 20) | (1 << 29),
            stencil_info: 1 | (5 << 20) | (1 << 29),
            depth_info: 0xc20,
            z_read_base: 0x40,
            z_write_base: 0x44,
            stencil_read_base: 0x41,
            stencil_write_base: 0x45,
            size: 7 | (7 << 11),
            slice: 63,
            view: 0,
            htile_base: 0xb000,
        });
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::DB_HTILE_SURFACE, [0]).unwrap();
        let layout = htile::Layout::resolve(&regs, &d).ok().flatten().unwrap();
        maps.map(
            fixture::CTX,
            crate::Map {
                va: layout.base,
                size: layout.bytes as u64,
                attr: crate::GPU_READ | crate::GPU_WRITE,
                backing: 100,
                backing_offset: 0,
            },
        )
        .unwrap();
        let (mut depth, _) = engine.held_depth.take().unwrap();
        depth.frame.tiled = vec![0; 0x100];
        depth.frame.surface.base = SHADER_TEST_VA + 0x2000;
        let mut stencil_surface = depth.frame.surface.clone();
        stencil_surface.base = SHADER_TEST_VA + 0x2100;
        stencil_surface.bytes = 0x40;
        depth.frame.stencil = Some(StencilFrame {
            read_base: SHADER_TEST_VA + 0x1100,
            surface: stencil_surface,
            tiled: vec![0; 0x40],
        });
        depth.frame.htile = Some(htile::Frame {
            layout,
            clear: None,
            baseline: vec![0; layout.bytes],
            state: htile::State::Expanded,
        });
        depth.frame.write_depth = z_write;
        depth.frame.write_stencil = stencil_write;
        engine.park_depth(depth, &maps, &mut backing).unwrap();
        let mut expected = Vec::new();
        if z_write {
            expected.push((99, 0x2000, 0x2100));
            expected.push((100, 0, layout.bytes as u64));
        }
        if stencil_write {
            expected.push((99, 0x2100, 0x2140));
        }
        expected.sort_unstable();
        assert_eq!(engine.pending_physical(&maps).unwrap(), expected);
    }
}

#[test]
fn colour_baseline_alias_unwinds_before_device_admission_then_retries_after_join() {
    retained_untracked_colour_preparation(false, true);
    retained_untracked_colour_preparation(true, true);
}

#[test]
fn texture_snapshot_baselines_block_in_flight_colour_depth_and_stencil_before_gpu_access() {
    use opgpu_gcn_spirv::image::{Bindings, Resource};
    for plane in 0..3 {
        let depth = plane != 0;
        let (maps, mut backing, mut engine, _) = shader_host_read_fixture(depth, true);
        let base = SHADER_TEST_VA + SHADER_TEST_DIRTY + if plane == 2 { 0x1000 } else { 0 };
        if plane == 2 {
            // Z is disjoint and may be compared before the blocked S8 plane.
            backing.forbidden_read = None;
        }
        let resource = Resource::new(&[
            (base >> 8) as u32,
            10 << 20,
            0,
            0xfac | 8 << 20 | 9 << 28,
            63 << 13,
            0,
            0,
            0,
        ])
        .unwrap();
        let bindings = [(
            0,
            Bindings {
                resources: vec![resource],
                samplers: vec![],
            },
        )]
        .into_iter()
        .collect();
        if depth {
            let (mut retained, _) = engine.held_depth.take().unwrap();
            retained.frame.gpu_tiled = true;
            retained.frame.tiled = vec![0; 0x100];
            if plane == 2 {
                let mut surface = retained.frame.surface.clone();
                surface.base = base;
                retained.frame.stencil = Some(StencilFrame {
                    surface,
                    read_base: base,
                    tiled: vec![0; 0x100],
                });
                retained.frame.write_stencil = true;
            }
            engine.depth_resident = Some(retained);
        } else {
            let retained = engine.resident.as_mut().unwrap();
            retained.deferred = true;
            retained.gpu_tiled = true;
            retained.baseline = vec![0; 0x100];
        }
        let flight = maps
            .read_segments(fixture::CTX, base, 0x100)
            .unwrap()
            .into_iter()
            .map(|(id, off, n)| (id, off, off + n as u64))
            .collect::<Vec<_>>();
        let guard = DrawBacking::new(&mut backing, flight.clone(), flight);
        assert!(engine
            .snapshot_texture_sources(&maps, &guard, fixture::CTX, &bindings)
            .is_err());
        assert!(guard.blocked());
        assert_eq!(guard.blocked_consumer(), "baseline_in_flight");
        assert!(engine.gpu.is_none());
    }
}

#[test]
fn htile_completion_requires_an_actual_metadata_decode_and_tracks_physical_aliases() {
    let (maps, backing, mut engine, _) = shader_host_read_fixture(true, true);
    let metadata = SHADER_TEST_ALIAS + SHADER_TEST_DIRTY;
    engine.intervals.push(DrawInterval {
        target: resident_fixture(1),
        depth: None,
        pending: vec![],
        reason: "acquire_mem",
        keep_native: false,
        outputs: [None, None],
        submitted: false,
        spans: vec![(99, SHADER_TEST_DIRTY, 0x100)],
        gpu_writes: None,
    });
    let reads = backing.reads.get();
    assert!(engine.sealed_overlap(&maps, fixture::CTX, metadata, 4));
    assert!(
        !engine.htile_metadata_requires_completion(&maps, fixture::CTX, metadata, 4),
        "held expanded pixels never decode the overlapping guest metadata"
    );
    engine.held_depth = None;
    for submitted in [false, true] {
        engine.intervals[0].submitted = submitted;
        assert!(
            engine.htile_metadata_requires_completion(&maps, fixture::CTX, metadata, 4),
            "fresh HTILE decoding must join both sealed and submitted owners"
        );
        assert!(!engine.htile_metadata_requires_completion(
            &maps,
            fixture::CTX,
            metadata + 0x100,
            4
        ));
        assert!(!engine.htile_metadata_requires_completion(&maps, fixture::CTX, metadata - 4, 4));
    }
    assert_eq!(
        backing.reads.get(),
        reads,
        "dependency selection never reads pending metadata"
    );
}

#[test]
fn mirror_refresh_preserves_incremental_uploads_and_revokes_failed_preparation() {
    // Untracked backing exercises the default/off-mode byte refresh path.
    struct Untracked(PageImages);
    impl Backing for Untracked {
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.0.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.0.write(id, off, bytes)
        }
    }
    let mut maps = Mappings::default();
    maps.create(1).unwrap_or_else(|_| panic!("mirror refresh"));
    maps.map(
        1,
        crate::Map {
            va: 0x4000,
            size: 65536,
            attr: crate::GPU_READ | crate::GPU_WRITE,
            backing: 0,
            backing_offset: 0,
        },
    )
    .unwrap_or_else(|_| panic!("mirror refresh"));
    let mut pages = PageImages::default();
    pages
        .insert(0, 0, vec![17; 65536])
        .unwrap_or_else(|_| panic!("mirror refresh"));
    let mut backing = Untracked(pages);
    let mut engine = DrawEngine::default();
    engine
        .refresh_mirror(&maps, &backing, 1, None)
        .unwrap_or_else(|_| panic!("mirror refresh"));
    engine.uploaded.insert(1, 7);
    backing
        .write(0, 4096, &[23; 4096])
        .unwrap_or_else(|_| panic!("mirror refresh"));
    let changed = engine
        .refresh_mirror(&maps, &backing, 1, None)
        .unwrap_or_else(|_| panic!("mirror refresh"));
    assert!(!changed.is_empty());
    assert!(changed.iter().map(|(_, n)| n).sum::<usize>() < 65536);
    assert_eq!(
        engine.uploaded.get(&1),
        Some(&7),
        "successful refresh retains the device certificate"
    );
    assert!(engine
        .refresh_mirror(&maps, &backing, 1, None)
        .unwrap_or_else(|_| panic!("mirror refresh"))
        .is_empty());
    // Abandon an attempt after advancing the mirror. Even a subsequent attempt
    // whose byte refresh finds no changes must not trust the previous upload.
    let (_, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut empty = states[0].clone();
    empty.draw.count = 0;
    // A prior successful draw consumed its changed ranges. A later early
    // refusal must keep the certificate and the next draw's incremental path.
    engine.mirror_upload_pending = None;
    assert!(engine
        .run(&maps, &mut backing, 1, &Default::default(), &empty)
        .is_err());
    assert_eq!(engine.uploaded.get(&1), Some(&7));
    backing.write(0, 4096, &[29; 4096]).unwrap();
    assert!(!engine
        .refresh_mirror(&maps, &backing, 1, None)
        .unwrap_or_else(|_| panic!("mirror refresh"))
        .is_empty());
    assert!(engine
        .run(&maps, &mut backing, 1, &Default::default(), &empty)
        .is_err());
    assert!(!engine.uploaded.contains_key(&1));
    engine.uploaded.insert(1, 8);
    backing.0 = PageImages::default();
    assert!(engine.refresh_mirror(&maps, &backing, 1, None).is_err());
    assert!(
        !engine.uploaded.contains_key(&1),
        "failed refresh revokes the certificate"
    );
}

#[test]
fn varying_state_accepts_hardware_counts_and_checks_actual_host_limits() {
    let (_, _, mut snapshots) =
        crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
    let (mut regs, packets, packet) = snapshots.remove(0);
    let mut d = state::derive(&regs, &packets, packet);
    for count in [6, 16, 17, 32] {
        // Derive every control register, including slot 31, from real shadow
        // state rather than constructing the decoded array only.
        regs.write(reg::SPI_VS_OUT_CONFIG, [(count - 1) << 1])
            .unwrap();
        regs.write(reg::SPI_PS_IN_CONTROL, [count]).unwrap();
        regs.write(reg::SPI_PS_INPUT_CNTL_0, 0..count).unwrap();
        d = state::derive(
            &regs,
            &packets,
            DrawPacket {
                kind: d.draw.kind,
                count: d.draw.count,
                initiator: d.draw.initiator,
                predicate: d.draw.predicate,
            },
        );
        assert_eq!(d.io.ps_inputs(), count);
        assert_eq!(
            &d.io.ps_input_cntl[..count as usize],
            &(0..count).collect::<Vec<_>>()
        );
        assert!(validate_state(&regs, &d).is_ok());
        let (vs, ps) = crate::shader::varying_components(&d.io, false);
        assert_eq!((vs, ps), (count * 12 + 8, count * 12 + 9));
        assert!(validate_varying_limits(&d.io, false, vs, ps).is_ok());
        assert!(matches!(
            validate_varying_limits(&d.io, false, vs - 1, ps),
            Err(DrawError::Skip("skipped_maxVertexOutputComponents"))
        ));
        assert!(matches!(
            validate_varying_limits(&d.io, false, vs, ps - 1),
            Err(DrawError::Skip("skipped_maxFragmentInputComponents"))
        ));
    }
    d.io.ps_in_control = 33;
    assert!(matches!(
        validate_state(&regs, &d),
        Err(DrawError::Skip("skipped_graphics_io"))
    ));
    // Many inputs may reuse a few high-numbered VS parameters. Charge unique
    // consumed parameters, not the highest offset or the input count.
    d.io.ps_in_control = 17;
    for (n, ctl) in d.io.ps_input_cntl.iter_mut().enumerate() {
        *ctl = if n % 2 == 0 { 0 } else { 31 };
    }
    assert!(validate_varying_limits(&d.io, false, 64, 64).is_ok());
    d.io.ps_input_cntl[0] |= 1 << 10;
    let (vs, ps) = crate::shader::varying_components(&d.io, true);
    assert_eq!((vs, ps), (36, 37));
}

#[test]
fn stored_corners_route_and_modules_for_seventeen_parameters() {
    use crate::shader::{key_fingerprint, GraphicsAbi, StoredCorners, VertexMode};
    use opgpu_gcn_spirv::rspirv::{dr::Operand, spirv};
    use std::hash::{Hash, Hasher};
    fn validate(words: &[u32], label: &str) {
        let path =
            std::env::temp_dir().join(format!("stored-corners-{label}-{}.spv", std::process::id()));
        std::fs::write(
            &path,
            words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let out = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.1"])
            .arg(&path)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(path);
        assert!(
            out.status.success(),
            "{label}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // Highest Location of the stage interface.
    fn locations(words: &[u32]) -> u32 {
        let module = opgpu_gcn_spirv::rspirv::dr::load_words(words).unwrap();
        module
            .annotations
            .iter()
            .filter(|i| {
                i.operands.get(1) == Some(&Operand::Decoration(spirv::Decoration::Location))
            })
            .map(|i| match i.operands[2] {
                Operand::LiteralBit32(n) => n,
                _ => unreachable!(),
            })
            .max()
            .unwrap()
    }
    let (_, _, mut states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = states.remove(0);
    // The ln20 VS 0x8853d9400 / PS 0x884fdc000 shape: 17 exported parameters,
    // all read; attribute 1 reads the highest record (parameter 16).
    d.io.vs_out_config = 16 << 1;
    d.io.ps_in_control = 17;
    d.io.ps_input_ena = 2;
    d.io.ps_input_addr = 2;
    d.io.col_format = 4;
    for (n, ctl) in d.io.ps_input_cntl.iter_mut().enumerate().take(17) {
        *ctl = n as u32;
    }
    d.io.ps_input_cntl[1] = 16;
    d.io.ps_input_cntl[16] = 1;
    let mut small = d.clone();
    small.io.ps_in_control = 2;
    assert_eq!(crate::shader::varying_components(&d.io, false), (212, 213));
    assert_eq!(crate::shader::stored_varying_components(&d.io), (12, 13));
    assert_eq!(crate::shader::vertex_record_bytes(&d.io), 18 * 16);
    // Route: only when the corner interface does not fit, or when forced.
    assert!(matches!(varying_route(&d, 128, 128, false), Ok(true)));
    assert!(matches!(varying_route(&d, 124, 124, false), Ok(true)));
    assert!(matches!(varying_route(&d, 212, 213, false), Ok(false)));
    assert!(matches!(varying_route(&small, 128, 128, false), Ok(false)));
    assert!(matches!(varying_route(&small, 128, 128, true), Ok(true)));
    let mut none = small.clone();
    none.io.ps_in_control = 0;
    assert!(matches!(varying_route(&none, 128, 128, true), Ok(false)));
    assert!(matches!(
        varying_route(&d, 8, 8, false),
        Err(DrawError::Skip("skipped_maxVertexOutputComponents"))
    ));
    // Records above 80 bytes are budgeted with their real size.
    assert_eq!(d.primitive_type, 4);
    let mut big = d.clone();
    big.draw.count = 300_000;
    assert!(draw_vertex_count(&big).is_ok());
    assert!(prepass_budget(&big, 80, true).is_ok());
    assert!(matches!(
        prepass_budget(&big, 288, true),
        Err(DrawError::Skip("skipped_varying_storage_budget"))
    ));
    assert!(matches!(
        prepass_budget(&big, 288, false),
        Err(DrawError::Skip("skipped_geometry_resource_budget"))
    ));
    assert!(prepass_budget(&d, 288, true).is_ok());
    // The flag hashes nothing when off: keys without the route keep their hash.
    let mut off = std::collections::hash_map::DefaultHasher::new();
    7u32.hash(&mut off);
    let mut with = off.clone();
    StoredCorners(false).hash(&mut with);
    assert_eq!(off.finish(), with.finish());
    // Likewise the layered GS copy draw's Layer output (S35).
    crate::shader::LayerOutput(false).hash(&mut with);
    assert_eq!(off.finish(), with.finish());
    let mut layered = off.clone();
    crate::shader::LayerOutput(true).hash(&mut layered);
    assert_ne!(off.finish(), layered.finish());
    let vs_program = Program::build(
        &[
            0xe00c2000, 0x80000400, 0xbf8c0f70, 0xf80008cf, 0x07060504, 0xf800020f, 0x07060504,
            0xbf810000,
        ],
        Kind::Shader,
    )
    .unwrap();
    // v_interp_p1/p2 of attribute 1, m0 from the PrimMask SGPR (p1_p2 fixture).
    let ps_program = Program::build(
        &[
            0xbefc0304, 0xc8100400, 0x7e0a0304, 0xc8150401, 0x7e0c0280, 0x7e0e02f2, 0x5e080b04,
            0x5e0c0f06, 0xf8000c0f, 0x00000604, 0xbf810000,
        ],
        Kind::Shader,
    )
    .unwrap();
    let mut ps_shader = d.shader(Stage::Ps).unwrap().clone();
    ps_shader.rsrc1 = 0x002c0001;
    ps_shader.rsrc2 = 8;
    let ps_launch = opgpu_drawstate::launch::pixel(0x002c0001, 8, 2, 2).unwrap();
    for (rectlist, last, flat) in [
        (false, false, false),
        (false, false, true),
        (true, false, false),
        (true, false, true),
        (true, true, true),
    ] {
        let mut io = d.io;
        if flat {
            io.ps_input_cntl[1] |= 1 << 10;
        }
        let label = format!("rect{rectlist}-last{last}-flat{flat}");
        let vs = |mode| {
            GraphicsAbi::new(
                d.shader(Stage::Vs).unwrap().clone(),
                d.launch(Stage::Vs).unwrap(),
                io.col_format,
                true,
            )
            .with_io(io)
            .with_rectlist(rectlist, last)
            .with_vertex_mode(mode)
        };
        let words = vs(VertexMode::Cached)
            .with_stored_corners(true)
            .cached_vertex_module()
            .unwrap();
        validate(&words, &format!("vs-{label}"));
        assert_eq!(locations(&words), 2, "{label}: VS interface");
        // Instanced: the VS passes instance * count + first (S35 ln21); the
        // PS module has no instance input and is unchanged.
        let instanced = vs(VertexMode::Cached)
            .with_instancing([1, 1])
            .with_stored_corners(true)
            .cached_vertex_module()
            .unwrap();
        assert_ne!(instanced, words, "{label}: instanced VS");
        validate(&instanced, &format!("vs-instanced-{label}"));
        assert_eq!(locations(&instanced), 2, "{label}: instanced VS interface");
        // The prepass is the same module and key for both routes.
        let mut plain = vs(VertexMode::Precompute);
        let mut stored = vs(VertexMode::Precompute).with_stored_corners(true);
        assert_eq!(plain.compilation_key(), stored.compilation_key());
        assert_eq!(
            opgpu_gcn_spirv::compile(&vs_program, &mut plain).unwrap(),
            opgpu_gcn_spirv::compile(&vs_program, &mut stored).unwrap()
        );
        // The stored route requires the prepass records.
        assert!(opgpu_gcn_spirv::compile(
            &vs_program,
            &mut vs(VertexMode::Direct).with_stored_corners(true)
        )
        .is_err());
        let ps = |stored| {
            GraphicsAbi::new(ps_shader.clone(), ps_launch.clone(), io.col_format, true)
                .with_io(io)
                .with_rectlist(rectlist, last)
                .with_stored_corners(stored)
        };
        let mut abi = ps(true);
        assert_ne!(
            key_fingerprint(&abi.compilation_key()),
            key_fingerprint(&ps(false).compilation_key())
        );
        let words = opgpu_gcn_spirv::compile(&ps_program, &mut abi).unwrap();
        validate(&words, &format!("ps-{label}"));
        assert_eq!(locations(&words), 2, "{label}: PS interface");
    }
}

/// S35 ln19: Little Nightmares' DB_DEPTH_CONTROL values with
/// DEPTH_BOUNDS_ENABLE, the [0, 1] Vulkan range, the conditional-clear
/// refusal and the slice-view depth refusal name.
#[test]
fn depth_bounds_admission_range_clear_and_slice_views() {
    let (runtime, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let regs = &runtime.state(fixture::CTX).unwrap().regs;
    let base = states[0].clone();
    let target = |z_info: u32, stencil_info: u32| state::DepthTarget {
        z_info,
        stencil_info,
        depth_info: 0xc20,
        z_read_base: 0x1000,
        z_write_base: 0x1000,
        stencil_read_base: 0x2000,
        stencil_write_base: 0x2000,
        size: 7 | (7 << 11),
        slice: 63,
        view: 0,
        htile_base: 0,
    };
    let d16 = target(1 | (5 << 20), 0);
    let d32s8 = target(3 | (5 << 20), 1 | (5 << 20));
    let with = |control: u32, t: Option<state::DepthTarget>, bounds: (f32, f32)| {
        let mut d = base.clone();
        d.depth.depth_control = control;
        d.depth.target = t;
        d.depth.bounds = bounds;
        d.depth.stencil_ref_mask = 0x00ff_ff00;
        d.depth.stencil_ref_mask_bf = 0x00ff_ff00;
        d
    };
    // Bounds only (Z and stencil off), Z GEQUAL + bounds on D16, and the
    // stencil/back-face forms on D32/S8, all with the bounds test kept.
    for (control, t) in [
        (0x778, d16),
        (0x76a, d16),
        (0x7e, d16),
        (0x7007eb, d32s8),
        (0x579, d32s8),
        (0x279, d32s8),
    ] {
        let d = with(control, Some(t), (0.25, 0.75));
        assert!(validate_state(regs, &d).is_ok(), "{control:#x}");
        assert!(bounds_test(&d) && db_active(&d), "{control:#x}");
        assert_eq!(depth_bounds(&d).ok(), Some(Some([0.25, 0.75])));
        assert!(resolve_depth(&d).ok().flatten().is_some(), "{control:#x}");
    }
    // A bounds-only draw reads the plane but writes nothing.
    let d = with(0x778, Some(d16), (0.0, 1.0));
    assert!(!z_test(&d) && !z_write(&d) && !db_writes(&d));
    // An empty range is legal in both APIs (every pixel fails).
    assert!(validate_state(regs, &with(0x778, Some(d16), (0.75, 0.25))).is_ok());
    for bounds in [
        (-0.5, 0.5),
        (0.0, 1.5),
        (f32::NAN, 1.0),
        (0.0, f32::INFINITY),
    ] {
        assert!(
            matches!(
                validate_state(regs, &with(0x778, Some(d16), bounds)),
                Err(DrawError::Skip("skipped_depth_bounds_range"))
            ),
            "{bounds:?}"
        );
    }
    // Without a Z plane the bit is inert (CIK DB_DEPTH_CONTROL), whatever the
    // register values are.
    let d = with(0x778, None, (f32::NAN, f32::NAN));
    assert!(validate_state(regs, &d).is_ok());
    assert!(!bounds_test(&d) && !db_active(&d));
    assert_eq!(depth_bounds(&d).ok(), Some(None));
    // A clear under the bounds test is conditional; never guessed.
    let mut d = with(0x7e, Some(d16), (0.25, 0.75));
    d.depth.render_control = 1;
    assert!(matches!(
        validate_state(regs, &d),
        Err(DrawError::Skip("skipped_depth_clear_conditional_test"))
    ));
    // Other reserved/extra DB_DEPTH_CONTROL bits keep their refusal.
    assert!(matches!(
        validate_state(regs, &with(0x2000_0778, Some(d16), (0.25, 0.75))),
        Err(DrawError::Skip("skipped_depth_stencil"))
    ));
    // Slice views (a cube depth target, DB_DEPTH_VIEW SLICE_MAX=5) are named
    // apart from formats.
    let mut cube = d16;
    cube.view = 5 << 13;
    assert_eq!(cube.slices(), (0, 6));
    assert!(matches!(
        validate_state(regs, &with(0x736, Some(cube), (0.0, 0.0))),
        Err(DrawError::Skip("skipped_depth_target_slices"))
    ));
    assert!(matches!(
        validate_state(
            regs,
            &with(0x736, Some(target(2 | (5 << 20), 0)), (0.0, 0.0))
        ),
        Err(DrawError::Skip("skipped_depth_target_format"))
    ));
}

/// S35 ln19: Z_16 Z-only HTILE resolves with the Z_32 layout; its clear word
/// is the UNORM16 value in both halves, and only exact UNORM16 values admit.
#[test]
fn z16_htile_layout_and_clear_word() {
    let (runtime, _, states) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
    regs.write(reg::DB_HTILE_SURFACE, [8]).unwrap();
    let mut d = states[0].clone();
    d.depth.depth_control = 0x736;
    // The ln19 shadow-map registers: DB_Z_INFO 0xa0000001, 2048x2048.
    d.depth.target = Some(state::DepthTarget {
        z_info: 0xa000_0001,
        stencil_info: 0x2000_0000,
        depth_info: 0xc20,
        z_read_base: 0x1000,
        z_write_base: 0x1000,
        stencil_read_base: 0,
        stencil_write_base: 0,
        size: 0x0007_f8ff,
        slice: 0xffff,
        view: 0,
        htile_base: 0x8000,
    });
    let z32 = {
        let mut d = d.clone();
        d.depth.target.as_mut().unwrap().z_info = 0xa000_0003;
        htile::Layout::resolve(&regs, &d).ok().flatten().unwrap()
    };
    for (clear, word) in [(1.0f32, Some(0xffff_ffffu32)), (0.0, Some(0)), (0.5, None)] {
        regs.write(reg::DB_DEPTH_CLEAR, [clear.to_bits()]).unwrap();
        let layout = htile::Layout::resolve(&regs, &d).ok().flatten().unwrap();
        assert_eq!((layout.base, layout.bytes), (z32.base, z32.bytes));
        assert_eq!(layout.bytes, 2048 * 2048 / 16);
        match word {
            Some(w) => assert_eq!(layout.clear_bits().ok(), Some(w)),
            None => assert!(matches!(
                layout.clear_bits(),
                Err(DrawError::Skip("skipped_htile_clear_value_z16_rounding"))
            )),
        }
    }
    // Z_32 keeps the raw register bits.
    regs.write(reg::DB_DEPTH_CLEAR, [0.5f32.to_bits()]).unwrap();
    let mut d32 = d.clone();
    d32.depth.target.as_mut().unwrap().z_info = 0xa000_0003;
    let layout = htile::Layout::resolve(&regs, &d32).ok().flatten().unwrap();
    assert_eq!(layout.clear_bits().ok(), Some(0.5f32.to_bits()));
}

#[test]
fn pos_z_and_pos_w_admit_only_the_exact_subset() {
    let (_, _, mut snapshots) =
        crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
    let (regs, packets, packet) = snapshots.remove(0);
    let mut base = state::derive(&regs, &packets, packet);
    base.raster.su_sc_mode_cntl = 0x240;
    base.viewport.vte_cntl = 0x43f;
    base.viewport.clip_cntl = 1 << 19;
    base.viewport.zscale = 1.0;
    base.viewport.zoffset = 0.0;
    base.viewport.zmin = 0.0;
    base.viewport.zmax = 1.0;
    let check = |d: &DrawState| pixel_depth_inputs(d);
    let refused = |d: &DrawState, name: &str| {
        assert!(
            matches!(check(d), Err(DrawError::Skip(n)) if n == name),
            "{name}: {:?}",
            check(d).err()
        );
    };
    // Neither input enabled: nothing to check, whatever the state.
    let mut d = base.clone();
    d.io.ps_input_ena = 0x2;
    d.viewport.clip_cntl = 0;
    d.raster.su_sc_mode_cntl |= 0x800 | 1 << 20;
    assert!(check(&d).is_ok());
    // POS_Z.
    let mut z = base.clone();
    z.io.ps_input_ena = 0x2 | 1 << 10;
    assert!(check(&z).is_ok());
    // Reversed and partial ranges with an exact host scale.
    for (scale, offset) in [(-1.0, 1.0), (0.5, 0.5), (0.25, 0.5)] {
        let mut d = z.clone();
        d.viewport.zscale = scale;
        d.viewport.zoffset = offset;
        assert!(check(&d).is_ok(), "{scale} {offset}");
    }
    for bit in [0x800, 0x1000, 0x2000] {
        let mut d = z.clone();
        d.raster.su_sc_mode_cntl |= bit;
        refused(&d, "skipped_pos_z_polygon_offset");
    }
    let mut d = z.clone();
    d.viewport.clip_cntl = 0;
    refused(&d, "skipped_pos_z_clip_space");
    // (0.3 + 0.4) - 0.3 is not 0.4 in f32: the host depth scale would differ.
    let mut d = z.clone();
    d.viewport.zscale = 0.4;
    d.viewport.zoffset = 0.3;
    assert_ne!(
        f64::from(0.3f32 + 0.4f32) - f64::from(0.3f32),
        f64::from(0.4f32)
    );
    refused(&d, "skipped_pos_z_viewport_scale");
    for (zmin, zmax) in [(0.0, 0.5), (0.25, 1.0), (f32::NAN, 1.0)] {
        let mut d = z.clone();
        d.viewport.zmin = zmin;
        d.viewport.zmax = zmax;
        refused(&d, "skipped_pos_z_viewport_clamp");
    }
    // POS_W.
    let mut w = base.clone();
    for persp in [1, 2, 4, 8] {
        w.io.ps_input_ena = persp | 1 << 11;
        assert!(check(&w).is_ok(), "{persp}");
    }
    let mut d = w.clone();
    d.io.ps_input_ena = 1 << 5 | 1 << 11;
    refused(&d, "skipped_pos_w_without_perspective");
    let mut d = w.clone();
    d.raster.su_sc_mode_cntl |= 1 << 20;
    refused(&d, "skipped_pos_w_perspective_disabled");
    // POS_W alone does not care about the depth state.
    let mut d = w.clone();
    d.viewport.clip_cntl = 0;
    d.raster.su_sc_mode_cntl |= 0x800;
    assert!(check(&d).is_ok());
}

/// The fixture's draw with the ln30 depth-export state: Z_16 target, LEQUAL
/// test and write, 32_R Z export, EARLY_Z_THEN_LATE_Z, clamp [0, 1].
fn depth_export_snapshot() -> (opgpu_pm4::ShadowRegs, PacketState, DrawPacket) {
    use opgpu_drawstate::regs::reg;
    let (_, _, mut snapshots) =
        crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
    let (mut regs, packets, packet) = snapshots.remove(0);
    for (r, v) in [
        (reg::DB_DEPTH_CONTROL, (3 << 4) | 6), // LEQUAL, test and write
        (reg::DB_Z_INFO, 1 | (5 << 20)),       // Z_16
        (reg::DB_STENCIL_INFO, 0),
        (reg::DB_DEPTH_INFO, 0xc20),
        (reg::DB_Z_READ_BASE, 0x1_0004_0000u64 as u32 >> 8),
        (reg::DB_Z_WRITE_BASE, 0x1_0004_0000u64 as u32 >> 8),
        (reg::DB_DEPTH_SIZE, 7 | (7 << 11)),
        (reg::DB_DEPTH_SLICE, 63),
        (reg::DB_DEPTH_VIEW, 0),
        (reg::SPI_SHADER_Z_FORMAT, 1),
        (reg::DB_SHADER_CONTROL, 0x11), // Z_EXPORT_ENABLE, EARLY_Z_THEN_LATE_Z
        (reg::PA_SC_VPORT_ZMIN_0, 0),
        (reg::PA_SC_VPORT_ZMAX_0, 1f32.to_bits()),
    ] {
        regs.write(r, [v]).unwrap();
    }
    (regs, packets, packet)
}

/// ADR-019 amendment 2026-12-09 "pixel-shader depth export into 16-bit depth"
/// (S35 ln30): the admitted state subset, and every refusal by name.
#[test]
fn depth_export_admits_only_the_amendment_subset() {
    use opgpu_drawstate::regs::reg;
    let (regs, packets, packet) = depth_export_snapshot();
    let base = state::derive(&regs, &packets, packet);
    assert!(depth_export(&base));
    assert!(validate_depth_export(&base, &regs).is_ok());
    let refused = |d: &DrawState, regs: &opgpu_pm4::ShadowRegs, name: &str| {
        assert!(
            matches!(validate_depth_export(d, regs), Err(DrawError::Skip(n)) if n == name),
            "{name}: {:?}",
            validate_depth_export(d, regs).err()
        );
    };
    // LATE_Z is admitted too; a narrower clamp inside the viewport range.
    let mut d = base.clone();
    d.depth.shader_control = 0x01;
    d.viewport.zmin = 0.25;
    d.viewport.zmax = 0.75;
    assert!(validate_depth_export(&d, &regs).is_ok());
    let mut d = base.clone();
    d.depth.shader_control = 0x10;
    assert!(!depth_export(&d));
    refused(&d, &regs, "skipped_depth_export_disabled");
    for format in [2, 4, 9] {
        let mut d = base.clone();
        d.io.z_format = format;
        refused(&d, &regs, "skipped_depth_export_format");
    }
    for bit in [1 << 1, 1 << 2, 1 << 8] {
        let mut d = base.clone();
        d.depth.shader_control |= bit;
        refused(&d, &regs, "skipped_depth_export_stencil_or_mask");
    }
    // RE_Z, EARLY_Z_THEN_RE_Z, DEPTH_BEFORE_SHADER, conservative exports.
    for control in [0x21, 0x31, 0x1011, 0x2011, 0x4011] {
        let mut d = base.clone();
        d.depth.shader_control = control;
        refused(&d, &regs, "skipped_depth_export_order");
    }
    let mut d = base.clone();
    d.depth.render_control = 1;
    refused(&d, &regs, "skipped_depth_export_clear");
    let mut z32 = regs.clone();
    z32.write(reg::DB_Z_INFO, [3 | (5 << 20)]).unwrap();
    refused(
        &state::derive(&z32, &packets, packet),
        &z32,
        "skipped_depth_export_z32_float",
    );
    let mut none = regs.clone();
    none.write(reg::DB_Z_INFO, [0]).unwrap();
    refused(
        &state::derive(&none, &packets, packet),
        &none,
        "skipped_depth_export_target",
    );
    // No depth or stencil test: nothing consumes the export.
    let mut d = base.clone();
    d.depth.depth_control = 0;
    refused(&d, &regs, "skipped_depth_export_target");
    for bit in [0x800, 0x1000, 0x2000] {
        let mut d = base.clone();
        d.raster.su_sc_mode_cntl |= bit;
        refused(&d, &regs, "skipped_depth_export_polygon_offset");
    }
    // FORCE_SHADER_Z_ORDER, DISABLE_VIEWPORT_CLAMP and FORCE_HIZ_ENABLE =
    // FORCE_ENABLE.
    for over in [1 << 6, 1 << 16, 1] {
        let mut r = regs.clone();
        r.write(0xa003, [over]).unwrap();
        refused(&base, &r, "skipped_depth_export_render_override");
    }
    // FORCE_HIZ_ENABLE = FORCE_DISABLE is admitted; FORCE_ENABLE stays inert
    // for draws without a depth export.
    let mut r = regs.clone();
    r.write(0xa003, [2]).unwrap();
    assert!(validate_depth_export(&base, &r).is_ok());
    r.write(0xa003, [1]).unwrap();
    assert!(db_render_override_inert(&r));
    // The clamp range must be ordered, finite, in [0, 1] and inside the
    // host viewport's depth range.
    for (zmin, zmax, scale, offset) in [
        (0.75, 0.25, 0.5, 0.5),
        (f32::NAN, 1.0, 0.5, 0.5),
        (0.0, 1.5, 0.5, 0.5),
        (-0.5, 1.0, 0.5, 0.5),
        (0.0, 1.0, 0.25, 0.5), // host range [0.25, 0.75]
    ] {
        let mut d = base.clone();
        d.viewport.zmin = zmin;
        d.viewport.zmax = zmax;
        d.viewport.zscale = scale;
        d.viewport.zoffset = offset;
        refused(&d, &regs, "skipped_depth_export_viewport_clamp");
    }
}

/// Review 1 P2 (s35-zexport): the VS and PS of a draw share one fault word,
/// and every stage stops at its loop and subroutine checks (`wave_faulted`)
/// when the word holds a fatal fault. The pixel shader's
/// `NONFINITE_DEPTH_EXPORT` refusal must not be fatal in any stage of a
/// depth-export draw: otherwise a VS wave that runs after a PS wave published
/// it records `Fault::Wave` and the draw fails as a GPU fault instead of
/// refusing as `skipped_depth_export_nonfinite`. Draws without a depth export
/// keep the historical mask constant. Authored words (LLVM `llvm-mc
/// -mcpu=gfx701`).
#[test]
fn every_stage_of_a_depth_export_draw_masks_the_nonfinite_depth_refusal() {
    use crate::shader::{DIAGNOSTICS, NONFINITE_DEPTH_EXPORT, REFUSALS};
    use opgpu_gcn_spirv::{
        compile_full,
        rspirv::{
            dr::{load_words, Operand},
            spirv::Op,
        },
    };
    let (regs, packets, packet) = depth_export_snapshot();
    let base = state::derive(&regs, &packets, packet);
    assert!(depth_export(&base));
    let mut plain = base.clone();
    plain.depth.shader_control = 0;
    plain.io.z_format = 0;
    assert!(!depth_export(&plain));
    // s_mov_b32 s4, 2; loop: s_sub_u32 s4, s4, 1; s_cmp_lg_u32 s4, 0;
    // s_cbranch_scc1 loop. The loop check reads the shared fault word. The
    // exported registers are written before the loop.
    let counted = [0xbe840382, 0x80848104, 0xbf078004, 0xbf85fffd];
    // VS: v_mov_b32 v4..v6, 0; v_mov_b32 v7, 1.0; the loop;
    // exp pos0 v4, v5, v6, v7 done; s_endpgm.
    let vs_moves = [0x7e080280, 0x7e0a0280, 0x7e0c0280, 0x7e0e02f2];
    let vs_tail = [0xf80008cf, 0x07060504, 0xbf810000];
    // PS: v_mov_b32 v0, 0.5; v1, 1.0; v2, 0; v3, 1.0; the loop;
    // [exp mrtz v0, off, off, off vm]; exp mrt0 v0, v1, v2, v3 done vm;
    // s_endpgm.
    let ps_moves = [0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2];
    let z = [0xf8001081, 0];
    let ps_tail = [0xf800180f, 0x03020100, 0xbf810000];
    let vs = [&vs_moves[..], &counted, &vs_tail].concat();
    let constants = |d: &DrawState, stage: Stage, code: &[u32]| {
        let program = Program::build(code, Kind::Shader).unwrap();
        let shader = d.shader(stage).unwrap().clone();
        let mut abi = shader_abi(shader, d.launch(stage).unwrap(), d);
        let words = compile_full(&program, &BTreeMap::new(), &mut abi, &Default::default())
            .unwrap_or_else(|e| panic!("{stage:?}: {e:?}"));
        load_words(&words)
            .unwrap()
            .types_global_values
            .iter()
            .filter(|i| i.class.opcode == Op::Constant)
            .filter_map(|i| match i.operands.first() {
                Some(Operand::LiteralBit32(v)) => Some(*v),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let refusing = !(REFUSALS | DIAGNOSTICS);
    let historical = !((REFUSALS & !NONFINITE_DEPTH_EXPORT) | DIAGNOSTICS);
    for (stage, code) in [
        (Stage::Vs, vs.clone()),
        (Stage::Ps, [&ps_moves[..], &counted, &z, &ps_tail].concat()),
    ] {
        let found = constants(&base, stage, &code);
        assert!(found.contains(&refusing), "{stage:?}: depth-export mask");
        assert!(!found.contains(&historical), "{stage:?}: fatal bit 26");
    }
    for (stage, code) in [
        (Stage::Vs, vs.clone()),
        (Stage::Ps, [&ps_moves[..], &counted, &ps_tail].concat()),
    ] {
        let found = constants(&plain, stage, &code);
        assert!(found.contains(&historical), "{stage:?}: historical mask");
        assert!(!found.contains(&refusing), "{stage:?}");
    }
}
