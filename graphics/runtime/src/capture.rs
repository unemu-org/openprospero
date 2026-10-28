// SPDX-License-Identifier: BSD-2-Clause
//! Optional bounded IB observation through confirmed MAPs, before execution.
//! No guest CPU residency/protection or kernel PM4 reads are required.
use crate::{Backing, Runtime};
use opgpu_vhost::proto::{Header, Message};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::Write,
    path::PathBuf,
};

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
    admitted_submit: Option<(u32, u64)>,
    generations: VecDeque<IbGeneration>,
    generation_bytes: usize,
    fault_files: usize,
    following: Vec<FollowingGeneration>,
    writes: VecDeque<crate::executor::LabelWrite>,
    after_submit: u64,
    texture_inventory: BTreeMap<String, bool>,
    texture_files: usize,
    window: Option<Window>,
}

/// Explicit, bounded full-admission capture; no class or texture deduplication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowRange {
    start: u64,
    count: u32,
}
impl std::str::FromStr for WindowRange {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (start, count) = value
            .split_once(':')
            .ok_or("capture window requires START:COUNT")?;
        let start = start.parse::<u64>().map_err(|_| "invalid window START")?;
        let count = count.parse::<u32>().map_err(|_| "invalid window COUNT")?;
        if count == 0 || count > 64 || start.checked_add(u64::from(count)).is_none() {
            return Err("capture window COUNT must be 1..64 without submit ID overflow");
        }
        Ok(Self { start, count })
    }
}
struct Window {
    range: WindowRange,
    budget: u64,
    written: u64,
    saved: u32,
    previous: Option<(u32, u64)>,
    pending: Option<WindowAdmission>,
    stopped: bool,
}
struct WindowAdmission {
    ctx: u32,
    submit: u64,
    flip_token: u64,
    bytes: Result<Vec<u8>, &'static str>,
}
impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(w) = &self.window {
            if !w.stopped {
                let (ctx, submit) = w.previous.unwrap_or((0, w.range.start));
                let status = if w.saved == 0 {
                    "incomplete_not_started"
                } else {
                    "incomplete_shutdown"
                };
                let _ = self.window_status(ctx, submit, status);
            }
        }
    }
}
struct IbGeneration {
    ctx: u32,
    submit: u64,
    ib: crate::Ib,
    bytes: Vec<u8>,
}
struct FollowingGeneration {
    fault: usize,
    ctx: u32,
    submit: u64,
    va: u64,
    remaining: usize,
    files: usize,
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
            admitted_submit: None,
            generations: VecDeque::new(),
            generation_bytes: 0,
            fault_files: 0,
            following: Vec::new(),
            writes: VecDeque::new(),
            after_submit: 0,
            texture_inventory: BTreeMap::new(),
            texture_files: 0,
            window: None,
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
    /// Delay dependency selection only; IB/fault observation remains enabled.
    pub fn after_submit(mut self, first: u64) -> Self {
        self.after_submit = first;
        self
    }
    pub fn with_window(mut self, range: WindowRange, budget: u64) -> Self {
        self.window = Some(Window {
            range,
            budget,
            written: 0,
            saved: 0,
            previous: None,
            pending: None,
            stopped: false,
        });
        eprintln!(
            "opgpu: capture_window armed start={} count={} byte_budget={budget}",
            range.start, range.count
        );
        self
    }
    fn window_status(&self, ctx: u32, submit: u64, status: &str) -> std::io::Result<()> {
        let w = self.window.as_ref().unwrap();
        let mut log = File::options()
            .append(true)
            .create(true)
            .open(self.directory.join("capture-window.jsonl"))?;
        writeln!(log, "{{\"ctx\":{ctx},\"submit_id\":{submit},\"status\":{status:?},\"saved\":{},\"requested\":{},\"written_bytes\":{},\"byte_budget\":{}}}", w.saved, w.range.count, w.written, w.budget)?;
        eprintln!("opgpu: capture_window status={status} ctx={ctx} submit={submit} saved={} requested={} written_bytes={} byte_budget={}", w.saved, w.range.count, w.written, w.budget);
        Ok(())
    }
    fn observe_window(
        &mut self,
        runtime: &Runtime,
        backing: &impl Backing,
        submit: &crate::Submit,
    ) -> std::io::Result<()> {
        let Some(w) = self.window.as_mut() else {
            return Ok(());
        };
        if w.stopped || (w.previous.is_none() && submit.submit_id < w.range.start) {
            return Ok(());
        }
        if w.previous.is_some_and(|(ctx, id)| {
            submit.ctx != ctx || id.checked_add(1) != Some(submit.submit_id)
        }) {
            w.stopped = true;
            return self.window_status(
                submit.ctx,
                submit.submit_id,
                "aborted_nonconsecutive_submit",
            );
        }
        // Take the admission before any GPU/label writes. The first candidate
        // is retained only after execution proves it really executed a draw.
        let bytes = snapshot_submit(runtime, backing, submit).and_then(|dump| {
            let bytes = dump.encode();
            if bytes.len() as u64 > w.budget.saturating_sub(w.written) {
                Err("aborted_byte_budget")
            } else {
                Ok(bytes)
            }
        });
        // Errors from a synchronization-only candidate before the first draw
        // cannot consume the requested drawing window or its byte budget.
        w.pending = Some(WindowAdmission {
            ctx: submit.ctx,
            submit: submit.submit_id,
            flip_token: submit.flip_token,
            bytes,
        });
        Ok(())
    }
    /// Called after execution; admission bytes never come from the post-draw RAM.
    pub fn complete_window(
        &mut self,
        ctx: u32,
        submit: u64,
        executed_draws: u64,
        success: bool,
    ) -> std::io::Result<()> {
        let Some(w) = self.window.as_mut() else {
            return Ok(());
        };
        let Some(pending) = w.pending.take() else {
            return Ok(());
        };
        assert_eq!((ctx, submit), (pending.ctx, pending.submit));
        if !success {
            w.stopped = true;
            return self.window_status(ctx, submit, "aborted_submit_fault");
        }
        if w.saved == 0 && executed_draws == 0 {
            return Ok(());
        }
        // An I/O failure must not silently skip this admission and continue.
        w.stopped = true;
        let bytes = match pending.bytes {
            Ok(bytes) => bytes,
            Err(reason) => return self.window_status(ctx, submit, reason),
        };
        let flip_token = pending.flip_token;
        let name = format!("window-{:03}-submit-{submit}.opgpdump", w.saved);
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(self.directory.join(&name))?;
        file.write_all(&bytes)?;
        let mut manifest = File::options()
            .append(true)
            .create(true)
            .open(self.directory.join("dependency-captures.jsonl"))?;
        writeln!(manifest, "{{\"dependency_capture\":{name:?},\"window\":true,\"ctx\":{ctx},\"submit_id\":{submit},\"flip_token\":{flip_token},\"draws\":{executed_draws},\"bytes\":{}}}", bytes.len())?;
        w.written += bytes.len() as u64;
        w.saved += 1;
        w.previous = Some((ctx, submit));
        w.stopped = w.saved == w.range.count;
        let status = if w.stopped { "complete" } else { "captured" };
        self.window_status(ctx, submit, status)
    }
    pub fn reset_contexts(&mut self) {
        if let Some(w) = &mut self.window {
            if w.saved > 0 && !w.stopped {
                w.pending = None;
                w.stopped = true;
                eprintln!(
                    "opgpu: capture_window aborted_context_reset saved={}",
                    w.saved
                );
            }
        }
        self.pids.clear();
        self.writes.clear();
        self.admitted.clear();
        self.admitted_submit = None;
        self.generations.clear();
        self.generation_bytes = 0;
        self.following.clear();
    }

