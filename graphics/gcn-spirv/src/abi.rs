// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The host ABI: the one narrow interface between the recompiler and whoever runs its
//! modules (chapter 09, "Shaders"; design: `docs/research/port-gcn-spirv-design.md`).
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
    /// A memory access (SMRD, MUBUF, MTBUF) in range of its resource whose word the page
    /// table does not map, or maps without the needed permission (the interpreter's
    /// `Memory`; port 8d).
    Memory,
    /// A buffer instruction with a V# whose TYPE is not a buffer (the interpreter's
    /// "resource TYPE is not a buffer").
    Resource,
    /// A buffer instruction with a format known only at run time that is packed or
    /// invalid, or whose number format cannot be read or written at that width (the
    /// interpreter's "packed or invalid data format", "number format not readable",
    /// "number format not writable").
    Format,
    /// The ABI cannot give a VINTRP result in this lane ([`HostAbi::interpolate`]; the
    /// interpreter's "parameter outside the LDS allocation").
    Interp,
    /// Not a fault of this invocation: another invocation of the wave reported one, and
    /// this one stopped at its next loop iteration or subroutine return (port 8d review
    /// round 3, C2: the interpreter stops the whole wave at a fault).
    Wave,
    /// T#/S# words did not match the draw's admitted catalogue. The runtime must
    /// discard the draw and report the descriptor, never substitute a binding.
    ImageDescriptor,
    /// An implicit image operation needs a complete executing quad.
    ImageQuad,
    /// An image address value outside the domain whose meaning is established:
    /// a `get_resinfo` mip past LAST_LEVEL, or a cube face_id outside [0, 6) at
    /// an instruction with DA clear (docs/research/s35-cube-no-da.md). Finite-domain
    /// coordinate and LOD conversion no longer faults; it is reported as
    /// [`Diagnostic::ImageCoordinate`].
    ImageCoordinate,
    /// Reserved ABI bit from the original strict LOD profile. General finite
    /// quad gradients now use the documented software precision model.
    ImageLod,
    /// A surviving graphics invocation ended without a required data export.
    MissingExport,
    /// A surviving graphics invocation exported the same target more than once.
    DuplicateExport,
}

/// A non-fatal event the translated program reports and then goes on
/// ([`HostAbi::diagnostic`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Diagnostic {
    /// An image coordinate, LOD, bias, derivative input or depth reference was
    /// NaN, infinite, denormal or of magnitude at least 2^20, and was converted
    /// by the documented float-to-fixed rule (`docs/research/s35-image-coordinates.md`;
    /// `opgpu_gcn::interp::texture::coordinate`) instead of faulting.
    ImageCoordinate,
}

impl Fault {
    /// Every fault emitted by the recompiler, including non-image faults.
    /// Consumers must also report bits outside this catalogue explicitly.
    pub const ALL: [Self; 15] = [
        Self::DivScale,
        Self::DivFmas,
        Self::NoSubroutine,
        Self::BadReturn,
        Self::Memory,
        Self::Resource,
        Self::Format,
        Self::Wave,
        Self::Interp,
        Self::ImageDescriptor,
        Self::ImageQuad,
        Self::ImageCoordinate,
        Self::ImageLod,
        Self::MissingExport,
        Self::DuplicateExport,
    ];

    /// Bit of the fault in a fault mask.
    pub fn bit(self) -> u32 {
        match self {
            Fault::DivScale => 1,
            Fault::DivFmas => 2,
            Fault::NoSubroutine => 4,
            Fault::BadReturn => 8,
            Fault::Memory => 16,
            Fault::Resource => 32,
            Fault::Format => 64,
            Fault::Wave => 128,
            Fault::Interp => 256,
            Fault::ImageDescriptor => 1 << 11,
            Fault::ImageQuad => 1 << 12,
            Fault::ImageCoordinate => 1 << 13,
            Fault::ImageLod => 1 << 14,
            Fault::MissingExport => 1 << 9,
            Fault::DuplicateExport => 1 << 10,
        }
    }
}

