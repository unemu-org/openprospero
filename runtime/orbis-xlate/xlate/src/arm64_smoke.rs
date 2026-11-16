// SPDX-License-Identifier: BSD-2-Clause
//! Standalone native engine smoke entry, separate from translated execution.
// Shared XI functions are intentionally unused by the plain-FreeBSD smoke entry.
#![allow(dead_code)]
#[path = "c1_config.rs"]
mod c1_config;
#[path = "c1_embed.rs"]
mod c1_embed;
#[path = "c1_metrics.rs"]
mod c1_metrics;
#[path = "cpu.rs"]
mod cpu;
mod coherence;
#[path = "fetch.rs"]
mod fetch;
mod lifecycle;
mod m3_compile;
mod memory_report;
#[path = "m3_witness.rs"]
mod m3_witness;
#[path = "run.rs"]
mod run;
#[path = "smoke.rs"]
mod smoke;
#[path = "sys.rs"]
mod sys;
mod worker;

// FreeBSD crt1 calls this directly, matching the amd64 entry's smoke path.
#[no_mangle]
#[cfg(not(test))]
pub extern "C" fn main() -> i32 {
    smoke::main()
}
