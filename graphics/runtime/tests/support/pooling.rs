// SPDX-License-Identifier: BSD-2-Clause
//! End-to-end companion to Vulkan's explicitly poisoned allocation tests.
use super::*;
use opgpu_drawstate::regs::reg;
use opgpu_pm4::{header::pkt3, opcode};
use opgpu_runtime::{draw::DrawEngine, dump::Dump, dump::Record, Backing};

fn fixture(draws: usize, vertices: u32, bad_last: bool, poison: u8) -> Dump {
    let mut dump = fixture::fixture();
    // Repeat authored triangles to vary launch data and draw count. Captured
    // status requests shrink from 4 * 4 = 16 to 3 * 4 = 12 in capacity class 16.
    // This position-only shader has no PS inputs, so it needs no vertex prepass.
    let triangle = page_mut(&mut dump, 0)[512..560].to_vec();
    page_mut(&mut dump, 0)[512..512 + vertices as usize * 16]
        .copy_from_slice(&triangle.repeat(vertices as usize / 3));
    edit_register(&mut dump, reg::SPI_SHADER_USER_DATA_VS_0 + 2, vertices);
    // A 64x64 viewport in a 128-pixel allocation pitch leaves visible padding.
    edit_register(&mut dump, reg::CB_COLOR0_PITCH, 15);
    edit_register(&mut dump, reg::CB_COLOR0_SLICE, 127);
    page_mut(&mut dump, 2).resize(32768, poison);
    page_mut(&mut dump, 2).fill(poison);
    for record in &mut dump.records {
        if let Record::Message(m) = record {
            if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 2u32.to_le_bytes() {
                m[28..36].copy_from_slice(&32768u64.to_le_bytes());
            }
        }
    }
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let mut repeated = Vec::new();
        for draw in 0..draws {
            if bad_last && draw == draws - 1 {
                // Valid preceding draws, then a GPU translation fault. The
                // retained prefix must publish, while the later EOP is withheld.
                repeated.extend([
                    pkt3(opcode::SET_SH_REG, 1, false),
                    reg::SPI_SHADER_USER_DATA_VS_0 - 0x2c00,
                    0xdead0000,
                ]);
            }
            repeated.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), vertices, 2]);
        }
        words.splice(at..at + 3, repeated);
    });
    dump
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    error: Option<opgpu_runtime::Fault>,
    memory: Vec<Vec<u8>>,
    events: Vec<Event>,
    summary: (u64, u64, u64),
}

fn run(dump: &Dump, engine: DrawEngine) -> (Snapshot, DrawEngine) {
    let mut runtime = Runtime::default();
    runtime.draws = Some(engine);
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let error = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut output)
        .err();
    let memory = dump
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Page { id, offset, bytes } => {
                let mut data = vec![0; bytes.len()];
                pages.read(*id, *offset, &mut data).unwrap();
                Some(data)
            }
            _ => None,
        })
        .collect();
    let summary = runtime.last_summary;
    let result = Snapshot {
        error,
        memory,
        events: output.events,
        summary: (
            summary.executed_draws,
            summary.skipped_draws,
            summary.faults,
        ),
    };
    (result, runtime.draws.take().unwrap())
}

fn engine() -> DrawEngine {
    let mut engine = DrawEngine::default();
    engine.profile_sync = true;
    // Keep the oracle on private tiled LOAD/readback scratch on every device.
    engine.disable_host_import = true;
    engine
}

