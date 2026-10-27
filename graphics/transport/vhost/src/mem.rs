//! Guest RAM as the vhost-user front end shares it: the regions of VHOST_USER_SET_MEM_TABLE,
//! each an fd mmap'ed MAP_SHARED into this process. Two address spaces are translated:
//! guest-physical (descriptor addresses) and the front end's own virtual addresses (ring
//! addresses in SET_VRING_ADDR). opgpu's MAP table (graphics/protocol/SPEC.md) sits on top:
//! process VA → guest-physical comes from the kernel, guest-physical → host pointer from here.

use std::os::fd::RawFd;
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering},
    Arc,
};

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
        if self.map_len != 0 {
            // SAFETY: map_base/map_len are the mapping GuestRam::add created and nothing else
            // unmaps it.
            unsafe { libc::munmap(self.map_base, self.map_len) };
        }
    }
}

#[derive(Default, Clone)]
pub struct GuestRam {
    // A read-only scanout job may outlive the borrowed transport callback.
    // Clones retain the mmap, never a pointer into a replaced memory table.
    pub regions: Vec<Arc<Region>>,
}

impl GuestRam {
    /// Revalidate the logical GPA aperture on every access, including adjacent
    /// SET_MEM_TABLE regions. No caller can keep an fd index or transient pointer.
    fn spans(&self, gpa: u64, len: usize) -> Result<Vec<(*mut u8, usize)>, String> {
        let end = gpa.checked_add(len as u64).ok_or("GPA overflow")?;
        let mut at = gpa;
        let mut out = Vec::new();
        while at < end {
            let r = self
                .regions
                .iter()
                .find(|r| r.gpa <= at && at < r.gpa + r.size)
                .ok_or("GPA hole")?;
            let n = (end.min(r.gpa + r.size) - at) as usize;
            out.push((unsafe { r.host.add((at - r.gpa) as usize) }, n));
            at += n as u64;
        }
        Ok(out)
    }
    pub fn check(&self, gpa: u64, len: usize) -> Result<(), String> {
        self.spans(gpa, len).map(|_| ())
    }
    pub fn read(&self, gpa: u64, out: &mut [u8]) -> Result<(), String> {
        let mut at = 0;
        for (p, n) in self.spans(gpa, out.len())? {
            for i in 0..n {
                out[at + i] = unsafe { std::ptr::read_volatile(p.add(i)) };
            }
            at += n;
        }
        Ok(())
    }
    pub fn write(&self, gpa: u64, data: &[u8]) -> Result<(), String> {
        let mut at = 0;
        for (p, n) in self.spans(gpa, data.len())? {
            for i in 0..n {
                unsafe {
                    std::ptr::write_volatile(p.add(i), data[at + i]);
                }
            }
            at += n;
        }
        Ok(())
    }
    /// Publish an aligned completion scalar as a single release store. In
    /// particular, never expose its low byte and then overwrite recycled IB bytes
    /// with the high half. The memory table is retained for this entire access.
    pub fn write_release(&self, gpa: u64, data: &[u8]) -> Result<(), String> {
        if !matches!(data.len(), 4 | 8) || gpa & (data.len() as u64 - 1) != 0 {
            return Err("unaligned or non-scalar completion store".into());
        }
        let spans = self.spans(gpa, data.len())?;
        let p = spans[0].0;
        let mut at = 0;
        for &(q, n) in &spans {
            if q != p.wrapping_add(at) {
                return Err("completion scalar crosses discontiguous host mappings".into());
            }
            at += n;
        }
        if p as usize & (data.len() - 1) != 0 {
            return Err("completion scalar has an unaligned host mapping".into());
        }
        // SAFETY: spans validated every byte of this live writable mapping and
        // native scalar alignment. The guest accesses fence scalars atomically;
        // all runtime accesses are serialized on the queue worker. from_ne_bytes
        // preserves the little-endian wire bytes even on a big-endian host.
        unsafe {
            match data.len() {
                4 => AtomicU32::from_ptr(p.cast()).store(
                    u32::from_ne_bytes(data.try_into().unwrap()),
                    Ordering::Release,
                ),
                8 => AtomicU64::from_ptr(p.cast()).store(
                    u64::from_ne_bytes(data.try_into().unwrap()),
                    Ordering::Release,
                ),
                _ => unreachable!(),
            }
        }
        Ok(())
    }
    pub fn add(
        &mut self,
        fd: RawFd,
        gpa: u64,
        size: u64,
        uaddr: u64,
        mmap_offset: u64,
    ) -> Result<(), String> {
        let bad = size == 0
            || gpa.checked_add(size).is_none()
            || uaddr.checked_add(size).is_none()
            || size
                .checked_add(mmap_offset)
                .is_none_or(|l| usize::try_from(l).is_err());
        if bad {
            // SAFETY: the fd is ours (SCM_RIGHTS) and not used again.
            unsafe { libc::close(fd) };
            return Err(format!(
                "region gpa {gpa:#x} size {size:#x} offset {mmap_offset:#x} overflows"
            ));
        }
        let len = (size + mmap_offset) as usize;
        // SAFETY: mapping a region the front end handed us; checked below.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        unsafe { libc::close(fd) };
        if p == libc::MAP_FAILED {
            return Err(format!(
                "mmap region gpa {gpa:#x} size {size:#x}: {}",
                std::io::Error::last_os_error()
            ));
        }
        self.regions.push(Arc::new(Region {
            gpa,
            size,
            uaddr,
            host: unsafe { (p as *mut u8).add(mmap_offset as usize) },
            map_len: len,
            map_base: p,
        }));
        Ok(())
    }

