//! virtio-blk (virtio 1.x §5.2) on a host file: the end-to-end proof device for S09. FreeBSD's
//! stock vtblk(4) drives it through QEMU's generic vhost-user-test-device-pci (virtio-id=2).

use crate::mem::GuestRam;
use crate::virtq::Buf;
use std::fs::File;
use std::os::unix::fs::FileExt;

pub const T_IN: u32 = 0;
pub const T_OUT: u32 = 1;
pub const T_FLUSH: u32 = 4;
pub const T_GET_ID: u32 = 8;
pub const S_OK: u8 = 0;
pub const S_IOERR: u8 = 1;
pub const S_UNSUPP: u8 = 2;
pub const F_FLUSH: u64 = 1 << 9;
pub const F_SIZE_MAX: u64 = 1 << 1;
pub const F_SEG_MAX: u64 = 1 << 2;
/// Segments per request: a chain is header + segments + status and must fit the 64-entry ring
/// (no indirect descriptors), so 62 at most; 60 leaves room.
pub const SEG_MAX: u32 = 60;
/// Largest single segment.
pub const SIZE_MAX: u32 = 1 << 20;

pub struct Blk {
    pub file: File,
    pub sectors: u64,
}

impl Blk {
    /// virtio_blk_config (60 bytes): capacity in 512-byte sectors, size_max, seg_max.
    pub fn config(&self) -> [u8; 60] {
        let mut c = [0u8; 60];
        c[0..8].copy_from_slice(&self.sectors.to_le_bytes());
        c[8..12].copy_from_slice(&SIZE_MAX.to_le_bytes());
        c[12..16].copy_from_slice(&SEG_MAX.to_le_bytes());
        c
    }

    /// Serve one request chain; returns the bytes written into guest buffers (used.len).
    pub fn handle(&self, ram: &GuestRam, bufs: &[Buf]) -> u32 {
        let (Some(hdr), Some(status)) = (bufs.first(), bufs.last()) else { return 0 };
        if hdr.len < 16 || !status.write || bufs.len() < 2 {
            return 0;
        }
        // The header is device-readable; data buffers go the way the request says (virtio 1.x
        // 5.2.6): a buffer in the wrong direction is an I/O error, not a read into the guest's
        // request or a write out of memory the device was meant to fill.
        if hdr.write {
            return self.status(ram, status, 0, S_IOERR);
        }
        let Some(h) = ram.gpa(hdr.gpa, 16) else { return 0 };
        let (ty, sector) = unsafe {
            (u32::from_le(std::ptr::read_unaligned(h as *const u32)),
             u64::from_le(std::ptr::read_unaligned(h.add(8) as *const u64)))
        };
        let data = &bufs[1..bufs.len() - 1];
        let mut written = 0u32;
        // The sector and the lengths come from the guest: an offset past 2^64 or a byte count past
        // 2^32 is an I/O error, not an overflow.
        let Some(mut off) = sector.checked_mul(512) else {
            return self.status(ram, status, 0, S_IOERR);
        };
        let st = match ty {
            T_IN => {
                let mut ok = true;
                for b in data {
                    if !b.write { ok = false; break }
                    let Some(p) = ram.gpa(b.gpa, b.len as u64) else { ok = false; break };
                    let _write = crate::write_tracking::begin_host_write(b.gpa, b.len as usize);
                    let dst = unsafe { std::slice::from_raw_parts_mut(p, b.len as usize) };
                    if self.file.read_exact_at(dst, off).is_err() { ok = false; break }
                    let (Some(o), Some(w)) = (off.checked_add(b.len as u64), written.checked_add(b.len)) else {
                        ok = false;
                        break;
                    };
                    (off, written) = (o, w);
                }
                if ok { S_OK } else { S_IOERR }
            }
            T_OUT => {
                let mut ok = true;
                for b in data {
                    if b.write { ok = false; break }
                    let Some(p) = ram.gpa(b.gpa, b.len as u64) else { ok = false; break };
                    let src = unsafe { std::slice::from_raw_parts(p, b.len as usize) };
                    if self.file.write_all_at(src, off).is_err() { ok = false; break }
                    let Some(o) = off.checked_add(b.len as u64) else { ok = false; break };
                    off = o;
                }
                if ok { S_OK } else { S_IOERR }
            }
            T_FLUSH => if self.file.sync_data().is_ok() { S_OK } else { S_IOERR },
            T_GET_ID => {
                let id = b"opgpu-vhost-blk\0";
                if let Some(b) = data.first().filter(|b| b.write) {
                    if let Some(p) = ram.gpa(b.gpa, b.len as u64) {
                        let n = id.len().min(b.len as usize);
                        let _write = crate::write_tracking::begin_host_write(b.gpa, n);
                        unsafe { std::ptr::copy_nonoverlapping(id.as_ptr(), p, n) };
                        written += n as u32;
                    }
                }
                S_OK
            }
            _ => S_UNSUPP,
        };
        self.status(ram, status, written, st)
    }

