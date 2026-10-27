// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The GNM fetch-shader call (`s_swappc_b64`) and return (`s_setpc_b64`), inlined (port 8c),
//! against `gcn::interp` with the same subroutines: a call that returns, a return to
//! the wrong address (the interpreter's BadReturn), a call to an address with no
//! subroutine (NoSubroutine), and a subroutine with a selection and its return inside
//! an arm. The programs are those of `graphics/gcn/tests/interp_api.rs` (llvm-mc, gfx701).

mod support;

use std::collections::BTreeMap;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Wave, LANES};
use opgpu_gcn_spirv::compile_full;
use support::state_abi::{StateAbi, OUT_REC};
use support::Regions;

/// `s_mov_b32 s0, 0x2000; s_mov_b32 s1, 0; s_swappc_b64 s[2:3], s[0:1];
/// v_mov_b32_e32 v1, v4; s_endpgm`
const CALLER: &[u32] = &[
    0xbe8003ff, 0x2000, 0xbe810380, 0xbe822100, 0x7e020304, 0xbf810000,
];
/// `v_mov_b32_e32 v4, 7; s_setpc_b64 s[2:3]`
const CALLEE: &[u32] = &[0x7e080287, 0xbe802002];
/// `v_mov_b32_e32 v4, 7; s_setpc_b64 s[0:1]` (returns through its own address)
const CALLEE_BAD: &[u32] = &[0x7e080287, 0xbe802000];
/// `s_cmp_eq_u32 s5, 0; s_cbranch_scc1 +2; v_mov_b32 v4, 7; s_setpc_b64 s[2:3];
/// v_mov_b32 v4, 9; s_setpc_b64 s[2:3]`: a return in each arm.
const CALLEE_IF: &[u32] = &[
    0xbf068005, 0xbf850002, 0x7e080287, 0xbe802002, 0x7e080289, 0xbe802002,
];

/// `s_getpc_b64 s[6:7]; s_setpc_b64 s[2:3]`: the PC inside the subroutine.
const CALLEE_PC: &[u32] = &[0xbe861f00, 0xbe802002];

fn run(callee: Option<&[u32]>, s5: u32) -> Result<(), String> {
    let vk = support::gpu();
    let p = Program::build(CALLER, Kind::Shader).unwrap();
    let mut subs = BTreeMap::new();
    if let Some(c) = callee {
        subs.insert(0x2000, Program::build(c, Kind::Subroutine).unwrap());
    }
    let mut w = Wave {
        exec: 0xffff_0000_ffff_00ff,
        ..Wave::default()
    };
    w.sgpr[5] = s5;
    let (wf, r) = support::run_interp_subs(w.clone(), Regions::default(), &p, &subs);
    let mut abi = StateAbi::for_wave(&w);
    let words =
        compile_full(&p, &subs, &mut abi, &support::options()).map_err(|e| e.to_string())?;
    support::spirv_val("call", &words)?;
    let (inp, lds) = support::inputs(&w);
    let out = vk.run(&words, &[&inp, &lds], OUT_REC as usize * LANES)?;
    match r {
        Ok(o) => support::compare(&out, &abi.spread, &wf, &o, support::nan_mode()),
        Err(e) => {
            // The interpreter's error is a fault of every invocation.
            let bad = Wave::default();
            let _ = bad;
            support::check_faults_subs(&out, &p, &w, &subs)
                .map(|_| ())
                .map_err(|f| format!("{e:?}: {f}"))
        }
    }
}

#[test]
fn straight_line_calls_validate_without_synthetic_loop_and_keep_return_checks() {
    use opgpu_gcn_spirv::rspirv::{dr::load_words, spirv::Op};
    let p = Program::build(CALLER, Kind::Shader).unwrap();
    for callee in [CALLEE, CALLEE_BAD, CALLEE_PC, CALLEE_IF] {
        let subs = BTreeMap::from([(0x2000, Program::build(callee, Kind::Subroutine).unwrap())]);
        let words = compile_full(&p, &subs, &mut StateAbi::default(), &support::options()).unwrap();
        support::spirv_val("straight_fetch_return", &words).unwrap();
        let m = load_words(&words).unwrap();
        let loops = m
            .functions
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.instructions)
            .filter(|i| i.class.opcode == Op::LoopMerge)
            .count();
        assert_eq!(loops, usize::from(callee == CALLEE_IF));
        // These authored cases still have their original interpreter outcomes.
        let mut wave = Wave {
            exec: u64::MAX,
            ..Wave::default()
        };
        wave.sgpr[5] = 1;
        let (_, result) = support::run_interp_subs(wave, Regions::default(), &p, &subs);
        assert_eq!(result.is_err(), callee == CALLEE_BAD);
    }
}

