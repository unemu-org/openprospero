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
    runtime.lane.draws = Some(engine);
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
    (result, runtime.lane.draws.take().unwrap())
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

// Both contexts use identical guest VAs and separate physical pages. Keep one
// Runtime, DrawEngine and PageImages alive across every serial submission.
fn context_fixture(ctx: u32, bad_last: bool) -> (Dump, Vec<u8>) {
    let mut dump = fixture(3, 9, bad_last, 17 + ctx as u8);
    let mut submit = None;
    for record in &mut dump.records {
        match record {
            Record::Page { id, bytes, .. } => {
                if *id == 0 && ctx == 3 {
                    bytes[256..260].copy_from_slice(&0x7e0002f2u32.to_le_bytes());
                }
                *id += ctx * 10;
            }
            Record::Message(m) => {
                m[16..20].copy_from_slice(&ctx.to_le_bytes());
                if m[6..8] == 0x20u16.to_le_bytes() {
                    let id = u32::from_le_bytes(m[40..44].try_into().unwrap()) + ctx * 10;
                    m[40..44].copy_from_slice(&id.to_le_bytes());
                }
                if m[6..8] == 0x30u16.to_le_bytes() {
                    submit = Some(m.clone());
                }
            }
            Record::Expected(_) => unreachable!(),
        }
    }
    dump.records
        .retain(|r| !matches!(r, Record::Message(m) if m[6..8] == 0x30u16.to_le_bytes()));
    (dump, submit.unwrap())
}

struct ContextRun {
    snapshots: Vec<Snapshot>,
    stats: opgpu_runtime::draw::HeapStats,
    uploaded: u64,
    execute_us: u128,
    recovery_waits: u64,
    staging_us: u64,
    record_us: u64,
}

// Match live RAM's unknown generation/revision contract: retaining a heap must
// never turn an unreported CPU write into a clean residency decision.
struct Untracked<'a>(&'a mut PageImages);
impl Backing for Untracked<'_> {
    fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
        self.0.check(id, off, len, write)
    }
    fn read(&self, id: u32, off: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.0.read(id, off, bytes)
    }
    fn read_changed(&self, id: u32, off: u64, bytes: &mut [u8]) -> Result<bool, String> {
        self.0.read_changed(id, off, bytes)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.0.write(id, off, bytes)
    }
}

