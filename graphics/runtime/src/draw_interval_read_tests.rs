// SPDX-License-Identifier: BSD-2-Clause
//! Actual code reads must be protected before decoding can classify the bytes.
use super::*;
use crate::{Map, PageImages, GPU_READ, GPU_WRITE};
use std::cell::RefCell;
struct Reads {
    pages: PageImages,
    tracked: bool,
    forbidden: (u64, usize),
    reads: RefCell<Vec<(u64, usize)>>,
}
impl Backing for Reads {
    fn revision(&self) -> Option<u64> {
        self.tracked.then(|| self.pages.revision()).flatten()
    }
    fn changes_since(&self, revision: u64) -> Option<Vec<(u32, u64, u64)>> {
        self.tracked
            .then(|| self.pages.changes_since(revision))
            .flatten()
    }
    fn generation(&self, id: u32, at: u64, n: usize) -> Result<Option<u64>, String> {
        if self.tracked {
            self.pages.generation(id, at, n)
        } else {
            Ok(None)
        }
    }
    fn check(&self, id: u32, at: u64, n: usize, write: bool) -> Result<(), String> {
        self.pages.check(id, at, n, write)
    }
    fn read(&self, id: u32, at: u64, out: &mut [u8]) -> Result<(), String> {
        let (lo, n) = self.forbidden;
        assert!(
            !(at < lo + n as u64 && lo < at + out.len() as u64),
            "the host read GPU-produced bytes before completing their interval"
        );
        self.reads.borrow_mut().push((at, out.len()));
        self.pages.read(id, at, out)
    }
    fn write(&mut self, id: u32, at: u64, bytes: &[u8]) -> Result<(), String> {
        self.pages.write(id, at, bytes)
    }
}
fn memory(forbidden: u64) -> (Mappings, Reads, DrawEngine) {
    let mut maps = Mappings::default();
    for (ctx, va) in [(1, 0x4000), (2, 0x8000)] {
        maps.create(ctx).unwrap();
        maps.map(
            ctx,
            Map {
                va,
                size: 4096,
                attr: GPU_READ | GPU_WRITE,
                backing: 3,
                backing_offset: 0,
            },
        )
        .unwrap();
    }
    let mut data = vec![0; 4096];
    for (dst, word) in data
        .chunks_exact_mut(4)
        .zip([0xbf80_0000u32, 0xbf80_0000, 0xbf81_0000])
    {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    let mut pages = PageImages::default();
    pages.insert(3, 0, data).unwrap();
    let pages = Reads {
        pages,
        tracked: false,
        forbidden: (forbidden, 4),
        reads: RefCell::new(vec![]),
    };
    let mut engine = DrawEngine {
        mode: GpuMode::Faithful,
        ..Default::default()
    };
    engine.intervals.push(DrawInterval {
        target: host_tests::resident_fixture(1),
        depth: None,
        pending: vec![],
        reason: "acquire_mem",
        keep_native: false,
        outputs: [None, None],
        submitted: false,
        gpu_writes: None,
        spans: vec![(3, forbidden, 4)],
    });
    (maps, pages, engine)
}
#[test]
fn geometric_code_reads_shrink_before_touching_a_pending_tail_through_another_va() {
    let (maps, mut pages, engine) = memory(12);
    // The old 16 KiB window overlaps, but the reachable program ends first.
    assert!(engine.needs_memory_read(&maps, 2, 0x8000, 16384));
    let guarded = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    assert!(engine
        .read_current_program(&maps, &guarded, 2, 0x8000, Kind::Shader)
        .is_ok());
    assert_eq!(*pages.reads.borrow(), [(0, 4), (4, 4), (8, 4)]);
}
#[test]
fn an_actual_instruction_dependency_is_reported_without_reading_stale_code() {
    let (maps, mut pages, engine) = memory(8);
    let guarded = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    assert!(engine
        .read_current_program(&maps, &guarded, 2, 0x8000, Kind::Shader)
        .is_err());
    assert_eq!(*pages.reads.borrow(), [(0, 4), (4, 4)]);
    assert!(
        !engine.needs_memory_read(&maps, 2, 0x8010, 4),
        "disjoint bytes remain independent"
    );
}
#[test]
fn host_expanded_indices_retain_their_physical_dependency_cut() {
    let (maps, pages, engine) = memory(8);
    let mut d = state::derive(
        &opgpu_pm4::ShadowRegs::new(),
        &PacketState::default(),
        DrawPacket {
            kind: DrawKind::Auto,
            count: 3,
            initiator: 2,
            predicate: false,
        },
    );
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x8008,
        max_size: 3,
    };
    d.draw.count = 3;
    d.draw.index_type = 0;
    d.primitive_type = 4;
    d.shaders.clear();
    assert_eq!(engine.needs_draw_host_read(&maps, &pages, 2, &d), true);
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x8010,
        max_size: 3,
    };
    assert_eq!(engine.needs_draw_host_read(&maps, &pages, 2, &d), false);
}

