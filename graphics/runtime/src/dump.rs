// SPDX-License-Identifier: BSD-2-Clause
//! Protocol-v1 dump records (SPEC.md F4), restricted to the execution boundary.
//! This is offline replay, not a transport or live sequence/dedup implementation.
use crate::{
    clock::Clock, Backing, Event, Fault, Ib, Map, PageImages, Runtime, Sink, Submit, Summary,
};

const MAGIC: u32 = 0x5047_504f;
// 256 MiB MAP payload plus bounded MAP/page records and the state seed.
const MAX_DUMP: usize = 272 * 1024 * 1024;
#[derive(Debug, Clone)]
pub enum Record {
    Message(Vec<u8>),
    Page {
        id: u32,
        offset: u64,
        bytes: Vec<u8>,
    },
    Expected(Vec<u8>),
}
#[derive(Debug, Clone, Default)]
pub struct Dump {
    pub records: Vec<Record>,
}

struct Read<'a>(&'a [u8]);
impl<'a> Read<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Fault> {
        if n > self.0.len() {
            return Err(Fault::BadMessage("truncated dump/message".into()));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u32(&mut self) -> Result<u32, Fault> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, Fault> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn done(&self) -> Result<(), Fault> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Fault::BadMessage("unexpected message bytes".into()))
        }
    }
}
fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_le_bytes());
}
fn put64(out: &mut Vec<u8>, v: u64) {
    out.extend(v.to_le_bytes());
}
pub fn message(ty: u16, seq: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    put32(&mut out, MAGIC);
    out.extend(1u16.to_le_bytes());
    out.extend(ty.to_le_bytes());
    put32(&mut out, body.len() as u32);
    put32(&mut out, seq);
    out.extend(body);
    out
}
fn header(bytes: &[u8]) -> Result<(u16, Read<'_>), Fault> {
    let mut r = Read(bytes);
    if r.u32()? != MAGIC {
        return Err(Fault::BadMessage("message magic".into()));
    }
    let v = u16::from_le_bytes(r.take(2)?.try_into().unwrap());
    let ty = u16::from_le_bytes(r.take(2)?.try_into().unwrap());
    let len = r.u32()? as usize;
    let _seq = r.u32()?;
    if v != 1 || len != r.0.len() {
        return Err(Fault::BadMessage("message version/length".into()));
    }
    Ok((ty, r))
}
impl Dump {
    pub fn decode(bytes: &[u8]) -> Result<Self, Fault> {
        if bytes.len() > MAX_DUMP {
            return Err(Fault::BadMessage("dump size limit".into()));
        }
        let mut r = Read(bytes);
        if r.take(8)? != b"OPGPDUMP" || r.u32()? != 1 || r.u32()? != 0 {
            return Err(Fault::BadMessage("dump header/version/flags".into()));
        }
        let mut records = Vec::new();
        while !r.0.is_empty() {
            let kind = r.u32()?;
            let len = r.u32()? as usize;
            let payload = r.take(len)?;
            records.push(match kind {
                1 => {
                    header(payload)?;
                    Record::Message(payload.to_vec())
                }
                2 => {
                    let mut p = Read(payload);
                    let id = u32::try_from(p.u64()?)
                        .map_err(|_| Fault::BadMessage("backing id exceeds v1 MAP field".into()))?;
                    let offset = p.u64()?;
                    Record::Page {
                        id,
                        offset,
                        bytes: p.0.to_vec(),
                    }
                }
                3 => {
                    header(payload)?;
                    Record::Expected(payload.to_vec())
                }
                _ => {
                    return Err(Fault::BadMessage(format!(
                        "unsupported dump record kind {kind}"
                    )))
                }
            });
        }
        Ok(Self { records })
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut out = b"OPGPDUMP".to_vec();
        put32(&mut out, 1);
        put32(&mut out, 0);
        for rec in &self.records {
            let (kind, data) = match rec {
                Record::Message(b) => (1, b.clone()),
                Record::Expected(b) => (3, b.clone()),
                Record::Page { id, offset, bytes } => {
                    let mut b = Vec::new();
                    put64(&mut b, *id as u64);
                    put64(&mut b, *offset);
                    b.extend(bytes);
                    (2, b)
                }
            };
            put32(&mut out, kind);
            put32(&mut out, data.len() as u32);
            out.extend(data);
        }
        out
    }
    /// Page records are made available in record order; expected frames compare
    /// against the complete ordered runtime event stream, including event seqs.
    pub fn replay(
        &self,
        runtime: &mut Runtime,
        pages: &mut PageImages,
        clock: &mut impl Clock,
        sink: &mut impl Sink,
    ) -> Result<Vec<Summary>, Fault> {
        struct Tap<'a, S> {
            sink: &'a mut S,
            events: Vec<Event>,
        }
        impl<S: Sink> Sink for Tap<'_, S> {
            fn event(&mut self, e: Event) {
                self.events.push(e.clone());
                self.sink.event(e);
            }
            fn log(&mut self, l: crate::Log) {
                self.sink.log(l);
            }
        }
        let mut tap = Tap {
            sink,
            events: Vec::new(),
        };
        let mut expected = Vec::new();
        let mut summaries = Vec::new();
        for record in &self.records {
            match record {
                Record::Page { id, offset, bytes } => pages.insert(*id, *offset, bytes.clone())?,
                Record::Expected(b) => expected.push(b),
                Record::Message(bytes) => {
                    if let Some(sum) = execute_message(runtime, pages, bytes, clock, &mut tap)? {
                        summaries.push(sum);
                    }
                }
            }
        }
        if !expected.is_empty() {
            let actual: Vec<_> = tap
                .events
                .iter()
                .enumerate()
                .map(|(i, e)| event_message(e, i as u32 + 1))
                .collect();
            if actual.len() != expected.len() || actual.iter().zip(expected).any(|(a, b)| a != b) {
                return Err(Fault::BadMessage("expected runtime frames differ".into()));
            }
        }
        // A transport may need a stronger publication operation; use that same
        // service here, rather than an identity-mapped replay memory shortcut.
        pages.publish().map_err(|s| Fault::address(0, 0, s))?;
        Ok(summaries)
    }
}

