// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Regressions of port 8c's first review (`docs/research/port-gcn-spirv-8c.md`, "Coordinator
//! review"): programs that were translated and ran differently from `gcn::interp`
//! (or would hang the GPU) before the fixes, each now a named error. Assembled by llvm-mc
//! (gfx701); the wave: every lane in EXEC, `v0 < v1` exactly in lanes 40-63.

mod support;

use std::collections::BTreeMap;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Wave, LANES};
use opgpu_gcn_spirv::{compile_full, compile_with, CompileError};
use support::state_abi::{StateAbi, OUT_REC};
use support::Regions;

/// `s_mov_b64 s[4:5], -1; s_mov_b32 s5, 0; v_cmp_lt_f32 vcc, v0, v1;
/// s_and_saveexec_b64 s[16:17], vcc; s_cbranch_execz +3; s_and_b64 vcc, exec, s[4:5];
/// s_cbranch_vccnz +1; v_mov_b32 v3, 1.0; s_or_b64 exec, exec, s[16:17]; s_endpgm`
pub const B1: &[u32] = &[
    0xbe8404c1, 0xbe850380, 0x7c020300, 0xbe90246a, 0xbf880003, 0x87ea047e, 0xbf870001, 0x7e0602f2,
    0x88fe107e, 0xbf810000,
];
/// `s_mov_b64 vcc, -1; v_cmp_lt_f32 s[18:19], v0, v1; s_and_saveexec_b64 s[16:17],
/// s[18:19]; s_cbranch_execz +1; v_cmp_lt_f32 vcc, v2, v1; s_or_b64 exec, exec, s[16:17];
/// v_cndmask_b32 v3, 1.0, v4, vcc; s_endpgm`
pub const B2: &[u32] = &[
    0xbeea04c1, 0xd0020012, 0x00020300, 0xbe902412, 0xbf880001, 0x7c020302, 0x88fe107e, 0x000608f2,
    0xbf810000,
];
/// Two sibling per-lane regions: `s10 = 5` in the first (lanes 40-63), `v_mov_b32 v3, s10`
/// in the second (lanes 0-39).
pub const B3: &[u32] = &[
    0xbe8a0380, 0xd0020012, 0x00020300, 0xbe902412, 0xbf880001, 0xbe8a0385, 0x88fe107e, 0xd00c0012,
    0x00020300, 0xbe902412, 0xbf880001, 0x7e06020a, 0x88fe107e, 0xbf810000,
];
/// `v_cmpx_lt_f32 vcc, v0, v1; L: v_add_f32 v2, 1.0, v2; s_cbranch_execz L; s_endpgm`: a
/// per-lane back edge taken by the lanes outside EXEC.
pub const B4: &[u32] = &[0x7c220300, 0x060404f2, 0xbf88fffe, 0xbf810000];
/// `s_mov_b64 s[4:5], -1` written inside the per-lane region, then used as the wave-wide
/// value of `s_and_b64 vcc, exec, s[4:5]; s_cbranch_vccnz`.
pub const B5: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880004, 0xbe8404c1, 0x87ea047e, 0xbf870001, 0x7e0602f2, 0x88fe107e,
    0xbf810000,
];
/// A divergent loop that leaves EXEC per lane, then `s_cbranch_execz` after it.
pub const R2: &[u32] = &[
    0x7c220300, 0x060404f2, 0x7c020302, 0x87fe6a7e, 0xbf89fffc, 0xbf880001, 0x7e0602f2, 0xbf810000,
];
/// `s_sendmsg` inside a per-lane region.
pub const R3: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880001, 0xbf900003, 0x88fe107e, 0xbf810000,
];

fn wave() -> Wave {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    for l in 0..LANES {
        w.vgpr[0][l] = (if l >= 40 { 1.0f32 } else { 3.0 }).to_bits();
        w.vgpr[1][l] = 2.0f32.to_bits();
        w.vgpr[2][l] = 1.5f32.to_bits();
        w.vgpr[4][l] = 2.0f32.to_bits();
    }
    w
}

/// What happens to `code`: a named refusal, or the comparison with the interpreter.
pub fn outcome(code: &[u32], run: bool) -> Result<Result<(), String>, CompileError> {
    let p = Program::build(code, Kind::Shader).unwrap();
    let w = wave();
    let mut abi = StateAbi::for_wave(&w);
    let words = compile_with(&p, &mut abi, &support::options())?;
    if !run {
        return Ok(Ok(()));
    }
    let vk = support::gpu();
    let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
    let o = r.unwrap();
    let (inp, lds) = support::inputs(&w);
    let out = vk
        .run(&words, &[&inp, &lds], OUT_REC as usize * LANES)
        .unwrap();
    Ok(support::compare(
        &out,
        &abi.spread,
        &wf,
        &o,
        support::nan_mode(),
    ))
}