    /// Host pointer for `[gpa, gpa+len)` if it lies in one region. `gpa` and `len` come from the
    /// guest (descriptors, message fields): the end is computed with checked arithmetic, so a
    /// range that wraps around 2^64 is refused instead of passing the bound check.
    pub fn gpa(&self, gpa: u64, len: u64) -> Option<*mut u8> {
        let end = gpa.checked_add(len)?;
        self.regions
            .iter()
            .find(|r| gpa >= r.gpa && end <= r.gpa + r.size)
            // SAFETY: [gpa, end) lies inside the region's mapping (checked above; add() refused
            // regions whose end overflows).
            .map(|r| unsafe { r.host.add((gpa - r.gpa) as usize) })
    }

    /// Host pointer for a front-end virtual address (ring addresses), checked like gpa().
    pub fn uva(&self, uva: u64, len: u64) -> Option<*mut u8> {
        let end = uva.checked_add(len)?;
        self.regions
            .iter()
            .find(|r| uva >= r.uaddr && end <= r.uaddr + r.size)
            // SAFETY: as in gpa().
            .map(|r| unsafe { r.host.add((uva - r.uaddr) as usize) })
    }

    /// A region over memory the caller owns (tests): no fd, nothing unmapped on drop.
    #[cfg(test)]
    pub fn add_raw(&mut self, gpa: u64, uaddr: u64, host: *mut u8, size: u64) {
        self.regions.push(Arc::new(Region {
            gpa,
            size,
            uaddr,
            host,
            map_len: 0,
            map_base: std::ptr::null_mut(),
        }));
    }

    pub fn total(&self) -> u64 {
        self.regions.iter().map(|r| r.size).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_release_never_writes_after_the_producer_recycles_the_scalar() {
        use std::sync::atomic::AtomicU64;
        // The high dword represents the next command header at the same storage
        // offset as the old IB's timestamp. Reading the low dword must never
        // release a producer while an old high-dword store remains outstanding.
        let label = AtomicU64::new(0);
        let ack = AtomicU64::new(0);
        let completed_work = AtomicU64::new(0);
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, label.as_ptr().cast(), 8);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for n in 1..=100_000u64 {
                    while label.load(Ordering::Acquire) as u32 != n as u32 {
                        std::hint::spin_loop();
                    }
                    assert_eq!(completed_work.load(Ordering::Relaxed), n);
                    label.store(0xc003_7600_0000_0000 | n, Ordering::Release);
                    ack.store(n, Ordering::Release);
                }
            });
            for n in 1..=100_000u64 {
                completed_work.store(n, Ordering::Relaxed);
                ram.write_release(0x1000, &(0x0000_0002_0000_0000 | n).to_le_bytes())
                    .unwrap();
                while ack.load(Ordering::Acquire) != n {
                    std::hint::spin_loop();
                }
                assert_eq!(label.load(Ordering::Acquire) >> 32, 0xc003_7600);
            }
        });
        let old = label.load(Ordering::Relaxed);
        assert!(ram.write_release(0x1001, &[1; 4]).is_err());
        assert!(ram.write_release(0x1000, &[1; 3]).is_err());
        assert_eq!(label.load(Ordering::Relaxed), old);
        ram.write_release(0x1004, &0x12345678u32.to_le_bytes())
            .unwrap();
        assert_eq!(label.load(Ordering::Acquire) >> 32, 0x12345678);
    }

    #[test]
    fn owned_snapshot_keeps_mmap_alive_after_table_replacement() {
        use std::{fs::OpenOptions, os::fd::IntoRawFd};
        let path = std::env::temp_dir().join(format!("opgpu-ram-clone-{}", std::process::id()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(4096).unwrap();
        let mut table = GuestRam::default();
        table
            .add(file.into_raw_fd(), 0x10000, 4096, 0x7000000000, 0)
            .unwrap();
        table.write(0x10000, &[17, 29, 41]).unwrap();
        let snapshot = table.clone();
        assert_eq!(Arc::strong_count(&snapshot.regions[0]), 2);
        drop(table);
        assert_eq!(Arc::strong_count(&snapshot.regions[0]), 1);
        let mut pixels = [0; 3];
        snapshot.read(0x10000, &mut pixels).unwrap();
        assert_eq!(pixels, [17, 29, 41]);
        assert!(snapshot.read(0x10fff, &mut pixels).is_err());
    }

    #[test]
    fn ranges_that_wrap_are_refused() {
        let mut buf = vec![0u8; 4096];
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0x7000_0000, buf.as_mut_ptr(), 4096);
        assert!(ram.gpa(0x1000, 4096).is_some());
        assert!(ram.gpa(0x1800, 0x800).is_some());
        assert!(ram.gpa(0x1800, 0x801).is_none());
        // 0x1800 + (2^64 - 0x1000) wraps to 0x800: must not pass as "inside".
        assert!(ram.gpa(0x1800, u64::MAX - 0xfff).is_none());
        assert!(ram.gpa(u64::MAX, 2).is_none());
        assert!(ram.uva(0x7000_0000, 4096).is_some());
        assert!(ram.uva(0x7000_0010, u64::MAX).is_none());
    }

    #[test]
    fn regions_whose_end_overflows_are_refused() {
        let mut ram = GuestRam::default();
        // fd -1: add() closes it on refusal; closing -1 is harmless.
        assert!(ram.add(-1, u64::MAX - 10, 4096, 0, 0).is_err());
        assert!(ram.add(-1, 0, 4096, u64::MAX - 10, 0).is_err());
        assert!(ram.add(-1, 0, 0, 0, 0).is_err());
        assert!(ram.regions.is_empty());
    }
}
