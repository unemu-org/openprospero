// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Cross-domain visibility using the existing authored triangle. Explicit host
//! Vulkan tests, like draws.rs; no private captures or title bytes.
#[path = "support/draw_fixture.rs"]
mod fixture;
use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
use opgpu_runtime::{
    compute_gpu::ComputeRoute,
    dump::{self, Dump, Record},
    *,
};

const CODE: u64 = 0x30000;
const DATA: u64 = 0x40000;
const IB: u64 = 0x1_00008000;
#[derive(Default)]
struct Capture {
    events: Vec<Event>,
}
impl Sink for Capture {
    fn event(&mut self, e: Event) {
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}
struct Time;
impl clock::Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        0
    }
}
fn page(d: &mut Dump, id: u32) -> &mut Vec<u8> {
    d.records
        .iter_mut()
        .find_map(|r| match r {
            Record::Page { id: i, bytes, .. } if *i == id => Some(bytes),
            _ => None,
        })
        .unwrap()
}
fn packet(w: &mut Vec<u32>, op: u8, body: &[u32]) {
    w.push(pkt3(op, (body.len() - 1) as u16, false) | 2);
    w.extend(body);
}
fn sh(w: &mut Vec<u32>, reg: u32, values: &[u32]) {
    let mut body = vec![reg - 0x2c00];
    body.extend(values);
    packet(w, op::SET_SH_REG, &body);
}
fn desc(va: u64) -> [u32; 4] {
    [va as u32, (va >> 32) as u32 | 4 << 16, 4096, 0x24fac]
}
fn with_compute(mut d: Dump, before: bool) -> Dump {
    let submit = d.records.pop().unwrap();
    assert!(matches!(submit, Record::Message(_)));
    let mut w = Vec::new();
    sh(&mut w, 0x2e07, &[64, 1, 1]);
    sh(&mut w, 0x2e0c, &[(CODE >> 8) as u32, 0]);
    sh(&mut w, 0x2e12, &[1 | 1 << 6, 16 | 1 << 7]);
    let mut users = if before {
        desc(DATA)
    } else {
        desc(fixture::TARGET)
    }
    .to_vec();
    users.extend(desc(if before { 0x1_00004200 } else { DATA }));
    sh(&mut w, 0x2e40, &users);
    if before {
        sh(&mut w, 0x2e07, &[12, 1, 1]);
        packet(&mut w, op::DISPATCH_DIRECT, &[1, 1, 1, 5]);
    } else {
        packet(&mut w, op::DISPATCH_DIRECT, &[64, 1, 1, 5]);
    }
    // v_mul_lo_u32 v3,s8,64; v_add_i32 v3,vcc,v3,v0;
    // buffer_load/store dword v1,v3,s[0:3]/s[4:7],0 idxen; end.
    let code = [
        0xd2d20003, 0x00018008, 0x4a060103, 0xe0302000, 0x80000103, 0xe0702000, 0x80010103,
        0xbf810000,
    ];
    let mut data = vec![0x5a; 16384];
    if before {
        data[..48].copy_from_slice(&page(&mut d, 0)[512..560]);
        page(&mut d, 0)[512..560].fill(0);
    }
    let insert = {
        let bytes = page(&mut d, 1);
        opgpu_pm4::Walker::new(bytes, IB)
            .find_map(|i| match i {
                opgpu_pm4::Item::Type3 {
                    va: at,
                    op: opgpu_pm4::packet::Op::DrawIndexAuto { .. },
                    ..
                } => Some(at),
                _ => None,
            })
            .unwrap() as usize
    };
    let insert = insert - IB as usize + if before { 0 } else { 12 };
    // The original last six dwords are its EOP; all remaining page bytes are padding.
    let old_len = {
        let bytes = page(&mut d, 1);
        let offset = opgpu_pm4::Walker::new(bytes, IB)
            .find_map(|i| match i {
                opgpu_pm4::Item::Type3 {
                    va: at,
                    op: opgpu_pm4::packet::Op::EndOfPipe(_),
                    ..
                } => Some(at),
                _ => None,
            })
            .unwrap();
        (offset - IB) as usize + 24
    };
    let bytes = page(&mut d, 1);
    let mut commands = bytes[..insert].to_vec();
    commands.extend(to_bytes(&w));
    commands.extend_from_slice(&bytes[insert..old_len]);
    bytes[..commands.len()].copy_from_slice(&commands);
    for (id, va, bytes) in [(3, DATA, data), (4, CODE, to_bytes(&code))] {
        d.records.push(Record::Message(dump::map_message(
            fixture::CTX,
            &Map {
                va,
                size: bytes.len() as u64,
                attr: GPU_READ | GPU_WRITE,
                backing: id,
                backing_offset: 0,
            },
            2,
        )));
        d.records.push(Record::Page {
            id,
            offset: 0,
            bytes,
        });
    }
    d.records.push(Record::Message(dump::submit_message(
        &Submit {
            ctx: fixture::CTX,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: IB,
                dwords: commands.len() as u32 / 4,
                kind: 0,
            }],
        },
        3,
    )));
    d
}
fn run(
    d: &Dump,
    mode: draw::GpuMode,
    route: ComputeRoute,
) -> (Runtime, PageImages, Capture, Result<Vec<Summary>, Fault>) {
    let mut r = Runtime::default();
    let mut engine = draw::DrawEngine::default().with_compute_route(route);
    engine.mode = mode;
    r.lane.draws = Some(engine);
    let mut p = PageImages::default();
    let mut c = Capture::default();
    let result = d.replay(&mut r, &mut p, &mut Time, &mut c);
    (r, p, c, result)
}
const MODES: [(draw::GpuMode, ComputeRoute); 4] = [
    (draw::GpuMode::Faithful, ComputeRoute::Interpreter),
    (draw::GpuMode::Resident, ComputeRoute::Interpreter),
    (draw::GpuMode::Faithful, ComputeRoute::Compare),
    (draw::GpuMode::Resident, ComputeRoute::Compare),
];
fn bytes(r: &Runtime, p: &PageImages, va: u64, n: usize) -> Vec<u8> {
    let mut out = vec![0; n];
    r.device
        .mappings
        .read(p, fixture::CTX, va, &mut out)
        .unwrap();
    out
}

