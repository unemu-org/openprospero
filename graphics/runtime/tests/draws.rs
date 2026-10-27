// SPDX-License-Identifier: BSD-2-Clause
#[path = "support/draw_fixture.rs"]
mod fixture;
use opgpu_runtime::{clock::Clock, Event, Log, PageImages, Runtime, Sink};
struct Time;
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000
    }
}
#[derive(Default)]
struct Output {
    events: Vec<Event>,
    actions: Vec<&'static str>,
}
impl Sink for Output {
    fn event(&mut self, e: Event) {
        self.events.push(e);
    }
    fn log(&mut self, l: Log) {
        self.actions.push(l.action);
    }
}
#[test]
fn no_draw_still_preserves_target() {
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    let mut out = Output::default();
    let s = fixture::fixture()
        .replay(&mut r, &mut p, &mut Time, &mut out)
        .unwrap();
    assert_eq!(s[0].skipped_draws, 1);
    assert_eq!(s[0].executed_draws, 0);
    let mut pixels = vec![0; 16384];
    r.mappings
        .read(&p, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert!(pixels.iter().all(|v| *v == 17));
}

#[test]
fn captured_raster_values_and_centered_single_sample_pass_production_gate() {
    use opgpu_drawstate::{
        regs::reg,
        state::{DrawKind, DrawPacket, PacketState},
    };
    let mut r = Runtime::default();
    fixture::fixture()
        .replay(
            &mut r,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
    let mut regs = r.state(2).unwrap().regs.clone();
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
    for su in [4, 0x240, 0x241, 0x242, 0x244, 0x248] {
        regs.write(reg::PA_SU_SC_MODE_CNTL, [su]).unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
            None
        );
    }
    regs.write(reg::PA_SC_MODE_CNTL_0, [15]).unwrap();
    regs.write(reg::PA_SC_VPORT_SCISSOR_0_TL, [0]).unwrap();
    regs.write(reg::PA_SC_VPORT_SCISSOR_0_BR, [64 | (64 << 16)])
        .unwrap();
    for reg in [0xa2fe, 0xa302, 0xa306, 0xa30a] {
        regs.write(reg, [0]).unwrap();
    }
    for reg in [0xa30e, 0xa30f] {
        regs.write(reg, [0x10001]).unwrap();
    }
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
        None
    );
    regs.write(0xa2fe, [1]).unwrap();
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
        Some("skipped_PA_SC_AA_SAMPLE_LOCS_single_sample")
    );
    regs.write(0xa2fe, [0]).unwrap();
    regs.write(0xa30f, [1]).unwrap();
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
        Some("skipped_PA_SC_AA_MASK_single_sample")
    );
}

#[test]
fn vertex_conversion_and_colour_rounding_have_named_state_refusals() {
    use opgpu_drawstate::regs::reg;
    for (value, reason) in [
        (0x2c, "skipped_PA_SU_VTX_CNTL_PIX_CENTER"),
        (0x29, "skipped_PA_SU_VTX_CNTL_ROUND_MODE"),
        (0x2b, "skipped_PA_SU_VTX_CNTL_ROUND_MODE"),
        (0x2f, "skipped_PA_SU_VTX_CNTL_ROUND_MODE"),
        (0x6d, "skipped_PA_SU_VTX_CNTL_bits"),
    ]
    .into_iter()
    .chain(
        (0..8)
            .filter(|&quant| quant != 5)
            .map(|quant| (5 | (quant << 3), "skipped_PA_SU_VTX_CNTL_QUANT_MODE")),
    ) {
        let mut dump = fixture::fixture();
        edit_register(&mut dump, 0xa2f9, value);
        assert_refusal_preserves_pixels_and_eop(dump, reason);
    }
    let mut dump = fixture::fixture();
    edit_register(&mut dump, reg::CB_COLOR0_INFO, 0x8828 | (1 << 18));
    assert_refusal_preserves_pixels_and_eop(dump, "skipped_CB_COLOR0_INFO_ROUND_MODE");

    // Remove only PA_SU_VTX_CNTL from the otherwise complete shadow. An
    // unwritten register must not inherit the admitted synthetic/captured value.
    use opgpu_drawstate::state::{DrawKind, DrawPacket, PacketState};
    use opgpu_pm4::{ShadowRegs, Window};
    let mut runtime = Runtime::default();
    fixture::fixture()
        .replay(
            &mut runtime,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
    let mut regs = ShadowRegs::new();
    for window in Window::ALL {
        for (r, v) in runtime.state(2).unwrap().regs.iter(window) {
            if r != 0xa2f9 {
                regs.write(r, [v]).unwrap();
            }
        }
    }
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(
            &regs,
            &PacketState {
                num_instances: Some(1),
                ..Default::default()
            },
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false
            },
        ),
        Some("skipped_PA_SU_VTX_CNTL_missing")
    );
}

/// A horizontal top edge at guest window Y=10.25, well away from ties. At
/// PIX_CENTER=1 row 10's sample at Y=10.5 is inside; at PIX_CENTER=0 GCN
/// moves that edge to Y=10.75 and row 10 would be outside. The latter is an
/// explicit refusal until its raster contract is implemented.
fn fractional_edge_fixture() -> opgpu_runtime::dump::Dump {
    let mut dump = fixture::fixture();
    let positions: [f32; 12] = [
        -1.,
        (32. - 10.25) / 32.,
        0.,
        1.,
        1.,
        (32. - 10.25) / 32.,
        0.,
        1.,
        -1.,
        -1.,
        0.,
        1.,
    ];
    for (i, v) in positions.into_iter().enumerate() {
        page_mut(&mut dump, 0)[512 + i * 4..516 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    dump
}

fn execute_synthetic_pixels(dump: opgpu_runtime::dump::Dump) -> Vec<u8> {
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 1);
    assert_eq!(summaries[0].skipped_draws, 0);
    assert_label_and_interrupt(&out);
    let d = captured_state(&runtime);
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &d.targets[0],
    )
    .unwrap();
    let mut tiled = vec![0; surface.bytes as usize];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut tiled)
        .unwrap();
    let mut pixels = vec![0; 64 * 64 * 4];
    surface.levels[0]
        .layout
        .detile(&tiled, 64, 64, 1, &mut pixels)
        .unwrap();
    pixels
}

#[test]
#[ignore = "requires headless Vulkan; Y=10.25 coverage and PIX_CENTER=0 refusal"]
fn fractional_y_edge_checks_both_pixel_centers() {
    for pix_center in [0, 1] {
        let mut dump = fractional_edge_fixture();
        edit_register(&mut dump, 0xa2f9, 0x2c | pix_center);
        if pix_center == 0 {
            assert_refusal_preserves_pixels_and_eop(dump, "skipped_PA_SU_VTX_CNTL_PIX_CENTER");
        } else {
            let pixels = execute_synthetic_pixels(dump);
            for y in 0..20 {
                // X=4.5 stays far from the diagonal/right edge in these rows.
                assert_eq!(
                    &pixels[(y * 64 + 4) * 4..(y * 64 + 5) * 4],
                    if y < 10 {
                        &[17; 4]
                    } else {
                        &[0, 255, 128, 255]
                    },
                    "PIX_CENTER={pix_center} y={y}"
                );
            }
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; R=0.5 nearest conversion and ROUND_TRUNCATE refusal"]
fn colour_rounding_checks_both_round_modes() {
    use opgpu_drawstate::regs::reg;
    for round_mode in [0, 1] {
        let mut dump = fixture::fixture();
        edit_register(&mut dump, reg::CB_COLOR0_INFO, 0x8828 | (round_mode << 18));
        if round_mode == 1 {
            assert_refusal_preserves_pixels_and_eop(dump, "skipped_CB_COLOR0_INFO_ROUND_MODE");
        } else {
            let pixels = execute_synthetic_pixels(dump);
            // Authored PS exports R=0.5: nearest UNORM is 128; GFX7
            // ROUND_TRUNCATE would be 127, which we must never publish for it.
            assert_eq!(
                &pixels[(32 * 64 + 4) * 4..(32 * 64 + 5) * 4],
                &[0, 255, 128, 255]
            );
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; tests exact reachable subpage data and protected-word fault"]
fn partial_maps_reach_pixels_and_protected_word_withholds_eop() {
    // The authored V# reads vertices at shader-page +512. Map only the 48
    // vertex bytes plus code, with a hole between them and a separate unrelated
    // write-only partial entry whose backing must never be read by the shader.
    for protected in [false, true] {
        let mut dump = fixture::fixture();
        let opgpu_runtime::dump::Record::Message(submit) = dump.records.pop().unwrap() else {
            panic!("submit")
        };
        let mut r = Runtime::default();
        let mut pages = PageImages::default();
        dump.replay(&mut r, &mut pages, &mut Time, &mut Output::default())
            .unwrap();
        let shader = 0x1_0000_4000;
        r.mappings.unmap(2, shader + 284, 228).unwrap();
        r.mappings.unmap(2, shader + 560, 16384 - 560).unwrap();
        r.mappings
            .map(
                2,
                opgpu_runtime::Map {
                    va: 0x8003,
                    size: 7,
                    attr: opgpu_runtime::GPU_WRITE,
                    backing: 99,
                    backing_offset: 1,
                },
            )
            .unwrap();
        if protected {
            r.mappings
                .attr(2, shader + 512 + 47, 1, opgpu_runtime::GPU_WRITE)
                .unwrap();
        }
        r.draws = Some(Default::default());
        let mut out = Output::default();
        let result =
            opgpu_runtime::dump::execute_message(&mut r, &mut pages, &submit, &mut Time, &mut out);
        let mut target = vec![0; 16384];
        r.mappings
            .read(&pages, 2, fixture::TARGET, &mut target)
            .unwrap();
        if protected {
            assert!(result.is_err());
            assert!(!out
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
            assert!(target.iter().all(|v| *v == 17));
        } else {
            let summary = result.unwrap().unwrap();
            assert_eq!(summary.executed_draws, 1);
            assert_eq!(summary.skipped_draws, 0);
            assert!(target.as_chunks::<4>().0.contains(&[0, 255, 128, 255]));
            assert!(out
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { value: 0x1234, .. })));
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; cull/face coverage with the captured inactive polygon fields"]
fn raster_culling_and_face_select_the_actual_triangle() {
    // Independent signed-area oracle in guest window coordinates. FACE=0
    // selects counterclockwise in the framebuffer convention (Y points down).
    for reversed in [false, true] {
        for y_scale in [-32f32, 32f32] {
            let vertices = if reversed {
                [[-1f32, -1.], [-1., 1.], [1., -1.]]
            } else {
                [[-1f32, -1.], [1., -1.], [-1., 1.]]
            };
            let window = vertices.map(|[x, y]| [32. * x + 32., y_scale * y + 32.]);
            let [a, b, c] = window;
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            // Khronos Vulkan spec, Basic Polygon Rasterization:
            // https://github.khronos.org/Vulkan-Site/spec/latest/chapters/primsrast.html#primsrast-polygons-basic
            // Vulkan's positive-height framebuffer convention gives a
            // counterclockwise front face for negative signed window area.
            let ccw = area < 0.;
            let mut baseline = None;
            for winding_cull in 0..8 {
                let mut dump = fixture::fixture();
                edit_register(
                    &mut dump,
                    opgpu_drawstate::regs::reg::PA_SU_SC_MODE_CNTL,
                    0x240 | winding_cull,
                );
                edit_register(
                    &mut dump,
                    opgpu_drawstate::regs::reg::PA_CL_VPORT_YSCALE,
                    y_scale.to_bits(),
                );
                if reversed {
                    let bytes = page_mut(&mut dump, 0);
                    for i in 0..16 {
                        bytes.swap(528 + i, 544 + i);
                    }
                }
                let front = ccw != (winding_cull & 4 != 0);
                let culled = winding_cull & if front { 1 } else { 2 } != 0;
                let mut r = Runtime::default();
                r.draws = Some(Default::default());
                let mut pages = PageImages::default();
                let mut out = Output::default();
                let summaries = dump
                    .replay(&mut r, &mut pages, &mut Time, &mut out)
                    .unwrap();
                assert_eq!(summaries[0].executed_draws, 1);
                assert_eq!(summaries[0].skipped_draws, 0);
                assert_label_and_interrupt(&out);
                let mut pixels = vec![0; 16384];
                r.mappings
                    .read(&pages, 2, fixture::TARGET, &mut pixels)
                    .unwrap();
                let count = pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| **p != [17; 4])
                    .count();
                if winding_cull == 0 {
                    assert!((1900..2200).contains(&count));
                    baseline = Some(count);
                }
                assert_eq!(
                    count,
                    if culled { 0 } else { baseline.unwrap() },
                    "reversed={reversed} y_scale={y_scale} FACE/cull={winding_cull} area={area}"
                );
            }
        }
    }
}
#[test]
#[ignore = "requires a headless Vulkan device with bufferDeviceAddress and shaderInt64"]
fn direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop() {
    use opgpu_runtime::{
        dump::{self, Record},
        Backing, Fault,
    };
    use std::{cell::RefCell, rc::Rc};
    #[derive(Clone)]
    struct Shared(Rc<RefCell<PageImages>>);
    impl Backing for Shared {
        fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String> {
            self.0.borrow().check(id, offset, len, write)
        }
        fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.borrow().read(id, offset, out)
        }
        fn write(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().write(id, offset, data)
        }
    }
    struct Observer {
        pages: Shared,
        output: Output,
    }
    impl Sink for Observer {
        fn event(&mut self, event: Event) {
            if matches!(event, Event::Label { .. }) {
                let mut pixels = vec![0; 16384];
                self.pages.read(2, 0, &mut pixels).unwrap();
                assert!(
                    pixels.as_chunks::<4>().0.contains(&[0, 255, 128, 255]),
                    "EOP before GPU writeback"
                );
                assert!(pixels.as_chunks::<4>().0.contains(&[17; 4]));
            }
            self.output.event(event);
        }
        fn log(&mut self, log: Log) {
            self.output.log(log);
        }
    }
    let mut r = Runtime::default();
    r.draws = Some(Default::default());
    let mut p = PageImages::default();
    let mut setup = fixture::fixture();
    let Some(Record::Message(command)) = setup.records.pop() else {
        panic!("fixture submit")
    };
    setup
        .replay(&mut r, &mut p, &mut Time, &mut Output::default())
        .unwrap();
    let mut shared = Shared(Rc::new(RefCell::new(p)));
    let mut observer = Observer {
        pages: shared.clone(),
        output: Output::default(),
    };
    let result: Result<_, Fault> =
        dump::execute_message(&mut r, &mut shared, &command, &mut Time, &mut observer);
    let s = [result.unwrap().unwrap()];
    let out = observer.output;
    let p = shared.0.borrow();
    assert_eq!(
        s[0].executed_draws,
        1,
        "{:?}",
        r.draws.as_ref().unwrap().refusals
    );
    assert_eq!(s[0].skipped_draws, 0);
    assert!(matches!(
        out.events.as_slice(),
        [
            Event::Label {
                value: 0x1234,
                int_sel: 2,
                ..
            },
            Event::SubmitComplete { .. }
        ]
    ));
    let mut pixels = vec![0; 16384];
    r.mappings
        .read(&*p, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    let changed = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|v| **v != [17, 17, 17, 17])
        .count();
    assert!((1900..2200).contains(&changed), "changed pixels={changed}");
    assert!(pixels.as_chunks::<4>().0.contains(&[0, 255, 128, 255]));
    assert!(pixels.as_chunks::<4>().0.contains(&[17; 4]));
}

fn validate(words: &[u32], label: &str) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "opgpu-draw-{}-{id}-{label}.spv",
        std::process::id()
    ));
    let bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(&path, bytes).unwrap();
    let result = std::process::Command::new("spirv-val")
        .args(["--target-env", "vulkan1.1"])
        .arg(&path)
        .output()
        .expect("spirv-val is required");
    std::fs::remove_file(path).unwrap();
    assert!(
        result.status.success(),
        "{label}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}
fn compile_frame(dump: opgpu_runtime::dump::Dump) {
    use opgpu_drawstate::state::{derive, DrawKind, DrawPacket, PacketState};
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    dump.replay(&mut r, &mut p, &mut Time, &mut Output::default())
        .unwrap();
    let s = r.state(2).unwrap();
    let d = derive(
        &s.regs,
        &PacketState {
            num_instances: s.instances,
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
        let program = opgpu_runtime::draw::read_program(&r.mappings, &p, 2, shader.addr).unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::program_refusal(&program),
            None
        );
        let images = if program
            .insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
        {
            opgpu_runtime::textures::discover(&r.mappings, &p, 2, shader, &program, &[]).unwrap()
        } else {
            Default::default()
        };
        let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
            shader.clone(),
            d.launch(shader.stage).unwrap(),
            d.io.col_format,
            true,
        )
        .with_io(d.io)
        .with_dx_clip(d.viewport.clip_cntl & (1 << 19) != 0)
        .with_depth_before_shader(d.depth.shader_control & (1 << 12) != 0)
        .with_images(images);
        let mut subs = std::collections::BTreeMap::new();
        for block in &program.blocks {
            if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                let va = shader.user_pointer(target as usize).unwrap();
                subs.insert(
                    va,
                    opgpu_runtime::draw::read_subroutine(&r.mappings, &p, 2, va).unwrap(),
                );
            }
        }
        let words = opgpu_gcn_spirv::compile_full(&program, &subs, &mut abi, &Default::default())
            .unwrap_or_else(|e| panic!("stage={:?}: {e}", shader.stage));
        validate(&words, &format!("{:?}-native", shader.stage));
        let words = opgpu_runtime::spill::register_array(&words).unwrap();
        validate(&words, &format!("{:?}-spill", shader.stage));
    }
}
#[test]
fn native_and_dynamic_array_shaders_validate() {
    compile_frame(fixture::fixture());
}
#[test]
#[ignore = "requires OPGPU_DRAW_FRAME, private capture outside git"]
fn private_compositor_shaders_validate_and_unknown_cp_state_is_refused() {
    let path = std::path::PathBuf::from(
        std::env::var_os("OPGPU_DRAW_FRAME").expect("set OPGPU_DRAW_FRAME"),
    );
    assert!(path.is_absolute());
    let dump = opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap();
    compile_frame(dump.clone());
    // Negative test: deliberately replace production CI state with an absent CP
    // image. Keep this historical test's refusal contract explicit.
    let mut dump = dump;
    let opgpu_runtime::dump::Record::Message(create) = dump.records.remove(0) else {
        panic!("fixture context")
    };
    assert_eq!(&create[6..8], &0x10u16.to_le_bytes());
    let mut r = Runtime::default();
    r.create(2).unwrap();
    r.install_clear_state(2, &[]).unwrap();
    r.draws = Some(Default::default());
    let mut p = PageImages::default();
    let s = dump
        .replay(&mut r, &mut p, &mut Time, &mut Output::default())
        .unwrap();
    assert_eq!(s[0].executed_draws, 0);
    assert_eq!(s[0].skipped_draws, 1);
    assert_eq!(
        r.draws
            .as_ref()
            .unwrap()
            .refusals
            .get("skipped_clear_state_raster"),
        Some(&1)
    );
}

#[test]
fn synthetic_vertex_fetch_matches_authored_positions_on_interpreter() {
    assert_eq!(
        interpret_vertices(fixture::fixture(), true),
        [[-1f32, -1., 0., 1.], [1., -1., 0., 1.], [-1., 1., 0., 1.],].map(|p| p.map(f32::to_bits))
    );
}

#[test]
fn full_entry_exec_never_supplies_undefined_sources_or_survives_narrowing() {
    use opgpu_drawstate::state::{derive, DrawKind, DrawPacket, PacketState, Stage};
    use opgpu_gcn::cfg::{Kind, Program};
    use opgpu_gcn_spirv::{compile, AbiError, CompileError, StateReg};
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    fixture::fixture()
        .replay(&mut r, &mut p, &mut Time, &mut Output::default())
        .unwrap();
    let s = r.state(2).unwrap();
    let d = derive(
        &s.regs,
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
    let shader = d.shader(Stage::Vs).unwrap();
    // v_mov_b32 v0,v4 reads an undefined source, despite full EXEC.
    // s_mov_b64 exec,1 narrows EXEC before v_mov_b32 v4,1, whose inactive
    // lanes would require an undefined old destination.
    for words in [
        &[0x7e000304, 0xbf810000][..],
        &[0xbefe0481, 0x7e080281, 0xbf810000][..],
    ] {
        let program = Program::build(words, Kind::Shader).unwrap();
        let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
            shader.clone(),
            d.launch(Stage::Vs).unwrap(),
            d.io.col_format,
            true,
        );
        assert!(matches!(
            compile(&program, &mut abi),
            Err(CompileError::Abi {
                error: AbiError::Undefined(StateReg::Vgpr(4)),
                ..
            })
        ));
    }
    // Restoring all-one EXEC keeps every emitted invocation active, so this
    // unconditional first write has no old-destination dependency.
    let program = Program::build(&[0xbefe04c1, 0x7e080281, 0xbf810000], Kind::Shader).unwrap();
    let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
        shader.clone(),
        d.launch(Stage::Vs).unwrap(),
        d.io.col_format,
        true,
    );
    assert!(compile(&program, &mut abi).is_ok());
}

fn private_dump() -> opgpu_runtime::dump::Dump {
    let path = std::path::PathBuf::from(
        std::env::var_os("OPGPU_DRAW_FRAME").expect("set OPGPU_DRAW_FRAME"),
    );
    assert!(path.is_absolute());
    opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap()
}
fn captured_state(r: &Runtime) -> opgpu_drawstate::state::DrawState {
    use opgpu_drawstate::state::{derive, DrawKind, DrawPacket, PacketState};
    let s = r.state(2).unwrap();
    derive(
        &s.regs,
        &PacketState {
            num_instances: s.instances,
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
#[test]
#[ignore = "requires OPGPU_DRAW_FRAME private capture; no GPU needed"]
fn private_compositor_ci_state_is_complete_and_admitted() {
    use opgpu_drawstate::state::{DrawKind, DrawPacket, PacketState};
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    private_dump()
        .replay(&mut r, &mut p, &mut Time, &mut Output::default())
        .unwrap();
    let d = captured_state(&r);
    assert!(
        d.is_complete(),
        "missing={:?}, unknown={:?}",
        d.missing,
        d.unknown
    );
    assert_eq!(d.raster.su_sc_mode_cntl, 4);
    assert_eq!(r.state(2).unwrap().regs.get(0xa2f9), Some(0x2d));
    assert_eq!((d.targets[0].info >> 18) & 1, 0);
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(
            &r.state(2).unwrap().regs,
            &PacketState {
                num_instances: Some(1),
                ..Default::default()
            },
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false
            }
        ),
        None
    );
    // Uncovered chip raster config is never widened to zero by production setup.
    assert_eq!(r.state(2).unwrap().regs.get(0xa0d4), None);
}
#[test]
#[ignore = "requires OPGPU_DRAW_FRAME and a headless Vulkan device"]
fn private_compositor_clear_executes_with_ci_state() {
    let dump = private_dump();
    let mut original = Runtime::default();
    let mut original_pages = PageImages::default();
    dump.replay(
        &mut original,
        &mut original_pages,
        &mut Time,
        &mut Output::default(),
    )
    .unwrap();
    let d = captured_state(&original);
    let target = &d.targets[0];
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        target,
    )
    .unwrap();
    let mut before = vec![0; surface.bytes as usize];
    original
        .mappings
        .read(&original_pages, 2, surface.base, &mut before)
        .unwrap();
    let mut r = Runtime::default();
    r.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut r, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries.iter().map(|s| s.executed_draws).sum::<u64>(), 1);
    assert_eq!(summaries.iter().map(|s| s.skipped_draws).sum::<u64>(), 0);
    assert_eq!(summaries.iter().map(|s| s.labels).sum::<u64>(), 6);
    assert!(!out.events.iter().any(|e| matches!(e, Event::Error { .. })));
    // Firmware's first submit has three timestamp labels before the draw and
    // three after it. Only the last requests an interrupt. Successful drawing
    // must not return out of the IB or retire the submit before the last EOP.
    assert_eq!(out.events.len(), 7);
    for (i, &expected_va) in opgpu_runtime::fixture::LABELS.iter().enumerate() {
        assert!(
            matches!(out.events[i], Event::Label { ctx: 2, va, width: 8, int_sel, .. }
            if va == expected_va && int_sel == if i == 5 { 2 } else { 0 })
        );
    }
    assert!(matches!(
        out.events[6],
        Event::SubmitComplete {
            ctx: 2,
            submit_id: 1
        }
    ));
    let mut after = vec![0; surface.bytes as usize];
    r.mappings
        .read(&pages, 2, surface.base, &mut after)
        .unwrap();
    let width = target.pitch_px();
    let height = 1080;
    let mut visible = vec![0; width as usize * height * 4];
    surface.levels[0]
        .layout
        .detile(&after, width, height as u32, 1, &mut visible)
        .unwrap();
    assert!(
        visible.iter().all(|v| *v == 0),
        "captured clear must be transparent black"
    );
    assert_ne!(
        before, after,
        "draw must change the captured #111111 surface"
    );
    // Padding below the viewport must survive LOAD/store and retile.
    let mut padded_before = vec![0; before.len()];
    let mut padded_after = vec![0; after.len()];
    surface.levels[0]
        .layout
        .detile(&before, width, target.height_px(), 1, &mut padded_before)
        .unwrap();
    surface.levels[0]
        .layout
        .detile(&after, width, target.height_px(), 1, &mut padded_after)
        .unwrap();
    assert_eq!(
        &padded_before[width as usize * height * 4..],
        &padded_after[width as usize * height * 4..]
    );
}

#[test]
fn production_context_installs_ci_image_only_on_clear_state() {
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes, Window};
    use opgpu_runtime::{Ib, Map, Submit, GPU_READ};
    let mut r = Runtime::default();
    r.create(1).unwrap();
    r.create(2).unwrap();
    assert_eq!(r.state(1).unwrap().regs.get(0xa081), None);
    let mut pages = PageImages::default();
    pages
        .insert(0, 0, to_bytes(&[pkt3(opcode::CLEAR_STATE, 0, false), 0]))
        .unwrap();
    r.mappings
        .map(
            1,
            Map {
                va: 0x10000,
                size: 8,
                attr: GPU_READ,
                backing: 0,
                backing_offset: 0,
            },
        )
        .unwrap();
    let submit = Submit {
        ctx: 1,
        queue: 0,
        submit_id: 1,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: 0x10000,
            dwords: 2,
            kind: 0,
        }],
    };
    r.submit(&submit, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    let regs = &r.state(1).unwrap().regs;
    assert_eq!(regs.written(Window::Context), 885);
    assert_eq!(regs.get(0xa081), Some(0x80000000));
    assert_eq!(regs.get(0xa205), Some(4));
    assert_eq!(regs.get(0xa208), Some(0x8b47008d));
    assert_eq!(regs.get(0xa0d4), None);
    assert_eq!(r.state(2).unwrap().regs.get(0xa081), None);
    r.install_clear_state(1, &[]).unwrap();
    r.submit(&submit, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    assert_eq!(r.state(1).unwrap().regs.get(0xa081), None);
}

fn page_mut(dump: &mut opgpu_runtime::dump::Dump, id: u32) -> &mut Vec<u8> {
    use opgpu_runtime::dump::Record;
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

fn edit_register(dump: &mut opgpu_runtime::dump::Dump, register: u32, value: u32) {
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    let (op, base) = if register >= 0xa000 {
        (opcode::SET_CONTEXT_REG, 0xa000)
    } else {
        (opcode::SET_SH_REG, 0x2c00)
    };
    let bytes = page_mut(dump, 1);
    let mut words: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    let at = words
        .windows(3)
        .rposition(|w| w[0] == pkt3(op, 1, false) && w[1] == register - base)
        .unwrap();
    words[at + 2] = value;
    *bytes = to_bytes(&words);
}

fn assert_label_and_interrupt(out: &Output) {
    assert!(
        matches!(
            out.events.as_slice(),
            [
                Event::Label {
                    value: 0x1234,
                    int_sel: 2,
                    ..
                },
                Event::SubmitComplete { .. }
            ]
        ),
        "{:?}",
        out.events
    );
}

fn assert_refusal_preserves_pixels_and_eop(dump: opgpu_runtime::dump::Dump, reason: &str) {
    let mut original = Runtime::default();
    let mut before_pages = PageImages::default();
    dump.replay(
        &mut original,
        &mut before_pages,
        &mut Time,
        &mut Output::default(),
    )
    .unwrap();
    let mut before = vec![0; 16384];
    original
        .mappings
        .read(&before_pages, 2, fixture::TARGET, &mut before)
        .unwrap();
    let mut r = Runtime::default();
    r.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut r, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 0);
    assert_eq!(summaries[0].skipped_draws, 1);
    assert_eq!(r.draws.as_ref().unwrap().refusals.get(reason), Some(&1));
    assert_label_and_interrupt(&out);
    let mut after = vec![0; 16384];
    r.mappings
        .read(&pages, 2, fixture::TARGET, &mut after)
        .unwrap();
    assert_eq!(before, after);
}

#[test]
fn empty_draws_and_state_refusals_preserve_labels_without_shader_mappings() {
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{Ib, Map, Submit, GPU_READ, GPU_WRITE};
    // No shader registers or mappings; a shader read would fault at VA zero.
    for (count, instances, initiator, reason) in [
        (0, 1, 2, "skipped_empty_draw"),
        (3, 0, 2, "skipped_empty_draw"),
        (3, 1, 0, "skipped_draw_class"),
        (3, 1, 2, "skipped_clear_state_raster"),
    ] {
        for draws in [false, true] {
            let mut r = Runtime::default();
            r.create(2).unwrap();
            if draws {
                r.draws = Some(Default::default());
            }
            let words = [
                pkt3(opcode::NUM_INSTANCES, 0, false),
                instances,
                pkt3(opcode::SET_UCONFIG_REG, 1, false),
                0x242,
                4,
                pkt3(opcode::DRAW_INDEX_AUTO, 1, false),
                count,
                initiator,
                pkt3(opcode::EVENT_WRITE_EOP, 4, false),
                0x514,
                0x12000,
                (2 << 29) | (2 << 24),
                0x1234,
                0,
            ];
            let mut pages = PageImages::default();
            let mut bytes = vec![0; 16384];
            bytes[..words.len() * 4].copy_from_slice(&to_bytes(&words));
            pages.insert(0, 0, bytes).unwrap();
            r.mappings
                .map(
                    2,
                    Map {
                        va: 0x10000,
                        size: 16384,
                        attr: GPU_READ | GPU_WRITE,
                        backing: 0,
                        backing_offset: 0,
                    },
                )
                .unwrap();
            let mut out = Output::default();
            let summary = r
                .submit(
                    &Submit {
                        ctx: 2,
                        queue: 0,
                        submit_id: 1,
                        flip_token: 0,
                        flags: 0,
                        ibs: vec![Ib {
                            va: 0x10000,
                            dwords: words.len() as u32,
                            kind: 0,
                        }],
                    },
                    &mut pages,
                    &mut Time,
                    &mut out,
                )
                .unwrap();
            assert_eq!(summary.skipped_draws, 1);
            assert_label_and_interrupt(&out);
            let mut label = [0; 8];
            r.mappings.read(&pages, 2, 0x12000, &mut label).unwrap();
            assert_eq!(u64::from_le_bytes(label), 0x1234);
            if draws {
                assert_eq!(r.draws.as_ref().unwrap().refusals.get(reason), Some(&1));
            }
        }
    }
}

#[test]
fn endian_targets_are_refused_with_nonuniform_colour_and_channel_masks() {
    use opgpu_drawstate::regs::reg;
    for endian in 1..=3 {
        for mask in [1, 2, 4, 8, 5, 15] {
            let mut dump = fixture::fixture();
            edit_register(&mut dump, reg::CB_COLOR0_INFO, 0x8828 | endian);
            edit_register(&mut dump, reg::CB_TARGET_MASK, mask);
            edit_register(&mut dump, reg::CB_SHADER_MASK, mask);
            for pixel in page_mut(&mut dump, 2).as_chunks_mut::<4>().0 {
                *pixel = [19, 37, 83, 149];
            }
            assert_refusal_preserves_pixels_and_eop(dump, "skipped_CB_COLOR0_INFO_ENDIAN");
        }
    }
}

fn lane_descriptor_fixture(dynamic: bool, add_tid: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    let mut dump = fixture::fixture();
    let descriptor = [
        0x4200,
        1 | (16 << 16),
        3,
        0x20000000 | (14 << 15) | (7 << 12) | 0xfac | if add_tid { 1 << 23 } else { 0 },
    ];
    // v_mov_b32 v0,0; optionally load V# through s_load_dwordx4;
    // buffer_load_format_xyzw v[4:7],v0,s[4:7] (or s[0:3]),0 idxen.
    let mut vs = vec![0x7e000280];
    if dynamic {
        vs.extend([0xc0820100, 0xbf8c007f]); // s_load_dwordx4 s[4:7],s[0:1],0; wait
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0, 0x4300);
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 1, 1);
        page_mut(&mut dump, 0)[768..784].copy_from_slice(&to_bytes(&descriptor));
    } else {
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 3, descriptor[3]);
    }
    vs.extend([
        0xe00c2000,
        if dynamic { 0x80010400 } else { 0x80000400 },
        0xbf8c0f70,
        0xf80008cf,
        0x07060504,
        0xbf810000,
    ]);
    page_mut(&mut dump, 0)[..vs.len() * 4].copy_from_slice(&to_bytes(&vs));
    dump
}

