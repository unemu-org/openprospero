// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! `s_cbranch_scc*` on the SCC of a per-lane mask (design note W3, op-3yj.3; research
//! note `docs/research/s35-scc-mask.md`). Hand-written equivalents of the `kill` sequences
//! of the Little Nightmares loading-screen pixel shaders (LN17: `s_cbranch_scc0` at dword
//! 46 and at dword 19 inside a wave-uniform `s_cmp_lg_u32` arm; the capture holds no
//! shader bytes), run against `gcn::interp` for waves with every quad live, some quads
//! dead and every lane dead, and the named refusals of the rule.

mod support;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::decode::Format;
use opgpu_gcn::interp::{InterpError, Wave, LANES};
use opgpu_gcn_spirv::{compile_with, CompileError};
use support::state_abi::{StateAbi, OUT_REC};
use support::Regions;

const END: u32 = 0xbf81_0000;
/// `s_mov_b64 s[2:3], exec`: the live mask.
const LIVE: u32 = 0xbe82_047e;
/// `s_wqm_b64 exec, exec`.
const WQM_EXEC: u32 = 0xbefe_0a7e;
/// `v_cmp_gt_f32 vcc, 0, v0`: kill where `v0 < 0`.
const KILL_TEST: u32 = 0x7c08_0080;
/// `s_and_b64 vcc, exec, vcc`.
const AND_VCC: u32 = 0x87ea_6a7e;
/// `s_andn2_b64 s[2:3], s[2:3], vcc`: SCC = "live != 0" over the wave.
const ANDN2_LIVE: u32 = 0x8a82_6a02;
/// `s_wqm_b64 exec, s[2:3]`.
const WQM_LIVE: u32 = 0xbefe_0a02;
/// `v_mov_b32 v1, 1.0`.
const MOV_V1: u32 = 0x7e02_02f2;
/// `s_mov_b64 exec, s[2:3]`.
const EXEC_LIVE: u32 = 0xbefe_0402;
/// `exp mrt0 v1, v1, v1, v1 done vm`.
const EXP_DONE: [u32; 2] = [0xf800_180f, 0x0101_0101];
/// The exit block: `s_mov_b64 exec, 0; exp mrt0 off, off, off, off done vm; s_endpgm`.
const EXIT: [u32; 4] = [0xbefe_0480, 0xf800_1800, 0x0000_0000, END];

/// LLVM's kill at the top level (shape of PS 0x8853ecc00): `s_cbranch_scc0 +6` to the
/// exit block.
fn top_kill() -> Vec<u32> {
    let mut c = vec![
        LIVE,
        WQM_EXEC,
        KILL_TEST,
        AND_VCC,
        ANDN2_LIVE,
        0xbf84_0006,
        WQM_LIVE,
        MOV_V1,
        EXEC_LIVE,
    ];
    c.extend(EXP_DONE);
    c.push(END);
    c.extend(EXIT);
    c
}

/// The kill inside a wave-uniform arm (shape of PS 0x8853e6000): `s_cmp_lg_u32 s0, 0;
/// s_cbranch_scc0 +4` over the test, whose `s_cbranch_scc0 +6` goes to the exit block.
fn nested_kill() -> Vec<u32> {
    let mut c = vec![
        LIVE,
        WQM_EXEC,
        0xbf07_8000,
        0xbf84_0004,
        KILL_TEST,
        AND_VCC,
        ANDN2_LIVE,
        0xbf84_0006,
        WQM_LIVE,
        MOV_V1,
        EXEC_LIVE,
    ];
    c.extend(EXP_DONE);
    c.push(END);
    c.extend(EXIT);
    c
}

/// LLVM's kill outside WQM (the corpus's `llc_kill`): `s_mov_b64 s[2:3], exec; v_cmp;
/// s_andn2_b64 s[2:3], s[2:3], vcc; s_cbranch_scc0 +5; s_andn2_b64 exec, exec, vcc; ...`.
/// EXEC was a subset of the live mask, so EXEC AND NOT the kill mask has no dead lane.
fn plain_kill() -> Vec<u32> {
    let mut c = vec![
        LIVE,
        KILL_TEST,
        ANDN2_LIVE,
        0xbf84_0005,
        0x8afe_6a7e,
        MOV_V1,
    ];
    c.extend(EXP_DONE);
    c.push(END);
    c.extend(EXIT);
    c
}

fn wave(exec: u64, s0: u32, dead: impl Fn(usize) -> bool) -> Wave {
    let mut w = Wave {
        exec,
        ..Wave::default()
    };
    w.sgpr[0] = s0;
    for l in 0..LANES {
        w.vgpr[0][l] = (if dead(l) { -1.0f32 } else { 2.0 }).to_bits();
        w.vgpr[1][l] = 0.5f32.to_bits();
    }
    w
}

