// SPDX-License-Identifier: BSD-2-Clause
//! Authored shared-file/doorbell source; exercises production RamBacking and cache.
use super::*;
use crate::{vhost::RamBacking, Backing, Map, GPU_READ, GPU_WRITE};
use opgpu_vhost::{mem::GuestRam, write_tracking as tracking};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::{
        fd::IntoRawFd,
        unix::{
            fs::{FileExt, MetadataExt},
            net::UnixStream,
        },
    },
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};

#[test]
fn off_generation_queries_do_no_ram_validation() {
    const NAME: &str =
        "native_textures::write_tracker_tests::off_generation_queries_do_no_ram_validation";
    if std::env::var_os("WT_OFF_CHILD").is_none() {
        for mode in ["unset", "off", "0"] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", NAME, "--nocapture"])
                .env("WT_OFF_CHILD", mode);
            if mode == "unset" {
                command.env_remove("OPGPU_WRITE_TRACKING");
            } else {
                command.env("OPGPU_WRITE_TRACKING", mode);
            }
            let out = command.output().unwrap();
            assert!(
                out.status.success(),
                "mode={mode}\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        return;
    }
    let path = std::env::temp_dir().join(format!("wt-off-{}", std::process::id()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    file.set_len(8192).unwrap();
    let mut ram = GuestRam::default();
    for off in [0, 4096] {
        ram.add(file.try_clone().unwrap().into_raw_fd(), off, 4096, off, off)
            .unwrap();
    }
    let backing = RamBacking(&ram);
    assert!(!tracking::enabled());
    let before = opgpu_vhost::mem::test_check_calls();
    for (id, off, len) in [
        (0, 0, 4),
        (0, 4092, 8),
        (0, 8192, 4),
        (0, u64::MAX, 4),
        (1, 0, 4),
    ] {
        assert_eq!(backing.generation(id, off, len), Ok(None));
    }
    assert_eq!(
        opgpu_vhost::mem::test_check_calls(),
        before,
        "off/unset queries must not scan regions or allocate fragmented spans"
    );
    // Positive control: the counter really observes validation on this lane.
    ram.check(4092, 8).unwrap();
    assert_eq!(opgpu_vhost::mem::test_check_calls(), before + 1);
    drop(ram);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn shared_tracker_texture_identity_and_check_oracle() {
    const NAME: &str =
        "native_textures::write_tracker_tests::shared_tracker_texture_identity_and_check_oracle";
    if std::env::var_os("WT_RUNTIME_CHILD").is_none() {
        for mode in [
            "on",
            "check",
            "off",
            "missing",
            "check-missing",
            "check-revoked",
            "check-disconnect",
            "mismatched",
        ] {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env("WT_RUNTIME_CHILD", mode)
                .env("OPGPU_PROFILE_SYNC", "1")
                .env(
                    "OPGPU_TRACK_FILE",
                    std::env::temp_dir()
                        .join(format!("opgpu-wt-runtime-{}-{mode}", std::process::id()))
                        .join("tracker"),
                )
                .env(
                    "OPGPU_WRITE_TRACKING",
                    if matches!(mode, "missing" | "mismatched") {
                        "on"
                    } else if mode.starts_with("check") {
                        "check"
                    } else {
                        mode
                    },
                )
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "mode={mode}\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        return;
    }
    let mode = std::env::var("WT_RUNTIME_CHILD").unwrap();
    let path = std::path::PathBuf::from(std::env::var_os("OPGPU_TRACK_FILE").unwrap());
    let dir = path.parent().unwrap();
    std::fs::create_dir(dir).unwrap();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join("ram"))
        .unwrap();
    file.set_len(32768).unwrap();
    file.write_all_at(&vec![17; 32768], 0).unwrap();
    let metadata = file.metadata().unwrap();
    let mut ram = GuestRam::default();
    ram.add(file.try_clone().unwrap().into_raw_fd(), 0, 32768, 0, 0)
        .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let dirty = Arc::new(AtomicU64::new(0));
    let has_source = matches!(
        mode.as_str(),
        "on" | "check" | "check-revoked" | "check-disconnect" | "mismatched"
    );
    let server = if has_source {
        let bitmap = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        const WORDS: u64 = (1 << 22) / 64;
        bitmap.set_len(4096 + 3 * WORDS * 8).unwrap();
        let put =
            |word: u64, value: u64| bitmap.write_all_at(&value.to_ne_bytes(), word * 8).unwrap();
        for (w, v) in [
            (0, 0x533334545241434c),
            (1, 4096),
            (2, 1 << 22),
            (3, if mode == "check-revoked" { 0 } else { 1 }),
            (11, 1),
            (16, 1),
            (64, 0),
            (65, 32768),
            (66, metadata.dev()),
            (67, metadata.ino() ^ u64::from(mode == "mismatched")),
            (68, 0),
            (69, 1),
        ] {
            put(w, v);
        }
        let (socket, mut server_socket) = UnixStream::pair().unwrap();
        tracking::attach_test_source(bitmap.try_clone().unwrap(), socket).unwrap();
        let (stop, dirty) = (stop.clone(), dirty.clone());
        Some(std::thread::spawn(move || {
            let socket = &mut server_socket;
            socket
                .set_read_timeout(Some(std::time::Duration::from_millis(100)))
                .unwrap();
            let mut epoch = 0u64;
            while !stop.load(Ordering::Acquire) {
                let mut byte = [0];
                match socket.read_exact(&mut byte) {
                    Ok(()) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue
                    }
                    Err(_) => break,
                }
                epoch += 1;
                bitmap
                    .write_all_at(
                        &dirty.swap(0, Ordering::AcqRel).to_ne_bytes(),
                        4096 + WORDS * 8,
                    )
                    .unwrap();
                bitmap.write_all_at(&epoch.to_ne_bytes(), 32).unwrap();
                bitmap.write_all_at(&123u64.to_ne_bytes(), 17 * 8).unwrap();
                bitmap.write_all_at(&1u64.to_ne_bytes(), 18 * 8).unwrap();
                socket.write_all(&byte).unwrap();
            }
        }))
    } else {
        None
    };
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    for va in [0x10000, 0x20000] {
        maps.map(
            1,
            Map {
                va,
                size: 16384,
                attr: GPU_READ | GPU_WRITE,
                backing: 0,
                backing_offset: 0,
            },
        )
        .unwrap();
    }
    let (_, _, r) = super::tests::setup();
    let mut backing = RamBacking(&ram);
    let mut cache = Cache::default();
    cache.gpu_tiling = true;
    let format = opgpu_vulkan::texture_format(8, 4, 4).unwrap();
    backing.submit_ingress().unwrap();
    let checking = mode == "check" || mode == "check-disconnect";
    assert_eq!(backing.shared_regions().is_none(), checking);
    assert_eq!(backing.shared_region(0, 0, 16).is_none(), checking);
    let first = cache.get(&maps, &backing, 1, &r, format).unwrap();
    let checked = cache.stats.checked_bytes;
    backing.submit_ingress().unwrap();
    assert_eq!(
        cache.get(&maps, &backing, 1, &r, format).unwrap().id,
        first.id
    );
    if mode == "on" {
        assert_eq!(
            cache.stats.checked_bytes, checked,
            "warm known texture reads no bytes"
        );
        let before = backing.generation(0, 0, 16).unwrap().unwrap();
        maps.write(&mut backing, 1, 0x20000, &[31]).unwrap();
        assert!(backing.generation(0, 0, 16).unwrap().unwrap() > before);
        assert_ne!(
            cache.get(&maps, &backing, 1, &r, format).unwrap().id,
            first.id
        );
        let lease = backing.begin_gpu_write(&[(0, 0, 4)]).unwrap();
        assert_eq!(backing.generation(0, 0, 16).unwrap(), None);
        lease.complete();
        assert!(backing.generation(0, 0, 16).unwrap().is_some());
    } else {
        assert!(
            cache.stats.checked_bytes > checked,
            "off/check/missing use byte refresh"
        );
        assert_eq!(backing.generation(0, 0, 16).unwrap(), None);
    }
    // Guest-style stores bypass every backend hook. The source must report them.
    let prior = cache.get(&maps, &backing, 1, &r, format).unwrap();
    file.write_all_at(&[42], 0).unwrap();
    dirty.store(1, Ordering::Release);
    backing.submit_ingress().unwrap();
    let changed = cache.get(&maps, &backing, 1, &r, format).unwrap();
    assert_ne!(changed.id, prior.id);
    if mode == "mismatched" {
        // A wide copied mirror uses aggregate revision equality/history before
        // its per-piece generations. The foreign tracker can be clean, or can
        // report only an unrelated page, while our CPU changes page zero.
        let mut mirror = None;
        let mut stats = crate::mirror::MirrorStats::default();
        for _ in 0..3 {
            backing.submit_ingress().unwrap();
            crate::mirror::Mirror::refresh_cached(
                &mut mirror,
                &maps,
                &backing,
                1,
                None,
                &mut stats,
                None,
            )
            .unwrap_or_else(|_| panic!("mirror refresh failed"));
        }
        for (index, evidence) in [0, 1 << 3].into_iter().enumerate() {
            let previous = mirror.as_ref().unwrap().bytes.clone();
            file.write_all_at(&[55 + index as u8], 0).unwrap();
            dirty.store(evidence, Ordering::Release);
            backing.submit_ingress().unwrap();
            let updated = crate::mirror::Mirror::refresh_cached(
                &mut mirror,
                &maps,
                &backing,
                1,
                None,
                &mut stats,
                None,
            )
            .unwrap_or_else(|_| panic!("mirror refresh failed"));
            assert!(
                !updated.is_empty(),
                "foreign revision/history skipped CPU bytes: case={index}"
            );
            assert_ne!(mirror.as_ref().unwrap().bytes, previous);
        }
        assert_eq!(backing.generation(0, 0, 16).unwrap(), None);
        assert_eq!(
            backing.revision(),
            None,
            "another VM cannot certify mirrors"
        );
        assert_eq!(backing.changes_since(0), None);
    }
    // REVIEW-FINAL2/3: publication is GPU -> CPU ordering only. A CPU
    // response needs a new submit or GPU memory wait before later GPU reads.
    if matches!(mode.as_str(), "on" | "check") {
        let destination = 16384;
        let unrelated = 28672;
        assert!(r.surface().levels[0].size <= destination);
        backing.generation(0, unrelated, 4).unwrap();
        backing.submit_ingress().unwrap();
        cache.get(&maps, &backing, 1, &r, format).unwrap();
        for (index, scenario) in [
            "eager",
            "retired-before-response",
            "writeback",
            "release",
            "display-worker",
        ]
        .into_iter()
        .enumerate()
        {
            let prior = cache.get(&maps, &backing, 1, &r, format).unwrap().id;
            backing.generation(0, 0, 16).unwrap(); // warm the exact CHECK oracle range
            let harvests = tracking::submit_stats().0;
            let diagnostics = tracking::diagnostic_counts();
            let flag = (70 + index as u32).to_le_bytes();
            let lease = match scenario {
                "eager" | "retired-before-response" => {
                    let lease = backing.begin_gpu_write(&[(0, destination, 4)]).unwrap();
                    assert_eq!(backing.generation(0, destination, 4).unwrap(), None);
                    assert_eq!(backing.revision(), None);
                    assert_eq!(backing.changes_since(0), None);
                    file.write_all_at(&flag, destination).unwrap(); // authored device store
                    if scenario == "eager" {
                        Some(lease)
                    } else {
                        lease.complete();
                        None
                    }
                }
                "writeback" => {
                    backing.write(0, destination, &flag).unwrap();
                    None
                }
                "release" => {
                    backing
                        .write_release(&[(0, destination, 4)], &flag)
                        .unwrap();
                    None
                }
                "display-worker" => {
                    std::thread::scope(|scope| {
                        scope
                            .spawn(|| {
                                RamBacking(&ram)
                                    .write_release(&[(0, destination, 4)], &flag)
                                    .unwrap()
                            })
                            .join()
                            .unwrap();
                    });
                    None
                }
                _ => unreachable!(),
            };
            // An unrelated query before the CPU response cannot order that
            // later response. Retirement/publication must not request a harvest.
            backing.generation(0, unrelated, 4).unwrap();
            assert_eq!(tracking::submit_stats().0, harvests);
            let mut observed = [0; 4];
            file.read_exact_at(&mut observed, destination).unwrap(); // CPU polls D
            assert_eq!(observed, flag);
            file.write_all_at(&[80 + index as u8], 0).unwrap(); // CPU responds in T
            dirty.store(1, Ordering::Release); // KVM evidence buffered; no live bit
            backing.generation(0, 0, 16).unwrap();
            let raced = cache.get(&maps, &backing, 1, &r, format).unwrap();
            assert_eq!(tracking::submit_stats().0, harvests, "scenario={scenario}");
            if mode == "on" {
                assert_eq!(
                    raced.id, prior,
                    "unordered CPU response may reuse T: {scenario}"
                );
            } else {
                assert_ne!(raced.id, prior, "CHECK byte fallback: {scenario}");
                assert_eq!(tracking::diagnostic_counts().0, diagnostics.0);
                assert!(
                    tracking::diagnostic_counts().1 > diagnostics.1,
                    "race diagnostic: {scenario}"
                );
            }
            // Same response, now ordered. Alternate a completed memory wait
            // and a new submit on another thread/context. An unrelated first
            // query collects ALL subscribed evidence, including T's dirty bit.
            if scenario != "display-worker" && index % 2 == 0 {
                std::thread::scope(|scope| {
                    scope
                        .spawn(|| RamBacking(&ram).cpu_memory_wait())
                        .join()
                        .unwrap();
                });
                assert_eq!(tracking::submit_stats().0, harvests);
            } else {
                std::thread::scope(|scope| {
                    scope
                        .spawn(|| {
                            // Another real context/request, with no freshness
                            // consumers. Its admission must reach this thread.
                            use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
                            struct Quiet;
                            impl crate::Sink for Quiet {
                                fn event(&mut self, _: crate::Event) {}
                                fn log(&mut self, _: crate::Log) {}
                            }
                            file.write_all_at(&to_bytes(&[pkt3(opcode::NOP, 0, false), 0]), 20480)
                                .unwrap();
                            let mut runtime = crate::Runtime::default();
                            runtime.create(2).unwrap();
                            runtime
                                .device
                                .mappings
                                .map(
                                    2,
                                    Map {
                                        va: 0x90000,
                                        size: 4096,
                                        attr: GPU_READ,
                                        backing: 0,
                                        backing_offset: 20480,
                                    },
                                )
                                .unwrap();
                            runtime
                                .submit(
                                    &crate::Submit {
                                        ctx: 2,
                                        queue: 0,
                                        submit_id: index as u64 + 1,
                                        flip_token: 0,
                                        flags: 0,
                                        ibs: vec![crate::Ib {
                                            va: 0x90000,
                                            dwords: 2,
                                            kind: 0,
                                        }],
                                    },
                                    &mut RamBacking(&ram),
                                    &mut crate::clock::HostClock::default(),
                                    &mut Quiet,
                                )
                                .unwrap();
                        })
                        .join()
                        .unwrap();
                });
            }
            backing.generation(0, unrelated, 4).unwrap();
            assert_eq!(tracking::submit_stats().0, harvests + 1);
            let ordered = cache.get(&maps, &backing, 1, &r, format).unwrap();
            assert_ne!(ordered.id, prior, "ordered response: {scenario}");
            if let Some(lease) = lease {
                lease.complete();
            }
            for _ in 0..8 {
                cache.get(&maps, &backing, 1, &r, format).unwrap();
            }
            assert_eq!(
                tracking::submit_stats().0,
                harvests + 1,
                "lease completion adds no harvest"
            );
        }
        // Abandonment retains only destination ownership, even across submits.
        let abandoned = backing.begin_gpu_write(&[(0, 24576, 4)]).unwrap();
        drop(abandoned);
        for _ in 0..3 {
            backing.submit_ingress().unwrap();
            assert_eq!(backing.generation(0, 24576, 4).unwrap(), None);
            assert_eq!(tracking::submit_stats().0, 0);
            for _ in 0..8 {
                cache.get(&maps, &backing, 1, &r, format).unwrap();
            }
            assert_eq!(
                tracking::submit_stats().0,
                1,
                "abandoned lease must not force collection"
            );
        }
        // Unqueried waits coalesce with a submit and do no eager collection.
        backing.cpu_memory_wait();
        backing.cpu_memory_wait();
        assert_eq!(tracking::submit_stats().0, 1);
    }
    // Exercise real DMA/CE publications, GPU barriers and successful memory
    // waits through every executor wrapper, the socket, and the texture cache.
    if matches!(mode.as_str(), "on" | "check") {
        use crate::{clock::Clock, Ib, Log, Runtime, Sink, Submit};
        use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
        struct OnLog<F: FnMut(&Log)>(F);
        impl<F: FnMut(&Log)> Sink for OnLog<F> {
            fn event(&mut self, _: crate::Event) {}
            fn log(&mut self, log: Log) {
                self.0(&log);
            }
        }
        struct Time;
        impl Clock for Time {
            fn elapsed_ns(&mut self) -> u128 {
                0
            }
        }
        let flag = 0x14000u64;
        let commands = 0x11000u64;
        for (index, ce) in [false, true].into_iter().enumerate() {
            let mut words = vec![pkt3(op::NOP, 0, false), 0];
            if ce {
                words.extend([pkt3(op::WRITE_CONST_RAM, 1, false), 0, 9]);
                words.extend([pkt3(op::DUMP_CONST_RAM, 3, false), 0, 1, flag as u32, 0]);
                words.extend([pkt3(op::WAIT_ON_DE_COUNTER_DIFF, 0, false), 1]);
            } else {
                // GPU-only barriers with no publication must keep the original
                // interval, including the executor's transport publish() call.
                for _ in 0..2 {
                    words.extend([pkt3(op::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0]);
                }
                words.extend([
                    pkt3(op::DMA_DATA, 5, false),
                    0x40000000,
                    9,
                    0,
                    flag as u32,
                    0,
                    4,
                ]);
                words.extend([pkt3(op::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0]);
                words.extend([pkt3(op::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0]);
            }
            words.extend([
                pkt3(op::WAIT_REG_MEM, 5, false),
                0x13,
                (flag + 4) as u32,
                0,
                1,
                !0,
                0,
            ]);
            file.write_all_at(&to_bytes(&words), 4096).unwrap();
            file.write_all_at(&[0; 8], 16384).unwrap();
            let mut runtime = Runtime::default();
            runtime.create(1).unwrap();
            runtime
                .device
                .mappings
                .map(
                    1,
                    Map {
                        va: 0x10000,
                        size: 32768,
                        attr: GPU_READ | GPU_WRITE,
                        backing: 0,
                        backing_offset: 0,
                    },
                )
                .unwrap();
            let mut previous = None;
            let mut harvests_before = 0;
            let mut checked_barrier = false;
            let mut published = false;
            let mut sink = OnLog(|log: &Log| {
                if log.action == "nop" {
                    previous = Some(
                        cache
                            .get(&maps, &RamBacking(&ram), 1, &r, format)
                            .unwrap()
                            .id,
                    );
                    harvests_before = tracking::submit_stats().0;
                } else if matches!(log.action, "dma_data" | "dump_const_ram") {
                    published = true;
                    let mut scalar = [0; 4];
                    file.read_exact_at(&mut scalar, 16384).unwrap();
                    assert_eq!(u32::from_le_bytes(scalar), 9);
                    file.write_all_at(&[50 + index as u8], 0).unwrap();
                    dirty.store(1, Ordering::Release);
                    // CPU releases a separate flag after T. Waiting on the
                    // earlier GPU-written publication alone would not order T.
                    file.write_all_at(&1u32.to_le_bytes(), 16388).unwrap();
                } else if log.action == "cpu_shared_memory_barrier"
                    || (ce && log.opcode == Some(op::WAIT_ON_DE_COUNTER_DIFF))
                {
                    // GPU-only barriers cannot order the CPU response. CHECK
                    // refreshes bytes; ON may reuse the racing generation.
                    let fresh = cache.get(&maps, &RamBacking(&ram), 1, &r, format).unwrap();
                    if !published {
                        assert_eq!(Some(fresh.id), previous);
                        assert_eq!(tracking::submit_stats().0, harvests_before);
                        return;
                    }
                    assert_eq!(Some(fresh.id) == previous, mode == "on");
                    assert_eq!(tracking::submit_stats().0, harvests_before);
                } else if log.action == "wait_reg_mem" {
                    let fresh = cache.get(&maps, &RamBacking(&ram), 1, &r, format).unwrap();
                    assert_ne!(Some(fresh.id), previous, "ce={ce} mode={mode}");
                    assert_eq!(tracking::submit_stats().0, harvests_before + 1);
                    checked_barrier = true;
                }
            });
            runtime
                .submit(
                    &Submit {
                        ctx: 1,
                        queue: 0,
                        submit_id: 900 + index as u64,
                        flip_token: 0,
                        flags: 0,
                        ibs: vec![Ib {
                            va: commands,
                            dwords: words.len() as u32,
                            kind: u32::from(ce),
                        }],
                    },
                    &mut backing,
                    &mut Time,
                    &mut sink,
                )
                .unwrap();
            assert!(checked_barrier, "ce={ce}");
        }
    }
    if mode == "check" {
        let before = tracking::diagnostic_counts().0;
        // Deliberately broken source: same token for changed bytes. The oracle
        // must diagnose it while the cache still returns the current image.
        file.write_all_at(&[43], 0).unwrap();
        backing.submit_ingress().unwrap();
        assert_ne!(
            cache.get(&maps, &backing, 1, &r, format).unwrap().id,
            changed.id
        );
        assert!(tracking::diagnostic_counts().0 > before);
    }
    if mode == "check" {
        // Header revocation restores imports before any new harvest. A failed
        // source cannot return a generation or run further byte-oracle work.
        let bitmap = OpenOptions::new().write(true).open(&path).unwrap();
        bitmap.write_all_at(&0u64.to_ne_bytes(), 24).unwrap();
        assert!(!tracking::check_active());
        assert!(!tracking::enabled());
        assert!(backing.shared_regions().is_some());
        assert!(backing.shared_region(0, 0, 16).is_some());
        assert_eq!(backing.generation(0, 0, 16).unwrap(), None);
        let before = tracking::diagnostic_counts();
        file.write_all_at(&[45], 0).unwrap();
        backing.submit_ingress().unwrap();
        let old = cache.get(&maps, &backing, 1, &r, format).unwrap();
        file.write_all_at(&[46], 0).unwrap();
        assert_ne!(
            cache.get(&maps, &backing, 1, &r, format).unwrap().id,
            old.id
        );
        assert_eq!(tracking::submit_stats().0, 0);
        assert_eq!(tracking::diagnostic_counts(), before);
        bitmap.write_all_at(&1u64.to_ne_bytes(), 24).unwrap();
        assert!(!tracking::check_active(), "revocation is permanent");
    }
    if mode == "check-disconnect" {
        tracking::disconnect();
        assert!(!tracking::check_active());
        assert!(!tracking::enabled());
        assert!(backing.shared_regions().is_some());
        assert!(backing.shared_region(0, 0, 16).is_some());
    }
    if mode == "on" {
        let fields = tracking::profile_fields();
        for name in [
            "s34_queries",
            "s34_live_words",
            "s34_version_runs",
            "s34_manual_dirty_granules",
            "s34_manual_rearmed_granules",
        ] {
            let value: u64 = fields
                .split_whitespace()
                .find_map(|s| s.strip_prefix(&format!("{name}=")))
                .unwrap()
                .parse()
                .unwrap();
            assert!(value > 0, "missing tracker work counter: {fields}");
        }
        let abandoned = backing.begin_gpu_write(&[(0, 4096, 4)]).unwrap();
        drop(abandoned);
        backing.submit_ingress().unwrap();
        assert_eq!(backing.generation(0, 4096, 16).unwrap(), None);
        tracking::disconnect();
        backing.submit_ingress().unwrap();
        assert_eq!(
            backing.generation(0, 0, 16).unwrap(),
            None,
            "no proof survives reconnect"
        );
        assert_eq!(backing.revision(), None);
    }
    stop.store(true, Ordering::Release);
    if let Some(server) = server {
        server.join().unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}
