// SPDX-License-Identifier: BSD-2-Clause
// Test-only headless VM source. Uses the production endpoint and GPU session.
use opgpu_runtime::{clock::HostClock, vhost::Session};
use opgpu_vhost::pad::{Source, State, BUTTONS};
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(&args[1..3], ["vhost", "--no-draw"]);
    let source = Source::default();
    source.publish(State {
        attached: true,
        buttons: BUTTONS,
    });
    let mut backend = Session::new(HostClock::default());
    backend.pad = Some(source);
    backend.verbose = args.iter().any(|arg| arg == "--verbose");
    if let Some(i) = args.iter().position(|arg| arg == "--capture") {
        backend.capture =
            Some(opgpu_runtime::capture::Capture::new(args[i + 1].clone().into()).unwrap());
    }
    let poll = args.iter().any(|arg| arg == "--poll");
    println!("opgpu: TEST ONLY pad probe: attached, admitted button subset held");
    if args[3] == "--fd" {
        opgpu_vhost::run_backend_fd(args[4].parse().unwrap(), poll, backend).unwrap();
    } else {
        opgpu_vhost::run_backend(&args[4], poll, backend).unwrap();
    }
}