#[test]
#[ignore = "requires headless Vulkan; runtime ADD_TID checks including loaded descriptors"]
fn add_tid_descriptors_refuse_before_pixels_and_preserve_eop() {
    for dynamic in [false, true] {
        let mut r = Runtime::default();
        r.draws = Some(Default::default());
        let mut out = Output::default();
        let control = lane_descriptor_fixture(dynamic, false)
            .replay(&mut r, &mut PageImages::default(), &mut Time, &mut out)
            .unwrap();
        assert_eq!(control[0].executed_draws, 1);
        assert_eq!(control[0].skipped_draws, 0);
        assert_label_and_interrupt(&out);
        assert_refusal_preserves_pixels_and_eop(
            lane_descriptor_fixture(dynamic, true),
            "skipped_graphics_ADD_TID_ENABLE",
        );
    }
}

#[test]
#[ignore = "requires headless Vulkan; NaN/Inf and reciprocal edge refusal before writeback"]
fn nonfinite_positions_and_reciprocals_refuse_before_pixels_and_preserve_eop() {
    for (component, bits) in [
        (0, f32::NAN.to_bits()),
        (1, f32::INFINITY.to_bits()),
        (2, f32::NEG_INFINITY.to_bits()),
        (3, f32::NAN.to_bits()),
        (3, f32::INFINITY.to_bits()),
        (3, f32::NEG_INFINITY.to_bits()),
        (3, 0),
        (3, (-0f32).to_bits()),
        (3, 1),
        (3, f32::MAX.to_bits()),          // reciprocal underflow/host FTZ
        (3, f32::MIN_POSITIVE.to_bits()), // finite reciprocal, x/w overflows below
    ] {
        let mut dump = fixture::fixture();
        let bytes = page_mut(&mut dump, 0);
        // Only vertex 2 is bad: a single invocation must veto the entire writeback.
        let at = 544 + component * 4;
        bytes[at..at + 4].copy_from_slice(&bits.to_le_bytes());
        if bits == f32::MIN_POSITIVE.to_bits() {
            bytes[544..548].copy_from_slice(&f32::MAX.to_le_bytes());
        }
        assert_refusal_preserves_pixels_and_eop(
            dump,
            "skipped_PA_CL_NANINF_CNTL_nonfinite_position",
        );
    }
}

fn interpret_vertices(dump: opgpu_runtime::dump::Dump, vertex_ids: bool) -> Vec<[u32; 4]> {
    use opgpu_drawstate::state::{derive, DrawKind, DrawPacket, PacketState, Stage};
    use opgpu_gcn::interp::{self, Env, MemFault, Memory, Wave};
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    dump.replay(&mut r, &mut p, &mut Time, &mut Output::default())
        .unwrap();
    let s = r.state(2).unwrap();
    let d = derive(
        &s.regs,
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
    let shader = d.shader(Stage::Vs).unwrap();
    let program = opgpu_runtime::draw::read_program(&r.mappings, &p, 2, shader.addr).unwrap();
    struct M<'a>(&'a opgpu_runtime::Mappings, &'a mut PageImages);
    impl Memory for M<'_> {
        fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
            self.0.read(self.1, 2, va, out).map_err(|_| MemFault)
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
    }
    let mut w = Wave {
        exec: 7,
        mode: 0x1c0,
        ..Default::default()
    };
    w.sgpr[..shader.user_data.len()].copy_from_slice(&shader.user_data);
    for lane in 0..3 {
        w.vgpr[0][lane] = if vertex_ids { lane as u32 } else { 0 };
    }
    let mut subs = std::collections::BTreeMap::new();
    for block in &program.blocks {
        if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
            let va = shader.user_pointer(target as usize).unwrap();
            subs.insert(
                va,
                opgpu_runtime::draw::read_subroutine(&r.mappings, &p, 2, va).unwrap(),
            );
        }
    }
    let mut memory = M(&r.mappings, &mut p);
    let mut env = Env {
        code_va: shader.addr,
        subroutines: &subs,
        memory: &mut memory,
        images: None,
        max_instructions: 100,
        memtime: 0,
    };
    let out = interp::run(&mut w, &program, &mut env).unwrap();
    let position = out
        .exports
        .iter()
        .find(|e| e.target == opgpu_gcn::decode::ExportTarget::Pos(0))
        .unwrap();
    position.data.iter().take(3).copied().collect()
}

#[test]
fn add_tid_real_lanes_differ_from_virtual_zero_on_interpreter() {
    let expected =
        [[-1f32, -1., 0., 1.], [1., -1., 0., 1.], [-1., 1., 0., 1.]].map(|p| p.map(f32::to_bits));
    for dynamic in [false, true] {
        let real_lanes = interpret_vertices(lane_descriptor_fixture(dynamic, true), false);
        let virtual_zero = interpret_vertices(lane_descriptor_fixture(dynamic, false), false);
        assert_eq!(real_lanes, expected, "dynamic={dynamic}");
        assert_eq!(virtual_zero, [expected[0]; 3]);
        assert_ne!(real_lanes, virtual_zero);
        compile_frame(lane_descriptor_fixture(dynamic, true));
    }
}

/// Authored LLVM gfx701 code: VS calls a MAP-backed fetch subroutine; PS
/// executes scalar buffer reads, separate VINTRP P1/P2, a uniform VCC branch
/// and packed FP16 export. Parameters deliberately differ at every corner.
fn rectangle_fixture(
    indexed: bool,
    flat: bool,
    centroid: bool,
    branch_zero: bool,
) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{
        dump::{self, Record},
        Ib, Submit,
    };
    let mut dump = fixture::fixture();
    let shader_va = 0x1_0000_4000u64;
    let vs = [
        0xbe862104, 0xf80008cf, 0x07060504, 0xf800020f, 0x0b0a0908, 0xf800021f, 0x07060504,
        0xbf810000,
    ];
    let fetch = [
        0xe00c2000, 0x80000400, 0xe00c2010, 0x80000800, 0xbf8c0f70, 0xbe802006,
    ];
    let ps = [
        0xbefc0304, 0xc2800100, 0xbf8c007f, 0xc8100400, 0xc8110401, 0xc8140500, 0xc8150501,
        0xc8180600, 0xc8190601, 0xc81c0700, 0xc81d0701, 0xd004006a, 0x00010000, 0xbf860001,
        0x7e080280, 0x5e080b04, 0x5e0c0f06, 0xf8000c0f, 0x00000604, 0xbf810000,
    ];
    let page = page_mut(&mut dump, 0);
    page[..128].fill(0);
    page[..vs.len() * 4].copy_from_slice(&to_bytes(&vs));
    page[128..128 + fetch.len() * 4].copy_from_slice(&to_bytes(&fetch));
    page[256..512].fill(0);
    page[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
    // Counterclockwise strip; alpha=0.5. All W=1 for the analytic oracle.
    for (n, (position, colour)) in [
        ([-1f32, -1., 0., 1.], [1f32, 0., 0., 0.5]),
        ([1., -1., 0., 1.], [0., 1., 0., 0.5]),
        ([-1., 1., 0., 1.], [0., 0., 1., 0.5]),
        ([1., 1., 0., 1.], [1., 1., 1., 0.5]),
    ]
    .into_iter()
    .enumerate()
    {
        let bytes: Vec<_> = position
            .into_iter()
            .chain(colour)
            .flat_map(f32::to_le_bytes)
            .collect();
        page[512 + n * 32..544 + n * 32].copy_from_slice(&bytes);
    }
    page[1024..1028].copy_from_slice(&(if branch_zero { 0f32 } else { 1f32 }).to_le_bytes());
    // First two indices are sentinels. OFFSET_2 starts at element 2, not byte 2.
    let mut indices = vec![99u16, 98, 0, 1, 2, 3];
    // Remaining indices are degenerate triangles, matching the 30-index class.
    indices.resize(32, 3);
    let indices: Vec<_> = indices.into_iter().flat_map(u16::to_le_bytes).collect();
    page[2048..2048 + indices.len()].copy_from_slice(&indices);
    let descriptor = 0x20000000 | (14 << 15) | (7 << 12) | 0xfac;
    let mut extra = Vec::new();
    let mut put = |r: u32, v: u32| {
        let (op, base) = if r >= 0xc000 {
            (opcode::SET_UCONFIG_REG, 0xc000)
        } else if r >= 0xa000 {
            (opcode::SET_CONTEXT_REG, 0xa000)
        } else {
            (opcode::SET_SH_REG, 0x2c00)
        };
        extra.extend([pkt3(op, 1, false), r - base, v]);
    };
    for (r, v) in [
        (reg::VGT_PRIMITIVE_TYPE, 6),
        (reg::SPI_SHADER_PGM_RSRC1_VS, 0x002c0002),
        (reg::SPI_SHADER_PGM_RSRC2_VS, 12),
        (reg::SPI_SHADER_USER_DATA_VS_0, (shader_va + 512) as u32),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 1, 1 | (32 << 16)),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 2, 4),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 3, descriptor),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 4, (shader_va + 128) as u32),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 5, 1),
        (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0001),
        (reg::SPI_SHADER_PGM_RSRC2_PS, 8),
        (reg::SPI_SHADER_USER_DATA_PS_0, (shader_va + 1024) as u32),
        (reg::SPI_SHADER_USER_DATA_PS_0 + 1, 1),
        (reg::SPI_SHADER_USER_DATA_PS_0 + 2, 16),
        (reg::SPI_SHADER_USER_DATA_PS_0 + 3, descriptor),
        (reg::SPI_SHADER_COL_FORMAT, 4),
        (reg::SPI_VS_OUT_CONFIG, 2),
        (reg::SPI_PS_INPUT_ENA, if centroid { 4 } else { 2 }),
        (reg::SPI_PS_INPUT_ADDR, if centroid { 4 } else { 2 }),
        (reg::SPI_PS_IN_CONTROL, 2),
        (reg::SPI_PS_INPUT_CNTL_0, 1),
        (reg::SPI_PS_INPUT_CNTL_0 + 1, if flat { 1 << 10 } else { 0 }),
        (reg::CB_BLEND0_CONTROL, 0x65010504),
        (reg::DB_DEPTH_CONTROL, 0x700794),
    ] {
        put(r, v);
    }
    let Some(Record::Message(message)) = dump.records.pop() else {
        panic!()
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
        panic!()
    };
    let ib = &packets[0];
    let mut words: Vec<_> = page_mut(&mut dump, 1)[..ib.dwords as usize * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let at = words
        .iter()
        .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
        .unwrap();
    let draw = if indexed {
        let va = shader_va + 2048;
        extra.extend([
            pkt3(opcode::INDEX_TYPE, 0, false),
            0,
            pkt3(opcode::INDEX_BASE, 1, false),
            va as u32,
            (va >> 32) as u32,
        ]);
        // Explicit base-vertex and restart state, otherwise absent in AUTO.
        extra.extend([
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::VGT_INDX_OFFSET - 0xa000,
            0,
        ]);
        extra.extend([
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::VGT_MULTI_PRIM_IB_RESET_EN - 0xa000,
            0,
        ]);
        vec![pkt3(opcode::DRAW_INDEX_OFFSET_2, 3, false), 32, 2, 30, 0]
    } else {
        vec![pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 4, 2]
    };
    extra.extend(draw);
    words.splice(at..at + 3, extra);
    let bytes = to_bytes(&words);
    page_mut(&mut dump, 1)[..bytes.len()].copy_from_slice(&bytes);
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
    dump
}

#[test]
fn rectangle_calls_vintrp_uniform_vcc_and_spill_validate() {
    for indexed in [false, true] {
        for flat in [false, true] {
            for centroid in [false, true] {
                compile_frame(rectangle_fixture(indexed, flat, centroid, false));
            }
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; strip/index offset, fetch call, VINTRP and separate-alpha blend"]
fn rectangles_interpolate_blend_and_preserve_eop() {
    let mut reference = None;
    for indexed in [false, true] {
        for centroid in [false, true] {
            let pixels =
                execute_synthetic_pixels(rectangle_fixture(indexed, false, centroid, false));
            if let Some(ref expected) = reference {
                assert_eq!(&pixels, expected);
            } else {
                reference = Some(pixels.clone());
            }
            // At window (8.5,55.5), first strip triangle weights are
            // (47/64, 8.5/64, 8.5/64). Blend over BGRA=17/255, A=17/255.
            let rgba = [47f32 / 64., 8.5 / 64., 8.5 / 64., 0.5];
            let expected = [
                rgba[2] * 0.5 + 17. / 510.,
                rgba[1] * 0.5 + 17. / 510.,
                rgba[0] * 0.5 + 17. / 510.,
                0.5 + 17. / 510.,
            ];
            for (actual, value) in pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4]
                .iter()
                .zip(expected)
            {
                assert!(
                    (f32::from(*actual) - value * 255.).abs() <= 1.,
                    "{actual} != {}",
                    value * 255.
                );
            }
        }
    }
    for zero in [false, true] {
        let pixels = execute_synthetic_pixels(rectangle_fixture(false, true, false, zero));
        let pixel = &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4];
        // Flat first vertex is red. Uniform VCC branch clears R only for zero.
        assert!((i16::from(pixel[0]) - 8).abs() <= 1);
        assert!((i16::from(pixel[1]) - 8).abs() <= 1);
        assert!((i16::from(pixel[2]) - if zero { 8 } else { 136 }).abs() <= 1);
        assert!((i16::from(pixel[3]) - 136).abs() <= 1);
    }
}

#[test]
fn blend_bypass_overrides_enable_and_admits_ignored_blend_controls() {
    use opgpu_drawstate::{
        regs::reg,
        state::{DrawKind, DrawPacket, PacketState},
    };
    let mut runtime = Runtime::default();
    fixture::fixture()
        .replay(
            &mut runtime,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
    let mut target = captured_state(&runtime).targets[0];
    for bypass in [false, true] {
        target.info = 0x8828 | (u32::from(bypass) << 16);
        for enable in [false, true] {
            target.blend = 0x25010504 | (u32::from(enable) << 30);
            assert_eq!(target.blend_enabled(), enable && !bypass);
        }
    }

    let mut regs = runtime.state(2).unwrap().regs.clone();
    regs.write(reg::CB_COLOR0_INFO, [0x18828]).unwrap();
    // An enabled control outside the implemented blend class is irrelevant
    // when BLEND_BYPASS is set, including its constant-factor requirements.
    regs.write(reg::CB_BLEND0_CONTROL, [0x4000000d]).unwrap();
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(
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
        ),
        None
    );
}

#[test]
#[ignore = "requires headless Vulkan; BLEND_BYPASS overrides 0x65010504, with labels preserved"]
fn final_review_blend_bypass_writes_source_rgba_over_opaque_black() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    for bypass in [false, true] {
        let mut dump = fixture::fixture();
        // Authored source RGBA=(1,0,0,0.5), uncompressed MRT0 export.
        let ps = [
            0x7e0002f2, 0x7e020280, 0x7e040280, 0x7e0602f0, 0xf800080f, 0x03020100, 0xbf810000,
        ];
        page_mut(&mut dump, 0)[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
        for pixel in page_mut(&mut dump, 2).as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[0, 0, 0, 255]);
        }
        edit_register(
            &mut dump,
            reg::CB_COLOR0_INFO,
            0x8828 | (u32::from(bypass) << 16),
        );
        edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0x65010504);
        let pixels = execute_synthetic_pixels(dump);
        let expected: [u8; 4] = if bypass {
            [0, 0, 255, 128] // BGRA: direct source, including its alpha.
        } else {
            [0, 0, 128, 255] // Control: source-alpha blend over opaque black.
        };
        for (actual, expected) in pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4]
            .iter()
            .zip(expected)
        {
            assert!((i16::from(*actual) - i16::from(expected)).abs() <= 1);
        }
    }
}

