//! Split virtqueue (virtio 1.x §2.7) over guest RAM. Ring addresses are front-end virtual
//! addresses (SET_VRING_ADDR), descriptor buffers are guest-physical.

use crate::mem::GuestRam;
use std::sync::atomic::{fence, Ordering};

pub const DESC_F_NEXT: u16 = 1;
pub const DESC_F_WRITE: u16 = 2;

#[derive(Clone, Copy, Default, Debug)]
pub struct VringAddr {
    pub desc: u64,
    pub used: u64,
    pub avail: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct Buf {
    pub gpa: u64,
    pub len: u32,
    pub write: bool,
}

pub struct Queue {
    pub num: u16,
    pub addr: VringAddr,
    pub last_avail: u16,
    pub used_idx: u16,
    desc: *mut u8,
    avail: *mut u8,
    used: *mut u8,
}

unsafe impl Send for Queue {}

impl Queue {
    pub fn new(ram: &GuestRam, num: u16, addr: VringAddr, base: u16) -> Result<Queue, String> {
        let n = num as u64;
        let desc = ram.uva(addr.desc, 16 * n).ok_or("desc ring not in guest RAM")?;
        let avail = ram.uva(addr.avail, 6 + 2 * n).ok_or("avail ring not in guest RAM")?;
        let used = ram.uva(addr.used, 6 + 8 * n).ok_or("used ring not in guest RAM")?;
        Ok(Queue { num, addr, last_avail: base, used_idx: base, desc, avail, used })
    }

    fn avail_idx(&self) -> u16 {
        let v = unsafe { std::ptr::read_volatile(self.avail.add(2) as *const u16) };
        fence(Ordering::Acquire);
        u16::from_le(v)
    }

    /// The next available chain: (head index, buffers), or None when the ring is empty.
    pub fn pop(&mut self, ram: &GuestRam) -> Option<Result<(u16, Vec<Buf>), String>> {
        if self.last_avail == self.avail_idx() {
            return None;
        }
        let slot = (self.last_avail % self.num) as usize;
        let head = u16::from_le(unsafe { std::ptr::read_volatile(self.avail.add(4 + 2 * slot) as *const u16) });
        self.last_avail = self.last_avail.wrapping_add(1);
        let mut bufs = Vec::new();
        let mut i = head;
        for _ in 0..self.num {
            if i >= self.num {
                return Some(Err(format!("descriptor index {i} out of range")));
            }
            let d = unsafe { self.desc.add(16 * i as usize) };
            let (addr, len, flags, next) = unsafe {
                (u64::from_le(std::ptr::read_volatile(d as *const u64)),
                 u32::from_le(std::ptr::read_volatile(d.add(8) as *const u32)),
                 u16::from_le(std::ptr::read_volatile(d.add(12) as *const u16)),
                 u16::from_le(std::ptr::read_volatile(d.add(14) as *const u16)))
            };
            let _ = ram;
            bufs.push(Buf { gpa: addr, len, write: flags & DESC_F_WRITE != 0 });
            if flags & DESC_F_NEXT == 0 {
                return Some(Ok((head, bufs)));
            }
            i = next;
        }
        Some(Err("descriptor chain loops".into()))
    }

    pub fn push(&mut self, head: u16, written: u32) {
        let slot = (self.used_idx % self.num) as usize;
        unsafe {
            let e = self.used.add(4 + 8 * slot);
            std::ptr::write_volatile(e as *mut u32, (head as u32).to_le());
            std::ptr::write_volatile(e.add(4) as *mut u32, written.to_le());
        }
        self.used_idx = self.used_idx.wrapping_add(1);
        fence(Ordering::Release);
        unsafe { std::ptr::write_volatile(self.used.add(2) as *mut u16, self.used_idx.to_le()) };
        fence(Ordering::SeqCst);
    }
}
