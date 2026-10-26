// SPDX-License-Identifier: BSD-2-Clause
//! Optional bounded IB observation through confirmed MAPs, before execution.
//! No guest CPU residency/protection or kernel PM4 reads are required.
use crate::{Backing, Runtime};
use opgpu_vhost::proto::{Header, Message};
use std::{collections::BTreeMap, fs::File, io::Write, path::PathBuf};

pub struct Capture {
    directory: PathBuf,
    manifest: File,
    pids: BTreeMap<u32, u32>,
    reserved: usize,
    records: usize,
    frame_saved: bool,
    rectangles: bool,
    rectangle_saved: [bool; 4],
    textures: bool,
    rectangle_attempts: usize,
    admitted: Vec<(crate::Ib, Vec<u8>)>,
    fault_files: usize,
}
impl Capture {
    pub fn new(directory: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&directory)?;
        let manifest = File::options()
            .write(true)
            .create_new(true)
            .open(directory.join("captures.jsonl"))?;
        Ok(Self {
            directory,
            manifest,
            pids: BTreeMap::new(),
            reserved: 0,
            records: 0,
            frame_saved: false,
            rectangles: false,
            rectangle_saved: [false; 4],
            textures: false,
            rectangle_attempts: 0,
            admitted: Vec::new(),
            fault_files: 0,
        })
    }
    pub fn select_rectangles(mut self) -> Self {
        self.rectangles = true;
        self
    }
    pub fn select_textures(mut self) -> Self {
        self.rectangles = true;
        self.textures = true;
        self
    }
    pub fn reset_contexts(&mut self) {
        self.pids.clear();
    }

    pub fn observe(
        &mut self,
        runtime: &Runtime,
        backing: &impl Backing,
        bytes: &[u8],
    ) -> std::io::Result<()> {
        let Ok(header) = Header::parse(bytes) else {
            return Ok(());
        };
        if header.ty == 0x10 && bytes.len() == 28 {
            self.pids.insert(
                u32::from_le_bytes(bytes[16..20].try_into().unwrap()),
                u32::from_le_bytes(bytes[20..24].try_into().unwrap()),
            );
        }
        if header.ty == 0x11 && bytes.len() == 20 {
            self.pids
                .remove(&u32::from_le_bytes(bytes[16..20].try_into().unwrap()));
        }
        let Some(Ok((
            _,
            Message::Submit {
                ctx,
                queue,
                submit_id,
                flip_token,
                packets,
            },
        ))) = Message::parse(bytes)
        else {
            return Ok(());
        };
        // Keep only this submit's bounded admission evidence. The old 512-KiB
        // file budget must not erase the evidence for a later live-only fault.
        // These bytes never feed execution: GPU writes to a later IB still take
        // effect at its ordinary ordered fetch.
        self.admitted.clear();
        let mut remaining = 16 * 1024 * 1024;
        for ib in &packets {
            let n = ib.dwords as usize * 4;
            if n == 0 || n > 4 * 1024 * 1024 || n > remaining {
                continue;
            }
            let mut data = vec![0; n];
            if runtime
                .mappings
                .read(backing, ctx, ib.va, &mut data)
                .is_ok()
            {
                remaining -= n;
                self.admitted.push((
                    crate::Ib {
                        va: ib.va,
                        dwords: ib.dwords,
                        kind: ib.kind,
                    },
                    data,
                ));
            }
        }
        if !self.frame_saved && !self.rectangles {
            let submit = crate::Submit {
                ctx,
                queue,
                submit_id,
                flip_token,
                flags: 0,
                ibs: packets
                    .iter()
                    .map(|ib| crate::Ib {
                        va: ib.va,
                        dwords: ib.dwords,
                        kind: ib.kind,
                    })
                    .collect(),
            };
            if let Some(dump) = draw_frame(runtime, backing, &submit) {
                let mut file = File::options()
                    .write(true)
                    .create_new(true)
                    .open(self.directory.join("draw-frame.opgpdump"))?;
                file.write_all(&dump.encode())?;
                self.frame_saved = true;
            }
        }
        let selected = if self.textures { 4 } else { 2 };
        if self.rectangles
            && self.rectangle_attempts < 128
            && !self.rectangle_saved[..selected].iter().all(|v| *v)
        {
            let submit = crate::Submit {
                ctx,
                queue,
                submit_id,
                flip_token,
                flags: 0,
                ibs: packets
                    .iter()
                    .map(|ib| crate::Ib {
                        va: ib.va,
                        dwords: ib.dwords,
                        kind: ib.kind,
                    })
                    .collect(),
            };
            let classes = rectangle_classes(runtime, backing, &submit, self.textures);
            if (0..selected).any(|n| classes[n] && !self.rectangle_saved[n]) {
                self.rectangle_attempts += 1;
                let mut manifest = File::options()
                    .append(true)
                    .create(true)
                    .open(self.directory.join("dependency-captures.jsonl"))?;
                match snapshot_submit(runtime, backing, &submit) {
                    Ok(dump) => {
                        let encoded = dump.encode();
                        for (n, name) in ["draw-strip-auto.opgpdump", "draw-strip-offset2.opgpdump", "draw-textured-67.opgpdump", "draw-textured-341.opgpdump"].iter().take(selected).enumerate() {
                            if classes[n] && !self.rectangle_saved[n] {
                                let mut file = File::options().write(true).create_new(true).open(self.directory.join(name))?;
                                file.write_all(&encoded)?;
                                self.rectangle_saved[n] = true;
                                writeln!(manifest, "{{\"dependency_capture\":\"{name}\",\"ctx\":{ctx},\"submit_id\":{submit_id},\"flip_token\":{flip_token},\"bytes\":{}}}", encoded.len())?;
                            }
                        }
                    }
                    Err(reason) => writeln!(manifest, "{{\"dependency_capture_error\":\"{reason}\",\"ctx\":{ctx},\"submit_id\":{submit_id}}}")?,
                }
            }
        }
        for (index, ib) in packets.iter().enumerate() {
            if self.records == 4096 {
                break;
            }
            let size = ib.dwords as usize * 4;
            let n = size.min(65536).min(524288 - self.reserved);
            self.reserved += n;
            let record = self.records;
            self.records += 1;
            let mut data = vec![0; n];
            let available = n != 0
                && runtime
                    .mappings
                    .read(backing, ctx, ib.va, &mut data)
                    .is_ok();
            let name = format!("ib-{record:04}.bin");
            let file = if available {
                let mut file = File::options()
                    .write(true)
                    .create_new(true)
                    .open(self.directory.join(&name))?;
                file.write_all(&data)?;
                format!("\"{name}\"")
            } else {
                "null".into()
            };
            let pid = self.pids.get(&ctx).copied().unwrap_or(0);
            writeln!(self.manifest,
                "{{\"pid\":{pid},\"ctx\":{ctx},\"request_seq\":{},\"submit_id\":{submit_id},\"queue\":{queue},\"flip_token\":{flip_token},\"index\":{index},\"address\":{},\"kind\":{},\"size\":{size},\"captured\":{n},\"recovered\":{},\"complete\":{},\"truncated\":{},\"file\":{file}}}",
                header.seq, ib.va, ib.kind, if available { n } else { 0 }, available, n < size)?;
        }
        Ok(())
    }

    /// At most eight faults, three <=4-MiB IB copies each, mode 0600. Raw bytes
    /// stay under the explicitly selected run directory, never in a log or git.
    pub fn fault(&mut self, fault: &crate::executor::IbFault) -> std::io::Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        if self.fault_files == 8 {
            return Ok(());
        }
        if fault.consumed.len() > 4 * 1024 * 1024
            || fault
                .reread
                .as_ref()
                .is_ok_and(|b| b.len() > 4 * 1024 * 1024)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "fault IB exceeds capture bound",
            ));
        }
        let n = self.fault_files;
        self.fault_files += 1;
        let admission = self
            .admitted
            .iter()
            .find(|(ib, _)| *ib == fault.ib)
            .map(|(_, b)| b.as_slice());
        let hash = |bytes: &[u8]| {
            bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
            })
        };
        for (phase, data) in [
            ("admission", admission),
            ("consumed", Some(fault.consumed.as_slice())),
            ("reread", fault.reread.as_ref().ok().map(Vec::as_slice)),
        ] {
            if let Some(data) = data {
                let mut file = File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(self.directory.join(format!("fault-{n:02}-{phase}.bin")))?;
                file.write_all(data)?;
            }
        }
        let mut manifest = File::options()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(self.directory.join("ib-faults.jsonl"))?;
        let optional_hash = |data: Option<&[u8]>| {
            data.map(|b| format!("\"{:016x}\"", hash(b)))
                .unwrap_or_else(|| "null".into())
        };
        let segments: Vec<_> = fault
            .segments
            .iter()
            .map(|(id, off, len)| format!("[{id},{off},{len}]"))
            .collect();
        writeln!(manifest, "{{\"fault\":{n},\"ctx\":{},\"submit_id\":{},\"root_index\":{},\"depth\":{},\"va\":{},\"dwords\":{},\"packet_offset\":{},\"admission_fnv1a64\":{},\"consumed_fnv1a64\":\"{:016x}\",\"reread_fnv1a64\":{},\"segments\":[{}]}}", fault.ctx, fault.submit_id, fault.root_index, fault.depth, fault.ib.va, fault.ib.dwords, fault.packet_offset, optional_hash(admission), hash(&fault.consumed), optional_hash(fault.reread.as_ref().ok().map(Vec::as_slice)), segments.join(","))?;
        Ok(())
    }
}

