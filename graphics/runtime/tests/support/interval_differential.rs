// SPDX-License-Identifier: BSD-2-Clause
//! Authored shared-RAM comparisons at actual publication/release boundaries.
use super::*;
use opgpu_pm4::{header::pkt3, opcode};

fn execute_mode(
    dump: &Dump,
    separate: bool,
    mode: opgpu_runtime::draw::GpuMode,
    max_labels: u64,
) -> (Runtime, Vec<Vec<u8>>, Observer, Option<Fault>) {
    execute_mode_policy(dump, separate, mode, max_labels, None)
}
fn execute_mode_policy(
    dump: &Dump,
    separate: bool,
    mode: opgpu_runtime::draw::GpuMode,
    max_labels: u64,
    copied: Option<u32>,
) -> (Runtime, Vec<Vec<u8>>, Observer, Option<Fault>) {
    execute_mode_eager(
        dump,
        separate,
        mode,
        max_labels,
        copied,
        opgpu_vulkan::EagerSubmit::default(),
    )
}
fn execute_mode_eager(
    dump: &Dump,
    separate: bool,
    mode: opgpu_runtime::draw::GpuMode,
    max_labels: u64,
    copied: Option<u32>,
    eager: opgpu_vulkan::EagerSubmit,
) -> (Runtime, Vec<Vec<u8>>, Observer, Option<Fault>) {
    let mut pages = memory(dump);
    pages.1 = copied;
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.mode = mode;
    engine.eager_submit = eager;
    runtime.limits.max_labels = max_labels;
    engine.separate_dependency_intervals = separate;
    runtime.lane.draws = Some(engine);
    let mut observer = Observer {
        pages: pages.clone(),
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
    let output = bytes(&pages, &observer.ranges);
    if !separate {
        super::interval_observables::observe(
            dump, mode, max_labels, &runtime, &output, &observer, &fault,
        );
    }
    (runtime, output, observer, fault)
}
fn compare(dump: &Dump) -> (Runtime, Runtime) {
    compare_policy(dump, None)
}
fn compare_policy(dump: &Dump, copied: Option<u32>) -> (Runtime, Runtime) {
    let (reference, expected, a, expected_fault) = execute_mode_policy(
        dump,
        true,
        opgpu_runtime::draw::GpuMode::Faithful,
        u64::MAX,
        copied,
    );
    let (combined, actual, b, actual_fault) = execute_mode_policy(
        dump,
        false,
        opgpu_runtime::draw::GpuMode::Faithful,
        u64::MAX,
        copied,
    );
    assert_eq!(
        actual_fault, expected_fault,
        "fault identity and packet location"
    );
    assert_eq!(actual, expected, "all bytes, including padding and aliases");
    assert_eq!(b.events, a.events, "ordered labels, completion and errors");
    assert_eq!(
        b.labels, a.labels,
        "bytes when the guest release is delivered"
    );
    assert_eq!(
        combined.last_summary, reference.last_summary,
        "fault-prefix counters"
    );
    assert_eq!(
        format!("{:?}", combined.state(fixture::CTX)),
        format!("{:?}", reference.state(fixture::CTX)),
        "register, packet and CE state"
    );
    for runtime in [&reference, &combined] {
        let engine = runtime.lane.draws.as_ref().unwrap();
        assert_eq!(engine.attributed_waits(), engine.phase_stats().fence_waits);
    }
    (reference, combined)
}
// S2 may find a fence already signalled, but keeps the same join/release
// boundaries. Legacy mode continues to assert the exact S1 wait counts.
fn assert_clean_join_waits(engine: &opgpu_runtime::draw::DrawEngine, legacy: u64) {
    if engine.mode == opgpu_runtime::draw::GpuMode::Resident
        || engine.eager_submit == opgpu_vulkan::EagerSubmit::Off
    {
        assert_eq!(engine.phase_stats().fence_waits, legacy);
    } else {
        assert!(
            engine.phase_stats().fence_waits <= legacy,
            "{}",
            engine.join_origin_summary()
        );
        assert!(engine.phase_stats().queue_submissions >= legacy);
    }
}
fn completion_origins(engine: &opgpu_runtime::draw::DrawEngine) -> String {
    format!(
        "{} {}",
        engine.wait_origin_summary(),
        engine.join_origin_summary()
    )
}
fn repeated_acquires() -> Dump {
    let mut dump = fixture::fixture();
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let acquire = [pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0];
        let mut extra = Vec::new();
        for _ in 0..3 {
            extra.extend(acquire);
            extra.extend_from_slice(&draw);
        }
        words.splice(at + 3..at + 3, extra);
    });
    dump
}
#[test]
fn authored_interval_stream_has_four_draws_three_acquires_and_terminal_eop() {
    let dump = repeated_acquires();
    let (runtime, _, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 4);
    assert_eq!(runtime.last_summary.barriers, 3);
    assert_eq!(runtime.last_summary.labels, 1);
}
#[test]
#[ignore = "requires Vulkan host import; actual multi-interval publication and one terminal completion wait"]
fn imported_acquires_share_terminal_wait_and_preserve_every_release() {
    if !capability() {
        return;
    }
    let (reference, combined) = compare(&repeated_acquires());
    assert_eq!(combined.last_summary.executed_draws, 4);
    assert_eq!(combined.last_summary.skipped_draws, 0);
    assert!(
        reference
            .lane
            .draws
            .as_ref()
            .unwrap()
            .phase_stats()
            .fence_waits
            >= 4
    );
    let engine = combined.lane.draws.as_ref().unwrap();
    assert_clean_join_waits(engine, 1);
    if engine.eager_submit == opgpu_vulkan::EagerSubmit::Off {
        assert_eq!(
            engine.phase_stats().queue_submissions,
            1,
            "legacy intervals must combine"
        );
    }
    assert!(engine.host_import_stats().published_bytes >= 4 * 16384);
}
#[test]
#[ignore = "requires Vulkan host import; colour A/B/A, resized LOADs, independent depth and admitted fallbacks"]
fn imported_attachment_intervals_match_the_separate_path() {
    if !capability() {
        return;
    }
    let mut fixtures = vec![
        resident_resize_fixture(),
        resident_feedback_fixture(),
        fragmented_feedback_fixture(),
    ];
    for cropped in [false, true] {
        for acquire in [false, true] {
            fixtures.push(depth_handoff_fixture(cropped, acquire));
        }
    }
    for control in [0x12, 0x22, 0x76] {
        for colour in [false, true] {
            fixtures.push(setup_depth_fixture(control, colour));
        }
    }
    for dump in fixtures {
        compare(&dump);
    }
}
#[test]
#[ignore = "requires Vulkan host import; valid earlier publication, shader fault ordering, malformed suffix and state prefix"]
fn imported_interval_faults_preserve_committed_boundaries_and_choose_the_earliest_fault() {
    if !capability() {
        return;
    }
    let mut bad_packet = repeated_acquires();
    edit_fixture_ib(&mut bad_packet, |words| {
        // Retain three earlier acquire publications, then fault before EOP.
        let eop = words
            .iter()
            .position(|&w| w == pkt3(opcode::EVENT_WRITE_EOP, 4, false))
            .unwrap();
        words.insert(eop, u32::MAX);
    });
    compare(&bad_packet);
    for stencil in [false, true] {
        let mut dump = super::super::draw_coverage::depth_fault_prefix_fixtures(stencil)[2].clone();
        edit_fixture_ib(&mut dump, |words| {
            let draw = pkt3(opcode::DRAW_INDEX_AUTO, 1, false);
            let first = words.iter().position(|&w| w == draw).unwrap() + 3;
            words.splice(
                first..first,
                [pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0],
            );
            let eop = words
                .iter()
                .position(|&w| w == pkt3(opcode::EVENT_WRITE_EOP, 4, false))
                .unwrap();
            words.insert(eop, u32::MAX);
        });
        let (reference, combined) = compare(&dump);
        assert_eq!(
            combined.last_summary.executed_draws,
            reference.last_summary.executed_draws
        );
    }
}

