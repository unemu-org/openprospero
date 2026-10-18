// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The host ABI: the one narrow interface between the recompiler and whoever runs its
//! modules (chapter 09, "Shadery"; design: `docs/research/port-gcn-spirv-design.md`).
//!
//! The recompiler never names a descriptor set, a binding, a push-constant offset, a
//! builtin or an execution model. Everything that depends on how the module is run goes
//! through [`HostAbi`]: where a register's value at wave start comes from, which wave lane
//! this invocation is, where an `exp` goes, how `v_interp_*` reads its parameters, what a
//! runtime fault does. The executor (port 9) implements it for Vulkan graphics and compute
//! stages; the differential test implements it for a compute dispatch whose 64 invocations
//! are one wave and whose state lives in storage buffers.

use rspirv::spirv::Word;

pub use opgpu_gcn::decode::ExportTarget;

use crate::spv::Spv;

/// One half of a 64-bit register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Half {
    /// Bits 31:0.
    Lo,
    /// Bits 63:32.
    Hi,
}

/// A piece of wave state, 32 bits wide.
///
/// Scalar state (SGPRs, EXEC, VCC, SCC, M0, MODE) is the same in every invocation of a
/// wave: everything the scalar unit computes is computed identically by all of them. VGPRs
/// are per invocation. The exception is a mask written by a vector instruction, which each
/// invocation holds for its own lane only ([`Spread`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StateReg {
    /// SGPR `n` (0-103).
    Sgpr(u8),
    /// VGPR `n` (0-255) of this invocation's lane.
    Vgpr(u8),
    /// EXEC.
    Exec(Half),
    /// VCC.
    Vcc(Half),
    /// SCC, 0 or 1.
    Scc,
    /// M0.
    M0,
    /// The MODE hardware register.
    Mode,
}

/// How a register's value is spread over the invocations of a wave at the end of the
/// program (port 8b, `mask.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spread {
    /// The same in every invocation: the register's value.
    Wave,
    /// A per-lane mask: invocation `L` holds the correct bit `L` (of the 64-bit pair this
    /// half belongs to); its other bits mean nothing. The value is the OR, over the lanes,
    /// of each lane's own bit.
    Lane,
    /// A per-lane SCC: each invocation holds 0 or 1 and the value is their OR (SCC of a
    /// bitwise operation on a per-lane mask: "result != 0").
    Any,
    /// Written under per-lane control flow (port 8c, hypothesis H-pas): each invocation
    /// holds the value of the path its lane took, which is not a wave value. Not
    /// comparable with the wave's state.
    Diverged,
}

/// One `exp` instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportSite {
    /// Offset of the instruction (dwords).
    pub offset: usize,
    /// How many `exp` instructions the translation emitted before this one (a site
    /// number: in a loop or a duplicated tail one site runs several times or exists twice).
    pub index: usize,
    /// TGT.
    pub target: ExportTarget,
    /// EN.
    pub en: u8,
    /// COMPR.
    pub compr: bool,
    /// DONE.
    pub done: bool,
    /// VM.
    pub vm: bool,
}

/// The VINTRP opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterpOp {
    /// `v_interp_p1_f32`: `D = P10 * S + P0`.
    P1,
    /// `v_interp_p2_f32`: `D = P20 * S + D`.
    P2,
    /// `v_interp_mov_f32` with its parameter selector (0: P10, 1: P20, 2: P0).
    Mov(u8),
}

/// One VINTRP instruction in one invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interp {
    /// Offset of the instruction.
    pub offset: usize,
    /// The opcode.
    pub op: InterpOp,
    /// ATTR.
    pub attr: u8,
    /// ATTRCHAN.
    pub chan: u8,
    /// M0 (u32): parameter base and primitive mask, as the guide (10.3.2) defines them.
    pub m0: Word,
    /// The barycentric VGPR (u32 bits); unused by `v_interp_mov_f32`.
    pub s: Word,
    /// The destination VGPR's current value (u32 bits), which `v_interp_p2_f32` adds to.
    pub d: Word,
    /// Whether this lane is in EXEC (bool). Lanes outside EXEC keep their value; the
    /// recompiler applies that, the ABI must not fault for them.
    pub live: Word,
    /// The float environment the program runs in, for an ABI that computes the result
    /// itself ([`crate::float::mad`]).
    pub float: crate::float::FloatEnv,
}

