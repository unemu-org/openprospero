// SPDX-License-Identifier: BSD-2-Clause
//! Counted uniform loops before the dispatch watchdog (chapter 09 amendments
//! 2026-12-09 "counted uniform loops before the watchdog" and 2026-12-10
//! "further exits", S35 ln30, research note `s35-loops.md`).
//!
//! Until the GPU watchdog (op-3yj.4) exists, a graphics shader loop is
//! admitted only with a static termination proof. [`counted_loops`] admits a
//! loop when all of the following hold:
//!
//! - It is the natural loop of a single back edge.
//! - It contains no other loop and no call.
//! - One of its exits is counted: a branch on the SCC of an `s_cmp_*` of one
//!   SGPR (the counter) with a constant, or an EXEC test that empties EXEC
//!   exactly when that compare fails ([`exec_exit`]). Further exits are
//!   allowed (amendment 2026-12-10); they only end the loop earlier.
//! - Inside the loop the counter is written once, by a constant step
//!   (`s_add`/`s_sub` with a constant, `s_addk_i32`), in a block that runs on
//!   every iteration.
//! - On every path into the loop the counter holds a constant (`s_mov_b32`).
//!
//! The trip count is then a constant, computed here with the ISA's 32-bit
//! wrapping arithmetic, and must not exceed [`MAX_LOOP_TRIPS`]. SGPRs are
//! wave-wide, so the counter, the test and the trip count are the same in
//! every lane and in every host invocation. Every other loop keeps
//! `skipped_graphics_loop`.

use opgpu_gcn::{
    cfg::{exec::scalar_writes, BlockId, Cond, Graph, Kind, Program, Terminator},
    decode::{Body, Instruction},
    operand::Operand,
};

/// Most iterations a counted loop may run. A bound on the host work one loop
/// can add, not a hardware limit; the longest ln30 loop runs 1,024 times.
pub(crate) const MAX_LOOP_TRIPS: u32 = 4096;

/// Whether every loop of `p` is a counted uniform loop (module docs). `Err`
/// names the first rule that failed, for logs; the draw refusal is
/// `skipped_graphics_loop` in every case.
pub(crate) fn counted_loops(p: &Program) -> Result<(), &'static str> {
    counted_loop_set(p).map(|_| ())
}

/// A proven loop: its back edge and the scalar registers its body writes
/// (`scalar_writes` bits; the loop has no call).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CountedLoop {
    pub latch: BlockId,
    pub header: BlockId,
    pub writes: u128,
}

/// [`counted_loops`], with every loop it proved.
pub(crate) fn counted_loop_set(p: &Program) -> Result<Vec<CountedLoop>, &'static str> {
    let g = Graph::of(p);
    if g.retreating.is_empty() {
        return Ok(Vec::new());
    }
    if p.kind != Kind::Shader {
        return Err("loop in a subroutine");
    }
    let mut headers: Vec<BlockId> = g.retreating.iter().map(|&(_, h)| h).collect();
    headers.sort_unstable();
    headers.dedup();
    if headers.len() != g.retreating.len() {
        return Err("loop with several back edges");
    }
    let mut out = Vec::new();
    for &(latch, header) in &g.retreating {
        if !g.dominates(header, latch) {
            return Err("irreducible loop");
        }
        let writes = counted(p, &g, header, latch, &headers)?;
        out.push(CountedLoop {
            latch,
            header,
            writes,
        });
    }
    Ok(out)
}

/// The counter's value at the loop's entry, in the lattice of a single-register
/// constant propagation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Known(u32),
    Unknown,
}

fn join(a: Option<Value>, b: Option<Value>) -> Option<Value> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(x), Some(y)) if x == y => Some(x),
        _ => Some(Value::Unknown),
    }
}

fn counter_code(o: Operand) -> Option<u32> {
    match o {
        Operand::Sgpr(n) if n < 104 => Some(u32::from(n)),
        Operand::VccLo => Some(106),
        Operand::VccHi => Some(107),
        _ => None,
    }
}

fn constant(o: Operand) -> Option<u32> {
    match o {
        Operand::Int(k) => Some(i32::from(k) as u32),
        Operand::Literal(v) => Some(v),
        _ => None,
    }
}

