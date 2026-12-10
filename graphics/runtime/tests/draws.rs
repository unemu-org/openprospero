// SPDX-License-Identifier: BSD-2-Clause
#[path = "support/capture_states.rs"]
mod capture_states;
#[path = "support/private_capture.rs"]
mod private_capture;
use capture_states::{rectangle_capture_snapshots, rectangle_capture_states};
#[path = "support/bounded_mirror.rs"]
mod bounded_mirror;
#[path = "support/draw_coverage.rs"]
mod draw_coverage;
#[path = "support/draw_fixture.rs"]
mod fixture;
#[path = "support/host_import.rs"]
mod host_import;
#[path = "support/sequence_bench.rs"]
mod sequence_bench;
#[path = "support/setup_r11.rs"]
mod setup_r11;
#[path = "support/shared_ram.rs"]
mod shared_ram;
#[test]
#[ignore = "requires external consecutive captures; ordered persistent-memory benchmark or CPU audit"]
fn private_ordered_submit_benchmark() {
    sequence_bench::run();
}

#[test]
#[ignore = "optional OPGPU_CAPTURE_DIR dependency inventory; counters only, no GPU"]
fn private_capture_inventory_without_gpu() {
    use opgpu_runtime::dump::{Dump, Record};
    use opgpu_vhost::proto::Message;
    let Some(paths) = private_capture::frames("OPGPU_CAPTURE_DIR") else {
        return;
    };
    for path in paths {
        let dump = Dump::decode(&std::fs::read(&path).unwrap()).unwrap();
        let (inventory_runtime, inventory_pages, states) = rectangle_capture_states(&dump);
        let id = dump
            .records
            .iter()
            .filter_map(|r| {
                if let Record::Message(b) = r {
                    if let Some(Ok((_, Message::Submit { submit_id, .. }))) = Message::parse(b) {
                        return Some(submit_id);
                    }
                }
                None
            })
            .last()
            .unwrap();
        let output = states
            .iter()
            .filter(|d| !d.targets.is_empty() || d.depth.depth_test())
            .count();
        eprintln!(
            "capture_inventory file={} submit={id} draws={} output_draws={output} max_vertices={}",
            path.file_name().unwrap().to_string_lossy(),
            states.len(),
            states.iter().map(|d| d.draw.count).max().unwrap_or(0)
        );
        eprintln!(
            "capture_classes submit={id} text_lines={} depth_only={} no_output={}",
            states
                .iter()
                .filter(|d| is_text_line(d, &inventory_runtime.device.mappings, &inventory_pages))
                .count(),
            states
                .iter()
                .filter(|d| d.targets.is_empty() && d.depth.depth_test())
                .count(),
            states.len() - output
        );
    }
}

#[test]
fn fragment_diagnostic_keeps_varying_interface_and_validates() {
    use opgpu_gcn_spirv::rspirv::{
        dr::{load_words, Operand},
        spirv::{Decoration, Op, StorageClass},
    };
    fn interface(words: &[u32]) -> Vec<Vec<Operand>> {
        let module = load_words(words).unwrap();
        let mut result = Vec::new();
        for var in &module.types_global_values {
            if var.class.opcode != Op::Variable
                || var.operands.first() != Some(&Operand::StorageClass(StorageClass::Input))
            {
                continue;
            }
            let annotations: Vec<_> = module
                .annotations
                .iter()
                .filter(|i| i.operands.first() == Some(&Operand::IdRef(var.result_id.unwrap())))
                .collect();
            if !annotations
                .iter()
                .any(|i| i.operands.get(1) == Some(&Operand::Decoration(Decoration::Location)))
            {
                continue;
            }
            let mut row = Vec::new();
            for i in annotations {
                row.extend_from_slice(&i.operands[1..]);
            }
            result.push(row);
        }
        result.sort_by_key(|r| format!("{r:?}"));
        result
    }
    for native in [false, true] {
        let (original, _) = hybrid_ps_compile(&textured_fixture(true, 8), native);
        let original = original.unwrap();
        let diagnostic = opgpu_runtime::shader::diagnostic_fragment(&original).unwrap();
        validate(&diagnostic, "diagnostic-fragment");
        assert_eq!(interface(&original), interface(&diagnostic));
        assert!(!interface(&diagnostic).is_empty());
        let module = load_words(&diagnostic).unwrap();
        assert!(module.all_inst_iter().all(|i| !matches!(
            i.class.opcode,
            Op::ImageGather
                | Op::ImageFetch
                | Op::ImageSampleImplicitLod
                | Op::ImageSampleExplicitLod
        )));
    }
}
#[path = "support/steady_bench.rs"]
mod steady_bench;
#[test]
#[ignore = "requires OPGPU_BENCH_DUMP private complete submit and Vulkan; warm replay throughput"]
fn private_steady_state_submit_benchmark() {
    steady_bench::run();
}
#[test]
#[ignore = "requires OPGPU_BENCH_DUMP private capture; CPU snapshot/detile costs, no GPU"]
fn private_native_texture_refresh_benchmark() {
    steady_bench::cpu_refresh();
}
use opgpu_runtime::{clock::Clock, Event, Log, PageImages, Runtime, Sink};

#[test]
#[ignore = "requires OPGPU_SETUP_R11_DIR and Vulkan; writeback before terminal interrupt, damaged root still rejected"]
fn private_setup_r11_gpu_predecessors_complete_before_damaged_submit_534() {
    setup_r11::replay(true);
}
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
    r.device
        .mappings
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
/// moves that edge to Y=10.75 and row 10 is outside.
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
    execute_synthetic_pixels_with_stats(dump).0
}

