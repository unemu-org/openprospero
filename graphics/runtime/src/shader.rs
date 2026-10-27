// SPDX-License-Identifier: BSD-2-Clause
//! Graphics ABI for guest-VA buffers/images, explicit parameter coefficients,
//! fragment quads and whole-wave branches proven uniform by the recompiler.
use opgpu_drawstate::{
    launch::{Launch, PsInput, SgprInput, VgprInput},
    state::{Shader, ShaderIo, Stage},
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
pub(crate) const RESIDENT_FEEDBACK: u32 = 1 << 29;
pub(crate) const UNDEFINED_SCALAR_OOB: u32 = 1 << 28;
pub(crate) const REFUSALS: u32 =
    LANE_DESCRIPTOR | NONFINITE_POSITION | RESIDENT_FEEDBACK | UNDEFINED_SCALAR_OOB;

/// Name every set status bit. Reserved or otherwise unknown bits retain their
/// exact masks instead of producing an empty or incomplete diagnostic.
pub(crate) fn fault_names(flags: u32) -> Vec<String> {
    let refusals = [
        (UNDEFINED_SCALAR_OOB, "UndefinedScalarOob"),
        (RESIDENT_FEEDBACK, "ResidentFeedback"),
        (LANE_DESCRIPTOR, "LaneDescriptor"),
        (NONFINITE_POSITION, "NonfinitePosition"),
    ];
    (0..32)
        .map(|bit| 1u32 << bit)
        .filter(|bit| flags & bit != 0)
        .map(|bit| {
            if let Some(fault) = Fault::ALL.into_iter().find(|f| f.bit() == bit) {
                format!("{fault:?}")
            } else if let Some((_, name)) = refusals.iter().find(|(mask, _)| *mask == bit) {
                (*name).to_string()
            } else {
                format!("Unknown({bit:#x})")
            }
        })
        .collect()
}

pub struct GraphicsAbi {
    pub shader: Shader,
    pub launch: Launch,
    pub col_format: u32,
    pub no_params: bool,
    io: Option<ShaderIo>,
    corner_vertex: Word,
    fragcoord: Word,
    frontface: Word,
    dx_clip: bool,
    depth_before_shader: bool,
    params: Vec<Word>,
    corners: Vec<[Word; 3]>,
    bary: [Word; 2],
    push: Word,
    vertex: Word,
    output: Word,
    v4: Word,
    interface: Vec<Word>,
    images: std::collections::BTreeMap<usize, opgpu_gcn_spirv::image::Bindings>,
    exported: Word,
    subgroup_lane: Word,
    helper: Word,
}
impl GraphicsAbi {
    pub fn new(shader: Shader, launch: Launch, col_format: u32, no_params: bool) -> Self {
        Self {
            shader,
            launch,
            col_format,
            no_params,
            io: None,
            corner_vertex: 0,
            fragcoord: 0,
            frontface: 0,
            dx_clip: false,
            depth_before_shader: false,
            params: vec![],
            corners: vec![],
            bary: [0; 2],
            push: 0,
            vertex: 0,
            output: 0,
            v4: 0,
            interface: vec![],
            images: Default::default(),
            exported: 0,
            subgroup_lane: 0,
            helper: 0,
        }
    }
    /// Explicit coefficient ABI, using a triangle-expanded vertex ID stream.
    pub fn with_io(mut self, io: ShaderIo) -> Self {
        self.no_params = io.ps_inputs() == 0;
        self.io = Some(io);
        self
    }
    pub fn with_dx_clip(mut self, dx: bool) -> Self {
        self.dx_clip = dx;
        self
    }
    /// GFX7 DB_SHADER_CONTROL.DEPTH_BEFORE_SHADER requires depth operations
    /// to survive a later OpKill (Vulkan fragment-operation ordering).
    pub fn with_depth_before_shader(mut self, early: bool) -> Self {
        self.depth_before_shader = early;
        self
    }
    pub fn with_images(
        mut self,
        images: std::collections::BTreeMap<usize, opgpu_gcn_spirv::image::Bindings>,
    ) -> Self {
        self.images = images;
        self
    }
    fn varying(&mut self, s: &mut Spv, ty: Word, location: u32, flat: bool, linear: bool) -> Word {
        let class = if self.shader.stage == Stage::Vs {
            StorageClass::Output
        } else {
            StorageClass::Input
        };
        let v = s.global(ty, class);
        s.b.decorate(v, Decoration::Location, [Operand::LiteralBit32(location)]);
        if flat {
            s.b.decorate(v, Decoration::Flat, []);
        }
        if linear {
            s.b.decorate(v, Decoration::NoPerspective, []);
        }
        self.interface.push(v);
        v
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
fn difference(s: &mut Spv, a: Word, b: Word, env: opgpu_gcn_spirv::float::FloatEnv) -> R<Word> {
    let sign = s.u32c(0x80000000);
    let neg = s.op2(Op::BitwiseXor, s.t.u32, b, sign)?;
    let one = s.u32c(1f32.to_bits());
    opgpu_gcn_spirv::float::mad(s, env, neg, one, a)
}
impl GraphicsAbi {
    fn vertex_id(&self, s: &mut Spv, index: Word) -> R<Word> {
        let base = self.address(s, 40)?;
        let wide = {
            let ty = s.u64();
            s.op1(Op::UConvert, ty, index)?
        };
        let four = s.u64c(4);
        let ty = s.u64();
        let off = s.op2(Op::IMul, ty, wide, four)?;
        let addr = s.add(ty, base, off)?;
        Ok(s.load_u32_at(addr)?)
    }
    fn triangle_entry(&mut self, s: &mut Spv, main: Word) -> R<Word> {
        let void = s.t.void;
        let ty = s.b.type_function(void, []);
        let outer = s.b.begin_function(void, None, FunctionControl::NONE, ty)?;
        s.b.begin_block(None)?;
        let vi = s.load(s.t.i32, self.vertex)?;
        let vi = s.op1(Op::Bitcast, s.t.u32, vi)?;
        let three = s.u32c(3);
        let corner = s.op2(Op::UMod, s.t.u32, vi, three)?;
        let first = s.sub(s.t.u32, vi, corner)?;
        let mut positions = [0; 3];
        for (k, position) in positions.iter_mut().enumerate() {
            let n = s.u32c(k as u32);
            let index = s.add(s.t.u32, first, n)?;
            let id = self.vertex_id(s, index)?;
            s.store(self.corner_vertex, id)?;
            s.b.function_call(void, None, main, [])?;
            *position = s.load(self.v4, self.output)?;
            for (param, vars) in self.params.iter().zip(&self.corners) {
                let v = s.load(self.v4, *param)?;
                s.store(vars[k], v)?;
            }
        }
        let mut position = positions[0];
        for (k, other) in positions.iter().enumerate().skip(1) {
            let n = s.u32c(k as u32);
            let yes = s.cmp(Op::IEqual, corner, n)?;
            let b4 = s.b.type_vector(s.t.bool, 4);
            let yes = s.b.composite_construct(b4, None, [yes; 4])?;
            position = s.select(self.v4, yes, *other, position)?;
        }
        s.store(self.output, position)?;
        let v2 = s.b.type_vector(s.t.f32, 2);
        let zero = s.b.constant_bit32(s.t.f32, 0);
        let one = s.b.constant_bit32(s.t.f32, 1f32.to_bits());
        let mut xy = [0; 2];
        for (k, value) in xy.iter_mut().enumerate() {
            let n = s.u32c(k as u32 + 1);
            let yes = s.cmp(Op::IEqual, corner, n)?;
            *value = s.select(s.t.f32, yes, one, zero)?;
        }
        let bary = s.b.composite_construct(v2, None, xy)?;
        for var in self.bary {
            s.store(var, bary)?;
        }
        s.b.ret()?;
        s.b.end_function()?;
        Ok(outer)
    }
}
impl HostAbi for GraphicsAbi {
    fn images(&mut self, offset: usize) -> R<opgpu_gcn_spirv::image::Bindings> {
        self.images
            .get(&offset)
            .cloned()
            .ok_or(AbiError::Unsupported("image descriptor site unresolved"))
    }
    fn quad_broadcast(&mut self, s: &mut Spv, value: Word, member: u32) -> R<Word> {
        if self.shader.stage != Stage::Ps {
            return Err(AbiError::Unsupported(
                "graphics quads require fragment stage",
            ));
        }
        s.b.capability(Capability::GroupNonUniform);
        s.b.capability(Capability::GroupNonUniformQuad);
        let scope = s.u32c(Scope::Subgroup as u32);
        let member = s.u32c(member);
        Ok(s.b.group_non_uniform_quad_broadcast(s.t.u32, None, scope, value, member)?)
    }
    fn initially_active(&self) -> bool {
        true
    }
    fn begin(&mut self, s: &mut Spv) -> R<()> {
        if !matches!(self.shader.stage, Stage::Vs | Stage::Ps) {
            return Err(AbiError::Unsupported("graphics stage"));
        }
        self.interface.clear();
        self.exported = s.global(s.t.bool, StorageClass::Private);
        self.subgroup_lane = 0;
        self.helper = 0;
        if !self.images.is_empty() && self.shader.stage == Stage::Ps {
            s.b.capability(Capability::GroupNonUniform);
            self.subgroup_lane = s.global(s.t.u32, StorageClass::Input);
            s.b.decorate(
                self.subgroup_lane,
                Decoration::BuiltIn,
                [Operand::BuiltIn(BuiltIn::SubgroupLocalInvocationId)],
            );
            s.b.decorate(self.subgroup_lane, Decoration::Flat, []);
            self.interface.push(self.subgroup_lane);
            self.helper = s.global(s.t.bool, StorageClass::Input);
            s.b.decorate(
                self.helper,
                Decoration::BuiltIn,
                [Operand::BuiltIn(BuiltIn::HelperInvocation)],
            );
            self.interface.push(self.helper);
        }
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
            self.fragcoord = s.global(self.v4, StorageClass::Input);
            s.b.decorate(
                self.fragcoord,
                Decoration::BuiltIn,
                [Operand::BuiltIn(BuiltIn::FragCoord)],
            );
            self.interface.push(self.fragcoord);
            self.frontface = s.global(s.t.bool, StorageClass::Input);
            s.b.decorate(
                self.frontface,
                Decoration::BuiltIn,
                [Operand::BuiltIn(BuiltIn::FrontFacing)],
            );
            self.interface.push(self.frontface);
            s.b.decorate(
                self.output,
                Decoration::Location,
                [Operand::LiteralBit32(0)],
            );
        }
        self.params.clear();
        self.corners.clear();
        if !self.no_params {
            let io = self
                .io
                .as_ref()
                .ok_or(AbiError::Unsupported("missing interpolation state"))?;
            let count = ((io.vs_out_config >> 1) & 31) + 1;
            if count > 5 || io.ps_inputs() > 5 {
                return Err(AbiError::Unsupported("graphics parameter allocation"));
            }
            // Only parameters consumed by the PS cross the stage boundary.
            // All VS exports still have private storage. At most four triples
            // plus two barycentric pairs fit the Vulkan minimum interface.
            let used = io.ps_input_cntl[..io.ps_inputs() as usize]
                .iter()
                .map(|ctl| (ctl & 31) + 1)
                .max()
                .unwrap_or(0);
            if used > 4 {
                return Err(AbiError::Unsupported("graphics varying interface limit"));
            }
            let v2 = s.b.type_vector(s.t.f32, 2);
            self.corner_vertex = s.global(s.t.u32, StorageClass::Private);
            for n in 0..count {
                self.params.push(s.global(self.v4, StorageClass::Private));
                if n >= used {
                    continue;
                }
                let mut vars = [0; 3];
                for (k, var) in vars.iter_mut().enumerate() {
                    *var = self.varying(s, self.v4, n * 3 + k as u32, true, false);
                }
                self.corners.push(vars);
            }
            self.bary[0] = self.varying(s, v2, used * 3, false, false);
            self.bary[1] = self.varying(s, v2, used * 3 + 1, false, true);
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
            StateReg::Sgpr(n)
                if self
                    .launch
                    .sgprs
                    .iter()
                    .any(|(r, input)| *r == n && *input == SgprInput::PrimMask) =>
            {
                Ok(s.u32c(0))
            }
            StateReg::Vgpr(n) => match self
                .launch
                .vgprs
                .iter()
                .find(|(v, _)| *v == n)
                .map(|(_, i)| i)
            {
                Some(VgprInput::VertexId) => {
                    if !self.no_params {
                        return Ok(s.load(s.t.u32, self.corner_vertex)?);
                    }
                    let i = s.load(s.t.i32, self.vertex)?;
                    let i = s.op1(Op::Bitcast, s.t.u32, i)?;
                    self.vertex_id(s, i)
                }
                Some(VgprInput::Ps { input, component }) => {
                    if *input == PsInput::FrontFace {
                        let front = s.load(s.t.bool, self.frontface)?;
                        let yes =
                            s.u32c(if self.io.as_ref().unwrap().baryc_cntl & (1 << 24) != 0 {
                                u32::MAX
                            } else {
                                1
                            });
                        let no = s.u32c(0);
                        return Ok(s.select(s.t.u32, front, yes, no)?);
                    }
                    if matches!(input, PsInput::PosXFloat | PsInput::PosYFloat) {
                        let v = s.load(self.v4, self.fragcoord)?;
                        let component = u32::from(*input == PsInput::PosYFloat);
                        let value = s.b.composite_extract(s.t.f32, None, v, [component])?;
                        return Ok(s.op1(Op::Bitcast, s.t.u32, value)?);
                    }
                    if self.no_params {
                        return Err(AbiError::Undefined(r));
                    }
                    let slot = match input {
                        PsInput::PerspCenter | PsInput::PerspCentroid => 0,
                        PsInput::LinearCenter | PsInput::LinearCentroid => 1,
                        _ => return Err(AbiError::Unsupported("PS system input")),
                    };
                    let v2 = s.b.type_vector(s.t.f32, 2);
                    let v = s.load(v2, self.bary[slot])?;
                    let v =
                        s.b.composite_extract(s.t.f32, None, v, [u32::from(*component)])?;
                    Ok(s.op1(Op::Bitcast, s.t.u32, v)?)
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
    // Buffer-only draws retain the lane-invariant slice. Image draws use native
    // per-invocation predicate bits; the mask gate forbids lane-selection values
    // and whole-wave observations. Neither path assumes a wave64 subgroup.
    fn lane(&mut self, s: &mut Spv) -> R<Word> {
        if self.subgroup_lane != 0 {
            return Ok(s.load(s.t.u32, self.subgroup_lane)?);
        }
        Ok(s.u32c(0))
    }
    fn scalar_load_old(
        &mut self,
        s: &mut Spv,
        reg: StateReg,
        in_range: Word,
        spread: Spread,
    ) -> R<Option<Word>> {
        let StateReg::Sgpr(n) = reg else {
            return Ok(None);
        };
        if spread == Spread::Wave
            && (n < self.launch.user_sgprs
                || self
                    .launch
                    .sgprs
                    .iter()
                    .any(|(r, input)| *r == n && *input == SgprInput::PrimMask))
        {
            return Ok(None);
        }
        let bad = s.op1(Op::LogicalNot, s.t.bool, in_range)?;
        self.record(s, UNDEFINED_SCALAR_OOB, bad)?;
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
        Ok(Some(s.u32c(0)))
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
        if let ExportTarget::Param(n) = e.target {
            if self.no_params {
                return Ok(());
            }
            let dest = *self
                .params
                .get(n as usize)
                .ok_or(AbiError::Unsupported("PARAM allocation"))?;
            if e.en != 15 || e.compr {
                return Err(AbiError::Unsupported("partial PARAM export"));
            }
            let mut values = [0; 4];
            for (v, bits) in values.iter_mut().zip(data) {
                *v = s.op1(Op::Bitcast, s.t.f32, bits)?;
            }
            let value = s.b.composite_construct(self.v4, None, values)?;
            s.store(dest, value)?;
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
                s.b.ext_inst(v2, None, s.glsl, 62, [Operand::IdRef(data[1])])?;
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
            if !self.dx_clip {
                let half = s.b.constant_bit32(s.t.f32, 0.5f32.to_bits());
                let z = s.op2(Op::FAdd, s.t.f32, values[2], values[3])?;
                values[2] = s.op2(Op::FMul, s.t.f32, z, half)?;
            }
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
        if self.shader.stage == Stage::Ps {
            let yes = s.boolc(true);
            s.store(self.exported, yes)?;
        }
        s.b.branch(merge)?;
        s.b.begin_block(Some(merge))?;
        Ok(())
    }
    fn interpolate(&mut self, s: &mut Spv, i: &Interp) -> R<(Word, Option<Word>)> {
        let io = self
            .io
            .as_ref()
            .ok_or(AbiError::Unsupported("graphics interpolation"))?;
        if u32::from(i.attr) >= io.ps_inputs() {
            return Err(AbiError::Unsupported("VINTRP attribute"));
        }
        let ctl = io.ps_input_cntl[i.attr as usize];
        let vars = *self
            .corners
            .get((ctl & 63) as usize)
            .ok_or(AbiError::Unsupported("VINTRP parameter offset"))?;
        let mut p = [0; 3];
        for (value, var) in p.iter_mut().zip(vars) {
            let v = s.load(self.v4, var)?;
            let v =
                s.b.composite_extract(s.t.f32, None, v, [u32::from(i.chan)])?;
            *value = s.op1(Op::Bitcast, s.t.u32, v)?;
        }
        let zero = s.u32c(0);
        // Each corner has the same flat parameter triple. FLAT_SHADE has zero
        // deltas and uses the selected provoking corner as P0.
        let flat = ctl & (1 << 10) != 0;
        let p10 = if flat {
            zero
        } else {
            difference(s, p[1], p[0], i.float)?
        };
        let p20 = if flat {
            zero
        } else {
            difference(s, p[2], p[0], i.float)?
        };
        let p0 = p[0];
        let out = match i.op {
            InterpOp::P1 => opgpu_gcn_spirv::float::mad(s, i.float, p10, i.s, p0)?,
            InterpOp::P2 => opgpu_gcn_spirv::float::mad(s, i.float, p20, i.s, i.d)?,
            InterpOp::Mov(0) => p10,
            InterpOp::Mov(1) => p20,
            InterpOp::Mov(2) => p0,
            _ => return Err(AbiError::Unsupported("VINTRP selector")),
        };
        let expected = s.u32c(0);
        let bad = s.cmp(Op::INotEqual, i.m0, expected)?;
        Ok((out, Some(bad)))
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
        let faulted = s.nz(value)?;
        if self.helper != 0 {
            // Atomics from fragment helpers have undefined return values and
            // no external writes. Do not branch on that undefined result.
            let helper = s.load(s.t.bool, self.helper)?;
            let no = s.boolc(false);
            return Ok(s.select(s.t.bool, helper, no, faulted)?);
        }
        Ok(faulted)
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
        let main = if model == ExecutionModel::Vertex && !self.no_params {
            self.triangle_entry(s, main)?
        } else if model == ExecutionModel::Fragment {
            // A narrowed guest EXEC that never exports must preserve the CB.
            let void = s.t.void;
            let ty = s.b.type_function(void, []);
            let outer = s.b.begin_function(void, None, FunctionControl::NONE, ty)?;
            s.b.begin_block(None)?;
            let no = s.boolc(false);
            s.store(self.exported, no)?;
            s.b.function_call(void, None, main, [])?;
            let live = s.load(s.t.bool, self.exported)?;
            let kill = s.b.id();
            let done = s.b.id();
            s.b.selection_merge(done, SelectionControl::NONE)?;
            s.b.branch_conditional(live, done, kill, [])?;
            s.b.begin_block(Some(kill))?;
            s.b.kill()?;
            s.b.begin_block(Some(done))?;
            s.b.ret()?;
            s.b.end_function()?;
            outer
        } else {
            main
        };
        s.b.entry_point(model, main, "main", self.interface.clone());
        if model == ExecutionModel::Fragment {
            s.b.execution_mode(main, ExecutionMode::OriginUpperLeft, []);
            if self.depth_before_shader {
                s.b.execution_mode(main, ExecutionMode::EarlyFragmentTests, []);
            }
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
        // A dirty resident target may be read through any MAP alias. Stop the
        // provisional draw before consuming stale mirrored bytes; the executor
        // publishes the committed target and retries once with a fresh mirror.
        let aliases = self.address(s, 48)?;
        let count = self.word(s, 56)?;
        let index = s.global(s.t.u32, StorageClass::Private);
        let found = s.global(s.t.bool, StorageClass::Private);
        let z = s.u32c(0);
        let no = s.boolc(false);
        s.store(index, z)?;
        s.store(found, no)?;
        let header = s.b.id();
        let body = s.b.id();
        let cont = s.b.id();
        let merge = s.b.id();
        s.b.branch(header)?;
        s.b.begin_block(Some(header))?;
        let n = s.load(s.t.u32, index)?;
        let more = s.cmp(Op::ULessThan, n, count)?;
        s.b.loop_merge(merge, cont, LoopControl::NONE, [])?;
        s.b.branch_conditional(more, body, merge, [])?;
        s.b.begin_block(Some(body))?;
        let n64 = s.op1(Op::UConvert, u64, n)?;
        let sixteen = s.u64c(16);
        let off = s.op2(Op::IMul, u64, n64, sixteen)?;
        let entry = s.add(u64, aliases, off)?;
        let lo = s.load_u64_at(entry)?;
        let eight = s.u64c(8);
        let end = s.add(u64, entry, eight)?;
        let hi = s.load_u64_at(end)?;
        let before = s.cmp(Op::ULessThan, va, hi)?;
        let four = s.u64c(4);
        let stop = s.add(u64, va, four)?;
        let after = s.cmp(Op::UGreaterThan, stop, lo)?;
        let hit = s.op2(Op::LogicalAnd, s.t.bool, before, after)?;
        s.store(found, hit)?;
        s.b.branch_conditional(hit, merge, cont, [])?;
        s.b.begin_block(Some(cont))?;
        let one = s.u32c(1);
        let next = s.add(s.t.u32, n, one)?;
        s.store(index, next)?;
        s.b.branch(header)?;
        s.b.begin_block(Some(merge))?;
        let hit = s.load(s.t.bool, found)?;
        self.record(s, RESIDENT_FEEDBACK, hit)?;
        let no_hit = s.op1(Op::LogicalNot, s.t.bool, hit)?;
        let allowed = s.op2(Op::LogicalAnd, s.t.bool, allowed, no_hit)?;
        // addr is already zero for absent pages, non-40-bit VAs and no READ.
        Ok(s.select(u64, allowed, addr, zero)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    #[test]
    fn graphics_fault_diagnostics_name_every_bit() {
        for (mask, name) in [
            (1, "DivScale"),
            (2, "DivFmas"),
            (4, "NoSubroutine"),
            (8, "BadReturn"),
            (16, "Memory"),
            (32, "Resource"),
            (64, "Format"),
            (128, "Wave"),
            (0x100, "Interp"),
            (1 << 11, "ImageDescriptor"),
            (1 << 12, "ImageQuad"),
            (1 << 13, "ImageCoordinate"),
            (1 << 14, "ImageLod"),
            (1 << 28, "UndefinedScalarOob"),
            (1 << 29, "ResidentFeedback"),
            (1 << 30, "LaneDescriptor"),
            (1 << 31, "NonfinitePosition"),
        ] {
            assert_eq!(fault_names(mask), [name], "{mask:#x}");
        }
        let mut known = 0;
        for f in Fault::ALL {
            let bit = f.bit();
            assert!(bit.is_power_of_two());
            assert_eq!(known & bit, 0, "duplicate fault bit");
            known |= bit;
        }
        assert_eq!(known, 0x79ff);
        assert_eq!(known & REFUSALS, 0);
        for bit in 0..32 {
            let mask = 1u32 << bit;
            let names = fault_names(mask);
            assert_eq!(names.len(), 1);
            if mask & (known | REFUSALS) == 0 {
                assert_eq!(names, [format!("Unknown({mask:#x})")]);
            }
        }
        assert!(fault_names(0).is_empty());
        assert_eq!(fault_names(u32::MAX).len(), 32);
        assert_eq!(fault_names(0x310), ["Memory", "Interp", "Unknown(0x200)"]);
    }

    // Evaluate the tiny expression emitted by the production export hook. This
    // checks the actual SPIR-V def-use path, not a separate unpack helper.
    #[test]
    fn compressed_export_uses_both_packed_source_slots() {
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0,
            rsrc1: 0x002c0001,
            rsrc2: 0,
            user_data: vec![],
        };
        let launch = opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 2, 2).unwrap();
        let mut abi = GraphicsAbi::new(shader, launch, 4, true);
        let mut s = Spv::new();
        abi.begin(&mut s).unwrap();
        let ty = s.b.type_function(s.t.void, []);
        s.b.begin_function(s.t.void, None, FunctionControl::NONE, ty)
            .unwrap();
        s.b.begin_block(None).unwrap();
        // RG=(.25,.5), BA=(.75,1); unused source slots are zero poison.
        let inputs = [0x38003400, 0x3c003a00, 0, 0].map(|bits| s.u32c(bits));
        let live = s.boolc(true);
        abi.export(
            &mut s,
            &ExportSite {
                offset: 0,
                index: 0,
                target: ExportTarget::Mrt(0),
                en: 15,
                compr: true,
                done: true,
                vm: true,
            },
            inputs,
            live,
        )
        .unwrap();
        s.b.ret().unwrap();
        s.b.end_function().unwrap();
        let module = s.b.module();
        let id = |o: &Operand| {
            if let Operand::IdRef(n) = o {
                *n
            } else {
                panic!("expected ID")
            }
        };
        let literal = |o: &Operand| match o {
            Operand::LiteralBit32(n) | Operand::LiteralExtInstInteger(n) => *n,
            _ => panic!("expected literal"),
        };
        let mut values: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for i in &module.types_global_values {
            if i.class.opcode == Op::Constant {
                values.insert(i.result_id.unwrap(), vec![literal(&i.operands[0])]);
            }
        }
        let half = |h: u16| {
            let sign = u32::from(h & 0x8000) << 16;
            let exp = u32::from((h >> 10) & 31);
            let m = u32::from(h & 1023);
            if exp == 0 {
                assert_eq!(m, 0);
                sign
            } else {
                sign | ((exp + 112) << 23) | (m << 13)
            }
        };
        let mut output = None;
        for i in module
            .functions
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.instructions)
        {
            let result = match i.class.opcode {
                Op::ExtInst if literal(&i.operands[1]) == 62 => {
                    let packed = values[&id(&i.operands[2])][0];
                    Some(vec![half(packed as u16), half((packed >> 16) as u16)])
                }
                Op::CompositeExtract => Some(vec![
                    values[&id(&i.operands[0])][literal(&i.operands[1]) as usize],
                ]),
                Op::CompositeConstruct => {
                    Some(i.operands.iter().map(|v| values[&id(v)][0]).collect())
                }
                Op::Store if id(&i.operands[0]) == abi.output => {
                    output = Some(values[&id(&i.operands[1])].clone());
                    None
                }
                _ => None,
            };
            if let Some(v) = result {
                values.insert(i.result_id.unwrap(), v);
            }
        }
        assert_eq!(output.unwrap(), [0.25f32, 0.5, 0.75, 1.].map(f32::to_bits));
    }
}
