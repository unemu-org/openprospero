// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The test host ABI: a compute dispatch of one 64-invocation workgroup is one wave.
//!
//! * Binding 0 (`IN`, read-only): per lane, [`REC`] words of initial state ([`slot`]);
//!   word [`LDS_BYTES`] of each record holds the LDS size.
//! * Binding 1 (`LDS`, read-only): the wave's LDS, as words.
//! * Binding 2 (`OUT`): per lane, [`OUT_REC`] words: the final state in the same layout,
//!   the fault mask at [`FAULTS`], then the exports ([`EXPORTS`], 8 words each) and the
//!   messages ([`MESSAGES`], 4 words each), in the order the invocation ran them. Only
//!   exports in which the lane is in EXEC are recorded: what a lane outside EXEC exports
//!   has no effect, and under per-lane control flow (port 8c) a lane may skip it.
//!
//! * Binding 3 (`MEM`, port 8d), when the program touches guest memory: the page table, the
//!   pages and the owner map of [`super::memory`], reached through device addresses. Words
//!   0-1 hold the device address of level 1 of the page table, 2-3 that of the first page,
//!   4 the word index of the owner map: per byte of the pages, the lane (plus one) that
//!   last wrote it, so that two lanes writing one byte are reported as the model boundary
//!   R-M5 ([`FAULT_BOUNDARY`]), not compared.
//!
//! `v_interp_*` reads its parameters from the LDS image exactly as `gcn::interp` does
//! (guide 10.3.2; layout ASSUMED there, `Q-interp-layout`): the production ABI (port 9)
//! takes them from the rasterizer instead.

use opgpu_gcn::interp::Wave;
use opgpu_gcn_spirv::abi::{
    AbiError, ExportSite, ExportTarget, Fault, Half, Interp, InterpOp, Message, Spread, State,
    StateReg,
};
use opgpu_gcn_spirv::float::mad;
use opgpu_gcn_spirv::rspirv::dr::Operand;
use opgpu_gcn_spirv::rspirv::spirv::{
    BuiltIn, Decoration, ExecutionMode, ExecutionModel, Op, StorageClass, Word,
};
use opgpu_gcn_spirv::{HostAbi, Spv};

/// Words of per-lane state.
pub const REC: u32 = 368;
/// Where the LDS size (bytes) sits in each input record.
pub const LDS_BYTES: u32 = 111;
/// Where the fault mask sits in each output record.
pub const FAULTS: u32 = REC;
/// First export word of each output record.
pub const EXPORTS: u32 = REC + 2;
/// The wave's fault mark (port 8d review round 3, C2): word `REC + 1` of lane 0's output
/// record (unused otherwise), set by an atomic OR at every fault, read at every loop
/// iteration and subroutine return ([`HostAbi::wave_faulted`]).
pub const WAVE_FAULT: u32 = REC + 1;
/// Exports the ABI can record.
pub const MAX_EXPORTS: usize = 8;
/// First message word.
pub const MESSAGES: u32 = EXPORTS + 8 * MAX_EXPORTS as u32;
/// Messages the ABI can record.
pub const MAX_MESSAGES: usize = 4;
/// Words of per-lane output.
pub const OUT_REC: u32 = MESSAGES + 4 * MAX_MESSAGES as u32;
/// Fault bit: a `v_interp_*` parameter outside the LDS allocation (`gcn::interp`'s
/// "parameter outside the LDS allocation").
pub const FAULT_INTERP_LDS: u32 = 1 << 8; // Fault::Interp.bit()
/// Fault bit: more exports or messages than the record holds.
pub const FAULT_RECORDS: u32 = 1 << 9;
/// Not a fault: two lanes wrote the same byte (port 8d, model boundary R-M5); the run is
/// reported as such, not compared.
pub const FAULT_BOUNDARY: u32 = 1 << 10;
/// The code VA every program runs at (as `gcn`'s interp_cases test).
pub const CODE_VA: u64 = 0x1000_0000;

/// Where `r` sits in a state record.
pub fn slot(r: StateReg) -> u32 {
    match r {
        StateReg::Sgpr(n) => u32::from(n),
        StateReg::Exec(Half::Lo) => 104,
        StateReg::Exec(Half::Hi) => 105,
        StateReg::Vcc(Half::Lo) => 106,
        StateReg::Vcc(Half::Hi) => 107,
        StateReg::Scc => 108,
        StateReg::M0 => 109,
        StateReg::Mode => 110,
        StateReg::Vgpr(n) => 112 + u32::from(n),
    }
}

