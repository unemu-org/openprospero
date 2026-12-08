// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! A GFX7 wave interpreter: one 64-lane wave runs a [`Program`] with a program
//! counter and whole-wave branch conditions, the way the hardware does (chapter 09,
//! "Shaders: interpreter and recompiler"). It never uses [`structurize`](crate::cfg::structurize).
//!
//! # Model
//!
//! * [`Wave`]: 104 SGPRs, 256 VGPRs of 64 lanes, EXEC, VCC, SCC, M0, the MODE register,
//!   the trap registers, and the wave's LDS allocation.
//! * Memory through the narrow [`Memory`] trait (byte reads and writes at a GPU VA, as
//!   `opgpu-pm4` reads command buffers). Buffer descriptors (V#) are decoded here, from the
//!   ISA guide's table 8.5; this crate does not depend on `opgpu-surface`.
//! * Image instructions go to the [`Images`] trait with the raw T#/S# words and the
//!   per-lane address VGPRs: texel addressing, filtering and format conversion belong to
//!   the texture unit, not to the ISA, and the guide does not define them.
//! * Branches are whole-wave: `s_cbranch_vccz` tests `VCC == 0`, `s_cbranch_execz`
//!   `EXEC == 0`, `s_cbranch_scc0` `SCC == 0` (guide chapter 12).
//! * A call ([`Call`](crate::cfg::Terminator::Call)) runs the subroutine the caller registered for the
//!   target address in [`Env::subroutines`]; its `s_setpc_b64` must return to the
//!   instruction after the call.
//! * Every instruction outside the implemented set, every MODE setting it does not
//!   model (round modes other than nearest-even), and every case where the guide leaves
//!   the result undefined and no rule was chosen, is a named [`InterpError`]. Nothing is
//!   silently a no-op. Instructions that do nothing observable to a single wave
//!   (`s_waitcnt`, `s_nop`, cache invalidations, `s_barrier` with one wave) are listed in
//!   [`NO_EFFECT`].
//!
//! Semantics follow the AMD Sea Islands ISA guide (2013), chapter 12, opcode by opcode
//! (`tests/data/interp_refs.txt` lists the page of each implemented opcode). Where the
//! guide is silent or ambiguous the choice is written down in
//! `docs/research/port-gcn-interp.md` as an open question for the console.

mod fp;
mod salu;
pub mod texture;
mod valu;
mod vmem;

pub use valu::{modifier_error, types as vop_types, Types as VopTypes};

use std::collections::BTreeMap;

use crate::cfg::{Cond, Kind, Program, Terminator};
use crate::decode::{Body, ExportTarget, Format, Instruction};
use crate::operand::Operand;

/// Lanes in a wave.
pub const LANES: usize = 64;

/// Instructions that are executed without any effect on a single wave's state.
pub const NO_EFFECT: &[&str] = &[
    "s_nop",
    "s_waitcnt",
    "s_barrier",
    "s_sleep",
    "s_setprio",
    "s_icache_inv",
    "s_incperflevel",
    "s_decperflevel",
    "s_ttracedata",
    "s_dcache_inv",
    "s_dcache_inv_vol",
    "buffer_wbinvl1",
    "buffer_wbinvl1_vol",
    "v_nop",
    "v_clrexcp",
];

