// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The register file and operand evaluation.
//!
//! Every piece of wave state ([`StateReg`]) is one module-scope `Private` `u32` variable,
//! created when the program first touches it. A register the program reads before it
//! writes it is recorded; its value at wave start comes from [`HostAbi::initial`] in a
//! function that runs before the program (`lib.rs`). Nothing starts as zero by default.
//!
//! EXEC, VCC and SGPR pairs are 64-bit values. Written by the scalar unit from wave-wide
//! values they are identical in every invocation ([`Spread::Wave`]). Written by a vector
//! compare or carry-out they are a per-lane mask ([`Spread::Lane`]): each invocation holds
//! only its own lane's bit, which is all a per-lane consumer (`v_cndmask`, a carry-in, the
//! EXEC test of a VGPR write) needs. Bitwise 64-bit scalar operations keep that form
//! (`mask.rs`); anything that reads such a register as a whole value needs the whole wave
//! and is a named error (design note, section 5, classes W2 and W3). A lane's bit of a
//! 64-bit register is `x >> lane & 1`, with the lane from [`HostAbi::lane`].
//!
//! Every SGPR and VGPR named by an instruction, directly or as the second dword of a pair,
//! is checked against the wave's allocation (`PGM_RSRC1`, [`HostAbi::sgpr_allocation`],
//! [`HostAbi::vgpr_allocation`]); one outside it is a named error, as in `gcn::interp`.
//!
//! Operand reading and writing follow `opgpu_gcn::interp` (`sread`, `sread64`, `swrite`,
//! `swrite64`) case by case, including the forms it refuses.

use std::collections::{BTreeMap, BTreeSet};

use opgpu_gcn::decode::Instruction;
use opgpu_gcn::Operand;
use rspirv::spirv::{Op, StorageClass, Word};

use crate::abi::{AbiError, Half, HostAbi, Spread, State, StateReg};
use crate::error::CompileError;
use crate::spv::Spv;

pub(crate) type CResult<T> = Result<T, CompileError>;

/// How a 32-bit literal widens to a 64-bit operand (guide 6.2.1; as `gcn::interp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wide {
    /// Zero-extend.
    Zero,
    /// Sign-extend.
    Sign,
}

pub(crate) fn unsupported(o: usize, i: &Instruction, why: &'static str) -> CompileError {
    CompileError::Unsupported {
        offset: o,
        name: i.name(),
        why,
    }
}

pub(crate) fn unimplemented(o: usize, i: &Instruction, what: &'static str) -> CompileError {
    CompileError::Unimplemented {
        offset: o,
        name: i.name(),
        what,
    }
}

/// Map an ABI refusal at instruction `o`.
pub(crate) fn abi(o: Option<usize>) -> impl Fn(AbiError) -> CompileError {
    move |error| CompileError::Abi { offset: o, error }
}

/// The register variables and which registers the program wrote.
#[derive(Default)]
pub(crate) struct RegFile {
    vars: BTreeMap<StateReg, Word>,
    written: BTreeSet<StateReg>,
    /// Registers read before they are written, in order of first read.
    pub read_first: Vec<StateReg>,
}

impl RegFile {
    /// The variable holding `r`.
    pub fn var(&mut self, s: &mut Spv, r: StateReg) -> Word {
        if let Some(&v) = self.vars.get(&r) {
            return v;
        }
        let u32 = s.t.u32;
        let v = s.global(u32, StorageClass::Private);
        self.vars.insert(r, v);
        v
    }

    /// Load `r` (u32).
    pub fn get(&mut self, s: &mut Spv, r: StateReg) -> CResult<Word> {
        if !self.written.contains(&r) && !self.read_first.contains(&r) {
            self.read_first.push(r);
        }
        let (v, u32) = (self.var(s, r), s.t.u32);
        Ok(s.load(u32, v)?)
    }

    /// Whether the program wrote `r`.
    pub fn written(&self, r: StateReg) -> bool {
        self.written.contains(&r)
    }

