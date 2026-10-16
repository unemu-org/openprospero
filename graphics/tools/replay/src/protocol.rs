//! The GPU device protocol and dump format, draft 0 (graphics/protocol/SPEC.md).
//! OpenProspero's own code (BSD-2-Clause); no unemups4 code here.

use std::io::{self, Read, Write};

pub const MAGIC: u32 = 0x5047_504f; // "OPGP"
pub const VERSION: u16 = 0;
pub const DUMP_MAGIC: &[u8; 8] = b"OPGPDUMP";

pub mod ty {
    pub const HELLO: u16 = 0x01;
    pub const HELLO_ACK: u16 = 0x02;
    pub const CONTEXT_CREATE: u16 = 0x10;
    pub const CONTEXT_DESTROY: u16 = 0x11;
    pub const MAP: u16 = 0x20;
    pub const UNMAP: u16 = 0x21;
    pub const ATTR: u16 = 0x22;
    pub const DIRTY: u16 = 0x23;
    pub const SUBMIT: u16 = 0x30;
    pub const FLIP: u16 = 0x31;
    pub const VIDEOOUT_REGISTER: u16 = 0x40;
    pub const LABEL: u16 = 0x50;
    pub const SUBMIT_DONE: u16 = 0x51;
    pub const FLIP_DONE: u16 = 0x52;
    pub const ERROR: u16 = 0x5f;
}

/// MAP attribute bits.
pub mod attr {
    pub const CPU_R: u32 = 1 << 0;
    pub const CPU_W: u32 = 1 << 1;
    pub const GPU_R: u32 = 1 << 4;
    pub const GPU_W: u32 = 1 << 5;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ib {
    pub va: u64,
    pub dwords: u32,
    pub kind: u32, // 0 DCB, 1 CCB
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Hello { min: u16, max: u16, features: u32 },
    ContextCreate { ctx: u32, pid: u32, platform: u32 },
    ContextDestroy { ctx: u32 },
    Map { ctx: u32, va: u64, size: u64, attr: u32, backing: u32, backing_offset: u64 },
    Unmap { ctx: u32, va: u64, size: u64 },
    Submit { ctx: u32, queue: u32, submit_id: u64, flags: u32, ibs: Vec<Ib> },
    Flip { ctx: u32, videoout: u32, buffer_index: u32, flip_arg: u64, submit_id: u64 },
    VideoOutRegister { ctx: u32, videoout: u32, index: u32, va: u64, width: u32, height: u32, pitch: u32, format: u32, tiling: u32 },
    Label { ctx: u32, va: u64, value: u64, width: u32 },
    SubmitDone { ctx: u32, submit_id: u64 },
    Other { ty: u16, body: Vec<u8> },
}

struct W(Vec<u8>);
impl W {
    fn u16(&mut self, v: u16) { self.0.extend_from_slice(&v.to_le_bytes()); }
    fn u32(&mut self, v: u32) { self.0.extend_from_slice(&v.to_le_bytes()); }
    fn u64(&mut self, v: u64) { self.0.extend_from_slice(&v.to_le_bytes()); }
}
struct Rd<'a>(&'a [u8]);
impl Rd<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n { return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short message")); }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u16(&mut self) -> io::Result<u16> { Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap())) }
    fn u32(&mut self) -> io::Result<u32> { Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    fn u64(&mut self) -> io::Result<u64> { Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap())) }
}

impl Message {
    pub fn ty(&self) -> u16 {
        match self {
            Message::Hello { .. } => ty::HELLO,
            Message::ContextCreate { .. } => ty::CONTEXT_CREATE,
            Message::ContextDestroy { .. } => ty::CONTEXT_DESTROY,
            Message::Map { .. } => ty::MAP,
            Message::Unmap { .. } => ty::UNMAP,
            Message::Submit { .. } => ty::SUBMIT,
            Message::Flip { .. } => ty::FLIP,
            Message::VideoOutRegister { .. } => ty::VIDEOOUT_REGISTER,
            Message::Label { .. } => ty::LABEL,
            Message::SubmitDone { .. } => ty::SUBMIT_DONE,
            Message::Other { ty, .. } => *ty,
        }
    }