/// Each program was translated before the fixes; MEASURED then (MoltenVK, M5 Pro):
/// B1 lane 40 `v3 = 0x0`, interpreter `0x3f800000`; B2 lane 0 `v3 = 0x40000000`,
/// interpreter `0x3f800000`; B3 lane 0 `v3 = 0x0`, interpreter `0x5`; B4 translated (lanes
/// outside EXEC loop for ever; not run); B5 and R2 translated. R3 was already refused, by
/// the W2 rule; it now has its own reason.
#[test]
fn review_regressions_are_named_errors() {
    let o3 = "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)";
    let outside = "a scalar value written under per-lane control flow is read by a vector \
                   instruction outside that region (H-pas, not proven)";
    for (n, code, why) in [
        ("B1", B1, o3),
        ("B2", B2, outside),
        ("B3", B3, outside),
        // Since model v2 (rule R-c): the arm of the lanes outside EXEC goes round the loop.
        (
            "B4",
            B4,
            "the arm lanes outside EXEC take is not empty (model v2, rule R-c)",
        ),
        ("B5", B5, o3),
        ("R3", R3, "s_sendmsg under per-lane control flow"),
    ] {
        match outcome(code, false) {
            Err(CompileError::Unsupported { why: w, .. }) => assert_eq!(w, why, "{n}"),
            r => panic!("{n}: {r:?}"),
        }
    }
    // R2 since model v2: EXEC written in the per-lane loop has an exact bit in every lane
    // after it (rule R-f2), so the `s_cbranch_execz` after the loop opens a region of its
    // own; it runs and agrees.
    outcome(R2, true).unwrap().unwrap();
}

// Round 2 of the review ("Coordinator review, round 2").

