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
#[path = "../../../host_sched.rs"]
pub mod host_sched;
pub mod mem;
pub mod pad;
mod ping;
pub mod proto;
pub mod virtq;
mod write_ledger;
pub mod write_tracking;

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
const PF_MQ: u64 = 1;
const PF_BACKEND_REQ: u64 = 1 << 5;
const PF_CONFIG: u64 = 1 << 9;
const PF_SHMEM: u64 = 1 << 22;
/// VIRTIO_MAX_SHMEM_REGIONS in QEMU: GET_SHMEM_CONFIG's reply has this many sizes.
const MAX_SHMEM_REGIONS: usize = 256;
const FLAG_VERSION: u32 = 1;
const FLAG_REPLY: u32 = 1 << 2;
/// Rings the back end keeps state for; a request naming another one is refused (it used to be
/// taken modulo 8, i.e. silently applied to the wrong ring).
const NRINGS: usize = 8;
/// Largest message payload accepted from the front end: the biggest real one is a memory table
/// (8 + 32 bytes per region) or a config read (12 + 256); anything near this is not vhost-user.
const MAX_PAYLOAD: usize = 64 * 1024;
/// Largest GET_CONFIG read (QEMU's VHOST_USER_MAX_CONFIG_SIZE).
const MAX_CONFIG: usize = 256;

struct Vring {
    num: u16,
    addr: VringAddr,
    base: u16,
    /// Serializes ring enable changes with execution and completion. A disable
    /// waits for any in-flight operation; subsequent chains have no backend effects.
    enabled: Arc<Mutex<bool>>,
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
        Vring {
            num: 0,
            addr: VringAddr::default(),
            base: 0,
            enabled: Arc::new(Mutex::new(false)),
            call: Arc::new(AtomicI32::new(-1)),
            retired: Arc::new(Mutex::new(Vec::new())),
            kick: None,
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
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
    Runtime(Arc<RuntimeDevice>),
}

struct RuntimeDevice {
    backend: Mutex<Box<dyn Backend>>,
    pad: Option<Mutex<pad::Endpoint>>,
}
impl RuntimeDevice {
    fn new(backend: impl Backend + 'static) -> Self {
        let pad = backend.pad_source().map(pad::Endpoint::new).map(Mutex::new);
        Self {
            backend: Mutex::new(Box::new(backend)),
            pad,
        }
    }
    fn process_queue(&self, i: usize, features: u64, ram: &GuestRam, q: &mut Queue) -> u64 {
        if i == 0 {
            self.lock().unwrap().process(ram, q)
        } else if i == 1 && features & pad::FEATURE != 0 {
            self.pad
                .as_ref()
                .map_or(0, |pad| pad.lock().unwrap().process(ram, q))
        } else {
            0
        }
    }
    fn lock(&self) -> std::sync::LockResult<std::sync::MutexGuard<'_, Box<dyn Backend>>> {
        self.backend.lock()
    }
}

/// The common one-virtqueue framing is owned by the transport. An executing
/// backend borrows RAM for this poll. Asynchronous jobs may retain an owned
/// GuestRam clone; they must drain reads/writes at memory_changed/reset/stopped.
/// Reset also cancels jobs when the connection disconnects.
pub trait Backend: Send {
    /// Optional input queue, served without taking the graphics executor lock.
    fn pad_source(&self) -> Option<pad::Source> {
        None
    }
    fn process(&mut self, ram: &GuestRam, queue: &mut Queue) -> u64;
    /// Retry backend-owned commands at this deadline, even without a guest kick.
    fn poll_deadline(&self) -> Option<std::time::Instant> {
        None
    }
    /// Optional nonblocking completion notification, valid for the backend lifetime.
    fn completion_wakeup(&self) -> Option<(RawFd, Arc<AtomicBool>)> {
        None
    }
    fn reset(&mut self);
    fn stopped(&mut self);
    /// Called with queue workers stopped, before replacing SET_MEM_TABLE.
    fn memory_changed(&mut self) {}
}

/// Preserve the existing paired PING/SUM protocol alongside separate event RX.
pub fn test_request(ram: &GuestRam, dedup: &Mutex<proto::Dedup>, bufs: &[virtq::Buf]) -> u32 {
    ping::handle(ram, None, dedup, bufs)
}

/// Serve the runtime on the existing vhost-user device, without the block/PING
/// test frontend's CLI or an additional transport process.
pub fn run_backend(
    socket: &str,
    poll: bool,
    backend: impl Backend + 'static,
) -> std::io::Result<()> {
    let opts = Opts {
        socket: socket.into(),
        disk: None,
        bench: false,
        scan: None,
        opgpu: true,
        poll,
        connect: false,
        shmem_mb: 0,
        shm_fd: -1,
    };
    let listener = UnixListener::bind(socket)?;
    println!("opgpu: vhost listening on {socket}");
    let (socket, _) = listener.accept()?;
    serve(
        socket,
        Device::Runtime(Arc::new(RuntimeDevice::new(backend))),
        &opts,
    )
}

/// Adopt a duplicate of an inherited connected socket. This supports launchers
/// that pass socketpairs instead of creating filesystem listeners.
pub fn run_backend_fd(
    fd: RawFd,
    poll: bool,
    backend: impl Backend + 'static,
) -> std::io::Result<()> {
    let copy = unsafe { libc::dup(fd) };
    if copy < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: dup returned a new owned fd; UnixStream closes exactly that fd.
    let socket = unsafe { UnixStream::from_raw_fd(copy) };
    let opts = Opts {
        socket: String::new(),
        disk: None,
        bench: false,
        scan: None,
        opgpu: true,
        poll,
        connect: false,
        shmem_mb: 0,
        shm_fd: -1,
    };
    serve(
        socket,
        Device::Runtime(Arc::new(RuntimeDevice::new(backend))),
        &opts,
    )
}