#[test]
fn active_dependencies_project_physical_ranges_into_the_consumers_context() {
    let (mut maps, mut pages, mut engine) = memory(8);
    engine.intervals.clear();
    let mut target = host_tests::resident_fixture(1);
    target.ctx = 1;
    target.surface.base = 0x4000;
    target.surface.bytes = 4096;
    target.colour = true;
    target.dirty = true;
    target.aliases = vec![(0x4000, 0x5000)];
    engine.resident = Some(target);
    assert_eq!(engine.pending_aliases(&maps, 2), [(0x8000, 0x9000)]);
    assert!(engine.needs_memory_read(&maps, 2, 0x8008, 4));
    let guard = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    let mut word = [99; 4];
    assert!(maps.read(&guard, 2, 0x8008, &mut word).is_err());
    assert_eq!(word, [99; 4]);
    maps.create(3).unwrap();
    maps.map(
        3,
        Map {
            va: 0x4000,
            size: 4096,
            attr: GPU_READ | GPU_WRITE,
            backing: 7,
            backing_offset: 0,
        },
    )
    .unwrap();
    assert!(engine.pending_aliases(&maps, 3).is_empty());
    assert!(
        !engine.needs_memory_read(&maps, 3, 0x4008, 4),
        "equal virtual addresses in different backings are independent"
    );
}

#[test]
fn central_cpu_reads_and_refreshes_block_sealed_physical_output_before_touching_bytes() {
    let (maps, mut pages, engine) = memory(8);
    let mut guarded = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    for refresh in [false, true] {
        guarded.reset(
            engine.pending_physical(&maps).unwrap(),
            engine.in_flight_physical(),
        );
        let mut bytes = [99; 16];
        let result = if refresh {
            maps.read_changed(&guarded, 2, 0x8000, &mut bytes)
                .map(|_| ())
        } else {
            maps.read(&guarded, 2, 0x8000, &mut bytes)
        };
        assert!(result.is_err());
        assert_eq!(
            bytes, [99; 16],
            "no partial snapshot may precede completion"
        );
        assert!(guarded.inner.reads.borrow().is_empty());
        assert!(guarded.blocked());
    }
    // Completion updates the same live guard, including one installed before
    // an attachment-switch seal was recorded during this preparation attempt.
    guarded.reset(vec![], vec![]);
    let mut bytes = [99; 4];
    maps.read(&guarded, 2, 0x8000, &mut bytes).unwrap();
    assert_ne!(bytes, [99; 4]);
}
#[test]
fn central_guard_rejects_a_late_fragment_without_reading_an_independent_prefix() {
    let (mut maps, mut pages, engine) = memory(8);
    maps.unmap(2, 0x8000, 4096).unwrap();
    for (va, backing_offset, size) in [(0x8000, 0, 8), (0x8008, 8, 4088)] {
        maps.map(
            2,
            Map {
                va,
                size,
                attr: GPU_READ | GPU_WRITE,
                backing: 3,
                backing_offset,
            },
        )
        .unwrap();
    }
    let guarded = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    let mut bytes = [99; 16];
    assert!(maps.read_changed(&guarded, 2, 0x8000, &mut bytes).is_err());
    assert_eq!(bytes, [99; 16]);
    assert!(guarded.inner.reads.borrow().is_empty());
}
#[test]
fn mid_preparation_completion_invalidates_the_attachment_commit_even_without_a_blocked_read() {
    let reads = std::sync::Arc::new(draw_backing::PreparationEpoch::default());
    let epoch = reads.begin();
    assert!(!reads.invalidated(epoch));
    reads.completed();
    assert!(
        reads.invalidated(epoch),
        "the prepared depth LOAD must be rebuilt before recording"
    );
    let next = reads.begin();
    assert!(!reads.invalidated(next));
}

