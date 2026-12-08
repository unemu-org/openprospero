//! The opgpu device's requests (graphics/protocol/SPEC.md): a readable message in, a writable
//! reply out, both with the 16-byte header. PING (0x03) is answered by PONG (0x04) with the same
//! seq and payload: the empty round trip (op-5ry.33). SUM_SHM (0x05) and SUM_RAM (0x07) are
//! transport checks (op-5ry.34): the back end sums `arg` bytes as u64 words at offset `payload`
//! of the shared-memory region (BAR 4), or at guest-physical address `payload`, and answers
//! type + 1 with the sum in `payload`.

use crate::mem::GuestRam;
use crate::proto::{self, Dedup, Message, Seen};
use crate::virtq::Buf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

pub const PING: u16 = 0x03;
pub const SUM_SHM: u16 = 0x05;
pub const SUM_RAM: u16 = 0x07;
/// PING, SUM_SHM and SUM_RAM: the header and a 16-byte body (u64 payload, u64 arg); the reply
/// buffer holds as much (an ERROR reply is 32 bytes too).
const FULL: usize = 32;
const BODY: u32 = 16;
/// The most SUM_RAM sums in one request: more would stall the worker on the whole guest RAM.
pub const MAX_SUM_RAM: u64 = 64 << 20;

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