fn differential(recovery: bool) {
    let target = fixture(3, 9, recovery, 17);
    let (fresh, cold) = run(&target, engine());
    assert_eq!(cold.phase_stats().queued_draws, 3, "{:?}", fresh.error);
    assert_eq!(cold.phase_stats().recovery_waits, u64::from(recovery));
    if recovery {
        assert!(
            fresh.error.is_some(),
            "the GPU-faulting suffix must terminate the submit"
        );
        assert!(!fresh
            .events
            .iter()
            .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
        assert!(fresh.summary.0 >= 2, "the valid prefix must execute");
    } else {
        assert!(fresh.error.is_none());
        assert_label_and_interrupt(&Output {
            events: fresh.events.clone(),
            ..Default::default()
        });
        assert_eq!(fresh.summary, (3, 0, 0));
    }
    // Independent padding oracle; compare the entire original target page too.
    let (_, _, states) = rectangle_capture_states(&target);
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].targets[0],
    )
    .unwrap();
    let level = &surface.levels[0];
    let target_page = &fresh.memory[2];
    let mut linear = vec![0; 128 * 64 * 4];
    level
        .layout
        .detile(target_page, 128, 64, 1, &mut linear)
        .unwrap();
    assert!(
        linear.iter().any(|&v| v != 17),
        "valid draws must change pixels"
    );
    for row in linear.chunks_exact(128 * 4) {
        assert!(row[64 * 4..].iter().all(|&v| v == 17));
    }
    for poison in [0x59, 0xe3] {
        let mut warmup = fixture(4, 12, false, poison);
        // Different fragment exports and untouched bytes poison the prior
        // tiled LOAD, detile, linear output and readback buffers.
        page_mut(&mut warmup, 0)[256..260].copy_from_slice(&0x7e0002f2u32.to_le_bytes());
        let (warm, warmed) = run(&warmup, engine());
        assert!(warm.error.is_none());
        assert_eq!(warm.summary, (4, 0, 0));
        assert_ne!(warm.memory[2], fresh.memory[2]);
        let mut warm_linear = vec![0; linear.len()];
        level
            .layout
            .detile(&warm.memory[2], 128, 64, 1, &mut warm_linear)
            .unwrap();
        assert!(warm_linear.iter().any(|&v| v != poison));
        for row in warm_linear.chunks_exact(128 * 4) {
            assert!(row[64 * 4..].iter().all(|&v| v == poison));
        }

        // Seed the measured shape after a warmup, including the smaller prefix
        // staging/status classes on recovery. Repeat the warmup last so the
        // measured run consumes its distinct exports and padding. Both
        // warmup -> seed and warmup -> measured have the same upload extents.
        let seed = fixture(3, 9, recovery, poison);
        let (seeded, warmed) = run(&seed, warmed);
        assert_eq!(seeded.error, fresh.error);
        assert_eq!(seeded.events, fresh.events);
        assert_eq!(seeded.summary, fresh.summary);
        let (rewarmed, warmed) = run(&warmup, warmed);
        assert_eq!(rewarmed, warm);
        let before = warmed.prep_stats();
        let phases = warmed.phase_stats();
        let (actual, warmed) = run(&target, warmed);
        let fields = warmed.prep_stats().fields_since(before, 0);
        let counter = |name: &str| -> u64 {
            fields
                .split_whitespace()
                .find_map(|f| f.strip_prefix(name))
                .unwrap()
                .parse()
                .unwrap()
        };
        // Without host import or depth, finish_batch uses six scratch buffers:
        // backup, staging/launch, status, tiled readback, LOAD detile and linear
        // output. Prefix replay checks out five more (backup stays owned).
        // Requiring every checkout to hit, with no physical allocation, proves
        // the poisoned LOAD/readback classes were reused; incidental hits from
        // other scratch classes cannot satisfy this oracle.
        assert!(
            counter("prep_buffer_pool_hits=") >= 6 + 5 * u64::from(recovery),
            "all batch scratch consumers must reuse pooled buffers: {fields}"
        );
        assert_eq!(counter("prep_buffer_pool_misses="), 0, "{fields}");
        assert_eq!(
            warmed.phase_stats().buffer_allocs - phases.buffer_allocs,
            0,
            "poisoned tiled LOAD/readback buffers must be reused: {fields}"
        );
        assert_eq!(
            warmed.phase_stats().recovery_waits - phases.recovery_waits,
            u64::from(recovery)
        );
        assert_eq!(
            actual, fresh,
            "poison {poison:#x}: bytes/padding/faults/labels/summary"
        );
    }
}

#[test]
#[ignore = "requires Vulkan; warm pooled scratch preserves guest bytes, allocation padding, faults and EOP labels"]
fn dirty_pool_draws_preserve_bytes_faults_and_labels() {
    differential(false);
}

#[test]
#[ignore = "requires Vulkan; warm pooled tiled LOAD/readback scratch preserves valid prefix and withholds faulting EOP"]
fn dirty_pool_draws_preserve_bytes_faults_and_labels_through_prefix_recovery() {
    differential(true);
}

#[test]
fn dirty_pool_draw_fixtures_keep_capacity_classes_and_padding() {
    for (draws, vertices, bad) in [(4, 12, false), (3, 9, false), (3, 9, true)] {
        let dump = fixture(draws, vertices, bad, 17);
        let (_, _, states) = rectangle_capture_states(&dump);
        assert_eq!(states.len(), draws);
        assert!(states
            .iter()
            .all(|s| s.draw.count == vertices && s.missing.is_empty() && s.io.ps_inputs() == 0));
        let surface = opgpu_surface::resolve::color_target(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            &states[0].targets[0],
        )
        .unwrap();
        assert_eq!(
            (surface.levels[0].pitch, surface.levels[0].height),
            (128, 64)
        );
        assert_eq!(surface.bytes, 32768);
        assert_eq!((draws * 4).next_power_of_two(), 16);
        compile_frame(dump);
    }
}