#[test]
fn completion_faults_survive_preparation_invalidation_and_cannot_be_retried_away() {
    let reads = draw_backing::PreparationEpoch::default();
    let epoch = reads.begin();
    reads.completed();
    let earlier = Fault::packet(0x1234, "earlier shader fault");
    reads.failed(&earlier);
    reads.failed(&Fault::packet(0x5678, "later CPU error"));
    assert!(reads.invalidated(epoch));
    assert_eq!(reads.take_fault(), Some(earlier));
}

#[test]
fn nested_attempts_do_not_clear_an_outer_blocked_read() {
    let (maps, mut pages, engine) = memory(8);
    let guarded = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    assert!(maps.read(&guarded, 2, 0x8008, &mut [0; 4]).is_err());
    engine.preparation_epoch.begin();
    assert!(guarded.blocked());
}

#[test]
fn native_only_intervals_keep_logical_dependencies_without_claiming_a_guest_ram_write() {
    let (maps, mut pages, mut engine) = memory(8);
    engine.intervals[0].keep_native = true;
    pages.forbidden = (u64::MAX - 4, 4);
    let guarded = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    assert!(engine.sealed_overlap(&maps, 2, 0x8008, 4));
    assert!(engine.needs_memory_read(&maps, 2, 0x8008, 4));
    assert!(!engine.publication_overlap(&maps, 2, 0x8008, 4));
    // CPU freshness checks deliberately inspect RAM, comparing it with the
    // native version's original LOAD baseline to detect external CPU edits.
    assert!(!guarded
        .baseline_unchanged(&maps, 2, 0x8008, &[0; 4])
        .unwrap());
    assert!(
        !guarded.blocked(),
        "boolean baseline checks cannot request publication"
    );
    assert!(maps.read(&guarded, 2, 0x8008, &mut [0; 4]).is_err());
}

#[test]
fn terminal_completion_fault_does_not_belong_to_a_future_preparation() {
    let epoch = draw_backing::PreparationEpoch::default();
    epoch.failed(&Fault::packet(
        0x1234,
        "terminal shader fault already delivered",
    ));
    assert_eq!(
        epoch.take_fault(),
        None,
        "no active preparation owns this fault"
    );
    epoch.begin();
    assert_eq!(epoch.take_fault(), None);
}

#[test]
fn submit_end_clears_preparation_faults_on_error_cleanup() {
    let mut engine = DrawEngine::default();
    engine.begin_submit();
    engine.preparation_epoch.begin();
    engine
        .preparation_epoch
        .failed(&Fault::packet(0x1234, "failed preparation"));
    engine.end_submit();
    assert_eq!(engine.preparation_epoch.take_fault(), None);
}

#[test]
fn immediate_htile_cp_alias_keeps_the_colour_publication_boundary() {
    let (maps, _, mut engine) = memory(8);
    engine.intervals.clear();
    let mut target = host_tests::resident_fixture(1);
    target.ctx = 1;
    target.surface.base = 0x4000;
    target.surface.bytes = 4;
    target.dirty = true;
    target.deferred = false;
    // The already-published metadata aliases are outside the colour allocation.
    target.aliases = vec![(0x4000, 0x4004), (0x4800, 0x4810)];
    engine.resident = Some(target);
    assert!(engine.needs_memory_read(&maps, 1, 0x4800, 4));
    assert!(!engine.needs_memory_read(&maps, 2, 0x4800, 4));
}