impl Device {
    fn handle(&self, ram: &GuestRam, dedup: &Mutex<proto::Dedup>, bufs: &[virtq::Buf]) -> u32 {
        match self {
            Device::Blk(b) => b.handle(ram, bufs),
            Device::Opgpu(shm) => ping::handle(ram, shm.as_deref(), dedup, bufs),
            Device::Runtime(_) => unreachable!("runtime consumes the whole queue"),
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
    /// SPEC v1 deduplication window: one per front-end connection.
    dedup: Arc<Mutex<proto::Dedup>>,
}

/// One front-end message: request, flags, payload, fds.
type Received = (u32, u32, Vec<u8>, Vec<RawFd>);

/// Receive one message: header (+ fds via SCM_RIGHTS) and payload.
fn recv(sock: &UnixStream) -> std::io::Result<Option<Received>> {
    let mut hdr = [0u8; 12];
    let mut cbuf = [0u8; 256];
    let mut iov = libc::iovec {
        iov_base: hdr.as_mut_ptr() as *mut _,
        iov_len: 12,
    };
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
    let mut fds = Vec::new();
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(c) as *const RawFd;
                let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize)
                    / std::mem::size_of::<RawFd>();
                for i in 0..count {
                    fds.push(*data.add(i));
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    // From here on the fds are ours: every error path closes them.
    if n != 12 {
        close_fds(&fds);
        return Err(std::io::Error::other("short vhost-user header"));
    }
    let req = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
    let flags = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
    let size = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
    if size > MAX_PAYLOAD {
        close_fds(&fds);
        return Err(std::io::Error::other(format!(
            "vhost-user payload of {size} bytes"
        )));
    }
    let mut payload = vec![0u8; size];
    if let Err(e) = (&*sock).read_exact(&mut payload) {
        close_fds(&fds);
        return Err(e);
    }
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

/// Payload fields, bounds-checked: a short message is an error, not a panic.
fn u32_at(p: &[u8], o: usize) -> Option<u32> {
    p.get(o..o.checked_add(4)?)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}
fn u64_at(p: &[u8], o: usize) -> Option<u64> {
    p.get(o..o.checked_add(8)?)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
}
/// The ring a request names (vring state's index, or the low byte of a u64 for KICK/CALL/ERR).
fn ring_of(v: Option<u64>) -> Option<usize> {
    v.map(|v| v as usize).filter(|&i| i < NRINGS)
}

fn close_fds(fds: &[RawFd]) {
    for &fd in fds {
        // SAFETY: fds received with the message and not stored anywhere.
        unsafe { libc::close(fd) };
    }
}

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
    let last = v.worker.take().map(|h| match h.join() {
        Ok(last) => last,
        Err(_) => {
            // A worker cannot panic on guest input (every index and range is checked); if one
            // does anyway, say so instead of silently rewinding the ring to 0.
            eprintln!(
                "opgpu-vhost: ring worker panicked; ring position reset to {}",
                v.base
            );
            v.base
        }
    });
    close_all(&v.retired);
    last
}

fn close_all(fds: &Mutex<Vec<RawFd>>) {
    for fd in fds.lock().unwrap().drain(..) {
        unsafe { libc::close(fd) };
    }
}

fn start_worker(i: usize, v: &mut Vring, kick: RawFd, cx: Ctx) -> Result<(), String> {
    // Each queue owns the current mapping until it stops. SET_MEM_TABLE joins
    // every worker before replacing it. No memory-table lock is held across a
    // draw, or needed by the input worker once it starts.
    let ram = cx.ram.read().unwrap().clone();
    let mut q = Queue::new(&ram, v.num, v.addr, v.base)?;
    let call = v.call.clone();
    let retired = v.retired.clone();
    let enabled = v.enabled.clone();
    let stop = Arc::new(AtomicBool::new(false));
    v.stop = stop.clone();
    let builder = std::thread::Builder::new().name(format!("opgpu-ring-{i}"));
    let worker = builder.spawn(move || {
        // Only runtime queue 0 executes submits and publishes completions.
        // Input queues and the transport's diagnostic block device stay ordinary.
        if i == 0 && matches!(&cx.dev, Device::Runtime(_)) {
            host_sched::latency_critical_thread();
        }
        let mut buf = [0u8; 64];
        let event_idx = cx.acked.load(Ordering::Acquire) & F_EVENT_IDX != 0;
        {
            // A kick pending when the ring starts: QEMU's ioeventfd start and the kick injected by
            // vhost_user_set_vring_kick both leave one (diagnostics only).
            let mut pfd = libc::pollfd {
                fd: kick,
                events: libc::POLLIN,
                revents: 0,
            };
            let pending = unsafe { libc::poll(&mut pfd, 1, 50) } > 0;
            println!("opgpu-vhost: vring {i}: kick pending at start: {pending}");
        }
        if cx.poll {
            // We watch the ring ourselves: no kicks needed.
            if event_idx {
                q.set_avail_event(q.last_avail.wrapping_add(0x8000))
            } else {
                q.set_used_flags(1)
            }
        }
        let wakeup = match &cx.dev {
            Device::Runtime(backend) if i == 0 => backend.lock().unwrap().completion_wakeup(),
            _ => None,
        };
        let mut idle = 0u32;
        // Resume backend-owned commands/jobs even when every descriptor was
        // already consumed before a stop or memory-table replacement.
        let mut initial_poll = true;
        let mut retry_at: Option<std::time::Instant> = None;
        loop {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if let Ok(mut r) = retired.try_lock() {
                for fd in r.drain(..) {
                    unsafe { libc::close(fd) };
                }
            }
            let wake_ready = wakeup
                .as_ref()
                .is_some_and(|(_, pending)| pending.load(Ordering::Acquire));
            if cx.poll {
                if !q.has_avail()
                    && !wake_ready
                    && !initial_poll
                    && !retry_at.is_some_and(|t| std::time::Instant::now() >= t)
                {
                    idle += 1;
                    if idle & 0xfff == 0 {
                        // Drain stray kicks so the pipe never fills.
                        let mut pfd = libc::pollfd {
                            fd: kick,
                            events: libc::POLLIN,
                            revents: 0,
                        };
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
                if !q.has_avail() && !initial_poll {
                    let mut fds = [
                        libc::pollfd {
                            fd: kick,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: wakeup.as_ref().map_or(-1, |(fd, _)| *fd),
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ];
                    let timeout = retry_at.map_or(200, |t| {
                        t.saturating_duration_since(std::time::Instant::now())
                            .as_micros()
                            .div_ceil(1000)
                            .min(200) as i32
                    });
                    let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
                    if r > 0 && fds[0].revents & libc::POLLIN != 0 {
                        unsafe { libc::read(kick, buf.as_mut_ptr() as *mut _, buf.len()) };
                        cx.stats.kicks.fetch_add(1, Ordering::Relaxed);
                        if !q.has_avail() {
                            cx.stats.idle_kicks.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            initial_poll = false;
            // READ vhost-user ring-state contract: a started, disabled ring
            // returns chains without device side effects. In particular input
            // polls must neither deliver a sample nor advance its FIFO ACK.
            let enabled = enabled.lock().unwrap();
            let old = q.used_idx;
            let mut n = 0u64;
            if !*enabled {
                retry_at = None;
                while let Some(next) = q.pop() {
                    match next {
                        Ok((head, _)) => {
                            q.push(head, 0);
                            n += 1;
                        }
                        Err(e) => {
                            eprintln!("opgpu-vhost: bad chain: {e}");
                            break;
                        }
                    }
                }
            } else if let Device::Runtime(backend) = &cx.dev {
                n = backend.process_queue(i, cx.acked.load(Ordering::Acquire), &ram, &mut q);
                if i == 0 {
                    retry_at = backend.lock().unwrap().poll_deadline();
                }
            } else {
                while let Some(next) = q.pop() {
                    match next {
                        Ok((head, bufs)) => {
                            let w = cx.dev.handle(&ram, &cx.dedup, &bufs);
                            q.push(head, w);
                            n += 1;
                        }
                        Err(e) => {
                            eprintln!("opgpu-vhost: bad chain: {e}");
                            break;
                        }
                    }
                }
            }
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
    });
    v.worker = Some(worker.map_err(|e| format!("ring {i} worker spawn: {e}"))?);
    Ok(())
}

/// The BAR 4 region: an unlinked regular file of `len` bytes, mapped here.
///
/// Not a POSIX shm object: QEMU makes every fd it receives on the back-end socket blocking with
/// fcntl(F_SETFL) (io/channel-socket.c, qio_channel_handle_fds), which macOS refuses for shm_open
/// fds ("Inappropriate ioctl for device"), and then drops the SHMEM_MAP request.
fn shm_create(len: usize) -> std::io::Result<(RawFd, *mut u8)> {
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let tmpl =
        std::ffi::CString::new(format!("{}/opgpu-shm-XXXXXX", dir.trim_end_matches('/'))).unwrap();
    let mut path = tmpl.into_bytes_with_nul();
    let fd = unsafe { libc::mkstemp(path.as_mut_ptr() as *mut libc::c_char) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    unsafe { libc::unlink(path.as_ptr() as *const libc::c_char) };
    if unsafe { libc::ftruncate(fd, len as libc::off_t) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let p = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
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
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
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
    let stats = Arc::new(Stats {
        requests: AtomicU64::new(0),
        kicks: AtomicU64::new(0),
        idle_kicks: AtomicU64::new(0),
        calls: AtomicU64::new(0),
    });
    let cx = Ctx {
        dev: dev.clone(),
        ram: ram.clone(),
        stats: stats.clone(),
        acked: Arc::new(AtomicU64::new(0)),
        poll: opts.poll,
        dedup: Arc::new(Mutex::new(proto::Dedup::default())),
    };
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
                if r.regions.is_empty() {
                    continue;
                }
                if let Some((gpa, s)) = scan(&r, text.as_bytes()) {
                    if reported != Some(gpa) {
                        println!(
                            "opgpu-vhost: scan: {:?} at guest-physical {gpa:#x} (found in {:.3} s)",
                            text, s
                        );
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
                    let (sb, sn) = (
                        ping::SUM_BYTES.load(Ordering::Relaxed),
                        ping::SUM_NS.load(Ordering::Relaxed),
                    );
                    println!("opgpu-vhost: {n} requests served, {} kicks, {} interrupts; summed {} MB at {:.2} GB/s",
                             stats.kicks.load(Ordering::Relaxed), stats.calls.load(Ordering::Relaxed),
                             sb >> 20, if sn > 0 { sb as f64 / sn as f64 } else { 0.0 });
                    last = n;
                }
            }
        });
    }
    let outcome = (|| {
        while let Some((req, _flags, p, fds)) = recv(&sock)? {
            // Every request below that takes fds keeps exactly the ones it uses; the rest are closed.
            if !matches!(
                req,
                SET_MEM_TABLE
                    | SET_VRING_CALL
                    | SET_VRING_KICK
                    | SET_VRING_ERR
                    | SET_BACKEND_REQ_FD
            ) {
                close_fds(&fds);
            }
            if let Err(e) = handle_request(
                req,
                &p,
                &fds,
                &sock,
                &dev,
                &cx,
                &vrings,
                &ram,
                opts,
                &mut backend_fd,
                &mut shm_mapped,
                &mut benched,
            ) {
                eprintln!("opgpu-vhost: request {req}: {e}");
                if e.kind() != std::io::ErrorKind::InvalidData {
                    return Err(e);
                }
            }
        }
        Ok(())
    })();
    // Stop workers on *every* disconnect/error before shared RAM can be unmapped.
    for v in vrings.lock().unwrap().iter_mut() {
        stop_worker(v);
        if let Some(fd) = v.kick.take() {
            unsafe {
                libc::close(fd);
            }
        }
        let fd = v.call.swap(-1, Ordering::AcqRel);
        if fd >= 0 {
            unsafe {
                libc::close(fd);
            }
        }
    }
    if let Device::Runtime(backend) = &dev {
        // A disconnected connection cannot resume. Cancel asynchronous jobs and
        // drain their RAM accesses before the transport releases its mappings.
        backend.lock().unwrap().reset();
    }
    crate::write_tracking::disconnect();
    if let Some(fd) = backend_fd {
        unsafe { libc::close(fd) };
    }
    println!("opgpu-vhost: front end disconnected; {} requests served, {} kicks ({} idle), {} interrupts",
             stats.requests.load(Ordering::Relaxed), stats.kicks.load(Ordering::Relaxed),
             stats.idle_kicks.load(Ordering::Relaxed), stats.calls.load(Ordering::Relaxed));
    outcome
}

fn bad(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_string())
}

/// One front-end request. A malformed one (short payload, ring out of range) is an InvalidData
/// error: logged, and the connection stays up.
#[allow(clippy::too_many_arguments)]
fn handle_request(
    req: u32,
    p: &[u8],
    fds: &[RawFd],
    sock: &UnixStream,
    dev: &Device,
    cx: &Ctx,
    vrings: &Mutex<Vec<Vring>>,
    ram: &Arc<RwLock<GuestRam>>,
    opts: &Opts,
    backend_fd: &mut Option<RawFd>,
    shm_mapped: &mut bool,
    benched: &mut bool,
) -> std::io::Result<()> {
    let short = || bad("short payload");
    let no_ring = || bad("ring index out of range");
    {
        match req {
            GET_FEATURES => {
                let f = match *dev {
                    Device::Blk(_) => {
                        F_VERSION_1
                            | F_PROTOCOL_FEATURES
                            | blk::F_FLUSH
                            | blk::F_SEG_MAX
                            | blk::F_SIZE_MAX
                    }
                    Device::Opgpu(_) => F_VERSION_1 | F_PROTOCOL_FEATURES | F_EVENT_IDX,
                    Device::Runtime(ref backend) => {
                        F_VERSION_1
                            | F_PROTOCOL_FEATURES
                            | F_EVENT_IDX
                            | if backend.pad.is_some() {
                                pad::FEATURE
                            } else {
                                0
                            }
                    }
                };
                reply(sock, req, &f.to_le_bytes())?
            }
            SET_FEATURES => {
                let f = u64_at(p, 0).ok_or_else(short)?;
                cx.acked.store(f, Ordering::Release);
                if f & F_PROTOCOL_FEATURES == 0 {
                    // Legacy frontends never send SET_VRING_ENABLE.
                    for v in vrings.lock().unwrap().iter() {
                        *v.enabled.lock().unwrap() = true;
                    }
                }
                println!(
                    "opgpu-vhost: features acked {f:#x} (event_idx {})",
                    f & F_EVENT_IDX != 0
                );
            }
            SET_OWNER | RESET_OWNER | SET_PROTOCOL_FEATURES | SET_CONFIG => {}
            GET_PROTOCOL_FEATURES => {
                let pf = match dev {
                    Device::Opgpu(Some(_)) => PF_CONFIG | PF_BACKEND_REQ | PF_SHMEM,
                    Device::Runtime(b) if b.pad.is_some() => PF_CONFIG | PF_MQ,
                    _ => PF_CONFIG,
                };
                reply(sock, req, &pf.to_le_bytes())?
            }
            GET_SHMEM_CONFIG => {
                // VhostUserShMemConfig: u32 nregions, u32 padding, u64 memory_sizes[256].
                let mut b = vec![0u8; 8 + 8 * MAX_SHMEM_REGIONS];
                if let Device::Opgpu(Some(shm)) = dev {
                    b[0..4].copy_from_slice(&1u32.to_le_bytes());
                    b[8..16].copy_from_slice(&(shm.len as u64).to_le_bytes());
                }
                reply(sock, req, &b)?
            }
            SET_BACKEND_REQ_FD => {
                close_fds(fds.get(1..).unwrap_or(&[]));
                if let (Some(&bfd), Device::Opgpu(Some(_))) = (fds.first(), dev) {
                    // SHMEM_MAP waits for the first ring start (SET_VRING_KICK): QEMU 11.1.2
                    // dereferences dev->vdev in vhost_user_backend_handle_shmem_map(), and that is
                    // NULL until vhost_dev_start(); an earlier request crashes QEMU (SIGSEGV).
                    if let Some(old) = backend_fd.replace(bfd) {
                        // SAFETY: the previous back-end socket, ours.
                        unsafe { libc::close(old) };
                    }
                } else {
                    close_fds(fds.get(..1).unwrap_or(&[]));
                }
            }
            GET_QUEUE_NUM => {
                let n = if matches!(dev, Device::Runtime(b) if b.pad.is_some()) {
                    2u64
                } else {
                    1
                };
                reply(sock, req, &n.to_le_bytes())?
            }
            SET_MEM_TABLE => {
                let n = (u32_at(p, 0).ok_or_else(short)? as usize).min(fds.len());
                close_fds(&fds[n..]);
                let mut r = GuestRam::default();
                for (i, &fd) in fds[..n].iter().enumerate() {
                    let o = 8 + i * 32;
                    let (Some(gpa), Some(size), Some(uaddr), Some(off)) = (
                        u64_at(p, o),
                        u64_at(p, o + 8),
                        u64_at(p, o + 16),
                        u64_at(p, o + 24),
                    ) else {
                        close_fds(&fds[i..n]);
                        return Err(short());
                    };
                    match r.add(fd, gpa, size, uaddr, off) {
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
                if let Device::Runtime(backend) = dev {
                    backend.lock().unwrap().memory_changed();
                }
                crate::write_tracking::memory_changed();
                *ram.write().unwrap() = r;
                // A table update while running (the guest's memory layout changed): restart the
                // rings that were running against the new mappings.
                let mut v = vrings.lock().unwrap();
                for i in running {
                    if let Some(kick) = v[i].kick {
                        // A ring that starts at 0 is a fresh one (the driver reset the device, SPEC
                        // v1: its seq starts at 1 again); a resumed ring keeps the window.
                        if v[i].base == 0 {
                            cx.dedup.lock().unwrap_or_else(|e| e.into_inner()).clear();
                        }
                        if let Err(e) = start_worker(i, &mut v[i], kick, cx.clone()) {
                            eprintln!("opgpu-vhost: vring {i} restart: {e}");
                        }
                    }
                }
                drop(v);
                if opts.bench && !*benched {
                    *benched = true;
                    bench(&ram.read().unwrap());
                }
            }
            SET_VRING_NUM | SET_VRING_BASE | SET_VRING_ENABLE => {
                let i = ring_of(u32_at(p, 0).map(u64::from)).ok_or_else(no_ring)?;
                let v = u32_at(p, 4).ok_or_else(short)?;
                let r = &mut vrings.lock().unwrap()[i];
                if req == SET_VRING_BASE {
                    if r.worker.is_some() {
                        stop_worker(r);
                    }
                    if let Device::Runtime(backend) = dev {
                        if i == 0 && v == 0 {
                            crate::write_tracking::disconnect();
                            backend.lock().unwrap().reset();
                        } else if i == 0 {
                            backend.lock().unwrap().stopped();
                        }
                    }
                }
                match req {
                    // Range-checked when the ring starts (Queue::new): 0 or a non-power of 2 is
                    // refused there.
                    SET_VRING_NUM => r.num = u16::try_from(v).map_err(|_| bad("queue size"))?,
                    SET_VRING_BASE => r.base = v as u16,
                    _ => *r.enabled.lock().unwrap() = v != 0,
                }
            }
            SET_VRING_ADDR => {
                let i = ring_of(u32_at(p, 0).map(u64::from)).ok_or_else(no_ring)?;
                let (Some(desc), Some(used), Some(avail)) =
                    (u64_at(p, 8), u64_at(p, 16), u64_at(p, 24))
                else {
                    return Err(short());
                };
                vrings.lock().unwrap()[i].addr = VringAddr { desc, used, avail };
            }
            SET_VRING_CALL => {
                close_fds(fds.get(1..).unwrap_or(&[]));
                let Some(i) = ring_of(u64_at(p, 0).map(|v| v & 0xff)) else {
                    close_fds(fds.get(..1).unwrap_or(&[]));
                    return Err(no_ring());
                };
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
            // SAFETY: fds we own, closed by File's drop.
            SET_VRING_ERR => fds
                .iter()
                .for_each(|f| unsafe { drop(std::fs::File::from_raw_fd(*f)) }),
            SET_VRING_KICK => {
                close_fds(fds.get(1..).unwrap_or(&[]));
                let Some(i) = ring_of(u64_at(p, 0).map(|v| v & 0xff)) else {
                    close_fds(fds.get(..1).unwrap_or(&[]));
                    return Err(no_ring());
                };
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
                    if let (Some(bfd), false) = (*backend_fd, *shm_mapped) {
                        *shm_mapped = true;
                        match shm_map(bfd, opts.shm_fd, opts.shmem_mb << 20) {
                            Ok(()) => println!(
                                "opgpu-vhost: SHMEM_MAP sent: region 0, {} MB",
                                opts.shmem_mb
                            ),
                            Err(e) => eprintln!("opgpu-vhost: SHMEM_MAP: {e}"),
                        }
                    }
                    // A ring that starts at 0 is a fresh one (the driver reset the device, SPEC
                    // v1: its seq starts at 1 again); a resumed ring keeps the window.
                    if v[i].base == 0 {
                        cx.dedup.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    }
                    if let Err(e) = start_worker(i, &mut v[i], kick, cx.clone()) {
                        eprintln!("opgpu-vhost: vring {i}: {e}");
                    } else {
                        let nfds = std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0);
                        println!(
                            "opgpu-vhost: vring {i} started (num {}, base {}); {nfds} fds open",
                            v[i].num, v[i].base
                        );
                    }
                }
            }
            GET_VRING_BASE => {
                let i = ring_of(u32_at(p, 0).map(u64::from)).ok_or_else(no_ring)?;
                let mut v = vrings.lock().unwrap();
                let last = stop_worker(&mut v[i]).unwrap_or(v[i].base);
                if let Device::Runtime(backend) = dev {
                    if i == 0 {
                        backend.lock().unwrap().stopped();
                    }
                }
                let mut b = Vec::new();
                b.extend_from_slice(&(i as u32).to_le_bytes());
                b.extend_from_slice(&(last as u32).to_le_bytes());
                reply(sock, req, &b)?;
            }
            GET_CONFIG => {
                let (Some(off), Some(size), Some(head)) = (u32_at(p, 0), u32_at(p, 4), p.get(..12))
                else {
                    return Err(short());
                };
                let (off, size) = (off as usize, size as usize);
                if size > MAX_CONFIG {
                    return Err(bad("config read too large"));
                }
                let cfg = match dev {
                    Device::Blk(b) => b.config().to_vec(),
                    _ => vec![0u8; 8],
                };
                let mut b = head.to_vec();
                let mut data = vec![0u8; size];
                for (k, d) in data.iter_mut().enumerate() {
                    *d = *cfg.get(off.saturating_add(k)).unwrap_or(&0);
                }
                b.extend_from_slice(&data);
                reply(sock, req, &b)?;
            }
            other => eprintln!("opgpu-vhost: unhandled request {other} ({} bytes)", p.len()),
        }
    }
    Ok(())
}

pub struct Opts {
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

pub fn test_main() {
    let a: Vec<String> = std::env::args().collect();
    let get = |k: &str| {
        a.iter()
            .position(|x| x == k)
            .and_then(|i| a.get(i + 1))
            .cloned()
    };
    let has = |k: &str| a.iter().any(|x| x == k);
    let opts = Opts {
        socket: get("--socket").unwrap_or_else(|| "/tmp/opgpu-vhost.sock".into()),
        disk: get("--disk"),
        bench: has("--bench"),
        scan: get("--scan"),
        opgpu: has("--opgpu"),
        poll: has("--poll"),
        connect: has("--connect"),
        shmem_mb: get("--shmem")
            .map(|v| v.parse().expect("--shmem MB"))
            .unwrap_or(0),
        shm_fd: -1,
    };
    let mut opts = opts;
    let dev = if opts.opgpu {
        if opts.shmem_mb > 0 {
            let (fd, ptr) = shm_create(opts.shmem_mb << 20).expect("shared memory object");
            opts.shm_fd = fd;
            Device::Opgpu(Some(Arc::new(ping::Shm {
                ptr,
                len: opts.shmem_mb << 20,
            })))
        } else {
            Device::Opgpu(None)
        }
    } else {
        let disk = opts.disk.clone().expect("--disk FILE (or --opgpu)");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&disk)
            .expect("open --disk");
        let sectors = file.metadata().unwrap().len() / 512;
        Device::Blk(Arc::new(blk::Blk { file, sectors }))
    };
    let mode = match &dev {
        Device::Blk(b) => format!("disk, {} sectors", b.sectors),
        Device::Opgpu(shm) => format!(
            "opgpu ping, {}{}",
            if opts.poll { "polling" } else { "kick-driven" },
            if shm.is_some() {
                format!(", shmem {} MB", opts.shmem_mb)
            } else {
                String::new()
            }
        ),
        Device::Runtime(_) => "runtime".into(),
    };
    if let Some(fd) = get("--fd") {
        let fd: RawFd = fd.parse().expect("--fd FD");
        let copy = unsafe { libc::dup(fd) };
        assert!(copy >= 0, "duplicate inherited socket");
        let socket = unsafe { UnixStream::from_raw_fd(copy) };
        if let Err(e) = serve(socket, dev, &opts) {
            eprintln!("opgpu-vhost: {e}");
        }
        return;
    }
    if opts.connect {
        // QEMU is the server (-chardev socket,server=on): connect, retrying until it listens.
        let mut tries = 0;
        let s = loop {
            match UnixStream::connect(&opts.socket) {
                Ok(s) => break s,
                Err(e) if tries < 300 => {
                    tries += 1;
                    let _ = e;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_input_worker_completes_while_draw_worker_is_blocked() {
        use std::{
            os::fd::{AsRawFd, IntoRawFd},
            sync::{atomic::fence, mpsc},
            time::Duration,
        };
        struct BlockedDraw {
            source: pad::Source,
            entered: mpsc::Sender<()>,
            release: mpsc::Receiver<()>,
        }
        impl Backend for BlockedDraw {
            fn pad_source(&self) -> Option<pad::Source> {
                Some(self.source.clone())
            }
            fn process(&mut self, _: &GuestRam, q: &mut Queue) -> u64 {
                let Some(Ok((head, _))) = q.pop() else {
                    return 0;
                };
                self.entered.send(()).unwrap();
                self.release.recv_timeout(Duration::from_secs(10)).unwrap();
                q.push(head, 0);
                1
            }
            fn reset(&mut self) {}
            fn stopped(&mut self) {}
        }
        // Exercise the real start_worker/kick/call path with and without
        // EVENT_IDX. A gate models an arbitrarily long submit, without a GPU.
        for features in [pad::FEATURE, pad::FEATURE | F_EVENT_IDX] {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let source = pad::Source::default();
            let dev = Device::Runtime(Arc::new(RuntimeDevice::new(BlockedDraw {
                source: source.clone(),
                entered: entered_tx,
                release: release_rx,
            })));
            let path =
                std::env::temp_dir().join(format!("pad-workers-{}-{features}", std::process::id()));
            let f = std::fs::OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            std::fs::remove_file(path).unwrap();
            f.set_len(0x10000).unwrap();
            let mut ram = GuestRam::default();
            ram.add(f.into_raw_fd(), 0, 0x10000, 0x100000, 0).unwrap();
            let post_desc = |at: u64, gpa: u64, len: u32, flags: u16, next: u16| {
                ram.write(
                    at,
                    &[
                        gpa.to_le_bytes().as_slice(),
                        len.to_le_bytes().as_slice(),
                        flags.to_le_bytes().as_slice(),
                        next.to_le_bytes().as_slice(),
                    ]
                    .concat(),
                )
                .unwrap();
            };
            post_desc(0x1000, 0xa000, 16, 0, 0);
            ram.write(0x2002, &1u16.to_le_bytes()).unwrap();
            post_desc(0x4000, 0x8000, pad::SIZE as u32, 1, 1);
            post_desc(0x4010, 0x9000, pad::SIZE as u32, 2, 0);
            let cx = Ctx {
                dev,
                ram: Arc::new(RwLock::new(ram.clone())),
                stats: Arc::new(Stats {
                    requests: AtomicU64::new(0),
                    kicks: AtomicU64::new(0),
                    idle_kicks: AtomicU64::new(0),
                    calls: AtomicU64::new(0),
                }),
                acked: Arc::new(AtomicU64::new(features)),
                poll: false,
                dedup: Arc::new(Mutex::new(proto::Dedup::default())),
            };
            let (draw_kick, _draw_notify) = UnixStream::pair().unwrap();
            let (pad_kick, pad_notify) = UnixStream::pair().unwrap();
            let (pad_call, mut interrupts) = UnixStream::pair().unwrap();
            interrupts
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut draw = Vring {
                num: 8,
                enabled: Arc::new(Mutex::new(true)),
                addr: VringAddr {
                    desc: 0x101000,
                    avail: 0x102000,
                    used: 0x103000,
                },
                ..Default::default()
            };
            let mut input = Vring {
                num: 8,
                enabled: Arc::new(Mutex::new(true)),
                addr: VringAddr {
                    desc: 0x104000,
                    avail: 0x105000,
                    used: 0x106000,
                },
                ..Default::default()
            };
            input.call.store(pad_call.as_raw_fd(), Ordering::Release);
            start_worker(0, &mut draw, draw_kick.as_raw_fd(), cx.clone()).unwrap();
            let (disabled_tx, disabled_rx) = mpsc::channel();
            let mut disabler = None;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
                // Start input after graphics holds the executor lock: even its
                // startup must not acquire the graphics completion-wakeup lock.
                start_worker(1, &mut input, pad_kick.as_raw_fd(), cx.clone()).unwrap();
                // A disable must serialize with the operation already executing;
                // queue 1 must keep progressing while queue 0's disable waits.
                let enabled = draw.enabled.clone();
                let (started_tx, started_rx) = mpsc::channel();
                disabler = Some(std::thread::spawn(move || {
                    started_tx.send(()).unwrap();
                    *enabled.lock().unwrap() = false;
                    disabled_tx.send(()).unwrap();
                }));
                started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
                assert!(disabled_rx.recv_timeout(Duration::from_millis(50)).is_err());
                // Workers retain their mappings, so neither queue depends on
                // this shared table lock while the draw remains in process().
                let _table_lock = cx.ram.try_write().expect("draw retained the table lock");
                source.publish(pad::State {
                    attached: true,
                    buttons: pad::BUTTONS,
                });
                source.publish(pad::State {
                    attached: true,
                    buttons: 0,
                });
                let mut ack = 0;
                for index in 0..3u16 {
                    ram.write(
                        0x8000,
                        &pad::Frame {
                            epoch: 7,
                            sample: ack,
                            state: pad::State::default(),
                        }
                        .encode(pad::POLL, u32::from(index) + 1),
                    )
                    .unwrap();
                    ram.write(0x5014, &index.to_le_bytes()).unwrap(); // used_event
                    ram.write(0x5004 + u64::from(index) * 2, &0u16.to_le_bytes())
                        .unwrap();
                    fence(Ordering::Release);
                    ram.write(0x5002, &(index + 1).to_le_bytes()).unwrap();
                    let one = 1u64.to_ne_bytes();
                    assert_eq!(
                        unsafe { libc::write(pad_notify.as_raw_fd(), one.as_ptr().cast(), 8) },
                        8
                    );
                    let mut call = [0; 8];
                    std::io::Read::read_exact(&mut interrupts, &mut call).unwrap();
                    let mut bytes = [0; pad::SIZE];
                    ram.read(0x9000, &mut bytes).unwrap();
                    let (seq, reply) = pad::Frame::decode(&bytes, pad::STATE).unwrap();
                    assert_eq!(seq, u32::from(index) + 1);
                    assert_eq!(
                        reply.state.buttons,
                        if index == 1 { pad::BUTTONS } else { 0 }
                    );
                    ack = reply.sample;
                    let mut used = [0; 2];
                    ram.read(0x6002, &mut used).unwrap();
                    assert_eq!(u16::from_le_bytes(used), index + 1);
                    ram.read(0x3002, &mut used).unwrap();
                    assert_eq!(u16::from_le_bytes(used), 0, "draw completed before input");
                }
            }));
            release_tx.send(()).unwrap();
            stop_worker(&mut draw);
            assert_eq!(stop_worker(&mut input), Some(3));
            if let Some(disabler) = disabler {
                disabler.join().unwrap();
                disabled_rx.recv_timeout(Duration::from_secs(3)).unwrap();
            }
            if let Err(error) = result {
                std::panic::resume_unwind(error);
            }
        }
    }

    #[test]
    fn input_queue_progresses_while_executor_is_locked_and_requires_negotiation() {
        use std::os::fd::IntoRawFd;
        struct Slow(pad::Source);
        impl Backend for Slow {
            fn pad_source(&self) -> Option<pad::Source> {
                Some(self.0.clone())
            }
            fn process(&mut self, _: &GuestRam, _: &mut Queue) -> u64 {
                panic!("graphics path must stay idle")
            }
            fn reset(&mut self) {}
            fn stopped(&mut self) {}
        }
        let source = pad::Source::default();
        let device = Arc::new(RuntimeDevice::new(Slow(source.clone())));
        let locked = device.lock().unwrap();
        let worker = device.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::spawn(move || {
            let path = std::env::temp_dir().join(format!("pad-independent-{}", std::process::id()));
            let f = std::fs::OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            std::fs::remove_file(path).unwrap();
            f.set_len(0x10000).unwrap();
            let mut ram = GuestRam::default();
            ram.add(f.into_raw_fd(), 0, 0x10000, 0x100000, 0).unwrap();
            let mut q = Queue::new(
                &ram,
                8,
                virtq::VringAddr {
                    desc: 0x101000,
                    avail: 0x102000,
                    used: 0x103000,
                },
                0,
            )
            .unwrap();
            let mut ack = 0;
            source.publish(pad::State {
                attached: true,
                buttons: pad::BUTTONS,
            });
            source.publish(pad::State::default());
            for index in 0..3u16 {
                let req = pad::Frame {
                    epoch: 5,
                    sample: ack,
                    state: pad::State::default(),
                }
                .encode(pad::POLL, u32::from(index) + 1);
                ram.write(0x8000, &req).unwrap();
                for (offset, gpa, len, flags, next) in
                    [(0, 0x8000u64, 40u32, 1u16, 1u16), (16, 0x9000, 40, 2, 0)]
                {
                    let b = [
                        gpa.to_le_bytes().as_slice(),
                        len.to_le_bytes().as_slice(),
                        flags.to_le_bytes().as_slice(),
                        next.to_le_bytes().as_slice(),
                    ]
                    .concat();
                    ram.write(0x1000 + offset, &b).unwrap();
                }
                ram.write(0x2004 + u64::from(index) * 2, &0u16.to_le_bytes())
                    .unwrap();
                ram.write(0x2002, &(index + 1).to_le_bytes()).unwrap();
                assert_eq!(
                    worker.process_queue(1, 0, &ram, &mut q),
                    0,
                    "old/unnegotiated guest receives no input"
                );
                assert_eq!(worker.process_queue(1, pad::FEATURE, &ram, &mut q), 1);
                let mut response = [0; pad::SIZE];
                ram.read(0x9000, &mut response).unwrap();
                let (_, reply) = pad::Frame::decode(&response, pad::STATE).unwrap();
                ack = reply.sample;
                assert_eq!(
                    reply.state.buttons,
                    if index == 1 { pad::BUTTONS } else { 0 }
                );
                assert_eq!(reply.state.attached, index == 1);
            }
            tx.send(()).unwrap();
        });
        let result = rx.recv_timeout(std::time::Duration::from_secs(3));
        drop(locked);
        join.join().unwrap();
        result.expect("input delivery blocked behind the executor lock");
    }

    #[test]
    fn short_payloads_and_bad_rings_are_none() {
        let p = [1u8, 0, 0, 0, 2, 0, 0];
        assert_eq!(u32_at(&p, 0), Some(1));
        assert_eq!(u32_at(&p, 4), None);
        assert_eq!(u64_at(&p, 0), None);
        assert_eq!(u32_at(&p, usize::MAX - 1), None);
        assert_eq!(ring_of(Some(7)), Some(7));
        assert_eq!(ring_of(Some(8)), None);
        assert_eq!(ring_of(Some(9)), None, "9 used to alias ring 1");
        assert_eq!(ring_of(None), None);
    }

    /// Send `bytes` with the read end of a pipe attached, then hang up; the write end is
    /// returned. Once the receiver closes the fd it got, no read end is left and a write fails
    /// with EPIPE (Rust ignores SIGPIPE), which tells without counting the process's fds.
    fn send_with_fd(bytes: &[u8]) -> (UnixStream, RawFd) {
        let (a, b) = UnixStream::pair().unwrap();
        let mut p = [0 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        let mut cbuf = [0u8; 64];
        let mut iov = libc::iovec {
            iov_base: bytes.as_ptr() as *mut _,
            iov_len: bytes.len(),
        };
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cbuf.as_mut_ptr() as *mut _;
        msg.msg_controllen = unsafe { libc::CMSG_SPACE(4) } as _;
        unsafe {
            let c = libc::CMSG_FIRSTHDR(&msg);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(4) as _;
            *(libc::CMSG_DATA(c) as *mut RawFd) = p[0];
            assert_eq!(libc::sendmsg(a.as_raw_fd(), &msg, 0), bytes.len() as isize);
            libc::close(p[0]);
        }
        drop(a);
        (b, p[1])
    }

    fn read_end_closed(w: RawFd) -> bool {
        let r = unsafe { libc::write(w, b"x".as_ptr() as *const _, 1) };
        let e = std::io::Error::last_os_error().raw_os_error();
        unsafe { libc::close(w) };
        r == -1 && e == Some(libc::EPIPE)
    }

    #[test]
    fn fds_of_a_broken_message_are_closed() {
        // A header shorter than 12 bytes, and a header whose payload never arrives.
        let mut whole = 1u32.to_le_bytes().to_vec();
        whole.extend_from_slice(&0u32.to_le_bytes());
        whole.extend_from_slice(&100u32.to_le_bytes());
        for bytes in [&whole[..5], &whole[..]] {
            let (b, w) = send_with_fd(bytes);
            assert!(recv(&b).is_err());
            assert!(read_end_closed(w), "the received fd was closed");
        }
    }
    #[test]
    fn both_queues_discard_disabled_requests_without_execution_or_input_ack() {
        use std::{os::fd::IntoRawFd, sync::atomic::fence, time::Duration};
        struct Peer(pad::Source, Arc<AtomicU64>);
        impl Backend for Peer {
            fn pad_source(&self) -> Option<pad::Source> {
                Some(self.0.clone())
            }
            fn process(&mut self, ram: &GuestRam, q: &mut Queue) -> u64 {
                let Some(Ok((head, _))) = q.pop() else {
                    return 0;
                };
                self.1.fetch_add(1, Ordering::Relaxed);
                ram.write(0xa000, &[0x42]).unwrap();
                q.push(head, 1);
                1
            }
            fn reset(&mut self) {}
            fn stopped(&mut self) {}
        }
        // Exercise actual request dispatch and workers in kick/poll modes,
        // including peers which cannot send explicit ring-enable messages.
        for poll in [false, true] {
            for legacy in [false, true] {
                let path = std::env::temp_dir()
                    .join(format!("pad-enable-{}-{poll}-{legacy}", std::process::id()));
                let f = std::fs::OpenOptions::new()
                    .create_new(true)
                    .read(true)
                    .write(true)
                    .open(&path)
                    .unwrap();
                std::fs::remove_file(path).unwrap();
                f.set_len(0x10000).unwrap();
                let mut memory = GuestRam::default();
                memory
                    .add(f.into_raw_fd(), 0, 0x10000, 0x100000, 0)
                    .unwrap();
                let source = pad::Source::default();
                source.publish(pad::State {
                    attached: true,
                    buttons: pad::BUTTONS,
                });
                let executions = Arc::new(AtomicU64::new(0));
                let dev = Device::Runtime(Arc::new(RuntimeDevice::new(Peer(
                    source.clone(),
                    executions.clone(),
                ))));
                let ram = Arc::new(RwLock::new(memory.clone()));
                let cx = Ctx {
                    dev: dev.clone(),
                    ram: ram.clone(),
                    stats: Arc::new(Stats {
                        requests: AtomicU64::new(0),
                        kicks: AtomicU64::new(0),
                        idle_kicks: AtomicU64::new(0),
                        calls: AtomicU64::new(0),
                    }),
                    acked: Arc::new(AtomicU64::new(0)),
                    poll,
                    dedup: Arc::new(Mutex::new(proto::Dedup::default())),
                };
                let vrings = Mutex::new((0..NRINGS).map(|_| Vring::default()).collect::<Vec<_>>());
                let opts = Opts {
                    socket: String::new(),
                    disk: None,
                    bench: false,
                    scan: None,
                    opgpu: true,
                    poll,
                    connect: false,
                    shmem_mb: 0,
                    shm_fd: -1,
                };
                let (server, _client) = UnixStream::pair().unwrap();
                let request = |kind, payload: &[u8]| {
                    handle_request(
                        kind,
                        payload,
                        &[],
                        &server,
                        &dev,
                        &cx,
                        &vrings,
                        &ram,
                        &opts,
                        &mut None,
                        &mut false,
                        &mut false,
                    )
                    .unwrap();
                };
                let features = pad::FEATURE | if legacy { 0 } else { F_PROTOCOL_FEATURES };
                request(SET_FEATURES, &features.to_le_bytes());
                let enable = |index: u32, value: u32| {
                    request(
                        SET_VRING_ENABLE,
                        &[index.to_le_bytes(), value.to_le_bytes()].concat(),
                    );
                };
                let (draw_kick, mut draw_notify) = UnixStream::pair().unwrap();
                let (input_kick, mut input_notify) = UnixStream::pair().unwrap();
                let (draw_call, mut draw_irq) = UnixStream::pair().unwrap();
                let (input_call, mut input_irq) = UnixStream::pair().unwrap();
                for irq in [&draw_irq, &input_irq] {
                    irq.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                }
                {
                    let mut rings = vrings.lock().unwrap();
                    for (i, kick, call) in
                        [(0, &draw_kick, &draw_call), (1, &input_kick, &input_call)]
                    {
                        let base = 0x1000 + i as u64 * 0x3000;
                        rings[i].num = 8;
                        rings[i].addr = VringAddr {
                            desc: 0x100000 + base,
                            avail: 0x101000 + base,
                            used: 0x102000 + base,
                        };
                        rings[i].call.store(call.as_raw_fd(), Ordering::Release);
                        let desc = |at, addr: u64, len: u32, flags: u16, next: u16| {
                            memory
                                .write(
                                    at,
                                    &[
                                        addr.to_le_bytes().as_slice(),
                                        len.to_le_bytes().as_slice(),
                                        flags.to_le_bytes().as_slice(),
                                        next.to_le_bytes().as_slice(),
                                    ]
                                    .concat(),
                                )
                                .unwrap();
                        };
                        desc(base, 0x8000, pad::SIZE as u32, 1, 1);
                        desc(
                            base + 16,
                            if i == 0 { 0xa000 } else { 0x9000 },
                            pad::SIZE as u32,
                            2,
                            0,
                        );
                        start_worker(i, &mut rings[i], kick.as_raw_fd(), cx.clone()).unwrap();
                    }
                }
                let mut indices = [0u16; 2];
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut submit = |i: usize, seq, ack| {
                        let base = 0x1000 + i as u64 * 0x3000;
                        memory
                            .write(
                                0x8000,
                                &pad::Frame {
                                    epoch: 7,
                                    sample: ack,
                                    state: pad::State::default(),
                                }
                                .encode(pad::POLL, seq),
                            )
                            .unwrap();
                        memory
                            .write(
                                base + 0x1004 + u64::from(indices[i] % 8) * 2,
                                &0u16.to_le_bytes(),
                            )
                            .unwrap();
                        fence(Ordering::Release);
                        indices[i] += 1;
                        memory
                            .write(base + 0x1002, &indices[i].to_le_bytes())
                            .unwrap();
                        let (notify, irq) = if i == 0 {
                            (&mut draw_notify, &mut draw_irq)
                        } else {
                            (&mut input_notify, &mut input_irq)
                        };
                        notify.write_all(&1u64.to_ne_bytes()).unwrap();
                        irq.read_exact(&mut [0; 8]).unwrap();
                        let mut len = [0; 4];
                        memory
                            .read(
                                base + 0x2008 + u64::from((indices[i] - 1) % 8) * 8,
                                &mut len,
                            )
                            .unwrap();
                        u32::from_le_bytes(len)
                    };
                    if !legacy {
                        assert_eq!(submit(0, 1, 0), 0);
                        assert_eq!(submit(1, 1, 0), 0);
                        assert_eq!(executions.load(Ordering::Acquire), 0);
                        enable(0, 1);
                        enable(1, 1);
                    }
                    assert_eq!(submit(0, 2, 0), 1);
                    assert_eq!(submit(1, 2, 0), pad::SIZE as u32);
                    let mut bytes = [0; pad::SIZE];
                    memory.read(0x9000, &mut bytes).unwrap();
                    let (_, neutral) = pad::Frame::decode(&bytes, pad::STATE).unwrap();
                    assert_eq!(neutral.state, pad::State::default());
                    enable(0, 0);
                    enable(1, 0);
                    memory.write(0xa000, &[0x99]).unwrap();
                    memory.write(0x9000, &[0x99; pad::SIZE]).unwrap();
                    assert_eq!(submit(0, 3, 0), 0);
                    assert_eq!(submit(1, 3, neutral.sample), 0);
                    assert_eq!(executions.load(Ordering::Acquire), 1);
                    memory.read(0x9000, &mut bytes).unwrap();
                    assert_eq!(bytes, [0x99; pad::SIZE], "disabled ring delivered input");
                    let mut marker = [0];
                    memory.read(0xa000, &mut marker).unwrap();
                    assert_eq!(marker, [0x99], "disabled ring executed graphics");
                    enable(0, 1);
                    enable(1, 1);
                    assert_eq!(submit(0, 4, 0), 1);
                    assert_eq!(executions.load(Ordering::Acquire), 2);
                    assert_eq!(submit(1, 4, 0), pad::SIZE as u32);
                    memory.read(0x9000, &mut bytes).unwrap();
                    let (_, replay) = pad::Frame::decode(&bytes, pad::STATE).unwrap();
                    assert_eq!(replay, neutral, "disabled poll acknowledged the FIFO head");
                    assert_eq!(submit(1, 5, neutral.sample), pad::SIZE as u32);
                    memory.read(0x9000, &mut bytes).unwrap();
                    assert_eq!(
                        pad::Frame::decode(&bytes, pad::STATE)
                            .unwrap()
                            .1
                            .state
                            .buttons,
                        pad::BUTTONS
                    );
                }));
                for ring in vrings.lock().unwrap().iter_mut() {
                    stop_worker(ring);
                }
                if let Err(error) = result {
                    std::panic::resume_unwind(error);
                }
            }
        }
    }

    #[test]
    fn old_peers_keep_queue_zero_and_input_advertisement_is_optional() {
        use std::os::fd::IntoRawFd;
        struct Peer(Option<pad::Source>);
        impl Backend for Peer {
            fn pad_source(&self) -> Option<pad::Source> {
                self.0.clone()
            }
            fn process(&mut self, _: &GuestRam, _: &mut Queue) -> u64 {
                17
            }
            fn reset(&mut self) {}
            fn stopped(&mut self) {}
        }
        let path = std::env::temp_dir().join(format!("pad-old-peer-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(0x10000).unwrap();
        let mut memory = GuestRam::default();
        memory
            .add(file.into_raw_fd(), 0, 0x10000, 0x100000, 0)
            .unwrap();
        for enabled in [false, true] {
            let backend = Arc::new(RuntimeDevice::new(Peer(enabled.then(pad::Source::default))));
            let dev = Device::Runtime(backend.clone());
            let ram = Arc::new(RwLock::new(memory.clone()));
            let cx = Ctx {
                dev: dev.clone(),
                ram: ram.clone(),
                stats: Arc::new(Stats {
                    requests: AtomicU64::new(0),
                    kicks: AtomicU64::new(0),
                    idle_kicks: AtomicU64::new(0),
                    calls: AtomicU64::new(0),
                }),
                acked: Arc::new(AtomicU64::new(0)),
                poll: false,
                dedup: Arc::new(Mutex::new(proto::Dedup::default())),
            };
            let vrings = Mutex::new((0..NRINGS).map(|_| Vring::default()).collect());
            let opts = Opts {
                socket: String::new(),
                disk: None,
                bench: false,
                scan: None,
                opgpu: true,
                poll: false,
                connect: false,
                shmem_mb: 0,
                shm_fd: -1,
            };
            let (server, client) = UnixStream::pair().unwrap();
            client
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut backend_fd = None;
            let mut mapped = false;
            let mut benched = false;
            for (request, expected) in [
                (
                    GET_FEATURES,
                    F_VERSION_1
                        | F_PROTOCOL_FEATURES
                        | F_EVENT_IDX
                        | if enabled { pad::FEATURE } else { 0 },
                ),
                (
                    GET_PROTOCOL_FEATURES,
                    PF_CONFIG | if enabled { PF_MQ } else { 0 },
                ),
                (GET_QUEUE_NUM, if enabled { 2 } else { 1 }),
            ] {
                handle_request(
                    request,
                    &[],
                    &[],
                    &server,
                    &dev,
                    &cx,
                    &vrings,
                    &ram,
                    &opts,
                    &mut backend_fd,
                    &mut mapped,
                    &mut benched,
                )
                .unwrap();
                let (kind, _, payload, fds) = recv(&client).unwrap().unwrap();
                assert_eq!(kind, request);
                assert!(fds.is_empty());
                assert_eq!(u64_at(&payload, 0), Some(expected));
            }
            // An old guest selects the existing transport bits, without input.
            handle_request(
                SET_FEATURES,
                &(F_VERSION_1 | F_EVENT_IDX).to_le_bytes(),
                &[],
                &server,
                &dev,
                &cx,
                &vrings,
                &ram,
                &opts,
                &mut backend_fd,
                &mut mapped,
                &mut benched,
            )
            .unwrap();
            let mut queue = Queue::new(
                &memory,
                8,
                VringAddr {
                    desc: 0x101000,
                    avail: 0x102000,
                    used: 0x103000,
                },
                0,
            )
            .unwrap();
            assert_eq!(
                backend.process_queue(0, cx.acked.load(Ordering::Acquire), &memory, &mut queue),
                17
            );
            assert_eq!(
                backend.process_queue(1, cx.acked.load(Ordering::Acquire), &memory, &mut queue),
                0
            );
            if !enabled {
                assert_eq!(
                    backend.process_queue(1, pad::FEATURE, &memory, &mut queue),
                    0
                );
            }
        }
    }
    #[test]
    fn backend_completion_and_deadline_wake_an_empty_ring_in_both_worker_modes() {
        use std::{fs::OpenOptions, os::fd::IntoRawFd, sync::mpsc, time::Duration};
        struct AsyncBackend {
            wake: UnixStream,
            pending: Arc<AtomicBool>,
            ready: mpsc::Sender<()>,
            done: mpsc::Sender<()>,
            timed: bool,
            deadline: Option<std::time::Instant>,
        }
        impl Backend for AsyncBackend {
            fn completion_wakeup(&self) -> Option<(RawFd, Arc<AtomicBool>)> {
                Some((self.wake.as_raw_fd(), self.pending.clone()))
            }
            fn process(&mut self, _: &GuestRam, _: &mut Queue) -> u64 {
                if self
                    .deadline
                    .is_some_and(|t| std::time::Instant::now() >= t)
                {
                    self.deadline = None;
                    self.done.send(()).unwrap();
                } else if self.pending.swap(false, Ordering::AcqRel) {
                    let mut byte = [0];
                    self.wake.read_exact(&mut byte).unwrap();
                    self.done.send(()).unwrap();
                } else {
                    if self.timed {
                        self.deadline = Some(std::time::Instant::now() + Duration::from_millis(5));
                    }
                    self.ready.send(()).unwrap();
                }
                0
            }
            fn poll_deadline(&self) -> Option<std::time::Instant> {
                self.deadline
            }
            fn reset(&mut self) {}
            fn stopped(&mut self) {}
        }
        for poll in [false, true] {
            for timed in [false, true] {
                let path = std::env::temp_dir()
                    .join(format!("opgpu-wake-{}-{poll}-{timed}", std::process::id()));
                let file = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .unwrap();
                std::fs::remove_file(path).unwrap();
                file.set_len(0x10000).unwrap();
                let mut ram = GuestRam::default();
                ram.add(file.into_raw_fd(), 0, 0x10000, 0x100000, 0)
                    .unwrap();
                let (wake, mut signal) = UnixStream::pair().unwrap();
                let (kick, _kick_sender) = UnixStream::pair().unwrap();
                let pending = Arc::new(AtomicBool::new(false));
                let (ready, started) = mpsc::channel();
                let (done, completed) = mpsc::channel();
                let cx = Ctx {
                    dev: Device::Runtime(Arc::new(RuntimeDevice::new(AsyncBackend {
                        wake,
                        pending: pending.clone(),
                        ready,
                        done,
                        timed,
                        deadline: None,
                    }))),
                    ram: Arc::new(RwLock::new(ram)),
                    stats: Arc::new(Stats {
                        requests: AtomicU64::new(0),
                        kicks: AtomicU64::new(0),
                        idle_kicks: AtomicU64::new(0),
                        calls: AtomicU64::new(0),
                    }),
                    acked: Arc::new(AtomicU64::new(0)),
                    poll,
                    dedup: Arc::new(Mutex::new(proto::Dedup::default())),
                };
                let mut ring = Vring {
                    num: 8,
                    enabled: Arc::new(Mutex::new(true)),
                    addr: VringAddr {
                        desc: 0x101000,
                        avail: 0x102000,
                        used: 0x103000,
                    },
                    ..Vring::default()
                };
                start_worker(0, &mut ring, kick.as_raw_fd(), cx).unwrap();
                started.recv_timeout(Duration::from_secs(2)).unwrap();
                if !timed {
                    pending.store(true, Ordering::Release);
                    signal.write_all(&[1]).unwrap();
                }
                // Below the 200 ms transport fallback poll: no guest descriptors or
                // kicks exist, so only the completion/deadline can service this work.
                let result = completed.recv_timeout(Duration::from_millis(150));
                stop_worker(&mut ring);
                result.unwrap();
            }
        }
    }
}
