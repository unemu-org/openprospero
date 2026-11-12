// SPDX-License-Identifier: BSD-2-Clause
//! Private replay throughput; no captured bytes or shaders belong in the repo.
use opgpu_runtime::{
    clock::Clock,
    dump::{self, Dump, Record},
    *,
};
use opgpu_vhost::proto::Message;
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
    fn event(&mut self, e: Event) {
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}

struct BenchMemory {
    pages: PageImages,
    volatile: bool,
}
impl Backing for BenchMemory {
    fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
        self.pages.check(id, off, n, w)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.pages.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.pages.write(id, off, bytes)
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.pages.read_changed(id, off, out)
    }
    fn generation(&self, id: u32, off: u64, n: usize) -> Result<Option<u64>, String> {
        if self.volatile {
            Ok(None)
        } else {
            self.pages.generation(id, off, n)
        }
    }
    fn revision(&self) -> Option<u64> {
        if self.volatile {
            None
        } else {
            self.pages.revision()
        }
    }
    fn changes_since(&self, r: u64) -> Option<Vec<(u32, u64, u64)>> {
        if self.volatile {
            None
        } else {
            self.pages.changes_since(r)
        }
    }
}

pub fn run() {
    let file = std::env::var_os("OPGPU_BENCH_DUMP").expect("OPGPU_BENCH_DUMP");
    let dump = Dump::decode(&std::fs::read(file).unwrap()).unwrap();
    let count: usize = std::env::var("OPGPU_BENCH_N")
        .unwrap_or_else(|_| "30".into())
        .parse()
        .unwrap();
    assert!(count > 0);
    let submit = dump
        .records
        .iter()
        .rposition(|r| {
            matches!(r, Record::Message(b)
        if matches!(Message::parse(b), Some(Ok((_, Message::Submit { .. })))))
        })
        .unwrap();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    if std::env::var_os("OPGPU_BENCH_SOFTWARE").is_some() {
        engine.texture_mode = opgpu_runtime::native_textures::TextureMode::Software;
    }
    let mut times = Vec::new();
    let mut total_draws = 0;
    // One warmup. Restore admission memory and seed state outside each timed
    // interval; retain the renderer/device/texture/pipeline caches. This also
    // observes content changes caused by the previous submit's writeback.
    for pass in 0..=count {
        let mut runtime = Runtime::default();
        runtime.limits = opgpu_runtime::vhost::Session::new(Time).runtime.limits;
        let mut pages = BenchMemory {
            pages: PageImages::default(),
            volatile: std::env::var_os("OPGPU_BENCH_VOLATILE").is_some(),
        };
        let mut output = Output::default();
        for record in &dump.records[..submit] {
            match record {
                Record::Page { id, offset, bytes } => {
                    pages.pages.insert(*id, *offset, bytes.clone()).unwrap()
                }
                Record::Message(b) => {
                    dump::execute_message(&mut runtime, &mut pages, b, &mut Time, &mut output)
                        .unwrap();
                }
                Record::Expected(_) => (),
            }
        }
        runtime.lane.draws = Some(engine);
        output.events.clear();
        let before = runtime.lane.draws.as_ref().unwrap().phase_stats();
        let host = runtime.lane.draws.as_ref().unwrap().host_stats();
        let textures = runtime.lane.draws.as_ref().unwrap().texture_stats();
        let Record::Message(bytes) = &dump.records[submit] else {
            unreachable!()
        };
        let started = std::time::Instant::now();
        let summary =
            dump::execute_message(&mut runtime, &mut pages, bytes, &mut Time, &mut output)
                .unwrap()
                .expect("submit summary");
        let us = started.elapsed().as_micros() as u64;
        assert!(summary.executed_draws > 0);
        assert_eq!(summary.faults, 0);
        assert!(!output
            .events
            .iter()
            .any(|e| matches!(e, Event::Error { .. })));
        assert!(matches!(
            output.events.last(),
            Some(Event::SubmitComplete { .. })
        ));
        engine = runtime.lane.draws.take().unwrap();
        assert!(
            engine
                .refusals
                .keys()
                .all(|&r| r == "skipped_no_output_contract"),
            "{:?}",
            engine.refusals
        );
        let after = engine.phase_stats();
        assert_eq!(
            after.queued_draws - before.queued_draws,
            summary.executed_draws,
            "this benchmark requires a fully batched submit so all executed draws are profiled"
        );
        let h = engine.host_stats();
        let t = engine.texture_stats();
        eprintln!("bench pass={pass} warmup={} draws={} submit_us={us} wait_us={} gpu_draw_ns={} gpu_batch_ns={} tiling_us={} refresh_us={} images_created={} images_updated={} uploaded_bytes={}",
            pass == 0, summary.executed_draws, after.wait_us-before.wait_us, after.gpu_draw_ns-before.gpu_draw_ns, after.gpu_batch_ns-before.gpu_batch_ns,
            h.tiling_us-host.tiling_us, h.refresh_us-host.refresh_us, t.images_created-textures.images_created,
            t.images_updated-textures.images_updated, t.uploaded_bytes-textures.uploaded_bytes);
        eprintln!("bench_detail pass={pass} staging_us={} record_us={} readback_us={} writeback_us={} staged_bytes={} target_written_bytes={} unchanged_publications={} batches={} fence_waits={}",
            after.staging_us-before.staging_us,after.record_us-before.record_us,after.readback_us-before.readback_us,
            h.writeback_us-host.writeback_us,after.staged_bytes-before.staged_bytes,
            h.target_written_bytes-host.target_written_bytes,h.unchanged_publications-host.unchanged_publications,
            after.batches-before.batches,after.fence_waits-before.fence_waits);
        if pass > 0 {
            times.push(us);
            total_draws += summary.executed_draws;
        }
    }
    let mean = times.iter().sum::<u64>() as f64 / count as f64;
    times.sort_unstable();
    eprintln!("bench_summary measured_submits={count} draws={total_draws} mean_ms_per_submit={:.3} median_ms_per_submit={:.3} p95_ms_per_submit={:.3} submits_per_second={:.3} native={:?} textures={:?}",
        mean/1000., times[count/2] as f64/1000., times[((count*95).div_ceil(100)-1).min(count-1)] as f64/1000.,
        1_000_000./mean, engine.native_texture_stats(), engine.texture_stats());
}