#[test]
fn baseline_alias_of_submitted_publication_blocks_before_any_read_and_retries_completed_bytes() {
    let (maps, mut pages, mut engine) = memory(8);
    engine.intervals[0].submitted = true;
    let mut guarded = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    // The complete range includes an independent prefix. It must not be read
    // before the late in-flight fragment is discovered through another context.
    assert!(guarded
        .baseline_unchanged(&maps, 2, 0x8000, &[0; 16])
        .is_err());
    assert!(guarded.blocked());
    assert_eq!(guarded.blocked_consumer(), "baseline_in_flight");
    assert!(guarded.inner.reads.borrow().is_empty());
    // This is the existing preparation unwind, cancellation, join, retry order.
    // The unfinished draw is empty here; earlier submitted owners stay intact.
    engine.cancel_failed_draw(&maps, guarded.inner).unwrap();
    assert!(engine.intervals[0].submitted);
    assert!(guarded.inner.reads.borrow().is_empty());
    // Model the join's completed publication, then refresh both range lists.
    engine.intervals.clear();
    guarded.inner.forbidden = (u64::MAX - 4, 4);
    guarded.inner.pages.write(3, 0, &[17; 16]).unwrap();
    guarded.reset(
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    assert!(guarded
        .baseline_unchanged(&maps, 2, 0x8000, &[17; 16])
        .unwrap());
    assert!(!guarded.blocked());
    assert_eq!(*guarded.inner.reads.borrow(), [(0, 16)]);
}

#[test]
fn baseline_guard_distinguishes_sealed_submitted_native_and_disjoint_ranges() {
    for (submitted, native, blocked) in [
        (false, false, false),
        (true, false, true),
        (false, true, false),
    ] {
        let (maps, mut pages, mut engine) = memory(8);
        engine.intervals[0].submitted = submitted;
        engine.intervals[0].keep_native = native;
        pages.forbidden = (u64::MAX - 4, 4);
        let guard = DrawBacking::new(
            &mut pages,
            engine.pending_physical(&maps).unwrap(),
            engine.in_flight_physical(),
        );
        assert!(guard.baseline_unchanged(&maps, 2, 0x8010, &[0; 4]).unwrap());
        assert_eq!(
            guard.baseline_unchanged(&maps, 2, 0x8008, &[0; 4]).is_err(),
            blocked
        );
        assert_eq!(guard.blocked(), blocked);
        assert_eq!(guard.generation(3, 8, 4).unwrap(), None);
        let mut skipped = [99; 4];
        guard.mirror().read(3, 8, &mut skipped).unwrap();
        assert_eq!(skipped, [99; 4]);
    }
}

#[test]
fn baseline_preflight_rejects_a_late_map_fragment_without_reading_the_prefix() {
    let (mut maps, mut pages, mut engine) = memory(8);
    engine.intervals[0].submitted = true;
    maps.unmap(2, 0x8000, 4096).unwrap();
    for (va, backing_offset, size) in [(0x8000, 0, 8), (0x8008, 8, 4088)] {
        maps.map(
            2,
            Map {
                va,
                size,
                attr: GPU_READ | GPU_WRITE,
                backing: 3,
                backing_offset,
            },
        )
        .unwrap();
    }
    let guard = DrawBacking::new(
        &mut pages,
        engine.pending_physical(&maps).unwrap(),
        engine.in_flight_physical(),
    );
    assert!(guard
        .baseline_unchanged(&maps, 2, 0x8000, &[0; 16])
        .is_err());
    assert!(guard.inner.reads.borrow().is_empty());
    assert_eq!(guard.blocked_consumer(), "baseline_in_flight");
}

#[test]
fn signalled_interval_resolution_invalidates_preparation_without_a_fence_wait() {
    let epoch = draw_backing::PreparationEpoch::default();
    let attempt = epoch.begin();
    let before = opgpu_vulkan::PhaseStats {
        fence_waits: 7,
        resolved_intervals: 4,
        ..Default::default()
    };
    epoch.joined(before, before);
    assert!(!epoch.invalidated(attempt));
    epoch.joined(
        before,
        opgpu_vulkan::PhaseStats {
            resolved_intervals: 5,
            ..before
        },
    );
    assert!(
        epoch.invalidated(attempt),
        "a signalled join must rebuild prepared attachments"
    );
    let next = epoch.begin();
    epoch.joined(
        before,
        opgpu_vulkan::PhaseStats {
            fence_waits: 8,
            ..before
        },
    );
    assert!(
        epoch.invalidated(next),
        "immediate fence waits still invalidate"
    );
}

#[test]
fn resident_disabled_batching_and_resolution_never_submit_eagerly() {
    for (mode, batching, resolving) in [
        (GpuMode::Resident, true, false),
        (GpuMode::Faithful, false, false),
        (GpuMode::Faithful, true, true),
    ] {
        let (_, _, mut engine) = memory(8);
        engine.mode = mode;
        engine.batching = batching;
        engine.resolving_intervals = resolving;
        engine.eager_submit = opgpu_vulkan::EagerSubmit::All;
        assert!(!engine.eager_submission_allowed());
        engine.try_submit_sealed();
        assert!(!engine.intervals[0].submitted);
        assert!(engine.in_flight_physical().is_empty());
    }
    let (_, _, mut engine) = memory(8);
    engine.batching = true;
    engine.eager_submit = opgpu_vulkan::EagerSubmit::Idle;
    assert!(engine.eager_submission_allowed());
    engine.eager_submit = opgpu_vulkan::EagerSubmit::Off;
    assert!(!engine.eager_submission_allowed());
}

#[test]
#[cfg(debug_assertions)]
fn draw_engine_submit_boundaries_reject_an_unjoined_interval() {
    for begin in [false, true] {
        let (_, _, mut engine) = memory(8);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if begin {
                engine.begin_submit();
            } else {
                engine.end_submit();
            }
        }))
        .is_err());
        engine.intervals.clear();
        engine.begin_submit();
        engine.end_submit();
    }
}