fn execute_synthetic_pixels_with_stats(
    dump: opgpu_runtime::dump::Dump,
) -> (Vec<u8>, opgpu_vulkan::PhaseStats) {
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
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
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut tiled)
        .unwrap();
    let mut pixels = vec![0; 64 * 64 * 4];
    surface.levels[0]
        .layout
        .detile(&tiled, 64, 64, 1, &mut pixels)
        .unwrap();
    (pixels, runtime.lane.draws.as_ref().unwrap().phase_stats())
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; both PIX_CENTER conventions at fractional X/Y edges"]
fn fractional_y_edge_checks_both_pixel_centers() {
    for axis in [0, 1] {
        for pix_center in [0, 1] {
            let mut dump = fractional_edge_fixture();
            if axis == 0 {
                // Vertical left edge X=10.25, independent of Y convention.
                for (n, [x, y]) in [[10.25f32, 0.], [64., 0.], [10.25, 64.]]
                    .into_iter()
                    .enumerate()
                {
                    for (k, value) in [(0, (x - 32.) / 32.), (1, (32. - y) / 32.)] {
                        let at = 512 + n * 16 + k * 4;
                        page_mut(&mut dump, 0)[at..at + 4].copy_from_slice(&value.to_le_bytes());
                    }
                }
            }
            edit_register(&mut dump, 0xa2f9, 0x2c | pix_center);
            let pixels = execute_synthetic_pixels(dump);
            for coordinate in 0..20 {
                let (x, y) = if axis == 0 {
                    (coordinate, 4)
                } else {
                    (4, coordinate)
                };
                let first_covered = if pix_center == 0 { 11 } else { 10 };
                assert_eq!(
                    &pixels[(y * 64 + x) * 4..(y * 64 + x + 1) * 4],
                    if coordinate < first_covered {
                        &[17; 4]
                    } else {
                        &[0, 255, 128, 255]
                    },
                    "axis={axis} PIX_CENTER={pix_center} xy=({x},{y})"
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
        r.device.mappings.unmap(2, shader + 284, 228).unwrap();
        r.device
            .mappings
            .unmap(2, shader + 560, 16384 - 560)
            .unwrap();
        r.device
            .mappings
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
            r.device
                .mappings
                .attr(2, shader + 512 + 47, 1, opgpu_runtime::GPU_WRITE)
                .unwrap();
        }
        r.lane.draws = Some(Default::default());
        let mut out = Output::default();
        let result =
            opgpu_runtime::dump::execute_message(&mut r, &mut pages, &submit, &mut Time, &mut out);
        let mut target = vec![0; 16384];
        r.device
            .mappings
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
                r.lane.draws = Some(Default::default());
                let mut pages = PageImages::default();
                let mut out = Output::default();
                let summaries = dump
                    .replay(&mut r, &mut pages, &mut Time, &mut out)
                    .unwrap();
                assert_eq!(summaries[0].executed_draws, 1);
                assert_eq!(summaries[0].skipped_draws, 0);
                assert_label_and_interrupt(&out);
                let mut pixels = vec![0; 16384];
                r.device
                    .mappings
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
    r.lane.draws = Some(Default::default());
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
        r.lane.draws.as_ref().unwrap().refusals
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
    r.device
        .mappings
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
        let program =
            opgpu_runtime::draw::read_program(&r.device.mappings, &p, 2, shader.addr).unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::program_refusal(&program),
            None
        );
        let mut subs = std::collections::BTreeMap::new();
        for block in &program.blocks {
            if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                let va = shader.user_pointer(target as usize).unwrap();
                subs.insert(
                    va,
                    opgpu_runtime::draw::read_subroutine(&r.device.mappings, &p, 2, va).unwrap(),
                );
            }
        }
        let images = if program
            .insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
        {
            opgpu_runtime::textures::discover_across_calls(
                &r.device.mappings,
                &p,
                2,
                shader,
                &program,
                subs.values(),
            )
            .unwrap()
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
        .with_depth_clear((d.depth.render_control & 1 != 0).then_some(d.depth.depth_clear))
        .with_images(images);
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
    let Some(path) = private_capture::file("OPGPU_DRAW_FRAME", "draw-frame.opgpdump") else {
        return;
    };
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
    r.lane.draws = Some(Default::default());
    let mut p = PageImages::default();
    let s = dump
        .replay(&mut r, &mut p, &mut Time, &mut Output::default())
        .unwrap();
    assert_eq!(s[0].executed_draws, 0);
    assert_eq!(s[0].skipped_draws, 1);
    assert_eq!(
        r.lane
            .draws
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
    // lanes keep an undefined old destination; s_mov_b64 exec,-1 brings them
    // back and v_mov_b32 v0,v4 reads it.
    for words in [
        &[0x7e000304, 0xbf810000][..],
        &[0xbefe0481, 0x7e080281, 0xbefe04c1, 0x7e000304, 0xbf810000][..],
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
    // unconditional first write has no old-destination dependency. Without the
    // restore, the lanes outside s_mov_b64 exec,1 never return to EXEC, so what
    // v_mov_b32 v4,1 keeps there is never observed (gcn-spirv
    // scc_mask::outside_exec_stays_out, docs/research/s35-views-undef.md).
    for words in [
        &[0xbefe04c1, 0x7e080281, 0xbf810000][..],
        &[0xbefe0481, 0x7e080281, 0xbf810000][..],
    ] {
        let program = Program::build(words, Kind::Shader).unwrap();
        let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
            shader.clone(),
            d.launch(Stage::Vs).unwrap(),
            d.io.col_format,
            true,
        );
        assert!(compile(&program, &mut abi).is_ok());
    }
}

fn private_dump() -> Option<opgpu_runtime::dump::Dump> {
    let path = private_capture::file("OPGPU_DRAW_FRAME", "draw-frame.opgpdump")?;
    Some(opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap())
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
    let Some(dump) = private_dump() else {
        return;
    };
    dump.replay(&mut r, &mut p, &mut Time, &mut Output::default())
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
    let Some(dump) = private_dump() else {
        return;
    };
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
        .device
        .mappings
        .read(&original_pages, 2, surface.base, &mut before)
        .unwrap();
    let mut r = Runtime::default();
    r.lane.draws = Some(Default::default());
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
    r.device
        .mappings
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
    r.device
        .mappings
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
        .device
        .mappings
        .read(&before_pages, 2, fixture::TARGET, &mut before)
        .unwrap();
    let mut r = Runtime::default();
    r.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut r, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 0);
    assert_eq!(summaries[0].skipped_draws, 1);
    assert_eq!(
        r.lane.draws.as_ref().unwrap().refusals.get(reason),
        Some(&1)
    );
    assert_label_and_interrupt(&out);
    let mut after = vec![0; 16384];
    r.device
        .mappings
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
        (0, 0, 2, "skipped_empty_draw"),
        (3, 0, 2, "skipped_clear_state_raster"),
        (3, 1, 0, "skipped_draw_class"),
        (3, 1, 2, "skipped_clear_state_raster"),
    ] {
        for draws in [false, true] {
            let mut r = Runtime::default();
            r.create(2).unwrap();
            if draws {
                r.lane.draws = Some(Default::default());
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
            r.device
                .mappings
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
            r.device
                .mappings
                .read(&pages, 2, 0x12000, &mut label)
                .unwrap();
            assert_eq!(u64::from_le_bytes(label), 0x1234);
            if draws {
                assert_eq!(
                    r.lane.draws.as_ref().unwrap().refusals.get(reason),
                    Some(&1)
                );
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

/// Authored gfx701 (LLVM 23 `llvm-mc -mcpu=gfx701 -show-encoding`): the fixture's
/// colour moves v0 = 0.5, v1 = 1, v2 = 0, v3 = 1, then `body`.
fn export_ps(body: &[u32]) -> Vec<u32> {
    [&[0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2][..], body].concat()
}
/// s_cmp_eq_u32 0,0 (SCC = 1); s_cbranch_scc1 ELSE; exp mrt0 v2,v2,v2,v3 done vm;
/// s_branch END; ELSE: exp mrt0 v0..v3 done vm; END: s_endpgm. The taken branch
/// exports the fixture's colour, the other one black. The PS has four VGPRs.
const PS_IF_ELSE: [u32; 8] = [
    0xbf068080, 0xbf850003, 0xf800180f, 0x03020202, 0xbf820002, 0xf800180f, 0x03020100, 0xbf810000,
];
/// The fixture's fetch, then s_cmp_eq_u32 0,1 (SCC = 0); s_cbranch_scc1 ELSE;
/// exp pos0 v[4:7] done; s_branch END; ELSE: v_mov v4,0; exp pos0 v4,v4,v4,v7 done;
/// END: s_endpgm. The fall-through branch exports the fetched position.
const VS_IF_ELSE: [u32; 12] = [
    0xe00c2000, 0x80000400, 0xbf8c0f70, 0xbf068180, 0xbf850003, 0xf80008cf, 0x07060504, 0xbf820003,
    0x7e080280, 0xf80008cf, 0x07040404, 0xbf810000,
];
fn with_shaders(vs: Option<&[u32]>, ps: Option<&[u32]>) -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = fixture::fixture();
    if let Some(vs) = vs {
        assert!(vs.len() <= 64);
        page_mut(&mut dump, 0)[..vs.len() * 4].copy_from_slice(&to_bytes(vs));
    }
    if let Some(ps) = ps {
        assert!(ps.len() <= 64);
        page_mut(&mut dump, 0)[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(ps));
    }
    dump
}

#[test]
fn static_admission_requires_presence_and_leaves_duplicates_to_runtime() {
    let exp_mrt0 = [0xf800100f, 0x03020100];
    let exp_mrt0_done = [0xf800180f, 0x03020100];
    // Two exports on every path, behind an unrelated branch. Static admission
    // accepts the shader; the runtime duplicate fault refuses publication.
    let ps = export_ps(&[
        0xbf068080,
        0xbf850001,
        0x7e040280,
        exp_mrt0[0],
        exp_mrt0[1],
        exp_mrt0_done[0],
        exp_mrt0_done[1],
        0xbf810000,
    ]);
    compile_frame(with_shaders(None, Some(&ps)));
    assert_refusal_preserves_pixels_and_eop(
        with_shaders(None, Some(&[0x7e0002f0, 0xbf810000])),
        "skipped_graphics_export_sequence",
    );
    // VS: two `exp pos0` on the one path also reach runtime.
    let vs = [
        0xe00c2000, 0x80000400, 0xbf8c0f70, 0xf80000cf, 0x07060504, 0xf80008cf, 0x07060504,
        0xbf810000,
    ];
    compile_frame(with_shaders(Some(&vs), None));
}

fn exec_masked_exports_fixture() -> opgpu_runtime::dump::Dump {
    let mut dump = textured_fixture(false, 13);
    // Review 3: save EXEC; clear it; export (no live lanes); restore EXEC;
    // export again. Both static exports are in one block; each lane writes once.
    let tail = [
        0xbe80047e, 0xbefe0480, 0xf800100f, 0x07060504, 0xbefe0400, 0xf800180f, 0x07060504,
        0xbf810000,
    ];
    page_mut(&mut dump, 0)[512..512 + tail.len() * 4]
        .copy_from_slice(&opgpu_pm4::words::to_bytes(&tail));
    dump
}

#[test]
fn same_block_exec_masked_exports_are_admitted_and_validate() {
    compile_frame(exec_masked_exports_fixture());
}

/// SCC=0 falls through to the second export: two exports across basic blocks.
fn branchy_duplicate_ps() -> Vec<u32> {
    export_ps(&[
        0xf800100f, 0x03020100, 0xbf068180, 0xbf850002, 0xf800180f, 0x03020100, 0xbf810000,
    ])
}
fn branchy_missing_ps() -> Vec<u32> {
    export_ps(&[0xbf068080, 0xbf850002, 0xf800180f, 0x03020100, 0xbf810000])
}
fn scc_guarded_export_fixture() -> opgpu_runtime::dump::Dump {
    let mut dump = textured_fixture(false, 13);
    // Review 2: s_and_b64 exec,exec,-1 leaves EXEC live and SCC=1, so SCC0
    // never skips this export. The old path proof refused this supported PS.
    let tail = [0x87fec17e, 0xbf840002, 0xf800180f, 0x07060504, 0xbf810000];
    page_mut(&mut dump, 0)[512..512 + tail.len() * 4]
        .copy_from_slice(&opgpu_pm4::words::to_bytes(&tail));
    dump
}
#[test]
fn branch_dependent_exports_compile_with_runtime_checks() {
    compile_frame(scc_guarded_export_fixture());
    compile_frame(with_shaders(None, Some(&branchy_duplicate_ps())));
    compile_frame(with_shaders(None, Some(&branchy_missing_ps())));
}

#[test]
#[ignore = "requires headless Vulkan; export faults refuse pixels and EOP"]
fn branch_dependent_export_faults_refuse_the_draw() {
    for (ps, name) in [
        (branchy_duplicate_ps(), "DuplicateExport"),
        (branchy_missing_ps(), "MissingExport"),
    ] {
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let error = with_shaders(None, Some(&ps))
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap_err();
        assert!(format!("{error:?}").contains(name), "{error:?}");
        assert!(!out
            .events
            .iter()
            .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
        let mut target = vec![0; 16384];
        runtime
            .device
            .mappings
            .read(&pages, 2, fixture::TARGET, &mut target)
            .unwrap();
        assert!(target.iter().all(|&b| b == 17));
    }
}

#[test]
#[ignore = "requires headless Vulkan; SCC guard exports and alpha kills remain legal"]
fn scc_guarded_export_renders_without_a_runtime_fault() {
    assert_eq!(
        execute_synthetic_pixels(scc_guarded_export_fixture()),
        execute_synthetic_pixels(textured_fixture(false, 13))
    );
}

#[test]
fn exports_on_disjoint_branches_are_admitted_and_validate() {
    // Admission (program gate) and translation of both stages; spirv-val checks
    // the two export sites lowered as stores to the same output.
    compile_frame(with_shaders(
        Some(&VS_IF_ELSE),
        Some(&export_ps(&PS_IF_ELSE)),
    ));
}

#[test]
#[ignore = "requires headless Vulkan; branch exports render as the straight-line fixture"]
fn exports_on_disjoint_branches_render_the_executed_branch() {
    let expected = execute_synthetic_pixels(fixture::fixture());
    let pixels = execute_synthetic_pixels(with_shaders(
        Some(&VS_IF_ELSE),
        Some(&export_ps(&PS_IF_ELSE)),
    ));
    assert_eq!(pixels, expected);
    assert!(pixels.as_chunks::<4>().0.contains(&[0, 255, 128, 255]));
}

/// LLVM's `kill` (W3, op-3yj.3; `docs/research/s35-scc-mask.md`), the LN17 loading-screen
/// shape, after the textured fixture's sample (v[4:7]; buffer-only draws refuse EXEC
/// reads): s_mov_b64 s[2:3], exec; v_cmp_{gt,lt}_f32 vcc, -1.0, v4 (none or every pixel
/// killed); s_and_b64 vcc, exec, vcc; s_andn2_b64 s[2:3], s[2:3], vcc; s_cbranch_scc0
/// EXIT; s_wqm_b64 exec, s[2:3]; s_mov_b64 exec, s[2:3]; exp mrt0 v4..v7 done vm;
/// s_endpgm; EXIT: s_mov_b64 exec, 0; exp mrt0 off done vm; s_endpgm.
fn kill_fixture(kill_all: bool) -> opgpu_runtime::dump::Dump {
    textured_tail(&[
        0xbe82047e,
        if kill_all { 0x7c0208f3 } else { 0x7c0808f3 },
        0x87ea6a7e,
        0x8a826a02,
        0xbf840005,
        0xbefe0a02,
        0xbefe0402,
        0xf800180f,
        0x07060504,
        0xbf810000,
        0xbefe0480,
        0xf8001800,
        0x00000000,
        0xbf810000,
    ])
}
fn textured_tail(tail: &[u32]) -> opgpu_runtime::dump::Dump {
    let mut dump = textured_fixture(false, 13);
    page_mut(&mut dump, 0)[512..512 + tail.len() * 4]
        .copy_from_slice(&opgpu_pm4::words::to_bytes(tail));
    dump
}

/// The host launches image programs with all-ones EXEC. With guest EXEC=1,
/// hardware instead obtains 0xe (WQM minus EXEC) or !1 (ANDN2-saveexec).
/// Hardware continues to the export, while the host would branch to EXIT.
#[test]
fn image_exec_coverage_reviewer_programs_are_refused() {
    for tail in [
        vec![
            0xbe900a7e, // s_wqm_b64 s[16:17], exec
            0x8afe7e10, // s_andn2_b64 exec, s[16:17], exec
            0xbf880003, // s_cbranch_execz EXIT
            0xbefe0410, // s_mov_b64 exec, s[16:17]
            0xf800180f, 0x07060504, // exp mrt0 v4..v7 done vm
            0xbf810000, // EXIT: s_endpgm
        ],
        vec![
            0xbe9027c1, // s_andn2_saveexec_b64 s[16:17], -1
            0xbf880003, 0xbefe0410, 0xf800180f, 0x07060504, 0xbf810000,
        ],
    ] {
        let mut dump = textured_tail(&tail);
        // Keep the launch coverage intact for the reviewer's EXEC=1 example.
        // Explicit-LOD sampling needs no initial in-place WQM expansion.
        let first = &mut page_mut(&mut dump, 0)[256..260];
        assert_eq!(first, &0xbefe0a7eu32.to_le_bytes());
        first.copy_from_slice(&0xbf800000u32.to_le_bytes());
        assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_exec_coverage");
    }
}

#[test]
fn kill_on_the_scc_of_the_live_mask_is_admitted_and_validates() {
    for kill_all in [false, true] {
        compile_frame(kill_fixture(kill_all));
    }
}

#[test]
#[ignore = "requires headless Vulkan; kill keeps live pixels and leaves killed ones"]
fn kill_on_the_scc_of_the_live_mask_renders() {
    let live = execute_synthetic_pixels(kill_fixture(false));
    let exported = execute_synthetic_pixels(textured_tail(&[0xf800180f, 0x07060504, 0xbf810000]));
    assert_eq!(live, exported);
    // Every pixel killed: as an export with EXEC 0.
    let killed = execute_synthetic_pixels(kill_fixture(true));
    let none = execute_synthetic_pixels(textured_tail(&[
        0xbefe0480, 0xf800180f, 0x07060504, 0xbf810000,
    ]));
    assert_eq!(killed, none);
    assert_ne!(killed, live);
}

/// S35 (`docs/research/s35-scc-smem.md`): the kill fixture with the scalar load `load`
/// after the branch (after `s_wqm_b64 exec, s[2:3]`). The PS keeps its user pointer
/// s[0:1]: `s_load_dwordx8 s[12:19], s[0:1], 0` and the sample's SRSRC s[12:19]; 24
/// SGPRs. Before the kill it read the S# at dwords 8-11 of the table.
fn kill_load_fixture(kill_all: bool, load: u32) -> opgpu_runtime::dump::Dump {
    let mut dump = textured_tail(&[
        0xbe82047e,
        if kill_all { 0x7c0208f3 } else { 0x7c0808f3 },
        0x87ea6a7e,
        0x8a826a02,
        0xbf840006,
        0xbefe0a02,
        load,
        0xbefe0402,
        0xf800180f,
        0x07060504,
        0xbf810000,
        0xbefe0480,
        0xf8001800,
        0x00000000,
        0xbf810000,
    ]);
    let page = page_mut(&mut dump, 0);
    for (at, old, new) in [
        (256 + 12, 0xc0c00100u32, 0xc0c60100u32),
        (256 + 40, 0x00400404, 0x00430404),
    ] {
        assert_eq!(page[at..at + 4], old.to_le_bytes());
        page[at..at + 4].copy_from_slice(&new.to_le_bytes());
    }
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::SPI_SHADER_PGM_RSRC1_PS,
        0x002c0082,
    );
    dump
}
/// `s_load_dword s20, s[0:1], 0x10`: a table word nothing read before the kill.
const LOAD_TABLE: u32 = 0xc00a0110;
/// `s_load_dword s20, s[0:1], 0x8`: the first S# word, read before the kill.
const LOAD_SAMPLER: u32 = 0xc00a0108;
/// `s_load_dword s20, s[4:5], 0`: a base the draw does not know.
const LOAD_UNKNOWN: u32 = 0xc00a0500;

/// The live draw path's admission for every stage of `dump`: descriptor discovery with
/// its scalar-load proofs (`with_scalar_loads`, unless `proofs` is false), then
/// translation; native and spill modules validate. The first refusal's reason.
fn compile_with_scalar_loads(
    dump: opgpu_runtime::dump::Dump,
    proofs: bool,
) -> Result<(), &'static str> {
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
        let program =
            opgpu_runtime::draw::read_program(&r.device.mappings, &p, 2, shader.addr).unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::program_refusal(&program),
            None
        );
        // As the draw path: discovery runs for programs that sample.
        let (images, loads) = if program
            .insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
        {
            opgpu_runtime::textures::discover_with_loads(
                &r.device.mappings,
                &p,
                2,
                shader,
                &program,
                &[],
            )
            .unwrap()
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
        .with_images(images)
        .with_scalar_loads(if proofs { loads } else { Default::default() });
        let mut subs = std::collections::BTreeMap::new();
        for block in &program.blocks {
            if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                let va = shader.user_pointer(target as usize).unwrap();
                subs.insert(
                    va,
                    opgpu_runtime::draw::read_subroutine(&r.device.mappings, &p, 2, va).unwrap(),
                );
            }
        }
        let words = opgpu_gcn_spirv::compile_full(&program, &subs, &mut abi, &Default::default())
            .map_err(|e| e.reason())?;
        validate(&words, &format!("{:?}-native", shader.stage));
        let words = opgpu_runtime::spill::register_array(&words).unwrap();
        validate(&words, &format!("{:?}-spill", shader.stage));
    }
    Ok(())
}

#[test]
fn scalar_loads_after_a_kill_need_a_no_fault_proof() {
    for kill_all in [false, true] {
        // Discovery read the table word at the address every wave computes.
        assert_eq!(
            compile_with_scalar_loads(kill_load_fixture(kill_all, LOAD_TABLE), true),
            Ok(())
        );
        assert_eq!(
            compile_with_scalar_loads(kill_load_fixture(kill_all, LOAD_TABLE), false),
            Err(opgpu_gcn_spirv::SCC_SCALAR_MEMORY)
        );
        // Covered by the S# load before the kill, without a draw-time proof.
        assert_eq!(
            compile_with_scalar_loads(kill_load_fixture(kill_all, LOAD_SAMPLER), false),
            Ok(())
        );
        // A base discovery cannot resolve keeps the named refusal.
        assert_eq!(
            compile_with_scalar_loads(kill_load_fixture(kill_all, LOAD_UNKNOWN), true),
            Err(opgpu_gcn_spirv::SCC_SCALAR_MEMORY)
        );
    }
}

#[test]
fn unproven_scalar_loads_after_a_kill_skip_the_draw() {
    // The live path: the compile refusal (with its scalar-load diagnostic) skips the
    // draw before any device work.
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let s = kill_load_fixture(false, LOAD_UNKNOWN)
        .replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    assert_eq!((s[0].executed_draws, s[0].skipped_draws), (0, 1));
}

#[test]
#[ignore = "requires headless Vulkan; a proven scalar load after a kill renders as the kill"]
fn scalar_loads_after_a_kill_render_as_the_kill() {
    for load in [LOAD_TABLE, LOAD_SAMPLER] {
        for kill_all in [false, true] {
            assert_eq!(
                execute_synthetic_pixels(kill_load_fixture(kill_all, load)),
                execute_synthetic_pixels(kill_fixture(kill_all)),
                "{load:#x} kill_all={kill_all}"
            );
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
        r.lane.draws = Some(Default::default());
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
    let program =
        opgpu_runtime::draw::read_program(&r.device.mappings, &p, 2, shader.addr).unwrap();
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
                opgpu_runtime::draw::read_subroutine(&r.device.mappings, &p, 2, va).unwrap(),
            );
        }
    }
    let mut memory = M(&r.device.mappings, &mut p);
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

/// `rectangle_fixture(false, false, false, false)` with its VS replaced (S35
/// exports). Authored with LLVM `llvm-mc -mcpu=gfx701 -show-encoding`.
fn rectangle_with_vs(vs: &[u32]) -> opgpu_runtime::dump::Dump {
    let mut dump = rectangle_fixture(false, false, false, false);
    let page = page_mut(&mut dump, 0);
    page[..128].fill(0);
    page[..vs.len() * 4].copy_from_slice(&opgpu_pm4::words::to_bytes(vs));
    dump
}
/// The fixture's fetch call; s_cmp_eq_u32 0,1 (SCC = 0); s_cbranch_scc0 +1
/// (taken) over v_mov_b32 v8, 0; then the fixture's exports in the common
/// tail: pos0 v4..v7 done, param0 v8..v11, param1 v4..v7.
const VS_PARAMETERS_AFTER_SELECTION: [u32; 11] = [
    0xbe862104, 0xbf068180, 0xbf840001, 0x7e100280, 0xf80008cf, 0x07060504, 0xf800020f, 0x0b0a0908,
    0xf800021f, 0x07060504, 0xbf810000,
];
/// The same selection with param0 inside the skipped arm.
const VS_PARAMETER_IN_ARM: [u32; 10] = [
    0xbe862104, 0xbf068180, 0xbf840002, 0xf800020f, 0x0b0a0908, 0xf80008cf, 0x07060504, 0xf800021f,
    0x07060504, 0xbf810000,
];

#[test]
fn parameter_exports_after_a_selection_compile_and_an_arm_export_refuses() {
    compile_frame(rectangle_with_vs(&VS_PARAMETERS_AFTER_SELECTION));
    assert_refusal_preserves_pixels_and_eop(
        rectangle_with_vs(&VS_PARAMETER_IN_ARM),
        "skipped_conditional_parameter_exports",
    );
}

/// The live draw gate (`draw.rs`, `p.conditional && !p.parameters_once`):
/// the common-tail VS passes every refusal. Admission runs before the device
/// is created, so a host without Vulkan ends in a GPU fault after the gate;
/// the replay result is therefore not asserted, only the refusal record.
#[test]
fn parameter_exports_after_a_selection_pass_the_live_draw_gate() {
    let mut r = Runtime::default();
    r.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let _ = rectangle_with_vs(&VS_PARAMETERS_AFTER_SELECTION).replay(
        &mut r,
        &mut pages,
        &mut Time,
        &mut Output::default(),
    );
    let refusals = &r.lane.draws.as_ref().unwrap().refusals;
    assert!(refusals.is_empty(), "{refusals:?}");
}

#[test]
#[ignore = "requires Vulkan; parameters exported after a whole-wave selection render like the straight-line VS"]
fn parameter_exports_after_a_selection_render_like_the_straight_line_vs() {
    assert_eq!(
        execute_synthetic_pixels(rectangle_with_vs(&VS_PARAMETERS_AFTER_SELECTION)),
        execute_synthetic_pixels(rectangle_fixture(false, false, false, false))
    );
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
            .device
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
            .device
            .mappings
            .read(&pages, 2, 0x2_0000_0003, &mut before)
            .unwrap();
        replay
            .device
            .mappings
            .read(&backing, 2, 0x2_0000_0003, &mut after)
            .unwrap();
        assert_eq!(before, after);
        assert!(replay.device.mappings.entries(2).unwrap().contains(&Map {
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

type RouteRun = (
    Option<opgpu_runtime::Fault>,
    Vec<Vec<u8>>,
    Vec<Event>,
    opgpu_vulkan::PhaseStats,
    u64,
);

/// Replays `dump` with an engine configured by `configure`; returns the
/// fault, every page's bytes, the events, the phase stats and the number of
/// stored-corner draws.
fn run_route(
    dump: &opgpu_runtime::dump::Dump,
    configure: impl Fn(&mut opgpu_runtime::draw::DrawEngine),
) -> RouteRun {
    use opgpu_runtime::{dump::Record, Backing};
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    configure(&mut engine);
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let error = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .err();
    let memory = dump
        .records
        .iter()
        .filter_map(|r| match r {
            Record::Page { id, offset, bytes } => {
                let mut out = vec![0; bytes.len()];
                pages.read(*id, *offset, &mut out).unwrap();
                Some(out)
            }
            _ => None,
        })
        .collect();
    let draws = runtime.lane.draws.as_ref().unwrap();
    (
        error,
        memory,
        output.events,
        draws.phase_stats(),
        draws.stored_corner_draws,
    )
}

/// P1/P2, perspective, linear, flat with either provoking corner, indexed
/// strips and fault-prefix draws, all with two parameters.
fn interpolation_route_fixtures() -> Vec<opgpu_runtime::dump::Dump> {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    let mut fixtures = vec![
        rectangle_fixture(false, false, false, false),
        rectangle_fixture(true, false, true, false),
        p1_p2_fixture(false),
        p1_p2_fixture(true),
    ];
    let mut flat = rectangle_fixture(true, true, false, false);
    edit_register(&mut flat, reg::PA_SU_SC_MODE_CNTL, 1 << 19);
    fixtures.push(flat);
    for input in [32, 64] {
        let mut linear = p1_p2_fixture(true);
        edit_register(&mut linear, reg::SPI_PS_INPUT_ENA, input);
        edit_register(&mut linear, reg::SPI_PS_INPUT_ADDR, input);
        fixtures.push(linear);
    }
    for bad in [
        0x20000000 | (14 << 15) | (7 << 12) | 0xfac | (1 << 23),
        0xdead0000,
    ] {
        let mut failed = rectangle_fixture(false, false, false, false);
        edit_fixture_ib(&mut failed, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            let draw = words[at..at + 3].to_vec();
            let slot = reg::SPI_SHADER_USER_DATA_VS_0 + if bad == 0xdead0000 { 0 } else { 3 };
            let mut extra = draw.clone();
            extra.extend([pkt3(opcode::SET_SH_REG, 1, false), slot - 0x2c00, bad]);
            extra.extend(draw);
            words.splice(at..at + 3, extra);
        });
        fixtures.push(failed);
    }
    fixtures
}

#[test]
#[ignore = "requires Vulkan; vertex prepass is bit-identical for P1/P2, perspective, linear, provoking corners and fault recovery"]
fn vertex_prepass_matches_direct_interpolation_and_fault_prefix_bits() {
    for (index, fixture) in interpolation_route_fixtures().iter().enumerate() {
        let direct = run_route(fixture, |_| {});
        let cached = run_route(fixture, |e| e.force_vertex_prepass = true);
        assert!(
            cached.3.vertex_prepasses > 0,
            "fixture {index}: new path not exercised: {:?}",
            cached.0
        );
        assert_eq!(cached.0, direct.0, "fixture {index}: fault");
        assert_eq!(cached.1, direct.1, "fixture {index}: guest bytes");
        assert_eq!(cached.2, direct.2, "fixture {index}: completion/labels");
        assert_eq!(
            cached.3.recovery_waits, direct.3.recovery_waits,
            "fixture {index}: recovery"
        );
        assert_eq!(
            cached.3.fence_waits, direct.3.fence_waits,
            "fixture {index}: extra submission"
        );
    }
}

#[test]
#[ignore = "requires Vulkan; stored corners give the corner interface's bits for P1/P2, perspective, linear, flat, RECTLIST provoking corners and fault recovery"]
fn stored_corners_match_corner_interpolation_and_fault_prefix_bits() {
    let mut fixtures = interpolation_route_fixtures();
    // RECTLIST with one interpolated and one flat parameter, either provoking corner.
    for last in [false, true] {
        fixtures.push(draw_coverage::rect_fixture(true, last));
    }
    for (index, fixture) in fixtures.iter().enumerate() {
        let corners = run_route(fixture, |_| {});
        let stored = run_route(fixture, |e| e.force_stored_corners = true);
        assert_eq!(corners.4, 0, "fixture {index}: corner run took the route");
        assert!(
            stored.4 > 0 && stored.3.vertex_prepasses > 0,
            "fixture {index}: stored route not exercised: {:?}",
            stored.0
        );
        assert_eq!(stored.0, corners.0, "fixture {index}: fault");
        assert_eq!(stored.1, corners.1, "fixture {index}: guest bytes");
        assert_eq!(stored.2, corners.2, "fixture {index}: completion/labels");
        assert_eq!(
            stored.3.recovery_waits, corners.3.recovery_waits,
            "fixture {index}: recovery"
        );
        assert_eq!(
            stored.3.fence_waits, corners.3.fence_waits,
            "fixture {index}: extra submission"
        );
    }
}

#[test]
#[ignore = "requires Vulkan; 11 read parameters exceed the device's corner interface and take stored corners"]
fn over_limit_parameters_take_stored_corners_with_the_corner_pixels() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    // The ln20 VS 0x8853d6800 / PS 0x884fcb800 class: 11 parameters, 140
    // corner-interface components (RADV 128, MoltenVK 124). Parameters 2..10
    // are exported by the VS and listed in NUM_INTERP but no v_interp reads
    // them: the pixels must equal the two-parameter draw's.
    let fixtures = || {
        [
            p1_p2_fixture(true),
            rectangle_fixture(false, true, false, false),
        ]
    };
    for (index, (base, mut wide)) in fixtures().into_iter().zip(fixtures()).enumerate() {
        // rectangle_fixture's VS with param2..param10 exports before s_endpgm.
        let mut vs = vec![
            0xbe862104, 0xf80008cf, 0x07060504, 0xf800020f, 0x0b0a0908, 0xf800021f, 0x07060504,
        ];
        for n in 2..11u32 {
            vs.extend([0xf800000f | ((32 + n) << 4), 0x0b0a0908]);
        }
        vs.push(0xbf810000);
        assert!(vs.len() <= 32);
        page_mut(&mut wide, 0)[..vs.len() * 4].copy_from_slice(&to_bytes(&vs));
        let mut values = vec![
            (reg::SPI_VS_OUT_CONFIG, 10 << 1),
            (reg::SPI_PS_IN_CONTROL, 11),
        ];
        values.extend((2..11).map(|n| (reg::SPI_PS_INPUT_CNTL_0 + n, n)));
        inject_setup_context(&mut wide, &values);
        let (expected, corners) = execute_synthetic_pixels_with_stats(base);
        let (pixels, stored) = execute_synthetic_pixels_with_stats(wide);
        assert_eq!(corners.vertex_prepasses, 0, "fixture {index}: corner run");
        assert!(
            stored.vertex_prepasses > 0,
            "fixture {index}: stored route not taken"
        );
        assert!(pixels == expected, "fixture {index}: pixels differ");
    }
}

#[test]
fn unsupported_rectangle_state_refuses_before_shaders_and_keeps_eop() {
    use opgpu_drawstate::regs::reg;
    for (r, value, reason) in [
        (reg::DB_DEPTH_CONTROL, 0x20700796, "skipped_depth_stencil"),
        (
            reg::CB_BLEND0_CONTROL,
            0x6501050f,
            "skipped_blend_dual_source",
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

fn rectangle_capture() -> Option<opgpu_runtime::dump::Dump> {
    let path = private_capture::file("OPGPU_RECT_FRAME", "draw-strip-auto.opgpdump")?;
    Some(opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap())
}

#[test]
#[ignore = "requires OPGPU_RECT_FRAME; CPU compilation of the actual captured buffer-only rectangles"]
fn private_rectangle_shaders_validate_without_gpu() {
    use opgpu_drawstate::state::Stage;
    use opgpu_gcn::cfg::Terminator;
    let Some(dump) = rectangle_capture() else {
        return;
    };
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let mut found = std::collections::BTreeSet::new();
    for d in states.iter().filter(|d| d.primitive_type == 6) {
        let mut programs = Vec::new();
        let mut subroutines = Vec::new();
        let mut images = false;
        for shader in &d.shaders {
            let program =
                opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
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
    let Some(dump) = rectangle_capture() else {
        return;
    };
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
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    assert!(summaries.len() >= 2);
    let engine = runtime.lane.draws.as_ref().unwrap();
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
        // skipped_target_format_or_blend has named sub-reasons (prefix).
        assert!(
            !engine.refusals.keys().any(|k| *k == reason
                || (reason == "skipped_target_format_or_blend" && k.starts_with(reason))),
            "{reason}: {:?} {:?}",
            engine.refusals,
            engine.shader_refusals
        );
    }
    let level = &surface.levels[0];
    let read = |r: &Runtime, p: &PageImages| {
        let mut tiled = vec![0; surface.bytes as usize];
        r.device
            .mappings
            .read(p, 2, surface.base, &mut tiled)
            .unwrap();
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
            if mode == 2 {
                extra.extend([
                    pkt3(opcode::SET_SH_REG, 1, false),
                    reg::SPI_SHADER_USER_DATA_VS_0 - 0x2c00,
                    0x4000 + 512,
                    pkt3(opcode::SET_CONTEXT_REG, 1, false),
                    reg::PA_CL_VPORT_XOFFSET - 0xa000,
                    16f32.to_bits(),
                ]);
                extra.extend_from_slice(&words[at..at + 3]);
            }
            words.splice(at..at + 3, extra);
        });
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let result = dump.replay(&mut runtime, &mut pages, &mut Time, &mut out);
        let engine = runtime.lane.draws.as_ref().unwrap();
        if mode == 0 {
            assert_eq!(engine.target_loads, 1);
            assert_eq!(engine.phase_stats().fence_waits, 1);
            assert_eq!(engine.phase_stats().command_buffers, 1);
            assert_eq!(engine.phase_stats().queued_draws, 2);
            assert_eq!(
                engine.phase_stats().render_passes,
                1,
                "unchanged attachments must share a pass"
            );
            assert_eq!(engine.phase_stats().merged_draws, 1);
            assert_eq!(
                engine.phase_stats().attachment_copies,
                0,
                "even draw group renders in the committed image"
            );
        } else {
            assert_eq!(engine.phase_stats().recovery_waits, 1);
        }
        if mode == 2 {
            assert!(result.is_err());
            assert_eq!(
                runtime.state(2).unwrap().regs.get(reg::PA_CL_VPORT_XOFFSET),
                Some(32f32.to_bits())
            );
            assert_eq!(
                runtime
                    .state(2)
                    .unwrap()
                    .regs
                    .get(reg::SPI_SHADER_USER_DATA_VS_0),
                Some(0xdead0000)
            );
            assert_eq!(engine.target_readbacks, 1);
            assert!(!out
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
            let mut target = vec![0; 16384];
            runtime
                .device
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
            .device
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

fn resident_resize_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    use opgpu_runtime::{
        dump::{self, Record},
        Map, GPU_READ, GPU_WRITE,
    };
    let mut dump = fixture::fixture();
    let other = fixture::TARGET + 65536;
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut extra = draw.clone();
        for (base, pitch, slice) in [(other, 15, 127), (fixture::TARGET, 7, 63)] {
            for (r, v) in [
                (reg::CB_COLOR0_BASE, (base >> 8) as u32),
                (reg::CB_COLOR0_PITCH, pitch),
                (reg::CB_COLOR0_SLICE, slice),
            ] {
                extra.extend([pkt3(opcode::SET_CONTEXT_REG, 1, false), r - 0xa000, v]);
            }
            extra.extend_from_slice(&draw);
        }
        words.splice(at..at + 3, extra);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.extend([
        Record::Message(dump::map_message(
            2,
            &Map {
                va: other,
                size: 32768,
                attr: GPU_READ | GPU_WRITE,
                backing: 3,
                backing_offset: 0,
            },
            2,
        )),
        Record::Page {
            id: 3,
            offset: 0,
            bytes: vec![17; 32768],
        },
        submit,
    ]);
    dump
}

#[test]
fn resident_resize_fixture_has_three_distinct_attachment_intervals() {
    let (_, _, states) = rectangle_capture_states(&resident_resize_fixture());
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let targets: Vec<_> = states
        .iter()
        .map(|s| {
            let surface = opgpu_surface::resolve::color_target(&tables, &s.targets[0]).unwrap();
            (
                surface.base,
                surface.levels[0].pitch,
                surface.levels[0].height,
            )
        })
        .collect();
    assert_eq!(
        targets,
        [
            (fixture::TARGET, 64, 64),
            (fixture::TARGET + 65536, 128, 64),
            (fixture::TARGET, 64, 64)
        ]
    );
}

#[test]
#[ignore = "requires Vulkan; 64/128/64 target reallocations publish both allocations before the only EOP"]
fn resident_target_resize_publishes_before_reallocation_and_return() {
    let dump = resident_resize_fixture();
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 3);
    assert_eq!(summaries[0].skipped_draws, 0);
    assert_label_and_interrupt(&out);
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.target_loads, 3);
    assert_eq!(engine.target_readbacks, 3);
    assert_eq!(engine.phase_stats().queued_draws, 3);
    assert_eq!(engine.phase_stats().fence_waits, 3);
    assert_eq!(engine.phase_stats().recovery_waits, 0);
    assert_eq!(engine.sync_points, 3);
    for (base, pitch) in [(fixture::TARGET, 64), (fixture::TARGET + 65536, 128)] {
        let mut pixel = [0; 4];
        runtime
            .device
            .mappings
            .read(&pages, 2, base + (55 * pitch + 8) * 4, &mut pixel)
            .unwrap();
        assert_eq!(pixel, [0, 255, 128, 255], "lost target {base:#x}");
    }
}

#[test]
#[ignore = "requires OPGPU_RECT_FRAME; packet/state audit with no GPU"]
fn private_rectangle_capture_audits_classes_and_targets() {
    let Some(capture) = rectangle_capture() else {
        return;
    };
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
                    .device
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

fn fragmented_feedback_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_runtime::{
        dump::{self, Record},
        Map, GPU_READ,
    };
    let mut dump = resident_feedback_fixture();
    let (runtime, _, _) = rectangle_capture_states(&dump);
    let target = runtime
        .device
        .mappings
        .entries(2)
        .unwrap()
        .iter()
        .find(|m| m.va == fixture::TARGET)
        .unwrap()
        .clone();
    let submit = dump.records.pop().unwrap();
    let mut last = 0;
    for n in 0..300 {
        last = 0x2_1000_0004 + n * 16384;
        dump.records.push(Record::Message(dump::map_message(
            2,
            &Map {
                va: last,
                size: 16,
                attr: GPU_READ,
                backing: target.backing,
                backing_offset: target.backing_offset,
            },
            2,
        )));
    }
    dump.records.push(submit);
    let descriptor = page_mut(&mut dump, 0);
    descriptor[1536..1540].copy_from_slice(&(last as u32).to_le_bytes());
    descriptor[1540..1544].copy_from_slice(&((last >> 32) as u32).to_le_bytes());
    dump
}

#[test]
fn fragmented_feedback_modules_validate() {
    compile_frame(fragmented_feedback_fixture());
}

#[test]
#[ignore = "requires Vulkan; 300 partial-page aliases, dynamic hidden V#, exact feedback publication before EOP"]
fn resident_feedback_partial_pages_and_many_aliases_publish_before_completion() {
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let summaries = fragmented_feedback_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 2);
    assert_eq!(summaries[0].skipped_draws, 0);
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.feedback_retries, 1);
    assert_eq!(engine.target_readbacks, 2);
    assert_eq!(engine.phase_stats().recovery_waits, 1);
    assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
    let mut pixel = [0; 4];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET + (55 * 64 + 8) * 4, &mut pixel)
        .unwrap();
    assert_eq!(pixel, [255, 255, 0, 255]);
    assert_label_and_interrupt(&output);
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
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut output = Output::default();
    resident_feedback_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.executed, 2);
    assert_eq!(engine.feedback_retries, 1);
    assert_eq!(engine.target_loads, 2);
    assert_eq!(engine.target_readbacks, 2);
    assert_eq!(engine.phase_stats().recovery_waits, 1);
    assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
    let mut pixels = vec![0; 16384];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert_eq!(
        &pixels[(55 * 64 + 8) * 4..(55 * 64 + 9) * 4],
        &[255, 255, 0, 255]
    );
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
    runtime.lane.draws = Some(Default::default());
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
    let engine = runtime.lane.draws.as_ref().unwrap();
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
    runtime.lane.draws = Some(Default::default());
    let mut first_upload = 0;
    for draw in 0..3 {
        if draw == 1 {
            runtime
                .device
                .mappings
                .unmap(2, 0x1_0003_0000, 16384)
                .unwrap();
            // The middle draw needs no access to the now-unmapped page.
            pages.write(0, 256, &0xbe820380u32.to_le_bytes()).unwrap();
        } else if draw == 2 {
            // A fresh zero backing, rather than the old page's contents.
            pages.insert(4, 0, vec![0; 16384]).unwrap();
            runtime
                .device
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
            first_upload = runtime.lane.draws.as_ref().unwrap().mirror_uploaded_bytes;
        }
    }
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.executed, 3);
    assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
    assert!(
        engine.mirror_uploaded_bytes < first_upload * 2,
        "test must exercise incremental uploads to the reused heap: total={} first={} cleared={}",
        engine.mirror_uploaded_bytes,
        first_upload,
        engine.mirror_cleared_bytes
    );
    let mut pixel = [0; 4];
    // Fixture target is linear BGRA8; (8,55) is well inside the triangle.
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET + (55 * 64 + 8) * 4, &mut pixel)
        .unwrap();
    assert_eq!(pixel, [0, 0, 0, 255], "shader read stale launch SGPRs");
}

#[test]
#[ignore = "requires OPGPU_RECT_FRAME; compare target bulk copies with scalar address oracle, no GPU"]
fn private_rectangle_target_copy_profile() {
    let Some(dump) = rectangle_capture() else {
        return;
    };
    let (runtime, pages, states) = rectangle_capture_states(&dump);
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
        .device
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
/// RGBA8 constant colours of mip levels 1.. in `textured_chain_fixture`.
const CHAIN_COLOURS: [[u8; 4]; 8] = [
    [0, 0, 0, 0],
    [255, 0, 255, 255],
    [0, 255, 255, 255],
    [255, 255, 0, 255],
    [128, 0, 0, 255],
    [0, 128, 0, 255],
    [0, 0, 128, 255],
    [128, 128, 128, 255],
];

fn textured_fixture(filtered: bool, tile: u32) -> opgpu_runtime::dump::Dump {
    textured_size_fixture(filtered, tile, 64, 64)
}

fn textured_size_fixture(
    filtered: bool,
    tile: u32,
    width: u32,
    height: u32,
) -> opgpu_runtime::dump::Dump {
    textured_chain_fixture(filtered, tile, width, height, 1)
}

/// `textured_size_fixture` with `levels` mip levels (POW2_PAD as Mesa sets it
/// for mipmapped surfaces). One level keeps the original T# words. Level `l`
/// past zero is filled with `CHAIN_COLOURS[l]`.
fn textured_chain_fixture(
    filtered: bool,
    tile: u32,
    width: u32,
    height: u32,
    levels: u32,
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
    let mut pitch = width.div_ceil(pitch_align) * pitch_align;
    let (t, resource) = loop {
        let t = [
            (tex_va >> 8) as u32,
            10 << 20,
            (width - 1) | (height - 1) << 14,
            0xfac | tile << 20 | 9 << 28 | (levels - 1) << 16 | u32::from(levels > 1) << 25,
            (pitch - 1) << 13,
            0,
            0,
            0,
        ];
        // A chain's pitch is the resolver's layout pitch (AddrLib).
        match opgpu_gcn_spirv::image::Resource::new(&t) {
            Ok(resource) => break (t, resource),
            Err(opgpu_gcn_spirv::image::AdmissionError::Surface(
                opgpu_surface::resolve::Refusal::Pitch { layout, .. },
            )) if levels > 1 && layout != pitch => pitch = layout,
            Err(e) => panic!("textured fixture T#: {e}"),
        }
    };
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
    for l in &resource.surface().levels[1..] {
        for y in 0..(height >> l.level).max(1) {
            for x in 0..(width >> l.level).max(1) {
                let at = (l.offset + l.layout.offset(x, y, 0)) as usize;
                texture[at..at + 4].copy_from_slice(&CHAIN_COLOURS[l.level as usize]);
            }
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

/// Authored Celeste-like alpha test over the sampled alpha. The texture's left
/// half has alpha zero; its right half has alpha one. The final export is either
/// skipped under empty EXEC or paired with a NULL/DONE discard completion.
fn alpha_test_fixture(null_completion: bool, ln_if_else: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = textured_fixture(false, 13);
    let mut tail = vec![0x7c220ef0]; // v_cmpx_lt_f32_e32 vcc,0.5,v7
    if null_completion {
        // execz DONE; exp mrt0 v[4:7]; DONE: exp null off,off,off,off done vm.
        tail.extend([0xbf880002, 0xf800000f, 0x07060504, 0xf8001890, 0]);
    } else if ln_if_else {
        // execz END; s_cmp_eq 0,0; s_cbranch_scc1 ELSE;
        // exp mrt0 v[4:7] done; s_branch END; ELSE: same color export.
        tail.extend([
            0xbf880007, 0xbf068080, 0xbf850003, 0xf800080f, 0x07060504, 0xbf820002, 0xf800080f,
            0x07060504,
        ]);
    } else {
        tail.extend([0xbf880002, 0xf800080f, 0x07060504]);
    }
    tail.push(0xbf810000);
    // Replace the authored fixture's terminal export at dword 64.
    page_mut(&mut dump, 0)[512..512 + tail.len() * 4].copy_from_slice(&to_bytes(&tail));
    // TYPE 9, tile 13, 64x64 RGBA8 UNORM, matching textured_fixture.
    let layout = opgpu_tiling::Layout::new(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        opgpu_tiling::Surface {
            tile_index: 13,
            element_bytes: 4,
            pitch: 64,
            height: 64,
        },
    )
    .unwrap();
    let texture = page_mut(&mut dump, 3);
    for y in 0..64 {
        for x in 0..64 {
            let at = layout.offset(x, y, 0) as usize;
            texture[at + 3] = if x < 32 { 0 } else { 255 };
        }
    }
    dump
}

#[test]
fn alpha_test_shaders_and_ln_if_else_validate_with_discard_exits() {
    for (null, ln) in [(false, false), (true, false), (false, true)] {
        compile_frame(alpha_test_fixture(null, ln));
    }
    compile_frame(alpha_test_mrt_completion_fixture());
    let mut null = alpha_test_fixture(true, false);
    // All four source fields are disabled. Their ignored encodings may name
    // registers outside this shader's allocation without creating a read.
    page_mut(&mut null, 0)[532..536].copy_from_slice(&u32::MAX.to_le_bytes());
    compile_frame(null.clone());
    // NULL never sends color, including when its data enable bits are set.
    page_mut(&mut null, 0)[528..532].copy_from_slice(&0xf800189fu32.to_le_bytes());
    compile_frame(null);
}

fn alpha_test_mrt_completion_fixture() -> opgpu_runtime::dump::Dump {
    let mut dump = alpha_test_fixture(true, false);
    // The final valid mask may also be sent with zero data enables on MRT0.
    page_mut(&mut dump, 0)[528..532].copy_from_slice(&0xf8001800u32.to_le_bytes());
    page_mut(&mut dump, 0)[532..536].copy_from_slice(&u32::MAX.to_le_bytes());
    dump
}

#[test]
fn alpha_test_cpu_oracle_exports_only_surviving_pixels() {
    let queries = [[8, 55], [8, 8], [55, 55], [55, 8]];
    for (null, ln) in [(false, false), (true, false), (false, true)] {
        let dump = alpha_test_fixture(null, ln);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let stats = draw_probe::colours_at(
            &runtime.device.mappings,
            &pages,
            states.last().unwrap(),
            Some(&queries),
        );
        assert_eq!(stats.points.len(), 2);
        for (point, (xy, rgba)) in stats
            .points
            .iter()
            .zip([([55, 55], [0., 1., 0., 1.]), ([55, 8], [1.; 4])])
        {
            assert_eq!(point.xy, xy);
            assert_eq!(point.rgba, rgba);
        }
    }
    // LLVM kill-all lowering: clear EXEC, send NULL/DONE, end the wave.
    // No MRT export is needed on this path and the CPU oracle produces none.
    let mut killed = alpha_test_fixture(true, false);
    page_mut(&mut killed, 0)[512..528].copy_from_slice(&opgpu_pm4::words::to_bytes(&[
        0xbefe0480, 0xf8001890, 0, 0xbf810000,
    ]));
    compile_frame(killed.clone());
    let (runtime, pages, states) = rectangle_capture_states(&killed);
    let stats = draw_probe::colours_at(
        &runtime.device.mappings,
        &pages,
        states.last().unwrap(),
        Some(&queries),
    );
    assert!(stats.points.is_empty());
}

#[test]
#[ignore = "requires headless Vulkan; alpha-test survivors render and discarded pixels preserve the target"]
fn alpha_test_shaders_and_ln_if_else_render_survivors_and_preserve_discarded_pixels() {
    let expected = execute_synthetic_pixels(alpha_test_fixture(false, false));
    for (x, y, color) in [
        (8, 55, [17; 4]),
        (8, 8, [17; 4]),
        (55, 55, [0, 255, 0, 255]),
        (55, 8, [255; 4]),
    ] {
        assert_eq!(&expected[(y * 64 + x) * 4..(y * 64 + x + 1) * 4], &color);
    }
    for (null, ln) in [(true, false), (false, true)] {
        assert_eq!(
            execute_synthetic_pixels(alpha_test_fixture(null, ln)),
            expected
        );
    }
    assert_eq!(
        execute_synthetic_pixels(alpha_test_mrt_completion_fixture()),
        expected
    );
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
            .device
            .mappings
            .read(&pages, 2, 0x1_0003_0000, &mut before)
            .unwrap();
        replay
            .device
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
        opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
            .unwrap();
    let first = discover(&runtime.device.mappings, &pages, 2, shader, &program, &[]).unwrap();
    let site = first.keys().next().copied().unwrap();
    assert_eq!(first[&site].resources[0].surface().base, 0x1_0003_0000);
    let resource_va = 0x1_0000_4000 + 3072;
    runtime
        .device
        .mappings
        .write(
            &mut pages,
            2,
            resource_va,
            &((0x1_0003_4000u64 >> 8) as u32).to_le_bytes(),
        )
        .unwrap();
    let changed = discover(&runtime.device.mappings, &pages, 2, shader, &program, &[]).unwrap();
    assert_eq!(changed[&site].resources[0].surface().base, 0x1_0003_4000);
    runtime
        .device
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
        .device
        .mappings
        .write(
            &mut pages,
            2,
            sampler_va,
            &(2u32 | 2 << 3 | 1 << 12 | 5 << 9).to_le_bytes(),
        )
        .unwrap();
    assert!(
        matches!(discover(&runtime.device.mappings,&pages,2,shader,&program,&[]),Err(Error::Admission(e)) if e.reason()=="sampler reserved MAX_ANISO_RATIO")
    );
    let mut dump = textured_fixture(false, 13);
    let word = 2u32 | 2 << 3 | 1 << 12 | 5 << 9;
    page_mut(&mut dump, 0)[3104..3108].copy_from_slice(&word.to_le_bytes());
    assert_refusal_preserves_pixels_and_eop(dump, "sampler reserved MAX_ANISO_RATIO");
    let mut packed = textured_fixture(false, 13);
    page_mut(&mut packed, 0)[3076..3080].copy_from_slice(&(6u32 << 20).to_le_bytes());
    assert_refusal_preserves_pixels_and_eop(
        packed,
        "packed 10_11_11 image NUM_FORMAT other than FLOAT",
    );
    assert!(matches!(
        discover(
            &runtime.device.mappings,
            &pages,
            2,
            shader,
            &program,
            &[(sampler_va, sampler_va + 4)]
        ),
        Err(Error::Resident)
    ));
    runtime
        .device
        .mappings
        .attr(2, sampler_va, 4, opgpu_runtime::GPU_WRITE)
        .unwrap();
    assert!(matches!(
        discover(&runtime.device.mappings, &pages, 2, shader, &program, &[]),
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
            discover(&runtime.device.mappings, &pages, 2, shader, &program, &[]),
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
    let bindings = discover(&runtime.device.mappings, &pages, 2, shader, &program, &[]).unwrap();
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
        .device
        .mappings
        .attr(2, 0x1_0003_0000, 16384, opgpu_runtime::GPU_WRITE)
        .unwrap();
    runtime.lane.draws = Some(Default::default());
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
        .device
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
        runtime.lane.draws = Some(Default::default());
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
                        .device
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
                        .device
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
                                if !keep(draw_index, &d, &runtime.device.mappings, &pages) {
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
                    let maps = runtime.device.mappings.entries(ctx).unwrap();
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
            .device
            .mappings
            .read(&pages, 2, fixture::TARGET, &mut target)
            .unwrap();
        assert!(target.iter().all(|v| *v == 17));
    }
}

fn texture_capture() -> Option<opgpu_runtime::dump::Dump> {
    let path = private_capture::file("OPGPU_TEXTURE_FRAME", "draw-textures-00.opgpdump")?;
    Some(opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap())
}

#[test]
#[ignore = "requires OPGPU_TEXTURE_FRAME; actual descriptor admission and native/spill image compilation, no GPU"]
fn private_texture_descriptors_and_shaders_validate_without_gpu() {
    use opgpu_drawstate::state::Stage;
    let Some(dump) = texture_capture() else {
        return;
    };
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let mut found = std::collections::BTreeSet::new();
    for d in states {
        let ps = d.shader(Stage::Ps).unwrap();
        let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, ps.addr)
            .unwrap();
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
                opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
                    .unwrap();
            assert_eq!(
                opgpu_runtime::draw::DrawEngine::program_refusal(&program),
                None,
                "captured {:?} instruction/EXEC gate",
                shader.stage
            );
            let bindings = if shader.stage == Stage::Ps {
                opgpu_runtime::textures::discover(
                    &runtime.device.mappings,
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
    let Some(dump) = texture_capture() else {
        return;
    };
    let (initial, pages, states) = rectangle_capture_states(&dump);
    let d = states
        .iter()
        .find(|d| {
            let ps = d.shader(Stage::Ps).unwrap();
            opgpu_runtime::draw::read_program(&initial.device.mappings, &pages, 2, ps.addr)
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
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut output = Output::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap();
    let engine = runtime.lane.draws.as_ref().unwrap();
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
        r.device
            .mappings
            .read(p, 2, surface.base, &mut tiled)
            .unwrap();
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
fn resident_texture_alias_is_a_dependency_before_texel_execution() {
    use opgpu_drawstate::state::Stage;
    for dump in [
        resident_texture_feedback_fixture(),
        setup_rgba_feedback_fixture(),
    ] {
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let shader = states.last().unwrap().shader(Stage::Ps).unwrap();
        let program =
            opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
                .unwrap();
        assert!(opgpu_runtime::textures::discover(
            &runtime.device.mappings,
            &pages,
            2,
            shader,
            &program,
            &[]
        )
        .is_ok());
        assert!(matches!(
            opgpu_runtime::textures::discover(
                &runtime.device.mappings,
                &pages,
                2,
                shader,
                &program,
                &[(fixture::TARGET, fixture::TARGET + 16384)]
            ),
            Err(opgpu_runtime::textures::Error::Resident)
        ));
        assert!(opgpu_runtime::textures::discover(
            &runtime.device.mappings,
            &pages,
            2,
            shader,
            &program,
            &[(fixture::TARGET + 65536, fixture::TARGET + 81920)]
        )
        .is_ok());
    }
}

#[test]
fn resident_texture_feedback_descriptors_and_modules_validate() {
    compile_frame(resident_texture_feedback_fixture());
}

#[test]
#[ignore = "requires headless Vulkan; table-loaded T# samples the resident CB, forcing exact publication/retry before consumption"]
fn resident_texture_alias_is_published_before_sampling() {
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    resident_texture_feedback_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.executed, 2);
    assert_eq!(engine.textured_executed, 1);
    assert_eq!(engine.phase_stats().recovery_waits, 0);
    assert_eq!(engine.feedback_retries, 1);
    assert_eq!(engine.target_loads, 2);
    assert_eq!(engine.target_readbacks, 2);
    assert!(engine.refusals.is_empty());
    assert_label_and_interrupt(&out);
    let mut pixels = vec![0; 16384];
    runtime
        .device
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
    // S35 MRT: slot 1 has no SPI_SHADER_COL_FORMAT export (tests/mrt.rs).
    assert_eq!(
        opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
        Some("skipped_mrt_target_without_export")
    );
}

#[path = "support/draw_probe.rs"]
mod draw_probe;

#[test]
#[ignore = "requires OPGPU_TEXTURE_FRAME; CPU interpreter colour/alpha statistics, no GPU"]
fn private_texture_colour_path_statistics_without_gpu() {
    use opgpu_drawstate::state::Stage;
    let Some(dump) = texture_capture() else {
        return;
    };
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let mut visible = 0;
    for (n, d) in states.iter().enumerate() {
        if d.targets.len() != 1 {
            continue;
        }
        let p = opgpu_runtime::draw::read_program(
            &runtime.device.mappings,
            &pages,
            2,
            d.shader(Stage::Ps).unwrap().addr,
        )
        .unwrap();
        let stats = draw_probe::colours(&runtime.device.mappings, &pages, d);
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
        let stats = draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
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
    let Some(dump) = texture_capture() else {
        return;
    };
    let (initial, pages, states) = rectangle_capture_states(&dump);
    let mut compared = 0;
    for (n, d) in states
        .iter()
        .enumerate()
        .filter(|(_, d)| d.targets.len() == 1)
    {
        let ps = d.shader(Stage::Ps).unwrap();
        let program =
            opgpu_runtime::draw::read_program(&initial.device.mappings, &pages, 2, ps.addr)
                .unwrap();
        if !program
            .insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
        {
            continue;
        }
        let stats = draw_probe::colours(&initial.device.mappings, &pages, d);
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
        assert_eq!(runtime.lane.draws.as_ref().unwrap().executed, 1);
        assert_eq!(runtime.lane.draws.as_ref().unwrap().textured_executed, 1);
        let (_, _, control_events, _) =
            replay_filtered_draws(&dump, false, Some(&surface), |i, _, _, _| i == n);
        assert_eq!(events.events, control_events.events);
        let level = &surface.levels[0];
        let mut max_error = 0f32;
        for point in &stats.points {
            let [x, y] = point.xy;
            let va = surface.base + level.layout.offset(x, y, 0);
            let mut actual = [0; 4];
            runtime
                .device
                .mappings
                .read(&pixels, 2, va, &mut actual)
                .unwrap();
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
    let Some(path) = std::env::var_os("OPGPU_TEXTURE_PPM")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
    else {
        eprintln!("SKIP private framebuffer comparison: set OPGPU_TEXTURE_PPM to the matching private P6 frame");
        return;
    };
    let ppm = std::fs::read(path).unwrap();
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
    let Some(dump) = texture_capture() else {
        return;
    };
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let queries: std::collections::BTreeSet<_> = states
        .iter()
        .filter(|d| d.targets.len() == 1)
        .flat_map(|d| {
            draw_probe::colours(&runtime.device.mappings, &pages, d)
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
    let first =
        draw_probe::colours_at(&runtime.device.mappings, &pages, &states[0], Some(&queries));
    assert_eq!(first.points.len(), queries.len());
    assert!(first.points.iter().all(|p| p.rgba == [0.; 4]));
    for d in &states {
        assert_eq!(d.targets.len(), 1);
        assert_eq!(d.targets[0].format(), 10);
        assert_eq!(d.targets[0].number_type(), 0);
        assert_eq!(d.targets[0].comp_swap(), 1);
        assert!(d.targets[0].blend == 0 || d.targets[0].blend == 0x65010504);
        let stats = draw_probe::colours_at(&runtime.device.mappings, &pages, d, Some(&queries));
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
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summary = future_root_in_render_target_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summary[0].executed_draws, 1);
    assert_eq!(runtime.lane.draws.as_ref().unwrap().executed, 1);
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
    let p =
        opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, ps.addr).unwrap();
    let bindings =
        opgpu_runtime::textures::discover(&runtime.device.mappings, &pages, 2, ps, &p, &[])
            .unwrap();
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
            let stats = draw_probe::colours(&initial.device.mappings, &pages, d);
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
            // An authored BC1 descriptor with a NUM_FORMAT outside Mesa's
            // BCn translation (USCALED) must still be captured and described,
            // even though it is not admitted.
            page_mut(&mut dump, 0)[3076..3080].copy_from_slice(
                &(opgpu_drawstate::regs::enums::img_data_format::IMG_DATA_FORMAT_BC1 << 20
                    | 4 << 26)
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
        let code = opgpu_runtime::draw::read_program(&r.device.mappings, &p, 2, ps.addr).unwrap();
        let (resources, result) =
            opgpu_runtime::textures::inspect_resources(&r.device.mappings, &p, 2, ps, &code);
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
    // CIK DB_DEPTH_CONTROL explicitly disables tests/bounds when the
    // corresponding buffer is invalid, even when the enable bits are set.
    for ctrl in [1, 2, 8] {
        regs.write(reg::DB_DEPTH_CONTROL, [ctrl]).unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
            None
        );
    }
    for ctrl in [1 << 30, 1 << 31, 1 << 19] {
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
    let Some(paths) = private_capture::frames("OPGPU_SETUP_LAYOUTS_DIR") else {
        return;
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut no_outputs = 0;
    let mut depth_only = 0;
    let mut depth_colour = 0;
    let mut texts = 0;
    let mut feedback_links = 0;
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let dump = opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap();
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
            if is_text_line(&d, &runtime.device.mappings, &pages) {
                let ps = d.shader(Stage::Ps).unwrap();
                let program =
                    opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, ps.addr)
                        .unwrap();
                if program.extent() == 67 {
                    is_text = true;
                    let probes = draw_probe::colours(&runtime.device.mappings, &pages, &d);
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
                let program = opgpu_runtime::draw::read_program(
                    &runtime.device.mappings,
                    &pages,
                    2,
                    shader.addr,
                )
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
                        &runtime.device.mappings,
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
                        let probes = draw_probe::colours(&runtime.device.mappings, &pages, &d);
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
    assert!(depth_only > 0 && depth_colour > 0 && texts > 0);
    if no_outputs == 0 {
        eprintln!("SKIP corpus-only no-output coverage: this capture has no such draw; public refusal gates retain that contract");
    }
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
            assert!(runtime.lane.draws.is_none());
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
    for cropped in [false, true] {
        for barrier in [false, true] {
            compile_frame(depth_handoff_fixture(cropped, barrier));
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
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert!(summaries.iter().all(|s| s.skipped_draws == 0));
        assert_eq!(summaries.iter().map(|s| s.executed_draws).sum::<u64>(), 1);
        assert!(runtime.lane.draws.as_ref().unwrap().refusals.is_empty());
        assert_label_and_interrupt(&out);
        let mut depth = vec![0; 8192];
        runtime
            .device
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
            runtime.lane.draws = Some(Default::default());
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
                .device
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
                .device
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

/// Depth-export draws outside the amendment's subset refuse by name before any
/// GPU work, with pixels and EOP preserved: two depth exports on a path, a
/// Z_32_FLOAT target and a 16-bit Z export format. (A program that writes
/// EXEC is refused by `depth_export_proof`, unit-tested in
/// `draw_programs.rs`; this fixture's buffer-only PS refuses it earlier.)
#[test]
fn depth_export_outside_the_subset_is_refused_by_name() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    let z_vm = [0xf8001081, 0]; // exp mrtz v0, off, off, off vm
    let colour = [
        0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
    ];
    let one = [&[0x7e0002f0][..], &z_vm, &colour].concat();
    let cases: [(&[u32], u32, u32, &str); 3] = [
        (
            &[&[0x7e0002f0][..], &z_vm, &z_vm, &colour].concat(),
            1,
            1,
            "skipped_depth_export_sequence",
        ),
        (&one, 1, 3, "skipped_depth_export_z32_float"),
        (&one, 4, 1, "skipped_depth_export_format"),
    ];
    for (ps, z_format, z_info, reason) in cases {
        let mut dump = setup_depth_fixture((7 << 4) | 6, false);
        inject_setup_context(
            &mut dump,
            &[
                (reg::SPI_SHADER_Z_FORMAT, z_format),
                (reg::DB_SHADER_CONTROL, 0x11),
                (reg::DB_Z_INFO, z_info | (5 << 20)),
            ],
        );
        page_mut(&mut dump, 0)[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(ps));
        assert_refusal_preserves_pixels_and_eop(dump, reason);
    }
}

/// ADR-019 amendment 2026-12-09 "pixel-shader depth export into 16-bit depth"
/// (S35 ln30, `docs/research/s35-zexport.md`): a PS writes depth with
/// `exp mrtz` (32_R, EARLY_Z_THEN_LATE_Z) into the D16 fixture (stored 0.25,
/// interpolated depth 0.5). The test and the write use the exported depth,
/// clamped to PA_SC_VPORT_ZMIN/ZMAX; the stored code may differ from the
/// nearest code by one (the accepted gap), exact codes stay exact. A NaN
/// depth refuses the draw and keeps the target. Authored words (LLVM
/// `llvm-mc -mcpu=gfx701`).
#[test]
#[ignore = "requires headless Vulkan; pixel depth export into D16: clamp, late tests, nonfinite refusal"]
fn depth_export_into_d16_writes_the_clamped_shader_depth() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    let always = (7 << 4) | 6;
    let less = (1 << 4) | 6;
    // (DB_DEPTH_CONTROL, ZMIN, ZMAX, exported depth, covered pixel's
    // expected code).
    for (control, zmin, zmax, depth, expected) in [
        (always, 0.0f32, 1.0f32, 0.3f32, Some(0.3 * 65535.0)),
        // The interpolated 0.5 would fail LESS against 0.25; the export passes.
        (less, 0.0, 1.0, 0.1, Some(0.1 * 65535.0)),
        (less, 0.0, 1.0, 0.3, Some(f64::from(0x4000))),
        (always, 0.0, 1.0, 1.5, Some(65535.0)),
        (always, 0.0, 1.0, -0.5, Some(0.0)),
        (always, 0.0, 1.0, f32::INFINITY, None),
        (always, 0.0, 0.75, 0.9, Some(0.75 * 65535.0)),
        // A nonzero ZMIN raises the export; under LESS the clamped 0.4
        // fails against the stored 0.25, the unclamped 0.1 would pass.
        (always, 0.4, 1.0, 0.1, Some(0.4 * 65535.0)),
        (less, 0.4, 1.0, 0.1, Some(f64::from(0x4000))),
        (always, 0.0, 1.0, f32::NAN, None),
    ] {
        let mut dump = setup_depth_fixture(control, false);
        inject_setup_context(
            &mut dump,
            &[
                (reg::SPI_SHADER_Z_FORMAT, 1),
                (reg::DB_SHADER_CONTROL, 0x11),
                (reg::PA_SC_VPORT_ZMIN_0, zmin.to_bits()),
                (reg::PA_SC_VPORT_ZMAX_0, zmax.to_bits()),
            ],
        );
        // v_mov_b32 v0, depth; exp mrtz v0, off, off, off vm; the fixture's
        // colour moves; exp mrt0 v0, v1, v2, v3 done vm; s_endpgm.
        let ps = [
            0x7e0002ff,
            depth.to_bits(),
            0xf8001081,
            0,
            0x7e0002f0,
            0x7e0202f2,
            0x7e040280,
            0x7e0602f2,
            0xf800180f,
            0x03020100,
            0xbf810000,
        ];
        page_mut(&mut dump, 0)[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
        let (_, _, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let surface = opgpu_surface::resolve::depth_plane(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &d.depth.target.unwrap(),
        )
        .unwrap();
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        let case = format!("control={control:#x} zmin={zmin} zmax={zmax} depth={depth}");
        let engine = runtime.lane.draws.as_ref().unwrap();
        if expected.is_some() {
            assert_eq!(
                (summaries[0].executed_draws, summaries[0].skipped_draws),
                (1, 0),
                "{case}: {:?}",
                engine.refusals
            );
            assert_label_and_interrupt(&out);
        } else {
            assert_eq!(summaries[0].executed_draws, 0, "{case}");
            assert_eq!(
                engine.refusals.get("skipped_depth_export_nonfinite"),
                Some(&1),
                "{case}: {:?}",
                engine.refusals
            );
        }
        let mut bytes = vec![0; 8192];
        runtime
            .device
            .mappings
            .read(&pages, 2, surface.base, &mut bytes)
            .unwrap();
        for (x, y, covered) in [(8, 55, true), (55, 8, false)] {
            let at = surface.levels[0].layout.offset(x, y, 0) as usize;
            let got = f64::from(u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()));
            let want = match expected {
                Some(code) if covered => code,
                _ => f64::from(0x4000),
            };
            // Exact codes convert exactly; others within one code.
            let tolerance = if want.fract() == 0.0 { 0.0 } else { 1.0 };
            assert!(
                (got - want).abs() <= tolerance,
                "{case} ({x},{y}) depth={got} expected={want}"
            );
        }
    }
}

/// S35 ln19 depth-bounds cases on the D16 fixture: stored depth 0.25
/// (0x4000), fragments at 0.5 (0x8000). Each is (DB_DEPTH_CONTROL, [MIN, MAX],
/// pass). Inside/outside are chosen so that a test of the fragment's own depth
/// would give the opposite answer for the first two cases.
const DEPTH_BOUNDS_CASES: [(u32, [f32; 2], bool); 4] = [
    // Z ALWAYS + write + bounds: stored inside, fragment outside.
    (0x7e, [0.0, 0.3], true),
    // Stored outside, fragment inside.
    (0x7e, [0.4, 1.0], false),
    // Bounds alone (Z and stencil off, the ln19 0x778 shape): colour only.
    (0x778, [0.2, 0.3], true),
    // An empty range fails every pixel.
    (0x778, [0.3, 0.2], false),
];

fn setup_depth_bounds_fixture(control: u32, bounds: [f32; 2]) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    let mut dump = setup_depth_fixture(control, true);
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_DEPTH_BOUNDS_MIN, bounds[0].to_bits()),
            (reg::DB_DEPTH_BOUNDS_MAX, bounds[1].to_bits()),
        ],
    );
    dump
}

#[test]
fn setup_depth_bounds_state_and_modules_validate() {
    use opgpu_drawstate::state::DrawPacket;
    for (control, bounds, _) in DEPTH_BOUNDS_CASES {
        let dump = setup_depth_bounds_fixture(control, bounds);
        let (_, _, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        assert!(d.depth.depth_bounds());
        assert_eq!(d.depth.bounds, (bounds[0], bounds[1]));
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
            None,
            "{control:#x} {bounds:?}"
        );
        compile_frame(dump);
    }
    // Outside Vulkan's [0, 1] (no VK_EXT_depth_range_unrestricted): named.
    let dump = setup_depth_bounds_fixture(0x778, [0.0, 2.0]);
    let (_, _, states) = rectangle_capture_states(&dump);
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
        Some("skipped_depth_bounds_range")
    );
}

#[test]
#[ignore = "requires Vulkan with depthBounds; the DB bounds test compares the stored depth, not the fragment depth"]
fn setup_depth_bounds_gpu_test_the_stored_depth() {
    for (control, bounds, pass) in DEPTH_BOUNDS_CASES {
        let dump = setup_depth_bounds_fixture(control, bounds);
        let (_, _, states) = rectangle_capture_states(&dump);
        let surface = opgpu_surface::resolve::depth_plane(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &states.last().unwrap().depth.target.unwrap(),
        )
        .unwrap();
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        let engine = runtime.lane.draws.as_ref().unwrap();
        assert_eq!(
            (summaries[0].executed_draws, summaries[0].skipped_draws),
            (1, 0),
            "{control:#x} {bounds:?}: {:?}",
            engine.refusals
        );
        assert_label_and_interrupt(&out);
        let mut depth = vec![0; 8192];
        runtime
            .device
            .mappings
            .read(&pages, 2, surface.base, &mut depth)
            .unwrap();
        let writes = control & 4 != 0;
        for (x, y, covered) in [(8, 55, true), (55, 8, false)] {
            let at = surface.levels[0].layout.offset(x, y, 0) as usize;
            let got = u16::from_le_bytes(depth[at..at + 2].try_into().unwrap());
            let expected = if pass && writes && covered {
                0x8000
            } else {
                0x4000
            };
            assert!(
                (i32::from(got) - expected).abs() <= 1,
                "{control:#x} {bounds:?} ({x},{y}) depth={got:#x}"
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
            .device
            .mappings
            .read(&pages, 2, fixture::TARGET, &mut bytes)
            .unwrap();
        let at = colour_surface.levels[0].layout.offset(8, 55, 0) as usize;
        let expected: [u8; 4] = if pass { [0, 255, 128, 255] } else { [17; 4] };
        assert_eq!(&bytes[at..at + 4], &expected, "{control:#x} {bounds:?}");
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
#[ignore = "requires Vulkan; batched D16 draws consume earlier depth writes and wait once before EOP"]
fn setup_batched_depth_visibility_and_single_fence() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    use opgpu_runtime::dump::Record;
    for colour in [false, true] {
        let mut dump = setup_depth_fixture((7 << 4) | 6, colour);
        for record in &mut dump.records {
            if let Record::Page { id: 0, bytes, .. } = record {
                let positions = bytes[512..560].to_vec();
                bytes[1024..1072].copy_from_slice(&positions);
                for vertex in 0..3 {
                    bytes[1024 + vertex * 16 + 8..1024 + vertex * 16 + 12]
                        .copy_from_slice(&(-0.25f32).to_le_bytes());
                }
            }
        }
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            let mut extra = words[at..at + 3].to_vec();
            extra.extend([
                pkt3(opcode::SET_SH_REG, 1, false),
                reg::SPI_SHADER_USER_DATA_VS_0 - 0x2c00,
                0x4400,
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                reg::DB_DEPTH_CONTROL - 0xa000,
                (1 << 4) | 6,
            ]);
            extra.extend_from_slice(&words[at..at + 3]);
            words.splice(at..at + 3, extra);
        });
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut output = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut output)
            .unwrap();
        assert_eq!(summaries[0].executed_draws, 2);
        assert_eq!(summaries[0].skipped_draws, 0);
        assert_label_and_interrupt(&output);
        let phases = runtime.lane.draws.as_ref().unwrap().phase_stats();
        assert_eq!(phases.queued_draws, 2);
        assert_eq!(phases.fence_waits, 1);
        assert_eq!(phases.command_buffers, 1);
        let surface = opgpu_surface::resolve::depth_plane(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &captured_state(&runtime).depth.target.unwrap(),
        )
        .unwrap();
        let mut bytes = vec![0; 8192];
        runtime
            .device
            .mappings
            .read(&pages, 2, surface.base, &mut bytes)
            .unwrap();
        let at = surface.levels[0].layout.offset(8, 55, 0) as usize;
        let depth = u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
        assert!(
            (i32::from(depth) - 0x6000).abs() <= 1,
            "colour={colour} depth={depth:#x}"
        );
    }
}

#[test]
#[ignore = "requires headless Vulkan; 1D RGBA16F nearest/linear samples against CPU, ignoring the absent Y coordinate"]
fn setup_1d_half_float_gpu_matches_cpu() {
    for filtered in [false, true] {
        let dump = setup_1d_float_fixture(filtered);
        let (initial, pages, states) = rectangle_capture_states(&dump);
        let probes = draw_probe::colours(&initial.device.mappings, &pages, states.last().unwrap());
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
    runtime.lane.draws = Some(Default::default());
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
        .device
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
    assert_eq!(runtime.lane.draws.as_ref().unwrap().feedback_retries, 1);
    assert_label_and_interrupt(&out);
}

#[test]
fn setup_no_output_draw_is_explicitly_refused_and_preserves_memory() {
    let mut dump = fixture::fixture();
    edit_register(&mut dump, opgpu_drawstate::regs::reg::CB_TARGET_MASK, 0);
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 0);
    assert_eq!(summaries[0].skipped_draws, 1);
    assert_eq!(
        runtime.lane.draws.as_ref().unwrap().refusals["skipped_no_output_contract"],
        1
    );
    let mut pixels = vec![0; 16384];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    assert!(pixels.iter().all(|b| *b == 17));
    assert_label_and_interrupt(&out);
}

#[test]
#[ignore = "requires OPGPU_SETUP_LAYOUTS_DIR and headless Vulkan; complete setup captures; only explicit no-output refusals; colour/depth memory checked at every LABEL"]
fn private_setup_submissions_gpu_check_admission_and_label_ordering() {
    let Some(paths) = private_capture::frames("OPGPU_SETUP_LAYOUTS_DIR") else {
        return;
    };
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let dump = opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap();
        let (runtime, _, out, summaries) = replay_with_target_checks_at_labels(&dump);
        let engine = runtime.lane.draws.as_ref().unwrap();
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
    let Some(paths) = private_capture::frames("OPGPU_SETUP_LAYOUTS_DIR") else {
        return;
    };
    let mut draws = 0;
    let mut vertices = 0;
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let dump = opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap();
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        for d in states {
            if d.depth.depth_test() {
                vertices += draw_probe::vertex_memory(&runtime.device.mappings, &pages, &d);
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
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = setup_background_refresh_fixture()
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 2);
    assert_eq!(summaries[0].skipped_draws, 0);
    let mut pixels = vec![0; 16384];
    runtime
        .device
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
    runtime.lane.draws = Some(Default::default());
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

fn depth_handoff_fixture(cropped: bool, barrier: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = setup_depth_fixture(0x76, false);
    if cropped {
        // Prepass writes 128x64; colour consumes only the left 64x64.
        // LABEL snapshots compare the entire original D16 allocation.
        edit_register(&mut dump, reg::DB_DEPTH_SIZE, 15 | (7 << 11));
        edit_register(&mut dump, reg::DB_DEPTH_SLICE, 127);
        edit_register(&mut dump, reg::PA_CL_VPORT_XSCALE, 64f32.to_bits());
        edit_register(&mut dump, reg::PA_CL_VPORT_XOFFSET, 64f32.to_bits());
        for record in &mut dump.records {
            match record {
                opgpu_runtime::dump::Record::Page { id: 4, bytes, .. } => {
                    *bytes = 0x4000u16.to_le_bytes().repeat(8192)
                }
                opgpu_runtime::dump::Record::Message(m)
                    if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 4u32.to_le_bytes() =>
                {
                    m[28..36].copy_from_slice(&16384u64.to_le_bytes())
                }
                _ => (),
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
        let mut extra = Vec::new();
        if barrier {
            extra.extend([pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0]);
        }
        extra.extend([
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::DB_DEPTH_CONTROL - 0xa000,
            0x22,
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::CB_TARGET_MASK - 0xa000,
            15,
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::PA_CL_VPORT_XSCALE - 0xa000,
            32f32.to_bits(),
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::PA_CL_VPORT_XOFFSET - 0xa000,
            32f32.to_bits(),
        ]);
        extra.extend(draw);
        words.splice(at..at, extra);
    });
    dump
}

#[test]
#[ignore = "requires headless Vulkan; depth-only prepass then EQUAL read-only colour pass over the same tiled D16 allocation"]
fn setup_d16_gpu_prepass_equal_colour_pass_shares_guest_depth() {
    for cropped in [false, true] {
        for barrier in [false, true] {
            let dump = depth_handoff_fixture(cropped, barrier);
            let (runtime, pages, out, summaries) = replay_with_target_checks_at_labels(&dump);
            assert_eq!(summaries[0].executed_draws, 2);
            assert_eq!(summaries[0].skipped_draws, 0);
            assert_eq!(
                runtime.lane.draws.as_ref().unwrap().depth_handoffs,
                u64::from(!barrier)
            );
            let mut pixels = vec![0; 16384];
            runtime
                .device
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
    }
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
        let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, ps.addr)
            .unwrap();
        assert_eq!(
            p.insts
                .iter()
                .filter(|(_, i)| i.name().starts_with("s_buffer_load"))
                .count(),
            2
        );
        let bindings =
            opgpu_runtime::textures::discover(&runtime.device.mappings, &pages, 2, ps, &p, &[])
                .unwrap();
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
    let expected = draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
    assert!(expected.probes > 0 && expected.samples > 0);
    for padding in [0, 0x70, 0xff] {
        let dump = setup_texture_buffer_descriptor_fixture(padding);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let ps = d.shader(Stage::Ps).unwrap();
        let launch = d.launch(Stage::Ps).unwrap();
        assert_eq!(launch.user_sgprs, 4);
        assert_eq!(launch.sgpr(SgprInput::PrimMask), Some(4));
        let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, ps.addr)
            .unwrap();
        let first_interp = p
            .insts
            .iter()
            .find(|(_, i)| i.format == Format::Vintrp)
            .unwrap()
            .0;
        let mut bytes = vec![0; first_interp * 4];
        runtime
            .device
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
                    memory: &mut Mem(&runtime.device.mappings, &pages),
                    images: None,
                    max_instructions: 100,
                    memtime: 0,
                },
            )
            .unwrap();
            assert_eq!(w.m0, if broken { 48 } else { 0 });
            let mut descriptors = vec![0; 48];
            runtime
                .device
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
        let actual = draw_probe::colours(&runtime.device.mappings, &pages, d);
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
        runtime.lane.draws = Some(Default::default());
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
            let p =
                opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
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

#[test]
#[ignore = "requires headless Vulkan; EOS must publish preceding draw pixels before its exact 32-bit label"]
fn event_flush_and_eos_publish_draws_before_the_label_callback() {
    use opgpu_pm4::{header::pkt3, opcode};
    use opgpu_runtime::{
        dump::{self, Record},
        Backing,
    };
    struct Observer {
        pages: LabelPages,
        output: Output,
    }
    impl Sink for Observer {
        fn event(&mut self, event: Event) {
            if let Event::Label {
                value,
                width,
                int_sel,
                ..
            } = event
            {
                assert_eq!((value, width, int_sel), (0x1234, 4, 0));
                let mut pixels = vec![0; 16384];
                self.pages.read(2, 0, &mut pixels).unwrap();
                assert!(
                    pixels.as_chunks::<4>().0.contains(&[0, 255, 128, 255]),
                    "EOS label preceded target publication"
                );
                let mut neighbor = [0xff; 4];
                self.pages.read(1, 8196, &mut neighbor).unwrap();
                assert_eq!(neighbor, [0xa5; 4], "EOS overwrote the next fence");
            }
            self.output.event(event);
        }
        fn log(&mut self, log: Log) {
            self.output.log(log);
        }
    }
    for event in [0x62f, 0x630] {
        for flush in [None, Some(0x407), Some(0x00100716)] {
            let mut fixture = fixture::fixture();
            edit_fixture_ib(&mut fixture, |words| {
                let at = words
                    .iter()
                    .position(|&w| w == pkt3(opcode::EVENT_WRITE_EOP, 4, false))
                    .unwrap();
                let lo = words[at + 2];
                let hi = words[at + 3] & 0xffff;
                let mut tail = Vec::new();
                if let Some(control) = flush {
                    tail.extend([pkt3(opcode::EVENT_WRITE, 0, false), control]);
                }
                tail.extend([
                    pkt3(opcode::EVENT_WRITE_EOS, 3, false),
                    event,
                    lo,
                    hi | (2 << 29),
                    0x1234,
                ]);
                words.splice(at..at + 6, tail);
            });
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(Default::default());
            let mut pages = LabelPages(Default::default());
            let mut sink = Observer {
                pages: pages.clone(),
                output: Output::default(),
            };
            for record in fixture.records {
                match record {
                    Record::Page {
                        id,
                        offset,
                        mut bytes,
                    } => {
                        if id == 1 {
                            bytes[8196..8200].fill(0xa5);
                        }
                        pages.0.borrow_mut().insert(id, offset, bytes).unwrap()
                    }
                    Record::Message(bytes) => {
                        dump::execute_message(
                            &mut runtime,
                            &mut pages,
                            &bytes,
                            &mut Time,
                            &mut sink,
                        )
                        .unwrap();
                    }
                    Record::Expected(_) => unreachable!(),
                }
            }
            assert_eq!(runtime.last_summary.executed_draws, 1);
            assert_eq!(runtime.last_summary.labels, 1);
            assert_eq!(runtime.last_summary.barriers, u64::from(flush.is_some()));
            assert!(matches!(
                sink.output.events.as_slice(),
                [Event::Label { .. }, Event::SubmitComplete { .. }]
            ));
        }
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
        .map(|(va, n)| mapped.device.mappings.read_segments(2, va, n).unwrap())
        .collect();
    let mut expected = None;
    let mut result = None;
    for split in [true, false] {
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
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
                                    .device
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

fn insert_dma_after_draw(dump: &mut opgpu_runtime::dump::Dump, body: [u32; 6], repeat: bool) {
    use opgpu_pm4::{header::pkt3, opcode};
    edit_fixture_ib(dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut extra = vec![pkt3(opcode::DMA_DATA, 5, false)];
        extra.extend(body);
        if repeat {
            extra.extend(draw);
        }
        words.splice(at + 3..at + 3, extra);
    });
}

fn read_tags_dma(source: u64) -> [u32; 6] {
    // L2 source, fixed CP_DMA_READ_TAGS register sink, no memory store.
    [
        0x60000000,
        source as u32,
        (source >> 32) as u32,
        0x3022c,
        0,
        (1 << 27) | (1 << 29) | (1 << 21) | 92,
    ]
}

#[test]
#[ignore = "requires Vulkan; READ_TAGS preserves one draw batch and exact target bytes at EOP"]
fn read_tags_prefetch_keeps_draws_batched_and_matches_eager_eop_bytes() {
    struct TargetAtEop {
        backing: LabelPages,
        snapshots: Vec<Vec<u8>>,
        output: Output,
    }
    impl Sink for TargetAtEop {
        fn event(&mut self, event: Event) {
            if matches!(event, Event::Label { .. }) {
                let mut bytes = vec![0; 16384];
                opgpu_runtime::Backing::read(&self.backing, 2, 0, &mut bytes).unwrap();
                self.snapshots.push(bytes);
            }
            self.output.event(event);
        }
        fn log(&mut self, log: Log) {
            self.output.log(log);
        }
    }
    let mut dump = fixture::fixture();
    insert_dma_after_draw(&mut dump, read_tags_dma(0x1_0000_4000), true);
    let mut expected = None;
    for eager in [true, false] {
        let mut candidate = dump.clone();
        if eager {
            // An explicit zero-byte synchronization completes the first draw
            // before the prefetch, providing an eager publication reference.
            insert_dma_after_draw(&mut candidate, [0; 6], false);
        }
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = LabelPages(Default::default());
        let mut sink = TargetAtEop {
            backing: pages.clone(),
            snapshots: Vec::new(),
            output: Output::default(),
        };
        let mut sums = Vec::new();
        for record in &candidate.records {
            use opgpu_runtime::dump::{self, Record};
            match record {
                Record::Page { id, offset, bytes } => pages
                    .0
                    .borrow_mut()
                    .insert(*id, *offset, bytes.clone())
                    .unwrap(),
                Record::Message(bytes) => {
                    if let Some(sum) =
                        dump::execute_message(&mut runtime, &mut pages, bytes, &mut Time, &mut sink)
                            .unwrap()
                    {
                        sums.push(sum);
                    }
                }
                Record::Expected(_) => panic!("unexpected synthetic fixture expectation"),
            }
        }
        assert_eq!((sums[0].executed_draws, sums[0].skipped_draws), (2, 0));
        assert_label_and_interrupt(&sink.output);
        assert_eq!(sink.snapshots.len(), 1);
        assert!(sink.snapshots[0].iter().any(|&b| b != 17));
        let engine = runtime.lane.draws.as_ref().unwrap();
        assert!(engine.refusals.is_empty());
        let phases = engine.phase_stats();
        let batches = if eager { 2 } else { 1 };
        assert_eq!(engine.sync_points, batches);
        assert_eq!(phases.batches, batches);
        assert_eq!(phases.fence_waits, batches);
        assert_eq!(phases.command_buffers, batches);
        assert_eq!(phases.queued_draws, 2);
        assert_eq!(phases.merged_draws, u64::from(!eager));
        assert_eq!(phases.recovery_waits, 0);
        if eager {
            expected = Some(sink.snapshots);
        } else {
            assert_eq!(
                &sink.snapshots,
                expected.as_ref().unwrap(),
                "target bytes at EOP"
            );
        }
    }
}

#[test]
#[ignore = "requires Vulkan; queued GPU refusal resolves before an unmapped READ_TAGS source and withholds later labels"]
fn queued_gpu_refusal_precedes_read_tags_source_fault() {
    let mut dump = fixture::fixture();
    // Vertex 2's NaN is detected by the GPU after the draw has been queued.
    page_mut(&mut dump, 0)[544..548].copy_from_slice(&f32::NAN.to_le_bytes());
    let source = 0xdead0000;
    insert_dma_after_draw(&mut dump, read_tags_dma(source), false);
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let error = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap_err();
    assert!(matches!(error, opgpu_runtime::Fault::BadAddress { va, .. } if va == source));
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.phase_stats().queued_draws, 1);
    assert_eq!(engine.phase_stats().recovery_waits, 1);
    assert_eq!(engine.executed, 0);
    assert_eq!(
        engine
            .refusals
            .get("skipped_PA_CL_NANINF_CNTL_nonfinite_position"),
        Some(&1)
    );
    assert_eq!(
        (
            runtime.last_summary.executed_draws,
            runtime.last_summary.skipped_draws
        ),
        (0, 1)
    );
    assert!(matches!(out.events.as_slice(), [Event::Error { .. }]));
    let mut target = vec![0; 16384];
    runtime
        .device
        .mappings
        .read(&pages, fixture::CTX, fixture::TARGET, &mut target)
        .unwrap();
    assert_eq!(target, vec![17; 16384]);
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
        assert!(runtime.lane.draws.as_ref().unwrap().refusals.is_empty());
        assert_label_and_interrupt(&out);
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let depth = opgpu_surface::resolve::depth_plane(&tables, &d.depth.target.unwrap()).unwrap();
        let colour = opgpu_surface::resolve::color_target(&tables, &d.targets[0]).unwrap();
        let mut z = vec![0; depth.bytes as usize];
        let mut rgba = vec![0; colour.bytes as usize];
        runtime
            .device
            .mappings
            .read(&pages, 2, depth.base, &mut z)
            .unwrap();
        runtime
            .device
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
    runtime.lane.draws = Some(Default::default());
    pages
        .write(
            1,
            4096,
            &opgpu_pm4::header::pkt3(opgpu_pm4::opcode::WRITE_DATA, 3, false).to_le_bytes(),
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
    assert_eq!(runtime.lane.draws.as_ref().unwrap().executed, 1);
    let mut pixels = vec![0; 16384];
    runtime
        .device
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
                labels: None,
            },
            &mut pages,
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
        opgpu_runtime::scanout::read_frame(&runtime.device.mappings, &pages, 2, registration)
            .unwrap();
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
    runtime.lane.draws = Some(Default::default());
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
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut target)
        .unwrap();
    assert!(target.iter().all(|&b| b == 17));
}

fn setup_text_capture() -> Option<opgpu_runtime::dump::Dump> {
    let path = private_capture::file("OPGPU_SETUP_TEXT_FRAME", "draw-textures-04.opgpdump")?;
    Some(opgpu_runtime::dump::Dump::decode(&std::fs::read(path).unwrap()).unwrap())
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
    let Some(dump) = setup_text_capture() else {
        return;
    };
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let lines: Vec<_> = states
        .iter()
        .filter(|d| is_text_line(d, &runtime.device.mappings, &pages))
        .collect();
    assert!(!lines.is_empty() && lines.len() % 2 == 0);
    for pair in lines.chunks_exact(2) {
        let stats: Vec<_> = pair
            .iter()
            .map(|d| {
                assert_eq!(d.depth.depth_control & 3, 0, "stencil and depth disabled");
                assert!(d.depth.target.is_none());
                let stats = draw_probe::colours(&runtime.device.mappings, &pages, d);
                assert!(stats.samples > 0 && stats.probes > 0);
                assert_eq!(stats.source_min[..3], [1.; 3]);
                assert_eq!(stats.source_max[..3], [1.; 3]);
                assert!(stats.source_min[3] >= 0. && stats.source_max[3] <= 1.);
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
    let Some(dump) = setup_text_capture() else {
        return;
    };
    let (initial, initial_pages, snapshots) = rectangle_capture_snapshots(&dump);
    let states: Vec<_> = snapshots
        .iter()
        .map(|(regs, packets, draw)| opgpu_drawstate::state::derive(regs, packets, *draw))
        .collect();
    let mut indices: Vec<_> = states
        .iter()
        .enumerate()
        .filter_map(|(i, d)| is_text_line(d, &initial.device.mappings, &initial_pages).then_some(i))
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
        .map(|&i| draw_probe::colours(&initial.device.mappings, &initial_pages, &states[i]))
        .collect();
    // Execute each selected draw once from its own register snapshot. Patching
    // the original IBs would also patch other root occurrences of the same VA.
    let runtime = initial;
    let mut pages = initial_pages;
    runtime
        .device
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
                .execute(
                    &runtime.device.mappings,
                    &mut pages,
                    2,
                    regs,
                    packets,
                    *draw
                )
                .unwrap(),
            "draw_executed"
        );
    }
    engine.flush(&runtime.device.mappings, &mut pages).unwrap();
    assert_eq!(engine.executed, 12, "{:?}", engine.refusals);
    assert!(engine.refusals.is_empty());
    let mut tiled = vec![0; surface.bytes as usize];
    runtime
        .device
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
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R7_DIR") else {
        return;
    };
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
    let stats = draw_probe::colours(&runtime.device.mappings, &pages, d);
    assert!(stats.probes > 0);
    assert_eq!(stats.source_min[..3], [0.; 3]);
    assert_eq!(stats.source_max[..3], [0.; 3]);
}

#[test]
fn synthetic_black_clear_and_registered_scanout_share_exact_surface_addresses() {
    let mut dump = fixture::fixture();
    page_mut(&mut dump, 0)[256..268].copy_from_slice(&opgpu_pm4::words::to_bytes(&[
        0x7e000280, 0x7e020280, 0x7e040280, // Authored mov v0/v1/v2, 0.
    ]));
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let d = &states[0];
    let stats = draw_probe::colours(&runtime.device.mappings, &pages, d);
    assert!(stats.probes > 0);
    assert_eq!(stats.source_min[..3], [0.; 3]);
    assert_eq!(stats.source_max[..3], [0.; 3]);
    for (tiling, width, height, pitch) in [(0, 17, 16, 32), (1, 17, 9, 128), (1, 1920, 1080, 1920)]
    {
        let registration = opgpu_runtime::display::Registration {
            videoout: 1,
            index: 0,
            va: 0x2_0000_0000,
            width,
            height,
            pitch,
            format: opgpu_runtime::scanout::BGRA8_SRGB,
            tiling,
        };
        let scanout = opgpu_runtime::scanout::layout(registration).unwrap();
        let mut target = d.targets[0];
        target.base = (registration.va >> 8) as u32;
        target.attrib = if tiling == 0 { 8 } else { 10 };
        target.pitch = pitch / 8 - 1;
        target.slice = pitch * scanout.surface().height / 64 - 1;
        let render = opgpu_surface::resolve::color_target(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &target,
        )
        .unwrap();
        assert_eq!(render.base, registration.va);
        assert_eq!(render.bytes, scanout.slice_bytes());
        for y in 0..height {
            for x in 0..width {
                assert_eq!(
                    render.levels[0].layout.offset(x, y, 0),
                    scanout.offset(x, y, 0)
                );
            }
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan and OPGPU_SETUP_R9_DIR; private submit 541 executes its admitted extent and real completion EOP"]
fn private_setup_r9_terminal_nop_executes_submit_541_and_completion_interrupt() {
    replay_setup_r9_terminal_nop(true);
}

#[test]
#[ignore = "requires OPGPU_SETUP_R9_DIR; synchronization-only private submit 541 replay, no GPU"]
fn private_setup_r9_terminal_nop_completes_without_gpu() {
    replay_setup_r9_terminal_nop(false);
}

fn terminal_nop_draw_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_runtime::{
        dump::{self, Record},
        Ib, Submit,
    };
    use opgpu_vhost::proto::Message;
    let mut dump = fixture::fixture();
    edit_fixture_ib(&mut dump, |words| {
        words.insert(
            words.len() - 6,
            opgpu_pm4::header::pkt3(opgpu_pm4::opcode::NOP, 7, false),
        );
    });
    for record in &mut dump.records {
        if let Record::Message(bytes) = record {
            if let Some(Ok((
                _,
                Message::Submit {
                    ctx,
                    queue,
                    submit_id,
                    flip_token,
                    packets,
                },
            ))) = Message::parse(bytes)
            {
                let first = packets[0];
                let short = first.dwords - 6;
                *bytes = dump::submit_message(
                    &Submit {
                        ctx,
                        queue,
                        submit_id,
                        flip_token,
                        flags: 0,
                        ibs: vec![
                            Ib {
                                va: first.va,
                                dwords: short,
                                kind: first.kind,
                            },
                            Ib {
                                va: first.va + u64::from(short) * 4,
                                dwords: 6,
                                kind: 0,
                            },
                        ],
                    },
                    2,
                );
            }
        }
    }
    dump
}

#[test]
fn terminal_nop_draw_fixture_compiles_and_completes_without_gpu() {
    let dump = terminal_nop_draw_fixture();
    compile_frame(dump.clone());
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let mut out = Output::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(runtime.last_summary.skipped_draws, 1);
    assert_eq!(
        out.actions.iter().filter(|&&s| s == "nop_ib_end").count(),
        1
    );
    assert_label_and_interrupt(&out);
}

#[test]
#[ignore = "requires Vulkan; authored draw then truncated terminal NOP, independent completion root and damaged successor"]
fn terminal_nop_draws_publish_before_completion_and_predecessors_survive_fault() {
    use opgpu_runtime::{
        dump::{self, Record},
        Ib, Submit,
    };
    use opgpu_vhost::proto::Message;
    let dump = terminal_nop_draw_fixture();
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    struct Observer {
        pages: LabelPages,
        output: Output,
    }
    impl Sink for Observer {
        fn event(&mut self, event: Event) {
            if matches!(event, Event::Label { .. }) {
                let mut target = vec![0; 16384];
                opgpu_runtime::Backing::read(&self.pages, 2, 0, &mut target).unwrap();
                assert!(
                    target.as_chunks::<4>().0.contains(&[0, 255, 128, 255]),
                    "terminal interrupt preceded target publication"
                );
            }
            self.output.event(event);
        }
        fn log(&mut self, log: Log) {
            self.output.log(log);
        }
    }
    let mut pages = LabelPages(Default::default());
    let mut out = Observer {
        pages: pages.clone(),
        output: Output::default(),
    };
    for record in &dump.records {
        match record {
            Record::Page { id, offset, bytes } => pages
                .0
                .borrow_mut()
                .insert(*id, *offset, bytes.clone())
                .unwrap(),
            Record::Message(bytes) => {
                dump::execute_message(&mut runtime, &mut pages, bytes, &mut Time, &mut out)
                    .unwrap();
            }
            Record::Expected(_) => unreachable!(),
        }
    }
    assert_eq!(runtime.last_summary.executed_draws, 1);
    assert_eq!(
        out.output
            .actions
            .iter()
            .filter(|&&s| s == "nop_ib_end")
            .count(),
        1
    );
    assert_label_and_interrupt(&out.output);
    let mut command = dump
        .records
        .iter()
        .find_map(|r| {
            if let Record::Message(b) = r {
                if let Some(Ok((
                    _,
                    Message::Submit {
                        ctx,
                        queue,
                        submit_id,
                        flip_token,
                        packets,
                    },
                ))) = Message::parse(b)
                {
                    return Some(Submit {
                        ctx,
                        queue,
                        submit_id,
                        flip_token,
                        flags: 0,
                        ibs: packets
                            .iter()
                            .map(|p| Ib {
                                va: p.va,
                                dwords: p.dwords,
                                kind: p.kind,
                            })
                            .collect(),
                    });
                }
                None
            } else {
                None
            }
        })
        .unwrap();
    out.output.events.clear();
    command.submit_id = 2;
    dump::execute_message(
        &mut runtime,
        &mut pages,
        &dump::submit_message(&command, 3),
        &mut Time,
        &mut out,
    )
    .unwrap();
    assert_eq!(runtime.last_summary.executed_draws, 1);
    assert_label_and_interrupt(&out.output);
    let mut target = vec![0; 16384];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut target)
        .unwrap();
    assert!(target.iter().any(|&x| x != 17));
    runtime
        .device
        .mappings
        .write(
            &mut pages,
            2,
            command.ibs[0].va,
            &0x40000000u32.to_le_bytes(),
        )
        .unwrap();
    out.output.events.clear();
    command.submit_id = 3;
    assert!(dump::execute_message(
        &mut runtime,
        &mut pages,
        &dump::submit_message(&command, 4),
        &mut Time,
        &mut out
    )
    .is_err());
    assert!(matches!(
        out.output.events.as_slice(),
        [Event::Error { submit_id: 3, .. }]
    ));
    assert_eq!(runtime.lane.draws.as_ref().unwrap().executed, 2);
    let mut after = vec![0; target.len()];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut after)
        .unwrap();
    assert_eq!(
        after, target,
        "faulting successor must not undo completed pixels"
    );
}

#[test]
#[ignore = "requires headless Vulkan and OPGPU_SETUP_R10_DIR; real submit 564 with live Session limits, no event/work budget conflation"]
fn private_setup_r10_live_budget_executes_submit_564_and_completion_interrupt() {
    replay_setup_r10_submit_564(false);
}

#[test]
#[ignore = "requires Vulkan and OPGPU_SETUP_R10_DIR; cold measurement, fresh-device warm 2 s gate, then in-process reuse and ordered completion"]
fn private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt() {
    replay_setup_r10_submit_564(true);
}

#[test]
#[ignore = "requires Vulkan; identical and dynamic draws reuse pipelines, fixed raster/blend state separates them"]
fn setup_pipeline_cache_reuses_dynamic_state_and_separates_fixed_state() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = fixture::fixture();
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut commands = draw.clone();
        let mut change = |register: u32, value: u32| {
            commands.extend([
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                register - 0xa000,
                value,
            ]);
            commands.extend_from_slice(&draw);
        };
        change(reg::PA_SC_SCREEN_SCISSOR_BR, 32 | (64 << 16));
        change(reg::PA_CL_VPORT_XOFFSET, 30f32.to_bits());
        change(reg::CB_TARGET_MASK, 1);
        change(reg::CB_TARGET_MASK, 15);
        change(reg::PA_SU_SC_MODE_CNTL, 3); // Both faces culled.
        change(reg::PA_SU_SC_MODE_CNTL, 0);
        // Return dynamic values to their originals and draw once more.
        commands.extend([
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::PA_SC_SCREEN_SCISSOR_BR - 0xa000,
            64 | (64 << 16),
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::PA_CL_VPORT_XOFFSET - 0xa000,
            32f32.to_bits(),
        ]);
        commands.extend(draw);
        words.splice(at..at + 3, commands);
    });
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 8);
    assert_eq!(summaries[0].skipped_draws, 0);
    assert_label_and_interrupt(&out);
    let engine = runtime.lane.draws.as_ref().unwrap();
    let pipelines = engine.pipeline_stats();
    assert_eq!(pipelines.pipelines_created, 3, "{pipelines:?}");
    assert_eq!(pipelines.pipeline_hits, 5, "{pipelines:?}");
    assert!(
        pipelines.shader_modules_created <= 4 + 2 * pipelines.spill_attempts,
        "{pipelines:?}"
    );
    assert_eq!(engine.translation_stats().compiled, 2);
    assert_eq!(engine.translation_stats().hits, 14);
    // Final restored draw must produce the same pixels as the initial fixture.
    let mut target = vec![0; 16384];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut target)
        .unwrap();
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &captured_state(&runtime).targets[0],
    )
    .unwrap();
    let mut pixels = vec![0; 16384];
    surface.levels[0]
        .layout
        .detile(&target, 64, 64, 1, &mut pixels)
        .unwrap();
    assert!(pixels.as_chunks::<4>().0.contains(&[0, 255, 128, 255]));
    assert!(pixels.as_chunks::<4>().0.contains(&[17; 4]));
    assert!(pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == [0, 255, 128, 255] || *p == [17; 4]));
    // Rebuild guest state/RAM but retain the same device. Every successful key
    // from the first submit must hit without recompilation on a repeated submit.
    let engine = runtime.lane.draws.take().unwrap();
    let before = engine.pipeline_stats();
    let translations = engine.translation_stats();
    let phases = engine.phase_stats();
    let mut warm = Runtime::default();
    warm.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut out = Output::default();
    dump.replay(&mut warm, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(warm.last_summary.executed_draws, 8);
    assert_label_and_interrupt(&out);
    let engine = warm.lane.draws.as_ref().unwrap();
    let after = engine.pipeline_stats();
    assert_eq!(after.pipelines_created, before.pipelines_created);
    assert_eq!(after.pipeline_hits - before.pipeline_hits, 8);
    assert_eq!(engine.translation_stats().compiled, translations.compiled);
    assert_eq!(engine.phase_stats().recovery_waits, phases.recovery_waits);
}

#[test]
#[ignore = "requires Vulkan; optional OPGPU_PIPELINE_CACHE_DIR outside git exercises persistence on supported drivers"]
fn setup_pipeline_cache_persistence_respects_driver_policy() {
    for pass in 0..2 {
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = fixture::fixture()
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert_eq!(summaries[0].executed_draws, 1);
        assert_label_and_interrupt(&out);
        let engine = runtime.lane.draws.as_ref().unwrap();
        let stats = engine.pipeline_stats();
        eprintln!("persistent cache pass={pass} {stats:?}");
        if stats.persistence_disabled_moltenvk {
            assert_eq!(
                stats.persistent_bytes_loaded, 0,
                "MoltenVK must never read the supplied cache"
            );
        } else if std::env::var_os("OPGPU_PIPELINE_CACHE_DIR").is_some() {
            if pass == 1 {
                assert!(stats.persistent_bytes_loaded >= 32, "{stats:?}");
            }
        } else {
            // RADV and other supporting drivers still use an in-process cache
            // when persistence has not been requested. Do not turn an optional
            // host setting into a test-suite prerequisite (or mutate process
            // environment while other Vulkan tests run in parallel).
            assert_eq!(stats.persistent_bytes_loaded, 0);
            eprintln!("persistence not requested; set OPGPU_PIPELINE_CACHE_DIR outside git to test disk reload");
        }
        engine.save_pipeline_cache().unwrap();
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_R10_DIR; CPU state audit for batching dependencies"]
fn private_setup_r10_batch_state_audit() {
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R10_DIR") else {
        return;
    };
    let dump = opgpu_runtime::dump::Dump::decode(
        &std::fs::read(dir.join("draw-textures-05.opgpdump")).unwrap(),
    )
    .unwrap();
    let (_, _, states) = rectangle_capture_states(&dump);
    let mut counts = std::collections::BTreeMap::new();
    for d in states {
        *counts
            .entry((d.depth.depth_test(), d.depth.depth_write(), d.targets.len()))
            .or_insert(0) += 1;
    }
    eprintln!("batch depth_test/depth_write/colour-target counts: {counts:?}");
    assert_eq!(counts.values().sum::<u32>(), 114);
    assert_eq!(counts.get(&(false, true, 0)), Some(&42));
}

fn replay_setup_r10_submit_564(check_cache: bool) {
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R10_DIR") else {
        return;
    };
    let dump = opgpu_runtime::dump::Dump::decode(
        &std::fs::read(dir.join("draw-textures-05.opgpdump")).unwrap(),
    )
    .unwrap();
    let mut saved_engine = None;
    // Pass 0 warms Metal's system shader cache and reports cold costs. Pass 1
    // creates a fresh Vulkan device/pipelines and gates warm compilation. Pass 2
    // reuses that device to check the application's own cache independently.
    for pass in 0..if check_cache { 3 } else { 1 } {
        let cache_state = match pass {
            0 => "cold-measurement",
            1 => "warm-fresh-device",
            _ => "application-cache",
        };
        let mut runtime = Runtime::default();
        runtime.limits = opgpu_runtime::vhost::Session::new(Time).runtime.limits;
        runtime.lane.draws = Some(saved_engine.take().unwrap_or_default());
        let before = runtime.lane.draws.as_ref().unwrap().pipeline_stats();
        let phases_before = runtime.lane.draws.as_ref().unwrap().phase_stats();
        let sync_before = runtime.lane.draws.as_ref().unwrap().sync_points;
        let executed_before = runtime.lane.draws.as_ref().unwrap().executed;
        let mirror_before = runtime.lane.draws.as_ref().unwrap().mirror_stats;
        let refusals_before = runtime
            .lane
            .draws
            .as_ref()
            .unwrap()
            .refusals
            .get("skipped_no_output_contract")
            .copied()
            .unwrap_or(0);
        let mut pages = PageImages::default();
        let mut output = Output::default();
        let started = std::time::Instant::now();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut output)
            .unwrap();
        let wall_us = started.elapsed().as_micros();
        assert_eq!(summaries.len(), 2, "state seed and actual submit");
        let summary = summaries.last().unwrap();
        assert!(summary.executed_draws > 0);
        assert_eq!(summary.labels, 81);
        assert_eq!(summary.faults, 0);
        let engine = runtime.lane.draws.as_ref().unwrap();
        eprintln!("mirror submit=564 pass={pass} refreshed_bytes={} reused_bytes={} checked_pieces={} changed_pieces={} bounded_draws={} wide_draws={} wide_reasons_total={:?}",
            engine.mirror_stats.refreshed_bytes-mirror_before.refreshed_bytes,
            engine.mirror_stats.reused_bytes-mirror_before.reused_bytes,
            engine.mirror_stats.checked_pieces-mirror_before.checked_pieces,
            engine.mirror_stats.changed_pieces-mirror_before.changed_pieces,
            engine.mirror_stats.bounded_draws-mirror_before.bounded_draws,
            engine.mirror_stats.wide_draws-mirror_before.wide_draws, engine.mirror_wide_reasons);
        if check_cache {
            let pipelines = engine.pipeline_stats();
            let translations = engine.translation_stats();
            eprintln!(
                "submit 564 pass={pass} cache_state={cache_state} wall_us={wall_us} draws={} pipelines={pipelines:?} translations={translations:?} native={:?} textures={:?} buffers={:?}",
                summary.executed_draws, engine.native_texture_stats(), engine.texture_stats(), engine.buffer_stats
            );
            let created = pipelines.pipelines_created - before.pipelines_created;
            let draws = engine.executed - executed_before;
            if pass <= 1 {
                assert!(pipelines.distinct_keys > 0);
                assert_eq!(
                    created, pipelines.distinct_keys,
                    "one pipeline per distinct successful key: {pipelines:?}"
                );
                if pass == 1 {
                    if let Ok(budget) = std::env::var("OPGPU_MAX_SUBMIT_COMPILE_US") {
                        let budget: u64 = budget.parse().unwrap();
                        assert!(pipelines.compile_us-before.compile_us < budget,
                            "warm fresh-device submit 564 compile_us={} exceeds the explicit host measurement gate {budget}; pass 0 reports cold compilation separately", pipelines.compile_us-before.compile_us);
                    }
                }
            } else {
                assert_eq!(
                    created, 0,
                    "replay in the same device must reuse every pipeline"
                );
                assert_eq!(pipelines.pipeline_hits - before.pipeline_hits, draws);
            }
            let phases = engine.phase_stats();
            eprintln!(
                "pass={pass} phases={phases:?} mirror={:?}",
                engine.mirror_stats
            );
            assert_eq!(phases.recovery_waits - phases_before.recovery_waits, 0);
            assert_eq!(engine.resource_drains, 0);
            assert_eq!(phases.queued_draws - phases_before.queued_draws, draws);
            assert_eq!(
                phases.fence_waits - phases_before.fence_waits,
                phases.batches - phases_before.batches
            );
            assert!(
                phases.fence_waits - phases_before.fence_waits <= engine.sync_points - sync_before
            );
            engine.save_pipeline_cache().unwrap();
        }
        assert!(
            engine
                .refusals
                .keys()
                .all(|&r| r == "skipped_no_output_contract"),
            "{:?}",
            engine.refusals
        );
        assert_eq!(
            summary.skipped_draws,
            engine
                .refusals
                .get("skipped_no_output_contract")
                .copied()
                .unwrap_or(0)
                - refusals_before
        );
        assert!(!output
            .events
            .iter()
            .any(|e| matches!(e, Event::Error { .. })));
        assert!(matches!(
            output.events.last(),
            Some(Event::SubmitComplete {
                ctx: 2,
                submit_id: 564
            })
        ));
        let interrupts: Vec<_> = output
            .events
            .iter()
            .filter(|e| matches!(e, Event::Label { int_sel: 2, .. }))
            .collect();
        let value = opgpu_runtime::clock::ticks(1_000_000).unwrap();
        assert!(
            matches!(interrupts.as_slice(), [Event::Label { ctx: 2, va: 0xff8000608, value: v, width: 8, int_sel: 2 }] if *v == value)
        );
        let mut stored = [0; 8];
        runtime
            .device
            .mappings
            .read(&pages, 2, 0xff8000608, &mut stored)
            .unwrap();
        assert_eq!(u64::from_le_bytes(stored), value);
        saved_engine = if check_cache && pass == 0 {
            None // Drop the first device; warm timing must still create pipelines.
        } else {
            runtime.lane.draws.take()
        };
    }
}

fn replay_setup_r9_terminal_nop(gpu: bool) {
    use opgpu_pm4::{packet::Op, Item, Walker};
    use opgpu_runtime::dump::{self, Dump, Record};
    use opgpu_vhost::proto::Message;
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R9_DIR") else {
        return;
    };
    let dump =
        Dump::decode(&std::fs::read(dir.join("draw-textures-06.opgpdump")).unwrap()).unwrap();
    let mut runtime = Runtime::default();
    if gpu {
        runtime.lane.draws = Some(Default::default());
    }
    let mut pages = PageImages::default();
    #[derive(Default)]
    struct Replay {
        events: Vec<Event>,
        logs: Vec<Log>,
    }
    impl Sink for Replay {
        fn event(&mut self, e: Event) {
            self.events.push(e);
        }
        fn log(&mut self, l: Log) {
            self.logs.push(l);
        }
    }
    let mut output = Replay::default();
    let mut expected_interrupts = Vec::new();
    let mut saw_submit = false;
    let mut refusals_before_submit = None;
    for record in dump.records {
        match record {
            Record::Page { id, offset, bytes } => pages.insert(id, offset, bytes).unwrap(),
            Record::Expected(_) => panic!("unexpected expected-event record"),
            Record::Message(bytes) => {
                if let Some(Ok((
                    _,
                    Message::Submit {
                        ctx,
                        submit_id: 541,
                        packets,
                        ..
                    },
                ))) = Message::parse(&bytes)
                {
                    saw_submit = true;
                    if let Some(engine) = runtime.lane.draws.as_ref() {
                        // Refusals from the separate state seed must not be
                        // attributed to this submit's skipped-draw summary.
                        refusals_before_submit = Some(engine.refusals.clone());
                    }
                    assert_eq!(packets.len(), 15);
                    let mut tails = Vec::new();
                    for (index, ib) in packets.iter().enumerate() {
                        let mut code = vec![0; ib.dwords as usize * 4];
                        runtime
                            .device
                            .mappings
                            .read(&pages, ctx, ib.va, &mut code)
                            .unwrap();
                        for item in Walker::new(&code, ib.va) {
                            match item {
                                Item::Truncated {
                                    header,
                                    need: 1,
                                    have: 0,
                                    ..
                                } if header.opcode() == opgpu_pm4::opcode::NOP => {
                                    assert_eq!(ib.dwords, 670);
                                    if index == 5 {
                                        assert!(
                                            code == std::fs::read(
                                                dir.join("fault-00-admission.bin")
                                            )
                                            .unwrap(),
                                            "root 5 must equal the admission copy"
                                        );
                                        assert!(
                                            code == std::fs::read(
                                                dir.join("fault-00-consumed.bin")
                                            )
                                            .unwrap(),
                                            "root 5 must equal the consumed copy"
                                        );
                                    }
                                    tails.push(index);
                                }
                                Item::Type3 {
                                    op: Op::EndOfPipe(e),
                                    ..
                                } if e.int_sel() == 2 => {
                                    expected_interrupts.push((index, e));
                                }
                                _ => assert!(!item.is_terminal()),
                            }
                        }
                    }
                    assert_eq!(tails, [5, 8]);
                    assert_eq!(expected_interrupts.len(), 1);
                    assert!(expected_interrupts[0].0 > *tails.last().unwrap());
                }
                dump::execute_message(&mut runtime, &mut pages, &bytes, &mut Time, &mut output)
                    .unwrap();
            }
        }
    }
    assert!(saw_submit);
    if gpu {
        assert!(runtime.last_summary.executed_draws > 0);
        let engine = runtime.lane.draws.as_ref().unwrap();
        let before = refusals_before_submit.unwrap();
        for (&reason, &count) in &engine.refusals {
            if count > before.get(reason).copied().unwrap_or(0) {
                assert_eq!(
                    reason, "skipped_no_output_contract",
                    "{:?}",
                    engine.refusals
                );
            }
        }
        let no_output_refusals = engine
            .refusals
            .get("skipped_no_output_contract")
            .copied()
            .unwrap_or(0)
            - before
                .get("skipped_no_output_contract")
                .copied()
                .unwrap_or(0);
        assert_eq!(runtime.last_summary.skipped_draws, no_output_refusals);
    } else {
        assert!(runtime.last_summary.skipped_draws > 0);
    }
    assert!(!output
        .events
        .iter()
        .any(|e| matches!(e, Event::Error { .. })));
    assert_eq!(
        output
            .logs
            .iter()
            .filter(|l| l.submit_id == 541 && l.action == "nop_ib_end")
            .count(),
        2
    );
    let interrupts: Vec<_> = output
        .events
        .iter()
        .filter_map(|e| match *e {
            Event::Label {
                va,
                value,
                width,
                int_sel: 2,
                ..
            } => Some((va, value, width)),
            _ => None,
        })
        .collect();
    assert_eq!(interrupts.len(), 1);
    let (_, expected) = expected_interrupts[0];
    assert_eq!(interrupts[0].0, expected.addr);
    assert_eq!(interrupts[0].2, 8);
    let expected_value = match expected.data_sel() {
        2 => expected.data,
        4 => opgpu_runtime::clock::ticks(1_000_000).unwrap(),
        other => panic!("unexpected completion data selector {other}"),
    };
    assert_eq!(interrupts[0].1, expected_value);
    let interrupt_logs: Vec<_> = output
        .logs
        .iter()
        .filter(|l| {
            l.submit_id == 541 && l.action == "eop" && l.selectors.is_some_and(|s| s.1 == 2)
        })
        .collect();
    assert_eq!(interrupt_logs.len(), 1);
    assert_eq!(interrupt_logs[0].ib_index, expected_interrupts[0].0);
    let mut label = [0; 8];
    runtime
        .device
        .mappings
        .read(&pages, 2, interrupts[0].0, &mut label)
        .unwrap();
    assert_eq!(label, interrupts[0].1.to_le_bytes());
    assert!(matches!(
        output.events.last(),
        Some(Event::SubmitComplete {
            ctx: 2,
            submit_id: 541
        })
    ));
}

fn relocated_texture_key_fixture(pass: u32) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_runtime::dump::Record;
    let (w, h, tile) = [
        (61, 39, 8),
        (490, 90, 13),
        (510, 270, 14),
        (256, 256, 10),
        (79, 53, 8),
        (501, 113, 13),
        (530, 290, 14),
        (264, 272, 10),
    ][pass as usize % 8];
    let mut dump = textured_size_fixture(false, tile, w, h);
    let shader_va = 0x1_0000_4000u64 + u64::from(pass) * 0x1000000;
    let texture_va = 0x1_0003_0000u64 + u64::from(pass) * 0x100000;
    for (r, v) in [
        (reg::SPI_SHADER_PGM_LO_VS, (shader_va >> 8) as u32),
        (reg::SPI_SHADER_PGM_LO_PS, ((shader_va + 256) >> 8) as u32),
        (reg::SPI_SHADER_USER_DATA_VS_0, (shader_va + 4096) as u32),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 4, (shader_va + 128) as u32),
        (reg::SPI_SHADER_USER_DATA_PS_0, (shader_va + 3072) as u32),
    ] {
        edit_register(&mut dump, r, v);
    }
    inject_setup_context(&mut dump, &[(reg::SPI_PS_INPUT_CNTL_0 + 31, pass)]);
    let page = page_mut(&mut dump, 0);
    page[3072..3076].copy_from_slice(&((texture_va >> 8) as u32).to_le_bytes());
    page[3108..3112].copy_from_slice(&((pass + 1) << 12).to_le_bytes()); // max LOD
    page[3112..3116].copy_from_slice(&pass.to_le_bytes()); // numeric bias
    for record in &mut dump.records {
        if let Record::Message(bytes) = record {
            let h = opgpu_vhost::proto::Header::parse(bytes).unwrap();
            if h.ty == 0x20 {
                let id = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
                if id == 0 || id == 3 {
                    let va = if id == 0 { shader_va } else { texture_va };
                    bytes[20..28].copy_from_slice(&va.to_le_bytes());
                }
            }
        }
    }
    dump
}

fn compile_key_modules(
    runtime: &Runtime,
    pages: &PageImages,
    d: &opgpu_drawstate::state::DrawState,
) -> Vec<(Vec<u32>, std::collections::BTreeMap<&'static str, u64>)> {
    compile_key_modules_profile(runtime, pages, d, false)
}
fn compile_key_modules_profile(
    runtime: &Runtime,
    pages: &PageImages,
    d: &opgpu_drawstate::state::DrawState,
    native: bool,
) -> Vec<(Vec<u32>, std::collections::BTreeMap<&'static str, u64>)> {
    use opgpu_gcn::cfg::Terminator;
    use std::{
        collections::BTreeMap,
        hash::{Hash, Hasher},
    };
    fn hash(v: &impl Hash) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        v.hash(&mut h);
        h.finish()
    }
    d.shaders
        .iter()
        .map(|shader| {
            let p =
                opgpu_runtime::draw::read_program(&runtime.device.mappings, pages, 2, shader.addr)
                    .unwrap();
            assert_eq!(opgpu_runtime::draw::DrawEngine::program_refusal(&p), None);
            let images = if p
                .insts
                .iter()
                .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
            {
                opgpu_runtime::textures::discover(
                    &runtime.device.mappings,
                    pages,
                    2,
                    shader,
                    &p,
                    &[],
                )
                .unwrap()
            } else {
                Default::default()
            };
            let mut subs = BTreeMap::new();
            for block in &p.blocks {
                if let Terminator::Call { target, .. } = block.term {
                    let va = shader.user_pointer(target as usize).unwrap();
                    subs.insert(
                        va,
                        opgpu_runtime::draw::read_subroutine(
                            &runtime.device.mappings,
                            pages,
                            2,
                            va,
                        )
                        .unwrap(),
                    );
                }
            }
            if native {
                let bases = opgpu_runtime::buffer_ranges::discover(
                    &runtime.device.mappings,
                    pages,
                    2,
                    shader,
                    &p,
                    &subs,
                    &[],
                );
                eprintln!(
                    "buffer catalogue stage={:?} dwords={} known_slots={}",
                    shader.stage,
                    p.extent(),
                    bases.iter().filter(|v| v.is_some()).count()
                );
            }
            let (native_routes, stats) = if native {
                let mut cache = opgpu_runtime::native_textures::Cache::default();
                let (routes, _) = cache.plan(
                    &images,
                    &p,
                    &runtime.device.mappings,
                    pages,
                    2,
                    |_, _, _, _| true,
                );
                (routes, cache.stats)
            } else {
                (Default::default(), Default::default())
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
            .with_images(images)
            .with_native_images(native_routes);
            let mut fields = abi.specialization_fields();
            if native {
                eprintln!("native selection stage={:?} {:?}", shader.stage, stats);
            }

            fields.insert("code", hash(&p.insts));
            fields.insert(
                "subroutine_code",
                hash(&subs.values().map(|p| &p.insts).collect::<Vec<_>>()),
            );
            fields.insert(
                "subroutine_addresses",
                hash(&subs.keys().collect::<Vec<_>>()),
            );
            fields.insert(
                "legacy_key",
                hash(&(
                    fields["code"],
                    fields["legacy_abi"],
                    fields["subroutine_code"],
                    fields["subroutine_addresses"],
                )),
            );
            fields.insert(
                "structural_key",
                hash(&(
                    fields["code"],
                    fields["structural_abi"],
                    fields["subroutine_code"],
                )),
            );
            let mut words =
                opgpu_gcn_spirv::compile_full(&p, &subs, &mut abi, &Default::default()).unwrap();
            if native && std::env::var_os("OPGPU_KEY_AUDIT_ARRAYS").is_some() {
                words = opgpu_runtime::spill::register_array(&words).unwrap();
            }
            (words, fields)
        })
        .collect()
}

#[test]
fn setup_runtime_resources_relocations_and_inactive_io_emit_identical_modules() {
    let mut expected = std::collections::BTreeMap::new();
    let mut structural_modules = std::collections::BTreeMap::new();
    for pass in 0..8 {
        let dump = relocated_texture_key_fixture(pass);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let (regs, packets, draw) = rectangle_capture_snapshots(&dump).2.pop().unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
            None
        );
        let modules = compile_key_modules(&runtime, &pages, d);
        let words: Vec<_> = modules.iter().map(|(w, _)| w.clone()).collect();
        let key = modules
            .iter()
            .map(|(_, fields)| fields["structural_key"])
            .collect::<Vec<_>>();
        if let Some(previous) = structural_modules.get(&key) {
            assert_eq!(&words, previous, "runtime-only variant {pass}");
        } else {
            for (w, _) in &modules {
                validate(w, "runtime-parameter-module");
            }
            structural_modules.insert(key, words.clone());
        }
        if pass < 4 {
            expected.insert(pass, words);
        } else {
            assert_eq!(
                &words,
                &expected[&(pass - 4)],
                "data-only size/address/LOD change"
            );
        }
    }
    assert!(
        structural_modules.len() > 1,
        "addressing families must remain structural"
    );
    let mut filtered = relocated_texture_key_fixture(0);
    page_mut(&mut filtered, 0)[3112..3116]
        .copy_from_slice(&((1u32 << 20) | (1 << 22)).to_le_bytes());
    let (runtime, pages, states) = rectangle_capture_states(&filtered);
    let modules = compile_key_modules(&runtime, &pages, states.last().unwrap());
    let expected = &expected[&0];
    assert_eq!(modules[0].0, expected[0]);
    assert_ne!(
        modules[1].0, expected[1],
        "filter mode changes shader structure"
    );
    validate(&modules[1].0, "structural-filter-mode");
}

#[test]
#[ignore = "requires Vulkan; runtime values reuse pipelines within structural addressing/filter classes, with correct pixels"]
fn setup_pipeline_cache_runtime_resources_reuse_structural_classes() {
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.texture_mode = opgpu_runtime::native_textures::TextureMode::Software;
    let mut pipeline_classes = std::collections::BTreeSet::new();
    let mut module_classes = std::collections::BTreeSet::new();
    for pass in 0..9 {
        let mut dump = relocated_texture_key_fixture(pass);
        if pass == 8 {
            // Same ISA, different structural sampling mode: this must add a
            // new PS/pipeline beyond the admitted addressing families.
            page_mut(&mut dump, 0)[3112..3116]
                .copy_from_slice(&((1u32 << 20) | (1 << 22) | pass).to_le_bytes());
        }
        let (admitted, admitted_pages, states) = rectangle_capture_states(&dump);
        let modules = compile_key_modules(&admitted, &admitted_pages, states.last().unwrap());
        let pair: Vec<_> = modules
            .iter()
            .map(|(_, fields)| fields["structural_key"])
            .collect();
        module_classes.extend(pair.iter().copied());
        pipeline_classes.insert(pair);
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(engine);
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut out)
            .unwrap();
        assert_eq!(summaries[0].executed_draws, 1);
        assert_eq!(summaries[0].skipped_draws, 0);
        assert_label_and_interrupt(&out);
        let d = runtime.lane.draws.as_ref().unwrap();
        assert_eq!(
            d.pipeline_stats().pipelines_created,
            pipeline_classes.len() as u64,
            "variant {pass}: {:?}",
            d.pipeline_stats()
        );
        assert_eq!(d.translation_stats().compiled, module_classes.len() as u64);
        assert_eq!(
            d.pipeline_stats().pipeline_hits,
            u64::from(pass + 1) - pipeline_classes.len() as u64
        );
        let measured = d.pipeline_compilations();
        assert_eq!(
            measured.iter().filter(|m| m.success).count(),
            pipeline_classes.len()
        );
        assert_eq!(
            measured.iter().filter(|m| !m.success).count() as u64,
            d.pipeline_stats().pipeline_failures
        );
        assert!(measured
            .iter()
            .all(|m| m.shaders.len() == 2 && m.shaders.iter().all(|s| s.spirv_bytes > 0)));
        assert_eq!(
            measured.iter().map(|m| m.compile_us).sum::<u64>(),
            d.pipeline_stats().compile_sum_us
        );
        let mut pixels = vec![0; 16384];
        runtime
            .device
            .mappings
            .read(&pages, 2, fixture::TARGET, &mut pixels)
            .unwrap();
        for (x, y, bgra) in [
            (8, 55, [0, 0, 255, 255]),
            (55, 55, [0, 255, 0, 255]),
            (8, 8, [255, 0, 0, 255]),
            (55, 8, [255, 255, 255, 255]),
        ] {
            assert_eq!(
                &pixels[(y * 64 + x) * 4..(y * 64 + x + 1) * 4],
                &bgra,
                "variant {pass}, pixel {x},{y}"
            );
        }
        engine = runtime.lane.draws.take().unwrap();
    }
}

#[test]
#[ignore = "requires OPGPU_KEY_AUDIT_DIR; CPU legacy/structural key histograms and exact SPIR-V equality, no GPU"]
fn private_setup_translation_specialization_histogram_without_gpu() {
    use std::{
        collections::{BTreeMap, BTreeSet},
        hash::{Hash, Hasher},
    };
    fn hash(v: &impl Hash) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        v.hash(&mut h);
        h.finish()
    }
    let Some(dir) = private_capture::directory("OPGPU_KEY_AUDIT_DIR") else {
        return;
    };
    let names = std::env::var("OPGPU_KEY_AUDIT_FILES")
        .unwrap_or_else(|_| "draw-textures-05.opgpdump".into());
    let files: Vec<_> = names.split(',').map(|name| dir.join(name)).collect();
    assert!(!files.is_empty());
    let mut values: BTreeMap<&str, BTreeSet<u64>> = BTreeMap::new();
    let mut modules = BTreeSet::new();
    let mut structural = BTreeMap::new();
    let mut pairs = BTreeSet::new();
    let output_dir = std::env::var_os("OPGPU_KEY_AUDIT_OUTPUT_DIR").map(std::path::PathBuf::from);
    if let Some(dir) = &output_dir {
        // Derived guest shaders belong only in an explicitly chosen private
        // directory, including when a symlink points inside a repository.
        assert!(
            !dir.exists(),
            "choose a fresh private shader export directory"
        );
        std::fs::create_dir_all(dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        assert!(!dir.ancestors().any(|p| p.join(".git").exists()));
    }
    let mut draws = 0;
    for file in files {
        let dump = opgpu_runtime::dump::Dump::decode(&std::fs::read(&file).unwrap()).unwrap();
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        for d in states {
            if d.targets.is_empty() && !d.depth.depth_test() {
                continue;
            }
            let pair = compile_key_modules_profile(
                &runtime,
                &pages,
                &d,
                std::env::var_os("OPGPU_KEY_AUDIT_NATIVE").is_some(),
            );
            if pair.len() == 2 {
                pairs.insert((
                    pair[0].1["code"],
                    pair[0].1["subroutine_code"],
                    pair[1].1["code"],
                ));
            }
            for (words, fields) in pair {
                let key = fields["structural_key"];
                if let Some(old) = structural.get(&key) {
                    assert!(old == &words, "a runtime-only variation changed SPIR-V");
                } else {
                    validate(&words, "private-structural-module");
                    let id = structural.len();
                    eprintln!(
                        "shader_size id={id} stage={} spirv_bytes={}",
                        fields["stage"],
                        words.len() * 4
                    );
                    if let Some(dir) = &output_dir {
                        let bytes: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                        let mut file = std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(dir.join(format!("module-{id:02}.spv")))
                            .unwrap();
                        std::io::Write::write_all(&mut file, &bytes).unwrap();
                    }
                    structural.insert(key, words.clone());
                }
                modules.insert(hash(&words));
                for (name, value) in fields {
                    values.entry(name).or_default().insert(value);
                }
            }
            draws += 1;
        }
    }
    let counts: BTreeMap<_, _> = values.iter().map(|(n, v)| (*n, v.len())).collect();
    eprintln!("private shader key audit draws={draws} shader_pairs={} modules={} structural_keys={} fields={counts:?}",pairs.len(),modules.len(),structural.len());
    assert!(
        values["legacy_key"].len() > modules.len(),
        "capture must exercise runtime specialization removal"
    );
}

#[test]
fn hybrid_native_modules_validate_and_remove_software_texel_walks() {
    for pass in 0..8 {
        let dump = relocated_texture_key_fixture(pass);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let native = compile_key_modules_profile(&runtime, &pages, d, true);
        let software = compile_key_modules(&runtime, &pages, d);
        for (words, _) in &native {
            validate(words, "hybrid-native-module");
        }
        assert_eq!(native[0].0, software[0].0);
        assert!(native[1].0.len() < software[1].0.len());
        let mut at = 5;
        let mut samples = 0;
        while at < native[1].0.len() {
            let header = native[1].0[at];
            if [88, 95].contains(&(header & 65535)) {
                samples += 1;
            }
            at += (header >> 16) as usize;
        }
        assert!(
            samples > 0,
            "native OpImageSampleExplicitLod/OpImageFetch required"
        );
    }
}

fn hybrid_run_pixels(
    dump: opgpu_runtime::dump::Dump,
    engine: opgpu_runtime::draw::DrawEngine,
) -> (Vec<u8>, opgpu_runtime::draw::DrawEngine) {
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert!(summaries
        .iter()
        .all(|s| s.faults == 0 && s.skipped_draws == 0));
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
        .read(&pages, 2, fixture::TARGET, &mut tiled)
        .unwrap();
    let l = &surface.levels[0];
    let mut pixels = vec![0; l.pitch as usize * l.height as usize * 4];
    l.layout
        .detile(&tiled, l.pitch, l.height, 1, &mut pixels)
        .unwrap();
    (pixels, runtime.lane.draws.take().unwrap())
}

#[test]
#[ignore = "requires Vulkan; repeated submit resets, cached pipelines, vertex prepasses and private native lookup buffers"]
fn lifetime_churn_keeps_cached_pipelines_and_private_texture_tables_alive() {
    // Authored fixtures only. Keep the same device while rebuilding guest RAM
    // and mappings, alternating shader/layout classes and 8/16-bit lookup tables.
    let fixtures = [
        fixture::fixture(),
        textured_fixture(false, 13),
        hybrid_format_fixture(8, 1, 0, false),
        hybrid_format_fixture(16, 1, 0, false),
    ];
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.force_vertex_prepass = true;
    let mut expected = Vec::new();
    let mut warm_pipelines = 0;
    for round in 0..16 {
        for (class, dump) in fixtures.iter().enumerate() {
            let (pixels, next) = hybrid_run_pixels(dump.clone(), engine);
            engine = next;
            if round == 0 {
                expected.push(pixels);
            } else {
                assert_eq!(pixels, expected[class], "round={round} class={class}");
                assert_eq!(engine.pipeline_stats().pipelines_created, warm_pipelines);
            }
        }
        if round == 0 {
            warm_pipelines = engine.pipeline_stats().pipelines_created;
        }
    }
    assert!(engine.pipeline_stats().pipeline_hits > 0);
    assert!(engine.phase_stats().vertex_prepasses > 0);
    assert!(engine.phase_stats().fence_waits >= 64);
    assert!(engine.surface_stats().expansions > 0);
    // Drop the device with all submissions completed and cache owners intact.
    drop(engine);
}

#[test]
#[ignore = "requires Vulkan; empty scissor executes the draw and completes without retiling or rewriting unchanged CB"]
fn resident_unchanged_attachment_publication_avoids_guest_stores() {
    let mut dump = fixture::fixture();
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::PA_SC_SCREEN_SCISSOR_BR,
        0,
    );
    let (pixels, engine) = hybrid_run_pixels(dump, Default::default());
    assert!(pixels.iter().all(|&b| b == 17));
    assert_eq!(engine.executed, 1);
    assert_eq!(engine.target_readbacks, 1);
    assert_eq!(engine.host_stats().unchanged_publications, 1);
    assert_eq!(engine.host_stats().target_written_bytes, 0);
}

#[test]
#[ignore = "requires Vulkan; native vs software vs CPU texture pixels, point/linear NPOT layouts and scalar registers"]
fn hybrid_textures_match_software_and_cpu_for_existing_layout_fixtures() {
    use opgpu_runtime::{draw::DrawEngine, native_textures::TextureMode};
    for (tile, w, h) in [(8, 61, 39), (13, 490, 90), (14, 510, 270), (10, 256, 256)] {
        for filtered in [false, true] {
            let dump = setup_layout_fixture(filtered, tile, w, h);
            let (initial, pages, states) = rectangle_capture_states(&dump);
            let cpu = draw_probe::colours(&initial.device.mappings, &pages, states.last().unwrap());
            let mut software_engine = DrawEngine::default();
            software_engine.texture_mode = TextureMode::Software;
            let (software, _) = hybrid_run_pixels(dump.clone(), software_engine);
            {
                let engine = DrawEngine::default();
                let (native, engine) = hybrid_run_pixels(dump.clone(), engine);
                assert!(engine.native_texture_stats().native_sites > 0);
                assert!(engine.texture_stats().images_created > 0);
                assert_eq!(native, software, "native/software pixels must be identical");
                for p in &cpu.points {
                    let [x, y] = p.xy;
                    for (ch, comp) in [2, 1, 0, 3].into_iter().enumerate() {
                        let expected = p.rgba[comp].clamp(0., 1.) * 255.;
                        let actual = native[((y * 64 + x) * 4) as usize + ch];
                        assert!((actual as f32-expected).abs()<=1.,"native/CPU tile={tile} filtered={filtered} ({x},{y}) channel={ch}: {actual} vs {expected}");
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires Vulkan; guest writes reuse an idle VkImage while CPU versions remain immutable"]
fn hybrid_texture_cache_refreshes_guest_writes_and_reuses_unchanged_images() {
    let dump = textured_fixture(false, 13);
    let (first, engine) = hybrid_run_pixels(dump.clone(), Default::default());
    let count = engine.texture_stats().images_created;
    assert_eq!(count, 1);
    let mut changed = dump;
    for pixel in page_mut(&mut changed, 3).chunks_exact_mut(4) {
        pixel.copy_from_slice(&[17, 31, 61, 255]);
    }
    let (second, engine) = hybrid_run_pixels(changed.clone(), engine);
    assert_ne!(first, second);
    assert_eq!(engine.texture_stats().images_created, count);
    assert_eq!(engine.texture_stats().images_updated, 1);
    let (third, engine) = hybrid_run_pixels(changed.clone(), engine);
    assert_eq!(second, third);
    assert_eq!(engine.texture_stats().images_created, count);
    assert_eq!(engine.texture_stats().images_updated, 1);
    assert!(engine.native_texture_stats().hits > 0);
    let uploaded = engine.texture_stats().uploaded_bytes;
    // Physical byte zero belongs to row zero for this admitted layout.
    page_mut(&mut changed, 3)[0] ^= 1;
    let (_, engine) = hybrid_run_pixels(changed, engine);
    assert_eq!(engine.texture_stats().images_created, count);
    assert_eq!(engine.texture_stats().images_updated, 2);
    assert_eq!(
        engine.texture_stats().uploaded_bytes - uploaded,
        if engine.cpu_tiling { 64 * 16 } else { 256 },
        "one texel transfers one converted row or one changed raw cache line"
    );
}

#[test]
#[ignore = "requires Vulkan; a primed native image is invalidated by resident-target writeback before the next alias sample"]
fn hybrid_texture_cache_refreshes_own_writeback_before_label_and_alias_sample() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = resident_texture_feedback_fixture();
    edit_fixture_ib(&mut dump, |words| {
        let draw_at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[draw_at..draw_at + 3].to_vec();
        let at = words
            .windows(3)
            .position(|w| {
                w[0] == pkt3(opcode::SET_SH_REG, 1, false)
                    && w[1] == reg::SPI_SHADER_PGM_LO_PS - 0x2c00
                    && w[2] == ((0x1_0000_4000u64 + 8192) >> 8) as u32
            })
            .unwrap();
        words.splice(at..at, draw);
    });
    let (pixels, engine) = hybrid_run_pixels(dump, Default::default());
    assert_eq!(engine.executed, 3);
    assert_eq!(engine.feedback_retries, 1);
    assert_eq!(
        engine.texture_stats().images_created + engine.texture_stats().images_updated,
        2
    );
    assert_eq!(engine.native_texture_stats().detiles, 2);
    assert!(pixels.chunks_exact(4).all(|p| p == [0, 255, 128, 255]));
}

fn hybrid_format_fixture(
    bits: u32,
    components: u32,
    number: u32,
    filtered: bool,
) -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = textured_fixture(filtered, 8);
    let df = match (bits, components) {
        (8, 1) => 1,
        (8, 2) => 3,
        (8, 4) => 10,
        (16, 1) => 2,
        (16, 2) => 5,
        (16, 4) => 12,
        (32, 1) => 4,
        (32, 2) => 11,
        (32, 4) => 14,
        _ => unreachable!(),
    };
    let mut t: Vec<u32> = page_mut(&mut dump, 0)[3072..3104]
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    t[1] = df << 20 | number << 26;
    page_mut(&mut dump, 0)[3072..3104].copy_from_slice(&to_bytes(&t));
    let resource = opgpu_gcn_spirv::image::Resource::new(&t).unwrap();
    let layout = resource.surface().levels[0].layout;
    let mut texture = vec![0; resource.surface().bytes as usize];
    for y in 0..64 {
        for x in 0..64 {
            for k in 0..components {
                let unit = match k {
                    0 => x % 8,
                    1 => y % 8,
                    2 => (x + y) % 8,
                    _ => 8,
                };
                let value = match number {
                    0 => (((1u64 << bits) - 1) * u64::from(unit) / 8) as u32,
                    1 | 5 => (((1i64 << (bits - 1)) - 1) * (i64::from(unit) - 4) / 4) as u32,
                    4 => (((1u64 << bits) - 1) * u64::from(unit) / 8) as u32,
                    7 => {
                        if bits == 16 {
                            [
                                0, 0x3000, 0x3400, 0x3600, 0x3800, 0x3900, 0x3a00, 0x3b00, 0x3c00,
                            ][unit as usize]
                        } else {
                            (unit as f32 / 8.).to_bits()
                        }
                    }
                    _ => unreachable!(),
                };
                let at = layout.offset(x, y, 0) as usize + (k * bits / 8) as usize;
                texture[at..at + (bits / 8) as usize]
                    .copy_from_slice(&value.to_le_bytes()[..(bits / 8) as usize]);
            }
        }
    }
    *page_mut(&mut dump, 3) = texture;
    let length = resource.surface().bytes;
    for record in &mut dump.records {
        if let opgpu_runtime::dump::Record::Message(m) = record {
            let h = opgpu_vhost::proto::Header::parse(m).unwrap();
            if h.ty == 0x20 && u32::from_le_bytes(m[40..44].try_into().unwrap()) == 3 {
                m[28..36].copy_from_slice(&length.to_le_bytes());
            }
        }
    }
    if matches!(number, 4 | 5) {
        // The graphics export consumes floating bits. Convert integer samples
        // explicitly so the differential observes all channels, not denormals.
        let cvt = opgpu_gcn::opcodes::VOP1
            .iter()
            .find(|(_, n)| {
                *n == if number == 4 {
                    "v_cvt_f32_u32"
                } else {
                    "v_cvt_f32_i32"
                }
            })
            .unwrap()
            .0 as u32;
        let mul = opgpu_gcn::opcodes::VOP2
            .iter()
            .find(|(_, n)| *n == "v_mul_f32")
            .unwrap()
            .0 as u32;
        let max = if number == 4 {
            ((1u64 << bits) - 1) as f32
        } else {
            ((1u64 << (bits - 1)) - 1) as f32
        };
        let mut code: Vec<u32> = page_mut(&mut dump, 0)[256..256 + 67 * 4]
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let at = code.iter().position(|&w| w == 0xf800080f).unwrap();
        let conversion: Vec<_> = (4..8)
            .flat_map(|r| {
                [
                    0x7e000000 | r << 17 | cvt << 9 | 256 + r,
                    mul << 25 | r << 17 | r << 9 | 255,
                    (1. / max).to_bits(),
                ]
            })
            .collect();
        code.splice(at..at, conversion);
        page_mut(&mut dump, 0)[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    }
    dump
}

#[test]
fn hybrid_native_format_modules_and_integer_exports_validate() {
    for (bits, components, number) in [
        (8, 1, 0),
        (8, 2, 0),
        (16, 1, 0),
        (16, 4, 7),
        (32, 1, 7),
        (8, 4, 1),
        (8, 4, 4),
        (8, 4, 5),
        (16, 4, 4),
        (16, 4, 5),
        (32, 4, 4),
        (32, 4, 5),
    ] {
        for filtered in [false, true] {
            if filtered && matches!(number, 4 | 5) {
                continue;
            }
            let dump = hybrid_format_fixture(bits, components, number, filtered);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            for (words, _) in
                compile_key_modules_profile(&runtime, &pages, states.last().unwrap(), true)
            {
                validate(&words, "native-format-matrix");
            }
        }
    }
}

#[test]
#[ignore = "requires Vulkan; native/CPU/software format differential including UNORM, SNORM, float, typed integers and component expansion"]
fn hybrid_native_formats_match_software_and_cpu_within_one_lsb() {
    for (bits, components, number) in [
        (8, 1, 0),
        (8, 2, 0),
        (16, 1, 0),
        (16, 4, 7),
        (32, 1, 7),
        (8, 4, 1),
        (8, 4, 4),
        (8, 4, 5),
        (16, 4, 4),
        (16, 4, 5),
        (32, 4, 4),
        (32, 4, 5),
    ] {
        for filtered in [false, true] {
            if filtered && matches!(number, 4 | 5) {
                continue;
            }
            let dump = hybrid_format_fixture(bits, components, number, filtered);
            let (initial, pages, states) = rectangle_capture_states(&dump);
            let cpu = draw_probe::colours(&initial.device.mappings, &pages, states.last().unwrap());
            let (native, engine) = hybrid_run_pixels(dump.clone(), Default::default());
            assert!(
                engine.native_texture_stats().native_sites > 0,
                "{bits}/{components}/{number}: {:?}",
                engine.native_texture_stats()
            );
            let mut software = opgpu_runtime::draw::DrawEngine::default();
            software.texture_mode = opgpu_runtime::native_textures::TextureMode::Software;
            let (software, _) = hybrid_run_pixels(dump, software);
            assert_eq!(native, software, "native/software pixels must be identical");
            for p in cpu.points {
                let [x, y] = p.xy;
                for (ch, c) in [2, 1, 0, 3].into_iter().enumerate() {
                    assert!(
                        (native[((y * 64 + x) * 4) as usize + ch] as f32
                            - p.rgba[c].clamp(0., 1.) * 255.)
                            .abs()
                            <= 1.
                    );
                }
            }
        }
    }
}

/// S35 (chapter 09 amendments 2026-12-09 and 2026-12-10, `s35-loops.md`): the
/// unfiltered textured fixture with its sample inside a counted loop, in the
/// shapes of the ln30 targets. Both write the straight sample's texel, so the
/// draw must match the unchanged fixture. The first nine words (WQM, M0, the
/// sampler and T# loads into s[8:11] and s[0:7], the UV interpolation into
/// v4/v5) are kept. Authored with LLVM `llvm-mc -mcpu=gfx701`.
fn counted_loop_fixture(body: &[u32]) -> opgpu_runtime::dump::Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = textured_fixture(false, 8);
    let page = page_mut(&mut dump, 0);
    let mut code: Vec<u32> = page[256..256 + 9 * 4]
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(code[..4], [0xbefe0a7e, 0xbefc0302, 0xc0840108, 0xc0c00100]);
    code.extend_from_slice(body);
    page[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    dump
}

/// The GGX prefilter shape (0x8853dac00): top-tested `s14` from 0 to 4, a per-lane
/// arm that skips to the latch, `image_sample_l` with LOD 0, the latch restores EXEC.
/// `v_mov_b32 v0..v3, 0; v_mov_b32 v6, 0; s_mov_b32 s14, 0; H: s_cmp_lt_i32 s14, 4;
/// s_cbranch_scc0 EXIT; v_cmp_le_f32 vcc, 0, v4; s_and_saveexec_b64 vcc, vcc;
/// s_cbranch_execz LATCH; image_sample_l v[0:3], v[4:6], s[0:7], s[8:11] dmask:0xf;
/// s_waitcnt vmcnt(0); LATCH: s_mov_b64 exec, vcc; s_add_i32 s14, s14, 1; s_branch H;
/// EXIT: exp mrt0 v0, v1, v2, v3 done; s_endpgm`.
const GGX_LOOP: &[u32] = &[
    0x7e000280, 0x7e020280, 0x7e040280, 0x7e060280, 0x7e0c0280, 0xbe8e0380, 0xbf04840e, 0xbf840009,
    0x7c060880, 0xbeea246a, 0xbf880003, 0xf0900f00, 0x00400004, 0xbf8c0f70, 0xbefe046a, 0x810e810e,
    0xbf82fff5, 0xf800080f, 0x03020100, 0xbf810000,
];
/// The 0x88470e000 shape: bottom-tested `vcc_hi` from 0 to 4, a uniform SCC branch over
/// `image_load_mip` of the texel the point sample reads. `v_mul_f32 v4, 64.0, v4;
/// v_cvt_u32_f32 v4, v4; (v5 likewise); v_mov_b32 v6, 0; v_mov_b32 v0..v3, 0;
/// s_mov_b32 vcc_hi, 0; L: s_cmp_eq_u32 vcc_hi, 2; s_cbranch_scc1 SKIP;
/// image_load_mip v[0:3], v[4:6], s[0:7] dmask:0xf; s_waitcnt vmcnt(0);
/// SKIP: s_add_i32 vcc_hi, vcc_hi, 1; s_cmp_lt_u32 vcc_hi, 4; s_cbranch_scc1 L;
/// exp mrt0 v0, v1, v2, v3 done; s_endpgm`.
const MIP_LOOP: &[u32] = &[
    0x100808ff, 0x42800000, 0x7e080f04, 0x100a0aff, 0x42800000, 0x7e0a0f05, 0x7e0c0280, 0x7e000280,
    0x7e020280, 0x7e040280, 0x7e060280, 0xbeeb0380, 0xbf06826b, 0xbf850003, 0xf0040f00, 0x00000004,
    0xbf8c0f70, 0x816b816b, 0xbf0a846b, 0xbf85fff8, 0xf800080f, 0x03020100, 0xbf810000,
];

/// Review 1, N1: a counted loop passes the program gate, and descriptor
/// discovery resolves the image inside it (before, `skipped_image_descriptor_loop`).
#[test]
fn counted_loop_image_programs_pass_the_program_gate_and_discovery() {
    use opgpu_drawstate::state::Stage;
    for (name, body, image_at) in [("ggx", GGX_LOOP, 9 + 11), ("mip", MIP_LOOP, 9 + 14)] {
        let dump = counted_loop_fixture(body);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let shader = states.last().unwrap().shader(Stage::Ps).unwrap();
        let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
            .unwrap();
        assert_eq!(
            opgpu_runtime::draw::DrawEngine::program_refusal(&p),
            None,
            "{name}"
        );
        let images =
            opgpu_runtime::textures::discover(&runtime.device.mappings, &pages, 2, shader, &p, &[])
                .unwrap();
        assert_eq!(
            images.keys().copied().collect::<Vec<_>>(),
            [image_at],
            "{name}"
        );
    }
}

/// Review 1, N1: the whole draw path (no skipped draw, `hybrid_run_pixels`) gives
/// the straight sample's pixels.
#[test]
#[ignore = "requires Vulkan; counted-loop image programs (GGX image_sample_l, image_load_mip) draw like the straight sample"]
fn counted_loop_image_programs_draw_like_the_straight_sample() {
    let (expected, _) = hybrid_run_pixels(textured_fixture(false, 8), Default::default());
    for (name, body) in [("ggx", GGX_LOOP), ("mip", MIP_LOOP)] {
        let (pixels, _) = hybrid_run_pixels(counted_loop_fixture(body), Default::default());
        assert!(pixels == expected, "{name}: pixels differ");
    }
}

fn hybrid_address_fixture(filtered: bool, address: u32, border: u32) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    // R8 exercises border replacement of absent G/B/A components.
    let mut dump = hybrid_format_fixture(8, 1, 0, filtered);
    let page = page_mut(&mut dump, 0);
    let w = u32::from_le_bytes(page[3104..3108].try_into().unwrap());
    page[3104..3108].copy_from_slice(&((w & !63) | address | address << 3).to_le_bytes());
    page[3116..3120].copy_from_slice(&(border << 30).to_le_bytes());
    for vertex in page[4096..4224].chunks_exact_mut(32) {
        for k in 0..2 {
            let at = 16 + 4 * k;
            let value = f32::from_le_bytes(vertex[at..at + 4].try_into().unwrap());
            vertex[at..at + 4].copy_from_slice(&(value * 1.5 - 0.25).to_le_bytes());
        }
    }
    let count = if filtered { 341 } else { 67 };
    let mut code: Vec<u32> = page[256..256 + count * 4]
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let first = code.iter().position(|w| *w == 0xf0800f00).unwrap();
    let offset_register = if filtered { 9 } else { 3 };
    for at in 0..code.len() - 1 {
        if code[at] == 0xf0800f00 {
            // image_sample_o: signed six-bit X/Y texel offsets preceding UV.
            code[at] = (code[at] & !(127 << 18)) | 48 << 18;
            code[at + 1] = (code[at + 1] & !255) | offset_register;
        }
    }
    code.splice(
        first..first,
        [0x7e0002ff | offset_register << 17, 61 | 2 << 8],
    );
    page[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    // This differential compares the CPU's shader export to stored pixels.
    // The parent rectangle enables SRC_ALPHA/INV_SRC_ALPHA blending; its
    // transparent border correctly leaves the destination (17) rather than
    // storing the raw border (0). Isolate sampler semantics by disabling blend.
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0);
    dump
}

#[test]
fn hybrid_native_address_offset_and_border_modules_validate() {
    for filtered in [false, true] {
        for address in 0..8 {
            for border in 0..3 {
                let dump = hybrid_address_fixture(filtered, address, border);
                let (runtime, pages, states) = rectangle_capture_states(&dump);
                for (words, _) in
                    compile_key_modules_profile(&runtime, &pages, states.last().unwrap(), true)
                {
                    validate(&words, "native-address-offset");
                }
            }
        }
    }
}

#[test]
fn hybrid_border_and_shader_address_fixtures_use_their_actual_contracts() {
    use opgpu_drawstate::state::Stage;
    for filtered in [false, true] {
        let dump = hybrid_address_fixture(filtered, 6, 0);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        assert!(
            !d.targets[0].blend_enabled(),
            "the CPU returns unblended exports"
        );
        let cpu = draw_probe::colours(&runtime.device.mappings, &pages, d);
        assert!(
            cpu.points.iter().any(|p| p.rgba == [0.; 4]),
            "the fixture must actually exercise transparent border taps"
        );

        // gfx7.json's SQ_TEX_CLAMP: 6 is CLAMP_BORDER. Mirror-once/half-border
        // modes 3/4/5/7 now use the common GCN sampler with native texel fetches;
        // they do not ask a hardware sampler to approximate their address rules.
        for address in [0, 1, 2, 3, 4, 5, 6, 7] {
            let dump = hybrid_address_fixture(filtered, address, 0);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            let d = states.last().unwrap();
            let shader = d.shader(Stage::Ps).unwrap();
            let p =
                opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
                    .unwrap();
            let images = opgpu_runtime::textures::discover(
                &runtime.device.mappings,
                &pages,
                2,
                shader,
                &p,
                &[],
            )
            .unwrap();
            let mut cache = opgpu_runtime::native_textures::Cache::default();
            let (routes, bindings, reasons) = cache.plan_imported_with_reasons(
                &images,
                &p,
                &runtime.device.mappings,
                &pages,
                2,
                |_, _, _, _| true,
                None,
            );
            assert!(cache.stats.native_sites > 0);
            assert!(!routes.is_empty() && !bindings.is_empty());
            // The filtered fixture also contains a LOD query. It keeps the
            // shader-only LOD computation and is not a texture fetch fallback.
            assert!(reasons
                .values()
                .all(|&why| why == opgpu_gcn_spirv::image::NativeReason::Query));
            assert_eq!(cache.stats.software_sites, reasons.len() as u64);
        }
    }
}

#[test]
#[ignore = "requires Vulkan; hybrid/software/CPU offsets, all address modes and standard borders on R8"]
fn hybrid_native_address_offsets_and_borders_match_software_and_cpu() {
    for filtered in [false, true] {
        for address in 0..=7 {
            for border in 0..3 {
                let dump = hybrid_address_fixture(filtered, address, border);
                let (runtime, pages, states) = rectangle_capture_states(&dump);
                let cpu =
                    draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
                let (native, engine) = hybrid_run_pixels(dump.clone(), Default::default());
                // native_sites counts selections of native images, including
                // hybrid fetches with the common GCN sampler for modes 3/4/5/7.
                let stats = engine.native_texture_stats();
                assert!(
                    stats.native_sites > 0,
                    "filtered={filtered} address={address} border={border}: {stats:?}"
                );
                assert!(
                    !stats.fallbacks.contains_key("native_address_mode"),
                    "filtered={filtered} address={address} border={border}: {stats:?}"
                );
                let mut software = opgpu_runtime::draw::DrawEngine::default();
                software.texture_mode = opgpu_runtime::native_textures::TextureMode::Software;
                let (software, _) = hybrid_run_pixels(dump, software);
                assert_eq!(
                    native, software,
                    "hybrid/software pixels must be identical: filtered={filtered} address={address} border={border}"
                );
                for p in cpu.points {
                    let [x, y] = p.xy;
                    for (ch, c) in [2, 1, 0, 3].into_iter().enumerate() {
                        assert!(
                            (native[((y * 64 + x) * 4) as usize + ch] as f32
                                - p.rgba[c].clamp(0., 1.) * 255.)
                                .abs()
                                <= 1.,
                            "CPU filtered={filtered} address={address} border={border}"
                        );
                    }
                }
            }
        }
    }
}

/// Replays `dump` in `mode`; returns the target pixels, whether the submit completed
/// and the pixel shaders whose coordinates were converted (S35, ASSUMED rule).
fn coordinate_replay(
    dump: &opgpu_runtime::dump::Dump,
    mode: opgpu_runtime::native_textures::TextureMode,
) -> (Vec<u8>, bool, usize) {
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.texture_mode = mode;
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut output = Output::default();
    dump.replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .unwrap_or_else(|e| panic!("{mode:?}: {e:?}"));
    let complete = output
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. }));
    let converted = runtime
        .lane
        .draws
        .as_ref()
        .unwrap()
        .coordinate_conversions
        .len();
    let mut pixels = vec![0; 16384];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut pixels)
        .unwrap();
    (pixels, complete, converted)
}

#[test]
#[ignore = "requires Vulkan; out-of-range coordinates are converted in native and software routes and the draw completes"]
fn hybrid_native_coordinates_convert_out_of_range_values_and_complete() {
    use opgpu_runtime::native_textures::TextureMode;
    for (filtered, coordinate) in [(false, 65536.), (false, 1_048_576.), (true, 1_048_576.)] {
        let dump = hybrid_coordinate_fixture(filtered, coordinate);
        let (hybrid, complete, converted) = coordinate_replay(&dump, TextureMode::Hybrid);
        assert!(complete);
        assert_eq!(converted, 1, "one shader reports the conversion once");
        let (software, complete, converted) = coordinate_replay(&dump, TextureMode::Software);
        assert!(complete);
        assert_eq!(converted, 1);
        assert_eq!(
            hybrid, software,
            "filtered={filtered} coordinate={coordinate}"
        );
    }
}

#[test]
fn hybrid_fault_fixtures_reach_the_intended_cpu_domain() {
    for filtered in [false, true] {
        // The old input exceeds the sample texel-domain guard, but the filtered
        // fixture first performs GET_LOD, then narrows EXEC before its samples.
        // Its GET_LOD input is still within the finite domain at 65536.
        let dump = hybrid_coordinate_fixture(filtered, 65536.);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let cpu = draw_probe::colours_result(&runtime.device.mappings, &pages, d, None)
            .expect("out-of-range texel coordinates saturate (S35), they do not fail");
        if filtered {
            assert_eq!(
                cpu.samples, 0,
                "EXEC masks off the out-of-range texel-domain samples"
            );
        }

        // Out of range before EXEC is narrowed, for both point sampling and GET_LOD:
        // converted, and the interpreter completes.
        let dump = hybrid_coordinate_fixture(filtered, 1_048_576.);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        draw_probe::colours_result(&runtime.device.mappings, &pages, d, None)
            .expect("the converted coordinate samples");
        for native in [false, true] {
            for (words, _) in compile_key_modules_profile(&runtime, &pages, d, native) {
                validate(&words, "coordinate-conversion");
            }
        }
    }
}

fn hybrid_coordinate_fixture(filtered: bool, coordinate: f32) -> opgpu_runtime::dump::Dump {
    let mut dump = textured_fixture(filtered, 8);
    for vertex in page_mut(&mut dump, 0)[4096..4224].chunks_exact_mut(32) {
        vertex[16..20].copy_from_slice(&coordinate.to_le_bytes());
    }
    dump
}

// Keep the unconditional one-sample shader: the 341-dword filtered fixture has
// GET_LOD and an EXEC predicate that can hide the sample we intend to exercise.
fn hybrid_unconditional_linear_fixture(coordinate: f32) -> opgpu_runtime::dump::Dump {
    let mut dump = hybrid_coordinate_fixture(false, coordinate);
    page_mut(&mut dump, 0)[3112..3116].copy_from_slice(&((1u32 << 20) | (1 << 22)).to_le_bytes());
    dump
}

fn hybrid_ps_compile(
    dump: &opgpu_runtime::dump::Dump,
    native: bool,
) -> (
    Result<Vec<u32>, opgpu_gcn_spirv::CompileError>,
    opgpu_runtime::native_textures::NativeTextureStats,
) {
    use opgpu_drawstate::state::Stage;
    let (runtime, pages, states) = rectangle_capture_states(dump);
    let d = states.last().unwrap();
    let shader = d.shader(Stage::Ps).unwrap();
    let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
        .unwrap();
    let images =
        opgpu_runtime::textures::discover(&runtime.device.mappings, &pages, 2, shader, &p, &[])
            .unwrap();
    let mut cache = opgpu_runtime::native_textures::Cache::default();
    let (routes, _) = if native {
        cache.plan(
            &images,
            &p,
            &runtime.device.mappings,
            &pages,
            2,
            |_, _, _, _| true,
        )
    } else {
        Default::default()
    };
    let mut abi = opgpu_runtime::shader::GraphicsAbi::new(
        shader.clone(),
        d.launch(Stage::Ps).unwrap(),
        d.io.col_format,
        true,
    )
    .with_io(d.io)
    .with_images(images)
    .with_native_images(routes);
    (opgpu_gcn_spirv::compile(&p, &mut abi), cache.stats)
}

#[test]
fn hybrid_integer_linear_mip_filter_keeps_software_named_refusal() {
    use opgpu_runtime::native_textures::TextureMode;
    for number in [4, 5] {
        let mut dump = hybrid_format_fixture(8, 4, number, false);
        // Point min/mag, linear mip filter, even though LAST_LEVEL is zero.
        page_mut(&mut dump, 0)[3112..3116].copy_from_slice(&(2u32 << 26).to_le_bytes());
        for mode in [TextureMode::Software, TextureMode::Hybrid] {
            let native = mode == TextureMode::Hybrid;
            let (result, stats) = hybrid_ps_compile(&dump, native);
            assert_eq!(
                result.unwrap_err().reason(),
                "linear/comparison sampling of an integer image"
            );
            assert_eq!(stats.native_sites, 0);
            if native {
                assert_eq!(stats.fallbacks.get("native_integer_filter"), Some(&1));
            }
            // Translation refuses before device creation, so exercise the
            // actual mode switch and executor's named refusal without a GPU.
            let mut engine = opgpu_runtime::draw::DrawEngine::default();
            engine.texture_mode = mode;
            let mut runtime = Runtime::default();
            runtime.lane.draws = Some(engine);
            let mut pages = PageImages::default();
            let mut output = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut output)
                .unwrap();
            assert_eq!(
                (summaries[0].executed_draws, summaries[0].skipped_draws),
                (0, 1)
            );
            let engine = runtime.lane.draws.as_ref().unwrap();
            assert_eq!(engine.refusals.get("skipped_shader_compile"), Some(&1));
            assert_eq!(
                engine
                    .shader_refusals
                    .get("linear/comparison sampling of an integer image"),
                Some(&1)
            );
            assert_label_and_interrupt(&output);
            let mut pixels = vec![0; 16384];
            runtime
                .device
                .mappings
                .read(&pages, 2, fixture::TARGET, &mut pixels)
                .unwrap();
            assert!(pixels.iter().all(|&b| b == 17));
        }
    }
}

fn hybrid_signed_float_linear_fixture(
    bits: u32,
    disable_ceil: bool,
    check_bits: bool,
) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    let mut dump = hybrid_format_fixture(bits, 4, 7, false);
    let page = page_mut(&mut dump, 0);
    page[3112..3116].copy_from_slice(
        &((1u32 << 20) | (1 << 22) | (u32::from(disable_ceil) << 29)).to_le_bytes(),
    );
    let mut code: Vec<_> = page[256..256 + 67 * 4]
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let at = code.iter().position(|&w| w == 0xf0800f00).unwrap();
    // Constant UV operands in the shader avoid raster interpolation rounding.
    // u*64 - 0.5 = 513/1024 between texels 0 and 1; Y is on the first row.
    code.splice(
        at..at,
        [
            0x7e0802ff,
            ((0.5f32 + 513. / 1024.) / 64.).to_bits(),
            0x7e0a02ff,
            (0.5f32 / 64.).to_bits(),
        ],
    );
    if check_bits {
        let xor = opgpu_gcn::opcodes::VOP2
            .iter()
            .find(|(_, n)| *n == "v_xor_b32")
            .unwrap()
            .0 as u32;
        let cvt = opgpu_gcn::opcodes::VOP1
            .iter()
            .find(|(_, n)| *n == "v_cvt_f32_u32")
            .unwrap()
            .0 as u32;
        let at = code.iter().position(|&w| w == 0xf800080f).unwrap();
        let expected = if disable_ceil { 0 } else { 1f32.to_bits() };
        // Any differing sample bit (even one ULP) becomes a nonzero integer
        // and hence a saturated 255 channel. Exact samples export black.
        let checks: Vec<_> = (4..7)
            .flat_map(|r| {
                [
                    xor << 25 | r << 17 | r << 9 | 255,
                    expected,
                    0x7e000000 | r << 17 | cvt << 9 | (256 + r),
                ]
            })
            .collect();
        code.splice(at..at, checks);
    }
    page[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    let t: Vec<_> = page[3072..3104]
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let resource = opgpu_gcn_spirv::image::Resource::new(&t).unwrap();
    let texture = page_mut(&mut dump, 3);
    for y in 0..64 {
        for x in 0..64 {
            for k in 0..4 {
                let value = if k == 3 {
                    1.
                } else if x % 2 == 0 {
                    -128.
                } else {
                    128.
                };
                let raw = if bits == 16 {
                    if k == 3 {
                        0x3c00u32
                    } else if x % 2 == 0 {
                        0xd800
                    } else {
                        0x5800
                    }
                } else {
                    f32::to_bits(value)
                };
                let at = resource.surface().levels[0].layout.offset(x, y, 0) as usize
                    + k * bits as usize / 8;
                texture[at..at + bits as usize / 8]
                    .copy_from_slice(&raw.to_le_bytes()[..bits as usize / 8]);
            }
        }
    }
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0);
    dump
}

#[test]
fn hybrid_signed_float_linear_uses_exact_gfx7_weights_and_shared_fetch_helper() {
    for bits in [16, 32] {
        for disable_ceil in [false, true] {
            let dump = hybrid_signed_float_linear_fixture(bits, disable_ceil, false);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            let cpu = draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
            let expected = if disable_ceil { 0f32 } else { 1f32 };
            assert!(!cpu.points.is_empty());
            for p in cpu.points {
                assert_eq!(
                    p.rgba.map(f32::to_bits),
                    [
                        expected.to_bits(),
                        expected.to_bits(),
                        expected.to_bits(),
                        1f32.to_bits()
                    ]
                );
            }
            for native in [false, true] {
                let (module, stats) = hybrid_ps_compile(&dump, native);
                assert_eq!(stats.native_sites, u64::from(native));
                let module = module.unwrap();
                validate(&module, "signed-float-gfx7-linear");
                let spilled = opgpu_runtime::spill::register_array(&module).unwrap();
                assert_ne!(module, spilled);
                validate(&spilled, "signed-float-gfx7-linear-spill");
            }
            let checked = hybrid_signed_float_linear_fixture(bits, disable_ceil, true);
            let (runtime, pages, states) = rectangle_capture_states(&checked);
            let cpu = draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
            assert!(cpu.points.iter().all(|p| p.rgba == [0., 0., 0., 1.]));
            let (module, _) = hybrid_ps_compile(&checked, true);
            validate(&module.unwrap(), "signed-float-bit-check");
        }
    }
    // Unquantized interpolation would instead produce .25 (BGRA8 64), while
    // GFX7's ceil weight gives 1 (255). This is an arithmetic counterexample.
    assert_eq!(-128. * (1. - 513. / 1024.) + 128. * (513. / 1024.), 0.25);
}

#[test]
fn hybrid_twenty_one_linear_sites_share_one_native_footprint() {
    let (module, stats) = hybrid_ps_compile(&textured_fixture(true, 8), true);
    assert_eq!(stats.native_sites, 21);
    let module = module.unwrap();
    validate(&module, "shared-native-footprint");
    let module = opgpu_gcn_spirv::rspirv::dr::load_words(&module).unwrap();
    use opgpu_gcn_spirv::rspirv::{dr::Operand, spirv::Op};
    let helpers: Vec<_> = module
        .debug_names
        .iter()
        .filter_map(|i| match i.operands.as_slice() {
            [Operand::IdRef(id), Operand::LiteralString(name)]
                if name.starts_with("native_texels_") =>
            {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(helpers.len(), 1);
    let instructions: Vec<_> = module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .collect();
    assert_eq!(
        instructions
            .iter()
            .filter(|i| i.class.opcode == Op::ImageGather)
            .count(),
        4
    );
    assert_eq!(
        instructions
            .iter()
            .filter(|i| i.class.opcode == Op::ImageSampleExplicitLod)
            .count(),
        0
    );
    assert_eq!(
        instructions
            .iter()
            .filter(|i| i.class.opcode == Op::FunctionCall
                && i.operands.first() == Some(&Operand::IdRef(helpers[0])))
            .count(),
        21
    );
}

#[test]
#[ignore = "requires Vulkan; signed half/float native filtering is bit-exact with software for both GFX7 weight roundings"]
fn hybrid_signed_float_linear_matches_software_bits() {
    use opgpu_runtime::native_textures::TextureMode;
    for bits in [16, 32] {
        for disable_ceil in [false, true] {
            for check_bits in [false, true] {
                let dump = hybrid_signed_float_linear_fixture(bits, disable_ceil, check_bits);
                let (native, engine) = hybrid_run_pixels(dump.clone(), Default::default());
                assert_eq!(engine.native_texture_stats().native_sites, 1);
                let mut software = opgpu_runtime::draw::DrawEngine::default();
                software.texture_mode = TextureMode::Software;
                let (software, _) = hybrid_run_pixels(dump, software);
                assert_eq!(
                    native, software,
                    "{bits}, disable_ceil={disable_ceil}, check_bits={check_bits}"
                );
                let expected = if check_bits || disable_ceil { 0 } else { 255 };
                for (x, y) in [(8, 8), (8, 55), (55, 8), (55, 55)] {
                    assert_eq!(
                        &native[(y * 64 + x) * 4..(y * 64 + x + 1) * 4],
                        &[expected, expected, expected, 255]
                    );
                }
            }
        }
    }
}

#[test]
fn hybrid_unconditional_native_linear_coordinate_fixture_reaches_sample() {
    for coordinate in [65536., f32::NAN] {
        let dump = hybrid_unconditional_linear_fixture(coordinate);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let cpu = draw_probe::colours_result(&runtime.device.mappings, &pages, d, None)
            .expect("the unconditional sample converts its coordinate (S35)");
        assert!(cpu.samples > 0, "the unconditional sample executes");
        let (module, stats) = hybrid_ps_compile(&dump, true);
        assert_eq!(stats.native_sites, 1);
        assert_eq!(
            stats.software_sites, 0,
            "no preceding GET_LOD or other software image site"
        );
        let module = module.unwrap();
        validate(&module, "unconditional-native-linear-coordinate");
        let mut at = 5;
        let mut samples = 0;
        while at < module.len() {
            let header = module[at];
            assert_ne!(header & 65535, 88, "hardware interpolation is forbidden");
            samples += usize::from(header & 65535 == 96); // OpImageGather
            at += (header >> 16) as usize;
        }
        assert_eq!(
            samples, 4,
            "the shared helper fetches one bilinear footprint"
        );
    }
}

#[test]
#[ignore = "requires Vulkan; unconditional native linear NaN/out-of-range coordinates convert and complete"]
fn hybrid_unconditional_native_linear_coordinates_convert_and_complete() {
    use opgpu_runtime::native_textures::TextureMode;
    for coordinate in [65536., f32::NAN] {
        let dump = hybrid_unconditional_linear_fixture(coordinate);
        let (hybrid, complete, converted) = coordinate_replay(&dump, TextureMode::Hybrid);
        assert!(complete, "{coordinate}");
        assert_eq!(converted, 1);
        let (software, complete, converted) = coordinate_replay(&dump, TextureMode::Software);
        assert!(complete, "{coordinate}");
        assert_eq!(converted, 1);
        assert_eq!(hybrid, software, "coordinate={coordinate}");
        assert!(
            hybrid.iter().any(|&b| b != 17),
            "the draw writes the target"
        );
    }
}

#[test]
fn hybrid_native_1d_modules_validate_without_fictitious_y_operands() {
    for filtered in [false, true] {
        let dump = setup_1d_float_fixture(filtered);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let native = compile_key_modules_profile(&runtime, &pages, states.last().unwrap(), true);
        let software = compile_key_modules_profile(&runtime, &pages, states.last().unwrap(), false);
        for (w, _) in &native {
            validate(w, "native-1d");
        }
        assert!(native[1].0.len() < software[1].0.len());
    }
}

#[test]
#[ignore = "requires Vulkan; single-row native 1D point/linear half-float pixels versus CPU and software"]
fn hybrid_native_1d_half_float_matches_software_and_cpu() {
    for filtered in [false, true] {
        let dump = setup_1d_float_fixture(filtered);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let cpu = draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
        let (native, engine) = hybrid_run_pixels(dump.clone(), Default::default());
        assert!(engine.native_texture_stats().native_sites > 0);
        assert_eq!(
            engine
                .native_texture_stats()
                .fallbacks
                .get("native_image_type"),
            None
        );
        let mut software = opgpu_runtime::draw::DrawEngine::default();
        software.texture_mode = opgpu_runtime::native_textures::TextureMode::Software;
        let (software, _) = hybrid_run_pixels(dump, software);
        assert_eq!(native, software, "native/software pixels must be identical");
        for p in cpu.points {
            let [x, y] = p.xy;
            for (ch, c) in [2, 1, 0, 3].into_iter().enumerate() {
                assert!(
                    (native[((y * 64 + x) * 4) as usize + ch] as f32
                        - p.rgba[c].clamp(0., 1.) * 255.)
                        .abs()
                        <= 1.
                );
            }
        }
    }
}

// Public LLVM gfx701 encodings; exercise the contiguous typed-vector hint,
// its swizzle fallback, and the same pixels as the MUBUF reference fixture.
fn typed_vector_fetch_fixture(components: usize, swizzle: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    let mut dump = fixture::fixture();
    let load = match components {
        2 => 0xebd92000,
        3 => 0xebea2000,
        4 => 0xebf32000,
        _ => panic!("component count"),
    };
    let code = [
        0x7e0c0280, 0x7e0e02f2, load, 0x80000400, 0xbf8c0f70, 0xf80008cf, 0x07060504, 0xbf810000,
    ];
    page_mut(&mut dump, 0)[..code.len() * 4].copy_from_slice(&opgpu_pm4::words::to_bytes(&code));
    edit_register(
        &mut dump,
        reg::SPI_SHADER_USER_DATA_VS_0 + 1,
        1 | 16 << 16 | u32::from(swizzle) << 31,
    );
    edit_register(
        &mut dump,
        reg::SPI_SHADER_USER_DATA_VS_0 + 3,
        0x20000000 | (14 << 15) | (7 << 12) | 0xfac | (1 << 19),
    );
    let positions = [[-1f32, -1., 0., 1.], [1., -1., 0., 1.], [-1., 1., 0., 1.]];
    for (index, position) in positions.into_iter().enumerate() {
        for (component, value) in position.into_iter().enumerate().take(components) {
            let off = component * 4;
            let offset = if swizzle {
                ((index / 8) * 16 + (off / 4) * 4) * 8 + (index % 8) * 4 + off % 4
            } else {
                index * 16 + off
            };
            page_mut(&mut dump, 0)[512 + offset..516 + offset]
                .copy_from_slice(&value.to_le_bytes());
        }
    }
    dump
}

fn unaligned_typed_vector_fixture(count: usize) -> opgpu_runtime::dump::Dump {
    let mut dump = typed_vector_fetch_fixture(count, false);
    let bytes = page_mut(&mut dump, 0)[512..560].to_vec();
    page_mut(&mut dump, 0)[516..564].copy_from_slice(&bytes);
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::SPI_SHADER_USER_DATA_VS_0,
        0x4204,
    );
    dump
}

#[test]
fn typed_vector_fast_and_swizzle_modules_validate() {
    for count in 2..=4 {
        for swizzle in [false, true] {
            let dump = typed_vector_fetch_fixture(count, swizzle);
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            for (module, _) in compile_key_modules(&runtime, &pages, states.last().unwrap()) {
                validate(&module, "typed-vector-fetch");
            }
        }
    }
    for count in 2..=4 {
        let dump = unaligned_typed_vector_fixture(count);
        assert_eq!(
            interpret_vertices(dump.clone(), true),
            interpret_vertices(fixture::fixture(), true)
        );
        compile_frame(dump);
    }
}

#[test]
#[ignore = "requires Vulkan; resolved V#/SMRD spans and forced page walks give identical fetch, typed buffer, texture and feedback results"]
fn resolved_buffer_ranges_match_page_walk_pixels_and_publication() {
    let (canonical, _) = hybrid_run_pixels(fixture::fixture(), Default::default());
    for (index, dump) in [
        rectangle_fixture(false, false, false, false),
        fixture::fixture(),
        textured_fixture(false, 13),
        resident_texture_feedback_fixture(),
        typed_vector_fetch_fixture(2, false),
        typed_vector_fetch_fixture(3, false),
        typed_vector_fetch_fixture(4, false),
        typed_vector_fetch_fixture(2, true),
        typed_vector_fetch_fixture(3, true),
        typed_vector_fetch_fixture(4, true),
        unaligned_typed_vector_fixture(2),
        unaligned_typed_vector_fixture(3),
        unaligned_typed_vector_fixture(4),
    ]
    .into_iter()
    .enumerate()
    {
        let (direct, engine) = hybrid_run_pixels(dump.clone(), Default::default());
        assert!(
            engine.buffer_stats.catalogued > 0,
            "{:?}",
            engine.buffer_stats
        );
        assert!(
            engine.buffer_stats.resolved > 0,
            "{:?}",
            engine.buffer_stats
        );
        if index >= 4 {
            assert_eq!(direct, canonical, "typed vector fixture {index}");
        }
        let mut walk = opgpu_runtime::draw::DrawEngine::default();
        walk.page_walk_buffers = true;
        let (walk, engine) = hybrid_run_pixels(dump, walk);
        assert_eq!(direct, walk);
        assert_eq!(engine.buffer_stats.resolved, 0);
    }
}

#[test]
#[ignore = "requires Vulkan; resolved buffer word leaves its readable span, reports Memory and withholds EOP; V# OOB remains zero"]
fn resolved_buffer_range_faults_match_page_walk_and_oob_stays_zero() {
    use opgpu_drawstate::regs::reg;
    for typed in [false, true] {
        for page_walk in [false, true] {
            for out_of_resource in [false, true] {
                let mut dump = if typed {
                    typed_vector_fetch_fixture(4, false)
                } else {
                    fixture::fixture()
                };
                if out_of_resource {
                    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 2, 0);
                } else {
                    // The preceding shader MAP ends at 0x8000, but a readable IB
                    // MAP begins there. Use the actual end of the target MAP so
                    // the first 16-byte position load crosses into unmapped memory.
                    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0, 0x23ff8);
                }
                let mut runtime = Runtime::default();
                let mut engine = opgpu_runtime::draw::DrawEngine::default();
                engine.page_walk_buffers = page_walk;
                runtime.lane.draws = Some(engine);
                let mut pages = PageImages::default();
                let mut out = Output::default();
                let result = dump.replay(&mut runtime, &mut pages, &mut Time, &mut out);
                if out_of_resource {
                    result.unwrap();
                    assert_label_and_interrupt(&out);
                } else {
                    let error = result.unwrap_err();
                    assert!(format!("{error:?}").contains("Memory"), "{error:?}");
                    assert!(!out
                        .events
                        .iter()
                        .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
                    if !page_walk {
                        assert!(runtime.lane.draws.as_ref().unwrap().buffer_stats.resolved > 0);
                    }
                }
                let mut bytes = vec![0; 16384];
                runtime
                    .device
                    .mappings
                    .read(&pages, 2, fixture::TARGET, &mut bytes)
                    .unwrap();
                assert!(bytes.iter().all(|&b| b == 17));
            }
        }
    }
}

#[test]
fn resolved_buffer_fault_fixture_crosses_an_actual_unmapped_boundary() {
    use opgpu_drawstate::{regs::reg, state::Stage};
    let old = {
        let mut dump = fixture::fixture();
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0, 0x7ff8);
        dump
    };
    let (runtime, pages, states) = rectangle_capture_states(&old);
    // The old fixture is not a Memory fault: all three vertex reads succeed.
    assert_eq!(
        draw_probe::vertex_memory(&runtime.device.mappings, &pages, states.last().unwrap()),
        3
    );
    let mut position = [0; 16];
    runtime
        .device
        .mappings
        .read(&pages, 2, 0x1_0000_7ff8, &mut position)
        .unwrap();
    assert_eq!(
        u32::from_le_bytes(position[12..16].try_into().unwrap()),
        1,
        "IB NUM_INSTANCES body becomes a denormal W, causing the named projection refusal"
    );

    let mut dump = fixture::fixture();
    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0, 0x23ff8);
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let d = states.last().unwrap();
    assert_eq!(d.shader(Stage::Vs).unwrap().user_data[0], 0x23ff8);
    runtime
        .device
        .mappings
        .read(&pages, 2, 0x1_0002_3ff8, &mut position[..8])
        .unwrap();
    assert!(
        runtime
            .device
            .mappings
            .read(&pages, 2, 0x1_0002_3ff8, &mut position)
            .is_err(),
        "the load must leave readable MAPs, while retaining a resolved prefix"
    );
    assert!(
        matches!(
            draw_probe::colours_result(&runtime.device.mappings, &pages, d, None),
            Err(opgpu_gcn::interp::InterpError::Memory { .. })
        ),
        "the CPU must reach the intended buffer load and fault before position export"
    );
    for (words, _) in compile_key_modules(&runtime, &pages, d) {
        validate(&words, "resolved-buffer-fault");
    }
}

#[test]
fn resolved_buffer_catalogue_follows_fetch_calls_loaded_descriptors_and_base_padding() {
    use opgpu_drawstate::{regs::reg, state::Stage};
    for (index, mut dump) in [
        fixture::fixture(),
        rectangle_fixture(false, false, false, false),
        setup_padded_buffer_fixture(false),
        setup_padded_buffer_fixture(true),
    ]
    .into_iter()
    .enumerate()
    {
        // Liverpool's bits 8..15 of V# high are not address bits. The host
        // catalogue and GPU decoder must continue to agree on that distinction.
        if index == 0 {
            edit_register(
                &mut dump,
                reg::SPI_SHADER_USER_DATA_VS_0 + 1,
                1 | 0xa5 << 8 | 16 << 16,
            );
        }
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let d = states.last().unwrap();
        let shader = d.shader(Stage::Vs).unwrap();
        let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
            .unwrap();
        let mut subs = std::collections::BTreeMap::new();
        for b in &p.blocks {
            if let opgpu_gcn::cfg::Terminator::Call { target, .. } = b.term {
                let va = shader.user_pointer(target as usize).unwrap();
                subs.insert(
                    va,
                    opgpu_runtime::draw::read_subroutine(&runtime.device.mappings, &pages, 2, va)
                        .unwrap(),
                );
            }
        }
        let bases = opgpu_runtime::buffer_ranges::discover(
            &runtime.device.mappings,
            &pages,
            2,
            shader,
            &p,
            &subs,
            &[],
        );
        assert!(
            bases
                .iter()
                .flatten()
                .any(|&a| a >= 0x1_0000_4000 && a < 0x1_0000_8000),
            "no reachable fetch/data base"
        );
        assert!(
            bases.iter().flatten().all(|&a| a < 1 << 40),
            "V# padding became a VA"
        );
    }
}

#[test]
fn resolved_buffer_modules_share_walk_and_conversion_and_one_fault_publication_site() {
    use opgpu_gcn_spirv::rspirv::{
        dr::{load_words, Operand},
        spirv::{FunctionControl, LoopControl, Op},
    };
    for dump in [
        fixture::fixture(),
        rectangle_fixture(false, false, false, false),
    ] {
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        for (words, _) in compile_key_modules(&runtime, &pages, states.last().unwrap()) {
            let m = load_words(&words).unwrap();
            let count = |op| {
                m.functions
                    .iter()
                    .flat_map(|f| &f.blocks)
                    .flat_map(|b| &b.instructions)
                    .filter(|i| i.class.opcode == op)
                    .count()
            };
            let bounded_helpers: Vec<_> = m
                .debug_names
                .iter()
                .filter_map(|i| match i.operands.as_slice() {
                    [Operand::IdRef(id), Operand::LiteralString(name)]
                        if name.starts_with("scalar_words_")
                            || name.starts_with("buffer_components_")
                            || name.starts_with("buffer_raw_")
                            || name.starts_with("image_components_")
                            || name == "graphics_triangle_corners"
                            || name == "graphics_precompute_vertices" =>
                    {
                        Some(*id)
                    }
                    _ => None,
                })
                .collect();
            let fetch_headers: Vec<_> = m
                .debug_names
                .iter()
                .filter_map(|i| match i.operands.as_slice() {
                    [Operand::IdRef(id), Operand::LiteralString(name)]
                        if name == "buffer_fetch_table" =>
                    {
                        Some(*id)
                    }
                    _ => None,
                })
                .collect();
            for f in &m.functions {
                for block in &f.blocks {
                    for i in block
                        .instructions
                        .iter()
                        .filter(|i| i.class.opcode == Op::LoopMerge)
                    {
                        assert!(
                            bounded_helpers.contains(&f.def.as_ref().unwrap().result_id.unwrap())
                                || fetch_headers
                                    .contains(&block.label.as_ref().unwrap().result_id.unwrap()),
                            "only bounded memory, fetch tables and vertex-corner wrappers may loop"
                        );
                        assert!(
                            matches!(i.operands[2], Operand::LoopControl(flags) if flags.contains(LoopControl::DONT_UNROLL)),
                            "bounded helper loops must resist driver unrolling"
                        );
                    }
                }
            }
            assert_eq!(
                count(Op::AtomicOr),
                1,
                "all recording paths share one conditional publication"
            );
            let publication = m
                .debug_names
                .iter()
                .find_map(|i| match i.operands.as_slice() {
                    [Operand::IdRef(id), Operand::LiteralString(name)]
                        if name == "graphics_publish_faults" =>
                    {
                        Some(*id)
                    }
                    _ => None,
                })
                .unwrap();
            let callers: Vec<_> = m
                .functions
                .iter()
                .filter(|f| {
                    f.blocks.iter().flat_map(|b| &b.instructions).any(|i| {
                        i.class.opcode == Op::FunctionCall
                            && i.operands.first() == Some(&Operand::IdRef(publication))
                    })
                })
                .collect();
            assert_eq!(
                callers.len(),
                1,
                "publication must have one epilogue caller"
            );
            let calls = m
                .functions
                .iter()
                .flat_map(|f| &f.blocks)
                .flat_map(|b| &b.instructions)
                .filter(|i| {
                    i.class.opcode == Op::FunctionCall
                        && i.operands.first() == Some(&Operand::IdRef(publication))
                })
                .count();
            assert_eq!(
                calls, 1,
                "one publication call, not one per potential fault"
            );
            validate(&words, "common-fault-epilogue");
            let epilogue = callers[0];
            assert!(
                epilogue.blocks[0]
                    .instructions
                    .iter()
                    .any(|i| i.class.opcode == Op::FunctionCall
                        && i.operands.first() == Some(&Operand::IdRef(publication))),
                "publication must dominate all return/discard paths"
            );
            let epilogue_id = epilogue.def.as_ref().unwrap().result_id.unwrap();
            let entries = m
                .functions
                .iter()
                .flat_map(|f| &f.blocks)
                .flat_map(|b| &b.instructions)
                .filter(|i| {
                    i.class.opcode == Op::FunctionCall
                        && i.operands.first() == Some(&Operand::IdRef(epilogue_id))
                })
                .count();
            assert!(
                entries <= 1,
                "publication cannot run once per coefficient corner"
            );
            assert!(
                m.functions
                    .iter()
                    .filter(|f| f.def.as_ref().unwrap().result_id != Some(epilogue_id))
                    .flat_map(|f| &f.blocks)
                    .flat_map(|b| &b.instructions)
                    .all(|i| i.class.opcode != Op::Kill),
                "discard bypassed publication"
            );
            // Static architectural state must remain individual scalars. Push,
            // interface, descriptor, bounded fetch results and vec4 corner
            // snapshots are not register files.
            let fetch_arrays: Vec<_> = m
                .debug_names
                .iter()
                .filter_map(|i| match i.operands.as_slice() {
                    [Operand::IdRef(id), Operand::LiteralString(name)]
                        if matches!(
                            name.as_str(),
                            "buffer_fetch_table_inputs"
                                | "buffer_fetch_table_results"
                                | "buffer_fetch_table_descriptors"
                        ) =>
                    {
                        Some(*id)
                    }
                    _ => None,
                })
                .collect();
            let arrays: Vec<_> = m
                .types_global_values
                .iter()
                .filter(|i| i.class.opcode == Op::TypeArray)
                .filter(|i| {
                    m.types_global_values.iter().any(|t| {
                        t.class.opcode == Op::TypeInt
                            && t.result_id.map(Operand::IdRef).as_ref() == i.operands.first()
                    })
                })
                .filter_map(|i| i.result_id)
                .collect();
            let array_ptrs: Vec<_> = m.types_global_values.iter().filter(|i| i.class.opcode == Op::TypePointer
            && matches!(i.operands.as_slice(), [Operand::StorageClass(opgpu_gcn_spirv::rspirv::spirv::StorageClass::Private), Operand::IdRef(id)] if arrays.contains(id)))
            .filter_map(|i| i.result_id).collect();
            assert!(
                !m.types_global_values
                    .iter()
                    .any(|i| i.class.opcode == Op::Variable
                        && i.result_type.is_some_and(|id| array_ptrs.contains(&id))
                        && !i.result_id.is_some_and(|id| fetch_arrays.contains(&id))),
                "whole register file was made an array"
            );
            for f in &m.functions {
                if let Operand::FunctionControl(flags) = f.def.as_ref().unwrap().operands[0] {
                    assert!(!flags.contains(FunctionControl::INLINE));
                }
            }
            for name in ["graphics_mem_read", "buffer_to_reg"] {
                let ids: Vec<_> = m
                    .debug_names
                    .iter()
                    .filter_map(|i| match i.operands.as_slice() {
                        [Operand::IdRef(id), Operand::LiteralString(n)]
                            if i.class.opcode == Op::Name && n == name =>
                        {
                            Some(*id)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(ids.len() <= 1, "{name} duplicated");
                if let Some(&id) = ids.first() {
                    let f = m
                        .functions
                        .iter()
                        .find(|f| f.def.as_ref().unwrap().result_id == Some(id))
                        .unwrap();
                    assert!(
                        matches!(f.def.as_ref().unwrap().operands[0],Operand::FunctionControl(flags) if flags.contains(FunctionControl::DONT_INLINE))
                    );
                    if name == "graphics_mem_read" {
                        let calls = m
                            .functions
                            .iter()
                            .flat_map(|f| &f.blocks)
                            .flat_map(|b| &b.instructions)
                            .filter(|i| {
                                i.class.opcode == Op::FunctionCall
                                    && i.operands.first() == Some(&Operand::IdRef(id))
                            })
                            .count();
                        assert_eq!(
                            calls, 1,
                            "only the resolved-buffer miss calls the exact walk"
                        );
                    }
                }
            }
        }
    }
}

// Turn any one-ULP sampling difference into a saturated output channel. The
// expected bits come from the independent interpreter before inserting checks.
fn hybrid_filter_bit_fixture(bits: u32, number: u32, variant: u32) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    let mut dump = hybrid_format_fixture(bits, 4, number, false);
    if number == 7 && variant == 0 {
        // The bounded path must repair Metal's signed-zero arithmetic too.
        for pixel in page_mut(&mut dump, 3).chunks_exact_mut((bits / 8 * 4) as usize) {
            let values = if bits == 16 {
                [0x8000u32, 0, 0xd800, 0x3c00]
            } else {
                [(-0f32).to_bits(), 0, (-128f32).to_bits(), 1f32.to_bits()]
            };
            for (component, value) in pixel.chunks_exact_mut((bits / 8) as usize).zip(values) {
                component.copy_from_slice(&value.to_le_bytes()[..(bits / 8) as usize]);
            }
        }
    }
    let address: u32 = [0, 1, 2, 6][variant as usize % 4];
    let border = variant % 3;
    let sampler = address | address << 3;
    let page = page_mut(&mut dump, 0);
    page[3104..3108].copy_from_slice(&sampler.to_le_bytes());
    page[3112..3116]
        .copy_from_slice(&((1u32 << 20) | (1 << 22) | ((variant & 1) << 29)).to_le_bytes());
    page[3116..3120].copy_from_slice(&(border << 30).to_le_bytes());
    let mut code: Vec<_> = page[256..256 + 67 * 4]
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let at = code.iter().position(|&w| w == 0xf0800f00).unwrap();
    // Distinct X/Y weights detect gather component/tap permutations. Include
    // crossing the image edge and negative coordinates for wrap/mirror/border.
    let x = if address == 6 {
        -0.25
    } else {
        2.5 + 513. / 1024.
    };
    let y = if address == 1 {
        -1.125
    } else {
        1.5 + 77. / 256.
    };
    code.splice(
        at..at,
        [
            0x7e0802ff,
            (x / 64f32).to_bits(),
            0x7e0a02ff,
            (y / 64f32).to_bits(),
        ],
    );
    page[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0);
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let cpu = draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
    let expected = cpu.points[0].rgba.map(f32::to_bits);
    assert!(cpu
        .points
        .iter()
        .all(|p| p.rgba.map(f32::to_bits) == expected));
    let xor = opgpu_gcn::opcodes::VOP2
        .iter()
        .find(|(_, n)| *n == "v_xor_b32")
        .unwrap()
        .0 as u32;
    let cvt = opgpu_gcn::opcodes::VOP1
        .iter()
        .find(|(_, n)| *n == "v_cvt_f32_u32")
        .unwrap()
        .0 as u32;
    let at = code.iter().position(|&w| w == 0xf800080f).unwrap();
    let checks: Vec<_> = (4..8)
        .flat_map(|r| {
            [
                xor << 25 | r << 17 | r << 9 | 255,
                expected[r as usize - 4],
                0x7e000000 | r << 17 | cvt << 9 | (256 + r),
            ]
        })
        .collect();
    code.splice(at..at, checks);
    page_mut(&mut dump, 0)[256..256 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let cpu = draw_probe::colours(&runtime.device.mappings, &pages, states.last().unwrap());
    assert!(cpu.points.iter().all(|p| p.rgba == [0.; 4]));
    dump
}

#[test]
fn hybrid_filter_bit_checks_validate() {
    for (bits, number) in [(8, 0), (8, 1), (16, 0), (16, 1), (16, 7), (32, 7)] {
        for variant in 0..4 {
            let dump = hybrid_filter_bit_fixture(bits, number, variant);
            let (module, stats) = hybrid_ps_compile(&dump, true);
            assert_eq!(stats.native_sites, 1);
            validate(&module.unwrap(), "bounded-filter-bits");
        }
    }
}

#[test]
#[ignore = "requires Vulkan; all four sampled channels must match interpreter bits before BGRA8 conversion"]
fn hybrid_filter_matches_interpreter_bits() {
    use opgpu_runtime::native_textures::TextureMode;
    for (bits, number) in [(8, 0), (8, 1), (16, 0), (16, 1), (16, 7), (32, 7)] {
        for variant in 0..4 {
            let dump = hybrid_filter_bit_fixture(bits, number, variant);
            let (native, engine) = hybrid_run_pixels(dump.clone(), Default::default());
            assert_eq!(engine.native_texture_stats().native_sites, 1);
            let mut engine = opgpu_runtime::draw::DrawEngine::default();
            engine.texture_mode = TextureMode::Software;
            let (software, _) = hybrid_run_pixels(dump, engine);
            assert_eq!(
                native, software,
                "bits={bits} number={number} variant={variant}"
            );
            for (x, y) in [(8, 8), (8, 55), (55, 8), (55, 55)] {
                assert_eq!(&native[(y * 64 + x) * 4..(y * 64 + x + 1) * 4], &[0; 4]);
            }
        }
    }
}

#[test]
fn hybrid_float_range_selects_bounded_or_generic_filtering_without_refusal() {
    use opgpu_drawstate::state::Stage;
    use opgpu_gcn_spirv::image::SampleType;
    for (value, expected) in [
        (128f32, SampleType::FloatBounded),
        (f32::MAX, SampleType::Float),
        (f32::MIN_POSITIVE, SampleType::Float),
    ] {
        let mut dump = hybrid_format_fixture(32, 4, 7, false);
        page_mut(&mut dump, 3)[..4].copy_from_slice(&value.to_le_bytes());
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        let shader = states.last().unwrap().shader(Stage::Ps).unwrap();
        let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
            .unwrap();
        let images =
            opgpu_runtime::textures::discover(&runtime.device.mappings, &pages, 2, shader, &p, &[])
                .unwrap();
        let mut cache = opgpu_runtime::native_textures::Cache::default();
        let (routes, _) = cache.plan(
            &images,
            &p,
            &runtime.device.mappings,
            &pages,
            2,
            |_, _, _, _| true,
        );
        assert_eq!(cache.stats.native_sites, 1);
        assert_eq!(routes.values().next().unwrap().1, expected);
        let (module, _) = hybrid_ps_compile(&dump, true);
        validate(&module.unwrap(), "bounded-or-generic-float");
    }
}

#[test]
#[ignore = "requires OPGPU_BENCH_DUMP; host shader inventory, no GPU"]
fn private_hot_vertex_fetch_audit() {
    use opgpu_drawstate::state::Stage;
    let dump = opgpu_runtime::dump::Dump::decode(
        &std::fs::read(std::env::var_os("OPGPU_BENCH_DUMP").unwrap()).unwrap(),
    )
    .unwrap();
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let mut groups = std::collections::BTreeMap::new();
    for d in states {
        if d.draw.count < 50000 {
            continue;
        }
        let shader = d.shader(Stage::Vs).unwrap();
        let p = opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
            .unwrap();
        let mut names = std::collections::BTreeMap::new();
        for (_, i) in &p.insts {
            if i.name().contains("buffer_load") {
                *names.entry(i.name().to_string()).or_insert(0) += 1;
            }
        }
        *groups
            .entry((
                d.draw.count,
                d.io.ps_inputs(),
                d.targets.len(),
                d.depth.depth_write(),
                format!("{names:?}"),
            ))
            .or_insert(0) += 1;
    }
    for ((vertices, ps_inputs, colours, depth_write, loads), draws) in groups {
        eprintln!("hot_vs vertices={vertices} draws={draws} ps_inputs={ps_inputs} guest_executions_per_invocation={} colours={colours} depth_write={depth_write} main_loads={loads}",if ps_inputs==0{1}else{3});
    }
}

#[test]
fn cold_depth_setup_without_import_device_reaches_late_index_refusal() {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode};
    use opgpu_runtime::{
        dump::{self, Record},
        Backing,
    };
    use std::cell::Cell;
    struct Reads {
        pages: PageImages,
        depth_bytes: Cell<usize>,
    }
    impl Backing for Reads {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.pages.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            if id == 4 {
                self.depth_bytes.set(self.depth_bytes.get() + out.len());
            }
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, data)
        }
    }
    for colour in [false, true] {
        for cpu_tiling in [false, true] {
            for disable_import in [false, true] {
                let mut fixture = setup_depth_fixture(0x76, colour);
                inject_setup_context(
                    &mut fixture,
                    &[
                        (reg::VGT_INDX_OFFSET, 0),
                        (reg::VGT_MULTI_PRIM_IB_RESET_EN, 0),
                    ],
                );
                edit_fixture_ib(&mut fixture, |words| {
                    let at = words
                        .iter()
                        .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                        .unwrap();
                    words.splice(
                        at..at + 3,
                        [
                            pkt3(opcode::INDEX_TYPE, 0, false),
                            0,
                            // Valid state and address, but too small for three indices.
                            // The extent refusal occurs after depth LOAD, before Vk creation.
                            pkt3(opcode::DRAW_INDEX_2, 4, false),
                            2,
                            0x4800,
                            1,
                            3,
                            0,
                        ],
                    );
                });
                let Some(Record::Message(submit)) = fixture.records.pop() else {
                    panic!("submit")
                };
                let mut runtime = Runtime::default();
                let mut pages = PageImages::default();
                fixture
                    .replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
                    .unwrap();
                let mut backing = Reads {
                    pages,
                    depth_bytes: Cell::new(0),
                };
                let mut engine = opgpu_runtime::draw::DrawEngine::default();
                engine.cpu_tiling = cpu_tiling;
                engine.disable_host_import = disable_import;
                runtime.lane.draws = Some(engine);
                let mut out = Output::default();
                let summary =
                    dump::execute_message(&mut runtime, &mut backing, &submit, &mut Time, &mut out)
                        .unwrap()
                        .unwrap();
                assert_eq!(summary.skipped_draws, 1);
                assert_eq!(summary.executed_draws, 0);
                assert_eq!(
                    backing.depth_bytes.get(),
                    8192,
                    "cold depth fallback was not loaded"
                );
                let engine = runtime.lane.draws.as_ref().unwrap();
                assert_eq!(engine.refusals.get("skipped_index_extent"), Some(&1));
                assert_eq!(engine.native_attempts, 0);
                assert_eq!(engine.phase_stats().command_buffers, 0);
                assert_label_and_interrupt(&out);
            }
        }
    }
}

fn refused_depth_handoff_fixture() -> (opgpu_runtime::dump::Dump, u64) {
    use opgpu_pm4::{header::pkt3, opcode};
    let mut fixture = depth_handoff_fixture(false, false);
    inject_setup_context(
        &mut fixture,
        &[
            (opgpu_drawstate::regs::reg::VGT_INDX_OFFSET, 0),
            (opgpu_drawstate::regs::reg::VGT_MULTI_PRIM_IB_RESET_EN, 0),
        ],
    );
    let (_, _, states) = rectangle_capture_states(&fixture);
    let resolved = opgpu_surface::resolve::depth_plane(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].depth.target.unwrap(),
    )
    .unwrap();
    let offset = resolved.levels[0].layout.offset(8, 55, 0);
    let depth = (u64::from(states[0].depth.target.unwrap().z_read_base) << 8) + offset;
    edit_fixture_ib(&mut fixture, |words| {
        let at = words
            .iter()
            .enumerate()
            .filter(|(_, w)| **w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .nth(1)
            .unwrap()
            .0;
        // B selects the deferred handoff, then refuses its undersized index extent.
        // C fetches its indices from A's depth allocation with no intervening label.
        let indexed = |max, address: u64| {
            [
                pkt3(opcode::DRAW_INDEX_2, 4, false),
                max,
                address as u32,
                (address >> 32) as u32,
                3,
                0,
            ]
        };
        words.splice(
            at..at + 3,
            [
                vec![pkt3(opcode::INDEX_TYPE, 0, false), 0],
                // B must not alias A: it refuses after selecting handoff.
                indexed(2, 0x1_0000_4800).to_vec(),
                indexed(3, depth).to_vec(),
            ]
            .concat(),
        );
    });
    (fixture, offset)
}

#[test]
fn refused_depth_handoff_fixture_has_a_non_aliasing_refusal_then_depth_indices() {
    let (fixture, offset) = refused_depth_handoff_fixture();
    let (runtime, _, states) = rectangle_capture_states(&fixture);
    assert_eq!(states.len(), 3);
    assert!(states[0].targets.is_empty());
    assert!(states[0].depth.depth_write());
    for state in &states[1..] {
        assert!(!state.targets.is_empty());
        assert!(!state.depth.depth_write());
    }
    use opgpu_drawstate::state::DrawKind;
    assert!(matches!(
        states[1].draw.kind,
        DrawKind::Index2 { max_size: 2, .. }
    ));
    assert!(matches!(
        states[2].draw.kind,
        DrawKind::Index2 { max_size: 3, .. }
    ));
    let b = states[1].draw.first_index_addr().unwrap();
    let c = states[2].draw.first_index_addr().unwrap();
    assert_eq!(
        runtime
            .device
            .mappings
            .read_segments(fixture::CTX, b, 6)
            .unwrap(),
        [(0, 2048, 6)]
    );
    assert_eq!(
        runtime
            .device
            .mappings
            .read_segments(fixture::CTX, c, 6)
            .unwrap(),
        [(4, offset, 6)]
    );
}

#[test]
#[ignore = "requires headless Vulkan; refused depth handoff consumer followed by depth-alias indices"]
fn refused_depth_handoff_publishes_before_index_snapshot() {
    use opgpu_runtime::{
        dump::{self, Record},
        Backing,
    };
    let (fixture, offset) = refused_depth_handoff_fixture();
    struct IndexReads {
        pages: PageImages,
        snapshots: std::cell::RefCell<Vec<Vec<u8>>>,
        offset: u64,
    }
    impl Backing for IndexReads {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.pages.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.pages.read(id, off, out)?;
            if id == 4 && off == self.offset && out.len() == 6 {
                self.snapshots.borrow_mut().push(out.to_vec());
            }
            Ok(())
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, bytes)
        }
    }
    let run = |eager| {
        let mut runtime = Runtime::default();
        let mut engine = opgpu_runtime::draw::DrawEngine::default();
        engine.eager_depth_publication = eager;
        runtime.lane.draws = Some(engine);
        let mut pages = IndexReads {
            pages: PageImages::default(),
            snapshots: Default::default(),
            offset,
        };
        let mut output = Output::default();
        let mut faults = Vec::new();
        for record in &fixture.records {
            match record {
                Record::Page { id, offset, bytes } => {
                    pages.pages.insert(*id, *offset, bytes.clone()).unwrap()
                }
                Record::Message(m) => {
                    if let Err(e) =
                        dump::execute_message(&mut runtime, &mut pages, m, &mut Time, &mut output)
                    {
                        faults.push(e.to_string());
                    }
                }
                _ => (),
            }
        }
        let engine = runtime.lane.draws.as_ref().unwrap();
        assert_eq!(engine.refusals.get("skipped_index_extent"), Some(&1));
        assert_eq!(engine.depth_handoffs, u64::from(!eager));
        let mut bytes = Vec::new();
        for record in &fixture.records {
            if let Record::Page {
                id,
                offset,
                bytes: old,
            } = record
            {
                let mut data = vec![0; old.len()];
                pages.read(*id, *offset, &mut data).unwrap();
                bytes.push(data);
            }
        }
        let mut published = vec![0; 6];
        pages.pages.read(4, offset, &mut published).unwrap();
        assert_ne!(
            published,
            0x4000u16.to_le_bytes().repeat(3),
            "A must modify C's indices"
        );
        let snapshots = pages.snapshots.into_inner();
        assert!(!snapshots.is_empty(), "C must snapshot depth-alias indices");
        assert!(
            snapshots.iter().all(|s| *s == published),
            "C read stale held depth: {snapshots:?} versus {published:?}"
        );
        (
            bytes,
            faults,
            output.events,
            runtime.last_summary.executed_draws,
        )
    };
    assert_eq!(run(false), run(true));
}

