// SPDX-License-Identifier: BSD-2-Clause
//! The same authored corpus on the old production implementation. Install only
//! test support into the supervisor-pinned port/adr019-e1r base using install_interval_golden.py.
use super::*;
use opgpu_pm4::{header::pkt3, opcode};
use opgpu_runtime::draw::GpuMode;
pub(super) fn repeated_acquires() -> Dump {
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
fn cases() -> Vec<(Dump, GpuMode, u64)> {
    let mut cases = Vec::new();
    use super::interval_regression_fixtures as regressions;
    for dump in [
        regressions::colour_cpu_load(),
        regressions::depth_cpu_load(),
        regressions::copied_payload_with_depth(),
        regressions::stencil_only_unmapped_z_write(),
    ] {
        cases.push((dump, GpuMode::Faithful, u64::MAX));
    }
    let mut fixtures = vec![
        repeated_acquires(),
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
    use super::super::draw_coverage::htile_deferred;
    for clear in [false, true] {
        for covered in [false, true] {
            fixtures.push(htile_deferred::two_draws(clear, covered));
        }
    }
    for (_, dump) in htile_deferred::silent_boundaries() {
        fixtures.push(dump);
    }
    for alias in [false, true] {
        fixtures.push(htile_deferred::metadata_copy(alias));
    }
    fixtures.push(htile_deferred::labels_and_submit_end());
    fixtures.push(htile_deferred::depth_texture_read());
    for dump in fixtures {
        cases.push((dump, GpuMode::Faithful, u64::MAX));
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
    cases.push((bad_packet, GpuMode::Faithful, u64::MAX));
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
        cases.push((dump, GpuMode::Faithful, u64::MAX));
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
        for budget in [u64::MAX, 0, 1] {
            cases.push((dump.clone(), GpuMode::Faithful, budget));
        }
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
            cases.push((dump, GpuMode::Faithful, u64::MAX));
        }
    }

    for dump in [
        repeated_acquires(),
        resident_resize_fixture(),
        resident_texture_feedback_fixture(),
    ] {
        cases.push((dump, GpuMode::Resident, u64::MAX));
    }
    cases
}
#[test]
#[ignore = "requires Vulkan host import; portable base-revision golden writer and comparison"]
fn base_revision_observables() {
    if !super::interval_observables::active() {
        eprintln!("set OPGPU_INTERVAL_GOLDEN_WRITE_DIR or OPGPU_INTERVAL_GOLDEN_COMPARE_DIR to enable base-revision oracle");
        return;
    }
    super::interval_observables::verify_writer();
    assert!(capability(), "base oracle requires host import");
    for (dump, mode, budget) in cases() {
        eprintln!(
            "interval_golden_start fixture={} mode={mode:?} max_labels={budget}",
            super::interval_observables::case_id(&dump, mode, budget)
        );
        let mut pages = memory(&dump);
        let mut runtime = Runtime::default();
        let mut engine = opgpu_runtime::draw::DrawEngine::default();
        engine.mode = mode;
        runtime.lane.draws = Some(engine);
        runtime.limits.max_labels = budget;
        let mut observer = Observer {
            pages: pages.clone(),
            ranges: regions(&dump),
            labels: vec![],
            events: vec![],
        };
        let mut fault = None;
        for record in &dump.records {
            if let Record::Message(command) = record {
                assert!(
                    !matches!(
                        opgpu_vhost::proto::Message::parse(command),
                        Some(Ok((_, opgpu_vhost::proto::Message::Flip { .. })))
                    ),
                    "this oracle corpus excludes FLIP"
                );
                if let Err(e) = dump::execute_message(
                    &mut runtime,
                    &mut pages,
                    command,
                    &mut Time,
                    &mut observer,
                ) {
                    fault = Some(e);
                    break;
                }
            }
        }
        let bytes = bytes(&pages, &observer.ranges);
        super::interval_observables::observe(
            &dump, mode, budget, &runtime, &bytes, &observer, &fault,
        );
    }
}

#[test]
fn depth_cpu_load_is_the_q4_golden_input() {
    assert_eq!(
        super::interval_observables::case_id(
            &super::interval_regression_fixtures::depth_cpu_load(),
            GpuMode::Faithful,
            u64::MAX,
        ),
        "50836bb76f622646"
    );
}

#[test]
#[ignore = "requires Vulkan host import; q4 golden D32/S8 input against CPU depth tiling"]
fn gpu_q4_depth_cpu_load_matches_cpu_pixels_labels_and_state() {
    assert!(capability());
    let dump = super::interval_regression_fixtures::depth_cpu_load();
    assert_depth_matches_cpu(&dump);
}

#[test]
fn htile_reuse_is_the_q5_golden_input() {
    let dump = super::super::draw_coverage::htile_deferred::two_draws(false, false);
    assert_eq!(
        super::interval_observables::case_id(&dump, GpuMode::Faithful, u64::MAX),
        "5b3b2127bb6bc71c"
    );
}

#[test]
#[ignore = "requires Vulkan host import; unchanged q5 HTILE input must complete both draws and its label"]
fn gpu_q5_htile_reuse_matches_cpu_pixels_labels_and_state() {
    assert!(capability());
    let dump = super::super::draw_coverage::htile_deferred::two_draws(false, false);
    assert_depth_matches_cpu(&dump);
}

fn assert_depth_matches_cpu(dump: &Dump) {
    let (cpu, expected, a, fault) = run_d32(dump, true, false);
    assert_eq!(fault, None);
    let (gpu, actual, b, fault) = run_d32(dump, false, false);
    assert_eq!(fault, None);
    assert_eq!(gpu.last_summary.executed_draws, 2);
    assert_eq!(gpu.last_summary.skipped_draws, 0);
    assert_eq!(gpu.last_summary, cpu.last_summary);
    assert_eq!(
        format!("{:?}", gpu.state(fixture::CTX)),
        format!("{:?}", cpu.state(fixture::CTX))
    );
    assert_eq!(b.labels.len(), 1);
    assert_eq!(b.labels, a.labels);
    assert_eq!(b.events, a.events);
    assert_eq!(actual, expected);
}