#[test]
fn rectangle_capture_selects_both_classes_and_replays_inherited_state_and_aliases() {
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{
        dump::{self, Record},
        Backing, Ib, Map, Submit, GPU_READ,
    };
    let directory = std::env::temp_dir().join(format!("t5-rect-capture-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let mut capture = opgpu_runtime::capture::Capture::new(directory.clone())
        .unwrap()
        .select_rectangles();
    for indexed in [false, true] {
        let mut runtime = Runtime::default();
        let mut pages = PageImages::default();
        rectangle_fixture(indexed, false, false, false)
            .replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
            .unwrap();
        // A second MAP aliases the shader data. A snapshot must retain backing
        // identity/offset, rather than replacing aliases with independent images.
        runtime
            .mappings
            .map(
                2,
                Map {
                    va: 0x2_0000_0003,
                    size: 13,
                    attr: GPU_READ,
                    backing: 0,
                    backing_offset: 512,
                },
            )
            .unwrap();
        // The selected submit relies entirely on inherited shader/raster state.
        let words = if indexed {
            vec![pkt3(opcode::DRAW_INDEX_OFFSET_2, 3, false), 32, 2, 30, 0]
        } else {
            vec![pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 4, 2]
        };
        pages.write(1, 0, &to_bytes(&words)).unwrap();
        let submit = Submit {
            ctx: 2,
            queue: 0,
            submit_id: 2,
            flip_token: 17,
            flags: 0,
            ibs: vec![Ib {
                va: 0x1_0000_8000,
                dwords: words.len() as u32,
                kind: 0,
            }],
        };
        let message = dump::submit_message(&submit, 5);
        capture.observe(&runtime, &pages, &message).unwrap();
        capture.observe(&runtime, &pages, &message).unwrap(); // first per class only
        let path = directory.join(if indexed {
            "draw-strip-offset2.opgpdump"
        } else {
            "draw-strip-auto.opgpdump"
        });
        let saved = dump::Dump::decode(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved
                .records
                .iter()
                .filter(|r| matches!(r, Record::Page { id: 0, .. }))
                .count(),
            1
        );
        let mut replay = Runtime::default();
        let mut backing = PageImages::default();
        let summaries = saved
            .replay(&mut replay, &mut backing, &mut Time, &mut Output::default())
            .unwrap();
        assert_eq!(summaries.len(), 2); // state seed, then the original submit
        assert_eq!(summaries[0].skipped_draws, 0);
        assert_eq!(summaries[1].skipped_draws, 1);
        assert_eq!(
            replay
                .state(2)
                .unwrap()
                .regs
                .get(opgpu_drawstate::regs::reg::SPI_PS_IN_CONTROL),
            Some(2)
        );
        assert_eq!(replay.state(2).unwrap().instances, Some(1));
        if indexed {
            assert_eq!(
                replay.state(2).unwrap().index_base,
                runtime.state(2).unwrap().index_base
            );
        }
        let mut before = [0; 13];
        let mut after = [0; 13];
        runtime
            .mappings
            .read(&pages, 2, 0x2_0000_0003, &mut before)
            .unwrap();
        replay
            .mappings
            .read(&backing, 2, 0x2_0000_0003, &mut after)
            .unwrap();
        assert_eq!(before, after);
        assert!(replay.mappings.entries(2).unwrap().contains(&Map {
            va: 0x2_0000_0003,
            size: 13,
            attr: GPU_READ,
            backing: 0,
            backing_offset: 512
        }));
    }
    assert!(!directory.join("draw-frame.opgpdump").exists());
    std::fs::remove_dir_all(directory).unwrap();
}

fn p1_p2_fixture(perspective: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = rectangle_fixture(false, false, false, false);
    let ps = [
        0xbefc0304, 0xc8100400, 0x7e0a0304, 0xc8150401, 0x7e0c0280, 0x7e0e02f2, 0x5e080b04,
        0x5e0c0f06, 0xf8000c0f, 0x00000604, 0xbf810000,
    ];
    let page = page_mut(&mut dump, 0);
    page[256..512].fill(0);
    page[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
    if perspective {
        // Keep projected vertex 1 at (1,-1), change homogeneous W to 2.
        for (off, v) in [(544, 2f32), (548, -2f32), (556, 2f32)] {
            page[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    dump
}

#[test]
fn p1_intermediate_result_and_nonunit_w_modules_validate() {
    compile_frame(p1_p2_fixture(false));
    compile_frame(p1_p2_fixture(true));
}

#[test]
#[ignore = "requires headless Vulkan; P1 intermediate, P2 accumulation and nonunit clip W"]
fn vintrp_p1_and_p2_have_distinct_results_and_perspective_weights() {
    for perspective in [false, true] {
        let pixels = execute_synthetic_pixels(p1_p2_fixture(perspective));
        let b1 = 8.5f32 / 64.;
        let b2 = 8.5f32 / 64.;
        let denom = if perspective { 1. - b1 / 2. } else { 1. };
        let i = if perspective { b1 / 2. / denom } else { b1 };
        let j = b2 / denom;
        let pixel = &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4];
        eprintln!("P1/P2 perspective={perspective} pixel=(8,55) actual_BGRA={pixel:?} expected_RG={:?} barycentric=({i},{j})", [(1.-i)*255., (1.-i-j)*255.]);
        for (actual, expected) in [pixel[2], pixel[1]].into_iter().zip([1. - i, 1. - i - j]) {
            assert!((f32::from(actual) - expected * 255.).abs() <= 1.);
        }
        assert!(
            pixel[2] > pixel[1] + 20,
            "P1 was replaced by completed interpolation"
        );
    }
}

#[test]
fn unsupported_rectangle_state_refuses_before_shaders_and_keeps_eop() {
    use opgpu_drawstate::regs::reg;
    for (r, value, reason) in [
        (reg::DB_DEPTH_CONTROL, 0x700796, "skipped_depth_stencil"),
        (
            reg::CB_BLEND0_CONTROL,
            0x65010505,
            "skipped_target_format_or_blend",
        ),
        (reg::SPI_PS_IN_CONTROL, 3, "skipped_missing_draw_state"),
        (
            reg::SPI_PS_INPUT_CNTL_0 + 1,
            32,
            "skipped_SPI_PS_INPUT_CNTL",
        ),
    ] {
        let mut dump = rectangle_fixture(false, false, false, false);
        // The changed register is in the last injected state block.
        let page = page_mut(&mut dump, 1);
        let mut words: Vec<_> = page
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let at = words
            .windows(3)
            .rposition(|w| {
                w[1] == r - 0xa000
                    && w[0] == opgpu_pm4::header::pkt3(opgpu_pm4::opcode::SET_CONTEXT_REG, 1, false)
            })
            .unwrap();
        words[at + 2] = value;
        *page = opgpu_pm4::words::to_bytes(&words);
        assert_refusal_preserves_pixels_and_eop(dump, reason);
    }
}

fn rectangle_capture() -> opgpu_runtime::dump::Dump {
    let path = std::path::PathBuf::from(
        std::env::var_os("OPGPU_RECT_FRAME")
            .expect("set OPGPU_RECT_FRAME to a private rectangle .opgpdump"),
    );
    assert!(path.is_absolute());
    opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap()
}

/// Derive every draw's effective state, retaining packet state across the seed
/// and original submit. Private fixture bytes never appear in test output.
fn rectangle_capture_states(
    dump: &opgpu_runtime::dump::Dump,
) -> (Runtime, PageImages, Vec<opgpu_drawstate::state::DrawState>) {
    let (runtime, pages, snapshots) = rectangle_capture_snapshots(dump);
    let states = snapshots
        .iter()
        .map(|(regs, packets, draw)| opgpu_drawstate::state::derive(regs, packets, *draw))
        .collect();
    (runtime, pages, states)
}

fn rectangle_capture_snapshots(
    dump: &opgpu_runtime::dump::Dump,
) -> (
    Runtime,
    PageImages,
    Vec<(
        opgpu_pm4::ShadowRegs,
        opgpu_drawstate::state::PacketState,
        opgpu_drawstate::state::DrawPacket,
    )>,
) {
    use opgpu_drawstate::state::{DrawPacket, PacketState};
    use opgpu_pm4::{packet::Op, Item, Walker};
    use opgpu_runtime::dump::{Dump, Record};
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let mut states = Vec::new();
    for record in &dump.records {
        if let Record::Message(bytes) = record {
            if let Some(Ok((
                _,
                opgpu_vhost::proto::Message::Submit {
                    ctx, packets: ibs, ..
                },
            ))) = opgpu_vhost::proto::Message::parse(bytes)
            {
                let s = runtime.state(ctx).unwrap();
                let mut regs = s.regs.clone();
                let mut packets = PacketState {
                    num_instances: s.instances,
                    index_base: s.index_base,
                    index_type: s.index_type,
                    index_buffer_size: s.index_buffer_size,
                    ..Default::default()
                };
                for ib in ibs {
                    let mut code = vec![0; ib.dwords as usize * 4];
                    runtime
                        .mappings
                        .read(&pages, ctx, ib.va, &mut code)
                        .unwrap();
                    for item in Walker::new(&code, ib.va) {
                        regs.apply(&item).unwrap();
                        if let Item::Type3 { header, ref op, .. } = item {
                            match op {
                                Op::NumInstances { count } => packets.num_instances = Some(*count),
                                Op::IndexType { value } => packets.index_type = Some(*value),
                                Op::IndexBase { addr } => packets.index_base = Some(*addr),
                                Op::IndexBufferSize { count } => {
                                    packets.index_buffer_size = Some(*count)
                                }
                                Op::Jump(_) => {
                                    panic!("rectangle capture contains an unsupported nested IB")
                                }
                                _ => (),
                            }
                            if let Some(draw) = DrawPacket::from_op(header, op) {
                                states.push((regs.clone(), packets, draw));
                            }
                        }
                    }
                }
            }
        }
        Dump {
            records: vec![record.clone()],
        }
        .replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    }
    (runtime, pages, states)
}

#[test]
#[ignore = "requires OPGPU_RECT_FRAME; CPU compilation of the actual captured buffer-only rectangles"]
fn private_rectangle_shaders_validate_without_gpu() {
    use opgpu_drawstate::state::Stage;
    use opgpu_gcn::cfg::Terminator;
    let (runtime, pages, states) = rectangle_capture_states(&rectangle_capture());
    let mut found = std::collections::BTreeSet::new();
    for d in states.iter().filter(|d| d.primitive_type == 6) {
        let mut programs = Vec::new();
        let mut subroutines = Vec::new();
        let mut images = false;
        for shader in &d.shaders {
            let program =
                opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, shader.addr)
                    .unwrap();
            images |= program
                .insts
                .iter()
                .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg);
            let mut subs = std::collections::BTreeMap::new();
            for b in &program.blocks {
                if let Terminator::Call { target, .. } = b.term {
                    let va = shader.user_pointer(target as usize).unwrap();
                    subs.insert(
                        va,
                        opgpu_runtime::draw::read_subroutine(&runtime.mappings, &pages, 2, va)
                            .unwrap(),
                    );
                }
            }
            programs.push(program);
            subroutines.push(subs);
        }
        if images {
            continue;
        }
        let ps_len =
            programs[d.shaders.iter().position(|s| s.stage == Stage::Ps).unwrap()].extent();
        found.insert(ps_len);
        for ((shader, program), subs) in d.shaders.iter().zip(&programs).zip(&subroutines) {
            let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
                shader.clone(),
                d.launch(shader.stage).unwrap(),
                d.io.col_format,
                true,
            )
            .with_io(d.io)
            .with_dx_clip(d.viewport.clip_cntl & (1 << 19) != 0);
            let words = opgpu_gcn_spirv::compile_full(program, subs, &mut abi, &Default::default())
                .unwrap_or_else(|e| panic!("captured {:?}, PS length {ps_len}: {e}", shader.stage));
            validate(&words, "captured-rectangle-native");
            validate(
                &opgpu_runtime::spill::register_array(&words).unwrap(),
                "captured-rectangle-spill",
            );
        }
    }
    assert!(
        !found.is_empty(),
        "capture has no buffer-only strip shaders"
    );
    eprintln!("captured buffer-only rectangle PS dword extents: {found:?}");
}

#[test]
#[ignore = "requires OPGPU_RECT_FRAME and headless Vulkan; captured buffer-only rectangle nonuniform pixel replay"]
fn private_rectangle_headless_replay_changes_nonuniform_pixels() {
    let dump = rectangle_capture();
    let (baseline, baseline_pages, states) = rectangle_capture_states(&dump);
    let target = &states
        .iter()
        .find(|d| d.primitive_type == 6 && !d.targets.is_empty())
        .expect("capture contains only CB-disabled setup strips; capture a drawable strip submit")
        .targets[0];
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        target,
    )
    .unwrap();
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    assert!(summaries.len() >= 2);
    let engine = runtime.draws.as_ref().unwrap();
    assert!(
        engine
            .executed_by_packet
            .iter()
            .any(|((_, _, prim, count, _), n)| *prim == 6 && matches!(*count, 4 | 30) && *n != 0),
        "{:?}",
        engine.refusals
    );
    for reason in [
        "skipped_draw_class",
        "skipped_shader_mirror_budget",
        "skipped_shader_compile",
        "skipped_graphics_io",
        "skipped_target_format_or_blend",
        "skipped_depth_stencil",
    ] {
        assert_eq!(
            engine.refusals.get(reason),
            None,
            "{reason}: {:?}",
            engine.shader_refusals
        );
    }
    let level = &surface.levels[0];
    let read = |r: &Runtime, p: &PageImages| {
        let mut tiled = vec![0; surface.bytes as usize];
        r.mappings.read(p, 2, surface.base, &mut tiled).unwrap();
        let mut pixels = vec![0; level.pitch as usize * level.height as usize * 4];
        level
            .layout
            .detile(&tiled, level.pitch, level.height, 1, &mut pixels)
            .unwrap();
        // Only the visible viewport: exclude padding and independent channels
        // within a single uniform pixel from the nonuniformity test.
        let height = states[0].viewport.rect().3.abs() as usize;
        pixels.truncate(level.pitch as usize * height * 4);
        pixels
    };
    let before = read(&baseline, &baseline_pages);
    let pixels = read(&runtime, &pages);
    let distinct: std::collections::BTreeSet<_> =
        pixels.as_chunks::<4>().0.iter().copied().collect();
    let changed = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(before.as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count();
    assert!(distinct.len() > 1, "uniform frame after rectangle replay");
    assert!(
        changed > 0,
        "executed rectangles did not change the captured baseline"
    );
    let hash = pixels.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    eprintln!(
        "rectangle replay: draws={} distinct_rgba={} changed_pixels={changed} fnv1a64={hash:016x}",
        engine.executed,
        distinct.len()
    );
    assert!(matches!(
        output.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
}

#[test]
fn rectangle_fetch_call_matches_authored_positions_on_interpreter() {
    assert_eq!(
        interpret_vertices(rectangle_fixture(false, false, false, false), true),
        [[-1f32, -1., 0., 1.], [1., -1., 0., 1.], [-1., 1., 0., 1.]].map(|p| p.map(f32::to_bits))
    );
}

#[test]
fn vintrp_p2_still_refuses_an_undefined_accumulator() {
    use opgpu_drawstate::state::Stage;
    use opgpu_gcn::cfg::{Kind, Program};
    use opgpu_gcn_spirv::{compile, AbiError, CompileError, StateReg};
    let mut runtime = Runtime::default();
    rectangle_fixture(false, false, false, false)
        .replay(
            &mut runtime,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
    let d = captured_state(&runtime);
    let shader = d.shader(Stage::Ps).unwrap();
    let program = Program::build(&[0xbefc0304, 0xc8110400, 0xbf810000], Kind::Shader).unwrap();
    let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
        shader.clone(),
        d.launch(Stage::Ps).unwrap(),
        d.io.col_format,
        true,
    )
    .with_io(d.io);
    assert!(matches!(
        compile(&program, &mut abi),
        Err(CompileError::Abi {
            error: AbiError::Undefined(StateReg::Vgpr(4)),
            ..
        })
    ));
}

#[test]
#[ignore = "requires headless Vulkan; flat last vertex and linear centre/centroid with nonunit W"]
fn rectangle_flat_last_and_linear_inputs_follow_state() {
    use opgpu_drawstate::regs::reg;
    let mut dump = rectangle_fixture(false, true, false, false);
    edit_register(&mut dump, reg::PA_SU_SC_MODE_CNTL, 1 << 19);
    let pixels = execute_synthetic_pixels(dump);
    eprintln!(
        "flat-last pixel=(8,55) actual_BGRA={:?} expected_BGRA=[136,8,8,136]",
        &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4]
    );
    for (actual, expected) in pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4]
        .iter()
        .zip([136i16, 8, 8, 136])
    {
        assert!((i16::from(*actual) - expected).abs() <= 1);
    }
    let mut reference = None;
    for mask in [32, 64] {
        let mut dump = p1_p2_fixture(true);
        edit_register(&mut dump, reg::SPI_PS_INPUT_ENA, mask);
        edit_register(&mut dump, reg::SPI_PS_INPUT_ADDR, mask);
        let pixels = execute_synthetic_pixels(dump);
        let pixel = &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4];
        eprintln!(
            "linear input_mask={mask} pixel=(8,55) actual_BGRA={pixel:?} expected_RG={:?}",
            [(1. - 8.5f32 / 64.) * 255., (1. - 17f32 / 64.) * 255.]
        );
        if let Some(ref expected) = reference {
            assert_eq!(&pixels, expected);
        } else {
            reference = Some(pixels.clone());
        }
        for (actual, expected) in [pixel[2], pixel[1]]
            .into_iter()
            .zip([1. - 8.5f32 / 64., 1. - 17f32 / 64.])
        {
            assert!((f32::from(actual) - expected * 255.).abs() <= 1.);
        }
    }
}

fn edit_fixture_ib(dump: &mut opgpu_runtime::dump::Dump, edit: impl FnOnce(&mut Vec<u32>)) {
    use opgpu_runtime::{
        dump::{self, Record},
        Ib, Submit,
    };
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

#[test]
#[ignore = "requires headless Vulkan; resident LOAD once, per-draw rollback, incremental mirrors and EOP publication"]
fn resident_draws_preserve_blend_refusal_fault_and_eop_boundaries() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    for mode in [0, 1, 2] {
        let mut dump = rectangle_fixture(false, false, false, false);
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            let mut extra = words[at..at + 3].to_vec();
            if mode == 1 {
                let descriptor = 0x20000000 | (14 << 15) | (7 << 12) | 0xfac | (1 << 23);
                extra.extend([
                    pkt3(opcode::SET_SH_REG, 1, false),
                    reg::SPI_SHADER_USER_DATA_VS_0 + 3 - 0x2c00,
                    descriptor,
                ]);
            } else if mode == 2 {
                extra.extend([
                    pkt3(opcode::SET_SH_REG, 1, false),
                    reg::SPI_SHADER_USER_DATA_VS_0 - 0x2c00,
                    0xdead0000,
                ]);
            }
            extra.extend_from_slice(&words[at..at + 3]);
            words.splice(at..at + 3, extra);
        });
        let mut runtime = Runtime::default();
        runtime.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let result = dump.replay(&mut runtime, &mut pages, &mut Time, &mut out);
        let engine = runtime.draws.as_ref().unwrap();
        assert_eq!(engine.target_loads, 1);
        if mode == 2 {
            assert!(result.is_err());
            assert_eq!(engine.target_readbacks, 1);
            assert!(!out
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
            let mut target = vec![0; 16384];
            runtime
                .mappings
                .read(&pages, 2, fixture::TARGET, &mut target)
                .unwrap();
            assert!(
                target.iter().any(|b| *b != 17),
                "completed first draw lost on later fault"
            );
        } else {
            let summaries = result.unwrap();
            assert_eq!(summaries[0].executed_draws, if mode == 0 { 2 } else { 1 });
            assert_eq!(engine.target_readbacks, 1);
            assert_label_and_interrupt(&out);
            assert!(
                engine.mirror_uploaded_bytes < 400000,
                "unchanged MAPs uploaded in full twice: {}",
                engine.mirror_uploaded_bytes
            );
        }
        let d = captured_state(&runtime);
        let surface = opgpu_surface::resolve::color_target(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &d.targets[0],
        )
        .unwrap();
        let mut tiled = vec![0; surface.bytes as usize];
        runtime
            .mappings
            .read(&pages, 2, surface.base, &mut tiled)
            .unwrap();
        let mut pixels = vec![0; 16384];
        surface.levels[0]
            .layout
            .detile(&tiled, 64, 64, 1, &mut pixels)
            .unwrap();
        let expected = if mode == 0 {
            [30i16, 30, 145, 196]
        } else {
            [25, 25, 102, 136]
        };
        for (actual, expected) in pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4]
            .iter()
            .zip(expected)
        {
            assert!(
                (i16::from(*actual) - expected).abs() <= 1,
                "mode={mode} {actual} != {expected}"
            );
        }
    }
}

#[test]
#[ignore = "requires OPGPU_RECT_FRAME; packet/state audit with no GPU"]
fn private_rectangle_capture_audits_classes_and_targets() {
    let capture = rectangle_capture();
    let (runtime, pages, states) = rectangle_capture_states(&capture);
    for record in &capture.records {
        let opgpu_runtime::dump::Record::Message(bytes) = record else {
            continue;
        };
        if let Some(Ok((
            _,
            opgpu_vhost::proto::Message::Submit {
                ctx,
                submit_id,
                packets,
                ..
            },
        ))) = opgpu_vhost::proto::Message::parse(bytes)
        {
            for (index, ib) in packets.iter().enumerate() {
                let mut body = vec![0; ib.dwords as usize * 4];
                runtime
                    .mappings
                    .read(&pages, ctx, ib.va, &mut body)
                    .unwrap();
                let hash = body.iter().fold(0xcbf29ce484222325u64, |h, b| {
                    (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
                });
                eprintln!("captured IB ctx={ctx} submit={submit_id} ib={index} va={:#x} dwords={} fnv1a64={hash:016x}", ib.va, ib.dwords);
            }
        }
    }
    let mut classes = std::collections::BTreeMap::new();
    for d in states {
        let kind = match d.draw.kind {
            opgpu_drawstate::state::DrawKind::Auto => "auto",
            opgpu_drawstate::state::DrawKind::IndexOffset2 { .. } => "offset2",
            _ => "other",
        };
        *classes
            .entry((
                kind,
                d.primitive_type,
                d.draw.count,
                d.targets.len(),
                d.viewport.clip_cntl,
            ))
            .or_insert(0usize) += 1;
    }
    assert!(!classes.is_empty());
    eprintln!("captured draw classes (kind, primitive, count, targets, clip): {classes:?}");
}

fn resident_feedback_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    let mut dump = rectangle_fixture(false, false, false, false);
    let shader_va = 0x1_0000_4000u64;
    // Authored with LLVM gfx701: dynamically fetch a V# from a table, read its
    // scalar buffer, then export cyan. The target pointer is deliberately not
    // in USER_DATA, so only the GPU alias guard can detect this dependency.
    let ps = [
        0xc0800100, 0xc2820100, 0xbf8c007f, 0x7e000280, 0x7e0202f2, 0x7e0402f2, 0x7e0602f2,
        0xf800080f, 0x03020100, 0xbf810000,
    ];
    let page = page_mut(&mut dump, 0);
    page[2048..2048 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
    let descriptor = [
        fixture::TARGET as u32,
        (fixture::TARGET >> 32) as u32,
        16,
        0x20000000 | (14 << 15) | (7 << 12) | 0xfac,
    ];
    page[1536..1552].copy_from_slice(&to_bytes(&descriptor));
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut extra = draw.clone();
        for (r, value) in [
            (reg::SPI_SHADER_PGM_LO_PS, ((shader_va + 2048) >> 8) as u32),
            (reg::SPI_SHADER_PGM_RSRC2_PS, 4),
            (reg::SPI_SHADER_USER_DATA_PS_0, (shader_va + 1536) as u32),
            (reg::SPI_SHADER_USER_DATA_PS_0 + 1, 1),
        ] {
            extra.extend([pkt3(opcode::SET_SH_REG, 1, false), r - 0x2c00, value]);
        }
        extra.extend([
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::SPI_SHADER_COL_FORMAT - 0xa000,
            9,
        ]);
        extra.extend(draw);
        words.splice(at..at + 3, extra);
    });
    dump
}