#[test]
#[ignore = "requires Vulkan/MoltenVK; repeated depth draws reuse preparation and preserve cold/warm pixels and labels"]
fn preparation_caches_repeat_depth_draws_without_stale_parameters() {
    use opgpu_pm4::{header::pkt3, opcode};
    let mut dump = setup_depth_fixture((7 << 4) | 6, true);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        words.splice(at..at + 3, draw.repeat(4));
    });
    let (cold_pixels, engine) = hybrid_run_pixels(dump.clone(), Default::default());
    assert_eq!(engine.executed, 4);
    let cold = engine.preparation_stats();
    assert_eq!(cold[1].misses, 1, "one immutable depth render pass");
    // Each attachment view needs its own framebuffer, then repeated draws
    // reuse it. The number of views depends on the colour copy strategy.
    assert!(
        cold[2].misses > 0,
        "cold attachment views need framebuffers"
    );
    assert!(cold[2].hits > 0, "repeated draws must reuse framebuffers");
    assert_eq!(cold[2].misses + cold[2].hits, 4);
    let (warm_pixels, engine) = hybrid_run_pixels(dump.clone(), engine);
    assert_eq!(cold_pixels, warm_pixels);
    let warm = engine.preparation_stats();
    assert_eq!(warm[0].misses, cold[0].misses);
    assert_eq!(warm[0].hits - cold[0].hits, 8);
    assert_eq!(warm[1].misses, cold[1].misses);
    // Each framebuffer miss makes one immutable depth render-pass lookup.
    let warm_render_pass_lookups = warm[2].misses - cold[2].misses;
    assert_eq!(warm[1].hits - cold[1].hits, warm_render_pass_lookups);
    // The previous batch's depth view was retired. Never carry its framebuffer
    // through a batch boundary, even if a driver recycles the handle value.
    assert_eq!(warm[2].misses - cold[2].misses, cold[2].misses);
    assert_eq!(warm[2].hits - cold[2].hits, cold[2].hits);
    let mut changed = dump;
    edit_register(
        &mut changed,
        opgpu_drawstate::regs::reg::PA_SC_SCREEN_SCISSOR_BR,
        16 | (64 << 16),
    );
    let (changed_cold, _) = hybrid_run_pixels(changed.clone(), Default::default());
    let (changed_warm, _) = hybrid_run_pixels(changed, engine);
    assert_ne!(changed_cold, cold_pixels);
    assert_eq!(changed_cold, changed_warm);
}