#[test]
fn eager_pin_failures_never_submit_and_preserve_pins_of_the_older_prefix() {
    use std::cell::{Cell, RefCell};
    for failure in [Some(2), Some(3), None] {
        let pinned = RefCell::new(vec![1]);
        let submitted = Cell::new(0);
        let result = with_submission_pins(
            &[1],
            [1, 2, 2, 3].into_iter(),
            |token| {
                if failure == Some(token) {
                    return Err("pin refused".into());
                }
                pinned.borrow_mut().push(token);
                Ok(())
            },
            |token| pinned.borrow_mut().retain(|&t| t != token),
            || {
                submitted.set(submitted.get() + 1);
                3
            },
        );
        match failure {
            Some(_) => {
                assert!(result.is_none());
                assert_eq!(submitted.get(), 0);
                assert_eq!(*pinned.borrow(), [1]);
            }
            None => {
                assert_eq!(result, Some((3, vec![2, 3])));
                assert_eq!(submitted.get(), 1);
                assert_eq!(*pinned.borrow(), [1, 2, 3]);
            }
        }
    }
}

#[test]
fn certified_imports_keep_sealed_cpu_read_barriers_and_refresh_after_completion() {
    use crate::mirror::{Mirror, MirrorStats};
    let (maps, mut pages, mut engine) = memory(8);
    // Keep a native-only producer too: import certification does not grant a
    // CPU snapshot of either kind of retained interval.
    for (submitted, native) in [(false, false), (false, true), (true, false), (true, true)] {
        engine.intervals[0].submitted = submitted;
        engine.intervals[0].keep_native = native;
        let mut mirror = Mirror::layout_with_probe(
            &maps,
            2,
            None,
            |_, off, _| Some(0x80000000 + off),
            |_, _| panic!("import"),
        )
        .unwrap_or_else(|_| panic!("synthetic imports"));
        let mut stats = MirrorStats::default();
        let mut guarded = DrawBacking::new(
            &mut pages,
            engine.pending_physical(&maps).unwrap(),
            engine.in_flight_physical(),
        );
        let selected = [(0x8008, 0x800c)];
        assert!(mirror
            .refresh_ranges(&maps, &guarded.mirror(), 2, Some(&selected), &mut stats)
            .unwrap_or_else(|_| panic!("certified refresh"))
            .is_empty());
        assert_eq!(stats.certification_hits, 1);
        assert_eq!(
            (stats.residency_walk_pages, stats.refresh_walk_pieces),
            (0, 0)
        );
        assert!(mirror.imports_cover(&selected));
        assert!(engine.sealed_overlap(&maps, 2, 0x8008, 4));
        assert!(!guarded.blocked());
        let mut word = [99; 4];
        assert!(maps.read(&guarded, 2, 0x8008, &mut word).is_err());
        assert_eq!(word, [99; 4]);
        assert!(guarded.blocked());
        assert!(guarded.inner.reads.borrow().is_empty());
        // Model completion's CPU-visible publication through the physical
        // alias, then refresh the same certified selection before a host read.
        guarded.inner.pages.write(3, 8, &[71; 4]).unwrap();
        guarded.inner.forbidden = (u64::MAX - 4, 4);
        guarded.reset(vec![], vec![]);
        mirror
            .refresh_ranges(&maps, &guarded.mirror(), 2, Some(&selected), &mut stats)
            .unwrap_or_else(|_| panic!("refresh after publication"));
        assert_eq!(stats.certification_hits, 2);
        maps.read(&guarded, 2, 0x8008, &mut word).unwrap();
        assert_eq!(word, [71; 4]);
        guarded.inner.forbidden = (8, 4);
        guarded.inner.reads.borrow_mut().clear();
    }
}