/// The architectural state of one wave.
#[derive(Clone, PartialEq, Eq)]
pub struct Wave {
    /// SGPRs 0-103.
    pub sgpr: [u32; 104],
    /// VGPRs: `vgpr[n][lane]`.
    pub vgpr: Vec<[u32; LANES]>,
    /// EXEC.
    pub exec: u64,
    /// VCC.
    pub vcc: u64,
    /// SCC.
    pub scc: bool,
    /// M0.
    pub m0: u32,
    /// The MODE hardware register (guide table 3.3).
    pub mode: u32,
    /// `flat_scratch` (operand codes 104/105).
    pub flat_scratch: u64,
    /// TBA.
    pub tba: u64,
    /// TMA.
    pub tma: u64,
    /// TTMP0-11.
    pub ttmp: [u32; 12],
    /// The wave's LDS allocation (bytes); its length is the LDS size. A workgroup scheduler
    /// lends its one allocation to whichever wave runs ([`run_until_barrier`]).
    pub lds: Vec<u8>,
    /// The wave's SGPR allocation (`PGM_RSRC1.SGPRS`: `(SGPRS + 1) * 8`), launch state.
    /// Guide 3.6.1: an indexed SGPR (`s_movrel*`) is out of range at `sgpr >= sgpr_size`;
    /// at most the 104 architectural SGPRs count. An SGPR an instruction names directly
    /// at or past it is an [`InterpError::Unsupported`] (`op-3yj.1`).
    pub sgprs: usize,
    /// The wave's VGPR allocation (`PGM_RSRC1.VGPRS`: `(VGPRS + 1) * 4`), launch state; at
    /// most 256 count. As [`Wave::sgprs`] for `v_movrel*` and for VGPRs named directly by
    /// the scalar and vector ALU, `exp` and VINTRP. Memory instructions are not checked
    /// yet (ports 8d to 8f).
    pub vgprs: usize,
}

impl Default for Wave {
    fn default() -> Self {
        Wave {
            sgpr: [0; 104],
            vgpr: vec![[0; LANES]; 256],
            exec: 0,
            vcc: 0,
            scc: false,
            m0: 0,
            mode: 0,
            flat_scratch: 0,
            tba: 0,
            tma: 0,
            ttmp: [0; 12],
            lds: Vec::new(),
            sgprs: 104,
            vgprs: 256,
        }
    }
}

impl std::fmt::Debug for Wave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wave")
            .field("exec", &format_args!("{:#018x}", self.exec))
            .field("vcc", &format_args!("{:#018x}", self.vcc))
            .field("scc", &self.scc)
            .field("m0", &format_args!("{:#x}", self.m0))
            .field("mode", &format_args!("{:#x}", self.mode))
            .finish_non_exhaustive()
    }
}

/// A memory access the [`Memory`] could not serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MemFault;

/// GPU virtual memory as the wave sees it.
pub trait Memory {
    /// Fill `out` with the bytes at `va`.
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault>;
    /// Store `data` at `va`.
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault>;
}

/// One image instruction for one lane, as the texture unit receives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRequest {
    /// Offset of the instruction.
    pub offset: usize,
    /// Opcode name (`image_sample_lz`, `image_load`, `image_store`, ...).
    pub name: &'static str,
    /// The lane.
    pub lane: usize,
    /// The address VGPRs, in order.
    pub addr: Vec<u32>,
    /// Address-register snapshot of the four quad members, before any MIMG result
    /// writes (including destination/source aliases). Same register order as addr.
    pub quad_addr: Vec<[u32; 4]>,
    /// EXEC of this quad, low four bits, in GCN quad order.
    pub quad_exec: u8,
    /// Store data (four components, `dmask`-selected ones packed first).
    pub data: [u32; 4],
    /// The T# (eight dwords; the upper four are zero when `r128` is set).
    pub resource: [u32; 8],
    /// The S#, for sampling instructions.
    pub sampler: Option<[u32; 4]>,
    /// DMASK.
    pub dmask: u8,
    /// UNORM.
    pub unorm: bool,
    /// DA.
    pub da: bool,
    /// GLC.
    pub glc: bool,
    /// SLC.
    pub slc: bool,
    /// TFE.
    pub tfe: bool,
    /// LWE.
    pub lwe: bool,
}

/// The texture unit.
pub trait Images {
    /// Run one image instruction for one lane. For loads and samples, return the four
    /// components in order (R, G, B, A, or the four gathered texels for `image_gather4*`);
    /// the interpreter writes the `dmask`-selected ones. For stores, the return value is
    /// ignored.
    fn image(&mut self, req: &ImageRequest) -> Result<[u32; 4], &'static str>;
}