pub fn event_message(event: &Event, seq: u32) -> Vec<u8> {
    let mut b = Vec::new();
    let ty = match event {
        Event::Label {
            ctx,
            va,
            value,
            width,
            int_sel,
        } => {
            put32(&mut b, *ctx);
            put64(&mut b, *va);
            put64(&mut b, *value);
            put32(&mut b, *width);
            put32(&mut b, *int_sel);
            0x50
        }
        Event::SubmitComplete { ctx, submit_id } => {
            put32(&mut b, *ctx);
            put64(&mut b, *submit_id);
            0x51
        }
        Event::FlipDone {
            ctx,
            videoout,
            buffer_index,
            flip_arg,
        } => {
            put32(&mut b, *ctx);
            put32(&mut b, *videoout);
            put32(&mut b, *buffer_index);
            put64(&mut b, *flip_arg);
            0x52
        }
        Event::Error {
            ctx,
            submit_id,
            fault,
        } => {
            put32(&mut b, *ctx);
            put64(&mut b, *submit_id);
            put32(&mut b, fault.code());
            b.extend(fault.to_string().bytes().take(1024));
            0x5f
        }
    };
    message(ty, seq, &b)
}

pub fn create_message(ctx: u32, pid: u32, seq: u32) -> Vec<u8> {
    let mut b = Vec::new();
    put32(&mut b, ctx);
    put32(&mut b, pid);
    put32(&mut b, 0);
    message(0x10, seq, &b)
}
pub fn map_message(ctx: u32, m: &Map, seq: u32) -> Vec<u8> {
    let mut b = Vec::new();
    put32(&mut b, ctx);
    put64(&mut b, m.va);
    put64(&mut b, m.size);
    put32(&mut b, m.attr);
    put32(&mut b, m.backing);
    put64(&mut b, m.backing_offset);
    message(0x20, seq, &b)
}
pub fn submit_message(s: &Submit, seq: u32) -> Vec<u8> {
    let mut b = Vec::new();
    put32(&mut b, s.ctx);
    put32(&mut b, s.queue);
    put64(&mut b, s.submit_id);
    put64(&mut b, s.flip_token);
    put32(&mut b, s.flags);
    put32(&mut b, s.ibs.len() as u32);
    for ib in &s.ibs {
        put64(&mut b, ib.va);
        put32(&mut b, ib.dwords);
        put32(&mut b, ib.kind);
    }
    message(0x30, seq, &b)
}

