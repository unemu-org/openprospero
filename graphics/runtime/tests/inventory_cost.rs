// SPDX-License-Identifier: BSD-2-Clause
//! Live census cost on the submit path (S35 ln15: discovery made compositor
//! submits p50 1.8 -> 14 ms and stalled one submit every ~6 s). After the first
//! submit, repeated draws must replay memoized records: no requirement key is
//! serialized, no program decoded, no shader compiled and no skip signature
//! built. The timing is reported and bounded loosely (debug builds).
#[path = "support/draw_fixture.rs"]
mod draw_fixture;

use opgpu_drawstate::regs::reg;
use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
use opgpu_runtime::{
    clock::HostClock, inventory::Inventory, Backing, Event, Ib, Log, PageImages, Runtime, Sink,
    Submit,
};
use std::time::{Duration, Instant};

const DRAWS: u32 = 128;
const SUBMITS: u64 = 20;
const IB_VA: u64 = 0x1_0000_8000;
const IB_OFFSET: u64 = 4096;

struct Quiet;
impl Sink for Quiet {
    fn event(&mut self, _: Event) {}
    fn log(&mut self, _: Log) {}
}

/// The fixture's context, registers and memory, then a 128-draw IB in which
/// every draw rebinds the vertex V# base (as per-draw ring allocations do).
fn setup() -> (Runtime, PageImages, Submit) {
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    draw_fixture::fixture()
        .replay(
            &mut runtime,
            &mut pages,
            &mut HostClock::default(),
            &mut Quiet,
        )
        .unwrap();
    let vertices = 0x1_0000_4000u64 + 512;
    let mut ib = Vec::new();
    for draw in 0..DRAWS {
        ib.extend([
            pkt3(opcode::SET_SH_REG, 1, false),
            reg::SPI_SHADER_USER_DATA_VS_0 - 0x2c00,
            (vertices + u64::from(draw % 64) * 16) as u32,
            pkt3(opcode::DRAW_INDEX_AUTO, 1, false),
            3,
            2,
        ]);
    }
    ib.extend([
        pkt3(opcode::EVENT_WRITE_EOP, 4, false),
        0x514,
        (IB_VA + 8192) as u32,
        ((IB_VA + 8192) >> 32) as u32 | (2 << 29) | (2 << 24),
        0x1234,
        0,
    ]);
    assert!(IB_OFFSET as usize + ib.len() * 4 <= 8192);
    pages.write(1, IB_OFFSET, &to_bytes(&ib)).unwrap();
    let submit = Submit {
        ctx: draw_fixture::CTX,
        queue: 0,
        submit_id: 2,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: IB_VA + IB_OFFSET,
            dwords: ib.len() as u32,
            kind: 0,
        }],
    };
    (runtime, pages, submit)
}

fn run(runtime: &mut Runtime, pages: &mut PageImages, submit: &Submit, n: u64) -> Duration {
    let start = Instant::now();
    for _ in 0..n {
        runtime
            .submit(submit, pages, &mut HostClock::default(), &mut Quiet)
            .unwrap();
    }
    start.elapsed()
}

#[test]
fn repeated_draws_replay_memoized_records_without_serialization_decode_or_compile() {
    let (mut runtime, mut pages, submit) = setup();
    run(&mut runtime, &mut pages, &submit, 2);
    let baseline = run(&mut runtime, &mut pages, &submit, SUBMITS);

    for discovery in [false, true] {
        let (mut runtime, mut pages, submit) = setup();
        let mut inventory = Inventory::default();
        if discovery {
            inventory.enable_discovery();
        }
        runtime.inventory = Some(inventory);
        let first = run(&mut runtime, &mut pages, &submit, 1);
        let warm = runtime.inventory.as_ref().unwrap().cost();
        assert!(warm.serialized > 0 && warm.program_decodes > 0 && warm.compiles > 0);
        if discovery {
            // Every no-draw skip has distinct user data: one signature each.
            assert_eq!(warm.signatures, u64::from(DRAWS.min(64)));
        }
        let elapsed = run(&mut runtime, &mut pages, &submit, SUBMITS);
        let inventory = runtime.inventory.as_ref().unwrap();
        let cost = inventory.cost();
        assert_eq!(
            (
                cost.serialized,
                cost.program_decodes,
                cost.compiles,
                cost.signatures
            ),
            (
                warm.serialized,
                warm.program_decodes,
                warm.compiles,
                warm.signatures
            ),
            "warm submits must replay memoized records"
        );
        assert_eq!(inventory.submits, SUBMITS + 1);
        let summary = inventory.summary();
        let decoded = |kind: &str| -> u64 {
            summary["requirements"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["requirement"]["kind"] == kind)
                .map(|r| r["counts"]["decoded"].as_u64().unwrap())
                .sum()
        };
        // Replayed occurrences are still counted: one per draw and submit.
        assert_eq!(
            decoded("shader_translation"),
            2 * u64::from(DRAWS) * (SUBMITS + 1)
        );
        assert_eq!(decoded("V#"), u64::from(DRAWS) * (SUBMITS + 1));
        if discovery {
            assert_eq!(
                summary["skipped"]["total"],
                u64::from(DRAWS) * (SUBMITS + 1)
            );
        }
        let per_draw = elapsed.saturating_sub(baseline).as_secs_f64() * 1e6
            / (SUBMITS * u64::from(DRAWS)) as f64;
        println!(
            "inventory discovery={discovery}: first submit {:.3} ms; warm submit {:.3} ms vs {:.3} ms without inventory; added {per_draw:.2} us per draw ({DRAWS} draws, {} records)",
            first.as_secs_f64() * 1e3,
            elapsed.as_secs_f64() * 1e3 / SUBMITS as f64,
            baseline.as_secs_f64() * 1e3 / SUBMITS as f64,
            summary["requirements"].as_array().unwrap().len(),
        );
        // Loose bounds: measured ~80 us (debug) and ~4 us (release) on an
        // M-series Mac; before memoization discovery cost ~400 us (release).
        let bound = if cfg!(debug_assertions) { 500.0 } else { 50.0 };
        assert!(per_draw < bound, "{per_draw} us per draw");
    }
}