#[test]
fn mixed_residency_excludes_the_adjacent_active_target_from_sealed_dependencies() {
    use crate::mirror::{Mirror, MirrorStats, PAGE};
    for submitted in [false, true] {
        for native in [false, true] {
            let (mut maps, mut pages, mut engine) = memory(8);
            maps.map(
                2,
                Map {
                    va: 0x9000,
                    size: PAGE as u64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 3,
                    backing_offset: PAGE as u64,
                },
            )
            .unwrap();
            pages.pages.insert(3, PAGE as u64, vec![41; PAGE]).unwrap();
            engine.intervals[0].spans = vec![(3, 0, PAGE)];
            engine.intervals[0].submitted = submitted;
            engine.intervals[0].keep_native = native;
            let mut target = host_tests::resident_fixture(2);
            target.ctx = 2;
            target.surface.base = 0x9000;
            target.surface.bytes = PAGE as u64;
            target.colour = true;
            target.dirty = true;
            target.aliases = vec![(0x9000, 0xa000)];
            engine.resident = Some(target);

            let mut mirror = Mirror::layout_with_probe(
                &maps,
                2,
                None,
                |_, off, _| (off < PAGE as u64).then_some(0x80000000 + off),
                |_, _| {},
            )
            .unwrap_or_else(|_| panic!("mixed resident mirror"));
            let mut stats = MirrorStats::default();
            let both = [(0x8000, 0xa000)];
            let copied = [(0x9000, 0xa000)];
            // Seed B's copied LOAD baseline before its GPU writes. A is an
            // imported sealed output and must never be snapshotted by the CPU.
            mirror
                .refresh_ranges(&maps, &pages, 2, Some(&copied), &mut stats)
                .unwrap_or_else(|_| panic!("copied baseline"));
            assert!(!mirror.imports_cover(&both));
            assert_eq!(engine.pending_aliases(&maps, 2), both);
            assert!(engine.sealed_overlap(&maps, 2, 0x8000, 2 * PAGE as u64));
            let guarded = DrawBacking::new(
                &mut pages,
                engine.pending_physical(&maps).unwrap(),
                engine.in_flight_physical(),
            );
            let baseline = mirror.bytes.clone();
            let addresses = mirror.addresses.clone();
            // Cold and cached aliases, bounded and full-MAP shader reads, all
            // use the same selector as the copied_mirror_payload draw branch.
            for ranges in [Some(both.as_slice()), None, Some(both.as_slice())] {
                mirror
                    .refresh_ranges(&maps, &guarded.mirror(), 2, ranges, &mut stats)
                    .unwrap_or_else(|_| panic!("pending mirror refresh"));
                let dependencies = engine.sealed_read_dependencies(&maps, 2, ranges);
                assert!(
                    mirror.imports_cover(&dependencies),
                    "copied_mirror_payload must not wait for the active copied target"
                );
                assert_eq!(dependencies, [(0x8000, 0x9000)]);
                assert_eq!(mirror.bytes, baseline, "copied LOAD bytes stay identical");
                assert_eq!(
                    mirror.addresses, addresses,
                    "shader bindings stay identical"
                );
                assert!(!guarded.blocked());
            }
            assert!(engine
                .sealed_read_dependencies(&maps, 2, Some(&copied))
                .is_empty());
            // Once B is sealed too, its copied bytes still require completion.
            engine.intervals[0].spans.push((3, PAGE as u64, PAGE));
            let dependencies = engine.sealed_read_dependencies(&maps, 2, Some(&both));
            assert_eq!(dependencies, both);
            assert!(!mirror.imports_cover(&dependencies));
            // The import proof never grants a CPU read of sealed A.
            assert!(maps.read(&guarded, 2, 0x8008, &mut [0; 4]).is_err());
            assert!(guarded.blocked());
        }
    }
}

