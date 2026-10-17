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
//! --connect  connect to PATH (QEMU listens: -chardev socket,server=on) instead of listening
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
const SET_BACKEND_REQ_FD: u32 = 21;
const GET_CONFIG: u32 = 24;
const SET_CONFIG: u32 = 25;
const GET_SHMEM_CONFIG: u32 = 44;
// Back-end requests (back end → front end, on the SET_BACKEND_REQ_FD socket).
const BACKEND_SHMEM_MAP: u32 = 9;

const F_VERSION_1: u64 = 1 << 32;
const F_EVENT_IDX: u64 = 1 << 29;
const F_PROTOCOL_FEATURES: u64 = 1 << 30;
const PF_BACKEND_REQ: u64 = 1 << 5;
const PF_CONFIG: u64 = 1 << 9;
const PF_SHMEM: u64 = 1 << 22;
/// VIRTIO_MAX_SHMEM_REGIONS in QEMU: GET_SHMEM_CONFIG's reply has this many sizes.
const MAX_SHMEM_REGIONS: usize = 256;
const FLAG_VERSION: u32 = 1;
const FLAG_REPLY: u32 = 1 << 2;

struct Vring {
    num: u16,
    addr: VringAddr,
    base: u16,
    enabled: bool,
    /// Shared with the worker: QEMU swaps the call fd while the ring runs (masking, MSI-X setup).
    call: Arc<AtomicI32>,
    /// Call fds QEMU replaced. The worker closes them at the top of its next loop, after any write
    /// to the old fd it may have loaded has finished; with no worker they are closed at once.
    retired: Arc<Mutex<Vec<RawFd>>>,
    kick: Option<RawFd>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<u16>>,
}