#[test]
#[ignore = "requires Vulkan host import; intermediate releases, 32/64-bit scalars, timestamps and event exhaustion"]
fn imported_interval_release_widths_and_event_budgets_match() {
    if !capability() {
        return;
    }
    for selector in [1, 2, 4] {
        let mut dump = repeated_acquires();
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::EVENT_WRITE_EOP, 4, false))
                .unwrap();
            words[at + 3] = (words[at + 3] & !(7 << 29)) | (selector << 29);
            if selector == 2 {
                words[at + 5] = 0x1234_5678;
            }
            let eop = words[at..at + 6].to_vec();
            let draw = pkt3(opcode::DRAW_INDEX_AUTO, 1, false);
            let after_second = words
                .iter()
                .enumerate()
                .filter(|(_, w)| **w == draw)
                .nth(1)
                .unwrap()
                .0
                + 3;
            words.splice(after_second..after_second, eop);
        });
        let (_, combined) = compare(&dump);
        assert_eq!(combined.last_summary.labels, 2);
        assert_clean_join_waits(combined.lane.draws.as_ref().unwrap(), 2);
        for budget in [0, 1] {
            let (a, ba, oa, fa) =
                execute_mode(&dump, true, opgpu_runtime::draw::GpuMode::Faithful, budget);
            let (b, bb, ob, fb) =
                execute_mode(&dump, false, opgpu_runtime::draw::GpuMode::Faithful, budget);
            assert_eq!(fa, fb);
            assert!(fb.is_some());
            assert_eq!(ba, bb);
            assert_eq!(oa.events, ob.events);
            assert_eq!(oa.labels, ob.labels);
            assert_eq!(a.last_summary, b.last_summary);
        }
    }
}
#[test]
#[ignore = "requires Vulkan host import; imported D32/S8/HTILE metadata, independent masks and CP consumers"]
fn imported_metadata_intervals_preserve_plane_bytes_and_cpu_consumers() {
    if !capability() {
        return;
    }
    use super::super::draw_coverage::htile_deferred;
    for clear in [false, true] {
        for covered in [false, true] {
            compare(&htile_deferred::two_draws(clear, covered));
        }
    }
    for (_, dump) in htile_deferred::silent_boundaries() {
        compare(&dump);
    }
    for alias in [false, true] {
        compare(&htile_deferred::metadata_copy(alias));
    }
    compare(&htile_deferred::labels_and_submit_end());
    compare(&htile_deferred::depth_texture_read());
}
#[test]
#[ignore = "requires Vulkan host import; native resident dependencies remain GPU ordered and unrelated MIMG draws do not drain"]
fn resident_combined_intervals_match_separate_versions_and_events() {
    if !capability() {
        return;
    }
    use opgpu_runtime::draw::GpuMode;
    for dump in [
        repeated_acquires(),
        resident_resize_fixture(),
        resident_texture_feedback_fixture(),
    ] {
        let (a, ba, oa, fa) = execute_mode(&dump, true, GpuMode::Resident, u64::MAX);
        let (b, bb, ob, fb) = execute_mode(&dump, false, GpuMode::Resident, u64::MAX);
        assert_eq!(fa, fb);
        assert!(fb.is_none());
        assert_eq!(oa.events, ob.events);
        assert_eq!(oa.labels, ob.labels);
        assert_eq!(ba, bb);
        assert_eq!(a.last_summary, b.last_summary);
        let engine = b.lane.draws.as_ref().unwrap();
        assert_eq!(engine.phase_stats().fence_waits, 1);
        assert!(!engine
            .wait_origin_summary()
            .contains("resident_draw_boundary"));
    }
}