/// Translate, validate and run `code` on wave `w`; compare with the interpreter.
fn agree(name: &str, code: &[u32], w: &Wave) -> Result<(), String> {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut abi = StateAbi::for_wave(w);
    // `s_wqm_b64` on a per-lane mask needs the quads (the compute runner's subgroup quads
    // are consecutive invocations, as the image differential checks).
    abi.image_quads = true;
    let words =
        compile_with(&p, &mut abi, &support::options()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    support::spirv_val(name, &words)?;
    let vk = support::gpu();
    let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
    let o = r.map_err(|e| format!("{name}: interpreter {e:?}"))?;
    let (inp, lds) = support::inputs(w);
    let out = vk.run(&words, &[&inp, &lds], OUT_REC as usize * LANES)?;
    support::compare(&out, &abi.spread, &wf, &o, support::nan_mode())
        .map_err(|e| format!("{name}: {e}"))
}

fn refusal(code: &[u32]) -> &'static str {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut abi = StateAbi::default();
    abi.image_quads = true;
    match compile_with(&p, &mut abi, &support::options()) {
        Err(CompileError::Unsupported { why, .. }) => why,
        r => panic!("{code:x?}: {:?}", r.map(|w| w.len())),
    }
}

/// Insert work immediately after the continuation clears dead quads from EXEC. For
/// SCC1, put the exit first and take the branch to the continuation instead.
fn continuation(extra: &[u32], scc1: bool) -> Vec<u32> {
    let c = top_kill();
    let mut live = vec![WQM_LIVE];
    live.extend(extra);
    live.extend(&c[7..12]);
    let mut out = c[..5].to_vec();
    if scc1 {
        out.push(0xbf85_0004);
        out.extend(EXIT);
        out.extend(live);
    } else {
        out.push(0xbf84_0000 | live.len() as u32);
        out.extend(live);
        out.extend(EXIT);
    }
    out
}

/// Hardware exits before the dangerous work for an all-dead wave. Do not execute a
/// translated module here: the regressions can hang or fault if admission regresses.
fn all_dead_exits(code: &[u32]) {
    let p = Program::build(code, Kind::Shader).unwrap();
    let (w, r) = support::run_interp(wave(u64::MAX, 0, |_| true), Regions::default(), &p);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(w.exec, 0);
}

#[test]
fn downstream_loops_have_a_named_refusal() {
    let loops: &[&[u32]] = &[
        // L: s_cmp_eq_u32 s0, 0; s_cbranch_scc1 L. For s0=0, this hangs
        // independently of EXEC, even though it never returns to the kill branch.
        &[0xbf06_8000, 0xbf85_fffe],
        // A two-block cycle: L: s_branch +0; cmp; s_cbranch_scc1 L.
        &[0xbf82_0000, 0xbf06_8000, 0xbf85_fffd],
        // Even a bounded scalar loop stays refused without a termination proof:
        // s_mov_b32 s4, 0; L: s_add_u32 s4, s4, 1; cmp_lt s4, 3; scc1 L.
        &[0xbe84_0380, 0x8004_8104, 0xbf0a_8304, 0xbf85_fffd],
    ];
    for scc1 in [false, true] {
        for extra in loops {
            let c = continuation(extra, scc1);
            all_dead_exits(&c);
            assert_eq!(
                refusal(&c),
                "SCC of a per-lane mask: a loop after the branch has unproven termination (design note W3)"
            );
        }
    }
    // Confirm the adversarial scalar loop is reachable on the live path and hangs
    // even when an extra EXEC clear precedes it.
    let c = continuation(&[0xbefe_0480, 0xbf06_8000, 0xbf85_fffe], false);
    let p = Program::build(&c, Kind::Shader).unwrap();
    let (_, r) = support::run_interp_limit(
        wave(u64::MAX, 0, |_| false),
        Regions::default(),
        &p,
        &Default::default(),
        64,
    );
    assert_eq!(r, Err(InterpError::StepLimit));
    assert_eq!(refusal(&c), refusal(&continuation(loops[0], false)));
}

