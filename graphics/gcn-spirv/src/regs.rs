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

use std::collections::{BTreeMap, BTreeSet, HashMap};

use opgpu_gcn::decode::{Format, Instruction};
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
    /// Registers written anywhere in the program.
    written: BTreeSet<StateReg>,
    /// Registers written on every path to the point being translated ([`Flow`]).
    pub definite: BTreeSet<StateReg>,
    /// Registers that may be read before they are written, in order of first read.
    pub read_first: Vec<StateReg>,
    /// Of `read_first`, those read before written other than as the value a predicated
    /// write keeps in dead lanes ([`Ctx::kept`]): their value at wave start is observed.
    pub observed_first: BTreeSet<StateReg>,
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
        if !self.definite.contains(&r) {
            if !self.read_first.contains(&r) {
                self.read_first.push(r);
            }
            self.observed_first.insert(r);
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
        self.definite.insert(r);
        let p = self.var(s, r);
        Ok(s.store(p, v)?)
    }
}

/// What is known statically about the wave state at a point of the program: joined where
/// control flow meets (`flow.rs`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Flow {
    /// Non-faulting buffer proofs common to every incoming path. SSA IDs are
    /// never carried around guest loops or retained across emission retries.
    pub fetch_proofs: HashMap<crate::mem::FetchKey, crate::mem::FetchProof>,
    /// Registers that are not the same in every invocation (absent: [`Spread::Wave`]).
    pub spread: BTreeMap<StateReg, Spread>,
    /// Scalar registers written under per-lane control flow, or computed from such a
    /// register: each invocation holds the value of its own path (hypothesis H-pas of the
    /// design note), not the wave's. The value is the per-lane region instance that wrote
    /// it ([`Ctx::frames`]), or [`FOREIGN`] when no region it could be read in is known.
    pub diverged: BTreeMap<StateReg, u32>,
    /// VGPRs that hold the same value in every lane in EXEC (the light uniformity
    /// analysis, decision O-3): the EXEC epoch they were written in and the value, a word
    /// every invocation computes alike from wave-wide sources (so it also stands for the
    /// lanes outside EXEC).
    pub uniform: BTreeMap<u8, (u32, Word)>,
    /// Bumped at every write of EXEC: a uniform VGPR is uniform over the lanes of its
    /// epoch only.
    pub epoch: u32,
    /// Every emitted invocation is still active. Unlike the uniform-value
    /// epoch, this proof survives an identity/full-EXEC WQM write.
    pub all_active: bool,
    /// Mask pairs whose bit for every invocation at this point is set.
    /// Saved full EXEC can restore the active proof without restoring epochs.
    pub active_masks: BTreeSet<StateReg>,
    /// The float fields of MODE (bits 9:0) as far as they are known statically.
    pub mode: Option<u32>,
    /// Registers written on every path here.
    pub definite: BTreeSet<StateReg>,
    /// 64-bit registers (by their low half) that hold EXEC AND a wave-wide value, or EXEC
    /// AND NOT one (`s_and_b64 vcc, exec, s[..]`, LLVM's uniform branch inside divergent
    /// code): in a lane in EXEC their bit is the wave-wide value's.
    pub exec_and: BTreeSet<StateReg>,
    /// 64-bit registers (by their low half) whose value is 0 or all ones (`s_mov_b64 x,
    /// -1`, `s_cselect_b64 x, -1, 0`).
    pub full: BTreeSet<StateReg>,
    /// SGPRs holding a constant known when the module is built (`s_mov_b32`, `s_movk_i32`
    /// of a constant): the target of a call.
    pub consts: BTreeMap<StateReg, u32>,
    /// Masks (by low half) known to be a subset of another, unchanged since, in every
    /// lane: `within[a] = b` means `a ⊆ b` (`s_and_saveexec_b64 b, x` makes EXEC ⊆ b;
    /// `s_and_b64 exec, exec, x` keeps it). The EXEC restore `s_or_b64 exec, exec, b`
    /// with EXEC ⊆ b is then exactly `exec = b` (`salu.rs`).
    pub within: BTreeMap<StateReg, StateReg>,
    /// The arm instance of an EXEC test, taken by the lanes in EXEC, whose entry EXEC is
    /// still EXEC (no write of EXEC since): every invocation here is a lane in EXEC, so
    /// EXEC is not 0 in hardware (review C4; [`Ctx::exec_nonzero`]).
    pub exec_kept: Option<u32>,
    /// 64-bit registers (by their low half) that are not 0 in hardware in every wave
    /// whose lanes may still have an effect here (research note `s35-vcc-uniform.md`):
    /// the mask `T` that a W3 branch tested, on its `T != 0` side, and copies of it
    /// (`s_mov_b64`, `s_wqm_b64`). In hardware a wave with `T` = 0 never runs that side.
    /// In the module every invocation runs it, but then all its lanes are dead, and
    /// `scc_mask.rs` proves that a dead lane has no effect on any path from the branch,
    /// so no decision taken there can be observed. The one accepted exception is the W3
    /// reads of killed quads (ADR-019 amendment 2026-12-09): a host fault in a dead
    /// lane's read fails the draw by name. Unlike [`Ctx::exec_nonzero`], this
    /// says nothing about the invocation's own EXEC bit: lanes outside EXEC run here too.
    pub wave_nonzero: BTreeSet<StateReg>,
    /// 64-bit registers (by their low half) that hold the WQM of a mask in
    /// [`Flow::wave_nonzero`], or a copy of it (research note `s35-ps-ancillary.md`):
    /// every lane outside them is in a quad where that mask `T` is 0 in all four lanes, a
    /// dead lane in the sense of `scc_mask.rs`, which proves it has no effect on any path
    /// from `T`'s branch. Without the WQM a lane outside `T` may be a helper of a live quad,
    /// whose values reach derivatives once WQM is entered again.
    pub live_quads: BTreeSet<StateReg>,
    /// Masks (by low half) that hold only lanes of the current visit of a per-lane
    /// instance (model v2, rules R-a and R-b): the instance's tag. An EXEC write in an
    /// instance that may add lanes is allowed only from such a mask of the innermost one
    /// ([`Ctx::in_visit`]).
    pub in_visit: BTreeMap<StateReg, u32>,
    /// Whether a vector store may have run on some path here (port 8d, rule R-M1: a load
    /// after it is a named error).
    pub stored: bool,
    /// Whether an instruction that may stop some lanes and not others (a vector memory
    /// access, `v_div_scale_f32`, `v_div_fmas_f32`) may have run on some path here (port
    /// 8d, rule R-M7: the barrier after a scalar load must be met by every invocation).
    pub lane_fault: bool,
}