    fn body(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        match self {
            Message::Hello { min, max, features } => { w.u16(*min); w.u16(*max); w.u32(*features); }
            Message::ContextCreate { ctx, pid, platform } => { w.u32(*ctx); w.u32(*pid); w.u32(*platform); }
            Message::ContextDestroy { ctx } => w.u32(*ctx),
            Message::Map { ctx, va, size, attr, backing, backing_offset } => {
                w.u32(*ctx); w.u64(*va); w.u64(*size); w.u32(*attr); w.u32(*backing); w.u64(*backing_offset);
            }
            Message::Unmap { ctx, va, size } => { w.u32(*ctx); w.u64(*va); w.u64(*size); }
            Message::Submit { ctx, queue, submit_id, flags, ibs } => {
                w.u32(*ctx); w.u32(*queue); w.u64(*submit_id); w.u32(*flags); w.u32(ibs.len() as u32);
                for ib in ibs { w.u64(ib.va); w.u32(ib.dwords); w.u32(ib.kind); }
            }
            Message::Flip { ctx, videoout, buffer_index, flip_arg, submit_id } => {
                w.u32(*ctx); w.u32(*videoout); w.u32(*buffer_index); w.u64(*flip_arg); w.u64(*submit_id);
            }
            Message::VideoOutRegister { ctx, videoout, index, va, width, height, pitch, format, tiling } => {
                w.u32(*ctx); w.u32(*videoout); w.u32(*index); w.u64(*va); w.u32(*width); w.u32(*height);
                w.u32(*pitch); w.u32(*format); w.u32(*tiling);
            }
            Message::Label { ctx, va, value, width } => { w.u32(*ctx); w.u64(*va); w.u64(*value); w.u32(*width); }
            Message::SubmitDone { ctx, submit_id } => { w.u32(*ctx); w.u64(*submit_id); }
            Message::Other { body, .. } => w.0.extend_from_slice(body),
        }
        w.0
    }

    pub fn encode(&self, seq: u32) -> Vec<u8> {
        let body = self.body();
        let mut w = W(Vec::with_capacity(16 + body.len()));
        w.u32(MAGIC); w.u16(VERSION); w.u16(self.ty()); w.u32(body.len() as u32); w.u32(seq);
        w.0.extend_from_slice(&body);
        w.0
    }

    pub fn decode(buf: &[u8]) -> io::Result<(Message, u32)> {
        let mut r = Rd(buf);
        if r.u32()? != MAGIC { return Err(io::Error::new(io::ErrorKind::InvalidData, "bad magic")); }
        let _version = r.u16()?;
        let t = r.u16()?;
        let len = r.u32()? as usize;
        let seq = r.u32()?;
        let body = r.take(len)?.to_vec();
        let mut b = Rd(&body);
        let m = match t {
            ty::HELLO => Message::Hello { min: b.u16()?, max: b.u16()?, features: b.u32()? },
            ty::CONTEXT_CREATE => Message::ContextCreate { ctx: b.u32()?, pid: b.u32()?, platform: b.u32()? },
            ty::CONTEXT_DESTROY => Message::ContextDestroy { ctx: b.u32()? },
            ty::MAP => Message::Map { ctx: b.u32()?, va: b.u64()?, size: b.u64()?, attr: b.u32()?, backing: b.u32()?, backing_offset: b.u64()? },
            ty::UNMAP => Message::Unmap { ctx: b.u32()?, va: b.u64()?, size: b.u64()? },
            ty::SUBMIT => {
                let (ctx, queue, submit_id, flags, n) = (b.u32()?, b.u32()?, b.u64()?, b.u32()?, b.u32()?);
                let mut ibs = Vec::with_capacity(n as usize);
                for _ in 0..n { ibs.push(Ib { va: b.u64()?, dwords: b.u32()?, kind: b.u32()? }); }
                Message::Submit { ctx, queue, submit_id, flags, ibs }
            }
            ty::FLIP => Message::Flip { ctx: b.u32()?, videoout: b.u32()?, buffer_index: b.u32()?, flip_arg: b.u64()?, submit_id: b.u64()? },
            ty::VIDEOOUT_REGISTER => Message::VideoOutRegister { ctx: b.u32()?, videoout: b.u32()?, index: b.u32()?, va: b.u64()?, width: b.u32()?, height: b.u32()?, pitch: b.u32()?, format: b.u32()?, tiling: b.u32()? },
            ty::LABEL => Message::Label { ctx: b.u32()?, va: b.u64()?, value: b.u64()?, width: b.u32()? },
            ty::SUBMIT_DONE => Message::SubmitDone { ctx: b.u32()?, submit_id: b.u64()? },
            _ => Message::Other { ty: t, body },
        };
        Ok((m, seq))
    }
}

