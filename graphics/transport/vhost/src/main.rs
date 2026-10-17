//! opgpu-vhost: a minimal vhost-user back end (vhost-user protocol, guest RAM from
//! VHOST_USER_SET_MEM_TABLE, split virtqueues) — S09 prototype of the OpenProspero GPU
//! transport's host side (chapter 09, graphics/protocol/SPEC.md). The device it serves is
//! virtio-blk on a host file, because FreeBSD has a stock driver for it; opgpu replaces the
//! device with the GPU protocol and keeps everything below.
//!
//!   opgpu-vhost --socket PATH --disk FILE [--bench] [--scan TEXT]
//!   opgpu-vhost --socket PATH --opgpu [--poll]
//!
//! --bench  after the first memory table: time a full read of guest RAM (GB/s)
//! --scan   every 2 s: find TEXT in guest RAM and print its guest-physical address
//! --opgpu  serve the opgpu device instead of virtio-blk: one queue, PING → PONG (op-5ry.33);
//!          offers VIRTIO_RING_F_EVENT_IDX, the driver decides
//! --poll   busy-poll the avail ring instead of waiting for kicks, and tell the driver not to
//!          kick (VRING_USED_F_NO_NOTIFY, or avail_event far ahead with EVENT_IDX)
//!
//! OpenProspero's own code, BSD-2-Clause; no QEMU or libvhost-user code (protocol from the
//! vhost-user specification, docs/interop/vhost-user.rst).

mod blk;
mod mem;
mod ping;
mod virtq;

use mem::GuestRam;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;
use virtq::{Queue, VringAddr};

// Requests (front end → back end).
const GET_FEATURES: u32 = 1;
const SET_FEATURES: u32 = 2;
const SET_OWNER: u32 = 3;
const RESET_OWNER: u32 = 4;
const SET_MEM_TABLE: u32 = 5;
const SET_VRING_NUM: u32 = 8;
const SET_VRING_ADDR: u32 = 9;
const SET_VRING_BASE: u32 = 10;
const GET_VRING_BASE: u32 = 11;
const SET_VRING_KICK: u32 = 12;
const SET_VRING_CALL: u32 = 13;
const SET_VRING_ERR: u32 = 14;
const GET_PROTOCOL_FEATURES: u32 = 15;
const SET_PROTOCOL_FEATURES: u32 = 16;
const GET_QUEUE_NUM: u32 = 17;
const SET_VRING_ENABLE: u32 = 18;
const GET_CONFIG: u32 = 24;
const SET_CONFIG: u32 = 25;

const F_VERSION_1: u64 = 1 << 32;
const F_EVENT_IDX: u64 = 1 << 29;
const F_PROTOCOL_FEATURES: u64 = 1 << 30;
const PF_CONFIG: u64 = 1 << 9;
const FLAG_VERSION: u32 = 1;
const FLAG_REPLY: u32 = 1 << 2;

struct Vring {
    num: u16,
    addr: VringAddr,
    base: u16,
    enabled: bool,
    /// Shared with the worker: QEMU swaps the call fd while the ring runs (masking, MSI-X setup).
    call: Arc<AtomicI32>,
    kick: Option<RawFd>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<u16>>,
}

impl Default for Vring {
    fn default() -> Self {
        Vring { num: 0, addr: VringAddr::default(), base: 0, enabled: false, call: Arc::new(AtomicI32::new(-1)), kick: None,
                stop: Arc::new(AtomicBool::new(false)), worker: None }
    }
}

struct Stats {
    requests: AtomicU64,
    kicks: AtomicU64,
    /// Kicks that found nothing to do, e.g. the one QEMU injects after SET_VRING_KICK.
    idle_kicks: AtomicU64,
    calls: AtomicU64,
}

/// What the queue serves.
#[derive(Clone)]
enum Device {
    Blk(Arc<blk::Blk>),
    Opgpu,
}

impl Device {
    fn handle(&self, ram: &GuestRam, bufs: &[virtq::Buf]) -> u32 {
        match self {
            Device::Blk(b) => b.handle(ram, bufs),
            Device::Opgpu => ping::handle(ram, bufs),
        }
    }
}

