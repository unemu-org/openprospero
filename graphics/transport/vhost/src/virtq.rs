//! Split virtqueue (virtio 1.x §2.7) over guest RAM. Ring addresses are front-end virtual
//! addresses (SET_VRING_ADDR), descriptor buffers are guest-physical.

use crate::mem::GuestRam;
use std::sync::atomic::{fence, Ordering};

pub const DESC_F_NEXT: u16 = 1;
pub const DESC_F_WRITE: u16 = 2;
/// Indirect descriptors (VIRTIO_RING_F_INDIRECT_DESC) are not offered; a chain using one is refused.
pub const DESC_F_INDIRECT: u16 = 4;
/// The largest split-ring size (virtio 1.x §2.7: Queue Size is a power of 2, at most 32768).
pub const MAX_QUEUE: u16 = 32768;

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
    used_gpa: u64,
    buffers: Vec<Vec<Buf>>,
}

unsafe impl Send for Queue {}

impl Queue {
    pub fn new(ram: &GuestRam, num: u16, addr: VringAddr, base: u16) -> Result<Queue, String> {
        // The size comes from the guest (through SET_VRING_NUM): 0 would divide by zero in pop()
        // and push(), a size that is not a power of 2 breaks the wrapping arithmetic of the indices.
        if num == 0 || num > MAX_QUEUE || !num.is_power_of_two() {
            return Err(format!(
                "queue size {num} is not a power of 2 in 1..={MAX_QUEUE}"
            ));
        }
        // virtio 1.x §2.7: the descriptor table is 16-byte aligned, the available ring 2-byte, the
        // used ring 4-byte. Every u16/u32/u64 access below relies on it (an unaligned one is UB).
        if !addr.desc.is_multiple_of(16)
            || !addr.avail.is_multiple_of(2)
            || !addr.used.is_multiple_of(4)
        {
            return Err(format!(
                "ring addresses {:#x}/{:#x}/{:#x} are not aligned 16/2/4",
                addr.desc, addr.avail, addr.used
            ));
        }
        let n = num as u64;
        let desc = ram
            .uva(addr.desc, 16 * n)
            .ok_or("desc ring not in guest RAM")?;
        // The lengths include used_event / avail_event after the rings (VIRTIO_RING_F_EVENT_IDX).
        let avail = ram
            .uva(addr.avail, 6 + 2 * n)
            .ok_or("avail ring not in guest RAM")?;
        let used = ram
            .uva(addr.used, 6 + 8 * n)
            .ok_or("used ring not in guest RAM")?;
        // The host mapping keeps the alignment only when regions start on aligned addresses.
        if !(desc as usize).is_multiple_of(16)
            || !(avail as usize).is_multiple_of(2)
            || !(used as usize).is_multiple_of(4)
        {
            return Err("ring mapping is not aligned in the back end".into());
        }
        // Preposted event receives can leave last_avail ahead of used. Preserve
        // the published used position when rebinding after SET_MEM_TABLE.
        let used_idx = u16::from_le(unsafe { std::ptr::read_volatile(used.add(2) as *const u16) });
        Ok(Queue {
            num,
            buffers: Vec::new(),
            last_avail: base,
            used_idx,
            desc,
            avail,
            used,
            used_gpa: ram
                .regions
                .iter()
                .find_map(|r| {
                    let end = addr.used.checked_add(6 + 8 * n)?;
                    (addr.used >= r.uaddr && end <= r.uaddr + r.size)
                        .then(|| r.gpa + (addr.used - r.uaddr))
                })
                .ok_or("used ring physical identity unavailable")?,
        })
    }

    /// The driver's avail->flags (bit 0: VRING_AVAIL_F_NO_INTERRUPT).
    pub fn avail_flags(&self) -> u16 {
        u16::from_le(unsafe { std::ptr::read_volatile(self.avail as *const u16) })
    }

    /// used_event (EVENT_IDX): the driver wants an interrupt once used idx passes it.
    pub fn used_event(&self) -> u16 {
        u16::from_le(unsafe {
            std::ptr::read_volatile(self.avail.add(4 + 2 * self.num as usize) as *const u16)
        })
    }

    /// avail_event (EVENT_IDX): ask for a kick once the driver's avail idx passes this value.
    pub fn set_avail_event(&self, v: u16) {
        let _write =
            crate::write_tracking::begin_host_write(self.used_gpa + 4 + 8 * self.num as u64, 2);
        unsafe {
            std::ptr::write_volatile(
                self.used.add(4 + 8 * self.num as usize) as *mut u16,
                v.to_le(),
            )
        };
        fence(Ordering::SeqCst);
    }

