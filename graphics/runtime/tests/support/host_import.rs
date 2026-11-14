// SPDX-License-Identifier: BSD-2-Clause
//! Public authored fixtures only. Run separately from the original 56 gates.
use super::*;
use opgpu_runtime::{
    dump::{self, Dump, Record},
    Backing, Fault,
};
use std::{cell::RefCell, rc::Rc};
#[derive(Clone)]
struct Shared(Rc<RefCell<shared_ram::SharedRam>>, Option<u32>);
impl Backing for Shared {
    fn gpu_publication(&self) -> bool {
        true
    }

    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        self.0.borrow().shared_regions()
    }

    fn check(&self, id: u32, off: u64, len: usize, w: bool) -> Result<(), String> {
        self.0.borrow().check(id, off, len, w)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.0.borrow().read(id, off, out)
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.0.borrow().read_changed(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.0.borrow_mut().write(id, off, bytes)
    }
    fn shared_region(&self, id: u32, off: u64, len: usize) -> Option<opgpu_vulkan::SharedRegion> {
        if self.1 == Some(id) && len < 4096 {
            return None;
        }
        self.0.borrow().shared_region(id, off, len)
    }
    fn write_release(&mut self, spans: &[(u32, u64, usize)], bytes: &[u8]) -> Result<(), String> {
        self.0.borrow_mut().write_release(spans, bytes)
    }
    fn publish(&mut self) -> Result<(), String> {
        self.0.borrow_mut().publish()
    }
}
fn capability() -> bool {
    let gpu = opgpu_vulkan::Vk::new().unwrap();
    let report = gpu
        .host_import_probe()
        .expect("required host import alias probe failed on supported hardware");
    eprintln!("host_import_gate device={:?} {report}", gpu.name);
    report.contains("supported=true")
}
fn regions(dump: &Dump) -> Vec<(u32, u64, Vec<u8>)> {
    dump.records
        .iter()
        .filter_map(|r| {
            if let Record::Page { id, offset, bytes } = r {
                Some((*id, *offset, bytes.clone()))
            } else {
                None
            }
        })
        .collect()
}
fn memory(dump: &Dump) -> Shared {
    Shared(
        Rc::new(RefCell::new(
            shared_ram::SharedRam::new(&regions(dump), 4 * 1024 * 1024 * 1024).unwrap(),
        )),
        None,
    )
}
fn bytes(pages: &Shared, ranges: &[(u32, u64, Vec<u8>)]) -> Vec<Vec<u8>> {
    ranges
        .iter()
        .map(|(id, off, data)| {
            let mut out = vec![0; data.len()];
            pages.read(*id, *off, &mut out).unwrap();
            out
        })
        .collect()
}
struct Observer {
    pages: Shared,
    ranges: Vec<(u32, u64, Vec<u8>)>,
    labels: Vec<Vec<Vec<u8>>>,
    events: Vec<Event>,
}
impl Sink for Observer {
    fn event(&mut self, e: Event) {
        if matches!(e, Event::Label { .. }) {
            self.labels.push(bytes(&self.pages, &self.ranges));
        }
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}
fn selection_report(runtime: &Runtime, label: &str) {
    if let Some(engine) = &runtime.lane.draws {
        eprintln!(
            "host_import_waits label={label:?} wait_origins={}",
            engine.wait_origin_summary()
        );
        eprintln!(
            "host_import_selection label={label:?} stats={:?} shader_imported_bytes={} fallback_reasons={:?}",
            engine.host_import_stats(),
            engine.mirror_stats.imported_bytes,
            engine.host_import_fallbacks()
        );
    }
}
fn run(dump: &Dump, disabled: bool, software: bool) -> (Runtime, Vec<Vec<u8>>, Observer, bool) {
    let mut pages = memory(dump);
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.disable_host_import = disabled;
    if software {
        engine.texture_mode = opgpu_runtime::native_textures::TextureMode::Software;
    }
    runtime.lane.draws = Some(engine);
    let mut observer = Observer {
        pages: pages.clone(),
        ranges: regions(dump),
        labels: Vec::new(),
        events: Vec::new(),
    };
    let mut fault = false;
    for record in &dump.records {
        if let Record::Message(command) = record {
            if dump::execute_message(&mut runtime, &mut pages, command, &mut Time, &mut observer)
                .is_err()
            {
                fault = true;
                break;
            }
        }
    }
    selection_report(&runtime, if disabled { "copy" } else { "import" });
    // This runner issues one SUBMIT. Include standalone transfer and recovery
    // waits; startup qualification resets both counters before guest work.
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert_eq!(engine.attributed_waits(), engine.phase_stats().fence_waits);
    let data = bytes(&pages, &observer.ranges);
    (runtime, data, observer, fault)
}

// Permit the initial writable depth view, then refuse destination import at
// publication. Reads remain importable and CPU writes remain permitted. This
// exercises readback of an already imported D32 result, rather than making its
// initial LOAD silently use the private-copy path.
struct DepthDestinationFallback {
    pages: Shared,
    refuse: bool,
    admitted_bytes: std::cell::Cell<usize>,
}
impl Backing for DepthDestinationFallback {
    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        self.pages.shared_regions()
    }
    fn shared_region(&self, id: u32, off: u64, len: usize) -> Option<opgpu_vulkan::SharedRegion> {
        self.pages.shared_region(id, off, len)
    }
    fn shared_write_region(
        &self,
        id: u32,
        off: u64,
        len: usize,
    ) -> Result<opgpu_vulkan::SharedRegion, &'static str> {
        if self.refuse && id == 4 {
            let admitted = self.admitted_bytes.get();
            if admitted + len > 16384 {
                return Err("test_depth_destination_unavailable");
            }
            self.admitted_bytes.set(admitted + len);
        }
        self.pages.shared_write_region(id, off, len)
    }
    fn check(&self, id: u32, off: u64, len: usize, w: bool) -> Result<(), String> {
        self.pages.check(id, off, len, w)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.pages.read(id, off, out)
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.pages.read_changed(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
        self.pages.write(id, off, data)
    }
    fn write_release(&mut self, spans: &[(u32, u64, usize)], data: &[u8]) -> Result<(), String> {
        self.pages.write_release(spans, data)
    }
    fn publish(&mut self) -> Result<(), String> {
        self.pages.publish()
    }
}