/// Every piece of state the ABI dumps.
pub fn all_regs() -> Vec<StateReg> {
    let mut v: Vec<StateReg> = (0..104).map(StateReg::Sgpr).collect();
    v.extend([
        StateReg::Exec(Half::Lo),
        StateReg::Exec(Half::Hi),
        StateReg::Vcc(Half::Lo),
        StateReg::Vcc(Half::Hi),
        StateReg::Scc,
        StateReg::M0,
        StateReg::Mode,
    ]);
    v.extend((0..=255).map(StateReg::Vgpr));
    v
}

/// The `EXP` target as the hardware encodes it.
pub fn target_code(t: ExportTarget) -> u32 {
    match t {
        ExportTarget::Mrt(n) => u32::from(n),
        ExportTarget::MrtZ => 8,
        ExportTarget::Null => 9,
        ExportTarget::Pos(n) => 12 + u32::from(n),
        ExportTarget::Param(n) => 32 + u32::from(n),
    }
}

pub struct StateAbi {
    /// Exercise contiguous read proofs in scalar range differential tests.
    pub block_reads: bool,
    pub fetch_tables: bool,
    pub images: Option<opgpu_gcn_spirv::image::Bindings>,
    /// Opt-in test launch premise: subgroup quads coincide with consecutive local
    /// invocation quads. The ignored image differential checks this premise too.
    pub image_quads: bool,
    pub image_min_lod: bool,
    /// The wave's SGPR allocation ([`HostAbi::sgpr_allocation`]).
    pub sgprs: u32,
    /// The wave's VGPR allocation ([`HostAbi::vgpr_allocation`]).
    pub vgprs: u32,
    /// MODE at wave start ([`HostAbi::initial_mode`]).
    pub mode: u32,
    /// The registers whose dumped words are spread over the lanes (filled by `end`).
    pub spread: Vec<(StateReg, Spread)>,
    /// Limit dumps for CPU arithmetic matrices; None preserves the full ABI.
    pub output_regs: Option<Vec<StateReg>>,
    /// VGPRs from this one up hold no defined value at wave start, as the pixel inputs a
    /// launch leaves out ([`HostAbi::initial`] refuses them as undefined).
    pub undefined_from: Option<u8>,
    input: Word,
    lds: Word,
    output: Word,
    ptr_u32: Word,
    index_var: Word,
    exports: Word,
    messages: Word,
    /// The `MEM` buffer (binding 3), declared on first use.
    mem: Word,
    /// The block type of the buffers (a runtime array of `u32`).
    block: Word,
    /// Whether the stage has a barrier over the wave ([`HostAbi::wave_barrier`]): this
    /// ABI's compute workgroup is one wave; false stands for a vertex or pixel stage.
    pub wave_barrier: bool,
    /// Scalar loads (main-program dword offsets) the test declares draw-validated
    /// ([`HostAbi::scalar_load_mapped`]).
    pub scalar_loads: std::collections::BTreeSet<usize>,
}

impl Default for StateAbi {
    fn default() -> Self {
        StateAbi {
            block_reads: false,
            fetch_tables: true,
            images: None,
            image_quads: false,
            image_min_lod: false,
            sgprs: 104,
            vgprs: 256,
            mode: 0,
            spread: Vec::new(),
            output_regs: None,
            undefined_from: None,
            input: 0,
            lds: 0,
            output: 0,
            ptr_u32: 0,
            index_var: 0,
            exports: 0,
            messages: 0,
            mem: 0,
            block: 0,
            wave_barrier: true,
            scalar_loads: Default::default(),
        }
    }
}

impl StateAbi {
    /// The test ABI for a wave with `sgprs` SGPRs allocated.
    pub fn with_sgprs(sgprs: u32) -> Self {
        StateAbi {
            sgprs,
            ..StateAbi::default()
        }
    }

    /// The test ABI for the launch of wave `w`: its allocations and MODE.
    pub fn for_wave(w: &Wave) -> Self {
        StateAbi {
            sgprs: w.sgprs as u32,
            vgprs: w.vgprs as u32,
            mode: w.mode,
            ..StateAbi::default()
        }
    }
}

type R<T> = Result<T, AbiError>;

