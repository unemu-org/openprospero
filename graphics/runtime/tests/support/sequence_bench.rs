// SPDX-License-Identifier: BSD-2-Clause
//! Ordered admission snapshots. Captures are external; print counters only.
use opgpu_runtime::{
    clock::Clock,
    dump::{self, Dump, Record},
    *,
};
use opgpu_vhost::proto::Message;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

// One explicit clock per replay window; advancing display ticks never sleeps.
struct Time(u128);
impl Default for Time {
    fn default() -> Self {
        Self(1_000_000)
    }
}
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        self.0
    }
    fn wait_until_ns(&mut self, deadline: u128) -> Result<(), Fault> {
        self.0 = self.0.max(deadline);
        Ok(())
    }
}
#[derive(Default)]
struct Output {
    events: Vec<Event>,
}
impl Sink for Output {
    fn event(&mut self, event: Event) {
        self.events.push(event);
    }
    fn log(&mut self, _: Log) {}
}
// Default capabilities match vhost RamBacking: fresh comparisons are required.
// Tracking is an explicit diagnostic control, never an implicit replay shortcut.
struct Memory {
    pages: PageImages,
    tracked: bool,
    shared: Option<super::shared_ram::SharedRam>,
}
impl Backing for Memory {
    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        self.shared.as_ref()?.shared_regions()
    }

    fn shared_region(&self, id: u32, off: u64, len: usize) -> Option<opgpu_vulkan::SharedRegion> {
        self.shared.as_ref()?.shared_region(id, off, len)
    }
    fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
        self.shared.as_ref().map_or_else(
            || self.pages.check(id, off, n, write),
            |s| s.check(id, off, n, write),
        )
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        if let Some(s) = &self.shared {
            s.read(id, off, out)
        } else {
            self.pages.read(id, off, out)
        }
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        if let Some(s) = &self.shared {
            s.read_changed(id, off, out)
        } else {
            self.pages.read_changed(id, off, out)
        }
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        if let Some(s) = &mut self.shared {
            s.write(id, off, bytes)
        } else {
            self.pages.write(id, off, bytes)
        }
    }
    fn write_release(&mut self, spans: &[(u32, u64, usize)], bytes: &[u8]) -> Result<(), String> {
        if let Some(shared) = &mut self.shared {
            shared.write_release(spans, bytes)
        } else {
            self.pages.write_release(spans, bytes)
        }
    }
    fn publish(&mut self) -> Result<(), String> {
        if let Some(shared) = &mut self.shared {
            shared.publish()
        } else {
            self.pages.publish()
        }
    }
    fn generation(&self, id: u32, off: u64, n: usize) -> Result<Option<u64>, String> {
        if self.tracked {
            self.pages.generation(id, off, n)
        } else {
            Ok(None)
        }
    }
    fn revision(&self) -> Option<u64> {
        if self.tracked {
            self.pages.revision()
        } else {
            None
        }
    }
    fn changes_since(&self, r: u64) -> Option<Vec<(u32, u64, u64)>> {
        if self.tracked {
            self.pages.changes_since(r)
        } else {
            None
        }
    }
}
struct Snapshot {
    pages: Vec<(u32, u64, Vec<u8>)>,
    budget: u64,
    setup: Vec<Vec<u8>>,
    submit: Vec<u8>,
    ctx: u32,
    id: u64,
    flip_token: u64,
    seed: Vec<(u32, u64, Vec<u8>)>,
    ordered: Vec<Vec<u8>>,
    maps: Vec<Map>,
    registrations: Vec<display::Registration>,
    label_history: Option<Vec<display::LabelPublication>>,
    state: opgpu_runtime::executor::State,
}
impl Snapshot {
    fn read(path: &PathBuf, previous: Vec<(u32, u64, Vec<u8>)>) -> Result<Self, Fault> {
        let bad = |s: &str| Fault::BadMessage(s.into());
        let budget = std::env::var("OPGPU_SEQUENCE_BYTES")
            .map(|s| {
                s.parse::<u64>()
                    .map_err(|_| bad("invalid sequence byte budget"))
            })
            .unwrap_or(Ok(4 * 1024 * 1024 * 1024))?;
        let input = std::io::BufReader::new(
            std::fs::File::open(path).map_err(|e| bad(&format!("capture open: {e}")))?,
        );
        let mut reader = dump::RecordReader::new(input, budget)?;
        let window = reader.streamed;
        let version = reader.version;
        let mut label_history = None;
        let mut messages = Vec::new();
        let mut pages = Vec::new();
        let mut ordered = Vec::new();
        let mut image: BTreeMap<_, _> = if window {
            previous
                .into_iter()
                .map(|(id, off, bytes)| ((id, off), bytes))
                .collect()
        } else {
            BTreeMap::new()
        };
        let mut covered = BTreeSet::new();
        while let Some(record) = reader.next_record()? {
            use dump::WindowRecord as R;
            if matches!(
                record,
                dump::WindowRecord::Page { .. }
                    | dump::WindowRecord::Zero { .. }
                    | dump::WindowRecord::Same { .. }
            ) && messages
                .last()
                .is_some_and(|b: &Vec<u8>| b[6..8] == 0x30u16.to_le_bytes())
            {
                return Err(bad("page records after state seed/actual submit"));
            }
            let (id, offset, bytes) = match record {
                R::LabelHistory { ctx, publications } => {
                    if label_history.is_some()
                        || messages.is_empty()
                        || messages
                            .last()
                            .is_some_and(|b: &Vec<u8>| b[6..8] == 0x30u16.to_le_bytes())
                    {
                        return Err(bad("label history must occur once before state seed"));
                    }
                    label_history = Some((ctx, publications));
                    continue;
                }
                R::Message(bytes) => {
                    messages.push(bytes);
                    continue;
                }
                R::Ordered(bytes) => {
                    if !messages.is_empty() || !covered.is_empty() || ordered.len() == 64 {
                        return Err(bad("ordered display records must precede admission setup"));
                    }
                    let h = opgpu_vhost::proto::Header::parse(&bytes)
                        .map_err(|_| bad("display header"))?;
                    let valid = match h.ty {
                        0x31 => matches!(Message::parse(&bytes), Some(Ok(_))),
                        0x40 => bytes.len() == 56,
                        0x41 => bytes.len() == 28,
                        0x42 => bytes.len() == 36,
                        _ => false,
                    };
                    if !valid {
                        return Err(bad("ordered record must be an exact display command"));
                    }
                    ordered.push(bytes);
                    continue;
                }
                R::Page { id, offset, bytes } => (id, offset, bytes),
                R::Zero { id, offset, len } => (id, offset, vec![0; len as usize]),
                R::Same { id, offset, len } => {
                    let mut at = offset;
                    while at < offset + len {
                        let n = (offset + len - at).min(16384 - at % 16384);
                        if !covered.insert((id, at))
                            || image.get(&(id, at)).map(Vec::len) != Some(n as usize)
                        {
                            return Err(bad("duplicate or unbased SAME chunk"));
                        }
                        at += n;
                    }
                    continue;
                }
                R::Expected(_) => return Err(bad("sequence requires admission snapshots")),
            };
            if window {
                if !covered.insert((id, offset)) {
                    return Err(bad("duplicate window chunk"));
                }
                image.insert((id, offset), bytes);
            } else {
                pages.push((id, offset, bytes));
            }
        }
        let submit = messages.pop().ok_or_else(|| bad("missing actual submit"))?;
        let Some(Ok((
            _,
            Message::Submit {
                ctx,
                submit_id: id,
                flip_token,
                ..
            },
        ))) = Message::parse(&submit)
        else {
            return Err(bad("last message must be a submit"));
        };
        let seed_submit = messages.last().ok_or_else(|| bad("missing state seed"))?;
        let Some(Ok((
            _,
            Message::Submit {
                ctx: seed_ctx,
                submit_id: 0,
                packets,
                ..
            },
        ))) = Message::parse(seed_submit)
        else {
            return Err(bad("capture requires its state seed"));
        };
        if packets.len() != 1 || seed_ctx != ctx {
            return Err(bad("state seed context/count"));
        }
        let mut runtime = Runtime::default();
        let mut empty = PageImages::default();
        let mut output = Output::default();
        for bytes in &messages[..messages.len() - 1] {
            let h = opgpu_vhost::proto::Header::parse(bytes).map_err(|_| bad("setup header"))?;
            if !matches!(h.ty, 0x10 | 0x20 | 0x40)
                || bytes.get(16..20) != Some(ctx.to_le_bytes().as_slice())
            {
                return Err(bad("invalid admission setup command/context"));
            }
            dump::execute_message(
                &mut runtime,
                &mut empty,
                bytes,
                &mut Time::default(),
                &mut output,
            )?;
        }
        let entries = runtime.device.mappings.entries(ctx)?;
        let seed_map = entries
            .iter()
            .find(|m| m.va == packets[0].va)
            .ok_or_else(|| bad("missing seed MAP"))?
            .clone();
        if entries
            .iter()
            .any(|m| m.va != seed_map.va && m.backing == seed_map.backing)
        {
            return Err(bad("state seed must have independent backing"));
        }
        if window {
            // Reconstruct only the exact merged MAP spans. Stale previous chunks
            // are dropped; extra, overlapping, partial and absent chunks fail.
            let mut spans: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
            for m in entries.iter() {
                spans.entry(m.backing).or_default().push((
                    m.backing_offset,
                    m.backing_offset
                        .checked_add(m.size)
                        .ok_or_else(|| bad("MAP overflow"))?,
                ));
            }
            for (id, mut ranges) in spans {
                ranges.sort_unstable();
                let mut merged: Vec<(u64, u64)> = Vec::new();
                for (lo, hi) in ranges {
                    if let Some(last) = merged.last_mut().filter(|last| lo <= last.1) {
                        last.1 = last.1.max(hi);
                    } else {
                        merged.push((lo, hi));
                    }
                }
                for (mut at, end) in merged {
                    while at < end {
                        let n = (end - at).min(16384 - at % 16384);
                        if !covered.remove(&(id, at)) {
                            return Err(bad("uncovered MAP chunk"));
                        }
                        let bytes = image
                            .remove(&(id, at))
                            .ok_or_else(|| bad("missing MAP chunk"))?;
                        if bytes.len() != n as usize {
                            return Err(bad("window chunk extent"));
                        }
                        pages.push((id, at, bytes));
                        at += n;
                    }
                }
            }
            if !covered.is_empty() {
                return Err(bad("window chunks outside merged MAP spans"));
            }
        }
        // Legacy pages can span multiple chunks; validate physical coverage
        // without cloning them or requiring the streamed chunk layout.
        if !window {
            let mut actual: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
            for (id, off, bytes) in &pages {
                if bytes.is_empty() {
                    return Err(bad("empty admission page"));
                }
                actual.entry(*id).or_default().push((
                    *off,
                    off.checked_add(bytes.len() as u64)
                        .ok_or_else(|| bad("page overflow"))?,
                ));
            }
            for ranges in actual.values_mut() {
                ranges.sort_unstable();
                if ranges.windows(2).any(|w| w[0].1 > w[1].0) {
                    return Err(bad("overlapping admission pages"));
                }
            }
            for m in entries.iter() {
                let mut at = m.backing_offset;
                let end = at.checked_add(m.size).ok_or_else(|| bad("MAP overflow"))?;
                for &(lo, hi) in actual.get(&m.backing).into_iter().flatten() {
                    if lo <= at && at < hi {
                        at = hi;
                    }
                    if at >= end {
                        break;
                    }
                }
                if at < end {
                    return Err(bad("uncovered MAP span"));
                }
            }
        }
        let mut seed = Vec::new();
        pages.retain_mut(|(id, off, bytes)| {
            if *id == seed_map.backing {
                seed.push((*id, *off, std::mem::take(bytes)));
                false
            } else {
                true
            }
        });
        if seed.is_empty() {
            return Err(bad("missing state seed pages"));
        }
        for (id, off, bytes) in &seed {
            empty.insert(*id, *off, bytes.clone())?;
        }
        let summary = dump::execute_message(
            &mut runtime,
            &mut empty,
            seed_submit,
            &mut Time::default(),
            &mut output,
        )?
        .ok_or_else(|| bad("missing seed summary"))?;
        if summary.faults != 0 {
            return Err(bad("invalid state seed execution"));
        }
        let maps = runtime
            .device
            .mappings
            .entries(ctx)?
            .iter()
            .filter(|m| m.va != seed_map.va)
            .cloned()
            .collect();
        let state = runtime
            .state(ctx)
            .ok_or_else(|| bad("missing snapshot context"))?
            .clone();
        for bytes in &ordered {
            // All ordered commands must belong to this window's context.
            if bytes.get(16..20) != Some(ctx.to_le_bytes().as_slice()) {
                return Err(bad("ordered record context"));
            }
        }
        if version == 2 && label_history.is_none() {
            return Err(bad("missing v2 label history"));
        }
        let label_history = label_history
            .map(|(history_ctx, publications)| {
                if history_ctx != ctx {
                    return Err(bad("label history context"));
                }
                runtime.restore_label_publications(ctx, &publications)?;
                Ok(publications)
            })
            .transpose()?;
        let registrations = runtime.registrations(ctx);
        Ok(Self {
            budget,
            pages,
            setup: messages,
            submit,
            ctx,
            id,
            flip_token,
            seed,
            ordered,
            maps,
            registrations,
            label_history,
            state,
        })
    }
    fn initialize(&mut self, shared: bool, clock: &mut Time) -> Result<(Runtime, Memory), Fault> {
        let mut runtime = Runtime::default();
        runtime.limits = opgpu_runtime::vhost::Session::new(Time::default())
            .runtime
            .limits;
        let mut pages = Memory {
            pages: PageImages::default(),
            tracked: std::env::var_os("OPGPU_SEQUENCE_TRACKED").is_some(),
            shared: None,
        };
        if shared {
            let count = self.pages.len();
            self.pages.append(&mut self.seed);
            let ram = super::shared_ram::SharedRam::new(&self.pages, self.budget);
            self.seed = self.pages.split_off(count);
            pages.shared = Some(ram.map_err(Fault::BadMessage)?);
        } else {
            for (id, off, bytes) in self.pages.iter().chain(&self.seed) {
                pages.pages.insert(*id, *off, bytes.clone())?;
            }
        }
        for bytes in &self.setup {
            dump::execute_message(
                &mut runtime,
                &mut pages,
                bytes,
                clock,
                &mut Output::default(),
            )?;
        }
        if let Some(history) = &self.label_history {
            runtime.restore_label_publications(self.ctx, history)?;
        }
        Ok((runtime, pages))
    }
}

