// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Control flow of a GCN program: its extent, basic blocks and branches ([`Program`]), the
//! structured region tree a structured backend needs ([`structurize`]), and the facts about
//! wave masks that only matter to a per-invocation backend ([`exec`]).
//!
//! # Machine model (AMD Sea Islands ISA guide, sections 3.2, 3.3, 4.2 and chapter 12)
//!
//! A branch is a whole-wave decision. `s_branch` and `s_cbranch_*` jump to
//! `PC_of_the_next_instruction + signext(SIMM16 * 4)`; a SOPP is one dword, so in dwords the
//! target is `offset + 1 + simm16` ([`branch_target`]). The conditions read the scalar
//! state: `SCC == 0`/`SCC == 1`, `VCC == 0`/`VCC != 0` (the VCCZ bit; the guide's VCCZ is the
//! whole 64-bit VCC, not `VCC & EXEC`), `EXEC == 0`/`EXEC != 0`. EXEC "does not affect scalar
//! execution or branches": lanes diverge only by writes to EXEC, never by a branch. The CFG
//! here is therefore the wave's CFG, and every [`Cond`] is a property of the wave.
//!
//! # Program extent
//!
//! GNM hands a shader to the GPU as an address; nothing in the code says where it ends, and
//! code may be followed by padding or data (GCN code can read itself with `s_getpc_b64`).
//! [`Program::build`] decodes by recursive traversal from offset 0: an instruction is
//! decoded only if control can reach it, and the walk stops at `s_endpgm`, `s_branch` (after
//! following its target) and, in a subroutine, `s_setpc_b64`. Bytes no path reaches are not
//! part of the program and are never decoded.
//!
//! # Calls (the GNM fetch shader)
//!
//! A GNM vertex shader calls its fetch shader with `s_swappc_b64 s[r:r+1], s[t:t+1]`
//! ("D.u = PC + 4; PC = S0.u"): the address comes from user data, so the callee is not part
//! of this program. A [`Kind::Shader`] program models the call as a [`Terminator::Call`]
//! whose successor is the next instruction; the callee is built separately as a
//! [`Kind::Subroutine`], which ends in `s_setpc_b64` ([`Terminator::Return`]) and may not call
//! or end the wave. [`check_call`] checks a callee against a call site.
//!
//! # Refused shapes
//!
//! Every shape outside the model is a named [`CfgError`]: decode errors, a target outside the
//! code or inside an instruction, falling off the end, the fork/join branch stack
//! (`s_cbranch_g_fork`, `s_cbranch_i_fork`, `s_cbranch_join`), the debugger branches
//! (`s_cbranch_cdbg*`), traps (`s_trap`, `s_rfe_b64`), an indirect jump (`s_setpc_b64` in a
//! shader), and, from [`structurize`], irreducible cycles and control flow that does not nest.
//!
//! Ported from unemups4 `crates/gcn/src/{cfg.rs,fetch_call.rs}`;
//! `docs/research/port-gcn-cfg.md` has the review log.

mod call;
pub mod exec;
mod graph;
mod structure;

use std::collections::BTreeSet;
use std::ops::Range;

use crate::decode::{decode, Body, DecodeError, Format, Instruction};
use crate::operand::Operand;

pub use call::check_call;
pub use graph::Graph;
pub use structure::{structurize, Loop, Region, Structure, DUPLICATION_LIMIT};

/// Index of a block in [`Program::blocks`] (blocks are sorted by start offset; the entry is
/// block 0).
pub type BlockId = usize;

/// What a program is: a shader ends the wave with `s_endpgm`; a subroutine (a GNM fetch
/// shader) returns to its caller with `s_setpc_b64`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A shader stage program.
    Shader,
    /// A leaf subroutine called with `s_swappc_b64`.
    Subroutine,
}

/// The condition of a conditional branch, as the ISA guide states it (chapter 12, SOPP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cond {
    /// `s_cbranch_scc0`: taken if `SCC == 0`.
    Scc0,
    /// `s_cbranch_scc1`: taken if `SCC == 1`.
    Scc1,
    /// `s_cbranch_vccz`: taken if `VCC == 0`.
    Vccz,
    /// `s_cbranch_vccnz`: taken if `VCC != 0`.
    Vccnz,
    /// `s_cbranch_execz`: taken if `EXEC == 0`.
    Execz,
    /// `s_cbranch_execnz`: taken if `EXEC != 0`.
    Execnz,
}

