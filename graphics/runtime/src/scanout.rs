// SPDX-License-Identifier: BSD-2-Clause
//! Best-effort scanout observation. Only metadata crosses the queue worker;
//! MAP reads, detiling, conversion, disk I/O and window delivery run here.
use crate::{display::Registration, vhost::RamBacking, Backing, Mappings};
use opgpu_tiling::{Layout, RowSize, Surface, Tables};
use opgpu_vhost::mem::GuestRam;
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufWriter, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

pub const BGRA8_SRGB: u32 = 0x8000_0000;
pub const RGBA8_SRGB: u32 = 0x8000_2200;
const MAX_BYTES: u64 = 128 * 1024 * 1024;

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// RGBA8 carries the registered sRGB code values, without a second gamma encode.
#[derive(Debug)]
pub struct Frame {
    pub ctx: u32,
    pub registration: Registration,
    pub rgba: Vec<u8>,
}

/// Bounded, nonblocking window delivery with an optional native event-loop wakeup.
pub struct WindowSink {
    sender: SyncSender<Frame>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl From<SyncSender<Frame>> for WindowSink {
    fn from(sender: SyncSender<Frame>) -> Self {
        Self { sender, wake: None }
    }
}
impl WindowSink {
    pub fn with_wakeup(sender: SyncSender<Frame>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            sender,
            wake: Some(wake),
        }
    }

    pub fn try_send(&self, frame: Frame) -> Result<(), mpsc::TrySendError<Frame>> {
        self.sender.try_send(frame)?;
        if let Some(wake) = &self.wake {
            wake();
        }
        Ok(())
    }
}

/// Registration.tiling is the DCE ioctl's translated layout, not GB_TILE_MODE.
/// READ: 0 is linear, 1 is the Liverpool display layout (128x64, 32 KiB
/// for 32bpp). 2 uses a different 128x128/64 KiB layout, outside this table.
pub fn layout(r: Registration) -> Result<Layout, String> {
    if !matches!(r.format, BGRA8_SRGB | RGBA8_SRGB) {
        return Err(format!("unsupported scanout format {:#010x}", r.format));
    }
    if r.width == 0 || r.height == 0 || r.width > r.pitch || r.width > 8192 || r.height > 8192 {
        return Err("invalid scanout dimensions (maximum 8192x8192)".into());
    }
    let tile_index = match r.tiling {
        0 => 8,
        1 => 10,
        2 => {
            return Err(
                "DCE enhanced tiling 2 (128x128/64 KiB) is unsupported on the Liverpool table"
                    .into(),
            )
        }
        other => return Err(format!("unsupported DCE scanout tiling {other}")),
    };
    let tables = Tables::liverpool(RowSize::Kib2);
    // Resolve one aligned tile to obtain its required padded height, then use
    // the registered pitch verbatim. Never round pitch to hide a bad attribute.
    let probe = Layout::new(
        &tables,
        Surface {
            tile_index,
            element_bytes: 4,
            pitch: 256,
            height: 256,
        },
    )
    .map_err(|e| format!("scanout layout: {e:?}"))?;
    let height = r.height.div_ceil(probe.height_align()) * probe.height_align();
    let layout = Layout::new(
        &tables,
        Surface {
            tile_index,
            element_bytes: 4,
            pitch: r.pitch,
            height,
        },
    )
    .map_err(|e| format!("scanout layout: {e:?}"))?;
    if !r.va.is_multiple_of(u64::from(layout.base_align())) {
        return Err("scanout base swizzle/alignment unsupported".into());
    }
    if layout.slice_bytes() > MAX_BYTES {
        return Err("scanout allocation exceeds 128 MiB".into());
    }
    Ok(layout)
}

