// SPDX-License-Identifier: BSD-2-Clause
//! Independent opt-in diagnostics. Never flush, retry, change mode, or supply
//! execution bytes. CPU reads and IB loads are observed at their use points;
//! imported resources are explicitly labelled as fault-boundary observations.
use crate::{
    dump::{self, Record},
    executor::State,
    Backing, Fault, Ib, Mappings, Submit,
};
use std::{
    cell::RefCell,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

const MIB: usize = 1024 * 1024;
const TRACE_BYTES: usize = 16 * MIB;
const TRACE_RECORDS: usize = 16384;
const MAX_FAULTS: usize = 8;

#[derive(Default)]
pub(crate) struct FaultDump {
    initialized: bool,
    directory: Option<PathBuf>,
    remaining: usize,
    faults: usize,
}
impl FaultDump {
    pub(crate) fn begin(&mut self) -> Option<RefCell<Trace>> {
        if !self.initialized {
            self.initialized = true;
            self.directory = std::env::var_os("OPGPU_FAULT_DUMP")
                .filter(|s| !s.is_empty())
                .map(Into::into);
            self.remaining = std::env::var("OPGPU_FAULT_DUMP_BYTES")
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(512 * MIB)
                .min(512 * MIB);
        }
        (self.directory.is_some() && self.remaining >= 64 * 1024 && self.faults < MAX_FAULTS)
            .then(|| RefCell::new(Trace::default()))
    }

    pub(crate) fn finish(
        &mut self,
        trace: Trace,
        submit: &Submit,
        state: Option<&State>,
        maps: &Mappings,
        backing: &impl Backing,
        fault: &Fault,
        interval: &str,
    ) {
        let Some(root) = &self.directory else { return };
        let index = self.faults;
        self.faults += 1;
        let directory = root.join(format!(
            "fault-{}-{index:02}-ctx{}-submit{}",
            std::process::id(),
            submit.ctx,
            submit.submit_id
        ));
        let mut budget = Budget {
            remaining: self.remaining.min(256 * MIB),
            written: 0,
        };
        let result = (|| -> io::Result<()> {
            std::fs::create_dir_all(root)?;
            std::fs::create_dir(&directory)?;
            let mut manifest = private_file(directory.join("evidence.txt"))?;
            budget.text(&mut manifest, &format!("ctx={} submit={} fault={fault:?}\n{submit:?}\ntrace_dropped={}\nfault_draw_serial={} packet_va={:#x}\ninterval_state_before_resolution={}\ninterval_state={interval}\n", submit.ctx, submit.submit_id, trace.dropped, trace.serial, trace.packet_va, trace.interval_state))?;
            // Register seed is the restored faulting draw state for shader
            // faults, or the ordered decoder state for other packet faults.
            let mut regs = private_file(directory.join("registers.txt"))?;
            if let Some(state) = state {
                budget.text(&mut regs, &format!("context_control={:?} index_type={:?} index_base={:?} index_buffer_size={:?} instances={:?} bases={:?} predication={:?} pipeline_stats_enabled={:?} ce_credits={} ce_compare_count={} de_count={}\n",
                    state.context_control, state.index_type, state.index_base, state.index_buffer_size, state.instances, state.bases,
                    state.predication, state.pipeline_stats_enabled, state.ce.credits, state.ce.compare_count, state.ce.de_count))?;
                for window in opgpu_pm4::Window::ALL {
                    for (register, value) in state.regs.iter(window) {
                        budget.text(
                            &mut regs,
                            &format!("{window:?} {register:#06x}={value:#010x}\n"),
                        )?;
                    }
                }
            }
            let mut catalogue = private_file(directory.join("descriptors.txt"))?;
            describe_draw(
                &trace,
                state,
                submit.ctx,
                maps,
                backing,
                &mut catalogue,
                &mut budget,
            )?;
            let mut image = private_file(directory.join("resources.opgpdump"))?;
            budget.write(&mut image, b"OPGPDUMP\x01\0\0\0\0\0\0\0")?;
            budget.record(
                &mut image,
                Record::Message(dump::create_message(submit.ctx, 0, 1)),
            )?;
            let entries = maps.entries(submit.ctx).unwrap_or_default();
            // Metadata precedes bytes. MAP authority is retained even when
            // size limits or inaccessible backing prevent a complete snapshot.
            for m in entries.iter().take(65536) {
                if budget.remaining < 2 * MIB {
                    break;
                }
                budget.text(&mut manifest, &format!("map={m:?}\n"))?;
                budget.record(
                    &mut image,
                    Record::Message(dump::map_message(submit.ctx, m, 1)),
                )?;
            }
            // Keep exact per-execution IB copies separately: a VA can be
            // executed more than once with different lengths or CP edits.
            for (n, ib) in trace.ibs.iter().enumerate() {
                budget.text(&mut manifest, &format!("ib={n} root_index={} depth={} va={:#x} dwords={} used_bytes={} captured_bytes={} error={:?}\n", ib.root_index, ib.depth, ib.ib.va, ib.ib.dwords, ib.used, ib.bytes.len(), ib.error))?;
                let mut file = private_file(directory.join(format!("ib-{n:05}.bin")))?;
                budget.write(&mut file, &ib.bytes)?;
            }
            for access in &trace.accesses {
                budget.text(&mut manifest, &format!("access serial={} kind={} backing={} offset={:#x} len={} captured_bytes={} error={:?}\n", access.serial, access.kind, access.id, access.offset, access.len, access.bytes.len(), access.error))?;
            }
            // Full confirmed MAP overcapture includes pointer-built shader
            // descriptors and indirect resource ranges. It never claims these
            // post-completion bytes are an exact hardware-read transcript.
            // Leave room for actual read/IB overlays and the initial state seed.
            let reserved = trace.bytes + 4 * MIB;
            let mut ranges = std::collections::BTreeMap::<u32, Vec<(u64, u64)>>::new();
            for m in entries.iter().take(65536) {
                ranges
                    .entry(m.backing)
                    .or_default()
                    .push((m.backing_offset, m.backing_offset + m.size));
            }
            let mut physical = Vec::new();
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
                physical.extend(merged.into_iter().map(|(lo, hi)| (id, lo, hi)));
            }
            let mut truncated = entries.len() > 65536;
            for (index, &(id, lo, hi)) in physical.iter().enumerate() {
                if budget.remaining < reserved + 24 {
                    truncated = true;
                    budget.text(
                        &mut manifest,
                        &format!("uncaptured_physical_ranges={}\n", physical.len() - index),
                    )?;
                    break;
                }
                let mut at = lo;
                while at < hi {
                    let n = (hi - at).min(16384) as usize;
                    if budget.remaining < reserved + n + 24 {
                        truncated = true;
                        break;
                    }
                    let mut bytes = vec![0; n];
                    match backing
                        .check(id, at, n, false)
                        .and_then(|()| backing.read(id, at, &mut bytes))
                    {
                        Ok(()) => {
                            // One non-overlapping physical image is required by
                            // the existing fixture loader. Exact ordered reads
                            // remain available in their separate transcript.
                            for access in &trace.accesses {
                                if access.id == id {
                                    overlay(at, &mut bytes, access.offset, &access.bytes);
                                }
                            }
                            for ib in &trace.ibs {
                                if let Ok(spans) =
                                    maps.read_segments(submit.ctx, ib.ib.va, ib.bytes.len())
                                {
                                    let mut used = 0;
                                    for (bid, offset, len) in spans {
                                        if bid == id {
                                            overlay(
                                                at,
                                                &mut bytes,
                                                offset,
                                                &ib.bytes[used..used + len],
                                            );
                                        }
                                        used += len;
                                    }
                                }
                            }
                            budget.record(
                                &mut image,
                                Record::Page {
                                    id,
                                    offset: at,
                                    bytes,
                                },
                            )?;
                        }
                        Err(error) => {
                            truncated = true;
                            budget.text(&mut manifest, &format!("snapshot_error backing={id} offset={at:#x} len={n} error={error:?}\n"))?;
                            break;
                        }
                    }
                    at += n as u64;
                }
                budget.text(&mut manifest, &format!("fault_boundary_range backing={id} offset={lo:#x} extent={} captured_prefix={}\n", hi-lo, at-lo))?;
            }
            budget.text(&mut manifest, &format!("fault_boundary_snapshot_truncated={truncated}\nresource_bytes=fault_boundary_plus_ordered_cpu_read_and_ib_overlays\n"))?;
            // Retain exact ordered CPU reads separately too: repeated reads of
            // the same physical bytes can differ, unlike a single replay image.
            let mut reads = private_file(directory.join("cpu-reads.opgpdump"))?;
            budget.write(&mut reads, b"OPGPDUMP\x01\0\0\0\0\0\0\0")?;
            for access in &trace.accesses {
                if !access.bytes.is_empty() {
                    let record = Record::Page {
                        id: access.id,
                        offset: access.offset,
                        bytes: access.bytes.clone(),
                    };
                    budget.record(&mut reads, record)?;
                }
            }
            if let Some(initial) = &trace.initial {
                crate::capture::snapshot_seed_state(initial, submit, &entries, &mut |record| {
                    budget
                        .record(&mut image, record)
                        .map_err(|_| "fault_dump_budget_or_io")
                })
                .map_err(io::Error::other)?;
            }
            Ok(())
        })();
        self.remaining = self.remaining.saturating_sub(budget.written);
        match result {
            Ok(()) => eprintln!(
                "opgpu: fault dump {} ({} bytes)",
                directory.display(),
                budget.written
            ),
            Err(error) => eprintln!(
                "opgpu: fault dump {} incomplete: {error}",
                directory.display()
            ),
        }
    }
}