/// Repeated descriptor planning over the same captured bytes, without a GPU.
/// Volatile mode deliberately hides generations, as live vhost RAM does.
pub fn cpu_refresh() {
    use super::capture_states::rectangle_capture_states;
    use opgpu_drawstate::state::Stage;
    struct Volatile(PageImages);
    impl Backing for Volatile {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.0.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, b: &[u8]) -> Result<(), String> {
            self.0.write(id, off, b)
        }
        fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
            self.0.read_changed(id, off, out)
        }
    }
    let dump = Dump::decode(&std::fs::read(std::env::var_os("OPGPU_BENCH_DUMP").unwrap()).unwrap())
        .unwrap();
    let (runtime, mut pages, states) = rectangle_capture_states(&dump);
    let mut plans = Vec::new();
    for d in states {
        if d.targets.is_empty() && !d.depth.depth_test() {
            continue;
        }
        for stage in [Stage::Vs, Stage::Ps] {
            let Some(shader) = d.shader(stage) else {
                continue;
            };
            let p =
                opgpu_runtime::draw::read_program(&runtime.device.mappings, &pages, 2, shader.addr)
                    .unwrap();
            let Ok(images) = opgpu_runtime::textures::discover(
                &runtime.device.mappings,
                &pages,
                2,
                shader,
                &p,
                &[],
            ) else {
                continue;
            };
            if !images.is_empty() {
                plans.push((p, images));
            }
        }
    }
    fn bench(
        backing: &mut impl Backing,
        maps: &Mappings,
        plans: &[(
            opgpu_gcn::cfg::Program,
            std::collections::BTreeMap<usize, opgpu_gcn_spirv::image::Bindings>,
        )],
        mode: &str,
        sparse: Option<u64>,
    ) {
        let mut cache = opgpu_runtime::native_textures::Cache::default();
        for pass in 0..=10 {
            if let Some(va) = sparse {
                let mut byte = [0];
                maps.read(backing, 2, va, &mut byte).unwrap();
                byte[0] ^= 1;
                maps.write(backing, 2, va, &byte).unwrap();
            }
            let start = std::time::Instant::now();
            for (p, images) in plans {
                std::hint::black_box(cache.plan(images, p, maps, backing, 2, |_, _, _, _| true));
            }
            eprintln!(
                "cpu_refresh mode={mode} pass={pass} us={} stats={:?}",
                start.elapsed().as_micros(),
                cache.stats
            );
        }
    }
    let sparse = plans
        .iter()
        .flat_map(|(_, b)| b.values())
        .flat_map(|b| &b.resources)
        .filter(|r| r.descriptor().num_format() == 0)
        .max_by_key(|r| r.surface().bytes)
        .map(|r| r.surface().base);
    bench(
        &mut pages,
        &runtime.device.mappings,
        &plans,
        "tracked",
        None,
    );
    bench(
        &mut pages,
        &runtime.device.mappings,
        &plans,
        "sparse-tracked",
        sparse,
    );
    bench(
        &mut Volatile(pages),
        &runtime.device.mappings,
        &plans,
        "volatile",
        None,
    );
}