fn alternating_contexts(single: bool, recovery: bool, pairs: usize) -> ContextRun {
    use opgpu_runtime::dump;
    let mut runtime = Runtime::default();
    let mut draw = engine();
    draw.single_device_heap = single;
    runtime.lane.draws = Some(draw);
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let mut submits = Vec::new();
    let mut memory = Vec::new();
    for ctx in [3, 2] {
        let (setup, submit) = context_fixture(ctx, recovery && ctx == 3);
        memory.extend(setup.records.iter().filter_map(|r| match r {
            Record::Page { id, offset, bytes } => Some((*id, *offset, bytes.len())),
            _ => None,
        }));
        setup
            .replay(&mut runtime, &mut pages, &mut Time, &mut output)
            .unwrap();
        submits.push(submit);
    }
    let mut snapshots = Vec::new();
    let mut execute_us = 0;
    let mut before = Default::default();
    let mut before_upload = 0;
    let mut before_recovery = 0;
    let mut before_phases = opgpu_vulkan::PhaseStats::default();
    // Two warm-up pairs seed pipelines, residency and scratch size classes.
    for i in 0..(pairs + 2) * 2 {
        if i == 4 {
            let draw = runtime.lane.draws.as_ref().unwrap();
            before = draw.heap_stats;
            before_upload = draw.mirror_uploaded_bytes;
            before_phases = draw.phase_stats();
            before_recovery = before_phases.recovery_waits;
            output.events.clear();
        }
        let mut submit = submits[i % 2].clone();
        submit[24..32].copy_from_slice(&(i as u64 + 1).to_le_bytes());
        if recovery && (i == 6 || i == 10) {
            // Change an inactive context's resident vertex payload without a
            // generation hint, then restore it on a later switch back.
            let x = if i == 6 { -0.25f32 } else { -1.0f32 };
            pages.write(30, 512, &x.to_le_bytes()).unwrap();
        }
        let started = std::time::Instant::now();
        let error = dump::execute_message(
            &mut runtime,
            &mut Untracked(&mut pages),
            &submit,
            &mut Time,
            &mut output,
        )
        .err();
        if i >= 4 {
            execute_us += started.elapsed().as_micros();
        }
        let bad = recovery && i % 2 == 0;
        assert_eq!(error.is_some(), bad);
        let events = std::mem::take(&mut output.events);
        if bad {
            assert!(!events
                .iter()
                .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));
            assert!(runtime.last_summary.executed_draws >= 2);
        } else {
            assert!(events.iter().any(|e| matches!(e, Event::Label { .. })));
            assert!(events
                .iter()
                .any(|e| matches!(e, Event::SubmitComplete { .. })));
        }
        let summary = runtime.last_summary;
        let bytes = memory
            .iter()
            .map(|&(id, off, len)| {
                let mut bytes = vec![0; len];
                pages.read(id, off, &mut bytes).unwrap();
                bytes
            })
            .collect::<Vec<_>>();
        if i >= 4 {
            snapshots.push(Snapshot {
                error,
                memory: bytes,
                events,
                summary: (
                    summary.executed_draws,
                    summary.skipped_draws,
                    summary.faults,
                ),
            });
        }
    }
    let draw = runtime.lane.draws.as_ref().unwrap();
    let stats = draw.heap_stats;
    let delta = opgpu_runtime::draw::HeapStats {
        forced_switch_full_uploads: stats.forced_switch_full_uploads
            - before.forced_switch_full_uploads,
        switch_upload_bytes: stats.switch_upload_bytes - before.switch_upload_bytes,
        switch_clear_bytes: stats.switch_clear_bytes - before.switch_clear_bytes,
        switch_upload_us: stats.switch_upload_us - before.switch_upload_us,
        context_hits: stats.context_hits - before.context_hits,
        evictions: stats.evictions - before.evictions,
    };
    ContextRun {
        snapshots,
        stats: delta,
        uploaded: draw.mirror_uploaded_bytes - before_upload,
        execute_us,
        recovery_waits: draw.phase_stats().recovery_waits - before_recovery,
        staging_us: draw.phase_stats().staging_us - before_phases.staging_us,
        record_us: draw.phase_stats().record_us - before_phases.record_us,
    }
}

fn compare_contexts(recovery: bool, pairs: usize) {
    let retained_first = std::env::var("OPGPU_C1_RETAINED_FIRST").as_deref() == Ok("1");
    let (shared, retained) = if retained_first {
        let retained = alternating_contexts(false, recovery, pairs);
        (alternating_contexts(true, recovery, pairs), retained)
    } else {
        let shared = alternating_contexts(true, recovery, pairs);
        (shared, alternating_contexts(false, recovery, pairs))
    };
    assert_eq!(
        shared.snapshots, retained.snapshots,
        "all guest bytes, fault prefixes, labels and terminal events"
    );
    assert_eq!(
        retained.recovery_waits,
        if recovery { pairs as u64 } else { 0 }
    );
    assert_eq!(shared.recovery_waits, retained.recovery_waits);
    assert_eq!(shared.stats.forced_switch_full_uploads, pairs as u64 * 2);
    assert_eq!(retained.stats.forced_switch_full_uploads, 0);
    assert_eq!(retained.stats.evictions, 0);
    assert!(retained.stats.context_hits >= pairs as u64 * 2);
    assert!(
        retained.uploaded < shared.uploaded,
        "retention must save staged bytes"
    );
    let last = retained.snapshots.last().unwrap();
    assert_ne!(
        last.memory[2], last.memory[5],
        "distinct context targets must stay distinct"
    );
    eprintln!("context_heap_benchmark recovery={recovery} pairs={pairs} retained_first={retained_first} shared_execute_us={} retained_execute_us={} shared_uploaded_bytes={} retained_uploaded_bytes={} shared_switch_upload_us={} retained_switch_upload_us={} shared_switch_clear_bytes={} retained_switch_clear_bytes={} shared_forced_switch_full_uploads={} retained_forced_switch_full_uploads={} shared_staging_us={} retained_staging_us={} shared_record_us={} retained_record_us={}",
        shared.execute_us, retained.execute_us, shared.uploaded, retained.uploaded,
        shared.stats.switch_upload_us, retained.stats.switch_upload_us,
        shared.stats.switch_clear_bytes, retained.stats.switch_clear_bytes,
        shared.stats.forced_switch_full_uploads, retained.stats.forced_switch_full_uploads,
        shared.staging_us, retained.staging_us, shared.record_us, retained.record_us);
}

