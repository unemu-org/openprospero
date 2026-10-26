// SPDX-License-Identifier: BSD-2-Clause
//! Graphics ABI for the initial, lane-invariant direct-draw slice.
use opgpu_drawstate::{
    launch::{Launch, VgprInput},
    state::{Shader, Stage},
};
use opgpu_gcn_spirv::{
    abi::*,
    rspirv::{dr::Operand, spirv::*},
    AbiError, HostAbi, Spv,
};
type R<T> = Result<T, AbiError>;

// Executor refusal bits, separate from the recompiler's program-fault bits.
pub(crate) const LANE_DESCRIPTOR: u32 = 1 << 30;
pub(crate) const NONFINITE_POSITION: u32 = 1 << 31;
pub(crate) const REFUSALS: u32 = LANE_DESCRIPTOR | NONFINITE_POSITION;

pub struct GraphicsAbi {
    pub shader: Shader,
    pub launch: Launch,
    pub col_format: u32,
    pub no_params: bool,
    push: Word,
    vertex: Word,
    output: Word,
    v4: Word,
    interface: Vec<Word>,
}
impl GraphicsAbi {
    pub fn new(shader: Shader, launch: Launch, col_format: u32, no_params: bool) -> Self {
        Self {
            shader,
            launch,
            col_format,
            no_params,
            push: 0,
            vertex: 0,
            output: 0,
            v4: 0,
            interface: vec![],
        }
    }
    fn word(&self, s: &mut Spv, offset: u32) -> R<Word> {
        let ptr = s.b.type_pointer(None, StorageClass::PushConstant, s.t.u32);
        let index = s.u32c(offset / 4);
        let p = s.b.access_chain(ptr, None, self.push, [index])?;
        Ok(s.load(s.t.u32, p)?)
    }
    fn address(&self, s: &mut Spv, offset: u32) -> R<Word> {
        let lo = self.word(s, offset)?;
        let hi = self.word(s, offset + 4)?;
        Ok(s.pack(lo, hi)?)
    }
    pub fn opaque_zero(&self, s: &mut Spv) -> R<Word> {
        self.word(s, 32)
    }
    fn fault_ptr(&self, s: &mut Spv) -> R<Word> {
        let addr = self.address(s, 8)?;
        let (p, _) = s.physical();
        Ok(s.op1(Op::ConvertUToPtr, p, addr)?)
    }
    fn record(&self, s: &mut Spv, bit: u32, when: Word) -> R<()> {
        let p = self.fault_ptr(s)?;
        let bit = s.u32c(bit);
        let z = s.u32c(0);
        let value = s.select(s.t.u32, when, bit, z)?;
        let scope = s.u32c(Scope::Device as u32);
        let sem = s.u32c(0);
        s.b.atomic_or(s.t.u32, None, p, scope, sem, value)?;
        Ok(())
    }
    fn finite(&self, s: &mut Spv, value: Word) -> R<Word> {
        // Integer classification avoids host floating-point NaN policy.
        let bits = s.op1(Op::Bitcast, s.t.u32, value)?;
        let exponent = s.u32c(0x7f800000);
        let bits = s.and(s.t.u32, bits, exponent)?;
        Ok(s.cmp(Op::INotEqual, bits, exponent)?)
    }
}
impl HostAbi for GraphicsAbi {
    fn initially_active(&self) -> bool {
        true
    }
    fn begin(&mut self, s: &mut Spv) -> R<()> {
        if !matches!(self.shader.stage, Stage::Vs | Stage::Ps) {
            return Err(AbiError::Unsupported("graphics stage"));
        }
        self.interface.clear();
        self.vertex = 0;
        let ty = s.b.type_struct([s.t.u32; 24]);
        s.b.decorate(ty, Decoration::Block, []);
        for i in 0..24 {
            s.b.member_decorate(ty, i, Decoration::Offset, [Operand::LiteralBit32(i * 4)]);
        }
        self.push = s.global(ty, StorageClass::PushConstant);
        self.v4 = s.b.type_vector(s.t.f32, 4);
        self.output = s.global(self.v4, StorageClass::Output);
        self.interface.push(self.output);
        if self.shader.stage == Stage::Vs {
            self.vertex = s.global(s.t.i32, StorageClass::Input);
            s.b.decorate(
                self.vertex,
                Decoration::BuiltIn,
                [Operand::BuiltIn(BuiltIn::VertexIndex)],
            );
            s.b.decorate(
                self.output,
                Decoration::BuiltIn,
                [Operand::BuiltIn(BuiltIn::Position)],
            );
            self.interface.push(self.vertex);
        } else {
            s.b.decorate(
                self.output,
                Decoration::Location,
                [Operand::LiteralBit32(0)],
            );
        }
        Ok(())
    }
    fn initial(&mut self, s: &mut Spv, r: StateReg) -> R<Word> {
        match r {
            StateReg::Exec(_) => Ok(s.u32c(u32::MAX)),
            StateReg::Sgpr(n) if n < self.launch.user_sgprs => {
                let addr = self.address(
                    s,
                    if self.shader.stage == Stage::Vs {
                        16
                    } else {
                        24
                    },
                )?;
                let off = s.u64c(u64::from(n) * 4);
                let addr = {
                    let u64 = s.u64();
                    s.add(u64, addr, off)?
                };
                Ok(s.load_u32_at(addr)?)
            }
            StateReg::Vgpr(n) => match self
                .launch
                .vgprs
                .iter()
                .find(|(v, _)| *v == n)
                .map(|(_, i)| i)
            {
                Some(VgprInput::VertexId) => {
                    let i = s.load(s.t.i32, self.vertex)?;
                    Ok(s.op1(Op::Bitcast, s.t.u32, i)?)
                }
                // This slice admits one instance only; all instance-id inputs are zero.
                Some(
                    VgprInput::InstanceId
                    | VgprInput::InstanceIdStepRate0
                    | VgprInput::InstanceIdStepRate1,
                ) => Ok(s.u32c(0)),
                _ => Err(AbiError::Undefined(r)),
            },
            _ => Err(AbiError::Undefined(r)),
        }
    }
    // Lane-invariant programs only: they never observe a lane index/mask as a value.
    // All predicates in this slice are uniform full EXEC. No subgroup-size assumption.
    fn lane(&mut self, s: &mut Spv) -> R<Word> {
        Ok(s.u32c(0))
    }
    fn buffer_live(&mut self, s: &mut Spv, descriptor: [Word; 4], live: Word) -> R<Word> {
        let mask = s.u32c(1 << 23); // V#.ADD_TID_ENABLE, including loaded V#s.
        let tid = s.and(s.t.u32, descriptor[3], mask)?;
        let tid = s.nz(tid)?;
        let bad = s.op2(Op::LogicalAnd, s.t.bool, live, tid)?;
        self.record(s, LANE_DESCRIPTOR, bad)?;
        // End this invocation before a fabricated load value could feed another
        // address and turn an executor refusal into a spurious memory fault.
        let stop = s.b.id();
        let go = s.b.id();
        s.b.selection_merge(go, SelectionControl::NONE)?;
        s.b.branch_conditional(bad, stop, go, [])?;
        s.b.begin_block(Some(stop))?;
        let zero = s.b.constant_bit32(s.t.f32, 0);
        let one = s.b.constant_bit32(s.t.f32, 1f32.to_bits());
        let safe =
            s.b.composite_construct(self.v4, None, [zero, zero, zero, one])?;
        s.store(self.output, safe)?;
        s.b.ret()?;
        s.b.begin_block(Some(go))?;
        let allowed = s.op1(Op::LogicalNot, s.t.bool, tid)?;
        Ok(s.op2(Op::LogicalAnd, s.t.bool, live, allowed)?)
    }
    fn sgpr_allocation(&mut self) -> R<u32> {
        Ok(self.launch.rsrc1.sgprs)
    }
    fn vgpr_allocation(&mut self) -> R<u32> {
        Ok(self.launch.rsrc1.vgprs)
    }
    fn initial_mode(&mut self) -> R<u32> {
        let r = self.launch.rsrc1;
        Ok(
            u32::from(r.float_mode)
                | (u32::from(r.dx10_clamp) << 8)
                | (u32::from(r.ieee_mode) << 9),
        )
    }
    fn code_va(&mut self, s: &mut Spv) -> R<Word> {
        Ok(s.u64c(self.shader.addr))
    }
    fn export(&mut self, s: &mut Spv, e: &ExportSite, data: [Word; 4], live: Word) -> R<()> {
        if matches!(e.target, ExportTarget::Param(_)) && self.no_params {
            return Ok(());
        }
        if !matches!(
            (self.shader.stage, e.target),
            (Stage::Vs, ExportTarget::Pos(0)) | (Stage::Ps, ExportTarget::Mrt(0))
        ) {
            return Err(AbiError::Unsupported("export target"));
        }
        if e.en != 15 {
            return Err(AbiError::Unsupported("partial export"));
        }
        let values = if e.compr {
            if self.shader.stage != Stage::Ps || self.col_format != 4 {
                return Err(AbiError::Unsupported("compressed export format"));
            }
            let v2 = s.b.type_vector(s.t.f32, 2);
            let a =
                s.b.ext_inst(v2, None, s.glsl, 62, [Operand::IdRef(data[0])])?;
            let b =
                s.b.ext_inst(v2, None, s.glsl, 62, [Operand::IdRef(data[2])])?;
            let mut out = [0; 4];
            for (i, value) in out.iter_mut().enumerate() {
                *value = s.b.composite_extract(
                    s.t.f32,
                    None,
                    if i < 2 { a } else { b },
                    [(i % 2) as u32],
                )?;
            }
            out
        } else {
            if self.shader.stage == Stage::Ps && self.col_format != 9 {
                return Err(AbiError::Unsupported("32-bit export format"));
            }
            let mut out = [0; 4];
            for i in 0..4 {
                out[i] = s.op1(Op::Bitcast, s.t.f32, data[i])?;
            }
            out
        };
        let mut values = values;
        if self.shader.stage == Stage::Vs {
            // Until PA_CL_NANINF_CNTL is implemented, refuse nonfinite
            // positions and reciprocal/projection edge cases before publication.
            let mut finite = s.boolc(true);
            for value in values {
                let ok = self.finite(s, value)?;
                finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
            }
            let one = s.b.constant_bit32(s.t.f32, 1f32.to_bits());
            let reciprocal = s.op2(Op::FDiv, s.t.f32, one, values[3])?;
            let ok = self.finite(s, reciprocal)?;
            finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
            // Refuse reciprocal underflow and denormal W as well: host FTZ
            // must not turn an unimplemented VTE edge into an admitted result.
            for value in [values[3], reciprocal] {
                let bits = s.op1(Op::Bitcast, s.t.u32, value)?;
                let exponent = s.u32c(0x7f800000);
                let exponent = s.and(s.t.u32, bits, exponent)?;
                let normal = s.nz(exponent)?;
                finite = s.op2(Op::LogicalAnd, s.t.bool, finite, normal)?;
            }
            for value in values.iter().take(3) {
                let projected = s.op2(Op::FMul, s.t.f32, *value, reciprocal)?;
                let ok = self.finite(s, projected)?;
                finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
            }
            // GFX7 default clip space is -w..w; Vulkan is 0..w. Preserve
            // the homogeneous clip volume and the viewport's depth mapping.
            let half = s.b.constant_bit32(s.t.f32, 0.5f32.to_bits());
            let z = s.op2(Op::FAdd, s.t.f32, values[2], values[3])?;
            values[2] = s.op2(Op::FMul, s.t.f32, z, half)?;
            let ok = self.finite(s, values[2])?;
            finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
            let bad = s.op1(Op::LogicalNot, s.t.bool, finite)?;
            let bad = s.op2(Op::LogicalAnd, s.t.bool, live, bad)?;
            self.record(s, NONFINITE_POSITION, bad)?;
            // Give rasterization a safe position even on a refused invocation.
            let zero = s.b.constant_bit32(s.t.f32, 0);
            for (i, value) in values.iter_mut().enumerate() {
                *value = s.select(s.t.f32, finite, *value, if i == 3 { one } else { zero })?;
            }
        }
        let value = s.b.composite_construct(self.v4, None, values)?;
        // The preflight admits no EXEC writes; keeping the guard preserves ABI export semantics.
        let yes = s.b.id();
        let merge = s.b.id();
        s.b.selection_merge(merge, SelectionControl::NONE)?;
        s.b.branch_conditional(live, yes, merge, [])?;
        s.b.begin_block(Some(yes))?;
        s.store(self.output, value)?;
        s.b.branch(merge)?;
        s.b.begin_block(Some(merge))?;
        Ok(())
    }
    fn interpolate(&mut self, _: &mut Spv, _: &Interp) -> R<(Word, Option<Word>)> {
        Err(AbiError::Unsupported("graphics interpolation"))
    }
    fn message(&mut self, _: &mut Spv, _: &Message, _: Word, _: [Word; 2]) -> R<()> {
        Err(AbiError::Unsupported("graphics message"))
    }
    fn barrier(&mut self, _: &mut Spv, _: usize) -> R<()> {
        Err(AbiError::Unsupported("graphics wave barrier"))
    }
    fn fault(&mut self, s: &mut Spv, f: Fault, _: usize, when: Word) -> R<()> {
        self.record(s, f.bit(), when)
    }
    fn wave_faulted(&mut self, s: &mut Spv) -> R<Word> {
        let p = self.fault_ptr(s)?;
        let scope = s.u32c(Scope::Device as u32);
        let sem = s.u32c(0);
        let z = s.u32c(0);
        let value = s.b.atomic_or(s.t.u32, None, p, scope, sem, z)?;
        let mask = s.u32c(!REFUSALS);
        let value = s.and(s.t.u32, value, mask)?;
        Ok(s.nz(value)?)
    }
    fn end(&mut self, _: &mut dyn State) -> R<()> {
        Ok(())
    }
    fn entry(&mut self, s: &mut Spv, main: Word) -> R<()> {
        let model = if self.shader.stage == Stage::Vs {
            ExecutionModel::Vertex
        } else {
            ExecutionModel::Fragment
        };
        s.b.entry_point(model, main, "main", self.interface.clone());
        if model == ExecutionModel::Fragment {
            s.b.execution_mode(main, ExecutionMode::OriginUpperLeft, []);
        }
        Ok(())
    }
    fn mem_word(&mut self, s: &mut Spv, va: Word, access: Access) -> R<Word> {
        if access == Access::Write {
            return Err(AbiError::Unsupported("graphics buffer stores"));
        }
        let root = self.address(s, 0)?;
        let addr = opgpu_gcn_spirv::mem::map_walk(s, root, va, false)?;
        // Extended L2 second half: per-byte coverage bitmap for partial pages.
        // The ordinary 8d walk is necessary but not sufficient: its READ bit
        // means *some* bytes on this page are readable, not the whole page.
        let u64 = s.u64();
        let zero = s.u64c(0);
        let shift26 = s.u64c(26);
        let i1 = s.shr(u64, va, shift26)?;
        let root_mask = s.u64c(16383);
        let i1 = s.and(u64, i1, root_mask)?;
        let eight = s.u64c(8);
        let off1 = s.op2(Op::IMul, u64, i1, eight)?;
        let entry1 = s.add(u64, root, off1)?;
        let l2 = s.load_u64_at(entry1)?;
        let has_l2 = s.cmp(Op::INotEqual, l2, zero)?;
        // root is 128 KiB: every speculative fallback lookup below is safe.
        let l2 = s.select(u64, has_l2, l2, root)?;
        let shift14 = s.u64c(14);
        let i2 = s.shr(u64, va, shift14)?;
        let mask2 = s.u64c(4095);
        let i2 = s.and(u64, i2, mask2)?;
        let off2 = s.op2(Op::IMul, u64, i2, eight)?;
        let coverage = s.u64c(crate::mirror::COVERAGE_OFFSET as u64);
        let entry2 = s.add(u64, l2, coverage)?;
        let entry2 = s.add(u64, entry2, off2)?;
        let mask = s.load_u64_at(entry2)?;
        let mask = s.select(u64, has_l2, mask, zero)?;
        let full = s.cmp(Op::IEqual, mask, zero)?;
        let safe_mask = s.select(u64, full, root, mask)?;
        let low = s.u64c(16383);
        let offset = s.and(u64, va, low)?;
        let shift5 = s.u64c(5);
        let mask_word = s.shr(u64, offset, shift5)?;
        let four = s.u64c(4);
        let mask_offset = s.op2(Op::IMul, u64, mask_word, four)?;
        let mask_addr = s.add(u64, safe_mask, mask_offset)?;
        let bits = s.load_u32_at(mask_addr)?;
        let offset32 = s.op1(Op::UConvert, s.t.u32, offset)?;
        let low31 = s.u32c(31);
        let shift = s.and(s.t.u32, offset32, low31)?;
        let bits = s.shr(s.t.u32, bits, shift)?;
        let nibble = s.u32c(15);
        let bits = s.and(s.t.u32, bits, nibble)?;
        let covered = s.cmp(Op::IEqual, bits, nibble)?;
        let allowed = s.op2(Op::LogicalOr, s.t.bool, full, covered)?;
        // addr is already zero for absent pages, non-40-bit VAs and no READ.
        Ok(s.select(u64, allowed, addr, zero)?)
    }
}
