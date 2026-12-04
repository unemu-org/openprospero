// SPDX-License-Identifier: BSD-2-Clause
//! macOS/Linux main-thread window; Vulkan upload/present is independent of guest work.
//! ash-window creates the native Vulkan surface, including MoltenVK on macOS.
use ash::{vk, Entry};
use opgpu_runtime::scanout::{Frame, WindowSink};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle};
use std::{
    error::Error,
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn present_mode(available: &[vk::PresentModeKHR]) -> vk::PresentModeKHR {
    [vk::PresentModeKHR::MAILBOX, vk::PresentModeKHR::IMMEDIATE]
        .into_iter()
        .find(|mode| available.contains(mode))
        // FIFO is required by VK_KHR_surface on every supported platform.
        .unwrap_or(vk::PresentModeKHR::FIFO)
}

fn presentation_status(mode: vk::PresentModeKHR) -> String {
    if mode == vk::PresentModeKHR::FIFO {
        "present_mode=FIFO (fallback; refresh limited)".into()
    } else {
        format!("present_mode={mode:?}")
    }
}

fn frame_control_flow(pending: bool) -> ControlFlow {
    if pending {
        ControlFlow::Poll
    } else {
        ControlFlow::Wait
    }
}

fn instance_extensions(
    display: RawDisplayHandle,
    available: &[vk::ExtensionProperties],
) -> Result<(Vec<*const std::ffi::c_char>, vk::InstanceCreateFlags)> {
    let mut extensions = ash_window::enumerate_required_extensions(display)?.to_vec();
    let mut flags = vk::InstanceCreateFlags::empty();
    if available
        .iter()
        .any(|e| e.extension_name_as_c_str() == Ok(ash::khr::portability_enumeration::NAME))
    {
        extensions.push(ash::khr::portability_enumeration::NAME.as_ptr());
        flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
    }
    Ok((extensions, flags))
}

fn load() -> Result<Entry> {
    // SAFETY: each candidate is a Vulkan loader; typed entry points are retained
    // by Vulkan for the lifetime of the instance and device.
    if let Ok(entry) = unsafe { Entry::load() } {
        return Ok(entry);
    }
    for path in [
        std::env::var("OPGPU_VULKAN_LIB").unwrap_or_default(),
        "/opt/homebrew/lib/libvulkan.1.dylib".into(),
        "/usr/local/lib/libvulkan.1.dylib".into(),
    ] {
        if !path.is_empty() {
            if let Ok(entry) = unsafe { Entry::load_from(path) } {
                return Ok(entry);
            }
        }
    }
    Err("no Vulkan loader; set OPGPU_VULKAN_LIB".into())
}

pub fn run(
    keyboard: Option<opgpu_runtime::input::Keyboard>,
    backend: impl FnOnce(Option<WindowSink>) -> std::result::Result<(), String> + Send + 'static,
) -> Result<u64> {
    let (tx, frames) = mpsc::sync_channel(1);
    let (done_tx, done) = mpsc::channel();
    let proxy = Arc::new(Mutex::new(None::<EventLoopProxy<()>>));
    let wake = {
        let proxy = proxy.clone();
        Arc::new(move || {
            if let Some(proxy) = &*proxy.lock().unwrap() {
                let _ = proxy.send_event(());
            }
        })
    };
    let sink = WindowSink::with_wakeup(tx, wake.clone());
    let backend_thread = std::thread::Builder::new()
        .name("opgpu-vhost".into())
        .spawn(move || {
            let result = backend(Some(sink));
            let _ = done_tx.send(result);
            wake();
        })?;
    // Establish the transport before calling any native UI initializer. Even
    // a hung window service must not prevent guest requests from being served.
    let event_loop = match EventLoop::<()>::with_user_event().build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            eprintln!("opgpu: event loop disabled: {error}; backend continues");
            let _ = backend_thread.join();
            return Err(error.into());
        }
    };
    *proxy.lock().unwrap() = Some(event_loop.create_proxy());
    let mut app = App {
        frames,
        done,
        keyboard,
        window: None,
        gpu: None,
        result: Ok(()),
        initialized: false,
        presented: 0,
        pending: None,
    };
    let result = event_loop.run_app(&mut app);
    // If a native UI error ends the event loop, keep the backend alive until
    // its guest connection closes, independently of the failed presentation.
    if let Some(keyboard) = &mut app.keyboard {
        keyboard.disconnect();
    }
    let _ = backend_thread.join();
    result?;
    std::mem::replace(&mut app.result, Ok(()))
        .map(|()| app.presented)
        .map_err(Into::into)
}
struct App {
    keyboard: Option<opgpu_runtime::input::Keyboard>,
    frames: Receiver<Frame>,
    done: Receiver<std::result::Result<(), String>>,
    window: Option<Window>,
    gpu: Option<Vulkan>,
    result: std::result::Result<(), String>,
    initialized: bool,
    presented: u64,
    pending: Option<Frame>,
}
impl Drop for App {
    fn drop(&mut self) {
        // The native window must outlive its Vulkan surface.
        self.gpu = None;
        self.window = None;
    }
}
fn keyboard_event(keyboard: &mut opgpu_runtime::input::Keyboard, event: &WindowEvent) {
    use opgpu_runtime::input::Key;
    match event {
        WindowEvent::Focused(false) => keyboard.release(),
        WindowEvent::CloseRequested => keyboard.disconnect(),
        WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } if !event.repeat => {
            let key = match event.physical_key {
                PhysicalKey::Code(code) => match code {
                    KeyCode::ArrowUp => Some(Key::Up),
                    KeyCode::ArrowRight => Some(Key::Right),
                    KeyCode::ArrowDown => Some(Key::Down),
                    KeyCode::ArrowLeft => Some(Key::Left),
                    KeyCode::Enter => Some(Key::Enter),
                    KeyCode::KeyX => Some(Key::X),
                    KeyCode::Backspace => Some(Key::Backspace),
                    KeyCode::KeyC => Some(Key::C),
                    KeyCode::Escape => Some(Key::Escape),
                    KeyCode::KeyP => Some(Key::P),
                    KeyCode::F8 => Some(Key::Attach),
                    KeyCode::F9 => Some(Key::Detach),
                    _ => None,
                },
                _ => None,
            };
            if let Some(key) = key {
                keyboard.key(key, event.state == ElementState::Pressed);
            }
        }
        _ => {}
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        let result = (|| -> Result<()> {
            let window = event_loop.create_window(
                Window::default_attributes()
                    .with_title("OpenProspero — scanout (draws skipped)")
                    .with_inner_size(winit::dpi::PhysicalSize::new(960, 540)),
            )?;
            let gpu = Vulkan::new(&window)?;
            self.gpu = Some(gpu);
            self.window = Some(window);
            Ok(())
        })();
        if let Err(error) = result {
            // A failed/closed window cannot kill an already running guest backend.
            eprintln!("opgpu: window disabled: {error}");
            self.result = Err(error.to_string());
        }
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(keyboard) = &mut self.keyboard {
            keyboard_event(keyboard, &event);
        }
        if matches!(event, WindowEvent::CloseRequested) {
            self.gpu = None;
            self.window = None;
            println!("opgpu: window closed; backend continues");
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Ok(result) = self.done.try_recv() {
            if let Err(error) = result {
                self.result = Err(error);
            }
            println!("opgpu: window presented={}", self.presented);
            event_loop.exit();
            return;
        }
        if let Ok(frame) = self.frames.try_recv() {
            self.pending = Some(frame);
        }
        if let Some(frame) = &self.pending {
            if let (Some(gpu), Some(window)) = (&mut self.gpu, &self.window) {
                match gpu.present(window, frame) {
                    Ok(true) => {
                        self.presented += 1;
                        self.pending = None;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        eprintln!("opgpu: window disabled after presentation error: {error}");
                        self.result = Err(error.to_string());
                        self.gpu = None;
                    }
                }
            }
        }
        // Keep the latest frame when all resources/images are busy. Never add a
        // timer delay to pending work, and keep dispatching keyboard events.
        if let Ok(frame) = self.frames.try_recv() {
            self.pending = Some(frame);
        }
        if self.gpu.is_none()
            || self
                .window
                .as_ref()
                .is_none_or(|w| w.inner_size().width == 0 || w.inner_size().height == 0)
        {
            self.pending = None;
        }
        event_loop.set_control_flow(frame_control_flow(self.pending.is_some()));
    }
}

