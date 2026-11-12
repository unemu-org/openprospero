// SPDX-License-Identifier: BSD-2-Clause
//! Opt-in: R86_GPU_IBS=/absolute/path/to/r86/gpu-ibs cargo test --test private_r86 -- --ignored
use opgpu_runtime::{clock::Clock, fixture, Event, Log, PageImages, Runtime, Sink};

struct Deterministic;
impl Clock for Deterministic {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000
    }
}
#[derive(Default)]
struct Output(Vec<Event>);
impl Sink for Output {
    fn event(&mut self, e: Event) {
        self.0.push(e);
    }
    fn log(&mut self, _: Log) {}
}

#[test]
#[ignore = "requires explicit R86_GPU_IBS private complete capture outside git"]
fn replay_complete_private_r86_first_submit() {
    let path = std::env::var_os("R86_GPU_IBS")
        .expect("set R86_GPU_IBS; missing private capture is a test failure");
    let path = std::path::Path::new(&path);
    assert!(
        path.is_absolute() && path.is_dir(),
        "R86_GPU_IBS must be an absolute capture directory"
    );
    let dump = fixture::load_r86_capture(path).unwrap();
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let mut output = Output::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Deterministic, &mut output)
        .unwrap();
    let expected: Vec<_> = fixture::LABELS
        .iter()
        .enumerate()
        .map(|(i, &va)| Event::Label {
            ctx: 1,
            va,
            value: 27001,
            width: 8,
            int_sel: if i == 5 { 2 } else { 0 },
        })
        .chain([Event::SubmitComplete {
            ctx: 1,
            submit_id: 1,
        }])
        .collect();
    assert_eq!(output.0, expected);
    assert_eq!(summaries[0].skipped_draws, 1);
    assert_eq!(summaries[0].labels, 6);
    assert_eq!(summaries[0].barriers, 2);
    for va in fixture::LABELS {
        let mut b = [0; 8];
        runtime.device.mappings.read(&pages, 1, va, &mut b).unwrap();
        assert_eq!(u64::from_le_bytes(b), 27001);
    }
}