#[derive(Default, Debug)]
struct Admission {
    compared: u64,
    equal: u64,
    changed: u64,
    written: u64,
    pages: u64,
}
/// Apply exactly the next captured admission, updating only differing 4 KiB
/// runs. Matching GPU outputs and all their generations survive the boundary.
/// Snapshots do not distinguish CPU updates from divergent GPU output; counts
/// expose how much reconciliation was necessary instead of guessing ownership.
fn reconcile(pages: &mut impl Backing, incoming: &[(u32, u64, Vec<u8>)]) -> Admission {
    let mut stats = Admission::default();
    for (id, off, expected) in incoming {
        let mut actual = vec![0; expected.len()];
        pages
            .read(*id, *off, &mut actual)
            .expect("consecutive captures must have the same backing extents");
        stats.compared += expected.len() as u64;
        if actual == *expected {
            stats.equal += expected.len() as u64;
            continue;
        }
        stats.pages += 1;
        stats.changed += actual.iter().zip(expected).filter(|(a, b)| a != b).count() as u64;
        let mut start = None;
        for lo in (0..expected.len()).step_by(4096) {
            let hi = (lo + 4096).min(expected.len());
            if actual[lo..hi] != expected[lo..hi] {
                start.get_or_insert(lo);
            } else if let Some(begin) = start.take() {
                pages
                    .write(*id, *off + begin as u64, &expected[begin..lo])
                    .unwrap();
                stats.written += (lo - begin) as u64;
            }
        }
        if let Some(begin) = start {
            pages
                .write(*id, *off + begin as u64, &expected[begin..])
                .unwrap();
            stats.written += (expected.len() - begin) as u64;
        }
    }
    stats
}
fn state_mismatches(
    actual: &opgpu_runtime::executor::State,
    expected: &opgpu_runtime::executor::State,
) -> usize {
    let mut mismatches = 0;
    for w in opgpu_pm4::Window::ALL {
        let a: Vec<_> = actual.regs.iter(w).collect();
        let b: Vec<_> = expected.regs.iter(w).collect();
        let aa: BTreeMap<_, _> = a.into_iter().collect();
        let bb: BTreeMap<_, _> = b.into_iter().collect();
        mismatches += aa.iter().filter(|(k, v)| bb.get(k) != Some(v)).count();
        mismatches += bb.keys().filter(|k| !aa.contains_key(k)).count();
    }
    mismatches += usize::from(actual.instances != expected.instances);
    mismatches += usize::from(actual.index_type != expected.index_type);
    mismatches += usize::from(actual.index_base != expected.index_base);
    mismatches += usize::from(actual.index_buffer_size != expected.index_buffer_size);
    mismatches
}