#[test]
fn certified_switch_cannot_mark_pending_copies_current_in_mixed_or_copied_selections() {
    use crate::mirror::{Mirror, MirrorStats, PAGE};
    for (tracked, submitted) in [(false, false), (false, true), (true, false), (true, true)] {
        for mixed in [false, true] {
            let (mut maps, mut pages, mut engine) = memory(PAGE as u64 + 8);
            engine.intervals[0].submitted = submitted;
            pages.tracked = tracked;
            maps.map(
                2,
                Map {
                    va: 0x9000,
                    size: PAGE as u64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 3,
                    backing_offset: PAGE as u64,
                },
            )
            .unwrap();
            pages.pages.insert(3, PAGE as u64, vec![41; PAGE]).unwrap();
            let mut mirror = Mirror::layout_with_probe(
                &maps,
                2,
                None,
                |_, off, _| (off < PAGE as u64).then_some(0x80000000 + off),
                |_, _| {},
            )
            .unwrap_or_else(|_| panic!("mixed resident mirror"));
            let mut stats = MirrorStats {
                profile_comparisons: true,
                ..Default::default()
            };
            let mut guarded = DrawBacking::new(
                &mut pages,
                engine.pending_physical(&maps).unwrap(),
                engine.in_flight_physical(),
            );
            let imported = [(0x8000, 0x8004)];
            let copied = [(0x9008, 0x900c)];
            let both = [imported[0], copied[0]];
            let selected = if mixed { &both[..] } else { &copied[..] };
            assert!(!mirror.imports_cover(&copied));
            assert!(engine.sealed_overlap(&maps, 2, 0x9008, 4));
            mirror
                .refresh_ranges(&maps, &guarded.mirror(), 2, Some(selected), &mut stats)
                .unwrap_or_else(|_| panic!("pending copy refresh"));
            assert_eq!(stats.certification_hits, 0);
            assert_eq!(stats.certification_miss_not_imported, 1);
            assert_eq!(stats.compared_pieces, 1);
            assert!(
                !guarded.blocked(),
                "mirror copies only disjoint physical bytes"
            );
            // This import-only hit must clear copy pins without advancing any
            // copy's version or establishing a mirror-wide clean revision.
            mirror
                .refresh_ranges(&maps, &guarded.mirror(), 2, Some(&imported), &mut stats)
                .unwrap_or_else(|_| panic!("certified switch"));
            assert_eq!(stats.certification_hits, 1);
            guarded.inner.forbidden = (u64::MAX - 4, 4);
            guarded
                .inner
                .pages
                .write(3, PAGE as u64 + 8, &[73; 4])
                .unwrap();
            guarded.reset(vec![], vec![]);
            // A certified hit *after* publication must not stamp the new
            // backing revision onto the stale, partly omitted copied page.
            mirror
                .refresh_ranges(&maps, &guarded.mirror(), 2, Some(&imported), &mut stats)
                .unwrap_or_else(|_| panic!("certified switch after publication"));
            let published_selection = if mixed { Some(selected) } else { None };
            mirror
                .refresh_ranges(&maps, &guarded.mirror(), 2, published_selection, &mut stats)
                .unwrap_or_else(|_| panic!("published copy refresh"));
            assert_eq!(stats.compared_pieces, 2);
            let mut bases = [None; crate::buffer_ranges::SLOTS];
            bases[0] = Some(0x9008);
            let table = mirror.buffer_table(&bases, &[]);
            let lo = u64::from(table[0]) | (u64::from(table[1]) << 32);
            let offset = u64::from(table[4]) | (u64::from(table[5]) << 32);
            let at = (offset + 0x9008 - lo) as usize;
            assert_eq!(
                &mirror.bytes[at..at + 4],
                &[73; 4],
                "tracked={tracked} mixed={mixed}"
            );
            assert_eq!(stats.layout_reused_pieces, 2);
        }
    }
}

