// SPDX-License-Identifier: BSD-2-Clause
use super::*;
#[path = "../tests/support/shared_ram.rs"]
mod shared_ram;

#[test]
fn deferred_launch_prefix_covers_status_and_both_sgpr_banks() {
    // Status uses bytes 0..4; shader push pointers locate VS at 16 and PS at 80.
    // The final SGPR ends at byte 144, with no page-table use of this prefix.
    assert_eq!(launch_prefix_bytes(true), 144);
    assert_eq!(launch_prefix_bytes(false), 16384);
    assert_eq!(launch_prefix_bytes(true) % 8, 0);
    assert_eq!(
        launch_prefix_bytes(false) - launch_prefix_bytes(true),
        16240
    );
}

#[test]
fn draw_phase_marks_are_disabled_until_profiling_is_enabled() {
    let mut engine = DrawEngine::default();
    engine.begin_submit();
    assert!(engine.prep_mark().is_none());
    assert!(engine.other_mark().is_none());
    assert_eq!(engine.phase_clock().elapsed(), std::time::Duration::ZERO);
    engine.prep_finish(None, PrepPhase::State);
    engine.finish_other(None, 0);
    assert_eq!(engine.other_stats(), [0; 8]);
    engine.profile_sync = true;
    engine.profile_other = true;
    engine.begin_submit();
    assert!(engine.prep_mark().is_some());
    assert!(engine.other_mark().is_some());
}

#[test]
#[ignore = "requires headless Vulkan; resident consumer recording must apply the idle submission policy"]
fn resident_consumer_submits_at_seal_without_an_eager_offer() {
    let mut engine = DrawEngine {
        mode: GpuMode::Resident,
        batching: true,
        eager_submit: opgpu_vulkan::EagerSubmit::Bounded,
        profile_sync: true,
        ..Default::default()
    };
    engine.preparation_profile.set_enabled(true);
    let gpu = engine.create_gpu().unwrap_or_else(|error| match error {
        DrawError::Fault(fault) => panic!("create GPU: {fault:?}"),
        DrawError::Skip(reason) => panic!("create GPU: {reason}"),
    });
    gpu.set_deferred(true);
    gpu.load_target(1, 1, &[19, 23, 29, 255]).unwrap();
    gpu.seal_interval(0, [None, None], None, true).unwrap();
    engine.gpu = Some(gpu);
    engine.intervals.push(DrawInterval {
        target: host_tests::resident_fixture(0),
        depth: None,
        pending: Vec::new(),
        reason: "attachment_switch",
        keep_native: true,
        outputs: [None, None],
        spans: Vec::new(),
        submitted: false,
        gpu_writes: None,
    });
    engine.try_submit_sealed();
    assert_eq!(engine.phase_stats().queue_submissions, 0);
    engine
        .complete_intervals(
            "submit_end",
            &Mappings::default(),
            &mut crate::PageImages::default(),
        )
        .unwrap();
    let stats = engine.phase_stats();
    assert_eq!(stats.queue_submissions, 1);
    assert_eq!(stats.idle_submits, 1);
    assert_eq!(stats.seals_idle, 1);
    assert_eq!(stats.seals_busy, 0);
    assert!(engine.intervals.is_empty());
}

#[test]
#[ignore = "requires headless Vulkan; draw preparation retries a pending seal before another seal or join"]
fn draw_preparation_submits_pending_sealed_work_without_publishing_it() {
    let mut engine = DrawEngine {
        mode: GpuMode::Faithful,
        batching: true,
        eager_submit: opgpu_vulkan::EagerSubmit::Bounded,
        ..Default::default()
    };
    let gpu = opgpu_vulkan::Vk::new().unwrap();
    gpu.set_deferred(true);
    gpu.load_target(1, 1, &[19, 23, 29, 255]).unwrap();
    gpu.seal_interval(4, [None, None], None, false).unwrap();
    engine.gpu = Some(gpu);
    engine.intervals.push(DrawInterval {
        target: host_tests::resident_fixture(0),
        depth: None,
        pending: Vec::new(),
        reason: "acquire_mem",
        keep_native: false,
        outputs: [None, None],
        spans: vec![(3, 0, 4)],
        submitted: false,
        gpu_writes: None,
    });
    let regs = opgpu_pm4::ShadowRegs::new();
    let d = state::derive(
        &regs,
        &PacketState::default(),
        DrawPacket {
            kind: DrawKind::Auto,
            count: 0,
            initiator: 2,
            predicate: false,
        },
    );
    // Even an empty draw offers the pending seal before any input reads. It
    // cannot itself produce a seal or force a host-consumer boundary.
    assert!(matches!(
        engine.run(
            &Mappings::default(),
            &mut crate::PageImages::default(),
            1,
            &regs,
            &d
        ),
        Err(DrawError::Skip("skipped_empty_draw"))
    ));
    assert!(engine.intervals[0].submitted);
    assert_eq!(engine.in_flight_physical(), [(3, 0, 4)]);
    assert_eq!(engine.phase_stats().queue_submissions, 1);
    assert_eq!(engine.phase_stats().fence_waits, 0);
    assert_eq!(engine.phase_stats().resolved_intervals, 0);
    assert!(engine.eager_pins.is_empty());
    let completed = engine
        .gpu
        .as_ref()
        .unwrap()
        .complete_for_host_consumer()
        .unwrap();
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].pixels, [19, 23, 29, 255]);
    engine.intervals.clear();
}