#[test]
fn resident_feedback_guard_native_and_spill_validate() {
    compile_frame(resident_feedback_fixture());
}

#[test]
fn dx_clip_state_and_modules_validate() {
    let mut dump = fixture::fixture();
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::PA_CL_CLIP_CNTL,
        1 << 19,
    );
    let mut runtime = Runtime::default();
    dump.replay(
        &mut runtime,
        &mut PageImages::default(),
        &mut Time,
        &mut Output::default(),
    )
    .unwrap();
    let s = runtime.state(2).unwrap();
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(
            &s.regs,
            &opgpu_drawstate::state::PacketState {
                num_instances: Some(1),
                ..Default::default()
            },
            opgpu_drawstate::state::DrawPacket {
                kind: opgpu_drawstate::state::DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            }
        ),
        None
    );
    compile_frame(dump);
}

#[test]
#[ignore = "requires headless Vulkan; PA_CL_CLIP_CNTL.DX_CLIP_SPACE_DEF selects 0..W rather than -W..W"]
fn dx_clip_space_selects_the_real_homogeneous_depth_volume() {
    for dx_clip in [false, true] {
        let mut dump = fixture::fixture();
        edit_register(
            &mut dump,
            opgpu_drawstate::regs::reg::PA_CL_CLIP_CNTL,
            if dx_clip { 1 << 19 } else { 0 },
        );
        for offset in [520, 536, 552] {
            page_mut(&mut dump, 0)[offset..offset + 4].copy_from_slice(&(-0.5f32).to_le_bytes());
        }
        let pixels = execute_synthetic_pixels(dump);
        if dx_clip {
            assert!(pixels.iter().all(|b| *b == 17));
        } else {
            assert!(pixels.as_chunks::<4>().0.contains(&[0, 255, 128, 255]));
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; dynamically addressed target alias forces publication and exactly one retry"]
fn resident_feedback_is_retried_before_consuming_stale_target_bytes() {
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut output = Output::default();
    resident_feedback_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    let engine = runtime.draws.as_ref().unwrap();
    assert_eq!(engine.executed, 2);
    assert_eq!(engine.feedback_retries, 1);
    assert_eq!(engine.target_loads, 2);
    assert_eq!(engine.target_readbacks, 2);
    assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
    assert_label_and_interrupt(&output);
}

#[test]
#[ignore = "requires headless Vulkan; EOP publishes pixels and subsequent CPU vertex writes invalidate mirror pages"]
fn resident_mid_submit_eop_observes_cpu_vertex_writes() {
    use opgpu_runtime::{dump::Record, Backing};
    use std::{cell::RefCell, rc::Rc};
    #[derive(Clone)]
    struct Shared(Rc<RefCell<PageImages>>);
    impl Backing for Shared {
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.0.borrow().check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.borrow().read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().write(id, off, data)
        }
    }
    struct Observer {
        backing: Shared,
        labels: usize,
    }
    impl Sink for Observer {
        fn event(&mut self, event: Event) {
            if matches!(event, Event::Label { .. }) {
                let mut target = vec![0; 16384];
                self.backing.read(2, 0, &mut target).unwrap();
                if self.labels == 0 {
                    assert!(target.iter().any(|b| *b != 17), "EOP before writeback");
                    let green: Vec<_> = [0f32, 1., 0., 1.]
                        .into_iter()
                        .flat_map(f32::to_le_bytes)
                        .collect();
                    for vertex in 0..4 {
                        self.backing.write(0, 528 + vertex * 32, &green).unwrap();
                    }
                } else {
                    assert!(
                        target.as_chunks::<4>().0.contains(&[0, 255, 0, 255]),
                        "stale vertex mirror after EOP"
                    );
                }
                self.labels += 1;
            }
        }
        fn log(&mut self, _: Log) {}
    }
    let mut dump = rectangle_fixture(false, false, false, false);
    edit_fixture_ib(&mut dump, |words| {
        use opgpu_pm4::{header::pkt3, opcode};
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw_and_eop = words[at..].to_vec();
        words.extend(draw_and_eop);
    });
    let Some(Record::Message(command)) = dump.records.pop() else {
        panic!("submit")
    };
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    runtime.draws = Some(Default::default());
    let mut backing = Shared(Rc::new(RefCell::new(pages)));
    let mut observer = Observer {
        backing: backing.clone(),
        labels: 0,
    };
    opgpu_runtime::dump::execute_message(
        &mut runtime,
        &mut backing,
        &command,
        &mut Time,
        &mut observer,
    )
    .unwrap();
    assert_eq!(observer.labels, 2);
    let engine = runtime.draws.as_ref().unwrap();
    assert_eq!(engine.executed, 2);
    assert_eq!(engine.target_loads, 2);
    assert_eq!(engine.target_readbacks, 2);
    assert!(engine.refusals.is_empty());
}

// A zero page above every other MAP becomes launch/status storage when
// unmapped. PS user SGPR2 poisons byte 88 of that former page with 0x11223344.
fn cached_heap_tail_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{dump::Record, Map, GPU_READ};
    let mut dump = fixture::fixture();
    // s_load_dword s2,s[0:1],0; wait; cmp != 0; select float 1/0;
    // export red for a nonzero word, otherwise opaque black.
    let ps = [
        0xc0010100, 0xbf8c007f, 0xbf078002, 0x850280f2, 0x7e000202, 0x7e020280, 0x7e040280,
        0x7e0602f2, 0xf800080f, 0x03020100, 0xbf810000,
    ];
    page_mut(&mut dump, 0)[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
    edit_register(&mut dump, reg::SPI_SHADER_PGM_RSRC2_PS, 6);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        words.splice(
            at..at,
            [
                pkt3(opcode::SET_SH_REG, 3, false),
                reg::SPI_SHADER_USER_DATA_PS_0 - 0x2c00,
                0x30058,
                1,
                0x11223344,
            ],
        );
    });
    let submit = dump.records.pop().unwrap();
    dump.records
        .push(Record::Message(opgpu_runtime::dump::map_message(
            2,
            &Map {
                va: 0x1_0003_0000,
                size: 16384,
                attr: GPU_READ,
                backing: 3,
                backing_offset: 0,
            },
            4,
        )));
    dump.records.push(Record::Page {
        id: 3,
        offset: 0,
        bytes: vec![0; 16384],
    });
    dump.records.push(submit);
    dump
}

#[test]
fn cached_heap_tail_shaders_validate_without_gpu() {
    let dump = cached_heap_tail_fixture();
    let mut runtime = Runtime::default();
    dump.replay(
        &mut runtime,
        &mut PageImages::default(),
        &mut Time,
        &mut Output::default(),
    )
    .unwrap();
    let d = captured_state(&runtime);
    let ps = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
    assert_eq!(ps.user_data, [0x30058, 1, 0x11223344]);
    compile_frame(dump);
}

#[test]
#[ignore = "requires headless Vulkan; cached heap across highest-page UNMAP/remap must erase launch SGPRs"]
fn final_review_cached_heap_remap_clears_former_launch_tail() {
    use opgpu_runtime::{dump::Record, Backing, Map, GPU_READ};
    let mut dump = cached_heap_tail_fixture();
    let Some(Record::Message(command)) = dump.records.pop() else {
        panic!("submit");
    };
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    runtime.draws = Some(Default::default());
    let mut first_upload = 0;
    for draw in 0..3 {
        if draw == 1 {
            runtime.mappings.unmap(2, 0x1_0003_0000, 16384).unwrap();
            // The middle draw needs no access to the now-unmapped page.
            pages.write(0, 256, &0xbe820380u32.to_le_bytes()).unwrap();
        } else if draw == 2 {
            // A fresh zero backing, rather than the old page's contents.
            pages.insert(4, 0, vec![0; 16384]).unwrap();
            runtime
                .mappings
                .map(
                    2,
                    Map {
                        va: 0x1_0003_0000,
                        size: 16384,
                        attr: GPU_READ,
                        backing: 4,
                        backing_offset: 0,
                    },
                )
                .unwrap();
            pages.write(0, 256, &0xc0010100u32.to_le_bytes()).unwrap();
        }
        let mut out = Output::default();
        opgpu_runtime::dump::execute_message(
            &mut runtime,
            &mut pages,
            &command,
            &mut Time,
            &mut out,
        )
        .unwrap();
        assert_label_and_interrupt(&out);
        if draw == 0 {
            first_upload = runtime.draws.as_ref().unwrap().mirror_uploaded_bytes;
        }
    }
    let engine = runtime.draws.as_ref().unwrap();
    assert_eq!(engine.executed, 3);
    assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
    assert!(
        engine.mirror_uploaded_bytes < first_upload * 2,
        "test must exercise incremental uploads to the reused heap"
    );
    let mut pixel = [0; 4];
    // Fixture target is linear BGRA8; (8,55) is well inside the triangle.
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET + (55 * 64 + 8) * 4, &mut pixel)
        .unwrap();
    assert_eq!(pixel, [0, 0, 0, 255], "shader read stale launch SGPRs");
}

#[test]
#[ignore = "requires OPGPU_RECT_FRAME; compare target bulk copies with scalar address oracle, no GPU"]
fn private_rectangle_target_copy_profile() {
    let (runtime, pages, states) = rectangle_capture_states(&rectangle_capture());
    let target = &states
        .iter()
        .find(|d| d.primitive_type == 6 && !d.targets.is_empty())
        .unwrap()
        .targets[0];
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        target,
    )
    .unwrap();
    let level = &surface.levels[0];
    let mut tiled = vec![0; surface.bytes as usize];
    runtime
        .mappings
        .read(&pages, 2, surface.base, &mut tiled)
        .unwrap();
    let mut pixels = vec![0; level.pitch as usize * level.height as usize * 4];
    let start = std::time::Instant::now();
    level
        .layout
        .detile(&tiled, level.pitch, level.height, 1, &mut pixels)
        .unwrap();
    let bulk = start.elapsed();
    let mut scalar = vec![0; pixels.len()];
    let start = std::time::Instant::now();
    for y in 0..level.height {
        for x in 0..level.pitch {
            let at = level.layout.offset(x, y, 0) as usize;
            let lin = ((y * level.pitch + x) * 4) as usize;
            scalar[lin..lin + 4].copy_from_slice(&tiled[at..at + 4]);
        }
    }
    let slow = start.elapsed();
    assert_eq!(pixels, scalar);
    let mut retiled = tiled.clone();
    let start = std::time::Instant::now();
    level
        .layout
        .tile(&pixels, level.pitch, level.height, 1, &mut retiled)
        .unwrap();
    let tile = start.elapsed();
    assert_eq!(retiled, tiled);
    eprintln!(
        "private target {}x{}: detile_us={} scalar_detile_us={} retile_us={} bytes={}",
        level.pitch,
        level.height,
        bulk.as_micros(),
        slow.as_micros(),
        tile.as_micros(),
        tiled.len()
    );
}

