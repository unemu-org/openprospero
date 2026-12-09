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
            blend: Default::default(),
            mrt_blend: None,
            blend_constants: [0.; 4],
            stencil_reference: [0; 2],
            depth_bounds: None,
            profile_key: 0,
            guest_key: 0,
            textures: None,
            pipeline: pipeline::PipelineRef::Ready(vk::Pipeline::null()),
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
        key: target_cache::Key::colour(1, 1, ColourFormat::Bgra8),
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
        gpu.recorded_bytes() >= 3 * plan.tiled_bytes(),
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
        assert!(bytes >= 11 * 24 * 1024 * 1024);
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
                publication_required: true,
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
                    bounds: None,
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
pub(crate) fn allocations(f: impl FnOnce()) -> usize {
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
fn native_load_and_later_conversion_keep_retained_owners_in_residency() {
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
    let resident_before = gpu.native_surface_bytes();
    gpu.surface_address(token).unwrap();
    assert_eq!(
        gpu.native_surface_bytes() - resident_before,
        plan.tiled_bytes() as u64
    );
    let after = gpu.recorded_bytes();
    assert_eq!(
        after - before,
        plan.linear_bytes() + 12,
        "only conversion scratch is charged to recording; baseline/output/image belong to residency"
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

// Exercise production sealing with driver-reported D32/D32S8 allocation sizes.
// This models the board regression: native retention must not consume the last
// recording bytes reserved for the next attachment.
#[test]
fn retained_depth_uses_shared_residency_instead_of_recording_headroom() {
    for format in [DepthFormat::D32, DepthFormat::D32S8] {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        let other = std::mem::ManuallyDrop::new(Vk {
            shared: gpu.shared.clone(),
            lane: Lane::default(),
        });
        let heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
        gpu.set_deferred(true);
        let make_layout = |element_bytes| {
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
        let plan = TransferPlan::depth_planes(
            make_layout(4),
            (format == DepthFormat::D32S8).then(|| make_layout(1)),
            16,
            16,
        )
        .unwrap();
        let record = |gpu: &Vk| {
            interval(gpu, &heap, 0, 0);
            let mut load = plan.clone();
            load.source = Some(SurfaceSource::Imported(host_import::recording_test_range(
                plan.tiled_bytes(),
            )));
            gpu.lane.batch.lock().unwrap().commands.insert(
                1,
                Command::DepthLoad {
                    publication_required: true,
                    image: vk::Image::null(),
                    format,
                    pixels: vec![],
                    tiling: Some(load),
                    width: 16,
                    height: 16,
                },
            );
        };
        record(&gpu);
        gpu.seal_interval_with_depth(4, [None, None], vec![], None, false, false)
            .unwrap();
        let ordinary = gpu.recorded_bytes();
        gpu.discard_batch();
        record(&gpu);
        let ordinal = gpu
            .seal_interval_with_depth(4, [None, None], vec![], None, false, true)
            .unwrap();
        let token = gpu.sealed_native_surfaces(ordinal)[1].unwrap();
        assert_eq!(
            gpu.recorded_bytes(),
            ordinary - plan.tiled_bytes(),
            "the baseline moved to residency; recording scratch is still bounded"
        );
        let actual = {
            let baseline = gpu.borrow_surface_baseline(token).unwrap();
            let image = gpu
                .native_image(SurfaceSource::Native(token))
                .unwrap()
                .unwrap()
                .0;
            unsafe {
                gpu.device
                    .get_buffer_memory_requirements(baseline.buffer)
                    .size
                    + gpu.device.get_image_memory_requirements(image).size
            }
        };
        assert!(
            actual > plan.tiled_bytes() as u64 + plan.linear_bytes() as u64,
            "host driver deliberately pads native allocations beyond pixel bytes"
        );
        assert_eq!(gpu.native_surface_bytes(), actual);
        assert_eq!(
            other.native_surface_bytes(),
            actual,
            "all contexts share the ceiling"
        );
        let charged = gpu.recorded_bytes();
        let mut buffers = Default::default();
        let mut images = Default::default();
        assert_eq!(
            gpu.surface_recording_bytes(token, &mut buffers, &mut images),
            0
        );
        gpu.pin_surface(token).unwrap();
        gpu.discard_surface(token);
        assert_eq!(
            other.native_surface_bytes(),
            actual,
            "pinned versions cannot escape the bound"
        );
        {
            let mut batch = gpu.lane.batch.lock().unwrap();
            batch.recording.sealed_bytes = gpu.recording_budget_bytes() - 1;
        }
        assert!(
            gpu.recording_budget_accepts(1),
            "native retention does not replace the HTILE join with a budget drain"
        );
        assert!(
            !gpu.recording_budget_accepts(2),
            "transient recording still has its original hard bound"
        );
        gpu.lane.batch.lock().unwrap().recording.sealed_bytes = charged;
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        gpu.discard_batch();
        assert_eq!(other.native_surface_bytes(), actual);
        gpu.unpin_surface(token);
        assert_eq!(other.native_surface_bytes(), 0);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

#[test]
fn eager_depth_snapshots_keep_raw_baseline_ownership_through_readonly_and_cancelled_restore() {
    for (failing, cropped) in [(false, false), (true, false), (false, true), (true, true)] {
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
        let mut heap = Buffer::scratch(
            &gpu,
            16,
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
        )
        .unwrap();
        heap.write(0, &[0; 16]).unwrap();
        target(&gpu);
        gpu.set_deferred(true);
        let mut versions = Vec::new();
        let mut raw_sources = Vec::new();
        for (index, value) in [17u8, 29, 43].into_iter().enumerate() {
            let bytes = layout.size_bytes(1) as usize;
            let mut raw = Buffer::scratch(
                &gpu,
                bytes,
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
            )
            .unwrap();
            raw.write(0, &vec![value; bytes]).unwrap();
            let mut baseline = Buffer::scratch(
                &gpu,
                bytes,
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
            )
            .unwrap();
            baseline.write(0, &vec![value; bytes]).unwrap();
            let source = gpu.retain_surface(&mut baseline, &mut raw);
            let (width, height) = if index == 2 && cropped {
                (8, 12)
            } else {
                (16, 16)
            };
            let mut plan = TransferPlan::depth_planes(layout, None, width, height).unwrap();
            plan.source = Some(SurfaceSource::Retained(source));
            if index == 2 {
                plan.attachment = Some(versions[0]);
            }
            plan.validate_depth(DepthFormat::D32, width, height)
                .unwrap();
            gpu.validate_native_plan(&plan, Some(DepthFormat::D32))
                .unwrap();
            interval(&gpu, &heap, u32::from(failing && index == 1), value as u32);
            let objects = gpu
                .image_objects(
                    width,
                    height,
                    DepthFormat::D32.vk(),
                    DepthFormat::D32.aspect(),
                    vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                )
                .unwrap();
            let rendered = objects.image;
            gpu.lane.batch.lock().unwrap().depth = Some(objects);
            gpu.lane.batch.lock().unwrap().commands.insert(
                1,
                Command::DepthLoad {
                    publication_required: true,
                    image: rendered,
                    format: DepthFormat::D32,
                    pixels: vec![],
                    tiling: Some(plan),
                    width,
                    height,
                },
            );
            // No depth destination models a read-only plane. It must still
            // retain its logical input without acquiring publication authority.
            let ordinal = gpu
                .seal_interval_with_depth(4, [None, None], vec![], None, false, true)
                .unwrap();
            let output = gpu.sealed_native_surfaces(ordinal);
            assert_eq!(output[0], None, "faithful colour publication is unchanged");
            let token = output[1].unwrap();
            assert_eq!(
                gpu.native_image(SurfaceSource::Native(token))
                    .unwrap()
                    .unwrap()
                    .0,
                rendered
            );
            versions.push(token);
            raw_sources.push(source);
            assert_eq!(gpu.phase_stats().fence_waits, 0);
        }
        let completed = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(completed.len(), 3);
        assert_eq!(completed[2].cancelled, failing);
        assert_eq!(completed[1].result.first_bad.is_some(), failing);
        for (index, (&token, result)) in versions.iter().zip(&completed).enumerate() {
            if !result.cancelled {
                assert_eq!(result.result.depth_gpu, Some(token));
                assert!(!result.result.depth_published);
                assert_eq!(
                    gpu.read_surface_baseline(token).unwrap(),
                    vec![[17, 29, 43][index]; layout.size_bytes(1) as usize]
                );
            }
        }
        // Independent source/result owners can all be retired. A duplicate
        // borrowed baseline transfer would double-free or corrupt this check.
        for token in versions.into_iter().chain(raw_sources) {
            gpu.discard_surface(token);
        }
        assert_eq!(gpu.native_surface_bytes(), 0);
        drop(heap);
        drop(
            gpu.lane
                .target_cache
                .lock()
                .unwrap()
                .drain()
                .collect::<Vec<_>>(),
        );
        gpu.destroy_resource_pools();
    }
}

#[test]
fn failed_eager_depth_reservation_can_seal_the_unchanged_publication_interval() {
    let gpu = gpu(); // Native image allocation is deliberately refused.
    let mut heap = Buffer::scratch(
        &gpu,
        16,
        vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
    )
    .unwrap();
    heap.write(0, &[0; 16]).unwrap();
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
    let plan = TransferPlan::depth_planes(layout, None, 16, 16).unwrap();
    gpu.set_deferred(true);
    interval(&gpu, &heap, 0, 17);
    gpu.lane.batch.lock().unwrap().commands.insert(
        1,
        Command::DepthLoad {
            publication_required: true,
            image: vk::Image::null(),
            format: DepthFormat::D32,
            width: 16,
            height: 16,
            pixels: vec![17; plan.tiled_bytes()],
            tiling: Some(plan),
        },
    );
    let charge = gpu.recorded_bytes();
    assert!(gpu
        .seal_interval_with_depth(4, [None, None], vec![], None, false, true)
        .is_err());
    assert_eq!(gpu.recorded_bytes(), charge);
    assert_eq!(gpu.lane.batch.lock().unwrap().commands.len(), 4);
    assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
    let ordinal = gpu
        .seal_interval_with_depth(4, [None, None], vec![], None, false, false)
        .unwrap();
    assert_eq!(gpu.sealed_native_surfaces(ordinal), [None, None]);
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    gpu.discard_batch();
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn synchronous_retention_refusal_preserves_the_ordinary_finish_and_valid_prefix() {
    for bad in [false, true] {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        let mut heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
        heap.write(0, &[0; 16]).unwrap();
        target(&gpu);
        gpu.set_deferred(true);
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
        let plan = TransferPlan::depth_planes(layout, None, 16, 16).unwrap();
        interval(&gpu, &heap, 0, 17);
        gpu.lane.batch.lock().unwrap().commands.insert(
            1,
            Command::DepthLoad {
                publication_required: true,
                image: vk::Image::null(),
                format: DepthFormat::D32,
                pixels: vec![17; plan.tiled_bytes()],
                tiling: Some(plan),
                width: 16,
                height: 16,
            },
        );
        if bad {
            interval(&gpu, &heap, 1, 29);
        }
        // A different context can consume the entire shared hard budget.
        let pressure = gpu.reserve_residency_bytes(NATIVE_RESIDENCY_LIMIT).unwrap();
        let commands = gpu.lane.batch.lock().unwrap().commands.len();
        let charge = gpu.recorded_bytes();
        assert!(gpu.finish_batch_retaining().unwrap().is_none());
        assert!(gpu.lane.batch.lock().unwrap().sealed.is_empty());
        assert_eq!(gpu.lane.batch.lock().unwrap().commands.len(), commands);
        assert_eq!(gpu.recorded_bytes(), charge);
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        let mut pixels = [0; 4];
        let result = gpu.finish_batch(&mut pixels).unwrap();
        assert_eq!(result.first_bad, bad.then_some(1));
        assert_eq!(result.flags[0], 0, "the valid prefix must still complete");
        assert_eq!(result.depth_gpu, None);
        drop(pressure);
        drop(heap);
        gpu.destroy_resource_pools();
    }
}

// Capacity-only descriptors keep this a default host test. LOAD plans, native
// allocation ownership and admission run through production code; no GiB of
// texture payload and no raster driver are required.
#[test]
fn celeste_like_retained_depth_frame_has_zero_resource_budget_drains() {
    {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        *gpu.recording_heap_bytes.lock().unwrap() = 16 * 1024 * 1024 * 1024;
        let heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
        let res5_texture_bytes = 915_776_112;
        let textures = crate::texture::tests::warmed_budget_descriptors(&gpu, res5_texture_bytes);
        gpu.set_deferred(true);
        let layout = |element_bytes| {
            opgpu_tiling::Layout::new(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                opgpu_tiling::Surface {
                    tile_index: 0,
                    element_bytes,
                    pitch: 2048,
                    height: 1152,
                },
            )
            .unwrap()
        };
        let mut tokens = Vec::new();
        let mut resource_drains = 0;
        for (index, draws) in [1, 2, 1, 1, 1, 1, 7, 2, 6].into_iter().enumerate() {
            let stencil = matches!(index, 1 | 4);
            let format = if stencil {
                DepthFormat::D32S8
            } else {
                DepthFormat::D32
            };
            let mut plan =
                TransferPlan::depth_planes(layout(4), stencil.then(|| layout(1)), 1920, 1088)
                    .unwrap();
            plan.htile_bytes = if index >= 4 { 196608 } else { 0 };
            // Returning D32 uses raw Z/HTILE LOAD, not the D32S8 image.
            let z_bytes = plan.layout.size_bytes(1) as usize;
            plan.plane_sources
                .push((0, host_import::recording_test_range(z_bytes)));
            let mut offset = z_bytes;
            if let Some(s) = plan.stencil_layout {
                let size = s.size_bytes(1) as usize;
                plan.plane_sources
                    .push((offset, host_import::recording_test_range(size)));
                offset += size;
            }
            if plan.htile_bytes != 0 {
                plan.plane_sources
                    .push((offset, host_import::recording_test_range(plan.htile_bytes)));
            }
            let admission = Vk::attachment_recording_bytes(2048 * 1088 * 4, 2048 * 1088 * 4)
                + Vk::attachment_recording_bytes(plan.tiled_bytes(), plan.linear_bytes());
            resource_drains += u64::from(!gpu.recording_budget_accepts(admission));
            let objects = gpu
                .image_objects(
                    1920,
                    1088,
                    format.vk(),
                    format.aspect(),
                    vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                )
                .unwrap();
            let rendered = objects.image;
            {
                let mut batch = gpu.lane.batch.lock().unwrap();
                batch.commands.push(budget_load(2048, 1088, 100000));
                batch.commands.push(Command::DepthLoad {
                    publication_required: true,
                    image: rendered,
                    width: 1920,
                    height: 1088,
                    format,
                    pixels: vec![],
                    tiling: Some(plan),
                });
                batch.depth = Some(objects);
            }
            for _ in 0..draws {
                let start = gpu.lane.batch.lock().unwrap().commands.len();
                interval(&gpu, &heap, 0, 0);
                let mut batch = gpu.lane.batch.lock().unwrap();
                batch.commands.remove(start);
                let Command::Draw { prepared, .. } = batch.commands.last_mut().unwrap() else {
                    unreachable!()
                };
                prepared.textures = Some(crate::texture::tests::share_descriptors(&textures));
                // Check the same draw-start budget decision as the runtime.
                drop(batch);
                resource_drains += u64::from(!gpu.recording_budget_accepts(0));
            }
            let retaining = matches!(index, 1 | 2 | 4);
            let ordinal = gpu
                .seal_interval_with_depth(0, [None, None], vec![], None, false, retaining)
                .unwrap();
            if retaining {
                let token = gpu.sealed_native_surfaces(ordinal)[1].unwrap();
                assert_eq!(
                    gpu.native_image(SurfaceSource::Native(token))
                        .unwrap()
                        .unwrap()
                        .0,
                    rendered,
                    "retention owns the rendered image, without allocating a duplicate"
                );
                tokens.push(token);
            }
            resource_drains += u64::from(!gpu.recording_budget_accepts(0));
        }
        let credits = gpu.recording_credit_bytes();
        assert_eq!(credits.iter().sum::<usize>(), gpu.recorded_bytes());
        assert_eq!(
            resource_drains,
            0,
            "bytes={}, credits={credits:?}",
            gpu.recorded_bytes()
        );
        assert_eq!(credits[0], res5_texture_bytes / 2);
        assert_eq!(
            gpu.texture_stats().image_released_conversion_bytes,
            (res5_texture_bytes / 2) as u64
        );
        eprintln!("celeste_like recording_bytes={} recording_credits={credits:?} native_bytes={} reserved_bytes={} resource_drains={resource_drains}", gpu.recorded_bytes(), gpu.native_surface_bytes(), gpu.residency_reserved_bytes());
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        assert_eq!(
            gpu.phase_stats().signalled_scratch_bytes,
            0,
            "no fence polling or early completion may rescue this frame"
        );
        assert!(
            gpu.native_surface_bytes() + gpu.residency_reserved_bytes()
                <= crate::NATIVE_RESIDENCY_LIMIT
        );
        gpu.discard_batch();
        for token in tokens {
            gpu.discard_surface(token);
        }
        assert_eq!(gpu.native_surface_bytes(), 0);
        drop((textures, heap));
        crate::texture::tests::drain_descriptors(&gpu);
    }
}

#[test]
fn pipeline_compile_failure_recovers_prefix_and_cancels_later_intervals() {
    for earlier_shader_fault in [false, true] {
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
        for (i, payload) in [11, 22, 33].into_iter().enumerate() {
            interval(
                &gpu,
                &heap,
                u32::from(earlier_shader_fault && i == 0),
                payload,
            );
            if i >= 1 {
                let mut batch = gpu.lane.batch.lock().unwrap();
                let Command::Draw { prepared, .. } = batch.commands.last_mut().unwrap() else {
                    unreachable!()
                };
                prepared.textures = Some(crate::texture::tests::cached_unready_conversion(
                    &gpu, i as u64,
                ));
                if i == 1 {
                    prepared.pipeline = pipeline::PipelineRef::failed_for_test(
                        "graphics pipeline: ERROR_OUT_OF_DEVICE_MEMORY",
                    );
                }
            }
            gpu.seal_interval(4, [None, None], None, false).unwrap();
        }
        let completed = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(completed.len(), 3);
        assert_eq!(
            completed[0].result.first_bad,
            earlier_shader_fault.then_some(0)
        );
        assert_eq!(completed[1].cancelled, earlier_shader_fault);
        if !earlier_shader_fault {
            assert_eq!(completed[1].result.first_bad, Some(0));
            assert_eq!(completed[1].result.flags, [pipeline::COMPILE_FAILURE]);
        }
        assert_eq!(
            completed[1].result.pipeline_error,
            Some((0, "graphics pipeline: ERROR_OUT_OF_DEVICE_MEMORY".into()))
        );
        assert!(completed[2].cancelled);
        let mut payload = [0; 4];
        heap.read(4, &mut payload).unwrap();
        // Recovery's valid prefix includes the upload before the rejected draw;
        // the later interval's speculative upload must have been rolled back.
        assert_eq!(
            u32::from_le_bytes(payload),
            if earlier_shader_fault { 11 } else { 22 }
        );
        assert!(gpu.textures.lock().unwrap().pending_gpu_conversions());
        gpu.end_submit();
        assert!(!gpu.textures.lock().unwrap().pending_gpu_conversions());
        assert!(gpu.texture_stats().image_evictions >= 1);
        drop(heap);
        crate::texture::tests::drain_descriptors(&gpu);
    }
}

#[test]
fn eager_colour_versions_reuse_native_pixels_and_keep_raw_recovery_baselines() {
    for failing in [false, true] {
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
        let bytes = layout.size_bytes(1) as usize;
        let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
        let mut baseline = Buffer::scratch(&gpu, bytes, usage).unwrap();
        let mut raw = Buffer::scratch(&gpu, bytes, usage).unwrap();
        baseline.write(0, &vec![17; bytes]).unwrap();
        raw.write(0, &vec![17; bytes]).unwrap();
        let source = gpu.retain_surface(&mut baseline, &mut raw);
        let mut heap = Buffer::scratch(&gpu, 16, usage).unwrap();
        heap.write(0, &[0; 16]).unwrap();
        target(&gpu);
        gpu.set_deferred(true);
        let mut versions = Vec::new();
        for index in 0..3 {
            interval(&gpu, &heap, u32::from(failing && index == 1), 0);
            let mut plan = TransferPlan::new(layout, 16, 16, 1).unwrap();
            plan.source = Some(SurfaceSource::Retained(source));
            plan.attachment = versions.last().copied();
            gpu.validate_native_plan(&plan, None).unwrap();
            if plan.attachment.is_some() {
                let mut invalid = plan.clone();
                invalid.source = None;
                assert!(
                    invalid.key(0).is_err(),
                    "reuse needs an ordered raw baseline"
                );
                let mut invalid = plan.clone();
                invalid.depth_clear = Some(0);
                assert!(invalid.key(0).is_err());
                let mut invalid = plan.clone();
                invalid.swap_rb = !plan.swap_rb;
                assert!(gpu.validate_native_plan(&invalid, None).is_err());
                let mut invalid = plan.clone();
                invalid.width = 8;
                assert!(gpu.validate_native_plan(&invalid, None).is_err());
            }
            {
                let mut batch = gpu.lane.batch.lock().unwrap();
                let Command::Load {
                    width,
                    height,
                    pixels,
                    tiling,
                    ..
                } = &mut batch.commands[0]
                else {
                    unreachable!()
                };
                *width = 16;
                *height = 16;
                pixels.clear();
                *tiling = Some(plan);
            }
            let ordinal = gpu
                .seal_interval_with_attachments(0, [None, None], vec![], None, false, true, false)
                .unwrap();
            versions.push(gpu.sealed_native_surfaces(ordinal)[0].unwrap());
            assert_eq!(gpu.phase_stats().fence_waits, 0);
        }
        let completed = gpu.complete_for_host_consumer().unwrap();
        assert_eq!(completed.len(), 3);
        assert!(!completed[0].cancelled);
        assert_eq!(completed[1].result.first_bad, failing.then_some(0));
        assert_eq!(completed[2].cancelled, failing);
        for &token in &versions[..if failing { 2 } else { 3 }] {
            assert_eq!(gpu.read_surface_baseline(token).unwrap(), vec![17; bytes]);
        }
        assert!(
            events()
                .iter()
                .filter(|e| matches!(e, Event::Object("native_copy", _)))
                .count()
                >= 3
        );
        for token in versions {
            gpu.discard_surface(token);
        }
        gpu.discard_surface(source);
        gpu.lane.target_cache.lock().unwrap().active.take();
        drop(heap);
        gpu.destroy_resource_pools();
        assert_eq!(gpu.native_surface_bytes(), 0);
    }
}

#[test]
fn colour_reservations_allocate_only_during_warmup_and_report_their_cost() {
    let mut gpu = crate::lifetime_tests::gpu_with_native_images();
    gpu.preparation_profile().set_enabled(true);
    let heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    gpu.set_deferred(true);
    let allocations = || {
        events()
            .iter()
            .filter(|e| matches!(e, Event::Object("image_allocation_attempt", _)))
            .count()
    };
    let mut warm = 0;
    for frame in 0..3 {
        let mut tokens = Vec::new();
        // Five live retained versions, like dp1's five useful reloads. Different
        // extents must have independent keys, not a single recycled image.
        for width in [16, 32, 16, 32, 16] {
            interval(&gpu, &heap, 0, 0);
            let layout = opgpu_tiling::Layout::new(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                opgpu_tiling::Surface {
                    tile_index: 5,
                    element_bytes: 4,
                    pitch: width,
                    height: 16,
                },
            )
            .unwrap();
            let plan = TransferPlan::new(layout, width, 16, 1).unwrap();
            {
                let mut batch = gpu.lane.batch.lock().unwrap();
                let Command::Load { tiling, .. } = &mut batch.commands[0] else {
                    unreachable!()
                };
                *tiling = Some(plan);
            }
            let ordinal = gpu
                .seal_interval_with_attachments(0, [None, None], vec![], None, false, true, false)
                .unwrap();
            let token = gpu.sealed_native_surfaces(ordinal)[0].unwrap();
            let image = gpu
                .native_image(SurfaceSource::Native(token))
                .unwrap()
                .unwrap()
                .0;
            assert!(
                !tokens.iter().any(|&old| gpu
                    .native_image(SurfaceSource::Native(old))
                    .unwrap()
                    .unwrap()
                    .0
                    == image),
                "pending intervals cannot share immutable native storage"
            );
            tokens.push(token);
        }
        if frame == 0 {
            warm = allocations();
            assert_eq!(warm, 5);
        } else {
            assert_eq!(
                allocations(),
                warm,
                "steady frames must not allocate colour images"
            );
        }
        // Even a discarded producer stays allocated until its recovery pin goes.
        let pinned = tokens[0];
        gpu.pin_surface(pinned).unwrap();
        gpu.discard_batch();
        assert_eq!(gpu.native_colour_image_pool.lock().unwrap().len(), 4);
        assert!(gpu.native_surface_bytes() > 0);
        gpu.unpin_surface(pinned);
        assert_eq!(gpu.native_colour_image_pool.lock().unwrap().len(), 5);
        assert_eq!(gpu.native_surface_bytes(), 0);
    }
    let fields = gpu
        .preparation_profile()
        .stats()
        .fields_since(PrepStats::default(), 0);
    for field in [
        "prep_native_surface_reservations=15",
        "prep_attachment_image_pool_hits=10",
        "prep_attachment_image_pool_misses=5",
    ] {
        assert!(fields.split_whitespace().any(|f| f == field), "{fields}");
    }
    assert!(
        fields
            .split_whitespace()
            .find_map(|f| f.strip_prefix("prep_native_surface_reservation_ns="))
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    drop(heap);
    unsafe { std::mem::ManuallyDrop::drop(&mut gpu) };
    assert_eq!(crate::lifetime_tests::allocated_bytes(), 0);
}

#[test]
fn colour_retention_refusal_leaves_the_eager_interval_available_for_fallback() {
    let gpu = gpu(); // Mock refuses native image allocations.
    let heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    gpu.set_deferred(true);
    interval(&gpu, &heap, 0, 0);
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
    {
        let mut batch = gpu.lane.batch.lock().unwrap();
        let Command::Load { tiling, .. } = &mut batch.commands[0] else {
            unreachable!()
        };
        *tiling = Some(TransferPlan::new(layout, 1, 1, 1).unwrap());
    }
    let before = gpu.lane.batch.lock().unwrap().commands.len();
    assert!(gpu
        .seal_interval_with_attachments(4, [None, None], vec![], None, false, true, false,)
        .is_err());
    assert_eq!(gpu.lane.batch.lock().unwrap().commands.len(), before);
    assert_eq!(gpu.native_surface_bytes(), 0);
    gpu.seal_interval(4, [None, None], None, false).unwrap();
    gpu.discard_batch();
    drop(heap);
    gpu.destroy_resource_pools();
}

#[test]
fn d32s8_to_d32_reattachment_bridges_only_native_z_without_detile() {
    use ash::vk::Handle;
    let gpu = crate::lifetime_tests::gpu_with_native_images();
    let layout = |bytes| {
        opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: bytes,
                pitch: 16,
                height: 16,
            },
        )
        .unwrap()
    };
    let source_plan = TransferPlan::depth_planes(layout(4), Some(layout(1)), 16, 16).unwrap();
    let token = gpu
        .reserve_native_surface(&source_plan, Some(DepthFormat::D32S8))
        .unwrap();
    let source_image = gpu
        .native_image(SurfaceSource::Native(token))
        .unwrap()
        .unwrap()
        .0;
    let mut request = TransferPlan::depth_planes(layout(4), None, 8, 12).unwrap();
    request.attachment = Some(token);
    let mut baseline = Buffer::scratch(
        &gpu,
        request.tiled_bytes(),
        vk::BufferUsageFlags::TRANSFER_SRC,
    )
    .unwrap();
    let mut raw = Buffer::scratch(
        &gpu,
        request.tiled_bytes(),
        vk::BufferUsageFlags::TRANSFER_SRC,
    )
    .unwrap();
    let raw_token = gpu.retain_surface(&mut baseline, &mut raw);
    request.source = Some(SurfaceSource::Retained(raw_token));
    let mut heap = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    heap.write(0, &[0; 16]).unwrap();
    target(&gpu);
    interval(&gpu, &heap, 0, 0);
    let depth = gpu
        .image_objects(
            8,
            12,
            DepthFormat::D32.vk(),
            DepthFormat::D32.aspect(),
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )
        .unwrap();
    let image = depth.image;
    gpu.lane.batch.lock().unwrap().depth = Some(depth);
    gpu.lane.batch.lock().unwrap().commands.insert(
        1,
        Command::DepthLoad {
            publication_required: false,
            image,
            format: DepthFormat::D32,
            pixels: vec![0; request.tiled_bytes()],
            tiling: Some(request),
            width: 8,
            height: 12,
        },
    );
    gpu.seal_interval_with_depth(4, [None, None], vec![], None, false, true)
        .unwrap();
    assert_eq!(gpu.phase_stats().fence_waits, 0);
    let complete = gpu.complete_for_host_consumer().unwrap();
    assert_eq!(complete.len(), 1);
    assert!(events().contains(&Event::Object("image_readback", source_image.as_raw())));
    assert!(
        !events().contains(&Event::Object("native_copy", source_image.as_raw())),
        "different depth formats cannot use vkCmdCopyImage"
    );
    assert_eq!(gpu.surface_stats().detiles, 0);
    gpu.discard_surface(token);
    gpu.discard_surface(raw_token);
    drop(heap);
    gpu.destroy_resource_pools();
}