/// `s_mov_b32 c, constant`.
fn initial(i: &Instruction, c: u32) -> Option<u32> {
    match i.body {
        Body::Sop1 { sdst, ssrc0 } if i.name() == "s_mov_b32" && counter_code(sdst) == Some(c) => {
            constant(ssrc0)
        }
        _ => None,
    }
}

/// `c = c + k`, `c = c - k` (wrapping), as the step function.
fn step(i: &Instruction, c: u32) -> Option<impl Fn(u32) -> u32> {
    let (add, k) = match i.body {
        Body::Sop2 { sdst, ssrc0, ssrc1 } if counter_code(sdst) == Some(c) => {
            match (
                i.name(),
                counter_code(ssrc0) == Some(c),
                counter_code(ssrc1) == Some(c),
            ) {
                ("s_add_i32" | "s_add_u32", true, false) => (true, constant(ssrc1)?),
                ("s_add_i32" | "s_add_u32", false, true) => (true, constant(ssrc0)?),
                ("s_sub_i32" | "s_sub_u32", true, false) => (false, constant(ssrc1)?),
                _ => return None,
            }
        }
        Body::Sopk { sdst, simm16, .. }
            if i.name() == "s_addk_i32" && counter_code(sdst) == Some(c) =>
        {
            (true, simm16 as i16 as i32 as u32)
        }
        _ => return None,
    };
    Some(move |v: u32| {
        if add {
            v.wrapping_add(k)
        } else {
            v.wrapping_sub(k)
        }
    })
}

/// `s_cmp_<op>_<i32|u32>` of the counter and a constant: the counter's code
/// and the SCC as a function of the counter's value.
fn compare(i: &Instruction) -> Option<(u32, impl Fn(u32) -> bool)> {
    let Body::Sopc { ssrc0, ssrc1 } = i.body else {
        return None;
    };
    let name = i.name();
    let op = name.strip_prefix("s_cmp_")?;
    let (op, signed) = match op.rsplit_once('_')? {
        (op, "i32") => (op, true),
        (op, "u32") => (op, false),
        _ => return None,
    };
    // `swap`: the counter is the second operand.
    let (c, k, swap) = match (
        counter_code(ssrc0),
        constant(ssrc1),
        counter_code(ssrc1),
        constant(ssrc0),
    ) {
        (Some(c), Some(k), _, _) => (c, k, false),
        (_, _, Some(c), Some(k)) => (c, k, true),
        _ => return None,
    };
    let order = move |a: u32, b: u32| {
        if signed {
            (a as i32).cmp(&(b as i32))
        } else {
            a.cmp(&b)
        }
    };
    use std::cmp::Ordering::*;
    let test: fn(std::cmp::Ordering) -> bool = match op {
        "eq" => |o| o == Equal,
        "lg" => |o| o != Equal,
        "gt" => |o| o == Greater,
        "ge" => |o| o != Less,
        "lt" => |o| o == Less,
        "le" => |o| o != Greater,
        _ => return None,
    };
    Some((c, move |v: u32| {
        test(if swap { order(k, v) } else { order(v, k) })
    }))
}

/// A loop exit that ends the loop when the counter test fails: the counter, the
/// test as a function of the counter's value, the SCC value that takes the exit,
/// and the test's offset.
struct CountedExit<F> {
    test_at: usize,
    counter: u32,
    scc: F,
    exit_on: bool,
}

/// A branch on the SCC of the block's last SCC write, a counter test.
fn scc_exit(
    p: &Program,
    block: BlockId,
    target: BlockId,
) -> Result<CountedExit<impl Fn(u32) -> bool>, &'static str> {
    let exit_on = match p.blocks[block].term {
        Terminator::Branch {
            cond: cond @ (Cond::Scc0 | Cond::Scc1),
            taken,
            fall,
        } if taken != fall => (taken == target) == (cond == Cond::Scc1),
        _ => return Err("loop exit not on SCC"),
    };
    let insts = &p.insts[p.blocks[block].insts.clone()];
    let (test_at, test) = insts
        .iter()
        .rev()
        .find(|(_, i)| scalar_writes(i).scc)
        .ok_or("loop exit SCC from another block")?;
    let (counter, scc) = compare(test).ok_or("loop exit is not a counter test")?;
    Ok(CountedExit {
        test_at: *test_at,
        counter,
        scc,
        exit_on,
    })
}