fn run_d32(
    dump: &Dump,
    cpu: bool,
    destination_fallback: bool,
) -> (Runtime, Vec<Vec<u8>>, Observer, Option<Fault>) {
    let shared = memory(dump);
    let mut pages = DepthDestinationFallback {
        pages: shared.clone(),
        refuse: destination_fallback,
        admitted_bytes: Default::default(),
    };
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.cpu_depth_stencil_tiling = cpu;
    runtime.lane.draws = Some(engine);
    let mut observer = Observer {
        pages: shared,
        ranges: regions(dump),
        labels: Vec::new(),
        events: Vec::new(),
    };
    let mut fault = None;
    for record in &dump.records {
        if let Record::Message(command) = record {
            if let Err(e) =
                dump::execute_message(&mut runtime, &mut pages, command, &mut Time, &mut observer)
            {
                fault = Some(e);
                break;
            }
        }
    }
    selection_report(
        &runtime,
        if cpu {
            "D32 CPU tiling"
        } else {
            "D32 imported"
        },
    );
    let data = bytes(&observer.pages, &observer.ranges);
    (runtime, data, observer, fault)
}

#[test]
#[ignore = "requires Vulkan host import; D32-only bytes at labels, unchanged/read-only planes and destination fallback"]
fn gpu_imported_d32_publication_matches_cpu_at_labels() {
    if !capability() {
        return;
    }
    use super::draw_coverage::{assert_depth_fixture_samples, d32_only_fixture};
    for (control, read_only, expected_z) in
        [(0x76, false, 0.5), (0x36, false, 0.25), (0x76, true, 0.25)]
    {
        let mut fixture = d32_only_fixture(control);
        if read_only {
            inject_setup_context(
                &mut fixture,
                &[(
                    opgpu_drawstate::regs::reg::DB_DEPTH_VIEW,
                    opgpu_drawstate::regs::fields::db_depth_view::Z_READ_ONLY.mask(),
                )],
            );
        }
        // Two EOP boundaries exercise the first LOAD/publication and a repeated
        // draw against already published depth. Observers read shared RAM at
        // the label itself, before submit completion can hide ordering bugs.
        edit_fixture_ib(&mut fixture, |words| {
            use opgpu_pm4::{header::pkt3, opcode};
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            let tail = words[at..].to_vec();
            words.extend(tail);
        });
        let (cpu, expected, a, error) = run_d32(&fixture, true, false);
        assert_eq!(error, None);
        assert_eq!(a.labels.len(), 2);
        assert_eq!(
            cpu.lane
                .draws
                .as_ref()
                .unwrap()
                .host_import_stats()
                .attachment_bytes,
            0,
            "CPU D32 control must not import depth"
        );
        for fallback in [false, true] {
            let (runtime, actual, b, error) = run_d32(&fixture, false, fallback);
            assert_eq!(error, None);
            assert_eq!(runtime.last_summary, cpu.last_summary);
            assert_eq!(runtime.last_summary.executed_draws, 2);
            assert_eq!(runtime.last_summary.skipped_draws, 0);
            assert_eq!(b.events, a.events);
            assert_eq!(b.labels.len(), 2);
            assert_eq!(
                b.labels, a.labels,
                "D32 label bytes control={control:x} read_only={read_only} fallback={fallback}"
            );
            assert_eq!(actual, expected, "all backing bytes, including padding");
            for label in &b.labels {
                assert_depth_fixture_samples(&fixture, label, expected_z, None);
            }
            let engine = runtime.lane.draws.as_ref().unwrap();
            let imports = engine.host_import_stats();
            // Colour writes are disabled, so this counter proves D32 imports.
            assert!(
                imports.attachment_bytes >= 16384,
                "D32 LOAD fell back: {imports:?}"
            );
            assert!(engine.surface_stats().depth_detile_bytes > 0);
            assert_eq!(engine.surface_stats().stencil_detile_bytes, 0);
            if read_only {
                assert_eq!(imports.published_bytes, 0);
            } else if fallback {
                assert!(engine
                    .host_import_fallbacks()
                    .contains_key("test_depth_destination_unavailable"));
                assert_eq!(imports.published_bytes, 0);
                if control == 0x76 {
                    assert!(
                        engine.host_stats().target_written_bytes > 0,
                        "imported result did not use CPU destination fallback"
                    );
                }
            } else {
                assert!(
                    imports.published_bytes > 0,
                    "D32 did not publish through import"
                );
            }
        }
    }
}