    /// Store `v` (u32) to `r`.
    pub fn set(&mut self, s: &mut Spv, r: StateReg, v: Word) -> CResult<()> {
        self.written.insert(r);
        let p = self.var(s, r);
        Ok(s.store(p, v)?)
    }
}

/// What the translation of a program needs to know about the launch before it starts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Launch {
    /// SGPRs allocated (at most 104).
    pub sgprs: u32,
    /// VGPRs allocated (at most 256).
    pub vgprs: u32,
    /// MODE at wave start.
    pub mode: u32,
    /// The NaN policy.
    pub nan: crate::NanMode,
}

/// The translation state of one program.
pub(crate) struct Ctx<'a> {
    pub s: Spv,
    pub abi: &'a mut dyn HostAbi,
    pub regs: RegFile,
    lane: Option<Word>,
    code_va: Option<Word>,
    /// `exp` instructions emitted so far.
    pub exports: usize,
    /// `s_sendmsg` instructions emitted so far.
    pub messages: usize,
    /// The launch facts.
    pub launch: Launch,
    /// The float fields of MODE (bits 9:0) as far as they are known statically: the
    /// launch value, changed by `s_setreg_imm32_b32`; `None` after an `s_setreg_b32`
    /// that writes them from a register.
    pub mode: Option<u32>,
    /// Registers that are not the same in every invocation (absent: [`Spread::Wave`]).
    pub spread: BTreeMap<StateReg, Spread>,
    /// The instruction being translated, for errors raised by register access.
    cur: (usize, &'static str),
    /// Whether the instruction being translated may read per-lane masks (it is bitwise).
    pub lane_ok: bool,
    /// Whether it did.
    pub lane_read: bool,
    /// Registers the instruction being translated wrote.
    pub touched: Vec<StateReg>,
}

impl<'a> Ctx<'a> {
    pub fn new(s: Spv, abi: &'a mut dyn HostAbi, launch: Launch) -> Self {
        Ctx {
            s,
            abi,
            regs: RegFile::default(),
            lane: None,
            code_va: None,
            exports: 0,
            messages: 0,
            mode: Some(launch.mode & 0x3ff),
            launch,
            spread: BTreeMap::new(),
            cur: (0, "?"),
            lane_ok: false,
            lane_read: false,
            touched: Vec::new(),
        }
    }

    /// Start translating instruction `i` at `o`.
    pub fn at(&mut self, o: usize, i: &Instruction) {
        self.cur = (o, i.name());
        self.lane_ok = false;
        self.lane_read = false;
        self.touched.clear();
    }

    fn err(&self, why: &'static str) -> CompileError {
        CompileError::Unsupported {
            offset: self.cur.0,
            name: self.cur.1,
            why,
        }
    }

    /// Guide 3.6.1 and `op-3yj.1`: a register outside the wave's allocation.
    fn check(&self, r: StateReg) -> CResult<()> {
        match r {
            StateReg::Sgpr(n) if u32::from(n) >= self.launch.sgprs => {
                Err(self.err("SGPR outside the wave's allocation"))
            }
            StateReg::Vgpr(n) if u32::from(n) >= self.launch.vgprs => {
                Err(self.err("VGPR outside the wave's allocation"))
            }
            _ => Ok(()),
        }
    }

    /// How `r` is spread over the wave's invocations.
    pub fn spread(&self, r: StateReg) -> Spread {
        self.spread.get(&r).copied().unwrap_or(Spread::Wave)
    }

    /// Record how `r` (just written) is spread.
    pub fn mark(&mut self, r: StateReg, sp: Spread) {
        if sp == Spread::Wave {
            self.spread.remove(&r);
        } else {
            self.spread.insert(r, sp);
        }
    }

    /// Load `r` (u32) as a value: refused for a per-lane mask unless the instruction is
    /// bitwise ([`Ctx::lane_ok`]), and always for a per-lane SCC.
    pub fn get(&mut self, r: StateReg) -> CResult<Word> {
        self.check(r)?;
        match self.spread(r) {
            Spread::Wave => {}
            Spread::Lane if self.lane_ok => self.lane_read = true,
            Spread::Lane => {
                return Err(self
                    .err("a per-lane mask read as a value (needs the whole wave; design note W2)"))
            }
            Spread::Any => {
                return Err(
                    self.err("SCC of a per-lane mask (a whole-wave reduction; design note W3)")
                )
            }
        }
        self.regs.get(&mut self.s, r)
    }