const EXEC_BITS: u128 = 3 << 126;

/// The 64-bit register pair `o` starts (VCC or an even SGPR pair), as write bits.
fn pair(o: Operand) -> Option<u128> {
    match o {
        Operand::VccLo => Some(3 << 106),
        Operand::Sgpr(n) if n % 2 == 0 && n < 103 => Some(3 << n),
        _ => None,
    }
}

/// An EXEC test that empties EXEC exactly when the counter test fails (chapter
/// 09 amendment 2026-12-10), as compilers emit for a counted loop with per-lane
/// exits. In the exit block, with E the EXEC of the whole chain:
///
/// ```text
/// s_cmp_<op>_<i32|u32> counter, k          SCC  = test(counter)
/// s_cselect_b64 Y, exec|-1, 0              Y    = SCC ? E (or ~0) : 0
/// s_orn2_b64 X, Y, exec                    X    = Y | ~E
/// s_and_b64 exec, exec, X                  EXEC = E & X = SCC ? E : 0
/// s_cbranch_execz EXIT                     (or s_cbranch_execnz with EXIT as the fall)
/// ```
///
/// Other instructions may stand between them if they write neither EXEC nor
/// the pair the next step reads; SCC must come from the `s_cmp` (no SCC write
/// between it and the `s_cselect`). When the test fails EXEC is 0 and the exit
/// is taken; when it holds EXEC keeps its value, and an EXEC that was already
/// empty only leaves the loop earlier.
fn exec_exit(
    p: &Program,
    block: BlockId,
    target: BlockId,
) -> Result<CountedExit<impl Fn(u32) -> bool>, &'static str> {
    const NOT_COUNTED: &str = "loop exit EXEC test is not a counter test";
    match p.blocks[block].term {
        Terminator::Branch {
            cond: Cond::Execz,
            taken,
            fall,
        } if taken == target && fall != target => {}
        Terminator::Branch {
            cond: Cond::Execnz,
            taken,
            fall,
        } if fall == target && taken != target => {}
        _ => return Err("loop exit not on SCC"),
    }
    let insts = &p.insts[p.blocks[block].insts.clone()];
    let body = &insts[..insts.len() - 1];
    let writes = |i: &Instruction| scalar_writes(i).regs;
    // The last EXEC write: `s_and_b64 exec, exec, X`.
    let and_at = body
        .iter()
        .rposition(|(_, i)| writes(i) & EXEC_BITS != 0)
        .ok_or(NOT_COUNTED)?;
    let x = match body[and_at].1.body {
        Body::Sop2 {
            sdst: Operand::ExecLo,
            ssrc0,
            ssrc1,
        } if body[and_at].1.name() == "s_and_b64" => match (ssrc0, ssrc1) {
            (Operand::ExecLo, x) | (x, Operand::ExecLo) => pair(x).ok_or(NOT_COUNTED)?,
            _ => return Err(NOT_COUNTED),
        },
        _ => return Err(NOT_COUNTED),
    };
    // The last write of X before it: `s_orn2_b64 X, Y, exec`.
    let orn2_at = body[..and_at]
        .iter()
        .rposition(|(_, i)| writes(i) & (x | EXEC_BITS) != 0)
        .ok_or(NOT_COUNTED)?;
    let y = match body[orn2_at].1.body {
        Body::Sop2 {
            sdst,
            ssrc0,
            ssrc1: Operand::ExecLo,
        } if body[orn2_at].1.name() == "s_orn2_b64" && pair(sdst) == Some(x) => {
            pair(ssrc0).ok_or(NOT_COUNTED)?
        }
        _ => return Err(NOT_COUNTED),
    };
    // The last write of Y before it: `s_cselect_b64 Y, exec|-1, 0`.
    let cselect_at = body[..orn2_at]
        .iter()
        .rposition(|(_, i)| writes(i) & (y | EXEC_BITS) != 0)
        .ok_or(NOT_COUNTED)?;
    match body[cselect_at].1.body {
        Body::Sop2 {
            sdst,
            ssrc0: Operand::ExecLo | Operand::Int(-1),
            ssrc1: Operand::Int(0),
        } if body[cselect_at].1.name() == "s_cselect_b64" && pair(sdst) == Some(y) => {}
        _ => return Err(NOT_COUNTED),
    }
    // The SCC it selects on: the last SCC write before it, the counter test.
    let (test_at, test) = body[..cselect_at]
        .iter()
        .rev()
        .find(|(_, i)| scalar_writes(i).scc)
        .ok_or(NOT_COUNTED)?;
    let (counter, scc) = compare(test).ok_or(NOT_COUNTED)?;
    Ok(CountedExit {
        test_at: *test_at,
        counter,
        scc,
        exit_on: false,
    })
}