#[test]
#[ignore = "requires Vulkan host import; distinguishable D32 fault suffix restores separate prefix-only execution"]
fn gpu_imported_d32_fault_suffix_restores_prefix() {
    if !capability() {
        return;
    }
    use super::draw_coverage::{
        assert_depth_fixture_samples, depth_fault_prefix_fixtures, depth_fixture_outputs,
    };
    // After the fault, submit only the existing trailing EOP. No draw can
    // overwrite an incorrectly recovered plane before the label observes it.
    fn recovery_label(dump: &Dump, runtime: &mut Runtime, observer: &mut Observer) {
        let Record::Message(message) = dump.records.last().unwrap() else {
            panic!("submit");
        };
        let (
            _,
            opgpu_vhost::proto::Message::Submit {
                ctx,
                queue,
                packets,
                ..
            },
        ) = opgpu_vhost::proto::Message::parse(message)
            .unwrap()
            .unwrap()
        else {
            panic!("submit");
        };
        let ib = &packets[0];
        let command = dump::submit_message(
            &opgpu_runtime::Submit {
                ctx,
                queue,
                submit_id: 2,
                flip_token: 0,
                flags: 0,
                ibs: vec![opgpu_runtime::Ib {
                    va: ib.va + u64::from(ib.dwords - 6) * 4,
                    dwords: 6,
                    kind: ib.kind,
                }],
            },
            4,
        );
        dump::execute_message(
            runtime,
            &mut observer.pages.clone(),
            &command,
            &mut Time,
            observer,
        )
        .unwrap();
        assert_eq!(observer.labels.len(), 1);
        assert_eq!(runtime.last_summary.executed_draws, 0);
    }
    let [prefix, completed, faulting] = depth_fault_prefix_fixtures(false);
    let (mut cpu, expected, mut a, error) = run_d32(&faulting, true, false);
    assert!(
        matches!(&error, Some(Fault::BadPacket { reason, .. }) if reason.contains("Memory")),
        "expected shader memory fault: {error:?}"
    );
    let cpu_summary = cpu.last_summary;
    assert!(
        matches!(a.events.as_slice(), [Event::Error { .. }]),
        "fault must withhold EOP and submit completion"
    );
    recovery_label(&faulting, &mut cpu, &mut a);
    for fallback in [false, true] {
        let (reference, prefix_bytes, prefix_labels, error) = run_d32(&prefix, false, fallback);
        assert_eq!(error, None);
        assert_eq!(prefix_labels.labels.len(), 1);
        assert_eq!(reference.last_summary.executed_draws, 1);
        assert_depth_fixture_samples(&prefix, &prefix_bytes, 0.5, None);
        let (_, suffix_bytes, _, error) = run_d32(&completed, false, fallback);
        assert_eq!(error, None);
        assert_depth_fixture_samples(&completed, &suffix_bytes, 0.75, None);
        assert_ne!(
            depth_fixture_outputs(&prefix, &prefix_bytes),
            depth_fixture_outputs(&completed, &suffix_bytes)
        );
        let (mut runtime, actual, mut b, error) = run_d32(&faulting, false, fallback);
        assert!(
            matches!(&error, Some(Fault::BadPacket { reason, .. }) if reason.contains("Memory")),
            "expected shader memory fault: {error:?}"
        );
        assert_eq!(runtime.last_summary, cpu_summary);
        assert_eq!(runtime.last_summary.executed_draws, 1);
        assert_eq!(runtime.last_summary.skipped_draws, 0);
        assert_eq!(actual, expected, "CPU/imported GPU D32 recovery");
        assert!(
            matches!(b.events.as_slice(), [Event::Error { .. }]),
            "fault must withhold EOP and submit completion"
        );
        assert_eq!(
            depth_fixture_outputs(&faulting, &actual),
            depth_fixture_outputs(&prefix, &prefix_bytes),
            "speculative Z=.75 survived recovery, fallback={fallback}"
        );
        let engine = runtime.lane.draws.as_ref().unwrap();
        assert_eq!(engine.phase_stats().recovery_waits, 1);
        assert!(
            engine.host_import_stats().attachment_bytes >= 16384,
            "D32 recovery never imported depth"
        );
        if fallback {
            assert!(engine
                .host_import_fallbacks()
                .contains_key("test_depth_destination_unavailable"));
            assert_eq!(engine.host_import_stats().published_bytes, 0);
            assert!(engine.host_stats().target_written_bytes > 0);
        } else {
            assert!(engine.host_import_stats().published_bytes > 0);
        }
        recovery_label(&faulting, &mut runtime, &mut b);
        assert_eq!(b.events, a.events);
        assert_eq!(
            b.labels, a.labels,
            "CPU/imported D32 bytes at recovery label"
        );
        assert_eq!(
            depth_fixture_outputs(&faulting, &b.labels[0]),
            depth_fixture_outputs(&prefix, &prefix_labels.labels[0]),
            "recovery label did not observe the prefix-only output"
        );
    }
}
#[test]
#[ignore = "requires Vulkan host import; differential colour/depth/feedback/VS and exact sampler bits at every label"]
fn private_host_import_differential_public_fixtures() {
    if !capability() {
        return;
    }
    let mut fixtures = vec![
        fixture::fixture(),
        rectangle_fixture(false, false, false, false),
        resident_resize_fixture(),
        resident_feedback_fixture(),
        fragmented_feedback_fixture(),
        resident_texture_feedback_fixture(),
        future_root_in_render_target_fixture(),
    ];
    for cropped in [false, true] {
        for barrier in [false, true] {
            fixtures.push(depth_handoff_fixture(cropped, barrier));
        }
    }
    for colour in [false, true] {
        for control in [0x12, 0x22, 0x76] {
            fixtures.push(setup_depth_fixture(control, colour));
        }
    }
    for components in [2, 3, 4] {
        fixtures.push(typed_vector_fetch_fixture(components, false));
    }
    for count in [2, 3, 4] {
        fixtures.push(unaligned_typed_vector_fixture(count));
    }
    for (index, fixture) in fixtures.iter().enumerate() {
        let (_, expected, a, fault_a) = run(fixture, true, false);
        let (runtime, actual, b, fault_b) = run(fixture, false, false);
        assert_eq!(fault_a, fault_b, "fixture {index}");
        assert_eq!(a.events, b.events, "fixture {index}");
        assert_eq!(a.labels, b.labels, "label visibility fixture {index}");
        assert_eq!(expected, actual, "all backing bytes fixture {index}");
        assert!(
            runtime
                .lane
                .draws
                .as_ref()
                .unwrap()
                .host_import_stats()
                .regions
                > 0,
            "fixture {index} never imported"
        );
        assert!(
            runtime
                .lane
                .draws
                .as_ref()
                .unwrap()
                .mirror_stats
                .imported_bytes
                > 0,
            "fixture {index} never used imported shader pages"
        );
        if index == 0 {
            let stats = runtime.lane.draws.as_ref().unwrap().host_import_stats();
            assert!(
                stats.attachment_bytes > 0 && stats.published_bytes > 0,
                "fixture 0 fell back for attachment transfers: {stats:?}"
            );
        }
        if index == 6 {
            assert!(
                runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .host_import_fallbacks()
                    .contains_key("admitted_root_overlap"),
                "command alias did not exercise guarded publication"
            );
        }
    }
    // Compare the shader's four channels before BGRA quantization, using the
    // existing XOR-to-zero fixture and independent software texture unit.
    for (bits, number) in [(8, 0), (8, 1), (16, 0), (16, 1)] {
        for variant in 0..4 {
            let fixture = hybrid_filter_bit_fixture(bits, number, variant);
            let (_, expected, a, fa) = run(&fixture, true, true);
            let (runtime, actual, b, fb) = run(&fixture, false, false);
            assert_eq!(fa, fb);
            assert!(!fb);
            assert_eq!(
                a.labels, b.labels,
                "sampler bits={bits} number={number} variant={variant}"
            );
            assert_eq!(
                expected, actual,
                "sampler bits={bits} number={number} variant={variant}"
            );
            assert!(
                runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .host_import_stats()
                    .texture_bytes
                    > 0
            );
        }
    }
    eprintln!(
        "host_import differential fixtures={} exact_sampler_profiles=16",
        fixtures.len()
    );
}
#[test]
#[ignore = "requires Vulkan host import; CPU updates before submit and between EOP labels reach shaders"]
fn private_host_import_cpu_writes_and_label_ordering() {
    if !capability() {
        return;
    }
    use opgpu_pm4::{header::pkt3, opcode};
    let mut fixture = rectangle_fixture(false, false, false, false);
    edit_fixture_ib(&mut fixture, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let tail = words[at..].to_vec();
        words.extend(tail);
    });
    let mut pages = memory(&fixture);
    let mut runtime = Runtime::default();
    let mut command = None;
    for record in &fixture.records {
        if let Record::Message(m) = record {
            if matches!(
                opgpu_vhost::proto::Message::parse(m),
                Some(Ok((_, opgpu_vhost::proto::Message::Submit { .. })))
            ) {
                command = Some(m.clone());
            } else {
                dump::execute_message(
                    &mut runtime,
                    &mut pages,
                    m,
                    &mut Time,
                    &mut Output::default(),
                )
                .unwrap();
            }
        }
    }
    struct Labels {
        pages: Shared,
        count: usize,
    }
    impl Sink for Labels {
        fn event(&mut self, e: Event) {
            if matches!(e, Event::Label { .. }) {
                let mut target = vec![0; 16384];
                self.pages.read(2, 0, &mut target).unwrap();
                let expected = if self.count == 0 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 255]
                };
                assert!(
                    target.as_chunks::<4>().0.contains(&expected),
                    "stale input or EOP before publication"
                );
                let green: Vec<_> = [0f32, 1., 0., 1.]
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect();
                for vertex in 0..4 {
                    self.pages.write(0, 528 + vertex * 32, &green).unwrap();
                }
                self.count += 1;
            }
        }
        fn log(&mut self, _: Log) {}
    }
    // Change vertex colour after importable RAM exists, before the first submit.
    let blue: Vec<_> = [0f32, 0., 1., 1.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    for vertex in 0..4 {
        pages.write(0, 528 + vertex * 32, &blue).unwrap();
    }
    runtime.lane.draws = Some(Default::default());
    let mut labels = Labels {
        pages: pages.clone(),
        count: 0,
    };
    dump::execute_message(
        &mut runtime,
        &mut pages,
        &command.unwrap(),
        &mut Time,
        &mut labels,
    )
    .unwrap();
    assert_eq!(labels.count, 2);
    selection_report(&runtime, "label_ordering");
    assert!(
        runtime
            .lane
            .draws
            .as_ref()
            .unwrap()
            .mirror_stats
            .imported_bytes
            > 0
    );
}
#[test]
#[ignore = "requires Vulkan host import; no render stores before flush, and bad speculative suffix publishes only valid prefix"]
fn private_host_import_private_targets_and_fault_prefix() {
    if !capability() {
        return;
    }
    use opgpu_drawstate::{
        regs::reg,
        state::{DrawKind, DrawPacket, PacketState},
    };
    let original = fixture::fixture();
    let fixture = fragmented_fixture(&original);
    let mut pages = memory(&fixture);
    let mut runtime = Runtime::default();
    for record in &fixture.records {
        if let Record::Message(m) = record {
            if !matches!(
                opgpu_vhost::proto::Message::parse(m),
                Some(Ok((_, opgpu_vhost::proto::Message::Submit { .. })))
            ) {
                dump::execute_message(
                    &mut runtime,
                    &mut pages,
                    m,
                    &mut Time,
                    &mut Output::default(),
                )
                .unwrap();
            }
        }
    }
    // Use state from the authored seed submit (state packets precede DRAW).
    let mut seeded = Runtime::default();
    fixture
        .replay(
            &mut seeded,
            &mut PageImages::default(),
            &mut Time,
            &mut Output::default(),
        )
        .unwrap();
    let mut regs = seeded.state(2).unwrap().regs.clone();
    let state = PacketState {
        num_instances: Some(1),
        ..Default::default()
    };
    let draw = DrawPacket {
        kind: DrawKind::Auto,
        count: 3,
        initiator: 2,
        predicate: false,
    };
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.begin_submit();
    engine
        .execute(&runtime.device.mappings, &mut pages, 2, &regs, &state, draw)
        .unwrap();
    let mut target = vec![0; 16384];
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut target)
        .unwrap();
    assert!(
        target.iter().all(|b| *b == 17),
        "target visible before publication point"
    );
    regs.write(reg::SPI_SHADER_USER_DATA_VS_0, [0xdead0000])
        .unwrap();
    engine
        .execute(&runtime.device.mappings, &mut pages, 2, &regs, &state, draw)
        .unwrap();
    let result: Result<(), Fault> = engine.flush(&runtime.device.mappings, &mut pages);
    assert!(result.is_err());
    runtime
        .device
        .mappings
        .read(&pages, 2, fixture::TARGET, &mut target)
        .unwrap();
    assert!(
        target.as_chunks::<4>().0.contains(&[0, 255, 128, 255]),
        "valid prefix lost"
    );
    assert_eq!(engine.phase_stats().recovery_waits, 1);
    assert!(engine.host_import_stats().published_bytes > 0);
    let (_, expected, _, failed) = run(&original, true, false);
    assert!(!failed);
    let target_index = regions(&original).iter().position(|r| r.0 == 2).unwrap();
    assert_eq!(target, expected[target_index]);
}