/// The region tag of a diverged register that no per-lane region may read.
pub(crate) const FOREIGN: u32 = 0;

/// The low half of the 64-bit register `r` belongs to, for facts kept on pairs.
pub(crate) fn pair_lo(r: StateReg) -> Option<StateReg> {
    match r {
        StateReg::Sgpr(n) => Some(StateReg::Sgpr(n & !1)),
        StateReg::Vcc(_) => Some(StateReg::Vcc(Half::Lo)),
        StateReg::Exec(_) => Some(StateReg::Exec(Half::Lo)),
        _ => None,
    }
}

/// The high half of the pair whose low half is `lo`.
pub(crate) fn pair_hi(lo: StateReg) -> Option<StateReg> {
    match lo {
        StateReg::Sgpr(n) if n % 2 == 0 => Some(StateReg::Sgpr(n + 1)),
        StateReg::Vcc(Half::Lo) => Some(StateReg::Vcc(Half::Hi)),
        StateReg::Exec(Half::Lo) => Some(StateReg::Exec(Half::Hi)),
        _ => None,
    }
}

fn rank(s: Spread) -> u8 {
    match s {
        Spread::Wave => 0,
        Spread::Lane => 1,
        Spread::Diverged | Spread::Any => 2,
    }
}

impl Flow {
    /// The state where two paths meet: the less precise of each fact.
    pub fn join(&self, o: &Flow) -> Flow {
        let mut spread = self.spread.clone();
        for (r, s) in &o.spread {
            let e = spread.entry(*r).or_insert(Spread::Wave);
            if rank(*s) > rank(*e) {
                *e = *s;
            }
        }
        let same_epoch = self.epoch == o.epoch;
        Flow {
            fetch_proofs: self
                .fetch_proofs
                .iter()
                .filter(|(k, v)| o.fetch_proofs.get(k) == Some(v))
                .map(|(k, v)| (*k, *v))
                .collect(),
            spread,
            diverged: {
                let mut d = self.diverged.clone();
                for (r, t) in &o.diverged {
                    let e = d.entry(*r).or_insert(*t);
                    if e != t {
                        *e = FOREIGN;
                    }
                }
                d
            },
            uniform: if same_epoch {
                self.uniform
                    .iter()
                    .filter(|(v, e)| o.uniform.get(v) == Some(e))
                    .map(|(v, e)| (*v, *e))
                    .collect()
            } else {
                BTreeMap::new()
            },
            epoch: if same_epoch {
                self.epoch
            } else {
                self.epoch.max(o.epoch) + 1
            },
            all_active: self.all_active && o.all_active,
            active_masks: self
                .active_masks
                .intersection(&o.active_masks)
                .copied()
                .collect(),
            mode: if self.mode == o.mode { self.mode } else { None },
            definite: self.definite.intersection(&o.definite).copied().collect(),
            exec_and: self.exec_and.intersection(&o.exec_and).copied().collect(),
            full: self.full.intersection(&o.full).copied().collect(),
            consts: self
                .consts
                .iter()
                .filter(|(r, v)| o.consts.get(r) == Some(v))
                .map(|(r, v)| (*r, *v))
                .collect(),
            within: self
                .within
                .iter()
                .filter(|(r, v)| o.within.get(r) == Some(v))
                .map(|(r, v)| (*r, *v))
                .collect(),
            exec_kept: if self.exec_kept == o.exec_kept {
                self.exec_kept
            } else {
                None
            },
            wave_nonzero: self
                .wave_nonzero
                .intersection(&o.wave_nonzero)
                .copied()
                .collect(),
            live_quads: self
                .live_quads
                .intersection(&o.live_quads)
                .copied()
                .collect(),
            in_visit: self
                .in_visit
                .iter()
                .filter(|(r, v)| o.in_visit.get(r) == Some(v))
                .map(|(r, v)| (*r, *v))
                .collect(),
            stored: self.stored || o.stored,
            lane_fault: self.lane_fault || o.lane_fault,
        }
    }

