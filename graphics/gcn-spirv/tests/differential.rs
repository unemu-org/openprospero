// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The recompiler against `gcn::interp` on every known-answer case
//! (`graphics/gcn/tests/data/interp_cases.txt`, 296 programs).
//!
//! For each case the interpreter runs the wave; the recompiled module runs as one
//! 64-invocation compute workgroup on the local Vulkan driver (MoltenVK on macOS) through
//! the test ABI, starting from the same state. The whole final state is compared: all
//! SGPRs, all 256 VGPRs of every lane, EXEC, VCC, SCC, M0, MODE, every export and message.
//! Every module the recompiler produces must pass `spirv-val --target-env vulkan1.1`.
//!
//! A case the recompiler refuses must be refused with a named error; a case the
//! interpreter refuses must be refused by the recompiler too, or fault at run time.
//!
//! Needs a Vulkan driver and `spirv-val` (SPIRV-Tools); fails, naming what is missing,
//! without them.

mod support;

use std::collections::BTreeMap;

use opgpu_gcn_spirv::compile_with;
use support::state_abi::StateAbi;

/// Cases pieces 8a to 8d translate and run: scalar and vector ALU, `exp`, `v_interp_*`,
/// control flow, scalar memory and buffers (8d: memory is compared byte by byte).
const COVERED: usize = 247;
/// Cases both the interpreter and the recompiler refuse (S35 batch 8a: four named DS
/// alignment/equal-offset errors and an unimplemented 64-bit DS atomic).
const BOTH_REFUSE: usize = 10;
/// Cases only the recompiler refuses, by reason: later pieces, and the named errors of
/// chapter 09 and of the design note (section 5).
const REFUSED: &[(&str, usize)] = &[
    ("LDS (port 8f)", 29),
    ("LDS direct reads (port 8f)", 1),
    ("MODE.IEEE = 1 (chapter 09: a named error)", 2),
    (
        "a cross-lane operation (needs the whole wave; design note W1)",
        4,
    ),
    ("buffer atomics (not in port 8d, rule R-M4)", 2),
    ("s_memtime (the host ABI has no clock)", 1),
];

#[test]
fn interp_cases_agree() {
    let vk = support::gpu();
    let (mut agree, mut agree_refused, mut agree_fault, mut validated) = (0, 0, 0, 0);
    let mut refused: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut bad = Vec::new();
    let mut boundary: Vec<String> = Vec::new();
    let all = support::cases();
    for c in &all {
        let Some(p) = support::program(c) else {
            refused
                .entry("program does not build")
                .or_default()
                .push(c.name.clone());
            continue;
        };
        let (w0, mem0) = support::setup(c);
        let mut mem = mem0.clone();
        let (wf, r) = support::run_interp_mem(
            w0.clone(),
            &mut mem,
            &p,
            &BTreeMap::new(),
            support::STEP_LIMIT,
        );
        let mut abi = StateAbi::for_wave(&w0);
        let words = match compile_with(&p, &mut abi, &support::options()) {
            Ok(w) => w,
            Err(e) => {
                if let Err(ie) = &r {
                    eprintln!("  refused by both: {}: {e} / {ie:?}", c.name);
                    agree_refused += 1;
                } else {
                    refused.entry(e.reason()).or_default().push(c.name.clone());
                }
                continue;
            }
        };
        if let Err(e) = support::spirv_val(&c.name, &words) {
            bad.push(format!("{}: spirv-val: {e}", c.name));
            continue;
        }
        validated += 1;
        let run = match support::run_mem(&vk, &words, &w0, &mem0) {
            Ok(o) => o,
            Err(e) => {
                bad.push(format!("{}: run: {e}", c.name));
                continue;
            }
        };
        if run.boundary {
            boundary.push(c.name.clone());
            continue;
        }
        let out = run.out;
        match &r {
            Ok(o) => match support::compare(&out, &abi.spread, &wf, o, support::nan_mode())
                .and_then(|()| support::compare_memory(&run.mem, &mem))
            {
                Ok(()) => agree += 1,
                Err(e) => bad.push(format!("{}: {e}", c.name)),
            },
            Err(e) => match support::check_faults(&out, &p, &w0, &mem0) {
                Ok(_) => agree_fault += 1,
                Err(f) => bad.push(format!("{}: interpreter {e:?}: {f}", c.name)),
            },
        }
    }
    eprintln!(
        "{} cases on {}: {agree} agree, {agree_refused} refused by both, {agree_fault} \
         interpreter error = runtime fault; {validated} modules pass spirv-val",
        all.len(),
        vk.name
    );
    for (why, names) in &refused {
        eprintln!("  refused ({}): {why}", names.len());
    }
    for b in &boundary {
        eprintln!("  MODEL BOUNDARY (two lanes wrote one byte, R-M5) {b}");
    }
    for b in &bad {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    assert!(boundary.is_empty(), "{boundary:?}");
    assert_eq!(agree + agree_fault, validated);
    assert_eq!(validated, COVERED);
    assert_eq!(agree_refused, BOTH_REFUSE);
    let got: Vec<(&str, usize)> = refused.iter().map(|(k, v)| (*k, v.len())).collect();
    assert_eq!(got, REFUSED);
}
