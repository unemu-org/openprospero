// SPDX-License-Identifier: BSD-2-Clause
// Compiled only by lifetime_tests.rs. Authored shaders, no external fixtures.
use super::*;
use opgpu_tiling::{Layout, RowSize, Surface, Tables};

// Authored GLSL, generated with glslangValidator -V --target-env vulkan1.1 -Os:
// Vertex:
//   #version 450
//   void main() {
//       vec2 p = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2);
//       gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
//   }
// Fragment:
//   #version 450
//   #extension GL_EXT_buffer_reference : require
//   layout(buffer_reference, std430, buffer_reference_align=4) buffer Status { uint value; };
//   layout(push_constant) uniform Push {
//       layout(offset=0) uint flag;
//       layout(offset=4) uint colour;
//       layout(offset=8) Status status;
//   } p;
//   layout(location=0) out vec4 colour;
//   void main() {
//       if (p.flag != 0) atomicOr(p.status.value, p.flag);
//       colour = vec4(float(p.colour) / 255.0, 0.5, 0.0, 1.0);
//   }
// These fixtures use the production 96-byte push/relocated launch ABI.
const POOL_VERT: &[u32] = &[
    0x07230203, 0x00010300, 0x0008000b, 0x0000002c, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0007000f, 0x00000000, 0x00000004, 0x6e69616d, 0x00000000, 0x0000000c, 0x0000001d, 0x00030003,
    0x00000002, 0x000001c2, 0x00040005, 0x00000004, 0x6e69616d, 0x00000000, 0x00060005, 0x0000000c,
    0x565f6c67, 0x65747265, 0x646e4978, 0x00007865, 0x00060005, 0x0000001b, 0x505f6c67, 0x65567265,
    0x78657472, 0x00000000, 0x00060006, 0x0000001b, 0x00000000, 0x505f6c67, 0x7469736f, 0x006e6f69,
    0x00070006, 0x0000001b, 0x00000001, 0x505f6c67, 0x746e696f, 0x657a6953, 0x00000000, 0x00070006,
    0x0000001b, 0x00000002, 0x435f6c67, 0x4470696c, 0x61747369, 0x0065636e, 0x00070006, 0x0000001b,
    0x00000003, 0x435f6c67, 0x446c6c75, 0x61747369, 0x0065636e, 0x00030005, 0x0000001d, 0x00000000,
    0x00040047, 0x0000000c, 0x0000000b, 0x0000002a, 0x00030047, 0x0000001b, 0x00000002, 0x00050048,
    0x0000001b, 0x00000000, 0x0000000b, 0x00000000, 0x00050048, 0x0000001b, 0x00000001, 0x0000000b,
    0x00000001, 0x00050048, 0x0000001b, 0x00000002, 0x0000000b, 0x00000003, 0x00050048, 0x0000001b,
    0x00000003, 0x0000000b, 0x00000004, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002,
    0x00030016, 0x00000006, 0x00000020, 0x00040017, 0x00000007, 0x00000006, 0x00000002, 0x00040015,
    0x0000000a, 0x00000020, 0x00000001, 0x00040020, 0x0000000b, 0x00000001, 0x0000000a, 0x0004003b,
    0x0000000b, 0x0000000c, 0x00000001, 0x0004002b, 0x0000000a, 0x0000000e, 0x00000001, 0x0004002b,
    0x0000000a, 0x00000010, 0x00000002, 0x00040017, 0x00000017, 0x00000006, 0x00000004, 0x00040015,
    0x00000018, 0x00000020, 0x00000000, 0x0004002b, 0x00000018, 0x00000019, 0x00000001, 0x0004001c,
    0x0000001a, 0x00000006, 0x00000019, 0x0006001e, 0x0000001b, 0x00000017, 0x00000006, 0x0000001a,
    0x0000001a, 0x00040020, 0x0000001c, 0x00000003, 0x0000001b, 0x0004003b, 0x0000001c, 0x0000001d,
    0x00000003, 0x0004002b, 0x0000000a, 0x0000001e, 0x00000000, 0x0004002b, 0x00000006, 0x00000020,
    0x40000000, 0x0004002b, 0x00000006, 0x00000022, 0x3f800000, 0x0004002b, 0x00000006, 0x00000025,
    0x00000000, 0x00040020, 0x00000029, 0x00000003, 0x00000017, 0x0005002c, 0x00000007, 0x0000002b,
    0x00000022, 0x00000022, 0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8,
    0x00000005, 0x0004003d, 0x0000000a, 0x0000000d, 0x0000000c, 0x000500c4, 0x0000000a, 0x0000000f,
    0x0000000d, 0x0000000e, 0x000500c7, 0x0000000a, 0x00000011, 0x0000000f, 0x00000010, 0x0004006f,
    0x00000006, 0x00000012, 0x00000011, 0x000500c7, 0x0000000a, 0x00000014, 0x0000000d, 0x00000010,
    0x0004006f, 0x00000006, 0x00000015, 0x00000014, 0x00050050, 0x00000007, 0x00000016, 0x00000012,
    0x00000015, 0x0005008e, 0x00000007, 0x00000021, 0x00000016, 0x00000020, 0x00050083, 0x00000007,
    0x00000024, 0x00000021, 0x0000002b, 0x00050051, 0x00000006, 0x00000026, 0x00000024, 0x00000000,
    0x00050051, 0x00000006, 0x00000027, 0x00000024, 0x00000001, 0x00070050, 0x00000017, 0x00000028,
    0x00000026, 0x00000027, 0x00000025, 0x00000022, 0x00050041, 0x00000029, 0x0000002a, 0x0000001d,
    0x0000001e, 0x0003003e, 0x0000002a, 0x00000028, 0x000100fd, 0x00010038,
];
const POOL_FRAG: &[u32] = &[
    0x07230203, 0x00010300, 0x0008000b, 0x0000002f, 0x00000000, 0x00020011, 0x00000001, 0x00020011,
    0x000014e3, 0x0009000a, 0x5f565053, 0x5f52484b, 0x73796870, 0x6c616369, 0x6f74735f, 0x65676172,
    0x6675625f, 0x00726566, 0x0006000b, 0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000,
    0x0003000e, 0x000014e4, 0x00000001, 0x0006000f, 0x00000004, 0x00000004, 0x6e69616d, 0x00000000,
    0x00000023, 0x00030010, 0x00000004, 0x00000007, 0x00030003, 0x00000002, 0x000001c2, 0x00070004,
    0x455f4c47, 0x625f5458, 0x65666675, 0x65725f72, 0x65726566, 0x0065636e, 0x00040005, 0x00000004,
    0x6e69616d, 0x00000000, 0x00040005, 0x00000008, 0x68737550, 0x00000000, 0x00050006, 0x00000008,
    0x00000000, 0x67616c66, 0x00000000, 0x00050006, 0x00000008, 0x00000001, 0x6f6c6f63, 0x00007275,
    0x00050006, 0x00000008, 0x00000002, 0x74617473, 0x00007375, 0x00040005, 0x00000009, 0x74617453,
    0x00007375, 0x00050006, 0x00000009, 0x00000000, 0x756c6176, 0x00000065, 0x00030005, 0x0000000b,
    0x00000070, 0x00040005, 0x00000023, 0x6f6c6f63, 0x00007275, 0x00030047, 0x00000008, 0x00000002,
    0x00050048, 0x00000008, 0x00000000, 0x00000023, 0x00000000, 0x00050048, 0x00000008, 0x00000001,
    0x00000023, 0x00000004, 0x00050048, 0x00000008, 0x00000002, 0x00000023, 0x00000008, 0x00030047,
    0x00000009, 0x00000002, 0x00050048, 0x00000009, 0x00000000, 0x00000023, 0x00000000, 0x00040047,
    0x00000023, 0x0000001e, 0x00000000, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002,
    0x00040015, 0x00000006, 0x00000020, 0x00000000, 0x00030027, 0x00000007, 0x000014e5, 0x0005001e,
    0x00000008, 0x00000006, 0x00000006, 0x00000007, 0x0003001e, 0x00000009, 0x00000006, 0x00040020,
    0x00000007, 0x000014e5, 0x00000009, 0x00040020, 0x0000000a, 0x00000009, 0x00000008, 0x0004003b,
    0x0000000a, 0x0000000b, 0x00000009, 0x00040015, 0x0000000c, 0x00000020, 0x00000001, 0x0004002b,
    0x0000000c, 0x0000000d, 0x00000000, 0x00040020, 0x0000000e, 0x00000009, 0x00000006, 0x0004002b,
    0x00000006, 0x00000011, 0x00000000, 0x00020014, 0x00000012, 0x0004002b, 0x0000000c, 0x00000016,
    0x00000002, 0x00040020, 0x00000017, 0x00000009, 0x00000007, 0x00040020, 0x0000001a, 0x000014e5,
    0x00000006, 0x0004002b, 0x00000006, 0x0000001e, 0x00000001, 0x00030016, 0x00000020, 0x00000020,
    0x00040017, 0x00000021, 0x00000020, 0x00000004, 0x00040020, 0x00000022, 0x00000003, 0x00000021,
    0x0004003b, 0x00000022, 0x00000023, 0x00000003, 0x0004002b, 0x0000000c, 0x00000024, 0x00000001,
    0x0004002b, 0x00000020, 0x0000002a, 0x3f000000, 0x0004002b, 0x00000020, 0x0000002b, 0x00000000,
    0x0004002b, 0x00000020, 0x0000002c, 0x3f800000, 0x0004002b, 0x00000020, 0x0000002e, 0x3b808081,
    0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x00050041,
    0x0000000e, 0x0000000f, 0x0000000b, 0x0000000d, 0x0004003d, 0x00000006, 0x00000010, 0x0000000f,
    0x000500ab, 0x00000012, 0x00000013, 0x00000010, 0x00000011, 0x000300f7, 0x00000015, 0x00000000,
    0x000400fa, 0x00000013, 0x00000014, 0x00000015, 0x000200f8, 0x00000014, 0x00050041, 0x00000017,
    0x00000018, 0x0000000b, 0x00000016, 0x0004003d, 0x00000007, 0x00000019, 0x00000018, 0x00050041,
    0x0000001a, 0x0000001b, 0x00000019, 0x0000000d, 0x000700f1, 0x00000006, 0x0000001f, 0x0000001b,
    0x0000001e, 0x00000011, 0x00000010, 0x000200f9, 0x00000015, 0x000200f8, 0x00000015, 0x00050041,
    0x0000000e, 0x00000025, 0x0000000b, 0x00000024, 0x0004003d, 0x00000006, 0x00000026, 0x00000025,
    0x00040070, 0x00000020, 0x00000027, 0x00000026, 0x00050085, 0x00000020, 0x00000029, 0x00000027,
    0x0000002e, 0x00070050, 0x00000021, 0x0000002d, 0x00000029, 0x0000002a, 0x0000002b, 0x0000002c,
    0x0003003e, 0x00000023, 0x0000002d, 0x000100fd, 0x00010038,
];