#[path = "support/pooling.rs"]
mod pooling;

#[test]
#[ignore = "requires Vulkan; shaders before dirty CB keep four draws in one batch with identical pixels"]
fn shader_extent_before_attachment_preserves_single_fence_and_pixels() {
    use opgpu_drawstate::regs::reg;
    use opgpu_runtime::{draw::DrawEngine, Backing, Map, GPU_READ};
    let mut expected = None;
    for relocated in [false, true] {
        let (mut runtime, mut pages, mut snapshots) =
            rectangle_capture_snapshots(&fixture::fixture());
        let (mut regs, packets, packet) = snapshots.pop().unwrap();
        if relocated {
            // Copy only the authored fixture's code, immediately before CB.
            // Both old 16 KiB shader windows overlap CB after the first draw.
            // The vertex-data user pointer remains at its original address.
            let code_va = fixture::TARGET - 4096;
            let mut code = vec![0; 4096];
            runtime
                .device
                .mappings
                .read(&pages, 2, 0x1_0000_4000, &mut code)
                .unwrap();
            pages.insert(99, 0, code).unwrap();
            runtime
                .device
                .mappings
                .map(
                    2,
                    Map {
                        va: code_va,
                        size: 4096,
                        attr: GPU_READ,
                        backing: 99,
                        backing_offset: 0,
                    },
                )
                .unwrap();
            regs.write(reg::SPI_SHADER_PGM_LO_VS, [(code_va >> 8) as u32])
                .unwrap();
            regs.write(reg::SPI_SHADER_PGM_LO_PS, [((code_va + 256) >> 8) as u32])
                .unwrap();
        }
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        for _ in 0..4 {
            assert_eq!(
                engine
                    .execute(
                        &runtime.device.mappings,
                        &mut pages,
                        2,
                        &regs,
                        &packets,
                        packet
                    )
                    .unwrap(),
                "draw_executed"
            );
        }
        engine
            .flush_for("test_eop", &runtime.device.mappings, &mut pages)
            .unwrap();
        engine.end_submit();
        assert!(engine.refusals.is_empty());
        assert_eq!(engine.sync_reasons.get("host_read_alias"), None);
        assert_eq!(engine.target_loads, 1);
        assert_eq!(engine.target_readbacks, 1);
        assert_eq!(engine.sync_points, 1);
        assert_eq!(engine.phase_stats().queued_draws, 4);
        assert_eq!(engine.phase_stats().fence_waits, 1);
        let mut pixels = vec![0; 16384];
        pages.read(2, 0, &mut pixels).unwrap();
        assert!(pixels.iter().any(|&b| b != 17));
        if relocated {
            assert_eq!(Some(pixels), expected, "relocated shader changed CB bytes");
        } else {
            expected = Some(pixels);
        }
    }
}

