//! Guest RAM as the vhost-user front end shares it: the regions of VHOST_USER_SET_MEM_TABLE,
//! each an fd mmap'ed MAP_SHARED into this process. Two address spaces are translated:
//! guest-physical (descriptor addresses) and the front end's own virtual addresses (ring
//! addresses in SET_VRING_ADDR). opgpu's MAP table (graphics/protocol/SPEC.md) sits on top:
//! process VA → guest-physical comes from the kernel, guest-physical → host pointer from here.

use std::os::fd::RawFd;

#[derive(Debug)]
pub struct Region {
    pub gpa: u64,
    pub size: u64,
    pub uaddr: u64,
    pub host: *mut u8,
    map_len: usize,
    map_base: *mut libc::c_void,
}

unsafe impl Send for Region {}
unsafe impl Sync for Region {}

impl Drop for Region {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.map_base, self.map_len) };
    }
}

#[derive(Default)]
pub struct GuestRam {
    pub regions: Vec<Region>,
}

impl GuestRam {
    pub fn add(&mut self, fd: RawFd, gpa: u64, size: u64, uaddr: u64, mmap_offset: u64) -> Result<(), String> {
        let len = (size + mmap_offset) as usize;
        // SAFETY: mapping a region the front end handed us; checked below.
        let p = unsafe {
            libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0)
        };
        unsafe { libc::close(fd) };
        if p == libc::MAP_FAILED {
            return Err(format!("mmap region gpa {gpa:#x} size {size:#x}: {}", std::io::Error::last_os_error()));
        }
        self.regions.push(Region {
            gpa,
            size,
            uaddr,
            host: unsafe { (p as *mut u8).add(mmap_offset as usize) },
            map_len: len,
            map_base: p,
        });
        Ok(())
    }

    /// Host pointer for `[gpa, gpa+len)` if it lies in one region.
    pub fn gpa(&self, gpa: u64, len: u64) -> Option<*mut u8> {
        self.regions.iter().find(|r| gpa >= r.gpa && gpa + len <= r.gpa + r.size)
            .map(|r| unsafe { r.host.add((gpa - r.gpa) as usize) })
    }

    /// Host pointer for a front-end virtual address (ring addresses).
    pub fn uva(&self, uva: u64, len: u64) -> Option<*mut u8> {
        self.regions.iter().find(|r| uva >= r.uaddr && uva + len <= r.uaddr + r.size)
            .map(|r| unsafe { r.host.add((uva - r.uaddr) as usize) })
    }

    pub fn total(&self) -> u64 {
        self.regions.iter().map(|r| r.size).sum()
    }
}
