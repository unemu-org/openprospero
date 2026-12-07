// SPDX-License-Identifier: BSD-2-Clause
//! CPU-only regression with the production RamBacking and authored tracker source.
use super::*;
use crate::{vhost::RamBacking, Map, GPU_READ, GPU_WRITE};
use opgpu_vhost::{mem::GuestRam, write_tracking as tracking};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::{
        fd::IntoRawFd,
        unix::{fs::FileExt, fs::MetadataExt, net::UnixStream},
    },
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};

#[test]
fn imported_loads_defer_harvest_until_a_cached_consumer_needs_it() {
    const NAME: &str =
        "draw::write_tracking_tests::imported_loads_defer_harvest_until_a_cached_consumer_needs_it";
    if std::env::var_os("S37_HARVEST_CHILD").is_none() {
        for mode in ["on", "off", "check"] {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env("S37_HARVEST_CHILD", mode)
                .env("OPGPU_WRITE_TRACKING", mode)
                .env("OPGPU_PROFILE_SYNC", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{mode}\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        return;
    }
    let mode = std::env::var("S37_HARVEST_CHILD").unwrap();
    let dir = std::env::temp_dir().join(format!("s37-harvest-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join("ram"))
        .unwrap();
    file.set_len(8192).unwrap();
    let metadata = file.metadata().unwrap();
    let mut ram = GuestRam::default();
    ram.add(file.try_clone().unwrap().into_raw_fd(), 0, 8192, 0, 0)
        .unwrap();
    const WORDS: u64 = (1 << 22) / 64;
    let bitmap = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join("bitmap"))
        .unwrap();
    bitmap.set_len(4096 + 3 * WORDS * 8).unwrap();
    for (w, v) in [
        (0, 0x533334545241434c),
        (1, 4096),
        (2, 1 << 22),
        (3, 1),
        (11, 1),
        (16, 1),
        (64, 0),
        (65, 8192),
        (66, metadata.dev()),
        (67, metadata.ino()),
        (68, 0),
        (69, 1),
    ] {
        bitmap.write_all_at(&v.to_ne_bytes(), w * 8).unwrap();
    }
    let (socket, mut peer) = UnixStream::pair().unwrap();
    tracking::attach_test_source(bitmap.try_clone().unwrap(), socket).unwrap();
    let dirty = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let server = {
        let (dirty, stop) = (dirty.clone(), stop.clone());
        std::thread::spawn(move || {
            peer.set_read_timeout(Some(std::time::Duration::from_millis(100)))
                .unwrap();
            let mut epoch = 0u64;
            while !stop.load(Ordering::Acquire) {
                let mut byte = [0];
                match peer.read_exact(&mut byte) {
                    Ok(()) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => break,
                }
                assert_eq!(byte, [1]);
                epoch += 1;
                // Model buffered KVM stores: no live bit, dirtiness is visible
                // only in the collected result. Skipping a harvest cannot use
                // the live bitmap as an alternative freshness proof.
                bitmap
                    .write_all_at(
                        &dirty.swap(0, Ordering::AcqRel).to_ne_bytes(),
                        4096 + WORDS * 8,
                    )
                    .unwrap();
                bitmap.write_all_at(&epoch.to_ne_bytes(), 32).unwrap();
                peer.write_all(&byte).unwrap();
            }
        })
    };
    let mut maps = Mappings::default();
    for ctx in [1, 2] {
        maps.create(ctx).unwrap();
        // Two virtual aliases, two physical fragments; another context must
        // not inherit freshness merely because the imported view was reused.
        for va in [0x10000, 0x20000] {
            for off in [0, 4096] {
                maps.map(
                    ctx,
                    Map {
                        va: va + off,
                        size: 4096,
                        attr: GPU_READ | GPU_WRITE,
                        backing: 0,
                        backing_offset: off,
                    },
                )
                .unwrap();
            }
        }
    }
    let mut backing = RamBacking(&ram);
    let freshness = |ctx, va, cpu| target_freshness(&maps, &backing, ctx, va, 8192, cpu).unwrap();
    // Warm old subscriptions, so "no subscriptions yet" cannot mask the bug.
    tracking::ingress(&ram);
    let first = freshness(1, 0x10000, true);
    if mode == "on" {
        assert!(first.0[0].is_some());
        assert_eq!(
            first.0[1], None,
            "new subscriptions stay unknown until harvest"
        );
    }
    tracking::ingress(&ram);
    let initial = freshness(1, 0x10000, true);
    assert_eq!(tracking::submit_stats().0, u64::from(mode != "off"));
    assert_eq!(initial.0.len(), 2);
    if mode == "on" {
        assert!(initial.0.iter().all(Option::is_some));
    } else {
        assert!(initial.0.iter().all(Option::is_none));
    }
    // The address oracle supplies imported mirror layout without a Vulkan
    // device. Production refresh still performs its normal metadata selection.
    let mut mirror = Mirror::layout_with_probe(
        &maps,
        1,
        None,
        |_, off, _| Some(0x1000_0000 + off),
        |_, _| panic!("unexpected copy fallback"),
    )
    .unwrap_or_else(|_| panic!("import layout"));
    file.write_all_at(&[73], 0).unwrap(); // ordered CPU write, not a backend store
    dirty.fetch_or(1, Ordering::Release);
    for _ in 0..3 {
        tracking::ingress(&ram);
        let imported = freshness(1, 0x10000, false);
        if mode == "on" {
            assert_eq!(imported, (Vec::new(), None));
            assert!(tracking::profile_fields().contains("s34_queries=0 "));
        } else {
            // Off/check retain their original per-fragment hooks/oracle.
            assert_eq!(imported.0, vec![None; 2]);
        }
        assert_eq!(tracking::submit_stats().0, u64::from(mode == "check"));
        if mode == "on" {
            let mut stats = crate::mirror::MirrorStats::default();
            assert!(mirror
                .refresh_ranges(&maps, &backing, 1, None, &mut stats)
                .unwrap_or_else(|_| panic!("import refresh"))
                .is_empty());
            assert_eq!(stats.refreshed_bytes, 0);
            assert_eq!(tracking::submit_stats().0, 0);
        }
        let mut current = [0];
        maps.read(&backing, 1, 0x20000, &mut current).unwrap();
        assert_eq!(current, [73], "direct RAM consumers see the CPU write");
    }
    // A real cached consumer in another context MUST harvest before comparing
    // its old tokens, even after several submits omitted all freshness queries.
    tracking::ingress(&ram);
    let changed = freshness(2, 0x20000, true);
    assert_eq!(tracking::submit_stats().0, u64::from(mode != "off"));
    if mode == "on" {
        assert!(changed.0[0].unwrap() > initial.0[0].unwrap());
        assert_eq!(changed.0[1], initial.0[1], "disjoint fragment is unchanged");
        assert_eq!(freshness(1, 0x10000, true), changed);
        assert_eq!(tracking::submit_stats().0, 1, "aliases share one harvest");
    }
    file.write_all_at(&[91], 4096).unwrap();
    dirty.fetch_or(2, Ordering::Release);
    backing.cpu_memory_wait(); // successful wait, including a first-poll success
    let waited = freshness(1, 0x10000, true);
    assert_eq!(tracking::submit_stats().0, 2 * u64::from(mode != "off"));
    if mode == "on" {
        assert_eq!(waited.0[0], changed.0[0]);
        assert!(waited.0[1].unwrap() > changed.0[1].unwrap());
    }
    assert_eq!(tracking::diagnostic_counts(), (0, 0));
    // Revocation after an omitted harvest must still return unknown, never an
    // old clean generation. Existing failure tests cover malformed replies.
    tracking::disconnect();
    let revoked = freshness(1, 0x10000, true);
    assert_eq!(revoked, (vec![None; 2], None));
    stop.store(true, Ordering::Release);
    server.join().unwrap();
    backing.publish().unwrap();
    drop(ram);
    drop(file);
    std::fs::remove_dir_all(dir).unwrap();
}