#[test]
fn scalar_memory_after_the_branch_has_a_named_refusal() {
    // Every scalar-load width and both pointer and buffer forms. SMRD is never
    // masked by EXEC, and the admission rule does not prove pointer validity.
    for &(op, name) in Format::Smrd.table() {
        if !name.starts_with("s_load_") && !name.starts_with("s_buffer_load_") {
            continue;
        }
        // Destination s[32:...] leaves the live/kill masks intact; base s[0:...],
        // immediate offset 0. No memory is mapped in the interpreter.
        let load = 0xc000_0100 | (u32::from(op) << 22) | (32 << 15);
        for scc1 in [false, true] {
            // Directly after WQM, in a later block, after an explicit EXEC=0,
            // and on one arm of a scalar branch that can bypass the load.
            for prefix in [
                &[][..],
                &[0xbf82_0000][..],
                &[0xbefe_0480][..],
                &[0xbf06_8000, 0xbf85_0001][..],
            ] {
                let mut extra = prefix.to_vec();
                extra.push(load);
                let c = continuation(&extra, scc1);
                all_dead_exits(&c);
                assert_eq!(
                    refusal(&c),
                    "SCC of a per-lane mask: a scalar memory access after the branch may fault with EXEC zero (design note W3)",
                    "{name}, scc1={scc1}"
                );
            }
        }
    }
    // The review's exact scalar load, behind EXEC=0, still faults on a live wave
    // that reaches the continuation (all-dead hardware waves skip it).
    let c = continuation(&[0xbefe_0480, 0xc002_0100], false);
    all_dead_exits(&c);
    let p = Program::build(&c, Kind::Shader).unwrap();
    let (w, r) = support::run_interp(wave(u64::MAX, 0, |_| false), Regions::default(), &p);
    assert_eq!(w.exec, 0);
    assert!(matches!(r, Err(InterpError::Memory { .. })), "{r:?}");
    assert_eq!(
        refusal(&c),
        "SCC of a per-lane mask: a scalar memory access after the branch may fault with EXEC zero (design note W3)"
    );
}

#[test]
fn the_new_refusals_are_limited_to_work_reachable_after_the_branch() {
    let bounded_loop = [0xbe84_0380, 0x8004_8104, 0xbf0a_8304, 0xbf85_fffd];
    for scc1 in [false, true] {
        // Acyclic scalar control flow after the kill, including a join, is allowed.
        let diamond = continuation(&[0xbf06_8000, 0xbf85_0001, 0xbf80_0000], scc1);
        // A scalar load or loop that has already run before the kill cannot be
        // introduced by forcing this branch's continuation.
        let with_load: Vec<_> = [0xc002_0100]
            .into_iter()
            .chain(continuation(&[], scc1))
            .collect();
        let with_loop: Vec<_> = bounded_loop
            .into_iter()
            .chain(continuation(&[], scc1))
            .collect();
        // A load between the SCC producer and its branch is also before the branch.
        let mut between = continuation(&[], scc1);
        between.insert(5, 0xc002_0100);
        for c in [diamond, with_load, with_loop, between] {
            let p = Program::build(&c, Kind::Shader).unwrap();
            let mut abi = StateAbi::default();
            abi.image_quads = true;
            let words = compile_with(&p, &mut abi, &support::options()).unwrap();
            support::spirv_val("bounded scalar work around a kill", &words).unwrap();
        }
    }
}

#[test]
fn encodings_are_the_kill_sequence() {
    let p = Program::build(&top_kill(), Kind::Shader).unwrap();
    let text: Vec<String> = p
        .insts
        .iter()
        .map(|(_, i)| opgpu_gcn::disasm::disasm(i))
        .collect();
    let want = [
        "s_mov_b64 s[2:3], exec",
        "s_wqm_b64 exec, exec",
        "v_cmp_gt_f32_e32 vcc, 0, v0",
        "s_and_b64 vcc, exec, vcc",
        "s_andn2_b64 s[2:3], s[2:3], vcc",
    ];
    for (k, w) in want.iter().enumerate() {
        assert_eq!(text[k], *w, "{text:#?}");
    }
    assert!(text[5].starts_with("s_cbranch_scc0"), "{text:#?}");
    assert_eq!(text[6], "s_wqm_b64 exec, s[2:3]");
}

/// Every lane in a quad with a live lane takes the hardware's side; lanes of dead quads
/// fall through with EXEC 0 and agree with the interpreter's exit, also when every lane of
/// the wave is dead (the interpreter takes the exit block).
#[test]
fn kill_agrees_with_the_interpreter() {
    let sparse = 0x0f0f_f0f0_00ff_ff00u64;
    let cases: [(&str, u64, Box<dyn Fn(usize) -> bool>); 6] = [
        ("all live", u64::MAX, Box::new(|_| false)),
        ("quad 0 dead, quad 1 half", u64::MAX, Box::new(|l| l < 6)),
        ("odd quads dead", u64::MAX, Box::new(|l| (l / 4) % 2 == 1)),
        ("one live lane", u64::MAX, Box::new(|l| l != 37)),
        ("all dead", u64::MAX, Box::new(|_| true)),
        ("sparse exec", sparse, Box::new(|l| l % 3 == 0)),
    ];
    for (name, exec, dead) in &cases {
        let w = wave(*exec, 0, dead);
        agree(&format!("top {name}"), &top_kill(), &w).unwrap();
        agree(&format!("scc1 {name}"), &continuation(&[], true), &w).unwrap();
        agree(&format!("plain {name}"), &plain_kill(), &w).unwrap();
        for s0 in [0, 1] {
            let w = wave(*exec, s0, dead);
            agree(&format!("nested s0={s0} {name}"), &nested_kill(), &w).unwrap();
        }
    }
}

