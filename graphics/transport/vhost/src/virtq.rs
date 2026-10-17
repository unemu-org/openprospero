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
        // The lengths include used_event / avail_event after the rings (VIRTIO_RING_F_EVENT_IDX).
        let avail = ram.uva(addr.avail, 6 + 2 * n).ok_or("avail ring not in guest RAM")?;
        let used = ram.uva(addr.used, 6 + 8 * n).ok_or("used ring not in guest RAM")?;
        Ok(Queue { num, last_avail: base, used_idx: base, desc, avail, used })
    }

    /// The driver's avail->flags (bit 0: VRING_AVAIL_F_NO_INTERRUPT).
    pub fn avail_flags(&self) -> u16 {
        u16::from_le(unsafe { std::ptr::read_volatile(self.avail as *const u16) })
    }

    /// used_event (EVENT_IDX): the driver wants an interrupt once used idx passes it.
    pub fn used_event(&self) -> u16 {
        u16::from_le(unsafe { std::ptr::read_volatile(self.avail.add(4 + 2 * self.num as usize) as *const u16) })
    }

    /// avail_event (EVENT_IDX): ask for a kick once the driver's avail idx passes this value.
    pub fn set_avail_event(&self, v: u16) {
        unsafe { std::ptr::write_volatile(self.used.add(4 + 8 * self.num as usize) as *mut u16, v.to_le()) };
        fence(Ordering::SeqCst);
    }

    /// used->flags (bit 0: VRING_USED_F_NO_NOTIFY, the device does not need kicks).
    pub fn set_used_flags(&self, f: u16) {
        unsafe { std::ptr::write_volatile(self.used as *mut u16, f.to_le()) };
        fence(Ordering::SeqCst);
    }

    /// Whether the driver has published chains we have not taken yet.
    pub fn has_avail(&self) -> bool {
        self.last_avail != self.avail_idx()
    }

    /// Whether to interrupt the driver after used idx moved from `old` to `self.used_idx`.
    pub fn needs_interrupt(&self, event_idx: bool, old: u16) -> bool {
        if event_idx {
            let (new, ev) = (self.used_idx, self.used_event());
            new.wrapping_sub(ev).wrapping_sub(1) < new.wrapping_sub(old)
        } else {
            self.avail_flags() & 1 == 0
        }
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
