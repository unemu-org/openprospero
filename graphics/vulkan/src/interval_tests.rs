// SPDX-License-Identifier: BSD-2-Clause
//! Host driver tests of the production join, ownership transitions and failures.
//! Buffer transfers execute at queue submission; rasterization is deliberately inert.
use super::*;
use crate::lifetime_tests::{defer_commands, events, failures, gpu, watch_status, Event};
use ash::vk::Handle;

fn fixture(gpu: &Vk, bad: Option<usize>) -> Buffer<'_> {
    fixture_with_tiling(gpu, bad, None)
}
fn fixture_with_tiling(gpu: &Vk, bad: Option<usize>, tiling: Option<TransferPlan>) -> Buffer<'_> {
    fixture_intervals(gpu, bad, tiling, 3)
}
fn fixture_intervals(
    gpu: &Vk,
    bad: Option<usize>,
    tiling: Option<TransferPlan>,
    count: usize,
) -> Buffer<'_> {
    defer_commands();
    let pixels = tiling.as_ref().map_or(4, |p| p.tiled_bytes());
    let output = count * 4;
    let mut heap = Buffer::scratch(
        gpu,
        output + 4,
        vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
    )
    .unwrap();
    let mut bytes = vec![0; output + 4];
    if let Some(bad) = bad {
        bytes[bad * 4..bad * 4 + 4].copy_from_slice(&1u32.to_le_bytes());
    }
    bytes[output..].copy_from_slice(&99u32.to_le_bytes());
    heap.write(0, &bytes).unwrap();
    gpu.set_deferred(true);
    for i in 0..count {
        let mut draw = super::tests::draw();
        if let Command::Draw {
            status,
            source,
            image,
            ..
        } = &mut draw
        {
            *status = (heap.buffer, (i * 4) as u64);
            *source = vk::Image::from_raw(10);
            *image = *source;
        }
        gpu.lane.batch.lock().unwrap().commands = vec![
            Command::Load {
                front: vk::Image::from_raw(10),
                scratch: vk::Image::from_raw(11),
                initialized: true,
                clear: false,
                width: 1,
                height: 1,
                pixels: vec![0; pixels],
                tiling: tiling.clone(),
            },
            Command::Upload {
                buffer: heap.buffer,
                offset: output as u64,
                bytes: (10 + i as u32).to_le_bytes().to_vec(),
            },
            draw,
            Command::Upload {
                buffer: heap.buffer,
                offset: output as u64,
                bytes: (20 + i as u32).to_le_bytes().to_vec(),
            },
        ];
        gpu.seal_interval(pixels, [None, None], None, false)
            .unwrap();
    }
    gpu.lane.target_cache.lock().unwrap().active = Some(CachedTarget {
        front: CachedImage::take(&mut Objects::new(gpu)),
        scratch: CachedImage::take(&mut Objects::new(gpu)),
        key: target_cache::Key::colour(1, 1),
        initialized: true,
    });
    heap
}
fn group(gpu: &Vk) -> (Vec<std::sync::Arc<SealedInterval>>, JoinGroup) {
    let intervals = gpu.lane.batch.lock().unwrap().sealed.clone();
    let status = Buffer::scratch(
        gpu,
        MAX_INTERVALS * MAX_INTERVAL_DRAWS * 4,
        vk::BufferUsageFlags::TRANSFER_DST
            | vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
    )
    .unwrap()
    .into_cached();
    watch_status(status.memory);
    (
        intervals,
        JoinGroup {
            status,
            ..JoinGroup::default()
        },
    )
}
fn finish(gpu: &Vk, intervals: Vec<std::sync::Arc<SealedInterval>>, mut group: JoinGroup) {
    gpu.observe_intervals(&intervals, &mut group);
    for i in &intervals {
        i.state.lock().unwrap().release(gpu);
    }
    group.release(gpu);
    drop(intervals);
    gpu.discard_batch();
}
fn word(heap: &mut Buffer<'_>) -> u32 {
    let mut word = [0; 4];
    heap.read(12, &mut word).unwrap();
    u32::from_le_bytes(word)
}