// Replay correctness observation. Hash raw registered storage (including
// layout padding) in bounded pieces, outside the display execution timer.
fn flip_hash(
    runtime: &Runtime,
    pages: &impl Backing,
    ctx: u32,
    port: u32,
    buffer: u32,
) -> Result<String, String> {
    if buffer == u32::MAX {
        return Ok("blank".into());
    }
    let registration = runtime
        .registration(ctx, port, buffer)
        .ok_or("unregistered buffer")?;
    let layout = scanout::layout(registration)?;
    let mut hash = 0xcbf29ce484222325u64;
    let mut bytes = [0; 16384];
    let mut offset = 0;
    while offset < layout.slice_bytes() {
        let n = (layout.slice_bytes() - offset).min(bytes.len() as u64) as usize;
        runtime
            .device
            .mappings
            .read(
                pages,
                ctx,
                registration
                    .va
                    .checked_add(offset)
                    .ok_or("scanout address overflow")?,
                &mut bytes[..n],
            )
            .map_err(|e| e.to_string())?;
        for byte in &bytes[..n] {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
        offset += n as u64;
    }
    Ok(format!("{hash:016x}"))
}

fn replay_display(
    runtime: &mut Runtime,
    pages: &mut impl Backing,
    ordered: &[Vec<u8>],
    clock: &mut Time,
    window: usize,
    index: usize,
) {
    for bytes in ordered {
        let ty = u16::from_le_bytes(bytes[6..8].try_into().unwrap());
        let start = std::time::Instant::now();
        let result = dump::execute_message(runtime, pages, bytes, clock, &mut Output::default());
        let flip_us = start.elapsed().as_micros();
        if let Err(error) = &result {
            eprintln!(
                "sequence_display_error window={window} index={index} type={ty:#x} error={error:?}"
            );
        }
        if let Some(Ok((
            _,
            Message::Flip {
                ctx,
                videoout,
                buffer_index,
                flip_mode,
                submit_id,
                ..
            },
        ))) = Message::parse(bytes)
        {
            let hash = if result.is_ok() {
                flip_hash(runtime, pages, ctx, videoout, buffer_index).unwrap_or_else(|error| {
                    eprintln!("sequence_display_error window={window} index={index} type={ty:#x} error={error:?}");
                    "unavailable".into()
                })
            } else {
                "unavailable".into()
            };
            eprintln!("sequence_flip window={window} index={index} ctx={ctx} port={videoout} buffer={buffer_index} mode={flip_mode} submit={submit_id} flip_us={flip_us} hash={hash}");
        }
    }
}

pub fn run() {
    let list = std::env::var_os("OPGPU_SEQUENCE_LIST").expect("OPGPU_SEQUENCE_LIST");
    let paths: Vec<PathBuf> = std::fs::read_to_string(list)
        .unwrap()
        .lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    assert!(
        paths.len() >= 3,
        "need an untimed prefix and two consecutive measured admission snapshots"
    );
    let windows: usize = std::env::var("OPGPU_SEQUENCE_WINDOWS")
        .unwrap_or_else(|_| "5".into())
        .parse()
        .unwrap();
    assert!(windows > 0);
    let audit = std::env::var_os("OPGPU_SEQUENCE_AUDIT").is_some();
    let mode = std::env::var("OPGPU_SEQUENCE_MODE").unwrap_or_else(|_| "normal".into());
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    // Diagnostic modes are explicitly benchmark-only; live defaults are normal.
    engine.profile_other = true;
    engine.disable_host_import = std::env::var_os("OPGPU_DISABLE_HOST_IMPORT").is_some();
    engine.cpu_tiling = std::env::var_os("OPGPU_CPU_TILING").is_some();
    engine.cpu_depth_stencil_tiling = std::env::var_os("OPGPU_CPU_DEPTH_STENCIL_TILING").is_some();
    engine.immediate_htile = std::env::var_os("OPGPU_IMMEDIATE_HTILE").is_some();
    engine.eager_depth_publication = std::env::var_os("OPGPU_EAGER_DEPTH_PUBLICATION").is_some();
    engine.profile_sync = std::env::var_os("OPGPU_PROFILE_SYNC").is_some();
    engine.profile_draws = std::env::var_os("OPGPU_GPU_TIMESTAMPS").is_some();
    engine.diagnostic = match mode.as_str() {
        "normal" => opgpu_runtime::draw::DrawDiagnostic::Normal,
        "trivial_fs" => opgpu_runtime::draw::DrawDiagnostic::TrivialFragment,
        "discard" => opgpu_runtime::draw::DrawDiagnostic::RasterDiscard,
        _ => panic!("unknown diagnostic mode"),
    };
    let mut measured = Vec::new();
    let mut measured_import = [0u64; 4];
    // A full window warms every pipeline. Each subsequent independent window
    // begins with an untimed prefix submit, then preserves RAM, mappings, state
    // and renderer for all measured consecutive submits. No fictitious wrap
    // from the last captured submit back to the first is timed as live work.
    for window in 0..=if audit { 0 } else { windows } {
        let mut clock = Time::default();
        let mut frame = Snapshot::read(&paths[0], Vec::new()).expect("first admission");
        // Shared, importable RAM is the live backend default. Tracking is an
        // explicit CPU-only diagnostic that uses PageImages instead.
        let shared = std::env::var_os("OPGPU_SEQUENCE_TRACKED").is_none();
        let (mut runtime, mut pages) = frame
            .initialize(shared, &mut clock)
            .expect("replay RAM initialization");
        assert!(
            !pages.tracked || pages.shared.is_none(),
            "shared guest RAM is untracked, like live vhost"
        );
        if let Some(regions) = pages.shared_regions() {
            let mapped_bytes: u64 = regions.iter().map(|(_, _, r)| r.region_len).sum();
            eprintln!("sequence_ram window={window} shared_regions={} mapped_bytes={mapped_bytes} byte_budget={}", regions.len(), frame.budget);
        }
        let maps = frame.maps.clone();
        if window == 0 {
            for map in &frame.maps {
                let attr = map.attr;
                eprintln!("sequence_map ctx={} va={:#x} size={} attr={attr:#x} cpu_r={} cpu_w={} gpu_r={} gpu_w={} kind={} backing={} offset={}",
                    frame.ctx, map.va, map.size, attr & 1, (attr >> 1) & 1,
                    (attr >> 4) & 1, (attr >> 5) & 1, (attr >> 12) & 15,
                    map.backing, map.backing_offset);
            }
        }
        if !audit {
            runtime.lane.draws = Some(engine);
        }
        let mut previous = None;
        for (index, path) in paths.iter().enumerate() {
            let preparation = std::time::Instant::now();
            if index != 0 {
                let previous = std::mem::take(&mut frame.pages);
                frame = Snapshot::read(path, previous).expect("next admission");
            }
            assert_eq!(
                frame.maps, maps,
                "mapping discontinuity: need a boundary-complete capture"
            );
            if let Some((ctx, id)) = previous {
                assert_eq!(
                    (frame.ctx, frame.id),
                    (ctx, id + 1),
                    "capture gap; never call sparse captures consecutive"
                );
            }
            previous = Some((frame.ctx, frame.id));
            replay_display(
                &mut runtime,
                &mut pages,
                &frame.ordered,
                &mut clock,
                window,
                index,
            );
            assert_eq!(
                runtime.registrations(frame.ctx),
                frame.registrations,
                "display registration discontinuity before submit {}",
                frame.id
            );
            if let Some(history) = &frame.label_history {
                assert_eq!(
                    runtime.label_publications(frame.ctx),
                    *history,
                    "display label history discontinuity before submit {}",
                    frame.id
                );
            }
            let mismatches = state_mismatches(runtime.state(frame.ctx).unwrap(), &frame.state);
            assert_eq!(
                mismatches, 0,
                "state discontinuity before submit {}; no per-submit reseeding is allowed",
                frame.id
            );
            let admission = if index == 0 {
                Admission::default()
            } else {
                reconcile(&mut pages, &frame.pages)
            };
            let submit = frame.submit.clone();
            let id = frame.id;
            let flip_token = frame.flip_token;
            // Retain the admission image for the next file's SAME records.
            let preparation_us = preparation.elapsed().as_micros();
            let warmup = window == 0 || index == 0;
            let before = runtime.lane.draws.as_ref().map(|e| {
                (
                    e.phase_stats(),
                    e.host_stats(),
                    e.texture_stats(),
                    e.target_loads,
                    e.target_readbacks,
                    e.other_stats(),
                    e.depth_handoffs,
                    e.surface_stats(),
                    (e.host_import_stats(), e.host_import_fallbacks()),
                    (
                        e.mirror_uploaded_bytes,
                        e.mirror_stats.refreshed_bytes,
                        e.native_texture_stats().checked_bytes,
                        e.mirror_stats.imported_bytes,
                        e.mirror_cleared_bytes,
                    ),
                    e.sync_reasons.clone(),
                    (
                        e.sync_points,
                        e.clean_drops,
                        e.immediate_draws,
                        e.immediate_us,
                        e.immediate_store_us,
                        e.reloads_same_surface,
                        e.feedback_retries,
                        e.read_set_bytes,
                        e.read_set_attachment_bytes,
                        e.deferred_htile_draws,
                    ),
                    e.mirror_stats,
                )
            });
            let mut output = Output::default();
            let prep_before = runtime
                .lane
                .draws
                .as_ref()
                .filter(|e| e.profile_sync)
                .map(|e| (e.prep_stats(), e.mirror_stats));
            let pipeline_before = runtime.lane.draws.as_ref().map(|e| e.pipeline_stats());
            eprintln!("sequence_begin window={window} index={index} submit={id} mode={mode} tracked={} warmup={warmup}",pages.tracked);
            let start = std::time::Instant::now();
            let summary =
                dump::execute_message(&mut runtime, &mut pages, &submit, &mut clock, &mut output)
                    .expect("ordered submit")
                    .unwrap();
            let submit_us = start.elapsed().as_micros() as u64;
            assert_eq!(summary.faults, 0);
            assert!(!output
                .events
                .iter()
                .any(|e| matches!(e, Event::Error { .. })));
            assert!(matches!(
                output.events.last(),
                Some(Event::SubmitComplete { .. })
            ));
            eprintln!("sequence_admission window={window} submit={id} preparation_us={preparation_us} compared_bytes={} matching_bytes={} changed_bytes={} written_bytes={} changed_pages={} state_mismatches={mismatches}",admission.compared,admission.equal,admission.changed,admission.written,admission.pages);
            if let Some((
                p,
                h,
                t,
                loads,
                readbacks,
                old_other,
                handoffs,
                surfaces,
                (imports, fallback_before),
                copies,
                old_reasons,
                (
                    sync_points,
                    clean_drops,
                    immediate_draws,
                    immediate_us,
                    immediate_store_us,
                    reloads_same_surface,
                    feedback_retries,
                    read_set_bytes,
                    read_set_attachment_bytes,
                    deferred_htile_draws,
                ),
                mirror,
            )) = before
            {
                let e = runtime.lane.draws.as_ref().unwrap();
                let pp = e.phase_stats();
                let old_pipeline = pipeline_before.unwrap();
                let pipeline = e.pipeline_stats();
                let created = pipeline.pipelines_created - old_pipeline.pipelines_created;
                let hits = pipeline.pipeline_hits - old_pipeline.pipeline_hits;
                let compute_hits =
                    pipeline.compute_pipeline_hits - old_pipeline.compute_pipeline_hits;
                eprintln!("sequence_pipeline window={window} submit={id} warmup={warmup} created={created} graphics_hits={hits} compute_hits={compute_hits} compile_us={}", pipeline.compile_us - old_pipeline.compile_us);
                if !warmup {
                    assert_eq!(created, 0, "warm measured submit {id} recompiled pipelines");
                    assert_eq!(
                        hits, summary.executed_draws,
                        "every successful draw must reuse a warmed pipeline"
                    );
                }
                let hh = e.host_stats();
                let tt = e.texture_stats();
                assert_eq!(
                    (pp.queued_draws - p.queued_draws) + (e.immediate_draws - immediate_draws),
                    summary.executed_draws,
                    "every executed draw must be queued or immediate"
                );
                let staging = pp.staging_us - p.staging_us;
                let wait = pp.wait_us - p.wait_us;
                let tiling = hh.tiling_us - h.tiling_us;
                let refresh = hh.refresh_us - h.refresh_us;
                let writeback = hh.writeback_us - h.writeback_us;
                let other = submit_us as i128
                    - staging as i128
                    - wait as i128
                    - tiling as i128
                    - refresh as i128
                    - writeback as i128;
                eprintln!("sequence_submit window={window} index={index} submit={id} mode={mode} warmup={warmup} flip_token={flip_token} draws={} skipped={} submit_us={submit_us} staging_us={staging} wait_us={wait} tiling_us={tiling} refresh_us={refresh} writeback_us={writeback} other_us={other} record_us={} readback_us={} gpu_draw_ns={} gpu_batch_ns={} uploaded_bytes={} images_updated={} target_loads={} target_readbacks={}",summary.executed_draws,summary.skipped_draws,pp.record_us-p.record_us,pp.readback_us-p.readback_us,pp.gpu_draw_ns-p.gpu_draw_ns,pp.gpu_batch_ns-p.gpu_batch_ns,tt.uploaded_bytes-t.uploaded_bytes,tt.images_updated-t.images_updated,e.target_loads-loads,e.target_readbacks-readbacks);
                let sync_reasons = format!(
                    "{{{}}}",
                    e.sync_reasons
                        .iter()
                        .filter_map(|(reason, count)| {
                            let delta = count - old_reasons.get(reason).copied().unwrap_or(0);
                            (delta != 0).then(|| format!("{reason}:{delta}"))
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                );
                eprintln!("sequence_htile window={window} index={index} submit={id} deferred_htile_draws={} fallbacks_cumulative={:?}", e.deferred_htile_draws-deferred_htile_draws, e.htile_fallbacks);
                eprintln!("sequence_counters window={window} index={index} submit={id} warmup={warmup} sync_reasons={sync_reasons} clean_drops={} immediate_draws={} reloads_same_surface={} feedback_retries={} read_set_bytes={} read_set_attachment_bytes={} batches={} queued_draws={} mirror_rebuild_missing={} mirror_rebuild_ctx={} mirror_rebuild_maps={} mirror_rebuild_layout={} mirror_changed_entering={} mirror_changed_revalidated={} fence_waits={} command_buffers={} sync_points={} mirror_checked_pieces={} mirror_changed_pieces={} queue_idle_us={} target_written_bytes={} unchanged_publications={} immediate_us={} immediate_store_us={}",
                    e.clean_drops-clean_drops, e.immediate_draws-immediate_draws,
                    e.reloads_same_surface-reloads_same_surface, e.feedback_retries-feedback_retries,
                    e.read_set_bytes-read_set_bytes, e.read_set_attachment_bytes-read_set_attachment_bytes,
                    pp.batches-p.batches, pp.queued_draws-p.queued_draws,
                    e.mirror_stats.rebuild_missing-mirror.rebuild_missing,
                    e.mirror_stats.rebuild_ctx-mirror.rebuild_ctx,
                    e.mirror_stats.rebuild_maps-mirror.rebuild_maps,
                    e.mirror_stats.rebuild_layout-mirror.rebuild_layout,
                    e.mirror_stats.changed_entering-mirror.changed_entering,
                    e.mirror_stats.changed_revalidated-mirror.changed_revalidated,
                    pp.fence_waits-p.fence_waits, pp.command_buffers-p.command_buffers,
                    e.sync_points-sync_points, e.mirror_stats.checked_pieces-mirror.checked_pieces,
                    e.mirror_stats.changed_pieces-mirror.changed_pieces, pp.queue_idle_us-p.queue_idle_us,
                    hh.target_written_bytes-h.target_written_bytes,
                    hh.unchanged_publications-h.unchanged_publications,
                    e.immediate_us-immediate_us, e.immediate_store_us-immediate_store_us);
                if let Some((before, mirror_pieces)) = prep_before {
                    // Match live draw_batch other_us, which excludes more clocks
                    // than the historical sequence_submit other_us above.
                    let measured = staging + wait + tiling + refresh + writeback + hh.log_us
                        - h.log_us
                        + pp.record_us
                        - p.record_us
                        + pp.queue_submit_us
                        - p.queue_submit_us
                        + pp.readback_us
                        - p.readback_us
                        + pipeline.compile_us
                        - old_pipeline.compile_us;
                    let other_us = submit_us.saturating_sub(measured);
                    eprintln!("sequence_prep window={window} submit={id} warmup={warmup} other_us={other_us} {} prep_mirror_checked_pieces={} prep_mirror_compared_pieces={} prep_mirror_generation_reused_pieces={} prep_mirror_imported_pieces={}",
                        e.prep_stats().fields_since(before, u128::from(other_us)),
                        e.mirror_stats.checked_pieces - mirror_pieces.checked_pieces,
                        e.mirror_stats.compared_pieces - mirror_pieces.compared_pieces,
                        e.mirror_stats.generation_reused_pieces - mirror_pieces.generation_reused_pieces,
                        e.mirror_stats.imported_checked_pieces - mirror_pieces.imported_checked_pieces);
                }
                eprintln!("sequence_tiling window={window} submit={id} warmup={warmup} colour_detile_us={} depth_detile_us={} colour_tile_us={} depth_tile_us={} native_tiling_us={}", hh.colour_detile_us-h.colour_detile_us,hh.depth_detile_us-h.depth_detile_us,hh.colour_tile_us-h.colour_tile_us,hh.depth_tile_us-h.depth_tile_us,hh.native_tiling_us-h.native_tiling_us);
                assert_eq!(
                    tiling,
                    (hh.colour_detile_us - h.colour_detile_us)
                        + (hh.depth_detile_us - h.depth_detile_us)
                        + (hh.colour_tile_us - h.colour_tile_us)
                        + (hh.depth_tile_us - h.depth_tile_us)
                        + (hh.native_tiling_us - h.native_tiling_us)
                );
                for (reason, stats) in e.host_import_fallbacks() {
                    let before = fallback_before.get(reason).copied().unwrap_or_default();
                    if stats.requests != before.requests {
                        eprintln!("sequence_import_fallback window={window} submit={id} warmup={warmup} reason={reason} requests={} bytes={}",stats.requests-before.requests,stats.bytes-before.bytes);
                    }
                }
                let ii = e.host_import_stats();
                eprintln!("sequence_import window={window} submit={id} warmup={warmup} imported_regions={} fallback_regions={} retained_bytes={} selected_bytes={} direct_published_bytes={} imported_shader_bytes={} attachment_source_bytes={} texture_source_bytes={} fallback_requests={} fragmented_views={} translation_bytes={}",ii.regions-imports.regions,ii.fallback_regions-imports.fallback_regions,ii.imported_bytes,ii.selected_bytes-imports.selected_bytes,ii.published_bytes-imports.published_bytes,e.mirror_stats.imported_bytes-copies.3,ii.attachment_bytes-imports.attachment_bytes,ii.texture_bytes-imports.texture_bytes,ii.fallback_requests-imports.fallback_requests,ii.fragmented_views-imports.fragmented_views,ii.translation_bytes-imports.translation_bytes);
                eprintln!("sequence_copy window={window} submit={id} warmup={warmup} staged_bytes={} mirror_uploaded_bytes={} mirror_refreshed_bytes={} native_checked_bytes={} cpu_target_written_bytes={} mirror_cleared_bytes={} gpu_cleared_bytes={}",pp.staged_bytes-p.staged_bytes,e.mirror_uploaded_bytes-copies.0,e.mirror_stats.refreshed_bytes-copies.1,e.native_texture_stats().checked_bytes-copies.2,hh.target_written_bytes-h.target_written_bytes,e.mirror_cleared_bytes-copies.4,pp.cleared_bytes-p.cleared_bytes);
                let ss = e.surface_stats();
                eprintln!("sequence_surface window={window} submit={id} warmup={warmup} detile_dispatches={} tile_dispatches={} expansion_dispatches={} gpu_surface_ns={}",ss.detiles-surfaces.detiles,ss.tiles-surfaces.tiles,ss.expansions-surfaces.expansions,ss.gpu_ns-surfaces.gpu_ns);
                eprintln!("sequence_depth_transfer window={window} submit={id} warmup={warmup} gpu_depth_detile_bytes={} gpu_depth_tile_bytes={} gpu_stencil_detile_bytes={} gpu_stencil_tile_bytes={} cpu_depth_tiling_control={} cpu_depth_tiling_plan={}",
                    ss.depth_detile_bytes-surfaces.depth_detile_bytes,
                    ss.depth_tile_bytes-surfaces.depth_tile_bytes,
                    ss.stencil_detile_bytes-surfaces.stencil_detile_bytes,
                    ss.stencil_tile_bytes-surfaces.stencil_tile_bytes,
                    hh.cpu_depth_tiling_control-h.cpu_depth_tiling_control,
                    hh.cpu_depth_tiling_plan-h.cpu_depth_tiling_plan);
                let names = [
                    "program_decode",
                    "native_compile_attachments",
                    "geometry_mirror",
                    "device_load",
                    "heap_parameters",
                    "pipeline_draw_prepare",
                    "publication",
                    "draw_residual",
                ];
                let times: Vec<_> = e
                    .other_stats()
                    .into_iter()
                    .zip(old_other)
                    .map(|(a, b)| a - b)
                    .collect();
                let log = hh.log_us - h.log_us;
                let record = pp.record_us - p.record_us;
                let readback = pp.readback_us - p.readback_us;
                let residual =
                    other - (times.iter().sum::<u64>() + log + record + readback) as i128;
                eprintln!("sequence_other window={window} submit={id} warmup={warmup} {} log_us={log} record_us={record} readback_us={readback} executor_residual_us={residual} depth_handoffs={}",names.iter().zip(times).map(|(name,us)|format!("{name}_us={us}")).collect::<Vec<_>>().join(" "),e.depth_handoffs-handoffs);
                if !warmup {
                    // A consecutive window includes synchronization-only and
                    // untextured submits. Role coverage is required across the
                    // measured window below; every submit still prints all
                    // role bytes and named fallback reasons above.
                    for (total, bytes) in measured_import.iter_mut().zip([
                        ii.published_bytes - imports.published_bytes,
                        ii.attachment_bytes - imports.attachment_bytes,
                        ii.texture_bytes - imports.texture_bytes,
                        e.mirror_stats.imported_bytes - copies.3,
                    ]) {
                        *total += bytes;
                    }
                    measured.push(submit_us);
                }
            } else {
                eprintln!("sequence_inventory submit={id} draws={} skipped={} state_mismatches={mismatches}",summary.executed_draws + summary.skipped_draws,summary.skipped_draws);
            }
        }
        if !audit {
            engine = runtime.lane.draws.take().unwrap();
        } else {
            engine = Default::default();
        }
    }
    if !audit && std::env::var_os("OPGPU_SEQUENCE_REQUIRE_HOST_IMPORT").is_some() {
        let stats = engine.host_import_stats();
        assert!(
            stats.regions > 0 && measured_import.iter().all(|&bytes| bytes > 0),
            "measured import benchmark fell back: measured_roles={measured_import:?} stats={stats:?} shader_bytes={} reasons={:?}",
            engine.mirror_stats.imported_bytes,
            engine.host_import_fallbacks()
        );
    }
    if !audit {
        let mean = measured.iter().sum::<u64>() as f64 / measured.len() as f64;
        measured.sort_unstable();
        eprintln!("sequence_summary mode={mode} windows={windows} measured_submits={} mean_ms_per_submit={:.3} median_ms_per_submit={:.3} no_reset_within_window=true",measured.len(),mean/1000.,measured[measured.len()/2] as f64/1000.);
    }
}

#[test]
fn reconciliation_preserves_equal_gpu_bytes_and_generations() {
    let mut pages = PageImages::default();
    pages.insert(1, 0, vec![7; 16384]).unwrap();
    pages.write(1, 0, &[9]).unwrap();
    let generation = pages.generation(1, 0, 16384).unwrap();
    let mut incoming = vec![7; 16384];
    incoming[0] = 9;
    let a = reconcile(&mut pages, &[(1, 0, incoming.clone())]);
    assert_eq!(a.written, 0);
    assert_eq!(pages.generation(1, 0, 16384).unwrap(), generation);
    incoming[8192] = 11;
    let a = reconcile(&mut pages, &[(1, 0, incoming.clone())]);
    assert_eq!(a.changed, 1);
    assert_eq!(a.written, 4096);
    let mut actual = vec![0; 16384];
    pages.read(1, 0, &mut actual).unwrap();
    assert_eq!(actual, incoming);
}

#[test]
fn sequence_virtual_clock_advances_without_sleeping() {
    let mut clock = Time::default();
    let deadline = clock.elapsed_ns() + 1_000_000_000;
    let start = std::time::Instant::now();
    clock.wait_until_ns(deadline).unwrap();
    assert!(start.elapsed() < std::time::Duration::from_millis(500));
    assert_eq!(clock.elapsed_ns(), deadline);
    clock.wait_until_ns(deadline - 1).unwrap();
    assert_eq!(clock.elapsed_ns(), deadline);
}

// Authored window fixtures. No external capture data is consulted.
fn sequence_fixture(delta: bool) -> Vec<dump::WindowRecord> {
    use dump::WindowRecord as R;
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    let nop = to_bytes(&[pkt3(opcode::NOP, 0, false), 0]);
    let seed: Vec<_> = nop.iter().copied().cycle().take(24000).collect();
    let map = Map {
        va: 0x4000,
        size: 65536,
        attr: GPU_READ | GPU_WRITE,
        backing: 1,
        backing_offset: 0,
    };
    let alias = Map {
        va: 0x20000,
        size: 16384,
        ..map.clone()
    };
    let partial = Map {
        va: 0x30000,
        size: 17000,
        backing: 2,
        backing_offset: 4096,
        ..map.clone()
    };
    let seed_map = Map {
        va: 0x100000,
        size: seed.len() as u64,
        attr: GPU_READ,
        backing: 99,
        backing_offset: 0,
    };
    let mut records = vec![R::Message(dump::create_message(9, 0, 1))];
    for m in [&map, &alias, &partial] {
        records.push(R::Message(dump::map_message(9, m, 1)));
    }
    if delta {
        records.push(R::Same {
            id: 1,
            offset: 0,
            len: 32768,
        });
        let mut changed = vec![5; 16384];
        changed[8192] = 11;
        records.push(R::Page {
            id: 1,
            offset: 32768,
            bytes: changed,
        });
        records.push(R::Zero {
            id: 1,
            offset: 49152,
            len: 16384,
        });
        records.push(R::Same {
            id: 2,
            offset: 4096,
            len: 17000,
        });
    } else {
        for (index, value) in [7, 7, 5, 9].into_iter().enumerate() {
            let mut bytes = vec![value; 16384];
            if index == 0 {
                bytes[..nop.len()].copy_from_slice(&nop);
            }
            records.push(R::Page {
                id: 1,
                offset: index as u64 * 16384,
                bytes,
            });
        }
        records.push(R::Page {
            id: 2,
            offset: 4096,
            bytes: vec![3; 12288],
        });
        records.push(R::Page {
            id: 2,
            offset: 16384,
            bytes: vec![4; 4712],
        });
    }
    records.push(R::Message(dump::map_message(9, &seed_map, 1)));
    for (index, bytes) in seed.chunks(16384).enumerate() {
        records.push(R::Page {
            id: 99,
            offset: index as u64 * 16384,
            bytes: bytes.to_vec(),
        });
    }
    records.push(R::Message(dump::register_message(
        9,
        &sequence_registration(0),
        1,
    )));
    let mut submit = Submit {
        ctx: 9,
        queue: 0,
        submit_id: 0,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: seed_map.va,
            dwords: (seed.len() / 4) as u32,
            kind: 0,
        }],
    };
    records.push(R::Message(dump::submit_message(&submit, 1)));
    submit.submit_id = if delta { 11 } else { 10 };
    submit.flip_token = 42;
    submit.ibs = vec![Ib {
        va: map.va,
        dwords: 2,
        kind: 0,
    }];
    records.push(R::Message(dump::submit_message(&submit, 2)));
    records
}

fn sequence_registration(index: u32) -> display::Registration {
    display::Registration {
        videoout: 0,
        index,
        va: 0xc000,
        width: 64,
        height: 128,
        pitch: 64,
        format: scanout::RGBA8_SRGB,
        tiling: 0,
    }
}

struct Fixture(PathBuf);
impl std::ops::Deref for Fixture {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}
impl AsRef<std::path::Path> for Fixture {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn sequence_fixture_file(records: Vec<dump::WindowRecord>) -> Fixture {
    sequence_fixture_version(records, 1)
}
fn sequence_fixture_version(records: Vec<dump::WindowRecord>, version: u32) -> Fixture {
    use dump::WindowRecord as R;
    use std::io::Write as _;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "opgpu-s33-b2b-{}-{}.opgpdump",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut file = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    file.write_all(b"OPGPDUMP").unwrap();
    file.write_all(&version.to_le_bytes()).unwrap();
    file.write_all(&1u32.to_le_bytes()).unwrap();
    for record in records {
        let (kind, payload): (u32, _) = match record {
            R::LabelHistory { ctx, publications } => {
                let mut bytes = ctx.to_le_bytes().to_vec();
                bytes.extend((publications.len() as u32).to_le_bytes());
                for p in publications {
                    bytes.extend(p.videoout.to_le_bytes());
                    bytes.extend(p.binding.slots.to_le_bytes());
                    bytes.extend(p.binding.base.to_le_bytes());
                    bytes.extend(u32::from(p.published).to_le_bytes());
                }
                (7, bytes)
            }
            R::Message(bytes) => (1, bytes),
            R::Ordered(bytes) => (6, bytes),
            R::Expected(bytes) => (3, bytes),
            R::Page { id, offset, bytes } => (
                2,
                [
                    u64::from(id).to_le_bytes().as_slice(),
                    &offset.to_le_bytes(),
                    &bytes,
                ]
                .concat(),
            ),
            R::Zero { id, offset, len } => (
                4,
                [
                    u64::from(id).to_le_bytes(),
                    offset.to_le_bytes(),
                    len.to_le_bytes(),
                ]
                .concat(),
            ),
            R::Same { id, offset, len } => (
                5,
                [
                    u64::from(id).to_le_bytes(),
                    offset.to_le_bytes(),
                    len.to_le_bytes(),
                ]
                .concat(),
            ),
        };
        file.write_all(&kind.to_le_bytes()).unwrap();
        file.write_all(&(payload.len() as u32).to_le_bytes())
            .unwrap();
        file.write_all(&payload).unwrap();
    }
    Fixture(path)
}

#[test]
fn sequence_window_full_and_delta_reconstruct_second_admission() {
    let first =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(false)), Vec::new()).unwrap();
    assert_eq!(first.seed.len(), 2, "split state seed");
    let pointers: Vec<_> = first.pages.iter().take(2).map(|p| p.2.as_ptr()).collect();
    let second =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(true)), first.pages).unwrap();
    assert_eq!(second.flip_token, 42);
    let expected = Snapshot::read(
        &sequence_fixture_file({
            let mut records = sequence_fixture(false);
            for record in &mut records {
                if let dump::WindowRecord::Page {
                    id: 1,
                    offset,
                    bytes,
                } = record
                {
                    if *offset == 32768 {
                        bytes[8192] = 11;
                    }
                    if *offset == 49152 {
                        bytes.fill(0);
                    }
                }
            }
            records
        }),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(second.pages, expected.pages);
    assert_eq!(second.seed, expected.seed);
    assert_eq!(second.maps, expected.maps);
    assert_eq!(state_mismatches(&second.state, &expected.state), 0);
    assert_eq!(
        pointers,
        second
            .pages
            .iter()
            .take(2)
            .map(|p| p.2.as_ptr())
            .collect::<Vec<_>>()
    );
}