#[test]
#[ignore = "requires Vulkan host import; first/middle/last shader faults across committed publication prefixes"]
fn imported_shader_fault_positions_gate_every_later_interval() {
    if !capability() {
        return;
    }
    let acquire = [pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0];
    for stencil in [false, true] {
        for position in 0..3 {
            let mut dump =
                super::super::draw_coverage::depth_fault_prefix_fixtures(stencil)[2].clone();
            edit_fixture_ib(&mut dump, |words| {
                let draws: Vec<_> = words
                    .iter()
                    .enumerate()
                    .filter_map(|(at, &w)| {
                        (w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false)).then_some(at)
                    })
                    .collect();
                assert_eq!(draws.len(), 2);
                let draw = words[draws[0]..draws[0] + 3].to_vec();
                if position == 0 {
                    words.drain(draws[0]..draws[0] + 3);
                    let at = draws[1] - 3 + 3;
                    let mut suffix = acquire.to_vec();
                    // The suffix must succeed on its own. Otherwise an
                    // independent (incorrect) local status gate could hide
                    // missing cumulative predication.
                    suffix.extend([
                        pkt3(opcode::SET_SH_REG, 1, false),
                        opgpu_drawstate::regs::reg::SPI_SHADER_USER_DATA_PS_0 - 0x2c00,
                        0x4200,
                    ]);
                    suffix.extend_from_slice(&draw);
                    words.splice(at..at, suffix);
                } else if position == 1 {
                    let mut suffix = acquire.to_vec();
                    // The suffix must succeed on its own. Otherwise an
                    // independent (incorrect) local status gate could hide
                    // missing cumulative predication.
                    suffix.extend([
                        pkt3(opcode::SET_SH_REG, 1, false),
                        opgpu_drawstate::regs::reg::SPI_SHADER_USER_DATA_PS_0 - 0x2c00,
                        0x4200,
                    ]);
                    suffix.extend_from_slice(&draw);
                    words.splice(draws[1] + 3..draws[1] + 3, suffix);
                    words.splice(draws[0] + 3..draws[0] + 3, acquire);
                } else {
                    let mut extra = acquire.to_vec();
                    extra.extend_from_slice(&draw);
                    extra.extend(acquire);
                    words.splice(draws[0] + 3..draws[0] + 3, extra);
                }
            });
            let states = rectangle_capture_states(&dump).2;
            assert_eq!(
                states
                    .last()
                    .unwrap()
                    .shader(opgpu_drawstate::state::Stage::Ps)
                    .unwrap()
                    .user_data[0],
                if position < 2 { 0x4200 } else { 0xdead0000 }
            );
            let (_, combined) = compare(&dump);
            assert!(
                combined
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .phase_stats()
                    .recovery_waits
                    > 0
            );
        }
    }
}