fn plan() -> TransferPlan {
    let layout = Layout::new(
        &Tables::liverpool(RowSize::Kib2),
        Surface {
            tile_index: 13,
            element_bytes: 4,
            pitch: 16,
            height: 16,
        },
    )
    .unwrap();
    TransferPlan::new(layout, 13, 7, 1).unwrap()
}

fn seed(gpu: &Vk, request: usize, usage: vk::BufferUsageFlags, poison: u8, staging: bool) -> u64 {
    let buffer = if staging {
        Buffer::staging(gpu, request, usage)
    } else {
        Buffer::scratch(gpu, request, usage)
    }
    .unwrap();
    let capacity = buffer.allocation.as_ref().unwrap().key.capacity;
    // Poison the entire physical capacity, including the logical tail. Vulkan
    // allocated at least capacity bytes; this test owns the only buffer user.
    unsafe {
        let ptr = buffer.mapped as *mut u8;
        std::ptr::write_bytes(ptr as *mut u8, poison, capacity);
    }
    let id = buffer.buffer.as_raw();
    drop(buffer);
    id
}

fn run(recovery: bool, poison: Option<u8>, large: bool) -> (Vec<u8>, Vec<u32>, Option<usize>) {
    let gpu = Vk::new().unwrap();
    gpu.preparation_profile().set_enabled(true);
    let plan = plan();
    let baseline: Vec<_> = (0..plan.tiled_bytes())
        .map(|i| (i * 13 + 0x37) as u8)
        .collect();
    let mut pixels = baseline.clone();
    let compute =
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
    let src = vk::BufferUsageFlags::TRANSFER_SRC;
    let dst = vk::BufferUsageFlags::TRANSFER_DST;
    // A large first launch forces both full execution and prefix recovery into
    // the newly eligible 128 MiB class, with no change to shader-visible data.
    let launch_sizes = [if large { 64 * 1024 * 1024 } else { 16 }, 16, 16];
    let staging_size = plan.tiled_bytes() + launch_sizes.iter().sum::<usize>();
    let linear_size = plan.linear_bytes().next_multiple_of(4);
    let requests = [
        // Production consumers: launch/payload, group status, tiled output,
        // LOAD detile output, final linear image readback. Seeded private
        // scratch uses the same exact extent as consumers; launch
        // staging keeps its rounded capacity class.
        // Shared staging also receives GPU depth clears, even though this
        // colour-only batch does not issue one (execute_batch in batch.rs).
        (staging_size, staging_size + 8, src | dst | compute),
        // The interval group reserves 64 * 1024 status words (256 KiB).
        (256 * 1024, 256 * 1024, dst | compute),
        (plan.tiled_bytes(), plan.tiled_bytes(), src | dst | compute),
        (linear_size, linear_size, src | dst | compute),
        (linear_size, linear_size, dst | compute),
    ];
    let mut seeded = Vec::new();
    if let Some(poison) = poison {
        // Freeze idle age: time spent compiling a pipeline must not make this
        // deterministic reuse test dependent on a slow machine or validation.
        let now = std::time::Instant::now();
        *gpu.buffer_pool.lock().unwrap() = reuse::Pool::with_clock(
            reuse::MAX_IDLE_BUFFER_BYTES,
            reuse::MAX_IDLE_BUFFERS,
            move || now,
        );
        *gpu.staging_pool.lock().unwrap() = reuse::Pool::with_clock(
            reuse::MAX_IDLE_STAGING_BYTES,
            reuse::MAX_IDLE_STAGING_BUFFERS,
            move || now,
        );
        for (index, &(consumer, previous, usage)) in requests.iter().enumerate() {
            // Large launch staging exceeds the dedicated idle budget and must
            // be destroyed on return; ordinary consumers still reuse their seeds.
            if index == 0 && large {
                continue;
            }
            if index == 0 {
                assert_ne!(consumer, previous);
                assert_eq!(
                    reuse::buffer_capacity(consumer),
                    reuse::buffer_capacity(previous)
                );
            } else {
                assert_eq!(consumer, previous);
                assert_eq!(reuse::scratch_capacity(consumer), Some(previous));
            }
            seeded.push(seed(
                &gpu,
                previous,
                usage,
                poison.wrapping_add(index as u8),
                index == 0,
            ));
        }
    } else {
        // Every checkout, including recovery, is a fresh Vulkan allocation.
        *gpu.buffer_pool.lock().unwrap() = reuse::Pool::new(0, 0);
        *gpu.staging_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    }
    let heap = gpu.heap(16).unwrap();
    gpu.set_deferred(true);
    gpu.load_target_tiled(&plan, &baseline).unwrap();
    for draw in 0..3 {
        let mut push = [0; 96];
        let flag: u32 = if recovery && draw == 1 { 0x100 } else { 0 };
        push[..4].copy_from_slice(&flag.to_le_bytes());
        push[4..8].copy_from_slice(&(31u32 + draw * 73).to_le_bytes());
        for at in [8, 16, 24, 40, 80, 88] {
            push[at..at + 8].copy_from_slice(&heap.address().to_le_bytes());
        }
        let info = Draw {
            profile_key: 0,
            guest_key: 0,
            raster_discard: false,
            pipeline_fallback: None,
            vs: POOL_VERT,
            ps: POOL_FRAG,
            push: &push,
            width: plan.width,
            height: plan.height,
            viewport: [0., 0., plan.width as f32, plan.height as f32],
            depth: [0., 1.],
            scissor: [0, 0, plan.width, plan.height],
            cull: 0,
            clockwise: false,
            write_mask: 15,
            count: 3,
            instances: 1,
            blend: Default::default(),
            blend_constants: [0.; 4],
            depth_buffer: None,
            textures: [&[], &[]],
        };
        gpu.draw_resident_launch(
            &info,
            None,
            Some(LaunchSnapshot {
                bytes: vec![0; launch_sizes[draw as usize]],
                address: heap.address(),
                fixups: vec![],
            }),
        )
        .unwrap();
        gpu.commit_target().unwrap();
    }
    let before = gpu.preparation_profile().stats();
    let allocations = gpu.phase_stats().buffer_allocs;
    let result = gpu
        .finish_batch_publishing(&mut pixels, [None, None], None)
        .unwrap();
    assert_eq!(
        result.flags,
        if recovery {
            vec![0, 0x100, 0]
        } else {
            vec![0, 0, 0]
        }
    );
    assert_eq!(result.first_bad, recovery.then_some(1));
    assert_eq!(gpu.phase_stats().recovery_waits, u64::from(recovery));
    let fields = gpu.preparation_profile().stats().fields_since(before, 0);
    let hits: u64 = fields
        .split_whitespace()
        .find_map(|f| f.strip_prefix("prep_buffer_pool_hits="))
        .unwrap()
        .parse()
        .unwrap();
    if poison.is_some() {
        // The full batch consumes all five seeds. Recovery reuses three:
        // original launch staging stays ticket-owned until recovery ends;
        // status moves from the 256 KiB to 4-byte class.
        let expected_hits = seeded.len() as u64 + 3 * u64::from(recovery);
        assert_eq!(
            hits, expected_hits,
            "consumers must hit all five seeded classes, retaining launch staging during recovery: {fields}"
        );
        // Only backup (plus recovery's staging and status) may be new. This
        // rules out incidental hits masking failure to consume seeded buffers.
        assert_eq!(
            gpu.phase_stats().buffer_allocs - allocations,
            1 + u64::from(large) + 2 * u64::from(recovery)
        );
        let mut pool = gpu.buffer_pool.lock().unwrap();
        let mut returned: Vec<_> = pool.drain().collect();
        returned.extend(gpu.staging_pool.lock().unwrap().drain());
        for id in seeded {
            assert!(returned.iter().any(|b| b.buffer.as_raw() == id));
        }
        drop(pool);
        for buffer in returned {
            unsafe {
                buffer.destroy(&gpu.device);
            }
        }
    } else {
        assert_eq!(hits, 0);
    }
    // Independent oracle for full output and every padding byte. The last good
    // draw is draw 0 on recovery and draw 2 otherwise; later speculative colour
    // must disappear. Tiling only touches the 13x7 crop inside a 16x16 surface.
    let colour = if recovery { 31 } else { 177 };
    let linear = [0, 128, colour, 255].repeat((plan.width * plan.height) as usize);
    let mut expected = baseline;
    plan.layout
        .tile(&linear, plan.width, plan.height, 1, &mut expected)
        .unwrap();
    assert_eq!(pixels, expected);
    (pixels, result.flags, result.first_bad)
}