    /// Whether `self` (a loop header's assumption) covers `o` (a back edge): joining
    /// changes no fact that is read, so translating the loop body again gives the same.
    pub fn covers(&self, o: &Flow) -> bool {
        let j = self.join(o);
        j.spread == self.spread
            && j.all_active == self.all_active
            && j.active_masks == self.active_masks
            && j.diverged == self.diverged
            && j.mode == self.mode
            && j.exec_and == self.exec_and
            && j.full == self.full
            && j.within == self.within
            && j.consts == self.consts
            && j.exec_kept == self.exec_kept
            && j.wave_nonzero == self.wave_nonzero
            && j.live_quads == self.live_quads
            && j.in_visit == self.in_visit
            && j.stored == self.stored
            && j.lane_fault == self.lane_fault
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
    /// Every emitted invocation starts in EXEC, supplied explicitly by the ABI.
    pub initially_active: bool,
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
    /// The static facts at the point being translated (spreads, divergence, uniform
    /// VGPRs, MODE: the launch value, changed by `s_setreg_imm32_b32`, unknown after an
    /// `s_setreg_b32` from a register).
    pub flow: Flow,
    /// The per-lane regions being translated, innermost last (H-pas): each instance has a
    /// fresh tag; scalar writes here are diverged with the innermost tag.
    pub frames: Vec<u32>,
    next_frame: u32,
    /// Whether the instruction being translated read a diverged register of a region
    /// that is not being translated (its value is not this region's).
    pub read_foreign: bool,
    /// Whether the EXEC read being made is the EXEC test of a vector write (`live`): the
    /// one vector read of a diverged mask allowed (H-pas, ASSUMED: this lane's bit of
    /// EXEC is the bit of its own path).
    exec_live: bool,
    /// Whether the instruction being translated is a scalar ALU instruction that only
    /// writes scalar registers (it may read diverged values and carries their divergence
    /// on). Derived from the instruction in [`Ctx::at`] (review C1); every other read is
    /// strict: a branch, a call or return target, a message, a vector instruction. SOPP
    /// and SMRD are strict too: an intended over-refusal (no SOPP instruction but a
    /// branch or `s_sendmsg` reads a register, and scalar memory is piece 8d).
    pub scalar_consumer: bool,
    /// Whether the instruction being translated is SMRD (for the refusal's text only).
    smrd: bool,
    /// Whether it read a diverged register.
    pub read_diverged: bool,
    /// The VA of the subroutine being inlined, if one is (`s_getpc_b64` in it).
    pub prog_va: Option<u64>,
    /// Whether MODE.VSKIP can be set somewhere in the program (vector instructions are
    /// then emitted under a test of it).
    pub vskip_possible: bool,
    /// Whether the program (or a subroutine) has a vector store (port 8d, rule R-M7).
    pub stores_possible: bool,
    /// For a register in [`Flow::exec_and`], a variable holding the wave-wide answer of
    /// a branch on it (u32 0 or 1).
    shadows: BTreeMap<StateReg, Word>,
    /// The instruction being translated, for errors raised by register access.
    cur: (usize, &'static str),
    /// Whether the instruction being translated may read per-lane masks (it is bitwise).
    pub lane_ok: bool,
    /// Whether it did.
    pub lane_read: bool,
    /// Registers the instruction being translated wrote.
    pub touched: Vec<StateReg>,
    /// Covering byte spans of statically matching buffer address families.
    pub fetch_plans: HashMap<crate::mem::FetchKey, u32>,
    /// The program function (index in the module), where [`Ctx::in_entry`] emits.
    prog_fn: Option<usize>,
    /// [`HostAbi::image_parameter_root`], emitted once in the program's entry block.
    image_root: Option<Option<Word>>,
    /// The MIMG instruction being translated: parameter words it loaded, in its first
    /// block ([`Ctx::image_parameter`]).
    image_site: Option<ImageSite>,
    /// The main program, for the whole-program proof of [`Ctx::kept`].
    pub main: Option<&'a opgpu_gcn::cfg::Program>,
    /// [`crate::scc_mask::outside_exec_stays_out`] by main-program dword offset.
    stays_out: HashMap<usize, bool>,
    /// Its program-wide facts, computed at the first use.
    whole: Option<crate::scc_mask::Whole>,
}

/// Image parameter words of one MIMG instruction. They are loaded in the block where
/// its translation starts, which dominates all of its code, so each word is loaded once
/// per instruction however many taps, levels and checks read it.
struct ImageSite {
    function: usize,
    block: usize,
    words: HashMap<(usize, usize), Word>,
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
            flow: Flow {
                mode: Some(launch.mode & 0x3ff),
                all_active: launch.initially_active,
                ..Flow::default()
            },
            launch,
            frames: Vec::new(),
            next_frame: 1,
            read_foreign: false,
            exec_live: false,
            scalar_consumer: false,
            smrd: false,
            read_diverged: false,
            prog_va: None,
            vskip_possible: launch.mode >> 28 & 1 == 1,
            stores_possible: false,
            shadows: BTreeMap::new(),
            cur: (0, "?"),
            lane_ok: false,
            lane_read: false,
            touched: Vec::new(),
            fetch_plans: HashMap::new(),
            prog_fn: None,
            image_root: None,
            image_site: None,
            main: None,
            stays_out: HashMap::new(),
            whole: None,
        }
    }