#[test]
fn sequence_reconstructed_reconciliation_preserves_equal_bytes_and_generations() {
    let first =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(false)), Vec::new()).unwrap();
    let second =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(true)), first.pages).unwrap();
    let chunk = second
        .pages
        .iter()
        .find(|p| p.0 == 1 && p.1 == 32768)
        .unwrap();
    let mut pages = PageImages::default();
    let mut incoming = vec![5; 16384];
    pages.insert(1, 32768, incoming.clone()).unwrap();
    pages.write(1, 32768 + 8192, &[11]).unwrap();
    let generation = pages.generation(1, 32768, 16384).unwrap();
    incoming[8192] = 11;
    let equal = reconcile(&mut pages, std::slice::from_ref(chunk));
    assert_eq!(
        (
            equal.compared,
            equal.equal,
            equal.changed,
            equal.written,
            equal.pages
        ),
        (16384, 16384, 0, 0, 0)
    );
    assert_eq!(pages.generation(1, 32768, 16384).unwrap(), generation);
    pages.write(1, 32768 + 8192, &[5]).unwrap();
    let mut reference = PageImages::default();
    reference.insert(1, 32768, vec![5; 16384]).unwrap();
    let actual = reconcile(&mut pages, std::slice::from_ref(chunk));
    let expected = reconcile(&mut reference, &[(1, 32768, incoming.clone())]);
    assert_eq!(
        (
            actual.compared,
            actual.equal,
            actual.changed,
            actual.written,
            actual.pages
        ),
        (
            expected.compared,
            expected.equal,
            expected.changed,
            expected.written,
            expected.pages
        )
    );
    assert_eq!((actual.changed, actual.written, actual.pages), (1, 4096, 1));
    let mut bytes = vec![0; 16384];
    pages.read(1, 32768, &mut bytes).unwrap();
    assert_eq!(bytes, incoming);
}