/// What the wave sees of the rest of the GPU.
pub struct Env<'a> {
    /// GPU VA of the main program's first instruction (for `s_getpc_b64` and calls).
    pub code_va: u64,
    /// Subroutines by entry VA (GNM fetch shaders).
    pub subroutines: &'a BTreeMap<u64, Program>,
    /// Memory.
    pub memory: &'a mut dyn Memory,
    /// The texture unit, if image instructions may run.
    pub images: Option<&'a mut dyn Images>,
    /// Most instructions to execute before [`InterpError::StepLimit`].
    pub max_instructions: u64,
    /// Value `s_memtime` returns (the hardware's free-running clock has no
    /// deterministic value).
    pub memtime: u64,
}

/// One executed `exp` instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// Offset of the instruction.
    pub offset: usize,
    /// TGT.
    pub target: ExportTarget,
    /// EN (channel enable mask).
    pub en: u8,
    /// COMPR.
    pub compr: bool,
    /// DONE.
    pub done: bool,
    /// VM.
    pub vm: bool,
    /// EXEC when the export ran: only these lanes export.
    pub exec: u64,
    /// The four source VGPRs of each lane (0 outside `exec`, for NULL or `en` 0).
    pub data: Vec<[u32; 4]>,
}

/// One `s_sendmsg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Message {
    /// Offset of the instruction.
    pub offset: usize,
    /// SIMM16.
    pub simm16: u16,
    /// M0.
    pub m0: u32,
    /// EXEC.
    pub exec: u64,
}

/// What a run produced besides the wave state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    /// Exports in execution order.
    pub exports: Vec<Export>,
    /// Messages in execution order.
    pub messages: Vec<Message>,
    /// Instructions executed.
    pub instructions: u64,
}

/// Why a run stopped before `s_endpgm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterpError {
    /// An opcode the interpreter does not implement.
    Unimplemented {
        /// Offset (dwords from the start of the running program).
        offset: usize,
        /// Opcode name.
        name: &'static str,
        /// The family.
        what: &'static str,
    },
    /// A form of an implemented instruction (an operand kind, a modifier, a field) the
    /// interpreter does not model.
    Unsupported {
        /// Offset (dwords from the start of the running program).
        offset: usize,
        /// Opcode name.
        name: &'static str,
        /// What is missing.
        why: &'static str,
    },
    /// A MODE setting the interpreter does not model.
    Mode {
        /// Offset.
        offset: usize,
        /// Opcode name.
        name: &'static str,
        /// What.
        why: &'static str,
    },
    /// The [`Memory`] refused an access.
    Memory {
        /// Offset.
        offset: usize,
        /// GPU VA.
        va: u64,
        /// Bytes.
        len: usize,
    },
    /// The texture unit refused a request, or there is none.
    Image {
        /// Offset.
        offset: usize,
        /// Why.
        why: &'static str,
    },
    /// A call to an address with no registered subroutine.
    NoSubroutine {
        /// Offset of the call.
        offset: usize,
        /// Target VA.
        va: u64,
    },
    /// A subroutine returned to another address than the one after the call.
    BadReturn {
        /// Offset of the `s_setpc_b64` in the subroutine.
        offset: usize,
        /// The address it jumps to.
        va: u64,
        /// The address after the call.
        expected: u64,
    },
    /// [`Env::max_instructions`] reached.
    StepLimit,
    /// [`run_until_barrier`] was given a [`Resume`] outside the program.
    BadResume,
}

/// Run `program` (a [`Kind::Shader`]) on `wave` until `s_endpgm`.
pub fn run(wave: &mut Wave, program: &Program, env: &mut Env<'_>) -> Result<Outcome, InterpError> {
    let mut out = Outcome::default();
    let mut x = Exec {
        w: wave,
        env,
        out: &mut out,
        code_va: 0,
        barriers: false,
    };
    let va = x.env.code_va;
    x.run_program(program, va, None, Resume::ENTRY)?;
    Ok(out)
}

/// Where a wave of a workgroup continues after an `s_barrier` (see [`run_until_barrier`]).
/// Only valid for the program and wave that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resume {
    block: usize,
    index: usize,
}