/// The proof for one loop; on success, the scalar registers its body writes
/// (`scalar_writes` bits).
fn counted(
    p: &Program,
    g: &Graph,
    header: BlockId,
    latch: BlockId,
    headers: &[BlockId],
) -> Result<u128, &'static str> {
    // The natural loop: the header and every block that reaches the latch
    // without passing the header.
    let mut body = vec![false; p.blocks.len()];
    body[header] = true;
    let mut pending = vec![latch];
    while let Some(b) = pending.pop() {
        if !body[b] {
            body[b] = true;
            pending.extend(g.preds[b].iter().copied());
        }
    }
    let blocks: Vec<BlockId> = (0..p.blocks.len()).filter(|&b| body[b]).collect();
    if headers.iter().any(|&h| h != header && body[h]) {
        return Err("nested loop");
    }
    let mut exits = Vec::new();
    for &b in &blocks {
        match p.blocks[b].term {
            Terminator::Call { .. } => return Err("call in a loop"),
            Terminator::End => return Err("program end in a loop"),
            ref term => {
                let mut succs = term.successors();
                succs.dedup();
                exits.extend(succs.into_iter().filter(|&s| !body[s]).map(|s| (b, s)));
            }
        }
    }
    let mut written = 0u128;
    for &b in &blocks {
        for (_, i) in &p.insts[p.blocks[b].insts.clone()] {
            written |= scalar_writes(i).regs;
        }
    }
    if exits.is_empty() {
        return Err("loop without an exit");
    }
    // One exit must be counted (chapter 09 amendments 2026-12-09 and
    // 2026-12-10); further exits only end the loop earlier. The first failure
    // is the reason a loop with no counted exit gives.
    let mut first = None;
    for &(block, target) in &exits {
        let proof = match scc_exit(p, block, target) {
            Ok(e) => counted_trips(p, g, header, latch, &body, &blocks, block, e),
            Err("loop exit not on SCC") => match exec_exit(p, block, target) {
                Ok(e) => counted_trips(p, g, header, latch, &body, &blocks, block, e),
                Err(why) => Err(why),
            },
            Err(why) => Err(why),
        };
        match proof {
            Ok(()) => return Ok(written),
            Err(why) => {
                first.get_or_insert(why);
            }
        }
    }
    Err(first.expect("a loop with exits"))
}

/// Whether the counted exit `e` of `exit_block` ends the loop within
/// [`MAX_LOOP_TRIPS`] iterations.
#[allow(clippy::too_many_arguments)]
fn counted_trips(
    p: &Program,
    g: &Graph,
    header: BlockId,
    latch: BlockId,
    body: &[bool],
    blocks: &[BlockId],
    exit_block: BlockId,
    e: CountedExit<impl Fn(u32) -> bool>,
) -> Result<(), &'static str> {
    let CountedExit {
        test_at,
        counter,
        scc,
        exit_on,
    } = e;
    let bit = 1u128 << counter;
    // Inside the loop the counter has one write: the constant step.
    let mut steps = Vec::new();
    for &b in blocks {
        for (at, i) in &p.insts[p.blocks[b].insts.clone()] {
            if scalar_writes(i).regs & bit != 0 {
                steps.push((b, *at, i));
            }
        }
    }
    let [(step_block, step_at, step_inst)] = steps[..] else {
        return Err("loop counter without a single step");
    };
    let next = step(step_inst, counter).ok_or("loop counter step is not a constant add")?;
    // Both run on every iteration: they dominate the latch (no inner loop).
    if !g.dominates(exit_block, latch) || !g.dominates(step_block, latch) {
        return Err("loop counter test or step not on every iteration");
    }
    let test_first = if step_block == exit_block {
        // In one block the step must come first: the step (`s_add`, `s_sub`,
        // `s_addk`) writes SCC, so a test before it is not the block's last
        // SCC write and `scc_exit` never finds it. The EXEC form reads SCC
        // only up to its `s_cselect`, so there a step after the test is
        // possible, and it is the next iteration's.
        test_at < step_at
    } else if g.dominates(step_block, exit_block) {
        false
    } else if g.dominates(exit_block, step_block) {
        true
    } else {
        return Err("loop counter test and step unordered");
    };
    let start = entry_value(p, g, header, body, counter)?;
    // Run the counter; exit when the SCC selects the exit edge.
    let mut v = start;
    for _ in 0..=MAX_LOOP_TRIPS {
        if test_first {
            if scc(v) == exit_on {
                return Ok(());
            }
            v = next(v);
        } else {
            v = next(v);
            if scc(v) == exit_on {
                return Ok(());
            }
        }
    }
    Err("loop trip count above the bound")
}