/// The rule's named refusals.
#[test]
fn unproven_kills_are_named() {
    let observed = "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an \
                    export or memory access after the branch (design note W3)";
    // No EXEC update after the branch: a dead lane exports on the fall-through side.
    let mut c = top_kill();
    c.remove(8);
    c.remove(6);
    c[5] = 0xbf84_0004;
    assert_eq!(refusal(&c), observed);
    // Outside WQM, the kill mask rewritten before EXEC is updated from it.
    let mut c = plain_kill();
    c.insert(4, KILL_TEST);
    c[3] = 0xbf84_0006;
    assert_eq!(refusal(&c), observed);
    // The EXEC of the exit block is not cleared.
    let mut c = top_kill();
    c[12] = 0xbf80_0000;
    assert_eq!(refusal(&c), observed);
    // An export (mrt1, not done) before the branch.
    let mut c = vec![0xf800_101f, 0x0101_0101];
    c.extend(top_kill());
    assert_eq!(
        refusal(&c),
        "SCC of a per-lane mask: an export before the branch (design note W3)"
    );
    // A message after the branch.
    let mut c = top_kill();
    c.insert(7, 0xbf90_0003);
    c[5] = 0xbf84_0007;
    assert_eq!(
        refusal(&c),
        "SCC of a per-lane mask: a call, return or message after the branch (design note W3)"
    );
    // SCC written in another block: `s_branch +0` splits the block before the branch.
    let mut c = top_kill();
    c.insert(5, 0xbf82_0000);
    assert_eq!(
        refusal(&c),
        "SCC of a per-lane mask (a whole-wave reduction; design note W3)"
    );
    // The test in a loop: `L: kill; s_wqm_b64 exec, s[2:3]; s_add_u32 s4, s4, 1;
    // s_cmp_lt_u32 s4, 3; s_cbranch_scc1 L; ...`.
    let mut c = vec![
        LIVE,
        WQM_EXEC,
        KILL_TEST,
        AND_VCC,
        ANDN2_LIVE,
        0xbf84_0009,
        WQM_LIVE,
        0x8004_8104,
        0xbf0a_8304,
        0xbf85_fff8,
        MOV_V1,
        EXEC_LIVE,
    ];
    c.extend(EXP_DONE);
    c.push(END);
    c.extend(EXIT);
    assert_eq!(
        refusal(&c),
        "SCC of a per-lane mask at a branch in a loop (design note W3)"
    );
    // Under per-lane control flow: `v_cmp_lt_f32 vcc, v0, v1; s_and_saveexec_b64 s[16:17],
    // vcc; s_cbranch_execz J; kill test; s_cbranch_scc0 J; v_mov_b32 v1, 1.0; J: s_or_b64
    // exec, exec, s[16:17]; exp; s_endpgm`. (A kill whose other side is an exit block is
    // refused earlier there, by rule R-h.)
    let mut c = vec![
        LIVE,
        0x7c02_0300,
        0xbe90_246a,
        0xbf88_0005,
        KILL_TEST,
        AND_VCC,
        ANDN2_LIVE,
        0xbf84_0001,
        MOV_V1,
        0x88fe_107e,
    ];
    c.extend(EXP_DONE);
    c.push(END);
    assert_eq!(
        refusal(&c),
        "SCC of a per-lane mask under per-lane control flow (design note W3)"
    );
}

/// Review 2: CMPX shrinks EXEC after a saved copy. That copy is no longer a
/// subset of EXEC. Reusing the stale relation resurrects pixels on the forced side.
#[test]
fn cmpx_invalidates_saved_exec_subsets() {
    for (name, cmp) in [
        ("v_cmpsx_lt_f32_e32", vec![0x7ca2_0300]),
        ("v_cmpsx_lt_f32_e64", vec![0xd0a2_006a, 0x0002_0300]),
        ("v_cmpx_lt_f32_e32", vec![0x7c22_0300]),
        ("v_cmpx_lt_f32_e64", vec![0xd022_006a, 0x0002_0300]),
    ] {
        for scc1 in [false, true] {
            // Every comparison is false, with varying inputs. All export components
            // have been initialized. Hardware clears EXEC and takes the exit.
            let mut c = vec![MOV_V1, LIVE];
            c.extend(&cmp);
            c.push(0x8a86_6a7e); // s_andn2_b64 s[6:7], exec, vcc
            let live = [0x8afe_6a02, EXP_DONE[0], EXP_DONE[1], END];
            if scc1 {
                c.push(0xbf85_0004);
                c.extend(EXIT);
                c.extend(live);
            } else {
                c.push(0xbf84_0004);
                c.extend(live);
                c.extend(EXIT);
            }
            let p = Program::build(&c, Kind::Shader).unwrap();
            assert!(opgpu_gcn::disasm::disasm(&p.insts[2].1).starts_with(name));
            let mut w = wave(u64::MAX, 0, |_| false);
            for l in 0..LANES {
                w.vgpr[0][l] = (2.0 + l as f32).to_bits();
            }
            let (done, r) = support::run_interp(w.clone(), Regions::default(), &p);
            let o = r.unwrap();
            assert_eq!(done.exec, 0, "{name}, scc1={scc1}");
            assert!(o.exports.iter().all(|e| e.exec == 0));
            // Execute the side translation would force, without running a bad
            // module on a GPU: this resurrects every lane and exports real color.
            let mut forced = c.clone();
            forced[3 + cmp.len()] = if scc1 { 0xbf82_0004 } else { 0xbf80_0000 };
            let forced = Program::build(&forced, Kind::Shader).unwrap();
            let (done, r) = support::run_interp(w, Regions::default(), &forced);
            assert_eq!(done.exec, u64::MAX);
            assert!(r
                .unwrap()
                .exports
                .iter()
                .any(|e| e.exec == u64::MAX
                    && e.data.iter().all(|rgba| *rgba == [1.0f32.to_bits(); 4])));
            assert_eq!(
                refusal(&c),
                "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an \
                 export or memory access after the branch (design note W3)",
                "{name}, scc1={scc1}"
            );
        }
    }
}