/// One record of a dump file.
#[derive(Debug, Clone)]
pub enum Record {
    Message(Message),
    Pages { backing: u64, offset: u64, bytes: Vec<u8> },
    ExpectedReply(Message),
    ExpectedImage { videoout: u32, index: u32, png: Vec<u8> },
}

pub struct DumpWriter<W2: Write> { out: W2, seq: u32 }

impl<W2: Write> DumpWriter<W2> {
    pub fn new(mut out: W2) -> io::Result<Self> {
        out.write_all(DUMP_MAGIC)?;
        out.write_all(&0u32.to_le_bytes())?;
        out.write_all(&0u32.to_le_bytes())?;
        Ok(DumpWriter { out, seq: 0 })
    }
    fn record(&mut self, kind: u32, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(&kind.to_le_bytes())?;
        self.out.write_all(&(bytes.len() as u32).to_le_bytes())?;
        self.out.write_all(bytes)
    }
    pub fn message(&mut self, m: &Message) -> io::Result<()> {
        self.seq += 1;
        let b = m.encode(self.seq);
        self.record(1, &b)
    }
    pub fn pages(&mut self, backing: u64, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let mut b = Vec::with_capacity(16 + bytes.len());
        b.extend_from_slice(&backing.to_le_bytes());
        b.extend_from_slice(&offset.to_le_bytes());
        b.extend_from_slice(bytes);
        self.record(2, &b)
    }
}

pub fn read_dump(mut input: impl Read) -> io::Result<Vec<Record>> {
    let mut all = Vec::new();
    input.read_to_end(&mut all)?;
    if all.len() < 16 || &all[..8] != DUMP_MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not an OPGPDUMP file"));
    }
    let mut p = &all[16..];
    let mut out = Vec::new();
    while !p.is_empty() {
        if p.len() < 8 { return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short record")); }
        let kind = u32::from_le_bytes(p[0..4].try_into().unwrap());
        let len = u32::from_le_bytes(p[4..8].try_into().unwrap()) as usize;
        let body = p.get(8..8 + len).ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "short record body"))?;
        out.push(match kind {
            1 => Record::Message(Message::decode(body)?.0),
            2 => Record::Pages {
                backing: u64::from_le_bytes(body[0..8].try_into().unwrap()),
                offset: u64::from_le_bytes(body[8..16].try_into().unwrap()),
                bytes: body[16..].to_vec(),
            },
            3 => Record::ExpectedReply(Message::decode(body)?.0),
            4 => Record::ExpectedImage {
                videoout: u32::from_le_bytes(body[0..4].try_into().unwrap()),
                index: u32::from_le_bytes(body[4..8].try_into().unwrap()),
                png: body[8..].to_vec(),
            },
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown record kind")),
        });
        p = &p[8 + len..];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let msgs = vec![
            Message::Hello { min: 0, max: 0, features: 0 },
            Message::ContextCreate { ctx: 1, pid: 42, platform: 0 },
            Message::Map { ctx: 1, va: 0x9_0000_0000, size: 0x4000, attr: attr::GPU_R | attr::CPU_R, backing: 7, backing_offset: 0 },
            Message::Submit { ctx: 1, queue: 0, submit_id: 3, flags: 1, ibs: vec![Ib { va: 0x9_0000_0000, dwords: 100, kind: 0 }] },
            Message::Flip { ctx: 1, videoout: 0, buffer_index: 1, flip_arg: 5, submit_id: 3 },
        ];
        for (i, m) in msgs.iter().enumerate() {
            let (d, seq) = Message::decode(&m.encode(i as u32)).unwrap();
            assert_eq!(&d, m);
            assert_eq!(seq, i as u32);
        }
        let mut buf = Vec::new();
        {
            let mut w = DumpWriter::new(&mut buf).unwrap();
            for m in &msgs { w.message(m).unwrap(); }
            w.pages(7, 0, &[1, 2, 3, 4]).unwrap();
        }
        let recs = read_dump(&buf[..]).unwrap();
        assert_eq!(recs.len(), msgs.len() + 1);
    }
}