/// C1: an EXEC arm writes the call target `s0 = 0x2000` (lanes 40-63 run it, the wave runs
/// it), then after the merge `s_mov_b32 s1, 0; s_swappc_b64 s[2:3], s[0:1]`.
pub const C1_CALL: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880002, 0xbe8003ff, 0x00002000, 0x88fe107e, 0xbe810380, 0xbe822100,
    0x7e060304, 0xbf810000,
];
/// C1: the caller of [`C1_SUB`]: `s0 = 0x2000; s1 = 0; s_swappc_b64 s[2:3], s[0:1];
/// v_mov_b32 v3, v4; s_endpgm`.
pub const C1_MAIN: &[u32] = &[
    0xbe8003ff, 0x00002000, 0xbe810380, 0xbe822100, 0x7e060304, 0xbf810000,
];
/// C1: a subroutine whose EXEC arm moves the return address (`s_add_u32 s2, s2, 4`), then
/// `v_mov_b32 v4, 1.0; s_or_b64 exec, exec, s[16:17]; s_setpc_b64 s[2:3]`.
pub const C1_SUB: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880001, 0x80028402, 0x7e0802f2, 0x88fe107e, 0xbe802002,
];
/// `v_mov_b32 v4, 1.0; s_mov_b32 s20, 0; s_setpc_b64 s[2:3]` and the same with 2.0 (a
/// scalar instruction before the return, so that a stale "scalar consumer" flag would let
/// a diverged return address through).
pub const SUB_1: &[u32] = &[0x7e0802f2, 0xbe940380, 0xbe802002];
pub const SUB_2: &[u32] = &[0x7e0802f4, 0xbe940380, 0xbe802002];
/// C2: `s0 = 0x2000; s1 = 0; s8 = 0; L: s_swappc_b64 s[2:3], s[0:1]; v_add_f32 v5, v5,
/// v4; s0 = 0x3000; s8 += 1; s_cmp_lt_u32 s8, 2; s_cbranch_scc1 L; s_endpgm`: the second
/// iteration calls 0x3000.
pub const C2: &[u32] = &[
    0xbe8003ff, 0x00002000, 0xbe810380, 0xbe880380, 0xbe822100, 0x060a0905, 0xbe8003ff, 0x00003000,
    0x80088108, 0xbf0a8208, 0xbf85fff9, 0xbf810000,
];
/// C3: `v_cmpx_lt_f32 vcc, v0, v1; L: v_add_f32 v2, 1.0, v2; s_cbranch_execz X;
/// s_cmp_lt_u32 s9, 3; s_cbranch_scc1 L; s_branch END; X: v_mov_b32 v3, 1.0; s_branch L;
/// END: s_endpgm`: the inactive arm is `Seq[Block(X), Continue]`, the loop has no continue
/// block. Never run: lanes outside EXEC go round for ever.
pub const C3_SEQ: &[u32] = &[
    0x7c220300, 0x060404f2, 0xbf880003, 0xbf0a8309, 0xbf85fffc, 0xbf820002, 0x7e0602f2, 0xbf82fff9,
    0xbf810000,
];
/// C3: the inactive arm is a selection on `s_cmp_eq_u32 s10, 0` whose taken arm goes round
/// the loop (`if(scc1: continue | break)`). Never run.
pub const C3_NESTED: &[u32] = &[
    0x7c220300, 0x060404f2, 0xbf880003, 0xbf0a8309, 0xbf85fffc, 0xbf810000, 0xbf06800a, 0xbf85fff9,
    0xbf82fffc,
];
/// C3: the arm lanes outside EXEC take falls into a wave-wide latch while the other arm
/// leaves the loop (`if(execz: if(scc1: continue | end) | break)`). Never run.
pub const C3_LATCH: &[u32] = &[
    0x7c220300, 0x060404f2, 0xbf880002, 0x7e0802f2, 0xbf820003, 0x7e0602f2, 0xbf0a8309, 0xbf85fff9,
    0xbf810000,
];
/// C4: `s[4:5] = -1`; an EXEC arm (lanes 40-63) that empties EXEC (`v_cmpx_lt_f32 vcc, v1,
/// v1`), then `s_and_b64 vcc, exec, s[4:5]; s_cbranch_vccz SKIP; s_mov_b64 exec,
/// s[16:17]; v_mov_b32 v3, 1.0; SKIP: s_or_b64 exec, exec, s[16:17]`.
pub const C4: &[u32] = &[
    0xbe8404c1, 0x7c020300, 0xbe90246a, 0xbf880005, 0x7c220301, 0x87ea047e, 0xbf860002, 0xbefe0410,
    0x7e0602f2, 0x88fe107e, 0xbf810000,
];
/// C5: `s[20:21] = -1`; in an EXEC arm (lanes 40-63) `s_mov_b64 exec, s[40:41]` (all
/// ones: a wave-wide EXEC) and a nested EXEC arm `s_andn2_b64 s[20:21], s[20:21], exec`;
/// after both, a whole-word read: `s_cmp_eq_u32 s20, 0; s_cbranch_scc1 +1; s_mov_b32 s22,
/// 7`.
pub const C5: &[u32] = &[
    0xbea804c1, 0xbe9404c1, 0x7c020300, 0xbe90246a, 0xbf880003, 0xbefe0428, 0xbf880001, 0x8a947e14,
    0x88fe107e, 0xbf068014, 0xbf850001, 0xbe960387, 0xbf810000,
];
/// C6: an EXEC arm sets `exec = -1` and the merge does not restore it; then
/// `v_cmp_lt_f32_e64 s[20:21], v2, v1; s_mov_b64 exec, s[40:41]; v_cndmask_b32_e64 v3, 1.0,
/// v4, s[20:21]`.
pub const C6: &[u32] = &[
    0xbea804c1, 0x7c020300, 0xbe90246a, 0xbf880001, 0xbefe04c1, 0xd0020014, 0x00020302, 0xbefe0428,
    0xd2000003, 0x005208f2, 0xbf810000,
];
/// C6: an EXEC arm sets `exec = -1`, the merge does not restore it, then `v_mov_b32 v3,
/// 1.0`: lanes 0-39 skipped the write of EXEC.
pub const C6_VGPR: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880001, 0xbefe04c1, 0x7e0602f2, 0xbf810000,
];
/// C6: an EXEC computed after the region from a mask written in it.
pub const C6_FOREIGN: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880001, 0xbe940480, 0x88fe107e, 0x87fe147e, 0x7e0602f2, 0xbf810000,
];
/// S3: `s_mov_b64 vcc, -1; v_div_fmas_f32 v4, v1, v1, v1; s_setpc_b64 s[2:3]`: a runtime
/// fault inside an inlined subroutine.
pub const FAULT_SUB: &[u32] = &[0xbeea04c1, 0xd2de0004, 0x04060301, 0xbe802002];
/// S3: `s0 = 0x2000; s1 = 0; L: s_swappc_b64 s[2:3], s[0:1]; s_cmp_eq_u32 s9, 0;
/// s_cbranch_scc1 L; s_endpgm` with `s9 = 0`: endless but for the fault.
pub const FAULT_LOOP: &[u32] = &[
    0xbe8003ff, 0x00002000, 0xbe810380, 0xbe822100, 0xbf068009, 0xbf85fffd, 0xbf810000,
];
/// S3: the same loop calling 0x4000, where no subroutine is (NoSubroutine).
pub const NOSUB_LOOP: &[u32] = &[
    0xbe8003ff, 0x00004000, 0xbe810380, 0xbe822100, 0xbf068009, 0xbf85fffd, 0xbf810000,
];

fn subs(list: &[(u64, &[u32])]) -> BTreeMap<u64, Program> {
    list.iter()
        .map(|(va, c)| (*va, Program::build(c, Kind::Subroutine).unwrap()))
        .collect()
}