#[test]
fn certified_imports_keep_baseline_join_until_signalled_publications_are_resolved() {
    use crate::mirror::{Mirror, MirrorStats};
    for tracked in [false, true] {
        let (mut maps, mut pages, mut engine) = memory(8);
        pages.tracked = tracked;
        engine.intervals[0].submitted = true;
        // Make the in-flight dependency a late fragment through a physical
        // alias: even the independent prefix must remain unread before joining.
        maps.unmap(2, 0x8000, 4096).unwrap();
        for (va, backing_offset, size) in [(0x8000, 0, 8), (0x8008, 8, 4088)] {
            maps.map(
                2,
                Map {
                    va,
                    size,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 3,
                    backing_offset,
                },
            )
            .unwrap();
        }
        let mut mirror = Mirror::layout_with_probe(
            &maps,
            2,
            None,
            |_, off, _| Some(0x80000000 + off),
            |_, _| panic!("import"),
        )
        .unwrap_or_else(|_| panic!("synthetic imports"));
        let mut stats = MirrorStats::default();
        let selected = [(0x8000, 0x8010)];
        let mut guarded = DrawBacking::new(
            &mut pages,
            engine.pending_physical(&maps).unwrap(),
            engine.in_flight_physical(),
        );
        let attempt = engine.preparation_epoch.begin();
        let before = opgpu_vulkan::PhaseStats::default();
        // A signalled fence (and even backend observation) cannot remove the
        // runtime publication dependency. Only forward resolution resets it.
        for _ in 0..2 {
            mirror
                .refresh_ranges(&maps, &guarded.mirror(), 2, Some(&selected), &mut stats)
                .unwrap_or_else(|_| panic!("certified refresh"));
            assert!(guarded
                .baseline_unchanged(&maps, 2, 0x8000, &[0; 16])
                .is_err());
            assert_eq!(guarded.blocked_consumer(), "baseline_in_flight");
            assert!(guarded.inner.reads.borrow().is_empty());
            assert_eq!(guarded.generation(3, 8, 4).unwrap(), None);
            assert_eq!(guarded.mirror().revision(), None);
            engine.preparation_epoch.joined(before, before);
            assert!(!engine.preparation_epoch.invalidated(attempt));
        }
        engine.cancel_failed_draw(&maps, guarded.inner).unwrap();
        assert!(engine.intervals[0].submitted);
        assert!(guarded.inner.reads.borrow().is_empty());
        // Forward resolution publishes through the producer's physical alias.
        guarded.inner.pages.write(3, 0, &[71; 16]).unwrap();
        guarded.inner.forbidden = (u64::MAX - 4, 4);
        engine.intervals.clear();
        engine.preparation_epoch.joined(
            before,
            opgpu_vulkan::PhaseStats {
                resolved_intervals: 1,
                ..before
            },
        );
        assert!(engine.preparation_epoch.invalidated(attempt));
        guarded.reset(
            engine.pending_physical(&maps).unwrap(),
            engine.in_flight_physical(),
        );
        mirror
            .refresh_ranges(&maps, &guarded.mirror(), 2, Some(&selected), &mut stats)
            .unwrap_or_else(|_| panic!("certified refresh after resolution"));
        assert!(guarded
            .baseline_unchanged(&maps, 2, 0x8000, &[71; 16])
            .unwrap());
        assert!(!guarded
            .baseline_unchanged(&maps, 2, 0x8000, &[0; 16])
            .unwrap());
        let mut word = [0; 4];
        maps.read(&guarded, 2, 0x8008, &mut word).unwrap();
        assert_eq!(word, [71; 4]);
        assert_eq!(stats.certification_hits, 3);
        assert_eq!(
            (stats.residency_walk_pages, stats.refresh_walk_pieces),
            (0, 0)
        );
        assert!(!guarded.blocked());
        engine.preparation_epoch.take_fault();
    }
}