#[test]
#[ignore = "requires Vulkan host import; unchanged MAPs rebind replaced files and per-region fallback remains exact"]
fn private_host_import_replaced_backing_and_mixed_fallback() {
    if !capability() {
        return;
    }
    use opgpu_drawstate::regs::reg;
    let mut fixture = rectangle_fixture(false, false, false, false);
    // Opaque colours make CPU-before-submit changes an exact output oracle.
    edit_register(&mut fixture, reg::CB_BLEND0_CONTROL, 0);
    let set_colour = |dump: &mut Dump, colour: [f32; 4]| {
        let value: Vec<_> = colour.into_iter().flat_map(f32::to_le_bytes).collect();
        for vertex in 0..4 {
            page_mut(dump, 0)[528 + vertex * 32..544 + vertex * 32].copy_from_slice(&value);
        }
    };
    set_colour(&mut fixture, [0., 0., 1., 1.]);
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut a = memory(&fixture);
    let mut submit = None;
    for record in &fixture.records {
        if let Record::Message(command) = record {
            if matches!(
                opgpu_vhost::proto::Message::parse(command),
                Some(Ok((_, opgpu_vhost::proto::Message::Submit { .. })))
            ) {
                submit = Some(command.clone());
            } else {
                dump::execute_message(
                    &mut runtime,
                    &mut a,
                    command,
                    &mut Time,
                    &mut Output::default(),
                )
                .unwrap();
            }
        }
    }
    let submit = submit.unwrap();
    dump::execute_message(
        &mut runtime,
        &mut a,
        &submit,
        &mut Time,
        &mut Output::default(),
    )
    .unwrap();
    let mut first = vec![0; 16384];
    a.read(2, 0, &mut first).unwrap();
    assert!(first.as_chunks::<4>().0.contains(&[255, 0, 0, 255]));
    let before = runtime
        .lane
        .draws
        .as_ref()
        .unwrap()
        .host_import_stats()
        .regions;
    set_colour(&mut fixture, [0., 1., 0., 1.]);
    let mut b = memory(&fixture);
    dump::execute_message(
        &mut runtime,
        &mut b,
        &submit,
        &mut Time,
        &mut Output::default(),
    )
    .unwrap();
    let mut second = vec![0; 16384];
    b.read(2, 0, &mut second).unwrap();
    assert!(second.as_chunks::<4>().0.contains(&[0, 255, 0, 255]));
    selection_report(&runtime, "replaced_backing");
    assert!(
        runtime
            .lane
            .draws
            .as_ref()
            .unwrap()
            .host_import_stats()
            .regions
            > before,
        "replaced table did not import new owners"
    );
    // The old table remains valid and is never accidentally used as destination.
    let mut old = vec![0; 16384];
    a.read(2, 0, &mut old).unwrap();
    assert_eq!(old, first);
    struct Mixed(Shared);
    impl Backing for Mixed {
        fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
            self.0.shared_regions()
        }
        fn shared_region(
            &self,
            id: u32,
            off: u64,
            len: usize,
        ) -> Option<opgpu_vulkan::SharedRegion> {
            if id == 2 {
                None
            } else {
                self.0.shared_region(id, off, len)
            }
        }
        fn check(&self, id: u32, off: u64, len: usize, w: bool) -> Result<(), String> {
            self.0.check(id, off, len, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, out)
        }
        fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
            self.0.read_changed(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
            self.0.write(id, off, data)
        }
    }
    let mut runtime = Runtime::default();
    runtime.lane.draws = Some(Default::default());
    let mut mixed = Mixed(memory(&fixture));
    for record in &fixture.records {
        if let Record::Message(command) = record {
            dump::execute_message(
                &mut runtime,
                &mut mixed,
                command,
                &mut Time,
                &mut Output::default(),
            )
            .unwrap();
        }
    }
    let mut fallback = vec![0; 16384];
    mixed.read(2, 0, &mut fallback).unwrap();
    assert_eq!(fallback, second);
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert!(engine.mirror_stats.imported_bytes > 0);
    assert_eq!(engine.host_import_stats().published_bytes, 0);
    assert!(engine.host_stats().target_written_bytes > 0);
}

