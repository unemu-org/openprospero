//! The opgpu device's PING request (graphics/protocol/SPEC.md, type 0x03): a readable 24-byte
//! message in, a writable 24-byte PONG (0x04) out with the same seq and payload. Used to measure
//! the empty round trip through the virtqueue (op-5ry.33).

use crate::mem::GuestRam;
use crate::virtq::Buf;

pub const MAGIC: u32 = 0x5047_504f; // 'OPGP'
pub const PING: u16 = 0x03;
pub const PONG: u16 = 0x04;
const LEN: usize = 24;

/// Serve one request; returns the bytes written into the device-writable buffers.
pub fn handle(ram: &GuestRam, bufs: &[Buf]) -> u32 {
    let (Some(rq), Some(rs)) = (bufs.iter().find(|b| !b.write), bufs.iter().find(|b| b.write)) else {
        return 0;
    };
    if (rq.len as usize) < LEN || (rs.len as usize) < LEN {
        return 0;
    }
    let (Some(src), Some(dst)) = (ram.gpa(rq.gpa, LEN as u64), ram.gpa(rs.gpa, LEN as u64)) else {
        return 0;
    };
    let mut m = [0u8; LEN];
    unsafe { std::ptr::copy_nonoverlapping(src, m.as_mut_ptr(), LEN) };
    let magic = u32::from_le_bytes(m[0..4].try_into().unwrap());
    let ty = u16::from_le_bytes(m[6..8].try_into().unwrap());
    if magic != MAGIC || ty != PING {
        return 0;
    }
    m[6..8].copy_from_slice(&PONG.to_le_bytes());
    unsafe { std::ptr::copy_nonoverlapping(m.as_ptr(), dst, LEN) };
    LEN as u32
}