    /// Write the status byte; the count it returns is what used.len reports.
    fn status(&self, ram: &GuestRam, status: &Buf, written: u32, st: u8) -> u32 {
        match ram.gpa(status.gpa, 1) {
            Some(p) => {
                // SAFETY: one byte inside guest RAM (checked by gpa()).
                let _write = crate::write_tracking::begin_host_write(status.gpa, 1);
                unsafe { *p = st };
                written.saturating_add(1)
            }
            None => written,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sector_past_2_64_is_an_io_error() {
        let mut mem = vec![0u8; 4096];
        let mut ram = GuestRam::default();
        ram.add_raw(0, 0, mem.as_mut_ptr(), 4096);
        // Header: T_IN, sector u64::MAX / 256 (times 512 overflows).
        mem[0..4].copy_from_slice(&T_IN.to_le_bytes());
        mem[8..16].copy_from_slice(&(u64::MAX / 256).to_le_bytes());
        let blk = Blk { file: tempfile(), sectors: 8 };
        let bufs = [Buf { gpa: 0, len: 16, write: false }, Buf { gpa: 0x100, len: 512, write: true },
                    Buf { gpa: 0x400, len: 1, write: true }];
        let w = blk.handle(&ram, &bufs);
        assert_eq!(w, 1);
        assert_eq!(mem[0x400], S_IOERR);
    }

    #[test]
    fn buffers_in_the_wrong_direction_are_io_errors() {
        let mut mem = vec![0u8; 4096];
        let mut ram = GuestRam::default();
        ram.add_raw(0, 0, mem.as_mut_ptr(), 4096);
        let blk = Blk { file: tempfile(), sectors: 8 };
        for (ty, data_write) in [(T_IN, false), (T_OUT, true)] {
            mem[0..4].copy_from_slice(&ty.to_le_bytes());
            mem[8..16].copy_from_slice(&0u64.to_le_bytes());
            mem[0x400] = 0xff;
            let bufs = [Buf { gpa: 0, len: 16, write: false }, Buf { gpa: 0x100, len: 512, write: data_write },
                        Buf { gpa: 0x400, len: 1, write: true }];
            blk.handle(&ram, &bufs);
            assert_eq!(mem[0x400], S_IOERR, "type {ty}");
        }
        // A device-writable header.
        mem[0..4].copy_from_slice(&T_IN.to_le_bytes());
        let bufs = [Buf { gpa: 0, len: 16, write: true }, Buf { gpa: 0x100, len: 512, write: true },
                    Buf { gpa: 0x400, len: 1, write: true }];
        blk.handle(&ram, &bufs);
        assert_eq!(mem[0x400], S_IOERR);
        // The right directions still work.
        let bufs = [Buf { gpa: 0, len: 16, write: false }, Buf { gpa: 0x100, len: 512, write: true },
                    Buf { gpa: 0x400, len: 1, write: true }];
        blk.handle(&ram, &bufs);
        assert_eq!(mem[0x400], S_OK);
    }

    fn tempfile() -> File {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("opgpu-blk-test-{}-{n}", std::process::id()));
        let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        f.set_len(8 * 512).unwrap();
        f
    }
}