const FRAMES_IN_FLIGHT: usize = 3;

#[derive(Default)]
struct FrameResources {
    command: vk::CommandBuffer,
    acquired: vk::Semaphore,
    fence: vk::Fence,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}
impl FrameResources {
    unsafe fn submit(
        &self,
        device: &ash::Device,
        queue: vk::Queue,
        ready: vk::Semaphore,
    ) -> std::result::Result<(), vk::Result> {
        let waits = [self.acquired];
        let stages = [vk::PipelineStageFlags::TRANSFER];
        let commands = [self.command];
        let signals = [ready];
        // Reset only after acquisition and recording succeed. An unavailable
        // image must never leave a slot waiting on a fence with no submission.
        device.reset_fences(&[self.fence])?;
        device.queue_submit(
            queue,
            &[vk::SubmitInfo::default()
                .wait_semaphores(&waits)
                .wait_dst_stage_mask(&stages)
                .command_buffers(&commands)
                .signal_semaphores(&signals)],
            self.fence,
        )
    }
}

unsafe fn available_frame(
    device: &ash::Device,
    frames: &[FrameResources],
    next: usize,
) -> std::result::Result<Option<usize>, vk::Result> {
    for offset in 0..frames.len() {
        let index = (next + offset) % frames.len();
        if device.get_fence_status(frames[index].fence)? {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

struct Vulkan {
    // Entry must outlive all dynamically loaded function pointers.
    _entry: Entry,
    instance: ash::Instance,
    surface_api: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    swap_api: ash::khr::swapchain::Device,
    swap: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    extent: vk::Extent2D,
    format: vk::Format,
    pool: vk::CommandPool,
    frames: Vec<FrameResources>,
    next_frame: usize,
    ready: Vec<vk::Semaphore>,
}
impl Vulkan {
    fn new(window: &Window) -> Result<Self> {
        // SAFETY: Vulkan handles below are owned by this main-thread object;
        // the loader is retained until all handles are destroyed in Drop.
        unsafe {
            let entry = load()?;
            let display = window.display_handle()?.as_raw();
            let native_window = window.window_handle()?.as_raw();
            let available = entry.enumerate_instance_extension_properties(None)?;
            let (extensions, flags) = instance_extensions(display, &available)?;
            let application = vk::ApplicationInfo::default()
                .application_name(c"opgpu scanout")
                .api_version(vk::API_VERSION_1_1);
            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&application)
                    .enabled_extension_names(&extensions)
                    .flags(flags),
                None,
            )?;
            let surface_api = ash::khr::surface::Instance::new(&entry, &instance);
            let surface =
                match ash_window::create_surface(&entry, &instance, display, native_window, None) {
                    Ok(surface) => surface,
                    Err(error) => {
                        instance.destroy_instance(None);
                        return Err(error.into());
                    }
                };
            // These initial handles are explicitly cleaned on failure before the
            // complete Vulkan owner can be constructed.
            let selected = (|| -> Result<_> {
                for physical in instance.enumerate_physical_devices()? {
                    for (index, family) in instance
                        .get_physical_device_queue_family_properties(physical)
                        .iter()
                        .enumerate()
                    {
                        if family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                            && surface_api.get_physical_device_surface_support(
                                physical,
                                index as u32,
                                surface,
                            )?
                        {
                            return Ok((physical, index as u32));
                        }
                    }
                }
                Err("no Vulkan graphics/present queue".into())
            })();
            let (physical, family) = match selected {
                Ok(v) => v,
                Err(e) => {
                    surface_api.destroy_surface(surface, None);
                    instance.destroy_instance(None);
                    return Err(e);
                }
            };
            let priorities = [1.0];
            let queue_info = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&priorities)];
            let mut device_extensions = vec![ash::khr::swapchain::NAME.as_ptr()];
            let available = match instance.enumerate_device_extension_properties(physical) {
                Ok(extensions) => extensions,
                Err(error) => {
                    surface_api.destroy_surface(surface, None);
                    instance.destroy_instance(None);
                    return Err(error.into());
                }
            };
            if available
                .iter()
                .any(|e| e.extension_name_as_c_str() == Ok(ash::khr::portability_subset::NAME))
            {
                device_extensions.push(ash::khr::portability_subset::NAME.as_ptr());
            }
            let device = match instance.create_device(
                physical,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queue_info)
                    .enabled_extension_names(&device_extensions),
                None,
            ) {
                Ok(d) => d,
                Err(e) => {
                    surface_api.destroy_surface(surface, None);
                    instance.destroy_instance(None);
                    return Err(e.into());
                }
            };
            let queue = device.get_device_queue(family, 0);
            let swap_api = ash::khr::swapchain::Device::new(&instance, &device);
            let mut gpu = Self {
                _entry: entry,
                instance,
                surface_api,
                surface,
                physical,
                device,
                queue,
                swap_api,
                swap: vk::SwapchainKHR::null(),
                images: Vec::new(),
                extent: vk::Extent2D::default(),
                format: vk::Format::UNDEFINED,
                pool: vk::CommandPool::null(),
                frames: Vec::new(),
                next_frame: 0,
                ready: Vec::new(),
            };
            gpu.pool = gpu.device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            for _ in 0..FRAMES_IN_FLIGHT {
                // Install the owner first so partially initialized slots are
                // cleaned up by Vulkan::drop if any allocation fails.
                gpu.frames.push(FrameResources::default());
                let frame = gpu.frames.last_mut().unwrap();
                frame.command = gpu.device.allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(gpu.pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )?[0];
                frame.acquired = gpu
                    .device
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
                frame.fence = gpu.device.create_fence(
                    &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                    None,
                )?;
            }
            gpu.resize(window)?;
            println!("opgpu: window renderer=Vulkan format={:?}", gpu.format);
            Ok(gpu)
        }
    }
    fn resize(&mut self, window: &Window) -> Result<()> {
        // SAFETY: only the UI thread uses this queue; idle precedes replacement.
        unsafe {
            self.device.device_wait_idle()?;
            let caps = self
                .surface_api
                .get_physical_device_surface_capabilities(self.physical, self.surface)?;
            let size = window.inner_size();
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: size
                        .width
                        .clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: size
                        .height
                        .clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };
            if extent.width == 0 || extent.height == 0 {
                return Ok(());
            }
            if !caps
                .supported_usage_flags
                .contains(vk::ImageUsageFlags::TRANSFER_DST)
            {
                return Err("swapchain cannot receive pixel transfers".into());
            }
            let formats = self
                .surface_api
                .get_physical_device_surface_formats(self.physical, self.surface)?;
            let format = formats
                .iter()
                .find(|f| {
                    f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                        && matches!(
                            f.format,
                            vk::Format::B8G8R8A8_SRGB
                                | vk::Format::R8G8B8A8_SRGB
                                | vk::Format::B8G8R8A8_UNORM
                                | vk::Format::R8G8B8A8_UNORM
                        )
                })
                .ok_or("no supported sRGB scanout swapchain format")?;
            let mut count = caps.min_image_count.saturating_add(1);
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let alpha = [
                vk::CompositeAlphaFlagsKHR::OPAQUE,
                vk::CompositeAlphaFlagsKHR::INHERIT,
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
            ]
            .into_iter()
            .find(|a| caps.supported_composite_alpha.contains(*a))
            .ok_or("no swapchain alpha mode")?;
            let modes = self
                .surface_api
                .get_physical_device_surface_present_modes(self.physical, self.surface)?;
            let mode = present_mode(&modes);
            let swap = self.swap_api.create_swapchain(
                &vk::SwapchainCreateInfoKHR::default()
                    .surface(self.surface)
                    .min_image_count(count)
                    .image_format(format.format)
                    .image_color_space(format.color_space)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
                    .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .pre_transform(caps.current_transform)
                    .composite_alpha(alpha)
                    .present_mode(mode)
                    .clipped(true)
                    .old_swapchain(self.swap),
                None,
            )?;
            self.swap_api.destroy_swapchain(self.swap, None);
            self.swap = swap;
            self.images = self.swap_api.get_swapchain_images(swap)?;
            for ready in self.ready.drain(..) {
                self.device.destroy_semaphore(ready, None);
            }
            // Reuse a present semaphore only after acquiring that same image:
            // the presentation engine has then consumed its previous wait.
            for _ in &self.images {
                self.ready.push(
                    self.device
                        .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?,
                );
            }
            self.extent = extent;
            self.format = format.format;
            for frame in &mut self.frames {
                self.device.destroy_buffer(frame.buffer, None);
                frame.buffer = vk::Buffer::null();
                self.device.free_memory(frame.memory, None);
                frame.memory = vk::DeviceMemory::null();
                frame.buffer = self.device.create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(u64::from(extent.width) * u64::from(extent.height) * 4)
                        .usage(vk::BufferUsageFlags::TRANSFER_SRC)
                        .sharing_mode(vk::SharingMode::EXCLUSIVE),
                    None,
                )?;
                let req = self.device.get_buffer_memory_requirements(frame.buffer);
                let props = self
                    .instance
                    .get_physical_device_memory_properties(self.physical);
                let memory_type = (0..props.memory_type_count)
                    .find(|&i| {
                        req.memory_type_bits & (1 << i) != 0
                            && props.memory_types[i as usize].property_flags.contains(
                                vk::MemoryPropertyFlags::HOST_VISIBLE
                                    | vk::MemoryPropertyFlags::HOST_COHERENT,
                            )
                    })
                    .ok_or("no coherent Vulkan upload memory")?;
                frame.memory = self.device.allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(req.size)
                        .memory_type_index(memory_type),
                    None,
                )?;
                self.device
                    .bind_buffer_memory(frame.buffer, frame.memory, 0)?;
            }
            let status = presentation_status(mode);
            println!(
                "opgpu: window {status} images={} frames_in_flight={}",
                self.images.len(),
                self.frames.len()
            );
            window.set_title(&format!(
                "OpenProspero — scanout (draws skipped) — {status}"
            ));
            Ok(())
        }
    }
    fn present(&mut self, window: &Window, frame: &Frame) -> Result<bool> {
        if window.inner_size().width == 0 || window.inner_size().height == 0 {
            return Ok(false);
        }
        if window.inner_size().width != self.extent.width
            || window.inner_size().height != self.extent.height
        {
            self.resize(window)?;
        }
        // SAFETY: all handles belong to this UI-thread object. A signaled slot
        // fence protects its upload memory, command buffer and acquire semaphore.
        // Polling fences and acquiring with timeout=0 never block keyboard input.
        unsafe {
            let Some(slot) = available_frame(&self.device, &self.frames, self.next_frame)? else {
                return Ok(false);
            };
            let resource = &self.frames[slot];
            let (index, _) = match self.swap_api.acquire_next_image(
                self.swap,
                0,
                resource.acquired,
                vk::Fence::null(),
            ) {
                Ok(v) => v,
                Err(vk::Result::NOT_READY | vk::Result::TIMEOUT) => return Ok(false),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.resize(window)?;
                    return Ok(false);
                }
                Err(e) => return Err(e.into()),
            };
            let size = self.extent.width as usize * self.extent.height as usize * 4;
            let ptr = self.device.map_memory(
                resource.memory,
                0,
                size as u64,
                vk::MemoryMapFlags::empty(),
            )?;
            let bytes = std::slice::from_raw_parts_mut(ptr.cast::<u8>(), size);
            let bgra = matches!(
                self.format,
                vk::Format::B8G8R8A8_SRGB | vk::Format::B8G8R8A8_UNORM
            );
            for y in 0..self.extent.height as usize {
                let sy = y * frame.registration.height as usize / self.extent.height as usize;
                for x in 0..self.extent.width as usize {
                    let sx = x * frame.registration.width as usize / self.extent.width as usize;
                    let src = (sy * frame.registration.width as usize + sx) * 4;
                    let dst = (y * self.extent.width as usize + x) * 4;
                    bytes[dst..dst + 4].copy_from_slice(&frame.rgba[src..src + 4]);
                    if bgra {
                        bytes.swap(dst, dst + 2);
                    }
                    bytes[dst + 3] = 255;
                }
            }
            self.device.unmap_memory(resource.memory);
            self.device
                .reset_command_buffer(resource.command, vk::CommandBufferResetFlags::empty())?;
            self.device.begin_command_buffer(
                resource.command,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1);
            let barrier = |old, new, src, dst| {
                vk::ImageMemoryBarrier::default()
                    .old_layout(old)
                    .new_layout(new)
                    .src_access_mask(src)
                    .dst_access_mask(dst)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(self.images[index as usize])
                    .subresource_range(range)
            };
            // Match FrameResources::submit's acquire semaphore wait stage so
            // the layout transition waits for presentation engine reads to finish.
            self.device.cmd_pipeline_barrier(
                resource.command,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier(
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                )],
            );
            self.device.cmd_copy_buffer_to_image(
                resource.command,
                resource.buffer,
                self.images[index as usize],
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[vk::BufferImageCopy::default()
                    .image_subresource(
                        vk::ImageSubresourceLayers::default()
                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                            .layer_count(1),
                    )
                    .image_extent(vk::Extent3D {
                        width: self.extent.width,
                        height: self.extent.height,
                        depth: 1,
                    })],
            );
            self.device.cmd_pipeline_barrier(
                resource.command,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier(
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::ImageLayout::PRESENT_SRC_KHR,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::empty(),
                )],
            );
            self.device.end_command_buffer(resource.command)?;
            resource.submit(&self.device, self.queue, self.ready[index as usize])?;
            self.next_frame = (slot + 1) % self.frames.len();
            let signals = [self.ready[index as usize]];
            let swaps = [self.swap];
            let indices = [index];
            let result = self.swap_api.queue_present(
                self.queue,
                &vk::PresentInfoKHR::default()
                    .wait_semaphores(&signals)
                    .swapchains(&swaps)
                    .image_indices(&indices),
            );
            match result {
                Ok(_) => Ok(true),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.resize(window)?;
                    Ok(false)
                }
                Err(e) => Err(e.into()),
            }
        }
    }
}
impl Drop for Vulkan {
    fn drop(&mut self) {
        // SAFETY: this object owns each handle, with no pending UI queue work.
        unsafe {
            let _ = self.device.device_wait_idle();
            for frame in &self.frames {
                self.device.destroy_buffer(frame.buffer, None);
                self.device.free_memory(frame.memory, None);
                self.device.destroy_semaphore(frame.acquired, None);
                self.device.destroy_fence(frame.fence, None);
            }
            self.swap_api.destroy_swapchain(self.swap, None);
            for &ready in &self.ready {
                self.device.destroy_semaphore(ready, None);
            }
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_device(None);
            self.surface_api.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_runtime::input::{Key, Keyboard};
    use opgpu_vhost::pad::{Source, State};

    #[test]
    fn modes_prefer_mailbox_then_immediate_and_report_fifo_fallback() {
        use vk::PresentModeKHR as Mode;
        for (available, expected) in [
            (
                vec![Mode::FIFO, Mode::IMMEDIATE, Mode::MAILBOX],
                Mode::MAILBOX,
            ),
            (
                vec![Mode::MAILBOX, Mode::IMMEDIATE, Mode::FIFO],
                Mode::MAILBOX,
            ),
            (vec![Mode::FIFO, Mode::IMMEDIATE], Mode::IMMEDIATE),
            (vec![Mode::FIFO], Mode::FIFO),
            (vec![Mode::FIFO_RELAXED, Mode::FIFO], Mode::FIFO),
        ] {
            let mode = present_mode(&available);
            assert_eq!(mode, expected);
            let status = presentation_status(mode);
            assert!(status.contains(&format!("present_mode={expected:?}")));
            assert_eq!(
                status.contains("fallback; refresh limited"),
                mode == Mode::FIFO
            );
        }
    }

    #[test]
    fn pending_frames_poll_and_idle_windows_sleep_until_woken() {
        assert_eq!(frame_control_flow(true), ControlFlow::Poll);
        assert_eq!(frame_control_flow(false), ControlFlow::Wait);
    }

    #[test]
    fn frame_slots_reuse_only_signaled_fences_and_reset_only_on_submission() {
        use ash::vk::Handle;
        use std::{cell::RefCell, ffi::c_void};

        // A fake Vulkan dispatch table exercises the real slot selection and
        // submission methods without a display server, driver or native window.
        #[derive(Default)]
        struct State {
            signaled: [bool; FRAMES_IN_FLIGHT],
            resets: Vec<u64>,
            submissions: Vec<(u64, u64, u64, u64)>,
            error: Option<vk::Result>,
        }
        thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }
        unsafe extern "system" fn status(_: vk::Device, fence: vk::Fence) -> vk::Result {
            STATE.with(|state| {
                let state = state.borrow();
                state
                    .error
                    .unwrap_or(if state.signaled[fence.as_raw() as usize - 1] {
                        vk::Result::SUCCESS
                    } else {
                        vk::Result::NOT_READY
                    })
            })
        }
        unsafe extern "system" fn reset(
            _: vk::Device,
            count: u32,
            fences: *const vk::Fence,
        ) -> vk::Result {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                for fence in std::slice::from_raw_parts(fences, count as usize) {
                    state.signaled[fence.as_raw() as usize - 1] = false;
                    state.resets.push(fence.as_raw());
                }
            });
            vk::Result::SUCCESS
        }
        unsafe extern "system" fn submit(
            _: vk::Queue,
            _: u32,
            info: *const vk::SubmitInfo<'_>,
            fence: vk::Fence,
        ) -> vk::Result {
            STATE.with(|state| {
                state.borrow_mut().submissions.push((
                    fence.as_raw(),
                    (*(*info).p_command_buffers).as_raw(),
                    (*(*info).p_wait_semaphores).as_raw(),
                    (*(*info).p_signal_semaphores).as_raw(),
                ))
            });
            vk::Result::SUCCESS
        }
        // SAFETY: only the three supplied mock entry points are called. All
        // handles below are identifiers used exclusively by those functions.
        unsafe {
            let device = ash::Device::load_with(
                |name| match name.to_bytes() {
                    b"vkGetFenceStatus" => status as *const c_void,
                    b"vkResetFences" => reset as *const c_void,
                    b"vkQueueSubmit" => submit as *const c_void,
                    _ => std::ptr::null(),
                },
                vk::Device::null(),
            );
            let frames: Vec<_> = (1..=FRAMES_IN_FLIGHT as u64)
                .map(|id| FrameResources {
                    command: vk::CommandBuffer::from_raw(10 + id),
                    acquired: vk::Semaphore::from_raw(20 + id),
                    fence: vk::Fence::from_raw(id),
                    ..Default::default()
                })
                .collect();
            STATE.with(|state| state.borrow_mut().signaled.fill(true));
            for slot in 0..FRAMES_IN_FLIGHT {
                assert_eq!(available_frame(&device, &frames, slot).unwrap(), Some(slot));
                // Merely polling (including a failed image acquisition) leaves
                // the fence signaled; reset occurs only when work is submitted.
                assert_eq!(available_frame(&device, &frames, slot).unwrap(), Some(slot));
                frames[slot]
                    .submit(&device, vk::Queue::null(), vk::Semaphore::from_raw(30))
                    .unwrap();
            }
            assert_eq!(available_frame(&device, &frames, 0).unwrap(), None);
            STATE.with(|state| {
                let state = state.borrow();
                assert_eq!(state.resets, [1, 2, 3]);
                assert_eq!(
                    state.submissions,
                    [(1, 11, 21, 30), (2, 12, 22, 30), (3, 13, 23, 30)]
                );
            });
            // A later slot can finish first. Skip busy slots even on wraparound.
            STATE.with(|state| state.borrow_mut().signaled[1] = true);
            assert_eq!(available_frame(&device, &frames, 2).unwrap(), Some(1));
            frames[1]
                .submit(&device, vk::Queue::null(), vk::Semaphore::from_raw(31))
                .unwrap();
            assert_eq!(available_frame(&device, &frames, 0).unwrap(), None);
            STATE.with(|state| {
                let state = state.borrow();
                assert_eq!(state.resets, [1, 2, 3, 2]);
                assert_eq!(state.submissions.last(), Some(&(2, 12, 22, 31)));
            });
            STATE.with(|state| state.borrow_mut().error = Some(vk::Result::ERROR_DEVICE_LOST));
            assert_eq!(
                available_frame(&device, &frames, 0),
                Err(vk::Result::ERROR_DEVICE_LOST)
            );
        }
    }

    #[test]
    fn surface_extensions_and_portability_follow_display_and_loader() {
        use raw_window_handle::{
            AppKitDisplayHandle, WaylandDisplayHandle, XcbDisplayHandle, XlibDisplayHandle,
        };
        let portability = vk::ExtensionProperties::default()
            .extension_name(ash::khr::portability_enumeration::NAME)
            .unwrap();
        let unrelated = vk::ExtensionProperties::default()
            .extension_name(ash::khr::surface::NAME)
            .unwrap();
        for (display, surface) in [
            (
                RawDisplayHandle::AppKit(AppKitDisplayHandle::new()),
                ash::ext::metal_surface::NAME,
            ),
            (
                RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
                ash::khr::xlib_surface::NAME,
            ),
            (
                RawDisplayHandle::Xcb(XcbDisplayHandle::new(None, 0)),
                ash::khr::xcb_surface::NAME,
            ),
            (
                // Extension selection only inspects the handle kind, never the pointer.
                RawDisplayHandle::Wayland(WaylandDisplayHandle::new(std::ptr::NonNull::dangling())),
                ash::khr::wayland_surface::NAME,
            ),
        ] {
            for available in [vec![], vec![unrelated], vec![unrelated, portability]] {
                let (extensions, flags) = instance_extensions(display, &available).unwrap();
                let names: Vec<_> = extensions
                    .iter()
                    // SAFETY: instance_extensions returns static Vulkan extension names.
                    .map(|&name| unsafe { std::ffi::CStr::from_ptr(name) })
                    .collect();
                let mut expected = vec![ash::khr::surface::NAME, surface];
                if available.len() == 2 {
                    expected.push(ash::khr::portability_enumeration::NAME);
                    assert_eq!(flags, vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR);
                } else {
                    assert!(flags.is_empty());
                }
                assert_eq!(names, expected);
            }
        }
    }

    #[test]
    fn window_focus_and_close_events_release_input_without_a_gpu() {
        let source = Source::default();
        let mut keyboard = Keyboard::new(source.clone());
        keyboard.key(Key::X, true);
        keyboard.key(Key::P, true);
        keyboard_event(&mut keyboard, &WindowEvent::Focused(false));
        assert_eq!(
            source.snapshot(),
            State {
                attached: true,
                buttons: 0
            }
        );
        keyboard_event(&mut keyboard, &WindowEvent::Focused(true));
        assert_eq!(source.snapshot().buttons, 0);
        keyboard.key(Key::X, true);
        keyboard_event(&mut keyboard, &WindowEvent::CloseRequested);
        assert_eq!(source.snapshot(), State::default());
    }
}