impl Resume {
    /// The program's entry.
    pub const ENTRY: Resume = Resume { block: 0, index: 0 };
}

/// Why [`run_until_barrier`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The wave executed `s_endpgm`.
    End,
    /// The wave executed the `s_barrier` at dword `offset` and waits for its workgroup;
    /// continue it from `resume` once the barrier is satisfied.
    Barrier {
        /// Offset of the `s_barrier`.
        offset: usize,
        /// Position after it.
        resume: Resume,
    },
}

/// Run `program` on `wave` from `from` until `s_endpgm` or the next `s_barrier`, for a
/// scheduler that runs the waves of one workgroup cooperatively (guide 4.3: "the
/// S_BARRIER instruction can be used to force each wavefront to wait until all other
/// wavefronts reach the same instruction"). The `s_barrier` counts as an executed
/// instruction. Synchronization is the caller's: this function only stops the wave.
/// A barrier inside a subroutine is a named error (a stop cannot resume a call frame).
/// [`Outcome::instructions`] counts this segment only; `env.max_instructions` bounds it.
pub fn run_until_barrier(
    wave: &mut Wave,
    program: &Program,
    env: &mut Env<'_>,
    from: Resume,
) -> Result<(Outcome, Stop), InterpError> {
    let mut out = Outcome::default();
    let mut x = Exec {
        w: wave,
        env,
        out: &mut out,
        code_va: 0,
        barriers: true,
    };
    let va = x.env.code_va;
    let stop = x.run_program(program, va, None, from)?;
    Ok((out, stop))
}

/// The running interpreter.
pub(crate) struct Exec<'w, 'e, 'o> {
    pub w: &'w mut Wave,
    pub env: &'w mut Env<'e>,
    pub out: &'o mut Outcome,
    /// VA of the running program.
    pub code_va: u64,
    /// `s_barrier` stops the wave ([`run_until_barrier`]) instead of being [`NO_EFFECT`].
    barriers: bool,
}

/// An opcode that is not implemented.
pub(crate) fn unimplemented(offset: usize, i: &Instruction, what: &'static str) -> InterpError {
    InterpError::Unimplemented {
        offset,
        name: i.name(),
        what,
    }
}

/// A form that is not modelled.
pub(crate) fn unsupported(offset: usize, i: &Instruction, why: &'static str) -> InterpError {
    InterpError::Unsupported {
        offset,
        name: i.name(),
        why,
    }
}