/// Worker settings shared with the protocol loop.
#[derive(Clone)]
struct Ctx {
    dev: Device,
    ram: Arc<RwLock<GuestRam>>,
    stats: Arc<Stats>,
    acked: Arc<AtomicU64>,
    poll: bool,
}

/// Receive one message: header (+ fds via SCM_RIGHTS) and payload.
fn recv(sock: &UnixStream) -> std::io::Result<Option<(u32, u32, Vec<u8>, Vec<RawFd>)>> {
    let mut hdr = [0u8; 12];
    let mut cbuf = [0u8; 256];
    let mut iov = libc::iovec { iov_base: hdr.as_mut_ptr() as *mut _, iov_len: 12 };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cbuf.as_mut_ptr() as *mut _;
    msg.msg_controllen = cbuf.len() as _;
    let n = unsafe { libc::recvmsg(sock.as_raw_fd(), &mut msg, 0) };
    if n == 0 {
        return Ok(None);
    }
    if n < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if n != 12 {
        return Err(std::io::Error::other("short vhost-user header"));
    }
    let mut fds = Vec::new();
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(c) as *const RawFd;
                let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / std::mem::size_of::<RawFd>();
                for i in 0..count {
                    fds.push(*data.add(i));
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    let req = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
    let flags = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
    let size = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
    let mut payload = vec![0u8; size];
    (&*sock).read_exact(&mut payload)?;
    Ok(Some((req, flags, payload, fds)))
}

fn reply(sock: &UnixStream, req: u32, payload: &[u8]) -> std::io::Result<()> {
    let mut b = Vec::with_capacity(12 + payload.len());
    b.extend_from_slice(&req.to_le_bytes());
    b.extend_from_slice(&(FLAG_VERSION | FLAG_REPLY).to_le_bytes());
    b.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    b.extend_from_slice(payload);
    (&*sock).write_all(&b)
}

fn u32_at(p: &[u8], o: usize) -> u32 { u32::from_le_bytes(p[o..o + 4].try_into().unwrap()) }
fn u64_at(p: &[u8], o: usize) -> u64 { u64::from_le_bytes(p[o..o + 8].try_into().unwrap()) }

fn bench(ram: &GuestRam) {
    let t = Instant::now();
    let mut sum = 0u64;
    for r in &ram.regions {
        let words = r.size as usize / 8;
        let p = r.host as *const u64;
        for i in (0..words).step_by(1) {
            sum = sum.wrapping_add(unsafe { std::ptr::read_volatile(p.add(i)) });
        }
    }
    let s = t.elapsed().as_secs_f64();
    let gb = ram.total() as f64 / 1e9;
    println!("opgpu-vhost: bench: read {:.2} GB of guest RAM in {:.3} s = {:.2} GB/s (checksum {sum:#x})", gb, s, gb / s);
}

fn scan(ram: &GuestRam, text: &[u8]) -> Option<(u64, f64)> {
    let t = Instant::now();
    for r in &ram.regions {
        let hay = unsafe { std::slice::from_raw_parts(r.host, r.size as usize) };
        if let Some(i) = hay.windows(text.len()).position(|w| w == text) {
            return Some((r.gpa + i as u64, t.elapsed().as_secs_f64()));
        }
    }
    None
}

/// Stop a ring's worker (if any) and return the ring position it reached.
fn stop_worker(v: &mut Vring) -> Option<u16> {
    v.stop.store(true, Ordering::Release);
    v.worker.take().map(|h| h.join().unwrap_or(0))
}

fn start_worker(i: usize, v: &mut Vring, kick: RawFd, cx: Ctx) -> Result<(), String> {
    let mut q = Queue::new(&cx.ram.read().unwrap(), v.num, v.addr, v.base)?;
    let call = v.call.clone();
    let stop = Arc::new(AtomicBool::new(false));
    v.stop = stop.clone();
    v.worker = Some(std::thread::spawn(move || {
        let mut buf = [0u8; 64];
        let event_idx = cx.acked.load(Ordering::Acquire) & F_EVENT_IDX != 0;
        {
            // A kick pending when the ring starts: QEMU's ioeventfd start and the kick injected by
            // vhost_user_set_vring_kick both leave one (diagnostics only).
            let mut pfd = libc::pollfd { fd: kick, events: libc::POLLIN, revents: 0 };
            let pending = unsafe { libc::poll(&mut pfd, 1, 50) } > 0;
            println!("opgpu-vhost: vring {i}: kick pending at start: {pending}");
        }
        if cx.poll {
            // We watch the ring ourselves: no kicks needed.
            if event_idx { q.set_avail_event(q.last_avail.wrapping_add(0x8000)) } else { q.set_used_flags(1) }
        }
        let mut idle = 0u32;
        loop {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if cx.poll {
                if !q.has_avail() {
                    idle += 1;
                    if idle & 0xfff == 0 {
                        // Drain stray kicks so the pipe never fills.
                        let mut pfd = libc::pollfd { fd: kick, events: libc::POLLIN, revents: 0 };
                        if unsafe { libc::poll(&mut pfd, 1, 0) } > 0 {
                            unsafe { libc::read(kick, buf.as_mut_ptr() as *mut _, buf.len()) };
                        }
                    }
                    std::hint::spin_loop();
                    continue;
                }
                idle = 0;
            } else {
                if event_idx {
                    q.set_avail_event(q.last_avail);
                }
                if !q.has_avail() {
                    let mut pfd = libc::pollfd { fd: kick, events: libc::POLLIN, revents: 0 };
                    let r = unsafe { libc::poll(&mut pfd, 1, 200) };
                    if r > 0 {
                        unsafe { libc::read(kick, buf.as_mut_ptr() as *mut _, buf.len()) };
                        cx.stats.kicks.fetch_add(1, Ordering::Relaxed);
                        if !q.has_avail() {
                            cx.stats.idle_kicks.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            let old = q.used_idx;
            let ram = cx.ram.read().unwrap();
            let mut n = 0u64;
            while let Some(next) = q.pop(&ram) {
                match next {
                    Ok((head, bufs)) => {
                        let w = cx.dev.handle(&ram, &bufs);
                        q.push(head, w);
                        n += 1;
                    }
                    Err(e) => {
                        eprintln!("opgpu-vhost: bad chain: {e}");
                        break;
                    }
                }
            }
            drop(ram);
            if n > 0 {
                cx.stats.requests.fetch_add(n, Ordering::Relaxed);
                if q.needs_interrupt(event_idx, old) {
                    let c = call.load(Ordering::Acquire);
                    if c >= 0 {
                        let one = 1u64.to_ne_bytes();
                        unsafe { libc::write(c, one.as_ptr() as *const _, 8) };
                        cx.stats.calls.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
        let _ = i;
        q.last_avail
    }));
    Ok(())
}

fn serve(sock: UnixStream, dev: Device, opts: &Opts) -> std::io::Result<()> {
    let ram = Arc::new(RwLock::new(GuestRam::default()));
    let stats = Arc::new(Stats { requests: AtomicU64::new(0), kicks: AtomicU64::new(0), idle_kicks: AtomicU64::new(0), calls: AtomicU64::new(0) });
    let cx = Ctx { dev: dev.clone(), ram: ram.clone(), stats: stats.clone(), acked: Arc::new(AtomicU64::new(0)), poll: opts.poll };
    let vrings: Mutex<Vec<Vring>> = Mutex::new((0..8).map(|_| Vring::default()).collect());
    let mut benched = false;
    if let Some(text) = opts.scan.clone() {
        let ram = ram.clone();
        std::thread::spawn(move || {
            let mut reported = None;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let r = ram.read().unwrap();
                if r.regions.is_empty() { continue; }
                if let Some((gpa, s)) = scan(&r, text.as_bytes()) {
                    if reported != Some(gpa) {
                        println!("opgpu-vhost: scan: {:?} at guest-physical {gpa:#x} (found in {:.3} s)", text, s);
                        reported = Some(gpa);
                    }
                }
            }
        });
    }
    {
        let stats = stats.clone();
        std::thread::spawn(move || {
            let mut last = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let n = stats.requests.load(Ordering::Relaxed);
                if n != last {
                    println!("opgpu-vhost: {n} requests served, {} kicks, {} interrupts",
                             stats.kicks.load(Ordering::Relaxed), stats.calls.load(Ordering::Relaxed));
                    last = n;
                }
            }
        });
    }
    while let Some((req, _flags, p, fds)) = recv(&sock)? {
        match req {
            GET_FEATURES => {
                let f = match dev {
                    Device::Blk(_) => F_VERSION_1 | F_PROTOCOL_FEATURES | blk::F_FLUSH,
                    Device::Opgpu => F_VERSION_1 | F_PROTOCOL_FEATURES | F_EVENT_IDX,
                };
                reply(&sock, req, &f.to_le_bytes())?
            }
            SET_FEATURES => {
                let f = u64_at(&p, 0);
                cx.acked.store(f, Ordering::Release);
                println!("opgpu-vhost: features acked {f:#x} (event_idx {})", f & F_EVENT_IDX != 0);
            }
            SET_OWNER | RESET_OWNER | SET_PROTOCOL_FEATURES | SET_CONFIG => {}
            GET_PROTOCOL_FEATURES => reply(&sock, req, &PF_CONFIG.to_le_bytes())?,
            GET_QUEUE_NUM => reply(&sock, req, &1u64.to_le_bytes())?,
            SET_MEM_TABLE => {
                let n = u32_at(&p, 0) as usize;
                let mut r = GuestRam::default();
                for i in 0..n.min(fds.len()) {
                    let o = 8 + i * 32;
                    let (gpa, size, uaddr, off) = (u64_at(&p, o), u64_at(&p, o + 8), u64_at(&p, o + 16), u64_at(&p, o + 24));
                    match r.add(fds[i], gpa, size, uaddr, off) {
                        Ok(()) => println!("opgpu-vhost: region gpa {gpa:#x} size {size:#x} (front-end va {uaddr:#x})"),
                        Err(e) => eprintln!("opgpu-vhost: {e}"),
                    }
                }
                // A new table can arrive without GET_VRING_BASE first (the guest re-initialised
                // the device): stop every worker before the old mappings go away; the front end
                // re-sends SET_VRING_KICK to start them again.
                let mut running = Vec::new();
                for (i, v) in vrings.lock().unwrap().iter_mut().enumerate() {
                    if let Some(last) = stop_worker(v) {
                        v.base = last;
                        running.push(i);
                    }
                }
                *ram.write().unwrap() = r;
                // A table update while running (the guest's memory layout changed): restart the
                // rings that were running against the new mappings.
                let mut v = vrings.lock().unwrap();
                for i in running {
                    if let Some(kick) = v[i].kick {
                        if let Err(e) = start_worker(i, &mut v[i], kick, cx.clone()) {
                            eprintln!("opgpu-vhost: vring {i} restart: {e}");
                        }
                    }
                }
                drop(v);
                if opts.bench && !benched {
                    benched = true;
                    bench(&ram.read().unwrap());
                }
            }
            SET_VRING_NUM => vrings.lock().unwrap()[u32_at(&p, 0) as usize % 8].num = u32_at(&p, 4) as u16,
            SET_VRING_BASE => vrings.lock().unwrap()[u32_at(&p, 0) as usize % 8].base = u32_at(&p, 4) as u16,
            SET_VRING_ADDR => {
                vrings.lock().unwrap()[u32_at(&p, 0) as usize % 8].addr =
                    VringAddr { desc: u64_at(&p, 8), used: u64_at(&p, 16), avail: u64_at(&p, 24) };
            }
            SET_VRING_ENABLE => vrings.lock().unwrap()[u32_at(&p, 0) as usize % 8].enabled = u32_at(&p, 4) != 0,
            SET_VRING_CALL => {
                let i = (u64_at(&p, 0) & 0xff) as usize % 8;
                // The old fd is leaked on purpose: closing it could race a worker's write and hit
                // a reused descriptor. QEMU swaps call fds only a few times per device start.
                let fd = fds.first().copied().unwrap_or(-1);
                vrings.lock().unwrap()[i].call.store(fd, Ordering::Release);
            }
            SET_VRING_ERR => fds.iter().for_each(|f| unsafe { drop(std::fs::File::from_raw_fd(*f)) }),
            SET_VRING_KICK => {
                let i = (u64_at(&p, 0) & 0xff) as usize % 8;
                if let Some(&kick) = fds.first() {
                    let mut v = vrings.lock().unwrap();
                    if let Some(last) = stop_worker(&mut v[i]) {
                        v[i].base = last;
                    }
                    v[i].kick = Some(kick);
                    if let Err(e) = start_worker(i, &mut v[i], kick, cx.clone()) {
                        eprintln!("opgpu-vhost: vring {i}: {e}");
                    } else {
                        println!("opgpu-vhost: vring {i} started (num {}, base {})", v[i].num, v[i].base);
                    }
                }
            }
            GET_VRING_BASE => {
                let i = u32_at(&p, 0) as usize % 8;
                let mut v = vrings.lock().unwrap();
                let last = stop_worker(&mut v[i]).unwrap_or(v[i].base);
                let mut b = Vec::new();
                b.extend_from_slice(&(i as u32).to_le_bytes());
                b.extend_from_slice(&(last as u32).to_le_bytes());
                reply(&sock, req, &b)?;
            }
            GET_CONFIG => {
                let (off, size) = (u32_at(&p, 0) as usize, u32_at(&p, 4) as usize);
                let cfg = match &dev { Device::Blk(b) => b.config().to_vec(), Device::Opgpu => vec![0u8; 8] };
                let mut b = p[..12].to_vec();
                let mut data = vec![0u8; size];
                for (k, d) in data.iter_mut().enumerate() {
                    *d = *cfg.get(off + k).unwrap_or(&0);
                }
                b.extend_from_slice(&data);
                reply(&sock, req, &b)?;
            }
            other => eprintln!("opgpu-vhost: unhandled request {other} ({} bytes)", p.len()),
        }
    }
    println!("opgpu-vhost: front end disconnected; {} requests served, {} kicks ({} idle), {} interrupts",
             stats.requests.load(Ordering::Relaxed), stats.kicks.load(Ordering::Relaxed),
             stats.idle_kicks.load(Ordering::Relaxed), stats.calls.load(Ordering::Relaxed));
    Ok(())
}

struct Opts {
    socket: String,
    disk: Option<String>,
    bench: bool,
    scan: Option<String>,
    opgpu: bool,
    poll: bool,
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let get = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let has = |k: &str| a.iter().any(|x| x == k);
    let opts = Opts {
        socket: get("--socket").unwrap_or_else(|| "/tmp/opgpu-vhost.sock".into()),
        disk: get("--disk"),
        bench: has("--bench"),
        scan: get("--scan"),
        opgpu: has("--opgpu"),
        poll: has("--poll"),
    };
    let dev = if opts.opgpu {
        Device::Opgpu
    } else {
        let disk = opts.disk.clone().expect("--disk FILE (or --opgpu)");
        let file = std::fs::OpenOptions::new().read(true).write(true).open(&disk).expect("open --disk");
        let sectors = file.metadata().unwrap().len() / 512;
        Device::Blk(Arc::new(blk::Blk { file, sectors }))
    };
    let _ = std::fs::remove_file(&opts.socket);
    let l = UnixListener::bind(&opts.socket).expect("bind socket");
    match &dev {
        Device::Blk(b) => println!("opgpu-vhost: listening on {} (disk, {} sectors)", opts.socket, b.sectors),
        Device::Opgpu => println!("opgpu-vhost: listening on {} (opgpu ping, {})", opts.socket,
                                  if opts.poll { "polling" } else { "kick-driven" }),
    }
    for s in l.incoming() {
        match s {
            Ok(s) => {
                if let Err(e) = serve(s, dev.clone(), &opts) {
                    eprintln!("opgpu-vhost: {e}");
                }
                break;
            }
            Err(e) => eprintln!("opgpu-vhost: accept: {e}"),
        }
    }
}
