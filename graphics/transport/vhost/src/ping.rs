//! The opgpu device's requests (graphics/protocol/SPEC.md): a readable message in, a writable
//! reply out, both with the 16-byte header. PING (0x03) is answered by PONG (0x04) with the same
//! seq and payload: the empty round trip (op-5ry.33). SUM_SHM (0x05) and SUM_RAM (0x07) are
//! transport checks (op-5ry.34): the back end sums `arg` bytes as u64 words at offset `payload`
//! of the shared-memory region (BAR 4), or at guest-physical address `payload`, and answers
//! type + 1 with the sum in `payload`.

use crate::mem::GuestRam;
use crate::virtq::Buf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

pub const MAGIC: u32 = 0x5047_504f; // 'OPGP'
pub const PING: u16 = 0x03;
pub const SUM_SHM: u16 = 0x05;
pub const SUM_RAM: u16 = 0x07;
const MIN: usize = 24; // header + u64 payload (the ping driver of op-5ry.33)
const FULL: usize = 32; // + u64 arg

/// The shared-memory region the back end mapped into BAR 4 (None without --shmem).
pub struct Shm {
    pub ptr: *mut u8,
    pub len: usize,
}
unsafe impl Send for Shm {}
unsafe impl Sync for Shm {}

/// Nanoseconds the back end spent summing, and bytes summed (for the log).
pub static SUM_NS: AtomicU64 = AtomicU64::new(0);
pub static SUM_BYTES: AtomicU64 = AtomicU64::new(0);

fn sum_once(p: *const u8, len: usize) -> u64 {
    let w = p as *const u64;
    let mut s = 0u64;
    for i in 0..len / 8 {
        s = s.wrapping_add(unsafe { std::ptr::read_volatile(w.add(i)) });
    }
    s
}

/// Sum the range. With OPGPU_SUM_TWICE set, read it a second time and log both rates: the first
/// pass pays for first-touch page faults in our mapping, the second shows the memory itself.
fn sum(p: *const u8, len: usize) -> u64 {
    let t = Instant::now();
    let s = sum_once(p, len);
    let first = t.elapsed();
    SUM_NS.fetch_add(first.as_nanos() as u64, Ordering::Relaxed);
    SUM_BYTES.fetch_add(len as u64, Ordering::Relaxed);
    if std::env::var_os("OPGPU_SUM_TWICE").is_some() {
        let t2 = Instant::now();
        let s2 = sum_once(p, len);
        let second = t2.elapsed();
        println!("opgpu-vhost: sum {} MB: first pass {:.1} GB/s, second pass {:.1} GB/s{}", len >> 20,
                 len as f64 / first.as_nanos() as f64, len as f64 / second.as_nanos() as f64,
                 if s2 == s { "" } else { " (sums differ)" });
    }
    s
}

static DEBUG: AtomicU64 = AtomicU64::new(0);

/// Serve one request; returns the bytes written into the device-writable buffer.
pub fn handle(ram: &GuestRam, shm: Option<&Shm>, bufs: &[Buf]) -> u32 {
    let r = handle_inner(ram, shm, bufs);
    if r == 0 && std::env::var_os("OPGPU_DEBUG").is_some() && DEBUG.fetch_add(1, Ordering::Relaxed) < 5 {
        let bytes = bufs.first().and_then(|b| ram.gpa(b.gpa, 32)).map(|p| unsafe { std::slice::from_raw_parts(p, 32) }.to_vec());
        eprintln!("opgpu-vhost: request not served: {bufs:?} first buffer {bytes:02x?}");
    }
    r
}

fn handle_inner(ram: &GuestRam, shm: Option<&Shm>, bufs: &[Buf]) -> u32 {
    let (Some(rq), Some(rs)) = (bufs.iter().find(|b| !b.write), bufs.iter().find(|b| b.write)) else {
        return 0;
    };
    if (rq.len as usize) < MIN || (rs.len as usize) < MIN {
        return 0;
    }
    let n = (rq.len as usize).min(FULL);
    let (Some(src), Some(dst)) = (ram.gpa(rq.gpa, n as u64), ram.gpa(rs.gpa, (rs.len as usize).min(FULL) as u64)) else {
        return 0;
    };
    let mut m = [0u8; FULL];
    unsafe { std::ptr::copy_nonoverlapping(src, m.as_mut_ptr(), n) };
    let magic = u32::from_le_bytes(m[0..4].try_into().unwrap());
    let ty = u16::from_le_bytes(m[6..8].try_into().unwrap());
    if magic != MAGIC {
        return 0;
    }
    let payload = u64::from_le_bytes(m[16..24].try_into().unwrap());
    let arg = u64::from_le_bytes(m[24..32].try_into().unwrap());
    let reply = match ty {
        PING => payload,
        SUM_SHM => match shm {
            Some(s) if payload.checked_add(arg).is_some_and(|e| e as usize <= s.len) =>
                sum(unsafe { s.ptr.add(payload as usize) }, arg as usize),
            _ => return 0,
        },
        SUM_RAM => match ram.gpa(payload, arg) {
            Some(p) => sum(p, arg as usize),
            None => return 0,
        },
        _ => return 0,
    };
    m[6..8].copy_from_slice(&(ty + 1).to_le_bytes());
    m[16..24].copy_from_slice(&reply.to_le_bytes());
    let out = (rs.len as usize).min(FULL);
    unsafe { std::ptr::copy_nonoverlapping(m.as_ptr(), dst, out) };
    out as u32
}