/// [`outcome`] with subroutines and a wave edited by `f`; an interpreter error is compared
/// as faults.
pub fn outcome_with(
    code: &[u32],
    subs: &BTreeMap<u64, Program>,
    f: impl Fn(&mut Wave),
    run: bool,
) -> Result<Result<(), String>, CompileError> {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut w = wave();
    f(&mut w);
    let mut abi = StateAbi::for_wave(&w);
    let words = compile_full(&p, subs, &mut abi, &support::options())?;
    if !run {
        return Ok(Ok(()));
    }
    let vk = support::gpu();
    let (wf, r) = support::run_interp_subs(w.clone(), Regions::default(), &p, subs);
    let (inp, lds) = support::inputs(&w);
    let out = vk
        .run(&words, &[&inp, &lds], OUT_REC as usize * LANES)
        .unwrap();
    Ok(match r {
        Ok(o) => support::compare(&out, &abi.spread, &wf, &o, support::nan_mode()),
        Err(e) => support::check_faults_subs(&out, &p, &w, subs)
            .map(|_| ())
            .map_err(|m| format!("interpreter {e:?}: {m}")),
    })
}

fn named(n: &str, r: Result<Result<(), String>, CompileError>, why: &str) {
    match r {
        Err(CompileError::Unsupported { why: w, .. }) => assert_eq!(w, why, "{n}"),
        r => panic!("{n}: {r:?}"),
    }
}

/// Since model v2, the C3 shapes are refused by rule R-c: the arm of the lanes outside
/// EXEC is not empty.
const ROUND: &str = "the arm lanes outside EXEC take is not empty (model v2, rule R-c)";
const SCC_OUTSIDE: &str = "a branch on SCC written under per-lane control flow, outside that \
                           region (H-pas, not proven)";
const UNDER_EXEC: &str = "a vector instruction under an EXEC written under per-lane control \
                          flow, outside that region (H-pas, not proven)";
const CONTROL: &str =
    "a call target or return address written under per-lane control flow (H-pas, not proven)";

/// Round 2: each program was translated on `8690b59` (and, where it is safe to run, ran
/// differently from the interpreter); see the research note for the measured values.
#[test]
fn review_round_2_regressions() {
    let s0 = |w: &mut Wave| w.sgpr[0] = 0x3000;
    let two = subs(&[(0x2000, SUB_1), (0x3000, SUB_2)]);
    named("C1 call", outcome_with(C1_CALL, &two, s0, true), CONTROL);
    let one = subs(&[(0x2000, C1_SUB)]);
    named(
        "C1 return",
        outcome_with(C1_MAIN, &one, |_| {}, true),
        CONTROL,
    );
    // C2: the loop's second call reaches 0x3000 (both are candidates).
    outcome_with(C2, &two, |_| {}, true).unwrap().unwrap();
    for (n, code) in [
        ("C3 seq", C3_SEQ),
        ("C3 nested", C3_NESTED),
        ("C3 latch", C3_LATCH),
    ] {
        named(
            n,
            outcome_with(code, &BTreeMap::new(), |_| {}, false),
            ROUND,
        );
    }
    named(
        "C4",
        outcome_with(C4, &BTreeMap::new(), |_| {}, true),
        "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)",
    );
    // Since model v2: the write of EXEC in the arm (rules R-a, R-b).
    named(
        "C5",
        outcome_with(C5, &BTreeMap::new(), |_| {}, true),
        WIDEN,
    );
    // Since model v2: the write of EXEC in the arm (rules R-a, R-b).
    named(
        "C6",
        outcome_with(C6, &BTreeMap::new(), |_| {}, true),
        WIDEN,
    );
    // The C6 rule itself, reached since model v2 only by an EXEC computed outside every
    // region from a foreign mask: `s[20:21] = 0` in the arm, then after the merge
    // `s_and_b64 exec, exec, s[20:21]; v_mov_b32 v3, 1.0`.
    named(
        "C6 foreign",
        outcome_with(C6_FOREIGN, &BTreeMap::new(), |_| {}, true),
        UNDER_EXEC,
    );
    // Since model v2: the write of EXEC in the arm (rules R-a, R-b).
    named(
        "C6 VGPR",
        outcome_with(C6_VGPR, &BTreeMap::new(), |_| {}, true),
        WIDEN,
    );
}

/// S3: a runtime fault stops the invocation inside a loop that would not end otherwise,
/// from an inlined subroutine (DivFmas) and from a call to no subroutine.
#[test]
fn faults_stop_inside_loops_and_subroutines() {
    let fault = subs(&[(0x2000, FAULT_SUB)]);
    outcome_with(FAULT_LOOP, &fault, |_| {}, true)
        .unwrap()
        .unwrap();
    outcome_with(NOSUB_LOOP, &fault, |_| {}, true)
        .unwrap()
        .unwrap();
}