#[test]
fn p1_p2_fixture_exports_opaque_alpha_and_distinct_intermediates_on_cpu() {
    use opgpu_gcn::{
        cfg::{Kind, Program},
        interp::{self, Env, MemFault, Memory, Wave},
    };
    struct NoMemory;
    impl Memory for NoMemory {
        fn read(&mut self, _: u64, _: &mut [u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
    }
    for perspective in [false, true] {
        let mut dump = p1_p2_fixture(perspective);
        let code: Vec<_> = page_mut(&mut dump, 0)[256..300]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let program = Program::build(&code, Kind::Shader).unwrap();
        let b = 8.5f32 / 64.;
        let denominator = if perspective { 1. - b / 2. } else { 1. };
        let i = if perspective { b / 2. / denominator } else { b };
        let j = b / denominator;
        let mut wave = Wave {
            exec: 1,
            mode: 0x1c0,
            lds: vec![0; 96],
            ..Default::default()
        };
        wave.vgpr[0][0] = i.to_bits();
        wave.vgpr[1][0] = j.to_bits();
        for (offset, v) in [(48, 1f32), (64, -1.), (80, -1.)] {
            wave.lds[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut mem = NoMemory;
        let subs = Default::default();
        let out = interp::run(
            &mut wave,
            &program,
            &mut Env {
                code_va: 0,
                subroutines: &subs,
                memory: &mut mem,
                images: None,
                max_instructions: 100,
                memtime: 0,
            },
        )
        .unwrap();
        let packed = out.exports[0].data[0];
        eprintln!("CPU P1/P2 perspective={perspective}: actual_packed_RG={:08x} BA={:08x}; expected_RG=({},{}), expected_alpha_half=3c00",packed[0],packed[1],1.-i,1.-i-j);
        assert_eq!(
            packed[1] >> 16,
            0x3c00,
            "fixture alpha must be float 1.0 before blending"
        );
        assert_ne!(
            packed[0] & 65535,
            packed[0] >> 16,
            "P1 and P2 must remain distinct"
        );
        // Independent RTZ half conversion for these positive normal values.
        let half = |v: f32| ((v.to_bits() - 0x38000000) >> 13) as u16;
        assert_eq!(packed[0] as u16, half(1. - i));
        assert_eq!((packed[0] >> 16) as u16, half(1. - i - j));
    }
}

// Authored LLVM gfx701 streams, padded with NOPs solely to exercise the public
// capture class lengths. They do not contain compositor code or texture bytes.
fn textured_fixture(filtered: bool, tile: u32) -> opgpu_runtime::dump::Dump {
    textured_size_fixture(filtered, tile, 64, 64)
}

fn textured_size_fixture(
    filtered: bool,
    tile: u32,
    width: u32,
    height: u32,
) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    use opgpu_runtime::{
        dump::{self, Record},
        Map, GPU_READ,
    };
    let mut dump = rectangle_fixture(false, false, false, false);
    let shader_va = 0x1_0000_4000u64;
    let tex_va = 0x1_0003_0000u64;
    let mut code = vec![
        0xbefe0a7e, // WQM of full EXEC preserves the active-entry proof.
        0xbefc0302, 0xc0840108, 0xc0c00100, 0xbf8c007f, 0xc8100400, 0xc8110401, 0xc8140500,
        0xc8150501,
    ];
    if filtered {
        code.extend([
            0xbe8c0a7e, 0x7e140304, 0x7e160305, 0x7e0c0280, 0x7e0e0280, 0xf1800300, 0x0040080a,
            0xd002006a, 0x0001e10a, 0x87fe6a7e,
        ]);
        for _ in 0..21 {
            code.extend([0xf0800f00, 0x0040040a]);
        }
    } else {
        code.extend([0xf0800f00, 0x00400404]);
    }
    code.push(0xbf8c0f70);
    code.resize(if filtered { 338 } else { 64 }, 0xbf800000);
    code.extend([0xf800080f, 0x07060504, 0xbf810000]);
    let probe = opgpu_tiling::Layout::new(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        opgpu_tiling::Surface {
            tile_index: tile as u8,
            element_bytes: 4,
            pitch: 1024,
            height: 1024,
        },
    )
    .unwrap();
    let pitch_align = probe.pitch_align().max(if tile == 8 { 64 } else { 1 });
    let pitch = width.div_ceil(pitch_align) * pitch_align;
    let t = [
        (tex_va >> 8) as u32,
        10 << 20,
        (width - 1) | (height - 1) << 14,
        0xfac | tile << 20 | 9 << 28,
        (pitch - 1) << 13,
        0,
        0,
        0,
    ];
    let resource = opgpu_gcn_spirv::image::Resource::new(&t).unwrap();
    let sampler = [
        2 | 2 << 3 | 1 << 12,
        0,
        if filtered {
            1 << 20 | 1 << 22 | 1 << 29 | 1 << 30
        } else {
            0
        },
        0,
    ];
    let page = page_mut(&mut dump, 0);
    let mut vertices = page[512..640].to_vec();
    for (n, uv) in [[0f32, 0.], [1., 0.], [0., 1.], [1., 1.]]
        .into_iter()
        .enumerate()
    {
        let colour: Vec<_> = [uv[0], uv[1], 0., 1.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        vertices[n * 32 + 16..n * 32 + 32].copy_from_slice(&colour);
    }
    page[256..2048].fill(0);
    page[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    page[3072..3104].copy_from_slice(&to_bytes(&t));
    page[3104..3120].copy_from_slice(&to_bytes(&sampler));
    page[4096..4224].copy_from_slice(&vertices);
    for (r, v) in [
        (reg::SPI_SHADER_USER_DATA_VS_0, (shader_va + 4096) as u32),
        (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0042),
        (reg::SPI_SHADER_PGM_RSRC2_PS, 4),
        (reg::SPI_SHADER_USER_DATA_PS_0, (shader_va + 3072) as u32),
        (reg::SPI_SHADER_USER_DATA_PS_0 + 1, 1),
        (reg::SPI_SHADER_COL_FORMAT, 9),
    ] {
        edit_register(&mut dump, r, v);
    }
    let mut texture = vec![0; resource.surface().bytes as usize];
    let colours = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 255],
    ];
    for y in 0..height {
        for x in 0..width {
            let at = resource.surface().levels[0].layout.offset(x, y, 0) as usize;
            texture[at..at + 4].copy_from_slice(
                &colours[(u32::from(x >= width / 2) + 2 * u32::from(y >= height / 2)) as usize],
            );
        }
    }
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &Map {
            va: tex_va,
            size: texture.len() as u64,
            attr: GPU_READ,
            backing: 3,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 3,
        offset: 0,
        bytes: texture,
    });
    dump.records.push(submit);
    dump
}

#[test]
fn textured_descriptor_discovery_and_native_spill_modules_validate() {
    for filtered in [false, true] {
        compile_frame(textured_fixture(filtered, 13));
    }
}

#[test]
#[ignore = "requires headless Vulkan; guest-VA texture filtering, quad LOD, 21 samples, narrowed EXEC and labels"]
fn textured_rectangles_sample_guest_pages_and_preserve_narrowed_fragments() {
    for filtered in [false, true] {
        let pixels = execute_synthetic_pixels(textured_fixture(filtered, 13));
        for (x, y, rgba) in [
            (8, 55, [0, 0, 255, 255]),
            (55, 55, [0, 255, 0, 255]),
            (8, 8, [255, 0, 0, 255]),
            (55, 8, [255, 255, 255, 255]),
        ] {
            let actual = &pixels[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
            let expected = if filtered && x >= 32 { [17; 4] } else { rgba };
            eprintln!("texture filtered={filtered} pixel=({x},{y}) actual_BGRA={actual:?} expected_BGRA={expected:?}");
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn texture_capture_selects_67_and_341_classes_with_descriptor_and_texel_pages() {
    use opgpu_runtime::{
        capture::Capture,
        dump::{Dump, Record},
    };
    let directory = std::path::PathBuf::from(format!(
        "/private/tmp/t5-texture-capture-{}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let mut capture = Capture::new(directory.clone()).unwrap().select_textures();
    for filtered in [false, true] {
        let mut dump = textured_fixture(filtered, 13);
        let Some(Record::Message(submit)) = dump.records.pop() else {
            panic!("submit")
        };
        let mut runtime = Runtime::default();
        let mut pages = PageImages::default();
        dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
            .unwrap();
        capture.observe(&runtime, &pages, &submit).unwrap();
        let path = directory.join(if filtered {
            "draw-textured-341.opgpdump"
        } else {
            "draw-textured-67.opgpdump"
        });
        let saved = Dump::decode(&std::fs::read(&path).unwrap()).unwrap();
        let mut replay = Runtime::default();
        let mut restored = PageImages::default();
        saved
            .replay(
                &mut replay,
                &mut restored,
                &mut Time,
                &mut Output::default(),
            )
            .unwrap();
        let mut before = vec![0; 16384];
        let mut after = vec![0; 16384];
        runtime
            .mappings
            .read(&pages, 2, 0x1_0003_0000, &mut before)
            .unwrap();
        replay
            .mappings
            .read(&restored, 2, 0x1_0003_0000, &mut after)
            .unwrap();
        assert_eq!(before, after);
        compile_frame(saved);
    }
    drop(capture);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn texture_admission_is_value_based_rebuilt_and_named_before_gpu_work() {
    use opgpu_runtime::textures::{discover, Error};
    let dump = textured_fixture(false, 13);
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    let d = captured_state(&runtime);
    let shader = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
    let program =
        opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, shader.addr).unwrap();
    let first = discover(&runtime.mappings, &pages, 2, shader, &program, &[]).unwrap();
    let site = first.keys().next().copied().unwrap();
    assert_eq!(first[&site].resources[0].surface().base, 0x1_0003_0000);
    let resource_va = 0x1_0000_4000 + 3072;
    runtime
        .mappings
        .write(
            &mut pages,
            2,
            resource_va,
            &((0x1_0003_4000u64 >> 8) as u32).to_le_bytes(),
        )
        .unwrap();
    let changed = discover(&runtime.mappings, &pages, 2, shader, &program, &[]).unwrap();
    assert_eq!(changed[&site].resources[0].surface().base, 0x1_0003_4000);
    runtime
        .mappings
        .write(
            &mut pages,
            2,
            resource_va,
            &((0x1_0003_0000u64 >> 8) as u32).to_le_bytes(),
        )
        .unwrap();
    let sampler_va = 0x1_0000_4000 + 3104;
    runtime
        .mappings
        .write(
            &mut pages,
            2,
            sampler_va,
            &(2u32 | 2 << 3 | 1 << 12 | 1 << 9).to_le_bytes(),
        )
        .unwrap();
    assert!(
        matches!(discover(&runtime.mappings,&pages,2,shader,&program,&[]),Err(Error::Admission(e)) if e.reason()=="sampler anisotropic filtering")
    );
    let mut dump = textured_fixture(false, 13);
    let word = 2u32 | 2 << 3 | 1 << 12 | 1 << 9;
    page_mut(&mut dump, 0)[3104..3108].copy_from_slice(&word.to_le_bytes());
    assert_refusal_preserves_pixels_and_eop(dump, "sampler anisotropic filtering");
    let mut packed = textured_fixture(false, 13);
    page_mut(&mut packed, 0)[3076..3080].copy_from_slice(&(6u32 << 20).to_le_bytes());
    assert_refusal_preserves_pixels_and_eop(
        packed,
        "image packed, compressed or invalid DATA_FORMAT",
    );
    assert!(matches!(
        discover(
            &runtime.mappings,
            &pages,
            2,
            shader,
            &program,
            &[(sampler_va, sampler_va + 4)]
        ),
        Err(Error::Resident)
    ));
    runtime
        .mappings
        .attr(2, sampler_va, 4, opgpu_runtime::GPU_WRITE)
        .unwrap();
    assert!(matches!(
        discover(&runtime.mappings, &pages, 2, shader, &program, &[]),
        Err(Error::Memory(_))
    ));
}

#[test]
fn texture_discovery_invalidates_decoded_destination_width_and_keeps_labels() {
    use opgpu_gcn::{cfg::Kind, cfg::Program};
    use opgpu_pm4::words::to_bytes;
    use opgpu_runtime::textures::{discover, Error};

    // Authored LLVM gfx701: each instruction overwrites s[0:1], followed
    // by s_mov_b32 s0,0xdead0000. The launched high word was 1. Discovery
    // must forget it rather than fault on the fabricated 0x1_dead0000.
    for (name, prefix) in [
        ("s_bfe_u64", vec![0x9480ff00, 0x00200000]),
        ("s_bfe_i64", vec![0x9500ff00, 0x00200000]),
        ("s_ashr_i64", vec![0x9180a000]),
    ] {
        let mut dump = textured_fixture(false, 13);
        let mut code = prefix;
        code.extend([0xbe8003ff, 0xdead0000]);
        let old: Vec<_> = page_mut(&mut dump, 0)[256..256 + 67 * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        code.extend(old);
        let program = Program::build(&code, Kind::Shader).unwrap();
        assert_eq!(program.insts[0].1.name(), name);
        let bytes = to_bytes(&code);
        page_mut(&mut dump, 0)[256..256 + bytes.len()].copy_from_slice(&bytes);

        let mut runtime = Runtime::default();
        let mut pages = PageImages::default();
        dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
            .unwrap();
        let d = captured_state(&runtime);
        let shader = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
        assert!(matches!(
            discover(&runtime.mappings, &pages, 2, shader, &program, &[]),
            Err(Error::Unresolved("skipped_image_resource_unresolved"))
        ));
        assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_resource_unresolved");
    }

    // Conversely s_bcnt1_i32_b64 has a 32-bit destination despite its
    // 64-bit source. Restoring only s0 must retain the known pointer high.
    let mut dump = textured_fixture(false, 13);
    let mut code = vec![0xbe801000, 0xbe8003ff, 0x4c00];
    code.extend(
        page_mut(&mut dump, 0)[256..256 + 67 * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b)),
    );
    let program = Program::build(&code, Kind::Shader).unwrap();
    assert_eq!(program.insts[0].1.name(), "s_bcnt1_i32_b64");
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    let d = captured_state(&runtime);
    let shader = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
    let bindings = discover(&runtime.mappings, &pages, 2, shader, &program, &[]).unwrap();
    assert_eq!(
        bindings.values().next().unwrap().resources[0]
            .surface()
            .base,
        0x1_0003_0000
    );
}

#[test]
#[ignore = "requires headless Vulkan; unmapped/protected guest texel is a real draw fault, no pixels or trailing EOP"]
fn texture_permission_fault_withholds_the_draw_and_eop() {
    let mut dump = textured_fixture(false, 13);
    let opgpu_runtime::dump::Record::Message(submit) = dump.records.pop().unwrap() else {
        panic!()
    };
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    runtime
        .mappings
        .attr(2, 0x1_0003_0000, 16384, opgpu_runtime::GPU_WRITE)
        .unwrap();
    runtime.draws = Some(Default::default());
    let mut out = Output::default();
    assert!(opgpu_runtime::dump::execute_message(
        &mut runtime,
        &mut pages,
        &submit,
        &mut Time,
        &mut out
    )
    .is_err());
    assert!(!out
        .events
        .iter()
        .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
    let mut pixels = vec![0; 16384];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert!(pixels.iter().all(|v| *v == 17));
}

// Test-only counterfactual: preserve every state/label packet, replacing only
// MIMG draw packets with equal-length NOPs in private replay memory. This rules
// out a uniform clear or untextured background satisfying the texture oracle.
fn replay_without_image_draws(
    dump: &opgpu_runtime::dump::Dump,
    gpu: bool,
) -> (Runtime, PageImages, Output, usize) {
    use opgpu_drawstate::state::Stage;
    replay_filtered_draws(dump, gpu, None, |_, d, maps, pages| {
        let Some(ps) = d.shader(Stage::Ps) else {
            return true;
        };
        let p = opgpu_runtime::draw::read_program(maps, pages, 2, ps.addr).unwrap();
        !p.insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
    })
}

fn replay_filtered_draws(
    dump: &opgpu_runtime::dump::Dump,
    gpu: bool,
    clear: Option<&opgpu_surface::Resolved>,
    keep: impl Fn(
        usize,
        &opgpu_drawstate::state::DrawState,
        &opgpu_runtime::Mappings,
        &PageImages,
    ) -> bool,
) -> (Runtime, PageImages, Output, usize) {
    use opgpu_drawstate::state::{self, DrawPacket, PacketState};
    use opgpu_pm4::{header::pkt3, opcode, packet::Op, Item, Walker};
    use opgpu_runtime::dump::{Dump, Record};
    let mut draw_index = 0;
    let mut runtime = Runtime::default();
    if gpu {
        runtime.draws = Some(Default::default());
    }
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let mut skipped = 0;
    for record in &dump.records {
        if let Record::Message(bytes) = record {
            if let Some(Ok((
                _,
                opgpu_vhost::proto::Message::Submit {
                    ctx, packets: ibs, ..
                },
            ))) = opgpu_vhost::proto::Message::parse(bytes)
            {
                if let Some(surface) = clear {
                    runtime
                        .mappings
                        .write(
                            &mut pages,
                            ctx,
                            surface.base,
                            &vec![0; surface.bytes as usize],
                        )
                        .unwrap();
                }
                let s = runtime.state(ctx).unwrap();
                let mut regs = s.regs.clone();
                let mut packets = PacketState {
                    num_instances: s.instances,
                    index_type: s.index_type,
                    index_base: s.index_base,
                    index_buffer_size: s.index_buffer_size,
                    ..Default::default()
                };
                let mut patches = Vec::new();
                for ib in ibs {
                    let mut code = vec![0; ib.dwords as usize * 4];
                    runtime
                        .mappings
                        .read(&pages, ctx, ib.va, &mut code)
                        .unwrap();
                    for item in Walker::new(&code, ib.va) {
                        regs.apply(&item).unwrap();
                        if let Item::Type3 { header, ref op, .. } = item {
                            match *op {
                                Op::NumInstances { count } => packets.num_instances = Some(count),
                                Op::IndexType { value } => packets.index_type = Some(value),
                                Op::IndexBase { addr } => packets.index_base = Some(addr),
                                Op::IndexBufferSize { count } => {
                                    packets.index_buffer_size = Some(count)
                                }
                                Op::Jump(_) => panic!("nested texture replay IB not supported"),
                                _ => (),
                            }
                            if let Some(draw) = DrawPacket::from_op(header, op) {
                                let d = state::derive(&regs, &packets, draw);
                                if !keep(draw_index, &d, &runtime.mappings, &pages) {
                                    patches.push((
                                        item.va(),
                                        pkt3(opcode::NOP, header.count(), false),
                                    ));
                                }
                                draw_index += 1;
                            }
                        }
                    }
                }
                skipped += patches.len();
                for (va, word) in patches {
                    // Counterfactual CPU input edit, including GPU-read-only IBs.
                    // Keep every original GPU permission unchanged.
                    let maps = runtime.mappings.entries(ctx).unwrap();
                    for (n, byte) in word.to_le_bytes().into_iter().enumerate() {
                        let at = va + n as u64;
                        let m = &maps[maps.partition_point(|m| m.va <= at) - 1];
                        assert!(at < m.va + m.size);
                        opgpu_runtime::Backing::write(
                            &mut pages,
                            m.backing,
                            m.backing_offset + at - m.va,
                            &[byte],
                        )
                        .unwrap();
                    }
                }
            }
        }
        Dump {
            records: vec![record.clone()],
        }
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    }
    (runtime, pages, output, skipped)
}

#[test]
fn texture_counterfactual_skips_only_image_draws_and_keeps_eop() {
    for filtered in [false, true] {
        let (runtime, pages, output, skipped) =
            replay_without_image_draws(&textured_fixture(filtered, 13), false);
        assert_eq!(skipped, 1);
        assert_label_and_interrupt(&output);
        let mut target = vec![0; 16384];
        runtime
            .mappings
            .read(&pages, 2, fixture::TARGET, &mut target)
            .unwrap();
        assert!(target.iter().all(|v| *v == 17));
    }
}

fn texture_capture() -> opgpu_runtime::dump::Dump {
    let path = std::env::var_os("OPGPU_TEXTURE_FRAME")
        .expect("OPGPU_TEXTURE_FRAME must name a private textured dependency capture");
    opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
#[ignore = "requires OPGPU_TEXTURE_FRAME; actual descriptor admission and native/spill image compilation, no GPU"]
fn private_texture_descriptors_and_shaders_validate_without_gpu() {
    use opgpu_drawstate::state::Stage;
    let (runtime, pages, states) = rectangle_capture_states(&texture_capture());
    let mut found = std::collections::BTreeSet::new();
    for d in states {
        let ps = d.shader(Stage::Ps).unwrap();
        let p = opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, ps.addr).unwrap();
        if !p
            .insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
        {
            continue;
        }
        found.insert(p.extent());
        for shader in &d.shaders {
            let program =
                opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, shader.addr)
                    .unwrap();
            assert_eq!(
                opgpu_runtime::draw::DrawEngine::program_refusal(&program),
                None,
                "captured {:?} instruction/EXEC gate",
                shader.stage
            );
            let bindings = if shader.stage == Stage::Ps {
                opgpu_runtime::textures::discover(
                    &runtime.mappings,
                    &pages,
                    2,
                    shader,
                    &program,
                    &[],
                )
                .unwrap()
            } else {
                Default::default()
            };
            if shader.stage == Stage::Ps {
                let resources: std::collections::BTreeSet<_> = bindings
                    .values()
                    .flat_map(|b| b.resources.iter())
                    .map(|r| {
                        let t = r.descriptor();
                        (
                            t.data_format(),
                            t.num_format(),
                            t.tiling_index(),
                            t.width(),
                            t.height(),
                            t.pitch(),
                            t.last_level(),
                            r.surface().bytes,
                        )
                    })
                    .collect();
                let samplers: std::collections::BTreeSet<_> = bindings
                    .values()
                    .flat_map(|b| b.samplers.iter())
                    .map(|s| {
                        let t = s.descriptor();
                        (t.filters(), t.clamp(), t.lod_range())
                    })
                    .collect();
                eprintln!("private texture PS dwords={} resources (dfmt,nfmt,tile,width,height,pitch,last,bytes)={resources:?} samplers (filters,clamp,lod)={samplers:?}",p.extent());
            }
            let mut subs = std::collections::BTreeMap::new();
            for block in &program.blocks {
                if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                    let va = shader.user_pointer(target as usize).unwrap();
                    subs.insert(
                        va,
                        opgpu_runtime::draw::read_subroutine(&runtime.mappings, &pages, 2, va)
                            .unwrap(),
                    );
                }
            }
            let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
                shader.clone(),
                d.launch(shader.stage).unwrap(),
                d.io.col_format,
                true,
            )
            .with_io(d.io)
            .with_dx_clip(d.viewport.clip_cntl & (1 << 19) != 0)
            .with_images(bindings);
            let words =
                opgpu_gcn_spirv::compile_full(&program, &subs, &mut abi, &Default::default())
                    .unwrap_or_else(|e| {
                        panic!("textured {:?}, PS dwords={}: {e}", shader.stage, p.extent())
                    });
            validate(&words, "private-texture-native");
            validate(
                &opgpu_runtime::spill::register_array(&words).unwrap(),
                "private-texture-spill",
            );
        }
    }
    assert!(!found.is_empty(), "capture has no MIMG shader");
    eprintln!("private textured PS dword extents validated: {found:?}");
}

#[test]
#[ignore = "requires OPGPU_TEXTURE_FRAME and headless Vulkan; nonuniform pixels caused by textured draws, hashes/statistics only"]
fn private_texture_headless_replay_changes_nonuniform_textured_pixels() {
    use opgpu_drawstate::state::Stage;
    let dump = texture_capture();
    let (initial, pages, states) = rectangle_capture_states(&dump);
    let d = states
        .iter()
        .find(|d| {
            let ps = d.shader(Stage::Ps).unwrap();
            opgpu_runtime::draw::read_program(&initial.mappings, &pages, 2, ps.addr)
                .unwrap()
                .insts
                .iter()
                .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
        })
        .expect("no textured draw");
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &d.targets[0],
    )
    .unwrap();
    let (control, control_pages, control_output, skipped) = replay_without_image_draws(&dump, true);
    assert!(skipped > 0);
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut output = Output::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    let engine = runtime.draws.as_ref().unwrap();
    assert!(engine.textured_executed > 0);
    assert_eq!(
        engine.textured_executed, skipped as u64,
        "textured draws were refused: {:?} {:?}",
        engine.refusals, engine.shader_refusals
    );
    assert_eq!(
        output.events, control_output.events,
        "texture draws changed label ordering/values"
    );
    let read = |r: &Runtime, p: &PageImages| {
        let mut tiled = vec![0; surface.bytes as usize];
        r.mappings.read(p, 2, surface.base, &mut tiled).unwrap();
        let l = &surface.levels[0];
        let mut pixels = vec![0; l.pitch as usize * l.height as usize * 4];
        l.layout
            .detile(&tiled, l.pitch, l.height, 1, &mut pixels)
            .unwrap();
        // Restrict to this draw's viewport to exclude padded rows.
        let mut visible = Vec::new();
        let (x, y, w, h) = d.viewport.rect();
        let lo_x = x.min(x + w).max(0.) as usize;
        let hi_x = x.max(x + w).min(l.pitch as f32) as usize;
        let lo_y = y.min(y + h).max(0.) as usize;
        let hi_y = y.max(y + h).min(l.height as f32) as usize;
        for row in lo_y..hi_y {
            visible.extend_from_slice(
                &pixels[(row * l.pitch as usize + lo_x) * 4..(row * l.pitch as usize + hi_x) * 4],
            );
        }
        visible
    };
    let pixels = read(&runtime, &pages);
    let before = read(&control, &control_pages);
    let changed: Vec<_> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(before.as_chunks::<4>().0)
        .filter_map(|(a, b)| (a != b).then_some(*a))
        .collect();
    let distinct: std::collections::BTreeSet<_> = changed.iter().copied().collect();
    assert!(distinct.len()>1,"texture draws produced no nonuniform change versus buffer-only control: changed={} distinct={}",changed.len(),distinct.len());
    let hash = pixels.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    eprintln!("texture replay: draws={} textured_draws={} changed_pixels={} distinct_changed_rgba={} fnv1a64={hash:016x}",engine.executed,engine.textured_executed,changed.len(),distinct.len());
}

fn textured_branch_fixture(undefined_source: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = textured_fixture(false, 13);
    let page = page_mut(&mut dump, 0);
    let mut code: Vec<_> = page[256..256 + 67 * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    // Save full EXEC; only active-arm invocations write/read the new v12. Then
    // restore the saved full mask and initialize new v13 without reading its old
    // value. The negative case instead reads v12 after the merge: that is undefined.
    let branch = [
        0xbe8c047e,
        0xd002006a,
        0x0001e100,
        0xbe8e246a,
        0xbf880002,
        0x7e1802f0,
        0x10081904,
        0xbefe040e,
        if undefined_source {
            0x7e1a030c
        } else {
            0x7e1a0280
        },
        0xbefe040c,
    ];
    code.splice(64..64, branch);
    page[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::SPI_SHADER_PGM_RSRC1_PS,
        0x002c0043,
    );
    dump
}

#[test]
fn active_exec_arm_and_saved_full_restore_never_zero_undefined_sources() {
    compile_frame(textured_branch_fixture(false));
    assert_refusal_preserves_pixels_and_eop(
        textured_branch_fixture(true),
        "skipped_shader_compile",
    );
}

#[test]
#[ignore = "requires headless Vulkan; active-arm first VGPR write, saved full EXEC restoration and guarded colour modification"]
fn textured_active_branch_preserves_other_fragments_after_exec_restore() {
    let pixels = execute_synthetic_pixels(textured_branch_fixture(false));
    assert_eq!(
        &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4],
        &[0, 0, 128, 255]
    );
    assert_eq!(
        &pixels[(55 * 64 + 48) * 4..(55 * 64 + 49) * 4],
        &[0, 255, 0, 255]
    );
}

fn resident_texture_feedback_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    let mut dump = textured_fixture(false, 13);
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    let d = captured_state(&runtime);
    let target = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &d.targets[0],
    )
    .unwrap();
    let tile = target.levels[0].layout.surface().tile_index;
    let t = [
        (fixture::TARGET >> 8) as u32,
        10 << 20,
        63 | 63 << 14,
        6 | 5 << 3 | 4 << 6 | 7 << 9 | u32::from(tile) << 20 | 9 << 28,
        63 << 13,
        0,
        0,
        0,
    ];
    let page = page_mut(&mut dump, 0);
    page[3072..3104].copy_from_slice(&to_bytes(&t));
    let constant = [
        0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
    ];
    page[8192..8192 + constant.len() * 4].copy_from_slice(&to_bytes(&constant));
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut extra = vec![
            pkt3(opcode::SET_SH_REG, 1, false),
            reg::SPI_SHADER_PGM_LO_PS - 0x2c00,
            ((0x1_0000_4000u64 + 8192) >> 8) as u32,
        ];
        extra.extend(draw.clone());
        extra.extend([
            pkt3(opcode::SET_SH_REG, 1, false),
            reg::SPI_SHADER_PGM_LO_PS - 0x2c00,
            ((0x1_0000_4000u64 + 256) >> 8) as u32,
        ]);
        extra.extend(draw);
        words.splice(at..at + 3, extra);
    });
    dump
}

#[test]
fn resident_texture_feedback_descriptors_and_modules_validate() {
    compile_frame(resident_texture_feedback_fixture());
}

#[test]
#[ignore = "requires headless Vulkan; table-loaded T# samples the resident CB, forcing exact publication/retry before consumption"]
fn resident_texture_alias_is_published_before_sampling() {
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    resident_texture_feedback_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    let engine = runtime.draws.as_ref().unwrap();
    assert_eq!(engine.executed, 2);
    assert_eq!(engine.textured_executed, 1);
    assert_eq!(engine.feedback_retries, 1);
    assert_eq!(engine.target_loads, 2);
    assert_eq!(engine.target_readbacks, 2);
    assert!(engine.refusals.is_empty());
    assert_label_and_interrupt(&out);
    let mut pixels = vec![0; 16384];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 255, 128, 255]),
        "sampling used stale target bytes"
    );
}

#[test]
fn absent_colour_is_admitted_and_multiple_targets_have_a_named_refusal() {
    use opgpu_drawstate::{
        catalog::{cb_blend_control, cb_color},
        regs::{fields, reg},
        state::{derive, DrawKind, DrawPacket, PacketState},
    };
    let mut runtime = Runtime::default();
    fixture::fixture()
        .replay(
            &mut runtime,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
    let mut regs = runtime.state(2).unwrap().regs.clone();
    let packets = PacketState {
        num_instances: Some(1),
        ..Default::default()
    };
    let draw = DrawPacket {
        kind: DrawKind::Auto,
        count: 4,
        initiator: 2,
        predicate: false,
    };
    regs.write(reg::VGT_PRIMITIVE_TYPE, [6]).unwrap();
    let info = regs.get(reg::CB_COLOR0_INFO).unwrap();
    // Explicit COLOR_INVALID unbinds the slot, even with target/shader masks f.
    regs.write(
        reg::CB_COLOR0_INFO,
        [info & !fields::cb_color0_info::FORMAT.mask()],
    )
    .unwrap();
    assert!(derive(&regs, &packets, draw).targets.is_empty());
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
        None
    );
    regs.write(reg::CB_COLOR0_INFO, [info]).unwrap();
    for register in [
        reg::CB_COLOR0_BASE,
        reg::CB_COLOR0_PITCH,
        reg::CB_COLOR0_SLICE,
        reg::CB_COLOR0_VIEW,
        reg::CB_COLOR0_INFO,
        reg::CB_COLOR0_ATTRIB,
    ] {
        regs.write(cb_color(register, 1), [regs.get(register).unwrap()])
            .unwrap();
    }
    regs.write(
        cb_blend_control(1),
        [regs.get(reg::CB_BLEND0_CONTROL).unwrap()],
    )
    .unwrap();
    regs.write(reg::CB_TARGET_MASK, [255]).unwrap();
    regs.write(reg::CB_SHADER_MASK, [255]).unwrap();
    assert_eq!(derive(&regs, &packets, draw).targets.len(), 2);
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
        Some("skipped_multiple_colour_targets")
    );
}

#[path = "support/draw_probe.rs"]
mod draw_probe;

#[test]
#[ignore = "requires OPGPU_TEXTURE_FRAME; CPU interpreter colour/alpha statistics, no GPU"]
fn private_texture_colour_path_statistics_without_gpu() {
    use opgpu_drawstate::state::Stage;
    let (runtime, pages, states) = rectangle_capture_states(&texture_capture());
    let mut visible = 0;
    for (n, d) in states.iter().enumerate() {
        if d.targets.len() != 1 {
            continue;
        }
        let p = opgpu_runtime::draw::read_program(
            &runtime.mappings,
            &pages,
            2,
            d.shader(Stage::Ps).unwrap().addr,
        )
        .unwrap();
        let stats = draw_probe::colours(&runtime.mappings, &pages, d);
        eprintln!("private CPU draw={n} PS_dwords={} bounds={:?} probes={} vertex_PARAM0_min={:?} max={:?} sampled_RGBA_min={:?} max={:?} samples={} exported_RGBA_min={:?} max={:?} RGB_over_black_255_min={:?} max={:?} target_format={} nfmt={} swap={} blend={:#x}",p.extent(),stats.bounds,stats.probes,stats.vertex_min,stats.vertex_max,stats.sample_min,stats.sample_max,stats.samples,stats.source_min,stats.source_max,stats.black_min,stats.black_max,d.targets[0].format(),d.targets[0].number_type(),d.targets[0].comp_swap(),d.targets[0].blend);
        visible += stats.probes;
        if stats.probes == 0 {
            assert!(
                stats.bounds[2] <= 0.
                    || stats.bounds[3] <= 0.
                    || stats.bounds[0] >= d.scissors.screen.x1 as f32
                    || stats.bounds[1] >= d.scissors.screen.y1 as f32,
                "probe grid unexpectedly missed a visible draw"
            );
        }
    }
    assert!(visible > 0);
}

#[test]
fn cpu_colour_probe_samples_authored_texels_and_preserves_opaque_alpha() {
    for filtered in [false, true] {
        let dump = textured_fixture(filtered, 13);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let stats = draw_probe::colours(&runtime.mappings, &pages, states.last().unwrap());
        assert!(stats.probes > 0);
        assert_eq!(stats.source_min[3], 1.);
        assert_eq!(stats.source_max[3], 1.);
        assert!(stats.samples >= stats.probes * 4);
        assert!(stats.points.iter().all(|p| p
            .rgba
            .iter()
            .all(|v| v.is_finite() && (0. ..=1.).contains(v))));
        if !filtered {
            assert_eq!(&stats.source_min[..3], &[0., 0., 0.]);
            assert_eq!(&stats.source_max[..3], &[1., 1., 1.]);
            let distinct: std::collections::BTreeSet<_> = stats
                .points
                .iter()
                .map(|p| p.rgba.map(|v| v as u8))
                .collect();
            assert_eq!(distinct.len(), 4);
        }
    }
}

#[test]
#[ignore = "requires OPGPU_TEXTURE_FRAME and Vulkan; captured image draws versus CPU colour/alpha oracle"]
fn private_texture_blend_matches_cpu_probe_over_black() {
    use opgpu_drawstate::state::Stage;
    let dump = texture_capture();
    let (initial, pages, states) = rectangle_capture_states(&dump);
    let mut compared = 0;
    for (n, d) in states
        .iter()
        .enumerate()
        .filter(|(_, d)| d.targets.len() == 1)
    {
        let ps = d.shader(Stage::Ps).unwrap();
        let program =
            opgpu_runtime::draw::read_program(&initial.mappings, &pages, 2, ps.addr).unwrap();
        if !program
            .insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
        {
            continue;
        }
        let stats = draw_probe::colours(&initial.mappings, &pages, d);
        if stats.points.is_empty() {
            continue;
        }
        let surface = opgpu_surface::resolve::color_target(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &d.targets[0],
        )
        .unwrap();
        let (runtime, pixels, events, _) =
            replay_filtered_draws(&dump, true, Some(&surface), |i, _, _, _| i == n);
        assert_eq!(runtime.draws.as_ref().unwrap().executed, 1);
        assert_eq!(runtime.draws.as_ref().unwrap().textured_executed, 1);
        let (_, _, control_events, _) =
            replay_filtered_draws(&dump, false, Some(&surface), |i, _, _, _| i == n);
        assert_eq!(events.events, control_events.events);
        let level = &surface.levels[0];
        let mut max_error = 0f32;
        for point in &stats.points {
            let [x, y] = point.xy;
            let va = surface.base + level.layout.offset(x, y, 0);
            let mut actual = [0; 4];
            runtime.mappings.read(&pixels, 2, va, &mut actual).unwrap();
            let alpha = point.rgba[3].clamp(0., 1.);
            let expected = point.rgba.map(|v| v.clamp(0., 1.));
            for (channel, component) in [2, 1, 0, 3].into_iter().enumerate() {
                if d.targets[0].write_mask & (1 << component) == 0 {
                    continue;
                }
                let factor = if d.targets[0].blend_enabled() && component < 3 {
                    alpha
                } else {
                    1.
                };
                let expected = expected[component] * factor * 255.;
                let error = (f32::from(actual[channel]) - expected).abs();
                max_error = max_error.max(error);
                assert!(error<=1.,"draw={n} pixel=({x},{y}) component={component} expected={expected} actual={} source_RGBA={:?}",actual[channel],point.rgba);
            }
        }
        compared += stats.points.len();
        eprintln!(
            "private CPU/GPU colour comparison draw={n} probes={} max_error_255={max_error}",
            stats.points.len()
        );
    }
    assert!(compared > 0);
}