/// An `s_sendmsg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Message {
    /// Offset of the instruction.
    pub offset: usize,
    /// How many messages the program sent before this one.
    pub index: usize,
    /// SIMM16.
    pub simm16: u16,
}

/// A condition only known when the module runs that the recompiler cannot translate. The
/// ABI reports it (it must not be lost); the module's result is then not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fault {
    /// `v_div_scale_f32` in a lane whose operands need scaling: the guide gives no
    /// algorithm (as `gcn::interp`).
    DivScale,
    /// `v_div_fmas_f32` in a lane with VCC set (the scale is not in the guide).
    DivFmas,
    /// `s_swappc_b64` to an address no registered subroutine has (the interpreter's
    /// `NoSubroutine`).
    NoSubroutine,
    /// A subroutine's `s_setpc_b64` to another address than the one after the call (the
    /// interpreter's `BadReturn`).
    BadReturn,
}

impl Fault {
    /// Bit of the fault in a fault mask.
    pub fn bit(self) -> u32 {
        match self {
            Fault::DivScale => 1,
            Fault::DivFmas => 2,
            Fault::NoSubroutine => 4,
            Fault::BadReturn => 8,
        }
    }
}

/// Why the ABI refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiError {
    /// The stage or the ABI does not provide what the program needs.
    Unsupported(&'static str),
    /// A register is read before it is written and the launch does not define its value.
    Undefined(StateReg),
    /// The SPIR-V builder failed.
    Spirv(String),
}

impl AbiError {
    /// A short name for counting refusals by reason.
    pub fn reason(&self) -> &'static str {
        match self {
            AbiError::Unsupported(s) => s,
            AbiError::Undefined(_) => "undefined initial register",
            AbiError::Spirv(_) => "spirv builder",
        }
    }
}

impl std::fmt::Display for AbiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AbiError::Unsupported(s) => write!(f, "{s}"),
            AbiError::Undefined(r) => write!(f, "{r:?} is read before it is written"),
            AbiError::Spirv(e) => write!(f, "SPIR-V builder: {e}"),
        }
    }
}

impl From<rspirv::dr::Error> for AbiError {
    fn from(e: rspirv::dr::Error) -> Self {
        AbiError::Spirv(format!("{e:?}"))
    }
}

/// Read access to the wave state at the end of the program ([`HostAbi::end`]).
pub trait State {
    /// The module under construction.
    fn spv(&mut self) -> &mut Spv;
    /// The current value of `r` (u32).
    fn load(&mut self, r: StateReg) -> Result<Word, AbiError>;
    /// Whether the program wrote `r`. A register it neither wrote nor read still holds its
    /// value at wave start; loading it here makes the module read that value first.
    fn written(&self, r: StateReg) -> bool;
    /// How the value [`State::load`] gives is spread over the wave's invocations.
    fn spread(&self, r: StateReg) -> Spread;
}