fn refused_depth_handoff_texture_fixture() -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{
        dump::{self, Record},
        Map, GPU_READ,
    };
    let (mut dump, _) = refused_depth_handoff_fixture();
    let (_, _, states) = rectangle_capture_states(&dump);
    let resolved = opgpu_surface::resolve::depth_plane(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].depth.target.unwrap(),
    )
    .unwrap();
    let offset = resolved.levels[0].layout.offset(24, 40, 0);
    let depth = 0x1_0004_0000u64;
    let code_va = depth - 256;
    // Interpret the D16 bytes as a linear R16_UNORM image. Sample the byte
    // offset A changes, regardless of the depth plane's tiled coordinates.
    let descriptor = [
        (depth >> 8) as u32,
        2 << 20,
        63 | 63 << 14,
        0xfac | 8 << 20 | 9 << 28,
        63 << 13,
        0,
        0,
        0,
    ];
    let mut code = vec![0xbefe0a7e];
    for (r, word) in descriptor.into_iter().enumerate() {
        code.extend([0xbe8003ff | (r as u32) << 16, word]);
    }
    code.extend([
        0x7e0002ff,
        (offset / 2 % 64) as u32,
        0x7e0202ff,
        (offset / 2 / 64) as u32,
        0xf0000f00,
        0x00000400,
        0xbf8c0f70,
        0xf800080f,
        0x07060504,
        0xbf810000,
    ]);
    assert!(code.len() * 4 <= 256);
    let mut bytes = vec![0; 4096];
    bytes[3840..3840 + code.len() * 4].copy_from_slice(&to_bytes(&code));
    let submit = dump.records.pop().unwrap();
    dump.records.extend([
        Record::Message(dump::map_message(
            fixture::CTX,
            &Map {
                va: depth - 4096,
                size: 4096,
                attr: GPU_READ,
                backing: 99,
                backing_offset: 0,
            },
            2,
        )),
        Record::Page {
            id: 99,
            offset: 0,
            bytes,
        },
        submit,
    ]);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_2, 4, false))
            .unwrap();
        // B retains its non-aliasing index refusal; C has no index dependency
        // and constructs T# entirely from literals next to the depth allocation.
        let mut c = Vec::new();
        for (r, value) in [
            (reg::SPI_SHADER_PGM_LO_PS, (code_va >> 8) as u32),
            (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0042),
            (reg::SPI_SHADER_PGM_RSRC2_PS, 0),
        ] {
            c.extend([pkt3(opcode::SET_SH_REG, 1, false), r - 0x2c00, value]);
        }
        c.extend([
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::DB_DEPTH_CONTROL - 0xa000,
            0,
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::SPI_SHADER_COL_FORMAT - 0xa000,
            9,
            pkt3(opcode::DRAW_INDEX_AUTO, 1, false),
            3,
            2,
        ]);
        words.splice(at..at + 6, c);
    });
    inject_setup_context(
        &mut dump,
        &[
            (reg::PA_SC_GENERIC_SCISSOR_TL, 0x8000_0000 | 16 | (16 << 16)),
            (reg::PA_SC_GENERIC_SCISSOR_BR, 48 | (48 << 16)),
        ],
    );
    dump
}