/// S3: variants of B1 inside an EXEC arm (lanes 40-63), after `s[4:5] = -1;
/// s_and_b64 vcc, exec, s[4:5]`, each before `s_cbranch_vccnz`: a `v_cmp` writing VCC,
/// a write of VCC_HI alone, `s_mov_b64 vcc, s[8:9]` and `s_and_saveexec_b64 vcc, s[8:9]`.
pub const S3: [(&str, &[u32]); 4] = [
    (
        "v_cmp onto the pair",
        &[
            0xbe8404c1, 0x7c020300, 0xbe90246a, 0xbf880004, 0x87ea047e, 0x7c020302, 0xbf870001,
            0x7e0602f2, 0x88fe107e, 0xbf810000,
        ],
    ),
    (
        "high half only",
        &[
            0xbe8404c1, 0x7c020300, 0xbe90246a, 0xbf880004, 0x87ea047e, 0xbeeb0380, 0xbf870001,
            0x7e0602f2, 0x88fe107e, 0xbf810000,
        ],
    ),
    (
        "s_mov_b64 onto the pair",
        &[
            0xbe8404c1, 0x7c020300, 0xbe90246a, 0xbf880004, 0x87ea047e, 0xbeea0408, 0xbf870001,
            0x7e0602f2, 0x88fe107e, 0xbf810000,
        ],
    ),
    (
        "s_and_saveexec_b64 onto the pair",
        &[
            0xbe8404c1, 0x7c020300, 0xbe90246a, 0xbf880004, 0x87ea047e, 0xbeea2408, 0xbf870001,
            0x7e0602f2, 0x88fe107e, 0xbf810000,
        ],
    ),
];

/// S3: each B1 variant ends the EXEC-AND fact: the branch is refused (MEASURED on
/// `8690b59` as well), except `s_mov_b64 vcc, s[8:9]`: since model v2 (rule R-f1) a VCC
/// written in the arm from a wave-wide value is the hardware's in every invocation of the
/// arm, so the branch is the wave's and runs.
#[test]
fn exec_and_ends_with_any_write_of_the_pair() {
    let none = BTreeMap::new();
    for (n, code) in S3 {
        let r = outcome_with(code, &none, |w| w.sgpr[8] = 0x00ff_00ff, true);
        if n == "s_mov_b64 onto the pair" {
            r.unwrap().unwrap();
            continue;
        }
        named(
            n,
            r,
            "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)",
        );
    }
}

// Model v2 (shrink-only): the adversarial review of `db131ba` (w*, cases of
// `/private/tmp/claude-501/rev3a`, assembled by llvm-mc gfx701) and the coordinator's
// checks of the proof (V1-V3).

/// w1: `s_mov_b64 exec, -1` inside the arm, then `v_mov_b32 v3, 1.0`.
pub const W1: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880002, 0xbefe04c1, 0x7e0602f2, 0xbefe0410, 0xbf810000,
];
/// w1b: `s_or_b64 exec, exec, s[20:21]` (EXEC saved before the region) inside the arm.
pub const W1B: &[u32] = &[
    0xbe94047e, 0x7c020300, 0xbe90246a, 0xbf880002, 0x88fe147e, 0x7e0602f2, 0xbefe0410, 0xbf810000,
];
/// w1c: `s_mov_b64 exec, -1` inside the arm, then an export.
pub const W1C: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880003, 0xbefe04c1, 0xf800180f, 0x04040404, 0xbf810000,
];
/// w2: a per-lane loop (`v_cmpx` exit) with `s_mov_b64 exec, s[16:17]` at the top of the
/// body.
pub const W2: &[u32] = &[
    0xbe90047e, 0xbe880380, 0xbefe0410, 0x060606f2, 0x80088108, 0x7da21208, 0xbf880001, 0xbf82fffa,
    0xbefe0410, 0xbf810000,
];
/// w3: the arm of the lanes outside EXEC is `s_endpgm`.
pub const W3: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880002, 0x7e0602f4, 0xbf820001, 0xbf810000, 0x88fe107e, 0x7e0a02f2,
    0xbf810000,
];
/// w4: the arm of the lanes outside EXEC writes `s_mov_b64 exec, -1`.
pub const W4: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880002, 0x7e0602f4, 0xbf820002, 0xbefe04c1, 0x7e0602f2, 0xbf810000,
];
/// w5: a wave-wide endless loop in the arm of the lanes outside EXEC. Never run.
pub const W5: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880002, 0x7e0602f4, 0xbf820002, 0xbf068009, 0xbf85fffe, 0xbf810000,
];
/// w5b: a loop on a value of that arm (`s5 = 1`), endless. Never run.
pub const W5B: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbe850380, 0xbf880002, 0x7e0602f4, 0xbf820004, 0xbe850381, 0x80060506,
    0xbf078005, 0xbf85fffd, 0xbf810000,
];
/// V1: an arm J saves `s[18:19] = exec`; a per-lane loop in it with an exit test, and after
/// the test `s_or_b64 exec, exec, s[18:19]`: a mask of J, not of the loop (it holds the
/// lanes that left the loop).
pub const V1: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880006, 0xbe92047e, 0x060606f2, 0x7c220303, 0xbf880002, 0x88fe127e,
    0xbf82fffb, 0x88fe107e, 0xbf810000,
];
/// V2: the same with `s[18:19] = exec` saved in the loop body before its exit test.
pub const V2: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880006, 0xbe92047e, 0x060606f2, 0x7c220303, 0xbf880002, 0x88fe127e,
    0xbf82fffa, 0x88fe107e, 0xbf810000,
];
/// V2, allowed: the mask saved in the body is restored before the exit test.
pub const V2_OK: &[u32] = &[
    0x7c020300, 0xbe90246a, 0xbf880008, 0xbe92047e, 0x7c220302, 0x060606f2, 0x88fe127e, 0x060606f2,
    0x7c220303, 0xbf880001, 0xbf82fff8, 0x88fe107e, 0xbf810000,
];
/// V3: a per-lane loop's counter `s8` read after the loop by `v_mov_b32 v3, s8`.
pub const V3_VALU: &[u32] = &[
    0xbe90047e, 0xbe880380, 0x80088108, 0x7da21208, 0xbf880001, 0xbf82fffc, 0xbefe0410, 0x7e060208,
    0xbf810000,
];
/// V3: the same counter read by `s_cmp_eq_u32 s8, 2; s_cbranch_scc1`.
pub const V3_BRANCH: &[u32] = &[
    0xbe90047e, 0xbe880380, 0x80088108, 0x7da21208, 0xbf880001, 0xbf82fffc, 0xbefe0410, 0xbf068208,
    0xbf850001, 0x7e0602f2, 0xbf810000,
];

