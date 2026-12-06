// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Idle command objects only. Each checkout owns one pool and its sole primary
//! buffer. The existing completion/recovery owners decide when it can return.
use ash::vk;
use std::{
    sync::{Arc, Mutex},
    thread::ThreadId,
    time::Instant,
};

// Bound each resource list both per recording thread/family and per device;
// dead threads cannot grow retention past the device cap. Live checkouts are
// never evicted. Overflow is destroyed at its ordinary safe release boundary.
const PER_KEY: usize = 16;
const TOTAL: usize = 128;

macro_rules! stats {
    ($($field:ident),* $(,)?) => {
        /// Cumulative lane-local lifecycle counters. Nanosecond timings overlap
        /// enclosing preparation/record clocks; never add them to those clocks.
        /// Creation/allocation/reset counts include failed API attempts; reuse
        /// and return counts describe successful checkouts and idle insertion.
        #[derive(Clone, Copy, Default, Debug)]
        pub struct CommandLifecycleStats { $(pub $field: u64,)* }
        impl CommandLifecycleStats {
            pub fn fields_since(self, old: Self) -> String {
                [$(format!("cmd_{}={}", stringify!($field), self.$field.saturating_sub(old.$field)),)*].join(" ")
            }
        }
    }
}
stats!(
    acquire_ns,
    release_ns,
    pools_created,
    buffers_allocated,
    commands_reused,
    commands_returned,
    pools_reset,
    pools_destroyed,
    pool_create_ns,
    buffer_allocate_ns,
    pool_reset_ns,
    pool_destroy_ns,
    begin_ns,
    fences_created,
    fences_reused,
    fences_returned,
    fences_reset,
    fences_destroyed,
    fence_create_ns,
    fence_reset_ns,
    fence_destroy_ns
);
type Profile = Arc<Mutex<CommandLifecycleStats>>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    family: u32,
    thread: ThreadId,
}
impl Key {
    fn current(family: u32) -> Self {
        Self {
            family,
            thread: std::thread::current().id(),
        }
    }
}
struct Idle<T> {
    entries: Vec<(Key, T)>,
}
impl<T> Default for Idle<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}
impl<T> Idle<T> {
    fn take(&mut self, key: Key) -> Option<T> {
        let i = self.entries.iter().rposition(|(k, _)| *k == key)?;
        Some(self.entries.swap_remove(i).1)
    }
    fn put(&mut self, key: Key, value: T) -> Option<T> {
        if self.entries.len() >= TOTAL
            || self.entries.iter().filter(|(k, _)| *k == key).count() >= PER_KEY
        {
            Some(value)
        } else {
            self.entries.push((key, value));
            None
        }
    }
}
#[derive(Clone, Copy)]
struct Bundle {
    pool: vk::CommandPool,
    command: vk::CommandBuffer,
}
#[derive(Default)]
pub(super) struct Cache {
    commands: Idle<Bundle>,
    fences: Idle<vk::Fence>,
    disabled: bool,
}
pub(super) type Shared = Arc<Mutex<Cache>>;
// Keep identical lifecycle instrumentation in both A/B arms. Read once per
// device; this is a generic mechanism control, never a guest/title policy.
pub(super) fn new() -> Shared {
    Arc::new(Mutex::new(Cache {
        disabled: std::env::var("OPGPU_COMMAND_REUSE").as_deref() == Ok("0"),
        ..Cache::default()
    }))
}

