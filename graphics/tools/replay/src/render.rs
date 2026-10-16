//! `opgpu-replay render <dump> <out.png>`: the same replay as `exec`, with unemups4's Vulkan backend
//! (ps4-gpu `AshBackend` through `GpuManager`) as the present sink, on MoltenVK on macOS. The backend
//! only exists inside its winit display loop (S11 finding: no headless mode), so a window opens; the
//! presented image is read back to PNG by the backend's own `UNEMUPS4_DUMP_PNG` path.
//! OpenProspero's own code; ps4-gpu is reached by path (GPL-3.0-only until relicensed).

use crate::guest::GuestSpace;
use ps4_core::memory::{MemoryProtection, VirtualMemoryManager};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

/// The backend's view of process memory: the replay's identity-mapped regions, read-only for
/// layout changes (mapping is the kernel's job, i.e. the dump's MAP messages).
struct ReplayVmm(Arc<GuestSpace>);

impl VirtualMemoryManager for ReplayVmm {
    fn map(&mut self, _a: u64, _s: usize, _p: MemoryProtection, _n: Option<&str>) -> Result<u64, &'static str> {
        Err("replay: mappings come from the dump")
    }
    fn unmap(&mut self, _a: u64, _s: usize) -> Result<(), &'static str> {
        Err("replay: mappings come from the dump")
    }
    fn protect(&mut self, _a: u64, _s: usize, _p: MemoryProtection) -> Result<(), &'static str> {
        Ok(())
    }
    unsafe fn get_host_ptr(&self, addr: u64) -> Option<*mut u8> {
        self.0.contains(addr, 1).then_some(addr as *mut u8)
    }
    fn find_free_region(&mut self, _size: usize) -> u64 {
        0
    }
    fn is_memory_free(&self, addr: u64, size: usize) -> bool {
        !self.0.contains(addr, size)
    }
    fn read_bytes_ranged(&self, addr: u64, size: usize) -> Result<Vec<u8>, &'static str> {
        if !self.0.contains(addr, size) {
            return Err("unmapped");
        }
        Ok(unsafe { std::slice::from_raw_parts(addr as *const u8, size) }.to_vec())
    }
    fn write_bytes_ranged(&self, addr: u64, data: &[u8]) -> Result<(), &'static str> {
        self.0.write_raw(addr, data)
    }
}

pub fn render(dump: PathBuf, png: PathBuf) -> ! {
    // SAFETY: set before any other thread exists; read by the backend at construction.
    unsafe { std::env::set_var("UNEMUPS4_DUMP_PNG", &png) };
    let space = Arc::new(GuestSpace::default());
    let (mgr, rx) = ps4_gpu::GpuManager::new();
    let mgr = Arc::new(mgr);
    let worker_mgr = mgr.clone();
    let worker_space = space.clone();
    std::thread::spawn(move || {
        // Give the display loop time to create the window, device and swapchain.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        ps4_core::gpu::register_display_buffers(worker_mgr.display_buffer_source());
        let res = crate::run_exec::exec_full(&dump, &*worker_mgr, Some(&*worker_mgr), worker_space);
        match res {
            Ok(n) => eprintln!("render: {n} submit(s) presented; PNG at {}", png.display()),
            Err(e) => eprintln!("render: {e}"),
        }
        // The flip's redraw is delivered by the window system; flip the same buffer again (each
        // call waits for its vsync) so the drawn image is presented, and dumped, after the draw.
        for _ in 0..2 {
            ps4_core::gpu::PresentSink::submit_and_flip(&*worker_mgr, 0, 0);
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::process::exit(if res_ok(&png) { 0 } else { 1 });
    });
    let vmm: Arc<RwLock<Box<dyn VirtualMemoryManager>>> = Arc::new(RwLock::new(Box::new(ReplayVmm(space))));
    ps4_gpu::run_display_loop(rx, vmm, ps4_core::pad::InputManager::new());
    std::process::exit(1)
}

fn res_ok(png: &std::path::Path) -> bool {
    png.exists() || png.is_dir()
}