impl StateAbi {
    fn buffer(spv: &mut Spv, block: Word, binding: u32, readonly: bool) -> Word {
        let var = spv.global(block, StorageClass::StorageBuffer);
        spv.b
            .decorate(var, Decoration::DescriptorSet, [Operand::LiteralBit32(0)]);
        spv.b
            .decorate(var, Decoration::Binding, [Operand::LiteralBit32(binding)]);
        if readonly {
            spv.b.decorate(var, Decoration::NonWritable, []);
        }
        var
    }

    fn element(&self, spv: &mut Spv, buf: Word, idx: Word) -> R<Word> {
        let zero = spv.u32c(0);
        Ok(spv.chain(self.ptr_u32, buf, &[zero, idx])?)
    }

    /// Index of word `word` of this lane's record of `rec` words.
    fn at(&mut self, spv: &mut Spv, rec: u32, word: u32) -> R<Word> {
        let u32 = spv.t.u32;
        let lane = self.lane(spv)?;
        let r = spv.u32c(rec);
        let base = spv.op2(Op::IMul, u32, lane, r)?;
        let w = spv.u32c(word);
        Ok(spv.add(u32, base, w)?)
    }

    /// Store `v` at word `base + k` of this lane's output record, `k` a u32 word.
    fn put_at(&mut self, spv: &mut Spv, base: u32, k: Word, v: Word) -> R<()> {
        let u32 = spv.t.u32;
        let idx = self.at(spv, OUT_REC, base)?;
        let idx = spv.add(u32, idx, k)?;
        let p = self.element(spv, self.output, idx)?;
        Ok(spv.store(p, v)?)
    }

    /// The next record of a runtime counter `var` of at most `max`, or a fault.
    fn record(
        &mut self,
        spv: &mut Spv,
        var: Word,
        max: usize,
        f: impl FnOnce(&mut Self, &mut Spv, Word) -> R<()>,
    ) -> R<()> {
        let u32 = spv.t.u32;
        let n = spv.load(u32, var)?;
        let m = spv.u32c(max as u32);
        let room = spv.cmp(Op::ULessThan, n, m)?;
        let bt = spv.t.bool;
        let full = spv.op1(Op::LogicalNot, bt, room)?;
        self.fault_bit(spv, FAULT_RECORDS, full)?;
        let one = spv.u32c(1);
        let n1 = spv.add(u32, n, one)?;
        let n1 = spv.select(u32, room, n1, n)?;
        spv.store(var, n1)?;
        let (then, merge) = (spv.b.id(), spv.b.id());
        spv.b.selection_merge(
            merge,
            opgpu_gcn_spirv::rspirv::spirv::SelectionControl::NONE,
        )?;
        spv.b.branch_conditional(room, then, merge, [])?;
        spv.b.begin_block(Some(then))?;
        f(self, spv, n)?;
        spv.b.branch(merge)?;
        spv.b.begin_block(Some(merge))?;
        Ok(())
    }

    fn fault_bit(&mut self, spv: &mut Spv, bit: u32, when: Word) -> R<()> {
        let u32 = spv.t.u32;
        let idx = self.at(spv, OUT_REC, FAULTS)?;
        let p = self.element(spv, self.output, idx)?;
        let cur = spv.load(u32, p)?;
        let (b, z) = (spv.u32c(bit), spv.u32c(0));
        let add = spv.select(u32, when, b, z)?;
        let nv = spv.or(u32, cur, add)?;
        Ok(spv.store(p, nv)?)
    }

    fn put(&mut self, spv: &mut Spv, word: u32, v: Word) -> R<()> {
        let idx = self.at(spv, OUT_REC, word)?;
        let p = self.element(spv, self.output, idx)?;
        Ok(spv.store(p, v)?)
    }

    fn get_in(&mut self, spv: &mut Spv, word: u32) -> R<Word> {
        let idx = self.at(spv, REC, word)?;
        let p = self.element(spv, self.input, idx)?;
        let u32 = spv.t.u32;
        Ok(spv.load(u32, p)?)
    }

