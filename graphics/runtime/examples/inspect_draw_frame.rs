// SPDX-License-Identifier: BSD-2-Clause
//! Inspect a private dependency capture; emits facts, never instruction bytes.
use opgpu_drawstate::state::{derive, DrawKind, DrawPacket, PacketState, Stage};
use opgpu_runtime::{clock::Clock, dump::Dump, Event, Log, PageImages, Runtime, Sink};
struct Time;
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000
    }
}
struct Quiet;
impl Sink for Quiet {
    fn event(&mut self, _: Event) {}
    fn log(&mut self, _: Log) {}
}
fn main() {
    let path = std::env::args().nth(1).expect("private .opgpdump path");
    let dump = Dump::decode(&std::fs::read(path).unwrap()).unwrap();
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let summaries = dump
        .replay(&mut runtime, &mut pages, &mut Time, &mut Quiet)
        .unwrap();
    println!("summaries {summaries:?}");
    let ctx = 2;
    let s = runtime.state(ctx).unwrap();
    let d = derive(
        &s.regs,
        &PacketState {
            num_instances: s.instances,
            ..Default::default()
        },
        DrawPacket {
            kind: DrawKind::Auto,
            count: 3,
            initiator: 2,
            predicate: false,
        },
    );
    println!("state {d:#?}");
    for stage in [Stage::Vs, Stage::Ps] {
        let shader = d.shader(stage).unwrap();
        let mut b = vec![0; 256];
        runtime
            .device
            .mappings
            .read(&pages, ctx, shader.addr, &mut b)
            .unwrap();
        let w: Vec<_> = b
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| u32::from_le_bytes(*x))
            .collect();
        let p = opgpu_gcn::cfg::Program::build(&w, opgpu_gcn::cfg::Kind::Shader).unwrap();
        println!(
            "{stage:?}: extent={} instructions={} launch={:?}",
            p.extent(),
            p.insts.len(),
            d.launch(stage)
        );
        for (o, i) in p.insts {
            println!("{o}: {}", opgpu_gcn::disasm::disasm(&i));
        }
    }
}
