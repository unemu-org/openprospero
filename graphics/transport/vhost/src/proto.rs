//! graphics/protocol/SPEC.md v1 at the parsing level: the header rules, the messages v1 adds or
//! changes (SUBMIT, FLIP, QUEUE_MAP, DOORBELL, QUEUE_UNMAP; LABEL, SUBMIT_COMPLETE and ERROR to send), and the
//! deduplication window. Every message parsed here comes from the guest kernel, so a parse never
//! panics and never trusts a count or a length: it returns `Malformed` instead. The handlers of the
//! new messages are stubs (ERROR NOT_IMPLEMENTED) until gc/dce exist (M5).

pub const MAGIC: u32 = 0x5047_504f; // 'OPGP'
pub const VERSION: u16 = 1;
pub const HEADER: usize = 16;

pub const SUBMIT: u16 = 0x30;
pub const FLIP: u16 = 0x31;
pub const QUEUE_MAP: u16 = 0x32;
pub const DOORBELL: u16 = 0x33;
pub const QUEUE_UNMAP: u16 = 0x34;
// Sent by the gc/dce handlers of M5; today only the tests encode them.
#[allow(dead_code)]
pub const LABEL: u16 = 0x50;
#[allow(dead_code)]
pub const SUBMIT_COMPLETE: u16 = 0x51;
pub const ERROR: u16 = 0x5f;

include!(concat!(env!("OUT_DIR"), "/errors.rs"));

/// SUBMIT limits (SPEC v1): at most 128 packets, each 1..2^20-1 dwords.
pub const MAX_PACKETS: usize = 128;
pub const MAX_DWORDS: u32 = (1 << 20) - 1;
/// Requests with side effects whose replies the runtime remembers.
pub const DEDUP_WINDOW: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub version: u16,
    pub ty: u16,
    pub length: u32,
    pub seq: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Malformed {
    Short,
    Magic,
    Version(u16),
    Length { want: usize, got: usize },
    Count(usize),
    Field(&'static str),
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes(s.try_into().unwrap()))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap()))
}

impl Header {
    /// The header of `b`. Version 0 (draft 0) is accepted; the caller decides for which types.
    pub fn parse(b: &[u8]) -> Result<Header, Malformed> {
        let magic = u32_at(b, 0).ok_or(Malformed::Short)?;
        if magic != MAGIC {
            return Err(Malformed::Magic);
        }
        let h = Header {
            version: u16_at(b, 4).ok_or(Malformed::Short)?,
            ty: u16_at(b, 6).ok_or(Malformed::Short)?,
            length: u32_at(b, 8).ok_or(Malformed::Short)?,
            seq: u32_at(b, 12).ok_or(Malformed::Short)?,
        };
        if h.version > VERSION {
            return Err(Malformed::Version(h.version));
        }
        Ok(h)
    }