#[test]
fn a_call_runs_the_subroutine_and_returns() {
    run(Some(CALLEE), 0).unwrap();
}

#[test]
fn a_return_to_another_address_is_a_fault() {
    run(Some(CALLEE_BAD), 0).unwrap();
}

#[test]
fn a_call_to_no_subroutine_is_a_fault() {
    run(None, 0).unwrap();
}

#[test]
fn a_return_from_an_arm_of_the_subroutine() {
    run(Some(CALLEE_IF), 0).unwrap();
    run(Some(CALLEE_IF), 1).unwrap();
}

#[test]
fn s_getpc_in_the_subroutine_is_its_own_address() {
    run(Some(CALLEE_PC), 0).unwrap();
}

/// `s_mov_b32 s0, s5; s_mov_b32 s1, 0; s_swappc_b64 s[2:3], s[0:1];
/// v_mov_b32_e32 v1, v4; s_endpgm`: the target comes from user data (not known when the
/// module is built).
const CALLER_S5: &[u32] = &[0xbe800305, 0xbe810380, 0xbe822100, 0x7e020304, 0xbf810000];

/// `count` subroutines at 0x2000, 0x3000, ...; the one at 0x1000 * (k + 2) writes v4 = k.
fn subs(count: u32) -> BTreeMap<u64, Program> {
    (0..count)
        .map(|k| {
            let code = [0x7e080280 + k, 0xbe802002]; // v_mov_b32 v4, k; s_setpc_b64 s[2:3]
            let va = 0x1000 * (u64::from(k) + 2);
            (va, Program::build(&code, Kind::Subroutine).unwrap())
        })
        .collect()
}

fn run_with(caller: &[u32], subs: &BTreeMap<u64, Program>, s5: u32) -> Result<usize, String> {
    let vk = support::gpu();
    let p = Program::build(caller, Kind::Shader).unwrap();
    let mut w = Wave {
        exec: 0xffff_0000_ffff_00ff,
        ..Wave::default()
    };
    w.sgpr[5] = s5;
    let (wf, r) = support::run_interp_subs(w.clone(), Regions::default(), &p, subs);
    let mut abi = StateAbi::for_wave(&w);
    let words = compile_full(&p, subs, &mut abi, &support::options()).map_err(|e| e.to_string())?;
    support::spirv_val("call", &words)?;
    let (inp, lds) = support::inputs(&w);
    let out = vk.run(&words, &[&inp, &lds], OUT_REC as usize * LANES)?;
    support::compare(
        &out,
        &abi.spread,
        &wf,
        &r.map_err(|e| format!("{e:?}"))?,
        support::nan_mode(),
    )?;
    Ok(words.len())
}

/// Review R6: a constant target inlines only its subroutine (the module is as large as with
/// that one registered); an unknown target inlines every registered subroutine, at most
/// four, and a fifth is a named error.
#[test]
fn a_known_target_inlines_one_subroutine_and_candidates_are_capped() {
    let one = run_with(CALLER, &subs(1), 0).unwrap();
    let six = run_with(CALLER, &subs(6), 0).unwrap();
    assert_eq!(
        one, six,
        "a constant target inlined more than its subroutine"
    );
    for s5 in [0x2000, 0x5000] {
        run_with(CALLER_S5, &subs(4), s5).unwrap();
    }
    assert_eq!(
        run_with(CALLER_S5, &subs(5), 0x2000).unwrap_err(),
        "dword 2: s_swappc_b64: a call whose target is not known when the \
         module is built, with more subroutines registered than are inlined as candidates"
    );
}