#[test]
fn overlapping_uploads_restore_suffix_backwards_before_every_fault_prefix() {
    for flag in [1u32, 2, 4, 8, 0x8000_0000] {
        for bad in [None, Some(0), Some(1), Some(2)] {
            let gpu = gpu();
            let mut heap = fixture(&gpu, bad);
            if let Some(k) = bad {
                heap.write(k * 4, &flag.to_le_bytes()).unwrap();
            }
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(completed.len(), 3);
            for (i, c) in completed.iter().enumerate() {
                assert_eq!(c.cancelled, bad.is_some_and(|bad| i > bad));
                assert_eq!(c.result.first_bad, (bad == Some(i)).then_some(0));
            }
            // Serial reference: the rejected draw retains its preceding upload,
            // and neither its trailing upload nor a later interval can overwrite it.
            assert_eq!(word(&mut heap), bad.map_or(22, |k| 10 + k as u32));
            assert_eq!(
                gpu.phase_stats().fence_waits,
                if let Some(k) = bad { (4 - k) as u64 } else { 1 }
            );
            let origins = gpu.wait_origin_summary();
            assert!(origins.contains("batch.rs:1240@"), "{origins}");
            if let Some(k) = bad {
                assert!(origins.contains("batch.rs:2881@"), "{origins}");
                assert_eq!(origins.contains("batch.rs:1336@"), k < 2, "{origins}");
            }
            assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
            drop(heap);
            gpu.discard_batch();
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn owned_states_keep_commands_and_all_scratch_until_release() {
    let gpu = gpu();
    let heap = fixture(&gpu, None);
    let (intervals, mut group) = group(&gpu);
    assert!(intervals
        .iter()
        .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Sealed)));
    gpu.record_intervals(&intervals, &mut group).unwrap();
    assert_eq!(group.next_status, 3);
    let mut protected = vec![group.status.buffer];
    let mut requests = Vec::new();
    for i in &intervals {
        let state = i.state.lock().unwrap();
        let IntervalState::Recorded(r) = &*state else {
            panic!("not recorded")
        };
        assert!(r._objects.commands.is_some());
        for b in r.scratch.iter().chain([&r.staging, &r.backup, &r.readback]) {
            protected.push(b.buffer);
            let key = b.allocation.as_ref().unwrap().key;
            requests.push((b.size, vk::BufferUsageFlags::from_raw(key.usage)));
        }
    }
    assert!(gpu
        .lane
        .batch
        .lock()
        .unwrap()
        .references_buffer(heap.buffer));
    gpu.submit_recorded(&intervals, &mut group).unwrap();
    assert!(intervals
        .iter()
        .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Submitted(_, 0))));
    assert_eq!(
        events().iter().filter(|e| **e == Event::StatusRead).count(),
        0
    );
    for &(size, usage) in &requests {
        let other = Buffer::scratch(&gpu, size, usage).unwrap();
        assert!(!protected.contains(&other.buffer));
    }
    assert_eq!(gpu.phase_stats().command_lifecycle.commands_returned, 0);
    gpu.observe_intervals(&intervals, &mut group);
    assert_eq!(gpu.phase_stats().command_lifecycle.commands_returned, 0);
    assert_eq!(gpu.phase_stats().command_lifecycle.fences_returned, 0);
    assert!(intervals
        .iter()
        .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Observed(_))));
    let flags = gpu.read_group_status(&mut group, 3).unwrap();
    assert_eq!(
        events().iter().filter(|e| **e == Event::StatusRead).count(),
        1
    );
    let mut completed = vec![];
    for interval in intervals.iter().rev() {
        let mut state = interval.state.lock().unwrap();
        let IntervalState::Observed(r) = &mut *state else {
            unreachable!()
        };
        gpu.process_interval(interval, r, &flags, &mut completed)
            .unwrap();
        for &(size, usage) in &requests {
            let other = Buffer::scratch(&gpu, size, usage).unwrap();
            assert!(
                !protected.contains(&other.buffer),
                "recycled before the join release"
            );
        }
        assert_eq!(gpu.lane.batch.lock().unwrap().sealed.len(), 3);
    }
    finish(&gpu, intervals, group);
    let lifecycle = gpu.phase_stats().command_lifecycle;
    assert_eq!(lifecycle.commands_returned, 3);
    assert_eq!(lifecycle.fences_returned, 1);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn fallback_recycles_each_recording_under_sustained_allocation_pressure() {
    let gpu = gpu();
    let mut heap = fixture(&gpu, None);
    // Establish a persistent budget that admits exactly one live recording.
    // Disable idle retention so returned scratch actually frees that budget.
    *gpu.buffer_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    *gpu.staging_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    let (intervals, group) = group(&gpu);
    let mut probe = gpu
        .record_interval(&intervals[0], &group.status.view(&gpu), 0)
        .unwrap();
    let limit = crate::lifetime_tests::allocated_bytes();
    probe.release(&gpu);
    drop(probe);
    gpu.lane.batch.lock().unwrap().join = Some(group);
    crate::lifetime_tests::memory_limit(limit);
    let completed = gpu.complete_for_host_consumer().unwrap();
    assert_eq!(completed.len(), 3);
    assert!(completed
        .iter()
        .all(|r| !r.cancelled && r.result.first_bad.is_none()));
    assert_eq!(word(&mut heap), 22);
    assert!(events().contains(&Event::Object("memory_pressure", 1)));
    assert_eq!(gpu.phase_stats().fence_waits, 3);
    let ev = events();
    let submits: Vec<_> = ev
        .iter()
        .enumerate()
        .filter_map(|(i, e)| (*e == Event::Submit).then_some(i))
        .collect();
    for pair in submits.windows(2) {
        assert!(ev[pair[0]..pair[1]]
            .iter()
            .any(|e| matches!(e, Event::Object("command_pool" | "command_pool_reset", _))));
    }
    crate::lifetime_tests::memory_limit(usize::MAX);
    drop(intervals);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn prefix_replay_reuses_transients_but_keeps_ticket_staging_until_release() {
    let gpu = gpu();
    let mut heap = fixture(&gpu, Some(0));
    gpu.lane.batch.lock().unwrap().sealed.truncate(1);
    // Keep the speculative and prefix staging in the same capacity class.
    // The trailing upload is irrelevant to this allocation regression.
    let interval = gpu.lane.batch.lock().unwrap().sealed.pop().unwrap();
    let mut interval = std::sync::Arc::try_unwrap(interval).ok().unwrap();
    interval.commands.pop();
    gpu.lane
        .batch
        .lock()
        .unwrap()
        .sealed
        .push(std::sync::Arc::new(interval));
    let (intervals, mut group) = group(&gpu);
    // Recovery's private status is the only scratch class not used by the
    // original recording (which writes the larger group's status buffer).
    drop(
        Buffer::scratch(
            &gpu,
            4,
            vk::BufferUsageFlags::TRANSFER_DST
                | vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )
        .unwrap(),
    );
    gpu.record_intervals(&intervals, &mut group).unwrap();
    gpu.submit_recorded(&intervals, &mut group).unwrap();
    gpu.observe_intervals(&intervals, &mut group);
    let flags = gpu.read_group_status(&mut group, 1).unwrap();
    let before = gpu.phase_stats().buffer_allocs;
    let misses = gpu.staging_pool.lock().unwrap().stats.misses;
    let mut completed = vec![];
    let staging;
    {
        let mut state = intervals[0].state.lock().unwrap();
        let IntervalState::Observed(r) = &mut *state else {
            unreachable!()
        };
        staging = r.staging.buffer;
        let mapping = r.staging.mapped;
        gpu.process_interval(&intervals[0], r, &flags, &mut completed)
            .unwrap();
        assert_eq!(r.staging.buffer, staging);
        assert_eq!(r.staging.mapped, mapping);
        assert_ne!(mapping, 0);
        let mut pool = gpu.staging_pool.lock().unwrap();
        let idle = pool
            .take_matching(|key| key == &r.staging.allocation.as_ref().unwrap().key)
            .unwrap();
        assert_ne!(
            idle.buffer, staging,
            "recovery cannot overwrite the original ticket's launch slice"
        );
        drop(pool);
        unsafe { idle.release(&gpu.device) };
    }
    assert_eq!(gpu.phase_stats().buffer_allocs, before + 1);
    assert_eq!(gpu.staging_pool.lock().unwrap().stats.misses, misses + 1);
    assert_eq!(completed[0].result.first_bad, Some(0));
    assert_eq!(word(&mut heap), 10);
    finish(&gpu, intervals, group);
    let returned = gpu
        .staging_pool
        .lock()
        .unwrap()
        .take_matching(|key| {
            key.usage
                == (vk::BufferUsageFlags::TRANSFER_SRC
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::STORAGE_BUFFER
                    | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS)
                    .as_raw()
                && key.capacity == 8
        })
        .unwrap();
    assert_eq!(returned.buffer, staging);
    unsafe { returned.release(&gpu.device) };
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn first_record_failure_at_every_position_retries_in_order() {
    for position in 0..3 {
        let gpu = gpu();
        let mut heap = fixture(&gpu, None);
        failures(&[("command_pool", position)]);
        let results = gpu.complete_for_host_consumer().unwrap();
        assert!(results
            .iter()
            .all(|r| !r.cancelled && r.result.first_bad.is_none()));
        assert_eq!(word(&mut heap), 22);
        assert_eq!(gpu.phase_stats().fence_waits, 3);
        assert!(gpu
            .wait_origin_summary()
            .contains("interval_preparation_fallback"));
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn single_interval_retry_fault_cancels_suffix_without_executing_it() {
    for bad in 0..3 {
        let gpu = gpu();
        let mut heap = fixture(&gpu, Some(bad));
        failures(&[("command_pool", 2)]);
        let results = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(word(&mut heap), 10 + bad as u32);
        assert_eq!(gpu.phase_stats().fence_waits, (bad + 2) as u64);
        for (i, r) in results.iter().enumerate() {
            assert_eq!(r.cancelled, i > bad);
        }
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn second_record_failure_at_every_position_releases_and_invalidates_every_interval() {
    for first in 0..3 {
        for second in 0..3 {
            let gpu = gpu();
            let heap = fixture(&gpu, None);
            failures(&[("command_pool", first), ("command_pool", second)]);
            assert!(gpu.complete_for_host_consumer().is_err());
            let batch = gpu.lane.batch.lock().unwrap();
            assert!(batch.sealed.is_empty());
            assert!(!batch.executing_intervals);
            assert!(batch.enabled);
            assert_eq!(
                batch
                    .invalid_uploads
                    .iter()
                    .filter(|r| r.0 == heap.buffer)
                    .count(),
                6
            );
            assert!(
                !gpu.lane
                    .target_cache
                    .lock()
                    .unwrap()
                    .active
                    .as_ref()
                    .unwrap()
                    .initialized
            );
            drop(batch);
            assert_eq!(gpu.phase_stats().fence_waits, second as u64);
            drop(heap);
            gpu.discard_batch();
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn backward_restore_and_prefix_record_errors_release_observed_owners() {
    for bad in [0, 2] {
        let gpu = gpu();
        let heap = fixture(&gpu, Some(bad));
        failures(&[("command_pool", 3)]); // three records, then restore or prefix
        assert!(gpu.complete_for_host_consumer().is_err());
        assert_eq!(gpu.phase_stats().fence_waits, 1);
        assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
        assert!(
            !gpu.lane
                .target_cache
                .lock()
                .unwrap()
                .active
                .as_ref()
                .unwrap()
                .initialized
        );
        drop(heap);
        gpu.discard_batch();
        gpu.destroy_resource_pools();
    }
}

#[test]
fn fence_and_persistent_mapping_allocation_errors_use_the_common_cleanup() {
    for stage in ["fence", "map"] {
        let gpu = gpu();
        let heap = fixture(&gpu, None);
        // Persistent mappings are established before recording/submission,
        // never while observing status after GPU completion.
        failures(&[(stage, 0)]);
        assert!(gpu.complete_for_host_consumer().is_err());
        assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
        assert!(
            !gpu.lane
                .target_cache
                .lock()
                .unwrap()
                .active
                .as_ref()
                .unwrap()
                .initialized
        );
        drop(heap);
        gpu.discard_batch();
        gpu.destroy_resource_pools();
    }
}

#[test]
fn unfinished_draw_discard_preserves_sealed_and_submitted_intervals() {
    for submitted in [false, true] {
        let gpu = gpu();
        let heap = fixture(&gpu, None);
        let (intervals, mut group) = group(&gpu);
        if submitted {
            gpu.record_intervals(&intervals, &mut group).unwrap();
            gpu.submit_recorded(&intervals, &mut group).unwrap();
        }
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::Upload {
                buffer: heap.buffer,
                offset: 12,
                bytes: vec![7; 4],
            });
        assert!(gpu.discard_unfinished_draw());
        assert!(gpu.lane.batch.lock().unwrap().commands.is_empty());
        assert_eq!(gpu.lane.batch.lock().unwrap().sealed.len(), 3);
        for interval in &intervals {
            let state = interval.state.lock().unwrap();
            assert!(if submitted {
                matches!(*state, IntervalState::Submitted(..))
            } else {
                matches!(*state, IntervalState::Sealed)
            });
        }
        finish(&gpu, intervals, group);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn discard_and_submit_boundaries_observe_without_status_or_recovery() {
    for boundary in ["discard", "end", "reset", "drop"] {
        for submitted in [false, true] {
            let gpu = gpu();
            let heap = fixture(&gpu, None);
            let (intervals, mut group) = group(&gpu);
            if submitted {
                gpu.record_intervals(&intervals, &mut group).unwrap();
                gpu.submit_recorded(&intervals, &mut group).unwrap();
            }
            gpu.lane.batch.lock().unwrap().join = Some(group);
            // Retired heap is owned only by Batch. Its release must follow the fence.
            let heap_id = heap.buffer.as_raw();
            drop(heap);
            *gpu.buffer_pool.lock().unwrap() = reuse::Pool::new(0, 0);
            *gpu.staging_pool.lock().unwrap() = reuse::Pool::new(0, 0);
            drop(intervals);
            match boundary {
                "end" => gpu.end_submit(),
                "reset" => gpu.begin_submit(),
                "drop" => {
                    drop(std::mem::ManuallyDrop::into_inner(gpu));
                    let ev = events();
                    assert!(!ev.contains(&Event::StatusRead));
                    let released = ev
                        .iter()
                        .position(|e| *e == Event::Destroy(heap_id))
                        .unwrap();
                    if submitted {
                        assert!(
                            released > ev.iter().position(|e| *e == Event::FenceComplete).unwrap()
                        );
                    }
                    assert!(
                        ev.iter()
                            .position(|e| *e == Event::Object("device", 1))
                            .unwrap()
                            > released
                    );
                    continue;
                }
                _ => gpu.discard_batch(),
            }
            assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
            let ev = events();
            assert!(!ev.contains(&Event::StatusRead));
            assert_eq!(gpu.phase_stats().recovery_waits, 0);
            assert_eq!(gpu.phase_stats().fence_waits, u64::from(submitted));
            let release = ev
                .iter()
                .position(|e| *e == Event::Destroy(heap_id))
                .unwrap();
            if submitted {
                assert!(release > ev.iter().position(|e| *e == Event::FenceComplete).unwrap());
            }
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn older_fences_are_checked_and_unsignalled_ones_waited() {
    for ready in [true, false] {
        let gpu = gpu();
        let heap = fixture(&gpu, None);
        let (intervals, mut group) = group(&gpu);
        gpu.record_intervals(&intervals[..1], &mut group).unwrap();
        gpu.submit_recorded(&intervals, &mut group).unwrap();
        gpu.record_intervals(&intervals, &mut group).unwrap();
        gpu.submit_recorded(&intervals, &mut group).unwrap();
        if !ready {
            failures(&[("not_ready", 0)]);
        }
        gpu.observe_intervals(&intervals, &mut group);
        assert_eq!(gpu.phase_stats().fence_waits, if ready { 1 } else { 2 });
        assert!(intervals
            .iter()
            .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Observed(_))));
        finish(&gpu, intervals, group);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn submitted_drop_submit_wait_and_fence_status_errors_fail_stop() {
    const CHILD: &str = "OPGPU_S1_FATAL_PATH";
    if let Ok(path) = std::env::var(CHILD) {
        let gpu = gpu();
        let _heap = fixture(&gpu, None);
        let (intervals, mut group) = group(&gpu);
        gpu.record_intervals(&intervals[..1], &mut group).unwrap();
        if path == "submit" {
            crate::lifetime_tests::forbid_release();
            failures(&[("submit", 0)]);
            gpu.submit_recorded(&intervals, &mut group).unwrap();
        } else {
            gpu.submit_recorded(&intervals, &mut group).unwrap();
            match path.as_str() {
                "drop" => {
                    crate::lifetime_tests::forbid_release();
                    *intervals[0].state.lock().unwrap() = IntervalState::Sealed;
                }
                "wait" => {
                    crate::lifetime_tests::forbid_release();
                    failures(&[("wait", 0)]);
                    gpu.observe_intervals(&intervals, &mut group);
                }
                "status" => {
                    gpu.record_intervals(&intervals, &mut group).unwrap();
                    gpu.submit_recorded(&intervals, &mut group).unwrap();
                    crate::lifetime_tests::forbid_release();
                    failures(&[("status", 0)]);
                    gpu.observe_intervals(&intervals, &mut group);
                }
                _ => unreachable!(),
            }
        }
        panic!("fatal path returned");
    }
    for path in ["drop", "submit", "wait", "status"] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "batch::interval_tests::submitted_drop_submit_wait_and_fence_status_errors_fail_stop", "--nocapture"])
            .env(CHILD,path).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("fatal {path} hung");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(status.code(), Some(70), "{path}");
    }
}

#[test]
fn failed_join_and_discard_retire_reserved_native_tokens() {
    for discard in [false, true] {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        defer_commands();
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: 4,
                pitch: 64,
                height: 64,
            },
        )
        .unwrap();
        let plan = TransferPlan::new(layout, 16, 16, 1).unwrap();
        gpu.lane.batch.lock().unwrap().commands.push(Command::Load {
            front: vk::Image::from_raw(10),
            scratch: vk::Image::from_raw(11),
            initialized: true,
            clear: false,
            width: 16,
            height: 16,
            pixels: vec![0; plan.tiled_bytes()],
            tiling: Some(plan),
        });
        gpu.seal_interval(0, [None, None], None, true).unwrap();
        let token = gpu.sealed_native_surfaces(0)[0].unwrap();
        assert!(gpu.surface_source_len(SurfaceSource::Native(token)).is_ok());
        if discard {
            gpu.discard_batch();
        } else {
            failures(&[("command_pool", 0), ("command_pool", 0)]);
            assert!(gpu.complete_for_host_consumer().is_err());
        }
        assert!(gpu
            .surface_source_len(SurfaceSource::Native(token))
            .is_err());
        gpu.destroy_resource_pools();
    }
}

#[test]
fn temporary_handle_views_release_pool_metadata_without_releasing_allocations() {
    let gpu = gpu();
    let raw = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST)
        .unwrap()
        .into_cached();
    let weak = std::sync::Arc::weak_count(&gpu.buffer_pool);
    for _ in 0..20 {
        let view = raw.view(&gpu);
        assert_eq!(std::sync::Arc::weak_count(&gpu.buffer_pool), weak + 1);
        drop(view);
        assert_eq!(std::sync::Arc::weak_count(&gpu.buffer_pool), weak);
        assert!(!events().contains(&Event::Destroy(raw.buffer.as_raw())));
    }
    unsafe {
        raw.release(&gpu.device);
    }
    gpu.destroy_resource_pools();
}

#[test]
fn join_preserves_the_complete_wait_origin_tuple_and_recovery_scopes() {
    let gpu = gpu();
    let heap = fixture(&gpu, Some(1));
    gpu.advance_wait_interval();
    gpu.advance_wait_interval();
    let _scope = gpu.wait_scope("cp_read", "buffer", "physical_alias", 91);
    gpu.complete_for_host_consumer().unwrap();
    assert_eq!(
        gpu.wait_origin_summary(),
        concat!(
            "{batch.rs:1240@cp_read/i2/d91/buffer/physical_alias/r0:1,",
            "batch.rs:1336@cp_read/i2/d91/buffer/physical_alias/r1:1,",
            "batch.rs:2881@cp_read/i2/d91/buffer/physical_alias/r1:1}"
        )
    );
    assert_eq!(gpu.attributed_waits(), 3);
    drop(heap);
    gpu.destroy_resource_pools();
}

fn eager_fixture(gpu: &Vk, policy: EagerSubmit) {
    let intervals = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
    for interval in intervals {
        gpu.lane.batch.lock().unwrap().sealed.push(interval);
        gpu.submit_sealed(policy);
    }
}

#[test]
fn budget_pressure_releases_only_signalled_gpu_scratch_and_preserves_fence_reuse() {
    use crate::lifetime_tests::{complete_oldest_fence, track_fences};
    for (bad, already_observed) in [
        (None, false),
        (Some(0), false),
        (Some(1), false),
        (Some(2), false),
        (None, true),
    ] {
        let gpu = gpu();
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: 4,
                pitch: 64,
                height: 64,
            },
        )
        .unwrap();
        let plan = TransferPlan::new(layout, 1, 1, 1).unwrap();
        let mut heap = fixture_with_tiling(&gpu, bad, Some(plan));
        track_fences();
        eager_fixture(&gpu, EagerSubmit::All);
        let (intervals, status_memory, owners, scratch_bytes, fence) = {
            let batch = gpu.lane.batch.lock().unwrap();
            let state = batch.sealed[0].state.lock().unwrap();
            let IntervalState::Submitted(r, _) = &*state else {
                panic!()
            };
            (
                batch.sealed.clone(),
                batch.join.as_ref().unwrap().status.memory,
                (r.backup.buffer, r.staging.buffer, r.readback.buffer),
                r.fence_scratch.iter().map(|b| b.size).sum::<usize>(),
                batch.join.as_ref().unwrap().submissions[0].objects.fence,
            )
        };
        assert_eq!(
            scratch_bytes, 4,
            "LOAD and STORE share one linear workspace"
        );
        watch_status(status_memory);
        let joins = gpu.join_origin_summary();
        let limit = gpu.recording_budget_bytes();
        // Model the remaining live resources at the cap, without allocating GiB
        // in a host-only test. Unsignalled work cannot satisfy admission.
        gpu.lane.batch.lock().unwrap().recording.sealed_bytes = limit;
        assert!(!gpu.recording_budget_accepts(scratch_bytes));
        assert_eq!(gpu.phase_stats().signalled_scratch_bytes, 0);
        complete_oldest_fence();
        if already_observed {
            let mut batch = gpu.lane.batch.lock().unwrap();
            let Batch { sealed, join, .. } = &mut *batch;
            gpu.observe_submission(sealed, join.as_mut().unwrap(), 0);
        }
        assert!(gpu.recording_budget_accepts(scratch_bytes));
        assert_eq!(gpu.recorded_bytes(), limit - scratch_bytes);
        assert_eq!(
            gpu.phase_stats().signalled_scratch_bytes,
            scratch_bytes as u64
        );
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        assert_eq!(gpu.phase_stats().resolved_intervals, 0);
        assert_eq!(gpu.phase_stats().command_lifecycle.fences_returned, 0);
        assert!(
            !gpu.lane
                .batch
                .lock()
                .unwrap()
                .join
                .as_ref()
                .unwrap()
                .submissions[0]
                .objects
                .in_flight
        );
        assert!(!events().contains(&Event::StatusRead));
        assert_eq!(gpu.join_origin_summary(), joins);
        {
            let state = intervals[0].state.lock().unwrap();
            let IntervalState::Observed(r) = &*state else {
                panic!()
            };
            assert!(r.fence_scratch.is_empty());
            assert_eq!(
                (r.backup.buffer, r.staging.buffer, r.readback.buffer),
                owners
            );
            assert!(r.replay.is_some());
            assert!(!intervals[0].commands.is_empty());
        }
        for interval in &intervals[1..] {
            let state = interval.state.lock().unwrap();
            let IntervalState::Submitted(r, _) = &*state else {
                panic!()
            };
            assert!(!r.fence_scratch.is_empty());
        }
        // Rechecking cannot release anything twice or wait for younger work.
        assert!(!gpu.recording_budget_accepts(scratch_bytes + 1));
        assert_eq!(
            gpu.phase_stats().signalled_scratch_bytes,
            scratch_bytes as u64
        );
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        let completed = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(completed.len(), 3);
        assert_eq!(word(&mut heap), bad.map_or(22, |i| 10 + i as u32));
        for (i, result) in completed.iter().enumerate() {
            assert_eq!(result.cancelled, bad.is_some_and(|b| i > b));
            assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
        }
        // The join released the group's owners. The pressure poll completed the
        // signalled owner, so the join neither waited on its fence again nor
        // destroyed it as an unobserved checkout.
        assert!(gpu.lane.batch.lock().unwrap().join.is_none());
        assert!(!crate::lifetime_tests::fence_tracking()
            .1
            .contains(&fence.as_raw()));
        assert!(!events().contains(&Event::Object("fence", fence.as_raw())));
        if bad.is_none() {
            // Repeated pressure polls and the later join retain each fence
            // until owner release, then return it once for exclusive reuse.
            let before = gpu.phase_stats().command_lifecycle;
            assert_eq!(before.fences_returned, 3);
            let checkouts: Vec<_> = (0..3)
                .map(|_| crate::command_reuse::Fence::acquire(&gpu, "regression fence").unwrap())
                .collect();
            assert!(checkouts.iter().any(|f| f.handle == fence));
            let mut handles: Vec<_> = checkouts.iter().map(|f| f.handle.as_raw()).collect();
            handles.sort_unstable();
            handles.dedup();
            assert_eq!(handles.len(), 3, "each fence is cached exactly once");
            let after = gpu.phase_stats().command_lifecycle;
            assert_eq!(after.fences_created, before.fences_created);
            assert_eq!(after.fences_reset, before.fences_reset + 3);
            assert_eq!(after.fences_reused, before.fences_reused + 3);
            assert_eq!(after.fences_returned, before.fences_returned);
        }
        drop(intervals);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn genuinely_over_budget_work_still_requires_the_resource_drain() {
    use crate::lifetime_tests::track_fences;
    let gpu = gpu();
    let heap = fixture(&gpu, None);
    track_fences();
    eager_fixture(&gpu, EagerSubmit::All);
    let additional = gpu.recording_budget_bytes() - gpu.recorded_bytes() + 1;
    assert!(!gpu.recording_budget_accepts(additional));
    assert_eq!(gpu.phase_stats().fence_waits, 0, "admission never waits");
    let _scope = gpu.wait_scope("resource_budget", "status_and_publication", "none", 9);
    let completed = gpu.complete_for_host_consumer().unwrap();
    assert_eq!(completed.len(), 3);
    assert_eq!(gpu.phase_stats().fence_waits, 1);
    assert!(gpu.join_origin_summary().contains("resource_budget"));
    assert!(gpu.recording_budget_accepts(additional));
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn eager_policy_defaults_to_bounded_and_off_keeps_s1_submission() {
    assert_eq!(EagerSubmit::parse(None), EagerSubmit::Bounded);
    assert_eq!(EagerSubmit::parse(Some("bounded")), EagerSubmit::Bounded);
    assert_eq!(EagerSubmit::parse(Some("unknown")), EagerSubmit::Bounded);
    assert_eq!(EagerSubmit::parse(Some("idle")), EagerSubmit::Idle);
    assert_eq!(EagerSubmit::parse(Some("0")), EagerSubmit::Off);
    assert_eq!(EagerSubmit::parse(Some("all")), EagerSubmit::All);
    let gpu = gpu();
    let heap = fixture(&gpu, None);
    eager_fixture(&gpu, EagerSubmit::Off);
    assert_eq!(gpu.submitted_interval_count(), 0);
    assert_eq!(gpu.phase_stats().queue_submissions, 0);
    gpu.complete_for_host_consumer().unwrap();
    assert_eq!(gpu.phase_stats().queue_submissions, 1);
    assert_eq!(gpu.phase_stats().fence_waits, 1);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn every_preparation_join_origin_observes_an_eager_prefix_even_when_already_signalled() {
    for reason in ["resource_budget", "htile_metadata_read", "host_read_alias"] {
        for signalled in [false, true] {
            let gpu = gpu();
            let heap = fixture(&gpu, None);
            eager_fixture(&gpu, EagerSubmit::All);
            let _scope = gpu.wait_scope(reason, "baseline_in_flight", "physical_alias", 9);
            if !signalled {
                // Diagnostic polling checks the three fences first; force the
                // subsequent observation of the newest fence to wait.
                failures(&[("not_ready", 3)]);
            }
            let before = gpu.phase_stats();
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(completed.len(), 3);
            assert_eq!(
                gpu.phase_stats().resolved_intervals - before.resolved_intervals,
                3
            );
            assert_eq!(
                gpu.phase_stats().fence_waits - before.fence_waits,
                u64::from(!signalled)
            );
            assert!(gpu.join_origin_summary().contains(reason));
            assert!(gpu.join_origin_summary().contains("baseline_in_flight"));
            assert_eq!(gpu.attributed_waits(), gpu.phase_stats().fence_waits);
            drop(heap);
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn idle_submits_only_after_the_queue_drains_and_keeps_a_prefix_without_reading_results() {
    let gpu = gpu();
    let heap = fixture(&gpu, None);
    let intervals = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
    gpu.lane
        .batch
        .lock()
        .unwrap()
        .sealed
        .push(intervals[0].clone());
    assert_eq!(gpu.submit_sealed(EagerSubmit::Idle), 1);
    watch_status(
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .join
            .as_ref()
            .unwrap()
            .status
            .memory,
    );
    gpu.lane
        .batch
        .lock()
        .unwrap()
        .sealed
        .push(intervals[1].clone());
    failures(&[("not_ready", 0)]);
    assert_eq!(gpu.submit_sealed(EagerSubmit::Idle), 1);
    assert!(matches!(
        *intervals[1].state.lock().unwrap(),
        IntervalState::Sealed
    ));
    assert_eq!(gpu.phase_stats().queue_submissions, 1);
    // Once drained, the next offer submits each ready buffer immediately.
    // This shim reports every later fence signalled, so both seals see idle.
    gpu.lane
        .batch
        .lock()
        .unwrap()
        .sealed
        .push(intervals[2].clone());
    assert_eq!(gpu.submit_sealed(EagerSubmit::Idle), 3);
    assert_eq!(gpu.phase_stats().queue_submissions, 3);
    assert_eq!(gpu.phase_stats().idle_submits, 3);
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    assert!(!events().contains(&Event::StatusRead));
    assert!(intervals
        .iter()
        .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Submitted(..))));
    gpu.complete_for_host_consumer().unwrap();
    assert_eq!(
        events().iter().filter(|e| **e == Event::StatusRead).count(),
        1
    );
    assert_eq!(
        gpu.phase_stats().fence_waits,
        0,
        "signalled fences need no wait"
    );
    assert_eq!(gpu.phase_stats().resolved_intervals, 3);
    assert!(gpu
        .join_origin_summary()
        .contains("prefix[0..3]/outstanding=0"));
    drop(intervals);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn eager_submissions_preserve_all_fault_prefixes_and_overlapping_heap_bytes_in_every_arm() {
    for policy in [
        EagerSubmit::Off,
        EagerSubmit::Idle,
        EagerSubmit::Bounded,
        EagerSubmit::All,
    ] {
        for bad in [None, Some(0), Some(1), Some(2)] {
            for flag in [1u32, 2, 4, 8, 0x8000_0000] {
                let gpu = gpu();
                let mut heap = fixture(&gpu, bad);
                if let Some(k) = bad {
                    heap.write(k * 4, &flag.to_le_bytes()).unwrap();
                }
                eager_fixture(&gpu, policy);
                let results = gpu.complete_for_host_consumer().unwrap();
                assert_eq!(results.len(), 3);
                assert_eq!(word(&mut heap), bad.map_or(22, |k| 10 + k as u32));
                for (i, result) in results.iter().enumerate() {
                    assert_eq!(result.cancelled, bad.is_some_and(|k| i > k));
                    assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
                    if !result.cancelled {
                        assert_eq!(result.result.flags, [if bad == Some(i) { flag } else { 0 }]);
                    }
                }
                assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
                assert_eq!(gpu.attributed_waits(), gpu.phase_stats().fence_waits);
                drop(heap);
                gpu.destroy_resource_pools();
            }
        }
    }
}

#[test]
fn seal_record_and_fence_allocation_failures_stop_the_group_and_retry_at_the_join() {
    for prefix in 0..3 {
        for stage in ["command_pool", "memory", "fence"] {
            let gpu = gpu();
            let mut heap = fixture(&gpu, None);
            let intervals = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
            gpu.lane
                .batch
                .lock()
                .unwrap()
                .sealed
                .extend(intervals[..prefix].iter().cloned());
            if prefix != 0 {
                assert_eq!(gpu.submit_sealed(EagerSubmit::All), prefix);
            }
            gpu.lane
                .batch
                .lock()
                .unwrap()
                .sealed
                .extend(intervals[prefix..].iter().cloned());
            // Empty pools guarantee this stage is reached on the new recording.
            gpu.destroy_resource_pools();
            failures(&[(stage, 0)]);
            assert_eq!(gpu.submit_sealed(EagerSubmit::All), prefix);
            let submitted = gpu.phase_stats().queue_submissions;
            assert_eq!(gpu.submit_sealed(EagerSubmit::All), prefix);
            assert_eq!(gpu.phase_stats().queue_submissions, submitted);
            assert!(
                gpu.lane
                    .batch
                    .lock()
                    .unwrap()
                    .join
                    .as_ref()
                    .unwrap()
                    .stopped
            );
            assert!(intervals[prefix..]
                .iter()
                .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Sealed)));
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert!(completed
                .iter()
                .all(|r| !r.cancelled && r.result.first_bad.is_none()));
            assert_eq!(word(&mut heap), 22);
            assert!(gpu.lane.batch.lock().unwrap().join.is_none());
            drop(intervals);
            drop(heap);
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn join_record_failure_with_an_eager_prefix_observes_then_falls_back_or_cancels_the_tail() {
    for prefix in 1..3 {
        for bad in [None, Some(0), Some(1), Some(2)] {
            let gpu = gpu();
            let mut heap = fixture(&gpu, bad);
            let intervals = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
            gpu.lane
                .batch
                .lock()
                .unwrap()
                .sealed
                .extend(intervals[..prefix].iter().cloned());
            gpu.submit_sealed(EagerSubmit::All);
            gpu.lane
                .batch
                .lock()
                .unwrap()
                .sealed
                .extend(intervals[prefix..].iter().cloned());
            failures(&[("command_pool", 0)]);
            let results = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(word(&mut heap), bad.map_or(22, |k| 10 + k as u32));
            for (i, result) in results.iter().enumerate() {
                assert_eq!(result.cancelled, bad.is_some_and(|k| i > k));
            }
            assert_eq!(gpu.submitted_interval_count(), 0);
            drop(intervals);
            drop(heap);
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn eager_discard_retry_and_submit_boundaries_keep_owners_until_observation() {
    for boundary in ["discard", "end", "begin", "cancel"] {
        let gpu = gpu();
        let heap = fixture(&gpu, None);
        eager_fixture(&gpu, EagerSubmit::All);
        if boundary == "cancel" {
            gpu.lane
                .batch
                .lock()
                .unwrap()
                .commands
                .push(Command::Upload {
                    buffer: heap.buffer,
                    offset: 12,
                    bytes: vec![3; 4],
                });
            assert!(gpu.discard_unfinished_draw());
            assert_eq!(gpu.submitted_interval_count(), 3);
        }
        match boundary {
            "end" => gpu.end_submit(),
            "begin" => gpu.begin_submit(),
            _ => gpu.discard_batch(),
        }
        assert_eq!(gpu.submitted_interval_count(), 0);
        assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
        assert!(gpu.lane.batch.lock().unwrap().join.is_none());
        assert!(!events().contains(&Event::StatusRead));
        assert_eq!(gpu.phase_stats().recovery_waits, 0);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
#[cfg(debug_assertions)]
fn cpu_writes_to_submitted_inputs_are_rejected_but_ordered_heap_uploads_remain_legal() {
    let gpu = gpu();
    let mut heap = fixture(&gpu, None);
    eager_fixture(&gpu, EagerSubmit::All);
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| heap.write(12, &[5; 4]))).is_err()
    );
    heap.recycle = true;
    heap.write(12, &[6; 4]).unwrap();
    assert!(matches!(
        gpu.lane.batch.lock().unwrap().commands.last(),
        Some(Command::Upload { .. })
    ));
    assert!(gpu.discard_unfinished_draw());
    gpu.complete_for_host_consumer().unwrap();
    heap.recycle = false;
    heap.write(12, &[7; 4]).unwrap();
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn copy_staging_replay_failures_release_mappings_and_never_enter_idle_pools() {
    let gpu = gpu();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
    for failure in ["buffer", "memory", "bind", "map"] {
        failures(&[(failure, 0)]);
        assert!(gpu
            .batch_staging(8, usage, false, Some(StagingReplay::Copy))
            .is_err());
        assert_eq!(crate::lifetime_tests::allocated_bytes(), 0);
        assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 0);
    }
    let (mut copy, replay, transient) = gpu
        .batch_staging(8, usage, false, Some(StagingReplay::Copy))
        .unwrap();
    assert!(replay.is_none());
    assert!(transient);
    assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 1);
    copy.write(0, &[7; 8]).unwrap();
    copy.finish_copy_staging();
    assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 0);
    assert_eq!(crate::lifetime_tests::allocated_bytes(), 8);
    drop(copy);
    assert_eq!(crate::lifetime_tests::allocated_bytes(), 0);
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
    assert_eq!(gpu.staging_pool.lock().unwrap().len(), 0);
    assert_eq!(gpu.buffer_storage.lock().unwrap().replay_bos, 0);
}

#[test]
fn over_128_mib_interval_uses_copy_staging_including_serial_retry_and_prefix_replay() {
    for serial in [false, true] {
        for bad in [None, Some(0), Some(1)] {
            let gpu = gpu();
            let mut heap = fixture(&gpu, bad);
            let mut sealed = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
            sealed.truncate(2);
            let mut second = std::sync::Arc::try_unwrap(sealed.pop().unwrap())
                .ok()
                .unwrap();
            let mut interval = std::sync::Arc::try_unwrap(sealed.pop().unwrap())
                .ok()
                .unwrap();
            interval.commands.extend(second.commands.drain(1..));
            drop(second);
            let Command::Load { pixels, .. } = &mut interval.commands[0] else {
                unreachable!()
            };
            *pixels = vec![0; 128 * 1024 * 1024 + 4];
            for (i, prepared) in interval
                .commands
                .iter_mut()
                .filter_map(|c| match c {
                    Command::Draw { prepared, .. } => Some(prepared),
                    _ => None,
                })
                .enumerate()
            {
                let mut bytes = vec![0; 160];
                bytes[..4].copy_from_slice(&u32::from(bad == Some(i)).to_le_bytes());
                prepared.launch = Some(LaunchSnapshot {
                    bytes,
                    address: 1024,
                    fixups: vec![(144, 152)],
                });
                for at in [8, 16, 24, 40, 48, 80, 88] {
                    prepared.push[at..at + 8].copy_from_slice(&1024u64.to_le_bytes());
                }
            }
            gpu.lane
                .batch
                .lock()
                .unwrap()
                .sealed
                .push(std::sync::Arc::new(interval));
            let (intervals, mut group) = group(&gpu);
            let mut staging_id = None;
            if serial {
                // Force preparation to fail once. The existing serial retry
                // must execute this same oversized interval successfully.
                failures(&[("buffer", 0)]);
            } else {
                gpu.record_intervals(&intervals, &mut group).unwrap();
                let state = intervals[0].state.lock().unwrap();
                let IntervalState::Recorded(r) = &*state else {
                    unreachable!()
                };
                assert!(matches!(r.replay, Some(StagingReplay::Copy)));
                assert_eq!(r.staging.mapped, 0);
                assert!(r.staging.allocation.is_none());
                assert!(r.staging.size > 128 * 1024 * 1024);
                assert!(r.staging.size < 129 * 1024 * 1024);
                staging_id = Some(r.staging.buffer.as_raw());
                let live = gpu.buffer_storage.lock().unwrap();
                assert_eq!(live.staging_bytes, 0);
                assert_eq!(live.replay_bytes, 0);
                drop(live);
                drop(state);
                gpu.submit_recorded(&intervals, &mut group).unwrap();
            }
            gpu.lane.batch.lock().unwrap().join = Some(group);
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(completed.len(), 1);
            assert!(!completed[0].cancelled);
            assert_eq!(completed[0].result.first_bad, bad);
            assert_eq!(word(&mut heap), bad.map_or(21, |i| 10 + i as u32));
            assert_eq!(gpu.phase_stats().recovery_waits, u64::from(bad.is_some()));
            if let Some(id) = staging_id {
                let ev = events();
                let released = ev.iter().position(|e| *e == Event::Destroy(id)).unwrap();
                let last_fence = ev.iter().rposition(|e| *e == Event::FenceComplete).unwrap();
                assert!(released > last_fence, "retain the original through replay");
            }
            drop(intervals);
            drop(heap);
            gpu.destroy_resource_pools();
            let live = gpu.buffer_storage.lock().unwrap();
            assert_eq!(live.mapped_bos, 0);
            assert_eq!(live.replay_bos, 0);
            assert_eq!(live.staging_bos, 0);
            assert_eq!(crate::lifetime_tests::allocated_bytes(), 0);
        }
    }
}

#[test]
fn two_128_mib_recordings_leave_headroom_for_second_shader_refusal_replay() {
    let gpu = gpu();
    let mut heap = fixture(&gpu, Some(1));
    gpu.lane.batch.lock().unwrap().sealed.truncate(2);
    // Both the speculative recording and its valid prefix round up to the
    // 128 MiB class. The second draw refuses after its preceding upload.
    let sealed = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
    for interval in sealed {
        let mut interval = std::sync::Arc::try_unwrap(interval).ok().unwrap();
        let Command::Load { pixels, .. } = &mut interval.commands[0] else {
            unreachable!()
        };
        *pixels = vec![0; 64 * 1024 * 1024 + 4];
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .sealed
            .push(std::sync::Arc::new(interval));
    }
    let (intervals, mut group) = group(&gpu);
    // Eagerly submit the first recording. Admission must leave its replay
    // capacity intact, then join before admitting the second large recording.
    gpu.record_intervals(&intervals[..1], &mut group).unwrap();
    {
        let state = intervals[0].state.lock().unwrap();
        let IntervalState::Recorded(r) = &*state else {
            unreachable!()
        };
        assert_eq!(
            r.staging.allocation.as_ref().unwrap().bytes,
            128 * 1024 * 1024
        );
    }
    {
        let live = gpu.buffer_storage.lock().unwrap();
        assert_eq!(live.staging_bytes, 128 * 1024 * 1024);
        assert_eq!(live.replay_bytes, 128 * 1024 * 1024);
        assert_eq!(live.replay_bos, 1);
    }
    gpu.submit_recorded(&intervals, &mut group).unwrap();
    gpu.lane.batch.lock().unwrap().join = Some(group);
    let completed = gpu.complete_for_host_consumer().unwrap();
    assert_eq!(completed.len(), 2);
    assert!(!completed[0].cancelled);
    assert_eq!(completed[0].result.first_bad, None);
    assert!(!completed[1].cancelled);
    assert_eq!(completed[1].result.flags, vec![1]);
    assert_eq!(completed[1].result.first_bad, Some(0));
    assert_eq!(word(&mut heap), 11);
    assert_eq!(gpu.phase_stats().recovery_waits, 1);
    assert_eq!(gpu.submitted_interval_count(), 0);
    assert!(gpu.buffer_storage.lock().unwrap().staging_bytes <= reuse::MAX_STAGING_BYTES);
    drop(intervals);
    drop(heap);
    gpu.destroy_resource_pools();
    assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 0);
    assert_eq!(gpu.buffer_storage.lock().unwrap().replay_bytes, 0);
    assert_eq!(gpu.buffer_storage.lock().unwrap().replay_bos, 0);
    assert_eq!(crate::lifetime_tests::allocated_bytes(), 0);
}

#[test]
fn staging_cap_joins_submitted_prefix_and_recycles_tail_through_fault_recovery() {
    for bad in [None, Some(0)] {
        let gpu = gpu();
        let mut heap = fixture(&gpu, bad);
        let (intervals, mut group) = group(&gpu);
        // Every fixture recording needs sixteen staging bytes. Leave room for
        // two recordings, including the original ticket plus prefix replay.
        let other_lanes =
            reuse::BufferCharge::reserve(&gpu.buffer_storage, reuse::MAX_STAGING_BYTES - 32, true)
                .unwrap();
        gpu.record_intervals(&intervals[..1], &mut group).unwrap();
        gpu.submit_recorded(&intervals, &mut group).unwrap();
        assert!(gpu.record_intervals(&intervals, &mut group).is_err());
        gpu.lane.batch.lock().unwrap().join = Some(group);
        let completed = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(completed.len(), 3);
        assert_eq!(completed[0].result.first_bad, bad.map(|_| 0));
        assert_eq!(word(&mut heap), if bad.is_some() { 10 } else { 22 });
        assert!(completed[1..].iter().all(|r| r.cancelled == bad.is_some()));
        assert!(gpu.buffer_storage.lock().unwrap().staging_bytes <= reuse::MAX_STAGING_BYTES);
        drop(other_lanes);
        drop(intervals);
        drop(heap);
        gpu.destroy_resource_pools();
        assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 0);
        assert_eq!(crate::lifetime_tests::allocated_bytes(), 0);
    }
}

#[test]
fn partial_unsubmitted_tail_is_released_before_observed_prefix_replay_under_pressure() {
    let gpu = gpu();
    let mut heap = fixture(&gpu, Some(0));
    // Put speculative and replay staging in the same class. Recovery needs
    // one extra private status allocation, so retaining interval 1 would fail.
    let sealed = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
    for interval in sealed {
        let mut interval = std::sync::Arc::try_unwrap(interval).ok().unwrap();
        interval.commands.pop();
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .sealed
            .push(std::sync::Arc::new(interval));
    }
    *gpu.buffer_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    *gpu.staging_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    let (intervals, mut group) = group(&gpu);
    gpu.record_intervals(&intervals[..1], &mut group).unwrap();
    gpu.submit_recorded(&intervals, &mut group).unwrap();
    assert!(matches!(
        *intervals[0].state.lock().unwrap(),
        IntervalState::Submitted(_, _)
    ));
    // Measure exactly two live recordings, then return the probe. At the join,
    // interval 1 fits, interval 2 cannot, and interval 0 must replay its prefix.
    let mut probe = gpu
        .record_interval(&intervals[1], &group.status.view(&gpu), 1)
        .unwrap();
    let limit = crate::lifetime_tests::allocated_bytes();
    probe.release(&gpu);
    drop(probe);
    gpu.lane.batch.lock().unwrap().join = Some(group);
    crate::lifetime_tests::memory_limit(limit);
    let before = events().len();
    let completed = gpu.complete_for_host_consumer().unwrap();
    crate::lifetime_tests::memory_limit(usize::MAX);
    assert_eq!(completed.len(), 3);
    assert_eq!(completed[0].result.first_bad, Some(0));
    assert!(!completed[0].cancelled);
    assert!(completed[1..].iter().all(|r| r.cancelled));
    assert_eq!(word(&mut heap), 10);
    let ev = events();
    let pressure = ev[before..]
        .iter()
        .position(|e| *e == Event::Object("memory_pressure", 1))
        .unwrap()
        + before;
    assert!(
        ev[before..pressure]
            .iter()
            .filter(|e| **e == Event::Object("draw", 1))
            .count()
            == 1,
        "interval 1 must finish recording before interval 2 hits sustained pressure"
    );
    let status = ev[pressure..]
        .iter()
        .position(|e| *e == Event::StatusRead)
        .unwrap()
        + pressure;
    // The unsubmitted tail now returns its command storage to idle rather
    // than destroying it. Scratch release still precedes this status read and
    // is required for the successful bounded-memory prefix replay below.
    assert!(status > pressure);
    assert!(intervals[1..]
        .iter()
        .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Sealed)));
    assert!(gpu.phase_stats().command_lifecycle.commands_returned > 0);
    assert_eq!(gpu.phase_stats().queue_submissions, 2);
    assert_eq!(gpu.phase_stats().recovery_waits, 1);
    assert_eq!(gpu.submitted_interval_count(), 0);
    drop(intervals);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn another_lane_retains_heaps_without_evicting_an_eager_producers_heap() {
    let a = gpu();
    let b = std::mem::ManuallyDrop::new(Vk {
        shared: std::sync::Arc::clone(&a.shared),
        lane: Lane::default(),
    });
    a.retain_context_heaps(&[1]);
    let mut heap = fixture(&a, None);
    heap.recycle = true;
    heap.context_slot = Some((1, a.lane.context_heaps.lock().unwrap().take(1).unwrap().0));
    drop(heap);
    eager_fixture(&a, EagerSubmit::All);
    assert_eq!(a.submitted_interval_count(), 3);
    let before = events();

    // Exercise the actual retention entry point with a disjoint mirror LRU
    // while A's deferred copies still own their heap references.
    b.retain_context_heaps(&[2, 3]);
    b.retain_context_heaps(&[3, 4]);
    b.retain_context_heaps(&[]);
    assert_eq!(events(), before);
    assert!(b.lane.batch.lock().unwrap().retired.is_empty());
    assert!(b.lane.batch.lock().unwrap().sealed.is_empty());
    let (generation, owner) = a.lane.context_heaps.lock().unwrap().take(1).unwrap();
    assert!(owner.is_some());
    assert!(a
        .lane
        .context_heaps
        .lock()
        .unwrap()
        .put(1, generation, owner.unwrap())
        .is_none());

    // Only A may evict it; its own batch retains the allocation until all
    // submitted users are observed and forward completion has finished.
    assert_eq!(a.retain_context_heaps(&[]), 1);
    assert_eq!(a.lane.batch.lock().unwrap().retired.len(), 1);
    assert_eq!(events(), before);
    assert_eq!(a.complete_for_host_consumer().unwrap().len(), 3);
    assert_eq!(a.submitted_interval_count(), 0);
    assert!(a.lane.batch.lock().unwrap().retired.is_empty());
    a.destroy_resource_pools();
}

#[test]
fn consumer_recording_uses_policy_without_an_eager_offer_and_reports_each_seal() {
    use crate::lifetime_tests::{drain_after_recordings, fence_tracking, track_fences};
    for policy in [
        EagerSubmit::Off,
        EagerSubmit::Idle,
        EagerSubmit::Bounded,
        EagerSubmit::All,
    ] {
        for profile in [false, true] {
            for bad in [None, Some(0), Some(1), Some(2), Some(3), Some(6)] {
                let gpu = gpu();
                let mut heap = fixture_intervals(&gpu, bad, None, 7);
                gpu.lane.preparation_profile.set_enabled(profile);
                track_fences();
                // No eager offer: the runtime can defer all recording to its
                // consumer (cold compilation or resident intervals). Complete
                // the first enqueue at the third vkEndCommandBuffer boundary.
                assert!(gpu.lane.batch.lock().unwrap().join.is_none());
                drain_after_recordings(3);
                let results = gpu.complete_for_host_consumer_with_policy(policy).unwrap();
                let split = matches!(policy, EagerSubmit::Idle | EagerSubmit::Bounded);
                let stats = gpu.phase_stats();
                assert_eq!(stats.idle_submits, if split { 2 } else { 0 });
                assert_eq!(
                    stats.seals_idle,
                    u64::from(profile) * if split { 2 } else { 7 }
                );
                assert_eq!(stats.seals_busy, if profile && split { 5 } else { 0 });
                let mut recorded = 0;
                let enqueue_boundaries: Vec<_> = events()
                    .iter()
                    .filter_map(|event| match event {
                        Event::Object("recorded", _) => {
                            recorded += 1;
                            None
                        }
                        Event::Submit => Some(recorded),
                        Event::FenceComplete | Event::StatusRead => {
                            assert!(recorded >= 7, "recording must not observe results");
                            None
                        }
                        _ => None,
                    })
                    .collect();
                let expected: &[usize] = if split { &[1, 3, 7] } else { &[7] };
                // Fault recovery may enqueue after the original prefix, which
                // must still have escaped in exactly this recording order.
                assert_eq!(&enqueue_boundaries[..expected.len()], expected);
                if policy == EagerSubmit::Bounded {
                    assert_eq!(fence_tracking().2, 2);
                }
                assert_eq!(results.len(), 7);
                for (i, result) in results.iter().enumerate() {
                    assert_eq!(result.cancelled, bad.is_some_and(|b| i > b));
                    assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
                }
                let mut output = [0; 4];
                heap.read(7 * 4, &mut output).unwrap();
                assert_eq!(
                    u32::from_le_bytes(output),
                    bad.map_or(26, |i| 10 + i as u32)
                );
                drop(heap);
                gpu.destroy_resource_pools();
            }
        }
    }
}

#[test]
fn consumer_idle_prefix_survives_later_recording_and_fence_allocation_failures() {
    use crate::lifetime_tests::{drain_after_recordings, track_fences};
    for failure in ["end", "fence"] {
        for bad in [None, Some(0), Some(1), Some(2), Some(4)] {
            let gpu = gpu();
            let mut heap = fixture_intervals(&gpu, bad, None, 5);
            track_fences();
            drain_after_recordings(2);
            failures(&[(failure, 1)]);
            let results = gpu
                .complete_for_host_consumer_with_policy(EagerSubmit::Bounded)
                .unwrap();
            assert_eq!(gpu.phase_stats().idle_submits, 1);
            assert_eq!(results.len(), 5);
            for (i, result) in results.iter().enumerate() {
                assert_eq!(result.cancelled, bad.is_some_and(|b| i > b));
                assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
            }
            let mut output = [0; 4];
            heap.read(5 * 4, &mut output).unwrap();
            assert_eq!(
                u32::from_le_bytes(output),
                bad.map_or(24, |i| 10 + i as u32)
            );
            drop(heap);
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn bounded_flushes_ready_prefix_when_fences_drain_before_or_during_recording() {
    use crate::lifetime_tests::{
        complete_oldest_fence, drain_after_recordings, fence_tracking, track_fences,
    };
    // Busy: retain coalescing. Drained: send the first ready buffer. Draining
    // during recording: send the already recorded prefix at that boundary.
    for (drained, drain_during, first_tail_last) in
        [(false, false, 6), (true, false, 2), (false, true, 3)]
    {
        for bad in [None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(6)] {
            let gpu = gpu();
            let mut heap = fixture_intervals(&gpu, bad, None, 7);
            track_fences();
            eager_fixture(&gpu, EagerSubmit::Bounded);
            assert_eq!(gpu.submitted_interval_count(), 2);
            assert_eq!(gpu.phase_stats().idle_submits, 1);
            complete_oldest_fence();
            if drained {
                complete_oldest_fence();
            }
            if drain_during {
                drain_after_recordings(2);
            }
            let (status, joins) = {
                let batch = gpu.lane.batch.lock().unwrap();
                (
                    batch.join.as_ref().unwrap().status.memory,
                    gpu.join_origin_summary(),
                )
            };
            watch_status(status);
            let before = events().len();
            assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), 7);
            let ranges: Vec<_> = gpu
                .lane
                .batch
                .lock()
                .unwrap()
                .join
                .as_ref()
                .unwrap()
                .submissions
                .iter()
                .map(|s| (s.first, s.last))
                .collect();
            let mut expected = vec![(0, 0), (1, 1), (2, first_tail_last)];
            if first_tail_last < 6 {
                expected.push((first_tail_last + 1, 6));
            }
            assert_eq!(ranges, expected);
            let ev = events();
            let mut recorded = 0;
            for event in &ev[before..] {
                match event {
                    Event::Object("recorded", _) => recorded += 1,
                    Event::Submit => break,
                    _ => (),
                }
            }
            assert_eq!(recorded, first_tail_last - 1);
            assert_eq!(
                gpu.phase_stats().idle_submits,
                1 + u64::from(drained || drain_during)
            );
            assert_eq!(fence_tracking().2, 2, "preserve the busy submission bound");
            assert!(fence_tracking().1.is_empty());
            assert_eq!(gpu.phase_stats().fence_waits, 0);
            assert_eq!(gpu.phase_stats().resolved_intervals, 0);
            assert_eq!(gpu.join_origin_summary(), joins);
            assert!(!ev.contains(&Event::StatusRead));
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(completed.len(), 7);
            for (i, result) in completed.iter().enumerate() {
                assert_eq!(result.cancelled, bad.is_some_and(|b| i > b));
                assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
            }
            let mut output = [0; 4];
            heap.read(7 * 4, &mut output).unwrap();
            assert_eq!(
                u32::from_le_bytes(output),
                bad.map_or(26, |i| 10 + i as u32)
            );
            drop(heap);
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn bounded_idle_flush_accepts_already_observed_fence_owners() {
    use crate::lifetime_tests::{complete_oldest_fence, track_fences};
    let gpu = gpu();
    let heap = fixture_intervals(&gpu, None, None, 5);
    track_fences();
    eager_fixture(&gpu, EagerSubmit::Bounded);
    complete_oldest_fence();
    complete_oldest_fence();
    gpu.release_signalled_scratch();
    let all_observed = {
        let batch = gpu.lane.batch.lock().unwrap();
        batch
            .join
            .as_ref()
            .unwrap()
            .submissions
            .iter()
            .all(|s| !s.objects.in_flight)
    };
    assert!(all_observed);
    assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), 5);
    assert_eq!(gpu.phase_stats().idle_submits, 2);
    assert_eq!(gpu.phase_stats().queue_submissions, 4);
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    assert!(!events().contains(&Event::StatusRead));
    assert_eq!(gpu.complete_for_host_consumer().unwrap().len(), 5);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn bounded_idle_flush_preserves_status_offsets_when_later_recording_or_fence_allocation_fails() {
    use crate::lifetime_tests::track_fences;
    for failure in ["end", "fence"] {
        for bad in [None, Some(0), Some(1), Some(2), Some(4)] {
            let gpu = gpu();
            let mut heap = fixture_intervals(&gpu, bad, None, 5);
            track_fences();
            failures(&[(failure, 1)]);
            assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), 1);
            {
                let batch = gpu.lane.batch.lock().unwrap();
                let group = batch.join.as_ref().unwrap();
                assert!(group.stopped);
                assert_eq!(group.next_status, 1);
                assert_eq!(group.submissions.len(), 1);
                assert!(batch.sealed[1..]
                    .iter()
                    .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Sealed)));
            }
            assert_eq!(gpu.phase_stats().idle_submits, 1);
            assert_eq!(gpu.phase_stats().fence_waits, 0);
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(completed.len(), 5);
            for (i, result) in completed.iter().enumerate() {
                assert_eq!(result.cancelled, bad.is_some_and(|b| i > b));
                assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
            }
            let mut output = [0; 4];
            heap.read(5 * 4, &mut output).unwrap();
            assert_eq!(
                u32::from_le_bytes(output),
                bad.map_or(24, |i| 10 + i as u32)
            );
            drop(heap);
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn bounded_eager_admits_two_busy_submissions_and_polls_without_observing_results() {
    use crate::lifetime_tests::{complete_oldest_fence, fence_tracking, track_fences};
    let gpu = gpu();
    let heap = fixture(&gpu, None);
    track_fences();
    let intervals = std::mem::take(&mut gpu.lane.batch.lock().unwrap().sealed);
    for (i, interval) in intervals.iter().enumerate() {
        gpu.lane.batch.lock().unwrap().sealed.push(interval.clone());
        assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), (i + 1).min(2));
    }
    assert_eq!(gpu.outstanding_intervals(), 2);
    assert!(!gpu.eager_submission_ready(EagerSubmit::Bounded));
    assert_eq!(gpu.phase_stats().queue_submissions, 2);
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    assert_eq!(gpu.phase_stats().resolved_intervals, 0);
    assert!(matches!(
        *intervals[2].state.lock().unwrap(),
        IntervalState::Sealed
    ));
    let status_memory = gpu
        .lane
        .batch
        .lock()
        .unwrap()
        .join
        .as_ref()
        .unwrap()
        .status
        .memory;
    watch_status(status_memory);
    complete_oldest_fence();
    assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), 3);
    assert_eq!(gpu.outstanding_intervals(), 2);
    assert_eq!(fence_tracking().2, 2);
    assert!(fence_tracking().1.is_empty());
    assert!(!events().contains(&Event::StatusRead));
    // Polling a completed owner does not validate or release it.
    assert!(intervals
        .iter()
        .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Submitted(..))));
    gpu.complete_for_host_consumer().unwrap();
    assert_eq!(gpu.phase_stats().resolved_intervals, 3);
    assert_eq!(gpu.phase_stats().fence_waits, 1);
    drop(intervals);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn completion_poll_submits_a_coalesced_tail_without_another_seal_or_guest_observation() {
    use crate::lifetime_tests::{complete_oldest_fence, fence_tracking, track_fences};
    // Include faults on either side of the cap and inside the coalesced tail.
    for bad in [None, Some(0), Some(1), Some(2), Some(5), Some(8)] {
        let gpu = gpu();
        assert!(!gpu.eager_submission_ready(EagerSubmit::Bounded));
        let mut heap = fixture_intervals(&gpu, bad, None, 9);
        track_fences();
        eager_fixture(&gpu, EagerSubmit::Bounded);
        assert_eq!(gpu.submitted_interval_count(), 2);
        assert_eq!(gpu.phase_stats().queue_submissions, 2);
        let (intervals, status) = {
            let batch = gpu.lane.batch.lock().unwrap();
            (
                batch.sealed.clone(),
                batch.join.as_ref().unwrap().status.memory,
            )
        };
        watch_status(status);
        let joins = gpu.join_origin_summary();
        // Repeated busy polls neither record the tail nor add submissions.
        for _ in 0..4 {
            assert!(!gpu.eager_submission_ready(EagerSubmit::Bounded));
            assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), 2);
        }
        assert!(intervals[2..]
            .iter()
            .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Sealed)));
        complete_oldest_fence();
        // This is a draw-preparation poll: no seal, wait or consumer join.
        assert!(gpu.eager_submission_ready(EagerSubmit::Bounded));
        assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), 9);
        assert_eq!(gpu.phase_stats().queue_submissions, 3);
        assert_eq!(gpu.outstanding_intervals(), 8);
        assert_eq!(fence_tracking().2, 2, "keep one executing and one queued");
        assert!(!gpu.eager_submission_ready(EagerSubmit::Bounded));
        assert_eq!(gpu.submit_sealed(EagerSubmit::Bounded), 9);
        assert_eq!(
            gpu.phase_stats().queue_submissions,
            3,
            "no empty submission"
        );
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        assert_eq!(gpu.phase_stats().resolved_intervals, 0);
        assert_eq!(gpu.join_origin_summary(), joins);
        assert!(!events().contains(&Event::StatusRead));
        assert!(intervals
            .iter()
            .all(|i| matches!(*i.state.lock().unwrap(), IntervalState::Submitted(..))));
        // More eager offers must not bypass live-recording admission.
        let excess = gpu.recording_budget_bytes() - gpu.recorded_bytes() + 1;
        assert!(!gpu.recording_budget_accepts(excess));
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        let completed = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(completed.len(), 9);
        for (i, result) in completed.iter().enumerate() {
            assert_eq!(result.cancelled, bad.is_some_and(|b| i > b));
            assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
        }
        let mut output = [0; 4];
        heap.read(9 * 4, &mut output).unwrap();
        assert_eq!(
            u32::from_le_bytes(output),
            bad.map_or(28, |i| 10 + i as u32)
        );
        drop(intervals);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn bounded_consumer_waits_for_oldest_slot_then_latest_completion_at_every_join() {
    use crate::lifetime_tests::{fence_tracking, track_fences};
    for reason in ["resource_budget", "htile_metadata_read", "eop_label"] {
        for bad in [None, Some(0), Some(1), Some(2)] {
            let gpu = gpu();
            let mut heap = fixture(&gpu, bad);
            track_fences();
            eager_fixture(&gpu, EagerSubmit::Bounded);
            assert_eq!(gpu.phase_stats().queue_submissions, 2);
            let status_memory = gpu
                .lane
                .batch
                .lock()
                .unwrap()
                .join
                .as_ref()
                .unwrap()
                .status
                .memory;
            watch_status(status_memory);
            let _scope = gpu.wait_scope(reason, "status_and_publication", "none", 9);
            let completed = gpu.complete_for_host_consumer().unwrap();
            let (submitted, waits, peak) = fence_tracking();
            assert_eq!(peak, 2, "the join tail must obey the same cap");
            assert_eq!(
                &waits[..2],
                &[submitted[0], submitted[2]],
                "admission waits on its oldest owner; publication waits for the tail"
            );
            assert_eq!(completed.len(), 3);
            assert_eq!(word(&mut heap), bad.map_or(22, |i| 10 + i as u32));
            for (i, result) in completed.iter().enumerate() {
                assert_eq!(result.cancelled, bad.is_some_and(|b| i > b));
                assert_eq!(result.result.first_bad, (bad == Some(i)).then_some(0));
            }
            let ev = events();
            let first_read = ev.iter().position(|e| *e == Event::StatusRead).unwrap();
            assert_eq!(
                ev[..first_read]
                    .iter()
                    .filter(|e| **e == Event::FenceComplete)
                    .count(),
                2,
                "never inspect status at the admission-only wait"
            );
            assert!(gpu.wait_origin_summary().contains(reason));
            assert!(gpu.wait_origin_us_summary().contains(reason));
            let durations = gpu.wait_origin_us_summary();
            let total: u64 = durations
                .trim_matches(['{', '}'])
                .split(',')
                .map(|s| s.rsplit_once(':').unwrap().1.parse::<u64>().unwrap())
                .sum();
            assert_eq!(total, gpu.phase_stats().wait_us);
            assert_eq!(gpu.attributed_waits(), gpu.phase_stats().fence_waits);
            drop(heap);
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn overlap_ab_arms_keep_their_admission_behavior_with_busy_fences() {
    use crate::lifetime_tests::{fence_tracking, track_fences};
    for (policy, expected) in [
        (EagerSubmit::Off, 0),
        (EagerSubmit::Idle, 1),
        (EagerSubmit::Bounded, 2),
        (EagerSubmit::All, 3),
    ] {
        let gpu = gpu();
        let heap = fixture(&gpu, None);
        track_fences();
        eager_fixture(&gpu, policy);
        assert_eq!(gpu.phase_stats().queue_submissions, expected);
        assert_eq!(
            gpu.phase_stats().idle_submits,
            u64::from(matches!(policy, EagerSubmit::Idle | EagerSubmit::Bounded))
        );
        assert_eq!(gpu.outstanding_intervals() as u64, expected);
        assert_eq!(fence_tracking().2 as u64, expected);
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        gpu.complete_for_host_consumer().unwrap();
        assert_eq!(gpu.phase_stats().resolved_intervals, 3);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn warm_command_objects_preserve_every_fault_prefix_without_new_allocations() {
    for bad in [None, Some(0), Some(1), Some(2)] {
        let gpu = gpu();
        let mut cold = None;
        for _ in 0..2 {
            let mut heap = fixture(&gpu, bad);
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(completed.len(), 3);
            for (i, c) in completed.iter().enumerate() {
                assert_eq!(c.cancelled, bad.is_some_and(|bad| i > bad));
                assert_eq!(c.result.first_bad, (bad == Some(i)).then_some(0));
            }
            assert_eq!(word(&mut heap), bad.map_or(22, |k| 10 + k as u32));
            let stats = gpu.phase_stats().command_lifecycle;
            if let Some(before) = cold {
                let before: super::super::CommandLifecycleStats = before;
                assert_eq!(stats.pools_created, before.pools_created);
                assert_eq!(stats.buffers_allocated, before.buffers_allocated);
                assert_eq!(stats.fences_created, before.fences_created);
                assert!(stats.commands_reused > before.commands_reused);
                assert!(stats.fences_reset > before.fences_reset);
            }
            cold = Some(stats);
            drop(heap);
            gpu.discard_batch();
        }
        gpu.destroy_resource_pools();
    }
}
