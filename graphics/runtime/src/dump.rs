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

// Flags=1 extends v1 with bounded pages, explicit delta coverage and display
// commands executed before the next admission is reconciled. Ordinary Dump
// consumers retain their flags=0 contract. Version 2 adds initial label history;
// version 1 streamed captures have empty initial history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowRecord {
    Message(Vec<u8>),
    Page {
        id: u32,
        offset: u64,
        bytes: Vec<u8>,
    },
    Expected(Vec<u8>),
    Zero {
        id: u32,
        offset: u64,
        len: u64,
    },
    Same {
        id: u32,
        offset: u64,
        len: u64,
    },
    Ordered(Vec<u8>),
    LabelHistory {
        ctx: u32,
        publications: Vec<crate::display::LabelPublication>,
    },
}
pub(crate) const WINDOW_PAGE: usize = 16 * 1024;

pub(crate) fn write_window_record(
    out: &mut impl std::io::Write,
    record: &WindowRecord,
) -> std::io::Result<()> {
    use WindowRecord::*;
    let (kind, len) = match record {
        LabelHistory { publications, .. } => {
            if publications.len() > 4 || publications.iter().any(|p| p.validate().is_err()) {
                return Err(std::io::Error::other("window label history"));
            }
            (7, 8 + 20 * publications.len())
        }
        Message(b) | Expected(b) | Ordered(b) => {
            if b.len() > crate::vhost::MAX_COMMAND || header(b).is_err() {
                return Err(std::io::Error::other("window message length/header"));
            }
            (
                match record {
                    Message(_) => 1,
                    Expected(_) => 3,
                    _ => 6,
                },
                b.len(),
            )
        }
        Page { offset, bytes, .. } => {
            if bytes.is_empty()
                || bytes.len() > WINDOW_PAGE
                || offset.checked_add(bytes.len() as u64).is_none()
            {
                return Err(std::io::Error::other("window page length"));
            }
            (2, 16 + bytes.len())
        }
        Zero { offset, len, .. } | Same { offset, len, .. } => {
            if offset.checked_add(*len).is_none()
                || *len == 0
                || matches!(record, Zero { .. }) && *len > WINDOW_PAGE as u64
            {
                return Err(std::io::Error::other("window range length"));
            }
            (if matches!(record, Zero { .. }) { 4 } else { 5 }, 24)
        }
    };
    out.write_all(&u32::to_le_bytes(kind))?;
    out.write_all(&(len as u32).to_le_bytes())?;
    match record {
        LabelHistory { ctx, publications } => {
            out.write_all(&ctx.to_le_bytes())?;
            out.write_all(&(publications.len() as u32).to_le_bytes())?;
            for p in publications {
                out.write_all(&p.videoout.to_le_bytes())?;
                out.write_all(&p.binding.slots.to_le_bytes())?;
                out.write_all(&p.binding.base.to_le_bytes())?;
                out.write_all(&u32::from(p.published).to_le_bytes())?;
            }
            Ok(())
        }
        Message(b) | Expected(b) | Ordered(b) => out.write_all(b),
        Page { id, offset, bytes } => {
            out.write_all(&u64::from(*id).to_le_bytes())?;
            out.write_all(&offset.to_le_bytes())?;
            out.write_all(bytes)
        }
        Zero { id, offset, len } | Same { id, offset, len } => {
            out.write_all(&u64::from(*id).to_le_bytes())?;
            out.write_all(&offset.to_le_bytes())?;
            out.write_all(&len.to_le_bytes())
        }
    }
}

