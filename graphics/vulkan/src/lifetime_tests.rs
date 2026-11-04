// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Host-only lifetime regressions using the real buffer/retirement/fence paths.
use super::*;
use ash::vk::Handle;
use std::{cell::RefCell, mem::ManuallyDrop};

#[derive(Debug, PartialEq)]
enum Event {
    Destroy(u64),
    Free(u64),
    Submit,
    FenceComplete,
}
thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}
fn record(event: Event) {
    EVENTS.with(|events| events.borrow_mut().push(event));
}
unsafe extern "system" fn destroy(
    _: vk::Device,
    buffer: vk::Buffer,
    _: *const vk::AllocationCallbacks<'_>,
) {
    record(Event::Destroy(buffer.as_raw()));
}
unsafe extern "system" fn free(
    _: vk::Device,
    memory: vk::DeviceMemory,
    _: *const vk::AllocationCallbacks<'_>,
) {
    record(Event::Free(memory.as_raw()));
}
unsafe extern "system" fn map(
    _: vk::Device,
    memory: vk::DeviceMemory,
    _: u64,
    _: u64,
    _: vk::MemoryMapFlags,
    out: *mut *mut std::ffi::c_void,
) -> vk::Result {
    // Test memory handles name live, exclusively borrowed byte arrays.
    unsafe { *out = memory.as_raw() as *mut _ };
    vk::Result::SUCCESS
}
unsafe extern "system" fn unmap(_: vk::Device, _: vk::DeviceMemory) {}
unsafe extern "system" fn submit(
    _: vk::Queue,
    _: u32,
    _: *const vk::SubmitInfo<'_>,
    _: vk::Fence,
) -> vk::Result {
    record(Event::Submit);
    vk::Result::SUCCESS
}
unsafe extern "system" fn wait(
    _: vk::Device,
    _: u32,
    _: *const vk::Fence,
    _: vk::Bool32,
    _: u64,
) -> vk::Result {
    record(Event::FenceComplete);
    vk::Result::SUCCESS
}
fn gpu() -> ManuallyDrop<Vk> {
    EVENTS.with(|events| events.borrow_mut().clear());
    let mut gpu = ManuallyDrop::new(tests::teardown_test_device());
    // Only typed callbacks are called; no Vulkan loader or GPU is needed.
    gpu.device = unsafe {
        ash::Device::load_with(
            |name| match name.to_bytes() {
                b"vkDestroyBuffer" => destroy as *const () as *const _,
                b"vkFreeMemory" => free as *const () as *const _,
                b"vkMapMemory" => map as *const () as *const _,
                b"vkUnmapMemory" => unmap as *const () as *const _,
                b"vkQueueSubmit" => submit as *const () as *const _,
                b"vkWaitForFences" => wait as *const () as *const _,
                _ => std::ptr::null(),
            },
            vk::Device::null(),
        )
    };
    // Fake instance tables deliberately cannot execute whole-device teardown.
    // Each test explicitly releases every buffer it creates.
    gpu
}
fn buffer<'a>(gpu: &'a Vk, bytes: &mut [u8], id: u64, recycle: bool) -> Buffer<'a> {
    Buffer {
        vk: gpu,
        buffer: vk::Buffer::from_raw(id),
        memory: vk::DeviceMemory::from_raw(bytes.as_mut_ptr() as u64),
        size: bytes.len(),
        address: 16384,
        generation: id,
        recycle,
    }
}
fn assert_events(expected: &[Event]) {
    EVENTS.with(|events| assert_eq!(*events.borrow(), expected));
}
fn destroy_retired(gpu: &Vk, retired: Vec<CachedBuffer>) {
    for raw in retired {
        unsafe { raw.destroy(&gpu.device) };
    }
}