#[test]
fn refused_depth_handoff_texture_consumer_has_current_code_and_literal_descriptor() {
    use opgpu_drawstate::state::Stage;
    let dump = refused_depth_handoff_texture_fixture();
    let (runtime, mut pages, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 3);
    assert!(matches!(
        states[1].draw.kind,
        opgpu_drawstate::state::DrawKind::Index2 { max_size: 2, .. }
    ));
    assert_eq!(states[2].draw.kind, opgpu_drawstate::state::DrawKind::Auto);
    let shader = states[2].shader(Stage::Ps).unwrap();
    assert_eq!(shader.user_sgprs(), 0);
    let program = opgpu_runtime::draw::read_program(
        &runtime.device.mappings,
        &pages,
        fixture::CTX,
        shader.addr,
    )
    .unwrap();
    let images = opgpu_runtime::textures::discover(
        &runtime.device.mappings,
        &pages,
        fixture::CTX,
        shader,
        &program,
        &[],
    )
    .unwrap();
    let surface = images.values().next().unwrap().resources[0].surface();
    assert_eq!(surface.base, 0x1_0004_0000);
    assert_eq!(surface.bytes, 8192);
    assert!(shader.addr + program.extent() as u64 * 4 <= surface.base);
    assert_eq!(
        states[2].targets[0].comp_swap(),
        1,
        "guest pixel storage is BGRA"
    );
    for d in [&states[0], &states[2]] {
        assert_handoff_probe_covered(d, [24, 40]);
    }
    let query = [[24, 40]];
    let stale = draw_probe::colours_at(&runtime.device.mappings, &pages, &states[2], Some(&query));
    assert_eq!(stale.points.len(), 1, "probe must be inside C's primitive");
    assert!((stale.points[0].rgba[0] - 0.25).abs() < 0.001);
    assert_eq!(
        stale.points[0].rgba[2], 0.0,
        "old byte-0 assertion tested blue"
    );
    let depth = opgpu_surface::resolve::depth_plane(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].depth.target.unwrap(),
    )
    .unwrap();
    let offset = depth.levels[0].layout.offset(24, 40, 0);
    runtime
        .device
        .mappings
        .write(
            &mut pages,
            fixture::CTX,
            depth.base + offset,
            &0x8000u16.to_le_bytes(),
        )
        .unwrap();
    let fresh = draw_probe::colours_at(&runtime.device.mappings, &pages, &states[2], Some(&query));
    assert!((fresh.points[0].rgba[0] - 0.5).abs() < 0.001);
    assert_eq!(
        fresh.points[0].rgba[2], 0.0,
        "fresh blue still cannot satisfy the old assertion"
    );
    compile_frame(dump);
}

