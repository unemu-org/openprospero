// SPDX-License-Identifier: BSD-2-Clause
//! Actual code reads must be protected before decoding can classify the bytes.
use super::*;
use crate::{Map, PageImages, GPU_READ, GPU_WRITE};
use std::cell::RefCell;
struct Reads {
    pages: PageImages,
    forbidden: (u64, usize),
    reads: RefCell<Vec<(u64, usize)>>,
}
impl Backing for Reads {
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
        spans: vec![(3, forbidden, 4)],
    });
    (maps, pages, engine)
}
#[test]
fn geometric_code_reads_shrink_before_touching_a_pending_tail_through_another_va() {
    let (maps, mut pages, engine) = memory(12);
    // The old 16 KiB window overlaps, but the reachable program ends first.
    assert!(engine.needs_memory_read(&maps, 2, 0x8000, 16384));
    let guarded = DrawBacking::new(&mut pages, engine.pending_physical(&maps).unwrap());
    assert!(engine
        .read_current_program(&maps, &guarded, 2, 0x8000, Kind::Shader)
        .is_ok());
    assert_eq!(*pages.reads.borrow(), [(0, 4), (4, 4), (8, 4)]);
}
#[test]
fn an_actual_instruction_dependency_is_reported_without_reading_stale_code() {
    let (maps, mut pages, engine) = memory(8);
    let guarded = DrawBacking::new(&mut pages, engine.pending_physical(&maps).unwrap());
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
    let guard = DrawBacking::new(&mut pages, engine.pending_physical(&maps).unwrap());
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
    let mut guarded = DrawBacking::new(&mut pages, engine.pending_physical(&maps).unwrap());
    for refresh in [false, true] {
        guarded.reset(engine.pending_physical(&maps).unwrap());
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
    guarded.reset(vec![]);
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
    let guarded = DrawBacking::new(&mut pages, engine.pending_physical(&maps).unwrap());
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
    let guarded = DrawBacking::new(&mut pages, engine.pending_physical(&maps).unwrap());
    assert!(maps.read(&guarded, 2, 0x8008, &mut [0; 4]).is_err());
    engine.preparation_epoch.begin();
    assert!(guarded.blocked());
}

#[test]
fn native_only_intervals_keep_logical_dependencies_without_claiming_a_guest_ram_write() {
    let (maps, mut pages, mut engine) = memory(8);
    engine.intervals[0].keep_native = true;
    pages.forbidden = (u64::MAX - 4, 4);
    let guarded = DrawBacking::new(&mut pages, engine.pending_physical(&maps).unwrap());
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