    /// Record the program function: [`Ctx::in_entry`] and the image parameter cache
    /// only emit there.
    pub fn set_program_function(&mut self) {
        self.prog_fn = self.s.b.selected_function();
    }

    /// Start translating a MIMG instruction: parameter words are cached from here,
    /// in the current block, until [`Ctx::end_image_site`].
    pub fn begin_image_site(&mut self) {
        self.image_site = match (self.s.b.selected_function(), self.s.b.selected_block()) {
            (Some(function), Some(block)) => Some(ImageSite {
                function,
                block,
                words: HashMap::new(),
            }),
            _ => None,
        };
    }

    /// The MIMG instruction is translated: its cached words no longer dominate.
    pub fn end_image_site(&mut self) {
        self.image_site = None;
    }

    /// Word `word` of instruction `o`'s image parameter record (whose CPU value is
    /// `value`). Inside a MIMG translation the load is emitted once, at the end of the
    /// instruction's first block (before its terminator if it has one), and reused.
    pub fn image_parameter(&mut self, o: usize, word: usize, value: u32) -> CResult<Word> {
        let here = self.s.b.selected_function();
        let site = self
            .image_site
            .as_ref()
            .filter(|site| here == Some(site.function))
            .map(|site| (site.block, site.words.get(&(o, word)).copied()));
        let root = if here.is_some() && here == self.prog_fn {
            self.image_root()?
        } else {
            None
        };
        match site {
            Some((_, Some(v))) => Ok(v),
            Some((block, None)) => {
                let v = self.at_block_end(block, |c| {
                    c.abi
                        .image_parameter(&mut c.s, root, o, word, value)
                        .map_err(abi(Some(o)))
                })?;
                if let Some(site) = self.image_site.as_mut() {
                    site.words.insert((o, word), v);
                }
                Ok(v)
            }
            None => self
                .abi
                .image_parameter(&mut self.s, root, o, word, value)
                .map_err(abi(Some(o))),
        }
    }

    /// Word `word + index * stride` of instruction `o`'s image parameter record, for a
    /// run-time `index` (u32) below `values.len()` (`values`: the CPU words). Emitted
    /// where it is used: it depends on a value computed there.
    pub fn image_parameter_indexed(
        &mut self,
        o: usize,
        word: usize,
        index: Word,
        stride: usize,
        values: &[u32],
    ) -> CResult<Word> {
        let here = self.s.b.selected_function();
        let root = if here.is_some() && here == self.prog_fn {
            self.image_root()?
        } else {
            None
        };
        self.abi
            .image_parameter_indexed(&mut self.s, root, o, word, index, stride, values)
            .map_err(abi(Some(o)))
    }