#[test]
fn private_initialization_does_not_leave_uploads_after_preparation_failure() {
    let gpu = gpu();
    gpu.set_deferred(true);
    let mut bytes = [0u8; 16];
    let memory = bytes.as_mut_ptr() as u64;
    let mut lookup = buffer(&gpu, &mut bytes, 1, false);
    lookup.write(0, &[1, 2, 3, 4]).unwrap();
    lookup.write_ranges(&[(4, &[5, 6, 7, 8])]).unwrap();
    assert_eq!(&bytes[..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(gpu.batch.lock().unwrap().commands.is_empty());
    // Model a pipeline/descriptor/dispatch allocation failing before the
    // private buffer is transferred into its long-lived image/import owner.
    drop(lookup);
    assert_events(&[Event::Destroy(1), Event::Free(memory)]);
    assert!(gpu.batch.lock().unwrap().commands.is_empty());
    assert!(gpu.batch.lock().unwrap().retired.is_empty());
}

#[test]
fn dropped_private_clear_buffer_survives_submission_and_prefix_replay_fences() {
    let gpu = gpu();
    gpu.set_deferred(true);
    let mut bytes = [0u8; 16];
    let memory = bytes.as_mut_ptr() as u64;
    let mut scratch = buffer(&gpu, &mut bytes, 2, false);
    scratch.clear_ranges(&[(0, 16)]).unwrap();
    drop(scratch);
    assert_events(&[]);
    let (commands, retired) = {
        let mut batch = gpu.batch.lock().unwrap();
        assert_eq!(batch.retired.len(), 1);
        (
            std::mem::take(&mut batch.commands),
            std::mem::take(&mut batch.retired),
        )
    };
    // Same completion boundary as commands()/finish_batch, twice because
    // prefix replay must also finish before retired buffers can be released.
    let owners = finish_submission((commands, retired), |_| {
        gpu.submit_and_wait(&[], vk::Fence::null())
    });
    assert_events(&[Event::Submit, Event::FenceComplete]);
    let (commands, retired) =
        finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    drop(commands);
    destroy_retired(&gpu, retired);
    assert_events(&[
        Event::Submit,
        Event::FenceComplete,
        Event::Submit,
        Event::FenceComplete,
        Event::Destroy(2),
        Event::Free(memory),
    ]);
}

#[test]
fn replaced_heap_survives_queued_upload_and_clear_until_cancellation() {
    let gpu = gpu();
    gpu.set_deferred(true);
    let mut first_bytes = [0u8; 16];
    let first_memory = first_bytes.as_mut_ptr() as u64;
    let mut first = buffer(&gpu, &mut first_bytes, 3, true);
    first.write(0, &[1, 2, 3, 4]).unwrap();
    first.clear_ranges(&[(4, 12)]).unwrap();
    drop(first); // returns to the reusable heap cache
    let mut next_bytes = [0u8; 32];
    let next_memory = next_bytes.as_mut_ptr() as u64;
    drop(buffer(&gpu, &mut next_bytes, 4, true)); // replaces the cached heap
    assert_events(&[]);
    assert_eq!(gpu.batch.lock().unwrap().retired.len(), 1);
    gpu.discard_batch(); // no submission, so there is no fence to wait for
    assert_events(&[Event::Destroy(3), Event::Free(first_memory)]);
    assert!(gpu.batch.lock().unwrap().commands.is_empty());
    unsafe {
        gpu.heap_cache
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .destroy(&gpu.device)
    };
    assert_events(&[
        Event::Destroy(3),
        Event::Free(first_memory),
        Event::Destroy(4),
        Event::Free(next_memory),
    ]);
}

#[test]
fn disabling_deferred_mode_cannot_overwrite_queued_heap_inputs() {
    let gpu = gpu();
    gpu.set_deferred(true);
    let mut bytes = [0u8; 16];
    let mut heap = buffer(&gpu, &mut bytes, 5, true);
    heap.write(0, &[1, 2, 3, 4]).unwrap();
    gpu.set_deferred(false);
    assert_eq!(
        heap.write(0, &[9; 4]).unwrap_err(),
        "host write with queued heap users"
    );
    assert_eq!(bytes, [0; 16]);
    gpu.discard_batch();
    heap.write(0, &[9; 4]).unwrap();
    assert_eq!(&bytes[..4], &[9; 4]);
    drop(heap);
    unsafe {
        gpu.heap_cache
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .destroy(&gpu.device)
    };
}

#[test]
fn draw_reference_alone_keeps_replaced_device_address_heap_alive() {
    let gpu = gpu();
    let mut bytes = [0u8; 16];
    let memory = bytes.as_mut_ptr() as u64;
    let heap = buffer(&gpu, &mut bytes, 6, true);
    gpu.batch.lock().unwrap().commands.push(Command::Draw {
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
    drop(heap);
    let mut replacement = [0u8; 16];
    drop(buffer(&gpu, &mut replacement, 7, true));
    assert_events(&[]);
    let owners = {
        let mut batch = gpu.batch.lock().unwrap();
        assert_eq!(batch.retired.len(), 1);
        (
            std::mem::take(&mut batch.commands),
            std::mem::take(&mut batch.retired),
        )
    };
    let (commands, retired) =
        finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    drop(commands);
    destroy_retired(&gpu, retired);
    assert_events(&[
        Event::Submit,
        Event::FenceComplete,
        Event::Destroy(6),
        Event::Free(memory),
    ]);
    unsafe {
        gpu.heap_cache
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .destroy(&gpu.device)
    };
}

#[test]
#[ignore = "requires Vulkan; reacquiring a heap after disabling deferred writes must preserve queued inputs"]
fn leaving_deferred_mode_allocates_a_fresh_heap_for_host_writes() {
    let gpu = Vk::new().unwrap();
    gpu.set_deferred(true);
    let mut old = gpu.heap(16).unwrap();
    let generation = old.generation();
    old.write(0, &[1, 2, 3, 4]).unwrap();
    drop(old);
    gpu.set_deferred(false);
    let mut next = gpu.heap(16).unwrap();
    assert_ne!(next.generation(), generation);
    assert_eq!(gpu.batch.lock().unwrap().retired.len(), 1);
    next.write(0, &[9; 4]).unwrap();
    let mut bytes = [0; 4];
    next.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [9; 4]);
    gpu.discard_batch();
    assert!(gpu.batch.lock().unwrap().retired.is_empty());
}