    /// The f32 at LDS byte address `a` (u32), unaligned allowed; out-of-range words read
    /// as zero (the caller faults first).
    fn lds_f32(&mut self, spv: &mut Spv, a: Word, words: Word) -> R<Word> {
        let u32 = spv.t.u32;
        let two = spv.u32c(2);
        let w0i = spv.shr(u32, a, two)?;
        let one = spv.u32c(1);
        let w1i = spv.add(u32, w0i, one)?;
        let mut ws = Vec::new();
        for i in [w0i, w1i] {
            let ok = spv.cmp(Op::ULessThan, i, words)?;
            let z = spv.u32c(0);
            let safe = spv.select(u32, ok, i, z)?;
            let p = self.element(spv, self.lds, safe)?;
            let v = spv.load(u32, p)?;
            ws.push(spv.select(u32, ok, v, z)?);
        }
        let three = spv.u32c(3);
        let sub = spv.and(u32, a, three)?;
        let eight = spv.u32c(8);
        let sh = spv.op2(Op::IMul, u32, sub, eight)?;
        let lo = spv.shr(u32, ws[0], sh)?;
        let k32 = spv.u32c(32);
        let rsh = spv.sub(u32, k32, sh)?;
        let zero = spv.u32c(0);
        let aligned = spv.cmp(Op::IEqual, sub, zero)?;
        let rsh_safe = spv.select(u32, aligned, zero, rsh)?;
        let hi = spv.shl(u32, ws[1], rsh_safe)?;
        let hi = spv.select(u32, aligned, zero, hi)?;
        let v = spv.or(u32, lo, hi)?;
        let f32 = spv.t.f32;
        Ok(spv.op1(Op::Bitcast, f32, v)?)
    }
}

impl StateAbi {
    /// The `MEM` buffer, declared on first use (after `begin`'s types exist).
    fn mem_buffer(&mut self, spv: &mut Spv) -> Word {
        if self.mem == 0 {
            self.mem = Self::buffer(spv, self.block, 3, false);
        }
        self.mem
    }

    fn mem_get(&mut self, spv: &mut Spv, word: u32) -> R<Word> {
        let m = self.mem_buffer(spv);
        let k = spv.u32c(word);
        let p = self.element(spv, m, k)?;
        let u32 = spv.t.u32;
        Ok(spv.load(u32, p)?)
    }
}

impl HostAbi for StateAbi {
    fn shader_resource_min_lod(&self) -> bool {
        self.image_min_lod
    }
    fn buffer_fetch_tables(&self) -> bool {
        self.fetch_tables
    }
    fn buffer_block(&mut self, s: &mut Spv, va: Word, bytes: u32, _: u8) -> R<Option<Word>> {
        if !self.block_reads {
            return Ok(None);
        }
        // Test MAP entries grant whole 16 KiB pages. Cross-page spans decline
        // even if both pages happen to be mapped: adjacency is not guaranteed.
        let address = self.mem_word(s, va, opgpu_gcn_spirv::abi::Access::Read)?;
        let wide = s.u64();
        let low = s.u64c(super::PAGE - 1);
        let offset = s.and(wide, va, low)?;
        let last = s.u64c(super::PAGE - u64::from(bytes));
        let within = s.cmp(Op::ULessThanEqual, offset, last)?;
        let zero = s.u64c(0);
        Ok(Some(s.select(wide, within, address, zero)?))
    }
    fn images(&mut self, _: usize) -> Result<opgpu_gcn_spirv::image::Bindings, AbiError> {
        self.images.clone().ok_or(AbiError::Unsupported(
            "image descriptor catalogue (port 8e)",
        ))
    }
    fn quad_broadcast(&mut self, s: &mut Spv, value: Word, member: u32) -> Result<Word, AbiError> {
        if !self.image_quads {
            return Err(AbiError::Unsupported("GCN quad topology unavailable"));
        }
        s.need(opgpu_gcn_spirv::rspirv::spirv::Capability::GroupNonUniformQuad);
        let scope = s.u32c(opgpu_gcn_spirv::rspirv::spirv::Scope::Subgroup as u32);
        let member = s.u32c(member);
        Ok(s.b.group_non_uniform_quad_broadcast(s.t.u32, None, scope, value, member)?)
    }
    fn scalar_load_mapped(&self, offset: usize) -> bool {
        self.scalar_loads.contains(&offset)
    }
    fn mem_word(
        &mut self,
        spv: &mut Spv,
        va: Word,
        access: opgpu_gcn_spirv::abi::Access,
    ) -> R<Word> {
        let (lo, hi) = (self.mem_get(spv, 0)?, self.mem_get(spv, 1)?);
        let root = spv.pack(lo, hi)?;
        let write = access == opgpu_gcn_spirv::abi::Access::Write;
        Ok(opgpu_gcn_spirv::mem::map_walk(spv, root, va, write)?)
    }