#[test]
#[ignore = "requires Vulkan host import; acquired colour producer followed by overlapping CPU LOAD with a retained root in its tail"]
fn acquired_colour_cpu_load_completes_the_physical_producer() {
    if !capability() {
        return;
    }
    let dump = super::interval_regression_fixtures::colour_cpu_load();
    let (_, combined) = compare(&dump);
    assert_eq!(
        (
            combined.last_summary.executed_draws,
            combined.last_summary.skipped_draws
        ),
        (2, 0)
    );
    let engine = combined.lane.draws.as_ref().unwrap();
    assert!(engine
        .host_import_fallbacks()
        .contains_key("admitted_root_overlap"));
    assert!(completion_origins(engine).contains("cpu_preparation_read"));
}
#[test]
#[ignore = "requires Vulkan host import; D32/S8 CPU LOAD observes acquired Z before evaluating LESS"]
fn acquired_depth_cpu_load_completes_the_physical_producer() {
    if !capability() {
        return;
    }
    let dump = super::interval_regression_fixtures::depth_cpu_load();
    let (_, combined) = compare_policy(&dump, Some(4));
    assert_eq!(
        (
            combined.last_summary.executed_draws,
            combined.last_summary.skipped_draws
        ),
        (2, 0)
    );
    assert!(
        completion_origins(combined.lane.draws.as_ref().unwrap()).contains("cpu_preparation_read")
    );
}
#[test]
#[ignore = "requires Vulkan host import; copied shader payload completion must rebuild prepared rejecting depth attachment"]
fn copied_payload_completion_rebuilds_depth_before_recording_the_draw() {
    if !capability() {
        return;
    }
    let dump = super::interval_regression_fixtures::copied_payload_with_depth();
    let (_, combined) = compare_policy(&dump, Some(2));
    assert_eq!(
        (
            combined.last_summary.executed_draws,
            combined.last_summary.skipped_draws
        ),
        (2, 0)
    );
    let engine = combined.lane.draws.as_ref().unwrap();
    assert!(
        completion_origins(engine).contains("host_copied_shader_payload"),
        "{}",
        engine.wait_origin_summary()
    );
    if engine.eager_submit == opgpu_vulkan::EagerSubmit::Off {
        assert!(engine.phase_stats().fence_waits >= 2);
    } else {
        assert!(engine.phase_stats().queue_submissions >= 2);
    }
}
#[test]
#[ignore = "requires Vulkan host import; acquired stencil-only output must not require an unmapped unused Z write base"]
fn acquired_stencil_only_output_uses_only_its_own_write_authority() {
    if !capability() {
        return;
    }
    let dump = super::interval_regression_fixtures::stencil_only_unmapped_z_write();
    let (_, combined) = compare(&dump);
    assert_eq!(
        (
            combined.last_summary.executed_draws,
            combined.last_summary.skipped_draws
        ),
        (1, 0)
    );
}

#[test]
fn round1_fallback_fixtures_admit_the_intended_draws_and_one_acquire() {
    use super::interval_regression_fixtures as r;
    for (dump, count) in [
        (r::colour_cpu_load(), 2),
        (r::depth_cpu_load(), 2),
        (r::copied_payload_with_depth(), 2),
        (r::stencil_only_unmapped_z_write(), 1),
    ] {
        let (runtime, _, states) = rectangle_capture_states(&dump);
        assert_eq!(states.len(), count);
        assert_eq!(runtime.last_summary.barriers, 1);
        for (regs, packets, packet) in rectangle_capture_snapshots(&dump).2 {
            assert_eq!(
                opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, packet),
                None
            );
        }
    }
}