#[test]
#[ignore = "requires OPGPU_TEXTURE_FRAME and matching OPGPU_TEXTURE_PPM; captured displayed pixels versus CPU shaders/blend, no GPU"]
fn private_texture_displayed_frame_matches_cpu_probe() {
    let ppm = std::fs::read(
        std::env::var_os("OPGPU_TEXTURE_PPM")
            .expect("OPGPU_TEXTURE_PPM must name the matching private P6 frame"),
    )
    .unwrap();
    let mut header = ppm.splitn(4, |b| *b == b'\n');
    assert_eq!(header.next(), Some(b"P6".as_slice()));
    let size: Vec<usize> = std::str::from_utf8(header.next().unwrap())
        .unwrap()
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    assert_eq!(header.next(), Some(b"255".as_slice()));
    let actual = header.next().unwrap();
    assert_eq!(actual.len(), size[0] * size[1] * 3);
    let (runtime, pages, states) = rectangle_capture_states(&texture_capture());
    let queries: std::collections::BTreeSet<_> = states
        .iter()
        .filter(|d| d.targets.len() == 1)
        .flat_map(|d| {
            draw_probe::colours(&runtime.mappings, &pages, d)
                .points
                .into_iter()
                .map(|p| p.xy)
        })
        .filter(|p| p[0] < (size[0] as u32) && p[1] < (size[1] as u32))
        .collect();
    let queries: Vec<_> = queries.into_iter().collect();
    let mut expected = std::collections::BTreeMap::<[u32; 2], [u8; 4]>::new();
    // The capture must contain its full-screen black clear before the panel; don't
    // invent a destination colour from a snapshot of a different displayed frame.
    let first = draw_probe::colours_at(&runtime.mappings, &pages, &states[0], Some(&queries));
    assert_eq!(first.points.len(), queries.len());
    assert!(first.points.iter().all(|p| p.rgba == [0.; 4]));
    for d in &states {
        assert_eq!(d.targets.len(), 1);
        assert_eq!(d.targets[0].format(), 10);
        assert_eq!(d.targets[0].number_type(), 0);
        assert_eq!(d.targets[0].comp_swap(), 1);
        assert!(d.targets[0].blend == 0 || d.targets[0].blend == 0x65010504);
        let stats = draw_probe::colours_at(&runtime.mappings, &pages, d, Some(&queries));
        for point in stats.points {
            let old = *expected.get(&point.xy).unwrap_or(&[0; 4]);
            let alpha = point.rgba[3].clamp(0., 1.);
            let mut next = old;
            for k in 0..4 {
                if d.targets[0].write_mask & (1 << k) == 0 {
                    continue;
                }
                let source = point.rgba[k].clamp(0., 1.);
                let value = if d.targets[0].blend_enabled() {
                    source * if k == 3 { 1. } else { alpha }
                        + f32::from(old[k]) / 255. * (1. - alpha)
                } else {
                    source
                };
                next[k] = (value.clamp(0., 1.) * 255.).round_ties_even() as u8;
            }
            expected.insert(point.xy, next);
        }
    }
    let mut max_error = 0u8;
    let mut nonzero = 0;
    for ([x, y], colour) in &expected {
        let at = (*y as usize * size[0] + *x as usize) * 3;
        for k in 0..3 {
            let error = actual[at + k].abs_diff(colour[k]);
            max_error = max_error.max(error);
            assert!(
                error <= 1,
                "CPU displayed pixel ({x},{y}) component={k} expected={} actual={}",
                colour[k],
                actual[at + k]
            );
        }
        nonzero += usize::from(colour[..3] != [0; 3]);
    }
    assert!(nonzero > 0);
    eprintln!("private displayed frame: CPU/GPU compared_pixels={} predicted_nonblack={nonzero} max_error_255={max_error}",expected.len());
}

fn future_root_in_render_target_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_runtime::{
        dump::{self, Record},
        Ib, Map, Submit, GPU_READ,
    };
    let mut dump = fixture::fixture();
    let (_, _, states) = rectangle_capture_states(&dump);
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].targets[0],
    )
    .unwrap();
    let pixel = surface.levels[0].layout.offset(8, 55, 0) as usize;
    // Authored PS: black RGB, alpha 128/255 -> BGRA8 00 00 00 80, a
    // Type-2 NOP. Avoid a half-way UNORM rounding value in this lifetime test.
    for (n, word) in [
        0x7e000280u32,
        0x7e020280,
        0x7e040280,
        0x7e0602ff,
        (128f32 / 255.).to_bits(),
        0xf800180f,
        0x03020100,
        0xbf810000,
    ]
    .into_iter()
    .enumerate()
    {
        page_mut(&mut dump, 0)[256 + n * 4..260 + n * 4].copy_from_slice(&word.to_le_bytes());
    }
    page_mut(&mut dump, 2)[pixel..pixel + 4].copy_from_slice(&0x40000000u32.to_le_bytes());
    let Record::Message(message) = dump.records.pop().unwrap() else {
        panic!("submit")
    };
    let Some(Ok((
        _,
        opgpu_vhost::proto::Message::Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            packets,
        },
    ))) = opgpu_vhost::proto::Message::parse(&message)
    else {
        panic!("submit")
    };
    let alias = 0x1_0004_0000;
    let mut ibs: Vec<_> = packets
        .iter()
        .map(|p| Ib {
            va: p.va,
            dwords: p.dwords,
            kind: p.kind,
        })
        .collect();
    ibs.push(Ib {
        va: alias + pixel as u64,
        dwords: 1,
        kind: 0,
    });
    dump.records.push(Record::Message(dump::map_message(
        ctx,
        &Map {
            va: alias,
            size: 16384,
            attr: GPU_READ,
            backing: 2,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Message(dump::submit_message(
        &Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            flags: 0,
            ibs,
        },
        3,
    )));
    dump
}

#[test]
fn future_render_target_root_requires_the_ordered_gpu_write() {
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let error = future_root_in_render_target_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap_err();
    assert!(matches!(error, opgpu_runtime::Fault::BadPacket { .. }));
    assert!(matches!(out.events.last(), Some(Event::Error { .. })));
}

#[test]
#[ignore = "requires headless Vulkan; resident target writeback patches a pending root IB through an alias"]
fn resident_target_writeback_updates_admitted_root_commands() {
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summary = future_root_in_render_target_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summary[0].executed_draws, 1);
    assert_eq!(runtime.draws.as_ref().unwrap().executed, 1);
    assert_label_and_interrupt(&out);
    assert!(matches!(
        out.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
}

fn setup_layout_fixture(
    filtered: bool,
    tile: u32,
    width: u32,
    height: u32,
) -> opgpu_runtime::dump::Dump {
    use opgpu_runtime::dump::Record;
    let mut dump = textured_size_fixture(filtered, tile, width, height);
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let d = states.last().unwrap();
    let ps = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
    let p = opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, ps.addr).unwrap();
    let bindings =
        opgpu_runtime::textures::discover(&runtime.mappings, &pages, 2, ps, &p, &[]).unwrap();
    let layout = bindings.values().next().unwrap().resources[0]
        .surface()
        .levels[0]
        .layout;
    let Some(Record::Page { bytes, .. }) = dump
        .records
        .iter_mut()
        .find(|r| matches!(r, Record::Page { id: 3, .. }))
    else {
        panic!("texture page")
    };
    // Coordinate-coded data catches tile permutations that four quadrants miss.
    for y in 0..height {
        for x in 0..width {
            let at = layout.offset(x, y, 0) as usize;
            bytes[at..at + 4].copy_from_slice(&[
                (x.wrapping_mul(7) ^ y.wrapping_mul(13)) as u8,
                (x.wrapping_mul(19) + y.wrapping_mul(3)) as u8,
                ((x >> 3) ^ (y >> 3).wrapping_mul(37)) as u8,
                255,
            ]);
        }
    }
    dump
}

#[test]
fn setup_layout_modules_validate_for_linear_micro_and_macro_textures() {
    for (tile, width, height) in [(8, 61, 39), (13, 490, 90), (14, 510, 270), (10, 256, 256)] {
        for filtered in [false, true] {
            compile_frame(setup_layout_fixture(filtered, tile, width, height));
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; coordinate-coded NPOT linear/1D thin/2D thin display and texture layouts against CPU texel/filter oracle"]
fn setup_layout_gpu_pixels_match_cpu_for_linear_micro_and_macro_textures() {
    for (tile, width, height) in [(8, 61, 39), (13, 490, 90), (14, 510, 270), (10, 256, 256)] {
        for filtered in [false, true] {
            let dump = setup_layout_fixture(filtered, tile, width, height);
            let (initial, pages, states) = rectangle_capture_states(&dump);
            let d = states.last().unwrap();
            let stats = draw_probe::colours(&initial.mappings, &pages, d);
            let pixels = execute_synthetic_pixels(dump);
            assert!(stats.probes > 100);
            for p in stats.points {
                let [x, y] = p.xy;
                let actual = &pixels[((y * 64 + x) * 4) as usize..((y * 64 + x) * 4 + 4) as usize];
                for (channel, component) in [2, 1, 0, 3].into_iter().enumerate() {
                    let expected = p.rgba[component].clamp(0., 1.) * 255.;
                    assert!((actual[channel] as f32 - expected).abs() <= 1.,
                        "tile={tile} size={width}x{height} filtered={filtered} pixel=({x},{y}) component={component} expected={expected} actual={}", actual[channel]);
                }
            }
        }
    }
}

#[test]
fn setup_capture_delays_and_selects_layout_changes_and_unsupported_descriptors() {
    use opgpu_runtime::dump::{Dump, Record};
    let directory =
        std::env::temp_dir().join(format!("opgpu-setup-capture-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let mut capture = opgpu_runtime::capture::Capture::new(directory.clone())
        .unwrap()
        .select_textures()
        .after_submit(20);
    for (n, tile, width, height, unsupported) in [
        (0, 13, 64, 64, false),
        (1, 8, 61, 39, false),
        (2, 13, 64, 64, true),
    ] {
        let mut dump = textured_size_fixture(false, tile, width, height);
        if unsupported {
            // An authored BC1 descriptor must still be captured and described,
            // even though packed/compressed sampling is not admitted.
            page_mut(&mut dump, 0)[3076..3080].copy_from_slice(
                &(opgpu_drawstate::regs::enums::img_data_format::IMG_DATA_FORMAT_BC1 << 20)
                    .to_le_bytes(),
            );
        }
        let Some(Record::Message(mut submit)) = dump.records.pop() else {
            panic!("submit")
        };
        let mut runtime = Runtime::default();
        let mut pages = PageImages::default();
        dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
            .unwrap();
        if n == 0 {
            submit[24..32].copy_from_slice(&19u64.to_le_bytes());
            capture.observe(&runtime, &pages, &submit).unwrap();
            assert!(!directory.join("draw-textures-00.opgpdump").exists());
        }
        submit[24..32].copy_from_slice(&(20 + n as u64).to_le_bytes());
        capture.observe(&runtime, &pages, &submit).unwrap();
        capture.observe(&runtime, &pages, &submit).unwrap(); // no duplicate snapshot
        let saved = Dump::decode(
            &std::fs::read(directory.join(format!("draw-textures-{n:02}.opgpdump"))).unwrap(),
        )
        .unwrap();
        let (r, p, states) = rectangle_capture_states(&saved);
        let d = states.last().unwrap();
        let ps = d.shader(opgpu_drawstate::state::Stage::Ps).unwrap();
        let code = opgpu_runtime::draw::read_program(&r.mappings, &p, 2, ps.addr).unwrap();
        let (resources, result) =
            opgpu_runtime::textures::inspect_resources(&r.mappings, &p, 2, ps, &code);
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].tiling_index(), tile);
        assert_eq!(resources[0].width(), width);
        assert_eq!(result.is_err(), unsupported);
    }
    assert!(!directory.join("draw-textures-03.opgpdump").exists());
    let inventory = std::fs::read_to_string(directory.join("texture-inventory.jsonl")).unwrap();
    assert_eq!(inventory.lines().count(), 3);
    assert!(inventory.contains("compressed"));
    drop(capture);
    std::fs::remove_dir_all(directory).unwrap();
}

fn setup_index2_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = rectangle_fixture(true, false, false, false);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_OFFSET_2, 3, false))
            .unwrap();
        let mut base = None;
        for w in words[..at].windows(3) {
            if w[0] == pkt3(opcode::INDEX_BASE, 1, false) {
                base = Some(u64::from(w[1]) | u64::from(w[2]) << 32);
            }
        }
        let addr = base.unwrap() + 4; // OFFSET_2's two 16-bit elements
        let count = words[at + 3];
        words.splice(
            at..at + 5,
            [
                pkt3(opcode::DRAW_INDEX_2, 4, false),
                count,
                addr as u32,
                (addr >> 32) as u32,
                count,
                0,
            ],
        );
    });
    dump
}

#[test]
fn setup_index2_and_disabled_depth_comparisons_pass_cpu_admission() {
    use opgpu_drawstate::{regs::reg, state::DrawKind};
    let dump = setup_index2_fixture();
    let (runtime, _, states) = rectangle_capture_states(&dump);
    assert!(matches!(
        states.last().unwrap().draw.kind,
        DrawKind::Index2 { .. }
    ));
    compile_frame(dump);
    let packets = opgpu_drawstate::state::PacketState {
        num_instances: Some(1),
        index_type: Some(0),
        ..Default::default()
    };
    let d = states.last().unwrap();
    let packet = opgpu_drawstate::state::DrawPacket {
        kind: d.draw.kind,
        count: d.draw.count,
        initiator: 0,
        predicate: false,
    };
    let mut regs = runtime.state(2).unwrap().regs.clone();
    // DB_Z_INFO/STENCIL_INFO explicitly invalid; only comparison controls vary.
    for ctrl in [0x70, 0x700794, 0x007007f4] {
        regs.write(reg::DB_DEPTH_CONTROL, [ctrl]).unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
            None
        );
    }
    // Merely binding a depth image cannot make disabled tests read or write it.
    for r in [
        reg::DB_DEPTH_INFO,
        reg::DB_Z_READ_BASE,
        reg::DB_Z_WRITE_BASE,
        reg::DB_DEPTH_SIZE,
        reg::DB_DEPTH_SLICE,
        reg::DB_DEPTH_VIEW,
    ] {
        regs.write(r, [0]).unwrap();
    }
    regs.write(reg::DB_Z_INFO, [1]).unwrap();
    regs.write(reg::DB_DEPTH_CONTROL, [0x70]).unwrap();
    assert!(opgpu_drawstate::state::derive(&regs, &packets, packet)
        .depth
        .target
        .is_some());
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
        None
    );
    regs.write(reg::DB_DEPTH_CONTROL, [0x74]).unwrap();
    assert!(opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet).is_some());
    regs.write(reg::DB_Z_INFO, [0]).unwrap();
    for ctrl in [1, 2, 8, 1 << 30, 1 << 31, 1 << 19] {
        regs.write(reg::DB_DEPTH_CONTROL, [ctrl]).unwrap();
        assert!(
            opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet).is_some(),
            "active/unknown depth control {ctrl:#x} must be refused"
        );
    }
}

#[test]
#[ignore = "requires headless Vulkan; DRAW_INDEX_2 uses packet address, index bounds/base vertex, strip winding, interpolation, blend and ordered EOP"]
fn setup_index2_gpu_matches_offset2_pixels_and_disabled_depth_comparisons() {
    use opgpu_drawstate::regs::reg;
    let reference = execute_synthetic_pixels(rectangle_fixture(true, false, false, false));
    for ctrl in [0, 0x70, 0x700794] {
        let mut dump = setup_index2_fixture();
        edit_register(&mut dump, reg::DB_DEPTH_CONTROL, ctrl);
        assert_eq!(execute_synthetic_pixels(dump), reference);
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_LAYOUTS_DIR; captured setup fixed state, depth layouts and all native/spill shader modules, CPU only"]
fn private_setup_layouts_validate_without_gpu() {
    use opgpu_drawstate::state::{self, Stage};
    let dir = std::path::PathBuf::from(
        std::env::var_os("OPGPU_SETUP_LAYOUTS_DIR").expect("set OPGPU_SETUP_LAYOUTS_DIR"),
    );
    let mut seen = std::collections::BTreeSet::new();
    let mut no_outputs = 0;
    let mut depth_only = 0;
    let mut depth_colour = 0;
    let mut texts = 0;
    let mut feedback_links = 0;
    for name in (0..8)
        .map(|n| format!("draw-textures-{n:02}.opgpdump"))
        .chain(["draw-strip-auto.opgpdump".into()])
    {
        let dump =
            opgpu_runtime::dump::Dump::decode(&std::fs::read(dir.join(&name)).unwrap()).unwrap();
        let (runtime, pages, snapshots) = rectangle_capture_snapshots(&dump);
        let mut prior_targets = std::collections::BTreeSet::new();
        let mut text_bounds = Vec::new();
        for (regs, packets, draw) in snapshots {
            let d = state::derive(&regs, &packets, draw);
            assert_eq!(
                opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
                None,
                "{name}: fixed state depth={:?} targets={:?} io={:?}",
                d.depth,
                d.targets,
                d.io
            );
            if d.targets.is_empty() {
                if d.depth.depth_test() {
                    depth_only += 1;
                } else {
                    no_outputs += 1;
                }
            } else if d.depth.depth_test() {
                depth_colour += 1;
            }
            if let Some(depth) = &d.depth.target {
                if d.depth.depth_test() {
                    let s = opgpu_surface::resolve::depth_plane(
                        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                        depth,
                    )
                    .unwrap();
                    assert_eq!(s.levels[0].layout.surface().element_bytes, 2);
                    assert_eq!(s.metadata, Default::default());
                }
            }
            let mut is_text = false;
            if !d.targets.is_empty()
                && matches!(
                    name.as_str(),
                    "draw-textures-05.opgpdump"
                        | "draw-textures-06.opgpdump"
                        | "draw-textures-07.opgpdump"
                )
            {
                let ps = d.shader(Stage::Ps).unwrap();
                let program =
                    opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, ps.addr)
                        .unwrap();
                if program.extent() == 67 {
                    is_text = true;
                    let probes = draw_probe::colours(&runtime.mappings, &pages, &d);
                    if let Some(previous) = text_bounds.last() {
                        let previous: &[f32; 4] = previous;
                        assert!(
                            previous[3] <= probes.bounds[1] + 0.001,
                            "one text pass has overlapping geometry: {previous:?} {:?}",
                            probes.bounds
                        );
                    }
                    text_bounds.push(probes.bounds);
                    assert_eq!(&probes.source_min[..3], &[1.; 3]);
                    assert_eq!(&probes.source_max[..3], &[1.; 3]);
                    eprintln!(
                        "scroll audit {name} bounds={:?} viewport={:?} scissors={:?}",
                        probes.bounds,
                        d.viewport.rect(),
                        d.scissors
                    );
                }
            }
            // A captured submit may contain several complete frames and reuse
            // the same two CB/IB allocations. Compare lines within each text
            // pass, not across intervening background/composition draws.
            if !is_text {
                text_bounds.clear();
            }
            for shader in &d.shaders {
                let key = (
                    shader.stage as u32,
                    shader.addr,
                    shader.rsrc1,
                    shader.rsrc2,
                    d.io.ps_in_control,
                    d.io.ps_input_ena,
                    d.io.baryc_cntl,
                );
                if !seen.insert(key) {
                    continue;
                }
                let program =
                    opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, shader.addr)
                        .unwrap();
                assert_eq!(
                    opgpu_runtime::draw::DrawEngine::program_refusal(&program),
                    None,
                    "{name} {:?}",
                    shader.stage
                );
                let bindings = if program
                    .insts
                    .iter()
                    .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
                {
                    let b = opgpu_runtime::textures::discover(
                        &runtime.mappings,
                        &pages,
                        2,
                        shader,
                        &program,
                        &[],
                    )
                    .unwrap();
                    for r in b.values().flat_map(|b| &b.resources) {
                        let t = r.descriptor();
                        if prior_targets.contains(&r.surface().base) {
                            feedback_links += 1;
                            eprintln!("setup RTT dependency: sampled a preceding colour target, tile={} format={}",t.tiling_index(),t.data_format());
                        }
                        eprintln!("setup resource shader_dwords={} type={} dfmt={} nfmt={} tile={} extent={}x{} pitch={}",program.extent(),t.rsrc_type(),t.data_format(),t.num_format(),t.tiling_index(),t.width(),t.height(),t.pitch());
                    }
                    if shader.stage == Stage::Ps && program.extent() == 67 {
                        texts += 1;
                        let probes = draw_probe::colours(&runtime.mappings, &pages, &d);
                        eprintln!(
                            "setup text bounds={:?} scissor={:?} source_min={:?} source_max={:?}",
                            probes.bounds, d.scissors, probes.source_min, probes.source_max
                        );
                    }
                    b
                } else {
                    Default::default()
                };
                let mut subs = std::collections::BTreeMap::new();
                for block in &program.blocks {
                    if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                        let va = shader.user_pointer(target as usize).unwrap();
                        subs.insert(
                            va,
                            opgpu_runtime::draw::read_subroutine(&runtime.mappings, &pages, 2, va)
                                .unwrap(),
                        );
                    }
                }
                let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
                    shader.clone(),
                    d.launch(shader.stage).unwrap(),
                    d.io.col_format,
                    true,
                )
                .with_io(d.io)
                .with_dx_clip(d.viewport.clip_cntl & (1 << 19) != 0)
                .with_images(bindings);
                let words =
                    opgpu_gcn_spirv::compile_full(&program, &subs, &mut abi, &Default::default())
                        .unwrap_or_else(|e| {
                            panic!("{name} {:?} dwords={}: {e}", shader.stage, program.extent())
                        });
                validate(&words, "setup-native");
                validate(
                    &opgpu_runtime::spill::register_array(&words).unwrap(),
                    "setup-spill",
                );
            }
            prior_targets.extend(d.targets.iter().map(|t| u64::from(t.base) << 8));
        }
    }
    assert!(feedback_links > 0);
    assert!(no_outputs > 0 && depth_only > 0 && depth_colour > 0 && texts > 0);
    eprintln!("setup audited {} modules; no_outputs={no_outputs} depth_only={depth_only} depth_colour={depth_colour} text_modules={texts} feedback_links={feedback_links}",seen.len());
}

fn inject_setup_context(dump: &mut opgpu_runtime::dump::Dump, values: &[(u32, u32)]) {
    edit_fixture_ib(dump, |words| {
        use opgpu_pm4::{header::pkt3, opcode};
        let at = words.iter().position(|&w| matches!(w,
            x if x == pkt3(opcode::DRAW_INDEX_AUTO,1,false) || x == pkt3(opcode::DRAW_INDEX_2,4,false) || x == pkt3(opcode::DRAW_INDEX_OFFSET_2,3,false))).unwrap();
        words.splice(
            at..at,
            values
                .iter()
                .flat_map(|&(r, v)| [pkt3(opcode::SET_CONTEXT_REG, 1, false), r - 0xa000, v]),
        );
    });
}

fn setup_depth_fixture(control: u32, colour: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_runtime::{
        dump::{self, Record},
        Map, GPU_READ, GPU_WRITE,
    };
    let mut dump = fixture::fixture();
    let base = 0x1_0004_0000;
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_DEPTH_CONTROL, control),
            (reg::DB_Z_INFO, 1 | (5 << 20)),
            (reg::DB_STENCIL_INFO, 0),
            (reg::DB_DEPTH_INFO, 0xc20),
            (reg::DB_Z_READ_BASE, (base >> 8) as u32),
            (reg::DB_Z_WRITE_BASE, (base >> 8) as u32),
            (reg::DB_DEPTH_SIZE, 7 | (7 << 11)),
            (reg::DB_DEPTH_SLICE, 63),
            (reg::DB_DEPTH_VIEW, 0),
            (reg::CB_TARGET_MASK, if colour { 15 } else { 0 }),
        ],
    );
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &Map {
            va: base,
            size: 8192,
            attr: GPU_READ | GPU_WRITE,
            backing: 4,
            backing_offset: 0,
        },
        2,
    )));
    // Uniform 0.25 in D16, independent of the tiled address permutation.
    dump.records.push(Record::Page {
        id: 4,
        offset: 0,
        bytes: 0x4000u16.to_le_bytes().repeat(4096),
    });
    dump.records.push(submit);
    dump
}