impl Cond {
    /// The instruction name.
    pub fn name(self) -> &'static str {
        match self {
            Cond::Scc0 => "s_cbranch_scc0",
            Cond::Scc1 => "s_cbranch_scc1",
            Cond::Vccz => "s_cbranch_vccz",
            Cond::Vccnz => "s_cbranch_vccnz",
            Cond::Execz => "s_cbranch_execz",
            Cond::Execnz => "s_cbranch_execnz",
        }
    }
}

/// How a block hands on control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Terminator {
    /// No branch: the next instruction starts a block (a branch target).
    Fall(BlockId),
    /// `s_branch`.
    Jump(BlockId),
    /// `s_cbranch_*`: to `taken` if `cond` holds, else to `fall` (the next instruction).
    Branch {
        /// The condition.
        cond: Cond,
        /// The target.
        taken: BlockId,
        /// The next instruction.
        fall: BlockId,
    },
    /// `s_swappc_b64 s[ret:ret+1], s[target:target+1]` in a shader: runs the subroutine whose
    /// address is in `s[target:target+1]`, which returns to `next`.
    Call {
        /// First SGPR of the pair that receives the return address.
        ret: u8,
        /// First SGPR of the pair that holds the subroutine address.
        target: u8,
        /// The block after the call.
        next: BlockId,
    },
    /// `s_endpgm`.
    End,
    /// `s_setpc_b64 s[pair:pair+1]` in a subroutine: return to the caller.
    Return {
        /// First SGPR of the pair holding the return address.
        pair: u8,
    },
}

impl Terminator {
    /// Successor blocks: for a branch the taken block first.
    pub fn successors(&self) -> Vec<BlockId> {
        match *self {
            Terminator::Fall(b) | Terminator::Jump(b) | Terminator::Call { next: b, .. } => {
                vec![b]
            }
            Terminator::Branch { taken, fall, .. } => vec![taken, fall],
            Terminator::End | Terminator::Return { .. } => Vec::new(),
        }
    }

    /// Whether the block ends the program (`s_endpgm`, or the return of a subroutine).
    pub fn is_exit(&self) -> bool {
        matches!(self, Terminator::End | Terminator::Return { .. })
    }
}

/// A basic block: instructions `insts` of [`Program::insts`], at dwords `start..end`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Block {
    /// Dword offset of the first instruction.
    pub start: usize,
    /// Dword offset just past the last instruction.
    pub end: usize,
    /// Indices into [`Program::insts`].
    pub insts: Range<usize>,
    /// How the block ends (the branch, if any, is its last instruction).
    pub term: Terminator,
}

/// Why a dword stream is not a program this module models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CfgError {
    /// Code control can reach does not decode.
    Decode {
        /// Dword offset.
        offset: usize,
        /// The decoder's error.
        error: DecodeError,
    },
    /// A branch targets a dword outside the code.
    TargetOutOfRange {
        /// Offset of the branch.
        branch: usize,
        /// The target (dwords; may be negative).
        target: i64,
    },
    /// Control reaches the middle of an instruction, or an instruction would overlap one
    /// already decoded.
    Overlap {
        /// Dword offset control reaches.
        offset: usize,
    },
    /// Control runs past the end of the code.
    RunsOffEnd {
        /// The offset past the end that control reaches.
        offset: usize,
    },
    /// An instruction whose control flow is not modelled.
    Unsupported {
        /// Dword offset.
        offset: usize,
        /// What it is.
        what: Unsupported,
    },
    /// A cycle entered other than through one header: a DFS retreating edge whose target
    /// does not dominate its source.
    Irreducible {
        /// Start offset of the source block.
        from: usize,
        /// Start offset of the target block.
        to: usize,
    },
    /// A loop no edge leaves (other than by ending the program).
    LoopWithoutExit {
        /// Start offset of the loop header.
        header: usize,
    },
    /// A loop whose exit edges reach two different blocks.
    LoopExits {
        /// Start offset of the loop header.
        header: usize,
        /// One exit target.
        first: usize,
        /// Another exit target.
        second: usize,
    },
    /// Control flow that does not nest into regions.
    Unstructured {
        /// Start offset of the block where nesting fails.
        block: usize,
        /// How.
        why: Unstructured,
    },
    /// A subroutine does not fit a call site ([`check_call`]).
    Call {
        /// Offset of the call (or of the callee instruction at fault).
        offset: usize,
        /// How.
        why: CallMismatch,
    },
}