/// The counter's constant value on every edge into the loop header from
/// outside the loop: a forward single-register constant propagation from the
/// entry, where the launch value and every write other than
/// `s_mov_b32 counter, constant` (calls included) are unknown.
fn entry_value(
    p: &Program,
    g: &Graph,
    header: BlockId,
    body: &[bool],
    counter: u32,
) -> Result<u32, &'static str> {
    let bit = 1u128 << counter;
    let n = p.blocks.len();
    let mut out: Vec<Option<Value>> = vec![None; n];
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &g.rpo {
            let mut v = if b == 0 {
                Some(Value::Unknown)
            } else {
                g.preds[b].iter().fold(None, |acc, &q| join(acc, out[q]))
            };
            if v.is_none() {
                continue;
            }
            for (_, i) in &p.insts[p.blocks[b].insts.clone()] {
                if scalar_writes(i).regs & bit != 0 {
                    v = Some(initial(i, counter).map_or(Value::Unknown, Value::Known));
                }
            }
            if matches!(p.blocks[b].term, Terminator::Call { .. }) {
                v = Some(Value::Unknown);
            }
            if out[b] != v {
                out[b] = v;
                changed = true;
            }
        }
    }
    let entry = g.preds[header]
        .iter()
        .filter(|&&q| !body[q])
        .fold(None, |acc, &q| join(acc, out[q]));
    match entry {
        Some(Value::Known(c)) => Ok(c),
        _ => Err("loop counter not constant on entry"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof(code: &[u32]) -> Result<(), &'static str> {
        counted_loops(&Program::build(code, Kind::Shader).unwrap())
    }

    const END: u32 = 0xbf810000;
    const MOV_S14_0: u32 = 0xbe8e0380; // s_mov_b32 s14, 0
    const ADD_S14_1: u32 = 0x810e810e; // s_add_i32 s14, s14, 1
    const NOP: u32 = 0x7e000280; // v_mov_b32 v0, 0

    /// Authored with LLVM `llvm-mc -mcpu=gfx701`.
    #[test]
    fn counted_top_and_bottom_tested_loops_are_admitted() {
        // s_mov_b32 s14, 0; HEAD: s_cmp_lt_i32 s14, 0x400; s_cbranch_scc0 EXIT;
        // v_mov; s_add_i32 s14, s14, 1; s_branch HEAD; EXIT: s_endpgm.
        let top = [
            MOV_S14_0, 0xbf04ff0e, 0x400, 0xbf840003, NOP, ADD_S14_1, 0xbf82fffa, END,
        ];
        assert_eq!(proof(&top), Ok(()));
        // vcc_hi from 0 to 64, bottom-tested: s_mov_b32 vcc_hi, 0; LOOP: v_mov;
        // s_add_i32 vcc_hi, vcc_hi, 1; s_cmp_lt_u32 vcc_hi, 64; s_cbranch_scc1 LOOP.
        let bottom = [0xbeeb0380, NOP, 0x816b816b, 0xbf0ac06b, 0xbf85fffc, END];
        assert_eq!(proof(&bottom), Ok(()));
        // No loop at all.
        assert_eq!(proof(&[NOP, END]), Ok(()));
    }

    /// The draw gate: a counted loop passes, any other back edge keeps the named refusal.
    #[test]
    fn the_program_gate_admits_only_counted_loops() {
        let gate = |code: &[u32]| {
            crate::draw::DrawEngine::program_refusal(&Program::build(code, Kind::Shader).unwrap())
        };
        // Bottom-tested, from 0 to 64 in vcc_hi.
        let counted = [0xbeeb0380, NOP, 0x816b816b, 0xbf0ac06b, 0xbf85fffc, END];
        assert_eq!(gate(&counted), None);
        // The same loop with a bound in s15.
        let bounded = [0xbeeb0380, NOP, 0x816b816b, 0xbf0a0f6b, 0xbf85fffc, END];
        assert_eq!(gate(&bounded), Some("skipped_graphics_loop"));
    }

    #[test]
    fn other_loops_are_refused_by_rule() {
        let top = |init: &[u32], cmp: &[u32], body: &[u32]| {
            // init; HEAD: cmp; s_cbranch_scc0 EXIT; body; s_branch HEAD; EXIT.
            let back = -(cmp.len() as i32 + 1 + body.len() as i32 + 1) as i16 as u16;
            let exit = (body.len() + 1) as u32;
            [
                init,
                cmp,
                &[0xbf840000 | exit],
                body,
                &[0xbf820000 | u32::from(back)],
                &[END],
            ]
            .concat()
        };
        let lt_1024 = [0xbf04ff0e, 0x400];
        assert_eq!(
            proof(&top(&[MOV_S14_0], &lt_1024, &[NOP, ADD_S14_1])),
            Ok(())
        );
        // 0x2000 iterations: above the bound.
        assert_eq!(
            proof(&top(&[MOV_S14_0], &[0xbf04ff0e, 0x2000], &[ADD_S14_1])),
            Err("loop trip count above the bound")
        );
        // s14 counts down from 0 while s14 < 1024: never exits in the bound.
        assert_eq!(
            proof(&top(&[MOV_S14_0], &lt_1024, &[0x818e810e])), // s_sub_i32 s14, s14, 1
            Err("loop trip count above the bound")
        );
        // The step adds a register, not a constant: s_add_i32 s14, s14, s15.
        assert_eq!(
            proof(&top(&[MOV_S14_0], &lt_1024, &[0x810e0f0e])),
            Err("loop counter step is not a constant add")
        );
        // The bound is a register: s_cmp_lt_i32 s14, s15.
        assert_eq!(
            proof(&top(&[MOV_S14_0], &[0xbf040f0e], &[ADD_S14_1])),
            Err("loop exit is not a counter test")
        );
        // The counter comes from a user SGPR: no s_mov_b32 s14, constant.
        assert_eq!(
            proof(&top(&[], &lt_1024, &[ADD_S14_1])),
            Err("loop counter not constant on entry")
        );
        // A second write of the counter in the loop: s_mov_b32 s14, 0.
        assert_eq!(
            proof(&top(&[MOV_S14_0], &lt_1024, &[ADD_S14_1, MOV_S14_0])),
            Err("loop counter without a single step")
        );
        // A step that runs on one path only: s_cmp_eq_u32 0, 0;
        // s_cbranch_scc1 +1; s_add_i32 s14, s14, 1.
        assert_eq!(
            proof(&top(
                &[MOV_S14_0],
                &lt_1024,
                &[0xbf068080, 0xbf850001, ADD_S14_1]
            )),
            Err("loop counter test or step not on every iteration")
        );
        // A further exit besides the counted one (amendment 2026-12-10):
        // s_cbranch_vccz to EXIT from the body.
        assert_eq!(
            proof(&top(&[MOV_S14_0], &lt_1024, &[0xbf860002, ADD_S14_1])),
            Ok(())
        );
        // The only exit is an EXEC test that is not the counter chain:
        // s_cmp_lt_i32 s14, 0x400; s_cbranch_execz.
        let execz = [
            MOV_S14_0, 0xbf04ff0e, 0x400, 0xbf880003, NOP, ADD_S14_1, 0xbf82fffa, END,
        ];
        assert_eq!(
            proof(&execz),
            Err("loop exit EXEC test is not a counter test")
        );
        // A loop in a subroutine (ends in s_setpc_b64 s[0:1]).
        let sub = Program::build(
            &[
                0xbeeb0380, NOP, 0x816b816b, 0xbf0ac06b, 0xbf85fffc, 0xbe802000,
            ],
            Kind::Subroutine,
        )
        .unwrap();
        assert_eq!(counted_loops(&sub), Err("loop in a subroutine"));
    }

    /// Review 1 test gaps (`s35-loops.md`). Authored with LLVM
    /// `llvm-mc -mcpu=gfx701`; the comments give the loop's compare and branch.
    #[test]
    fn exit_polarity_signedness_and_operand_order() {
        const BOUND: Result<(), &str> = Err("loop trip count above the bound");
        // s_cmp_ge_u32 s14, 64, exit on the taken edge of s_cbranch_scc1.
        let taken_scc1 = [
            0xbe8e0380, 0x7e000280, 0x810e810e, 0xbf09c00e, 0xbf850001, 0xbf82fffb, END,
        ];
        assert_eq!(proof(&taken_scc1), Ok(()));
        // The same compare, exit on the fall edge of s_cbranch_scc0 (back).
        let fall_scc0 = [
            0xbe8e0380, 0x7e000280, 0x810e810e, 0xbf09c00e, 0xbf84fffc, END,
        ];
        assert_eq!(proof(&fall_scc0), Ok(()));
        // s_cmp_gt_u32 s14, 0 from 0 step 1: looping on scc1 never ends,
        // looping on scc0 ends after one iteration.
        assert_eq!(
            proof(&[0xbe8e0380, 0x810e810e, 0xbf08800e, 0xbf85fffd, END]),
            BOUND
        );
        assert_eq!(
            proof(&[0xbe8e0380, 0x810e810e, 0xbf08800e, 0xbf84fffd, END]),
            Ok(())
        );
        // From -1 step -1 while s14 > 16: signed ends at once, unsigned runs
        // down from 0xfffffffe.
        assert_eq!(
            proof(&[0xbe8e03c1, 0x818e810e, 0xbf02900e, 0xbf85fffd, END]),
            Ok(())
        );
        assert_eq!(
            proof(&[0xbe8e03c1, 0x818e810e, 0xbf08900e, 0xbf85fffd, END]),
            BOUND
        );
        // s_cmp_lt_u32 0, s14 (the counter second) loops for ever;
        // s_cmp_lt_u32 s14, 0 ends at once.
        assert_eq!(
            proof(&[0xbe8e0380, 0x810e810e, 0xbf0a0e80, 0xbf85fffd, END]),
            BOUND
        );
        assert_eq!(
            proof(&[0xbe8e0380, 0x810e810e, 0xbf0a800e, 0xbf85fffd, END]),
            Ok(())
        );
    }

    #[test]
    fn loop_structure_and_entry_rules() {
        // An inner counted loop (s15) inside an outer one (s14).
        let nested = [
            0xbe8e0380, 0xbe8f0380, 0x810f810f, 0xbf0a840f, 0xbf85fffd, 0x810e810e, 0xbf0a840e,
            0xbf85fff9, END,
        ];
        assert_eq!(proof(&nested), Err("nested loop"));
        // Two s_cbranch_scc1 back to one header.
        let two_latches = [
            0xbe8e0380, 0x810e810e, 0xbf0a840e, 0xbf85fffd, 0xbf0a880e, 0xbf85fffb, END,
        ];
        assert_eq!(proof(&two_latches), Err("loop with several back edges"));
        // s_cbranch_scc1 into the middle of the cycle: two entries.
        let irreducible = [
            0xbe8e0380, 0xbf068000, 0xbf850001, 0x810e810e, 0xbf0a840e, 0xbf85fffd, END,
        ];
        assert_eq!(proof(&irreducible), Err("irreducible loop"));
        // s14 = 0 on one path into the loop and 1 on the other.
        let join2 = [
            0xbf068000, 0xbf850002, 0xbe8e0380, 0xbf820001, 0xbe8e0381, 0x810e810e, 0xbf0a840e,
            0xbf85fffd, END,
        ];
        assert_eq!(proof(&join2), Err("loop counter not constant on entry"));
        // The same constant on both paths.
        let join1 = [
            0xbf068000, 0xbf850002, 0xbe8e0381, 0xbf820001, 0xbe8e0381, 0x810e810e, 0xbf0a840e,
            0xbf85fffd, END,
        ];
        assert_eq!(proof(&join1), Ok(()));
    }

    /// Every write that covers the counter counts as a second write
    /// (`scalar_writes`): a 64-bit move, a scalar load, v_readfirstlane, and
    /// a VCC compare over a vcc_hi counter.
    #[test]
    fn counter_writes_through_aliases_are_second_writes() {
        for alias in [0xbe8e0480, 0xc0070100, 0x7e1c0500] {
            // s_mov_b32 s14, 0; L: <alias>; s_add_i32 s14, s14, 1;
            // s_cmp_lt_u32 s14, 4; s_cbranch_scc1 L.
            let code = [0xbe8e0380, alias, 0x810e810e, 0xbf0a840e, 0xbf85fffc, END];
            assert_eq!(proof(&code), Err("loop counter without a single step"));
        }
        // v_cmp_eq_u32 vcc, 0, v0 in a vcc_hi loop.
        let vcc = [
            0xbeeb0380, 0x7d840080, 0x816b816b, 0xbf0a846b, 0xbf85fffc, END,
        ];
        assert_eq!(proof(&vcc), Err("loop counter without a single step"));
    }

    /// The counted EXEC exit of the ln30 NOR loop tails (chapter 09 amendment
    /// 2026-12-10): `s_cmp_lt_i32 s54, 16; s_cselect_b64 vcc, exec, 0;
    /// s_orn2_b64 vcc, vcc, exec; s_and_b64 exec, exec, vcc; s_cbranch_execz`,
    /// with a further per-lane exit `v_cmpx_ge_u32; s_cbranch_vccz`.
    #[test]
    fn counted_exec_exit_admits_only_the_exact_chain() {
        const NOT_COUNTED: Result<(), &str> = Err("loop exit EXEC test is not a counter test");
        let post = [
            0xbf880007, 0x06000300, 0x81368436, 0xbefe043a, 0x7dac0682, 0xbf860002, 0x7e060280,
        ];
        let program = |chain: &[u32]| {
            // s_mov_b32 s54, 0; s_mov_b64 s[58:59], exec; H: s_cmp_lt_i32 s54, 16;
            // <chain>; s_cbranch_execz EXIT; v_add; s_add_i32 s54, s54, 4;
            // s_mov_b64 exec, s[58:59]; v_cmpx; s_cbranch_vccz EXIT; v_mov;
            // s_branch H; EXIT: s_endpgm.
            let back = -(1 + chain.len() as i32 + post.len() as i32 + 1) as i16 as u16;
            [
                &[0xbeb60380, 0xbeba047e, 0xbf049036][..],
                chain,
                &post,
                &[0xbf820000 | u32::from(back), END],
            ]
            .concat()
        };
        let (cselect, orn2, and_exec) = (0x85ea807e, 0x8bea7e6a, 0x87fe6a7e);
        // As compiled, with an unrelated `s_and_b64 s[58:59], s[58:59], vcc`.
        let ok = program(&[cselect, orn2, NOP, 0x87ba6a3a, and_exec]);
        assert_eq!(proof(&ok), Ok(()));
        // s_cselect_b64 s[60:61], -1, 0; s_orn2_b64 vcc, s[60:61], exec;
        // s_and_b64 exec, vcc, exec.
        assert_eq!(
            proof(&program(&[0x85bc80c1, 0x8bea7e3c, 0x87fe7e6a])),
            Ok(())
        );
        // s_cselect_b64 vcc, 0, exec: EXEC stays when the test fails.
        assert_eq!(proof(&program(&[0x85ea7e80, orn2, and_exec])), NOT_COUNTED);
        // s_orn2_b64 vcc, exec, vcc.
        assert_eq!(
            proof(&program(&[cselect, 0x8bea6a7e, and_exec])),
            NOT_COUNTED
        );
        // s_mov_b64 exec, s[58:59] between: a different EXEC.
        assert_eq!(
            proof(&program(&[cselect, orn2, 0xbefe043a, and_exec])),
            NOT_COUNTED
        );
        // s_add_u32 s60, s60, 1 between the compare and the select: SCC.
        assert_eq!(
            proof(&program(&[0x803c813c, cselect, orn2, and_exec])),
            NOT_COUNTED
        );
        // The trip cap still applies: s_cmp_lt_i32 s54, 0x10000 by 4.
        let mut long = ok.clone();
        long.splice(2..3, [0xbf04ff36, 0x10000]);
        let back = long.len() - 2;
        long[back] -= 1;
        assert_eq!(proof(&long), Err("loop trip count above the bound"));
    }
}