    fn mem_witness(&mut self, spv: &mut Spv, va: Word, bytes: Word, write: bool) -> R<()> {
        // The owner map: three words per byte of the pages: the lane (plus one) that wrote
        // it, and the mask of lanes (two words) that read it with a vector load. A write by
        // another lane than an earlier writer (R-M5) or reader (R-M6), or a read of a byte
        // another lane wrote, is a model boundary. Both sides of each pair check, so the
        // order in which the host runs the invocations does not matter.
        let (lo, hi) = (self.mem_get(spv, 0)?, self.mem_get(spv, 1)?);
        let root = spv.pack(lo, hi)?;
        let addr = opgpu_gcn_spirv::mem::map_walk(spv, root, va, write)?;
        let (u32, u64, bt) = (spv.t.u32, spv.u64(), spv.t.bool);
        let (blo, bhi) = (self.mem_get(spv, 2)?, self.mem_get(spv, 3)?);
        let heap = spv.pack(blo, bhi)?;
        let owner = self.mem_get(spv, 4)?;
        let z64 = spv.u64c(0);
        let mapped = spv.cmp(Op::INotEqual, addr, z64)?;
        let off = spv.sub(u64, addr, heap)?;
        let off = spv.select(u64, mapped, off, z64)?;
        let off = spv.op1(Op::UConvert, u32, off)?;
        let lane = self.lane(spv)?;
        let one = spv.u32c(1);
        let me = spv.add(u32, lane, one)?;
        let k31 = spv.u32c(31);
        let sh = spv.and(u32, lane, k31)?;
        let my_bit = spv.shl(u32, one, sh)?;
        let k32 = spv.u32c(32);
        let high = spv.cmp(Op::UGreaterThanEqual, lane, k32)?;
        let m = self.mem_buffer(spv);
        // Device scope, acquire-release on buffer memory (review 8d round 2, B4): every
        // access here is a read-modify-write, so an RMW reads the last value before it in
        // the location's modification order and, acquire-release, orders the access after
        // it; relaxed, the store-buffering pattern (each side writes its word, then reads
        // the other's) could miss the clash on both sides.
        let sem = (opgpu_gcn_spirv::rspirv::spirv::MemorySemantics::ACQUIRE_RELEASE
            | opgpu_gcn_spirv::rspirv::spirv::MemorySemantics::UNIFORM_MEMORY)
            .bits();
        let (scope, sem, z) = (spv.u32c(1), spv.u32c(sem), spv.u32c(0));
        let no = spv.boolc(false);
        let mut clash = no;
        for k in 0..4u32 {
            let bit = spv.u32c(1 << k);
            let b = spv.and(u32, bytes, bit)?;
            let set = spv.nz(b)?;
            let go = spv.op2(Op::LogicalAnd, bt, set, mapped)?;
            let kk = spv.u32c(k);
            let byte = spv.add(u32, off, kk)?;
            let k3 = spv.u32c(3);
            let idx = spv.op2(Op::IMul, u32, byte, k3)?;
            let idx = spv.add(u32, owner, idx)?;
            let pw = self.element(spv, m, idx)?;
            let i1 = spv.add(u32, idx, one)?;
            let p_lo = self.element(spv, m, i1)?;
            let two = spv.u32c(2);
            let i2 = spv.add(u32, idx, two)?;
            let p_hi = self.element(spv, m, i2)?;
            let c = if write {
                spv.guarded(bt, go, no, |s| {
                    let old = s.b.atomic_exchange(u32, None, pw, scope, sem, me)?;
                    let other = s.cmp(Op::INotEqual, old, z)?;
                    let not_me = s.cmp(Op::INotEqual, old, me)?;
                    let w = s.op2(Op::LogicalAnd, bt, other, not_me)?;
                    let rl = s.b.atomic_or(u32, None, p_lo, scope, sem, z)?;
                    let rh = s.b.atomic_or(u32, None, p_hi, scope, sem, z)?;
                    // Readers other than this lane.
                    let not_bit = s.not(u32, my_bit)?;
                    let all = s.u32c(u32::MAX);
                    let mine_lo = s.select(u32, high, all, not_bit)?;
                    let mine_hi = s.select(u32, high, not_bit, all)?;
                    let ol = s.and(u32, rl, mine_lo)?;
                    let oh = s.and(u32, rh, mine_hi)?;
                    let o = s.or(u32, ol, oh)?;
                    let r = s.nz(o)?;
                    s.op2(Op::LogicalOr, bt, w, r)
                })?
            } else {
                spv.guarded(bt, go, no, |s| {
                    let lo_bit = s.select(u32, high, z, my_bit)?;
                    let hi_bit = s.select(u32, high, my_bit, z)?;
                    s.b.atomic_or(u32, None, p_lo, scope, sem, lo_bit)?;
                    s.b.atomic_or(u32, None, p_hi, scope, sem, hi_bit)?;
                    let wr = s.b.atomic_or(u32, None, pw, scope, sem, z)?;
                    let other = s.cmp(Op::INotEqual, wr, z)?;
                    let not_me = s.cmp(Op::INotEqual, wr, me)?;
                    s.op2(Op::LogicalAnd, bt, other, not_me)
                })?
            };
            clash = spv.op2(Op::LogicalOr, bt, clash, c)?;
        }
        self.fault_bit(spv, FAULT_BOUNDARY, clash)
    }