/// Instructions with control flow outside the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unsupported {
    /// `s_cbranch_g_fork`, `s_cbranch_i_fork`, `s_cbranch_join` (the branch stack).
    ForkJoin,
    /// `s_cbranch_cdbgsys`, `_cdbguser`, `_cdbgsys_or_user`, `_cdbgsys_and_user`.
    DebugBranch,
    /// `s_trap`, `s_rfe_b64`.
    Trap,
    /// `s_setpc_b64` in a shader (a jump to a computed address).
    IndirectJump,
    /// `s_swappc_b64` in a subroutine (calls are one level deep).
    NestedCall,
    /// `s_endpgm` in a subroutine.
    EndInSubroutine,
    /// A PC operand of `s_setpc_b64`/`s_swappc_b64` that is not an even SGPR pair.
    PcOperand,
}

/// Ways a region tree cannot be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unstructured {
    /// A block is reached from two regions and the tail from it passes a loop header.
    CrossEdge,
    /// Emitting tails again would exceed [`DUPLICATION_LIMIT`].
    Duplication,
    /// An arm of a selection or a loop body leaves its region other than through the
    /// merge, a loop's `break`/`continue`, or the end of the program.
    Escape,
}

/// How a callee does not fit a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallMismatch {
    /// The caller block does not end in `s_swappc_b64`.
    NotACall,
    /// The callee was not built as a [`Kind::Subroutine`].
    NotASubroutine,
    /// The callee returns through another pair than the call saved the address in.
    ReturnPair {
        /// The pair the call wrote.
        expected: u8,
        /// The pair the return reads.
        found: u8,
    },
    /// The callee writes the return-address pair.
    Clobbered,
}

impl CfgError {
    /// A short name for the kind of error, for counting refusals by reason.
    pub fn reason(&self) -> &'static str {
        match self {
            CfgError::Decode { .. } => "decode",
            CfgError::TargetOutOfRange { .. } => "target out of range",
            CfgError::Overlap { .. } => "overlap",
            CfgError::RunsOffEnd { .. } => "runs off end",
            CfgError::Unsupported { what, .. } => match what {
                Unsupported::ForkJoin => "fork/join",
                Unsupported::DebugBranch => "debug branch",
                Unsupported::Trap => "trap",
                Unsupported::IndirectJump => "indirect jump",
                Unsupported::NestedCall => "nested call",
                Unsupported::EndInSubroutine => "s_endpgm in subroutine",
                Unsupported::PcOperand => "pc operand",
            },
            CfgError::Irreducible { .. } => "irreducible",
            CfgError::LoopWithoutExit { .. } => "loop without exit",
            CfgError::LoopExits { .. } => "loop exits",
            CfgError::Unstructured { why, .. } => match why {
                Unstructured::CrossEdge => "cross edge",
                Unstructured::Escape => "escape",
                Unstructured::Duplication => "duplication",
            },
            CfgError::Call { .. } => "call",
        }
    }
}

/// The dword offset a SOPP branch at `offset` jumps to: the instruction after the branch plus
/// the signed displacement (ISA guide 3.2: "Branches jump to (PC_of_the_instruction_after_the_
/// branch + offset)"; chapter 12: `PC = PC + signext(SIMM16 * 4) + 4`).
pub fn branch_target(offset: usize, simm16: u16) -> i64 {
    offset as i64 + 1 + i64::from(simm16 as i16)
}

/// A decoded program: its reachable instructions and basic blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Shader or subroutine.
    pub kind: Kind,
    /// Every instruction control can reach, with its dword offset, in offset order.
    pub insts: Vec<(usize, Instruction)>,
    /// Basic blocks in offset order; block 0 starts at offset 0.
    pub blocks: Vec<Block>,
}

/// What an instruction does to control flow.
enum Flow {
    Next,
    End,
    Return(u8),
    Jump(i64),
    Branch(Cond, i64),
    Call { ret: u8, target: u8 },
}

fn pc_pair(o: Operand) -> Result<u8, Unsupported> {
    match o {
        Operand::Sgpr(n) if n % 2 == 0 && n < 103 => Ok(n),
        _ => Err(Unsupported::PcOperand),
    }
}