/// The u64 words at `p`, read byte-wise: the offset or address comes from the guest and need
/// not be 8-byte aligned (a `*const u64` read there would be undefined behaviour).
fn sum_once(p: *const u8, len: usize) -> u64 {
    let mut s = 0u64;
    for i in 0..len / 8 {
        // SAFETY: inside the range the caller checked; [u8; 8] has alignment 1.
        let w = unsafe { std::ptr::read_volatile(p.add(8 * i) as *const [u8; 8]) };
        s = s.wrapping_add(u64::from_le_bytes(w));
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
pub fn handle(ram: &GuestRam, shm: Option<&Shm>, dedup: &Mutex<Dedup>, bufs: &[Buf]) -> u32 {
    let r = handle_inner(ram, shm, dedup, bufs);
    if r == 0 && std::env::var_os("OPGPU_DEBUG").is_some() && DEBUG.fetch_add(1, Ordering::Relaxed) < 5 {
        let bytes = bufs.first().and_then(|b| ram.gpa(b.gpa, 32)).map(|p| unsafe { std::slice::from_raw_parts(p, 32) }.to_vec());
        eprintln!("opgpu-vhost: request not served: {bufs:?} first buffer {bytes:02x?}");
    }
    r
}

/// The largest v1 request read from the guest: a SUBMIT with 128 packets.
const MAX_REQUEST: usize = proto::HEADER + 32 + 16 * proto::MAX_PACKETS;

fn handle_inner(ram: &GuestRam, shm: Option<&Shm>, dedup: &Mutex<Dedup>, bufs: &[Buf]) -> u32 {
    let (Some(rq), Some(rs)) = (bufs.iter().find(|b| !b.write), bufs.iter().find(|b| b.write)) else {
        return 0;
    };
    // Without a header to read or room for a reply there is nobody to answer.
    if (rq.len as usize) < proto::HEADER || (rs.len as usize) < FULL {
        return 0;
    }
    let n = (rq.len as usize).min(FULL);
    let (Some(src), Some(dst)) = (ram.gpa(rq.gpa, n as u64), ram.gpa(rs.gpa, (rs.len as usize).min(FULL) as u64)) else {
        return 0;
    };
    let mut m = [0u8; FULL];
    // SAFETY: `n` bytes of guest RAM, checked by gpa().
    unsafe { std::ptr::copy_nonoverlapping(src, m.as_mut_ptr(), n) };
    let out = (rs.len as usize).min(FULL);
    let send = |reply: &[u8]| -> u32 {
        let k = out.min(reply.len());
        // Keep gpa()'s whole-range selection, including overlapping tables.
        // GuestRam::write uses a different, fragment-first selection rule.
        let _write = crate::write_tracking::begin_host_write(rs.gpa, k);
        // SAFETY: `out` bytes of this destination were checked by gpa() above.
        unsafe { std::ptr::copy_nonoverlapping(reply.as_ptr(), dst, k) };
        k as u32
    };
    let h = match proto::Header::parse(&m) {
        Ok(h) => h,
        // A bad magic says nothing about the seq: no reply. A known magic with a bad version is
        // answered BAD_MESSAGE.
        Err(proto::Malformed::Magic) | Err(proto::Malformed::Short) => return 0,
        Err(_) => {
            let seq = u32::from_le_bytes(m[12..16].try_into().unwrap());
            return send(&proto::error(seq, 0, 0, proto::E_BAD_MESSAGE));
        }
    };
    let ty = h.ty;
    if !dedup.lock().unwrap_or_else(|e| e.into_inner()).admit(h.seq) {
        return send(&proto::error(h.seq, 0, 0, proto::E_BAD_MESSAGE));
    }
    if matches!(ty, proto::SUBMIT | proto::FLIP | proto::QUEUE_MAP | proto::DOORBELL | proto::QUEUE_UNMAP) {
        return v1(ram, rq, &h, dedup, &send);
    }
    if !matches!(ty, PING | SUM_SHM | SUM_RAM) {
        return send(&proto::error(h.seq, 0, 0, proto::E_NOT_IMPLEMENTED));
    }
    if h.length != BODY || n < FULL {
        return send(&proto::error(h.seq, 0, 0, proto::E_BAD_MESSAGE));
    }
    let payload = u64::from_le_bytes(m[16..24].try_into().unwrap());
    let arg = u64::from_le_bytes(m[24..32].try_into().unwrap());
    let bad_address = || send(&proto::error(h.seq, 0, 0, proto::E_BAD_ADDRESS));
    let reply = match ty {
        PING => payload,
        SUM_SHM => match shm {
            Some(s) if payload.checked_add(arg).is_some_and(|e| e <= s.len as u64) =>
                // SAFETY: [payload, payload + arg) is inside the region, checked above.
                sum(unsafe { s.ptr.add(payload as usize) }, arg as usize),
            _ => return bad_address(),
        },
        SUM_RAM => match ram.gpa(payload, arg) {
            Some(p) if arg <= MAX_SUM_RAM => sum(p, arg as usize),
            _ => return bad_address(),
        },
        _ => return 0,
    };
    m[6..8].copy_from_slice(&(ty + 1).to_le_bytes());
    m[16..24].copy_from_slice(&reply.to_le_bytes());
    send(&m)
}

/// The messages SPEC v1 adds: parsed and validated, deduplicated by seq, and answered ERROR
/// NOT_IMPLEMENTED until gc/dce give them handlers (M5). A malformed one is BAD_MESSAGE and is not
/// remembered (a retransmission of it is malformed again).
fn v1(ram: &GuestRam, rq: &Buf, h: &proto::Header, dedup: &Mutex<Dedup>, send: &dyn Fn(&[u8]) -> u32) -> u32 {
    let n = (rq.len as usize).min(MAX_REQUEST);
    let Some(src) = ram.gpa(rq.gpa, n as u64) else { return 0 };
    let mut b = vec![0u8; n];
    // SAFETY: `n` bytes of guest RAM, checked by gpa().
    unsafe { std::ptr::copy_nonoverlapping(src, b.as_mut_ptr(), n) };
    let msg = match Message::parse(&b) {
        Some(Ok((_, msg))) => msg,
        _ => return send(&proto::error(h.seq, 0, 0, proto::E_BAD_MESSAGE)),
    };
    let (ctx, submit_id) = match msg {
        Message::Submit { ctx, submit_id, .. } => (ctx, submit_id),
        Message::Flip { ctx, .. } | Message::QueueMap { ctx, .. } | Message::QueueUnmap { ctx, .. } | Message::Doorbell { ctx, .. } => (ctx, 0),
    };
    let mut d = dedup.lock().unwrap_or_else(|e| e.into_inner());
    match d.check(h.seq) {
        Seen::Again(r) => send(&r),
        Seen::Stale => send(&proto::error(h.seq, ctx, submit_id, proto::E_STALE)),
        Seen::New => {
            let r = proto::error(h.seq, ctx, submit_id, proto::E_NOT_IMPLEMENTED);
            d.remember(h.seq, r.to_vec());
            send(&r)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Header;

    struct Rig {
        mem: Vec<u8>,
        ram: GuestRam,
        dedup: Mutex<Dedup>,
    }

    impl Rig {
        fn new() -> Rig {
            let mut mem = vec![0u8; 0x4000];
            let mut ram = GuestRam::default();
            ram.add_raw(0, 0, mem.as_mut_ptr(), 0x4000);
            Rig { mem, ram, dedup: Mutex::new(Dedup::default()) }
        }

        /// Put `req` at 0x1000, serve it with a 32-byte reply at 0x3000; the reply header.
        fn call(&mut self, req: &[u8]) -> (u32, Header, Vec<u8>) {
            self.mem[0x1000..0x1000 + req.len()].copy_from_slice(req);
            self.mem[0x3000..0x3020].fill(0);
            let bufs = [Buf { gpa: 0x1000, len: req.len() as u32, write: false }, Buf { gpa: 0x3000, len: 32, write: true }];
            let w = handle(&self.ram, None, &self.dedup, &bufs);
            let r = self.mem[0x3000..0x3020].to_vec();
            (w, Header::parse(&r).unwrap_or(Header { version: 0, ty: 0, length: 0, seq: 0 }), r)
        }
    }

    fn msg(version: u16, ty: u16, seq: u32, body: &[u8]) -> Vec<u8> {
        let mut b = Header { version, ty, length: body.len() as u32, seq }.encode().to_vec();
        b.extend_from_slice(body);
        b
    }

    fn code(r: &[u8]) -> u32 {
        u32::from_le_bytes(r[28..32].try_into().unwrap())
    }

    #[test]
    fn ping_still_answers_in_draft_0_and_v1() {
        let mut r = Rig::new();
        for v in [0u16, 1] {
            let (w, h, b) = r.call(&msg(v, PING, 5, &[0x11u8; 16]));
            assert_eq!((w, h.ty, h.seq), (32, PING + 1, 5));
            assert_eq!(&b[16..24], &[0x11u8; 8]);
        }
        let (_, h, _) = r.call(&msg(2, PING, 6, &[0u8; 16]));
        assert_eq!(h.ty, proto::ERROR, "version 2 is BAD_MESSAGE");
    }

    #[test]
    fn replies_preserve_whole_range_mapping_with_overlapping_ram_rows() {
        // gpa() selects the second row for the full 32-byte reply; fragment
        // writes would redirect its first eight bytes into the earlier row.
        // The default/off path and unknown overlapping coverage keep main's
        // exact pointer selection for PONG, errors and replayed v1 responses.
        let mut short = vec![0x5a; 4096];
        let mut whole = vec![0; 8192];
        let mut request = vec![0; 4096];
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, short.as_mut_ptr(), short.len() as u64);
        ram.add_raw(0x1000, 0, whole.as_mut_ptr(), whole.len() as u64);
        ram.add_raw(0x4000, 0, request.as_mut_ptr(), request.len() as u64);
        let dedup = Mutex::new(Dedup::default());
        for bytes in [msg(1, PING, 1, &[17; 16]), msg(99, PING, 2, &[0; 16]),
                      submit(3, 1), submit(3, 1)] {
            request[..bytes.len()].copy_from_slice(&bytes);
            whole[4088..4120].fill(0);
            let bufs = [Buf { gpa: 0x4000, len: bytes.len() as u32, write: false },
                        Buf { gpa: 0x1ff8, len: 32, write: true }];
            assert_eq!(handle(&ram, None, &dedup, &bufs), 32);
            let reply = Header::parse(&whole[4088..4120]).unwrap();
            assert_eq!(reply.ty, if reply.seq == 1 { PING + 1 } else { proto::ERROR });
            assert_eq!(short, vec![0x5a; 4096], "no reply prefix may move to another row");
        }
    }

    #[test]
    fn transport_checks_answer_bad_requests_with_errors() {
        let mut r = Rig::new();
        let body = |a: u64, b: u64| [a.to_le_bytes(), b.to_le_bytes()].concat();
        // A body of the wrong length (SPEC: 16 bytes).
        let (_, h, b) = r.call(&msg(1, PING, 1, &[0u8; 8]));
        assert_eq!((h.ty, h.seq, code(&b)), (proto::ERROR, 1, proto::E_BAD_MESSAGE));
        // Out of guest RAM, wrapping, too long, and SUM_SHM without a region: BAD_ADDRESS, not silence.
        for (seq, ty, a, len) in [(2, SUM_RAM, 0x3ff8, 16), (3, SUM_RAM, u64::MAX - 7, 16),
                                  (4, SUM_RAM, 0, MAX_SUM_RAM + 8), (5, SUM_SHM, 0, 8)] {
            let (w, h, b) = r.call(&msg(1, ty, seq, &body(a, len)));
            assert_eq!((w, h.ty, h.seq, code(&b)), (32, proto::ERROR, seq, proto::E_BAD_ADDRESS), "seq {seq}");
        }
    }

    #[test]
    fn a_seq_far_ahead_gets_bad_message_and_later_requests_still_work() {
        let mut r = Rig::new();
        let (_, h, _) = r.call(&submit(1, 1));
        assert_eq!(h.seq, 1);
        let (_, _, b) = r.call(&submit(0x8000_0000, 1));
        assert_eq!(code(&b), proto::E_BAD_MESSAGE);
        let (_, _, b) = r.call(&msg(1, PING, 0x7000_0000, &[0u8; 16]));
        assert_eq!(code(&b), proto::E_BAD_MESSAGE);
        let (_, h, _) = r.call(&msg(1, PING, 2, &[0u8; 16]));
        assert_eq!(h.ty, PING + 1);
        let (_, _, b) = r.call(&submit(3, 1));
        assert_eq!(code(&b), proto::E_NOT_IMPLEMENTED, "seq 3 is new, not stale");
    }

    #[test]
    fn sums_at_unaligned_addresses() {
        let mut r = Rig::new();
        for (i, v) in [1u64, 2, 3].iter().enumerate() {
            r.mem[0x2001 + 8 * i..0x2009 + 8 * i].copy_from_slice(&v.to_le_bytes());
        }
        let body = [0x2001u64.to_le_bytes(), 24u64.to_le_bytes()].concat();
        let (_, h, b) = r.call(&msg(1, SUM_RAM, 7, &body));
        assert_eq!((h.ty, u64::from_le_bytes(b[16..24].try_into().unwrap())), (SUM_RAM + 1, 6));
    }

    #[test]
    fn unknown_types_get_an_error_instead_of_a_timeout() {
        let mut r = Rig::new();
        let (w, h, b) = r.call(&msg(1, 0x77, 9, &[0u8; 16]));
        assert_eq!((w, h.ty, h.seq, code(&b)), (32, proto::ERROR, 9, proto::E_NOT_IMPLEMENTED));
    }

    fn submit(seq: u32, count: u32) -> Vec<u8> {
        let mut body = Vec::new();
        for v in [1u32, 0] {
            body.extend_from_slice(&v.to_le_bytes());
        }
        body.extend_from_slice(&77u64.to_le_bytes());
        body.extend_from_slice(&0u64.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&count.to_le_bytes());
        body.extend_from_slice(&0x2000u64.to_le_bytes());
        body.extend_from_slice(&64u32.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        msg(1, proto::SUBMIT, seq, &body)
    }

    #[test]
    fn v1_submit_is_validated_deduplicated_and_stubbed() {
        let mut r = Rig::new();
        let (_, h, b) = r.call(&submit(1, 1));
        assert_eq!((h.ty, h.seq, code(&b)), (proto::ERROR, 1, proto::E_NOT_IMPLEMENTED));
        assert_eq!(u64::from_le_bytes(b[20..28].try_into().unwrap()), 77, "submit_id echoed");
        // The same seq again (a transport replay): the remembered reply, not a second execution.
        let (_, h2, b2) = r.call(&submit(1, 1));
        assert_eq!((h2.seq, b2), (1, b));
        // A count the body does not carry: BAD_MESSAGE.
        let (_, _, b3) = r.call(&submit(2, 5));
        assert_eq!(code(&b3), proto::E_BAD_MESSAGE);
        for s in 3..80 {
            r.call(&submit(s, 1));
        }
        let (_, _, b4) = r.call(&submit(2, 1));
        assert_eq!(code(&b4), proto::E_STALE, "seq 2 is outside the window");
    }
}