#[test]
fn sequence_window_rejects_missing_duplicate_and_unbased_same_chunks() {
    for case in 0..5 {
        let mut records = sequence_fixture(false);
        let index = records
            .iter()
            .position(|r| {
                matches!(
                    r,
                    dump::WindowRecord::Page {
                        id: 1,
                        offset: 0,
                        ..
                    }
                )
            })
            .unwrap();
        match case {
            0 => {
                records.remove(index);
            }
            1 => {
                records.insert(index, records[index].clone());
            }
            2 => {
                records[index] = dump::WindowRecord::Same {
                    id: 1,
                    offset: 0,
                    len: 16384,
                };
            }
            3 => {
                if let dump::WindowRecord::Page { bytes, .. } = &mut records[index] {
                    bytes.pop();
                }
            }
            _ => records.push(dump::WindowRecord::Page {
                id: 1,
                offset: 65536,
                bytes: vec![1; 16384],
            }),
        }
        let path = sequence_fixture_file(records);
        assert!(Snapshot::read(&path, Vec::new()).is_err());
    }
}

#[test]
fn sequence_rejects_malformed_setup_display_and_trailing_pages() {
    use dump::WindowRecord as R;
    for case in 0..7 {
        let mut records = sequence_fixture(false);
        match case {
            0 => {
                records.clear();
            }
            1 => {
                records.pop();
            }
            2 => {
                records.push(R::Page {
                    id: 1,
                    offset: 0,
                    bytes: vec![0; 1],
                });
            }
            3 => {
                records.insert(0, R::Ordered(dump::create_message(9, 0, 1)));
            }
            4 => {
                records.insert(0, R::Ordered(dump::message(0x40, 1, &[0; 4])));
            }
            5 => {
                records.insert(0, R::Ordered(dump::message(0x41, 1, &[0; 12])));
            }
            _ => {
                records.insert(1, R::Message(dump::create_message(10, 0, 1)));
            }
        }
        let path = sequence_fixture_file(records);
        assert!(Snapshot::read(&path, Vec::new()).is_err(), "case {case}");
    }
}