/// A memory access the recompiler asks [`HostAbi::mem_word`] to translate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// A read of the word (the page's read permission).
    Read,
    /// A write of the word (the page's write permission).
    Write,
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
    /// Whether the device enabled Vulkan shaderResourceMinLod.
    fn shader_resource_min_lod(&self) -> bool {
        false
    }

    /// Allow ordered fetch tables for compatible buffer reads with stable inputs.
    /// Faults must be reported independently of their static instruction offset:
    /// one dynamic table row shares the call site's offset. Architectural register
    /// contents after a fatal fault must not be observable (as in `end`). Other
    /// ABIs keep individual instruction lowering and exact static offsets.
    fn buffer_fetch_tables(&self) -> bool {
        false
    }

    /// Optional contiguous read hint. Return a device address only when every
    /// byte in this aligned block has exactly the same permissions/feedback
    /// policy as mem_word; zero means unavailable and keeps the exact fallback.
    /// None means this ABI does not provide block hints.
    fn buffer_block(
        &mut self,
        _spv: &mut Spv,
        _va: Word,
        _bytes: u32,
        _first: u8,
    ) -> Result<Option<Word>, AbiError> {
        Ok(None)
    }
    /// A scalar/vector buffer word with its base SGPR slot. Graphics may use a
    /// host-resolved contiguous mirror range; misses must preserve mem_word's
    /// exact mapping/permission/fault contract. Other ABIs retain that path.
    fn buffer_word(
        &mut self,
        spv: &mut Spv,
        va: Word,
        access: Access,
        _first: u8,
    ) -> Result<Word, AbiError> {
        self.mem_word(spv, va, access)
    }
    /// Whether this binding has an exact finite bounded filtering profile.
    fn native_image_bounded(&self, _site: usize, _resource: usize, _sampler: usize) -> bool {
        false
    }
    /// The image stores unsigned guest component bits, converted by the same
    /// GCN helper as software texel reads (including normalized/float formats).
    fn native_image_raw(&self, _site: usize, _resource: usize, _sampler: usize) -> bool {
        false
    }
    /// This native image is a depth view with a comparison sampler.
    fn native_image_dref(&self, _site: usize, _resource: usize, _sampler: usize) -> bool {
        false
    }
    /// Hardware-sampling admission, independent of the backing image's width.
    fn native_image_hardware(&self, _site: usize, _resource: usize, _sampler: usize) -> bool {
        false
    }
    /// Over-budget compact hardware sampling (a subset of native_image_hardware).
    fn native_image_compact(&self, _site: usize, _resource: usize, _sampler: usize) -> bool {
        false
    }
    /// The runtime decision that left this candidate on software. Admission
    /// errors before translation are draw refusals, not software sampling sites.
    fn native_image_reason(
        &self,
        _site: usize,
        _resource: usize,
        _sampler: usize,
    ) -> crate::image::NativeReason {
        crate::image::NativeReason::HostUnavailable
    }
    /// A CPU-admitted native combined image sampler for this exact catalogue
    /// pair. None keeps the software path. Implementations key this selection
    /// and retain upload/descriptor owners through confirmed draw completion.
    fn native_image(
        &mut self,
        _spv: &mut Spv,
        _site: usize,
        _resource: usize,
        _sampler: usize,
    ) -> Result<Option<Word>, AbiError> {
        Ok(None)
    }
    /// Draw-time catalogue of admitted T#/S# values. An ABI can specialize the
    /// structural classes and supply values through image_parameter; the default
    /// embeds them. The shader compares its SGPR words on every MIMG. Memory
    /// uses the guest mirror through `mem_word`, unless native_image supplies
    /// the separately admitted native route for that exact pair.
    /// See `image::Resource::new` and `image::Sampler::new` for admission errors.
    fn images(&mut self, _offset: usize) -> Result<crate::image::Bindings, AbiError> {
        Err(AbiError::Unsupported(
            "image descriptor catalogue (port 8e)",
        ))
    }

    /// One word of a CPU-admitted image parameter record. Default ABIs keep
    /// static specialization; graphics loads the per-draw private buffer.
    /// `root` is the value [`HostAbi::image_parameter_root`] returned, emitted
    /// once in the program's entry block; it is `None` where that value does not
    /// dominate (or the ABI has none).
    fn image_parameter(
        &mut self,
        spv: &mut Spv,
        _root: Option<Word>,
        _site: usize,
        _word: usize,
        value: u32,
    ) -> Result<Word, AbiError> {
        Ok(spv.u32c(value))
    }

    /// Word `word + index * stride` of the site's record, `index` (u32) a run-time
    /// value less than `values.len()`; `values[i]` is the CPU value at `index == i`.
    /// The default selects among [`HostAbi::image_parameter`] words.
    #[allow(clippy::too_many_arguments)]
    fn image_parameter_indexed(
        &mut self,
        spv: &mut Spv,
        root: Option<Word>,
        site: usize,
        word: usize,
        index: Word,
        stride: usize,
        values: &[u32],
    ) -> Result<Word, AbiError> {
        let mut v = self.image_parameter(spv, root, site, word, values[0])?;
        for (i, &value) in values.iter().enumerate().skip(1) {
            let w = self.image_parameter(spv, root, site, word + i * stride, value)?;
            let at = spv.u32c(i as u32);
            let is = spv.cmp(rspirv::spirv::Op::IEqual, index, at)?;
            v = spv.select(spv.t.u32, is, w, v)?;
        }
        Ok(v)
    }

    /// A value every [`HostAbi::image_parameter`] load may start from (for
    /// graphics, the device address of the parameter records), emitted once at the
    /// program's start instead of at each word. It must be straight-line code with no
    /// effect. `None` (the default): nothing to share.
    fn image_parameter_root(&mut self, _spv: &mut Spv) -> Result<Option<Word>, AbiError> {
        Ok(None)
    }

    /// Count a non-fatal event of this invocation when `when` (bool) holds: the
    /// program goes on. `offset` is the instruction's dword. ABIs without a
    /// diagnostic channel ignore it (the default).
    fn diagnostic(
        &mut self,
        _spv: &mut Spv,
        _kind: Diagnostic,
        _offset: usize,
        _when: Word,
    ) -> Result<(), AbiError> {
        Ok(())
    }

    /// Inspect immutable program structure before any translation attempts.
    /// This emits no SPIR-V; derived decisions must be reset for each program.
    fn prepare_program(
        &mut self,
        _program: &opgpu_gcn::cfg::Program,
        _subroutines: &std::collections::BTreeMap<u64, opgpu_gcn::cfg::Program>,
    ) -> Result<(), AbiError> {
        Ok(())
    }

    /// Register the ordered admitted targets before translating a program.
    fn prepare_subroutines(&mut self, _addresses: &[u64]) -> Result<(), AbiError> {
        Ok(())
    }
    /// Use runtime subroutine targets instead of specializing candidate addresses.
    fn dynamic_subroutines(&self) -> bool {
        false
    }
    /// Address of an admitted subroutine; graphics supplies an ordered target table.
    fn subroutine_va(&mut self, spv: &mut Spv, va: u64) -> Result<Word, AbiError> {
        Ok(spv.u64c(va))
    }

    /// Broadcast a u32 from quad member `member` (0..3). The ABI must guarantee
    /// GCN quad order: (x,y), (x+1,y), (x,y+1), (x+1,y+1), including raster helper
    /// invocations. It must refuse a stage/launch without this guarantee. This
    /// is a quad operation, never a wave64 subgroup-size assumption. It may be
    /// called after a potential lane fault: it must not use a workgroup barrier.
    fn quad_broadcast(
        &mut self,
        _spv: &mut Spv,
        _value: Word,
        _member: u32,
    ) -> Result<Word, AbiError> {
        Err(AbiError::Unsupported("GCN quad topology unavailable"))
    }
    /// Whether every emitted invocation starts in EXEC. This is an explicit launch
    /// guarantee, not a default register value. It permits removing the old VGPR
    /// value of a predicated write until the first EXEC write. Sparse-wave ABIs
    /// keep the default false. No subgroup-size guarantee is implied.
    fn initially_active(&self) -> bool {
        false
    }

    /// Before anything else: declare the interface the ABI needs (buffers, builtins).
    ///
    /// It runs once per translation attempt, each with a new module (a loop whose header
    /// facts widen is translated again): an ABI must forget every id of an earlier
    /// attempt here and reuse none (review A2 of port 8d).
    fn begin(&mut self, spv: &mut Spv) -> Result<(), AbiError>;
    /// The value of `r` at wave start (u32). Called once per register the program reads
    /// before writing it, in a function that runs before the program.
    fn initial(&mut self, spv: &mut Spv, r: StateReg) -> Result<Word, AbiError>;
    /// This invocation's lane in its wave (u32). The contract is 0-63, each lane of a wave
    /// once; the recompiler masks the value with 63 where it shifts by it.
    fn lane(&mut self, spv: &mut Spv) -> Result<Word, AbiError>;
    /// Admit a runtime vector buffer descriptor before any resource access.
    /// Returns the effective live predicate. An executor with a restricted lane
    /// model may record a refusal and return false; it must withhold the draw's
    /// results. Real-wave ABIs keep the instruction's original live predicate.
    fn buffer_live(
        &mut self,
        _spv: &mut Spv,
        _descriptor: [Word; 4],
        live: Word,
    ) -> Result<Word, AbiError> {
        Ok(live)
    }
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
    /// A VINTRP result for this lane (u32 bits of the f32), and, when the ABI cannot give
    /// it in some case (the parameters outside the LDS allocation in the test ABI), a bool
    /// that holds in that case. The recompiler reports it as [`Fault::Interp`] through
    /// [`HostAbi::fault`] and stops the invocation (port 8d review round 4, M1): an ABI
    /// never reports a fault of the program by itself, so every fault marks the wave.
    fn interpolate(&mut self, spv: &mut Spv, i: &Interp) -> Result<(Word, Option<Word>), AbiError>;
    /// An `s_sendmsg` with the M0 and EXEC (lo, hi) it carries.
    fn message(
        &mut self,
        spv: &mut Spv,
        m: &Message,
        m0: Word,
        exec: [Word; 2],
    ) -> Result<(), AbiError>;
    /// An `s_barrier`: a barrier over the workgroup's waves (guide 4.3; with one wave per
    /// workgroup, as the interpreter models it, nothing). The recompiler emits it only
    /// where every invocation of the wave reaches it (port 8d review round 2, B2: the
    /// conditions of rule R-M7): not under per-lane control flow and after no instruction
    /// that may stop only some lanes; elsewhere `s_barrier` is a named error. An
    /// implementation that emits `OpControlBarrier` may rely on this. A stage without a
    /// barrier (vertex, pixel) returns [`AbiError::Unsupported`], a named error of the
    /// instruction.
    fn barrier(&mut self, spv: &mut Spv, offset: usize) -> Result<(), AbiError>;
    /// Report `fault` when `when` (bool) holds, and then mark the wave faulted (every fault
    /// of the program goes through here, review round 4, M1): every
    /// later [`HostAbi::wave_faulted`] in any invocation of the wave gives true once the
    /// mark is visible (port 8d review round 3, C2). The invocation stops right after (the
    /// recompiler returns from the program). `offset` is the instruction's dword
    /// offset within the guest program.
    fn fault(
        &mut self,
        spv: &mut Spv,
        fault: Fault,
        offset: usize,
        when: Word,
    ) -> Result<(), AbiError>;
    /// Report a fault with the offending value's raw bits (`u32`). The offset
    /// is in dwords, as in [`HostAbi::fault`]. ABIs without value diagnostics
    /// retain the same fault and stopping behavior.
    fn fault_value(
        &mut self,
        spv: &mut Spv,
        fault: Fault,
        offset: usize,
        when: Word,
        _value: Word,
    ) -> Result<(), AbiError> {
        self.fault(spv, fault, offset, when)
    }
    /// Whether an invocation of this wave has reported a fault ([`HostAbi::fault`]), as a
    /// `bool` (port 8d review round 3, C2). The recompiler reads it at the start of every
    /// loop iteration and after every inlined subroutine, and stops the invocation with
    /// [`Fault::Wave`] when it holds, so every invocation of a faulted wave ends in bounded
    /// time, as the interpreter stops the whole wave. The mark must become visible to the
    /// other invocations of the wave eventually (a device-scope atomic: ASSUMED from the
    /// Vulkan memory model, which makes atomic writes at a scope eventually visible there).
    fn wave_faulted(&mut self, spv: &mut Spv) -> Result<Word, AbiError>;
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
    /// Guest memory (port 8d): the device address (u64) of the 32-bit word at guest VA
    /// `va` (u64, 4-byte aligned), or 0 when no page maps it or the page lacks the
    /// permission `access` needs. The recompiler calls it only for an access that the
    /// instruction makes (in range of its resource, this lane in EXEC), turns the address
    /// into a `PhysicalStorageBuffer` pointer and makes the access, and reports
    /// [`Fault::Memory`] for 0. The page table and its walk are the ABI's;
    /// [`crate::mem::map_walk`] is the walk of the table the research note 8d describes,
    /// for an ABI that keeps that layout.
    fn mem_word(&mut self, spv: &mut Spv, va: Word, access: Access) -> Result<Word, AbiError> {
        let _ = (spv, va, access);
        Err(AbiError::Unsupported("guest memory"))
    }

    /// Whether the scalar load (`s_load_*`/`s_buffer_load_*`) at dword `offset` of the
    /// shader's main program cannot fault in this draw: the host computed the address
    /// every wave of the draw gives it from the draw's own inputs (user SGPRs, constants
    /// and words read by such loads, joined over every path) and read each word the load
    /// makes through the same MAP and permission as [`HostAbi::mem_word`], before the
    /// draw. Used only by the per-lane SCC branch rule (`scc_mask.rs`, research note
    /// `docs/research/s35-scc-smem.md`); an ABI that answers true keys the answer in its
    /// compilation key. The default proves nothing.
    fn scalar_load_mapped(&self, offset: usize) -> bool {
        let _ = offset;
        false
    }

    /// Require indivisible masked replacement for every vector buffer store,
    /// including full words. An ABI that publishes racing stores from a shared
    /// staging pool needs this to prevent competing byte writes from combining bits.
    fn atomic_buffer_stores(&self) -> bool {
        false
    }

    /// A vector access in this lane to the bytes `bytes` (u32, bits 0-3) of the word at
    /// guest VA `va` (u64), after both words of the access were translated and before it
    /// is made. Nothing for the graphics ABI; the runtime's compute ABI marks the stored
    /// bytes of its staged pages; the test ABI records the lanes that read and write each
    /// byte, to report the model boundaries R-M5 and R-M6 of port 8d.
    fn mem_witness(
        &mut self,
        spv: &mut Spv,
        va: Word,
        bytes: Word,
        write: bool,
    ) -> Result<(), AbiError> {
        let _ = (spv, va, bytes, write);
        Ok(())
    }

    /// A control and memory barrier over the invocations of one wave, emitted where every
    /// invocation of the wave reaches it (port 8d, rule R-M7: a scalar load before a store).
    /// Only a compute stage whose workgroup is exactly one wave of 64 invocations has one;
    /// the default (and a vertex or pixel stage) refuses.
    fn wave_barrier(&mut self, spv: &mut Spv) -> Result<(), AbiError> {
        let _ = spv;
        Err(AbiError::Unsupported(
            "no barrier over the wave in this stage (a scalar load before a vector store, port \
             8d rule R-M7)",
        ))
    }
}