    fn wave_barrier(&mut self, spv: &mut Spv) -> R<()> {
        if !self.wave_barrier {
            return Err(AbiError::Unsupported(
                "no barrier over the wave in this stage (a scalar load before a vector \
                 store, port 8d rule R-M7)",
            ));
        }
        // The workgroup is the wave: a control barrier with acquire-release on buffer
        // memory, at workgroup scope.
        let wg = spv.u32c(opgpu_gcn_spirv::rspirv::spirv::Scope::Workgroup as u32);
        let sem = spv.u32c(
            (opgpu_gcn_spirv::rspirv::spirv::MemorySemantics::ACQUIRE_RELEASE
                | opgpu_gcn_spirv::rspirv::spirv::MemorySemantics::UNIFORM_MEMORY)
                .bits(),
        );
        Ok(spv.b.control_barrier(wg, wg, sem)?)
    }

    fn begin(&mut self, spv: &mut Spv) -> R<()> {
        // Each attempt is a new module: no id of an earlier one survives (review A2).
        self.mem = 0;
        let u32 = spv.t.u32;
        let arr = spv.b.type_runtime_array(u32);
        spv.b
            .decorate(arr, Decoration::ArrayStride, [Operand::LiteralBit32(4)]);
        let st = spv.b.type_struct([arr]);
        spv.b.decorate(st, Decoration::Block, []);
        spv.b
            .member_decorate(st, 0, Decoration::Offset, [Operand::LiteralBit32(0)]);
        self.block = st;
        self.input = Self::buffer(spv, st, 0, true);
        self.lds = Self::buffer(spv, st, 1, true);
        self.output = Self::buffer(spv, st, 2, false);
        self.ptr_u32 = spv.b.type_pointer(None, StorageClass::StorageBuffer, u32);
        self.index_var = spv.global(u32, StorageClass::Input);
        let zero = spv.u32c(0);
        self.exports = spv.global_init(u32, StorageClass::Private, zero);
        self.messages = spv.global_init(u32, StorageClass::Private, zero);
        spv.b.decorate(
            self.index_var,
            Decoration::BuiltIn,
            [Operand::BuiltIn(BuiltIn::LocalInvocationIndex)],
        );
        Ok(())
    }

    fn initial(&mut self, spv: &mut Spv, r: StateReg) -> R<Word> {
        if let (Some(k), StateReg::Vgpr(n)) = (self.undefined_from, r) {
            if n >= k {
                return Err(opgpu_gcn_spirv::AbiError::Undefined(r));
            }
        }
        self.get_in(spv, slot(r))
    }

    fn lane(&mut self, spv: &mut Spv) -> R<Word> {
        let u32 = spv.t.u32;
        Ok(spv.load(u32, self.index_var)?)
    }

    fn sgpr_allocation(&mut self) -> R<u32> {
        Ok(self.sgprs)
    }

    fn vgpr_allocation(&mut self) -> R<u32> {
        Ok(self.vgprs)
    }

    fn initial_mode(&mut self) -> R<u32> {
        Ok(self.mode)
    }

    fn code_va(&mut self, spv: &mut Spv) -> R<Word> {
        Ok(spv.u64c(CODE_VA))
    }