/// Either half of a 64-bit fact may be overwritten, as may the kill mask or a
/// non-VCC scalar carry destination. Test every kind after the SCC branch.
#[test]
fn unmodelled_scalar_writes_cannot_keep_dead_lane_facts() {
    for extra in [
        vec![0xbe82_0381],              // s_mov_b32 s2, 1
        vec![0xbe83_0381],              // s_mov_b32 s3, 1
        vec![0xbe82_0481],              // s_mov_b64 s[2:3], 1
        vec![0xd24a_0200, 0x0002_0300], // v_add_i32 v0, s[2:3], v0, v1
        vec![0xbe82_3080],              // s_movreld_b32 s2, 0 (indirect destination)
    ] {
        for scc1 in [false, true] {
            let c = continuation(&extra, scc1);
            assert_eq!(
                refusal(&c),
                "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an \
                 export or memory access after the branch (design note W3)"
            );
        }
    }
    // Outside WQM, changing either half of the kill mask ends every killed fact.
    for write in [0xbeea_0380, 0xbeeb_0380, 0x4a00_0300] {
        let mut c = plain_kill();
        c.insert(4, write); // VCC low/high move, or VOP2 carry-out to VCC
        c[3] = 0xbf84_0006;
        assert_eq!(
            refusal(&c),
            "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an \
             export or memory access after the branch (design note W3)"
        );
    }
}

/// Compare masks are exactly zero in inactive lanes, including a scalar destination
/// other than VCC. Keep this positive transfer when the old EXEC is already safe.
#[test]
fn cmpx_with_dead_exec_keeps_the_zero_fact() {
    for cmp in [
        vec![0x7ca2_0300],
        vec![0xd022_0002, 0x0002_0300],
        vec![0xd0a2_0002, 0x0002_0300],
    ] {
        for scc1 in [false, true] {
            let c = continuation(&cmp, scc1);
            let p = Program::build(&c, Kind::Shader).unwrap();
            let mut abi = StateAbi::default();
            abi.image_quads = true;
            let words = compile_with(&p, &mut abi, &support::options()).unwrap();
            support::spirv_val("CMPX with dead EXEC", &words).unwrap();
        }
    }
}

#[test]
fn either_exec_half_write_ends_the_zero_fact() {
    for write in [0xbefe_0381, 0xbeff_0381] {
        // s_mov_b32 exec_lo/hi, 1
        for scc1 in [false, true] {
            let mut c = continuation(&[], scc1);
            let at = c.iter().position(|&w| w == EXEC_LIVE).unwrap();
            c[at] = write;
            assert_eq!(
                refusal(&c),
                "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an \
                 export or memory access after the branch (design note W3)"
            );
        }
    }
}

// Scalar loads after the branch with a proof that they cannot fault (research note
// `docs/research/s35-scc-smem.md`). Base registers start at s4, clear of the kill's
// masks in s[2:3] and VCC.

const SCALAR_MEMORY: &str = "SCC of a per-lane mask: a scalar memory access after the branch may fault with EXEC zero (design note W3)";

/// `s_load_dword*` (`buffer` false) or `s_buffer_load_dword*` of `words` dwords into
/// `s[dst..]` from base `s[base..]`, immediate dword offset `off`.
fn smrd(buffer: bool, words: u32, dst: u32, base: u32, off: u32) -> u32 {
    let op = words.trailing_zeros() + if buffer { 8 } else { 0 };
    0xc000_0100 | op << 22 | dst << 15 | (base / 2) << 9 | off
}

/// The same with the byte offset in SGPR `off`.
fn smrd_sgpr(buffer: bool, words: u32, dst: u32, base: u32, off: u32) -> u32 {
    smrd(buffer, words, dst, base, 0) & !0x1ff | off
}