fn assert_handoff_probe_covered(d: &opgpu_drawstate::state::DrawState, [x, y]: [u32; 2]) {
    let mut scissor = d
        .scissors
        .screen
        .intersect(d.scissors.window)
        .intersect(d.scissors.generic);
    if d.scissors.viewport_enable {
        scissor = scissor.intersect(d.scissors.viewport);
    }
    assert!(
        scissor.x0 <= x && x < scissor.x1 && scissor.y0 <= y && y < scissor.y1,
        "probe ({x},{y}) outside scissor {scissor:?}"
    );
    // Authored vertices (-1,-1),(1,-1),(-1,1), W=1 and a 64x64
    // negative-Y viewport cover x < y. Keep away from the diagonal edge.
    assert!(x + 2 < y && y < 64);
}

#[test]
#[ignore = "requires headless Vulkan; refused handoff followed by native texture snapshot of held D16"]
fn refused_depth_handoff_publishes_before_native_texture_snapshot() {
    let dump = refused_depth_handoff_texture_fixture();
    let run = |eager| {
        let mut runtime = Runtime::default();
        let mut engine = opgpu_runtime::draw::DrawEngine::default();
        engine.eager_depth_publication = eager;
        engine.disable_host_import = true;
        runtime.lane.draws = Some(engine);
        let mut pages = PageImages::default();
        let mut output = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut output)
            .unwrap();
        let engine = runtime.lane.draws.as_ref().unwrap();
        assert_eq!(summaries[0].executed_draws, 2);
        assert_eq!(engine.refusals.get("skipped_index_extent"), Some(&1));
        assert_eq!(engine.depth_handoffs, u64::from(!eager));
        assert_eq!(engine.feedback_retries, u64::from(!eager));
        assert_eq!(engine.sync_reasons.get("host_read_alias"), None);
        assert!(engine.native_texture_stats().native_sites > 0);
        let mut pixels = vec![0; 16384];
        runtime
            .device
            .mappings
            .read(&pages, fixture::CTX, fixture::TARGET, &mut pixels)
            .unwrap();
        // A changes 0.25 to 0.5. Stale native texels would export red ~64.
        // This target stores BGRA, so red is byte 2, not byte 0 (blue).
        let pixel = &pixels[(40 * 64 + 24) * 4..(40 * 64 + 25) * 4];
        assert!(
            (120..=136).contains(&pixel[2]),
            "eager={eager} BGRA at (24,40)={pixel:?}; fresh red ~128, stale red ~64"
        );
        (pixels, output.events)
    };
    assert_eq!(run(false), run(true));
}

fn refused_depth_handoff_colour_fixture() -> (opgpu_runtime::dump::Dump, [u32; 2]) {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{
        dump::{self, Record},
        Map, GPU_READ, GPU_WRITE,
    };
    let mut dump = refused_depth_handoff_texture_fixture();
    let depth = 0x1_0004_0000u64;
    let alias = 0x1_0008_0000u64;
    // Literal source RGBA=(.25,.25,.25,.5), additive ONE/ONE blending.
    // Pending D16 high bytes affect destination green and alpha.
    let mut code = vec![
        0x7e0002ff,
        0.25f32.to_bits(),
        0x7e0202ff,
        0.25f32.to_bits(),
        0x7e0402ff,
        0.25f32.to_bits(),
        0x7e0602f0,
        0xf800180f,
        0x03020100,
    ];
    code.resize(63, 0xbf800000); // s_nop; reachable code ends exactly at depth
    code.push(0xbf810000);
    page_mut(&mut dump, 99)[3840..].copy_from_slice(&to_bytes(&code));
    page_mut(&mut dump, 4).resize(16384, 17);
    let submit = dump.records.pop().unwrap();
    dump.records.extend([
        Record::Message(dump::map_message(
            fixture::CTX,
            &Map {
                va: alias,
                size: 16384,
                attr: GPU_READ | GPU_WRITE,
                backing: 4,
                backing_offset: 0,
            },
            2,
        )),
        submit,
    ]);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        words.splice(
            at..at,
            [
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                reg::CB_COLOR0_BASE - 0xa000,
                (alias >> 8) as u32,
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                reg::CB_BLEND0_CONTROL - 0xa000,
                (1 << 30) | (1 << 8) | 1,
            ],
        );
    });
    let (_, _, states) = rectangle_capture_states(&dump);
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let db =
        opgpu_surface::resolve::depth_plane(&tables, &states[0].depth.target.unwrap()).unwrap();
    let cb = opgpu_surface::resolve::color_target(&tables, &states[2].targets[0]).unwrap();
    // Choose a C pixel whose destination green byte is the high byte of a
    // D16 sample A really writes. Both points stay inside [16,48) and the
    // triangle, even if an ancestor adds that narrower generic scissor.
    for y in 16u32..48 {
        for x in 16..y.saturating_sub(2) {
            let offset = cb.levels[0].layout.offset(x, y, 0);
            for dy in 16u32..48 {
                for dx in 16..dy.saturating_sub(2) {
                    if db.levels[0].layout.offset(dx, dy, 0) == offset {
                        assert_handoff_probe_covered(&states[0], [dx, dy]);
                        assert_handoff_probe_covered(&states[2], [x, y]);
                        assert_eq!(cb.base, alias);
                        assert_ne!(cb.base, depth);
                        return (dump, [x, y]);
                    }
                }
            }
        }
    }
    panic!("no colour/depth probe with proven coverage");
}

#[test]
fn refused_depth_handoff_colour_load_uses_another_va_and_destination_blending() {
    use opgpu_drawstate::state::Stage;
    let (dump, xy) = refused_depth_handoff_colour_fixture();
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    let c = &states[2];
    assert_eq!(states.len(), 3);
    assert!(states[0].targets.is_empty());
    assert!(matches!(
        states[1].draw.kind,
        opgpu_drawstate::state::DrawKind::Index2 { max_size: 2, .. }
    ));
    assert_eq!(c.draw.kind, opgpu_drawstate::state::DrawKind::Auto);
    assert!(!c.depth.depth_test());
    assert!(c.targets[0].blend_enabled());
    let ps = c.shader(Stage::Ps).unwrap();
    assert_eq!(ps.user_sgprs(), 0);
    let program =
        opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, fixture::CTX, ps.addr)
            .unwrap();
    assert_eq!(ps.addr + program.extent() as u64 * 4, 0x1_0004_0000);
    assert!(program
        .insts
        .iter()
        .all(|(_, i)| i.format != opgpu_gcn::decode::Format::Mimg));
    let probe = draw_probe::colours_at(&runtime.device.mappings, &pages, c, Some(&[xy]));
    assert_eq!(probe.points.len(), 1, "C probe must be inside primitive");
    assert!((probe.points[0].rgba[1] - 0.25).abs() < 0.001);
    compile_frame(dump);
}

#[test]
#[ignore = "requires headless Vulkan; refused handoff followed by aliasing colour LOAD and destination blending"]
fn refused_depth_handoff_publishes_before_aliasing_colour_load() {
    let (dump, [x, y]) = refused_depth_handoff_colour_fixture();
    let (_, _, states) = rectangle_capture_states(&dump);
    let cb = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[2].targets[0],
    )
    .unwrap();
    let run = |eager| {
        let mut runtime = Runtime::default();
        let mut engine = opgpu_runtime::draw::DrawEngine::default();
        engine.eager_depth_publication = eager;
        engine.disable_host_import = true;
        runtime.lane.draws = Some(engine);
        let mut pages = PageImages::default();
        let mut output = Output::default();
        let summaries = dump
            .replay(&mut runtime, &mut pages, &mut Time, &mut output)
            .unwrap();
        let engine = runtime.lane.draws.as_ref().unwrap();
        assert_eq!(summaries[0].executed_draws, 2);
        assert_eq!(engine.refusals.get("skipped_index_extent"), Some(&1));
        assert_eq!(engine.depth_handoffs, u64::from(!eager));
        assert_eq!(
            engine.feedback_retries, 0,
            "attachment LOAD must use the host barrier"
        );
        let mut tiled = vec![0; cb.bytes as usize];
        runtime
            .device
            .mappings
            .read(&pages, fixture::CTX, cb.base, &mut tiled)
            .unwrap();
        let mut pixels = vec![0; 16384];
        cb.levels[0]
            .layout
            .detile(&tiled, 64, 64, 1, &mut pixels)
            .unwrap();
        let pixel = &pixels[((y * 64 + x) * 4) as usize..((y * 64 + x + 1) * 4) as usize];
        assert!(
            (184..=200).contains(&pixel[1]),
            "eager={eager} BGRA at ({x},{y})={pixel:?}; fresh green ~192, stale green ~128"
        );
        assert_label_and_interrupt(&output);
        (pixels, output.events)
    };
    assert_eq!(run(false), run(true));
}

