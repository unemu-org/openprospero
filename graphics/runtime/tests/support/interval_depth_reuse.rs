// SPDX-License-Identifier: BSD-2-Clause
//! Imported LOAD ownership across compatible draws, before a real byte consumer.
use super::*;
use opgpu_drawstate::regs::reg;
use opgpu_pm4::{header::pkt3, opcode};
use opgpu_runtime::draw::GpuMode;

fn cases() -> Vec<(&'static str, Dump)> {
    use super::super::draw_coverage::{depth_fault_prefix_fixtures, htile_deferred};
    let mut stencil = super::interval_regression_fixtures::stencil_only_unmapped_z_write();
    edit_fixture_ib(&mut stencil, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        words.splice(at + 3..at + 3, draw);
    });
    vec![
        ("D32", depth_fault_prefix_fixtures(false)[1].clone()),
        ("D32/S8", depth_fault_prefix_fixtures(true)[1].clone()),
        ("stencil-only", stencil),
        ("HTILE clear", htile_deferred::two_draws(true, true)),
        ("HTILE expanded", htile_deferred::two_draws(false, false)),
    ]
}

fn input(mut dump: Dump, consecutive: bool) -> Dump {
    // Eliminate colour imports so attachment_bytes proves a DB LOAD import.
    edit_register(&mut dump, reg::CB_TARGET_MASK, 0);
    let (_, _, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 2);
    let target = states[0].depth.target.unwrap();
    let mut planes = vec![u64::from(target.z_read_base) << 8];
    if target.stencil_info & 0xff != 0 {
        planes.push(u64::from(target.stencil_read_base) << 8);
    }
    if target.htile() {
        planes.push(u64::from(target.htile_base) << 8);
    }
    edit_fixture_ib(&mut dump, |words| {
        let draws: Vec<_> = words
            .iter()
            .enumerate()
            .filter_map(|(at, &w)| (w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false)).then_some(at))
            .collect();
        if !consecutive {
            words.drain(draws[1]..draws[1] + 3);
        }
        let last = if consecutive { draws[1] } else { draws[0] } + 3;
        // A CP byte consumer makes the complete plane bytes observable in
        // resident mode too, after reuse and before the terminal label.
        let mut read = Vec::new();
        for base in planes {
            read.push(pkt3(opcode::DMA_DATA, 5, false));
            read.extend(read_tags_dma(base));
        }
        words.splice(last..last, read);
    });
    dump
}

fn execute(dump: &Dump, mode: GpuMode, cpu: bool) -> (Runtime, Vec<Vec<u8>>, Observer) {
    let mut pages = memory(dump);
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.mode = mode;
    engine.cpu_depth_stencil_tiling = cpu;
    runtime.lane.draws = Some(engine);
    let mut observer = Observer {
        pages: pages.clone(),
        ranges: regions(dump),
        labels: vec![],
        events: vec![],
    };
    for record in &dump.records {
        if let Record::Message(command) = record {
            dump::execute_message(&mut runtime, &mut pages, command, &mut Time, &mut observer)
                .unwrap();
        }
    }
    let output = bytes(&pages, &observer.ranges);
    (runtime, output, observer)
}

#[test]
fn imported_depth_reuse_fixtures_keep_the_first_and_consecutive_draws() {
    for (_, dump) in cases() {
        for consecutive in [false, true] {
            let (_, _, states) = rectangle_capture_states(&input(dump.clone(), consecutive));
            assert_eq!(states.len(), if consecutive { 2 } else { 1 });
        }
    }
}

#[test]
#[ignore = "requires Vulkan host import; imported Z/S/HTILE reuse versus CPU tiling at byte consumers and labels"]
fn gpu_imported_depth_reuse_matches_cpu_at_labels_in_both_modes() {
    assert!(capability());
    for (name, dump) in cases() {
        for consecutive in [false, true] {
            let dump = input(dump.clone(), consecutive);
            for mode in [GpuMode::Faithful, GpuMode::Resident] {
                eprintln!("depth_reuse case={name} consecutive={consecutive} mode={mode:?}");
                let (cpu, expected, a) = execute(&dump, mode, true);
                let (gpu, actual, b) = execute(&dump, mode, false);
                assert_eq!(
                    gpu.last_summary.executed_draws,
                    if consecutive { 2 } else { 1 }
                );
                assert_eq!(gpu.last_summary.skipped_draws, 0);
                assert_eq!(gpu.last_summary, cpu.last_summary);
                assert_eq!(
                    format!("{:?}", gpu.state(fixture::CTX)),
                    format!("{:?}", cpu.state(fixture::CTX))
                );
                assert_eq!(b.labels.len(), 1);
                assert_eq!(b.labels, a.labels, "all bytes at release");
                assert_eq!(b.events, a.events, "label and submit completion");
                assert_eq!(
                    actual, expected,
                    "all bytes including padding and read-only Z"
                );
                let engine = gpu.lane.draws.as_ref().unwrap();
                assert!(
                    engine.host_import_stats().attachment_bytes > 0,
                    "DB LOAD must be imported"
                );
                assert!(engine.surface_stats().depth_detile_bytes > 0);
                if mode == GpuMode::Faithful {
                    if engine.eager_submit == opgpu_vulkan::EagerSubmit::Off {
                        assert_eq!(engine.phase_stats().fence_waits, 1);
                    } else {
                        assert!(engine.phase_stats().fence_waits <= 1);
                        assert!(engine.phase_stats().resolved_intervals > 0);
                        assert!(engine.phase_stats().queue_submissions > 0);
                    }
                }
            }
        }
    }
}