#[test]
#[ignore = "requires Vulkan; poisoned pooled launch/status/detile/readback consumers versus fresh allocations"]
fn dirty_pool_consumers_match_fresh_allocations() {
    let fresh = run(false, None, false);
    for poison in [0x59, 0xe3] {
        assert_eq!(run(false, Some(poison), false), fresh);
    }
}
#[test]
#[ignore = "requires Vulkan; poisoned pooled consumers preserve valid-prefix bytes, padding and fault flags"]
fn dirty_pool_consumers_match_fresh_allocations_through_prefix_recovery() {
    let fresh = run(true, None, false);
    for poison in [0x59, 0xe3] {
        assert_eq!(run(true, Some(poison), false), fresh);
    }
}

#[test]
#[ignore = "requires Vulkan; poisoned 128 MiB staging class through completion and valid-prefix recovery"]
fn dirty_large_pool_consumers_match_fresh_allocations() {
    for recovery in [false, true] {
        let fresh = run(recovery, None, true);
        for poison in [0x59, 0xe3] {
            assert_eq!(run(recovery, Some(poison), true), fresh);
        }
    }
}

#[test]
fn dirty_pool_consumer_fixture_has_padding_and_exact_scratch_requests() {
    let p = plan();
    assert_eq!((p.tiled_bytes(), p.linear_bytes()), (1024, 364));
    for bytes in [256 * 1024, p.tiled_bytes(), p.linear_bytes()] {
        assert_eq!(reuse::scratch_capacity(bytes), Some(bytes));
    }
    let full = p.tiled_bytes() + 64 * 1024 * 1024 + 32;
    let prefix = p.tiled_bytes() + 64 * 1024 * 1024;
    assert_eq!(reuse::buffer_capacity(full), Some(128 * 1024 * 1024));
    assert_eq!(reuse::buffer_capacity(prefix), reuse::buffer_capacity(full));
    assert_eq!(
        reuse::buffer_capacity(full + 8),
        reuse::buffer_capacity(full)
    );
}