    /// used->flags (bit 0: VRING_USED_F_NO_NOTIFY, the device does not need kicks).
    pub fn set_used_flags(&self, f: u16) {
        let _write = crate::write_tracking::begin_host_write(self.used_gpa, 2);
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
    pub fn pop(&mut self) -> Option<Result<(u16, Vec<Buf>), String>> {
        let mut bufs = self.buffers.pop().unwrap_or_default();
        match self.pop_into(&mut bufs) {
            Some(Ok(head)) => Some(Ok((head, bufs))),
            Some(Err(error)) => {
                self.recycle_buffers(bufs);
                Some(Err(error))
            }
            None => {
                self.recycle_buffers(bufs);
                None
            }
        }
    }

    /// Return only a chain whose consumer has finished. Posted receives retain
    /// their list until delivery, even across process calls.
    pub fn recycle_buffers(&mut self, mut bufs: Vec<Buf>) {
        bufs.clear();
        // Bound idle retention independently of an adversarial queue history.
        if bufs.capacity() != 0 && bufs.capacity() <= 256 && self.buffers.len() < 64 {
            self.buffers.push(bufs);
        }
    }

    /// Parse into caller-owned scratch. Clear even on empty/error, so no prior
    /// descriptor can escape in a short chain or a malformed retry.
    pub fn pop_into(&mut self, bufs: &mut Vec<Buf>) -> Option<Result<u16, String>> {
        bufs.clear();
        if self.last_avail == self.avail_idx() {
            return None;
        }
        let slot = (self.last_avail % self.num) as usize;
        let head = u16::from_le(unsafe {
            std::ptr::read_volatile(self.avail.add(4 + 2 * slot) as *const u16)
        });
        self.last_avail = self.last_avail.wrapping_add(1);
        let mut i = head;
        for _ in 0..self.num {
            if i >= self.num {
                bufs.clear();
                return Some(Err(format!("descriptor index {i} out of range")));
            }
            let d = unsafe { self.desc.add(16 * i as usize) };
            let (addr, len, flags, next) = unsafe {
                (
                    u64::from_le(std::ptr::read_volatile(d as *const u64)),
                    u32::from_le(std::ptr::read_volatile(d.add(8) as *const u32)),
                    u16::from_le(std::ptr::read_volatile(d.add(12) as *const u16)),
                    u16::from_le(std::ptr::read_volatile(d.add(14) as *const u16)),
                )
            };
            if flags & DESC_F_INDIRECT != 0 {
                bufs.clear();
                return Some(Err(format!("descriptor {i} is indirect (not offered)")));
            }
            bufs.push(Buf {
                gpa: addr,
                len,
                write: flags & DESC_F_WRITE != 0,
            });
            if flags & DESC_F_NEXT == 0 {
                return Some(Ok(head));
            }
            i = next;
        }
        bufs.clear();
        Some(Err("descriptor chain loops".into()))
    }

    pub fn push(&mut self, head: u16, written: u32) {
        let _write =
            crate::write_tracking::begin_host_write(self.used_gpa, 6 + 8 * self.num as usize);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Ring memory in one buffer: desc at 0, avail at 0x1000, used at 0x2000.
    #[repr(align(16))]
    struct Mem([u8; 0x4000]);

    fn ring() -> (Box<Mem>, GuestRam, VringAddr) {
        let mut buf = Box::new(Mem([0u8; 0x4000]));
        let mut ram = GuestRam::default();
        ram.add_raw(0, 0x10_0000, buf.0.as_mut_ptr(), 0x4000);
        (
            buf,
            ram,
            VringAddr {
                desc: 0x10_0000,
                avail: 0x10_1000,
                used: 0x10_2000,
            },
        )
    }

    fn put_desc(buf: &mut [u8], i: usize, addr: u64, len: u32, flags: u16, next: u16) {
        let o = 16 * i;
        buf[o..o + 8].copy_from_slice(&addr.to_le_bytes());
        buf[o + 8..o + 12].copy_from_slice(&len.to_le_bytes());
        buf[o + 12..o + 14].copy_from_slice(&flags.to_le_bytes());
        buf[o + 14..o + 16].copy_from_slice(&next.to_le_bytes());
    }

    fn publish(buf: &mut [u8], slot: usize, head: u16, idx: u16) {
        buf[0x1000 + 4 + 2 * slot..0x1000 + 6 + 2 * slot].copy_from_slice(&head.to_le_bytes());
        buf[0x1002..0x1004].copy_from_slice(&idx.to_le_bytes());
    }

    #[test]
    fn sizes_the_guest_can_send_are_validated() {
        let (_b, ram, addr) = ring();
        for bad in [0u16, 3, 6, 1000] {
            assert!(Queue::new(&ram, bad, addr, 0).is_err(), "size {bad}");
        }
        assert!(Queue::new(&ram, 8, addr, 0).is_ok());
    }

    #[test]
    fn resume_preserves_used_index_with_preposted_receives_in_flight() {
        let (mut b, ram, addr) = ring();
        b.0[0x2002..0x2004].copy_from_slice(&3u16.to_le_bytes());
        let mut q = Queue::new(&ram, 8, addr, 7).unwrap();
        assert_eq!(q.last_avail, 7);
        assert_eq!(q.used_idx, 3);
        q.push(6, 44);
        assert_eq!(
            u16::from_le_bytes(b.0[0x2002..0x2004].try_into().unwrap()),
            4
        );
    }

    #[test]
    fn high_frontend_addresses_preserve_physical_ring_identity() {
        let mut b = Box::new(Mem([0u8; 0x4000]));
        let high = u64::MAX - 0x7fff;
        let mut ram = GuestRam::default();
        ram.add_raw(0x10000, high, b.0.as_mut_ptr(), b.0.len() as u64);
        let q = Queue::new(
            &ram,
            8,
            VringAddr {
                desc: high,
                avail: high + 0x1000,
                used: high + 0x2000,
            },
            0,
        )
        .unwrap();
        assert_eq!(q.used_gpa, 0x12000);
    }

    #[test]
    fn unaligned_rings_are_refused() {
        let (_b, ram, addr) = ring();
        for bad in [
            VringAddr {
                desc: addr.desc + 8,
                ..addr
            },
            VringAddr {
                avail: addr.avail + 1,
                ..addr
            },
            VringAddr {
                used: addr.used + 2,
                ..addr
            },
        ] {
            assert!(Queue::new(&ram, 8, bad, 0).is_err(), "{bad:?}");
        }
        assert!(Queue::new(
            &ram,
            8,
            VringAddr {
                avail: addr.avail + 2,
                used: addr.used + 4,
                ..addr
            },
            0
        )
        .is_ok());
    }

    #[test]
    fn recycled_chains_keep_capacity_without_reusing_pending_receives() {
        let (mut b, ram, addr) = ring();
        let mut q = Queue::new(&ram, 8, addr, 0).unwrap();
        put_desc(&mut b.0, 0, 0x3000, 32, DESC_F_WRITE, 0);
        put_desc(&mut b.0, 1, 0x3020, 16, 0, 0);
        publish(&mut b.0, 0, 0, 1);
        let (_, receive) = q.pop().unwrap().unwrap();
        let receive_ptr = receive.as_ptr();
        publish(&mut b.0, 1, 1, 2);
        let (_, command) = q.pop().unwrap().unwrap();
        let command_ptr = command.as_ptr();
        assert_ne!(receive_ptr, command_ptr);
        q.recycle_buffers(command);
        publish(&mut b.0, 2, 1, 3);
        let (_, reused) = q.pop().unwrap().unwrap();
        assert_eq!(reused.as_ptr(), command_ptr);
        assert_eq!(reused.len(), 1);
        assert_eq!(reused[0].gpa, 0x3020);
        assert_eq!(receive[0].gpa, 0x3000);
        assert!(receive[0].write);
        q.recycle_buffers(reused);
        // A malformed partial chain must not leave descriptors in idle storage.
        put_desc(&mut b.0, 1, 0x3020, 16, DESC_F_NEXT, 9);
        publish(&mut b.0, 3, 1, 4);
        assert!(q.pop().unwrap().is_err());
        assert!(q.buffers.iter().all(Vec::is_empty));
        // Empty polls also retain scratch rather than allocating next time.
        assert!(q.pop().is_none());
        assert_eq!(q.buffers.len(), 1);
        q.recycle_buffers(receive);
        assert_eq!(q.buffers.len(), 2);
        q.recycle_buffers(Vec::with_capacity(257));
        assert_eq!(q.buffers.len(), 2);
    }

    #[test]
    fn bad_chains_are_errors_not_panics() {
        let (mut b, ram, addr) = ring();
        let mut q = Queue::new(&ram, 8, addr, 0).unwrap();
        // Head index out of range.
        publish(&mut b.0, 0, 9, 1);
        assert!(matches!(q.pop(), Some(Err(_))));
        // A loop: 0 -> 1 -> 0.
        put_desc(&mut b.0, 0, 0x3000, 16, DESC_F_NEXT, 1);
        put_desc(&mut b.0, 1, 0x3010, 16, DESC_F_NEXT, 0);
        publish(&mut b.0, 1, 0, 2);
        assert!(matches!(q.pop(), Some(Err(e)) if e.contains("loops")));
        // Indirect.
        put_desc(&mut b.0, 2, 0x3000, 16, DESC_F_INDIRECT, 0);
        publish(&mut b.0, 2, 2, 3);
        assert!(matches!(q.pop(), Some(Err(e)) if e.contains("indirect")));
        // A good two-buffer chain.
        put_desc(&mut b.0, 3, 0x3000, 32, DESC_F_NEXT, 4);
        put_desc(&mut b.0, 4, 0x3020, 32, DESC_F_WRITE, 0);
        publish(&mut b.0, 3, 3, 4);
        let (head, bufs) = q.pop().unwrap().unwrap();
        assert_eq!(head, 3);
        assert_eq!(bufs.len(), 2);
        assert!(bufs[1].write && !bufs[0].write);
        assert!(q.pop().is_none());
    }
}