/// How the recompiled module meets the host. Every method that emits code does so into
/// the block the recompiler has selected in [`Spv::b`]; `begin` and `entry` run outside
/// any function.
pub trait HostAbi {
    /// Before anything else: declare the interface the ABI needs (buffers, builtins).
    fn begin(&mut self, spv: &mut Spv) -> Result<(), AbiError>;
    /// The value of `r` at wave start (u32). Called once per register the program reads
    /// before writing it, in a function that runs before the program.
    fn initial(&mut self, spv: &mut Spv, r: StateReg) -> Result<Word, AbiError>;
    /// This invocation's lane in its wave (u32). The contract is 0-63, each lane of a wave
    /// once; the recompiler masks the value with 63 where it shifts by it.
    fn lane(&mut self, spv: &mut Spv) -> Result<Word, AbiError>;
    /// The wave's SGPR allocation, one number (`PGM_RSRC1.SGPRS`: `(SGPRS + 1) * 8`;
    /// `opgpu_drawstate::launch::Rsrc1::sgprs`). An indexed SGPR (`s_movrel*`) at or past it
    /// is out of range (guide 3.6.1); at most the 104 architectural SGPRs count.
    fn sgpr_allocation(&mut self) -> Result<u32, AbiError>;
    /// The wave's VGPR allocation (`PGM_RSRC1.VGPRS`: `(VGPRS + 1) * 4`;
    /// `opgpu_drawstate::launch::Rsrc1::vgprs`); at most 256 count. A VGPR named at or past
    /// it is a compile error; an indexed one (`v_movrel*`) is out of range (guide 3.6.1).
    fn vgpr_allocation(&mut self) -> Result<u32, AbiError>;
    /// MODE at wave start (guide table 3.3): `PGM_RSRC1` gives FLOAT_MODE (bits 7:0),
    /// DX10_CLAMP (bit 8) and IEEE (bit 9); the other fields start at 0. The recompiler
    /// lowers float instructions for this value, and the MODE register starts with it.
    fn initial_mode(&mut self) -> Result<u32, AbiError>;
    /// GPU VA of the program's first instruction (u64), for `s_getpc_b64`.
    fn code_va(&mut self, spv: &mut Spv) -> Result<Word, AbiError>;
    /// An `exp`: the four source VGPRs (u32 bits, whatever EN says) and whether this lane
    /// is in EXEC (bool).
    fn export(
        &mut self,
        spv: &mut Spv,
        site: &ExportSite,
        data: [Word; 4],
        live: Word,
    ) -> Result<(), AbiError>;
    /// A VINTRP result for this lane (u32 bits of the f32).
    fn interpolate(&mut self, spv: &mut Spv, i: &Interp) -> Result<Word, AbiError>;
    /// An `s_sendmsg` with the M0 and EXEC (lo, hi) it carries.
    fn message(
        &mut self,
        spv: &mut Spv,
        m: &Message,
        m0: Word,
        exec: [Word; 2],
    ) -> Result<(), AbiError>;
    /// An `s_barrier`.
    fn barrier(&mut self, spv: &mut Spv, offset: usize) -> Result<(), AbiError>;
    /// Report `fault` when `when` (bool) holds.
    fn fault(
        &mut self,
        spv: &mut Spv,
        fault: Fault,
        offset: usize,
        when: Word,
    ) -> Result<(), AbiError>;
    /// After the program's last instruction (`s_endpgm`).
    ///
    /// The final register state is not an output of a shader: `s_endpgm` terminates the
    /// wave (Sea Islands guide, 4.1), so no instruction reads its registers afterwards;
    /// only exports, memory writes and messages leave the program. A register whose spread is [`Spread::Diverged`] holds, in each
    /// invocation, the value of its own lane's path; an implementation that reads the
    /// state here (the test ABI does) must not take it as the wave's value (review R4).
    ///
    /// An invocation stopped by a runtime fault ([`HostAbi::fault`]) returns from the
    /// program early, and `end` still runs for it, with the facts of the program's normal
    /// ends: its state is then not meaningful (review S2). The interpreter stops the wave
    /// at the fault and runs no end; the test ABI compares only the fault words for such
    /// a run (`tests/support`, `check_faults`).
    fn end(&mut self, state: &mut dyn State) -> Result<(), AbiError>;
    /// After the module's functions: declare the entry point for `main` and its modes.
    fn entry(&mut self, spv: &mut Spv, main: Word) -> Result<(), AbiError>;
}