fn cancelled_resident_restore_fixture() -> Dump {
    let mut dump = fixture::fixture();
    let mut suffix = dump.clone();
    let other = fixture::TARGET + 65536;
    edit_fixture_ib(&mut suffix, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut extra = vec![];
        for (target, pointer) in [(other, 0xdead0000), (fixture::TARGET, 0x4200)] {
            extra.extend([
                pkt3(opcode::SET_CONTEXT_REG, 1, false),
                opgpu_drawstate::regs::reg::CB_COLOR0_BASE - 0xa000,
                (target >> 8) as u32,
            ]);
            extra.extend([
                pkt3(opcode::SET_SH_REG, 1, false),
                opgpu_drawstate::regs::reg::SPI_SHADER_USER_DATA_VS_0 - 0x2c00,
                pointer,
            ]);
            extra.extend_from_slice(&draw);
            if target == other {
                extra.extend([pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0]);
            }
        }
        words.splice(at..at + 3, extra);
    });
    let second_ib = page_mut(&mut suffix, 1).clone();
    let second_va = 0x1_0090_0000;
    let submit = dump.records.pop().unwrap();
    dump.records.extend([
        Record::Message(dump::map_message(
            fixture::CTX,
            &opgpu_runtime::Map {
                va: other,
                size: 16384,
                attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                backing: 3,
                backing_offset: 0,
            },
            2,
        )),
        Record::Page {
            id: 3,
            offset: 0,
            bytes: vec![17; 16384],
        },
        Record::Message(dump::map_message(
            fixture::CTX,
            &opgpu_runtime::Map {
                va: second_va,
                size: second_ib.len() as u64,
                attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                backing: 9,
                backing_offset: 0,
            },
            2,
        )),
        Record::Page {
            id: 9,
            offset: 0,
            bytes: second_ib,
        },
        submit,
    ]);
    let Record::Message(message) = suffix.records.last().unwrap() else {
        panic!("submit")
    };
    let Some(Ok((_, opgpu_vhost::proto::Message::Submit { packets, .. }))) =
        opgpu_vhost::proto::Message::parse(message)
    else {
        panic!("submit")
    };
    dump.records.push(Record::Message(dump::submit_message(
        &opgpu_runtime::Submit {
            ctx: fixture::CTX,
            queue: 0,
            submit_id: 2,
            flip_token: 0,
            flags: 0,
            ibs: vec![opgpu_runtime::Ib {
                va: second_va,
                dwords: packets[0].dwords,
                kind: 0,
            }],
        },
        4,
    )));
    dump
}

#[test]
fn cancelled_restore_stream_has_committed_a_then_faulting_b_and_restored_a() {
    let dump = cancelled_resident_restore_fixture();
    let (_, _, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 3);
    assert_eq!(
        states
            .iter()
            .map(|d| u64::from(d.targets[0].base) << 8)
            .collect::<Vec<_>>(),
        [fixture::TARGET, fixture::TARGET + 65536, fixture::TARGET]
    );
    assert_eq!(
        states[1]
            .shader(opgpu_drawstate::state::Stage::Vs)
            .unwrap()
            .user_data[0],
        0xdead0000
    );
    assert_eq!(
        states[2]
            .shader(opgpu_drawstate::state::Stage::Vs)
            .unwrap()
            .user_data[0],
        0x4200
    );
}

#[test]
#[ignore = "requires Vulkan host import; cancelled suffix must return its committed native LOAD owner before fault cleanup"]
fn cancelled_resident_suffix_preserves_committed_pixels_and_retires_the_old_allocation() {
    if !capability() {
        return;
    }
    let dump = cancelled_resident_restore_fixture();
    let run = |mode| {
        let mut pages = memory(&dump);
        let mut runtime = Runtime::default();
        let mut engine = opgpu_runtime::draw::DrawEngine::default();
        engine.mode = mode;
        runtime.lane.draws = Some(engine);
        let mut out = Output::default();
        let mut error = None;
        for record in &dump.records {
            if let Record::Message(message) = record {
                if let Err(e) =
                    dump::execute_message(&mut runtime, &mut pages, message, &mut Time, &mut out)
                {
                    error = Some(e);
                    break;
                }
            }
        }
        assert!(error.is_some());
        let engine = runtime.lane.draws.as_mut().unwrap();
        if mode == opgpu_runtime::draw::GpuMode::Resident {
            assert!(
                engine.resident_stats.hits > 0,
                "A must actually leave the store for the cancelled LOAD"
            );
        }
        engine
            .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
            .unwrap();
        assert_eq!(
            engine.resident_stats.bytes, 0,
            "no orphaned committed native allocation"
        );
        let mut colour = vec![0; 16384];
        pages.read(2, 0, &mut colour).unwrap();
        (colour, error, out.events)
    };
    let faithful = run(opgpu_runtime::draw::GpuMode::Faithful);
    let resident = run(opgpu_runtime::draw::GpuMode::Resident);
    assert!(faithful.0.chunks_exact(4).any(|p| p != [17; 4]));
    assert_eq!(resident, faithful);
}