/// `before` ahead of the kill, `after` on its continuation; for SCC1 the exit comes first.
fn around(before: &[u32], after: &[u32], scc1: bool) -> Vec<u32> {
    before
        .iter()
        .copied()
        .chain(continuation(after, scc1))
        .collect()
}

/// The dword offset of the first occurrence of `word` in `code`.
fn at(code: &[u32], word: u32) -> usize {
    code.iter().position(|&w| w == word).unwrap()
}

fn admitted(name: &str, code: &[u32], proven: &[usize]) {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut abi = StateAbi::default();
    abi.image_quads = true;
    abi.scalar_loads = proven.iter().copied().collect();
    let words =
        compile_with(&p, &mut abi, &support::options()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    support::spirv_val(name, &words).unwrap();
}

fn refusal_with(code: &[u32], proven: &[usize]) -> &'static str {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut abi = StateAbi::default();
    abi.image_quads = true;
    abi.scalar_loads = proven.iter().copied().collect();
    match compile_with(&p, &mut abi, &support::options()) {
        Err(CompileError::Unsupported { why, .. }) => why,
        r => panic!("{code:x?}: {:?}", r.map(|w| w.len())),
    }
}

#[test]
fn covered_scalar_loads_after_the_branch_are_admitted() {
    for scc1 in [false, true] {
        for buffer in [false, true] {
            for words in [1, 2, 4, 8, 16] {
                let first = smrd(buffer, words, 32, 4, 3);
                // The same load, its last dword alone, and a sub-range of it.
                let mut later = vec![first, smrd(buffer, 1, 60, 4, 3 + words - 1)];
                if words > 1 {
                    later.push(smrd(buffer, words / 2, 60, 4, 3 + words / 2));
                }
                for l in later {
                    let name = format!("covered buffer={buffer} x{words} scc1={scc1}");
                    admitted(&name, &around(&[first], &[l], scc1), &[]);
                    // Behind an EXEC clear and on one arm of a scalar branch.
                    admitted(
                        &name,
                        &around(&[first], &[0xbefe_0480, 0xbf06_8000, 0xbf85_0001, l], scc1),
                        &[],
                    );
                    // Covered by a load between the SCC producer and its branch.
                    let mut c = continuation(&[l], scc1);
                    c.insert(5, first);
                    admitted(&name, &c, &[]);
                }
            }
            // The byte offset in an unchanged SGPR.
            let first = smrd_sgpr(buffer, 4, 32, 4, 12);
            admitted(
                "covered sgpr offset",
                &around(&[first], &[smrd_sgpr(buffer, 2, 60, 4, 12)], scc1),
                &[],
            );
            // A covered load is itself a cover for a later one.
            let first = smrd(buffer, 4, 32, 4, 0);
            admitted(
                "covered chain",
                &around(
                    &[first],
                    &[smrd(buffer, 2, 40, 4, 0), smrd(buffer, 1, 41, 4, 1)],
                    scc1,
                ),
                &[],
            );
        }
    }
}

