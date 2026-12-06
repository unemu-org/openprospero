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

fn context(words: &mut Vec<u32>, r: u32, value: u32) {
    words.extend([pkt3(opcode::SET_CONTEXT_REG, 1, false), r - 0xa000, value]);
}

// A and B have identical extents and independent physical bytes. B can require
// D32S8 storage while A is D32. The final A changes the clear register after A's
// writing producer has planned expansion. Its LOAD must use that producer.
fn alternating_depth(stencil: bool, alias: bool, readonly: bool) -> Dump {
    let mut dump = super::super::draw_coverage::htile_deferred::two_draws(true, false);
    edit_register(&mut dump, reg::DB_STENCIL_INFO, 0x20000000);
    edit_register(
        &mut dump,
        reg::DB_DEPTH_CONTROL,
        if readonly { 0x72 } else { 0x76 },
    );
    let (_, _, states) = rectangle_capture_states(&dump);
    let target = states[0].depth.target.unwrap();
    let z = opgpu_surface::resolve::depth_plane(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &target,
    )
    .unwrap();
    let a_z = u64::from(target.z_read_base) << 8;
    let a_h = u64::from(target.htile_base) << 8;
    let b_z = 0x1_0050_0000u64;
    let b_h = 0x1_0060_0000u64;
    let alias_z = 0x1_0070_0000u64;
    let alias_h = 0x1_0080_0000u64;
    edit_fixture_ib(&mut dump, |words| {
        let first = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[first..first + 3].to_vec();
        let mut extra = vec![];
        context(&mut extra, reg::DB_Z_READ_BASE, (b_z >> 8) as u32);
        context(&mut extra, reg::DB_Z_WRITE_BASE, (b_z >> 8) as u32);
        context(&mut extra, reg::DB_HTILE_DATA_BASE, (b_h >> 8) as u32);
        context(
            &mut extra,
            reg::DB_STENCIL_INFO,
            if stencil { 0x20000001 } else { 0x20000000 },
        );
        context(
            &mut extra,
            reg::DB_DEPTH_CONTROL,
            if stencil { 0x00700777 } else { 0x76 },
        );
        context(&mut extra, reg::PA_CL_VPORT_ZOFFSET, 0.25f32.to_bits());
        context(&mut extra, reg::PA_CL_VPORT_ZSCALE, 0.75f32.to_bits());
        extra.extend_from_slice(&draw);
        context(
            &mut extra,
            reg::DB_Z_READ_BASE,
            (if alias { alias_z } else { a_z } >> 8) as u32,
        );
        context(
            &mut extra,
            reg::DB_Z_WRITE_BASE,
            (if alias { alias_z } else { a_z } >> 8) as u32,
        );
        context(
            &mut extra,
            reg::DB_HTILE_DATA_BASE,
            (if alias { alias_h } else { a_h } >> 8) as u32,
        );
        context(&mut extra, reg::DB_STENCIL_INFO, 0x20000000);
        // LESS with .375 passes A's .5 and fails B's .25. An extent-only
        // lookup therefore changes both colour and depth, not just counters.
        context(&mut extra, reg::PA_CL_VPORT_ZOFFSET, 0.375f32.to_bits());
        context(&mut extra, reg::PA_CL_VPORT_ZSCALE, 0.625f32.to_bits());
        context(
            &mut extra,
            reg::DB_DEPTH_CONTROL,
            if readonly { 0x12 } else { 0x16 },
        );
        words.splice(first + 3..first + 3, extra);
    });
    let submit = dump.records.pop().unwrap();
    for (va, id, bytes) in [(b_z, 20, z.bytes as usize), (b_h, 21, 16384)] {
        dump.records.push(Record::Message(dump::map_message(
            fixture::CTX,
            &opgpu_runtime::Map {
                va,
                size: bytes as u64,
                attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                backing: id,
                backing_offset: 0,
            },
            2,
        )));
        dump.records.push(Record::Page {
            id,
            offset: 0,
            bytes: if id == 20 {
                0.875f32.to_le_bytes().repeat(bytes / 4)
            } else {
                vec![0; bytes]
            },
        });
    }
    if alias {
        for (va, id, bytes) in [(alias_z, 4, z.bytes), (alias_h, 6, 16384)] {
            dump.records.push(Record::Message(dump::map_message(
                fixture::CTX,
                &opgpu_runtime::Map {
                    va,
                    size: bytes,
                    attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                    backing: id,
                    backing_offset: 0,
                },
                2,
            )));
        }
    }
    dump.records.push(submit);
    dump
}