/// Execute one exact v1 command through the same core for replay and live vhost.
pub fn execute_message(
    runtime: &mut Runtime,
    backing: &mut impl Backing,
    bytes: &[u8],
    clock: &mut impl Clock,
    sink: &mut impl Sink,
) -> Result<Option<Summary>, Fault> {
    let (ty, mut b) = header(bytes)?;
    match ty {
        0x10 => {
            let ctx = b.u32()?;
            let _pid = b.u32()?;
            let platform = b.u32()?;
            b.done()?;
            if platform != 0 {
                return Err(Fault::BadMessage(
                    "only Orbis/GNM contexts are supported".into(),
                ));
            }
            runtime.create(ctx)?;
        }
        0x11 => {
            let ctx = b.u32()?;
            b.done()?;
            runtime.destroy(ctx)?;
        }
        0x20 => {
            let ctx = b.u32()?;
            let m = Map {
                va: b.u64()?,
                size: b.u64()?,
                attr: b.u32()?,
                backing: b.u32()?,
                backing_offset: b.u64()?,
            };
            b.done()?;
            runtime.mappings.map(ctx, m)?;
        }
        0x21 | 0x22 => {
            let ctx = b.u32()?;
            let va = b.u64()?;
            let size = b.u64()?;
            let attr = if ty == 0x22 { Some(b.u32()?) } else { None };
            b.done()?;
            let revokes_read = attr.is_none_or(|attr| attr & crate::GPU_READ == 0)
                && runtime.mappings.entries(ctx)?.iter().any(|map| {
                    map.attr & crate::GPU_READ != 0
                        && map.va < va.saturating_add(size)
                        && va < map.va + map.size
                });
            if let Some(attr) = attr {
                runtime.mappings.attr(ctx, va, size, attr)?;
            } else {
                runtime.mappings.unmap(ctx, va, size)?;
            }
            // READ (kernel/sys/compat/orbis/dev/gc/gc_exec.c:458): revocation
            // retires exports through UNMAP.
            // Drop payload and import metadata immediately after any confirmed
            // loss of readable authority, including in an inactive context.
            if revokes_read {
                if let Some(engine) = &mut runtime.draws {
                    engine.forget_context(ctx);
                }
            }
        }
        0x40 => {
            let ctx = b.u32()?;
            let registration = crate::display::Registration {
                videoout: b.u32()?,
                index: b.u32()?,
                va: b.u64()?,
                width: b.u32()?,
                height: b.u32()?,
                pitch: b.u32()?,
                format: b.u32()?,
                tiling: b.u32()?,
            };
            b.done()?;
            runtime.register(ctx, registration)?;
        }
        0x41 => {
            let ctx = b.u32()?;
            let port = b.u32()?;
            let index = b.u32()?;
            b.done()?;
            runtime.unregister(ctx, port, index)?;
        }
        0x42 => {
            let ctx = b.u32()?;
            let port = b.u32()?;
            let title = b.u32()?;
            let selected = b.u32()?;
            let selected_port = b.u32()?;
            b.done()?;
            runtime.scanout_policy(ctx, port, title, selected, selected_port)?;
        }
        0x31 => {
            let ctx = b.u32()?;
            let flip = crate::display::Flip {
                videoout: b.u32()?,
                index: b.u32()?,
                mode: b.u32()?,
                argument: b.u64()?,
                submit_id: b.u64()?,
                // Legacy v1 FLIP has no tail. The optional 16-byte tail binds
                // labels to this exact context/port; reserved must remain zero.
                labels: if b.0.is_empty() {
                    None
                } else {
                    let base = b.u64()?;
                    let slots = b.u32()?;
                    if b.u32()? != 0 || (slots == 0 && base != 0) {
                        return Err(Fault::BadMessage("FLIP label tail".into()));
                    }
                    (slots != 0).then_some(crate::display::LabelBinding { base, slots })
                },
            };
            b.done()?;
            runtime.flip(ctx, flip, backing, clock, sink)?;
        }
        0x30 => {
            let mut s = Submit {
                ctx: b.u32()?,
                queue: b.u32()?,
                submit_id: b.u64()?,
                flip_token: b.u64()?,
                flags: b.u32()?,
                ibs: Vec::new(),
            };
            let count = b.u32()?;
            if !(1..=128).contains(&count) {
                return Err(Fault::BadMessage("SUBMIT count".into()));
            }
            for _ in 0..count {
                s.ibs.push(Ib {
                    va: b.u64()?,
                    dwords: b.u32()?,
                    kind: b.u32()?,
                });
            }
            b.done()?;
            return runtime.submit(&s, backing, clock, sink).map(Some);
        }
        _ => {
            return Err(Fault::BadMessage(format!(
                "unsupported replay message {ty:#x}"
            )))
        }
    }
    Ok(None)
}