#[test]
fn copied_payload_fixture_has_a_colour_producer_and_a_physical_payload_alias() {
    let dump = super::interval_regression_fixtures::copied_payload_with_depth();
    let (runtime, _, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 2);
    assert_eq!(
        states[0].targets.len(),
        1,
        "the original depth-only fixture masks CB"
    );
    assert_ne!(states[0].targets[0].write_mask, 0);
    let shader = states[1].shader(opgpu_drawstate::state::Stage::Ps).unwrap();
    let payload = u64::from(shader.user_data[0]) | (u64::from(shader.user_data[1]) << 32);
    assert_eq!(
        runtime
            .device
            .mappings
            .read_segments(fixture::CTX, payload, 4)
            .unwrap(),
        runtime
            .device
            .mappings
            .read_segments(fixture::CTX, fixture::TARGET, 4)
            .unwrap()
    );
}

#[test]
#[ignore = "requires Vulkan host import; independent D32/S8 LOADs must capture ordered baselines without CPU snapshots"]
fn acquired_imported_depth_planes_share_the_terminal_wait() {
    if !capability() {
        return;
    }
    let mut dump = super::super::draw_coverage::depth_fault_prefix_fixtures(true)[1].clone();
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        words.splice(
            at..at,
            [pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0],
        );
    });
    let (_, combined) = compare(&dump);
    assert_eq!(combined.last_summary.executed_draws, 2);
    assert_eq!(combined.last_summary.skipped_draws, 0);
    let engine = combined.lane.draws.as_ref().unwrap();
    assert_clean_join_waits(engine, 1);
    assert!(!engine
        .wait_origin_summary()
        .contains("cpu_preparation_read"));
    use opgpu_runtime::draw::GpuMode;
    let (reference, expected, a, fa) = execute_mode(&dump, true, GpuMode::Resident, u64::MAX);
    let (combined, actual, b, fb) = execute_mode(&dump, false, GpuMode::Resident, u64::MAX);
    assert_eq!(fa, fb);
    assert!(fb.is_none());
    assert_eq!(actual, expected);
    assert_eq!(a.labels, b.labels);
    assert_eq!(a.events, b.events);
    assert_eq!(reference.last_summary, combined.last_summary);
    let engine = combined.lane.draws.as_ref().unwrap();
    assert_clean_join_waits(engine, 1);
}

fn unrelated_resident_texture_fixture() -> Dump {
    let mut dump = resident_texture_feedback_fixture();
    let mut atlas = textured_fixture(false, 13);
    let descriptor = page_mut(&mut atlas, 0)[3072..3104].to_vec();
    page_mut(&mut dump, 0)[3072..3104].copy_from_slice(&descriptor);
    dump
}

#[test]
fn resident_atlas_fixture_resolves_a_texture_disjoint_from_the_pending_attachment() {
    let dump = unrelated_resident_texture_fixture();
    let (runtime, pages, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 2);
    let shader = states[1].shader(opgpu_drawstate::state::Stage::Ps).unwrap();
    let program = opgpu_runtime::draw::read_program(
        &runtime.device.mappings,
        &pages,
        fixture::CTX,
        shader.addr,
    )
    .unwrap();
    let bindings = opgpu_runtime::textures::discover(
        &runtime.device.mappings,
        &pages,
        fixture::CTX,
        shader,
        &program,
        &[(fixture::TARGET, fixture::TARGET + 16384)],
    )
    .unwrap();
    assert!(!bindings.is_empty());
    for resource in bindings.values().flat_map(|b| &b.resources) {
        let range = resource.surface().range();
        let texture = runtime
            .device
            .mappings
            .read_segments(
                fixture::CTX,
                range.start,
                (range.end - range.start) as usize,
            )
            .unwrap();
        assert!(texture.iter().all(|&(id, _, _)| id != 2));
    }
}

#[test]
#[ignore = "requires Vulkan host import; MIMG descriptors for an unrelated atlas must not complete the pending resident draw"]
fn unrelated_resident_texture_is_planned_before_deciding_completion() {
    if !capability() {
        return;
    }
    use opgpu_runtime::draw::GpuMode;
    let dump = unrelated_resident_texture_fixture();
    let (reference, expected, a, fa) = execute_mode(&dump, true, GpuMode::Resident, u64::MAX);
    let (combined, actual, b, fb) = execute_mode(&dump, false, GpuMode::Resident, u64::MAX);
    assert_eq!(fa, fb);
    assert!(fb.is_none());
    assert_eq!(actual, expected);
    assert_eq!(b.labels, a.labels);
    assert_eq!(b.events, a.events);
    assert_eq!(combined.last_summary, reference.last_summary);
    assert_eq!(combined.last_summary.executed_draws, 2);
    let engine = combined.lane.draws.as_ref().unwrap();
    assert_clean_join_waits(engine, 1);
    assert!(!engine
        .wait_origin_summary()
        .contains("resident_draw_boundary"));
}