#[derive(Default)]
pub(crate) struct Trace {
    pub(crate) initial: Option<State>,
    pub(crate) serial: u64,
    pub(crate) root_index: usize,
    pub(crate) packet_va: u64,
    pub(crate) interval_state: String,
    ibs: Vec<IbRead>,
    accesses: Vec<Access>,
    bytes: usize,
    ib_bytes: usize,
    dropped: usize,
}
struct IbRead {
    ib: Ib,
    depth: u8,
    root_index: usize,
    used: usize,
    bytes: Vec<u8>,
    error: Option<String>,
}
struct Access {
    serial: u64,
    kind: &'static str,
    id: u32,
    offset: u64,
    len: usize,
    bytes: Vec<u8>,
    error: Option<String>,
}
impl Trace {
    pub(crate) fn ib(&mut self, ib: Ib, depth: u8, bytes: Result<&[u8], &Fault>) {
        if self.ibs.len() >= TRACE_RECORDS {
            self.dropped += 1;
            return;
        }
        let (used, captured, error) = match bytes {
            Ok(bytes) => {
                let n = bytes.len().min(TRACE_BYTES.saturating_sub(self.ib_bytes));
                (bytes.len(), bytes[..n].to_vec(), None)
            }
            Err(error) => (0, vec![], Some(error.to_string())),
        };
        self.bytes += captured.len();
        self.ib_bytes += captured.len();
        self.ibs.push(IbRead {
            ib,
            depth,
            root_index: self.root_index,
            used,
            bytes: captured,
            error,
        });
    }
    pub(crate) fn access(
        &mut self,
        kind: &'static str,
        id: u32,
        offset: u64,
        len: usize,
        bytes: Option<&[u8]>,
        error: Option<String>,
    ) {
        if self.accesses.len() >= TRACE_RECORDS {
            self.dropped += 1;
            return;
        }
        let bytes = bytes
            .map(|b| {
                b[..b
                    .len()
                    .min(TRACE_BYTES.saturating_sub(self.bytes - self.ib_bytes))]
                    .to_vec()
            })
            .unwrap_or_default();
        self.bytes += bytes.len();
        self.accesses.push(Access {
            serial: self.serial,
            kind,
            id,
            offset,
            len,
            bytes,
            error,
        });
    }
}
fn overlay(offset: u64, out: &mut [u8], source: u64, bytes: &[u8]) {
    let lo = offset.max(source);
    let hi = (offset + out.len() as u64).min(source + bytes.len() as u64);
    if lo < hi {
        out[(lo - offset) as usize..(hi - offset) as usize]
            .copy_from_slice(&bytes[(lo - source) as usize..(hi - source) as usize]);
    }
}