// Directly exercises the production MAP/capability/view path. Pixel, label and
// fault-prefix equivalence is additionally covered by the interval goldens and
// public host-import differentials, which run through the complete executor.
#[test]
#[ignore = "requires MoltenVK host import; production read/write view reuse and authority changes"]
fn writable_import_cache_revalidates_capabilities_aliases_and_replaced_files() {
    use crate::{Map, GPU_READ, GPU_WRITE};
    let gpu = opgpu_vulkan::Vk::new().unwrap();
    assert!(gpu.host_import_probe().unwrap().contains("supported=true"));
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.create(2).unwrap();
    let data = vec![(0, 0, vec![17; 32768])];
    let mut backing = shared_ram::SharedRam::new(&data, 65536).unwrap();
    for ctx in [1, 2] {
        for (n, off) in [0, 8192, 16384].into_iter().enumerate() {
            maps.map(
                ctx,
                Map {
                    va: 0x1000 + n as u64 * 4096,
                    size: 4096,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 0,
                    backing_offset: off,
                },
            )
            .unwrap();
        }
    }
    let get = |b: &_, write| {
        import_range(&maps, b, &gpu, 1, 0x1000, 12288, write)
            .unwrap()
            .unwrap()
    };
    let first = get(&backing, false);
    let before = gpu.host_import_stats();
    assert_eq!(get(&backing, true), first);
    assert_eq!(
        gpu.host_import_stats().read_view_hits,
        before.read_view_hits + 1
    );
    gpu.begin_submit();
    gpu.end_submit();
    backing.write(0, 0, &[91; 4]).unwrap();
    assert_eq!(
        get(&backing, true),
        first,
        "bytes do not change address identity"
    );
    assert_eq!(gpu.host_import_stats().active_views, before.active_views);
    // The same physical assembly in another context can share address metadata
    // only after that context's complete MAP permission checks have succeeded.
    assert_eq!(
        import_range(&maps, &backing, &gpu, 2, 0x1000, 12288, true).unwrap(),
        Some(first)
    );

    struct ReadOnly<'a>(&'a shared_ram::SharedRam);
    impl Backing for ReadOnly<'_> {
        fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
            self.0.shared_regions()
        }
        fn shared_region(&self, id: u32, off: u64, n: usize) -> Option<opgpu_vulkan::SharedRegion> {
            self.0.shared_region(id, off, n)
        }
        fn shared_write_region(
            &self,
            _: u32,
            _: u64,
            _: usize,
        ) -> Result<opgpu_vulkan::SharedRegion, &'static str> {
            Err("test_root_overlap")
        }
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.0.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, out)
        }
        fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
            unreachable!()
        }
    }
    assert!(
        import_range(&maps, &ReadOnly(&backing), &gpu, 1, 0x1000, 12288, true)
            .unwrap()
            .is_none(),
        "a cached read capability cannot bypass root-IB write bookkeeping"
    );
    let replaced = shared_ram::SharedRam::new(&data, 65536).unwrap();
    assert_ne!(get(&replaced, false), first);
    maps.attr(1, 0x1000, 4096, GPU_READ).unwrap();
    assert!(import_range(&maps, &backing, &gpu, 1, 0x1000, 12288, true).is_err());
    maps.unmap(1, 0x2000, 4096).unwrap();
    maps.map(
        1,
        Map {
            va: 0x2000,
            size: 4096,
            attr: GPU_READ | GPU_WRITE,
            backing: 0,
            backing_offset: 0,
        },
    )
    .unwrap();
    assert!(import_range(&maps, &backing, &gpu, 1, 0x1000, 12288, false).unwrap() != Some(first));
    // Even if a read view exists, self-aliasing stores must take ordered CPU
    // publication rather than parallel scatter stores to overlapping words.
    maps.attr(1, 0x1000, 4096, GPU_READ | GPU_WRITE).unwrap();
    assert!(import_range(&maps, &backing, &gpu, 1, 0x1000, 12288, true)
        .unwrap()
        .is_none());
    gpu.retire_import_views();
    assert!(import_range(&maps, &backing, &gpu, 2, 0x1000, 12288, true)
        .unwrap()
        .is_some());
    maps.destroy(2).unwrap();
    assert!(import_range(&maps, &backing, &gpu, 2, 0x1000, 12288, true).is_err());
}