    /// Load `r` for its own lane's bit only (a mask consumer): no spread check.
    pub fn get_bits(&mut self, r: StateReg) -> CResult<Word> {
        self.check(r)?;
        if self.spread(r) == Spread::Any {
            return Err(self.err("SCC of a per-lane mask (a whole-wave reduction; design note W3)"));
        }
        self.regs.get(&mut self.s, r)
    }

    /// Store `v` (u32) to `r`; `r` is then the same in every invocation unless marked.
    pub fn set(&mut self, r: StateReg, v: Word) -> CResult<()> {
        self.check(r)?;
        self.spread.remove(&r);
        self.touched.push(r);
        self.regs.set(&mut self.s, r, v)
    }

    /// Store `v` (u32) to `r` without counting it as a write by the program (initial
    /// values).
    pub fn init(&mut self, r: StateReg, v: Word) -> CResult<()> {
        let p = self.regs.var(&mut self.s, r);
        Ok(self.s.store(p, v)?)
    }

    /// A 64-bit register pair as `u64`.
    pub fn get64(&mut self, lo: StateReg, hi: StateReg) -> CResult<Word> {
        let a = self.get(lo)?;
        let b = self.get(hi)?;
        Ok(self.s.pack(a, b)?)
    }

    /// Store a `u64` to a register pair.
    pub fn set64(&mut self, lo: StateReg, hi: StateReg, v: Word) -> CResult<()> {
        let (a, b) = self.s.split(v)?;
        self.set(lo, a)?;
        self.set(hi, b)
    }

