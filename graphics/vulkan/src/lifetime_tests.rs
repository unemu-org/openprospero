// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Host-only lifetime regressions using the real buffer/retirement/fence paths.
use super::*;
use ash::vk::Handle;
use std::{cell::RefCell, mem::ManuallyDrop};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Event {
    Object(&'static str, u64),
    Destroy(u64),
    Free(u64),
    Submit,
    FenceComplete,
    StatusRead,
}
thread_local! {
    static FORBID_RELEASE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static VIEW_COMPONENTS: RefCell<Vec<vk::ComponentMapping>> = const { RefCell::new(Vec::new()) };
    static IMAGE_COPIES: RefCell<Vec<vk::ImageCopy>> = const { RefCell::new(Vec::new()) };
    static ALLOW_NATIVE_IMAGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
// Optional per-fence completion model. Existing tests retain their scripted
// status callbacks; overlap tests keep submitted fences outstanding until a wait
// (or an explicit simulated GPU completion) completes their queue prefix.
#[derive(Default)]
struct FenceTracking {
    submitted: Vec<u64>,
    completed: usize,
    waits: Vec<u64>,
    peak: usize,
    drain_after_recordings: Option<usize>,
}
thread_local! {
    static FENCES: RefCell<Option<FenceTracking>> = const { RefCell::new(None) };
}
pub(super) fn track_fences() {
    FENCES.with(|f| *f.borrow_mut() = Some(FenceTracking::default()));
}
pub(super) fn complete_oldest_fence() {
    FENCES.with(|f| {
        let mut f = f.borrow_mut();
        let f = f.as_mut().unwrap();
        f.completed = (f.completed + 1).min(f.submitted.len());
    });
}
pub(super) fn drain_after_recordings(count: usize) {
    assert!(count > 0);
    FENCES.with(|f| f.borrow_mut().as_mut().unwrap().drain_after_recordings = Some(count));
}
pub(super) fn fence_tracking() -> (Vec<u64>, Vec<u64>, usize) {
    FENCES.with(|f| {
        let f = f.borrow();
        let f = f.as_ref().unwrap();
        (f.submitted.clone(), f.waits.clone(), f.peak)
    })
}
fn record(event: Event) {
    if FORBID_RELEASE.with(|flag| flag.get())
        && matches!(
            event,
            Event::Destroy(_)
                | Event::Free(_)
                | Event::Object("command_pool" | "fence" | "device" | "instance", _)
        )
    {
        unsafe { libc::_exit(99) }
    }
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
    ALLOCATIONS.with(|a| a.borrow_mut().remove(&memory.as_raw()));
}
unsafe extern "system" fn map(
    _: vk::Device,
    memory: vk::DeviceMemory,
    _: u64,
    _: u64,
    _: vk::MemoryMapFlags,
    out: *mut *mut std::ffi::c_void,
) -> vk::Result {
    if take_failure("map") {
        return vk::Result::ERROR_MEMORY_MAP_FAILED;
    }
    MAP_COUNTS.with(|c| {
        let (maps, unmaps) = c.get();
        c.set((maps + 1, unmaps));
    });
    // Test memory handles name live, exclusively borrowed byte arrays.
    unsafe { *out = memory.as_raw() as *mut _ };
    vk::Result::SUCCESS
}
unsafe extern "system" fn unmap(_: vk::Device, _: vk::DeviceMemory) {
    MAP_COUNTS.with(|c| {
        let (maps, unmaps) = c.get();
        c.set((maps, unmaps + 1));
    });
}
// Mapping is now allocation-time; observe the actual CPU read rather than
// using vkMapMemory as a proxy for status consumption.
pub(super) fn observe_read(memory: vk::DeviceMemory) {
    if STATUS_MEMORY.with(|m| m.get() == memory.as_raw()) {
        record(Event::StatusRead);
    }
}
unsafe extern "system" fn submit(
    _: vk::Queue,
    count: u32,
    submits: *const vk::SubmitInfo<'_>,
    fence: vk::Fence,
) -> vk::Result {
    if take_failure("submit") {
        return vk::Result::ERROR_DEVICE_LOST;
    }
    FENCES.with(|f| {
        if let Some(f) = f.borrow_mut().as_mut() {
            f.submitted.push(fence.as_raw());
            f.peak = f.peak.max(f.submitted.len() - f.completed);
        }
    });
    record(Event::Submit);
    if DEFER_COMMANDS.with(|d| d.get()) {
        for submit in unsafe { std::slice::from_raw_parts(submits, count as usize) } {
            for cmd in unsafe {
                std::slice::from_raw_parts(
                    submit.p_command_buffers,
                    submit.command_buffer_count as usize,
                )
            } {
                let commands = PENDING_COMMANDS
                    .with(|p| p.borrow_mut().remove(&cmd.as_raw()).unwrap_or_default());
                for command in commands {
                    command.execute();
                }
            }
        }
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn wait(
    _: vk::Device,
    _: u32,
    fences: *const vk::Fence,
    _: vk::Bool32,
    _: u64,
) -> vk::Result {
    if take_failure("wait") {
        return vk::Result::TIMEOUT;
    }
    FENCES.with(|f| {
        if let Some(f) = f.borrow_mut().as_mut() {
            let fence = unsafe { (*fences).as_raw() };
            let owner = f.submitted.iter().rposition(|v| *v == fence).unwrap();
            f.completed = f.completed.max(owner + 1);
            f.waits.push(fence);
        }
    });
    record(Event::FenceComplete);
    vk::Result::SUCCESS
}
macro_rules! destroy_object {
    ($name:ident, $ty:ty, $label:literal) => {
        unsafe extern "system" fn $name(
            _: vk::Device,
            handle: $ty,
            _: *const vk::AllocationCallbacks<'_>,
        ) {
            if !handle.is_null() {
                record(Event::Object($label, handle.as_raw()));
            }
        }
    };
}
destroy_object!(destroy_pass, vk::RenderPass, "renderpass");
destroy_object!(destroy_framebuffer, vk::Framebuffer, "framebuffer");
destroy_object!(destroy_view, vk::ImageView, "view");
destroy_object!(destroy_image, vk::Image, "image");
destroy_object!(destroy_fence, vk::Fence, "fence");
destroy_object!(destroy_command_pool, vk::CommandPool, "command_pool");
destroy_object!(
    destroy_descriptor_pool,
    vk::DescriptorPool,
    "descriptor_pool"
);
destroy_object!(destroy_sampler, vk::Sampler, "sampler");
destroy_object!(destroy_pipeline, vk::Pipeline, "pipeline");
destroy_object!(destroy_layout, vk::PipelineLayout, "pipeline_layout");
destroy_object!(destroy_cache, vk::PipelineCache, "pipeline_cache");
destroy_object!(destroy_shader, vk::ShaderModule, "shader");
unsafe extern "system" fn destroy_device(_: vk::Device, _: *const vk::AllocationCallbacks<'_>) {
    record(Event::Object("device", 1));
}
unsafe extern "system" fn destroy_instance(_: vk::Instance, _: *const vk::AllocationCallbacks<'_>) {
    record(Event::Object("instance", 1));
}
thread_local! {
    static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1000) };
}
fn next() -> u64 {
    NEXT.with(|n| {
        let value = n.get();
        n.set(value + 1);
        value
    })
}
unsafe extern "system" fn create_pass(
    _: vk::Device,
    _: *const vk::RenderPassCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::RenderPass,
) -> vk::Result {
    unsafe {
        *out = vk::RenderPass::from_raw(next());
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn create_framebuffer(
    _: vk::Device,
    _: *const vk::FramebufferCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Framebuffer,
) -> vk::Result {
    unsafe {
        *out = vk::Framebuffer::from_raw(next());
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn create_descriptor_pool(
    _: vk::Device,
    _: *const vk::DescriptorPoolCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::DescriptorPool,
) -> vk::Result {
    unsafe {
        *out = vk::DescriptorPool::from_raw(next());
    }
    record(Event::Object("descriptor_create", unsafe {
        (*out).as_raw()
    }));
    vk::Result::SUCCESS
}
unsafe extern "system" fn allocate_sets(
    _: vk::Device,
    info: *const vk::DescriptorSetAllocateInfo<'_>,
    out: *mut vk::DescriptorSet,
) -> vk::Result {
    if take_failure("sets") {
        return vk::Result::ERROR_OUT_OF_POOL_MEMORY;
    }
    unsafe {
        for slot in 0..(*info).descriptor_set_count as usize {
            *out.add(slot) = vk::DescriptorSet::from_raw(next());
        }
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn update_sets(
    _: vk::Device,
    count: u32,
    _: *const vk::WriteDescriptorSet<'_>,
    _: u32,
    _: *const vk::CopyDescriptorSet<'_>,
) {
    record(Event::Object("descriptor_write", count as u64));
}
unsafe extern "system" fn refuse_image(
    _: vk::Device,
    info: *const vk::ImageCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Image,
) -> vk::Result {
    record(Event::Object("image_allocation_attempt", 1));
    if ALLOW_NATIVE_IMAGES.with(|allowed| allowed.get()) {
        let id = next();
        unsafe {
            *out = vk::Image::from_raw(id);
            BUFFER_SIZES.with(|s| {
                s.borrow_mut().insert(
                    id,
                    u64::from((*info).extent.width) * u64::from((*info).extent.height) * 8,
                )
            });
        }
        vk::Result::SUCCESS
    } else {
        vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
    }
}
unsafe extern "system" fn image_requirements(
    _: vk::Device,
    image: vk::Image,
    out: *mut vk::MemoryRequirements,
) {
    unsafe {
        requirements(
            vk::Device::null(),
            vk::Buffer::from_raw(image.as_raw()),
            out,
        );
    }
}
unsafe extern "system" fn bind_image(
    _: vk::Device,
    _: vk::Image,
    _: vk::DeviceMemory,
    _: u64,
) -> vk::Result {
    if take_failure("image_bind") {
        vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
    } else {
        vk::Result::SUCCESS
    }
}
unsafe extern "system" fn create_view(
    _: vk::Device,
    info: *const vk::ImageViewCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::ImageView,
) -> vk::Result {
    if take_failure("view") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    VIEW_COMPONENTS.with(|v| v.borrow_mut().push(unsafe { (*info).components }));
    unsafe {
        *out = vk::ImageView::from_raw(next());
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn copy_image(
    _: vk::CommandBuffer,
    source: vk::Image,
    _: vk::ImageLayout,
    _: vk::Image,
    _: vk::ImageLayout,
    count: u32,
    regions: *const vk::ImageCopy,
) {
    IMAGE_COPIES.with(|copies| {
        copies
            .borrow_mut()
            .extend_from_slice(unsafe { std::slice::from_raw_parts(regions, count as usize) })
    });
    record(Event::Object("native_copy", source.as_raw()));
}
pub(super) fn view_components() -> vk::ComponentMapping {
    VIEW_COMPONENTS.with(|v| *v.borrow().last().unwrap())
}
pub(super) fn image_copies() -> Vec<vk::ImageCopy> {
    IMAGE_COPIES.with(|v| v.borrow().clone())
}
pub(super) fn forbid_release() {
    FORBID_RELEASE.with(|flag| flag.set(true));
}
pub(super) fn events() -> Vec<Event> {
    EVENTS.with(|events| events.borrow().clone())
}
// Successful object creation for preparation/transfer host regressions. Images
// still refuse allocation; tests install explicit synthetic image owners.
macro_rules! create_object {
    ($name:ident, $info:ty, $handle:ty) => {
        unsafe extern "system" fn $name(
            _: vk::Device,
            _: *const $info,
            _: *const vk::AllocationCallbacks<'_>,
            out: *mut $handle,
        ) -> vk::Result {
            unsafe {
                *out = <$handle>::from_raw(next());
            }
            vk::Result::SUCCESS
        }
    };
}
create_object!(
    create_shader,
    vk::ShaderModuleCreateInfo<'_>,
    vk::ShaderModule
);
create_object!(
    create_layout,
    vk::PipelineLayoutCreateInfo<'_>,
    vk::PipelineLayout
);
create_object!(
    create_set_layout,
    vk::DescriptorSetLayoutCreateInfo<'_>,
    vk::DescriptorSetLayout
);
macro_rules! create_pipelines {
    ($name:ident, $info:ty) => {
        unsafe extern "system" fn $name(
            _: vk::Device,
            _: vk::PipelineCache,
            count: u32,
            _: *const $info,
            _: *const vk::AllocationCallbacks<'_>,
            out: *mut vk::Pipeline,
        ) -> vk::Result {
            for i in 0..count as usize {
                unsafe {
                    *out.add(i) = vk::Pipeline::from_raw(next());
                }
            }
            vk::Result::SUCCESS
        }
    };
}
create_pipelines!(create_compute, vk::ComputePipelineCreateInfo<'_>);
create_pipelines!(create_graphics, vk::GraphicsPipelineCreateInfo<'_>);
unsafe extern "system" fn fill_buffer(
    cmd: vk::CommandBuffer,
    dst: vk::Buffer,
    offset: u64,
    size: u64,
    value: u32,
) {
    if DEFER_COMMANDS.with(|d| d.get()) {
        PENDING_COMMANDS.with(|p| {
            p.borrow_mut()
                .entry(cmd.as_raw())
                .or_default()
                .push(MockCommand::Fill(dst, offset, size, value))
        });
    } else {
        unsafe {
            fill_buffer_now(dst, offset, size, value);
        }
    }
}
unsafe fn fill_buffer_now(dst: vk::Buffer, offset: u64, size: u64, value: u32) {
    BINDINGS.with(|bindings| {
        let address = bindings.borrow()[&dst.as_raw()] + offset;
        for i in 0..size / 4 {
            unsafe {
                *((address + i * 4) as *mut u32) = value;
            }
        }
    });
    record(Event::Object("fill", value as u64));
}
pub(super) fn gpu_with_native_images() -> ManuallyDrop<Vk> {
    let gpu = gpu();
    ALLOW_NATIVE_IMAGES.with(|allowed| allowed.set(true));
    gpu
}
pub(super) fn gpu() -> ManuallyDrop<Vk> {
    FORBID_RELEASE.with(|flag| flag.set(false));
    FENCES.with(|f| *f.borrow_mut() = None);
    DEFER_COMMANDS.with(|d| d.set(false));
    PENDING_COMMANDS.with(|p| p.borrow_mut().clear());
    STATUS_MEMORY.with(|m| m.set(0));
    MAP_COUNTS.with(|c| c.set((0, 0)));
    FAILURE_SCRIPT.with(|s| s.borrow_mut().clear());
    MEMORY_LIMIT.with(|limit| limit.set(usize::MAX));
    ALLOW_NATIVE_IMAGES.with(|allowed| allowed.set(false));
    EVENTS.with(|events| events.borrow_mut().clear());
    VIEW_COMPONENTS.with(|v| v.borrow_mut().clear());
    IMAGE_COPIES.with(|v| v.borrow_mut().clear());
    let mut gpu = ManuallyDrop::new(tests::teardown_test_device());
    // Only typed callbacks are called; no Vulkan loader or GPU is needed.
    let shared = std::sync::Arc::get_mut(&mut gpu.shared).unwrap();
    shared.device = unsafe {
        ash::Device::load_with(
            |name| match name.to_bytes() {
                b"vkDestroyDevice" => destroy_device as *const () as *const _,
                b"vkDestroyPipeline" => destroy_pipeline as *const () as *const _,
                b"vkDestroyPipelineLayout" => destroy_layout as *const () as *const _,
                b"vkDestroyShaderModule" => destroy_shader as *const () as *const _,
                b"vkDestroyPipelineCache" => destroy_cache as *const () as *const _,
                b"vkCreateShaderModule" => create_shader as *const () as *const _,
                b"vkCreatePipelineLayout" => create_layout as *const () as *const _,
                b"vkCreateDescriptorSetLayout" => create_set_layout as *const () as *const _,
                b"vkCreateComputePipelines" => create_compute as *const () as *const _,
                b"vkCreateGraphicsPipelines" => create_graphics as *const () as *const _,
                b"vkCmdFillBuffer" => fill_buffer as *const () as *const _,
                b"vkCreateCommandPool" => create_command_pool as *const () as *const _,
                b"vkResetCommandPool" => reset_command_pool as *const () as *const _,
                b"vkResetFences" => reset_fences as *const () as *const _,
                b"vkAllocateCommandBuffers" => allocate_commands as *const () as *const _,
                b"vkBeginCommandBuffer" => begin_command as *const () as *const _,
                b"vkEndCommandBuffer" => end_command as *const () as *const _,
                b"vkCreateFence" => create_fence as *const () as *const _,
                b"vkCmdCopyBuffer" => copy_buffer as *const () as *const _,
                b"vkCmdPipelineBarrier" => pipeline_barrier as *const () as *const _,
                b"vkCmdCopyBufferToImage" => buffer_to_image as *const () as *const _,
                b"vkCmdCopyImageToBuffer" => image_to_buffer as *const () as *const _,
                b"vkCmdBeginRenderPass" => begin_pass as *const () as *const _,
                b"vkCmdEndRenderPass" => end_pass as *const () as *const _,
                b"vkCmdBindPipeline" => bind_pipeline as *const () as *const _,
                b"vkCmdSetViewport" => set_viewport as *const () as *const _,
                b"vkCmdSetScissor" => set_scissor as *const () as *const _,
                b"vkCmdSetBlendConstants" => set_blend as *const () as *const _,
                b"vkCmdSetStencilReference" => set_stencil as *const () as *const _,
                b"vkCmdSetDepthBias" => set_bias as *const () as *const _,
                b"vkCmdPushConstants" => push_constants as *const () as *const _,
                b"vkCmdDraw" => draw as *const () as *const _,
                b"vkCmdDispatch" => dispatch as *const () as *const _,
                b"vkCmdBindDescriptorSets" => bind_sets as *const () as *const _,
                b"vkCreateBuffer" => create_buffer as *const () as *const _,
                b"vkGetBufferMemoryRequirements" => requirements as *const () as *const _,
                b"vkAllocateMemory" => allocate_memory as *const () as *const _,
                b"vkBindBufferMemory" => bind_memory as *const () as *const _,
                b"vkResetDescriptorPool" => reset_descriptors as *const () as *const _,
                b"vkDestroyBuffer" => destroy as *const () as *const _,
                b"vkFreeMemory" => free as *const () as *const _,
                b"vkMapMemory" => map as *const () as *const _,
                b"vkUnmapMemory" => unmap as *const () as *const _,
                b"vkQueueSubmit" => submit as *const () as *const _,
                b"vkWaitForFences" => wait as *const () as *const _,
                b"vkGetFenceStatus" => fence_status as *const () as *const _,
                b"vkCreateRenderPass" => create_pass as *const () as *const _,
                b"vkDestroyRenderPass" => destroy_pass as *const () as *const _,
                b"vkCreateFramebuffer" => create_framebuffer as *const () as *const _,
                b"vkDestroyFramebuffer" => destroy_framebuffer as *const () as *const _,
                b"vkDestroyImageView" => destroy_view as *const () as *const _,
                b"vkDestroyImage" => destroy_image as *const () as *const _,
                b"vkCreateImage" => refuse_image as *const () as *const _,
                b"vkGetImageMemoryRequirements" => image_requirements as *const () as *const _,
                b"vkBindImageMemory" => bind_image as *const () as *const _,
                b"vkCreateImageView" => create_view as *const () as *const _,
                b"vkCmdCopyImage" => copy_image as *const () as *const _,
                b"vkDestroyFence" => destroy_fence as *const () as *const _,
                b"vkDestroyCommandPool" => destroy_command_pool as *const () as *const _,
                b"vkCreateDescriptorPool" => create_descriptor_pool as *const () as *const _,
                b"vkDestroyDescriptorPool" => destroy_descriptor_pool as *const () as *const _,
                b"vkAllocateDescriptorSets" => allocate_sets as *const () as *const _,
                b"vkUpdateDescriptorSets" => update_sets as *const () as *const _,
                b"vkDestroySampler" => destroy_sampler as *const () as *const _,
                _ => std::ptr::null(),
            },
            vk::Device::null(),
        )
    };
    // BDA names the same mock allocation as vkMapMemory.
    let instance = unsafe {
        ash::Instance::load_with(
            |name| {
                if name == c"vkDestroyInstance" {
                    destroy_instance as *const () as *const _
                } else if name == c"vkGetDeviceProcAddr" {
                    recovery_device_proc as *const () as *const _
                } else {
                    std::ptr::null()
                }
            },
            vk::Instance::null(),
        )
    };
    shared.bda = ash::khr::buffer_device_address::Device::new(&instance, &shared.device);
    shared.instance = instance;
    shared.limits.max_image_dimension2_d = 4096;
    shared.limits.max_framebuffer_width = 4096;
    shared.limits.max_framebuffer_height = 4096;
    shared.limits.max_viewport_dimensions = [4096; 2];
    shared.limits.viewport_bounds_range = [-4096., 4096.];
    shared.limits.max_compute_work_group_count = [65535; 3];
    shared.memory.memory_type_count = 1;
    shared.memory.memory_types[0].property_flags =
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    for format in texture::formats() {
        shared.sampled_formats.insert(
            format,
            vk::FormatFeatureFlags::SAMPLED_IMAGE
                | vk::FormatFeatureFlags::TRANSFER_SRC
                | vk::FormatFeatureFlags::TRANSFER_DST
                | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
        );
    }
    // Typed teardown callbacks also allow ownership tests to exercise Vk::drop.
    // Most tests explicitly release the resources they create.
    gpu
}
fn buffer<'a>(gpu: &'a Vk, bytes: &mut [u8], id: u64, recycle: bool) -> Buffer<'a> {
    Buffer {
        vk: gpu,
        buffer: vk::Buffer::from_raw(id),
        memory: vk::DeviceMemory::from_raw(bytes.as_mut_ptr() as u64),
        mapped: bytes.as_mut_ptr() as usize,
        size: bytes.len(),
        address: 16384,
        generation: id,
        recycle,
        context_slot: None,
        allocation: None,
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
fn context_heap_eviction_waits_for_submission_and_prefix_recovery() {
    let gpu = gpu();
    gpu.retain_context_heaps(&[3, 2]);
    gpu.set_deferred(true);
    let mut bytes = [0u8; 32768];
    let memory = bytes.as_mut_ptr() as u64;
    let mut heap = buffer(&gpu, &mut bytes, 61, true);
    heap.context_slot = Some((2, gpu.lane.context_heaps.lock().unwrap().take(2).unwrap().0));
    heap.write(0, &[1, 2, 3, 4]).unwrap();
    drop(heap);
    assert_eq!(gpu.retain_context_heaps(&[3, 4]), 1); // host LRU evicts context 2
    assert_events(&[]);
    let (commands, retired) = {
        let mut batch = gpu.lane.batch.lock().unwrap();
        assert_eq!(batch.retired.len(), 1);
        (
            std::mem::take(&mut batch.commands),
            std::mem::take(&mut batch.retired),
        )
    };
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
        Event::Destroy(61),
        Event::Free(memory),
    ]);
    gpu.retain_context_heaps(&[]);
}

#[test]
fn context_heaps_retain_identity_and_revocation_cannot_return_an_old_owner() {
    let gpu = gpu();
    gpu.retain_context_heaps(&[3, 2]);
    let mut a = [0u8; 32768];
    let mut b = [0u8; 32768];
    for (ctx, id, bytes) in [(3, 62, &mut a[..]), (2, 63, &mut b[..])] {
        let mut heap = buffer(&gpu, bytes, id, true);
        heap.context_slot = Some((
            ctx,
            gpu.lane.context_heaps.lock().unwrap().take(ctx).unwrap().0,
        ));
        drop(heap);
    }
    for ctx in [3, 2, 3, 2] {
        let heap = gpu.context_heap(ctx, 16).unwrap();
        assert_eq!(heap.generation(), if ctx == 3 { 62 } else { 63 });
    }
    assert_events(&[]);
    let old = gpu.context_heap(2, 16).unwrap();
    gpu.retain_context_heaps(&[3]); // destroy/UNMAP/ATTR
    gpu.retain_context_heaps(&[3, 2]); // numeric context ID reused
    drop(old);
    assert_events(&[Event::Destroy(63), Event::Free(b.as_mut_ptr() as u64)]);
    assert!(gpu
        .lane
        .context_heaps
        .lock()
        .unwrap()
        .take(2)
        .unwrap()
        .1
        .is_none());
    gpu.retain_context_heaps(&[]);
    assert_events(&[
        Event::Destroy(63),
        Event::Free(b.as_mut_ptr() as u64),
        Event::Destroy(62),
        Event::Free(a.as_mut_ptr() as u64),
    ]);
}

#[test]
fn cancelled_upload_invalidation_survives_selection_of_another_context() {
    let gpu = gpu();
    gpu.retain_context_heaps(&[3, 2]);
    gpu.set_deferred(true);
    let mut a = [0u8; 32768];
    let mut b = [0u8; 32768];
    for (ctx, id, bytes) in [(3, 64, &mut a[..]), (2, 65, &mut b[..])] {
        let mut heap = buffer(&gpu, bytes, id, true);
        heap.context_slot = Some((
            ctx,
            gpu.lane.context_heaps.lock().unwrap().take(ctx).unwrap().0,
        ));
        heap.write(8, &[4; 4]).unwrap();
        drop(heap);
        gpu.discard_batch();
    }
    let heap = gpu.context_heap(2, 16).unwrap();
    assert_eq!(gpu.take_invalidated_uploads(&heap), [(8, 4)]);
    drop(heap);
    let heap = gpu.context_heap(3, 16).unwrap();
    assert_eq!(gpu.take_invalidated_uploads(&heap), [(8, 4)]);
    assert!(gpu.take_invalidated_uploads(&heap).is_empty());
    drop(heap);
    gpu.retain_context_heaps(&[]);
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
    assert!(gpu.lane.batch.lock().unwrap().commands.is_empty());
    // Model a pipeline/descriptor/dispatch allocation failing before the
    // private buffer is transferred into its long-lived image/import owner.
    drop(lookup);
    assert_events(&[Event::Destroy(1), Event::Free(memory)]);
    assert!(gpu.lane.batch.lock().unwrap().commands.is_empty());
    assert!(gpu.lane.batch.lock().unwrap().retired.is_empty());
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
        let mut batch = gpu.lane.batch.lock().unwrap();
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
    assert_eq!(gpu.lane.batch.lock().unwrap().retired.len(), 1);
    gpu.discard_batch(); // no submission, so there is no fence to wait for
    assert_events(&[Event::Destroy(3), Event::Free(first_memory)]);
    assert!(gpu.lane.batch.lock().unwrap().commands.is_empty());
    unsafe {
        gpu.lane
            .heap_cache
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
        gpu.lane
            .heap_cache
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
    gpu.lane.batch.lock().unwrap().commands.push(Command::Draw {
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
    drop(heap);
    let mut replacement = [0u8; 16];
    drop(buffer(&gpu, &mut replacement, 7, true));
    assert_events(&[]);
    let owners = {
        let mut batch = gpu.lane.batch.lock().unwrap();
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
        gpu.lane
            .heap_cache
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
    assert_eq!(gpu.lane.batch.lock().unwrap().retired.len(), 1);
    next.write(0, &[9; 4]).unwrap();
    let mut bytes = [0; 4];
    next.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [9; 4]);
    gpu.discard_batch();
    assert!(gpu.lane.batch.lock().unwrap().retired.is_empty());
}

fn framebuffer_key() -> preparation::FramebufferKey {
    preparation::FramebufferKey {
        color: vk::ImageView::from_raw(31),
        depth: vk::ImageView::from_raw(32),
        colour_format: vk::Format::B8G8R8A8_UNORM,
        format: vk::Format::D16_UNORM,
        width: 16,
        height: 16,
    }
}
#[test]
fn framebuffer_cancellation_invalidates_recycled_views_before_owner_destruction() {
    let gpu = gpu();
    let key = framebuffer_key();
    let first = {
        let mut batch = gpu.lane.batch.lock().unwrap();
        let first = gpu.depth_framebuffer(&mut batch, key).unwrap().1;
        assert_eq!(gpu.depth_framebuffer(&mut batch, key).unwrap().1, first);
        first
    };
    // Same failed-prepare tail cleanup used by DrawEngine. No DepthLoad or
    // Draw references remain. The lookup retires while its owner stays alive.
    gpu.discard_unfinished_draw();
    assert!(events().is_empty());
    let second = gpu
        .depth_framebuffer(&mut gpu.lane.batch.lock().unwrap(), key)
        .unwrap()
        .1;
    assert_ne!(
        first, second,
        "recycled view handles must not resurrect a lookup"
    );
    gpu.discard_batch();
    assert!(events().contains(&Event::Object("framebuffer", first.as_raw())));
    assert!(events().contains(&Event::Object("framebuffer", second.as_raw())));
    assert!(!events()
        .iter()
        .any(|e| matches!(e, Event::Object("renderpass", _))));
    gpu.depth_renderpasses.lock().unwrap().clear();
    assert_eq!(
        events()
            .iter()
            .filter(|e| matches!(e, Event::Object("renderpass", _)))
            .count(),
        1
    );
}
#[test]
fn framebuffer_and_renderpass_evictions_retain_owners_through_recovery_fences() {
    let gpu = gpu();
    {
        let mut batch = gpu.lane.batch.lock().unwrap();
        for width in 1..=65 {
            gpu.depth_framebuffer(
                &mut batch,
                preparation::FramebufferKey {
                    width,
                    ..framebuffer_key()
                },
            )
            .unwrap();
        }
        assert_eq!(batch.framebuffers.stats.evictions, 1);
        assert_eq!(batch.owners.len(), 65);
        assert!(
            events().is_empty(),
            "lookup eviction must not destroy a recorded framebuffer"
        );
    }
    // Exercise actual renderpass cache eviction with held framebuffer owners.
    // Mock Vulkan accepts synthetic formats to cover the eight-entry bound.
    for format in 100..108 {
        drop(gpu.depth_renderpass(vk::Format::from_raw(format)).unwrap());
    }
    assert!(
        events().is_empty(),
        "evicted D16 pass still has framebuffer owners"
    );
    let owners = {
        let mut batch = gpu.lane.batch.lock().unwrap();
        batch.framebuffers.clear();
        std::mem::take(&mut batch.owners)
    };
    let owners = finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    assert_events(&[Event::Submit, Event::FenceComplete]);
    let owners = finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    assert_events(&[
        Event::Submit,
        Event::FenceComplete,
        Event::Submit,
        Event::FenceComplete,
    ]);
    drop(owners);
    let done = events();
    assert_eq!(
        done.iter()
            .filter(|e| matches!(e, Event::Object("framebuffer", _)))
            .count(),
        65
    );
    let pass = done
        .iter()
        .position(|e| matches!(e, Event::Object("renderpass", _)))
        .unwrap();
    let last_fb = done
        .iter()
        .rposition(|e| matches!(e, Event::Object("framebuffer", _)))
        .unwrap();
    assert!(
        pass > last_fb,
        "last framebuffer is destroyed before its shared renderpass"
    );
    gpu.depth_renderpasses.lock().unwrap().clear();
    assert_eq!(
        events()
            .iter()
            .filter(|e| matches!(e, Event::Object("renderpass", _)))
            .count(),
        9
    );
}

// Stateful driver callbacks exercise real scratch allocation/checkouts without
// loading Vulkan. Allocation bytes start dirty so accidental CPU clearing shows.
thread_local! {
    static BUFFER_SIZES: RefCell<std::collections::BTreeMap<u64,u64>> = RefCell::new(Default::default());
    static ALLOCATIONS: RefCell<std::collections::BTreeMap<u64,Box<[u8]>>> = RefCell::new(Default::default());
    static FAILURE: RefCell<Option<&'static str>> = const { RefCell::new(None) };
}
thread_local! {
    static FAILURE_SCRIPT: RefCell<std::collections::VecDeque<(&'static str, usize)>> = const { RefCell::new(std::collections::VecDeque::new()) };
    static DEFER_COMMANDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PENDING_COMMANDS: RefCell<std::collections::BTreeMap<u64, Vec<MockCommand>>> = RefCell::new(Default::default());
    static MAP_COUNTS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
    static STATUS_MEMORY: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static MEMORY_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}
pub(super) fn allocated_bytes() -> usize {
    ALLOCATIONS.with(|a| a.borrow().values().map(|b| b.len()).sum())
}
pub(super) fn memory_limit(bytes: usize) {
    MEMORY_LIMIT.with(|limit| limit.set(bytes));
}
pub(super) fn failures(script: &[(&'static str, usize)]) {
    FAILURE_SCRIPT.with(|s| *s.borrow_mut() = script.iter().copied().collect());
}
pub(super) fn defer_commands() {
    DEFER_COMMANDS.with(|d| d.set(true));
}
pub(super) fn watch_status(memory: vk::DeviceMemory) {
    STATUS_MEMORY.with(|m| m.set(memory.as_raw()));
}
enum MockCommand {
    Copy(vk::Buffer, vk::Buffer, Vec<vk::BufferCopy>),
    Fill(vk::Buffer, u64, u64, u32),
}
impl MockCommand {
    fn execute(self) {
        match self {
            Self::Copy(src, dst, regions) => unsafe {
                copy_buffer_now(src, dst, &regions);
            },
            Self::Fill(dst, offset, size, value) => unsafe {
                fill_buffer_now(dst, offset, size, value);
            },
        }
    }
}
pub(super) fn fail_next(stage: &'static str) {
    FAILURE.with(|s| *s.borrow_mut() = Some(stage));
}
fn take_failure(stage: &str) -> bool {
    let scripted = FAILURE_SCRIPT.with(|s| {
        let mut s = s.borrow_mut();
        if let Some((wanted, skip)) = s.front_mut() {
            if *wanted == stage {
                if *skip == 0 {
                    s.pop_front();
                    return true;
                }
                *skip -= 1;
            }
        }
        false
    });
    if scripted {
        return true;
    }
    FAILURE.with(|s| {
        let mut s = s.borrow_mut();
        if *s == Some(stage) {
            s.take();
            true
        } else {
            false
        }
    })
}
unsafe extern "system" fn create_buffer(
    _: vk::Device,
    info: *const vk::BufferCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Buffer,
) -> vk::Result {
    if take_failure("buffer") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    let id = next();
    unsafe {
        *out = vk::Buffer::from_raw(id);
        BUFFER_SIZES.with(|s| s.borrow_mut().insert(id, (*info).size));
    }
    record(Event::Object("buffer_create", id));
    vk::Result::SUCCESS
}
unsafe extern "system" fn requirements(
    _: vk::Device,
    buffer: vk::Buffer,
    out: *mut vk::MemoryRequirements,
) {
    unsafe {
        *out = vk::MemoryRequirements {
            size: BUFFER_SIZES.with(|s| s.borrow()[&buffer.as_raw()]),
            alignment: 4,
            memory_type_bits: 1,
        };
    }
}
unsafe extern "system" fn allocate_memory(
    _: vk::Device,
    info: *const vk::MemoryAllocateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::DeviceMemory,
) -> vk::Result {
    if take_failure("memory") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    if allocated_bytes().saturating_add(unsafe { (*info).allocation_size } as usize)
        > MEMORY_LIMIT.with(|limit| limit.get())
    {
        record(Event::Object("memory_pressure", 1));
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    let mut bytes = vec![0xa5; unsafe { (*info).allocation_size } as usize].into_boxed_slice();
    let id = bytes.as_mut_ptr() as u64;
    ALLOCATIONS.with(|a| a.borrow_mut().insert(id, bytes));
    unsafe {
        *out = vk::DeviceMemory::from_raw(id);
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn bind_memory(
    _: vk::Device,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    _: u64,
) -> vk::Result {
    BINDINGS.with(|b| b.borrow_mut().insert(buffer.as_raw(), memory.as_raw()));
    if take_failure("bind") {
        vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
    } else {
        vk::Result::SUCCESS
    }
}
unsafe extern "system" fn reset_descriptors(
    _: vk::Device,
    pool: vk::DescriptorPool,
    _: vk::DescriptorPoolResetFlags,
) -> vk::Result {
    record(Event::Object("descriptor_reset", pool.as_raw()));
    if take_failure("reset") {
        vk::Result::ERROR_DEVICE_LOST
    } else {
        vk::Result::SUCCESS
    }
}
fn drain_buffers(gpu: &Vk) {
    gpu.destroy_resource_pools();
}
fn raw(mut buffer: Buffer<'_>) -> CachedBuffer {
    CachedBuffer {
        buffer: std::mem::replace(&mut buffer.buffer, vk::Buffer::null()),
        memory: std::mem::replace(&mut buffer.memory, vk::DeviceMemory::null()),
        mapped: std::mem::take(&mut buffer.mapped),
        size: buffer.size,
        address: buffer.address,
        generation: buffer.generation,
        allocation: buffer.allocation.take(),
    }
}
#[test]
fn scratch_profile_separates_checkout_misses_from_idle_eviction_causes() {
    let gpu = gpu();
    gpu.lane.preparation_profile.set_enabled(true);
    let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let clock = now.clone();
    *gpu.buffer_pool.lock().unwrap() =
        reuse::Pool::with_clock(32, 1, move || *clock.lock().unwrap());
    let before = gpu.lane.preparation_profile.stats();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
    let a = Buffer::scratch(&gpu, 16, usage).unwrap();
    let b = Buffer::scratch(&gpu, 16, usage).unwrap();
    drop(a);
    drop(b); // count cap evicts the older allocation
    let c = Buffer::scratch(&gpu, 64, usage).unwrap();
    drop(c); // allocation cannot fit the idle byte cap
    fail_next("buffer");
    assert!(Buffer::scratch(&gpu, reuse::MAX_BUFFER_BYTES as usize + 1, usage).is_err());
    *now.lock().unwrap() += std::time::Duration::from_secs(3);
    gpu.end_submit(); // the one remaining idle buffer expires
    let fields = gpu.lane.preparation_profile.stats().fields_since(before, 0);
    for field in [
        "prep_buffer_pool_misses=4",
        "prep_buffer_pool_miss_no_key=3",
        "prep_buffer_pool_miss_oversize=1",
        "prep_buffer_pool_trim_count=1",
        "prep_buffer_pool_reject_bytes=1",
        "prep_buffer_pool_trim_age=1",
    ] {
        assert!(fields.split_whitespace().any(|f| f == field), "{fields}");
    }
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
    assert!(ALLOCATIONS.with(|a| a.borrow().is_empty()));
}

#[test]
fn scratch_checks_out_exclusively_without_clearing_and_preserves_logical_extent() {
    let gpu = gpu();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
    let mut a = Buffer::scratch(&gpu, 17, usage).unwrap();
    let id = a.buffer;
    let generation = a.generation;
    assert_eq!(a.allocation.as_ref().unwrap().key.capacity, 17);
    let mut bytes = [0; 17];
    a.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [0xa5; 17]);
    a.write(0, &[9; 17]).unwrap();
    let b = Buffer::scratch(&gpu, 17, usage).unwrap();
    assert_ne!(id, b.buffer);
    drop(a);
    let other_extent = Buffer::scratch(&gpu, 18, usage).unwrap();
    assert_ne!(other_extent.buffer, id);
    let mut c = Buffer::scratch(&gpu, 17, usage).unwrap();
    assert_eq!(c.buffer, id);
    assert_ne!(c.generation, generation);
    c.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [9; 17]);
    assert!(c.write(17, &[1]).is_err());
    drop((b, c, other_extent));
    drain_buffers(&gpu);
    assert!(ALLOCATIONS.with(|a| a.borrow().is_empty()));
}
#[test]
fn scratch_retirement_waits_for_both_fences_and_release_of_recovery_owners() {
    let gpu = gpu();
    gpu.set_deferred(true);
    let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
    let mut a = Buffer::scratch(&gpu, 16, usage).unwrap();
    let id = a.buffer;
    a.clear_ranges(&[(0, 16)]).unwrap();
    drop(a);
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
    let owners = {
        let mut b = gpu.lane.batch.lock().unwrap();
        (
            std::mem::take(&mut b.commands),
            std::mem::take(&mut b.retired),
        )
    };
    let owners = finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    let a = Buffer::scratch(&gpu, 16, usage).unwrap();
    assert_ne!(a.buffer, id);
    drop(a);
    let (commands, retired) =
        finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    drop(commands);
    // Snapshots/replaced heaps are still checked out even after completion.
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 1);
    for b in retired {
        unsafe {
            b.release(&gpu.device);
        }
    }
    let a = Buffer::scratch(&gpu, 16, usage).unwrap();
    assert_eq!(a.buffer, id);
    drop(a);
    drain_buffers(&gpu);
    let ev = events();
    let last_wait = ev.iter().rposition(|e| *e == Event::FenceComplete).unwrap();
    assert!(
        ev.iter()
            .position(|e| *e == Event::Destroy(id.as_raw()))
            .unwrap()
            > last_wait
    );
}
#[test]
fn scratch_cancellation_and_allocation_failures_do_not_poison_idle_pool() {
    let gpu = gpu();
    gpu.set_deferred(true);
    let usage = vk::BufferUsageFlags::TRANSFER_DST;
    for stage in ["buffer", "memory", "bind", "map"] {
        fail_next(stage);
        assert!(Buffer::scratch(&gpu, 16, usage).is_err());
        assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
        assert!(ALLOCATIONS.with(|a| a.borrow().is_empty()));
    }
    let mut a = Buffer::scratch(&gpu, 16, usage).unwrap();
    let id = a.buffer;
    a.clear_ranges(&[(0, 16)]).unwrap();
    drop(a);
    gpu.discard_batch();
    let a = Buffer::scratch(&gpu, 16, usage).unwrap();
    assert_eq!(a.buffer, id);
    assert!(!events().contains(&Event::Submit));
    drop(a);
    drain_buffers(&gpu);
}
#[test]
fn scratch_pool_bounds_do_not_limit_live_checkouts_and_retained_surfaces_stay_private() {
    let gpu = gpu();
    *gpu.buffer_pool.lock().unwrap() = reuse::Pool::new(32, 1);
    let usage = vk::BufferUsageFlags::TRANSFER_DST;
    let a = Buffer::scratch(&gpu, 16, usage).unwrap();
    let aid = a.buffer;
    let b = Buffer::scratch(&gpu, 16, usage).unwrap();
    let bid = b.buffer;
    drop(a);
    drop(b);
    assert!(events().contains(&Event::Destroy(aid.as_raw())));
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 1);
    let c = Buffer::scratch(&gpu, 64, usage).unwrap();
    let cid = c.buffer;
    drop(c);
    assert!(events().contains(&Event::Destroy(cid.as_raw())));
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 1);
    let mut baseline = Buffer::scratch(&gpu, 16, usage).unwrap();
    assert_eq!(baseline.buffer, bid);
    let mut output = Buffer::scratch(&gpu, 16, usage).unwrap();
    let result = gpu.retain_surface(&mut baseline, &mut output);
    drop((baseline, output));
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
    let temporary = Buffer::scratch(&gpu, 16, usage).unwrap();
    assert_ne!(temporary.buffer, bid);
    drop(temporary);
    gpu.discard_surface(result);
    assert!(gpu
        .surface_source_len(SurfaceSource::Retained(result))
        .is_err());
    drain_buffers(&gpu);
    assert!(ALLOCATIONS.with(|a| a.borrow().is_empty()));
}
#[test]
fn vertex_owner_returns_scratch_only_when_last_recorded_owner_is_released() {
    let gpu = gpu();
    let a = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    let id = a.buffer;
    let vertex = VertexPrepass {
        device: gpu.device.clone(),
        output: raw(a),
        pipeline: pipeline::PipelineRef::Ready(vk::Pipeline::null()),
        layout: vk::PipelineLayout::null(),
        groups: 1,
        instances: 1,
    };
    let vertex = finish_submission(vertex, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    let vertex = finish_submission(vertex, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
    drop(vertex);
    let a = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
    assert_eq!(a.buffer, id);
    drop(a);
    drain_buffers(&gpu);
}

// Typed command callbacks for the production batch recovery regression.
thread_local! { static BINDINGS: RefCell<std::collections::BTreeMap<u64, u64>> = RefCell::new(Default::default()); }
unsafe extern "system" fn recovery_device_proc(
    _: vk::Device,
    name: *const std::ffi::c_char,
) -> vk::PFN_vkVoidFunction {
    if unsafe { std::ffi::CStr::from_ptr(name) } == c"vkGetBufferDeviceAddressKHR" {
        Some(unsafe {
            std::mem::transmute::<vk::PFN_vkGetBufferDeviceAddress, unsafe extern "system" fn()>(
                buffer_address,
            )
        })
    } else {
        let function = match unsafe { std::ffi::CStr::from_ptr(name) }.to_bytes() {
            b"vkCmdSetColorBlendEnableEXT" => set_blend_enable as *const (),
            b"vkCmdSetColorBlendEquationEXT" => set_blend_equation as *const (),
            b"vkCmdSetColorWriteMaskEXT" => set_blend_write_mask as *const (),
            _ => return None,
        };
        Some(unsafe { std::mem::transmute::<*const (), unsafe extern "system" fn()>(function) })
    }
}
unsafe extern "system" fn set_blend_enable(
    _: vk::CommandBuffer,
    first: u32,
    count: u32,
    values: *const vk::Bool32,
) {
    assert_eq!((first, count), (0, 1));
    record(Event::Object("blend_enable", unsafe { *values } as u64));
}
unsafe extern "system" fn set_blend_equation(
    _: vk::CommandBuffer,
    first: u32,
    count: u32,
    values: *const vk::ColorBlendEquationEXT,
) {
    assert_eq!((first, count), (0, 1));
    let b = unsafe { *values };
    for (name, value) in [
        ("blend_src_color", b.src_color_blend_factor.as_raw()),
        ("blend_dst_color", b.dst_color_blend_factor.as_raw()),
        ("blend_color_op", b.color_blend_op.as_raw()),
        ("blend_src_alpha", b.src_alpha_blend_factor.as_raw()),
        ("blend_dst_alpha", b.dst_alpha_blend_factor.as_raw()),
        ("blend_alpha_op", b.alpha_blend_op.as_raw()),
    ] {
        record(Event::Object(name, value as u64));
    }
}
unsafe extern "system" fn set_blend_write_mask(
    _: vk::CommandBuffer,
    first: u32,
    count: u32,
    values: *const vk::ColorComponentFlags,
) {
    assert_eq!((first, count), (0, 1));
    record(Event::Object(
        "blend_write_mask",
        unsafe { (*values).as_raw() } as u64,
    ));
}
unsafe extern "system" fn buffer_address(
    _: vk::Device,
    info: *const vk::BufferDeviceAddressInfo<'_>,
) -> u64 {
    BINDINGS.with(|b| b.borrow()[&unsafe { (*info).buffer.as_raw() }])
}
unsafe extern "system" fn create_command_pool(
    _: vk::Device,
    _: *const vk::CommandPoolCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::CommandPool,
) -> vk::Result {
    if take_failure("command_pool") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    unsafe {
        *out = vk::CommandPool::from_raw(next());
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn reset_command_pool(
    _: vk::Device,
    pool: vk::CommandPool,
    _: vk::CommandPoolResetFlags,
) -> vk::Result {
    record(Event::Object("command_pool_reset", pool.as_raw()));
    // These scripts target the logical recording acquisition point, whether
    // it creates storage or resets a completed checkout.
    if take_failure("command_pool") {
        vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
    } else {
        vk::Result::SUCCESS
    }
}
unsafe extern "system" fn reset_fences(
    _: vk::Device,
    _: u32,
    fences: *const vk::Fence,
) -> vk::Result {
    record(Event::Object("fence_reset", unsafe { (*fences).as_raw() }));
    if take_failure("fence") {
        vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
    } else {
        vk::Result::SUCCESS
    }
}
unsafe extern "system" fn allocate_commands(
    _: vk::Device,
    _: *const vk::CommandBufferAllocateInfo<'_>,
    out: *mut vk::CommandBuffer,
) -> vk::Result {
    if take_failure("commands") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    unsafe {
        *out = vk::CommandBuffer::from_raw(next());
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn begin_command(
    command: vk::CommandBuffer,
    _: *const vk::CommandBufferBeginInfo<'_>,
) -> vk::Result {
    if take_failure("begin") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    // A reused buffer was reset with its pool, which discards any recording
    // that was never submitted. Do not replay stale deferred commands whose
    // buffers may already be freed.
    PENDING_COMMANDS.with(|p| p.borrow_mut().remove(&command.as_raw()));
    vk::Result::SUCCESS
}
unsafe extern "system" fn fence_status(_: vk::Device, fence: vk::Fence) -> vk::Result {
    if take_failure("status") {
        return vk::Result::ERROR_DEVICE_LOST;
    }
    if take_failure("not_ready") {
        return vk::Result::NOT_READY;
    }
    if let Some(ready) = FENCES.with(|f| {
        f.borrow().as_ref().map(|f| {
            f.submitted
                .iter()
                .rposition(|v| *v == fence.as_raw())
                .unwrap()
                < f.completed
        })
    }) {
        return if ready {
            vk::Result::SUCCESS
        } else {
            vk::Result::NOT_READY
        };
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn end_command(command: vk::CommandBuffer) -> vk::Result {
    if take_failure("end") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    FENCES.with(|f| {
        if let Some(f) = f.borrow_mut().as_mut() {
            record(Event::Object("recorded", command.as_raw()));
            if let Some(left) = &mut f.drain_after_recordings {
                *left -= 1;
                if *left == 0 {
                    f.completed = f.submitted.len();
                    f.drain_after_recordings = None;
                }
            }
        }
    });
    vk::Result::SUCCESS
}
unsafe extern "system" fn create_fence(
    _: vk::Device,
    _: *const vk::FenceCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Fence,
) -> vk::Result {
    if take_failure("fence") {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    unsafe {
        *out = vk::Fence::from_raw(next());
    }
    vk::Result::SUCCESS
}
unsafe extern "system" fn copy_buffer(
    cmd: vk::CommandBuffer,
    src: vk::Buffer,
    dst: vk::Buffer,
    count: u32,
    regions: *const vk::BufferCopy,
) {
    let regions = unsafe { std::slice::from_raw_parts(regions, count as usize) };
    if DEFER_COMMANDS.with(|d| d.get()) {
        PENDING_COMMANDS.with(|p| {
            p.borrow_mut()
                .entry(cmd.as_raw())
                .or_default()
                .push(MockCommand::Copy(src, dst, regions.to_vec()))
        });
    } else {
        unsafe {
            copy_buffer_now(src, dst, regions);
        }
    }
}
unsafe fn copy_buffer_now(src: vk::Buffer, dst: vk::Buffer, regions: &[vk::BufferCopy]) {
    // Execute only buffer copies in this host driver. Raster/image commands
    // below are inert: this test proves ownership, not GPU byte semantics.
    BINDINGS.with(|bindings| {
        let bindings = bindings.borrow();
        for r in regions {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    (bindings[&src.as_raw()] + r.src_offset) as *const u8,
                    (bindings[&dst.as_raw()] + r.dst_offset) as *mut u8,
                    r.size as usize,
                );
            }
        }
    });
}
unsafe extern "system" fn pipeline_barrier(
    _: vk::CommandBuffer,
    _: vk::PipelineStageFlags,
    _: vk::PipelineStageFlags,
    _: vk::DependencyFlags,
    _: u32,
    _: *const vk::MemoryBarrier<'_>,
    _: u32,
    _: *const vk::BufferMemoryBarrier<'_>,
    _: u32,
    _: *const vk::ImageMemoryBarrier<'_>,
) {
}
unsafe extern "system" fn buffer_to_image(
    _: vk::CommandBuffer,
    _: vk::Buffer,
    _: vk::Image,
    _: vk::ImageLayout,
    _: u32,
    _: *const vk::BufferImageCopy,
) {
}
unsafe extern "system" fn image_to_buffer(
    _: vk::CommandBuffer,
    image: vk::Image,
    _: vk::ImageLayout,
    _: vk::Buffer,
    _: u32,
    _: *const vk::BufferImageCopy,
) {
    record(Event::Object("image_readback", image.as_raw()));
}
unsafe extern "system" fn begin_pass(
    _: vk::CommandBuffer,
    _: *const vk::RenderPassBeginInfo<'_>,
    _: vk::SubpassContents,
) {
}
unsafe extern "system" fn end_pass(_: vk::CommandBuffer) {}
unsafe extern "system" fn bind_pipeline(
    _: vk::CommandBuffer,
    _: vk::PipelineBindPoint,
    _: vk::Pipeline,
) {
}
unsafe extern "system" fn set_viewport(
    _: vk::CommandBuffer,
    _: u32,
    _: u32,
    _: *const vk::Viewport,
) {
}
unsafe extern "system" fn set_scissor(_: vk::CommandBuffer, _: u32, _: u32, _: *const vk::Rect2D) {}
unsafe extern "system" fn set_blend(_: vk::CommandBuffer, _: *const [f32; 4]) {}
unsafe extern "system" fn set_stencil(_: vk::CommandBuffer, _: vk::StencilFaceFlags, _: u32) {}
unsafe extern "system" fn set_bias(_: vk::CommandBuffer, _: f32, _: f32, _: f32) {}
unsafe extern "system" fn push_constants(
    _: vk::CommandBuffer,
    _: vk::PipelineLayout,
    stage: vk::ShaderStageFlags,
    _: u32,
    bytes: u32,
    data: *const std::ffi::c_void,
) {
    // Surface transfers use the 48-byte ABI whose first word is source BDA.
    // Observe the actual input prepared by batch execution, without emulating
    // the tiling shader or pretending to validate raster output on the host.
    if stage == vk::ShaderStageFlags::COMPUTE && bytes == 48 {
        let source = unsafe { std::ptr::read_unaligned(data.cast::<u64>()) };
        let word = unsafe { std::ptr::read_unaligned(source as *const u32) };
        record(Event::Object("surface_source", word as u64));
    }
}
unsafe extern "system" fn draw(_: vk::CommandBuffer, _: u32, _: u32, _: u32, _: u32) {
    record(Event::Object("draw", 1));
}
unsafe extern "system" fn dispatch(_: vk::CommandBuffer, _: u32, _: u32, _: u32) {}
unsafe extern "system" fn bind_sets(
    _: vk::CommandBuffer,
    _: vk::PipelineBindPoint,
    _: vk::PipelineLayout,
    _: u32,
    _: u32,
    _: *const vk::DescriptorSet,
    _: u32,
    _: *const u32,
) {
}

#[test]
fn finish_batch_publishing_keeps_prepared_and_retired_owners_through_prefix_replay() {
    recovery_ownership(false);
}

#[test]
fn evicted_context_heap_survives_real_finish_batch_prefix_recovery() {
    recovery_ownership(true);
}

fn recovery_ownership(context_eviction: bool) {
    let gpu = gpu();
    // Zero idle budgets force every attempted return to destroy immediately.
    // Thus an early return cannot hide in idle storage or be checked out again.
    *gpu.buffer_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    *gpu.staging_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    *gpu.descriptor_pool.lock().unwrap() = reuse::Pool::new(0, 0);
    let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
    let mut heap = Buffer::scratch(&gpu, 8, usage).unwrap();
    heap.write(0, &[0, 0, 0, 0, 1, 0, 0, 0]).unwrap();
    let retired_id = heap.buffer;
    let mut protected_buffers = vec![retired_id.as_raw()];
    let mut protected_pools = Vec::new();
    let mut commands = vec![Command::Load {
        front: vk::Image::from_raw(10),
        scratch: vk::Image::from_raw(11),
        initialized: true,
        clear: false,
        width: 1,
        height: 1,
        pixels: vec![0; 4],
        tiling: None,
    }];
    for index in 0..2 {
        let output = Buffer::scratch(&gpu, 16, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
        protected_buffers.push(output.buffer.as_raw());
        let textures = texture::tests::prepared_descriptors(&gpu);
        // Exercise eviction with speculative and recovery owners still live.
        // The immutable-set cache itself must not be the lifetime proof here.
        texture::tests::evict_descriptor_lookups(&gpu);
        let pool = events()
            .iter()
            .rev()
            .find_map(|e| match e {
                Event::Object("descriptor_create", id) => Some(*id),
                _ => None,
            })
            .unwrap();
        protected_pools.push(pool);
        commands.push(Command::Draw {
            prepared: Prepared {
                blend: Default::default(),
                mrt_blend: None,
                blend_constants: [0.; 4],
                stencil_reference: [0; 2],
                depth_bounds: None,
                profile_key: 0,
                guest_key: 0,
                textures: Some(textures),
                pipeline: pipeline::PipelineRef::Ready(vk::Pipeline::null()),
                layout: vk::PipelineLayout::null(),
                viewport: Default::default(),
                scissor: Default::default(),
                push: [0; 96],
                count: 3,
                instances: 1,
                vertex_prepass: Some(VertexPrepass {
                    device: gpu.device.clone(),
                    output: raw(output),
                    pipeline: pipeline::PipelineRef::Ready(vk::Pipeline::null()),
                    layout: vk::PipelineLayout::null(),
                    groups: 1,
                    instances: 1,
                }),
                launch: None,
            },
            source: vk::Image::from_raw(10),
            image: vk::Image::from_raw(10),
            renderpass: vk::RenderPass::null(),
            framebuffer: vk::Framebuffer::null(),
            width: 1,
            height: 1,
            status: (heap.buffer, index * 4),
            depth_image: None,
        });
    }
    // Recovery uses the cached front to select the completed-prefix image.
    gpu.lane.target_cache.lock().unwrap().active = Some(CachedTarget {
        front: CachedImage::take(&mut Objects::new(&gpu)),
        scratch: CachedImage::take(&mut Objects::new(&gpu)),
        key: target_cache::Key::colour(1, 1, ColourFormat::Bgra8),
        initialized: true,
    });
    gpu.set_deferred(true);
    gpu.lane.batch.lock().unwrap().commands = commands;
    if context_eviction {
        gpu.retain_context_heaps(&[3, 2]);
        heap.recycle = true;
        heap.context_slot = Some((2, gpu.lane.context_heaps.lock().unwrap().take(2).unwrap().0));
    }
    drop(heap); // production retirement, with no test-held recovery owner
    if context_eviction {
        gpu.retain_context_heaps(&[3, 4]);
    }
    assert_eq!(gpu.lane.batch.lock().unwrap().retired.len(), 1);
    let result = gpu
        .finish_batch_publishing(&mut [0; 4], [None, None], None)
        .unwrap();
    assert_eq!(result.flags, [0, 1]);
    assert_eq!(result.first_bad, Some(1));
    assert_eq!(gpu.phase_stats().recovery_waits, 1);
    assert!(gpu.deferred());
    let ev = events();
    let fences: Vec<_> = ev
        .iter()
        .enumerate()
        .filter_map(|(i, e)| (*e == Event::FenceComplete).then_some(i))
        .collect();
    assert_eq!(fences.len(), 2);
    assert_eq!(
        ev.iter()
            .filter(|e| **e == Event::Object("draw", 1))
            .count(),
        3,
        "two speculative draws and one real prefix draw"
    );
    for id in protected_buffers {
        assert!(
            ev.iter().position(|e| *e == Event::Destroy(id)).unwrap() > fences[1],
            "buffer {id} returned under pressure before prefix completion: {ev:?}"
        );
    }
    for id in protected_pools {
        assert!(
            ev.iter()
                .position(|e| *e == Event::Object("descriptor_reset", id))
                .unwrap()
                > fences[1],
            "Prepared descriptor pool {id} reset before prefix completion: {ev:?}"
        );
    }
    assert!(gpu.buffer_pool.lock().unwrap().stats.trims > 0);
    assert_eq!(gpu.descriptor_pool.lock().unwrap().stats.trims, 2);
    assert!(ALLOCATIONS.with(|a| a.borrow().is_empty()));
    gpu.lane.target_cache.lock().unwrap().active.take(); // synthetic images own no memory
    texture::tests::drain_descriptors(&gpu);
}

#[path = "pooling_gpu_tests.rs"]
mod pooling_gpu_tests;

#[test]
fn sampled_surface_planning_pins_survive_eviction_until_the_last_owner() {
    let gpu = gpu();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
    let mut baseline = Buffer::scratch(&gpu, 16, usage).unwrap();
    let mut output = Buffer::scratch(&gpu, 16, usage).unwrap();
    let result = gpu.retain_surface(&mut baseline, &mut output);
    drop((baseline, output));
    gpu.pin_surface(result).unwrap();
    gpu.pin_surface(result).unwrap();
    gpu.discard_surface(result);
    assert_eq!(
        gpu.surface_source_len(SurfaceSource::Retained(result))
            .unwrap(),
        16
    );
    assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
    gpu.unpin_surface(result);
    assert!(gpu
        .surface_source_len(SurfaceSource::Retained(result))
        .is_ok());
    gpu.unpin_surface(result);
    assert!(gpu
        .surface_source_len(SurfaceSource::Retained(result))
        .is_err());
    assert!(gpu.pin_surface(result).is_err());
    drain_buffers(&gpu);
    assert!(ALLOCATIONS.with(|a| a.borrow().is_empty()));
}

#[test]
fn refused_planning_releases_pins_even_when_no_commands_were_discarded() {
    let gpu = gpu();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
    let mut baseline = Buffer::scratch(&gpu, 16, usage).unwrap();
    let mut output = Buffer::scratch(&gpu, 16, usage).unwrap();
    let result = gpu.retain_surface(&mut baseline, &mut output);
    drop((baseline, output));
    gpu.pin_surface(result).unwrap();
    gpu.discard_surface(result); // evicted while this draw was being planned
    assert!(!gpu.discard_unfinished_draw());
    assert!(gpu
        .surface_source_len(SurfaceSource::Retained(result))
        .is_ok());
    gpu.unpin_surface(result); // failed admission still ends its planning scope
    assert!(gpu
        .surface_source_len(SurfaceSource::Retained(result))
        .is_err());
    drain_buffers(&gpu);
    assert!(ALLOCATIONS.with(|a| a.borrow().is_empty()));
}

#[test]
fn shared_device_outlives_the_first_lane_and_destroys_only_after_the_last() {
    let mut a = gpu();
    let mut b = ManuallyDrop::new(Vk {
        shared: std::sync::Arc::clone(&a.shared),
        lane: Lane::default(),
    });
    assert_eq!(std::sync::Arc::strong_count(&a.shared), 2);
    // SAFETY: both fake-driver facades are dropped exactly once. The second
    // facade retains the shared device while the first lane tears down.
    unsafe { ManuallyDrop::drop(&mut a) };
    assert_events(&[]);
    b.set_deferred(true);
    assert!(b.deferred());
    unsafe { ManuallyDrop::drop(&mut b) };
    assert_events(&[Event::Object("device", 1), Event::Object("instance", 1)]);
}

#[test]
fn shared_device_keeps_surface_token_authority_local_to_each_lane() {
    let a = gpu();
    let b = ManuallyDrop::new(Vk {
        shared: std::sync::Arc::clone(&a.shared),
        lane: Lane::default(),
    });
    let retain = |lane: &Vk| {
        let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
        let mut baseline = Buffer::scratch(lane, 4, usage).unwrap();
        let mut output = Buffer::scratch(lane, 4, usage).unwrap();
        lane.retain_surface(&mut baseline, &mut output)
    };
    let first = retain(&a);
    let second = retain(&b);
    assert_ne!(first, second);
    assert_eq!(a.surface_source_len(SurfaceSource::Retained(first)), Ok(4));
    assert_eq!(b.surface_source_len(SurfaceSource::Retained(second)), Ok(4));
    assert_eq!(
        b.surface_source_len(SurfaceSource::Retained(first)),
        Err("foreign surface result".into())
    );
    assert_eq!(
        a.surface_source_len(SurfaceSource::Retained(second)),
        Err("foreign surface result".into())
    );
    a.discard_surface(first);
    b.discard_surface(second);
    a.destroy_resource_pools();
}

// Exercise admission, commit, grouping and the real recorder without a loader.
// Raster byte equivalence is checked by runtime's GPU differential corpus.
#[test]
fn deferred_in_place_requires_an_interval_load_and_keeps_immediate_rollback() {
    for (deferred, load_in_interval, reference, expected_copies) in [
        (true, true, false, 0),
        (true, true, true, 3),
        (true, false, false, 3),
        (false, false, false, 3),
    ] {
        let mut gpu = gpu_with_native_images();
        gpu.set_attachment_copy_reference(reference);
        let heap = gpu.heap(16).unwrap();
        // Establish initialized images outside the interval for the negative
        // case: their contents alone do not provide a rollback snapshot.
        if !load_in_interval {
            gpu.load_target(1, 1, &[17; 4]).unwrap();
        }
        gpu.set_deferred(deferred);
        if load_in_interval {
            gpu.load_target(1, 1, &[17; 4]).unwrap();
        }
        let mut push = [0; 96];
        push[8..16].copy_from_slice(&heap.address().to_le_bytes());
        let info = Draw {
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
            blend: BlendState::decode(0x40000108, false).unwrap(),
            blend_constants: [0.; 4],
            depth_buffer: None,
            textures: [&[], &[]],
        };
        for _ in 0..3 {
            let front = gpu
                .lane
                .target_cache
                .lock()
                .unwrap()
                .active
                .as_ref()
                .unwrap()
                .front
                .image;
            gpu.draw_resident(&info).unwrap();
            if deferred {
                let batch = gpu.lane.batch.lock().unwrap();
                let Command::Draw { source, image, .. } = batch.commands.last().unwrap() else {
                    unreachable!()
                };
                assert_eq!(source == image, load_in_interval && !reference);
            }
            gpu.commit_target().unwrap();
            let after = gpu
                .lane
                .target_cache
                .lock()
                .unwrap()
                .active
                .as_ref()
                .unwrap()
                .front
                .image;
            assert_eq!(front == after, deferred && load_in_interval && !reference);
        }
        if deferred {
            let result = gpu.finish_batch(&mut [0; 4]);
            if load_in_interval {
                result.unwrap();
                assert_eq!(gpu.phase_stats().attachment_copies, expected_copies);
            } else {
                assert_eq!(result.err().unwrap(), "batch missing retained target LOAD");
            }
        }
        assert_eq!(
            events()
                .iter()
                .filter(|e| matches!(e, Event::Object("native_copy", _)))
                .count(),
            if deferred && !load_in_interval {
                0
            } else {
                expected_copies as usize
            }
        );
        drop(heap);
        unsafe {
            ManuallyDrop::drop(&mut gpu);
        }
    }
}

fn depth_image(gpu: &Vk, width: u32, format: DepthFormat) -> Objects {
    gpu.image_objects(
        width,
        2,
        format.vk(),
        format.aspect(),
        vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
    )
    .unwrap()
}

#[test]
fn depth_allocations_reuse_only_idle_compatible_images_across_submits() {
    let mut gpu = gpu_with_native_images();
    let first = depth_image(&gpu, 2, DepthFormat::D32);
    let first_handle = first.image;
    let held = depth_image(&gpu, 2, DepthFormat::D32);
    assert_ne!(held.image, first_handle, "a live owner cannot be reused");
    drop(first);
    // Both dimensions, format, aspect and usage are part of compatibility.
    let other_width = depth_image(&gpu, 3, DepthFormat::D32);
    let other_format = depth_image(&gpu, 2, DepthFormat::D16);
    let other_height = gpu
        .image_objects(
            2,
            3,
            DepthFormat::D32.vk(),
            vk::ImageAspectFlags::DEPTH,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )
        .unwrap();
    let other_aspect = gpu
        .image_objects(
            2,
            2,
            DepthFormat::D32.vk(),
            vk::ImageAspectFlags::STENCIL,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )
        .unwrap();
    let other_usage = gpu
        .image_objects(
            2,
            2,
            DepthFormat::D32.vk(),
            vk::ImageAspectFlags::DEPTH,
            vk::ImageUsageFlags::SAMPLED,
        )
        .unwrap();
    for image in [
        &other_width,
        &other_format,
        &other_height,
        &other_aspect,
        &other_usage,
    ] {
        assert_ne!(image.image, first_handle);
    }
    for _ in 0..10 {
        let reused = depth_image(&gpu, 2, DepthFormat::D32);
        assert_eq!(reused.image, first_handle);
        // Every checkout still requires the caller's ordinary LOAD; no content
        // or framebuffer/command owner can escape from the preceding interval.
        assert_eq!(reused.framebuffer, vk::Framebuffer::null());
        assert!(reused.commands.is_none());
        drop(reused);
        gpu.end_submit();
    }
    assert_eq!(
        events()
            .iter()
            .filter(|e| matches!(e, Event::Object("image_allocation_attempt", _)))
            .count(),
        7
    );
    assert_eq!(gpu.depth_image_pool.lock().unwrap().stats.hits, 10);
    drop((
        held,
        other_width,
        other_format,
        other_height,
        other_aspect,
        other_usage,
    ));
    unsafe { ManuallyDrop::drop(&mut gpu) };
    assert_eq!(allocated_bytes(), 0);
}

#[test]
fn depth_pool_waits_for_framebuffer_and_recovery_owners_then_drains_before_device() {
    let mut gpu = gpu_with_native_images();
    let image = depth_image(&gpu, 2, DepthFormat::D32);
    let handle = image.image;
    let view = image.view;
    let memory = image.memory;
    {
        let mut batch = gpu.lane.batch.lock().unwrap();
        gpu.depth_framebuffer(
            &mut batch,
            preparation::FramebufferKey {
                color: vk::ImageView::from_raw(999),
                depth: view,
                colour_format: vk::Format::B8G8R8A8_UNORM,
                format: DepthFormat::D32.vk(),
                width: 2,
                height: 2,
            },
        )
        .unwrap();
        batch.owners.push(image);
        batch.framebuffers.clear();
    }
    let owners = std::mem::take(&mut gpu.lane.batch.lock().unwrap().owners);
    // Initial execution and valid-prefix replay keep the same owners. A fence
    // alone does not return the depth image while replay still references it.
    let owners = finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    assert_eq!(gpu.depth_image_pool.lock().unwrap().len(), 0);
    let owners = finish_submission(owners, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
    assert_eq!(gpu.depth_image_pool.lock().unwrap().len(), 0);
    assert!(!events().contains(&Event::Free(memory.as_raw())));
    drop(owners);
    assert_eq!(gpu.depth_image_pool.lock().unwrap().len(), 1);
    let reused = depth_image(&gpu, 2, DepthFormat::D32);
    assert_eq!(reused.image, handle);
    drop(reused);
    unsafe { ManuallyDrop::drop(&mut gpu) };
    let events = events();
    let position = |event| events.iter().position(|e| *e == event).unwrap();
    assert!(
        position(Event::Object("view", view.as_raw()))
            < position(Event::Object("image", handle.as_raw()))
    );
    assert!(
        position(Event::Object("image", handle.as_raw())) < position(Event::Free(memory.as_raw()))
    );
    assert!(position(Event::Free(memory.as_raw())) < position(Event::Object("device", 1)));
    assert_eq!(allocated_bytes(), 0);
}

#[test]
fn partial_depth_creation_never_enters_idle_pool() {
    for stage in ["memory", "image_bind", "view"] {
        let mut gpu = gpu_with_native_images();
        fail_next(stage);
        assert!(gpu
            .image_objects(
                2,
                2,
                DepthFormat::D32.vk(),
                vk::ImageAspectFlags::DEPTH,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
            )
            .is_err());
        assert_eq!(gpu.depth_image_pool.lock().unwrap().len(), 0);
        assert_eq!(allocated_bytes(), 0);
        drop(depth_image(&gpu, 2, DepthFormat::D32));
        assert_eq!(gpu.depth_image_pool.lock().unwrap().len(), 1);
        unsafe { ManuallyDrop::drop(&mut gpu) };
        assert_eq!(allocated_bytes(), 0);
    }
}

#[test]
fn depth_pool_bounds_allocation_bytes_count_and_idle_age() {
    let mut gpu = gpu_with_native_images();
    let now = std::sync::Arc::new(Mutex::new(std::time::Instant::now()));
    let clock = now.clone();
    *gpu.depth_image_pool.lock().unwrap() =
        reuse::Pool::with_clock(64, 2, move || *clock.lock().unwrap());
    let first = depth_image(&gpu, 2, DepthFormat::D32); // mock driver charges 32 B
    let second = depth_image(&gpu, 2, DepthFormat::D32);
    let third = depth_image(&gpu, 2, DepthFormat::D32);
    let first_memory = first.memory;
    drop((first, second, third));
    assert_eq!(gpu.depth_image_pool.lock().unwrap().stats.bytes, 64);
    assert!(events().contains(&Event::Free(first_memory.as_raw())));
    // Oversized objects go straight to destruction instead of emptying the pool.
    let oversize = depth_image(&gpu, 5, DepthFormat::D32);
    let memory = oversize.memory;
    drop(oversize);
    assert!(events().contains(&Event::Free(memory.as_raw())));
    assert_eq!(gpu.depth_image_pool.lock().unwrap().len(), 2);
    *now.lock().unwrap() += std::time::Duration::from_secs(3);
    gpu.end_submit();
    assert_eq!(gpu.depth_image_pool.lock().unwrap().len(), 0);
    assert_eq!(allocated_bytes(), 0);
    // Count cap is independent of the actual Vulkan allocation-byte cap.
    *gpu.depth_image_pool.lock().unwrap() = reuse::Pool::new(1024, 1);
    let a = depth_image(&gpu, 2, DepthFormat::D32);
    let b = depth_image(&gpu, 2, DepthFormat::D32);
    drop((a, b));
    assert_eq!(gpu.depth_image_pool.lock().unwrap().stats.trim_count, 1);
    unsafe { ManuallyDrop::drop(&mut gpu) };
    assert_eq!(allocated_bytes(), 0);
}

#[test]
fn persistent_mapping_survives_pool_checkouts_and_checked_copies() {
    let gpu = gpu();
    gpu.preparation_profile().set_enabled(true);
    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
    let mut buffer = Buffer::scratch(&gpu, 16, usage).unwrap();
    let id = buffer.buffer;
    let mapped = buffer.mapped;
    assert_ne!(mapped, 0);
    buffer
        .write_ranges(&[(0, &[1, 2, 3, 4]), (12, &[5, 6, 7, 8])])
        .unwrap();
    // Validate all ranges before writing any prefix.
    assert!(buffer.write_ranges(&[(0, &[99]), (16, &[1])]).is_err());
    assert!(buffer.write(usize::MAX, &[1]).is_err());
    let mut first = [0; 4];
    buffer.read(0, &mut first).unwrap();
    assert_eq!(first, [1, 2, 3, 4]);
    assert!(buffer.read(15, &mut first).is_err());
    drop(buffer);
    assert_eq!(MAP_COUNTS.with(|c| c.get()), (1, 0));
    let mut reused = Buffer::scratch(&gpu, 16, usage).unwrap();
    assert_eq!(reused.buffer, id);
    assert_eq!(reused.mapped, mapped);
    reused
        .initialize_scratch(|bytes| {
            bytes.fill(37);
            Ok(())
        })
        .unwrap();
    reused.read(9, &mut first).unwrap();
    assert_eq!(first, [37; 4]);
    drop(reused);
    assert_eq!(MAP_COUNTS.with(|c| c.get()), (1, 0));
    drain_buffers(&gpu);
    assert_eq!(MAP_COUNTS.with(|c| c.get()), (1, 1));
    assert_eq!(allocated_bytes(), 0);
}

#[test]
fn staging_live_count_is_bounded_and_completed_checkouts_recycle_without_remapping() {
    let gpu = gpu();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
    let mut held = Vec::new();
    for _ in 0..reuse::MAX_STAGING_BUFFERS {
        held.push(Buffer::staging(&gpu, 8, usage).unwrap());
    }
    let before = allocated_bytes();
    assert!(Buffer::staging(&gpu, 8, usage)
        .err()
        .unwrap()
        .contains("staging budget requires completion"));
    assert_eq!(allocated_bytes(), before);
    assert_eq!(
        gpu.buffer_storage.lock().unwrap().mapped_bos,
        reuse::MAX_STAGING_BUFFERS
    );
    // Returning only completed owners immediately trims to the smaller idle cap.
    drop(held);
    let idle = reuse::MAX_IDLE_STAGING_BUFFERS;
    assert_eq!(gpu.buffer_storage.lock().unwrap().staging_bos, idle);
    let maps = MAP_COUNTS.with(|c| c.get());
    for _ in 0..1000 {
        let mut b = Buffer::staging(&gpu, 7, usage).unwrap();
        b.write(0, &[17; 7]).unwrap();
        let view = b.into_cached();
        let borrowed = view.view(&gpu);
        assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, idle);
        drop(borrowed);
        unsafe { view.release(&gpu.device) };
    }
    assert_eq!(MAP_COUNTS.with(|c| c.get()), maps);
    drain_buffers(&gpu);
    assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 0);
    assert_eq!(gpu.buffer_storage.lock().unwrap().staging_bytes, 0);
    assert_eq!(allocated_bytes(), 0);
}

#[test]
fn staging_byte_pressure_evicts_only_idle_and_failures_return_reservations() {
    let gpu = gpu();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
    // Model other lanes occupying the rest of the real device-wide budget,
    // without requiring a 256 MiB allocation in a host regression test.
    let other_lanes =
        reuse::BufferCharge::reserve(&gpu.buffer_storage, reuse::MAX_STAGING_BYTES - 32, true)
            .unwrap();
    let live = Buffer::staging(&gpu, 16, usage).unwrap();
    let live_id = live.buffer;
    drop(Buffer::staging(&gpu, 16, usage).unwrap());
    assert_eq!(
        gpu.buffer_storage.lock().unwrap().staging_bytes,
        reuse::MAX_STAGING_BYTES
    );
    assert!(Buffer::staging(&gpu, 32, usage).is_err());
    assert_eq!(allocated_bytes(), 16); // only idle was freed
    assert!(!events().contains(&Event::Destroy(live_id.as_raw())));
    assert_eq!(
        gpu.buffer_storage.lock().unwrap().staging_bytes,
        reuse::MAX_STAGING_BYTES - 16
    );
    drop(live);
    // The returned allocation is now safe to evict for a different class.
    drop(Buffer::staging(&gpu, 32, usage).unwrap());
    drain_buffers(&gpu);
    for failure in ["memory", "bind", "map"] {
        failures(&[(failure, 0)]);
        assert!(Buffer::staging(&gpu, 8, usage).is_err(), "{failure}");
        assert_eq!(allocated_bytes(), 0);
        assert_eq!(
            gpu.buffer_storage.lock().unwrap().staging_bytes,
            reuse::MAX_STAGING_BYTES - 32
        );
    }
    drop(other_lanes);
    assert!(Buffer::staging(&gpu, reuse::MAX_STAGING_BYTES as usize + 1, usage).is_err());
    assert_eq!(allocated_bytes(), 0);
    assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 0);
}

#[test]
fn replay_staging_failures_and_pool_hits_release_admission_reservations() {
    let gpu = gpu();
    let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
    let original = Buffer::staging(&gpu, 16, usage).unwrap();
    for failure in ["buffer", "memory", "bind", "map"] {
        let replay = original.reserve_replay().unwrap();
        failures(&[(failure, 0)]);
        assert!(
            Buffer::staging_replay(&gpu, 8, usage, replay).is_err(),
            "{failure}"
        );
        let live = gpu.buffer_storage.lock().unwrap();
        assert_eq!(live.staging_bytes, 16);
        assert_eq!(live.staging_bos, 1);
        assert_eq!(live.replay_bytes, 0);
        assert_eq!(live.replay_bos, 0);
        assert_eq!(allocated_bytes(), 16);
    }
    // Replay checks out the original capacity class even for a shorter prefix.
    // An idle hit already has an allocation charge, so only drop the reservation.
    let idle = Buffer::staging(&gpu, 16, usage).unwrap();
    let id = idle.buffer;
    drop(idle);
    let replay = original.reserve_replay().unwrap();
    let before = gpu.phase_stats().buffer_allocs;
    let recovered = Buffer::staging_replay(&gpu, 8, usage, replay).unwrap();
    assert_eq!(recovered.buffer, id);
    assert_eq!(gpu.phase_stats().buffer_allocs, before);
    assert_eq!(gpu.buffer_storage.lock().unwrap().replay_bytes, 0);
    assert_eq!(gpu.buffer_storage.lock().unwrap().replay_bos, 0);
    drop((original, recovered));
    drain_buffers(&gpu);
    assert_eq!(allocated_bytes(), 0);
    assert_eq!(gpu.buffer_storage.lock().unwrap().mapped_bos, 0);
}

#[test]
fn idle_command_pools_and_fences_drain_before_device_destruction() {
    let mut gpu = gpu();
    gpu.commands(|_, _| {}).unwrap();
    assert_eq!(gpu.phase_stats().command_lifecycle.commands_returned, 1);
    assert_eq!(gpu.phase_stats().command_lifecycle.fences_returned, 1);
    assert!(!events()
        .iter()
        .any(|e| matches!(e, Event::Object("command_pool" | "fence", _))));
    unsafe {
        ManuallyDrop::drop(&mut gpu);
    }
    let events = events();
    let device = events
        .iter()
        .position(|e| *e == Event::Object("device", 1))
        .unwrap();
    for kind in ["command_pool", "fence"] {
        let destroyed = events
            .iter()
            .position(|e| {
                matches!(e,
            Event::Object(label, _) if *label == kind)
            })
            .unwrap();
        assert!(destroyed < device);
    }
}

#[test]
fn shared_dynamic_blend_pipeline_sets_exact_guest_state_on_every_draw_and_replay() {
    let mut gpu = gpu();
    let shared = std::sync::Arc::get_mut(&mut gpu.shared).unwrap();
    shared.dynamic_blend = Some(ash::ext::extended_dynamic_state3::Device::new(
        &shared.instance,
        &shared.device,
    ));
    let a = vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::DST_ALPHA)
        .alpha_blend_op(vk::BlendOp::REVERSE_SUBTRACT);
    let b = vk::PipelineColorBlendAttachmentState::default()
        .src_color_blend_factor(vk::BlendFactor::DST_COLOR)
        .dst_color_blend_factor(vk::BlendFactor::SRC_COLOR)
        .color_blend_op(vk::BlendOp::SUBTRACT)
        .src_alpha_blend_factor(vk::BlendFactor::ZERO)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE)
        .alpha_blend_op(vk::BlendOp::MAX);
    let make = |blend, write_mask| {
        gpu.prepare(
            &Draw {
                profile_key: 0,
                guest_key: 0,
                raster_discard: false,
                pipeline_fallback: None,
                vs: &[1],
                ps: &[2],
                push: &[0; 96],
                width: 1,
                height: 1,
                viewport: [0., 0., 1., 1.],
                depth: [0., 1.],
                scissor: [0, 0, 1, 1],
                cull: 0,
                clockwise: false,
                write_mask,
                count: 3,
                instances: 1,
                blend: BlendState(blend),
                blend_constants: [0.; 4],
                depth_buffer: None,
                textures: [&[], &[]],
            },
            vk::RenderPass::null(),
            vk::Format::B8G8R8A8_UNORM,
            None,
            None,
            false,
            None,
        )
        .unwrap()
    };
    let (pa, pb) = (make(a, 15), make(b, 5));
    assert_eq!(pa.pipeline.handle(), pb.pipeline.handle());
    assert_eq!(gpu.pipelines.lock().unwrap().stats.pipelines_created, 1);
    // Same-handle consecutive draws, a different state, and prefix replay.
    for p in [&pa, &pa, &pb, &pa] {
        unsafe {
            p.record(
                &gpu.device,
                gpu.dynamic_blend.as_ref(),
                vk::CommandBuffer::null(),
            );
        }
    }
    let observed: Vec<_> = events()
        .into_iter()
        .filter(|e| {
            matches!(e,
        Event::Object(name, _) if name.starts_with("blend_") || *name == "draw")
        })
        .collect();
    let expected: Vec<_> = [(a, 15), (a, 15), (b, 5), (a, 15)]
        .into_iter()
        .flat_map(|(b, mask)| {
            [
                Event::Object("blend_enable", b.blend_enable as u64),
                Event::Object("blend_src_color", b.src_color_blend_factor.as_raw() as u64),
                Event::Object("blend_dst_color", b.dst_color_blend_factor.as_raw() as u64),
                Event::Object("blend_color_op", b.color_blend_op.as_raw() as u64),
                Event::Object("blend_src_alpha", b.src_alpha_blend_factor.as_raw() as u64),
                Event::Object("blend_dst_alpha", b.dst_alpha_blend_factor.as_raw() as u64),
                Event::Object("blend_alpha_op", b.alpha_blend_op.as_raw() as u64),
                Event::Object("blend_write_mask", mask),
                Event::Object("draw", 1),
            ]
        })
        .collect();
    assert_eq!(observed, expected);
}

fn mrt_validation_info() -> Draw<'static> {
    Draw {
        profile_key: 0,
        guest_key: 0,
        raster_discard: false,
        pipeline_fallback: None,
        vs: &[1],
        ps: &[2],
        push: &[0; 96],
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
        depth_buffer: None,
        textures: [&[], &[]],
    }
}

fn mrt_validation_gpu() -> ManuallyDrop<Vk> {
    let mut gpu = gpu();
    let shared = std::sync::Arc::get_mut(&mut gpu.shared).unwrap();
    shared.limits.max_color_attachments = 8;
    shared.limits.max_image_dimension2_d = 16384;
    shared.colour_formats[ColourFormat::Bgra8.index()] = vk::FormatFeatureFlags::COLOR_ATTACHMENT
        | vk::FormatFeatureFlags::TRANSFER_SRC
        | vk::FormatFeatureFlags::TRANSFER_DST;
    gpu
}

#[test]
fn mrt_attachment_validation_precedes_device_work() {
    for (width, height) in [(128, 32768), (32768, 128), (127, 128), (128, 127)] {
        let gpu = mrt_validation_gpu();
        let mut info = mrt_validation_info();
        info.width = 128;
        info.height = 128;
        info.viewport = [0., 0., 128., 128.];
        info.scissor = [0, 0, 128, 128];
        let pixels = vec![17; 128 * 128 * 4];
        let mut attachments = [0, 1].map(|slot| MrtAttachment {
            slot,
            format: ColourFormat::Bgra8,
            width: 128,
            height: 128,
            pixels: &pixels,
            layers: 1,
            tiling: None,
            blend: Default::default(),
            write_mask: 15,
        });
        attachments[1].width = width;
        attachments[1].height = height;
        // The small scissor/framebuffer passes the ordinary raster limits.
        gpu.check_draw_limits(&info).unwrap();
        assert_eq!(
            gpu.draw_mrt(&info, &attachments, None, None).err().unwrap(),
            "MRT attachment extent"
        );
        assert_eq!(gpu.pipeline_stats().pipelines_created, 0);
        assert!(
            events().is_empty(),
            "validation must precede device allocation or commands"
        );
        assert!(gpu.lane.batch.lock().unwrap().commands.is_empty());
        assert_eq!(gpu.lane.batch.lock().unwrap().stats.command_buffers, 0);
    }
}

#[test]
fn mrt_checks_slots_formats_blend_and_uploads() {
    for (case, expected) in [
        (0, "MRT attachment slots"),
        (1, "MRT attachment slots"),
        (2, "unsupported Vulkan colour attachment format"),
        (3, "MRT attachments need independentBlend"),
        (4, "MRT attachment upload extent"),
    ] {
        let gpu = mrt_validation_gpu();
        let info = mrt_validation_info();
        let mut attachments = [0, 1].map(|slot| MrtAttachment {
            slot,
            format: ColourFormat::Bgra8,
            width: 1,
            height: 1,
            pixels: &[17; 4],
            layers: 1,
            tiling: None,
            blend: Default::default(),
            write_mask: 15,
        });
        match case {
            0 => attachments[1].slot = 0,
            1 => attachments[1].slot = 8,
            2 => attachments[1].format = ColourFormat::Rgba16Float,
            3 => attachments[1].write_mask = 3,
            4 => attachments[1].pixels = &[],
            _ => unreachable!(),
        }
        assert_eq!(
            gpu.draw_mrt(&info, &attachments, None, None).err().unwrap(),
            expected
        );
        assert!(events().is_empty());
    }
}