#[test]
#[ignore = "requires Vulkan; deterministic serial two-context byte/label differential and upload benchmark"]
fn context_heap_alternating_benchmark() {
    let pairs = std::env::var("OPGPU_C1_PAIRS")
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(32);
    assert!((1..=4096).contains(&pairs));
    compare_contexts(false, pairs);
}

#[test]
#[ignore = "requires Vulkan; valid-prefix recovery, switch away, switch back with retained residency"]
fn context_heap_alternating_recovery() {
    compare_contexts(true, 4);
}

#[test]
fn context_heap_alternating_fixtures_have_distinct_backing_at_identical_vas() {
    for ctx in [3, 2] {
        let (mut setup, submit) = context_fixture(ctx, false);
        setup.records.push(Record::Message(submit));
        let mut runtime = Runtime::default();
        setup
            .replay(
                &mut runtime,
                &mut PageImages::default(),
                &mut Time,
                &mut Output::default(),
            )
            .unwrap();
        let maps = runtime.device.mappings.entries(ctx).unwrap();
        assert_eq!(maps.len(), 3);
        assert!(maps
            .iter()
            .all(|m| (ctx * 10..ctx * 10 + 3).contains(&m.backing)));
        assert!(maps.iter().any(|m| m.va == fixture::TARGET));
        assert_eq!(runtime.last_summary.skipped_draws, 3);
    }
}