#[test]
fn setup_d16_depth_only_and_colour_state_and_modules_validate() {
    use opgpu_drawstate::state::{self, DrawPacket};
    for control in [0x76, 0x16, 0x52, 0x22] {
        for colour in [false, true] {
            let dump = setup_depth_fixture(control, colour);
            let (runtime, _, states) = rectangle_capture_states(&dump);
            let d = states.last().unwrap();
            let (r, p, _) = rectangle_capture_snapshots(&dump).2.pop().unwrap();
            assert_eq!(
                opgpu_runtime::draw::DrawEngine::state_refusal(
                    &r,
                    &p,
                    DrawPacket {
                        kind: d.draw.kind,
                        count: d.draw.count,
                        initiator: d.draw.initiator,
                        predicate: false
                    }
                ),
                None
            );
            let s = opgpu_surface::resolve::depth_plane(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                &d.depth.target.unwrap(),
            )
            .unwrap();
            assert_eq!(s.bytes, 8192);
            assert_eq!(s.levels[0].layout.surface().element_bytes, 2);
            assert!(runtime.draws.is_none());
            assert_eq!(
                state::derive(
                    &r,
                    &p,
                    DrawPacket {
                        kind: d.draw.kind,
                        count: 3,
                        initiator: 2,
                        predicate: false
                    }
                )
                .depth
                .depth_func(),
                (control >> 4) & 7
            );
            compile_frame(dump);
        }
    }
}

fn setup_padded_buffer_fixture(dynamic: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    let mut dump = setup_depth_fixture(0x76, false);
    if dynamic {
        // Authored descriptor at +768; only the descriptor, never the scalar
        // pointer used to fetch it, contains the non-address bits.
        let descriptor = [
            0x4200,
            1 | 0xa5 << 8 | 16 << 16,
            3,
            0x20000000 | 14 << 15 | 7 << 12 | 0xfac,
        ];
        page_mut(&mut dump, 0)[768..784].copy_from_slice(&opgpu_pm4::words::to_bytes(&descriptor));
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0, 0x4300);
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 1, 1);
        let vs = [
            0xc0820100, 0xbf8c007f, 0xe00c2000, 0x80010400, 0xbf8c0f70, 0xf80008cf, 0x07060504,
            0xbf810000,
        ];
        page_mut(&mut dump, 0)[..vs.len() * 4].copy_from_slice(&opgpu_pm4::words::to_bytes(&vs));
    } else {
        edit_register(
            &mut dump,
            reg::SPI_SHADER_USER_DATA_VS_0 + 1,
            1 | 0xa5 << 8 | 16 << 16,
        );
    }
    dump
}

#[test]
fn setup_padded_buffer_depth_vertices_and_modules_validate() {
    let control = interpret_vertices(setup_depth_fixture(0x76, false), true);
    for dynamic in [false, true] {
        let dump = setup_padded_buffer_fixture(dynamic);
        assert_eq!(interpret_vertices(dump.clone(), true), control);
        compile_frame(dump);
    }
}

#[test]
#[ignore = "requires headless Vulkan; non-address V# bits in direct/loaded descriptors preserve depth-only writes"]
fn setup_padded_buffer_depth_gpu_matches_unpadded_writes() {
    let run = |dump: opgpu_runtime::dump::Dump| {
        let mut runtime = Runtime::default();
        runtime.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert!(summaries.iter().all(|s| s.skipped_draws == 0));
        assert_eq!(summaries.iter().map(|s| s.executed_draws).sum::<u64>(), 1);
        assert!(runtime.draws.as_ref().unwrap().refusals.is_empty());
        assert_label_and_interrupt(&out);
        let mut depth = vec![0; 8192];
        runtime
            .mappings
            .read(&pages, 2, 0x1_0004_0000, &mut depth)
            .unwrap();
        depth
    };
    let control = run(setup_depth_fixture(0x76, false));
    assert!(control
        .as_chunks::<2>()
        .0
        .iter()
        .any(|p| *p == 0x8000u16.to_le_bytes()));
    for dynamic in [false, true] {
        assert_eq!(run(setup_padded_buffer_fixture(dynamic)), control);
    }
}

#[test]
#[ignore = "requires headless Vulkan; D16 comparisons/writeback, depth-only passes, padding and ordered EOP"]
fn setup_d16_gpu_comparisons_and_depth_only_writeback() {
    use opgpu_drawstate::state::Stage;
    for colour in [true, false] {
        for compare in 0..8 {
            let dump = setup_depth_fixture((compare << 4) | 6, colour);
            let (_, _, states) = rectangle_capture_states(&dump);
            let d = states.last().unwrap();
            assert!(d.shader(Stage::Ps).is_some());
            let surface = opgpu_surface::resolve::depth_plane(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                &d.depth.target.unwrap(),
            )
            .unwrap();
            let mut runtime = Runtime::default();
            runtime.draws = Some(Default::default());
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert_eq!(summaries[0].executed_draws, 1);
            assert_eq!(summaries[0].skipped_draws, 0);
            assert_label_and_interrupt(&out);
            let pass = [false, false, false, false, true, true, true, true][compare as usize]; // 0.5 vs 0.25
            let mut depth = vec![0; 8192];
            runtime
                .mappings
                .read(&pages, 2, surface.base, &mut depth)
                .unwrap();
            for (x, y, covered) in [(8, 55, true), (55, 8, false)] {
                let at = surface.levels[0].layout.offset(x, y, 0) as usize;
                let got = u16::from_le_bytes(depth[at..at + 2].try_into().unwrap());
                let expected = if pass && covered { 0x8000 } else { 0x4000 };
                assert!(
                    (i32::from(got) - expected).abs() <= 1,
                    "compare={compare} colour={colour} ({x},{y}) depth={got}"
                );
            }
            let (_, _, baseline) = rectangle_capture_states(&fixture::fixture());
            let colour_surface = opgpu_surface::resolve::color_target(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                &baseline[0].targets[0],
            )
            .unwrap();
            let mut bytes = vec![0; 16384];
            runtime
                .mappings
                .read(&pages, 2, fixture::TARGET, &mut bytes)
                .unwrap();
            let at = colour_surface.levels[0].layout.offset(8, 55, 0) as usize;
            if colour && pass {
                assert_eq!(&bytes[at..at + 4], &[0, 255, 128, 255]);
            } else {
                assert_eq!(&bytes[at..at + 4], &[17; 4]);
            }
        }
    }
}

fn setup_1d_float_fixture(filtered: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = textured_size_fixture(filtered, 8, 64, 1);
    let mut t: Vec<_> = page_mut(&mut dump, 0)[3072..3104]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    t[1] = 12 << 20 | 7 << 26;
    t[3] = (t[3] & 0x0fff_ffff) | 8 << 28;
    page_mut(&mut dump, 0)[3072..3104].copy_from_slice(&to_bytes(&t));
    let texture = page_mut(&mut dump, 3);
    texture.resize(512, 0);
    for x in 0..64 {
        let half = [0u16, 0x3400, 0x3800, 0x3c00];
        for (k, v) in [half[x % 4], half[(x / 4) % 4], half[(x / 16) % 4], 0x3c00]
            .into_iter()
            .enumerate()
        {
            texture[x * 8 + k * 2..x * 8 + k * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
    }
    // The MAP's extent is authored for the original RGBA8 allocation.
    for record in &mut dump.records {
        if let opgpu_runtime::dump::Record::Message(m) = record {
            if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 3u32.to_le_bytes() {
                m[28..36].copy_from_slice(&512u64.to_le_bytes());
            }
        }
    }
    dump
}

#[test]
fn setup_1d_half_float_and_unparameterized_fragcoord_modules_validate() {
    for filtered in [false, true] {
        compile_frame(setup_1d_float_fixture(filtered));
    }
    // Captured background has NUM_INTERP=0 but uses launch pixel coordinates.
    let mut dump = fixture::fixture();
    use opgpu_drawstate::regs::reg;
    inject_setup_context(
        &mut dump,
        &[
            (reg::SPI_PS_INPUT_ENA, 0x302),
            (reg::SPI_PS_INPUT_ADDR, 0x302),
        ],
    );
    // exp mrt0 v2,v3,0,1: explicitly read both pixel-position launch VGPRs.
    let code = [
        0x7e000302, 0x7e020303, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
    ];
    page_mut(&mut dump, 0)[256..256 + code.len() * 4]
        .copy_from_slice(&opgpu_pm4::words::to_bytes(&code));
    compile_frame(dump);
}

#[test]
#[ignore = "requires headless Vulkan; 1D RGBA16F nearest/linear samples against CPU, ignoring the absent Y coordinate"]
fn setup_1d_half_float_gpu_matches_cpu() {
    for filtered in [false, true] {
        let dump = setup_1d_float_fixture(filtered);
        let (initial, pages, states) = rectangle_capture_states(&dump);
        let probes = draw_probe::colours(&initial.mappings, &pages, states.last().unwrap());
        let pixels = execute_synthetic_pixels(dump);
        assert!(probes.probes > 100);
        for point in probes.points {
            let at = ((point.xy[1] * 64 + point.xy[0]) * 4) as usize;
            for (k, c) in [2, 1, 0, 3].into_iter().enumerate() {
                assert!((pixels[at + k] as f32 - point.rgba[c].clamp(0., 1.) * 255.).abs() <= 1.);
            }
        }
    }
}

fn setup_rgba_feedback_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    let mut dump = resident_texture_feedback_fixture();
    edit_register(&mut dump, reg::CB_COLOR0_INFO, 0x8028);
    edit_register(&mut dump, reg::CB_COLOR0_ATTRIB, 14);
    edit_register(&mut dump, reg::CB_COLOR0_PITCH, 15);
    edit_register(&mut dump, reg::CB_COLOR0_SLICE, 127);
    // NORMAL macro-tiled RGBA target, sampled as a 64x64 view in a 128-pixel
    // allocation pitch. The right-hand padding must survive both draws.
    let t = [
        (fixture::TARGET >> 8) as u32,
        10 << 20,
        63 | 63 << 14,
        0xfac | 14 << 20 | 9 << 28,
        127 << 13,
        0,
        0,
        0,
    ];
    page_mut(&mut dump, 0)[3072..3104].copy_from_slice(&opgpu_pm4::words::to_bytes(&t));
    page_mut(&mut dump, 2).resize(32768, 17);
    for record in &mut dump.records {
        if let opgpu_runtime::dump::Record::Message(m) = record {
            if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 2u32.to_le_bytes() {
                m[28..36].copy_from_slice(&32768u64.to_le_bytes());
            }
        }
    }
    dump
}

#[test]
fn setup_rgba_render_target_feedback_modules_validate() {
    compile_frame(setup_rgba_feedback_fixture());
}

#[test]
#[ignore = "requires headless Vulkan; RGBA offscreen target sampled through T#, channel order and resident publication"]
fn setup_rgba_render_target_gpu_feedback_preserves_channel_order() {
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let dump = setup_rgba_feedback_fixture();
    let (_, _, states) = rectangle_capture_states(&dump);
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states.last().unwrap().targets[0],
    )
    .unwrap();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 2);
    assert_eq!(summaries[0].skipped_draws, 0);
    let mut tiled = vec![0; surface.bytes as usize];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut tiled)
        .unwrap();
    let mut pixels = vec![0; 128 * 64 * 4];
    surface.levels[0]
        .layout
        .detile(&tiled, 128, 64, 1, &mut pixels)
        .unwrap();
    for y in 0..64 {
        for x in 0..128 {
            let at = (y * 128 + x) * 4;
            assert_eq!(
                &pixels[at..at + 4],
                if x < 64 {
                    &[128, 255, 0, 255]
                } else {
                    &[17; 4]
                }
            );
        }
    }
    assert_eq!(runtime.draws.as_ref().unwrap().feedback_retries, 1);
    assert_label_and_interrupt(&out);
}

#[test]
fn setup_no_output_draw_is_explicitly_refused_and_preserves_memory() {
    let mut dump = fixture::fixture();
    edit_register(&mut dump, opgpu_drawstate::regs::reg::CB_TARGET_MASK, 0);
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 0);
    assert_eq!(summaries[0].skipped_draws, 1);
    assert_eq!(
        runtime.draws.as_ref().unwrap().refusals["skipped_no_output_contract"],
        1
    );
    let mut pixels = vec![0; 16384];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert!(pixels.iter().all(|b| *b == 17));
    assert_label_and_interrupt(&out);
}

#[test]
#[ignore = "requires OPGPU_SETUP_LAYOUTS_DIR and headless Vulkan; complete setup captures; only explicit no-output refusals; colour/depth memory checked at every LABEL"]
fn private_setup_submissions_gpu_check_admission_and_label_ordering() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("OPGPU_SETUP_LAYOUTS_DIR").expect("set OPGPU_SETUP_LAYOUTS_DIR"),
    );
    for name in [
        "draw-textures-03.opgpdump",
        "draw-textures-05.opgpdump",
        "draw-textures-07.opgpdump",
    ] {
        let dump =
            opgpu_runtime::dump::Dump::decode(&std::fs::read(dir.join(name)).unwrap()).unwrap();
        let (runtime, _, out, summaries) = replay_with_target_checks_at_labels(&dump);
        let engine = runtime.draws.as_ref().unwrap();
        assert!(
            engine
                .refusals
                .keys()
                .all(|&r| r == "skipped_no_output_contract"),
            "{name}: {:?}",
            engine.refusals
        );
        assert!(summaries.iter().any(|s| s.executed_draws > 0));
        assert_eq!(
            summaries.iter().map(|s| s.skipped_draws).sum::<u64>(),
            engine
                .refusals
                .get("skipped_no_output_contract")
                .copied()
                .unwrap_or(0)
        );
        assert!(matches!(
            out.events.last(),
            Some(Event::SubmitComplete { .. })
        ));
        eprintln!(
            "setup GPU {name}: draws={} textures={} no_output_refusals={} readbacks={}",
            engine.executed,
            engine.textured_executed,
            engine
                .refusals
                .get("skipped_no_output_contract")
                .copied()
                .unwrap_or(0),
            engine.target_readbacks
        );
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_LAYOUTS_DIR; execute captured depth-only and colour/depth vertices on CPU"]
fn private_setup_vertex_memory_without_gpu() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("OPGPU_SETUP_LAYOUTS_DIR").expect("set OPGPU_SETUP_LAYOUTS_DIR"),
    );
    let mut draws = 0;
    let mut vertices = 0;
    for name in (0..8).map(|n| format!("draw-textures-{n:02}.opgpdump")) {
        let dump =
            opgpu_runtime::dump::Dump::decode(&std::fs::read(dir.join(&name)).unwrap()).unwrap();
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        for d in states {
            if d.depth.depth_test() {
                vertices += draw_probe::vertex_memory(&runtime.mappings, &pages, &d);
                draws += 1;
            }
        }
        eprintln!("{name}: cumulative {draws} draws, {vertices} distinct vertices completed");
    }
    assert!(draws > 0 && vertices > 0);
}

#[test]
#[ignore = "requires headless Vulkan; mesh blend uses the RGB factors for alpha when SEPARATE_ALPHA_BLEND is disabled"]
fn setup_blend_gpu_distinguishes_shared_and_separate_alpha_factors() {
    let separate = execute_synthetic_pixels(rectangle_fixture(false, false, false, false));
    let mut dump = rectangle_fixture(false, false, false, false);
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::CB_BLEND0_CONTROL,
        0x40000504,
    );
    let shared = execute_synthetic_pixels(dump);
    for (a, b) in separate
        .as_chunks::<4>()
        .0
        .iter()
        .zip(shared.as_chunks::<4>().0.iter())
    {
        assert_eq!(&a[..3], &b[..3]);
        assert!((i32::from(a[3]) - 137).abs() <= 1);
        assert!((i32::from(b[3]) - 72).abs() <= 1);
    }
}

fn setup_background_refresh_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = setup_1d_float_fixture(false);
    for record in &mut dump.records {
        if let opgpu_runtime::dump::Record::Message(m) = record {
            if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 3u32.to_le_bytes() {
                m[36..40].copy_from_slice(
                    &(opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE).to_le_bytes(),
                );
            }
        }
    }
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let draw = words[at - 3..at].to_vec();
        let mut extra = vec![pkt3(opcode::WRITE_DATA, 130, false), 5 << 8, 0x30000, 1];
        for _ in 0..64 {
            extra.extend([0, 0x3c00_0000]);
        }
        extra.extend(draw);
        words.splice(at..at, extra);
    });
    dump
}

#[test]
fn setup_background_refresh_modules_validate() {
    compile_frame(setup_background_refresh_fixture());
}

#[test]
#[ignore = "requires headless Vulkan; full-screen 1D background erases previous opaque/scrolling content after a texture update"]
fn setup_background_gpu_refresh_erases_previous_frame_content() {
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = setup_background_refresh_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 2);
    assert_eq!(summaries[0].skipped_draws, 0);
    let mut pixels = vec![0; 16384];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 0, 0, 255]),
        "previous frame content survived the background refresh"
    );
    assert!(matches!(
        out.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
}

#[test]
#[ignore = "requires headless Vulkan; timestamp is sampled only after completed target pixels have reached guest RAM"]
fn setup_timestamp_gpu_samples_after_target_writeback() {
    use opgpu_runtime::{dump::Record, Backing};
    use std::{cell::RefCell, rc::Rc};
    #[derive(Clone)]
    struct Shared(Rc<RefCell<PageImages>>);
    impl Backing for Shared {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.0.borrow().check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, b: &mut [u8]) -> Result<(), String> {
            self.0.borrow().read(id, off, b)
        }
        fn write(&mut self, id: u32, off: u64, b: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().write(id, off, b)
        }
    }
    struct CompletedClock(Shared, usize);
    impl opgpu_runtime::clock::Clock for CompletedClock {
        fn elapsed_ns(&mut self) -> u128 {
            let mut pixels = vec![0; 16384];
            self.0.read(2, 0, &mut pixels).unwrap();
            assert!(
                pixels.iter().any(|b| *b != 17),
                "timestamp sampled before completed pixels were published"
            );
            self.1 += 1;
            1_000_000
        }
    }
    let mut dump = fixture::fixture();
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| {
                w == opgpu_pm4::header::pkt3(opgpu_pm4::opcode::EVENT_WRITE_EOP, 4, false)
            })
            .unwrap();
        words[at + 3] = (words[at + 3] & !(7 << 29)) | 4 << 29;
    });
    let Some(Record::Message(command)) = dump.records.pop() else {
        panic!("submit")
    };
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    runtime.draws = Some(Default::default());
    let mut backing = Shared(Rc::new(RefCell::new(pages)));
    let mut clock = CompletedClock(backing.clone(), 0);
    let mut output = Output::default();
    opgpu_runtime::dump::execute_message(
        &mut runtime,
        &mut backing,
        &command,
        &mut clock,
        &mut output,
    )
    .unwrap();
    assert!(clock.1 >= 1);
    assert!(matches!(
        output.events.as_slice(),
        [
            Event::Label {
                value: 27_001,
                int_sel: 2,
                ..
            },
            Event::SubmitComplete { .. }
        ]
    ));
}

#[test]
#[ignore = "requires headless Vulkan; depth-only prepass then EQUAL read-only colour pass over the same tiled D16 allocation"]
fn setup_d16_gpu_prepass_equal_colour_pass_shares_guest_depth() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = setup_depth_fixture(0x76, false);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let draw = words[at - 3..at].to_vec();
        let mut extra = vec![
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::DB_DEPTH_CONTROL - 0xa000,
            0x22,
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::CB_TARGET_MASK - 0xa000,
            15,
        ];
        extra.extend(draw);
        words.splice(at..at, extra);
    });
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 2);
    assert_eq!(summaries[0].skipped_draws, 0);
    let mut pixels = vec![0; 16384];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert_eq!(
        &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4],
        &[0, 255, 128, 255]
    );
    assert_eq!(&pixels[(8 * 64 + 55) * 4..(8 * 64 + 56) * 4], &[17; 4]);
    assert_label_and_interrupt(&out);
}

// Authored scalar-buffer descriptor loads: the padded V# points to the same
// mapped T#/S# table for every value of its unused bits 8..15.
fn setup_texture_buffer_descriptor_fixture(padding: u32) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    let mut dump = textured_fixture(false, 13);
    let page = page_mut(&mut dump, 0);
    // Four user SGPRs move PrimMask from s2 to s4. Preserve it in M0
    // before the descriptor loads overwrite s[0:11]. Reading s2 here
    // would put the V#'s num_records (48) into M0 and fault VINTRP.
    page[256 + 4..256 + 8].copy_from_slice(&0xbefc0304u32.to_le_bytes());
    // s_buffer_load_dwordx4 s[8:11], s[0:3], 8;
    // s_buffer_load_dwordx8 s[0:7], s[0:3], 0.
    page[256 + 2 * 4..256 + 4 * 4]
        .copy_from_slice(&opgpu_pm4::words::to_bytes(&[0xc2840108, 0xc2c00100]));
    edit_register(&mut dump, reg::SPI_SHADER_PGM_RSRC2_PS, 8);
    edit_register(
        &mut dump,
        reg::SPI_SHADER_USER_DATA_PS_0 + 1,
        1 | padding << 8,
    );
    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_PS_0 + 2, 48);
    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_PS_0 + 3, 0);
    dump
}

#[test]
fn setup_texture_discovery_ignores_liverpool_buffer_base_padding() {
    use opgpu_drawstate::state::Stage;
    let mut expected = None;
    for padding in [0, 0x70, 0xff] {
        let dump = setup_texture_buffer_descriptor_fixture(padding);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let ps = states.last().unwrap().shader(Stage::Ps).unwrap();
        let p = opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, ps.addr).unwrap();
        assert_eq!(
            p.insts
                .iter()
                .filter(|(_, i)| i.name().starts_with("s_buffer_load"))
                .count(),
            2
        );
        let bindings =
            opgpu_runtime::textures::discover(&runtime.mappings, &pages, 2, ps, &p, &[]).unwrap();
        let raw: Vec<_> = bindings
            .values()
            .flat_map(|b| b.resources.iter().map(|r| r.words().to_vec()))
            .collect();
        if let Some(expected) = &expected {
            assert_eq!(&raw, expected);
        } else {
            assert!(!raw.is_empty());
            expected = Some(raw);
        }
        compile_frame(dump);
    }
}

#[test]
fn setup_texture_buffer_descriptor_cpu_preserves_prim_mask_and_matches_pointer_loads() {
    use opgpu_drawstate::{launch::SgprInput, state::Stage};
    use opgpu_gcn::{
        cfg::{Kind, Program},
        decode::Format,
        interp::{self, Env, MemFault, Memory, Wave},
    };
    struct Mem<'a>(&'a opgpu_runtime::Mappings, &'a PageImages);
    impl Memory for Mem<'_> {
        fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
            self.0.read(self.1, 2, va, out).map_err(|_| MemFault)
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
    }
    let (runtime, pages, states) = rectangle_capture_states(&textured_fixture(false, 13));
    let expected = draw_probe::colours(&runtime.mappings, &pages, states.last().unwrap());
    assert!(expected.probes > 0 && expected.samples > 0);
    for padding in [0, 0x70, 0xff] {
        let dump = setup_texture_buffer_descriptor_fixture(padding);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let ps = d.shader(Stage::Ps).unwrap();
        let launch = d.launch(Stage::Ps).unwrap();
        assert_eq!(launch.user_sgprs, 4);
        assert_eq!(launch.sgpr(SgprInput::PrimMask), Some(4));
        let p = opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, ps.addr).unwrap();
        let first_interp = p
            .insts
            .iter()
            .find(|(_, i)| i.format == Format::Vintrp)
            .unwrap()
            .0;
        let mut bytes = vec![0; first_interp * 4];
        runtime
            .mappings
            .read(&pages, 2, ps.addr, &mut bytes)
            .unwrap();
        let mut prefix: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        prefix.push(0xbf810000); // s_endpgm, just before the first VINTRP.
        for broken in [false, true] {
            let mut code = prefix.clone();
            if broken {
                code[1] = 0xbefc0302;
            } // Former fixture: m0 <- num_records.
            let p = Program::build(&code, Kind::Shader).unwrap();
            let mut w = Wave {
                exec: 15,
                mode: 0x1c0,
                ..Default::default()
            };
            w.sgpr[..4].copy_from_slice(&ps.user_data[..4]);
            interp::run(
                &mut w,
                &p,
                &mut Env {
                    code_va: ps.addr,
                    subroutines: &Default::default(),
                    memory: &mut Mem(&runtime.mappings, &pages),
                    images: None,
                    max_instructions: 100,
                    memtime: 0,
                },
            )
            .unwrap();
            assert_eq!(w.m0, if broken { 48 } else { 0 });
            let mut descriptors = vec![0; 48];
            runtime
                .mappings
                .read(&pages, 2, 0x1_0000_4c00, &mut descriptors)
                .unwrap();
            let words: Vec<_> = descriptors
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect();
            assert_eq!(&w.sgpr[..8], &words[..8]);
            assert_eq!(&w.sgpr[8..12], &words[8..12]);
        }
        // Execute the full PS too: discovery and SPIR-V validation alone did
        // not exercise M0 or interpolation in the original regression.
        let actual = draw_probe::colours(&runtime.mappings, &pages, d);
        assert_eq!(actual.samples, expected.samples);
        assert_eq!(actual.points.len(), expected.points.len());
        for (a, e) in actual.points.iter().zip(&expected.points) {
            assert_eq!(a.xy, e.xy);
            assert_eq!(a.rgba, e.rgba);
        }
    }
}

