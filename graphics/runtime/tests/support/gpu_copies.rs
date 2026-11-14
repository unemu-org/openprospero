// SPDX-License-Identifier: BSD-2-Clause
//! FAITHFUL copy elimination versus the original ping-pong production path.
use super::*;
use opgpu_drawstate::regs::reg;
use opgpu_pm4::{header::pkt3, opcode};
use opgpu_runtime::draw::{DrawEngine, GpuMode};

fn repeated(draws: usize, blend: u32, mask: u32) -> Dump {
    let mut dump = fixture::fixture();
    // Nonzero, nonuniform baseline: coverage and masked components must survive.
    for (i, v) in page_mut(&mut dump, 2).iter_mut().enumerate() {
        *v = (i.wrapping_mul(37) % 251) as u8;
    }
    edit_register(&mut dump, reg::CB_TARGET_MASK, mask);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut replacement = vec![
            pkt3(opcode::SET_CONTEXT_REG, 1, false),
            reg::CB_BLEND0_CONTROL - 0xa000,
            blend,
        ];
        replacement.extend(draw.repeat(draws));
        words.splice(at..at + 3, replacement);
    });
    dump
}

fn grouped_prepasses() -> Dump {
    // Unlike the constant-colour fixture, this shader has interpolated inputs
    // and is eligible for the forced vertex export prepass.
    let mut dump = rectangle_fixture(false, false, false, false);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        words.splice(at..at + 3, draw.repeat(2));
    });
    dump
}