// None runs the identical fixture sequence without Vulkan, including backing
// reset and CREATE/MAP replay when a numeric context ID is reused.
fn context_lifecycle(single: Option<bool>) -> Vec<Snapshot> {
    use opgpu_runtime::dump;
    let mut runtime = Runtime::default();
    runtime.lane.draws = single.map(|single| {
        let mut draw = engine();
        draw.single_device_heap = single;
        draw
    });
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let mut submits = std::collections::BTreeMap::new();
    for ctx in [3, 2, 4] {
        let (setup, submit) = context_fixture(ctx, false);
        setup
            .replay(&mut runtime, &mut pages, &mut Time, &mut output)
            .unwrap();
        submits.insert(ctx, submit);
    }
    let mut snapshots = Vec::new();
    let mut cold_switch_bytes = None;
    for (i, ctx) in [3u32, 2, 3, 4, 2, 3, 2, 3, 2, 3, 2, 3]
        .into_iter()
        .enumerate()
    {
        let before = runtime
            .lane
            .draws
            .as_ref()
            .map(|draw| (draw.heap_stats, draw.prep_stats(), draw.mirror_stats));
        let mut submit = submits[&ctx].clone();
        submit[24..32].copy_from_slice(&(i as u64 + 1).to_le_bytes());
        dump::execute_message(&mut runtime, &mut pages, &submit, &mut Time, &mut output).unwrap();
        let summary = runtime.last_summary;
        assert_eq!(
            (
                summary.executed_draws,
                summary.skipped_draws,
                summary.faults
            ),
            if single.is_some() {
                (3, 0, 0)
            } else {
                (0, 3, 0)
            },
            "lifecycle step {i}"
        );
        assert_label_and_interrupt(&output);
        if let Some((heaps, prep, mirrors)) = before {
            let draw = runtime.lane.draws.as_ref().unwrap();
            let fields = draw.prep_stats().fields_since(prep, 0);
            let allocations: u64 = fields
                .split_whitespace()
                .find_map(|f| f.strip_prefix("prep_heap_allocs="))
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(
                allocations,
                if single == Some(true) {
                    u64::from(i == 0)
                } else {
                    u64::from(matches!(i, 0 | 1 | 3 | 4 | 5 | 7 | 9 | 11))
                },
                "fresh heap after eviction/revocation/recreation, step {i}: {fields}"
            );
            let initialized = draw.heap_stats.switch_upload_bytes - heaps.switch_upload_bytes
                + draw.heap_stats.switch_clear_bytes
                - heaps.switch_clear_bytes;
            if i == 5 {
                // Context 3 was evicted by context 2 at step 4. Its cold
                // initialization is the oracle for the same layout below.
                assert_eq!(
                    draw.mirror_stats.rebuild_missing,
                    mirrors.rebuild_missing + 1
                );
                cold_switch_bytes = Some(initialized);
                assert!(initialized > draw.mirror_stats.metadata_bytes);
            }
            if matches!(i, 7 | 9 | 11) {
                assert_eq!(
                    draw.mirror_stats.rebuild_missing,
                    mirrors.rebuild_missing + 1
                );
                assert_eq!(
                    draw.heap_stats.forced_switch_full_uploads,
                    heaps.forced_switch_full_uploads + 1,
                    "revoked/recreated context must initialize fully, step {i}"
                );
                assert_eq!(Some(initialized), cold_switch_bytes, "step {i}");
            }
        }
        // Mutate context 3 only after context 2's completed submit, so these
        // operations really revoke an inactive context's retained resources.
        if i == 6 || i == 8 {
            // Revoke an inactive context's write authority, or UNMAP its
            // shader page, then restore authority with new guest bytes.
            let map = runtime
                .device
                .mappings
                .entries(3)
                .unwrap()
                .iter()
                .find(|m| m.backing == 30)
                .unwrap()
                .clone();
            let mut body = 3u32.to_le_bytes().to_vec();
            body.extend(map.va.to_le_bytes());
            body.extend(map.size.to_le_bytes());
            let ty = if i == 6 {
                body.extend(opgpu_runtime::GPU_READ.to_le_bytes());
                0x22
            } else {
                0x21
            };
            dump::execute_message(
                &mut runtime,
                &mut pages,
                &dump::message(ty, 1, &body),
                &mut Time,
                &mut output,
            )
            .unwrap();
            if i == 6 {
                runtime
                    .device
                    .mappings
                    .attr(3, map.va, map.size, map.attr)
                    .unwrap();
            } else {
                runtime.device.mappings.map(3, map).unwrap();
            }
            // ATTR restores red = 0.5; UNMAP/remap must observe a new red = 1.0.
            let instruction = if i == 6 { 0x7e0002f0u32 } else { 0x7e0002f2 };
            pages.write(30, 256, &instruction.to_le_bytes()).unwrap();
        }
        if i == 10 {
            runtime.destroy(3).unwrap();
            assert!(runtime.state(3).is_none());
            assert!(runtime.device.mappings.entries(3).is_err());
            let (mut setup, submit) = context_fixture(3, false);
            // A distinct shader and padding expose stale bytes from the old
            // context even if both arms were to make the same reuse mistake.
            page_mut(&mut setup, 30)[256..260].copy_from_slice(&0x7e000280u32.to_le_bytes());
            page_mut(&mut setup, 32).fill(0xa7);
            // Destroy releases the context, not its physical backing images.
            // Reset those existing images, then replay only CREATE and MAP.
            for record in &setup.records {
                if let Record::Page { id, offset, bytes } = record {
                    pages.write(*id, *offset, bytes).unwrap();
                    let mut actual = vec![0; bytes.len()];
                    pages.read(*id, *offset, &mut actual).unwrap();
                    assert_eq!(&actual, bytes);
                }
            }
            setup.records.retain(|r| !matches!(r, Record::Page { .. }));
            setup
                .replay(&mut runtime, &mut pages, &mut Time, &mut output)
                .unwrap();
            submits.insert(3, submit);
            assert!(runtime.state(3).is_some());
            assert_eq!(runtime.device.mappings.entries(3).unwrap().len(), 3);
        }
        let memory = [3, 2, 4]
            .into_iter()
            .flat_map(|ctx| {
                (0..3).map(move |id| (ctx * 10 + id, if id == 2 { 32768 } else { 16384 }))
            })
            .map(|(id, len)| {
                let mut bytes = vec![0; len];
                pages.read(id, 0, &mut bytes).unwrap();
                bytes
            })
            .collect();
        snapshots.push(Snapshot {
            error: None,
            memory,
            events: std::mem::take(&mut output.events),
            summary: (
                summary.executed_draws,
                summary.skipped_draws,
                summary.faults,
            ),
        });
    }
    if single == Some(false) {
        assert_eq!(runtime.lane.draws.as_ref().unwrap().heap_stats.evictions, 3);
    }
    snapshots
}