impl Exec<'_, '_, '_> {
    /// Run a program from `from` (its entry, or after a barrier of the main program). For
    /// a subroutine, `ret` is the address its return must jump to.
    fn run_program(
        &mut self,
        p: &Program,
        va: u64,
        ret: Option<u64>,
        from: Resume,
    ) -> Result<Stop, InterpError> {
        let saved = self.code_va;
        self.code_va = va;
        let mut b = from.block;
        let mut skip = from.index;
        if b >= p.blocks.len() || skip > p.instructions(b).len() {
            return Err(InterpError::BadResume);
        }
        loop {
            let blk = &p.blocks[b];
            let insts = p.instructions(b);
            let body = if matches!(blk.term, Terminator::Fall(_)) {
                insts
            } else {
                &insts[..insts.len() - 1]
            };
            for (k, (o, i)) in body.iter().enumerate().skip(std::mem::take(&mut skip)) {
                if self.barriers && i.name() == "s_barrier" {
                    self.count()?;
                    if ret.is_some() {
                        return Err(unsupported(*o, i, "s_barrier in a subroutine"));
                    }
                    self.code_va = saved;
                    return Ok(Stop::Barrier {
                        offset: *o,
                        resume: Resume {
                            block: b,
                            index: k + 1,
                        },
                    });
                }
                self.step(*o, i)?;
            }
            let (lo, _) = insts[insts.len() - 1];
            if !matches!(blk.term, Terminator::Fall(_)) {
                self.count()?;
            }
            b = match blk.term {
                Terminator::Fall(t) | Terminator::Jump(t) => t,
                Terminator::Branch { cond, taken, fall } => {
                    let w = &self.w;
                    let take = match cond {
                        Cond::Scc0 => !w.scc,
                        Cond::Scc1 => w.scc,
                        Cond::Vccz => w.vcc == 0,
                        Cond::Vccnz => w.vcc != 0,
                        Cond::Execz => w.exec == 0,
                        Cond::Execnz => w.exec != 0,
                    };
                    if take {
                        taken
                    } else {
                        fall
                    }
                }
                Terminator::Call { ret, target, next } => {
                    // "D.u = PC + 4; PC = S0.u": the source is read before the write.
                    let to = self.pair(target);
                    let back = va + 4 * p.blocks[next].start as u64;
                    self.set_pair(ret, back);
                    let subs = self.env.subroutines;
                    let Some(sub) = subs.get(&to) else {
                        return Err(InterpError::NoSubroutine { offset: lo, va: to });
                    };
                    debug_assert_eq!(sub.kind, Kind::Subroutine);
                    // A subroutine never stops at a barrier (named error above).
                    self.run_program(sub, to, Some(back), Resume::ENTRY)?;
                    next
                }
                Terminator::End => {
                    self.code_va = saved;
                    return Ok(Stop::End);
                }
                Terminator::Return { pair } => {
                    let to = self.pair(pair);
                    if Some(to) != ret {
                        return Err(InterpError::BadReturn {
                            offset: lo,
                            va: to,
                            expected: ret.unwrap_or(0),
                        });
                    }
                    self.code_va = saved;
                    return Ok(Stop::End);
                }
            };
        }
    }

    fn count(&mut self) -> Result<(), InterpError> {
        self.out.instructions += 1;
        if self.out.instructions > self.env.max_instructions {
            return Err(InterpError::StepLimit);
        }
        Ok(())
    }

    pub(crate) fn pair(&self, n: u8) -> u64 {
        u64::from(self.w.sgpr[n as usize]) | u64::from(self.w.sgpr[n as usize + 1]) << 32
    }

    pub(crate) fn set_pair(&mut self, n: u8, v: u64) {
        self.w.sgpr[n as usize] = v as u32;
        self.w.sgpr[n as usize + 1] = (v >> 32) as u32;
    }

    /// VSKIP (MODE bit 28): vector instructions are not executed. The guide lists "valu,
    /// vmem, export, lds, gds" (table 3.3, page 3-5) and "Vector ALU, Vector Memory, LDS,
    /// GDS, and Export" (S_SETVSKIP, page 12-37); VINTRP is not named and is skipped as a
    /// vector instruction that reads LDS (ASSUMED, F1). Scalar memory is not skipped.
    fn vskip(&self) -> bool {
        self.w.mode >> 28 & 1 == 1
    }

    /// Execute one instruction that is not a block terminator.
    fn step(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        self.count()?;
        if NO_EFFECT.contains(&i.name()) {
            return Ok(());
        }
        let vector = !matches!(
            i.format,
            Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc | Format::Sopp | Format::Smrd
        );
        if vector && self.vskip() {
            return Ok(());
        }
        match i.format {
            Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc | Format::Sopp => {
                self.salu(o, i)
            }
            Format::Smrd => self.smrd(o, i),
            Format::Vop2 | Format::Vop1 | Format::Vopc | Format::Vop3 => self.valu(o, i),
            Format::Vintrp => self.vintrp(o, i),
            Format::Ds => self.ds(o, i),
            Format::Mubuf | Format::Mtbuf => self.buffer(o, i),
            Format::Mimg => self.mimg(o, i),
            Format::Flat => self.flat(o, i),
            Format::Exp => self.exp(o, i),
        }
    }

    /// SGPR `n`, named directly by `i`, must be in the wave's allocation.
    pub(crate) fn sgpr_ok(&self, o: usize, i: &Instruction, n: usize) -> Result<(), InterpError> {
        if n >= self.w.sgprs.min(self.w.sgpr.len()) {
            return Err(unsupported(o, i, "SGPR outside the wave's allocation"));
        }
        Ok(())
    }

    /// VGPR `n`, named directly by `i`, must be in the wave's allocation.
    pub(crate) fn vgpr_ok(&self, o: usize, i: &Instruction, n: usize) -> Result<(), InterpError> {
        if n >= self.w.vgprs.min(self.w.vgpr.len()) {
            return Err(unsupported(o, i, "VGPR outside the wave's allocation"));
        }
        Ok(())
    }

    /// The value of a scalar source operand (32 bits).
    pub(crate) fn sread(&self, o: usize, i: &Instruction, op: Operand) -> Result<u32, InterpError> {
        if let Operand::Sgpr(n) = op {
            self.sgpr_ok(o, i, n as usize)?;
        }
        let w = &self.w;
        Ok(match op {
            Operand::Sgpr(n) => w.sgpr[n as usize],
            Operand::VccLo => w.vcc as u32,
            Operand::VccHi => (w.vcc >> 32) as u32,
            Operand::ExecLo => w.exec as u32,
            Operand::ExecHi => (w.exec >> 32) as u32,
            Operand::M0 => w.m0,
            Operand::FlatScratchLo => w.flat_scratch as u32,
            Operand::FlatScratchHi => (w.flat_scratch >> 32) as u32,
            Operand::TbaLo => w.tba as u32,
            Operand::TbaHi => (w.tba >> 32) as u32,
            Operand::TmaLo => w.tma as u32,
            Operand::TmaHi => (w.tma >> 32) as u32,
            Operand::Ttmp(k) => w.ttmp[k as usize],
            Operand::Int(v) => v as i32 as u32,
            Operand::Float(f) => (f.value() as f32).to_bits(),
            Operand::Vccz => u32::from(w.vcc == 0),
            Operand::Execz => u32::from(w.exec == 0),
            Operand::Scc => u32::from(w.scc),
            Operand::Literal(v) => v,
            Operand::LdsDirect => self.lds_direct(),
            Operand::Vgpr(_) => return Err(unsupported(o, i, "VGPR in a scalar operand")),
        })
    }

    /// A 64-bit scalar source; `lit` says how a 32-bit literal widens (guide 6.2.1).
    pub(crate) fn sread64(
        &self,
        o: usize,
        i: &Instruction,
        op: Operand,
        lit: Wide,
    ) -> Result<u64, InterpError> {
        let w = &self.w;
        Ok(match op {
            Operand::Sgpr(n) => {
                if n % 2 == 1 || n > 102 {
                    return Err(unsupported(o, i, "64-bit operand at an odd or last SGPR"));
                }
                self.sgpr_ok(o, i, n as usize + 1)?;
                u64::from(w.sgpr[n as usize]) | u64::from(w.sgpr[n as usize + 1]) << 32
            }
            Operand::VccLo => w.vcc,
            Operand::ExecLo => w.exec,
            Operand::FlatScratchLo => w.flat_scratch,
            Operand::TbaLo => w.tba,
            Operand::TmaLo => w.tma,
            Operand::Ttmp(k) if k % 2 == 0 => {
                u64::from(w.ttmp[k as usize]) | u64::from(w.ttmp[k as usize + 1]) << 32
            }
            Operand::Int(v) => v as i64 as u64,
            Operand::Float(f) => f.value().to_bits(),
            Operand::Literal(v) => match lit {
                Wide::Zero => u64::from(v),
                Wide::Sign => v as i32 as i64 as u64,
            },
            Operand::Vccz | Operand::Execz | Operand::Scc => u64::from(self.sread(o, i, op)?),
            _ => return Err(unsupported(o, i, "operand cannot be read as 64 bits")),
        })
    }

    /// Write a 32-bit scalar destination.
    pub(crate) fn swrite(
        &mut self,
        o: usize,
        i: &Instruction,
        op: Operand,
        v: u32,
    ) -> Result<(), InterpError> {
        if let Operand::Sgpr(n) = op {
            self.sgpr_ok(o, i, n as usize)?;
        }
        let w = &mut self.w;
        match op {
            Operand::Sgpr(n) => w.sgpr[n as usize] = v,
            Operand::VccLo => w.vcc = w.vcc & !0xffff_ffff | u64::from(v),
            Operand::VccHi => w.vcc = w.vcc & 0xffff_ffff | u64::from(v) << 32,
            Operand::ExecLo => w.exec = w.exec & !0xffff_ffff | u64::from(v),
            Operand::ExecHi => w.exec = w.exec & 0xffff_ffff | u64::from(v) << 32,
            Operand::M0 => w.m0 = v,
            Operand::FlatScratchLo => w.flat_scratch = w.flat_scratch & !0xffff_ffff | u64::from(v),
            Operand::FlatScratchHi => {
                w.flat_scratch = w.flat_scratch & 0xffff_ffff | u64::from(v) << 32
            }
            Operand::TbaLo
            | Operand::TbaHi
            | Operand::TmaLo
            | Operand::TmaHi
            | Operand::Ttmp(_) => {
                return Err(unsupported(o, i, "write to a privileged trap register"))
            }
            _ => return Err(unsupported(o, i, "not a scalar destination")),
        }
        Ok(())
    }

    /// Write a 64-bit scalar destination.
    pub(crate) fn swrite64(
        &mut self,
        o: usize,
        i: &Instruction,
        op: Operand,
        v: u64,
    ) -> Result<(), InterpError> {
        match op {
            Operand::Sgpr(n) if n % 2 == 0 && n < 103 => {
                self.sgpr_ok(o, i, n as usize + 1)?;
                self.w.sgpr[n as usize] = v as u32;
                self.w.sgpr[n as usize + 1] = (v >> 32) as u32;
            }
            Operand::VccLo => self.w.vcc = v,
            Operand::ExecLo => self.w.exec = v,
            Operand::FlatScratchLo => self.w.flat_scratch = v,
            Operand::Sgpr(_) => return Err(unsupported(o, i, "64-bit destination at an odd SGPR")),
            _ => return Err(unsupported(o, i, "not a 64-bit scalar destination")),
        }
        Ok(())
    }

    /// LDS direct read (guide 10.3.1): `M0[15:0]` byte address, `M0[18:16]` data type.
    fn lds_direct(&self) -> u32 {
        let addr = (self.w.m0 & 0xffff) as usize;
        let ty = self.w.m0 >> 16 & 7;
        let b = |k: usize| self.w.lds.get(addr + k).copied().unwrap_or(0);
        let d = u32::from_le_bytes([b(0), b(1), b(2), b(3)]);
        match ty {
            0 => d & 0xff,
            1 => d & 0xffff,
            4 => d as u8 as i8 as i32 as u32,
            5 => d as u16 as i16 as i32 as u32,
            _ => d,
        }
    }

    /// `exp` (guide chapter 11): the four VGPRs of every lane in EXEC.
    fn exp(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        let Body::Exp {
            en,
            target,
            compr,
            done,
            vm,
            vsrc,
        } = i.body
        else {
            unreachable!()
        };
        let data_enabled = en != 0 && target != ExportTarget::Null;
        if data_enabled {
            for v in vsrc {
                self.vgpr_ok(o, i, v as usize)?;
            }
        }
        let exec = self.w.exec;
        let data = (0..LANES)
            .map(|l| {
                if data_enabled && exec >> l & 1 == 1 {
                    vsrc.map(|v| self.w.vgpr[v as usize][l])
                } else {
                    [0; 4]
                }
            })
            .collect();
        self.out.exports.push(Export {
            offset: o,
            target,
            en,
            compr,
            done,
            vm,
            exec,
            data,
        });
        Ok(())
    }

    /// VINTRP (guide 10.3.2, table 10.1): the parameter layout is ASSUMED from figure
    /// 10.3: per attribute, one 48-byte record per primitive of the wave (`P0`, `P10`,
    /// `P20`, four channels each), records of all primitives of attribute 0 first.
    /// `v_interp_p1_f32`/`p2` follow MODE as `v_mad_f32` does (ASSUMED: the guide
    /// does not say; inputs and the product flushed, the NaN rule over `P, S, D`, output
    /// flushed); `v_interp_mov_f32` copies the parameter's bits.
    fn vintrp(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        let Body::Vintrp {
            vdst,
            vsrc,
            attr,
            chan,
        } = i.body
        else {
            unreachable!()
        };
        let name = i.name();
        // Guide 10.3.2 and table 10.1: "Attribute number: 0 to 32"; "VSRC must not be the
        // same register as VDST". AMD's GPUOpen GDC 2019 RE ENGINE listing uses
        // in-place P1: sample S before writing D. P2 retains the restriction;
        // v_interp_mov's VSRC is a selector, not a register.
        if attr > 32 {
            return Err(unsupported(o, i, "v_interp attribute above 32"));
        }
        if name == "v_interp_p2_f32" && vsrc == vdst {
            return Err(unsupported(o, i, "v_interp with VSRC = VDST"));
        }
        self.vgpr_ok(o, i, vdst as usize)?;
        let mov = name == "v_interp_mov_f32";
        if !mov {
            self.vgpr_ok(o, i, vsrc as usize)?;
        }
        // v_interp_mov's VSRC is a selector (P10, P20, P0): checked before any lane, and
        // never read as a VGPR (review 8d round 2, I1).
        if mov && vsrc > 2 {
            return Err(unsupported(o, i, "v_interp_mov selector 3"));
        }
        let m = fp::Mode::of(self.w.mode);
        if name != "v_interp_mov_f32" && m.round != 0 && self.w.exec != 0 {
            return Err(InterpError::Mode {
                offset: o,
                name,
                why: "single-precision round mode other than nearest even",
            });
        }
        let m0 = self.w.m0;
        let base = (m0 & 0xffff) as usize;
        let new_prim = (m0 >> 16) & 0x7fff; // bit q-1: quad q starts a primitive
        let prims = 1 + new_prim.count_ones() as usize;
        let read = |w: &Wave, at: usize| -> Option<f32> {
            let b = w.lds.get(at..at + 4)?;
            Some(f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
        };
        for l in 0..LANES {
            if self.w.exec >> l & 1 == 0 {
                continue;
            }
            let quad = l / 4;
            let prim = (1..=quad).filter(|q| new_prim >> (q - 1) & 1 == 1).count();
            let rec = base + (usize::from(attr) * prims + prim) * 48 + usize::from(chan) * 4;
            let p = |k: usize| read(self.w, rec + 16 * k);
            let (p0, p10, p20) = match (p(0), p(1), p(2)) {
                (Some(a), Some(b), Some(c)) => (a, b, c),
                _ => return Err(unsupported(o, i, "parameter outside the LDS allocation")),
            };
            let s = if mov {
                0
            } else {
                self.w.vgpr[vsrc as usize][l]
            };
            let d = self.w.vgpr[vdst as usize][l];
            // "D = P10 * S + P0": rounding of the product is an open question; it is
            // rounded here (MAD, not FMA), as v_mad_f32 is.
            let mad = |p: f32, c: u32| -> u32 {
                let pb = p.to_bits();
                let prod = m.input(pb) * m.input(s);
                m.output(m.input(prod.to_bits()) + m.input(c), &[pb, s, c])
            };
            let r = match name {
                "v_interp_p1_f32" => mad(p10, p0.to_bits()),
                "v_interp_p2_f32" => mad(p20, d),
                "v_interp_mov_f32" => match vsrc {
                    0 => p10.to_bits(),
                    1 => p20.to_bits(),
                    2 => p0.to_bits(),
                    _ => return Err(unsupported(o, i, "v_interp_mov selector 3")),
                },
                _ => return Err(unimplemented(o, i, "VINTRP opcode")),
            };
            self.w.vgpr[vdst as usize][l] = r;
        }
        Ok(())
    }
}

/// How a 32-bit literal is widened for a 64-bit operand (guide 6.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wide {
    /// Unsigned integers: zero-extend.
    Zero,
    /// Signed integers: sign-extend.
    Sign,
}