    /// Last 4096 successfully published label writes across submits/contexts.
    /// Keep physical coordinates so a remapped or cross-context alias is visible.
    pub fn label_writes(&mut self, writes: impl IntoIterator<Item = crate::executor::LabelWrite>) {
        for write in writes {
            if self.writes.len() == 4096 {
                self.writes.pop_front();
            }
            self.writes.push_back(write);
        }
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
        self.observe_window(
            runtime,
            backing,
            &crate::Submit {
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
            },
        )?;
        // Retain a bounded history independently of the ordinary file budget.
        // A short descriptor and a later longer descriptor can reuse one VA;
        // a fault copy alone cannot identify which generation supplied its tail.
        if let Some((ctx, submit)) = self.admitted_submit.take() {
            for (ib, bytes) in self.admitted.drain(..) {
                self.generation_bytes += bytes.len();
                self.generations.push_back(IbGeneration {
                    ctx,
                    submit,
                    ib,
                    bytes,
                });
                while self.generation_bytes > 16 * 1024 * 1024 || self.generations.len() > 256 {
                    self.generation_bytes -= self.generations.pop_front().unwrap().bytes.len();
                }
            }
        }
        self.admitted_submit = Some((ctx, submit_id));
        // Keep this submit's bounded admission evidence. The old 512-KiB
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
        // Keep the next two same-address admissions too. A terminal snapshot
        // cannot distinguish a buffer still being built from storage recycled
        // for a longer subsequent submit. Observation never repairs execution.
        self.observe_following(ctx, submit_id)?;
        if submit_id >= self.after_submit && !self.frame_saved && !self.rectangles {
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
            && submit_id >= self.after_submit
            && self.rectangle_attempts < 128
            && (!self.rectangle_saved[..selected].iter().all(|v| *v)
                || (self.textures && self.texture_inventory.len() < 64))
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
            let selection = rectangle_classes(runtime, backing, &submit, self.textures);
            let classes = selection.rectangles;
            let mut new_texture = false;
            for (key, detail) in &selection.textures {
                if self.texture_inventory.len() < 64 && !self.texture_inventory.contains_key(key) {
                    let mut inventory = File::options()
                        .append(true)
                        .create(true)
                        .open(self.directory.join("texture-inventory.jsonl"))?;
                    writeln!(inventory, "{{\"ctx\":{ctx},\"submit_id\":{submit_id},\"class\":{key:?},\"detail\":{detail:?}}}")?;
                    self.texture_inventory.insert(key.clone(), false);
                }
                new_texture |= self.texture_inventory.get(key) == Some(&false);
            }
            let save_texture = new_texture && self.texture_files < 8;
            if (0..selected).any(|n| classes[n] && !self.rectangle_saved[n]) || save_texture {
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
                        if save_texture {
                            let name = format!("draw-textures-{:02}.opgpdump", self.texture_files);
                            let mut file = File::options().write(true).create_new(true)
                                .open(self.directory.join(&name))?;
                            file.write_all(&encoded)?;
                            self.texture_files += 1;
                            for key in selection.textures.keys() {
                                if let Some(saved) = self.texture_inventory.get_mut(key) { *saved = true; }
                            }
                            writeln!(manifest, "{{\"dependency_capture\":{name:?},\"ctx\":{ctx},\"submit_id\":{submit_id},\"flip_token\":{flip_token},\"bytes\":{}}}", encoded.len())?;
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

    /// Two later same-address submissions per fault, within the ordinary
    /// 16-MiB per-admission bound. No bytes feed back into execution.
    fn observe_following(&mut self, ctx: u32, submit_id: u64) -> std::io::Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        for watch in &mut self.following {
            if watch.ctx != ctx || submit_id <= watch.submit || watch.remaining == 0 {
                continue;
            }
            let mut matched = false;
            for (ib, bytes) in self.admitted.iter().filter(|(ib, _)| ib.va == watch.va) {
                matched = true;
                let file = format!("fault-{:02}-following-{:03}.bin", watch.fault, watch.files);
                File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(self.directory.join(&file))?
                    .write_all(bytes)?;
                let terminal = opgpu_pm4::Walker::new(bytes, ib.va)
                    .find(|i| i.is_terminal())
                    .map(|i| (i.va() - ib.va).to_string())
                    .unwrap_or_else(|| "null".into());
                let mut manifest = File::options().append(true).create(true).mode(0o600).open(
                    self.directory
                        .join(format!("fault-{:02}-following.jsonl", watch.fault)),
                )?;
                writeln!(manifest, "{{\"ctx\":{ctx},\"submit_id\":{submit_id},\"va\":{},\"dwords\":{},\"kind\":{},\"terminal_offset\":{terminal},\"file\":\"{file}\"}}", ib.va, ib.dwords, ib.kind)?;
                watch.files += 1;
            }
            if matched {
                watch.remaining -= 1;
            }
        }
        Ok(())
    }

    /// At most eight faults. Raw bytes stay in mode-0600 files under the
    /// explicitly selected capture directory, never in a log or git.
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
        let admission = self
            .admitted
            .iter()
            .find(|(ib, _)| *ib == fault.ib)
            .map(|(_, b)| b.as_slice());
        let n = self.fault_files;
        self.fault_files += 1;
        self.following.push(FollowingGeneration {
            fault: n,
            ctx: fault.ctx,
            submit: fault.submit_id,
            va: fault.ib.va,
            remaining: 2,
            files: 0,
        });
        // Save the complete nearby generations, including same-VA descriptors
        // with different lengths. Never substitute any of them for execution.
        let mut history = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(
                self.directory
                    .join(format!("fault-{n:02}-generations.jsonl")),
            )?;
        let prior = self
            .generations
            .iter()
            .rev()
            .filter(|g| g.ctx == fault.ctx && g.ib.va == fault.ib.va)
            .take(8)
            .map(|g| (g.submit, g.ib, g.bytes.as_slice()));
        let current = self
            .admitted
            .iter()
            .filter(|(ib, _)| ib.va == fault.ib.va)
            .map(|(ib, bytes)| (fault.submit_id, *ib, bytes.as_slice()));
        for (generation, (submit, ib, bytes)) in prior.chain(current).enumerate() {
            let file = format!("fault-{n:02}-generation-{generation:03}.bin");
            File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(self.directory.join(&file))?
                .write_all(bytes)?;
            let terminal = opgpu_pm4::Walker::new(bytes, ib.va).find(|i| i.is_terminal());
            let terminal_offset = terminal
                .map(|i| (i.va() - ib.va).to_string())
                .unwrap_or_else(|| "null".into());
            writeln!(history, "{{\"ctx\":{},\"submit_id\":{submit},\"va\":{},\"dwords\":{},\"kind\":{},\"terminal_offset\":{terminal_offset},\"file\":\"{file}\"}}", fault.ctx, ib.va, ib.dwords, ib.kind)?;
        }
        let mut provenance = File::options()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(self.directory.join("ib-write-provenance.jsonl"))?;
        for w in &self.writes {
            let mut ib_offset = 0;
            for &(id, off, len) in &fault.segments {
                let mut value_offset = 0;
                for &(wid, woff, wlen) in &w.segments {
                    let lo = off.max(woff);
                    let hi = (off + len as u64).min(woff + wlen as u64);
                    if id == wid && lo < hi {
                        let at = ib_offset + (lo - off) as usize;
                        let from = value_offset + (lo - woff) as usize;
                        let count = (hi - lo) as usize;
                        let matches = admission.is_some_and(|b| {
                            b[at..at + count] == w.value.to_le_bytes()[from..from + count]
                        });
                        writeln!(provenance, "{{\"fault\":{n},\"writer_ctx\":{},\"writer_submit\":{},\"packet_va\":{},\"destination\":{},\"width\":{},\"value\":{},\"ib_offset\":{at},\"bytes\":{count},\"matches_admission\":{matches}}}", w.ctx,w.submit_id,w.packet_va,w.va,w.width,w.value)?;
                    }
                    value_offset += wlen;
                }
                ib_offset += len;
            }
        }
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
#[derive(Default)]
struct Selection {
    rectangles: [bool; 4],
    textures: BTreeMap<String, String>,
}

fn rectangle_classes(
    runtime: &Runtime,
    backing: &impl Backing,
    submit: &crate::Submit,
    textures: bool,
) -> Selection {
    use opgpu_drawstate::state::{self, DrawKind, DrawPacket, PacketState};
    use opgpu_pm4::{Item, Walker};
    let Some(initial) = runtime.state(submit.ctx) else {
        return Selection::default();
    };
    let mut regs = initial.regs.clone();
    let mut packets = PacketState {
        num_instances: initial.instances,
        index_type: initial.index_type,
        index_base: initial.index_base,
        ..Default::default()
    };
    let mut found = Selection::default();
    // A nested IB requires an ordered recursive capture walker; refuse that
    // selection rather than silently claiming a complete dependency snapshot.
    for ib in &submit.ibs {
        if ib.dwords > 65536 {
            return Selection::default();
        }
        let mut bytes = vec![0; ib.dwords as usize * 4];
        if runtime
            .mappings
            .read(backing, submit.ctx, ib.va, &mut bytes)
            .is_err()
        {
            return Selection::default();
        }
        for item in Walker::new(&bytes, ib.va) {
            if regs.apply(&item).is_err() {
                return found;
            }
            if let Item::Type3 { header, ref op, .. } = item {
                if matches!(op, opgpu_pm4::packet::Op::Jump(_)) {
                    return Selection::default();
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
                    if !d.targets.is_empty() {
                        found.rectangles[0] |= d.primitive_type == 6
                            && matches!(draw.kind, DrawKind::Auto)
                            && draw.count == 4;
                        found.rectangles[1] |= d.primitive_type == 6
                            && matches!(draw.kind, DrawKind::IndexOffset2 { .. })
                            && draw.count == 30;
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
                                        found.rectangles[2] |=
                                            d.primitive_type == 6 && p.extent() == 67;
                                        found.rectangles[3] |=
                                            d.primitive_type == 6 && p.extent() == 341;
                                        let (resources, result) =
                                            crate::textures::inspect_resources(
                                                &runtime.mappings,
                                                backing,
                                                submit.ctx,
                                                ps,
                                                &p,
                                            );
                                        let targets: Vec<_> = d
                                            .targets
                                            .iter()
                                            .map(|t| {
                                                (
                                                    t.format(),
                                                    t.number_type(),
                                                    t.tile_mode_index(),
                                                    t.pitch_px(),
                                                    t.height_px(),
                                                    t.slices(),
                                                )
                                            })
                                            .collect();
                                        let target_addresses: Vec<_> =
                                            d.targets.iter().map(|t| t.addr()).collect();
                                        let descriptors: Vec<_> = resources
                                            .iter()
                                            .map(|t| {
                                                (
                                                    t.rsrc_type(),
                                                    t.data_format(),
                                                    t.num_format(),
                                                    t.tiling_index(),
                                                    t.width(),
                                                    t.height(),
                                                    t.pitch(),
                                                    t.depth(),
                                                    (t.base_level(), t.last_level()),
                                                    (t.base_array(), t.last_array()),
                                                    t.pow2_pad(),
                                                )
                                            })
                                            .collect();
                                        let addresses: Vec<_> =
                                            resources.iter().map(|t| t.base()).collect();
                                        let status = match result {
                                            Ok(()) => "admitted".to_string(),
                                            Err(crate::textures::Error::Admission(e)) => {
                                                e.to_string()
                                            }
                                            Err(crate::textures::Error::Unresolved(s)) => {
                                                s.to_string()
                                            }
                                            Err(_) => {
                                                "descriptor memory/residency fault".to_string()
                                            }
                                        };
                                        // Addresses intentionally do not identify a class:
                                        // ping-pong buffers must not exhaust late captures.
                                        let key = format!("PS={} textures={descriptors:?} targets={targets:?} status={status}", p.extent());
                                        let detail = format!("draw_va={} ps_va={} texture_bases={addresses:?} target_bases={target_addresses:?}", item.va(), ps.addr);
                                        found.textures.insert(key, detail);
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
    let size = maps
        .iter()
        .try_fold(0u64, |size, m| size.checked_add(m.size))
        .ok_or("snapshot_budget")?;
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

    fn window_fixture(range: &str, budget: u64) -> (Capture, Runtime, PageImages, crate::Submit) {
        let directory = std::env::temp_dir().join(format!(
            "opgpu-window-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let capture = Capture::new(directory)
            .unwrap()
            .with_window(range.parse().unwrap(), budget);
        let mut runtime = Runtime::default();
        runtime.create(1).unwrap();
        runtime
            .mappings
            .map(
                1,
                Map {
                    va: 0x1000,
                    size: 64,
                    attr: GPU_READ,
                    backing: 9,
                    backing_offset: 0,
                },
            )
            .unwrap();
        let mut pages = PageImages::default();
        pages.insert(9, 0, vec![0; 64]).unwrap();
        let submit = crate::Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1199,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: 0x1000,
                dwords: 1,
                kind: 0,
            }],
        };
        (capture, runtime, pages, submit)
    }

    #[test]
    fn capture_window_selects_executed_start_and_preserves_every_admission_after_it() {
        let (mut c, runtime, mut pages, mut submit) = window_fixture("1200:3", 1 << 20);
        let directory = c.directory.clone();
        for (id, draws) in [
            (1199, 2),
            (1200, 0),
            (1201, 0),
            (1202, 2),
            (1203, 0),
            (1204, 3),
            (1205, 2),
        ] {
            submit.submit_id = id;
            pages.write(9, 32, &(id as u32).to_le_bytes()).unwrap();
            c.observe(&runtime, &pages, &dump::submit_message(&submit, id as u32))
                .unwrap();
            // A label/GPU publication changes the real memory after admission.
            pages.write(9, 32, &[0xff; 4]).unwrap();
            c.complete_window(1, id, draws, true).unwrap();
        }
        let w = c.window.as_ref().unwrap();
        assert_eq!(w.saved, 3);
        assert!(w.stopped && w.written <= w.budget);
        let manifest =
            std::fs::read_to_string(directory.join("dependency-captures.jsonl")).unwrap();
        assert_eq!(manifest.lines().count(), 3);
        for (index, id) in [1202, 1203, 1204].into_iter().enumerate() {
            let bytes =
                std::fs::read(directory.join(format!("window-{index:03}-submit-{id}.opgpdump")))
                    .unwrap();
            let snapshot = dump::Dump::decode(&bytes).unwrap();
            assert!(snapshot.records.iter().any(|r| matches!(r, dump::Record::Page { id: 9, offset: 0, bytes } if bytes[32..36] == (id as u32).to_le_bytes())));
        }
        drop(c);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn capture_window_budget_gap_fault_and_reset_stop_without_skipping_missing_submits() {
        let (mut c, runtime, pages, mut submit) = window_fixture("1200:3", 1);
        let directory = c.directory.clone();
        submit.submit_id = 1200;
        c.observe(&runtime, &pages, &dump::submit_message(&submit, 1))
            .unwrap();
        c.complete_window(1, 1200, 0, true).unwrap();
        assert!(
            !c.window.as_ref().unwrap().stopped,
            "non-draw candidates cannot consume the window"
        );
        drop(c);
        std::fs::remove_dir_all(directory).unwrap();
        for failure in ["budget", "gap", "rewind", "context", "fault", "reset"] {
            let (mut c, runtime, pages, mut submit) =
                window_fixture("1200:3", if failure == "budget" { 1 } else { 1 << 20 });
            let directory = c.directory.clone();
            submit.submit_id = 1200;
            c.observe(&runtime, &pages, &dump::submit_message(&submit, 1))
                .unwrap();
            c.complete_window(1, 1200, 1, true).unwrap();
            if failure == "reset" {
                c.reset_contexts();
            }
            submit.submit_id = match failure {
                "gap" => 1202,
                "rewind" => 1199,
                _ => 1201,
            };
            if failure == "context" {
                submit.ctx = 2;
            }
            c.observe(&runtime, &pages, &dump::submit_message(&submit, 2))
                .unwrap();
            c.complete_window(1, submit.submit_id, 1, failure != "fault")
                .unwrap();
            let w = c.window.as_ref().unwrap();
            assert!(w.stopped, "{failure}");
            assert_eq!(
                w.saved,
                if failure == "budget" { 0 } else { 1 },
                "{failure}"
            );
            assert!(w.written <= w.budget);
            drop(c);
            std::fs::remove_dir_all(directory).unwrap();
        }
        assert_eq!(
            "1200:12".parse::<WindowRange>().unwrap(),
            WindowRange {
                start: 1200,
                count: 12
            }
        );
        for invalid in [
            "1200",
            "1200:0",
            "1200:65",
            "-1:12",
            "1:x",
            "18446744073709551615:2",
        ] {
            assert!(invalid.parse::<WindowRange>().is_err(), "{invalid}");
        }
    }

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
    #[test]
    fn fault_provenance_retains_physical_aliases_fragments_and_a_bounded_history() {
        use crate::executor::{IbFault, LabelWrite};
        let directory =
            std::env::temp_dir().join(format!("opgpu-write-provenance-{}", std::process::id()));
        let mut capture = Capture::new(directory.clone()).unwrap();
        for n in 0..4097 {
            capture.label_writes([LabelWrite {
                ctx: 99,
                submit_id: n,
                packet_va: 0x1000,
                va: 0x2000,
                value: 0,
                width: 4,
                segments: vec![(1, 0, 4)],
            }]);
        }
        assert_eq!(capture.writes.len(), 4096);
        assert_eq!(capture.writes.front().unwrap().submit_id, 1);
        let ib = crate::Ib {
            va: 0x8000,
            dwords: 4,
            kind: 0,
        };
        let bytes: Vec<_> = (0u8..16).collect();
        capture.admitted.push((ib, bytes.clone()));
        // A different context/VA writes eight bytes across two physical spans.
        // The IB's physical addresses decrease at the same fragment boundary.
        capture.label_writes([LabelWrite {
            ctx: 7,
            submit_id: 655,
            packet_va: 0xa000,
            va: 0xb000,
            value: u64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            width: 8,
            segments: vec![(9, 104, 4), (9, 20, 4)],
        }]);
        capture
            .fault(&IbFault {
                ctx: 2,
                submit_id: 657,
                root_index: 5,
                depth: 0,
                ib,
                packet_offset: 8,
                consumed: bytes.clone(),
                reread: Ok(bytes),
                segments: vec![(9, 100, 8), (9, 20, 8)],
            })
            .unwrap();
        let provenance =
            std::fs::read_to_string(directory.join("ib-write-provenance.jsonl")).unwrap();
        assert_eq!(provenance.lines().count(), 2);
        for line in provenance.lines() {
            assert!(line.contains("\"writer_submit\":655"));
            assert!(line.contains("\"writer_ctx\":7"));
            assert!(line.contains("\"matches_admission\":true"));
        }
        assert!(provenance.contains("\"ib_offset\":4"));
        assert!(provenance.contains("\"ib_offset\":8"));
        capture.reset_contexts();
        assert!(capture.writes.is_empty());
        drop(capture);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn fault_generations_keep_previous_bytes_and_each_current_descriptor_length() {
        use crate::{Backing, GPU_WRITE};
        use opgpu_pm4::{
            header::{pkt3, PKT3_NOP_PAD},
            opcode,
            words::to_bytes,
        };
        let directory = std::env::temp_dir().join(format!(
            "opgpu-generations-{}-{}",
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
                    size: 64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 9,
                    backing_offset: 0,
                },
            )
            .unwrap();
        let original = to_bytes(&[PKT3_NOP_PAD; 16]);
        let mut pages = PageImages::default();
        pages.insert(9, 0, original.clone()).unwrap();
        let short = crate::Ib {
            va: 0x10000,
            dwords: 8,
            kind: 0,
        };
        let mut submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![short],
        };
        // Diagnostic history remains available after ordinary capture stops.
        capture.records = 4096;
        capture
            .observe(&runtime, &pages, &dump::submit_message(&submit, 1))
            .unwrap();
        pages
            .write(9, 28, &pkt3(opcode::NOP, 0, false).to_le_bytes())
            .unwrap();
        submit.submit_id = 2;
        submit.ibs.push(crate::Ib {
            dwords: 16,
            ..short
        });
        capture
            .observe(&runtime, &pages, &dump::submit_message(&submit, 2))
            .unwrap();
        let mut current = vec![0; 32];
        pages.read(9, 0, &mut current).unwrap();
        capture
            .fault(&crate::executor::IbFault {
                ctx: 1,
                submit_id: 2,
                root_index: 0,
                depth: 0,
                ib: short,
                packet_offset: 28,
                consumed: current.clone(),
                reread: Ok(current.clone()),
                segments: vec![(9, 0, 32)],
            })
            .unwrap();
        let rows = std::fs::read_to_string(directory.join("fault-00-generations.jsonl")).unwrap();
        let rows: Vec<_> = rows.lines().collect();
        assert_eq!(rows.len(), 3);
        assert!(
            rows[0].contains("\"submit_id\":1") && rows[0].contains("\"terminal_offset\":null")
        );
        assert!(rows[1].contains("\"dwords\":8") && rows[1].contains("\"terminal_offset\":28"));
        assert!(rows[2].contains("\"dwords\":16") && rows[2].contains("\"terminal_offset\":null"));
        assert_eq!(
            std::fs::read(directory.join("fault-00-generation-000.bin")).unwrap(),
            original[..32]
        );
        assert_eq!(
            std::fs::read(directory.join("fault-00-generation-001.bin")).unwrap(),
            current
        );
        // Later complete generations must be kept after the ordinary capture
        // budget is exhausted, including two descriptors of the same VA.
        pages.write(9, 0, &original).unwrap();
        for id in 3..303 {
            submit.submit_id = id;
            capture
                .observe(&runtime, &pages, &dump::submit_message(&submit, id as u32))
                .unwrap();
        }
        let following =
            std::fs::read_to_string(directory.join("fault-00-following.jsonl")).unwrap();
        let following: Vec<_> = following.lines().collect();
        assert_eq!(following.len(), 4);
        assert!(following[..2]
            .iter()
            .all(|row| row.contains("\"submit_id\":3")));
        assert!(following[2..]
            .iter()
            .all(|row| row.contains("\"submit_id\":4")));
        assert!(following
            .iter()
            .all(|row| row.contains("\"terminal_offset\":null")));
        assert_eq!(
            std::fs::read(directory.join("fault-00-following-001.bin")).unwrap(),
            original
        );
        assert_eq!(capture.following[0].remaining, 0);
        assert_eq!(capture.generations.len(), 256);
        assert_eq!(
            capture.generation_bytes,
            capture
                .generations
                .iter()
                .map(|g| g.bytes.len())
                .sum::<usize>()
        );
        capture.reset_contexts();
        assert!(capture.generations.is_empty() && capture.admitted.is_empty());
        assert_eq!(capture.generation_bytes, 0);
        assert!(capture.following.is_empty());
        drop(capture);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