#[test]
#[ignore = "requires host Vulkan; draw writes must be published before compute reads"]
fn draw_then_compute_materializes_targets_in_both_modes() {
    // ComputeRoute::Compare also runs the dispatch on the GPU route and requires
    // identical bytes, so draw results must reach the GPU compute mirror too.
    for (mode, route) in MODES {
        let (r, p, c, result) = run(&with_compute(fixture::fixture(), false), mode, route);
        let sum = result.unwrap()[0];
        assert_eq!((sum.executed_draws, sum.executed_dispatches), (1, 1));
        let target = bytes(&r, &p, fixture::TARGET, 16384);
        assert_ne!(target, vec![17; 16384]);
        assert_eq!(bytes(&r, &p, DATA, 16384), target);
        assert!(matches!(
            c.events.last(),
            Some(Event::SubmitComplete { .. })
        ));
    }
}

#[test]
#[ignore = "requires host Vulkan; compute fills the vertex buffer used by the following draw"]
fn compute_then_draw_matches_the_authored_reference_in_both_modes() {
    for (mode, route) in MODES {
        let (reference, rp, _, result) = run(&fixture::fixture(), mode, route);
        result.unwrap();
        let expected = bytes(&reference, &rp, fixture::TARGET, 16384);
        let (r, p, _, result) = run(&with_compute(fixture::fixture(), true), mode, route);
        let sum = result.unwrap()[0];
        assert_eq!((sum.executed_draws, sum.executed_dispatches), (1, 1));
        assert_eq!(bytes(&r, &p, fixture::TARGET, 16384), expected);
    }
}

#[test]
fn authored_draw_compute_streams_validate_in_synchronization_only_mode() {
    for before in [false, true] {
        let mut r = Runtime::default();
        let mut p = PageImages::default();
        let mut c = Capture::default();
        let sum = with_compute(fixture::fixture(), before)
            .replay(&mut r, &mut p, &mut Time, &mut c)
            .unwrap()[0];
        assert_eq!((sum.skipped_draws, sum.skipped_dispatches), (1, 1));
        assert_eq!(sum.executed_dispatches, 0);
        assert!(matches!(
            c.events.last(),
            Some(Event::SubmitComplete { .. })
        ));
    }
}