#[test]
fn sequence_display_replays_in_order_before_reconciliation_and_continues_on_errors() {
    let mut clock = Time::default();
    let mut first =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(false)), Vec::new()).unwrap();
    let (mut runtime, mut pages) = first.initialize(false, &mut clock).unwrap();
    dump::execute_message(
        &mut runtime,
        &mut pages,
        &first.submit,
        &mut Time::default(),
        &mut Output::default(),
    )
    .unwrap();
    pages.write(1, 32768, &[99]).unwrap();
    let before = flip_hash(&runtime, &pages, 9, 0, 0).unwrap();
    let mut storage = vec![5u8; 32768];
    storage[0] = 99;
    storage[16384..].fill(9);
    let expected_hash = storage.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    assert_eq!(before, format!("{expected_hash:016x}"));
    let mut body: Vec<_> = [9u32, 0, 1, 1]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    body.extend(0u64.to_le_bytes());
    body.extend(10u64.to_le_bytes());
    let mut records = sequence_fixture(true);
    let commands = vec![
        dump::message(
            0x41,
            1,
            &[9u32, 99, 0]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
        dump::message(
            0x41,
            1,
            &[9u32, 0, 0]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
        dump::register_message(9, &sequence_registration(1), 1),
        dump::message(0x31, 1, &body),
        dump::message(
            0x42,
            1,
            &[9u32, 0, 1, 9, 0]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
    ];
    records.splice(
        0..0,
        commands.iter().cloned().map(dump::WindowRecord::Ordered),
    );
    let second = Snapshot::read(&sequence_fixture_file(records), first.pages).unwrap();
    assert_eq!(second.ordered, commands);
    replay_display(&mut runtime, &mut pages, &second.ordered, &mut clock, 1, 1);
    assert!(runtime.registration(9, 0, 0).is_none());
    assert_eq!(
        runtime.registration(9, 0, 1),
        Some(sequence_registration(1))
    );
    assert!(clock.elapsed_ns() > 1_000_000);
    assert!(runtime.scanout_allowed(9, 0));
    assert!(!runtime.scanout_allowed(9, 1), "ordered POLICY was applied");
    assert_eq!(flip_hash(&runtime, &pages, 9, 0, 1).unwrap(), before);
    reconcile(&mut pages, &second.pages);
    assert_ne!(flip_hash(&runtime, &pages, 9, 0, 1).unwrap(), before);
}

#[test]
fn sequence_v1_admission_remains_compatible() {
    use dump::WindowRecord as R;
    let records = sequence_fixture(false)
        .into_iter()
        .map(|r| match r {
            R::Message(b) => Record::Message(b),
            R::Page { id, offset, bytes } => Record::Page { id, offset, bytes },
            _ => unreachable!(),
        })
        .collect();
    let path = sequence_fixture_file(Vec::new());
    std::fs::write(&path, Dump { records }.encode()).unwrap();
    let mut snapshot = Snapshot::read(&path, Vec::new()).unwrap();
    assert_eq!(snapshot.flip_token, 42);
    assert_eq!(snapshot.seed.len(), 2);
    let (runtime, mut pages) = snapshot.initialize(false, &mut Time::default()).unwrap();
    assert_eq!(
        runtime.registration(9, 0, 0),
        Some(sequence_registration(0))
    );
    assert_eq!(reconcile(&mut pages, &snapshot.pages).written, 0);
}

#[test]
fn sequence_shared_initialization_covers_every_captured_span_and_seed() {
    let mut snapshot =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(false)), Vec::new()).unwrap();
    let (_, memory) = snapshot.initialize(true, &mut Time::default()).unwrap();
    assert!(memory.shared.is_some());
    let table = memory
        .shared_regions()
        .expect("live-style shared region table");
    assert_eq!(table.len(), 3);
    let mut retained = 0;
    for (_, _, region) in &table {
        assert_eq!(region.region_offset % 16384, 0);
        assert_eq!(region.region_len % 16384, 0);
        retained += region.region_len;
    }
    assert!(retained <= snapshot.budget);
    for (id, off, bytes) in snapshot.pages.iter().chain(&snapshot.seed) {
        let range = memory
            .shared_region(*id, *off, bytes.len())
            .expect("importable captured span");
        assert!(table.iter().any(|(backing, base, region)| {
            *backing == *id
                && *base <= *off
                && off + bytes.len() as u64 <= base + region.region_len
                && std::sync::Arc::ptr_eq(&range.file, &region.file)
                && range.offset == region.region_offset + off - base
        }));
        let mut actual = vec![0; bytes.len()];
        memory.read(*id, *off, &mut actual).unwrap();
        assert_eq!(&actual, bytes);
    }
    // Alignment padding is importable metadata, never authority to read a hole.
    assert!(memory.check(2, 0, 1, false).is_err());
}

