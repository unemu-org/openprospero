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
        let Some(h) = ram.gpa(hdr.gpa, 16) else { return 0 };
        let (ty, sector) = unsafe {
            (u32::from_le(std::ptr::read_unaligned(h as *const u32)),
             u64::from_le(std::ptr::read_unaligned(h.add(8) as *const u64)))
        };
        let data = &bufs[1..bufs.len() - 1];
        let mut written = 0u32;
        let mut off = sector * 512;
        let st = match ty {
            T_IN => {
                let mut ok = true;
                for b in data {
                    let Some(p) = ram.gpa(b.gpa, b.len as u64) else { ok = false; break };
                    let dst = unsafe { std::slice::from_raw_parts_mut(p, b.len as usize) };
                    if self.file.read_exact_at(dst, off).is_err() { ok = false; break }
                    off += b.len as u64;
                    written += b.len;
                }
                if ok { S_OK } else { S_IOERR }
            }
            T_OUT => {
                let mut ok = true;
                for b in data {
                    let Some(p) = ram.gpa(b.gpa, b.len as u64) else { ok = false; break };
                    let src = unsafe { std::slice::from_raw_parts(p, b.len as usize) };
                    if self.file.write_all_at(src, off).is_err() { ok = false; break }
                    off += b.len as u64;
                }
                if ok { S_OK } else { S_IOERR }
            }
            T_FLUSH => if self.file.sync_data().is_ok() { S_OK } else { S_IOERR },
            T_GET_ID => {
                let id = b"opgpu-vhost-blk\0";
                if let Some(b) = data.first() {
                    if let Some(p) = ram.gpa(b.gpa, b.len as u64) {
                        let n = id.len().min(b.len as usize);
                        unsafe { std::ptr::copy_nonoverlapping(id.as_ptr(), p, n) };
                        written += n as u32;
                    }
                }
                S_OK
            }
            _ => S_UNSUPP,
        };
        if let Some(p) = ram.gpa(status.gpa, 1) {
            unsafe { *p = st };
            written += 1;
        }
        written
    }
}