#[test]
fn resident_fault_prefix_has_two_valid_versions_then_a_memory_fault_draw() {
    use opgpu_drawstate::state::Stage;
    for stencil in [false, true] {
        let dump = super::interval_regression_fixtures::resident_fault_prefix(stencil);
        let states = rectangle_capture_states(&dump).2;
        assert_eq!(states.len(), 3);
        assert_eq!(states[0].targets[0].write_mask, 15);
        assert_eq!(states[0].targets[0].blend, 0x40000101);
        assert_eq!(
            states[1].shader(Stage::Ps).unwrap().addr,
            states[0].shader(Stage::Ps).unwrap().addr
        );
        assert_eq!(
            states[2].shader(Stage::Ps).unwrap().user_data[0],
            0xdead0000
        );
    }
}
#[test]
#[ignore = "requires Vulkan host import; newest resident colour/Z/S version before a fault must survive"]
fn resident_fault_prefix_publishes_the_newest_committed_attachment_version() {
    assert!(capability());
    for stencil in [false, true] {
        let dump = super::interval_regression_fixtures::resident_fault_prefix(stencil);
        let (reference, expected, a, fa) = execute_mode(
            &dump,
            true,
            opgpu_runtime::draw::GpuMode::Resident,
            u64::MAX,
        );
        let (combined, actual, b, fb) = execute_mode(
            &dump,
            false,
            opgpu_runtime::draw::GpuMode::Resident,
            u64::MAX,
        );
        assert!(matches!(&fb, Some(Fault::BadPacket { reason, .. }) if reason.contains("Memory")));
        assert_eq!(fb, fa);
        assert_eq!(
            actual, expected,
            "newest valid colour, depth, stencil, padding"
        );
        assert_eq!(b.events, a.events);
        assert_eq!(b.labels, a.labels);
        assert_eq!(combined.last_summary, reference.last_summary);
        assert_eq!(combined.last_summary.executed_draws, 2);
        assert_eq!(
            format!("{:?}", combined.state(fixture::CTX)),
            format!("{:?}", reference.state(fixture::CTX))
        );
        assert_eq!(
            combined.lane.draws.as_ref().unwrap().resident_stats.bytes,
            0
        );
    }
}

fn retained_depth_fault_prefix() -> Dump {
    let mut dump = super::interval_regression_fixtures::resident_fault_prefix(true);
    let mut prefix = dump.clone();
    edit_fixture_ib(&mut prefix, |words| {
        let first = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let eop = words
            .iter()
            .position(|&w| w == pkt3(opcode::EVENT_WRITE_EOP, 4, false))
            .unwrap();
        words.drain(first + 3..eop);
    });
    let prefix_ib = page_mut(&mut prefix, 1).clone();
    let Record::Message(submit) = dump.records.pop().unwrap() else {
        panic!("submit")
    };
    let prefix_va = 0x1_0090_0000;
    dump.records.extend([
        Record::Message(dump::map_message(
            fixture::CTX,
            &opgpu_runtime::Map {
                va: prefix_va,
                size: prefix_ib.len() as u64,
                attr: opgpu_runtime::GPU_READ,
                backing: 9,
                backing_offset: 0,
            },
            2,
        )),
        Record::Page {
            id: 9,
            offset: 0,
            bytes: prefix_ib,
        },
        Record::Message(dump::submit_message(
            &opgpu_runtime::Submit {
                ctx: fixture::CTX,
                queue: 0,
                submit_id: 0,
                flip_token: 0,
                flags: 0,
                ibs: vec![opgpu_runtime::Ib {
                    va: prefix_va,
                    dwords: {
                        let Record::Message(m) = prefix.records.last().unwrap() else {
                            panic!("submit")
                        };
                        let Some(Ok((_, opgpu_vhost::proto::Message::Submit { packets, .. }))) =
                            opgpu_vhost::proto::Message::parse(m)
                        else {
                            panic!("submit")
                        };
                        packets[0].dwords
                    },
                    kind: 0,
                }],
            },
            3,
        )),
        Record::Message(submit),
    ]);
    dump
}