const WIDEN: &str = "an EXEC write under per-lane control flow that may add lanes outside the \
                     region's current visit (model v2, rules R-a and R-b)";
const INACTIVE: &str = "the arm lanes outside EXEC take is not empty (model v2, rule R-c)";

fn v9(w: &mut Wave) {
    for l in 0..LANES {
        w.vgpr[9][l] = if l >= 40 { 2 } else { 0 };
    }
}

/// Model v2: each w* program ran differently on the GPU, or hung, on `db131ba` (MEASURED by
/// the reviewer; w5 and w5b PLAUSIBLE, never run); now each is a named error.
#[test]
fn shrink_only_refuses_the_adversarial_cases() {
    let none = BTreeMap::new();
    for (n, code, why) in [
        ("w1", W1, WIDEN),
        ("w1b", W1B, WIDEN),
        ("w1c", W1C, WIDEN),
        ("w3", W3, INACTIVE),
        ("w4", W4, INACTIVE),
    ] {
        named(n, outcome_with(code, &none, |_| {}, true), why);
    }
    named("w2", outcome_with(W2, &none, v9, true), WIDEN);
    named("w5", outcome_with(W5, &none, |_| {}, false), INACTIVE);
    named("w5b", outcome_with(W5B, &none, |_| {}, false), INACTIVE);
}

/// The coordinator's checks of the proof: (1) "current instance" is the innermost one;
/// (2) masks of a loop's visit die at its exit test; (3) a per-lane loop's scalars are
/// foreign after it. The allowed form of (2) runs and agrees.
#[test]
fn shrink_only_proof_points() {
    let none = BTreeMap::new();
    named("V1", outcome_with(V1, &none, |_| {}, false), WIDEN);
    named("V2", outcome_with(V2, &none, |_| {}, false), WIDEN);
    outcome_with(V2_OK, &none, |_| {}, true).unwrap().unwrap();
    named(
        "V3 VALU",
        outcome_with(V3_VALU, &none, v9, true),
        "a scalar value written under per-lane control flow is read by a vector instruction \
         outside that region (H-pas, not proven)",
    );
    named(
        "V3 branch",
        outcome_with(V3_BRANCH, &none, v9, true),
        SCC_OUTSIDE,
    );
}

/// Further cases of the adversarial review (m1-m4): a mask, SCC and M0 written in the arm
/// and read after it, and a nested restore.
pub const M: [(&str, &[u32]); 4] = [
    (
        "m1",
        &[
            0x7c020300, 0xbe90246a, 0xbf880001, 0x7c220302, 0xbefe0410, 0x000608f2, 0xbf810000,
        ],
    ),
    (
        "m2",
        &[
            0x7c020300, 0xbe90246a, 0xbf880001, 0xbf068009, 0xbefe0410, 0x85068281, 0x7e060206,
            0xbf810000,
        ],
    ),
    (
        "m3",
        &[
            0x7c020300, 0xbe90246a, 0xbf880001, 0xbefc0381, 0xbefe0410, 0x7e068704, 0xbf810000,
        ],
    ),
    (
        "m4",
        &[
            0x7c020300, 0xbe90246a, 0xbf880006, 0x7c020302, 0xbe92246a, 0xbf880001, 0x7e0602f2,
            0x88fe127e, 0x7e0a02f2, 0x88fe107e, 0xbf810000,
        ],
    ),
];

