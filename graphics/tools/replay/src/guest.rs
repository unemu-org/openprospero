//! The runtime's view of process memory for a replay: every MAP of the dump is placed at its own
//! VA in this process (unemups4's executor reads process memory at the process's addresses —
//! "identity" — see docs/research/s11-*.md), filled from the dump's page images, and served to
//! the runtime through unemups4's `BoundedRead`/`WriteGuest` seams. OpenProspero's own code.

use ps4_core::bounded_read::BoundedRead;
use ps4_core::write_guest::WriteGuest;
use std::sync::{Arc, RwLock};

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub va: u64,
    pub size: u64,
}

#[derive(Default)]
pub struct GuestSpace {
    regions: RwLock<Vec<Region>>,
}

impl GuestSpace {
    /// Map `[va, va+size)` at exactly `va` (anonymous RW), or fail if the host has something there.
    pub fn map(&self, va: u64, size: u64) -> Result<(), String> {
        // macOS ignores a non-fixed hint, so prove every host page of the range is unmapped
        // (msync fails with ENOMEM there) before MAP_FIXED, which would otherwise clobber.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
        let mut a = va & !(page - 1);
        while a < va + size {
            let rc = unsafe { libc::msync(a as *mut libc::c_void, page as usize, libc::MS_ASYNC) };
            if rc == 0 {
                return Err(format!("{a:#x} is already mapped in this process; identity mapping impossible"));
            }
            a += page;
        }
        // SAFETY: the whole range was just shown to be unmapped.
        let p = unsafe {
            libc::mmap(va as *mut libc::c_void, size as usize, libc::PROT_READ | libc::PROT_WRITE,
                       libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_FIXED, -1, 0)
        };
        if p == libc::MAP_FAILED || p as u64 != va {
            return Err(format!("mmap {va:#x}+{size:#x} failed"));
        }
        self.regions.write().unwrap().push(Region { va, size });
        Ok(())
    }

    pub fn unmap(&self, va: u64, size: u64) {
        let mut r = self.regions.write().unwrap();
        if let Some(i) = r.iter().position(|x| x.va == va && x.size == size) {
            r.remove(i);
            unsafe { libc::munmap(va as *mut libc::c_void, size as usize) };
        }
    }

    pub fn contains(&self, va: u64, len: usize) -> bool {
        self.regions.read().unwrap().iter().any(|r| va >= r.va && va.saturating_add(len as u64) <= r.va + r.size)
    }

    /// Fill guest memory (the dump's page images).
    pub fn write_raw(&self, va: u64, data: &[u8]) -> Result<(), &'static str> {
        if !self.contains(va, data.len()) {
            return Err("write outside the mapped regions");
        }
        // SAFETY: the range is inside a region this process mapped at that address.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), va as *mut u8, data.len()) };
        Ok(())
    }
}

pub struct Seam(pub Arc<GuestSpace>);

impl BoundedRead for Seam {
    fn read_ranged(&self, addr: u64, size: usize) -> Result<Vec<u8>, &'static str> {
        if !self.0.contains(addr, size) {
            return Err("read outside the mapped regions");
        }
        // SAFETY: inside a region mapped at its own address.
        Ok(unsafe { std::slice::from_raw_parts(addr as *const u8, size) }.to_vec())
    }
}

impl WriteGuest for Seam {
    fn write_bytes(&self, addr: u64, data: &[u8]) -> Result<(), &'static str> {
        self.0.write_raw(addr, data)
    }
}