struct Budget {
    remaining: usize,
    written: usize,
}
impl Budget {
    fn write(&mut self, file: &mut File, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > self.remaining {
            return Err(io::Error::other("fault dump byte budget"));
        }
        // Charge before I/O, including partial writes on error.
        self.remaining -= bytes.len();
        self.written += bytes.len();
        file.write_all(bytes)
    }
    fn text(&mut self, file: &mut File, text: &str) -> io::Result<()> {
        self.write(file, text.as_bytes())
    }
    fn record(&mut self, file: &mut File, record: Record) -> io::Result<()> {
        self.write(
            file,
            &dump::Dump {
                records: vec![record],
            }
            .encode()[16..],
        )
    }
}
fn private_file(path: PathBuf) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

// Reuse the same derivation and descriptor discovery as draw admission. Unknown
// descriptors stay unknown; all confirmed MAPs are the conservative read set.
// This runs only after failure and is labelled separately from observed reads.
fn describe_draw(
    trace: &Trace,
    state: Option<&State>,
    ctx: u32,
    maps: &Mappings,
    backing: &impl Backing,
    file: &mut File,
    budget: &mut Budget,
) -> io::Result<()> {
    use opgpu_drawstate::state::{self, DrawPacket, PacketState};
    use opgpu_pm4::{Item, Walker};
    let Some(state) = state else { return Ok(()) };
    let packet = trace.ibs.iter().rev().find_map(|ib| {
        let offset = trace.packet_va.checked_sub(ib.ib.va)? as usize;
        if offset >= ib.bytes.len() {
            return None;
        }
        match Walker::new(&ib.bytes[offset..], trace.packet_va).next()? {
            Item::Type3 { header, op, .. } => DrawPacket::from_op(header, &op),
            _ => None,
        }
    });
    let Some(packet) = packet else {
        return budget.text(
            file,
            "no faulting draw packet (decoder or submit admission fault)\n",
        );
    };
    let packets = PacketState {
        index_type: state.index_type,
        index_base: state.index_base,
        index_buffer_size: state.index_buffer_size,
        num_instances: state.instances,
        indirect_base: state.bases.get(&1).copied(),
    };
    let draw = state::derive(&state.regs, &packets, packet);
    budget.text(
        file,
        &format!(
            "draw_serial={} packet_va={:#x}\n{draw:#?}\nresource_catalogue_time=fault_boundary\n",
            trace.serial, trace.packet_va
        ),
    )?;
    for shader in &draw.shaders {
        match crate::draw::read_program(maps, backing, ctx, shader.addr) {
            Ok(program) => {
                budget.text(
                    file,
                    &format!(
                        "shader={:?} va={:#x} code_dwords={}\n",
                        shader.stage,
                        shader.addr,
                        program.extent()
                    ),
                )?;
                let discovery = crate::buffer_ranges::analyze(
                    maps,
                    backing,
                    ctx,
                    shader,
                    &program,
                    &Default::default(),
                    &[],
                );
                budget.text(file, &format!("buffer_bases={:?} read_ranges={:?} wide_reasons={:?} (subroutines require full MAP coverage)\n", discovery.bases, discovery.reads.ranges, discovery.reads.wide_reasons))?;
                let (resources, result) =
                    crate::textures::inspect_resources(maps, backing, ctx, shader, &program);
                budget.text(
                    file,
                    &format!("image_descriptors={resources:#?} discovery={result:?}\n"),
                )?;
            }
            Err(error) => budget.text(
                file,
                &format!(
                    "shader={:?} va={:#x} error={error:?}\n",
                    shader.stage, shader.addr
                ),
            )?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Log, PageImages, Runtime, Sink};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    #[derive(Default)]
    struct Output {
        events: Vec<Event>,
        logs: Vec<Log>,
    }
    impl Sink for Output {
        fn event(&mut self, event: Event) {
            self.events.push(event);
        }
        fn log(&mut self, log: Log) {
            self.logs.push(log);
        }
    }
    fn directory() -> PathBuf {
        std::env::temp_dir().join(format!(
            "opgpu-fault-dump-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }
    #[test]
    fn synthetic_fault_dump_is_loadable_exact_bounded_and_observational() {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        let directory = directory();
        let mut runtime = Runtime::default();
        runtime.fault_dump = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 512 * MIB,
            faults: 0,
        };
        let mut dump = crate::fixture::synthetic();
        // A nested IB ends at the header: memory contains the purported
        // payload after the extent, which the executor must never acquire.
        let root = 0x20000;
        let child = 0x30000;
        dump.records
            .retain(|r| !matches!(r, Record::Message(m) if m[6..8] == 0x30u16.to_le_bytes()));
        for (id, va, bytes) in [
            (
                41,
                root,
                to_bytes(&[pkt3(opcode::INDIRECT_BUFFER, 2, false), child as u32, 0, 1]),
            ),
            (
                42,
                child,
                to_bytes(&[pkt3(opcode::EVENT_WRITE_EOP, 4, false), 0, 0, 0, 0, 0]),
            ),
        ] {
            dump.records.push(Record::Message(dump::map_message(
                1,
                &crate::Map {
                    va,
                    size: bytes.len() as u64,
                    attr: crate::GPU_READ,
                    backing: id,
                    backing_offset: 0,
                },
                1,
            )));
            dump.records.push(Record::Page {
                id,
                offset: 0,
                bytes,
            });
        }
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 19,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: root,
                dwords: 4,
                kind: 0,
            }],
        };
        dump.records
            .push(Record::Message(dump::submit_message(&submit, 2)));
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let fault = dump
            .replay(
                &mut runtime,
                &mut pages,
                &mut crate::clock::HostClock::default(),
                &mut out,
            )
            .unwrap_err();
        assert!(matches!(&fault, Fault::BadPacket { reason, .. } if reason.contains("Truncated")));
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            std::fs::read(path.join("ib-00001.bin")).unwrap(),
            pkt3(opcode::EVENT_WRITE_EOP, 4, false).to_le_bytes()
        );
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(evidence.contains("ctx=1 submit=19"));
        assert!(evidence.contains("depth=1 va=0x30000 dwords=1 used_bytes=4 captured_bytes=4"));
        assert!(evidence.contains("fault_boundary_snapshot_truncated=false"));
        let loaded =
            dump::Dump::decode(&std::fs::read(path.join("resources.opgpdump")).unwrap()).unwrap();
        let mut replay_out = Output::default();
        let replay_fault = loaded
            .replay(
                &mut Runtime::default(),
                &mut PageImages::default(),
                &mut crate::clock::HostClock::default(),
                &mut replay_out,
            )
            .unwrap_err();
        assert_eq!(replay_fault, fault);
        // Diagnostic configuration does not change events, logs, or errors.
        let mut plain_out = Output::default();
        let plain_fault = dump
            .replay(
                &mut Runtime::default(),
                &mut PageImages::default(),
                &mut crate::clock::HostClock::default(),
                &mut plain_out,
            )
            .unwrap_err();
        assert_eq!(plain_fault, fault);
        assert_eq!(plain_out.events, out.events);
        assert_eq!(plain_out.logs, out.logs);
        // Count every file, including text and exact IB sidecars.
        let size: u64 = std::fs::read_dir(&path)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();
        assert_eq!(runtime.fault_dump.remaining, 512 * MIB - size as usize);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path.join("resources.opgpdump"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert!(runtime.fault_dump.begin().is_some());
        for id in 20..28 {
            let submit = Submit {
                submit_id: id,
                ..submit.clone()
            };
            assert_eq!(
                runtime
                    .submit(
                        &submit,
                        &mut pages,
                        &mut crate::clock::HostClock::default(),
                        &mut Output::default()
                    )
                    .unwrap_err(),
                fault
            );
        }
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 8);
        assert!(runtime.fault_dump.begin().is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn trace_and_file_budgets_refuse_unbounded_evidence() {
        let mut trace = Trace::default();
        let bytes = vec![0xa5; TRACE_BYTES + 1024];
        for _ in 0..TRACE_RECORDS + 1 {
            trace.access("read", 0, 0, bytes.len(), Some(&bytes), None);
        }
        assert_eq!(trace.bytes, TRACE_BYTES);
        assert_eq!(trace.accesses.len(), TRACE_RECORDS);
        assert_eq!(trace.dropped, 1);
        let directory = directory();
        std::fs::create_dir(&directory).unwrap();
        let mut file = private_file(directory.join("bounded")).unwrap();
        let mut budget = Budget {
            remaining: 4,
            written: 0,
        };
        budget.write(&mut file, b"1234").unwrap();
        assert!(budget.write(&mut file, b"5").is_err());
        assert_eq!(
            std::fs::metadata(directory.join("bounded")).unwrap().len(),
            4
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