#[test]
fn values_of_the_arm_after_it_and_a_nested_restore() {
    let outside = "a scalar value written under per-lane control flow is read by a vector \
                   instruction outside that region (H-pas, not proven)";
    for (n, code) in M {
        let r = outcome_with(code, &BTreeMap::new(), |_| {}, true);
        match n {
            "m1" | "m3" => named(n, r, outside),
            // SCC from the region joins with the saveexec's per-lane SCC.
            "m2" => named(
                n,
                r,
                "SCC of a per-lane mask (a whole-wave reduction; design note W3)",
            ),
            _ => r.unwrap().unwrap(),
        }
    }
}

// The last review of model v2 (F1-F3).

/// F1: an exit test whose active arm breaks on a value of the loop (`s8 == 1`).
pub const F1_BREAK: &[u32] = &[
    0xbe90047e, 0xbe880380, 0x7da21208, 0xbf880005, 0x80088108, 0xbf068108, 0xbf850002, 0x060606f2,
    0xbf82fff9, 0xbefe0410, 0x7e0a02f2, 0xbf810000,
];
/// F1: an exit test whose active arm continues on a value of the loop.
pub const F1_CONTINUE: &[u32] = &[
    0xbe90047e, 0xbe880380, 0x7da21208, 0xbf880005, 0x80088108, 0xbf068108, 0xbf85fffb, 0x060606f2,
    0xbf82fff9, 0xbefe0410, 0x7e0a02f2, 0xbf810000,
];
/// F2: `v_cmpx; L: s_cmp_eq_u32 s9, 0; s_cbranch_scc1 B; v_add; B: v_add; s_cbranch_execz
/// L`: the latch block B is the continue block, and its EXEC test sends the lanes outside
/// EXEC back to the header. Never run.
pub const F2_LATCH: &[u32] = &[
    0x7c220300, 0xbf068009, 0xbf850001, 0x060606f2, 0x060808f2, 0xbf88fffb, 0xbf810000,
];
/// F3 (the reviewer's g03): a wave loop around an arm J that saves `s[2:3] = exec` and,
/// on J's next visit, does `s_or_b64 exec, exec, s[2:3]` before saving it again.
pub const G03: &[u32] = &[
    0xbe880380, 0xbe820480, 0x7d880ca8, 0xbe90246a, 0xbf880004, 0x88fe027e, 0xbe82047e, 0x060606f2,
    0x7da80c94, 0x88fe107e, 0xbf820000, 0x80088108, 0xbf0a8308, 0xbf85fff4, 0xbf810000,
];

/// F1: `break` and `continue` in the active arm of an exit test are decisions of the wave
/// for the invocations still in the loop; both run and agree. F2: the back-edge check is
/// reachable and named. F3: a mask of an earlier visit of J does not justify an EXEC
/// write in the next one (the loop header joins with the entry state).
#[test]
fn exit_test_arms_back_edge_and_earlier_visits() {
    let none = BTreeMap::new();
    outcome_with(F1_BREAK, &none, v9, true).unwrap().unwrap();
    outcome_with(F1_CONTINUE, &none, v9, true).unwrap().unwrap();
    named(
        "F2",
        outcome_with(F2_LATCH, &none, |_| {}, false),
        "a per-lane EXEC test on a loop's back edge that lanes outside EXEC take (they never \
         leave the loop)",
    );
    named("g03", outcome_with(G03, &none, |_| {}, true), WIDEN);
}

// Authored from the public GFX7 opcode tables: a nested if/else complements
// EXEC from a mask saved during the outer visit, then restores each region.
fn setup_nested_exec_complement() -> Vec<u32> {
    use opgpu_gcn::opcodes;
    let sop1 = |name: &str, d: u32, a: u32| {
        0xbe80_0000
            | d << 16
            | u32::from(opcodes::SOP1.iter().find(|(_, n)| *n == name).unwrap().0) << 8
            | a
    };
    let sop2 = |name: &str, d: u32, a: u32, b: u32| {
        0x8000_0000
            | u32::from(opcodes::SOP2.iter().find(|(_, n)| *n == name).unwrap().0) << 23
            | d << 16
            | b << 8
            | a
    };
    let cmp = |a: u32, b: u32| {
        0x7c00_0000
            | u32::from(
                opcodes::VOPC
                    .iter()
                    .find(|(_, n)| *n == "v_cmp_lt_f32")
                    .unwrap()
                    .0,
            ) << 17
            | b << 9
            | (256 + a)
    };
    let mut code = vec![
        cmp(0, 1),
        sop1("s_and_saveexec_b64", 20, 106),
        0xbf880000,
        cmp(2, 3),
        sop1("s_and_saveexec_b64", 22, 106),
        0xbf880000,
        0x7e080281,
        sop2("s_andn2_b64", 126, 22, 126),
        0xbf880000,
        0x7e080282,
        sop1("s_mov_b64", 126, 22),
        sop1("s_mov_b64", 126, 20),
        0xbf810000,
    ];
    for (at, to) in [(2, 11), (5, 7), (8, 10)] {
        code[at] |= (to - at - 1) as u32;
    }
    code
}