#[test]
fn setup_no_output_unsupported_shader_and_unmapped_vertex_reads_remain_refusals() {
    use opgpu_drawstate::regs::reg;
    for bad_shader in [false, true] {
        let mut dump = fixture::fixture();
        edit_register(&mut dump, reg::CB_TARGET_MASK, 0);
        if bad_shader {
            // s_memtime s[0:1] is unsupported by the graphics ABI.
            page_mut(&mut dump, 0)[256..260].copy_from_slice(&0xc7800000u32.to_le_bytes());
        } else {
            edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0, 0xdead0000);
        }
        let mut runtime = Runtime::default();
        runtime.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let sums = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert_eq!((sums[0].executed_draws, sums[0].skipped_draws), (0, 1));
        assert!(out.actions.contains(&"skipped_no_output_contract"));
        assert!(!out.actions.contains(&"draw_executed"));
        assert_label_and_interrupt(&out);
    }
}

#[test]
fn setup_depth_before_shader_modules_declare_early_tests_only_for_ps() {
    use opgpu_drawstate::state::Stage;
    use opgpu_gcn_spirv::rspirv::{dr::Operand, spirv::ExecutionMode};
    for early in [false, true] {
        let mut dump = setup_depth_fixture(0x76, true);
        inject_setup_context(
            &mut dump,
            &[(
                opgpu_drawstate::regs::reg::DB_SHADER_CONTROL,
                if early { 1 << 12 } else { 0 },
            )],
        );
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        for shader in &d.shaders {
            let p = opgpu_runtime::draw::read_program(&runtime.mappings, &pages, 2, shader.addr)
                .unwrap();
            let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
                shader.clone(),
                d.launch(shader.stage).unwrap(),
                d.io.col_format,
                true,
            )
            .with_io(d.io)
            .with_depth_before_shader(d.depth.shader_control & (1 << 12) != 0);
            let words = opgpu_gcn_spirv::compile(&p, &mut abi).unwrap();
            validate(&words, "depth-before-shader");
            let module = opgpu_gcn_spirv::rspirv::dr::load_words(words).unwrap();
            assert_eq!(
                module.execution_modes.iter().any(|i| i.operands.get(1)
                    == Some(&Operand::ExecutionMode(ExecutionMode::EarlyFragmentTests))),
                early && shader.stage == Stage::Ps
            );
        }
    }
}

#[derive(Clone)]
struct LabelPages(std::rc::Rc<std::cell::RefCell<PageImages>>);
impl opgpu_runtime::Backing for LabelPages {
    fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
        opgpu_runtime::Backing::check(&*self.0.borrow(), id, off, n, w)
    }
    fn read(&self, id: u32, off: u64, b: &mut [u8]) -> Result<(), String> {
        opgpu_runtime::Backing::read(&*self.0.borrow(), id, off, b)
    }
    fn write(&mut self, id: u32, off: u64, b: &[u8]) -> Result<(), String> {
        opgpu_runtime::Backing::write(&mut *self.0.borrow_mut(), id, off, b)
    }
}
struct LabelTargets {
    backing: LabelPages,
    spans: Vec<Vec<(u32, u64, usize)>>,
    snapshots: Vec<Vec<u64>>,
    expected: Option<std::collections::VecDeque<Vec<u64>>>,
    output: Output,
}
impl Sink for LabelTargets {
    fn event(&mut self, event: Event) {
        use opgpu_runtime::Backing;
        if matches!(event, Event::Label { .. }) {
            let hashes = self
                .spans
                .iter()
                .map(|spans| {
                    let mut hash = 0xcbf29ce484222325u64;
                    for &(id, off, len) in spans {
                        let mut bytes = vec![0; len];
                        self.backing.read(id, off, &mut bytes).unwrap();
                        for byte in bytes {
                            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                        }
                    }
                    hash
                })
                .collect::<Vec<_>>();
            if let Some(expected) = &mut self.expected {
                assert_eq!(
                    hashes,
                    expected.pop_front().expect("unexpected LABEL"),
                    "colour/depth memory when {event:?} is emitted"
                );
            }
            self.snapshots.push(hashes);
        }
        self.output.event(event);
    }
    fn log(&mut self, record: Log) {
        self.output.log(record);
    }
}

// The reference forces completed target publication at a submit boundary after
// every draw. Its LABEL snapshots are therefore independent of flushing at LABEL.
// The candidate uses the original unsplit submission, and checks guest memory
// synchronously inside *every* LABEL callback, including depth-only passes.
fn replay_with_target_checks_at_labels(
    dump: &opgpu_runtime::dump::Dump,
) -> (Runtime, LabelPages, Output, Vec<opgpu_runtime::Summary>) {
    use opgpu_pm4::{Item, Walker};
    use opgpu_runtime::{
        dump::{self, Record},
        Ib,
    };
    let (mapped, _, states) = rectangle_capture_states(dump);
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let mut ranges = std::collections::BTreeSet::new();
    for d in &states {
        for t in &d.targets {
            let s = opgpu_surface::resolve::color_target(&tables, t).unwrap();
            ranges.insert((s.base, s.bytes as usize));
        }
        if d.depth.depth_test() {
            let s = opgpu_surface::resolve::depth_plane(&tables, &d.depth.target.unwrap()).unwrap();
            ranges.insert((s.base, s.bytes as usize));
        }
    }
    assert!(!ranges.is_empty());
    let spans: Vec<_> = ranges
        .into_iter()
        .map(|(va, n)| mapped.mappings.read_segments(2, va, n).unwrap())
        .collect();
    let mut expected = None;
    let mut result = None;
    for split in [true, false] {
        let mut runtime = Runtime::default();
        runtime.draws = Some(Default::default());
        let mut pages = LabelPages(Default::default());
        let mut sink = LabelTargets {
            backing: pages.clone(),
            spans: spans.clone(),
            snapshots: Vec::new(),
            expected: expected.take(),
            output: Output::default(),
        };
        let mut summaries = Vec::new();
        for record in &dump.records {
            match record {
                Record::Page { id, offset, bytes } => pages
                    .0
                    .borrow_mut()
                    .insert(*id, *offset, bytes.clone())
                    .unwrap(),
                Record::Expected(_) => (),
                Record::Message(bytes) => {
                    if split {
                        if let Some(Ok((
                            _,
                            opgpu_vhost::proto::Message::Submit {
                                ctx,
                                queue,
                                submit_id,
                                flip_token,
                                packets,
                            },
                        ))) = opgpu_vhost::proto::Message::parse(bytes)
                        {
                            for ib in packets {
                                let mut code = vec![0; ib.dwords as usize * 4];
                                runtime
                                    .mappings
                                    .read(&pages, ctx, ib.va, &mut code)
                                    .unwrap();
                                let mut cuts = Vec::new();
                                for item in Walker::new(&code, ib.va) {
                                    assert!(!item.is_terminal());
                                    assert!(
                                        item.jump().is_none(),
                                        "label reference requires unnested IBs"
                                    );
                                    if let Item::Type3 { va, header, ref op } = item {
                                        if opgpu_drawstate::state::DrawPacket::from_op(header, op)
                                            .is_some()
                                        {
                                            cuts.push(
                                                ((va - ib.va) / 4) as u32
                                                    + 1
                                                    + header.body_len() as u32,
                                            );
                                        }
                                    }
                                }
                                cuts.push(ib.dwords);
                                cuts.dedup();
                                let mut start = 0;
                                for end in cuts {
                                    let s = opgpu_runtime::Submit {
                                        ctx,
                                        queue,
                                        submit_id,
                                        flip_token,
                                        flags: 0,
                                        ibs: vec![Ib {
                                            va: ib.va + u64::from(start) * 4,
                                            dwords: end - start,
                                            kind: ib.kind,
                                        }],
                                    };
                                    summaries.push(
                                        runtime
                                            .submit(&s, &mut pages, &mut Time, &mut sink)
                                            .unwrap(),
                                    );
                                    start = end;
                                }
                            }
                            continue;
                        }
                    }
                    if let Some(s) =
                        dump::execute_message(&mut runtime, &mut pages, bytes, &mut Time, &mut sink)
                            .unwrap()
                    {
                        summaries.push(s);
                    }
                }
            }
        }
        if split {
            assert!(!sink.snapshots.is_empty());
            expected = Some(sink.snapshots.into());
        } else {
            assert!(sink.expected.as_ref().unwrap().is_empty(), "missing LABELs");
            result = Some((runtime, pages, sink.output, summaries));
        }
    }
    result.unwrap()
}

fn setup_killed_fragments_depth_fixture(early: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_runtime::dump::Record;
    let depth_dump = setup_depth_fixture(0x76, true);
    let (_, _, depth_states) = rectangle_capture_states(&depth_dump);
    let t = depth_states[0].depth.target.unwrap();
    let mut dump = textured_fixture(true, 13);
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_DEPTH_CONTROL, 0x76),
            (reg::DB_Z_INFO, t.z_info),
            (reg::DB_STENCIL_INFO, t.stencil_info),
            (reg::DB_DEPTH_INFO, t.depth_info),
            (reg::DB_Z_READ_BASE, t.z_read_base),
            (reg::DB_Z_WRITE_BASE, t.z_write_base),
            (reg::DB_DEPTH_SIZE, t.size),
            (reg::DB_DEPTH_SLICE, t.slice),
            (reg::DB_DEPTH_VIEW, t.view),
            (
                reg::DB_SHADER_CONTROL,
                (1 << 6) | if early { 1 << 12 } else { 0 },
            ),
        ],
    );
    let submit = dump.records.pop().unwrap();
    for record in depth_dump.records {
        let include = match &record {
            Record::Page { id: 4, .. } => true,
            Record::Message(b) => {
                b.len() == 52 && b[6..8] == 0x20u16.to_le_bytes() && b[40..44] == 4u32.to_le_bytes()
            }
            _ => false,
        };
        if include {
            dump.records.push(record);
        }
    }
    dump.records.push(submit);
    dump
}

#[test]
fn setup_killed_fragments_depth_modules_validate() {
    for early in [false, true] {
        compile_frame(setup_killed_fragments_depth_fixture(early));
    }
}

#[test]
#[ignore = "requires headless Vulkan; textured OpKill preserves early D16 writes, late tests suppress them; checks both targets in every LABEL callback"]
fn setup_depth_before_shader_gpu_killed_fragments_and_label_ordering() {
    for early in [false, true] {
        let dump = setup_killed_fragments_depth_fixture(early);
        let (_, _, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let (runtime, pages, out, sums) = replay_with_target_checks_at_labels(&dump);
        assert_eq!(sums.iter().map(|s| s.executed_draws).sum::<u64>(), 1);
        assert!(runtime.draws.as_ref().unwrap().refusals.is_empty());
        assert_label_and_interrupt(&out);
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let depth = opgpu_surface::resolve::depth_plane(&tables, &d.depth.target.unwrap()).unwrap();
        let colour = opgpu_surface::resolve::color_target(&tables, &d.targets[0]).unwrap();
        let mut z = vec![0; depth.bytes as usize];
        let mut rgba = vec![0; colour.bytes as usize];
        runtime
            .mappings
            .read(&pages, 2, depth.base, &mut z)
            .unwrap();
        runtime
            .mappings
            .read(&pages, 2, colour.base, &mut rgba)
            .unwrap();
        for x in [8, 55] {
            let at = depth.levels[0].layout.offset(x, 8, 0) as usize;
            let actual = u16::from_le_bytes(z[at..at + 2].try_into().unwrap());
            let expected = if early || x < 32 { 0x8000 } else { 0x4000 };
            assert!(
                (i32::from(actual) - expected).abs() <= 1,
                "early={early} x={x} depth={actual}"
            );
            let at = colour.levels[0].layout.offset(x, 8, 0) as usize;
            if x >= 32 {
                assert_eq!(&rgba[at..at + 4], &[17; 4]);
            } else {
                assert_ne!(&rgba[at..at + 4], &[17; 4]);
            }
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; texture discovery and execution read T#/S# through padded V#"]
fn setup_texture_buffer_descriptor_gpu_ignores_padding() {
    let expected = execute_synthetic_pixels(textured_fixture(false, 13));
    for padding in [0, 0x70, 0xff] {
        assert_eq!(
            execute_synthetic_pixels(setup_texture_buffer_descriptor_fixture(padding)),
            expected
        );
    }
}

#[test]
#[ignore = "requires headless Vulkan; Error followed by a valid draw, visible pixels, SubmitComplete and FlipDone on the same context"]
fn setup_gpu_fault_then_valid_draw_and_flip_recovers() {
    use opgpu_runtime::{
        dump::{self, Record},
        Backing, Ib, Submit,
    };
    let mut fixture = fixture::fixture();
    let Some(Record::Message(mut good)) = fixture.records.pop() else {
        panic!("submit")
    };
    good[24..32].copy_from_slice(&2u64.to_le_bytes());
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let mut output = Output::default();
    fixture
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    runtime.draws = Some(Default::default());
    pages
        .write(
            1,
            4096,
            &opgpu_pm4::header::pkt3(opgpu_pm4::opcode::NOP, 0, false).to_le_bytes(),
        )
        .unwrap();
    let bad = Submit {
        ctx: 2,
        queue: 0,
        submit_id: 1,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: 0x1_0000_9000,
            dwords: 1,
            kind: 0,
        }],
    };
    assert!(matches!(
        runtime.submit(&bad, &mut pages, &mut Time, &mut output),
        Err(opgpu_runtime::Fault::BadPacket { .. })
    ));
    assert!(matches!(
        output.events.as_slice(),
        [Event::Error {
            ctx: 2,
            submit_id: 1,
            ..
        }]
    ));
    dump::execute_message(&mut runtime, &mut pages, &good, &mut Time, &mut output).unwrap();
    assert_eq!(runtime.draws.as_ref().unwrap().executed, 1);
    let mut pixels = vec![0; 16384];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert!(
        pixels.iter().any(|&b| b != 17),
        "valid work after Error must reach guest target memory"
    );
    runtime
        .register(
            2,
            opgpu_runtime::display::Registration {
                videoout: 0,
                index: 0,
                va: fixture::TARGET,
                width: 64,
                height: 64,
                pitch: 64,
                format: 0x80000000,
                tiling: 0,
            },
        )
        .unwrap();
    runtime
        .flip(
            2,
            opgpu_runtime::display::Flip {
                videoout: 0,
                index: 0,
                mode: 3,
                argument: 7,
                submit_id: 2,
            },
            &mut Time,
            &mut output,
        )
        .unwrap();
    assert!(matches!(
        output.events[output.events.len() - 2..],
        [
            Event::SubmitComplete {
                ctx: 2,
                submit_id: 2
            },
            Event::FlipDone {
                ctx: 2,
                buffer_index: 0,
                flip_arg: 7,
                ..
            }
        ]
    ));
    // A completed flip must expose the actual recovered draw through the
    // registered scanout layout, not just report an event or change some RAM.
    let registration = runtime.registration(2, 0, 0).unwrap();
    let frame =
        opgpu_runtime::scanout::read_frame(&runtime.mappings, &pages, 2, registration).unwrap();
    opgpu_runtime::scanout::to_rgba(registration.format, &mut pixels).unwrap();
    assert_eq!(frame.rgba, pixels);
    assert!(frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[..3] != [17; 3]));
}

#[test]
#[ignore = "requires headless Vulkan; former padded-descriptor fixture copies num_records into M0 and must report Interp without publishing pixels or EOP"]
fn setup_texture_buffer_descriptor_gpu_reports_interp_fault() {
    let mut dump = setup_texture_buffer_descriptor_fixture(0);
    page_mut(&mut dump, 0)[260..264].copy_from_slice(&0xbefc0302u32.to_le_bytes());
    let mut runtime = Runtime::default();
    runtime.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let error = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap_err();
    assert_eq!(
        error,
        opgpu_runtime::Fault::BadPacket {
            va: 0,
            reason: "graphics shader fault mask 0x100 [\"Interp\"]".into()
        }
    );
    assert!(out.events.iter().any(|e| matches!(e, Event::Error { .. })));
    assert!(!out
        .events
        .iter()
        .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
    let mut target = vec![0; 16384];
    runtime
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut target)
        .unwrap();
    assert!(target.iter().all(|&b| b == 17));
}


fn setup_text_capture() -> opgpu_runtime::dump::Dump {
    let dir = std::path::PathBuf::from(
        std::env::var_os("OPGPU_SETUP_LAYOUTS_DIR").expect("set OPGPU_SETUP_LAYOUTS_DIR"),
    );
    opgpu_runtime::dump::Dump::decode(
        &std::fs::read(dir.join("draw-textures-05.opgpdump")).unwrap(),
    )
    .unwrap()
}

fn is_text_line(
    d: &opgpu_drawstate::state::DrawState,
    maps: &opgpu_runtime::Mappings,
    pages: &PageImages,
) -> bool {
    use opgpu_drawstate::state::Stage;
    if d.draw.count != 4 || d.targets.is_empty() {
        return false;
    }
    let ps = d.shader(Stage::Ps).unwrap();
    let p = opgpu_runtime::draw::read_program(maps, pages, 2, ps.addr).unwrap();
    let bindings = opgpu_runtime::textures::discover(maps, pages, 2, ps, &p, &[]).unwrap();
    bindings.values().any(|b| {
        b.resources.iter().any(|r| {
            let t = r.descriptor();
            t.data_format() == 1 && t.num_format() == 0 && t.height() == 48
        })
    })
}

#[test]
#[ignore = "requires OPGPU_SETUP_LAYOUTS_DIR; CPU text geometry, source samples and inactive stencil"]
fn private_setup_text_lines_have_paired_geometry_without_stencil() {
    let dump = setup_text_capture();
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let lines: Vec<_> = states
        .iter()
        .filter(|d| is_text_line(d, &runtime.mappings, &pages))
        .collect();
    assert!(!lines.is_empty() && lines.len() % 2 == 0);
    for pair in lines.chunks_exact(2) {
        let stats: Vec<_> = pair
            .iter()
            .map(|d| {
                assert_eq!(d.depth.depth_control & 3, 0, "stencil and depth disabled");
                assert!(d.depth.target.is_none());
                let stats = draw_probe::colours(&runtime.mappings, &pages, d);
                assert!(stats.samples > 0 && stats.probes > 0);
                assert_eq!(stats.source_min[..3], [1.; 3]);
                assert_eq!(stats.source_max[..3], [1.; 3]);
                assert!(stats.source_min[3] < 0.1 && stats.source_max[3] > 0.9);
                stats
            })
            .collect();
        assert!(
            (stats[0].bounds[3] - stats[1].bounds[1]).abs() < 0.01,
            "paired text lines must be adjacent: {:?} {:?}",
            stats[0].bounds,
            stats[1].bounds
        );
        assert!((stats[0].bounds[0] - stats[1].bounds[0]).abs() < 0.01);
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_LAYOUTS_DIR and headless Vulkan; twelve captured text lines compared with CPU at their own positions"]
fn private_setup_text_gpu_matches_cpu_line_positions_and_samples() {
    let dump = setup_text_capture();
    let (initial, initial_pages, snapshots) = rectangle_capture_snapshots(&dump);
    let states: Vec<_> = snapshots
        .iter()
        .map(|(regs, packets, draw)| opgpu_drawstate::state::derive(regs, packets, *draw))
        .collect();
    let mut indices: Vec<_> = states
        .iter()
        .enumerate()
        .filter_map(|(i, d)| is_text_line(d, &initial.mappings, &initial_pages).then_some(i))
        .collect();
    assert!(indices.len() >= 12);
    indices.drain(..indices.len() - 12);
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[indices[0]].targets[0],
    )
    .unwrap();
    let expected: Vec<_> = indices
        .iter()
        .map(|&i| draw_probe::colours(&initial.mappings, &initial_pages, &states[i]))
        .collect();
    // Execute each selected draw once from its own register snapshot. Patching
    // the original IBs would also patch other root occurrences of the same VA.
    let runtime = initial;
    let mut pages = initial_pages;
    runtime
        .mappings
        .write(
            &mut pages,
            2,
            surface.base,
            &vec![0; surface.bytes as usize],
        )
        .unwrap();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    for &i in &indices {
        let (regs, packets, draw) = &snapshots[i];
        assert_eq!(
            engine
                .execute(&runtime.mappings, &mut pages, 2, regs, packets, *draw)
                .unwrap(),
            "draw_executed"
        );
    }
    engine.flush(&runtime.mappings, &mut pages).unwrap();
    assert_eq!(engine.executed, 12, "{:?}", engine.refusals);
    assert!(engine.refusals.is_empty());
    let mut tiled = vec![0; surface.bytes as usize];
    runtime
        .mappings
        .read(&pages, 2, surface.base, &mut tiled)
        .unwrap();
    let l = &surface.levels[0];
    let mut pixels = vec![0; l.pitch as usize * l.height as usize * 4];
    l.layout
        .detile(&tiled, l.pitch, l.height, 1, &mut pixels)
        .unwrap();
    for (line, stats) in expected.iter().enumerate() {
        for point in &stats.points {
            let at = (point.xy[1] as usize * l.pitch as usize + point.xy[0] as usize) * 4;
            let alpha = point.rgba[3].clamp(0., 1.);
            for channel in 0..3 {
                let expected = (point.rgba[channel].clamp(0., 1.) * alpha * 255.).round() as i32;
                assert!(
                    (i32::from(pixels[at + channel]) - expected).abs() <= 3,
                    "text line {line} at {:?}: GPU {:?}, CPU {:?}",
                    point.xy,
                    &pixels[at..at + 4],
                    point.rgba
                );
            }
        }
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_R7_DIR; captured compositor clear shader and scanout address/layout; no GPU"]
fn private_setup_r7_driver_clear_targets_registered_layout_and_outputs_black() {
    use opgpu_drawstate::state::{self, DrawPacket, PacketState};
    use opgpu_pm4::{packet::Op, Item, Walker};
    let dir = std::path::PathBuf::from(
        std::env::var_os("OPGPU_SETUP_R7_DIR").expect("set OPGPU_SETUP_R7_DIR"),
    );
    let dump = opgpu_runtime::dump::Dump::decode(
        &std::fs::read(dir.join("draw-textures-03.opgpdump")).unwrap(),
    )
    .unwrap();
    let (runtime, pages, _) = rectangle_capture_states(&dump);
    let initial = runtime.state(2).unwrap();
    let mut regs = initial.regs.clone();
    let mut packets = PacketState::default();
    let mut draws = Vec::new();
    for (index, va) in [(0, 0xff2ff801c), (1, 0xff8000000), (2, 0xff2ff80ac)] {
        let bytes = std::fs::read(dir.join(format!("ib-{index:04}.bin"))).unwrap();
        for item in Walker::new(&bytes, va) {
            assert!(!item.is_terminal());
            regs.apply(&item).unwrap();
            if let Item::Type3 { header, ref op, .. } = item {
                match *op {
                    Op::NumInstances { count } => packets.num_instances = Some(count),
                    Op::IndexType { value } => packets.index_type = Some(value),
                    _ => (),
                }
                if let Some(draw) = DrawPacket::from_op(header, op) {
                    draws.push(state::derive(&regs, &packets, draw));
                }
            }
        }
    }
    assert_eq!(draws.len(), 1);
    let d = &draws[0];
    assert_eq!(d.draw.count, 3);
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &d.targets[0],
    )
    .unwrap();
    assert_eq!(surface.base, 68_484_628_480);
    let r = opgpu_runtime::display::Registration {
        videoout: 1,
        index: 0,
        va: surface.base,
        width: 1920,
        height: 1080,
        pitch: 1920,
        format: opgpu_runtime::scanout::BGRA8_SRGB,
        tiling: 1,
    };
    let scanout = opgpu_runtime::scanout::layout(r).unwrap();
    let render = &surface.levels[0].layout;
    assert_eq!(surface.bytes, scanout.slice_bytes());
    for [x, y] in [[0, 0], [127, 63], [128, 64], [1919, 1079]] {
        assert_eq!(render.offset(x, y, 0), scanout.offset(x, y, 0));
    }
    let stats = draw_probe::colours(&runtime.mappings, &pages, d);
    assert!(stats.probes > 0);
    assert_eq!(stats.source_min[..3], [0.; 3]);
    assert_eq!(stats.source_max[..3], [0.; 3]);
}
