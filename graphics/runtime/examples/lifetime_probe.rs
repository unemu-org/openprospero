// Focused VM fixture only: allow a guest thread to release WAIT_REG_MEM after
// exercising mmap/revoke. Production opgpu keeps its normal bounded poll budget.
use opgpu_runtime::{clock::HostClock, vhost::Session};
use opgpu_vhost::{mem::GuestRam, virtq::Queue, Backend};
struct Probe(Session);
impl Backend for Probe {
    fn process(&mut self, ram: &GuestRam, queue: &mut Queue) -> u64 {
        self.0.runtime.limits.wait_polls = 100_000_000;
        self.0.process(ram, queue)
    }
    // Preserve C5's wakeup and memory-retirement hooks through this test-only
    // WAIT-budget wrapper; a paced flip must progress without another kick.
    fn completion_wakeup(
        &self,
    ) -> Option<(
        std::os::fd::RawFd,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    )> {
        self.0.completion_wakeup()
    }
    fn memory_changed(&mut self) {
        self.0.memory_changed();
    }
    fn reset(&mut self) {
        self.0.reset();
    }
    fn stopped(&mut self) {
        self.0.stopped();
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(&args[1..3], ["vhost", "--no-draw"]);
    let mut backend = Session::new(HostClock::default());
    backend.verbose = args.iter().any(|arg| arg == "--verbose");
    backend.runtime.limits.wait_polls = 100_000_000;
    let poll = args.iter().any(|arg| arg == "--poll");
    if let Some(index) = args.iter().position(|arg| arg == "--capture") {
        backend.capture =
            Some(opgpu_runtime::capture::Capture::new(args[index + 1].clone().into()).unwrap());
    }
    println!("opgpu: TEST ONLY lifetime probe wait_polls=100000000");
    if args[3] == "--fd" {
        opgpu_vhost::run_backend_fd(args[4].parse().unwrap(), poll, Probe(backend)).unwrap();
    } else {
        opgpu_vhost::run_backend(&args[4], poll, Probe(backend)).unwrap();
    }
}