impl Default for Vring {
    fn default() -> Self {
        Vring { num: 0, addr: VringAddr::default(), base: 0, enabled: false, call: Arc::new(AtomicI32::new(-1)), retired: Arc::new(Mutex::new(Vec::new())), kick: None,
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
    Opgpu(Option<Arc<ping::Shm>>),
}

impl Device {
    fn handle(&self, ram: &GuestRam, bufs: &[virtq::Buf]) -> u32 {
        match self {
            Device::Blk(b) => b.handle(ram, bufs),
            Device::Opgpu(shm) => ping::handle(ram, shm.as_deref(), bufs),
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
    let last = v.worker.take().map(|h| h.join().unwrap_or(0));
    close_all(&v.retired);
    last
}

fn close_all(fds: &Mutex<Vec<RawFd>>) {
    for fd in fds.lock().unwrap().drain(..) {
        unsafe { libc::close(fd) };
    }
}

fn start_worker(i: usize, v: &mut Vring, kick: RawFd, cx: Ctx) -> Result<(), String> {
    let mut q = Queue::new(&cx.ram.read().unwrap(), v.num, v.addr, v.base)?;
    let call = v.call.clone();
    let retired = v.retired.clone();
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
            if let Ok(mut r) = retired.try_lock() {
                for fd in r.drain(..) {
                    unsafe { libc::close(fd) };
                }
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

/// The BAR 4 region: an unlinked regular file of `len` bytes, mapped here.
///
/// Not a POSIX shm object: QEMU makes every fd it receives on the back-end socket blocking with
/// fcntl(F_SETFL) (io/channel-socket.c, qio_channel_handle_fds), which macOS refuses for shm_open
/// fds ("Inappropriate ioctl for device"), and then drops the SHMEM_MAP request.
fn shm_create(len: usize) -> std::io::Result<(RawFd, *mut u8)> {
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let tmpl = std::ffi::CString::new(format!("{}/opgpu-shm-XXXXXX", dir.trim_end_matches('/'))).unwrap();
    let mut path = tmpl.into_bytes_with_nul();
    let fd = unsafe { libc::mkstemp(path.as_mut_ptr() as *mut libc::c_char) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    unsafe { libc::unlink(path.as_ptr() as *const libc::c_char) };
    if unsafe { libc::ftruncate(fd, len as libc::off_t) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0) };
    if p == libc::MAP_FAILED {
        return Err(std::io::Error::last_os_error());
    }
    Ok((fd, p as *mut u8))
}

/// VHOST_USER_BACKEND_SHMEM_MAP on the back-end request socket: map `len` bytes of `shm_fd` at
/// offset 0 of shared-memory region 0, read-write (VhostUserMMap, 40 bytes; the fd via SCM_RIGHTS).
fn shm_map(sock: RawFd, shm_fd: RawFd, len: usize) -> std::io::Result<()> {
    let mut b = Vec::with_capacity(12 + 40);
    b.extend_from_slice(&BACKEND_SHMEM_MAP.to_le_bytes());
    b.extend_from_slice(&FLAG_VERSION.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&[0u8; 8]); // shmid 0 + padding
    b.extend_from_slice(&0u64.to_le_bytes()); // fd_offset
    b.extend_from_slice(&0u64.to_le_bytes()); // shm_offset
    b.extend_from_slice(&(len as u64).to_le_bytes());
    b.extend_from_slice(&1u64.to_le_bytes()); // VHOST_USER_FLAG_MAP_RW
    send_with_fd(sock, &b, shm_fd)
}

fn send_with_fd(sock: RawFd, data: &[u8], fd: RawFd) -> std::io::Result<()> {
    let mut cbuf = [0u8; 64];
    let mut iov = libc::iovec { iov_base: data.as_ptr() as *mut _, iov_len: data.len() };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cbuf.as_mut_ptr() as *mut _;
    msg.msg_controllen = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) } as _;
    unsafe {
        let c = libc::CMSG_FIRSTHDR(&msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as _;
        std::ptr::write_unaligned(libc::CMSG_DATA(c) as *mut RawFd, fd);
    }
    let n = unsafe { libc::sendmsg(sock, &msg, 0) };
    if n < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if n as usize != data.len() {
        return Err(std::io::Error::other("short sendmsg"));
    }
    Ok(())
}

fn serve(sock: UnixStream, dev: Device, opts: &Opts) -> std::io::Result<()> {
    let ram = Arc::new(RwLock::new(GuestRam::default()));
    let stats = Arc::new(Stats { requests: AtomicU64::new(0), kicks: AtomicU64::new(0), idle_kicks: AtomicU64::new(0), calls: AtomicU64::new(0) });
    let cx = Ctx { dev: dev.clone(), ram: ram.clone(), stats: stats.clone(), acked: Arc::new(AtomicU64::new(0)), poll: opts.poll };
    let vrings: Mutex<Vec<Vring>> = Mutex::new((0..8).map(|_| Vring::default()).collect());
    let mut benched = false;
    // The back-end request socket (SET_BACKEND_REQ_FD); kept open for the connection's life.
    let mut backend_fd: Option<RawFd> = None;
    let mut shm_mapped = false;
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
                    let (sb, sn) = (ping::SUM_BYTES.load(Ordering::Relaxed), ping::SUM_NS.load(Ordering::Relaxed));
                    println!("opgpu-vhost: {n} requests served, {} kicks, {} interrupts; summed {} MB at {:.2} GB/s",
                             stats.kicks.load(Ordering::Relaxed), stats.calls.load(Ordering::Relaxed),
                             sb >> 20, if sn > 0 { sb as f64 / sn as f64 } else { 0.0 });
                    last = n;
                }
            }
        });
    }
    while let Some((req, _flags, p, fds)) = recv(&sock)? {
        match req {
            GET_FEATURES => {
                let f = match dev {
                    Device::Blk(_) => F_VERSION_1 | F_PROTOCOL_FEATURES | blk::F_FLUSH | blk::F_SEG_MAX
                        | blk::F_SIZE_MAX,
                    Device::Opgpu(_) => F_VERSION_1 | F_PROTOCOL_FEATURES | F_EVENT_IDX,
                };
                reply(&sock, req, &f.to_le_bytes())?
            }
            SET_FEATURES => {
                let f = u64_at(&p, 0);
                cx.acked.store(f, Ordering::Release);
                println!("opgpu-vhost: features acked {f:#x} (event_idx {})", f & F_EVENT_IDX != 0);
            }
            SET_OWNER | RESET_OWNER | SET_PROTOCOL_FEATURES | SET_CONFIG => {}
            GET_PROTOCOL_FEATURES => {
                let pf = match &dev {
                    Device::Opgpu(Some(_)) => PF_CONFIG | PF_BACKEND_REQ | PF_SHMEM,
                    _ => PF_CONFIG,
                };
                reply(&sock, req, &pf.to_le_bytes())?
            }
            GET_SHMEM_CONFIG => {
                // VhostUserShMemConfig: u32 nregions, u32 padding, u64 memory_sizes[256].
                let mut b = vec![0u8; 8 + 8 * MAX_SHMEM_REGIONS];
                if let Device::Opgpu(Some(shm)) = &dev {
                    b[0..4].copy_from_slice(&1u32.to_le_bytes());
                    b[8..16].copy_from_slice(&(shm.len as u64).to_le_bytes());
                }
                reply(&sock, req, &b)?
            }
            SET_BACKEND_REQ_FD => {
                if let (Some(&bfd), Device::Opgpu(Some(_))) = (fds.first(), &dev) {
                    // SHMEM_MAP waits for the first ring start (SET_VRING_KICK): QEMU 11.1.2
                    // dereferences dev->vdev in vhost_user_backend_handle_shmem_map(), and that is
                    // NULL until vhost_dev_start(); an earlier request crashes QEMU (SIGSEGV).
                    backend_fd = Some(bfd);
                }
            }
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
                let fd = fds.first().copied().unwrap_or(-1);
                let v = &mut vrings.lock().unwrap()[i];
                let old = v.call.swap(fd, Ordering::AcqRel);
                if old >= 0 {
                    // A running worker may be about to write to `old`: let it close the fd.
                    v.retired.lock().unwrap().push(old);
                    if v.worker.is_none() {
                        close_all(&v.retired);
                    }
                }
            }
            SET_VRING_ERR => fds.iter().for_each(|f| unsafe { drop(std::fs::File::from_raw_fd(*f)) }),
            SET_VRING_KICK => {
                let i = (u64_at(&p, 0) & 0xff) as usize % 8;
                if let Some(&kick) = fds.first() {
                    let mut v = vrings.lock().unwrap();
                    if let Some(last) = stop_worker(&mut v[i]) {
                        v[i].base = last;
                    }
                    if let Some(old) = v[i].kick.replace(kick) {
                        if old != kick {
                            unsafe { libc::close(old) };
                        }
                    }
                    if let (Some(bfd), false) = (backend_fd, shm_mapped) {
                        shm_mapped = true;
                        match shm_map(bfd, opts.shm_fd, opts.shmem_mb << 20) {
                            Ok(()) => println!("opgpu-vhost: SHMEM_MAP sent: region 0, {} MB", opts.shmem_mb),
                            Err(e) => eprintln!("opgpu-vhost: SHMEM_MAP: {e}"),
                        }
                    }
                    if let Err(e) = start_worker(i, &mut v[i], kick, cx.clone()) {
                        eprintln!("opgpu-vhost: vring {i}: {e}");
                    } else {
                        let nfds = std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0);
                        println!("opgpu-vhost: vring {i} started (num {}, base {}); {nfds} fds open", v[i].num, v[i].base);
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
                let cfg = match &dev { Device::Blk(b) => b.config().to_vec(), Device::Opgpu(_) => vec![0u8; 8] };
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
    if let Some(fd) = backend_fd {
        unsafe { libc::close(fd) };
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
    connect: bool,
    shmem_mb: usize,
    shm_fd: RawFd,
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
        connect: has("--connect"),
        shmem_mb: get("--shmem").map(|v| v.parse().expect("--shmem MB")).unwrap_or(0),
        shm_fd: -1,
    };
    let mut opts = opts;
    let dev = if opts.opgpu {
        if opts.shmem_mb > 0 {
            let (fd, ptr) = shm_create(opts.shmem_mb << 20).expect("shared memory object");
            opts.shm_fd = fd;
            Device::Opgpu(Some(Arc::new(ping::Shm { ptr, len: opts.shmem_mb << 20 })))
        } else {
            Device::Opgpu(None)
        }
    } else {
        let disk = opts.disk.clone().expect("--disk FILE (or --opgpu)");
        let file = std::fs::OpenOptions::new().read(true).write(true).open(&disk).expect("open --disk");
        let sectors = file.metadata().unwrap().len() / 512;
        Device::Blk(Arc::new(blk::Blk { file, sectors }))
    };
    let mode = match &dev {
        Device::Blk(b) => format!("disk, {} sectors", b.sectors),
        Device::Opgpu(shm) => format!("opgpu ping, {}{}", if opts.poll { "polling" } else { "kick-driven" },
                                      if shm.is_some() { format!(", shmem {} MB", opts.shmem_mb) } else { String::new() }),
    };
    if opts.connect {
        // QEMU is the server (-chardev socket,server=on): connect, retrying until it listens.
        let mut tries = 0;
        let s = loop {
            match UnixStream::connect(&opts.socket) {
                Ok(s) => break s,
                Err(e) if tries < 300 => { tries += 1; let _ = e; std::thread::sleep(std::time::Duration::from_millis(100)); }
                Err(e) => panic!("connect {}: {e}", opts.socket),
            }
        };
        println!("opgpu-vhost: connected to {} ({mode})", opts.socket);
        if let Err(e) = serve(s, dev.clone(), &opts) {
            eprintln!("opgpu-vhost: {e}");
        }
        return;
    }
    let _ = std::fs::remove_file(&opts.socket);
    let l = UnixListener::bind(&opts.socket).expect("bind socket");
    println!("opgpu-vhost: listening on {} ({mode})", opts.socket);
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