/// Selection uses the effective pre-submit shadow and packet state. No code
/// identity, process name or shader substitution participates in the selector.
fn rectangle_classes(
    runtime: &Runtime,
    backing: &impl Backing,
    submit: &crate::Submit,
    textures: bool,
) -> [bool; 4] {
    use opgpu_drawstate::state::{self, DrawKind, DrawPacket, PacketState};
    use opgpu_pm4::{Item, Walker};
    let Some(initial) = runtime.state(submit.ctx) else {
        return [false; 4];
    };
    let mut regs = initial.regs.clone();
    let mut packets = PacketState {
        num_instances: initial.instances,
        index_type: initial.index_type,
        index_base: initial.index_base,
        ..Default::default()
    };
    let mut found = [false; 4];
    // A nested IB requires an ordered recursive capture walker; refuse that
    // selection rather than silently claiming a complete dependency snapshot.
    for ib in &submit.ibs {
        if ib.dwords > 65536 {
            return [false; 4];
        }
        let mut bytes = vec![0; ib.dwords as usize * 4];
        if runtime
            .mappings
            .read(backing, submit.ctx, ib.va, &mut bytes)
            .is_err()
        {
            return [false; 4];
        }
        for item in Walker::new(&bytes, ib.va) {
            if regs.apply(&item).is_err() {
                return [false; 4];
            }
            if let Item::Type3 { header, ref op, .. } = item {
                if matches!(op, opgpu_pm4::packet::Op::Jump(_)) {
                    return [false; 4];
                }
                use opgpu_pm4::packet::Op;
                match *op {
                    Op::NumInstances { count } => packets.num_instances = Some(count),
                    Op::IndexType { value } => packets.index_type = Some(value),
                    Op::IndexBase { addr } => packets.index_base = Some(addr),
                    Op::IndexBufferSize { count } => packets.index_buffer_size = Some(count),
                    _ => (),
                }
                if let Some(draw) = DrawPacket::from_op(header, op) {
                    let d = state::derive(&regs, &packets, draw);
                    if d.primitive_type == 6 && !d.targets.is_empty() {
                        found[0] |= matches!(draw.kind, DrawKind::Auto) && draw.count == 4;
                        found[1] |=
                            matches!(draw.kind, DrawKind::IndexOffset2 { .. }) && draw.count == 30;
                        if textures {
                            if let Some(ps) = d.shader(opgpu_drawstate::state::Stage::Ps) {
                                if let Ok(p) = crate::draw::read_program(
                                    &runtime.mappings,
                                    backing,
                                    submit.ctx,
                                    ps.addr,
                                ) {
                                    if p.insts
                                        .iter()
                                        .any(|(_, i)| i.format == opgpu_gcn::decode::Format::Mimg)
                                    {
                                        found[2] |= p.extent() == 67;
                                        found[3] |= p.extent() == 341;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    found
}

/// Capture the complete bounded MAP snapshot, including buffers addressed by
/// dynamically loaded descriptors and fetch subroutines. Original permissions,
/// backing offsets and aliases survive. This deliberately overcaptures reads;
/// it never infers resources from V# origin or grants an uncaptured permission.
fn snapshot_submit(
    runtime: &Runtime,
    backing: &impl Backing,
    submit: &crate::Submit,
) -> Result<crate::dump::Dump, &'static str> {
    use crate::{
        dump::{self, Dump, Record},
        Ib, Map, Submit, GPU_READ,
    };
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes, Window};
    let initial = runtime.state(submit.ctx).ok_or("missing_context")?;
    let maps = runtime
        .mappings
        .entries(submit.ctx)
        .map_err(|_| "missing_maps")?;
    let size: u64 = maps.iter().map(|m| m.size).sum();
    if size > 256 * 1024 * 1024 || maps.len() > 65536 {
        return Err("snapshot_budget");
    }
    let mut records = vec![Record::Message(dump::create_message(submit.ctx, 0, 1))];
    let mut ranges: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
    for m in maps {
        records.push(Record::Message(dump::map_message(submit.ctx, m, 1)));
        ranges
            .entry(m.backing)
            .or_default()
            .push((m.backing_offset, m.backing_offset + m.size));
    }
    for (id, mut spans) in ranges {
        spans.sort_unstable();
        let mut merged: Vec<(u64, u64)> = vec![];
        for (lo, hi) in spans {
            if let Some(last) = merged.last_mut().filter(|last| lo <= last.1) {
                last.1 = last.1.max(hi);
            } else {
                merged.push((lo, hi));
            }
        }
        for (lo, hi) in merged {
            for offset in (lo..hi).step_by(16384) {
                let mut bytes = vec![0; (hi - offset).min(16384) as usize];
                backing
                    .check(id, offset, bytes.len(), false)
                    .map_err(|_| "snapshot_backing")?;
                backing
                    .read(id, offset, &mut bytes)
                    .map_err(|_| "snapshot_backing")?;
                records.push(Record::Page { id, offset, bytes });
            }
        }
    }
    let mut seed = Vec::new();
    for window in Window::ALL {
        let (op, base) = match window {
            Window::Context => (opcode::SET_CONTEXT_REG, 0xa000),
            Window::Sh => (opcode::SET_SH_REG, 0x2c00),
            Window::Uconfig => (opcode::SET_UCONFIG_REG, 0xc000),
            Window::Config => (opcode::SET_CONFIG_REG, 0x2000),
        };
        for (r, v) in initial.regs.iter(window) {
            seed.extend([pkt3(op, 1, false), r - base, v]);
        }
    }
    if let Some(n) = initial.instances {
        seed.extend([pkt3(opcode::NUM_INSTANCES, 0, false), n]);
    }
    if let Some(n) = initial.index_type {
        seed.extend([pkt3(opcode::INDEX_TYPE, 0, false), n]);
    }
    if let Some(va) = initial.index_base {
        seed.extend([
            pkt3(opcode::INDEX_BASE, 1, false),
            va as u32,
            (va >> 32) as u32,
        ]);
    }
    if let Some(n) = initial.index_buffer_size {
        seed.extend([pkt3(opcode::INDEX_BUFFER_SIZE, 0, false), n]);
    }
    if seed.is_empty() {
        seed.extend([pkt3(opcode::NOP, 0, false), 0]);
    }
    let bytes = to_bytes(&seed);
    let size = bytes.len() as u64;
    let va = (0..65536u64)
        .map(|n| (1u64 << 40) - (n + 1) * 262144)
        .find(|&va| {
            maps.iter()
                .all(|m| va + size <= m.va || va >= m.va + m.size)
        })
        .ok_or("seed_va")?;
    let id = (0..=maps.len() as u32)
        .find(|id| maps.iter().all(|m| m.backing != *id))
        .ok_or("seed_backing")?;
    records.push(Record::Message(dump::map_message(
        submit.ctx,
        &Map {
            va,
            size,
            attr: GPU_READ,
            backing: id,
            backing_offset: 0,
        },
        1,
    )));
    records.push(Record::Page {
        id,
        offset: 0,
        bytes,
    });
    records.push(Record::Message(dump::submit_message(
        &Submit {
            ctx: submit.ctx,
            queue: submit.queue,
            submit_id: 0,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va,
                dwords: seed.len() as u32,
                kind: 0,
            }],
        },
        1,
    )));
    records.push(Record::Message(dump::submit_message(submit, 2)));
    Ok(Dump { records })
}

/// A bounded private replay of the first direct draw submit. This deliberately captures
/// dependencies, not just IB bytes: code, embedded constants, labels and colour surfaces.
/// It is not a general resource tracker (indirect IBs, image/LDS and fetch calls need one).
fn draw_frame(
    runtime: &Runtime,
    backing: &impl Backing,
    submit: &crate::Submit,
) -> Option<crate::dump::Dump> {
    use crate::{
        dump::{self, Dump, Record},
        Map,
    };
    use opgpu_drawstate::state::{self, DrawPacket, PacketState};
    use opgpu_pm4::{packet::Op, Item, Walker};
    use std::collections::BTreeSet;
    let mut pages = BTreeSet::new();
    let mut add = |va: u64, size: u64| -> Option<()> {
        if size == 0 || size > 48 * 1024 * 1024 {
            return None;
        }
        let end = va.checked_add(size)?;
        if end > 1 << 40 {
            return None;
        }
        for page in (va & !16383..end).step_by(16384) {
            pages.insert(page);
        }
        (pages.len() < 3072).then_some(())
    };
    // Use the same installed CP image and pre-submit shadow as execution.
    let mut regs = runtime.state(submit.ctx)?.regs.clone();
    let mut packets = PacketState::default();
    let mut found = false;
    for ib in &submit.ibs {
        add(ib.va, u64::from(ib.dwords) * 4)?;
        if ib.dwords > 16384 {
            return None;
        }
        let mut bytes = vec![0; ib.dwords as usize * 4];
        runtime
            .mappings
            .read(backing, submit.ctx, ib.va, &mut bytes)
            .ok()?;
        for item in Walker::new(&bytes, ib.va) {
            regs.apply(&item).ok()?;
            if let Item::Type3 { op, .. } = item {
                match op {
                    Op::NumInstances { count } => packets.num_instances = Some(count),
                    Op::IndexType { value } => packets.index_type = Some(value),
                    Op::EndOfPipe(e) => add(e.addr, 8)?,
                    Op::WriteData(w) => add(w.addr(), w.data.len() as u64 * 4)?,
                    Op::Jump(_) => return None,
                    _ => (),
                }
            }
            let draw = match item {
                Item::Type3 { header, ref op, .. } => DrawPacket::from_op(header, op),
                _ => None,
            };
            if let Some(draw) = draw {
                let d = state::derive(&regs, &packets, draw);
                found = true;
                for s in &d.shaders {
                    add(s.addr, 256)?;
                    // User pointer / inline V# base candidates: capture only readable
                    // pages. Absent candidates are not substituted into replay memory.
                    for pair in s.user_data.windows(2) {
                        let va = u64::from(pair[0]) | (u64::from(pair[1] & 0xffff) << 32);
                        if va != 0 && va < 1 << 40 {
                            add(va, 4)?;
                        }
                    }
                }
                for t in &d.targets {
                    let r = opgpu_surface::resolve::color_target(
                        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                        t,
                    )
                    .ok()?;
                    add(r.base, r.bytes)?;
                }
            }
        }
    }
    if !found {
        return None;
    }
    let mut records = vec![Record::Message(dump::create_message(submit.ctx, 0, 1))];
    for (id, va) in pages.into_iter().enumerate() {
        let mut bytes = vec![0; 16384];
        if runtime
            .mappings
            .read(backing, submit.ctx, va, &mut bytes)
            .is_err()
        {
            continue;
        }
        let original = runtime
            .mappings
            .entries(submit.ctx)
            .ok()?
            .iter()
            .find(|m| m.va <= va && va + 16384 <= m.va + m.size)?;
        let map = Map {
            va,
            size: 16384,
            attr: original.attr,
            backing: id as u32,
            backing_offset: 0,
        };
        records.push(Record::Message(dump::map_message(submit.ctx, &map, 1)));
        records.push(Record::Page {
            id: id as u32,
            offset: 0,
            bytes,
        });
    }
    records.push(Record::Message(dump::submit_message(submit, 2)));
    Some(Dump { records })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dump, Ib, Map, PageImages, Submit, GPU_READ};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn mapped_capture_is_bounded_records_missing_bytes_and_never_writes_empty_files() {
        let directory = std::env::temp_dir().join(format!(
            "opgpu-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut capture = Capture::new(directory.clone()).unwrap();
        let mut runtime = Runtime::default();
        runtime.create(1).unwrap();
        runtime
            .mappings
            .map(
                1,
                Map {
                    va: 0x10000,
                    size: 131072,
                    attr: GPU_READ,
                    backing: 9,
                    backing_offset: 0,
                },
            )
            .unwrap();
        let mut pages = PageImages::default();
        pages.insert(9, 0, vec![0xa5; 131072]).unwrap();
        capture
            .observe(&runtime, &pages, &dump::create_message(1, 456, 1))
            .unwrap();
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![
                Ib {
                    va: 0x10000,
                    dwords: 32768,
                    kind: 0
                };
                128
            ],
        };
        capture
            .observe(&runtime, &pages, &dump::submit_message(&submit, 2))
            .unwrap();
        assert_eq!(capture.reserved, 524288);
        assert_eq!(capture.records, 128);
        let manifest = std::fs::read_to_string(directory.join("captures.jsonl")).unwrap();
        assert_eq!(manifest.lines().count(), 128);
        assert_eq!(manifest.matches("\"file\":null").count(), 120);
        assert!(manifest.lines().all(|line| line.contains("\"pid\":456")));
        let files: Vec<_> = std::fs::read_dir(&directory)
            .unwrap()
            .map(Result::unwrap)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "bin"))
            .collect();
        assert_eq!(files.len(), 8);
        for file in files {
            assert_eq!(std::fs::read(file.path()).unwrap(), vec![0xa5; 65536]);
        }
        // A late fault survives both ordinary observation limits. Its admission,
        // consumed and changed current bytes are separate, bounded evidence.
        capture.records = 4096;
        capture
            .observe(&runtime, &pages, &dump::submit_message(&submit, 3))
            .unwrap();
        let fault = crate::executor::IbFault {
            ctx: 1,
            submit_id: 1,
            root_index: 5,
            depth: 0,
            ib: submit.ibs[0],
            packet_offset: 5244,
            consumed: vec![0x11; 131072],
            reread: Ok(vec![0x22; 131072]),
            segments: vec![(9, 0, 131072)],
        };
        for _ in 0..9 {
            capture.fault(&fault).unwrap();
        }
        assert_eq!(
            std::fs::read(directory.join("fault-00-admission.bin")).unwrap(),
            vec![0xa5; 131072]
        );
        assert_eq!(
            std::fs::read(directory.join("fault-00-consumed.bin")).unwrap(),
            fault.consumed
        );
        assert_eq!(
            std::fs::read(directory.join("fault-00-reread.bin")).unwrap(),
            *fault.reread.as_ref().unwrap()
        );
        let faults = std::fs::read_to_string(directory.join("ib-faults.jsonl")).unwrap();
        assert_eq!(faults.lines().count(), 8);
        assert!(!directory.join("fault-08-consumed.bin").exists());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(directory.join("fault-00-consumed.bin"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        drop(capture);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn revoked_mapping_has_metadata_without_a_binary() {
        let directory = std::env::temp_dir().join(format!(
            "opgpu-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut capture = Capture::new(directory.clone()).unwrap();
        let mut runtime = Runtime::default();
        runtime.create(1).unwrap();
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: 0x10000,
                dwords: 4,
                kind: 0,
            }],
        };
        capture
            .observe(
                &runtime,
                &PageImages::default(),
                &dump::submit_message(&submit, 1),
            )
            .unwrap();
        let manifest = std::fs::read_to_string(directory.join("captures.jsonl")).unwrap();
        assert!(manifest.contains("\"recovered\":0,\"complete\":false"));
        assert!(manifest.contains("\"file\":null"));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        drop(capture);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