    /// [`HostAbi::image_parameter_root`], asked once and emitted in the entry block.
    fn image_root(&mut self) -> CResult<Option<Word>> {
        if let Some(root) = self.image_root {
            return Ok(root);
        }
        let root = self.in_entry(|c| c.abi.image_parameter_root(&mut c.s).map_err(abi(None)))?;
        self.image_root = Some(root);
        Ok(root)
    }

    /// Run `f` (straight-line code) at the end of block `block` of the selected
    /// function, before its merge instruction and terminator if it has them.
    fn at_block_end<T>(
        &mut self,
        block: usize,
        f: impl FnOnce(&mut Self) -> CResult<T>,
    ) -> CResult<T> {
        use rspirv::spirv::Op as O;
        let cur = self.s.b.selected_block();
        if cur == Some(block) {
            return f(self);
        }
        let function = self
            .s
            .b
            .selected_function()
            .ok_or(CompileError::Shape("image parameter outside a function"))?;
        let tail = {
            let insts = &mut self.s.b.module_mut().functions[function].blocks[block].instructions;
            let keep = insts
                .iter()
                .rposition(|i| {
                    !matches!(
                        i.class.opcode,
                        O::Branch
                            | O::BranchConditional
                            | O::Switch
                            | O::Return
                            | O::ReturnValue
                            | O::Kill
                            | O::Unreachable
                            | O::SelectionMerge
                            | O::LoopMerge
                    )
                })
                .map_or(0, |at| at + 1);
            insts.split_off(keep)
        };
        self.s.b.select_block(Some(block))?;
        let r = f(self);
        let after = self.s.b.selected_block();
        self.s.b.module_mut().functions[function].blocks[block]
            .instructions
            .extend(tail);
        self.s.b.select_block(cur)?;
        if after != Some(block) {
            return Err(CompileError::Shape(
                "an image parameter load is not straight-line code",
            ));
        }
        r
    }

    /// Start translating instruction `i` at `o`.
    pub fn at(&mut self, o: usize, i: &Instruction) {
        self.cur = (o, i.name());
        self.scalar_consumer = matches!(
            i.format,
            Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc
        ) && !matches!(i.name(), "s_setpc_b64" | "s_swappc_b64");
        self.smrd = i.format == Format::Smrd;
        self.lane_ok = false;
        self.lane_read = false;
        self.read_diverged = false;
        self.read_foreign = false;
        self.touched.clear();
    }

    /// Nesting depth of per-lane control flow.
    pub fn divergent(&self) -> usize {
        self.frames.len()
    }

    /// Enter a per-lane region instance. Its tag is fresh, so no mask has a fact of it
    /// yet; masks of an earlier visit of the same selection in a loop died at the loop
    /// header (the join with the entry state, `flow::Emitter::lp`).
    pub fn enter(&mut self) {
        let t = self.fresh();
        self.frames.push(t);
    }