#[test]
fn uncovered_scalar_loads_keep_the_named_refusal() {
    for scc1 in [false, true] {
        for buffer in [false, true] {
            let first = smrd(buffer, 2, 32, 4, 4);
            let cases: Vec<(&str, Vec<u32>)> = vec![
                // A dword past the covered range, and one before it.
                ("past", around(&[first], &[smrd(buffer, 1, 60, 4, 6)], scc1)),
                (
                    "before",
                    around(&[first], &[smrd(buffer, 1, 60, 4, 3)], scc1),
                ),
                (
                    "wider",
                    around(&[first], &[smrd(buffer, 4, 60, 4, 4)], scc1),
                ),
                // Another base, and the other form on the same base.
                ("base", around(&[first], &[smrd(buffer, 1, 60, 8, 4)], scc1)),
                (
                    "form",
                    around(&[first], &[smrd(!buffer, 1, 60, 4, 4)], scc1),
                ),
                // The base rewritten after the cover: s_mov_b32 s5, 0 (s_load base
                // high word; V# word 1) after the kill, or s7 for the V# only.
                (
                    "base written",
                    around(&[first], &[0xbe85_0380, smrd(buffer, 1, 60, 4, 4)], scc1),
                ),
                // The cover's destination overwrote its own base.
                (
                    "own base",
                    around(
                        &[smrd(buffer, 2, 4, 4, 4)],
                        &[smrd(buffer, 1, 60, 4, 4)],
                        scc1,
                    ),
                ),
                // The cover on one arm only: s_cmp_eq_u32 s0, 0; s_cbranch_scc1 +1;
                // load; then the kill.
                (
                    "one arm",
                    around(
                        &[0xbf06_8000, 0xbf85_0001, first],
                        &[smrd(buffer, 1, 60, 4, 4)],
                        scc1,
                    ),
                ),
                // The offset SGPR written between the two loads.
                (
                    "offset written",
                    around(
                        &[smrd_sgpr(buffer, 2, 32, 4, 12)],
                        &[0xbe8c_0380, smrd_sgpr(buffer, 1, 60, 4, 12)],
                        scc1,
                    ),
                ),
                // An immediate cover for an SGPR-offset load.
                (
                    "offset kind",
                    around(&[first], &[smrd_sgpr(buffer, 1, 60, 4, 12)], scc1),
                ),
                // A cover after the kill on one scalar arm only.
                (
                    "later arm",
                    around(
                        &[],
                        &[0xbf06_8000, 0xbf85_0001, first, smrd(buffer, 1, 60, 4, 4)],
                        scc1,
                    ),
                ),
            ];
            // (No interpreter run: the covers before the kill read unmapped memory.)
            for (name, c) in cases {
                assert_eq!(
                    refusal_with(&c, &[]),
                    SCALAR_MEMORY,
                    "{name} buffer={buffer}"
                );
            }
        }
    }
    // A cover inside a per-lane EXEC arm before the kill: lanes outside EXEC skip it.
    // v_cmp_lt_f32 vcc, v0, v1; s_and_saveexec_b64 s[16:17], vcc; s_cbranch_execz +1;
    // load; s_or_b64 exec, exec, s[16:17]; then the kill.
    let first = smrd(false, 2, 32, 4, 4);
    let c = around(
        &[0x7c02_0300, 0xbe90_246a, 0xbf88_0001, first, 0x88fe_107e],
        &[smrd(false, 1, 60, 4, 4)],
        false,
    );
    assert_eq!(refusal_with(&c, &[]), SCALAR_MEMORY);
}

#[test]
fn draw_validated_scalar_loads_are_admitted() {
    for scc1 in [false, true] {
        for buffer in [false, true] {
            let load = smrd(buffer, 8, 32, 4, 9);
            let c = continuation(&[load], scc1);
            let o = at(&c, load);
            assert_eq!(refusal_with(&c, &[]), SCALAR_MEMORY);
            // Another offset's proof does not apply.
            assert_eq!(refusal_with(&c, &[o + 1]), SCALAR_MEMORY);
            admitted("validated", &c, &[o]);
            // A validated load covers a later one on its registers.
            let c = continuation(&[load, smrd(buffer, 1, 60, 4, 10)], scc1);
            admitted("validated cover", &c, &[at(&c, load)]);
        }
    }
}

#[test]
fn unproven_scalar_loads_are_listed_with_their_sources() {
    // s_load_dwordx2 s[4:5], s[0:1], 0 (a pointer from wave start); the kill; then a
    // load through it, one covered by the first, and one from wave-start registers.
    let ptr = smrd(false, 2, 4, 0, 0);
    let a = smrd(false, 1, 40, 4, 2);
    let b = smrd(false, 2, 32, 0, 0);
    let d = smrd_sgpr(true, 1, 41, 8, 12);
    let c = around(&[ptr], &[a, b, d], false);
    let p = Program::build(&c, Kind::Shader).unwrap();
    let branch = c.iter().position(|&w| w >> 16 == 0xbf84).unwrap();
    let got = opgpu_gcn_spirv::unproven_scalar_loads(&p, branch, &|_| false).unwrap();
    let text: Vec<String> = got.iter().map(|(o, t)| format!("{o}: {t}")).collect();
    assert_eq!(
        text,
        [
            format!(
                "{}: s_load_dword base=s[4:5] base_src=s_load_dwordx2@0 off=imm:2",
                at(&c, a)
            ),
            format!(
                "{}: s_buffer_load_dword base=s[8:11] base_src=entry off=s12 off_src=entry",
                at(&c, d)
            ),
        ],
        "{text:#?}"
    );
    // With the first one validated, only the buffer load is left.
    let got = opgpu_gcn_spirv::unproven_scalar_loads(&p, branch, &|o| o == at(&c, a)).unwrap();
    assert_eq!(got.len(), 1);
    // Not the end of a block with a branch.
    assert!(opgpu_gcn_spirv::unproven_scalar_loads(&p, 1, &|_| false).is_none());
}