// The device owner drains idle objects before vkDestroyDevice. Checked-out
// leases remain private and cannot be taken by another recording or thread.
impl Cache {
    pub(super) unsafe fn destroy(&mut self, device: &ash::Device) {
        for (_, bundle) in self.commands.entries.drain(..) {
            device.destroy_command_pool(bundle.pool, None);
        }
        for (_, fence) in self.fences.entries.drain(..) {
            device.destroy_fence(fence, None);
        }
    }
}
struct Owner {
    device: ash::Device,
    cache: Shared,
    profile: Profile,
    key: Key,
}
impl Owner {
    fn new(gpu: &super::Vk) -> Self {
        Self {
            device: gpu.device.clone(),
            cache: gpu.command_cache.clone(),
            profile: gpu.lane.command_profile.clone(),
            key: Key::current(gpu.family),
        }
    }
    fn timed<T>(
        &self,
        update: impl FnOnce(&mut CommandLifecycleStats, u64),
        call: impl FnOnce() -> T,
    ) -> T {
        let started = Instant::now();
        let value = call();
        let ns = started.elapsed().as_nanos() as u64;
        update(&mut self.profile.lock().unwrap(), ns);
        value
    }
    unsafe fn destroy_pool(&self, pool: vk::CommandPool) {
        self.timed(
            |s, ns| {
                s.pools_destroyed += 1;
                s.pool_destroy_ns += ns;
            },
            || self.device.destroy_command_pool(pool, None),
        );
    }
    unsafe fn destroy_fence(&self, fence: vk::Fence) {
        self.timed(
            |s, ns| {
                s.fences_destroyed += 1;
                s.fence_destroy_ns += ns;
            },
            || self.device.destroy_fence(fence, None),
        );
    }
}
pub(super) struct Commands {
    owner: Owner,
    bundle: Bundle,
}
impl Commands {
    pub(super) fn acquire(
        gpu: &super::Vk,
        pool_error: &str,
        buffer_error: &str,
    ) -> Result<Self, String> {
        let owner = Owner::new(gpu);
        let started = Instant::now();
        let result = (|| unsafe {
            let cached = owner.cache.lock().unwrap().commands.take(owner.key);
            let bundle = if let Some(bundle) = cached {
                // No other buffer exists in this pool. It is absent from idle
                // until all submission and recovery owners have released it.
                // Keep the allocated primary and reset without RELEASE_RESOURCES:
                // RADV retains its current upload BO/mapping and rewinds its
                // offset, avoiding fresh BO allocation on each warm recording.
                let result = owner.timed(
                    |s, ns| {
                        s.pools_reset += 1;
                        s.pool_reset_ns += ns;
                    },
                    || {
                        owner
                            .device
                            .reset_command_pool(bundle.pool, vk::CommandPoolResetFlags::empty())
                    },
                );
                if let Err(e) = result {
                    owner.destroy_pool(bundle.pool);
                    return Err(super::err(&format!("{pool_error} reset"))(e));
                }
                owner.profile.lock().unwrap().commands_reused += 1;
                bundle
            } else {
                let pool = owner
                    .timed(
                        |s, ns| {
                            s.pools_created += 1;
                            s.pool_create_ns += ns;
                        },
                        || {
                            owner.device.create_command_pool(
                                &vk::CommandPoolCreateInfo::default()
                                    .queue_family_index(owner.key.family),
                                None,
                            )
                        },
                    )
                    .map_err(super::err(pool_error))?;
                let allocated = owner.timed(
                    |s, ns| {
                        s.buffers_allocated += 1;
                        s.buffer_allocate_ns += ns;
                    },
                    || {
                        owner.device.allocate_command_buffers(
                            &vk::CommandBufferAllocateInfo::default()
                                .command_pool(pool)
                                .level(vk::CommandBufferLevel::PRIMARY)
                                .command_buffer_count(1),
                        )
                    },
                );
                match allocated {
                    Ok(buffers) => Bundle {
                        pool,
                        command: buffers[0],
                    },
                    Err(e) => {
                        owner.destroy_pool(pool);
                        return Err(super::err(buffer_error)(e));
                    }
                }
            };
            Ok(bundle)
        })();
        owner.profile.lock().unwrap().acquire_ns += started.elapsed().as_nanos() as u64;
        result.map(|bundle| Self { owner, bundle })
    }
    pub(super) fn begin(
        &self,
        flags: vk::CommandBufferUsageFlags,
        what: &str,
    ) -> Result<vk::CommandBuffer, String> {
        self.owner
            .timed(
                |s, ns| s.begin_ns += ns,
                || unsafe {
                    self.owner.device.begin_command_buffer(
                        self.bundle.command,
                        &vk::CommandBufferBeginInfo::default().flags(flags),
                    )
                },
            )
            .map_err(super::err(what))?;
        Ok(self.bundle.command)
    }
}
impl Drop for Commands {
    fn drop(&mut self) {
        let started = Instant::now();
        let rejected = {
            let mut cache = self.owner.cache.lock().unwrap();
            if cache.disabled {
                Some(self.bundle)
            } else {
                cache.commands.put(self.owner.key, self.bundle)
            }
        };
        if rejected.is_none() {
            self.owner.profile.lock().unwrap().commands_returned += 1;
        }
        if let Some(bundle) = rejected {
            unsafe { self.owner.destroy_pool(bundle.pool) };
        }
        self.owner.profile.lock().unwrap().release_ns += started.elapsed().as_nanos() as u64;
    }
}
pub(super) struct Fence {
    owner: Owner,
    pub(super) handle: vk::Fence,
    completed: bool,
}
impl Fence {
    pub(super) fn acquire(gpu: &super::Vk, what: &str) -> Result<Self, String> {
        let owner = Owner::new(gpu);
        let started = Instant::now();
        let result = (|| unsafe {
            let cached = owner.cache.lock().unwrap().fences.take(owner.key);
            if let Some(fence) = cached {
                // Only signalled fences enter idle. Reset only after checkout,
                // when no previous submission or observer can use the handle.
                let result = owner.timed(
                    |s, ns| {
                        s.fences_reset += 1;
                        s.fence_reset_ns += ns;
                    },
                    || owner.device.reset_fences(&[fence]),
                );
                if let Err(e) = result {
                    owner.destroy_fence(fence);
                    return Err(super::err(&format!("{what} reset"))(e));
                }
                owner.profile.lock().unwrap().fences_reused += 1;
                Ok(fence)
            } else {
                owner
                    .timed(
                        |s, ns| {
                            s.fences_created += 1;
                            s.fence_create_ns += ns;
                        },
                        || {
                            owner
                                .device
                                .create_fence(&vk::FenceCreateInfo::default(), None)
                        },
                    )
                    .map_err(super::err(what))
            }
        })();
        owner.profile.lock().unwrap().acquire_ns += started.elapsed().as_nanos() as u64;
        result.map(|handle| Self {
            owner,
            handle,
            completed: false,
        })
    }
    // Called only after wait_for_fences or get_fence_status confirmed success.
    pub(super) fn completed(&mut self) {
        self.completed = true;
    }
}
impl Drop for Fence {
    fn drop(&mut self) {
        let started = Instant::now();
        // Objects' in-flight guard has already passed. Only observed success
        // marks a fence completed; an unsubmitted checkout is destroyed.
        let rejected = {
            let mut cache = self.owner.cache.lock().unwrap();
            if cache.disabled || !self.completed {
                Some(self.handle)
            } else {
                cache.fences.put(self.owner.key, self.handle)
            }
        };
        if rejected.is_none() {
            self.owner.profile.lock().unwrap().fences_returned += 1;
        }
        if let Some(fence) = rejected {
            unsafe { self.owner.destroy_fence(fence) };
        }
        self.owner.profile.lock().unwrap().release_ns += started.elapsed().as_nanos() as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;
    use std::{cell::RefCell, collections::HashMap, mem::ManuallyDrop};

    #[derive(Default)]
    struct Driver {
        next: u64,
        signalled: HashMap<u64, bool>,
        pools_destroyed: Vec<u64>,
        fences_destroyed: Vec<u64>,
        pool_resets: Vec<(u64, vk::CommandPoolResetFlags)>,
        fence_resets: Vec<u64>,
        fail_allocate: bool,
        fail_reset_pool: bool,
        fail_reset_fence: bool,
        fail_begin: bool,
    }
    thread_local! { static DRIVER: RefCell<Driver> = RefCell::default(); }
    fn driver<T>(f: impl FnOnce(&mut Driver) -> T) -> T {
        DRIVER.with(|d| f(&mut d.borrow_mut()))
    }
    fn handle() -> u64 {
        driver(|d| {
            d.next += 1;
            d.next
        })
    }
    unsafe extern "system" fn create_pool(
        _: vk::Device,
        _: *const vk::CommandPoolCreateInfo<'_>,
        _: *const vk::AllocationCallbacks<'_>,
        pool: *mut vk::CommandPool,
    ) -> vk::Result {
        *pool = vk::CommandPool::from_raw(handle());
        vk::Result::SUCCESS
    }
    unsafe extern "system" fn allocate(
        _: vk::Device,
        _: *const vk::CommandBufferAllocateInfo<'_>,
        buffer: *mut vk::CommandBuffer,
    ) -> vk::Result {
        if driver(|d| d.fail_allocate) {
            return vk::Result::ERROR_OUT_OF_HOST_MEMORY;
        }
        *buffer = vk::CommandBuffer::from_raw(handle());
        vk::Result::SUCCESS
    }
    unsafe extern "system" fn reset_pool(
        _: vk::Device,
        pool: vk::CommandPool,
        flags: vk::CommandPoolResetFlags,
    ) -> vk::Result {
        driver(|d| {
            d.pool_resets.push((pool.as_raw(), flags));
            if d.fail_reset_pool {
                vk::Result::ERROR_OUT_OF_HOST_MEMORY
            } else {
                vk::Result::SUCCESS
            }
        })
    }
    unsafe extern "system" fn destroy_pool(
        _: vk::Device,
        pool: vk::CommandPool,
        _: *const vk::AllocationCallbacks<'_>,
    ) {
        driver(|d| d.pools_destroyed.push(pool.as_raw()));
    }
    unsafe extern "system" fn begin(
        _: vk::CommandBuffer,
        _: *const vk::CommandBufferBeginInfo<'_>,
    ) -> vk::Result {
        if driver(|d| d.fail_begin) {
            vk::Result::ERROR_OUT_OF_HOST_MEMORY
        } else {
            vk::Result::SUCCESS
        }
    }
    unsafe extern "system" fn end(_: vk::CommandBuffer) -> vk::Result {
        vk::Result::SUCCESS
    }
    unsafe extern "system" fn create_fence(
        _: vk::Device,
        _: *const vk::FenceCreateInfo<'_>,
        _: *const vk::AllocationCallbacks<'_>,
        fence: *mut vk::Fence,
    ) -> vk::Result {
        let id = handle();
        driver(|d| {
            d.signalled.insert(id, false);
        });
        *fence = vk::Fence::from_raw(id);
        vk::Result::SUCCESS
    }
    unsafe extern "system" fn fence_status(_: vk::Device, fence: vk::Fence) -> vk::Result {
        if driver(|d| d.signalled[&fence.as_raw()]) {
            vk::Result::SUCCESS
        } else {
            vk::Result::NOT_READY
        }
    }
    unsafe extern "system" fn reset_fence(
        _: vk::Device,
        _: u32,
        fences: *const vk::Fence,
    ) -> vk::Result {
        driver(|d| {
            let id = (*fences).as_raw();
            d.fence_resets.push(id);
            if d.fail_reset_fence {
                return vk::Result::ERROR_OUT_OF_HOST_MEMORY;
            }
            // Record an invalid reset as a driver error, rather than panicking
            // across an extern boundary.
            if !d.signalled[&id] {
                return vk::Result::ERROR_UNKNOWN;
            }
            d.signalled.insert(id, false);
            vk::Result::SUCCESS
        })
    }
    unsafe extern "system" fn destroy_fence(
        _: vk::Device,
        fence: vk::Fence,
        _: *const vk::AllocationCallbacks<'_>,
    ) {
        driver(|d| d.fences_destroyed.push(fence.as_raw()));
    }
    unsafe extern "system" fn noop_destroy<T>(
        _: vk::Device,
        _: T,
        _: *const vk::AllocationCallbacks<'_>,
    ) {
    }
    fn gpu() -> ManuallyDrop<super::super::Vk> {
        driver(|d| *d = Driver::default());
        let mut gpu = super::super::tests::teardown_test_device();
        let device = unsafe {
            ash::Device::load_with(
                |name| {
                    (match name.to_bytes() {
                        b"vkCreateCommandPool" => create_pool as *const (),
                        b"vkAllocateCommandBuffers" => allocate as *const (),
                        b"vkResetCommandPool" => reset_pool as *const (),
                        b"vkDestroyCommandPool" => destroy_pool as *const (),
                        b"vkBeginCommandBuffer" => begin as *const (),
                        b"vkEndCommandBuffer" => end as *const (),
                        b"vkCreateFence" => create_fence as *const (),
                        b"vkGetFenceStatus" => fence_status as *const (),
                        b"vkResetFences" => reset_fence as *const (),
                        b"vkDestroyFence" => destroy_fence as *const (),
                        b"vkDestroyFramebuffer" => noop_destroy::<vk::Framebuffer> as *const (),
                        b"vkDestroyRenderPass" => noop_destroy::<vk::RenderPass> as *const (),
                        b"vkDestroyImageView" => noop_destroy::<vk::ImageView> as *const (),
                        b"vkDestroyImage" => noop_destroy::<vk::Image> as *const (),
                        b"vkFreeMemory" => noop_destroy::<vk::DeviceMemory> as *const (),
                        _ => std::ptr::null(),
                    }) as *const std::ffi::c_void
                },
                vk::Device::null(),
            )
        };
        let shared = Arc::get_mut(&mut gpu.shared).unwrap();
        shared.device = device;
        shared.command_cache = Arc::new(Mutex::new(Cache::default()));
        ManuallyDrop::new(gpu)
    }
    fn commands(gpu: &super::super::Vk) -> Commands {
        Commands::acquire(gpu, "transfer pool", "transfer command").unwrap()
    }
    fn fence(gpu: &super::super::Vk) -> Fence {
        Fence::acquire(gpu, "transfer fence").unwrap()
    }
    fn signal(fence: vk::Fence) {
        driver(|d| {
            d.signalled.insert(fence.as_raw(), true);
        });
    }
    fn clear(gpu: &super::super::Vk) {
        unsafe { gpu.command_cache.lock().unwrap().destroy(&gpu.device) };
    }

    #[test]
    fn command_checkouts_are_exclusive_and_reset_only_after_release() {
        let gpu = gpu();
        let a = commands(&gpu);
        let first = a.bundle;
        a.begin(vk::CommandBufferUsageFlags::empty(), "begin transfer")
            .unwrap();
        let b = commands(&gpu);
        assert_ne!(first.pool, b.bundle.pool);
        assert!(driver(|d| d.pool_resets.is_empty()));
        // Completion alone does not release a recording retained for recovery.
        let mut submit = super::super::Objects::new(&gpu);
        submit.acquire_fence(&gpu, "transfer fence").unwrap();
        submit.in_flight = true;
        signal(submit.fence);
        submit.completed();
        drop(submit);
        let c = commands(&gpu);
        assert_ne!(first.pool, c.bundle.pool);
        drop(a); // Final recording/recovery owner releases here.
        let reused = commands(&gpu);
        assert_eq!(first.pool, reused.bundle.pool);
        assert_eq!(first.command, reused.bundle.command);
        assert_eq!(
            driver(|d| d.pool_resets.clone()),
            vec![(first.pool.as_raw(), vk::CommandPoolResetFlags::empty())]
        );
        let stats = gpu.phase_stats().command_lifecycle;
        assert_eq!(stats.commands_reused, 1);
        assert_eq!(stats.pools_created, 3);
        assert_eq!(stats.buffers_allocated, 3);
        drop((b, c, reused));
        clear(&gpu);
        assert_eq!(driver(|d| d.pools_destroyed.len()), 3);
    }
    #[test]
    fn fences_require_signal_then_exclusive_reset_and_unsubmitted_are_destroyed() {
        let gpu = gpu();
        let mut pending = fence(&gpu);
        let original = pending.handle;
        let other = fence(&gpu);
        assert_ne!(other.handle, original);
        assert!(driver(|d| d.fence_resets.is_empty()));
        signal(original);
        pending.completed();
        // Still checked out: even a signalled fence is unavailable to peers.
        let third = fence(&gpu);
        assert_ne!(third.handle, original);
        drop(pending);
        let reused = fence(&gpu);
        assert_eq!(reused.handle, original);
        assert_eq!(driver(|d| d.fence_resets.clone()), vec![original.as_raw()]);
        assert!(!driver(|d| d.signalled[&original.as_raw()]));
        drop((other, third, reused)); // Unsubmitted/unsignalled; none go idle.
        assert!(gpu.command_cache.lock().unwrap().fences.entries.is_empty());
        assert_eq!(gpu.phase_stats().command_lifecycle.fences_destroyed, 3);
    }
    #[test]
    fn bounded_lists_isolate_family_and_thread_and_cap_total_retention() {
        let key = Key::current(1);
        let other_thread = std::thread::spawn(|| Key::current(1)).join().unwrap();
        let mut idle = Idle::default();
        for i in 0..PER_KEY {
            assert!(idle.put(key, i).is_none());
        }
        assert_eq!(idle.put(key, 99), Some(99));
        assert!(idle.take(Key::current(2)).is_none());
        assert!(idle.take(other_thread).is_none());
        for family in 2..=(TOTAL - PER_KEY + 1) as u32 {
            assert!(idle.put(Key::current(family), 0).is_none());
        }
        assert_eq!(idle.entries.len(), TOTAL);
        assert_eq!(idle.put(Key::current(999), 1), Some(1));
    }
    #[test]
    fn allocation_and_reset_errors_destroy_handles_and_preserve_fault_prefixes() {
        let gpu = gpu();
        driver(|d| d.fail_allocate = true);
        let error = Commands::acquire(&gpu, "command pool", "command buffer")
            .err()
            .unwrap();
        assert!(error.starts_with("command buffer:"));
        assert_eq!(driver(|d| d.pools_destroyed.len()), 1);
        driver(|d| d.fail_allocate = false);
        let a = commands(&gpu);
        drop(a);
        driver(|d| d.fail_reset_pool = true);
        assert!(Commands::acquire(&gpu, "transfer pool", "transfer command")
            .err()
            .unwrap()
            .starts_with("transfer pool reset:"));
        assert!(gpu
            .command_cache
            .lock()
            .unwrap()
            .commands
            .entries
            .is_empty());
        assert_eq!(driver(|d| d.pools_destroyed.len()), 2);
        let mut a = fence(&gpu);
        signal(a.handle);
        a.completed();
        drop(a);
        driver(|d| d.fail_reset_fence = true);
        assert!(Fence::acquire(&gpu, "draw fence")
            .err()
            .unwrap()
            .starts_with("draw fence reset:"));
        assert!(gpu.command_cache.lock().unwrap().fences.entries.is_empty());
        assert_eq!(driver(|d| d.fences_destroyed.len()), 1);
    }
    #[test]
    fn failed_begin_returns_owned_pool_for_reset_and_disabled_mode_destroys() {
        let gpu = gpu();
        driver(|d| d.fail_begin = true);
        assert!(gpu
            .record_commands(|_, _| unreachable!())
            .err()
            .unwrap()
            .starts_with("begin transfer:"));
        driver(|d| d.fail_begin = false);
        let (objects, _) = gpu.record_commands(|_, _| {}).unwrap();
        assert_eq!(gpu.phase_stats().command_lifecycle.pools_reset, 1);
        gpu.command_cache.lock().unwrap().disabled = true;
        drop(objects);
        let mut a = fence(&gpu);
        signal(a.handle);
        a.completed();
        drop(a);
        assert!(gpu
            .command_cache
            .lock()
            .unwrap()
            .commands
            .entries
            .is_empty());
        assert!(gpu.command_cache.lock().unwrap().fences.entries.is_empty());
        assert_eq!(gpu.phase_stats().command_lifecycle.pools_destroyed, 1);
        assert_eq!(gpu.phase_stats().command_lifecycle.fences_destroyed, 1);
        let fields = gpu
            .phase_stats()
            .command_lifecycle
            .fields_since(CommandLifecycleStats::default());
        assert!(fields.contains("cmd_pools_created=1"));
        assert!(fields.contains("cmd_fences_reset=0"));
        assert!(fields.contains("cmd_acquire_ns="));
    }
}