/// Bounded record reader for both legacy (flags=0) and streamed (flags=1)
/// dumps. Page allocations move directly to the caller. The budget charges
/// encoded bytes and expanded ZERO/SAME ranges, preventing compressed input
/// from allocating an unbounded admission image. Legacy limits always apply.
pub struct RecordReader<R> {
    input: R,
    pub streamed: bool,
    pub version: u32,
    remaining: u64,
}
impl<R: std::io::Read> RecordReader<R> {
    pub fn new(mut input: R, budget: u64) -> Result<Self, Fault> {
        let mut h = [0; 16];
        input.read_exact(&mut h).map_err(dump_io)?;
        let version = u32::from_le_bytes(h[8..12].try_into().unwrap());
        if &h[..8] != b"OPGPDUMP" || !matches!(version, 1 | 2) {
            return Err(Fault::BadMessage("dump header/version".into()));
        }
        let flags = u32::from_le_bytes(h[12..].try_into().unwrap());
        if flags > 1 || version == 2 && flags != 1 {
            return Err(Fault::BadMessage("dump flags".into()));
        }
        let limit = if flags == 0 {
            budget.min(MAX_DUMP as u64)
        } else {
            budget
        };
        let remaining = limit
            .checked_sub(16)
            .ok_or_else(|| Fault::BadMessage("dump byte budget".into()))?;
        Ok(Self {
            input,
            streamed: flags == 1,
            version,
            remaining,
        })
    }
    fn charge(&mut self, n: u64) -> Result<(), Fault> {
        self.remaining = self
            .remaining
            .checked_sub(n)
            .ok_or_else(|| Fault::BadMessage("dump byte budget".into()))?;
        Ok(())
    }
    pub fn next_record(&mut self) -> Result<Option<WindowRecord>, Fault> {
        use WindowRecord::*;
        let mut h = [0; 8];
        // read_exact handles Interrupted; distinguish clean EOF from a partial header.
        match self.input.read_exact(&mut h[..1]) {
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            result => result.map_err(dump_io)?,
        }
        self.input.read_exact(&mut h[1..]).map_err(dump_io)?;
        let kind = u32::from_le_bytes(h[..4].try_into().unwrap());
        let len = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
        let valid = match kind {
            1 | 3 | 6 => {
                (kind != 6 || self.streamed)
                    && (16..=if self.streamed {
                        crate::vhost::MAX_COMMAND
                    } else {
                        MAX_DUMP
                    })
                        .contains(&len)
            }
            2 => {
                if self.streamed {
                    (17..=16 + WINDOW_PAGE).contains(&len)
                } else {
                    len >= 16 && len <= MAX_DUMP
                }
            }
            4 | 5 => self.streamed && len == 24,
            7 => self.version == 2 && (8..=88).contains(&len) && (len - 8) % 20 == 0,
            _ => false,
        };
        if !valid {
            return Err(Fault::BadMessage("dump record kind/length".into()));
        }
        self.charge(8 + len as u64)?;
        if kind == 7 {
            let mut bytes = vec![0; len];
            self.input.read_exact(&mut bytes).map_err(dump_io)?;
            let mut p = Read(&bytes);
            let ctx = p.u32()?;
            let count = p.u32()? as usize;
            if count != (len - 8) / 20 {
                return Err(Fault::BadMessage("dump label history count".into()));
            }
            let mut publications = Vec::new();
            let mut ports = std::collections::BTreeSet::new();
            for _ in 0..count {
                let entry = crate::display::LabelPublication {
                    videoout: p.u32()?,
                    binding: crate::display::LabelBinding {
                        slots: p.u32()?,
                        base: p.u64()?,
                    },
                    published: u16::try_from(p.u32()?)
                        .map_err(|_| Fault::BadMessage("dump label mask".into()))?,
                };
                entry.validate()?;
                if !ports.insert(entry.videoout) {
                    return Err(Fault::BadMessage("duplicate dump label port".into()));
                }
                publications.push(entry);
            }
            return Ok(Some(LabelHistory { ctx, publications }));
        }
        if matches!(kind, 1 | 3 | 6) {
            let mut bytes = vec![0; len];
            self.input.read_exact(&mut bytes).map_err(dump_io)?;
            header(&bytes)?;
            return Ok(Some(match kind {
                1 => Message(bytes),
                3 => Expected(bytes),
                _ => Ordered(bytes),
            }));
        }
        let mut fields = [0; 16];
        self.input.read_exact(&mut fields).map_err(dump_io)?;
        let mut p = Read(&fields);
        let id = u32::try_from(p.u64()?)
            .map_err(|_| Fault::BadMessage("backing id exceeds v1 MAP field".into()))?;
        let offset = p.u64()?;
        let n = if kind == 2 {
            (len - 16) as u64
        } else {
            let mut bytes = [0; 8];
            self.input.read_exact(&mut bytes).map_err(dump_io)?;
            u64::from_le_bytes(bytes)
        };
        if (n == 0 && self.streamed)
            || offset.checked_add(n).is_none()
            || kind == 4 && n > WINDOW_PAGE as u64
        {
            return Err(Fault::BadMessage("dump range length/overflow".into()));
        }
        Ok(Some(match kind {
            2 => {
                let mut bytes = vec![0; len - 16];
                self.input.read_exact(&mut bytes).map_err(dump_io)?;
                Page { id, offset, bytes }
            }
            4 | 5 => {
                self.charge(n)?;
                if kind == 4 {
                    Zero { id, offset, len: n }
                } else {
                    Same { id, offset, len: n }
                }
            }
            _ => unreachable!(),
        }))
    }
}
fn dump_io(e: std::io::Error) -> Fault {
    Fault::BadMessage(format!("dump I/O: {e}"))
}
/// Read a context window with the default capture budget. Consumers that select
/// a different capture budget should use RecordReader with that same limit.
pub fn read_window(
    path: impl AsRef<std::path::Path>,
    mut callback: impl FnMut(WindowRecord) -> Result<(), Fault>,
) -> Result<(), Fault> {
    let input = std::io::BufReader::new(std::fs::File::open(path).map_err(dump_io)?);
    let mut reader = RecordReader::new(input, 4 * 1024 * 1024 * 1024)?;
    if !reader.streamed {
        return Err(Fault::BadMessage("expected streamed dump".into()));
    }
    while let Some(record) = reader.next_record()? {
        callback(record)?;
    }
    Ok(())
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
/// Validate the complete CREATE before an offline snapshot replaces a context.
pub(crate) fn create_context(bytes: &[u8]) -> Result<u32, Fault> {
    let (ty, mut b) = header(bytes)?;
    if ty != 0x10 {
        return Err(Fault::BadMessage("expected CREATE".into()));
    }
    let ctx = b.u32()?;
    let _pid = b.u32()?;
    let platform = b.u32()?;
    b.done()?;
    if platform != 0 {
        return Err(Fault::BadMessage(
            "only Orbis/GNM contexts are supported".into(),
        ));
    }
    Ok(ctx)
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
pub fn register_message(ctx: u32, r: &crate::display::Registration, seq: u32) -> Vec<u8> {
    let mut b = Vec::new();
    put32(&mut b, ctx);
    put32(&mut b, r.videoout);
    put32(&mut b, r.index);
    put64(&mut b, r.va);
    for value in [r.width, r.height, r.pitch, r.format, r.tiling] {
        put32(&mut b, value);
    }
    message(0x40, seq, &b)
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

pub fn doorbell_message(ctx: u32, queue: u32, wptr: u32, seq: u32) -> Vec<u8> {
    let mut b = Vec::new();
    put32(&mut b, ctx);
    put32(&mut b, queue);
    put32(&mut b, wptr);
    message(0x33, seq, &b)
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
            let ctx = create_context(bytes)?;
            runtime.create(ctx)?;
        }
        0x11 => {
            let ctx = b.u32()?;
            b.done()?;
            if let Some(engine) = &mut runtime.lane.draws {
                if engine.mode == crate::draw::GpuMode::Resident {
                    engine.flush_for("context_destroy", &runtime.device.mappings, backing)?;
                }
            }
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
            if let Some(engine) = &mut runtime.lane.draws {
                if engine.mode == crate::draw::GpuMode::Resident {
                    engine.flush_for("mapping_change", &runtime.device.mappings, backing)?;
                }
            }
            runtime.device.mappings.map(ctx, m)?;
        }
        0x21 | 0x22 => {
            let ctx = b.u32()?;
            let va = b.u64()?;
            let size = b.u64()?;
            let attr = if ty == 0x22 { Some(b.u32()?) } else { None };
            b.done()?;
            let revokes_authority = runtime.device.mappings.entries(ctx)?.iter().any(|map| {
                let access = crate::GPU_READ | crate::GPU_WRITE;
                map.attr & access & !attr.unwrap_or(0) != 0
                    && map.va < va.saturating_add(size)
                    && va < map.va + map.size
            });
            if let Some(engine) = &mut runtime.lane.draws {
                if engine.mode == crate::draw::GpuMode::Resident {
                    engine.flush_for("mapping_change", &runtime.device.mappings, backing)?;
                }
            }
            if let Some(attr) = attr {
                runtime.device.mappings.attr(ctx, va, size, attr)?;
            } else {
                runtime.device.mappings.unmap(ctx, va, size)?;
            }
            // READ (kernel/sys/compat/orbis/dev/gc/gc_exec.c:458): revocation
            // retires exports through UNMAP.
            // Drop payload and import metadata immediately after any confirmed
            // loss of GPU authority, including in an inactive context.
            if revokes_authority {
                if let Some(engine) = &mut runtime.lane.draws {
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
        0x32 => {
            // SPEC QUEUE_MAP; field validation is the runtime's (compute_queue.rs).
            let ctx = b.u32()?;
            let map = crate::compute_queue::QueueMap {
                queue: b.u32()?,
                pipe: b.u32()?,
                slot: b.u32()?,
                priority: b.u32()?,
                ring_log2: b.u32()?,
                ring_va: b.u64()?,
                rptr_va: b.u64()?,
                doorbell_va: b.u64()?,
            };
            b.done()?;
            runtime.queue_map(ctx, map)?;
        }
        0x33 => {
            let ctx = b.u32()?;
            let queue = b.u32()?;
            let wptr = b.u32()?;
            b.done()?;
            runtime.queue_doorbell(ctx, queue, wptr)?;
        }
        0x34 => {
            let ctx = b.u32()?;
            let queue = b.u32()?;
            b.done()?;
            runtime.queue_unmap(ctx, queue)?;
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
            if count > 128 {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "opgpu-window-reader-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }
    fn window(records: &[WindowRecord]) -> Vec<u8> {
        let mut bytes = b"OPGPDUMP".to_vec();
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        for record in records {
            write_window_record(&mut bytes, record).unwrap();
        }
        bytes
    }
    #[test]
    fn v1_round_trip_stays_flags_zero_and_rejects_window_flags() {
        let dump = Dump {
            records: vec![
                Record::Message(create_message(7, 42, 1)),
                Record::Page {
                    id: 9,
                    offset: 12,
                    bytes: vec![1, 2, 3],
                },
                Record::Expected(message(0x51, 2, &[0; 12])),
            ],
        };
        let bytes = dump.encode();
        assert_eq!(&bytes[12..16], &0u32.to_le_bytes());
        assert_eq!(Dump::decode(&bytes).unwrap().encode(), bytes);
        let mut flags = bytes;
        flags[12..16].copy_from_slice(&1u32.to_le_bytes());
        assert!(Dump::decode(&flags).is_err());
        assert!(Dump::decode(&window(&[])).is_err());
    }
    #[test]
    fn read_window_streams_all_record_kinds_and_propagates_callback_errors() {
        use WindowRecord::*;
        let records = vec![
            Ordered(message(0x41, 1, &[0; 12])),
            LabelHistory {
                ctx: 1,
                publications: vec![crate::display::LabelPublication {
                    videoout: 0,
                    binding: crate::display::LabelBinding {
                        base: 0x1000,
                        slots: 16,
                    },
                    published: 0x8001,
                }],
            },
            Message(create_message(1, 42, 2)),
            Page {
                id: 9,
                offset: 0,
                bytes: vec![0xaa; WINDOW_PAGE],
            },
            Zero {
                id: 9,
                offset: WINDOW_PAGE as u64,
                len: WINDOW_PAGE as u64,
            },
            Same {
                id: 9,
                offset: (2 * WINDOW_PAGE) as u64,
                len: (4 * WINDOW_PAGE) as u64,
            },
            Expected(message(0x51, 3, &[0; 12])),
        ];
        let path = path();
        std::fs::write(&path, window(&records)).unwrap();
        let mut actual = Vec::new();
        read_window(&path, |r| {
            actual.push(r);
            Ok(())
        })
        .unwrap();
        assert_eq!(actual, records);
        assert!(read_window(&path, |_| Err(Fault::BadMessage("callback refused".into()))).is_err());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn read_window_rejects_truncation_unknown_kinds_and_unbounded_records() {
        let path = path();
        let bytes = window(&[WindowRecord::Page {
            id: 9,
            offset: 0,
            bytes: vec![0xaa; 32],
        }]);
        for len in 0..bytes.len() {
            if len == 16 {
                continue;
            } // An empty, complete stream has no records.
            std::fs::write(&path, &bytes[..len]).unwrap();
            assert!(
                read_window(&path, |_| Ok(())).is_err(),
                "accepted truncation {len}"
            );
        }
        for (kind, len) in [
            (99u32, 0u32),
            (2, (17 + WINDOW_PAGE) as u32),
            (6, (crate::vhost::MAX_COMMAND + 1) as u32),
            (4, 25),
            (5, 16),
        ] {
            let mut bytes = window(&[]);
            bytes.extend(kind.to_le_bytes());
            bytes.extend(len.to_le_bytes());
            std::fs::write(&path, bytes).unwrap();
            assert!(read_window(&path, |_| Ok(())).is_err());
        }
        for (offset, len, kind) in [
            (u64::MAX, 1u64, 5u32),
            (0, 0, 5),
            (0, WINDOW_PAGE as u64 + 1, 4),
        ] {
            let mut bytes = window(&[]);
            bytes.extend(kind.to_le_bytes());
            bytes.extend(24u32.to_le_bytes());
            for field in [9u64, offset, len] {
                bytes.extend(field.to_le_bytes());
            }
            std::fs::write(&path, bytes).unwrap();
            assert!(read_window(&path, |_| Ok(())).is_err());
        }
        std::fs::write(&path, Dump::default().encode()).unwrap();
        assert!(read_window(&path, |_| Ok(())).is_err());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn label_history_is_versioned_and_rejects_corrupt_or_truncated_state() {
        use crate::display::{LabelBinding, LabelPublication};
        use std::io::Cursor;
        let record = WindowRecord::LabelHistory {
            ctx: 7,
            publications: vec![LabelPublication {
                videoout: 0,
                binding: LabelBinding {
                    base: 0x1000,
                    slots: 2,
                },
                published: 1,
            }],
        };
        let bytes = window(&[record]);
        for len in 17..bytes.len() {
            let mut reader = RecordReader::new(Cursor::new(&bytes[..len]), 4096).unwrap();
            assert!(reader.next_record().is_err(), "history truncation {len}");
        }
        for (offset, value) in [(28, 2u32), (32, 4), (36, 0), (48, 4), (48, 65536)] {
            let mut corrupt = bytes.clone();
            corrupt[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            let mut reader = RecordReader::new(Cursor::new(corrupt), 4096).unwrap();
            assert!(reader.next_record().is_err(), "history field {offset}");
        }
        let mut old = bytes.clone();
        old[8..12].copy_from_slice(&1u32.to_le_bytes());
        let mut reader = RecordReader::new(Cursor::new(old), 4096).unwrap();
        assert!(
            reader.next_record().is_err(),
            "v1 must reject the new record"
        );
        for version in [0u32, 3, u32::MAX] {
            let mut unknown = bytes.clone();
            unknown[8..12].copy_from_slice(&version.to_le_bytes());
            assert!(RecordReader::new(Cursor::new(unknown), 4096).is_err());
        }
        // Original spike streams remain valid, without any new history record.
        let mut old = window(&[WindowRecord::Message(create_message(7, 0, 1))]);
        old[8..12].copy_from_slice(&1u32.to_le_bytes());
        let mut reader = RecordReader::new(Cursor::new(old), 4096).unwrap();
        assert!(reader.next_record().unwrap().is_some());
        assert!(reader.next_record().unwrap().is_none());
        let mut duplicate = window(&[]);
        duplicate.extend(7u32.to_le_bytes());
        duplicate.extend(48u32.to_le_bytes());
        duplicate.extend(7u32.to_le_bytes());
        duplicate.extend(2u32.to_le_bytes());
        duplicate.extend(&bytes[32..52]);
        duplicate.extend(&bytes[32..52]);
        let mut reader = RecordReader::new(Cursor::new(duplicate), 4096).unwrap();
        assert!(reader.next_record().is_err());
    }
    #[test]
    fn streaming_budgets_charge_expansion_and_preserve_legacy_caps() {
        use std::io::Cursor;
        let bytes = window(&[WindowRecord::Same {
            id: 1,
            offset: 0,
            len: u64::MAX,
        }]);
        let mut reader = RecordReader::new(Cursor::new(bytes), 4096).unwrap();
        assert!(reader.next_record().is_err());
        for record in [
            WindowRecord::Zero {
                id: 1,
                offset: 0,
                len: WINDOW_PAGE as u64,
            },
            WindowRecord::Same {
                id: 1,
                offset: 0,
                len: WINDOW_PAGE as u64,
            },
        ] {
            let bytes = window(&[record]);
            let mut reader = RecordReader::new(Cursor::new(&bytes), bytes.len() as u64).unwrap();
            assert!(
                reader.next_record().is_err(),
                "expansion must fit the budget"
            );
            let mut reader =
                RecordReader::new(Cursor::new(bytes), 32 + 24 + WINDOW_PAGE as u64).unwrap();
            assert!(reader.next_record().unwrap().is_some());
        }
        // Reject a declared legacy record over MAX_DUMP before allocating it.
        let mut bytes = Dump::default().encode();
        bytes.extend(2u32.to_le_bytes());
        bytes.extend((MAX_DUMP as u32).to_le_bytes());
        let mut reader = RecordReader::new(Cursor::new(bytes), u64::MAX).unwrap();
        assert!(reader.next_record().is_err());
        for flags in [2u32, u32::MAX] {
            let mut bytes = Dump::default().encode();
            bytes[12..].copy_from_slice(&flags.to_le_bytes());
            assert!(RecordReader::new(Cursor::new(bytes), 4096).is_err());
        }
    }
    #[test]
    fn streaming_legacy_records_match_slice_decoder_without_copying_pages() {
        use std::io::Cursor;
        let bytes = Dump {
            records: vec![
                Record::Message(create_message(1, 2, 3)),
                Record::Page {
                    id: 4,
                    offset: 7,
                    bytes: vec![9; 2 * WINDOW_PAGE],
                },
                Record::Expected(message(0x51, 1, &[0; 12])),
            ],
        }
        .encode();
        let mut reader = RecordReader::new(Cursor::new(&bytes), u64::MAX).unwrap();
        assert!(!reader.streamed);
        for record in Dump::decode(&bytes).unwrap().records {
            let expected = match record {
                Record::Message(b) => WindowRecord::Message(b),
                Record::Page { id, offset, bytes } => WindowRecord::Page { id, offset, bytes },
                Record::Expected(b) => WindowRecord::Expected(b),
            };
            assert_eq!(reader.next_record().unwrap(), Some(expected));
        }
        assert_eq!(reader.next_record().unwrap(), None);
    }
}