    fn export(&mut self, spv: &mut Spv, e: &ExportSite, data: [Word; 4], live: Word) -> R<()> {
        let flags = u32::from(e.compr) | u32::from(e.done) << 1 | u32::from(e.vm) << 2;
        let words = [target_code(e.target), u32::from(e.en), flags, 1];
        let var = self.exports;
        let (then, merge) = (spv.b.id(), spv.b.id());
        spv.b.selection_merge(
            merge,
            opgpu_gcn_spirv::rspirv::spirv::SelectionControl::NONE,
        )?;
        spv.b.branch_conditional(live, then, merge, [])?;
        spv.b.begin_block(Some(then))?;
        self.record(spv, var, MAX_EXPORTS, |abi, spv, n| {
            let u32 = spv.t.u32;
            let k8 = spv.u32c(8);
            let base = spv.op2(Op::IMul, u32, n, k8)?;
            for (k, w) in words.iter().enumerate() {
                let c = spv.u32c(*w);
                let kk = spv.u32c(k as u32);
                let at = spv.add(u32, base, kk)?;
                abi.put_at(spv, EXPORTS, at, c)?;
            }
            for (k, d) in data.iter().enumerate() {
                let kk = spv.u32c(4 + k as u32);
                let at = spv.add(u32, base, kk)?;
                abi.put_at(spv, EXPORTS, at, *d)?;
            }
            Ok(())
        })?;
        spv.b.branch(merge)?;
        spv.b.begin_block(Some(merge))?;
        Ok(())
    }

    fn interpolate(&mut self, spv: &mut Spv, i: &Interp) -> R<(Word, Option<Word>)> {
        let u32 = spv.t.u32;
        let m0 = i.m0;
        let ffff = spv.u32c(0xffff);
        let base = spv.and(u32, m0, ffff)?;
        let k16 = spv.u32c(16);
        let np = spv.shr(u32, m0, k16)?;
        let m7fff = spv.u32c(0x7fff);
        let np = spv.and(u32, np, m7fff)?;
        let one = spv.u32c(1);
        let cnt = spv.op1(Op::BitCount, u32, np)?;
        let prims = spv.add(u32, cnt, one)?;
        let lane = self.lane(spv)?;
        let two = spv.u32c(2);
        let quad = spv.shr(u32, lane, two)?;
        let qbit = spv.shl(u32, one, quad)?;
        let qm = spv.sub(u32, qbit, one)?;
        let before = spv.and(u32, np, qm)?;
        let prim = spv.op1(Op::BitCount, u32, before)?;
        let attr = spv.u32c(u32::from(i.attr));
        let ap = spv.op2(Op::IMul, u32, attr, prims)?;
        let idx = spv.add(u32, ap, prim)?;
        let k48 = spv.u32c(48);
        let off = spv.op2(Op::IMul, u32, idx, k48)?;
        let rec = spv.add(u32, base, off)?;
        let ch = spv.u32c(4 * u32::from(i.chan));
        let rec = spv.add(u32, rec, ch)?;
        // All three parameters must lie in the allocation (rec + 32 + 4 <= size).
        let size = self.get_in(spv, LDS_BYTES)?;
        let k36 = spv.u32c(36);
        let end = spv.add(u32, rec, k36)?;
        let inside = spv.cmp(Op::ULessThanEqual, end, size)?;
        let bt = spv.t.bool;
        let outside = spv.op1(Op::LogicalNot, bt, inside)?;
        // Reported by the recompiler (Fault::Interp), which stops the invocation and marks
        // the wave (review 8d round 4, M1).
        let _ = bt;
        let three = spv.u32c(3);
        let words = spv.add(u32, size, three)?;
        let words = spv.shr(u32, words, two)?;
        let mut ps = Vec::new();
        for k in 0..3u32 {
            let kk = spv.u32c(16 * k);
            let a = spv.add(u32, rec, kk)?;
            ps.push(self.lds_f32(spv, a, words)?);
        }
        let mut bits = Vec::new();
        for p in ps {
            bits.push(spv.op1(Op::Bitcast, u32, p)?);
        }
        let (p0, p10, p20) = (bits[0], bits[1], bits[2]);
        // As `gcn::interp`: a v_mad_f32 under the program's MODE (the recompiler's own
        // float lowering, so the host's denormal flushing does not leak in).
        let v = match i.op {
            InterpOp::P1 => mad(spv, i.float, p10, i.s, p0)?,
            InterpOp::P2 => mad(spv, i.float, p20, i.s, i.d)?,
            InterpOp::Mov(0) => p10,
            InterpOp::Mov(1) => p20,
            InterpOp::Mov(_) => p0,
        };
        Ok((v, Some(outside)))
    }