    /// EXEC as `u64`.
    pub fn exec(&mut self) -> CResult<Word> {
        self.get64(StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi))
    }

    /// This lane's bit of the 64-bit register pair (`lo`, `hi`) (bool): valid both for a
    /// wave-wide value and for a per-lane mask. The lane is masked to 0-63.
    pub fn lane_bit(&mut self, o: usize, lo: StateReg, hi: StateReg) -> CResult<Word> {
        let a = self.get_bits(lo)?;
        let b = self.get_bits(hi)?;
        let v = self.s.pack(a, b)?;
        let l = self.lane(o)?;
        let (u32, k63) = (self.s.t.u32, self.s.u32c(63));
        let l = self.s.and(u32, l, k63)?;
        let u64 = self.s.u64();
        let sh = self.s.shr(u64, v, l)?;
        let one = self.s.u64c(1);
        let b = self.s.and(u64, sh, one)?;
        Ok(self.s.nz64(b)?)
    }

    /// `1 << lane` as `u64` when `bit` holds, else 0: a per-lane mask value.
    pub fn lane_mask(&mut self, o: usize, bit: Word) -> CResult<Word> {
        let l = self.lane(o)?;
        let (u32, k63) = (self.s.t.u32, self.s.u32c(63));
        let l = self.s.and(u32, l, k63)?;
        let u64 = self.s.u64();
        let one = self.s.u64c(1);
        let m = self.s.shl(u64, one, l)?;
        let z = self.s.u64c(0);
        Ok(self.s.select(u64, bit, m, z)?)
    }

    /// SCC as `bool`.
    pub fn scc(&mut self) -> CResult<Word> {
        let v = self.get(StateReg::Scc)?;
        Ok(self.s.nz(v)?)
    }

    /// Set SCC from a `bool`.
    pub fn set_scc(&mut self, c: Word) -> CResult<()> {
        let v = self.s.bit(c)?;
        self.set(StateReg::Scc, v)
    }

    /// Run `f` with the function's entry block selected, so that what it emits dominates
    /// the whole program (values cached across instructions, which may sit in
    /// conditional blocks).
    fn in_entry<T>(&mut self, f: impl FnOnce(&mut Self) -> CResult<T>) -> CResult<T> {
        let cur = self.s.b.selected_block();
        self.s.b.select_block(Some(0))?;
        let r = f(self);
        self.s.b.select_block(cur)?;
        r
    }

    /// This invocation's lane (u32), asked from the ABI once.
    pub fn lane(&mut self, o: usize) -> CResult<Word> {
        if let Some(l) = self.lane {
            return Ok(l);
        }
        let l = self.in_entry(|c| c.abi.lane(&mut c.s).map_err(abi(Some(o))))?;
        self.lane = Some(l);
        Ok(l)
    }

    /// The program's code VA (u64), asked from the ABI once.
    pub fn code_va(&mut self, o: usize) -> CResult<Word> {
        if let Some(v) = self.code_va {
            return Ok(v);
        }
        let v = self.in_entry(|c| c.abi.code_va(&mut c.s).map_err(abi(Some(o))))?;
        self.code_va = Some(v);
        Ok(v)
    }

    /// Whether this lane is in EXEC (bool). The lane is masked to 0-63, so a value
    /// outside the [`HostAbi::lane`] contract cannot make the shift undefined.
    pub fn live(&mut self, o: usize) -> CResult<Word> {
        self.lane_bit(o, StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi))
    }

    /// The register a scalar operand names, if it is one this piece models.
    fn scalar_reg(op: Operand) -> Option<StateReg> {
        Some(match op {
            Operand::Sgpr(n) => StateReg::Sgpr(n),
            Operand::VccLo => StateReg::Vcc(Half::Lo),
            Operand::VccHi => StateReg::Vcc(Half::Hi),
            Operand::ExecLo => StateReg::Exec(Half::Lo),
            Operand::ExecHi => StateReg::Exec(Half::Hi),
            Operand::M0 => StateReg::M0,
            _ => return None,
        })
    }

    /// A 32-bit scalar source (as `interp::sread`).
    pub fn src(&mut self, o: usize, i: &Instruction, op: Operand) -> CResult<Word> {
        if let Some(r) = Self::scalar_reg(op) {
            return self.get(r);
        }
        Ok(match op {
            Operand::Int(v) => self.s.u32c(v as i32 as u32),
            Operand::Float(f) => self.s.u32c((f.value() as f32).to_bits()),
            Operand::Literal(v) => self.s.u32c(v),
            Operand::Scc => self.get(StateReg::Scc)?,
            Operand::Vccz | Operand::Execz => {
                let (lo, hi) = if op == Operand::Vccz {
                    (StateReg::Vcc(Half::Lo), StateReg::Vcc(Half::Hi))
                } else {
                    (StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi))
                };
                // VCCZ/EXECZ is "the whole mask is zero": a reduction over the wave, also
                // inside a bitwise instruction that may otherwise read per-lane masks.
                if self.spread(lo) != Spread::Wave || self.spread(hi) != Spread::Wave {
                    return Err(self.err(
                        "a per-lane mask read as a value (needs the whole wave; design note W2)",
                    ));
                }
                let a = self.get(lo)?;
                let b = self.get(hi)?;
                let u32 = self.s.t.u32;
                let x = self.s.or(u32, a, b)?;
                let z = self.s.u32c(0);
                let c = self.s.cmp(Op::IEqual, x, z)?;
                self.s.bit(c)?
            }
            Operand::FlatScratchLo
            | Operand::FlatScratchHi
            | Operand::TbaLo
            | Operand::TbaHi
            | Operand::TmaLo
            | Operand::TmaHi
            | Operand::Ttmp(_) => {
                return Err(unsupported(
                    o,
                    i,
                    "flat_scratch and trap registers are not modelled",
                ))
            }
            Operand::LdsDirect => {
                return Err(unimplemented(o, i, "LDS direct reads (port 8f)"));
            }
            Operand::Vgpr(_) => return Err(unsupported(o, i, "VGPR in a scalar operand")),
            Operand::Sgpr(_)
            | Operand::VccLo
            | Operand::VccHi
            | Operand::ExecLo
            | Operand::ExecHi
            | Operand::M0 => {
                return Err(unsupported(o, i, "scalar register operand not mapped"));
            }
        })
    }

    /// A 64-bit scalar source (as `interp::sread64`).
    pub fn src64(&mut self, o: usize, i: &Instruction, op: Operand, lit: Wide) -> CResult<Word> {
        Ok(match op {
            Operand::Sgpr(n) => {
                if n % 2 == 1 || n > 102 {
                    return Err(unsupported(o, i, "64-bit operand at an odd or last SGPR"));
                }
                self.get64(StateReg::Sgpr(n), StateReg::Sgpr(n + 1))?
            }
            Operand::VccLo => self.get64(StateReg::Vcc(Half::Lo), StateReg::Vcc(Half::Hi))?,
            Operand::ExecLo => self.exec()?,
            Operand::Int(v) => self.s.u64c(v as i64 as u64),
            Operand::Float(f) => self.s.u64c(f.value().to_bits()),
            Operand::Literal(v) => self.s.u64c(match lit {
                Wide::Zero => u64::from(v),
                Wide::Sign => v as i32 as i64 as u64,
            }),
            Operand::Vccz | Operand::Execz | Operand::Scc => {
                let v = self.src(o, i, op)?;
                let u64 = self.s.u64();
                self.s.op1(Op::UConvert, u64, v)?
            }
            Operand::FlatScratchLo | Operand::TbaLo | Operand::TmaLo | Operand::Ttmp(_) => {
                return Err(unsupported(
                    o,
                    i,
                    "flat_scratch and trap registers are not modelled",
                ))
            }
            _ => return Err(unsupported(o, i, "operand cannot be read as 64 bits")),
        })
    }

    /// Write a 32-bit scalar destination (as `interp::swrite`).
    pub fn dst(&mut self, o: usize, i: &Instruction, op: Operand, v: Word) -> CResult<()> {
        if let Some(r) = Self::scalar_reg(op) {
            return self.set(r, v);
        }
        match op {
            Operand::FlatScratchLo | Operand::FlatScratchHi => Err(unsupported(
                o,
                i,
                "flat_scratch and trap registers are not modelled",
            )),
            Operand::TbaLo
            | Operand::TbaHi
            | Operand::TmaLo
            | Operand::TmaHi
            | Operand::Ttmp(_) => Err(unsupported(o, i, "write to a privileged trap register")),
            _ => Err(unsupported(o, i, "not a scalar destination")),
        }
    }

    /// Write a 64-bit scalar destination (as `interp::swrite64`).
    pub fn dst64(&mut self, o: usize, i: &Instruction, op: Operand, v: Word) -> CResult<()> {
        match op {
            Operand::Sgpr(n) if n % 2 == 0 && n < 103 => {
                self.set64(StateReg::Sgpr(n), StateReg::Sgpr(n + 1), v)
            }
            Operand::VccLo => self.set64(StateReg::Vcc(Half::Lo), StateReg::Vcc(Half::Hi), v),
            Operand::ExecLo => self.set64(StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi), v),
            Operand::FlatScratchLo => Err(unsupported(
                o,
                i,
                "flat_scratch and trap registers are not modelled",
            )),
            Operand::Sgpr(_) => Err(unsupported(o, i, "64-bit destination at an odd SGPR")),
            _ => Err(unsupported(o, i, "not a 64-bit scalar destination")),
        }
    }
}

/// The wave state at the end of the program, for [`HostAbi::end`].
pub(crate) struct View<'b> {
    pub s: &'b mut Spv,
    pub regs: &'b mut RegFile,
    pub spread: &'b BTreeMap<StateReg, Spread>,
}

impl State for View<'_> {
    fn spv(&mut self) -> &mut Spv {
        self.s
    }

    fn load(&mut self, r: StateReg) -> Result<Word, AbiError> {
        self.regs
            .get(self.s, r)
            .map_err(|e| AbiError::Spirv(e.to_string()))
    }

    fn written(&self, r: StateReg) -> bool {
        self.regs.written(r)
    }

    fn spread(&self, r: StateReg) -> Spread {
        self.spread.get(&r).copied().unwrap_or(Spread::Wave)
    }
}
