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
        let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
            shader.clone(),
            d.launch(shader.stage).unwrap(),
            d.io.col_format,
            true,
        );
        let words = opgpu_gcn_spirv::compile(&program, &mut abi).unwrap();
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
fn full_entry_exec_never_supplies_undefined_sources_or_survives_exec_writes() {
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
    // s_mov_b64 exec,-1 invalidates the launch fact before v_mov_b32 v4,1.
    for words in [
        &[0x7e000304, 0xbf810000][..],
        &[0xbefe04c1, 0x7e080281, 0xbf810000][..],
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
        .position(|w| w[0] == pkt3(op, 1, false) && w[1] == register - base)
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
    w.sgpr[..4].copy_from_slice(&shader.user_data);
    for lane in 0..3 {
        w.vgpr[0][lane] = if vertex_ids { lane as u32 } else { 0 };
    }
    let subs = std::collections::BTreeMap::new();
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
    assert_eq!(out.exports.len(), 1);
    out.exports[0].data.iter().take(3).copied().collect()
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