    pub fn encode(&self) -> [u8; HEADER] {
        let mut o = [0u8; HEADER];
        o[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        o[4..6].copy_from_slice(&self.version.to_le_bytes());
        o[6..8].copy_from_slice(&self.ty.to_le_bytes());
        o[8..12].copy_from_slice(&self.length.to_le_bytes());
        o[12..16].copy_from_slice(&self.seq.to_le_bytes());
        o
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet {
    pub va: u64,
    pub dwords: u32,
    pub kind: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Submit { ctx: u32, queue: u32, submit_id: u64, flip_token: u64, packets: Vec<Packet> },
    Flip { ctx: u32, videoout: u32, buffer_index: u32, flip_mode: u32, flip_arg: u64, submit_id: u64,
           labels: Option<(u64, u32)> },
    QueueMap { ctx: u32, queue: u32, pipe: u32, slot: u32, priority: u32, ring_log2: u32, ring_va: u64,
               rptr_va: u64, doorbell_va: u64 },
    QueueUnmap { ctx: u32, queue: u32 },
    Doorbell { ctx: u32, queue: u32, wptr: u32 },
}

fn exact(h: &Header, body: &[u8], want: usize) -> Result<(), Malformed> {
    if h.length as usize != want || body.len() < want {
        return Err(Malformed::Length { want, got: h.length as usize });
    }
    Ok(())
}

impl Message {
    /// Parse one of the v1 messages from `b` (header + body as the guest wrote it). `None` for a
    /// type this module does not parse.
    pub fn parse(b: &[u8]) -> Option<Result<(Header, Message), Malformed>> {
        let h = match Header::parse(b) {
            Ok(h) => h,
            Err(e) => return Some(Err(e)),
        };
        if !matches!(h.ty, SUBMIT | FLIP | QUEUE_MAP | DOORBELL | QUEUE_UNMAP) {
            return None;
        }
        Some(Self::body(&h, &b[HEADER.min(b.len())..]).map(|m| (h, m)))
    }

    fn body(h: &Header, p: &[u8]) -> Result<Message, Malformed> {
        // v1 messages exist only in v1.
        if h.version != VERSION {
            return Err(Malformed::Version(h.version));
        }
        let s = Malformed::Short;
        match h.ty {
            SUBMIT => {
                let count = u32_at(p, 28).ok_or(s)? as usize;
                if count > MAX_PACKETS || (count == 0 && u64_at(p, 16) != Some(0)) {
                    return Err(Malformed::Count(count));
                }
                exact(h, p, 32 + 16 * count)?;
                if u32_at(p, 24) != Some(0) {
                    return Err(Malformed::Field("flags"));
                }
                // v1: SUBMIT is the graphics queue 0; compute work arrives through QUEUE_MAP rings.
                if u32_at(p, 4) != Some(0) {
                    return Err(Malformed::Field("queue"));
                }
                let mut packets = Vec::with_capacity(count);
                for i in 0..count {
                    let o = 32 + 16 * i;
                    let pk = Packet { va: u64_at(p, o).ok_or(Malformed::Short)?, dwords: u32_at(p, o + 8).ok_or(Malformed::Short)?,
                                      kind: u32_at(p, o + 12).ok_or(Malformed::Short)? };
                    if pk.dwords == 0 || pk.dwords > MAX_DWORDS {
                        return Err(Malformed::Field("dwords"));
                    }
                    if pk.kind > 1 {
                        return Err(Malformed::Field("kind"));
                    }
                    packets.push(pk);
                }
                Ok(Message::Submit { ctx: u32_at(p, 0).ok_or(Malformed::Short)?, queue: u32_at(p, 4).ok_or(Malformed::Short)?,
                                     submit_id: u64_at(p, 8).ok_or(Malformed::Short)?,
                                     flip_token: u64_at(p, 16).ok_or(Malformed::Short)?, packets })
            }
            FLIP => {
                // Optional v1 label binding; legacy 32-byte FLIPs stay valid.
                exact(h, p, if h.length == 48 { 48 } else { 32 })?;
                let labels = if h.length == 48 {
                    let base = u64_at(p, 32).ok_or(Malformed::Short)?;
                    let slots = u32_at(p, 40).ok_or(Malformed::Short)?;
                    let index = u32_at(p, 8).ok_or(Malformed::Short)?;
                    if u32_at(p, 44) != Some(0)
                        || (slots == 0 && base != 0)
                        || (slots != 0 && (base == 0 || base & 7 != 0 || slots > 16
                            || base.checked_add(u64::from(slots) * 8).is_none()
                            || (index != u32::MAX && index >= slots))) {
                        return Err(Malformed::Field("flip_labels"));
                    }
                    (slots != 0).then_some((base, slots))
                } else { None };
                let flip_mode = u32_at(p, 12).ok_or(s)?;
                if !(1..=6).contains(&flip_mode) {
                    return Err(Malformed::Field("flip_mode"));
                }
                Ok(Message::Flip { ctx: u32_at(p, 0).ok_or(Malformed::Short)?, videoout: u32_at(p, 4).ok_or(Malformed::Short)?,
                                   buffer_index: u32_at(p, 8).ok_or(Malformed::Short)?, flip_mode,
                                   flip_arg: u64_at(p, 16).ok_or(Malformed::Short)?,
                                   submit_id: u64_at(p, 24).ok_or(Malformed::Short)?, labels })
            }
            QUEUE_MAP => {
                exact(h, p, 48)?;
                let queue = u32_at(p, 4).ok_or(s)?;
                let ring_log2 = u32_at(p, 20).ok_or(Malformed::Short)?;
                if !(1..=63).contains(&queue) {
                    return Err(Malformed::Field("queue"));
                }
                // A ring is at least one 16-byte packet and fits the 40-bit GPU address space.
                if !(4..=40).contains(&ring_log2) {
                    return Err(Malformed::Field("ring_log2"));
                }
                Ok(Message::QueueMap { ctx: u32_at(p, 0).ok_or(Malformed::Short)?, queue,
                                       pipe: u32_at(p, 8).ok_or(Malformed::Short)?, slot: u32_at(p, 12).ok_or(Malformed::Short)?,
                                       priority: u32_at(p, 16).ok_or(Malformed::Short)?, ring_log2,
                                       ring_va: u64_at(p, 24).ok_or(Malformed::Short)?,
                                       rptr_va: u64_at(p, 32).ok_or(Malformed::Short)?,
                                       doorbell_va: u64_at(p, 40).ok_or(Malformed::Short)? })
            }
            DOORBELL => {
                exact(h, p, 12)?;
                Ok(Message::Doorbell { ctx: u32_at(p, 0).ok_or(s)?,
                    queue: u32_at(p, 4).ok_or(Malformed::Short)?,
                    wptr: u32_at(p, 8).ok_or(Malformed::Short)? })
            }
            QUEUE_UNMAP => {
                exact(h, p, 8)?;
                Ok(Message::QueueUnmap { ctx: u32_at(p, 0).ok_or(s)?, queue: u32_at(p, 4).ok_or(Malformed::Short)? })
            }
            _ => unreachable!("filtered in parse()"),
        }
    }
}

/// ERROR (0x5f) for the request with `seq`: `u32 ctx, u64 submit_id, u32 code` — 32 bytes, so it
/// fits the 32-byte reply buffers of the transport; `text` is left out.
pub fn error(seq: u32, ctx: u32, submit_id: u64, code: u32) -> [u8; 32] {
    let mut o = [0u8; 32];
    o[..HEADER].copy_from_slice(&Header { version: VERSION, ty: ERROR, length: 16, seq }.encode());
    o[16..20].copy_from_slice(&ctx.to_le_bytes());
    o[20..28].copy_from_slice(&submit_id.to_le_bytes());
    o[28..32].copy_from_slice(&code.to_le_bytes());
    o
}

/// LABEL (0x50), an event of the runtime with its own `seq` (sent from M5 on).
#[allow(dead_code)]
pub fn label(seq: u32, ctx: u32, va: u64, value: u64, width: u32, int_sel: u32) -> Vec<u8> {
    let mut o = Header { version: VERSION, ty: LABEL, length: 28, seq }.encode().to_vec();
    o.extend_from_slice(&ctx.to_le_bytes());
    o.extend_from_slice(&va.to_le_bytes());
    o.extend_from_slice(&value.to_le_bytes());
    o.extend_from_slice(&width.to_le_bytes());
    o.extend_from_slice(&int_sel.to_le_bytes());
    o
}

/// SUBMIT_COMPLETE (0x51) (sent from M5 on).
#[allow(dead_code)]
pub fn submit_complete(seq: u32, ctx: u32, submit_id: u64) -> Vec<u8> {
    let mut o = Header { version: VERSION, ty: SUBMIT_COMPLETE, length: 12, seq }.encode().to_vec();
    o.extend_from_slice(&ctx.to_le_bytes());
    o.extend_from_slice(&submit_id.to_le_bytes());
    o
}

/// What to do with a request with side effects, by its `seq`.
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// Not seen: execute it, then `remember` the reply.
    New,
    /// Executed already: send this reply again, do not execute.
    Again(Vec<u8>),
    /// Older than the window: answer ERROR STALE, do not execute.
    Stale,
}

/// The deduplication window of SPEC v1: the replies of the last DEDUP_WINDOW requests with side
/// effects. `seq` increases by one per request and wraps at 2^32; "older" is decided in the
/// wrapping sense relative to the newest seq seen.
#[derive(Default)]
pub struct Dedup {
    newest: Option<u32>,
    /// The newest seq of any well-formed request (with side effects or not).
    latest: Option<u32>,
    replies: std::collections::VecDeque<(u32, Vec<u8>)>,
}

impl Dedup {
    /// Every request with a valid header passes here first. The sender numbers its requests
    /// consecutively, so a seq more than DEDUP_WINDOW ahead of the latest one cannot be real; it
    /// is refused (BAD_MESSAGE) instead of becoming the newest, which would make every later
    /// legitimate seq look stale. A seq behind the latest is fine here (a retransmission).
    pub fn admit(&mut self, seq: u32) -> bool {
        let ahead = self.latest.map_or(1, |l| seq.wrapping_sub(l) as i32);
        if ahead > DEDUP_WINDOW as i32 {
            return false;
        }
        if ahead > 0 {
            self.latest = Some(seq);
        }
        true
    }

    /// A fresh ring (the driver reset the device and numbers from 1 again): nothing of the old
    /// sequence can come back, so forget it.
    pub fn clear(&mut self) {
        *self = Dedup::default();
    }

    pub fn check(&self, seq: u32) -> Seen {
        let Some(newest) = self.newest else { return Seen::New };
        if let Some((_, r)) = self.replies.iter().find(|(s, _)| *s == seq) {
            return Seen::Again(r.clone());
        }
        // Ahead of the newest (in the wrapping sense, up to 2^31): new. Behind it: it was either
        // forgotten (outside the window) or never executed, which a sender that numbers
        // consecutively cannot produce — both are stale.
        if seq.wrapping_sub(newest) as i32 > 0 { Seen::New } else { Seen::Stale }
    }

    pub fn remember(&mut self, seq: u32, reply: Vec<u8>) {
        if self.newest.is_none_or(|n| seq.wrapping_sub(n) as i32 > 0) {
            self.newest = Some(seq);
        }
        self.replies.push_back((seq, reply));
        while self.replies.len() > DEDUP_WINDOW {
            self.replies.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_error_codes_preserve_the_v1_wire_abi() {
        assert_eq!([E_BAD_MESSAGE, E_NOT_IMPLEMENTED, E_STALE, E_BAD_ADDRESS, E_BAD_PACKET, E_NO_CONTEXT],
                   [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_seq_far_ahead_is_refused_and_does_not_poison_the_window() {
        let mut d = Dedup::default();
        for s in 1..=10 {
            assert!(d.admit(s));
        }
        d.remember(10, vec![1]);
        assert!(!d.admit(10 + 0x7fff_ffff), "far ahead");
        assert!(!d.admit(10 + DEDUP_WINDOW as u32 + 1));
        assert!(d.admit(11) && d.check(11) == Seen::New, "the next real seq is still new");
        assert!(d.admit(11 + DEDUP_WINDOW as u32), "exactly the window ahead is allowed");
        assert!(d.admit(3), "behind (a retransmission) is admitted");
        d.clear();
        assert!(d.admit(1) && d.check(1) == Seen::New, "after a ring reset seq 1 is new again");
    }

    fn hdr(ty: u16, length: u32, seq: u32) -> Vec<u8> {
        Header { version: VERSION, ty, length, seq }.encode().to_vec()
    }

    fn submit(count: u32, packets: &[(u64, u32, u32)], flags: u32) -> Vec<u8> {
        let mut b = hdr(SUBMIT, 32 + 16 * packets.len() as u32, 7);
        b.extend_from_slice(&3u32.to_le_bytes()); // ctx
        b.extend_from_slice(&0u32.to_le_bytes()); // queue
        b.extend_from_slice(&99u64.to_le_bytes()); // submit_id
        b.extend_from_slice(&0x1234u64.to_le_bytes()); // flip_token
        b.extend_from_slice(&flags.to_le_bytes());
        b.extend_from_slice(&count.to_le_bytes());
        for &(va, dw, kind) in packets {
            b.extend_from_slice(&va.to_le_bytes());
            b.extend_from_slice(&dw.to_le_bytes());
            b.extend_from_slice(&kind.to_le_bytes());
        }
        b
    }

    #[test]
    fn submit_keeps_the_packet_order() {
        let b = submit(3, &[(0x1000, 16, 1), (0x2000, 64, 0), (0x3000, 8, 0)], 0);
        let (h, m) = Message::parse(&b).unwrap().unwrap();
        assert_eq!(h.seq, 7);
        let Message::Submit { ctx, submit_id, flip_token, packets, .. } = m else { panic!() };
        assert_eq!((ctx, submit_id, flip_token), (3, 99, 0x1234));
        assert_eq!(packets.iter().map(|p| p.va).collect::<Vec<_>>(), vec![0x1000, 0x2000, 0x3000]);
        assert_eq!(packets[0].kind, 1);
    }

    #[test]
    fn submit_counts_and_lengths_from_the_guest_are_checked() {
        // count says 1000 but only 1 packet follows: refused before any allocation of 1000.
        assert_eq!(Message::parse(&submit(1000, &[(0, 1, 0)], 0)).unwrap(), Err(Malformed::Count(1000)));
        // A compute kick uses the same SUBMIT with no IBs and no dependent flip.
        assert_eq!(Message::parse(&submit(0, &[], 0)).unwrap(), Err(Malformed::Count(0)));
        let mut kick = submit(0, &[], 0);
        kick[32..40].fill(0);
        assert!(matches!(Message::parse(&kick).unwrap(),
            Ok((_, Message::Submit { packets, .. })) if packets.is_empty()));
        // count 2, one packet: the length the header claims does not match.
        assert!(matches!(Message::parse(&submit(2, &[(0, 1, 0)], 0)).unwrap(), Err(Malformed::Length { .. })));
        assert_eq!(Message::parse(&submit(1, &[(0, 0, 0)], 0)).unwrap(), Err(Malformed::Field("dwords")));
        assert_eq!(Message::parse(&submit(1, &[(0, 1 << 20, 0)], 0)).unwrap(), Err(Malformed::Field("dwords")));
        assert_eq!(Message::parse(&submit(1, &[(0, 1, 2)], 0)).unwrap(), Err(Malformed::Field("kind")));
        assert_eq!(Message::parse(&submit(1, &[(0, 1, 0)], 1)).unwrap(), Err(Malformed::Field("flags")));
        let mut q1 = submit(1, &[(0, 1, 0)], 0);
        q1[16 + 4] = 1; // queue 1
        assert_eq!(Message::parse(&q1).unwrap(), Err(Malformed::Field("queue")));
        // Truncated buffers never panic.
        let b = submit(2, &[(0, 1, 0), (0, 1, 0)], 0);
        for n in 0..b.len() {
            let _ = Message::parse(&b[..n]);
        }
    }

    #[test]
    fn doorbell_framing_keeps_the_acquired_pointer() {
        let mut b = hdr(DOORBELL, 12, 9);
        for value in [7u32, 3, 0x1234] { b.extend(value.to_le_bytes()); }
        assert_eq!(Message::parse(&b).unwrap().unwrap().1,
            Message::Doorbell { ctx: 7, queue: 3, wptr: 0x1234 });
        for n in 0..b.len() { assert!(Message::parse(&b[..n]).unwrap().is_err()); }
        b[8..12].copy_from_slice(&16u32.to_le_bytes());
        assert!(matches!(Message::parse(&b).unwrap(), Err(Malformed::Length { .. })));
    }

    #[test]
    fn flip_and_queues() {
        let mut b = hdr(FLIP, 32, 1);
        for v in [1u32, 0, 0xffff_ffff, 1] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&0x5301u64.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        let (_, m) = Message::parse(&b).unwrap().unwrap();
        assert!(matches!(m, Message::Flip { buffer_index: 0xffff_ffff, flip_mode: 1, flip_arg: 0x5301, submit_id: 0, .. }));
        b[16 + 12] = 9; // flip_mode 9
        assert_eq!(Message::parse(&b).unwrap(), Err(Malformed::Field("flip_mode")));

        let mut q = hdr(QUEUE_MAP, 48, 2);
        for v in [1u32, 5, 0, 0, 0, 12] {
            q.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0x10_0000u64, 0x20_0000, 8] {
            q.extend_from_slice(&v.to_le_bytes());
        }
        assert!(matches!(Message::parse(&q).unwrap().unwrap().1, Message::QueueMap { queue: 5, ring_log2: 12, .. }));
        q[16 + 20] = 2; // ring_log2 2
        assert_eq!(Message::parse(&q).unwrap(), Err(Malformed::Field("ring_log2")));

        let mut u = hdr(QUEUE_UNMAP, 8, 3);
        u.extend_from_slice(&1u32.to_le_bytes());
        u.extend_from_slice(&5u32.to_le_bytes());
        assert_eq!(Message::parse(&u).unwrap().unwrap().1, Message::QueueUnmap { ctx: 1, queue: 5 });
    }

    #[test]
    fn flip_optional_labels_keep_legacy_layout_and_validate_the_complete_tail() {
        let mut b = hdr(FLIP, 32, 1);
        for v in [7u32, 1, 15, 3] { b.extend(v.to_le_bytes()); }
        b.extend(99u64.to_le_bytes()); b.extend(0u64.to_le_bytes());
        assert!(matches!(Message::parse(&b).unwrap().unwrap().1, Message::Flip { labels: None, .. }));
        for (base, slots, reserved) in [(0x20000a0u64, 16u32, 0u32), (0, 0, 0),
            (0x20000a1, 16, 0), (0, 16, 0), (0x20000a0, 0, 0),
            (0x20000a0, 17, 0), (0x20000a0, 15, 0), (u64::MAX-7, 16, 0), (0x20000a0, 16, 1)] {
            let mut extended = b.clone();
            extended[8..12].copy_from_slice(&48u32.to_le_bytes());
            extended.extend(base.to_le_bytes()); extended.extend(slots.to_le_bytes()); extended.extend(reserved.to_le_bytes());
            if (base, slots, reserved) == (0x20000a0, 16, 0) {
                assert!(matches!(Message::parse(&extended).unwrap().unwrap().1,
                    Message::Flip { labels: Some((0x20000a0, 16)), .. }));
            } else if (base, slots, reserved) == (0, 0, 0) {
                assert!(matches!(Message::parse(&extended).unwrap().unwrap().1, Message::Flip { labels: None, .. }));
            } else {
                assert_eq!(Message::parse(&extended).unwrap(), Err(Malformed::Field("flip_labels")));
            }
            for length in 33..48 {
                let mut truncated = extended[..HEADER + length].to_vec();
                truncated[8..12].copy_from_slice(&(length as u32).to_le_bytes());
                assert!(Message::parse(&truncated).unwrap().is_err());
            }
        }
    }

    #[test]
    fn header_rules() {
        assert_eq!(Header::parse(&[0u8; 3]), Err(Malformed::Short));
        let mut b = hdr(SUBMIT, 0, 1);
        b[0] = 0;
        assert_eq!(Header::parse(&b), Err(Malformed::Magic));
        let mut v2 = hdr(0x03, 8, 1);
        v2[4] = 2;
        assert_eq!(Header::parse(&v2), Err(Malformed::Version(2)));
        // A v1 message in a draft-0 header is refused.
        let mut v0 = submit(1, &[(0, 1, 0)], 0);
        v0[4] = 0;
        assert_eq!(Message::parse(&v0).unwrap(), Err(Malformed::Version(0)));
        assert!(Message::parse(&hdr(0x03, 8, 1)).is_none(), "PING is not a v1 message");
    }

    #[test]
    fn dedup_answers_repeats_and_refuses_stale() {
        let mut d = Dedup::default();
        assert_eq!(d.check(1), Seen::New);
        d.remember(1, vec![1]);
        assert_eq!(d.check(1), Seen::Again(vec![1]));
        assert_eq!(d.check(2), Seen::New);
        for s in 2..=100 {
            d.remember(s, vec![s as u8]);
        }
        assert_eq!(d.check(100), Seen::Again(vec![100]));
        assert_eq!(d.check(37), Seen::Again(vec![37]), "inside the 64-entry window");
        assert_eq!(d.check(36), Seen::Stale, "just outside it");
        assert_eq!(d.check(101), Seen::New);
        // Wrapping: after u32::MAX comes 0.
        let mut w = Dedup::default();
        w.remember(u32::MAX, vec![]);
        assert_eq!(w.check(0), Seen::New);
        assert_eq!(w.check(u32::MAX - 1), Seen::Stale);
    }

    #[test]
    fn replies_and_events_have_the_spec_layout() {
        let e = error(9, 3, 99, E_NOT_IMPLEMENTED);
        assert_eq!(Header::parse(&e).unwrap(), Header { version: 1, ty: ERROR, length: 16, seq: 9 });
        assert_eq!(u32_at(&e, 28), Some(E_NOT_IMPLEMENTED));
        let l = label(5, 1, 0x1000, 7, 8, 2);
        assert_eq!(l.len(), HEADER + 28);
        assert_eq!(u32_at(&l, 16 + 24), Some(2), "int_sel last");
        let c = submit_complete(6, 1, 42);
        assert_eq!(Header::parse(&c).unwrap().ty, 0x51);
        assert_eq!(u64_at(&c, 20), Some(42));
    }
}