#[test]
fn retained_depth_fault_stream_has_an_earlier_submit_and_two_valid_replacements() {
    let dump = retained_depth_fault_prefix();
    let (_, _, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 4);
    assert_eq!(states[0].depth.target, states[1].depth.target);
    assert_eq!(states[1].depth.target, states[2].depth.target);
    assert_eq!(
        dump.records
            .iter()
            .filter(|r| matches!(r, Record::Message(m) if m[6..8] == 0x30u16.to_le_bytes()))
            .count(),
        2
    );
}

#[test]
#[ignore = "requires Vulkan host import; superseded retained depth input must retire after a fault"]
fn resident_fault_prefix_retires_depth_retained_by_an_earlier_submit() {
    assert!(capability());
    let dump = retained_depth_fault_prefix();
    let mut pages = memory(&dump);
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.mode = opgpu_runtime::draw::GpuMode::Resident;
    runtime.lane.draws = Some(engine);
    let mut observer = Output::default();
    let mut submits = 0;
    let mut fault = None;
    for record in &dump.records {
        if let Record::Message(message) = record {
            let result =
                dump::execute_message(&mut runtime, &mut pages, message, &mut Time, &mut observer);
            if message[6..8] == 0x30u16.to_le_bytes() {
                submits += 1;
                if submits == 1 {
                    result.unwrap();
                    let engine = runtime.lane.draws.as_ref().unwrap();
                    assert_eq!(runtime.last_summary.executed_draws, 1);
                    assert!(engine.resident_stats.bytes > 0, "retain D0 across submits");
                    assert_eq!(engine.resident_stats.versions, 2, "native colour and depth");
                    continue;
                }
            }
            if let Err(e) = result {
                fault = Some(e);
                break;
            }
        }
    }
    assert_eq!(submits, 2);
    assert!(matches!(&fault, Some(Fault::BadPacket { reason, .. }) if reason.contains("Memory")));
    assert_eq!(runtime.last_summary.executed_draws, 2);
    let engine = runtime.lane.draws.as_mut().unwrap();
    assert!(
        engine.resident_stats.hits >= 2,
        "reuse retained colour and D0"
    );
    engine
        .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
        .unwrap();
    assert_eq!(
        engine.resident_stats.bytes, 0,
        "all committed inputs and speculative outputs must be retired"
    );
    // Verify the newest valid Z/S values as well as retiring the old storage.
    super::super::draw_coverage::assert_depth_fixture_samples(
        &dump,
        &bytes(&pages, &regions(&dump)),
        0.25,
        Some(63),
    );
}

#[test]
#[ignore = "requires Vulkan host import; S2 policy arms preserve every byte, release, fault and register state"]
fn eager_arms_match_publication_fault_alias_metadata_and_preparation_observables() {
    if !capability() {
        return;
    }
    use super::super::draw_coverage::htile_deferred;
    use opgpu_runtime::draw::GpuMode;
    use opgpu_vulkan::EagerSubmit;
    let fixtures = [
        (repeated_acquires(), None),
        (
            super::interval_regression_fixtures::copied_payload_with_depth(),
            Some(2),
        ),
        (htile_deferred::metadata_copy(true), None),
        (htile_deferred::two_draws(false, true), None),
        (
            super::interval_regression_fixtures::resident_fault_prefix(true),
            None,
        ),
    ];
    for (case, (dump, copied)) in fixtures.into_iter().enumerate() {
        let (reference, bytes, events, fault) = execute_mode_eager(
            &dump,
            false,
            GpuMode::Faithful,
            u64::MAX,
            copied,
            EagerSubmit::Off,
        );
        for policy in [EagerSubmit::Idle, EagerSubmit::Bounded, EagerSubmit::All] {
            let (actual, output, observed, error) =
                execute_mode_eager(&dump, false, GpuMode::Faithful, u64::MAX, copied, policy);
            assert_eq!(error, fault, "{policy:?}: fault and committed prefix");
            assert_eq!(output, bytes, "{policy:?}: backing bytes");
            assert_eq!(observed.labels, events.labels, "{policy:?}: release bytes");
            assert_eq!(observed.events, events.events, "{policy:?}: event order");
            assert_eq!(actual.last_summary, reference.last_summary);
            assert_eq!(
                format!("{:?}", actual.state(fixture::CTX)),
                format!("{:?}", reference.state(fixture::CTX))
            );
            let engine = actual.lane.draws.as_ref().unwrap();
            assert_eq!(engine.attributed_waits(), engine.phase_stats().fence_waits);
            assert!(engine.phase_stats().queue_submissions != 0);
            if case == 0 {
                assert!(
                    engine
                        .join_origin_summary()
                        .split("prefix[0..")
                        .skip(1)
                        .any(|entry| !entry.starts_with("0]")),
                    "the acquire fixture must exercise an eager submitted prefix"
                );
            }
        }
    }
}