#[test]
fn setup_nested_exec_complement_validates_with_current_visit_proof() {
    // Existing cross-region/control-flow failures stay rejected. This subset
    // is intentionally CPU-only; the older aggregate also executes GPU cases.
    for (name, code) in [
        ("B1", B1),
        ("B2", B2),
        ("B3", B3),
        ("B4", B4),
        ("B5", B5),
        ("R3", R3),
        ("C6 foreign", C6_FOREIGN),
        ("C6 VGPR", C6_VGPR),
    ] {
        assert!(
            outcome_with(code, &BTreeMap::new(), |_| {}, false).is_err(),
            "{name} widened admission"
        );
    }
    let code = setup_nested_exec_complement();
    outcome_with(&code, &BTreeMap::new(), |_| {}, false)
        .unwrap()
        .unwrap();
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut a = StateAbi::for_wave(&wave());
    let words = compile_full(&p, &BTreeMap::new(), &mut a, &support::options()).unwrap();
    support::spirv_val("setup_nested_exec_complement", &words).unwrap();
}

#[test]
#[ignore = "requires Vulkan/Metal; nested EXEC complement stays inside its outer visit, differential against whole-wave interpreter"]
fn setup_nested_exec_complement_matches_interpreter_on_gpu() {
    outcome_with(
        &setup_nested_exec_complement(),
        &BTreeMap::new(),
        |w| {
            for lane in 0..64 {
                w.vgpr[0][lane] = (lane as f32).to_bits();
                w.vgpr[1][lane] = 40f32.to_bits();
                w.vgpr[2][lane] = (lane as f32).to_bits();
                w.vgpr[3][lane] = 20f32.to_bits();
            }
        },
        true,
    )
    .unwrap()
    .unwrap();
}

/// S35 (`docs/research/s35-loops.md`): a counted loop whose per-lane selection skips to
/// the latch. The latch is the selection's merge (`gcn::cfg::structure`), so the lanes
/// outside EXEC wait there (rule R-c) instead of the arm ending in `continue`, which was
/// refused by name. Bottom-tested: `s_mov_b32 s14, 0; L: v_cmp_lt_f32 vcc, v0, v1;
/// s_and_saveexec_b64 s[16:17], vcc; s_cbranch_execz LATCH; v_add_f32 v3, 1.0, v3;
/// LATCH: s_mov_b64 exec, s[16:17]; s_add_i32 s14, s14, 1; s_cmp_lt_u32 s14, 4;
/// s_cbranch_scc1 L; v_add_f32 v5, 2.0, v3; s_endpgm`.
pub const S35_BOTTOM: &[u32] = &[
    0xbe8e0380, 0x7c020300, 0xbe90246a, 0xbf880001, 0x060606f2, 0xbefe0410, 0x810e810e, 0xbf0a840e,
    0xbf85fff8, 0x060a06f4, 0xbf810000,
];
/// Top-tested, the GGX prefilter shape: `s_mov_b32 s14, 0; H: s_cmp_lt_i32 s14, 3;
/// s_cbranch_scc0 EXIT; v_cmp_lt_f32 vcc, v0, v1; s_and_saveexec_b64 vcc, vcc;
/// s_cbranch_execz LATCH; v_add_f32 v3, 1.0, v3; LATCH: s_mov_b64 exec, vcc;
/// s_add_i32 s14, s14, 1; s_branch H; EXIT: v_add_f32 v5, 2.0, v3; s_endpgm`.
pub const S35_TOP: &[u32] = &[
    0xbe8e0380, 0xbf04830e, 0xbf840007, 0x7c020300, 0xbeea246a, 0xbf880001, 0x060606f2, 0xbefe046a,
    0x810e810e, 0xbf82fff7, 0x060a06f4, 0xbf810000,
];

/// Both shapes run and agree with the interpreter, with every lane in EXEC, a partial
/// EXEC, and the arm's lanes all outside EXEC.
#[test]
fn counted_loops_with_a_per_lane_skip_to_the_latch_agree() {
    let none = BTreeMap::new();
    for code in [S35_BOTTOM, S35_TOP] {
        for exec in [u64::MAX, 0x00ff_00ff_00ff_00ff, 0x0000_00ff_ffff_ffff] {
            outcome_with(code, &none, |w| w.exec = exec, true)
                .unwrap()
                .unwrap();
        }
    }
}