    /// Rule R-f2 at the exit of instance `tag` (in the state `f` leaving it): EXEC written
    /// there has an exact bit in every lane (the lanes waiting at the exit are outside
    /// EXEC in the hardware as in their own copy), but not one 64-bit value.
    pub fn exec_out(f: &mut Flow, tag: u32) {
        for r in [StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi)] {
            if f.diverged.get(&r) == Some(&tag) {
                f.diverged.remove(&r);
                if f.spread.get(&r).is_none_or(|s| *s == Spread::Wave) {
                    f.spread.insert(r, Spread::Lane);
                }
            }
        }
    }

    /// Whether operand mask `lo` holds only lanes of the current visit of the innermost
    /// instance (rules R-a, R-b): EXEC itself, or a mask with that [`Flow::in_visit`] tag,
    /// readable here.
    pub fn in_visit(&self, lo: StateReg) -> bool {
        if lo == StateReg::Exec(Half::Lo) {
            return true;
        }
        let Some(hi) = pair_hi(lo) else { return false };
        self.frames
            .last()
            .is_some_and(|t| self.flow.in_visit.get(&lo) == Some(t))
            && self.vector_readable(lo)
            && self.vector_readable(hi)
    }

    /// A fresh region tag (numbered in translation order, so each attempt of a program
    /// numbers alike).
    pub fn fresh(&mut self) -> u32 {
        let t = self.next_frame;
        self.next_frame += 1;
        t
    }

    /// Enter a per-lane region instance with tag `t` from [`Ctx::fresh`].
    pub fn enter_with(&mut self, t: u32) {
        self.frames.push(t);
    }

    /// Leave the innermost per-lane region instance.
    pub fn leave(&mut self) {
        self.frames.pop();
    }

    /// Whether diverged tag `t` belongs to a region instance being translated: every lane
    /// that reaches this point in it ran the write (a write in a nested per-lane arm has
    /// that arm's tag; a value from an earlier loop iteration was made [`FOREIGN`] at the
    /// loop header).
    pub fn active(&self, t: u32) -> bool {
        t != FOREIGN && self.frames.contains(&t)
    }

    /// At a loop header: diverged values of regions inside the loop come from another
    /// iteration and no region may read them.
    pub fn foreignize(f: &mut Flow, frames: &[u32]) {
        for t in f.diverged.values_mut() {
            if !frames.contains(t) {
                *t = FOREIGN;
            }
        }
    }

    /// After an instruction: what it wrote is diverged, with the innermost region's tag,
    /// if it ran under per-lane control flow; [`FOREIGN`] if it read a value of a region
    /// not being translated (VGPRs are per lane anyway).
    pub fn done(&mut self) {
        let tag = if self.read_foreign {
            Some(FOREIGN)
        } else if let Some(&t) = self.frames.last() {
            Some(t)
        } else if self.read_diverged {
            Some(FOREIGN)
        } else {
            None
        };
        for r in std::mem::take(&mut self.touched) {
            if matches!(r, StateReg::Vgpr(_)) {
                continue;
            }
            match tag {
                Some(t) => {
                    self.flow.diverged.insert(r, t);
                }
                None => {
                    self.flow.diverged.remove(&r);
                }
            }
        }
    }

    /// The facts at this point, with the definitely-written set.
    pub fn snapshot(&self) -> Flow {
        Flow {
            definite: self.regs.definite.clone(),
            ..self.flow.clone()
        }
    }

    /// Continue from the facts `f`.
    pub fn restore(&mut self, f: Flow) {
        self.regs.definite = f.definite.clone();
        self.flow = f;
    }

    /// The variable of `r`'s EXEC-AND answer ([`Ctx::shadows`]).
    pub fn shadow(&mut self, r: StateReg) -> Word {
        if let Some(&v) = self.shadows.get(&r) {
            return v;
        }
        let u32 = self.s.t.u32;
        let v = self.s.global(u32, StorageClass::Private);
        self.shadows.insert(r, v);
        v
    }

    /// Whether mask `a` is known to be a subset of mask `b` (low halves), through a
    /// chain of [`Flow::within`].
    pub fn within(&self, a: StateReg, b: StateReg) -> bool {
        let mut x = a;
        for _ in 0..16 {
            match self.flow.within.get(&x) {
                Some(&y) if y == b => return true,
                Some(&y) => x = y,
                None => return false,
            }
        }
        false
    }

    /// Whether EXEC is known not to be 0 in hardware here: EXEC is unchanged since the
    /// entry of an arm instance being translated that only lanes in EXEC take
    /// ([`Flow::exec_kept`]).
    pub fn exec_nonzero(&self) -> bool {
        self.flow.exec_kept.is_some_and(|t| self.active(t))
    }

    /// Whether `r` is diverged.
    pub fn diverged(&self, r: StateReg) -> bool {
        self.flow.diverged.contains_key(&r)
    }

    /// Whether `r` may be read by a vector instruction, a branch or a message here: not
    /// diverged, or diverged in a region instance being translated.
    pub fn vector_readable(&self, r: StateReg) -> bool {
        self.flow.diverged.get(&r).is_none_or(|&t| self.active(t))
    }

    fn err(&self, why: &'static str) -> CompileError {
        CompileError::Unsupported {
            offset: self.cur.0,
            name: self.cur.1,
            why,
        }
    }

    /// Guide 3.6.1 and `op-3yj.1`: a register outside the wave's allocation.
    pub(crate) fn check(&self, r: StateReg) -> CResult<()> {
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
        self.flow.spread.get(&r).copied().unwrap_or(Spread::Wave)
    }

    /// Record how `r` (just written) is spread.
    pub fn mark(&mut self, r: StateReg, sp: Spread) {
        if sp == Spread::Wave {
            self.flow.spread.remove(&r);
        } else {
            self.flow.spread.insert(r, sp);
        }
    }

    fn note_diverged(&mut self, r: StateReg) -> CResult<()> {
        if let Some(&t) = self.flow.diverged.get(&r) {
            self.read_diverged = true;
            if self.exec_live && matches!(r, StateReg::Exec(_)) {
                // The documented exception: this lane's EXEC bit, for the EXEC test of a
                // vector write, is trusted (H-pas, ASSUMED), but only inside the region
                // instance that wrote EXEC (review C6). Outside it, a lane that skipped a
                // write of EXEC in that region (`s_mov_b64 exec, -1`) holds another bit
                // than the hardware's.
                if !self.active(t) {
                    self.read_foreign = true;
                    return Err(self.err(
                        "a vector instruction under an EXEC written under per-lane control \
                         flow, outside that region (H-pas, not proven)",
                    ));
                }
                return Ok(());
            }
            if !self.active(t) {
                self.read_foreign = true;
                if !self.scalar_consumer && self.smrd {
                    return Err(self.err(
                        "a scalar value written under per-lane control flow is read by a \
                         scalar memory instruction outside that region (H-pas, not proven)",
                    ));
                }
                if !self.scalar_consumer {
                    return Err(self.err(
                        "a scalar value written under per-lane control flow is read by a \
                         vector instruction outside that region (H-pas, not proven)",
                    ));
                }
            }
        }
        Ok(())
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
            Spread::Any | Spread::Diverged => {
                return Err(
                    self.err("SCC of a per-lane mask (a whole-wave reduction; design note W3)")
                )
            }
        }
        self.note_diverged(r)?;
        self.regs.get(&mut self.s, r)
    }

    /// The old value of VGPR `r` that a predicated write keeps in the invocations outside
    /// EXEC (research note `s35-ps-ancillary.md`). Where EXEC is in [`Flow::live_quads`],
    /// it is the WQM of the mask `T` a W3 branch tested: an invocation outside it is a
    /// dead lane (its whole quad has `T` = 0), which `scc_mask.rs` proves has no effect on
    /// any path from the branch. The same holds where the lanes outside EXEC stay outside
    /// it up to the end of the main program on every path
    /// ([`crate::scc_mask::outside_exec_stays_out`], research note `s35-views-undef.md`).
    /// Its kept value is then never observed, so the read does not count as a read of
    /// the value at wave start (`observed_first`): a VGPR the launch leaves undefined may
    /// be kept there. Not under VSKIP, where a lane in EXEC may keep it too.
    pub fn kept(&mut self, r: StateReg) -> CResult<Word> {
        let (el, eh) = (StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi));
        let observed = self.regs.observed_first.contains(&r);
        // The second proof is about the hardware's lanes, not about facts of this
        // translation, so per-lane control flow does not matter: the predicated write
        // selects by the invocation's own EXEC bit (`Ctx::live`) there too.
        let dead_outside = matches!(r, StateReg::Vgpr(_))
            && !self.vskip_possible
            && ((self.divergent() == 0
                && !self.diverged(el)
                && !self.diverged(eh)
                && self.flow.live_quads.contains(&el))
                || !observed && !self.regs.definite.contains(&r) && self.stays_out());
        let v = self.get(r)?;
        if dead_outside && !observed {
            self.regs.observed_first.remove(&r);
        }
        Ok(v)
    }

    /// Whether the lanes outside EXEC at the instruction being translated stay outside
    /// EXEC to the end of the main program (cached by offset; false in a subroutine).
    fn stays_out(&mut self) -> bool {
        let (Some(p), None) = (self.main, self.prog_va) else {
            return false;
        };
        let o = self.cur.0;
        if let Some(&v) = self.stays_out.get(&o) {
            return v;
        }
        let v = p
            .blocks
            .iter()
            .position(|b| (b.start..b.end).contains(&o))
            .and_then(|b| {
                let at = p.instructions(b).iter().position(|(x, _)| *x == o)?;
                let w = self
                    .whole
                    .get_or_insert_with(|| crate::scc_mask::Whole::of(p));
                Some(crate::scc_mask::outside_exec_stays_out(p, w, b, at))
            })
            .unwrap_or(false);
        self.stays_out.insert(o, v);
        v
    }

    /// Load `r` for its own lane's bit only (a mask consumer): no spread check.
    pub fn get_bits(&mut self, r: StateReg) -> CResult<Word> {
        self.check(r)?;
        if self.spread(r) == Spread::Any {
            return Err(self.err("SCC of a per-lane mask (a whole-wave reduction; design note W3)"));
        }
        // A vector read of a mask's bit follows the same rule as any read: inside the
        // region instance that wrote it, or the EXEC test of a write (`live`).
        self.note_diverged(r)?;
        self.regs.get(&mut self.s, r)
    }

    /// Store `v` (u32) to `r`; `r` is then the same in every invocation unless marked.
    pub fn set(&mut self, r: StateReg, v: Word) -> CResult<()> {
        self.check(r)?;
        self.flow.fetch_proofs.retain(|k, _| !k.depends(r));
        self.flow.spread.remove(&r);
        // Facts on a 64-bit pair end with a write to either half.
        if let Some(lo) = pair_lo(r) {
            self.flow.exec_and.remove(&lo);
            self.flow.full.remove(&lo);
            self.flow.active_masks.remove(&lo);
            self.flow.within.remove(&lo);
            self.flow.within.retain(|_, b| *b != lo);
            self.flow.in_visit.remove(&lo);
            self.flow.wave_nonzero.remove(&lo);
            self.flow.live_quads.remove(&lo);
            if lo == StateReg::Exec(Half::Lo) {
                self.flow.exec_kept = None;
            }
        }
        self.flow.consts.remove(&r);
        match r {
            StateReg::Exec(_) => {
                self.flow.epoch += 1;
                self.flow.all_active = false;
            }
            StateReg::Vgpr(n) => {
                self.flow.uniform.remove(&n);
            }
            _ => {}
        }
        self.touched.push(r);
        self.regs.set(&mut self.s, r, v)
    }

    /// Store `v` (u32) to `r` without counting it as a write by the program (initial
    /// values).
    pub fn init(&mut self, r: StateReg, v: Word) -> CResult<()> {
        let p = self.regs.var(&mut self.s, r);
        Ok(self.s.store(p, v)?)
    }

    /// A call target or return address (review C1): refused when either half is diverged,
    /// in any region (each invocation would go to its own path's address).
    pub fn control64(&mut self, lo: StateReg, hi: StateReg) -> CResult<Word> {
        if self.diverged(lo) || self.diverged(hi) {
            return Err(self.err(
                "a call target or return address written under per-lane control flow \
                 (H-pas, not proven)",
            ));
        }
        self.get64(lo, hi)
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

    /// Report `fault` in this invocation when `when` (bool) holds, and stop it there: the
    /// interpreter stops the wave at the same error, and a program that went on could
    /// loop for ever where the interpreter ended (the program function returns; the
    /// ABI's end still runs, and is not meaningful then: [`HostAbi::end`]).
    pub fn fault_stop(&mut self, fault: crate::abi::Fault, o: usize, when: Word) -> CResult<()> {
        self.fault_stop_value(fault, o, when, None)
    }

    /// The same stopping path, optionally retaining an offending raw u32 value.
    pub fn fault_stop_value(
        &mut self,
        fault: crate::abi::Fault,
        o: usize,
        when: Word,
        value: Option<Word>,
    ) -> CResult<()> {
        let (stop, go) = (self.s.b.id(), self.s.b.id());
        self.s
            .b
            .selection_merge(go, rspirv::spirv::SelectionControl::NONE)?;
        self.s.b.branch_conditional(when, stop, go, [])?;
        self.s.b.begin_block(Some(stop))?;
        // Record only on the stopping path. Successful accesses do not touch
        // the invocation's fault accumulator or pass it through a helper.
        let yes = self.s.boolc(true);
        match value {
            Some(value) => self.abi.fault_value(&mut self.s, fault, o, yes, value),
            None => self.abi.fault(&mut self.s, fault, o, yes),
        }
        .map_err(abi(Some(o)))?;
        self.s.b.ret()?;
        self.s.b.begin_block(Some(go))?;
        Ok(())
    }

    /// Run `f` with the function's entry block selected, so that what it emits dominates
    /// the whole program (values cached across instructions, which may sit in
    /// conditional blocks).
    fn in_entry<T>(&mut self, f: impl FnOnce(&mut Self) -> CResult<T>) -> CResult<T> {
        debug_assert!(self.prog_fn.is_none() || self.s.b.selected_function() == self.prog_fn);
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
        if let Some(va) = self.prog_va {
            return self.in_entry(|c| c.abi.subroutine_va(&mut c.s, va).map_err(abi(Some(o))));
        }
        if let Some(v) = self.code_va {
            return Ok(v);
        }
        let v = self.in_entry(|c| c.abi.code_va(&mut c.s).map_err(abi(Some(o))))?;
        self.code_va = Some(v);
        Ok(v)
    }

    /// Every invocation executing this point is in EXEC, either by the launch
    /// proof or the active arm of an unchanged EXEC test. Parked invocations do
    /// not execute that SPIR-V arm, so a write there needs no old destination.
    pub fn proven_active(&self) -> bool {
        self.flow.all_active || self.exec_nonzero()
    }
    /// Whether this lane is in EXEC (bool); the lane is masked to 0-63.
    pub fn live(&mut self, o: usize) -> CResult<Word> {
        if self.proven_active() {
            return Ok(self.s.boolc(true));
        }
        self.exec_live = true;
        let b = self.lane_bit(o, StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi));
        self.exec_live = false;
        b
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
    pub flow: &'b Flow,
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
        if self.flow.diverged.contains_key(&r) {
            return Spread::Diverged;
        }
        self.flow.spread.get(&r).copied().unwrap_or(Spread::Wave)
    }
}