#[test]
fn context_heap_lifecycle_fixture_replays_without_gpu() {
    let snapshots = context_lifecycle(None);
    assert_eq!(snapshots.len(), 12);
    // The same physical page IDs survive destroy/recreate, with reset shader,
    // IB/label and target contents before the recreated context's next submit.
    for (index, instruction) in [(7, 0x7e0002f0u32), (9, 0x7e0002f2), (11, 0x7e000280)] {
        assert_eq!(
            &snapshots[index].memory[0][256..260],
            &instruction.to_le_bytes()
        );
    }
    assert!(snapshots[10].memory[2].iter().all(|&b| b == 0xa7));
    assert!(snapshots[11].memory[2].iter().all(|&b| b == 0xa7));
}

#[test]
#[ignore = "requires Vulkan; LRU eviction, inactive ATTR/UNMAP and recycled context IDs preserve bytes and labels"]
fn context_heap_lifecycle_matches_shared_heap() {
    let shared = context_lifecycle(Some(true));
    let retained = context_lifecycle(Some(false));
    let (_, _, states) = rectangle_capture_states(&fixture(3, 9, false, 20));
    let surface = opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].targets[0],
    )
    .unwrap();
    for (arm, snapshots) in [("shared", &shared), ("retained", &retained)] {
        // Context 3 draws after ATTR, UNMAP/remap and destroy/recreate.
        // Check an interior pixel independently of the differential comparison.
        for (index, expected) in [
            (7, [0, 255, 128, 255]),
            (9, [0, 255, 255, 255]),
            (11, [0, 255, 0, 255]),
        ] {
            let mut linear = vec![0; 128 * 64 * 4];
            surface.levels[0]
                .layout
                .detile(&snapshots[index].memory[2], 128, 64, 1, &mut linear)
                .unwrap();
            assert_eq!(
                &linear[(55 * 128 + 8) * 4..(55 * 128 + 9) * 4],
                &expected,
                "{arm} heap: context 3 pixel after lifecycle step {index}"
            );
            if index == 11 {
                for row in linear.chunks_exact(128 * 4) {
                    assert!(row[64 * 4..].iter().all(|&b| b == 0xa7), "{arm} padding");
                }
            }
        }
    }
    assert_eq!(shared, retained);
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
