// SPDX-License-Identifier: BSD-2-Clause
//! Host-driver checks for interval ownership and real private-buffer rollback.
//! Raster and publication byte semantics are covered by the imported GPU tests.
use super::*;
use crate::lifetime_tests::{events, gpu, Event};

fn interval(gpu: &Vk, heap: &Buffer<'_>, flag: u32, payload: u32) {
    let mut bytes = flag.to_le_bytes().to_vec();
    bytes.extend(payload.to_le_bytes());
    let mut batch = gpu.lane.batch.lock().unwrap();
    batch.commands.push(Command::Load {
        front: vk::Image::null(),
        scratch: vk::Image::null(),
        initialized: true,
        clear: false,
        width: 1,
        height: 1,
        pixels: vec![0; 4],
        tiling: None,
    });
    batch.commands.push(Command::Upload {
        buffer: heap.buffer,
        offset: 0,
        bytes,
    });
    batch.commands.push(Command::Draw {
        prepared: Prepared {
            blend_constants: [0.; 4],
            stencil_reference: [0; 2],
            profile_key: 0,
            guest_key: 0,
            textures: None,
            pipeline: vk::Pipeline::null(),
            layout: vk::PipelineLayout::null(),
            viewport: Default::default(),
            scissor: Default::default(),
            push: [0; 96],
            count: 3,
            instances: 1,
            vertex_prepass: None,
            launch: None,
        },
        source: vk::Image::null(),
        image: vk::Image::null(),
        renderpass: vk::RenderPass::null(),
        framebuffer: vk::Framebuffer::null(),
        width: 1,
        height: 1,
        status: (heap.buffer, 0),
        depth_image: None,
    });
}
fn target(gpu: &Vk) {
    gpu.lane.target_cache.lock().unwrap().active = Some(CachedTarget {
        front: CachedImage::take(&mut Objects::new(gpu)),
        scratch: CachedImage::take(&mut Objects::new(gpu)),
        key: target_cache::Key::colour(1, 1),
        initialized: true,
    });
}
#[test]
fn sealed_intervals_submit_once_and_keep_command_pools_until_completion() {
    let gpu = gpu();
    let mut heap = Buffer::scratch(
        &gpu,
        16,
        vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
    )
    .unwrap();
    heap.write(0, &[0; 16]).unwrap();
    gpu.set_deferred(true);
    for payload in [11, 22, 33] {
        interval(&gpu, &heap, 0, payload);
        gpu.seal_interval(4, [None, None], None, false).unwrap();
        assert_eq!(
            gpu.phase_stats().fence_waits,
            0,
            "sealing cannot submit or wait"
        );
        assert!(gpu
            .lane
            .batch
            .lock()
            .unwrap()
            .references_buffer(heap.buffer));
    }
    let completed = gpu.complete_for_host_consumer().unwrap();
    assert_eq!(completed.len(), 3);
    for interval in completed {
        assert!(!interval.cancelled);
        assert_eq!(interval.result.flags, [0]);
        assert_eq!(interval.result.first_bad, None);
    }
    let ev = events();
    assert_eq!(ev.iter().filter(|e| **e == Event::Submit).count(), 1);
    assert_eq!(gpu.phase_stats().fence_waits, 1);
    assert_eq!(gpu.lane.wait_attribution.lock().unwrap().count(), 1);
    let fence = ev.iter().position(|e| *e == Event::FenceComplete).unwrap();
    for (i, event) in ev.iter().enumerate() {
        if matches!(event, Event::Object("command_pool", _)) {
            assert!(
                i > fence,
                "recorded command pool retired before the shared fence"
            );
        }
    }
    assert!(!gpu
        .lane
        .batch
        .lock()
        .unwrap()
        .references_buffer(heap.buffer));
    drop(heap);
    gpu.destroy_resource_pools();
}
#[test]
fn first_middle_and_last_interval_faults_undo_suffix_heap_writes_without_replaying_predecessors() {
    for bad in 0..3 {
        let gpu = gpu();
        target(&gpu);
        let mut heap = Buffer::scratch(
            &gpu,
            16,
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
        )
        .unwrap();
        heap.write(0, &[0; 16]).unwrap();
        gpu.set_deferred(true);
        for i in 0..3 {
            interval(&gpu, &heap, u32::from(i == bad), 11 * (i as u32 + 1));
            gpu.seal_interval(4, [None, None], None, false).unwrap();
        }
        let completed = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(completed.len(), 3);
        for (i, interval) in completed.iter().enumerate() {
            assert_eq!(interval.cancelled, i > bad);
            if i <= bad {
                assert_eq!(interval.result.first_bad, (i == bad).then_some(0));
                assert_eq!(interval.result.flags, [u32::from(i == bad)]);
            }
        }
        let mut value = [0; 4];
        heap.read(4, &mut value).unwrap();
        assert_eq!(
            u32::from_le_bytes(value),
            11 * (bad as u32 + 1),
            "a cancelled interval overwrote the failing draw's private inputs"
        );
        assert_eq!(
            events()
                .iter()
                .filter(|e| **e == Event::Object("draw", 1))
                .count(),
            3,
            "prefix recovery must not repeat a committed predecessor"
        );
        assert_eq!(gpu.phase_stats().recovery_waits, (3 - bad) as u64);
        assert_eq!(
            gpu.phase_stats().fence_waits,
            1 + gpu.phase_stats().recovery_waits
        );
        assert_eq!(
            gpu.lane.wait_attribution.lock().unwrap().count(),
            gpu.phase_stats().fence_waits
        );
        gpu.lane.target_cache.lock().unwrap().active.take();
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn failed_native_reservation_keeps_the_active_commands_and_owners() {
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
    let plan = TransferPlan::new(layout, 64, 64, 1).unwrap();
    gpu.lane.batch.lock().unwrap().commands.push(Command::Load {
        front: vk::Image::null(),
        scratch: vk::Image::null(),
        initialized: true,
        clear: false,
        width: 64,
        height: 64,
        pixels: vec![17; plan.tiled_bytes()],
        tiling: Some(plan),
    });
    let mark = gpu.recorded_bytes();
    // This host driver deliberately refuses native image allocation.
    assert!(gpu.seal_interval(0, [None, None], None, true).is_err());
    assert_eq!(
        gpu.recorded_bytes(),
        mark,
        "failed sealing lost retained LOAD state"
    );
    assert_eq!(gpu.lane.batch.lock().unwrap().commands.len(), 1);
    assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    gpu.discard_batch();
    gpu.destroy_resource_pools();
}

#[test]
fn native_versions_are_reserved_without_waiting_and_own_their_raw_load_baselines() {
    let gpu = crate::lifetime_tests::gpu_with_native_images();
    let layout = opgpu_tiling::Layout::new(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        opgpu_tiling::Surface {
            tile_index: 5,
            element_bytes: 4,
            pitch: 16,
            height: 16,
        },
    )
    .unwrap();
    let plan = TransferPlan::new(layout, 16, 16, 1).unwrap();
    let mut heap = Buffer::scratch(
        &gpu,
        16,
        vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
    )
    .unwrap();
    heap.write(0, &[0; 16]).unwrap();
    gpu.set_deferred(true);
    let mut tokens = Vec::new();
    for value in [17, 29, 43] {
        interval(&gpu, &heap, 0, value);
        {
            let mut batch = gpu.lane.batch.lock().unwrap();
            let Command::Load {
                tiling,
                pixels,
                width,
                height,
                ..
            } = &mut batch.commands[0]
            else {
                unreachable!()
            };
            *tiling = Some(plan.clone());
            *pixels = vec![value as u8; plan.tiled_bytes()];
            *width = 16;
            *height = 16;
        }
        let ordinal = gpu.seal_interval(0, [None, None], None, true).unwrap();
        let token = gpu.sealed_native_surfaces(ordinal)[0].unwrap();
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        assert_eq!(
            gpu.surface_source_len(SurfaceSource::Native(token))
                .unwrap(),
            plan.tiled_bytes()
        );
        tokens.push((token, value));
    }
    let completed = gpu.complete_for_host_consumer().unwrap();
    assert_eq!(gpu.phase_stats().fence_waits, 1);
    assert_eq!(completed.len(), 3);
    for ((token, value), output) in tokens.into_iter().zip(completed) {
        assert!(!output.cancelled);
        assert_eq!(output.result.colour_gpu, Some(token));
        assert_eq!(
            gpu.read_surface_baseline(token).unwrap(),
            vec![value as u8; plan.tiled_bytes()]
        );
        gpu.discard_surface(token);
    }
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn cancelled_active_native_snapshot_never_becomes_a_host_result() {
    let gpu = crate::lifetime_tests::gpu_with_native_images();
    target(&gpu);
    gpu.set_deferred(true);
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
    let plan = TransferPlan::new(layout, 64, 64, 1).unwrap();
    let token = gpu
        .snapshot_target_tiled(&plan, &vec![17; plan.tiled_bytes()])
        .unwrap();
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    assert!(
        gpu.read_surface(token).is_err(),
        "an unsubmitted snapshot cannot expose scratch bytes"
    );
    assert!(gpu.discard_unfinished_draw());
    assert!(
        gpu.read_surface(token).is_err(),
        "cancellation cannot mark private scratch initialized"
    );
    gpu.discard_surface(token);
    assert!(gpu
        .surface_source_len(SurfaceSource::Retained(token))
        .is_err());
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    gpu.lane.target_cache.lock().unwrap().active.take();
    gpu.destroy_resource_pools();
}

#[test]
fn imported_empty_pixel_loads_budget_snapshots_readbacks_and_conversions_before_admission() {
    let gpu = gpu();
    let layout = opgpu_tiling::Layout::new(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        opgpu_tiling::Surface {
            tile_index: 5,
            element_bytes: 4,
            pitch: 8192,
            height: 4096,
        },
    )
    .unwrap();
    let mut plan = TransferPlan::new(layout, 8192, 4096, 1).unwrap();
    plan.source = Some(SurfaceSource::Imported(host_import::recording_test_range(
        plan.tiled_bytes(),
    )));
    assert_eq!(plan.tiled_bytes(), 128 * 1024 * 1024);
    gpu.lane.batch.lock().unwrap().commands.push(Command::Load {
        front: vk::Image::null(),
        scratch: vk::Image::null(),
        initialized: true,
        clear: false,
        width: 8192,
        height: 4096,
        pixels: vec![],
        tiling: Some(plan.clone()),
    });
    assert!(
        gpu.recorded_bytes() >= 4 * plan.tiled_bytes(),
        "an empty CPU snapshot does not imply empty GPU allocation requirements"
    );
    assert!(
        !gpu.recording_budget_accepts(Vk::attachment_recording_bytes(
            plan.tiled_bytes(),
            plan.linear_bytes()
        )),
        "a second large interval must complete the first before admission"
    );
    gpu.discard_batch();
    assert_eq!(gpu.recorded_bytes(), 0);
    assert!(gpu.recording_budget_accepts(Vk::attachment_recording_bytes(16384, 16384)));
    gpu.destroy_resource_pools();
}

fn budget_load(width: u32, height: u32, image: u64) -> Command {
    use ash::vk::Handle;
    let layout = opgpu_tiling::Layout::new(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        opgpu_tiling::Surface {
            tile_index: 5,
            element_bytes: 4,
            pitch: width,
            height,
        },
    )
    .unwrap();
    let mut plan = TransferPlan::new(layout, width, height, 1).unwrap();
    plan.source = Some(SurfaceSource::Imported(host_import::recording_test_range(
        plan.tiled_bytes(),
    )));
    Command::Load {
        front: vk::Image::from_raw(image),
        scratch: vk::Image::from_raw(image + 1),
        initialized: true,
        clear: false,
        width,
        height,
        pixels: vec![],
        tiling: Some(plan),
    }
}
#[test]
fn twenty_two_draws_with_eleven_eight_mib_imported_loads_fit_the_smallest_device_budget() {
    for reused in [true, false] {
        let gpu = gpu();
        let heap = Buffer::scratch(
            &gpu,
            16,
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
        )
        .unwrap();
        for index in 0..11 {
            assert!(gpu.recording_budget_accepts(Vk::attachment_recording_bytes(
                8 * 1024 * 1024,
                8 * 1024 * 1024
            )));
            gpu.lane.batch.lock().unwrap().commands.push(budget_load(
                2048,
                1024,
                if reused { 10 } else { 10 + index * 2 },
            ));
            for _ in 0..2 {
                let start = gpu.lane.batch.lock().unwrap().commands.len();
                interval(&gpu, &heap, 0, 0);
                gpu.lane.batch.lock().unwrap().commands.remove(start); // helper's 1x1 LOAD
            }
            gpu.seal_interval(0, [None, None], None, false).unwrap();
        }
        let bytes = gpu.recorded_bytes();
        assert!(bytes >= 11 * 32 * 1024 * 1024);
        assert!(
            bytes < (if reused { 400 } else { 560 }) * 1024 * 1024,
            "{bytes}: CPU-empty imports must not get phantom pixel/recovery copies"
        );
        assert!(gpu.recording_budget_accepts(0));
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        gpu.discard_batch();
        drop(heap);
        gpu.destroy_resource_pools();
    }
}
#[test]
fn nine_1080p_colour_depth_intervals_fit_without_signalled_release_or_a_larger_cap() {
    use ash::vk::Handle;
    let gpu = gpu();
    let heap = Buffer::scratch(
        &gpu,
        16,
        vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
    )
    .unwrap();
    let bytes = 2048 * 1088 * 4;
    for draws in [1, 2, 1, 1, 1, 1, 7, 2, 6] {
        // Conservatively use 1080p colour AND depth for every interval, including
        // those that were smaller or colour-only in the diagnosis. No GPU work
        // is submitted here, so no signalled scratch can help admission.
        assert!(gpu.recording_budget_accepts(2 * Vk::attachment_recording_bytes(bytes, bytes)));
        let Command::Load { tiling, .. } = budget_load(2048, 1088, 10) else {
            unreachable!()
        };
        {
            let mut batch = gpu.lane.batch.lock().unwrap();
            batch.commands.push(budget_load(2048, 1088, 10));
            batch.commands.push(Command::DepthLoad {
                image: vk::Image::from_raw(20),
                width: 2048,
                height: 1088,
                format: DepthFormat::D32,
                pixels: vec![],
                tiling,
            });
        }
        for _ in 0..draws {
            let start = gpu.lane.batch.lock().unwrap().commands.len();
            interval(&gpu, &heap, 0, 0);
            gpu.lane.batch.lock().unwrap().commands.remove(start);
        }
        gpu.seal_interval(0, [None, None], None, false).unwrap();
        assert!(gpu.recording_budget_accepts(0));
    }
    assert!(gpu.recorded_bytes() < 768 * 1024 * 1024);
    assert_eq!(gpu.phase_stats().signalled_scratch_bytes, 0);
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    gpu.discard_batch();
    drop(heap);
    gpu.destroy_resource_pools();
}
#[test]
fn huge_targets_hit_the_memory_budget_long_before_sixty_four_intervals() {
    let gpu = gpu();
    let mut admitted = 0;
    for _ in 0..64 {
        let next = Vk::attachment_recording_bytes(128 * 1024 * 1024, 128 * 1024 * 1024);
        if !gpu.recording_budget_accepts(next) {
            break;
        }
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(budget_load(8192, 4096, 10));
        gpu.seal_interval(0, [None, None], None, false).unwrap();
        admitted += 1;
    }
    assert_eq!(admitted, 1);
    // A single oversized interval may run alone; it must never accumulate
    // multiple GiB while waiting for the 64-interval count limit.
    assert!(gpu.recorded_bytes() < 1024 * 1024 * 1024);
    gpu.discard_batch();
    gpu.destroy_resource_pools();
}
#[test]
fn repeated_clear_records_and_reused_target_handles_add_no_new_allocations() {
    let gpu = gpu();
    gpu.lane
        .batch
        .lock()
        .unwrap()
        .commands
        .push(budget_load(2048, 1024, 10));
    let before = gpu.recorded_bytes();
    for _ in 0..22 {
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::Clear {
                buffer: vk::Buffer::null(),
                offset: 0,
                len: 256 * 1024 * 1024,
            });
    }
    // The first Clear initializes the destination, so backup_ranges needs no
    // rollback buffer. Repeating it never allocates another 256 MiB heap.
    assert_eq!(gpu.recorded_bytes(), before);
    gpu.discard_batch();
    gpu.destroy_resource_pools();
}

// Host driver exercises the actual public draw admission path, without a loader.
#[test]
fn independent_imported_depth_planes_admit_empty_cpu_pixels_and_reject_invalid_capabilities() {
    for stencil in [false, true] {
        for metadata in [false, true] {
            let mut gpu = crate::lifetime_tests::gpu_with_native_images();
            std::sync::Arc::get_mut(&mut gpu.shared)
                .unwrap()
                .depth_formats = [true; 3];
            target(&gpu);
            gpu.set_deferred(true);
            let heap = gpu.heap(16).unwrap();
            let mut push = [0; 96];
            push[8..16].copy_from_slice(&heap.address().to_le_bytes());
            let layout = |element_bytes| {
                opgpu_tiling::Layout::new(
                    &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                    opgpu_tiling::Surface {
                        tile_index: 5,
                        element_bytes,
                        pitch: 16,
                        height: 16,
                    },
                )
                .unwrap()
            };
            let mut plan =
                TransferPlan::depth_planes(layout(4), stencil.then(|| layout(1)), 1, 1).unwrap();
            plan.htile_bytes = if metadata { 16384 } else { 0 };
            let mut lengths = vec![plan.layout.size_bytes(1) as usize];
            if let Some(s) = plan.stencil_layout {
                lengths.push(s.size_bytes(1) as usize);
            }
            if metadata {
                lengths.push(plan.htile_bytes);
            }
            let mut offset = 0;
            for len in lengths {
                plan.plane_sources
                    .push((offset, host_import::admission_test_range(&gpu, len)));
                offset += len;
            }
            let format = if stencil {
                DepthFormat::D32S8
            } else {
                DepthFormat::D32
            };
            let draw = |p| Draw {
                profile_key: 0,
                guest_key: 0,
                raster_discard: false,
                pipeline_fallback: None,
                vs: &[],
                ps: &[],
                push: &push,
                width: 1,
                height: 1,
                viewport: [0., 0., 1., 1.],
                depth: [0., 1.],
                scissor: [0, 0, 1, 1],
                cull: 0,
                clockwise: false,
                write_mask: 15,
                count: 3,
                instances: 1,
                blend: Default::default(),
                blend_constants: [0.; 4],
                textures: [&[], &[]],
                depth_buffer: Some(DepthBuffer {
                    pixels: &[],
                    tiling: Some(p),
                    compare: 1,
                    test: true,
                    write: true,
                    format,
                    stencil: Default::default(),
                }),
            };
            let mut invalid = plan.clone();
            invalid.plane_sources[0].1 =
                host_import::recording_test_range(plan.layout.size_bytes(1) as usize);
            assert!(gpu
                .draw_resident(&draw(&invalid))
                .unwrap_err()
                .contains("foreign host import"));
            let mut gap = plan.clone();
            gap.plane_sources[0].0 = 4;
            assert!(gpu.draw_resident(&draw(&gap)).is_err());
            let mut incomplete = plan.clone();
            incomplete.plane_sources[0].1 = host_import::admission_test_range(&gpu, 4);
            assert!(gpu.draw_resident(&draw(&incomplete)).is_err());
            let mut bad_compare = draw(&plan);
            bad_compare.depth_buffer.as_mut().unwrap().compare = 8;
            assert!(gpu.draw_resident(&bad_compare).is_err());
            assert_eq!(gpu.draw_resident(&draw(&plan)).unwrap(), None);
            assert_eq!(gpu.phase_stats().queued_draws, 1);
            assert_eq!(gpu.phase_stats().fence_waits, 0);
            gpu.discard_batch();
            gpu.lane.target_cache.lock().unwrap().active.take();
            gpu.imports.lock().unwrap().destroy(&gpu.device);
            drop(heap);
            gpu.lane
                .heap_cache
                .lock()
                .unwrap()
                .take()
                .map(|b| unsafe { b.release(&gpu.device) });
            gpu.destroy_resource_pools();
        }
    }
}

#[test]
fn active_surface_snapshots_charge_all_token_buffers_once() {
    let gpu = crate::lifetime_tests::gpu_with_native_images();
    target(&gpu);
    gpu.set_deferred(true);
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
    let plan = TransferPlan::new(layout, 64, 64, 1).unwrap();
    let mut tokens = vec![];
    for _ in 0..3 {
        let before = gpu.recorded_bytes();
        let token = gpu
            .snapshot_target_tiled(&plan, &vec![17; plan.tiled_bytes()])
            .unwrap();
        assert_eq!(
            gpu.recorded_bytes() - before,
            3 * plan.tiled_bytes() + 12,
            "each snapshot owns baseline, output and linear buffers; interval scratch is shared"
        );
        assert_eq!(
            gpu.recorded_bytes(),
            gpu.recorded_bytes(),
            "a repeated probe charges no extra references"
        );
        gpu.seal_interval(0, [None, None], None, false).unwrap();
        tokens.push(token);
    }
    gpu.discard_batch();
    assert_eq!(gpu.recorded_bytes(), 0);
    for token in tokens {
        gpu.discard_surface(token);
    }
    gpu.lane.target_cache.lock().unwrap().active.take();
    gpu.destroy_resource_pools();
}

// Count allocations on this test's thread only. Repeated budget probes must
// neither rebuild rollback vectors nor scan immutable sealed command owners.
struct CountAllocations;
thread_local! {
    static ALLOCATIONS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}
fn allocation() {
    let _ = ALLOCATIONS.try_with(|n| {
        if let Some(v) = n.get() {
            n.set(Some(v + 1));
        }
    });
}
unsafe impl std::alloc::GlobalAlloc for CountAllocations {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        allocation();
        unsafe { std::alloc::GlobalAlloc::alloc(&std::alloc::System, layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        unsafe { std::alloc::GlobalAlloc::dealloc(&std::alloc::System, ptr, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        allocation();
        unsafe { std::alloc::GlobalAlloc::alloc_zeroed(&std::alloc::System, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        allocation();
        unsafe { std::alloc::GlobalAlloc::realloc(&std::alloc::System, ptr, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: CountAllocations = CountAllocations;
fn allocations(f: impl FnOnce()) -> usize {
    ALLOCATIONS.with(|n| n.set(Some(0)));
    f();
    ALLOCATIONS.with(|n| n.replace(None).unwrap())
}
#[test]
fn fragmented_upload_budget_probes_cache_sealed_and_incremental_active_charges() {
    use ash::vk::Handle;
    let gpu = gpu();
    let heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    interval(&gpu, &heap, 0, 0);
    let draw = gpu.lane.batch.lock().unwrap().commands.pop().unwrap();
    let buffer = vk::Buffer::from_raw(200);
    for offset in (0..4096).step_by(8) {
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::Upload {
                buffer,
                offset,
                bytes: vec![0; 4],
            });
    }
    gpu.lane.batch.lock().unwrap().commands.push(draw);
    for offset in (0..4096).step_by(4) {
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::Upload {
                buffer,
                offset,
                bytes: vec![1; 4],
            });
    }
    let active = gpu.recorded_bytes();
    assert_eq!(
        allocations(|| {
            assert_eq!(gpu.recorded_bytes(), active);
        }),
        0
    );
    gpu.seal_interval(0, [None, None], None, false).unwrap();
    assert_eq!(gpu.recorded_bytes(), active);
    assert_eq!(
        allocations(|| {
            for _ in 0..22 {
                assert_eq!(gpu.recorded_bytes(), active);
            }
        }),
        0,
        "immutable sealed uploads must never be reconstructed during a budget probe"
    );
    gpu.lane
        .batch
        .lock()
        .unwrap()
        .commands
        .push(Command::Clear {
            buffer,
            offset: 0,
            len: 4,
        });
    let added = allocations(|| {
        assert!(gpu.recorded_bytes() > active);
    });
    assert!(
        added <= 1,
        "one appended span must not revisit sealed uploads: {added} allocations"
    );
    gpu.discard_unfinished_draw();
    assert_eq!(
        gpu.recorded_bytes(),
        active,
        "cancelled active work must keep the sealed charge"
    );
    gpu.discard_batch();
    assert_eq!(gpu.recorded_bytes(), 0);
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn skip_only_draws_preserve_active_budget_spans_and_owner_identities() {
    use ash::vk::Handle;
    let gpu = crate::lifetime_tests::gpu_with_native_images();
    target(&gpu);
    let heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    gpu.set_deferred(true);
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
    let plan = TransferPlan::new(layout, 64, 64, 1).unwrap();
    let baseline = vec![17; plan.tiled_bytes()];
    let sealed = gpu.snapshot_target_tiled(&plan, &baseline).unwrap();
    interval(&gpu, &heap, 0, 0);
    gpu.seal_interval(0, [None, None], None, false).unwrap();
    let active = gpu.snapshot_target_tiled(&plan, &baseline).unwrap();
    interval(&gpu, &heap, 0, 0);
    let draw = gpu.lane.batch.lock().unwrap().commands.pop().unwrap();
    for offset in (0..4096).step_by(8) {
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::Upload {
                buffer: vk::Buffer::from_raw(200),
                offset,
                bytes: vec![0; 4],
            });
    }
    gpu.lane.batch.lock().unwrap().commands.push(draw);
    let charged = gpu.recorded_bytes();
    let count = allocations(|| {
        for _ in 0..22 {
            assert!(!gpu.discard_unfinished_draw());
            assert_eq!(gpu.recorded_bytes(), charged);
        }
    });
    assert_eq!(
        count, 0,
        "skip-only cancellation must keep the active cache"
    );
    gpu.discard_batch();
    assert!(!gpu.discard_unfinished_draw());
    assert_eq!(gpu.recorded_bytes(), 0);
    gpu.discard_surface(sealed);
    gpu.discard_surface(active);
    gpu.lane.target_cache.lock().unwrap().active.take();
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn native_load_and_later_conversion_share_one_baseline_charge() {
    let gpu = crate::lifetime_tests::gpu_with_native_images();
    gpu.set_deferred(true);
    let heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    interval(&gpu, &heap, 0, 0);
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
    let plan = TransferPlan::new(layout, 64, 64, 1).unwrap();
    {
        let mut batch = gpu.lane.batch.lock().unwrap();
        let Command::Load {
            pixels,
            tiling,
            width,
            height,
            ..
        } = &mut batch.commands[0]
        else {
            unreachable!()
        };
        *pixels = vec![0; plan.tiled_bytes()];
        *tiling = Some(plan.clone());
        *width = 64;
        *height = 64;
    }
    let ordinal = gpu.seal_interval(0, [None, None], None, true).unwrap();
    let token = gpu.sealed_native_surfaces(ordinal)[0].unwrap();
    let before = gpu.recorded_bytes();
    gpu.surface_address(token).unwrap();
    let after = gpu.recorded_bytes();
    assert_eq!(
        after - before,
        2 * plan.tiled_bytes() + 12,
        "new output and linear buffers are charged; the reserved baseline is already charged"
    );
    gpu.surface_address(token).unwrap();
    assert_eq!(
        gpu.recorded_bytes(),
        after,
        "another reference to the same conversion allocates nothing"
    );
    gpu.seal_interval(0, [None, None], None, false).unwrap();
    assert_eq!(gpu.recorded_bytes(), after);
    gpu.discard_batch();
    gpu.discard_surface(token);
    drop(heap);
    gpu.destroy_resource_pools();
}