fn flow(offset: usize, i: &Instruction, kind: Kind) -> Result<Flow, Unsupported> {
    let target = || match i.body {
        Body::Sopp { simm16 } => branch_target(offset, simm16),
        _ => unreachable!("SOPP body"),
    };
    let name = i.name();
    Ok(match (i.format, &i.body) {
        (Format::Sopp, _) => match name {
            "s_endpgm" if kind == Kind::Subroutine => return Err(Unsupported::EndInSubroutine),
            "s_endpgm" => Flow::End,
            "s_branch" => Flow::Jump(target()),
            "s_cbranch_scc0" => Flow::Branch(Cond::Scc0, target()),
            "s_cbranch_scc1" => Flow::Branch(Cond::Scc1, target()),
            "s_cbranch_vccz" => Flow::Branch(Cond::Vccz, target()),
            "s_cbranch_vccnz" => Flow::Branch(Cond::Vccnz, target()),
            "s_cbranch_execz" => Flow::Branch(Cond::Execz, target()),
            "s_cbranch_execnz" => Flow::Branch(Cond::Execnz, target()),
            "s_cbranch_cdbgsys"
            | "s_cbranch_cdbguser"
            | "s_cbranch_cdbgsys_or_user"
            | "s_cbranch_cdbgsys_and_user" => return Err(Unsupported::DebugBranch),
            "s_trap" => return Err(Unsupported::Trap),
            _ => Flow::Next,
        },
        (Format::Sop1, &Body::Sop1 { sdst, ssrc0 }) => match name {
            "s_setpc_b64" if kind == Kind::Shader => return Err(Unsupported::IndirectJump),
            "s_setpc_b64" => Flow::Return(pc_pair(ssrc0)?),
            "s_swappc_b64" if kind == Kind::Subroutine => return Err(Unsupported::NestedCall),
            "s_swappc_b64" => Flow::Call {
                ret: pc_pair(sdst)?,
                target: pc_pair(ssrc0)?,
            },
            "s_rfe_b64" => return Err(Unsupported::Trap),
            "s_cbranch_join" => return Err(Unsupported::ForkJoin),
            _ => Flow::Next,
        },
        (Format::Sop2, _) if name == "s_cbranch_g_fork" => return Err(Unsupported::ForkJoin),
        (Format::Sopk, _) if name == "s_cbranch_i_fork" => return Err(Unsupported::ForkJoin),
        _ => Flow::Next,
    })
}

impl Program {
    /// Decode the program that starts at `code[0]` by recursive traversal and split it into
    /// basic blocks.
    pub fn build(code: &[u32], kind: Kind) -> Result<Program, CfgError> {
        let n = code.len();
        // covered[d] = offset of the instruction that occupies dword d.
        let mut covered: Vec<Option<usize>> = vec![None; n];
        let mut decoded: Vec<Option<Instruction>> = vec![None; n];
        // Block starts: the entry, every branch target, every instruction after a branch or
        // a call.
        let mut leaders = BTreeSet::from([0usize]);
        let mut work = vec![0usize];
        let check = |branch: usize, t: i64| -> Result<usize, CfgError> {
            if t < 0 || t >= n as i64 {
                Err(CfgError::TargetOutOfRange { branch, target: t })
            } else {
                Ok(t as usize)
            }
        };
        if n == 0 {
            return Err(CfgError::RunsOffEnd { offset: 0 });
        }
        while let Some(mut pc) = work.pop() {
            loop {
                if pc >= n {
                    return Err(CfgError::RunsOffEnd { offset: pc });
                }
                match covered[pc] {
                    Some(s) if s == pc => break,
                    Some(_) => return Err(CfgError::Overlap { offset: pc }),
                    None => {}
                }
                let i =
                    decode(&code[pc..]).map_err(|error| CfgError::Decode { offset: pc, error })?;
                let len = usize::from(i.dwords);
                if let Some(d) = (pc..pc + len).find(|&d| covered[d].is_some()) {
                    return Err(CfgError::Overlap { offset: d });
                }
                covered[pc..pc + len].fill(Some(pc));
                decoded[pc] = Some(i);
                let f = flow(pc, &i, kind)
                    .map_err(|what| CfgError::Unsupported { offset: pc, what })?;
                match f {
                    Flow::Next => pc += len,
                    Flow::End | Flow::Return(_) => break,
                    Flow::Jump(t) => {
                        let t = check(pc, t)?;
                        leaders.insert(t);
                        work.push(t);
                        break;
                    }
                    Flow::Branch(_, t) => {
                        let t = check(pc, t)?;
                        leaders.insert(t);
                        work.push(t);
                        pc += len;
                        leaders.insert(pc);
                    }
                    Flow::Call { .. } => {
                        pc += len;
                        leaders.insert(pc);
                    }
                }
            }
        }

        let insts: Vec<(usize, Instruction)> = decoded
            .iter()
            .enumerate()
            .filter_map(|(o, i)| i.map(|i| (o, i)))
            .collect();
        // Cut blocks at leaders and after control transfers.
        let mut starts = Vec::new();
        let mut prev_transfers = true;
        for (k, (o, i)) in insts.iter().enumerate() {
            if prev_transfers || leaders.contains(o) {
                starts.push(k);
            }
            prev_transfers = !matches!(flow(*o, i, kind), Ok(Flow::Next));
        }
        let block_of = |offset: usize| -> BlockId {
            starts
                .binary_search_by_key(&offset, |&k| insts[k].0)
                .expect("a leader starts a block")
        };
        let mut blocks = Vec::with_capacity(starts.len());
        for (b, &k) in starts.iter().enumerate() {
            let end_k = starts.get(b + 1).copied().unwrap_or(insts.len());
            let (lo, li) = insts[end_k - 1];
            let next = lo + usize::from(li.dwords);
            let term = match flow(lo, &li, kind).expect("checked while decoding") {
                Flow::Next => Terminator::Fall(block_of(next)),
                Flow::End => Terminator::End,
                Flow::Return(pair) => Terminator::Return { pair },
                Flow::Jump(t) => Terminator::Jump(block_of(t as usize)),
                Flow::Branch(cond, t) => Terminator::Branch {
                    cond,
                    taken: block_of(t as usize),
                    fall: block_of(next),
                },
                Flow::Call { ret, target } => Terminator::Call {
                    ret,
                    target,
                    next: block_of(next),
                },
            };
            blocks.push(Block {
                start: insts[k].0,
                end: next,
                insts: k..end_k,
                term,
            });
        }
        Ok(Program {
            kind,
            insts,
            blocks,
        })
    }