pub fn to_rgba(format: u32, pixels: &mut [u8]) -> Result<(), String> {
    if !pixels.len().is_multiple_of(4) {
        return Err("scanout pixel extent is not a multiple of four".into());
    }
    match format {
        BGRA8_SRGB => {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        RGBA8_SRGB => {}
        other => return Err(format!("unsupported scanout format {other:#010x}")),
    }
    Ok(())
}

pub fn read_frame(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    r: Registration,
) -> Result<Frame, String> {
    let layout = layout(r)?;
    let mut tiled = vec![0; layout.slice_bytes() as usize];
    maps.read(backing, ctx, r.va, &mut tiled)
        .map_err(|e| e.to_string())?;
    decode(ctx, r, layout, &tiled)
}
fn decode(ctx: u32, r: Registration, layout: Layout, tiled: &[u8]) -> Result<Frame, String> {
    let mut rgba = vec![0; r.width as usize * r.height as usize * 4];
    layout
        .detile(tiled, r.width, r.height, 1, &mut rgba)
        .map_err(|e| format!("scanout detile: {e:?}"))?;
    to_rgba(r.format, &mut rgba)?;
    Ok(Frame {
        ctx,
        registration: r,
        rgba,
    })
}

struct Epoch {
    generation: AtomicU64,
    // Held only during RAM reads, never conversion, file I/O or window work.
    reading: Mutex<()>,
}
struct Job {
    ctx: u32,
    r: Registration,
    maps: Mappings,
    ram: GuestRam,
    generation: u64,
}
enum Work {
    Register(u32, u32, Registration),
    Frame(Job),
    Blank(u32, u32, u64),
}

/// Single in-flight frame, bounded metadata queue, and per-output sampling rate.
/// try_send never waits for the consumer. Busy/rate-limited flips are dropped.
struct PresenterInner {
    tx: SyncSender<Work>,
    epoch: Arc<Epoch>,
    busy: Arc<AtomicBool>,
    last: BTreeMap<(u32, u32), Instant>,
    interval: Duration,
    dropped: u64,
}

pub struct Presenter {
    inner: Arc<Mutex<PresenterInner>>,
}

pub(crate) struct Observation {
    inner: Arc<Mutex<PresenterInner>>,
    ctx: u32,
    videoout: u32,
    index: u32,
    registration: Option<Registration>,
    maps: Mappings,
}
impl Observation {
    pub fn present(self, ram: &GuestRam, allowed: bool) {
        if allowed {
            self.inner.lock().unwrap().flip_snapshot(
                ram,
                self.ctx,
                self.videoout,
                self.index,
                self.registration,
                self.maps,
            );
        }
    }
}
impl Presenter {
    pub fn new(
        directory: Option<PathBuf>,
        interval: Duration,
        window: Option<WindowSink>,
    ) -> std::io::Result<Self> {
        let output = directory
            .map(|directory| {
                std::fs::create_dir_all(&directory)?;
                let manifest = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(directory.join("frames.jsonl"))?;
                Ok::<_, std::io::Error>((directory, manifest))
            })
            .transpose()?;
        let (tx, rx) = mpsc::sync_channel(256);
        let epoch = Arc::new(Epoch {
            generation: AtomicU64::new(0),
            reading: Mutex::new(()),
        });
        let busy = Arc::new(AtomicBool::new(false));
        let worker_epoch = epoch.clone();
        let worker_busy = busy.clone();
        std::thread::Builder::new()
            .name("opgpu-scanout".into())
            .spawn(move || worker(rx, output, window, worker_epoch, worker_busy))?;
        Ok(Self {
            inner: Arc::new(Mutex::new(PresenterInner {
                tx,
                epoch,
                busy,
                last: BTreeMap::new(),
                interval,
                dropped: 0,
            })),
        })
    }
    /// Revocation waits only for an outstanding RAM read, so after UNMAP returns
    /// no reader uses retired guest pages. EOP/SUBMIT/FLIP never call this.
    pub fn invalidate(&mut self) {
        self.inner.lock().unwrap().invalidate();
    }
    pub fn dropped(&self) -> u64 {
        self.inner.lock().unwrap().dropped
    }
    pub fn register(&mut self, ctx: u32, pid: u32, r: Registration) {
        let mut inner = self.inner.lock().unwrap();
        inner.register(ctx, pid, r);
    }
    pub(crate) fn observation(
        &self,
        runtime: &crate::Runtime,
        ctx: u32,
        videoout: u32,
        index: u32,
    ) -> Observation {
        Observation {
            inner: self.inner.clone(),
            ctx,
            videoout,
            index,
            registration: runtime.registration(ctx, videoout, index),
            maps: runtime.device.mappings.snapshot(ctx),
        }
    }
    pub fn flip(
        &mut self,
        runtime: &crate::Runtime,
        ram: &GuestRam,
        ctx: u32,
        videoout: u32,
        index: u32,
    ) {
        self.observation(runtime, ctx, videoout, index)
            .present(ram, runtime.scanout_allowed(ctx, videoout));
    }
}
impl PresenterInner {
    pub fn invalidate(&mut self) {
        self.epoch.generation.fetch_add(1, Ordering::AcqRel);
        drop(self.epoch.reading.lock().unwrap());
    }
    pub fn register(&mut self, ctx: u32, pid: u32, r: Registration) {
        if self.tx.try_send(Work::Register(ctx, pid, r)).is_err() {
            self.dropped += 1;
        }
    }
    fn flip_snapshot(
        &mut self,
        ram: &GuestRam,
        ctx: u32,
        videoout: u32,
        index: u32,
        registration: Option<Registration>,
        maps: Mappings,
    ) {
        if index == u32::MAX {
            if self
                .tx
                .try_send(Work::Blank(
                    ctx,
                    videoout,
                    self.epoch.generation.load(Ordering::Acquire),
                ))
                .is_err()
            {
                self.dropped += 1;
            }
            return;
        }
        let Some(r) = registration else {
            return;
        };
        let now = Instant::now();
        if self
            .last
            .get(&(ctx, videoout))
            .is_some_and(|last| now.duration_since(*last) < self.interval)
            || self
                .busy
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            self.dropped += 1;
            return;
        }
        let job = Job {
            ctx,
            r,
            maps,
            ram: ram.clone(),
            generation: self.epoch.generation.load(Ordering::Acquire),
        };
        self.last.insert((ctx, videoout), now);
        if self.tx.try_send(Work::Frame(job)).is_err() {
            self.busy.store(false, Ordering::Release);
            self.dropped += 1;
        }
    }
}
impl Drop for Presenter {
    fn drop(&mut self) {
        self.invalidate();
    }
}
fn worker(
    rx: Receiver<Work>,
    mut output: Option<(PathBuf, File)>,
    window: Option<WindowSink>,
    epoch: Arc<Epoch>,
    busy: Arc<AtomicBool>,
) {
    let mut number = 0u64;
    let mut errors = 0u64;
    for work in rx {
        let is_frame = matches!(&work, Work::Frame(_));
        let error_source = match &work {
            Work::Frame(job) => (job.ctx, job.r.videoout, job.r.index),
            Work::Register(ctx, _, r) => (*ctx, r.videoout, r.index),
            Work::Blank(ctx, videoout, _) => (*ctx, *videoout, u32::MAX),
        };
        let result = (|| -> Result<(), String> {
            match work {
                Work::Register(ctx, pid, r) => {
                    println!("opgpu: scanout registration pid={pid} ctx={ctx} {r:?}");
                    if let Some((_, manifest)) = &mut output {
                        writeln!(manifest, "{{\"type\":\"register\",\"ctx\":{ctx},\"pid\":{pid},\"videoout\":{},\"index\":{},\"va\":{},\"width\":{},\"height\":{},\"pitch\":{},\"format\":{},\"tiling\":{}}}", r.videoout, r.index, r.va, r.width, r.height, r.pitch, r.format, r.tiling).map_err(|e| e.to_string())?;
                    }
                }
                Work::Blank(ctx, videoout, generation) => {
                    if epoch.generation.load(Ordering::Acquire) != generation {
                        return Ok(());
                    }
                    if let Some((_, manifest)) = &mut output {
                        writeln!(
                            manifest,
                            "{{\"type\":\"blank\",\"ctx\":{ctx},\"videoout\":{videoout}}}"
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    // Blank is a display action, with no registered surface/MAP read.
                    let r = Registration {
                        videoout,
                        index: u32::MAX,
                        va: 0,
                        width: 1,
                        height: 1,
                        pitch: 1,
                        format: RGBA8_SRGB,
                        tiling: 0,
                    };
                    if let Some(tx) = &window {
                        let _ = tx.try_send(Frame {
                            ctx,
                            registration: r,
                            rgba: vec![0, 0, 0, 255],
                        });
                    }
                }
                Work::Frame(job) => {
                    let current = || epoch.generation.load(Ordering::Acquire) == job.generation;
                    let layout = layout(job.r)?;
                    let mut tiled = vec![0; layout.slice_bytes() as usize];
                    {
                        let _reading = epoch.reading.lock().unwrap();
                        if !current() {
                            return Ok(());
                        }
                        job.maps
                            .read(&RamBacking(&job.ram), job.ctx, job.r.va, &mut tiled)
                            .map_err(|e| e.to_string())?;
                    }
                    if !current() {
                        return Ok(());
                    }
                    let frame = decode(job.ctx, job.r, layout, &tiled)?;
                    if !current() {
                        return Ok(());
                    }
                    number += 1;
                    if let Some((directory, manifest)) = &mut output {
                        let name = format!("frame-{number:06}.ppm");
                        let file = OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(directory.join(&name))
                            .map_err(|e| e.to_string())?;
                        let mut file = BufWriter::new(file);
                        write!(
                            file,
                            "P6\n{} {}\n255\n",
                            frame.registration.width, frame.registration.height
                        )
                        .map_err(|e| e.to_string())?;
                        // PPM has RGB, no alpha. RGBA is preserved for the window.
                        let rgb: Vec<u8> = frame
                            .rgba
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .flat_map(|p| p[..3].iter().copied())
                            .collect();
                        file.write_all(&rgb)
                            .and_then(|_| file.flush())
                            .map_err(|e| e.to_string())?;
                        writeln!(manifest, "{{\"type\":\"frame\",\"file\":\"{name}\",\"ctx\":{},\"videoout\":{},\"index\":{},\"rgb_nonzero\":{}}}", frame.ctx, frame.registration.videoout, frame.registration.index, rgb.iter().filter(|&&b| b != 0).count()).map_err(|e| e.to_string())?;
                    }
                    if let Some(tx) = &window {
                        let _ = tx.try_send(frame);
                    }
                }
            }
            Ok(())
        })();
        // Register/blank messages can be ahead of a queued frame: only that frame
        // owns busy, so do not clear it for metadata work.
        if let Err(error) = result {
            errors += 1;
            if errors <= 8 {
                eprintln!("opgpu: scanout error {errors}: {error}");
            }
            if let Some((_, manifest)) = &mut output {
                let (ctx, videoout, index) = error_source;
                let reason = json_string(&error);
                let _ = writeln!(manifest, "{{\"type\":\"error\",\"count\":{errors},\"ctx\":{ctx},\"videoout\":{videoout},\"index\":{index},\"reason\":{reason}}}");
            }
        }
        if is_frame {
            busy.store(false, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ};

    #[test]
    fn window_delivery_wakes_only_after_successful_enqueue() {
        let (tx, rx) = mpsc::sync_channel(1);
        let wakes = Arc::new(AtomicU64::new(0));
        let count = wakes.clone();
        let sink = WindowSink::with_wakeup(
            tx,
            Arc::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let frame = || Frame {
            ctx: 7,
            registration: registration(0, 64, RGBA8_SRGB),
            rgba: vec![0; 4],
        };
        sink.try_send(frame()).unwrap();
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        assert!(matches!(
            sink.try_send(frame()),
            Err(mpsc::TrySendError::Full(_))
        ));
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        rx.try_recv().unwrap();
        sink.try_send(frame()).unwrap();
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        drop(rx);
        assert!(matches!(
            sink.try_send(frame()),
            Err(mpsc::TrySendError::Disconnected(_))
        ));
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn sampling_is_per_context_and_output_and_zero_removes_the_rate_limit() {
        for (interval, expected) in [(Duration::ZERO, 4), (Duration::from_secs(3600), 3)] {
            let (tx, rx) = mpsc::sync_channel(1);
            let mut inner = PresenterInner {
                tx,
                epoch: Arc::new(Epoch {
                    generation: AtomicU64::new(0),
                    reading: Mutex::new(()),
                }),
                busy: Arc::new(AtomicBool::new(false)),
                last: BTreeMap::new(),
                interval,
                dropped: 0,
            };
            let mut accepted = 0;
            for (ctx, videoout) in [(7, 1), (7, 1), (7, 2), (8, 1)] {
                let r = Registration {
                    videoout,
                    ..registration(0, 64, RGBA8_SRGB)
                };
                inner.flip_snapshot(
                    &GuestRam::default(),
                    ctx,
                    videoout,
                    0,
                    Some(r),
                    Mappings::default(),
                );
                if let Ok(Work::Frame(_)) = rx.try_recv() {
                    accepted += 1;
                    // Simulate completion of the asynchronous sample, without
                    // reading RAM or waiting for wall-clock intervals in tests.
                    inner.busy.store(false, Ordering::Release);
                }
            }
            assert_eq!(accepted, expected);
            assert_eq!(inner.dropped, 4 - expected);
            assert_eq!(inner.last.len(), 3);
        }
    }
    fn registration(tiling: u32, pitch: u32, format: u32) -> Registration {
        Registration {
            videoout: 1,
            index: 0,
            va: 0x900000000,
            width: 17,
            height: 9,
            pitch,
            format,
            tiling,
        }
    }
    #[test]
    fn format_channels_alpha_and_srgb_code_values() {
        assert_eq!(json_string("a\"b\\c\n\t"), "\"a\\\"b\\\\c\\u000a\\u0009\"");
        let mut pixels = [1, 17, 128, 23, 255, 0, 3, 0];
        to_rgba(BGRA8_SRGB, &mut pixels).unwrap();
        assert_eq!(pixels, [128, 17, 1, 23, 3, 0, 255, 0]);
        to_rgba(RGBA8_SRGB, &mut pixels).unwrap();
        assert_eq!(pixels, [128, 17, 1, 23, 3, 0, 255, 0]);
        assert!(to_rgba(0xdeadbeef, &mut pixels).is_err());
        assert!(to_rgba(RGBA8_SRGB, &mut pixels[..3]).is_err());
    }
    #[test]
    fn registered_layouts_detile_addrlib_known_addresses_via_split_maps() {
        // Independent address samples: tiling/tests/data/addrlib_cik.txt,
        // 32bpp 17x9, slots 8 and 10. Includes row/height padding and channel order.
        for (tiling, pitch, padded_height, mid, end) in
            [(0, 64, 9, 1056, 2112), (1, 128, 64, 384, 16896)]
        {
            for format in [BGRA8_SRGB, RGBA8_SRGB] {
                let r = registration(tiling, pitch, format);
                let l = layout(r).unwrap();
                assert_eq!(l.surface().height, padded_height);
                let mut bytes = vec![0; l.slice_bytes() as usize];
                bytes[mid..mid + 4].copy_from_slice(&[11, 22, 33, 44]);
                bytes[end..end + 4].copy_from_slice(&[55, 66, 77, 88]);
                let split = bytes.len() / 2;
                let mut maps = Mappings::default();
                maps.create(7).unwrap();
                let mut backing = PageImages::default();
                // Guest VA, backing ID, and backing offset deliberately differ.
                for (va, off, part) in [
                    (r.va, 0x40000, &bytes[..split]),
                    (r.va + split as u64, 0x90000, &bytes[split..]),
                ] {
                    maps.map(
                        7,
                        Map {
                            va,
                            size: part.len() as u64,
                            attr: GPU_READ,
                            backing: 99,
                            backing_offset: off,
                        },
                    )
                    .unwrap();
                    backing.insert(99, off, part.to_vec()).unwrap();
                }
                let frame = read_frame(&maps, &backing, 7, r).unwrap();
                let a = (4 * 17 + 8) * 4;
                let b = (8 * 17 + 16) * 4;
                assert_eq!(
                    &frame.rgba[a..a + 4],
                    if format == BGRA8_SRGB {
                        &[33, 22, 11, 44]
                    } else {
                        &[11, 22, 33, 44]
                    }
                );
                assert_eq!(
                    &frame.rgba[b..b + 4],
                    if format == BGRA8_SRGB {
                        &[77, 66, 55, 88]
                    } else {
                        &[55, 66, 77, 88]
                    }
                );
                assert_eq!(frame.rgba.len(), 17 * 9 * 4);
                assert!(read_frame(&maps, &backing, 8, r).is_err());
                maps.attr(7, r.va, split as u64, 0).unwrap();
                assert!(read_frame(&maps, &backing, 7, r).is_err());
            }
        }
    }
    #[test]
    fn refuses_bad_geometry_modes_swizzle_and_allocation_size() {
        let r = registration(1, 128, BGRA8_SRGB);
        for invalid in [
            Registration { pitch: 127, ..r },
            Registration { width: 0, ..r },
            Registration {
                height: u32::MAX,
                ..r
            },
            Registration { width: 129, ..r },
            Registration {
                va: r.va + 256,
                ..r
            },
            Registration { tiling: 2, ..r },
            Registration { tiling: 3, ..r },
            Registration { format: 0, ..r },
            Registration {
                pitch: 1 << 30,
                ..r
            },
        ] {
            assert!(layout(invalid).is_err(), "{invalid:?}");
        }
    }
    #[test]
    fn stalled_sink_and_rate_limit_drop_before_memory_or_snapshot() {
        let (tx, _rx) = mpsc::sync_channel(1);
        let epoch = Arc::new(Epoch {
            generation: AtomicU64::new(0),
            reading: Mutex::new(()),
        });
        let mut p = Presenter {
            inner: Arc::new(Mutex::new(PresenterInner {
                tx,
                epoch,
                busy: Arc::new(AtomicBool::new(true)),
                last: BTreeMap::new(),
                interval: Duration::from_secs(1),
                dropped: 0,
            })),
        };
        let mut runtime = crate::Runtime::default();
        runtime.create(7).unwrap();
        runtime
            .register(7, registration(0, 64, BGRA8_SRGB))
            .unwrap();
        // No RAM and no MAPs: busy/rate-limited calls cannot touch either.
        p.flip(&runtime, &GuestRam::default(), 7, 1, 0);
        p.inner.lock().unwrap().busy.store(false, Ordering::Release);
        p.inner.lock().unwrap().last.insert((7, 1), Instant::now());
        p.flip(&runtime, &GuestRam::default(), 7, 1, 0);
        assert_eq!(p.dropped(), 2);
        assert!(!p.inner.lock().unwrap().busy.load(Ordering::Acquire));
    }
    #[test]
    fn focus_change_cancels_a_queued_blank() {
        let (tx, rx) = mpsc::sync_channel(1);
        let epoch = Arc::new(Epoch {
            generation: AtomicU64::new(0),
            reading: Mutex::new(()),
        });
        let busy = Arc::new(AtomicBool::new(false));
        let mut p = Presenter {
            inner: Arc::new(Mutex::new(PresenterInner {
                tx,
                epoch: epoch.clone(),
                busy: busy.clone(),
                last: BTreeMap::new(),
                interval: Duration::ZERO,
                dropped: 0,
            })),
        };
        let mut runtime = crate::Runtime::default();
        runtime.create(7).unwrap();
        p.flip(&runtime, &GuestRam::default(), 7, 1, u32::MAX);
        p.invalidate();
        drop(p);
        let (window, received) = mpsc::sync_channel(1);
        worker(rx, None, Some(window.into()), epoch, busy);
        assert!(received.try_recv().is_err());
    }
    #[test]
    fn revocation_cancels_queued_reads_and_drains_active_reads() {
        let (tx, rx) = mpsc::sync_channel(1);
        let epoch = Arc::new(Epoch {
            generation: AtomicU64::new(0),
            reading: Mutex::new(()),
        });
        let mut p = Presenter {
            inner: Arc::new(Mutex::new(PresenterInner {
                tx,
                epoch: epoch.clone(),
                busy: Arc::new(AtomicBool::new(false)),
                last: BTreeMap::new(),
                interval: Duration::ZERO,
                dropped: 0,
            })),
        };
        let mut runtime = crate::Runtime::default();
        runtime.create(7).unwrap();
        runtime
            .register(7, registration(0, 64, BGRA8_SRGB))
            .unwrap();
        p.flip(&runtime, &GuestRam::default(), 7, 1, 0);
        p.invalidate();
        let Work::Frame(job) = rx.recv().unwrap() else {
            panic!()
        };
        assert_ne!(job.generation, epoch.generation.load(Ordering::Acquire));
        let guard = epoch.reading.lock().unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            p.invalidate();
            done_tx.send(()).unwrap();
        });
        assert!(done_rx.recv_timeout(Duration::from_millis(20)).is_err());
        drop(guard);
        done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        thread.join().unwrap();
    }
}