    fn message(&mut self, spv: &mut Spv, m: &Message, m0: Word, exec: [Word; 2]) -> R<()> {
        let var = self.messages;
        let simm = u32::from(m.simm16) | 0x8000_0000;
        self.record(spv, var, MAX_MESSAGES, |abi, spv, n| {
            let u32 = spv.t.u32;
            let k4 = spv.u32c(4);
            let base = spv.op2(Op::IMul, u32, n, k4)?;
            let s = spv.u32c(simm);
            for (k, v) in [s, m0, exec[0], exec[1]].into_iter().enumerate() {
                let kk = spv.u32c(k as u32);
                let at = spv.add(u32, base, kk)?;
                abi.put_at(spv, MESSAGES, at, v)?;
            }
            Ok(())
        })
    }

    fn barrier(&mut self, _spv: &mut Spv, _offset: usize) -> R<()> {
        // A stage without a barrier over the wave has no `s_barrier` either.
        if !self.wave_barrier {
            return Err(AbiError::Unsupported(
                "s_barrier in a stage without a barrier (vertex, pixel)",
            ));
        }
        // The workgroup is one wave: `s_barrier` has no effect (as in `gcn::interp`).
        Ok(())
    }

    fn fault(&mut self, spv: &mut Spv, f: Fault, _offset: usize, when: Word) -> R<()> {
        let u32 = spv.t.u32;
        let idx = self.at(spv, OUT_REC, FAULTS)?;
        let p = self.element(spv, self.output, idx)?;
        let cur = spv.load(u32, p)?;
        let (bit, z) = (spv.u32c(f.bit()), spv.u32c(0));
        let add = spv.select(u32, when, bit, z)?;
        let nv = spv.or(u32, cur, add)?;
        spv.store(p, nv)?;
        if f == Fault::Wave {
            // A stop because the mark is already set.
            return Ok(());
        }
        // The wave's mark (review 8d round 3, C2): an atomic OR into WAVE_FAULT, only when
        // the fault happens (review round 4, m1).
        let _ = z;
        let one = spv.u32c(1);
        let k = spv.u32c(WAVE_FAULT);
        let pw = self.element(spv, self.output, k)?;
        let scope = spv.u32c(opgpu_gcn_spirv::rspirv::spirv::Scope::Device as u32);
        let sem = spv.u32c(0);
        spv.when(when, |s| {
            s.b.atomic_or(u32, None, pw, scope, sem, one)?;
            Ok(())
        })?;
        Ok(())
    }

    fn wave_faulted(&mut self, spv: &mut Spv) -> R<Word> {
        let u32 = spv.t.u32;
        let k = spv.u32c(WAVE_FAULT);
        let pw = self.element(spv, self.output, k)?;
        let scope = spv.u32c(opgpu_gcn_spirv::rspirv::spirv::Scope::Device as u32);
        let sem = spv.u32c(0);
        let v = spv.b.atomic_load(u32, None, pw, scope, sem)?;
        let z = spv.u32c(0);
        Ok(spv.cmp(Op::INotEqual, v, z)?)
    }

    fn end(&mut self, state: &mut dyn State) -> R<()> {
        // A register the program did not write is copied from the input record, not
        // loaded from its variable: loading every register would make the module read
        // all 368 at wave start and keep them live through the program, and Apple's Metal
        // compiler then fails ("internal compiler error") on some programs (MEASURED).
        self.spread.clear();
        for r in self.output_regs.clone().unwrap_or_else(all_regs) {
            let sp = state.spread(r);
            if sp != Spread::Wave {
                self.spread.push((r, sp));
            }
            let v = if state.written(r) {
                state.load(r)?
            } else {
                self.get_in(state.spv(), slot(r))?
            };
            self.put(state.spv(), slot(r), v)?;
        }
        Ok(())
    }

    fn entry(&mut self, spv: &mut Spv, main: Word) -> R<()> {
        spv.b
            .entry_point(ExecutionModel::GLCompute, main, "main", [self.index_var]);
        spv.b
            .execution_mode(main, ExecutionMode::LocalSize, [64, 1, 1]);
        Ok(())
    }
}
