// SPDX-License-Identifier: BSD-2-Clause
//! Ordered admission snapshots. Captures are external; print counters only.
use opgpu_runtime::{
    clock::Clock,
    dump::{self, Dump, Record},
    *,
};
use opgpu_vhost::proto::Message;
use std::{collections::BTreeMap, path::PathBuf};

struct Time;
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000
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
    setup: Vec<Vec<u8>>,
    submit: Vec<u8>,
    ctx: u32,
    id: u64,
    seed: (u32, u64, Vec<u8>),
    maps: Vec<Map>,
    state: opgpu_runtime::executor::State,
}
impl Snapshot {
    fn read(path: &PathBuf) -> Self {
        let dump =
            Dump::decode(&std::fs::read(path).expect("capture file")).expect("capture decode");
        let mut messages = Vec::new();
        let mut pages = Vec::new();
        for record in dump.records {
            match record {
                Record::Message(bytes) => messages.push(bytes),
                Record::Page { id, offset, bytes } => pages.push((id, offset, bytes)),
                Record::Expected(_) => {
                    panic!("sequence requires admission snapshots, not expected-frame dumps")
                }
            }
        }
        let submit = messages.pop().expect("actual submit");
        let Some(Ok((
            _,
            Message::Submit {
                ctx, submit_id: id, ..
            },
        ))) = Message::parse(&submit)
        else {
            panic!("last message must be a submit")
        };
        let seed_submit = messages.last().expect("state seed");
        let Some(Ok((
            _,
            Message::Submit {
                submit_id: 0,
                packets,
                ..
            },
        ))) = Message::parse(seed_submit)
        else {
            panic!("capture requires its state seed")
        };
        assert_eq!(packets.len(), 1);
        let mut runtime = Runtime::default();
        let mut empty = PageImages::default();
        let mut output = Output::default();
        for bytes in &messages[..messages.len() - 1] {
            dump::execute_message(&mut runtime, &mut empty, bytes, &mut Time, &mut output).unwrap();
        }
        let seed_map = runtime
            .mappings
            .entries(ctx)
            .unwrap()
            .iter()
            .find(|m| m.va == packets[0].va)
            .unwrap()
            .clone();
        let at = pages
            .iter()
            .position(|(i, o, _)| *i == seed_map.backing && *o == seed_map.backing_offset)
            .unwrap();
        let seed = pages.remove(at);
        empty.insert(seed.0, seed.1, seed.2.clone()).unwrap();
        dump::execute_message(
            &mut runtime,
            &mut empty,
            seed_submit,
            &mut Time,
            &mut output,
        )
        .unwrap();
        let maps = runtime
            .mappings
            .entries(ctx)
            .unwrap()
            .iter()
            .filter(|m| m.va != seed_map.va)
            .cloned()
            .collect();
        let state = runtime.state(ctx).unwrap().clone();
        Self {
            pages,
            setup: messages,
            submit,
            ctx,
            id,
            seed,
            maps,
            state,
        }
    }
    fn initialize(&self) -> (Runtime, PageImages) {
        let mut runtime = Runtime::default();
        runtime.limits = opgpu_runtime::vhost::Session::new(Time).runtime.limits;
        let mut pages = PageImages::default();
        for (id, off, bytes) in &self.pages {
            pages.insert(*id, *off, bytes.clone()).unwrap();
        }
        pages
            .insert(self.seed.0, self.seed.1, self.seed.2.clone())
            .unwrap();
        for bytes in &self.setup {
            dump::execute_message(
                &mut runtime,
                &mut pages,
                bytes,
                &mut Time,
                &mut Output::default(),
            )
            .unwrap();
        }
        (runtime, pages)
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
        let mut first = Snapshot::read(&paths[0]);
        let (mut runtime, pages) = first.initialize();
        let shared = std::env::var_os("OPGPU_SEQUENCE_SHARED_RAM").is_some();
        let shared = if shared {
            let mut regions = std::mem::take(&mut first.pages);
            regions.push(first.seed.clone());
            Some(super::shared_ram::SharedRam::new(&regions))
        } else {
            None
        };
        let pages = if shared.is_some() {
            drop(pages);
            PageImages::default()
        } else {
            pages
        };
        let mut pages = Memory {
            pages,
            tracked: std::env::var_os("OPGPU_SEQUENCE_TRACKED").is_some(),
            shared,
        };
        assert!(
            !pages.tracked || pages.shared.is_none(),
            "shared guest RAM is untracked, like live vhost"
        );
        first.pages.clear();
        let maps = first.maps.clone();
        if !audit {
            runtime.draws = Some(engine);
        }
        let mut previous = None;
        for (index, path) in paths.iter().enumerate() {
            let preparation = std::time::Instant::now();
            let snapshot = if index == 0 {
                None
            } else {
                Some(Snapshot::read(path))
            };
            let frame = snapshot.as_ref().unwrap_or(&first);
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
            // Drop the large incoming snapshot before the timed GPU execution.
            drop(snapshot);
            let preparation_us = preparation.elapsed().as_micros();
            let warmup = window == 0 || index == 0;
            let before = runtime.draws.as_ref().map(|e| {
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
                )
            });
            let mut output = Output::default();
            let pipeline_before = runtime.draws.as_ref().map(|e| e.pipeline_stats());
            eprintln!("sequence_begin window={window} index={index} submit={id} mode={mode} tracked={} warmup={warmup}",pages.tracked);
            let start = std::time::Instant::now();
            let summary =
                dump::execute_message(&mut runtime, &mut pages, &submit, &mut Time, &mut output)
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
            )) = before
            {
                let e = runtime.draws.as_ref().unwrap();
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
                    pp.queued_draws - p.queued_draws,
                    summary.executed_draws,
                    "unprofiled synchronous draw"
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
                eprintln!("sequence_submit window={window} index={index} submit={id} mode={mode} warmup={warmup} draws={} skipped={} submit_us={submit_us} staging_us={staging} wait_us={wait} tiling_us={tiling} refresh_us={refresh} writeback_us={writeback} other_us={other} record_us={} readback_us={} gpu_draw_ns={} gpu_batch_ns={} uploaded_bytes={} images_updated={} target_loads={} target_readbacks={}",summary.executed_draws,summary.skipped_draws,pp.record_us-p.record_us,pp.readback_us-p.readback_us,pp.gpu_draw_ns-p.gpu_draw_ns,pp.gpu_batch_ns-p.gpu_batch_ns,tt.uploaded_bytes-t.uploaded_bytes,tt.images_updated-t.images_updated,e.target_loads-loads,e.target_readbacks-readbacks);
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
            engine = runtime.draws.take().unwrap();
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