fn execute(
    dump: &Dump,
    reference: bool,
    cpu: bool,
    immediate: bool,
) -> (Runtime, Vec<Vec<u8>>, Observer, Option<Fault>) {
    let mut pages = memory(dump);
    let mut runtime = Runtime::default();
    let mut engine = DrawEngine::default();
    engine.mode = GpuMode::Faithful;
    engine.attachment_copy_reference = reference;
    engine.disable_host_import = cpu;
    engine.cpu_tiling = cpu;
    engine.cpu_depth_stencil_tiling = cpu;
    engine.immediate_htile = immediate;
    runtime.lane.draws = Some(engine);
    let mut observer = Observer {
        pages: pages.clone(),
        ranges: regions(dump),
        labels: vec![],
        events: vec![],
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
    (runtime, output, observer, fault)
}

fn compare(dump: &Dump, cpu: bool, immediate: bool) -> (Runtime, Runtime) {
    let (reference, expected, a, fa) = execute(dump, true, cpu, immediate);
    let (optimized, actual, b, fb) = execute(dump, false, cpu, immediate);
    assert_eq!(fb, fa, "fault identity and packet position");
    assert_eq!(actual, expected, "every backing byte, padding and aliases");
    assert_eq!(b.labels, a.labels, "all bytes at each label");
    assert_eq!(
        b.events, a.events,
        "labels, interrupts and completion order"
    );
    assert_eq!(optimized.last_summary, reference.last_summary);
    assert_eq!(
        format!("{:?}", optimized.state(fixture::CTX)),
        format!("{:?}", reference.state(fixture::CTX))
    );
    let a = reference.lane.draws.as_ref().unwrap();
    let b = optimized.lane.draws.as_ref().unwrap();
    assert_eq!(b.target_loads, a.target_loads);
    assert_eq!(b.target_readbacks, a.target_readbacks);
    assert_eq!(b.phase_stats().render_passes, a.phase_stats().render_passes);
    assert_eq!(
        b.phase_stats().attachment_copies,
        0,
        "every runtime deferred interval must carry a replayable LOAD"
    );
    (reference, optimized)
}

#[test]
fn authored_copy_cases_have_the_requested_odd_even_counts_and_blend_state() {
    for draws in 1..=5 {
        for blend in [0, 0x40000108, 0x40000504, 0x65010504] {
            for mask in [15, 5] {
                let (_, _, states) = rectangle_capture_states(&repeated(draws, blend, mask));
                assert_eq!(states.len(), draws);
                assert!(states
                    .iter()
                    .all(|s| s.targets[0].blend == blend
                        && u32::from(s.targets[0].write_mask) == mask));
            }
        }
    }
    let (_, _, states) = rectangle_capture_states(&grouped_prepasses());
    assert_eq!(states.len(), 2);
    assert!(states.iter().all(|s| s.io.ps_inputs() != 0));
}

#[test]
#[ignore = "requires Vulkan; old/new FAITHFUL bytes and releases, partial coverage, masks, destination blends, odd/even pass parity and both LOAD paths"]
fn gpu_in_place_colour_matches_ping_pong() {
    assert!(
        std::env::var_os("OPGPU_ATTACHMENT_COPY_REFERENCE").is_none(),
        "the reference environment switch would disable the cut in both arms"
    );
    assert!(capability());
    for cpu in [false, true] {
        for draws in 1..=5 {
            for blend in [0, 0x40000108, 0x40000504, 0x65010504] {
                for mask in [15, 5] {
                    let dump = repeated(draws, blend, mask);
                    let (reference, optimized) = compare(&dump, cpu, false);
                    assert_eq!(optimized.last_summary.executed_draws, draws as u64);
                    assert_eq!(optimized.last_summary.skipped_draws, 0);
                    if draws % 2 == 1 {
                        assert!(
                            reference
                                .lane
                                .draws
                                .as_ref()
                                .unwrap()
                                .phase_stats()
                                .attachment_copies
                                > 0,
                            "oracle must take the old copy"
                        );
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires Vulkan; LOAD replay after first/middle/last faults, depth/stencil/HTILE, texture feedback, resize, CPU changes and eager intervals"]
fn gpu_in_place_recovery_and_boundaries_match_ping_pong() {
    assert!(std::env::var_os("OPGPU_ATTACHMENT_COPY_REFERENCE").is_none());
    assert!(capability());
    let mut cases = vec![
        interval_golden::repeated_acquires(),
        resident_resize_fixture(),
        resident_feedback_fixture(),
        fragmented_feedback_fixture(),
        interval_regression_fixtures::colour_cpu_load(),
        interval_regression_fixtures::depth_cpu_load(),
        interval_regression_fixtures::copied_payload_with_depth(),
        interval_regression_fixtures::stencil_only_unmapped_z_write(),
    ];
    for stencil in [false, true] {
        cases.extend(super::super::draw_coverage::depth_fault_prefix_fixtures(
            stencil,
        ));
    }
    // Three adjacent draws, then GPU faults in each possible prefix position.
    for bad in 0..3 {
        let mut dump = repeated(3, 0x40000108, 5);
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .enumerate()
                .filter(|(_, w)| **w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .nth(bad)
                .unwrap()
                .0;
            words.splice(
                at..at,
                [
                    pkt3(opcode::SET_SH_REG, 1, false),
                    reg::SPI_SHADER_USER_DATA_VS_0 - 0x2c00,
                    0xdead0000,
                ],
            );
        });
        cases.push(dump);
    }
    use super::super::draw_coverage::htile_deferred;
    for clear in [false, true] {
        for covered in [false, true] {
            cases.push(htile_deferred::two_draws(clear, covered));
        }
    }
    cases.extend(
        htile_deferred::silent_boundaries()
            .into_iter()
            .map(|(_, d)| d),
    );
    for dump in cases {
        for cpu in [false, true] {
            compare(&dump, cpu, false);
        }
    }
    // The immediate speculative path is deliberately retained.
    let dump = htile_deferred::two_draws(true, true);
    let (a, b) = compare(&dump, false, true);
    assert!(a.lane.draws.as_ref().unwrap().immediate_draws > 0);
    assert_eq!(
        b.lane.draws.as_ref().unwrap().immediate_draws,
        a.lane.draws.as_ref().unwrap().immediate_draws
    );
}

#[test]
#[ignore = "requires Vulkan timestamps; real operation query results, opt-in off arm, and zero-draw fault-prefix replay"]
fn gpu_copy_timestamps_are_opt_in_and_cover_recovery() {
    const CHILD: &str = "OPGPU_COPY_TIMESTAMPS_CHILD";
    const NAME: &str = "host_import::gpu_copies::gpu_copy_timestamps_are_opt_in_and_cover_recovery";
    if std::env::var_os(CHILD).is_some() {
        assert!(capability());
        let dump = repeated(1, 0x40000108, 5);
        let (a, b) = compare(&dump, false, false);
        let timed = std::env::var_os("OPGPU_GPU_TIMESTAMPS").is_some();
        for runtime in [&a, &b] {
            assert_eq!(
                runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .phase_stats()
                    .gpu_batch_ns
                    > 0,
                timed
            );
        }
        // Isolate one real group so command attribution cannot pass by merely
        // seeing two unrelated single-draw batches with prepasses.
        eprintln!("gpu_copy_grouped_prepasses_begin");
        let mut engine = DrawEngine::default();
        engine.force_vertex_prepass = true;
        let (_, engine) = hybrid_run_pixels(grouped_prepasses(), engine);
        assert_eq!(engine.executed, 2);
        assert_eq!(engine.phase_stats().vertex_prepasses, 2);
        assert_eq!(engine.phase_stats().render_passes, 1);
        eprintln!("gpu_copy_grouped_prepasses_end");
        let mut bad = dump;
        edit_register(&mut bad, reg::SPI_SHADER_USER_DATA_VS_0, 0xdead0000);
        let (a, b) = compare(&bad, false, false);
        for runtime in [&a, &b] {
            assert!(
                runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .phase_stats()
                    .recovery_waits
                    > 0,
                "must exercise a real GPU failure and empty-prefix replay"
            );
        }
        return;
    }
    for enabled in [false, true] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                NAME,
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .env_remove("OPGPU_ATTACHMENT_COPY_REFERENCE")
            .env_remove("OPGPU_GPU_TIMESTAMPS");
        if enabled {
            command.env("OPGPU_GPU_TIMESTAMPS", "1");
        }
        let output = command.output().unwrap();
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{log}");
        assert_eq!(log.contains("phase=gpu_surface"), enabled, "{log}");
        assert_eq!(log.contains("phase=gpu_operation_plan"), enabled, "{log}");
        assert_eq!(log.contains("phase=gpu_batch"), enabled, "{log}");
        if enabled {
            for kind in [
                "target_load_detile",
                "buffer_clear",
                "attachment_copy",
                "draw_barriers",
                "vertex_prepass",
                "render_pass",
                "status_capture",
                "target_readback",
                "publication",
                "host_barrier",
            ] {
                assert!(
                    log.contains(&format!("operation={kind} ")),
                    "missing {kind}: {log}"
                );
            }
            assert!(log.contains("recovery=true draws=0"), "{log}");
            assert!(log.contains("scope=detail"), "{log}");
            assert!(log.contains("scope=operation"), "{log}");
            assert!(
                log.lines()
                    .filter(|l| l.contains("phase=gpu_surface"))
                    .all(|l| l.contains("gpu_ns=")
                        && l.contains("batch=")
                        && l.contains("command=")
                        && l.contains("event=")),
                "{log}"
            );
            let grouped = log
                .split_once("gpu_copy_grouped_prepasses_begin\n")
                .unwrap()
                .1
                .split_once("gpu_copy_grouped_prepasses_end\n")
                .unwrap()
                .0;
            fn field<'a>(line: &'a str, name: &str) -> &'a str {
                line.split_whitespace()
                    .find_map(|word| word.strip_prefix(name))
                    .unwrap()
            }
            let plans: Vec<_> = grouped
                .lines()
                .filter(|l| l.contains("operation=render_group "))
                .collect();
            assert_eq!(plans.len(), 1, "{grouped}");
            assert_eq!(field(plans[0], "draws="), "2", "{grouped}");
            let prepasses: Vec<_> = grouped
                .lines()
                .filter(|l| l.contains("operation=vertex_prepass "))
                .collect();
            assert_eq!(prepasses.len(), 2, "{grouped}");
            for line in &prepasses {
                assert_eq!(field(line, "batch="), field(plans[0], "batch="));
                assert_eq!(field(line, "recovery="), "false");
            }
            let commands: Vec<usize> = prepasses
                .iter()
                .map(|line| field(line, "command=").parse().unwrap())
                .collect();
            let draw_commands: Vec<usize> = grouped
                .lines()
                .filter(|l| l.contains("phase=gpu_draw "))
                .map(|line| field(line, "command=").parse().unwrap())
                .collect();
            assert_eq!(
                commands, draw_commands,
                "prepasses must name their draws: {grouped}"
            );
            assert_eq!(commands[0].to_string(), field(plans[0], "command="));
            assert!(
                commands[1] > commands[0],
                "each member owns its prepass: {grouped}"
            );
            for line in grouped.lines().filter(|l| {
                l.contains("operation=render_pass ") || l.contains("operation=status_capture ")
            }) {
                assert_eq!(field(line, "command="), field(plans[0], "command="));
            }
        }
    }
}