// Recreate the capture's physical shape using only authored bytes. Four virtual
// 4 KiB pages in one guest page map to unrelated physical pages, several owned
// files and both sides of a 256 MiB import-window boundary.
fn fragmented_fixture(input: &Dump) -> Dump {
    use std::collections::BTreeMap;
    let mut translations = BTreeMap::new();
    let mut translate = |id: u32, off: u64| {
        let next = translations.len() as u64;
        *translations
            .entry((id, off & !4095))
            .or_insert_with(|| (80 + (next % 3) as u32, 0x0fff_1000 + next * 0x5000))
    };
    let mut records = Vec::new();
    for record in &input.records {
        match record {
            Record::Page { id, offset, bytes } => {
                let mut used = 0;
                while used < bytes.len() {
                    let off = offset + used as u64;
                    let n = (4096 - (off & 4095) as usize).min(bytes.len() - used);
                    let (id, at) = translate(*id, off);
                    records.push(Record::Page {
                        id,
                        offset: at + (off & 4095),
                        bytes: bytes[used..used + n].to_vec(),
                    });
                    used += n;
                }
            }
            Record::Message(m) if u16::from_le_bytes(m[6..8].try_into().unwrap()) == 0x20 => {
                let u32_at = |at| u32::from_le_bytes(m[at..at + 4].try_into().unwrap());
                let u64_at = |at| u64::from_le_bytes(m[at..at + 8].try_into().unwrap());
                let (ctx, va, size, attr, backing, offset) = (
                    u32_at(16),
                    u64_at(20),
                    u64_at(28),
                    u32_at(36),
                    u32_at(40),
                    u64_at(44),
                );
                let mut used = 0;
                while used < size {
                    let off = offset + used;
                    let n = (4096 - (off & 4095))
                        .min(4096 - ((va + used) & 4095))
                        .min(size - used);
                    let (id, at) = translate(backing, off);
                    records.push(Record::Message(dump::map_message(
                        ctx,
                        &opgpu_runtime::Map {
                            va: va + used,
                            size: n,
                            attr,
                            backing: id,
                            backing_offset: at + (off & 4095),
                        },
                        u32_at(12),
                    )));
                    used += n;
                }
            }
            _ => records.push(record.clone()),
        }
    }
    Dump { records }
}
fn strided_vertex_fixture() -> Dump {
    use opgpu_drawstate::regs::reg;
    let mut d = fixture::fixture();
    // Existing data's base can be reconstructed from the V# registers; keep
    // shader bytes in place and move the three float4 vertices to separate pages.
    let (runtime, _, _) = rectangle_capture_states(&d);
    let state = runtime.state(2).unwrap();
    let base = state.regs.get(reg::SPI_SHADER_USER_DATA_VS_0).unwrap() as u64;
    let high = state.regs.get(reg::SPI_SHADER_USER_DATA_VS_0 + 1).unwrap();
    let address = base | ((high as u64 & 255) << 32);
    let shader_base = address & !16383;
    let old = (address - shader_base) as usize;
    let data = page_mut(&mut d, 0)[old..old + 48].to_vec();
    for vertex in 0..3 {
        let offset = 4080 + vertex * 4096;
        page_mut(&mut d, 0)[offset..offset + 16]
            .copy_from_slice(&data[vertex * 16..vertex * 16 + 16]);
    }
    edit_register(
        &mut d,
        reg::SPI_SHADER_USER_DATA_VS_0,
        (shader_base + 4080) as u32,
    );
    edit_register(
        &mut d,
        reg::SPI_SHADER_USER_DATA_VS_0 + 1,
        ((shader_base >> 32) as u32 & 255) | (4096 << 16),
    );
    d
}
fn large_depth_fixture() -> Dump {
    use opgpu_drawstate::regs::reg;
    let mut d = setup_depth_fixture(0x76, true);
    let colour = 0x3_0000_0000u64;
    let depth = 0x4_0000_0000u64;
    for (reg, value) in [
        (reg::CB_COLOR0_BASE, (colour >> 8) as u32),
        (reg::CB_COLOR0_PITCH, 1920 / 8 - 1),
        (reg::CB_COLOR0_SLICE, 1920 * 1088 / 64 - 1),
        (reg::DB_Z_READ_BASE, (depth >> 8) as u32),
        (reg::DB_Z_WRITE_BASE, (depth >> 8) as u32),
        (reg::DB_DEPTH_SIZE, (1920 / 8 - 1) | ((1088 / 8 - 1) << 11)),
        (reg::DB_DEPTH_SLICE, 1920 * 1088 / 64 - 1),
    ] {
        edit_register(&mut d, reg, value);
    }
    let (_, _, states) = rectangle_capture_states(&d);
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let surface = opgpu_surface::resolve::color_target(&tables, &states[0].targets[0]).unwrap();
    let depth_surface =
        opgpu_surface::resolve::depth_plane(&tables, &states[0].depth.target.unwrap()).unwrap();
    for record in &mut d.records {
        match record {
            Record::Page { id: 2, bytes, .. } => bytes.resize(surface.bytes as usize, 17),
            Record::Page { id: 4, bytes, .. } => {
                *bytes = 0x4000u16
                    .to_le_bytes()
                    .repeat(depth_surface.bytes as usize / 2)
            }
            Record::Message(m) if u16::from_le_bytes(m[6..8].try_into().unwrap()) == 0x20 => {
                let id = u32::from_le_bytes(m[40..44].try_into().unwrap());
                let (base, len) = match id {
                    2 => (colour, surface.bytes),
                    4 => (depth, depth_surface.bytes),
                    _ => continue,
                };
                m[20..28].copy_from_slice(&base.to_le_bytes());
                m[28..36].copy_from_slice(&len.to_le_bytes());
            }
            _ => {}
        }
    }
    d
}
#[test]
fn fragmented_shared_fixture_retains_bytes_permissions_and_aliases() {
    for fixture in [
        fixture::fixture(),
        fragmented_feedback_fixture(),
        large_depth_fixture(),
        strided_vertex_fixture(),
    ] {
        let fragmented = fragmented_fixture(&fixture);
        let mut old = Runtime::default();
        let mut old_pages = PageImages::default();
        let mut new = Runtime::default();
        let mut new_pages = PageImages::default();
        for (d, r, p) in [
            (&fixture, &mut old, &mut old_pages),
            (&fragmented, &mut new, &mut new_pages),
        ] {
            for record in &d.records {
                match record {
                    Record::Page { id, offset, bytes } => {
                        p.insert(*id, *offset, bytes.clone()).unwrap()
                    }
                    Record::Message(m)
                        if !matches!(
                            opgpu_vhost::proto::Message::parse(m),
                            Some(Ok((_, opgpu_vhost::proto::Message::Submit { .. })))
                        ) =>
                    {
                        dump::execute_message(r, p, m, &mut Time, &mut Output::default()).unwrap();
                    }
                    _ => {}
                }
            }
        }
        let mut windows = std::collections::BTreeSet::new();
        let mut ids = std::collections::BTreeSet::new();
        for map in new.device.mappings.entries(2).unwrap().iter() {
            assert!(map.size <= 4096);
            ids.insert(map.backing);
            windows.insert(map.backing_offset / (256 * 1024 * 1024));
            let mut a = vec![0; map.size as usize];
            let mut b = a.clone();
            assert_eq!(
                old.device
                    .mappings
                    .read(&old_pages, 2, map.va, &mut a)
                    .is_ok(),
                new.device
                    .mappings
                    .read(&new_pages, 2, map.va, &mut b)
                    .is_ok()
            );
            assert_eq!(a, b);
            assert_eq!(
                map.attr,
                old.device
                    .mappings
                    .entries(2)
                    .unwrap()
                    .iter()
                    .find(|m| m.va <= map.va && map.va < m.va + m.size)
                    .unwrap()
                    .attr
            );
        }
        assert_eq!(ids.len(), 3);
        assert!(windows.len() > 1);
    }
}
#[test]
#[ignore = "requires Vulkan host import; fragmented 4 KiB MAPs, multiple files/windows, large colour and depth, exact texture bits and label publication"]
fn private_host_import_fragmented_live_shapes() {
    if !capability() {
        return;
    }
    let fixtures = [
        fixture::fixture(),
        resident_resize_fixture(),
        resident_feedback_fixture(),
        fragmented_feedback_fixture(),
        depth_handoff_fixture(false, false),
        depth_handoff_fixture(true, true),
        setup_depth_fixture(0x76, false),
        large_depth_fixture(),
        hybrid_filter_bit_fixture(8, 0, 0),
        hybrid_filter_bit_fixture(16, 0, 2),
        strided_vertex_fixture(),
    ];
    for (index, fixture) in fixtures.iter().enumerate() {
        let fixture = fragmented_fixture(fixture);
        let (_, expected, a, fa) = run(&fixture, true, matches!(index, 8 | 9));
        let (runtime, actual, b, fb) = run(&fixture, false, false);
        assert_eq!(fa, fb, "fragmented fixture {index}");
        assert!(!fb, "fragmented fixture {index} faulted");
        assert_eq!(a.events, b.events, "fragmented fixture {index}");
        assert_eq!(a.labels, b.labels, "fragmented label bytes {index}");
        assert_eq!(expected, actual, "fragmented all guest bytes {index}");
        let engine = runtime.lane.draws.as_ref().unwrap();
        let stats = engine.host_import_stats();
        assert!(
            engine.mirror_stats.imported_bytes > 0,
            "fragmented shader {index}"
        );
        assert!(
            stats.fragmented_views > 0 && stats.attachment_bytes > 0 && stats.published_bytes > 0,
            "fragmented attachment/publication {index}: {stats:?}"
        );
        if index == 0 || index == 7 {
            assert!(
                !engine
                    .host_import_fallbacks()
                    .contains_key("shader_frame_alignment"),
                "fragmented frame rejection {index}"
            );
        }
        if matches!(index, 8 | 9) {
            assert!(
                stats.texture_bytes > 0,
                "fragmented texture {index}: {stats:?}"
            );
        }
    }
    // Two virtual target pages referring to the same physical page require
    // ordered stores: compute invocations cannot race on a scatter destination.
    let mut aliased = fragmented_fixture(&fixture::fixture());
    let first = aliased
        .records
        .iter()
        .find_map(|record| {
            if let Record::Message(m) = record {
                if u16::from_le_bytes(m[6..8].try_into().unwrap()) == 0x20
                    && u64::from_le_bytes(m[20..28].try_into().unwrap()) == fixture::TARGET
                {
                    return Some(m[40..52].to_vec());
                }
            }
            None
        })
        .unwrap();
    for record in &mut aliased.records {
        if let Record::Message(m) = record {
            if u16::from_le_bytes(m[6..8].try_into().unwrap()) == 0x20
                && u64::from_le_bytes(m[20..28].try_into().unwrap()) == fixture::TARGET + 4096
            {
                m[40..52].copy_from_slice(&first);
            }
        }
    }
    let (_, expected, a, fa) = run(&aliased, true, false);
    let (runtime, actual, b, fb) = run(&aliased, false, false);
    assert!(!fa && !fb);
    assert_eq!(a.events, b.events);
    assert_eq!(a.labels, b.labels);
    assert_eq!(expected, actual);
    let engine = runtime.lane.draws.as_ref().unwrap();
    assert!(engine
        .host_import_fallbacks()
        .contains_key("overlapping_publication_fragments"));
    assert_eq!(engine.host_import_stats().published_bytes, 0);
    eprintln!(
        "host_import fragmented_live_shapes={} self_alias_fallback=verified large_extent=1920x1088 physical_granule=4096",
        fixtures.len()
    );
}