/// S35 batch 7 coherence: draw (samples and caches the texture), then a compute
/// IMAGE_STORE into the left half of that texture, then the same draw again. The
/// second draw must sample the committed compute bytes, not the first upload.
fn compute_store_between_textured_draws(mode: opgpu_runtime::draw::GpuMode) -> Vec<u8> {
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{
        dump::{self, Record},
        Ib, Map, Submit, GPU_READ, GPU_WRITE,
    };
    let mut dump = textured_fixture(false, 13);
    let shader_va = 0x1_0000_4000u64;
    let tex_va = 0x1_0003_0000u64;
    let texture_len = page_mut(&mut dump, 3).len() as u64;
    let read_only = dump::map_message(
        2,
        &Map {
            va: tex_va,
            size: texture_len,
            attr: GPU_READ,
            backing: 3,
            backing_offset: 0,
        },
        2,
    );
    let writable = dump::map_message(
        2,
        &Map {
            va: tex_va,
            size: texture_len,
            attr: GPU_READ | GPU_WRITE,
            backing: 3,
            backing_offset: 0,
        },
        2,
    );
    let map = dump
        .records
        .iter_mut()
        .find(|r| matches!(r, Record::Message(m) if *m == read_only))
        .unwrap();
    *map = Record::Message(writable);
    // tests/compute_images.rs clear kernel: TGID X/Y in s9/s10, slice count in s8,
    // stores (1.0, 0.5, 0.25, 2.0) = RGBA8 (255, 128, 64, 255). LLVM gfx701.
    let kernel = [
        0x8f0c8309, 0x4a00000c, 0x8f0d830a, 0x4a02020d, 0x7e1002f2, 0x7e1202f0, 0x7e1402ff,
        0x3e800000, 0x7e1602f4, 0xbe8e0380, 0x7e04020e, 0xf0205f00, 0x00000800, 0x800e810e,
        0xbf0a080e, 0xbf85fffa, 0xbf810000,
    ];
    let code_va = shader_va + 8192;
    let page = page_mut(&mut dump, 0);
    page[8192..8192 + kernel.len() * 4].copy_from_slice(&to_bytes(&kernel));
    let t: Vec<u32> = page[3072..3104]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    let mut compute = Vec::new();
    let mut sh = |reg: u32, values: &[u32]| {
        compute.push(pkt3(opcode::SET_SH_REG, values.len() as u16, false));
        compute.push(reg - 0x2c00);
        compute.extend(values);
    };
    sh(0x2e07, &[8, 8, 1]);
    sh(0x2e0c, &[(code_va >> 8) as u32, (code_va >> 40) as u32]);
    sh(0x2e12, &[3 | 2 << 6, 9 << 1 | 3 << 7 | 1 << 11]);
    let mut users = t.clone();
    users.push(1);
    sh(0x2e40, &users);
    compute.extend([pkt3(opcode::DISPATCH_DIRECT, 3, false), 4, 8, 1, 1]);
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
    let draw = words[at..at + 3].to_vec();
    compute.extend(draw);
    words.splice(at + 3..at + 3, compute);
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
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.mode = mode;
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(
        (
            summaries[0].executed_draws,
            summaries[0].executed_dispatches
        ),
        (2, 1)
    );
    // Resident colour stays GPU-owned until a host read: publish it like one.
    let Runtime { device, lane, .. } = &mut runtime;
    lane.draws
        .as_mut()
        .unwrap()
        .flush_for("host_read_alias", &device.mappings, &mut pages)
        .unwrap();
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
#[ignore = "requires headless Vulkan; compute image stores reach a later draw's sampled texture"]
fn compute_image_store_is_sampled_by_the_following_draw() {
    use opgpu_runtime::draw::GpuMode;
    for mode in [GpuMode::Faithful, GpuMode::Resident] {
        let pixels = compute_store_between_textured_draws(mode);
        for (x, y, rgba) in [
            // RGBA8 texel (255, 128, 64, 255) in the BGRA target.
            (8, 8, [64, 128, 255, 255]),
            (8, 55, [64, 128, 255, 255]),
            (55, 8, [255, 255, 255, 255]),
            (55, 55, [0, 255, 0, 255]),
        ] {
            let actual = &pixels[(y * 64 + x) * 4..(y * 64 + x + 1) * 4];
            assert_eq!(actual, rgba, "mode={mode:?} pixel=({x},{y})");
        }
    }
}

/// Pixels of a one-draw dump, with or without the VS export prepass.
fn synthetic_pixels_with_prepass(
    dump: opgpu_runtime::dump::Dump,
    prepass: bool,
) -> (Vec<u8>, opgpu_vulkan::PhaseStats) {
    let (pixels, stats, _) = synthetic_pixels_with(dump, |e| e.force_vertex_prepass = prepass);
    (pixels, stats)
}

/// Pixels, phase statistics and stored-corner draw count of a one-draw dump.
fn synthetic_pixels_with(
    dump: opgpu_runtime::dump::Dump,
    configure: impl Fn(&mut opgpu_runtime::draw::DrawEngine),
) -> (Vec<u8>, opgpu_vulkan::PhaseStats, u64) {
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    configure(&mut engine);
    runtime.lane.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(
        (summaries[0].executed_draws, summaries[0].skipped_draws),
        (1, 0),
        "{:?} {:?}",
        engine.refusals,
        engine.shader_refusals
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
        .read(&pages, 2, fixture::TARGET, &mut tiled)
        .unwrap();
    let mut pixels = vec![0; 64 * 64 * 4];
    surface.levels[0]
        .layout
        .detile(&tiled, 64, 64, 1, &mut pixels)
        .unwrap();
    let engine = runtime.lane.draws.as_ref().unwrap();
    (pixels, engine.phase_stats(), engine.stored_corner_draws)
}

/// The rectangle strip drawn `instances` times with additive blending. The
/// fetch shader reads the position with v0 and the colour with `colour_vgpr`
/// (v1 = InstanceID / VGT_INSTANCE_STEP_RATE_0, v3 = InstanceID). Record k's
/// colour is R = 17 * (k + 1) / 255 (exact in FP16 and UNORM8), so every pixel
/// gains the sum over the instances of 17 * (record + 1) in R.
fn instanced_fixture(colour_vgpr: u32, instances: u32, step_rate0: u32) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    let mut dump = rectangle_fixture(false, false, false, false);
    let fetch = [
        0xe00c2000,
        0x80000400,
        0xe00c2010,
        0x80000800 | colour_vgpr,
        0xbf8c0f70,
        0xbe802006,
    ];
    let page = page_mut(&mut dump, 0);
    page[128..128 + fetch.len() * 4].copy_from_slice(&to_bytes(&fetch));
    for k in 0..4 {
        let colour: Vec<_> = [17. * (k as f32 + 1.) / 255., 0., 0., 1.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        page[512 + k * 32 + 16..512 + k * 32 + 32].copy_from_slice(&colour);
    }
    edit_register(&mut dump, reg::SPI_SHADER_PGM_RSRC1_VS, 0x002c0002 | colour_vgpr << 24);
    // Enabled, colour and alpha ONE + ONE (CB_BLEND0_CONTROL).
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0x40000101);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        words.splice(
            at..at,
            [
                pkt3(opcode::NUM_INSTANCES, 0, false),
                instances,
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                0xa2a8 - 0xa000,
                step_rate0,
                // VGT_INSTANCE_STEP_RATE_1: v2 is InstanceID / it with
                // PRIMITIVEID_EN clear, so a v3 launch needs it written.
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                0xa2a9 - 0xa000,
                1,
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                reg::VGT_PRIMITIVEID_EN - 0xa000,
                0,
            ],
        );
    });
    dump
}

#[test]
fn instanced_fixture_modules_validate() {
    for vgpr in [1, 3] {
        compile_frame(instanced_fixture(vgpr, 4, 2));
    }
}

#[test]
#[ignore = "requires Vulkan; NUM_INSTANCES > 1 draws every instance with the GCN instance VGPRs, direct and through the export prepass"]
fn instanced_draws_run_every_instance_with_step_rates() {
    for prepass in [false, true] {
        let (single, _) = synthetic_pixels_with_prepass(instanced_fixture(3, 1, 1), prepass);
        // One instance: background B,G,R,A = 17 plus record 0 (R + 17, A saturates).
        assert!(single
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [17, 17, 34, 255]));
        // (VGPR, NUM_INSTANCES, VGT_INSTANCE_STEP_RATE_0, records read)
        for (vgpr, instances, rate, records) in [
            (3, 4, 1, vec![0, 1, 2, 3]),
            (3, 4, 9, vec![0, 1, 2, 3]),
            (1, 4, 1, vec![0, 1, 2, 3]),
            (1, 4, 2, vec![0, 0, 1, 1]),
            (1, 4, 4, vec![0, 0, 0, 0]),
            (1, 3, 3, vec![0, 0, 0]),
        ] {
            let (pixels, stats) =
                synthetic_pixels_with_prepass(instanced_fixture(vgpr, instances, rate), prepass);
            assert_eq!(stats.vertex_prepasses > 0, prepass);
            let red = 17 + records.iter().map(|k| 17 * (k + 1)).sum::<u8>();
            let bad = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| **p != [17, 17, red, 255])
                .count();
            assert_eq!(
                bad, 0,
                "prepass={prepass} v{vgpr} instances={instances} rate={rate}: {:?}",
                &pixels[..4]
            );
        }
    }
}

/// `instanced_fixture` whose VS also exports param2..param10, listed in
/// NUM_INTERP but never read: 11 parameters exceed the device's corner
/// interface (RADV 128, MoltenVK 124 components), so the draw takes stored
/// corners on its own. The pixels must equal the two-parameter draw's.
fn instanced_over_limit_fixture(
    colour_vgpr: u32,
    instances: u32,
    step_rate0: u32,
) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    let mut dump = instanced_fixture(colour_vgpr, instances, step_rate0);
    let mut vs = vec![
        0xbe862104, 0xf80008cf, 0x07060504, 0xf800020f, 0x0b0a0908, 0xf800021f, 0x07060504,
    ];
    for n in 2..11u32 {
        vs.extend([0xf800000f | ((32 + n) << 4), 0x0b0a0908]);
    }
    vs.push(0xbf810000);
    assert!(vs.len() <= 32);
    page_mut(&mut dump, 0)[..vs.len() * 4].copy_from_slice(&to_bytes(&vs));
    let mut values = vec![(reg::SPI_VS_OUT_CONFIG, 10 << 1), (reg::SPI_PS_IN_CONTROL, 11)];
    values.extend((2..11).map(|n| (reg::SPI_PS_INPUT_CNTL_0 + n, n)));
    inject_setup_context(&mut dump, &values);
    dump
}

#[test]
#[ignore = "requires Vulkan; stored corners of an instanced draw (forced, and over the varying limit) read the records of their own instance"]
fn instanced_stored_corners_read_their_own_instance_records() {
    // (VGPR, NUM_INSTANCES, VGT_INSTANCE_STEP_RATE_0, records read)
    for (vgpr, instances, rate, records) in [
        (3, 4, 1, vec![0u8, 1, 2, 3]),
        (1, 4, 2, vec![0, 0, 1, 1]),
        (1, 3, 3, vec![0, 0, 0]),
    ] {
        let red = 17 + records.iter().map(|k| 17 * (k + 1)).sum::<u8>();
        let (direct, _, _) =
            synthetic_pixels_with(instanced_fixture(vgpr, instances, rate), |_| {});
        let (forced, stats, stored) =
            synthetic_pixels_with(instanced_fixture(vgpr, instances, rate), |e| {
                e.force_stored_corners = true
            });
        assert!(
            stored > 0 && stats.vertex_prepasses > 0,
            "forced route not taken"
        );
        let (wide, stats, stored) =
            synthetic_pixels_with(instanced_over_limit_fixture(vgpr, instances, rate), |_| {});
        assert!(
            stored > 0 && stats.vertex_prepasses > 0,
            "over-limit route not taken"
        );
        for (route, pixels) in [("direct", &direct), ("forced", &forced), ("wide", &wide)] {
            assert!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [17, 17, red, 255]),
                "{route} v{vgpr} instances={instances} rate={rate}: {:?}",
                &pixels[..4]
            );
        }
    }
    // Stored corners need the prepass records, one dispatch row per instance:
    // beyond Vulkan's guaranteed 65535 rows the draw is refused by name.
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(opgpu_runtime::draw::DrawEngine::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = instanced_over_limit_fixture(3, 65536, 1)
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 0);
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(
        engine.refusals.get("skipped_stored_corner_instances"),
        Some(&1),
        "{:?}",
        engine.refusals
    );
    assert_label_and_interrupt(&out);
}

#[test]
fn instanced_step_rate_zero_is_refused_before_shaders() {
    use opgpu_runtime::draw::DrawEngine;
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(DrawEngine::default());
    let mut pages = PageImages::default();
    let mut out = Output::default();
    let summaries = instanced_fixture(1, 4, 0)
        .replay(&mut runtime, &mut pages, &mut Time, &mut out)
        .unwrap();
    assert_eq!(summaries[0].executed_draws, 0);
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.refusals.get("skipped_instance_step_rate_zero"), Some(&1));
    assert_label_and_interrupt(&out);
}

/// The rectangle with its colour parameter loaded by the VS from an image
/// (`image_load` of texel (0,0) through a T# in VS user SGPRs 8..15, after the
/// fetch-shader call), or, for the reference, from the vertex records.
fn vertex_image_fixture(image: bool) -> opgpu_runtime::dump::Dump {
    use opgpu_drawstate::regs::reg;
    use opgpu_pm4::words::to_bytes;
    use opgpu_runtime::{
        dump::{self, Record},
        Map, GPU_READ,
    };
    let mut dump = rectangle_fixture(false, false, false, false);
    let page = page_mut(&mut dump, 0);
    for k in 0..4 {
        let colour: Vec<_> = [1f32, 0., 1., 1.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        page[512 + k * 32 + 16..512 + k * 32 + 32].copy_from_slice(&colour);
    }
    if !image {
        return dump;
    }
    let tex_va = 0x1_0003_0000u64;
    let vs = [
        0xbe862104, // s_swappc_b64 s[6:7], s[4:5]
        0x7e180280, // v_mov_b32 v12, 0
        0x7e1a0280, // v_mov_b32 v13, 0
        0xf0000f00, 0x0002080c, // image_load v[8:11], v[12:13], s[8:15] dmask 0xf
        0xbf8c0f70, // s_waitcnt vmcnt(0)
        0xf80008cf, 0x07060504, 0xf800020f, 0x0b0a0908, 0xf800021f, 0x07060504, 0xbf810000,
    ];
    page[..128].fill(0);
    page[..vs.len() * 4].copy_from_slice(&to_bytes(&vs));
    let t = [
        (tex_va >> 8) as u32,
        10 << 20,
        63 | 63 << 14,
        0xfac | 8 << 20 | 9 << 28,
        63 << 13,
        0,
        0,
        0,
    ];
    let resource = opgpu_gcn_spirv::image::Resource::new(&t).unwrap();
    let mut texture = vec![0; resource.surface().bytes as usize];
    let at = resource.surface().levels[0].layout.offset(0, 0, 0) as usize;
    texture[at..at + 4].copy_from_slice(&[255, 0, 255, 255]);
    // 16 VGPRs, 24 SGPRs (the T# is s[8:15]).
    edit_register(&mut dump, reg::SPI_SHADER_PGM_RSRC1_VS, 0x002c0083);
    edit_register(&mut dump, reg::SPI_SHADER_PGM_RSRC2_VS, 16 << 1);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == opgpu_pm4::header::pkt3(opgpu_pm4::opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        // User SGPRs 6..7 (the return pair) and the T# in 8..15.
        let mut user = vec![
            opgpu_pm4::header::pkt3(opgpu_pm4::opcode::SET_SH_REG, 10, false),
            reg::SPI_SHADER_USER_DATA_VS_0 + 6 - 0x2c00,
            0,
            0,
        ];
        user.extend(t);
        words.splice(at..at, user);
    });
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
fn vertex_image_modules_validate() {
    compile_frame(vertex_image_fixture(true));
}

#[test]
#[ignore = "requires Vulkan; a VS image_load after the fetch call gives the vertex-record result, direct and through the export prepass"]
fn vertex_stage_image_load_matches_vertex_colours() {
    for prepass in [false, true] {
        let (reference, _) = synthetic_pixels_with_prepass(vertex_image_fixture(false), prepass);
        let (pixels, stats) = synthetic_pixels_with_prepass(vertex_image_fixture(true), prepass);
        assert_eq!(stats.vertex_prepasses > 0, prepass);
        assert_eq!(pixels, reference, "prepass={prepass}");
        assert!(reference.as_chunks::<4>().0.iter().any(|p| *p == [255, 0, 255, 255]));
    }
}

#[test]
fn image_exec_coverage_review1_aliases_are_refused_and_saveexec_identity_validates() {
    for prefix in [
        vec![
            0x87907e7e, // s_and_b64 s[16:17], exec, exec
            0xbe920a10, // s_wqm_b64 s[18:19], s[16:17]
            0x8afe7e12, // s_andn2_b64 exec, s[18:19], exec
        ],
        vec![
            0xbe90047e, // s_mov_b64 s[16:17], exec
            0xbefe0a7e, // s_wqm_b64 exec, exec
            0x89fe107e, // s_xor_b64 exec, exec, s[16:17]
        ],
        vec![
            0xbe90047e, // s_mov_b64 s[16:17], exec
            0x8afe10c1, // s_andn2_b64 exec, -1, s[16:17]
        ],
    ] {
        let mut tail = prefix;
        tail.extend([
            0xbf880003, // s_cbranch_execz EXIT
            0xbefe0410, // s_mov_b64 exec, s[16:17]
            0xf800180f, 0x07060504, // exp mrt0 v4..v7 done vm
            0xbf810000, // EXIT: s_endpgm
        ]);
        let mut dump = textured_tail(&tail);
        // As in the original op-pm5 regression, preserve partial launch coverage.
        let first = &mut page_mut(&mut dump, 0)[256..260];
        assert_eq!(first, &0xbefe0a7eu32.to_le_bytes());
        first.copy_from_slice(&0xbf800000u32.to_le_bytes());
        assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_exec_coverage");
    }
    // Review 1's safe replacement for AND EXEC,EXEC,-1: same EXEC and SCC,
    // plus a saved EXEC pair. Exercise full admission and SPIR-V validation.
    let mut dump = scc_guarded_export_fixture();
    page_mut(&mut dump, 0)[512..516].copy_from_slice(&0xbe8224c1u32.to_le_bytes());
    compile_frame(dump);
}

#[test]
fn image_exec_coverage_review2_partial_access_refuses_and_conditional_masks_validate() {
    // Guest EXEC=1: NOT gives vcc_hi=-1 and reaches the export. Host
    // EXEC=-1: vcc_hi=0 and SCC1 skips it. Keep launch EXEC in the prologue.
    let mut dump = textured_tail(&[
        0xbeea087e, // s_not_b64 vcc, exec
        0xbe90036b, // s_mov_b32 s16, vcc_hi
        0xbf068010, // s_cmp_eq_u32 s16, 0
        0xbf850002, // s_cbranch_scc1 EXIT
        0xf800180f, 0x07060504, 0xbf810000,
    ]);
    page_mut(&mut dump, 0)[256..260].copy_from_slice(&0xbf800000u32.to_le_bytes());
    assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_exec_coverage");

    // A uniform SCC condition selects either kill-all or launch coverage.
    // Both alternatives must pass admission and native/spill SPIR-V validation.
    for compare in [0xbf068080, 0xbf068180] {
        let mut dump = textured_tail(&[
            compare,    // s_cmp_eq_u32 0, 0 / 0, 1
            0xbf850002, // s_cbranch_scc1 ONES
            0xbe900480, // s_mov_b64 s[16:17], 0
            0xbf820001, // s_branch JOIN
            0xbe9004c1, // ONES: s_mov_b64 s[16:17], -1
            0x87fe107e, // JOIN: s_and_b64 exec, exec, s[16:17]
            0xf800180f, 0x07060504, 0xbf810000,
        ]);
        edit_register(
            &mut dump,
            opgpu_drawstate::regs::reg::SPI_SHADER_PGM_RSRC1_PS,
            0x002c0082,
        );
        compile_frame(dump);
    }
}

#[test]
fn image_exec_coverage_review3_scc_copy_refuses_and_zeroed_half_validates() {
    let mut dump = textured_tail(&[
        0xbeea087e, // s_not_b64 vcc,exec
        0xbe9003fd, // s_mov_b32 s16,scc
        0xbf068010, // s_cmp_eq_u32 s16,0
        0xbf850002, // s_cbranch_scc1 EXIT
        0xf800180f, 0x07060504, 0xbf810000,
    ]);
    // Guest EXEC=1 reaches the export; host EXEC=-1 would skip it.
    page_mut(&mut dump, 0)[256..260].copy_from_slice(&0xbf800000u32.to_le_bytes());
    assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_exec_coverage");

    let mut dump = textured_tail(&[
        0xbe90047e, // s_mov_b64 s[16:17],exec
        0x87128011, // s_and_b32 s18,s17,0
        0xf800180f, 0x07060504, 0xbf810000,
    ]);
    page_mut(&mut dump, 0)[256..260].copy_from_slice(&0xbf800000u32.to_le_bytes());
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::SPI_SHADER_PGM_RSRC1_PS,
        0x002c0082,
    );
    compile_frame(dump);
}

#[test]
fn image_exec_coverage_review4_wide_numeric_reads_refuse() {
    // Review 4's NOT/64-bit vector shift, plus a permitted EXEC save followed
    // by the same numeric consumer. The latter must refuse at the vector read.
    for first in [0xbe90087e, 0xbe90047e] {
        let mut dump = textured_tail(&[
            first,
            0xd2c40004,
            16 | (191 << 9), // v_lshr_b64 v[4:5],s[16:17],63
            0x7e080d04,      // v_cvt_f32_u32 v4,v4
            0xf800180f,
            0x07060504,
            0xbf810000,
        ]);
        page_mut(&mut dump, 0)[256..260].copy_from_slice(&0xbf800000u32.to_le_bytes());
        edit_register(
            &mut dump,
            opgpu_drawstate::regs::reg::SPI_SHADER_PGM_RSRC1_PS,
            0x002c0082,
        );
        assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_exec_coverage");
    }
}

#[test]
fn image_exec_coverage_review4_calls_with_live_caller_masks_refuse() {
    use opgpu_drawstate::regs::reg;
    for first in [0xbeea087e, 0x87907e7e] {
        // Exact reviewer NOT-vcc form and an admitted AND alias: the second
        // must refuse at the call without inspecting the image-free callee.
        let mut dump = textured_tail(&[
            first, 0xbe942102, // s_swappc_b64 s[20:21],s[2:3]
            0xf800180f, 0x07060504, 0xbf810000,
        ]);
        page_mut(&mut dump, 0)[256..260].copy_from_slice(&0xbf800000u32.to_le_bytes());
        let sub = [0xbe9003fd, 0x7e080c10, 0xbe802014]; // SCC -> s16 -> v4; return s[20:21]
        page_mut(&mut dump, 0)[2048..2048 + sub.len() * 4]
            .copy_from_slice(&opgpu_pm4::words::to_bytes(&sub));
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_PS_0 + 2, 0x4800);
        edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_PS_0 + 3, 1);
        edit_register(&mut dump, reg::SPI_SHADER_PGM_RSRC2_PS, 8);
        edit_register(&mut dump, reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0082);
        assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_exec_coverage");
    }
}

#[test]
fn image_exec_coverage_review4_same_half_xor_validates() {
    let mut dump = textured_tail(&[
        0xbe90047e, // s_mov_b64 s[16:17],exec
        0x89121111, // s_xor_b32 s18,s17,s17
        0xbf850002, // s_cbranch_scc1 EXIT (always false)
        0xf800180f, 0x07060504, 0xbf810000,
    ]);
    page_mut(&mut dump, 0)[256..260].copy_from_slice(&0xbf800000u32.to_le_bytes());
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::SPI_SHADER_PGM_RSRC1_PS,
        0x002c0082,
    );
    compile_frame(dump);
}

/// The instancing VS image fixture with `prefix` before its fetch shader's
/// buffer loads and `suffix` before its return.
fn vertex_image_fetch_fixture(prefix: &[u32], suffix: &[u32]) -> opgpu_runtime::dump::Dump {
    let mut dump = vertex_image_fixture(true);
    let fetch: Vec<u32> = prefix
        .iter()
        .chain(&[0xe00c2000, 0x80000400, 0xe00c2010, 0x80000800, 0xbf8c0f70])
        .chain(suffix)
        .chain(&[0xbe802006])
        .copied()
        .collect();
    assert!(fetch.len() <= 32);
    page_mut(&mut dump, 0)[128..128 + fetch.len() * 4]
        .copy_from_slice(&opgpu_pm4::words::to_bytes(&fetch));
    dump
}

/// The callee side of the image-program call contract: a fetch shader that
/// leaves a per-lane mask in scalar state, or reads its own carry, is refused
/// for a VS with images, before any shader translation or device work.
#[test]
fn vertex_image_callee_lane_masks_are_refused() {
    for suffix in [
        &[0x7d840080][..],         // v_cmp_eq_u32 vcc,0,v0
        &[0x4a000080, 0x00020480], // v_add_i32 v0,vcc,0,v0; v_cndmask_b32 v1,0,v2,vcc
    ] {
        assert_refusal_preserves_pixels_and_eop(
            vertex_image_fetch_fixture(&[], suffix),
            "skipped_image_exec_coverage",
        );
    }
}

/// After the fetch call, VCC may hold the fetch shader's carry: a VS that
/// copies it numerically is refused, even though the copy is dead.
#[test]
fn vertex_image_vcc_live_after_the_call_is_refused() {
    let mut dump = vertex_image_fixture(true);
    let page = page_mut(&mut dump, 0);
    let mut vs: Vec<u32> = page[..128]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    assert_eq!(vs[0], 0xbe862104); // s_swappc_b64 s[6:7], s[4:5]
    vs.insert(1, 0xbe90046a); // s_mov_b64 s[16:17], vcc
    vs.truncate(32);
    page[..128].copy_from_slice(&opgpu_pm4::words::to_bytes(&vs));
    assert_refusal_preserves_pixels_and_eop(dump, "skipped_image_exec_coverage");
}

/// GCN2 fetch shaders with a base offset add it with `v_add_i32`, which always
/// writes a VCC carry. Such a fetch shader is admitted, and the VS image read
/// after it gives the vertex-record result.
#[test]
#[ignore = "requires Vulkan; an offset fetch shader (v_add_i32 carry) before a VS image_load, direct and through the export prepass"]
fn vertex_image_with_offset_fetch_matches_vertex_colours() {
    // v_add_i32 v0, vcc, 0, v0 (VOP2) and its VOP3b form with sdst=vcc.
    for prefix in [&[0x4a000080][..], &[0xd24a6a00, 0x20080]] {
        for prepass in [false, true] {
            let (reference, _) =
                synthetic_pixels_with_prepass(vertex_image_fixture(false), prepass);
            let (pixels, stats) =
                synthetic_pixels_with_prepass(vertex_image_fetch_fixture(prefix, &[]), prepass);
            assert_eq!(stats.vertex_prepasses > 0, prepass);
            assert_eq!(pixels, reference, "prepass={prepass} {prefix:x?}");
        }
    }
}

/// S35 exec reads (op-1y2.22, docs/research/s35-exec-reads.md): buffer-only
/// vertex shaders of the LN26 shapes. The fixture's fetch, `s_mov_b32 s8, k`,
/// `body`, then the fixture's position export. Authored LLVM gfx701 words.
fn buffer_exec_vertex(k: u32, body: &[u32]) -> opgpu_runtime::dump::Dump {
    let vs = [
        &[0xe00c2000, 0x80000400, 0xbf8c0f70, 0xbe8803ff, k][..],
        body,
        &[0xf80008cf, 0x07060504, 0xbf810000],
    ]
    .concat();
    let mut dump = with_shaders(Some(&vs), None);
    // 32 SGPRs (s[24:25] is the highest used), 8 VGPRs.
    edit_register(
        &mut dump,
        opgpu_drawstate::regs::reg::SPI_SHADER_PGM_RSRC1_VS,
        0x002c00c1,
    );
    dump
}
const EXEC_UNIFORM_SELECT: [u32; 8] = [
    0xbf078008, // s_cmp_lg_u32 s8, 0
    0x858a807e, // s_cselect_b64 s[10:11], exec, 0
    0xbeea040a, // s_mov_b64 vcc, s[10:11]
    0xbf860001, // s_cbranch_vccz +1
    0x100808f0, // v_mul_f32 v4, 0.5, v4
    0x87ea0a7e, // s_and_b64 vcc, exec, s[10:11]
    0xbf860001, // s_cbranch_vccz +1
    0x100a0af0, // v_mul_f32 v5, 0.5, v5
];
const EXEC_IF_ELSE: [u32; 6] = [
    0x7c080880, // v_cmp_gt_f32 vcc, 0, v4 (vertices 0 and 2)
    0xbeea246a, // s_and_saveexec_b64 vcc, vcc
    0x100a0af0, // v_mul_f32 v5, 0.5, v5
    0x8afe7e6a, // s_andn2_b64 exec, vcc, exec
    0x100808f0, // v_mul_f32 v4, 0.5, v4
    0xbefe046a, // s_mov_b64 exec, vcc
];
/// `threshold`: inline -2.0 (no vertex: the EXECZ branch is taken) or 0.
fn exec_skip_if(threshold: u32) -> [u32; 5] {
    [
        0x7c080800 | threshold, // v_cmp_gt_f32 vcc, threshold, v4
        0xbe8c246a,             // s_and_saveexec_b64 s[12:13], vcc
        0xbf880001,             // s_cbranch_execz +1
        0x100a0af0,             // v_mul_f32 v5, 0.5, v5
        0xbefe040c,             // s_mov_b64 exec, s[12:13]
    ]
}
const EXEC_SAVE_RESTORE: [u32; 6] = [
    0xbe98047e, // s_mov_b64 s[24:25], exec
    0xd00c006a, 0x00010008, // v_cmp_ge_f32_e64 vcc, s8, 0
    0xbf860001, // s_cbranch_vccz +1
    0x100808f0, // v_mul_f32 v4, 0.5, v4
    0xbefe0418, // s_mov_b64 exec, s[24:25]
];
fn buffer_exec_cases() -> Vec<(&'static str, opgpu_runtime::dump::Dump)> {
    vec![
        ("select k=1", buffer_exec_vertex(1, &EXEC_UNIFORM_SELECT)),
        ("select k=0", buffer_exec_vertex(0, &EXEC_UNIFORM_SELECT)),
        ("if/else", buffer_exec_vertex(0, &EXEC_IF_ELSE)),
        ("skip some", buffer_exec_vertex(0, &exec_skip_if(0x80))),
        ("skip none", buffer_exec_vertex(0, &exec_skip_if(0xf5))),
        (
            "save k=1.0",
            buffer_exec_vertex(1f32.to_bits(), &EXEC_SAVE_RESTORE),
        ),
        (
            "save k=-1.0",
            buffer_exec_vertex((-1f32).to_bits(), &EXEC_SAVE_RESTORE),
        ),
    ]
}

/// The exact shapes pass the program gate, compile and validate (native and
/// spill), and gcn::interp with the partial wave (EXEC = 0b111) moves the
/// vertices the way each case intends.
#[test]
fn buffer_exec_vertex_shapes_are_admitted_and_validate() {
    let f = |p: [f32; 2]| [p[0], p[1], 0., 1.].map(f32::to_bits);
    let expected = [
        [f([-0.5, -0.5]), f([0.5, -0.5]), f([-0.5, 0.5])],
        [f([-1., -1.]), f([1., -1.]), f([-1., 1.])],
        [f([-1., -0.5]), f([0.5, -1.]), f([-1., 0.5])],
        [f([-1., -0.5]), f([1., -1.]), f([-1., 0.5])],
        [f([-1., -1.]), f([1., -1.]), f([-1., 1.])],
        [f([-0.5, -1.]), f([0.5, -1.]), f([-0.5, 1.])],
        [f([-1., -1.]), f([1., -1.]), f([-1., 1.])],
    ];
    for ((name, dump), expected) in buffer_exec_cases().into_iter().zip(expected) {
        assert_eq!(
            interpret_vertices(dump.clone(), true),
            expected.to_vec(),
            "{name}"
        );
        compile_frame(dump);
    }
}

/// GPU differential: each shape renders the pixels of the plain fixture
/// whose vertex buffer holds the positions gcn::interp computed for the
/// partial wave and its live-lane masks.
#[test]
#[ignore = "requires headless Vulkan; buffer-only EXEC shapes against gcn::interp"]
fn buffer_exec_vertex_shapes_match_the_interpreter_on_the_gpu() {
    for (name, dump) in buffer_exec_cases() {
        let positions = interpret_vertices(dump.clone(), true);
        let mut reference = fixture::fixture();
        let bytes = opgpu_pm4::words::to_bytes(&positions.concat());
        page_mut(&mut reference, 0)[512..512 + bytes.len()].copy_from_slice(&bytes);
        let expected = execute_synthetic_pixels(reference);
        assert!(expected.as_chunks::<4>().0.contains(&[0, 255, 128, 255]));
        assert_eq!(execute_synthetic_pixels(dump), expected, "{name}");
    }
}

/// Shapes without a proof keep their buffer-only names, preserve pixels and
/// complete the EOP.
#[test]
fn buffer_exec_unproved_vertex_shapes_keep_their_names() {
    for (body, reason) in [
        // !EXEC as a branch condition: zero on the host, the dead lanes on hardware.
        (
            &[0x898ac17e, 0xbf850001, 0x100808f0][..],
            "skipped_graphics_exec_read",
        ),
        // Population count of EXEC.
        (&[0xbe8a107e], "skipped_graphics_exec_read"),
        // ANDN2-saveexec of all ones and restore.
        (&[0xbe8c27c1, 0xbefe040c], "skipped_graphics_exec_saveexec"),
    ] {
        assert_refusal_preserves_pixels_and_eop(buffer_exec_vertex(0, body), reason);
    }
}

/// The call contract of image programs applies to a buffer-only VS that the
/// EXEC proof admits: a fetch shader that leaves a per-lane mask in scalar
/// state refuses it, by its buffer-only name. Without EXEC use the same
/// fetch shader stays admitted.
#[test]
fn buffer_exec_vertex_callee_contract() {
    use opgpu_drawstate::regs::reg;
    let fixture = |save: bool, lane_mask: bool| {
        let mut vs = vec![0xbe862104]; // s_swappc_b64 s[6:7], s[4:5]
        if save {
            vs.extend([0xbe98047e, 0xbefe0418]); // save, restore EXEC
        }
        vs.extend([0xf80008cf, 0x07060504, 0xbf810000]);
        let mut fetch = vec![0xe00c2000, 0x80000400, 0xbf8c0f70];
        if lane_mask {
            fetch.push(0x7d840080); // v_cmp_eq_u32 vcc, 0, v0
        }
        fetch.push(0xbe802006); // s_setpc_b64 s[6:7]
        let mut dump = fixture::fixture_with(
            16384,
            &[
                (reg::SPI_SHADER_PGM_RSRC1_VS, 0x002c00c1),
                (reg::SPI_SHADER_PGM_RSRC2_VS, 12),
                (reg::SPI_SHADER_USER_DATA_VS_0 + 4, 0x4080),
                (reg::SPI_SHADER_USER_DATA_VS_0 + 5, 1),
            ],
        );
        let page = page_mut(&mut dump, 0);
        page[..vs.len() * 4].copy_from_slice(&opgpu_pm4::words::to_bytes(&vs));
        page[128..128 + fetch.len() * 4].copy_from_slice(&opgpu_pm4::words::to_bytes(&fetch));
        dump
    };
    assert_refusal_preserves_pixels_and_eop(fixture(true, true), "skipped_graphics_exec_read");
    compile_frame(fixture(true, false));
    compile_frame(fixture(false, true));
}