#[test]
fn sequence_initialization_errors_preserve_seed_and_do_not_panic() {
    let mut snapshot =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(false)), Vec::new()).unwrap();
    let seed_len = snapshot.seed.len();
    let page_len = snapshot.pages.len();
    snapshot.budget = 16384;
    assert!(snapshot.initialize(true, &mut Time::default()).is_err());
    assert_eq!(snapshot.seed.len(), seed_len);
    assert_eq!(snapshot.pages.len(), page_len);
    snapshot.budget = u64::MAX;
    snapshot.pages[0].1 = u64::MAX - 16384;
    assert!(snapshot.initialize(true, &mut Time::default()).is_err());
    snapshot.setup[0] = dump::message(0x11, 1, &99u32.to_le_bytes());
    assert!(snapshot.initialize(false, &mut Time::default()).is_err());
}

#[test]
fn sequence_window_after_earlier_flip_restores_labels_without_reconciliation_repair() {
    let mut source =
        Snapshot::read(&sequence_fixture_file(sequence_fixture(false)), Vec::new()).unwrap();
    let mut clock = Time::default();
    let (mut live, mut memory) = source.initialize(false, &mut clock).unwrap();
    live.register(9, sequence_registration(1)).unwrap();
    let binding = display::LabelBinding {
        base: 0x5000,
        slots: 2,
    };
    memory.write(1, 4096, &[1; 16]).unwrap();
    live.flip(
        9,
        display::Flip {
            videoout: 0,
            index: 0,
            mode: 3,
            argument: 0,
            submit_id: 0,
            labels: Some(binding),
        },
        &mut memory,
        &mut clock,
        &mut Output::default(),
    )
    .unwrap();
    let directory = sequence_fixture_file(Vec::new()).with_extension("capture");
    let mut capture = capture::Capture::new(directory.clone())
        .unwrap()
        .with_window(
            "10:2@9".parse::<capture::WindowSelection>().unwrap(),
            1 << 20,
        );
    capture.observe(&live, &memory, &source.submit).unwrap();
    dump::execute_message(
        &mut live,
        &mut memory,
        &source.submit,
        &mut clock,
        &mut Output::default(),
    )
    .unwrap();
    capture.complete_window(9, 10, 1, true).unwrap();
    // The first captured FLIP supersedes slot 0, which was published before capture.
    let mut body: Vec<_> = [9u32, 0, 1, 3]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    body.extend(0u64.to_le_bytes());
    body.extend(10u64.to_le_bytes());
    body.extend(binding.base.to_le_bytes());
    body.extend(binding.slots.to_le_bytes());
    body.extend(0u32.to_le_bytes());
    let flip = dump::message(0x31, 1, &body);
    capture.observe(&live, &memory, &flip).unwrap();
    dump::execute_message(
        &mut live,
        &mut memory,
        &flip,
        &mut clock,
        &mut Output::default(),
    )
    .unwrap();
    let mut next_submit = source.submit.clone();
    next_submit[24..32].copy_from_slice(&11u64.to_le_bytes());
    capture.observe(&live, &memory, &next_submit).unwrap();
    capture.complete_window(9, 11, 0, true).unwrap();
    drop(capture);

    let mut first = Snapshot::read(
        &directory.join("window-c9-000-submit-10.opgpdump"),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(first.label_history.as_ref().unwrap()[0].published, 1);
    let (mut replay, mut ram) = first.initialize(true, &mut clock).unwrap();
    dump::execute_message(
        &mut replay,
        &mut ram,
        &first.submit,
        &mut clock,
        &mut Output::default(),
    )
    .unwrap();
    let second = Snapshot::read(
        &directory.join("window-c9-001-submit-11.opgpdump"),
        first.pages,
    )
    .unwrap();
    replay_display(&mut replay, &mut ram, &second.ordered, &mut clock, 1, 1);
    let mut label = [255; 8];
    ram.read(1, 4096, &mut label).unwrap();
    assert_eq!(label, [0; 8]);
    assert_eq!(replay.flip_label_stats().released, 1);
    assert_eq!(replay.label_publications(9), second.label_history.unwrap());
    assert_eq!(
        reconcile(&mut ram, &second.pages).written,
        0,
        "reconciliation must not hide a missed initial label release"
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn sequence_v2_requires_one_context_matched_history_before_seed() {
    use dump::WindowRecord as R;
    let records = sequence_fixture(false);
    let path = sequence_fixture_version(records.clone(), 2);
    assert!(Snapshot::read(&path, Vec::new()).is_err());
    for case in 0..4 {
        let mut records = records.clone();
        let history = R::LabelHistory {
            ctx: if case == 0 { 10 } else { 9 },
            publications: Vec::new(),
        };
        let position = if case == 1 {
            0
        } else if case == 2 {
            records.len()
        } else {
            records.len() - 2
        };
        records.insert(position, history.clone());
        if case == 3 {
            records.insert(position, history);
        }
        let path = sequence_fixture_version(records, 2);
        assert!(Snapshot::read(&path, Vec::new()).is_err(), "case {case}");
    }
    let mut records = records;
    records.insert(
        records.len() - 2,
        R::LabelHistory {
            ctx: 9,
            publications: Vec::new(),
        },
    );
    let path = sequence_fixture_version(records, 2);
    let snapshot = Snapshot::read(&path, Vec::new()).unwrap();
    assert_eq!(snapshot.label_history, Some(Vec::new()));
    let path = sequence_fixture_file(sequence_fixture(false));
    assert_eq!(
        Snapshot::read(&path, Vec::new()).unwrap().label_history,
        None
    );
}