    /// The block that starts at dword `offset`.
    pub fn block_at(&self, offset: usize) -> Option<BlockId> {
        self.blocks.binary_search_by_key(&offset, |b| b.start).ok()
    }

    /// The instructions of block `b`.
    pub fn instructions(&self, b: BlockId) -> &[(usize, Instruction)] {
        &self.insts[self.blocks[b].insts.clone()]
    }

    /// Dwords from offset 0 to the end of the last reachable instruction.
    pub fn extent(&self) -> usize {
        self.blocks.iter().map(|b| b.end).max().unwrap_or(0)
    }

    /// Dwords within [`Program::extent`] that no path reaches (padding or data between
    /// pieces of code).
    pub fn unreachable_dwords(&self) -> usize {
        self.extent()
            - self
                .insts
                .iter()
                .map(|(_, i)| usize::from(i.dwords))
                .sum::<usize>()
    }

    /// The blocks that end in a call.
    pub fn calls(&self) -> impl Iterator<Item = BlockId> + '_ {
        (0..self.blocks.len()).filter(|&b| matches!(self.blocks[b].term, Terminator::Call { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opcodes;

    #[test]
    fn control_flow_names_are_gfx7_opcodes() {
        for (table, names) in [
            (
                opcodes::SOPP,
                &[
                    "s_endpgm",
                    "s_branch",
                    "s_cbranch_scc0",
                    "s_cbranch_scc1",
                    "s_cbranch_vccz",
                    "s_cbranch_vccnz",
                    "s_cbranch_execz",
                    "s_cbranch_execnz",
                    "s_cbranch_cdbgsys",
                    "s_cbranch_cdbguser",
                    "s_cbranch_cdbgsys_or_user",
                    "s_cbranch_cdbgsys_and_user",
                    "s_trap",
                ][..],
            ),
            (
                opcodes::SOP1,
                &["s_setpc_b64", "s_swappc_b64", "s_rfe_b64", "s_cbranch_join"][..],
            ),
            (opcodes::SOP2, &["s_cbranch_g_fork"][..]),
            (opcodes::SOPK, &["s_cbranch_i_fork"][..]),
        ] {
            for n in names {
                assert!(table.iter().any(|(_, t)| t == n), "{n}");
            }
        }
    }

    #[test]
    fn branch_targets_follow_the_guide() {
        // Ported from unemups4 cfg.rs branch_target_* (offsets in dwords).
        assert_eq!(branch_target(4, 3), 8);
        assert_eq!(branch_target(4, 0), 5);
        assert_eq!(branch_target(4, 0xffff), 4);
        assert_eq!(branch_target(10, 0xfffc), 7);
        assert_eq!(branch_target(0, 0x8000), 1 - 32768);
        assert_eq!(branch_target(0, 0x7fff), 32768);
    }
}
