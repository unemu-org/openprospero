// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The recompiler against `gcn::interp` on every known-answer case
//! (`graphics/gcn/tests/data/interp_cases.txt`, 275 programs).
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

use opgpu_gcn_spirv::compile;
use support::state_abi::{StateAbi, OUT_REC};

/// Cases piece 8a translates and runs: straight-line scalar ALU, `exp`, `v_interp_*`.
const COVERED: usize = 69;
/// Cases both the interpreter and the recompiler refuse.
const BOTH_REFUSE: usize = 7;

#[test]
fn interp_cases_agree() {
    let vk = support::gpu();
    let (mut agree, mut agree_refused, mut agree_fault, mut validated) = (0, 0, 0, 0);
    let mut refused: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut bad = Vec::new();
    let all = support::cases();
    for c in &all {
        let Some(p) = support::program(c) else {
            refused
                .entry("program does not build")
                .or_default()
                .push(c.name.clone());
            continue;
        };
        let (w0, _) = support::setup(c);
        let (wf, r) = support::interpret(c, &p);
        let mut abi = StateAbi::default();
        let words = match compile(&p, &mut abi) {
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
        let (inp, lds) = support::inputs(&w0);
        let out = match vk.run(&words, &[&inp, &lds], OUT_REC as usize * 64) {
            Ok(o) => o,
            Err(e) => {
                bad.push(format!("{}: run: {e}", c.name));
                continue;
            }
        };
        match &r {
            Ok(o) => match support::compare(&out, &wf, o) {
                Ok(()) => agree += 1,
                Err(e) => bad.push(format!("{}: {e}", c.name)),
            },
            Err(e) => {
                let faulted = (0..64)
                    .any(|l| out[l * OUT_REC as usize + support::state_abi::FAULTS as usize] != 0);
                if faulted {
                    agree_fault += 1;
                } else {
                    bad.push(format!(
                        "{}: interpreter {e:?}, recompiled module ran",
                        c.name
                    ));
                }
            }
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
    for b in &bad {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    assert_eq!(agree + agree_fault, validated);
    assert_eq!(validated, COVERED);
    assert_eq!(agree_refused, BOTH_REFUSE);
}
