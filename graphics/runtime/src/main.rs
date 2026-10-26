// SPDX-License-Identifier: BSD-2-Clause
use opgpu_runtime::{
    clock::{HostClock, POLICY},
    dump::Dump,
    fixture, Event, Log, PageImages, Runtime, Sink,
};

#[derive(Default)]
struct Output {
    seq: u32,
}
impl Sink for Output {
    fn event(&mut self, event: Event) {
        self.seq = self.seq.wrapping_add(1);
        match event {
            Event::Label{ctx,va,value,width,int_sel}=>println!("LABEL seq={} ctx={ctx} va={va:#x} width={width} value={value:#x} int_sel={int_sel}",self.seq),
            Event::SubmitComplete{ctx,submit_id}=>println!("SUBMIT_COMPLETE seq={} ctx={ctx} submit_id={submit_id}",self.seq),
            Event::FlipDone{ctx,videoout,buffer_index,flip_arg}=>println!("FLIP_DONE seq={} ctx={ctx} videoout={videoout} index={buffer_index} arg={flip_arg:#x}",self.seq),
            Event::Error{ctx,submit_id,fault}=>println!("ERROR seq={} ctx={ctx} submit_id={submit_id} code={} {fault}",self.seq,fault.code()),
        }
    }
    fn log(&mut self, l: Log) {
        let name = l
            .opcode
            .and_then(opgpu_pm4::opcode::name)
            .unwrap_or("padding/state");
        println!("{} ctx={} submit_id={} ib={} kind={} depth={} packet_va={:#x} opcode={} selectors={:?}",
            l.action,l.ctx,l.submit_id,l.ib_index,l.kind,l.depth,l.packet_va,name,l.selectors);
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "vhost") {
        let verbose = if let Some(index) = args.iter().position(|arg| arg == "--verbose") {
            args.remove(index);
            true
        } else {
            false
        };
        let capture = if let Some(index) = args.iter().position(|arg| arg == "--capture") {
            if index < 4 || index + 2 != args.len() {
                return Err("--capture DIR must be the last vhost option".into());
            }
            let directory = args[index + 1].clone();
            args.truncate(index);
            Some(opgpu_runtime::capture::Capture::new(directory.into())?)
        } else {
            None
        };
        if args.get(1).map(String::as_str) != Some("--no-draw")
            || !matches!(args.get(2).map(String::as_str), Some("--socket" | "--fd"))
            || !(args.len() == 4 || (args.len() == 5 && args[4] == "--poll"))
        {
            return Err(
                "usage: opgpu vhost --no-draw (--socket PATH | --fd FD) [--poll] [--verbose] [--capture DIR]"
                    .into(),
            );
        }
        println!(
            "opgpu protocol=1 mode=no-draw transport=vhost; {POLICY}; event bound={}",
            opgpu_runtime::vhost::MAX_EVENTS
        );
        println!("{}", opgpu_runtime::display::POLICY);
        let mut backend = opgpu_runtime::vhost::Session::new(HostClock::default());
        backend.capture = capture;
        backend.verbose = verbose;
        if args[2] == "--fd" {
            opgpu_vhost::run_backend_fd(args[3].parse()?, args.len() == 5, backend)?
        } else {
            opgpu_vhost::run_backend(&args[3], args.len() == 5, backend)?
        };
        return Ok(());
    }
    if !(args.len() == 2 || args.len() == 3) || args[0] != "replay" || args[1] != "--no-draw" {
        return Err("usage: opgpu replay --no-draw [synthetic-r86 | fixture.opgpdump]".into());
    }
    let mut clock = HostClock::default();
    let name = args.get(2).map(String::as_str).unwrap_or("synthetic-r86");
    let dump = if name == "synthetic-r86" {
        fixture::synthetic()
    } else {
        Dump::decode(&std::fs::read(name)?)?
    };
    println!("opgpu protocol=1 mode=no-draw transport=offline-replay fixture={name}");
    println!("{POLICY}; original_queue=3 protocol_queue=0; EOP route=-14/0x41 (future adapter)");
    let mut runtime = Runtime::default();
    let result = dump.replay(
        &mut runtime,
        &mut PageImages::default(),
        &mut clock,
        &mut Output::default(),
    );
    if result.is_err() {
        println!("summary {:?}", runtime.last_summary);
    }
    let summaries = result?;
    for summary in summaries {
        println!("summary {summary:?}");
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("opgpu: {e}");
        std::process::exit(1);
    }
}