#[test]
fn residency_s1_fixtures_alternate_exact_surfaces_and_formats() {
    for stencil in [false, true] {
        for alias in [false, true] {
            for readonly in [false, true] {
                let dump = alternating_depth(stencil, alias, readonly);
                let (runtime, _, states) = rectangle_capture_states(&dump);
                assert_eq!(states.len(), 3);
                assert_eq!(
                    states[0].depth.target.unwrap().pitch_px(),
                    states[1].depth.target.unwrap().pitch_px()
                );
                assert_ne!(
                    states[0].depth.target.unwrap().z_read_base,
                    states[1].depth.target.unwrap().z_read_base
                );
                assert_eq!(states[0].depth.target.unwrap().stencil_info & 0xff, 0);
                assert_eq!(
                    states[1].depth.target.unwrap().stencil_info & 0xff,
                    u32::from(stencil)
                );
                let maps = &runtime.device.mappings;
                let a = u64::from(states[0].depth.target.unwrap().z_read_base) << 8;
                let restored = u64::from(states[2].depth.target.unwrap().z_read_base) << 8;
                assert_eq!(
                    maps.read_segments(fixture::CTX, a, 4096).unwrap(),
                    maps.read_segments(fixture::CTX, restored, 4096).unwrap()
                );
                assert_eq!(states[2].depth.depth_clear.to_bits(), 0.125f32.to_bits());
            }
        }
    }
}

#[test]
#[ignore = "requires Vulkan host import; A/B/A depth and D32/D32S8 retain eager byte/event publication"]
fn gpu_residency_s1_alternating_depth_preserves_all_bytes_and_cuts() {
    assert!(capability());
    for stencil in [false, true] {
        for alias in [false, true] {
            for readonly in [false, true] {
                let dump = alternating_depth(stencil, alias, readonly);
                let (cpu, expected, a) = execute(&dump, GpuMode::Faithful, true);
                let (gpu, actual, b) = execute(&dump, GpuMode::Faithful, false);
                assert_eq!(
                    actual, expected,
                    "stencil={stencil} alias={alias} readonly={readonly}"
                );
                assert_eq!(b.labels, a.labels);
                assert_eq!(b.events, a.events);
                assert_eq!(gpu.last_summary, cpu.last_summary);
                let engine = gpu.lane.draws.as_ref().unwrap();
                // Shared replay RAM supplies no guest-write generation proof.
                // Equal physical identity alone must never admit native reuse.
                assert_eq!(engine.resident_stats.htile_joins_avoided, 0);
                assert_eq!(engine.resident_stats.publications_avoided, 0);
                assert_eq!(engine.resident_stats.bytes, 0);
            }
        }
    }
}

fn cropped_readonly_clear_then_write() -> Dump {
    let mut dump = alternating_depth(false, true, true);
    edit_fixture_ib(&mut dump, |words| {
        let last = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let mut extra = vec![];
        // A's first read-only clear expands only its 64x64 native image, while
        // the physical Z allocation is 256x256 with stale .25 outside the crop.
        // Keeping the clear bits equal admitted the old A/B/A native path.
        context(&mut extra, reg::DB_DEPTH_CLEAR, 0.75f32.to_bits());
        context(&mut extra, reg::DB_DEPTH_CONTROL, 0x16);
        words.splice(last..last, extra);
    });
    dump
}

#[test]
fn residency_review1_cropped_readonly_clear_fixture_enables_later_z_writes() {
    let dump = cropped_readonly_clear_then_write();
    let (_, _, states) = rectangle_capture_states(&dump);
    assert_eq!(states.len(), 3);
    assert_eq!(states[0].depth.depth_control & 4, 0);
    assert_ne!(states[2].depth.depth_control & 4, 0);
    assert_eq!(states[0].depth.depth_clear, states[2].depth.depth_clear);
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let z = opgpu_surface::resolve::depth_plane(&tables, &states[0].depth.target.unwrap()).unwrap();
    let c = opgpu_surface::resolve::color_target(&tables, &states[0].targets[0]).unwrap();
    assert!(c.levels[0].pitch < z.levels[0].pitch);
    assert!(c.levels[0].height < z.levels[0].height);
    assert!(dump
        .records
        .iter()
        .any(|r| matches!(r, Record::Page { id: 4, bytes, .. }
        if bytes.chunks_exact(4).all(|word| word == 0.25f32.to_le_bytes()))));
}