#[test]
#[ignore = "requires MoltenVK host import; exact generations reuse images, full overwrites invalidate, untracked sources refresh"]
fn imported_texture_generation_cache() {
    if !capability() {
        return;
    }
    // Author-owned, serialized RAM. Refuse GPU publication through the shared
    // store capability so every write advances the exact PageImages generations.
    struct Tracked {
        shared: Shared,
        versions: PageImages,
        tracked: bool,
    }
    impl Backing for Tracked {
        fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
            self.shared.shared_regions()
        }
        fn shared_region(
            &self,
            id: u32,
            off: u64,
            len: usize,
        ) -> Option<opgpu_vulkan::SharedRegion> {
            self.shared.shared_region(id, off, len)
        }
        fn shared_write_region(
            &self,
            _: u32,
            _: u64,
            _: usize,
        ) -> Result<opgpu_vulkan::SharedRegion, &'static str> {
            Err("test_requires_tracked_publication")
        }
        fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
            if self.tracked {
                self.versions.generation(id, off, len)
            } else {
                Ok(None)
            }
        }
        fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
            self.shared.check(id, off, len, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.shared.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.shared.write(id, off, bytes)?;
            self.versions.write(id, off, bytes)
        }
    }
    use opgpu_pm4::{header::pkt3, opcode};
    let mut fixture = textured_fixture(false, 13);
    edit_fixture_ib(&mut fixture, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        // Two draws retain references to the same unchanged image in one batch.
        let draw = words[at..at + 3].to_vec();
        words.splice(at..at, draw);
    });
    let texture_len = page_mut(&mut fixture.clone(), 3).len();
    for tracked in [true, false] {
        let mut versions = PageImages::default();
        for (id, off, bytes) in regions(&fixture) {
            versions.insert(id, off, bytes).unwrap();
        }
        let mut pages = Tracked {
            shared: memory(&fixture),
            versions,
            tracked,
        };
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(Default::default());
        let mut submit = None;
        for record in &fixture.records {
            if let Record::Message(message) = record {
                if matches!(
                    opgpu_vhost::proto::Message::parse(message),
                    Some(Ok((_, opgpu_vhost::proto::Message::Submit { .. })))
                ) {
                    submit = Some(message.clone());
                } else {
                    dump::execute_message(
                        &mut runtime,
                        &mut pages,
                        message,
                        &mut Time,
                        &mut Output::default(),
                    )
                    .unwrap();
                }
            }
        }
        let submit = submit.unwrap();
        let mut previous_output = Vec::new();
        for frame in 0..4 {
            // Even an equal-byte tracked write changes the imported version.
            // The next frame then changes the rendered colour as well.
            if frame >= 2 {
                let mut texture = vec![0; texture_len];
                pages.read(3, 0, &mut texture).unwrap();
                if frame == 3 {
                    texture.fill(193);
                }
                pages.write(3, 0, &texture).unwrap();
            }
            let before = runtime.lane.draws.as_ref().unwrap().texture_stats();
            let native_before = runtime
                .lane
                .draws
                .as_ref()
                .unwrap()
                .native_texture_stats()
                .clone();
            let summary = dump::execute_message(
                &mut runtime,
                &mut pages,
                &submit,
                &mut Time,
                &mut Output::default(),
            )
            .unwrap()
            .unwrap();
            assert_eq!(summary.faults, 0);
            assert_eq!(summary.skipped_draws, 0);
            let engine = runtime.lane.draws.as_ref().unwrap();
            let after = engine.texture_stats();
            let native = engine.native_texture_stats();
            assert_eq!(after.image_trims - before.image_trims, 1);
            assert!(after.image_idle_retained_bytes <= after.image_idle_budget_bytes);
            assert!(
                engine.host_import_stats().texture_bytes > 0,
                "must exercise imported texture expansion"
            );
            assert_eq!(
                native.checked_bytes, 0,
                "imports must never be byte-compared"
            );
            if tracked {
                assert_eq!(
                    native.imported_tracked_versions - native_before.imported_tracked_versions,
                    u64::from(frame != 1)
                );
                assert!(native.imported_generation_hits > native_before.imported_generation_hits);
                if frame == 1 {
                    assert_eq!(after.images_created, before.images_created);
                    assert_eq!(after.images_updated, before.images_updated);
                    assert_eq!(after.image_hits - before.image_hits, 2);
                    assert_eq!(after.image_full_overwrites, before.image_full_overwrites);
                    assert_eq!(
                        after.descriptor_updates, before.descriptor_updates,
                        "unchanged native image bindings reuse immutable descriptor sets"
                    );
                } else if frame >= 2 {
                    assert_eq!(
                        after.image_full_overwrites - before.image_full_overwrites,
                        1
                    );
                }
            } else {
                assert_eq!(
                    native.imported_untracked_versions - native_before.imported_untracked_versions,
                    2
                );
                if frame > 0 {
                    assert_eq!(after.images_created, before.images_created);
                    assert_eq!(
                        after.image_full_overwrites - before.image_full_overwrites,
                        2
                    );
                    assert_eq!(after.descriptor_updates, before.descriptor_updates,
                        "new untracked pixels must refresh images without rewriting unchanged view/sampler sets");
                }
            }
            let mut output = vec![0; 16384];
            pages.read(2, 0, &mut output).unwrap();
            if frame == 1 {
                assert_eq!(output, previous_output);
            }
            if frame == 3 {
                assert_ne!(output, previous_output);
            }
            previous_output = output;
        }
    }
}

#[path = "interval_differential.rs"]
mod interval_differential;

#[path = "interval_golden.rs"]
mod interval_golden;
#[path = "interval_observables.rs"]
mod interval_observables;

#[path = "interval_regression_fixtures.rs"]
mod interval_regression_fixtures;

#[path = "interval_depth_reuse.rs"]
mod interval_depth_reuse;

#[path = "gpu_copies.rs"]
mod gpu_copies;
