// SPDX-License-Identifier: BSD-2-Clause
//! Deadline pacing and semantic display completion, outside the execution worker.
//! The mutex covers only job ownership and short publication/handoff operations;
//! Condvar waits release it. Stop/revoke drains that critical section.
use crate::{
    display::{LabelStats, PreparedFlip},
    scanout::Observation,
    vhost::RamBacking,
    Event, Mappings,
};
use opgpu_vhost::mem::GuestRam;
use opgpu_vulkan::trace::{Request, Scope};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub(crate) const MAX_DISPLAY_JOBS: usize = 64;
pub(crate) struct Job {
    pub prepared: PreparedFlip,
    pub request: Option<Request>,
    pub maps: Mappings,
    pub observation: Option<Observation>,
    pub allowed: bool,
    pub due: Instant,
    pub wait_started: Instant,
    ram: Option<GuestRam>,
}
impl Job {
    pub fn new(
        prepared: PreparedFlip,
        request: Option<Request>,
        maps: Mappings,
        observation: Option<Observation>,
        allowed: bool,
        now_ns: u128,
        now: Instant,
    ) -> Self {
        // A validated next-tick deadline is at most one tick ahead. No borrowed
        // clock or connection-relative epoch is moved to the scheduler.
        let delay = prepared.deadline.unwrap_or(now_ns).saturating_sub(now_ns);
        Self {
            prepared,
            request,
            maps,
            observation,
            allowed,
            due: now + Duration::from_nanos(u64::try_from(delay).expect("next display tick")),
            wait_started: now,
            ram: None,
        }
    }
}
pub(crate) struct Completion {
    pub prepared: PreparedFlip,
    pub request: Option<Request>,
    pub stats: LabelStats,
    pub event: Event,
    pub wait_us: u128,
}
#[derive(Default)]
struct State {
    jobs: BTreeMap<u32, Job>,
    completed: VecDeque<Completion>,
    paused: bool,
    shutdown: bool,
    #[cfg(test)]
    held: bool,
    #[cfg(test)]
    clock: Option<(Instant, Arc<std::sync::atomic::AtomicU64>)>,
    #[cfg(test)]
    sync_requested: u64,
    #[cfg(test)]
    sync_observed: u64,
}
impl State {
    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some((base, offset)) = &self.clock {
            return *base + Duration::from_nanos(offset.load(Ordering::Acquire));
        }
        Instant::now()
    }
    fn before_wait(&mut self, changed: &Condvar) {
        #[cfg(test)]
        {
            self.sync_observed = self.sync_requested;
            changed.notify_all();
        }
        #[cfg(not(test))]
        let _ = changed;
    }
}
/// Holds the presentation gate across policy mutation and invalidation.
pub(crate) struct PolicyGate<'a>(MutexGuard<'a, State>);
impl PolicyGate<'_> {
    pub fn policy(&mut self, allowed: impl Fn(u32, u32) -> bool) {
        for job in self.0.jobs.values_mut() {
            job.allowed = allowed(job.prepared.ctx, job.prepared.flip.videoout);
        }
    }
}
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct TestClock {
    base: Instant,
    offset: Arc<std::sync::atomic::AtomicU64>,
    shared: Arc<(Mutex<State>, Condvar)>,
}
#[cfg(test)]
impl TestClock {
    pub fn elapsed(&self) -> Duration {
        Duration::from_nanos(self.offset.load(Ordering::Acquire))
    }
    pub fn advance_to(&self, elapsed: Duration) {
        let ns = u64::try_from(elapsed.as_nanos()).unwrap();
        assert!(ns >= self.offset.fetch_max(ns, Ordering::AcqRel));
        self.shared.1.notify_all();
    }
    pub fn now(&self) -> Instant {
        self.base + self.elapsed()
    }
    pub fn gate_locked(&self) -> bool {
        matches!(
            self.shared.0.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
    }
}
pub(crate) struct Scheduler {
    state: Arc<(Mutex<State>, Condvar)>,
    read: UnixStream,
    write: UnixStream,
    worker: Option<JoinHandle<()>>,
    pending: Arc<AtomicBool>,
}
impl Scheduler {
    pub fn new() -> Self {
        let (read, write) = UnixStream::pair().expect("display wakeup socket");
        read.set_nonblocking(true)
            .expect("display wakeup nonblocking");
        write
            .set_nonblocking(true)
            .expect("display wakeup nonblocking");
        Self {
            state: Arc::new((Mutex::new(State::default()), Condvar::new())),
            read,
            write,
            worker: None,
            pending: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn now(&self) -> Instant {
        self.state.0.lock().unwrap().now()
    }
    pub fn wakeup(&self) -> (RawFd, Arc<AtomicBool>) {
        (self.read.as_raw_fd(), self.pending.clone())
    }
    pub fn resume(&mut self, ram: &GuestRam) {
        let mut state = self.state.0.lock().unwrap();
        if state.paused {
            for job in state.jobs.values_mut() {
                job.ram = Some(ram.clone());
            }
            state.paused = false;
            self.state.1.notify_one();
        }
    }
    pub fn enqueue(&mut self, mut job: Job, ram: &GuestRam) {
        if self.worker.is_none() {
            let state = self.state.clone();
            let pending = self.pending.clone();
            let mut wake = self.write.try_clone().expect("display wakeup clone");
            self.worker = Some(
                std::thread::Builder::new()
                    .name("opgpu-display".into())
                    .spawn(move || run(state, pending, &mut wake))
                    .expect("display scheduler thread"),
            );
        }
        let mut state = self.state.0.lock().unwrap();
        assert!(state.jobs.len() + state.completed.len() < MAX_DISPLAY_JOBS);
        job.ram = Some(ram.clone());
        assert!(state.jobs.insert(job.prepared.ctx, job).is_none());
        self.state.1.notify_one();
    }
    pub fn completions(&mut self) -> Vec<Completion> {
        let mut bytes = [0; 128];
        while self.read.read(&mut bytes).is_ok_and(|n| n != 0) {}
        let mut state = self.state.0.lock().unwrap();
        self.pending.store(false, Ordering::Release);
        state.completed.drain(..).collect()
    }
    /// Pause before memory retirement. No scalar store or scanout dispatch can
    /// race this return; queued jobs release all old RAM ownership immediately.
    pub fn pause(&mut self) {
        let mut state = self.state.0.lock().unwrap();
        state.paused = true;
        for job in state.jobs.values_mut() {
            job.ram = None;
        }
        self.state.1.notify_one();
    }
    pub fn reset(&mut self) {
        self.pause();
        let mut state = self.state.0.lock().unwrap();
        state.jobs.clear();
        state.completed.clear();
    }
    pub fn policy_gate(&self) -> PolicyGate<'_> {
        PolicyGate(self.state.0.lock().unwrap())
    }
    #[cfg(test)]
    pub fn manual_clock(&mut self) -> TestClock {
        let mut state = self.state.0.lock().unwrap();
        assert!(self.worker.is_none());
        let base = Instant::now();
        let offset = Arc::new(std::sync::atomic::AtomicU64::new(0));
        state.clock = Some((base, offset.clone()));
        TestClock {
            base,
            offset,
            shared: self.state.clone(),
        }
    }
    /// Wait until the worker has processed every job due at the current time.
    #[cfg(test)]
    pub fn settle(&self) {
        assert!(self.worker.is_some());
        let mut state = self.state.0.lock().unwrap();
        state.sync_requested += 1;
        let requested = state.sync_requested;
        self.state.1.notify_all();
        while state.sync_observed < requested {
            let (next, timeout) = self
                .state
                .1
                .wait_timeout(state, Duration::from_secs(2))
                .unwrap();
            state = next;
            assert!(!timeout.timed_out(), "display worker did not settle");
        }
    }
    #[cfg(test)]
    pub fn deadlines(&self) -> Vec<(u32, u32, Instant)> {
        self.state
            .0
            .lock()
            .unwrap()
            .jobs
            .values()
            .map(|job| (job.prepared.ctx, job.prepared.flip.videoout, job.due))
            .collect()
    }
    #[cfg(test)]
    pub fn hold(&mut self, held: bool) {
        self.state.0.lock().unwrap().held = held;
        self.state.1.notify_one();
    }
}
impl Drop for Scheduler {
    fn drop(&mut self) {
        {
            let mut state = self.state.0.lock().unwrap();
            state.shutdown = true;
            self.state.1.notify_one();
        }
        if let Some(worker) = self.worker.take() {
            worker.join().expect("display scheduler panic");
        }
    }
}
fn run(shared: Arc<(Mutex<State>, Condvar)>, pending: Arc<AtomicBool>, wake: &mut UnixStream) {
    opgpu_vhost::host_sched::latency_critical_thread();
    let (mutex, changed) = &*shared;
    let mut state = mutex.lock().unwrap();
    loop {
        if state.shutdown {
            return;
        }
        let paused = state.paused;
        #[cfg(test)]
        let paused = paused || state.held;
        let next = state
            .jobs
            .iter()
            .min_by_key(|(_, j)| j.due)
            .map(|(&ctx, j)| (ctx, j.due));
        if paused || next.is_none() {
            state.before_wait(changed);
            state = changed.wait(state).unwrap();
            continue;
        }
        let (ctx, due) = next.unwrap();
        let remaining = due.saturating_duration_since(state.now());
        if !remaining.is_zero() {
            state.before_wait(changed);
            #[cfg(test)]
            if state.clock.is_some() {
                state = changed.wait(state).unwrap();
                continue;
            }
            state = changed.wait_timeout(state, remaining).unwrap().0;
            continue;
        }
        let job = state.jobs.remove(&ctx).unwrap();
        let _scope = job.request.clone().map(Scope::enter);
        let wait_us = state
            .now()
            .saturating_duration_since(job.wait_started)
            .as_micros();
        opgpu_vulkan::trace::fields("display_wait", || format!("display_wait_us={wait_us}"));
        let ram = job.ram.as_ref().expect("resumed display RAM");
        let (stats, event) = job.prepared.complete(&job.maps, &mut RamBacking(ram));
        if let Some(observation) = job.observation {
            observation.present(ram, job.allowed);
        }
        state.completed.push_back(Completion {
            prepared: job.prepared,
            request: job.request,
            stats,
            event,
            wait_us,
        });
        pending.store(true, Ordering::Release);
        // Nonblocking notification: an already full socket is already readable.
        let _ = wake.write_all(&[1]);
    }
}