#[test]
#[ignore = "requires Vulkan host import; cropped read-only clear then writing A/B/A must expand uncovered Z"]
fn gpu_residency_review1_cropped_readonly_clear_then_write_preserves_full_plane() {
    assert!(capability());
    let dump = cropped_readonly_clear_then_write();
    let (cpu, expected, a) = execute(&dump, GpuMode::Faithful, true);
    let (gpu, actual, b) = execute(&dump, GpuMode::Faithful, false);
    assert_eq!(actual, expected, "full Z allocation, HTILE and padding");
    assert_eq!(b.labels, a.labels);
    assert_eq!(b.events, a.events);
    assert_eq!(gpu.last_summary, cpu.last_summary);
}

fn cancelled_depth_restore() -> Dump {
    let mut dump = super::super::draw_coverage::depth_fault_prefix_fixtures(false)[2].clone();
    let (_, _, states) = rectangle_capture_states(&dump);
    let target = states[0].depth.target.unwrap();
    let z = opgpu_surface::resolve::depth_plane(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &target,
    )
    .unwrap();
    let b_z = 0x1_0050_0000u64;
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut extra = vec![];
        context(&mut extra, reg::DB_Z_READ_BASE, (b_z >> 8) as u32);
        context(&mut extra, reg::DB_Z_WRITE_BASE, (b_z >> 8) as u32);
        extra.extend_from_slice(&draw);
        context(&mut extra, reg::DB_Z_READ_BASE, target.z_read_base);
        context(&mut extra, reg::DB_Z_WRITE_BASE, target.z_write_base);
        words.splice(at + 3..at + 3, extra);
        let end = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let mut suffix = vec![pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0];
        suffix.extend_from_slice(&draw);
        words.splice(end..end, suffix);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        fixture::CTX,
        &opgpu_runtime::Map {
            va: b_z,
            size: z.bytes,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 20,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 20,
        offset: 0,
        bytes: 0.875f32.to_le_bytes().repeat(z.bytes as usize / 4),
    });
    dump.records.push(submit);
    dump
}

#[test]
fn residency_s1_cancelled_restore_fixture_records_two_producers_and_two_faulting_consumers() {
    let (_, _, states) = rectangle_capture_states(&cancelled_depth_restore());
    assert_eq!(states.len(), 4);
    assert_ne!(
        states[0].depth.target.unwrap().z_read_base,
        states[1].depth.target.unwrap().z_read_base
    );
    assert_eq!(states[0].depth.target, states[2].depth.target);
    assert_eq!(states[2].depth.target, states[3].depth.target);
    assert_ne!(
        states[0]
            .shaders
            .iter()
            .find(|s| s.stage == opgpu_drawstate::state::Stage::Ps)
            .unwrap()
            .addr,
        states[2]
            .shaders
            .iter()
            .find(|s| s.stage == opgpu_drawstate::state::Stage::Ps)
            .unwrap()
            .addr
    );
}

#[test]
#[ignore = "requires Vulkan host import; a cancelled native A restore cannot publish speculative suffix bytes"]
fn gpu_residency_s1_cancelled_restore_preserves_prefix_and_fault_order() {
    assert!(capability());
    fn run(dump: &Dump, cpu: bool) -> (Runtime, Vec<Vec<u8>>, Observer, Option<Fault>) {
        let mut pages = memory(dump);
        let mut runtime = Runtime::default();
        let mut engine = opgpu_runtime::draw::DrawEngine::default();
        engine.cpu_depth_stencil_tiling = cpu;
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
                if let Err(error) = dump::execute_message(
                    &mut runtime,
                    &mut pages,
                    command,
                    &mut Time,
                    &mut observer,
                ) {
                    fault = Some(error);
                    break;
                }
            }
        }
        let output = bytes(&pages, &observer.ranges);
        (runtime, output, observer, fault)
    }
    let dump = cancelled_depth_restore();
    let (cpu, expected, a, error) = run(&dump, true);
    let (gpu, actual, b, fault) = run(&dump, false);
    assert!(error.is_some());
    assert_eq!(fault, error);
    assert_eq!(actual, expected);
    assert_eq!(b.labels, a.labels);
    assert_eq!(b.events, a.events);
    assert_eq!(gpu.last_summary, cpu.last_summary);
    assert_eq!(gpu.lane.draws.as_ref().unwrap().resident_stats.bytes, 0);
}