#[test]
fn scalar_load_sites_are_the_loads_after_a_bitwise_scc_branch() {
    let ptr = smrd(false, 2, 4, 0, 0);
    let a = smrd(false, 1, 40, 4, 2);
    let c = around(&[ptr], &[a], false);
    let p = Program::build(&c, Kind::Shader).unwrap();
    assert_eq!(
        opgpu_gcn_spirv::scc_scalar_load_sites(&p),
        std::collections::BTreeSet::from([at(&c, a)])
    );
    // A wave-uniform `s_cmp` branch: no site, also for a load after it.
    let c = [0xbf06_8000, 0xbf85_0001, a, a, END];
    let p = Program::build(&c, Kind::Shader).unwrap();
    assert!(opgpu_gcn_spirv::scc_scalar_load_sites(&p).is_empty());

    // SMRD operations without a load/no-fault contract cannot use draw proofs.
    for extra in [&[][..], &[0xc780_0100][..]] {
        let c = continuation(extra, false); // s_memtime for the second case
        let p = Program::build(&c, Kind::Shader).unwrap();
        assert!(opgpu_gcn_spirv::scc_scalar_load_sites(&p).is_empty());
    }

    // A prior load covers the continuation: discovery has nothing to prove.
    let c = around(&[a], &[a], false);
    let p = Program::build(&c, Kind::Shader).unwrap();
    assert!(opgpu_gcn_spirv::scc_scalar_load_sites(&p).is_empty());

    // A statically covered load is excluded even when another load needs proof.
    let b = smrd(false, 1, 42, 4, 3);
    let c = around(&[a], &[a, b], false);
    let p = Program::build(&c, Kind::Shader).unwrap();
    assert_eq!(
        opgpu_gcn_spirv::scc_scalar_load_sites(&p),
        std::collections::BTreeSet::from([at(&c, b)])
    );
}

#[test]
fn out_of_range_scalar_load_bases_keep_a_named_refusal_even_with_draw_proof() {
    let why =
        "SCC of a per-lane mask: scalar load base register span out of range (design note W3)";
    for scc1 in [false, true] {
        for buffer in [false, true] {
            let first_invalid = if buffer { 102 } else { 104 };
            for base in (first_invalid..=126).step_by(2) {
                for words in [1, 2, 4, 8, 16] {
                    let load = smrd(buffer, words, 40, base, 0);
                    let c = continuation(&[load], scc1);
                    assert_eq!(refusal_with(&c, &[]), why);
                    // A draw-time proof must not bypass register validation.
                    assert_eq!(refusal_with(&c, &[at(&c, load)]), why);
                    let p = Program::build(&c, Kind::Shader).unwrap();
                    assert!(opgpu_gcn_spirv::scc_scalar_load_sites(&p).is_empty());
                }
            }
            // The final complete SGPR address span remains usable.
            let load = smrd(buffer, 1, 40, first_invalid - 2, 0);
            let c = continuation(&[load], scc1);
            admitted("last complete scalar base span", &c, &[at(&c, load)]);
        }
    }
}

/// A covered load after the kill feeds the export on live lanes; all-dead waves run it
/// on the host (mapped, the same value) where the interpreter exits.
#[test]
fn covered_loads_agree_with_the_interpreter() {
    let mut mem = Regions::default();
    mem.map(0x10000, 64);
    for (k, b) in mem.0.get_mut(&0x10000).unwrap()[..64]
        .iter_mut()
        .enumerate()
    {
        *b = (k as u8).wrapping_mul(37) | 0x40;
    }
    for buffer in [false, true] {
        for scc1 in [false, true] {
            // Load s[32:35]; on the continuation reload s33 from its own word and export
            // it (v_mov_b32 v1, s33 instead of 1.0).
            let mut c = around(
                &[smrd(buffer, 4, 32, 4, 0)],
                &[smrd(buffer, 1, 33, 4, 1)],
                scc1,
            );
            let k = at(&c, MOV_V1);
            c[k] = 0x7e02_0221;
            let p = Program::build(&c, Kind::Shader).unwrap();
            let cases: [(&str, Box<dyn Fn(usize) -> bool>); 4] = [
                ("all live", Box::new(|_| false)),
                ("odd quads dead", Box::new(|l| (l / 4) % 2 == 1)),
                ("one live lane", Box::new(|l| l != 37)),
                ("all dead", Box::new(|_| true)),
            ];
            for (name, dead) in &cases {
                let name = format!("covered load buffer={buffer} scc1={scc1} {name}");
                let mut w = wave(u64::MAX, 0, dead);
                // s[4:5] a pointer, or s[4:7] a V# of 64 bytes, stride 0.
                w.sgpr[4] = 0x10000;
                w.sgpr[5] = 0;
                w.sgpr[6] = 64;
                w.sgpr[7] = 0;
                let mut abi = StateAbi::for_wave(&w);
                abi.image_quads = true;
                let words = compile_with(&p, &mut abi, &support::options())
                    .unwrap_or_else(|e| panic!("{name}: {e:?}"));
                support::spirv_val(&name, &words).unwrap();
                let vk = support::gpu();
                let (wf, r) = support::run_interp(w.clone(), mem.clone(), &p);
                let o = r.unwrap_or_else(|e| panic!("{name}: interpreter {e:?}"));
                let run = support::run_mem(&vk, &words, &w, &mem).unwrap();
                support::compare(&run.out, &abi.spread, &wf, &o, support::nan_mode())
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
    }
}
