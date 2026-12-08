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
// Two triangles, with consistent winding. Shared by export expansion and its
// CPU geometry oracle. Coefficients apply to all four export components.
pub(crate) const RECT_CORNERS: [[i8; 3]; 6] = [
    [1, 0, 0],
    [0, 1, 0],
    [0, 0, 1],
    [-1, 1, 1],
    [0, 0, 1],
    [0, 1, 0],
];
#[path = "shader_fault.rs"]
mod fault_detail;
#[path = "shader_shape.rs"]
mod shape_log;
#[path = "shader_vertex.rs"]
mod vertex_cache;
pub(crate) use fault_detail::fault_message;
pub(crate) use shape_log::{pipeline_shape_lines, StageShape};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum VertexMode {
    #[default]
    Direct,
    Precompute,
    Cached,
}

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

pub(crate) fn key_fingerprint(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

pub type NativeBindings =
    std::collections::BTreeMap<(usize, usize, usize), (u32, opgpu_gcn_spirv::image::SampleType)>;
pub type NativeReasons =
    std::collections::BTreeMap<(usize, usize, usize), opgpu_gcn_spirv::image::NativeReason>;

pub struct GraphicsAbi {
    pub(crate) shape: opgpu_gcn_spirv::shape::ShaderShape,
    pub shader: Shader,
    pub launch: Launch,
    pub col_format: u32,
    pub no_params: bool,
    vertex_mode: VertexMode,
    rectlist: bool,
    rect_last: bool,
    io: Option<ShaderIo>,
    corner_vertex: Word,
    fragcoord: Word,
    frontface: Word,
    fragdepth: Word,
    dx_clip: bool,
    depth_before_shader: bool,
    depth_clear: Option<u32>,
    params: Vec<Word>,
    corners: Vec<[Word; 3]>,
    rect_flat: std::collections::BTreeMap<u32, Word>,
    bary: [Word; 2],
    push: Word,
    vertex: Word,
    output: Word,
    v4: Word,
    interface: Vec<Word>,
    images: std::collections::BTreeMap<usize, opgpu_gcn_spirv::image::Bindings>,
    native_images: NativeBindings,
    native_reasons: NativeReasons,
    native_variables: std::collections::BTreeMap<u32, (Word, Word)>,
    subroutines: Vec<u64>,
    exported: Word,
    buffer_spans: std::collections::BTreeMap<u8, [Word; 3]>,
    pending_faults: Word,
    subgroup_lane: Word,
    helper: Word,
}
/// Structural compiler inputs and typed diagnostic decisions. Key the reasons
/// too, so a cache hit cannot report a previous planning failure for this code.
/// Exact admitted resource/target values are
/// loaded from a private per-draw record; admission and GPU equality guards
/// remain mandatory even when a structural translation hits the cache.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AbiKey {
    native_images: NativeBindings,
    native_reasons: NativeReasons,
    stage: Stage,
    launch: Launch,
    col_format: u32,
    no_params: bool,
    vertex_mode: VertexMode,
    rectlist: bool,
    rect_last: bool,
    io: Option<Vec<u32>>,
    dx_clip: bool,
    depth_before_shader: bool,
    depth_clear: Option<u32>,
    images: Vec<(usize, Vec<Vec<u32>>, Vec<Vec<u32>>)>,
}
impl GraphicsAbi {
    /// Called only before compilation mutates SPIR-V IDs. Keep this alongside
    /// the ABI: new specialization inputs must be added here as well.
    pub(crate) fn compilation_key(&self) -> AbiKey {
        AbiKey {
            native_images: self.native_images.clone(),
            native_reasons: self.native_reasons.clone(),
            stage: self.shader.stage,
            launch: self.launch.clone(),
            col_format: if self.shader.stage == Stage::Ps {
                self.col_format
            } else {
                0
            },
            no_params: self.no_params,
            vertex_mode: self.vertex_mode,
            rectlist: self.rectlist,
            rect_last: self.rect_last,
            dx_clip: self.shader.stage == Stage::Vs && self.dx_clip,
            depth_before_shader: self.shader.stage == Stage::Ps && self.depth_before_shader,
            depth_clear: self.depth_clear,
            io: self.io.map(|i| {
                let mut words = vec![];
                if self.shader.stage == Stage::Ps {
                    words.push(i.baryc_cntl & (1 << 24));
                }
                if !self.no_params {
                    words.extend([i.vs_out_config & (31 << 1), i.ps_inputs()]);
                    words.extend(
                        i.ps_input_cntl[..i.ps_inputs().min(32) as usize]
                            .iter()
                            .map(|v| {
                                v & if self.shader.stage == Stage::Ps || self.rectlist {
                                    63 | (1 << 10)
                                } else {
                                    31
                                }
                            }),
                    );
                }
                words
            }),
            images: self
                .images
                .iter()
                .map(|(&site, b)| {
                    (
                        site,
                        b.resources.iter().map(|r| r.structural_key()).collect(),
                        b.samplers.iter().map(|s| s.structural_key()).collect(),
                    )
                })
                .collect(),
        }
    }

    /// Fingerprints for cardinality/change histograms; no guest values or shader
    /// bytes are printed. Hashes are diagnostics only, never cache identities.
    pub fn specialization_fields(&self) -> std::collections::BTreeMap<&'static str, u64> {
        let mut fields = std::collections::BTreeMap::new();
        let io = self.io.map(|i| {
            let mut v = vec![
                i.vs_out_config,
                i.pos_format,
                i.ps_input_ena,
                i.ps_input_addr,
                i.ps_in_control,
                i.baryc_cntl,
                i.z_format,
                i.col_format,
                i.primitive_id_en,
            ];
            v.extend(i.ps_input_cntl);
            v
        });
        let images: Vec<_> = self
            .images
            .iter()
            .map(|(&site, b)| {
                (
                    site,
                    b.resources
                        .iter()
                        .map(|r| r.words().to_vec())
                        .collect::<Vec<_>>(),
                    b.samplers.iter().map(|s| s.words()).collect::<Vec<_>>(),
                )
            })
            .collect();
        let structural = self.compilation_key();
        fields.insert("stage", key_fingerprint(&self.shader.stage));
        fields.insert("code_va", key_fingerprint(&self.shader.addr));
        fields.insert("launch", key_fingerprint(&self.launch));
        fields.insert("io_raw", key_fingerprint(&io));
        fields.insert("io_structural", key_fingerprint(&structural.io));
        fields.insert("image_raw", key_fingerprint(&images));
        fields.insert("image_structural", key_fingerprint(&structural.images));
        fields.insert(
            "image_addresses",
            key_fingerprint(
                &self
                    .images
                    .values()
                    .flat_map(|b| b.resources.iter().map(|r| r.surface().base))
                    .collect::<Vec<_>>(),
            ),
        );
        fields.insert(
            "image_dimensions",
            key_fingerprint(
                &self
                    .images
                    .values()
                    .flat_map(|b| {
                        b.resources.iter().map(|r| {
                            let d = r.descriptor();
                            (d.width(), d.height(), d.pitch())
                        })
                    })
                    .collect::<Vec<_>>(),
            ),
        );
        fields.insert(
            "image_layout",
            key_fingerprint(
                &self
                    .images
                    .values()
                    .flat_map(|b| {
                        b.resources.iter().map(|r| {
                            let d = r.descriptor();
                            (d.tiling_index(), d.pow2_pad(), d.last_level())
                        })
                    })
                    .collect::<Vec<_>>(),
            ),
        );
        fields.insert(
            "sampler_raw",
            key_fingerprint(
                &self
                    .images
                    .values()
                    .flat_map(|b| b.samplers.iter().map(|s| s.words()))
                    .collect::<Vec<_>>(),
            ),
        );
        fields.insert(
            "sampler_structural",
            key_fingerprint(
                &self
                    .images
                    .values()
                    .flat_map(|b| b.samplers.iter().map(|s| s.structural_key()))
                    .collect::<Vec<_>>(),
            ),
        );
        fields.insert("user_sgprs", key_fingerprint(&self.shader.user_data));
        fields.insert("structural_abi", key_fingerprint(&structural));
        fields.insert(
            "legacy_abi",
            key_fingerprint(&(
                self.shader.stage,
                self.shader.addr,
                &self.launch,
                self.col_format,
                self.no_params,
                &io,
                self.dx_clip,
                self.depth_before_shader,
                self.depth_clear,
                &images,
            )),
        );
        fields
    }

    pub(crate) fn set_subroutines(&mut self, addresses: impl Iterator<Item = u64>) {
        self.subroutines = addresses.collect();
    }
    /// Per-stage private data, snapshotted with the draw's other heap uploads.
    #[cfg(test)]
    pub(crate) fn runtime_words(&self) -> Vec<u32> {
        let mut words = Vec::new();
        self.runtime_words_into(&mut words);
        words
    }

    pub(crate) fn runtime_words_into(&self, words: &mut Vec<u32>) {
        words.clear();
        words.extend(
            self.subroutines
                .iter()
                .flat_map(|&v| [v as u32, (v >> 32) as u32])
                .chain(self.images.values().flat_map(|b| b.parameters())),
        );
        // Each stage's root includes u64 subroutine targets. Retain alignment
        // when image/subroutine counts change while reusing the allocation.
        if !words.len().is_multiple_of(2) {
            words.push(0);
        }
        words.resize(words.len() + crate::buffer_ranges::TABLE_WORDS, 0);
    }
    fn runtime_root(&self, s: &mut Spv) -> R<Word> {
        self.address(
            s,
            if self.shader.stage == Stage::Vs {
                80
            } else {
                88
            },
        )
    }

    pub fn new(shader: Shader, launch: Launch, col_format: u32, no_params: bool) -> Self {
        Self {
            shape: Default::default(),
            shader,
            launch,
            col_format,
            no_params,
            vertex_mode: VertexMode::Direct,
            rectlist: false,
            rect_last: false,
            io: None,
            corner_vertex: 0,
            fragcoord: 0,
            frontface: 0,
            fragdepth: 0,
            dx_clip: false,
            depth_before_shader: false,
            depth_clear: None,
            params: vec![],
            corners: vec![],
            rect_flat: Default::default(),
            bary: [0; 2],
            push: 0,
            vertex: 0,
            output: 0,
            v4: 0,
            interface: vec![],
            images: Default::default(),
            native_images: Default::default(),
            native_reasons: Default::default(),
            native_variables: Default::default(),
            subroutines: Vec::new(),
            exported: 0,
            buffer_spans: Default::default(),
            pending_faults: 0,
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
    pub fn with_rectlist(mut self, enabled: bool, last: bool) -> Self {
        self.rectlist = enabled;
        self.rect_last = enabled && last;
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
    /// Covered draw clear; caller validates an unconditional writable DB target.
    /// Keep the value in the compilation key so cached modules cannot reuse a
    /// different clear constant. Vertex positions and homogeneous clipping stay
    /// untouched, including when the clear differs from interpolated depth.
    pub fn with_depth_clear(mut self, value: Option<f32>) -> Self {
        self.depth_clear = value
            .filter(|_| self.shader.stage == Stage::Ps)
            .map(f32::to_bits);
        self
    }
    pub fn with_images(
        mut self,
        images: std::collections::BTreeMap<usize, opgpu_gcn_spirv::image::Bindings>,
    ) -> Self {
        self.images = images;
        self
    }
    pub fn with_native_images(mut self, bindings: NativeBindings) -> Self {
        self.native_images = bindings;
        self
    }
    pub fn with_native_reasons(mut self, reasons: NativeReasons) -> Self {
        self.native_reasons = reasons;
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
        let bit = s.u32c(bit);
        let z = s.u32c(0);
        let value = s.select(s.t.u32, when, bit, z)?;
        let old = s.load(s.t.u32, self.pending_faults)?;
        let value = s.or(s.t.u32, old, value)?;
        s.store(self.pending_faults, value)?;
        Ok(())
    }
    fn publish_faults(&self, s: &mut Spv) -> R<()> {
        s.helper("graphics_publish_faults", s.t.u32, &[], |s, _| {
            let value = s.load(s.t.u32, self.pending_faults)?;
            let changed = s.nz(value)?;
            let (write, done) = (s.b.id(), s.b.id());
            s.b.selection_merge(done, SelectionControl::NONE)?;
            s.b.branch_conditional(changed, write, done, [])?;
            s.b.begin_block(Some(write))?;
            let p = self.fault_ptr(s)?;
            let scope = s.u32c(Scope::Device as u32);
            let sem = s.u32c(0);
            s.b.atomic_or(s.t.u32, None, p, scope, sem, value)?;
            s.b.branch(done)?;
            s.b.begin_block(Some(done))?;
            Ok::<_, AbiError>(s.u32c(0))
        })?;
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
        s.b.name(outer, "graphics_triangle_corners");
        s.b.begin_block(None)?;
        let vi = s.load(s.t.i32, self.vertex)?;
        let vi = s.op1(Op::Bitcast, s.t.u32, vi)?;
        let three = s.u32c(3);
        let corner = s.op2(Op::UMod, s.t.u32, vi, three)?;
        let first = s.sub(s.t.u32, vi, corner)?;
        if self.rectlist && !self.rect_flat.is_empty() {
            let six = s.u32c(6);
            let local = s.op2(Op::UMod, s.t.u32, vi, six)?;
            let base = s.sub(s.t.u32, vi, local)?;
            let provoking = s.u32c(if self.rect_last { 2 } else { 0 });
            let index = s.add(s.t.u32, base, provoking)?;
            if self.vertex_mode == VertexMode::Cached {
                self.load_cached_corner(s, index)?;
            } else {
                let id = self.vertex_id(s, index)?;
                s.store(self.corner_vertex, id)?;
                s.b.function_call(void, None, main, [])?;
            }
            for (&param, &var) in &self.rect_flat {
                let value = s.load(self.v4, self.params[param as usize])?;
                s.store(var, value)?;
            }
        }
        // Coefficients need all three vertex IDs, in order. Keep one call site
        // so driver inlining does not clone the entire guest program three times.
        let count = s.u32c(3);
        let array = s.b.type_array(self.v4, count);
        let positions_var = s.global(array, StorageClass::Private);
        let ptr = s.b.type_pointer(None, StorageClass::Private, self.v4);
        let zero = s.u32c(0);
        let pre = s.label();
        let (header, body, cont, done) = (s.b.id(), s.b.id(), s.b.id(), s.b.id());
        let next = s.b.id();
        s.b.branch(header)?;
        s.b.begin_block(Some(header))?;
        let k = s.b.phi(s.t.u32, None, [(zero, pre), (next, cont)])?;
        let more = s.cmp(Op::ULessThan, k, count)?;
        s.b.loop_merge(done, cont, LoopControl::DONT_UNROLL, [])?;
        s.b.branch_conditional(more, body, done, [])?;
        s.b.begin_block(Some(body))?;
        let index = s.add(s.t.u32, first, k)?;
        if self.vertex_mode == VertexMode::Cached {
            self.load_cached_corner(s, index)?;
        } else if self.rectlist {
            self.rect_corner(s, main, index)?;
        } else {
            let id = self.vertex_id(s, index)?;
            s.store(self.corner_vertex, id)?;
            s.b.function_call(void, None, main, [])?;
        }
        let position = s.load(self.v4, self.output)?;
        let at = s.chain(ptr, positions_var, &[k])?;
        s.store(at, position)?;
        for corner in 0..3 {
            let n = s.u32c(corner as u32);
            let yes = s.cmp(Op::IEqual, k, n)?;
            let (write, merge) = (s.b.id(), s.b.id());
            s.b.selection_merge(merge, SelectionControl::NONE)?;
            s.b.branch_conditional(yes, write, merge, [])?;
            s.b.begin_block(Some(write))?;
            for (param, vars) in self.params.iter().zip(&self.corners) {
                let value = s.load(self.v4, *param)?;
                s.store(vars[corner], value)?;
            }
            s.b.branch(merge)?;
            s.b.begin_block(Some(merge))?;
        }
        s.b.branch(cont)?;
        s.b.begin_block(Some(cont))?;
        let one = s.u32c(1);
        s.b.i_add(s.t.u32, Some(next), k, one)?;
        s.b.branch(header)?;
        s.b.begin_block(Some(done))?;
        let mut positions = [0; 3];
        for (k, position) in positions.iter_mut().enumerate() {
            let n = s.u32c(k as u32);
            let at = s.chain(ptr, positions_var, &[n])?;
            *position = s.load(self.v4, at)?;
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
        if !self.no_params {
            for var in self.bary {
                s.store(var, bary)?;
            }
        }
        s.b.ret()?;
        s.b.end_function()?;
        Ok(outer)
    }
}
impl HostAbi for GraphicsAbi {
    fn buffer_fetch_tables(&self) -> bool {
        true
    }
    fn native_image_reason(
        &self,
        site: usize,
        resource: usize,
        sampler: usize,
    ) -> opgpu_gcn_spirv::image::NativeReason {
        self.native_reasons
            .get(&(site, resource, sampler))
            .copied()
            .unwrap_or(opgpu_gcn_spirv::image::NativeReason::HostUnavailable)
    }
    fn native_image_bounded(&self, site: usize, resource: usize, sampler: usize) -> bool {
        // The planner's raw views convert <=16-bit components, or unfiltered
        // 32-bit integers. Their float filtering intermediates are bounded.
        self.native_images
            .get(&(site, resource, sampler))
            .is_some_and(|(_, kind)| {
                matches!(
                    kind,
                    opgpu_gcn_spirv::image::SampleType::FloatBounded
                        | opgpu_gcn_spirv::image::SampleType::Raw
                )
            })
    }
    fn native_image_raw(&self, site: usize, resource: usize, sampler: usize) -> bool {
        self.native_images
            .get(&(site, resource, sampler))
            .is_some_and(|(_, kind)| *kind == opgpu_gcn_spirv::image::SampleType::Raw)
    }
    fn native_image_hardware(&self, site: usize, resource: usize, sampler: usize) -> bool {
        use opgpu_gcn_spirv::image::SampleType;
        self.native_images
            .get(&(site, resource, sampler))
            .is_some_and(|(_, kind)| {
                matches!(
                    kind,
                    SampleType::NativeFloat
                        | SampleType::CompactNativeFloat
                        | SampleType::NativeUint
                        | SampleType::NativeSint
                )
            })
    }
    fn native_image_compact(&self, site: usize, resource: usize, sampler: usize) -> bool {
        self.native_images
            .get(&(site, resource, sampler))
            .is_some_and(|(_, kind)| {
                *kind == opgpu_gcn_spirv::image::SampleType::CompactNativeFloat
            })
    }
    fn native_image(
        &mut self,
        s: &mut Spv,
        site: usize,
        resource: usize,
        sampler: usize,
    ) -> R<Option<Word>> {
        let Some(&(binding, _)) = self.native_images.get(&(site, resource, sampler)) else {
            return Ok(None);
        };
        let &(variable, ty) = self
            .native_variables
            .get(&binding)
            .ok_or(AbiError::Unsupported("native image declaration"))?;
        Ok(Some(s.load(ty, variable)?))
    }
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
        if self.vertex_mode != VertexMode::Direct
            && (self.shader.stage != Stage::Vs || (self.no_params && !self.rectlist))
        {
            return Err(AbiError::Unsupported(
                "vertex export cache requires VS parameters",
            ));
        }
        self.interface.clear();
        self.buffer_spans.clear();
        let zero = s.u32c(0);
        self.pending_faults = s.global_init(s.t.u32, StorageClass::Private, zero);
        self.native_variables.clear();
        for &(binding, kind) in self.native_images.values() {
            if self.native_variables.contains_key(&binding) {
                continue;
            }
            use opgpu_gcn_spirv::image::SampleType;
            let scalar = match kind {
                SampleType::Float
                | SampleType::FloatBounded
                | SampleType::NativeFloat
                | SampleType::CompactNativeFloat => s.t.f32,
                SampleType::Uint | SampleType::Raw | SampleType::NativeUint => s.t.u32,
                SampleType::Sint | SampleType::NativeSint => s.t.i32,
            };
            let image =
                s.b.type_image(scalar, Dim::Dim2D, 0, 0, 0, 1, ImageFormat::Unknown, None);
            let ty = s.b.type_sampled_image(image);
            let var = s.global(ty, StorageClass::UniformConstant);
            s.b.decorate(
                var,
                Decoration::DescriptorSet,
                [Operand::LiteralBit32(if self.shader.stage == Stage::Vs {
                    0
                } else {
                    1
                })],
            );
            s.b.decorate(var, Decoration::Binding, [Operand::LiteralBit32(binding)]);
            self.native_variables.insert(binding, (var, ty));
        }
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
        self.fragdepth = 0;
        let ty = s.b.type_struct([s.t.u32; 24]);
        s.b.decorate(ty, Decoration::Block, []);
        for i in 0..24 {
            s.b.member_decorate(ty, i, Decoration::Offset, [Operand::LiteralBit32(i * 4)]);
        }
        self.push = s.global(ty, StorageClass::PushConstant);
        self.v4 = s.b.type_vector(s.t.f32, 4);
        let compute = self.vertex_mode == VertexMode::Precompute;
        self.output = s.global(
            self.v4,
            if compute {
                StorageClass::Private
            } else {
                StorageClass::Output
            },
        );
        if !compute {
            self.interface.push(self.output);
        }
        if self.shader.stage == Stage::Vs {
            let vertex_type = if compute {
                s.b.type_vector(s.t.u32, 3)
            } else {
                s.t.i32
            };
            self.vertex = s.global(vertex_type, StorageClass::Input);
            s.b.decorate(
                self.vertex,
                Decoration::BuiltIn,
                [Operand::BuiltIn(if compute {
                    BuiltIn::GlobalInvocationId
                } else {
                    BuiltIn::VertexIndex
                })],
            );
            if !compute {
                s.b.decorate(
                    self.output,
                    Decoration::BuiltIn,
                    [Operand::BuiltIn(BuiltIn::Position)],
                );
            }
            self.interface.push(self.vertex);
        } else {
            if self.depth_clear.is_some() {
                self.fragdepth = s.global(s.t.f32, StorageClass::Output);
                s.b.decorate(
                    self.fragdepth,
                    Decoration::BuiltIn,
                    [Operand::BuiltIn(BuiltIn::FragDepth)],
                );
                self.interface.push(self.fragdepth);
            }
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
        self.rect_flat.clear();
        if self.shader.stage == Stage::Vs {
            self.corner_vertex = s.global(s.t.u32, StorageClass::Private);
        }
        if self.rectlist && !compute {
            let io = self.io.unwrap();
            for ctl in &io.ps_input_cntl[..io.ps_inputs() as usize] {
                let param = ctl & 31;
                if ctl & (1 << 10) != 0 && !self.rect_flat.contains_key(&param) {
                    let used = io.ps_input_cntl[..io.ps_inputs() as usize]
                        .iter()
                        .map(|v| (v & 31) + 1)
                        .max()
                        .unwrap_or(0);
                    let location = used * 3 + 2 + self.rect_flat.len() as u32;
                    if location >= 16 {
                        return Err(AbiError::Unsupported("RECTLIST varying interface limit"));
                    }
                    let var = self.varying(s, self.v4, location, true, false);
                    self.rect_flat.insert(param, var);
                }
            }
        }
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
            for n in 0..count {
                self.params.push(s.global(self.v4, StorageClass::Private));
                if n >= used {
                    continue;
                }
                let mut vars = [0; 3];
                for (k, var) in vars.iter_mut().enumerate() {
                    if !compute {
                        *var = self.varying(s, self.v4, n * 3 + k as u32, true, false);
                    }
                }
                self.corners.push(vars);
            }
            if !compute {
                self.bary[0] = self.varying(s, v2, used * 3, false, false);
                self.bary[1] = self.varying(s, v2, used * 3 + 1, false, true);
            }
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
                    if !self.no_params || self.rectlist {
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
                // This slice admits one effective instance (NUM_INSTANCES 0 or
                // 1); direct and precomputed vertex fetch use instance index 0.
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
        self.address(
            s,
            if self.shader.stage == Stage::Vs {
                64
            } else {
                72
            },
        )
    }
    fn prepare_subroutines(&mut self, addresses: &[u64]) -> R<()> {
        self.set_subroutines(addresses.iter().copied());
        Ok(())
    }
    fn dynamic_subroutines(&self) -> bool {
        true
    }
    fn subroutine_va(&mut self, s: &mut Spv, va: u64) -> R<Word> {
        let slot = self
            .subroutines
            .iter()
            .position(|&v| v == va)
            .ok_or(AbiError::Unsupported("unregistered graphics subroutine"))?;
        let root = self.runtime_root(s)?;
        let off = s.u64c(slot as u64 * 8);
        let wide = s.u64();
        let at = s.add(wide, root, off)?;
        Ok(s.load_u64_at(at)?)
    }
    fn image_parameter(&mut self, s: &mut Spv, site: usize, word: usize, _: u32) -> R<Word> {
        let before: usize = self
            .images
            .range(..site)
            .map(|(_, b)| b.parameter_len())
            .sum();
        let record = self
            .images
            .get(&site)
            .ok_or(AbiError::Unsupported("missing image parameter record"))?;
        if word >= record.parameter_len() {
            return Err(AbiError::Unsupported("image parameter extent"));
        }
        let root = self.runtime_root(s)?;
        let offset = s.u64c((self.subroutines.len() * 8 + (before + word) * 4) as u64);
        let wide = s.u64();
        let at = s.add(wide, root, offset)?;
        Ok(s.load_u32_at(at)?)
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
        if self.rectlist && ctl & (1 << 10) == 0 && matches!(i.op, InterpOp::Mov(_)) {
            return Err(AbiError::Unsupported(
                "RECTLIST non-flat VINTRP MOV coefficients",
            ));
        }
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
        if self.rectlist && ctl & (1 << 10) != 0 {
            let var = self.rect_flat[&(ctl & 31)];
            let value = s.load(self.v4, var)?;
            let value =
                s.b.composite_extract(s.t.f32, None, value, [u32::from(i.chan)])?;
            p[0] = s.op1(Op::Bitcast, s.t.u32, value)?;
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
    fn fault(&mut self, s: &mut Spv, f: Fault, offset: usize, when: Word) -> R<()> {
        // fault_stop returns from the guest program to entry's common epilogue.
        // Publish there, before this invocation exits, so other lanes checking
        // loop/call boundaries still eventually observe every fatal fault.
        self.record_fault_detail(s, f, offset, when, None)?;
        self.record(s, f.bit(), when)
    }
    fn fault_value(
        &mut self,
        s: &mut Spv,
        f: Fault,
        offset: usize,
        when: Word,
        value: Word,
    ) -> R<()> {
        self.record_fault_detail(s, f, offset, when, Some(value))?;
        self.record(s, f.bit(), when)
    }
    fn wave_faulted(&mut self, s: &mut Spv) -> R<Word> {
        let p = self.fault_ptr(s)?;
        let scope = s.u32c(Scope::Device as u32);
        let sem = s.u32c(0);
        let value = s.b.atomic_load(s.t.u32, None, p, scope, sem)?;
        // The triangle wrapper may run this lane's program again before the
        // invocation epilogue. A previous local fatal fault must stop its loops.
        let pending = s.load(s.t.u32, self.pending_faults)?;
        let value = s.or(s.t.u32, value, pending)?;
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
        // All normal and fault returns reach entry's common host epilogue.
        Ok(())
    }
    fn entry(&mut self, s: &mut Spv, main: Word) -> R<()> {
        let model = if self.vertex_mode == VertexMode::Precompute {
            ExecutionModel::GLCompute
        } else if self.shader.stage == Stage::Vs {
            ExecutionModel::Vertex
        } else {
            ExecutionModel::Fragment
        };
        let main = if model == ExecutionModel::GLCompute {
            self.precompute_entry(s, main)?
        } else if model == ExecutionModel::Vertex && (!self.no_params || self.rectlist) {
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
            // Publish even when no export occurred, before OpKill can exit.
            self.publish_faults(s)?;
            let live = s.load(s.t.bool, self.exported)?;
            let kill = s.b.id();
            let done = s.b.id();
            s.b.selection_merge(done, SelectionControl::NONE)?;
            s.b.branch_conditional(live, done, kill, [])?;
            s.b.begin_block(Some(kill))?;
            s.b.kill()?;
            s.b.begin_block(Some(done))?;
            if let Some(bits) = self.depth_clear {
                let clear = s.b.constant_bit32(s.t.f32, bits);
                s.store(self.fragdepth, clear)?;
            }
            s.b.ret()?;
            s.b.end_function()?;
            outer
        } else {
            main
        };
        // Resolve each used base-SGPR slot once per host invocation, before
        // any guest code or fetch call. Per-word accesses load no range table.
        let main = if self.buffer_spans.is_empty()
            && !matches!(model, ExecutionModel::Vertex | ExecutionModel::GLCompute)
        {
            main
        } else {
            let void = s.t.void;
            let ty = s.b.type_function(void, []);
            let outer = s.b.begin_function(void, None, FunctionControl::NONE, ty)?;
            s.b.begin_block(None)?;
            let root = if self.buffer_spans.is_empty() {
                0
            } else {
                self.runtime_root(s)?
            };
            let offset = (self.subroutines.len() * 8
                + self
                    .images
                    .values()
                    .map(|b| b.parameter_len() * 4)
                    .sum::<usize>())
            .next_multiple_of(8);
            let wide = s.u64();
            for (&slot, vars) in &self.buffer_spans {
                for (k, &var) in vars.iter().enumerate() {
                    let off = s.u64c((offset + slot as usize * 24 + k * 8) as u64);
                    let at = s.add(wide, root, off)?;
                    let value = s.load_u64_at(at)?;
                    s.store(var, value)?;
                }
            }
            s.b.function_call(void, None, main, [])?;
            if matches!(model, ExecutionModel::Vertex | ExecutionModel::GLCompute) {
                // One publication after all coefficient-corner executions.
                self.publish_faults(s)?;
            }
            s.b.ret()?;
            s.b.end_function()?;
            outer
        };
        s.b.entry_point(model, main, "main", self.interface.clone());
        if model == ExecutionModel::GLCompute {
            s.b.execution_mode(main, ExecutionMode::LocalSize, [64, 1, 1]);
        }
        if model == ExecutionModel::Fragment {
            s.b.execution_mode(main, ExecutionMode::OriginUpperLeft, []);
            if self.depth_clear.is_some() {
                s.b.execution_mode(main, ExecutionMode::DepthReplacing, []);
            }
            if self.depth_before_shader && self.depth_clear.is_none() {
                s.b.execution_mode(main, ExecutionMode::EarlyFragmentTests, []);
            }
        }
        Ok(())
    }
    fn buffer_word(&mut self, s: &mut Spv, va: Word, access: Access, first: u8) -> R<Word> {
        if access == Access::Write {
            return self.mem_word(s, va, access);
        }
        let wide = s.u64();
        let vars = *self.buffer_spans.entry(first).or_insert_with(|| {
            [
                s.global(wide, StorageClass::Private),
                s.global(wide, StorageClass::Private),
                s.global(wide, StorageClass::Private),
            ]
        });
        let lo = s.load(wide, vars[0])?;
        let limit = s.load(wide, vars[1])?;
        let mirror = s.load(wide, vars[2])?;
        s.helper(
            "graphics_buffer_read",
            wide,
            &[(wide, va), (wide, lo), (wide, limit), (wide, mirror)],
            |s, args| {
                let delta = s.sub(wide, args[0], args[1])?;
                let hit = s.cmp(Op::ULessThan, delta, args[2])?;
                let (direct, walk, done) = (s.b.id(), s.b.id(), s.b.id());
                s.b.selection_merge(done, SelectionControl::NONE)?;
                s.b.branch_conditional(hit, direct, walk, [])?;
                s.b.begin_block(Some(direct))?;
                let heap = self.address(s, 0)?;
                let address = s.add(wide, heap, args[3])?;
                let address = s.add(wide, address, delta)?;
                s.b.branch(done)?;
                s.b.begin_block(Some(walk))?;
                let fallback = self.mem_word(s, args[0], Access::Read)?;
                let tail = s.label();
                s.b.branch(done)?;
                s.b.begin_block(Some(done))?;
                Ok::<_, AbiError>(s.b.phi(wide, None, [(address, direct), (fallback, tail)])?)
            },
        )
    }
    fn buffer_block(&mut self, s: &mut Spv, va: Word, bytes: u32, first: u8) -> R<Option<Word>> {
        let wide = s.u64();
        let vars = *self.buffer_spans.entry(first).or_insert_with(|| {
            [
                s.global(wide, StorageClass::Private),
                s.global(wide, StorageClass::Private),
                s.global(wide, StorageClass::Private),
            ]
        });
        let lo = s.load(wide, vars[0])?;
        let limit = s.load(wide, vars[1])?;
        let mirror = s.load(wide, vars[2])?;
        let result = s.helper(
            &format!("graphics_buffer_block_{bytes}"),
            wide,
            &[(wide, va), (wide, lo), (wide, limit), (wide, mirror)],
            |s, p| {
                // limit is the exclusive start limit for a four-byte word.
                // Shrink it for this entire block without unsigned underflow.
                let extra = s.u64c(u64::from(bytes - 4));
                let enough = s.cmp(Op::UGreaterThan, p[2], extra)?;
                let limit = s.sub(wide, p[2], extra)?;
                let delta = s.sub(wide, p[0], p[1])?;
                let inside = s.cmp(Op::ULessThan, delta, limit)?;
                let inside = s.op2(Op::LogicalAnd, s.t.bool, enough, inside)?;
                let heap = self.address(s, 0)?;
                let address = s.add(wide, heap, p[3])?;
                let address = s.add(wide, address, delta)?;
                let head = s.label();
                let (walk, done) = (s.b.id(), s.b.id());
                s.b.selection_merge(done, SelectionControl::NONE)?;
                s.b.branch_conditional(inside, done, walk, [])?;
                s.b.begin_block(Some(walk))?;
                let fallback = s.helper(
                    &format!("graphics_mapped_block_{bytes}"),
                    wide,
                    &[(wide, p[0])],
                    |s, p| self.mapped_block(s, p[0], bytes),
                )?;
                let tail = s.label();
                s.b.branch(done)?;
                s.b.begin_block(Some(done))?;
                Ok::<_, AbiError>(s.b.phi(wide, None, [(address, head), (fallback, tail)])?)
            },
        )?;
        Ok(Some(result))
    }
    fn mem_word(&mut self, s: &mut Spv, va: Word, access: Access) -> R<Word> {
        if access == Access::Write {
            return Err(AbiError::Unsupported("graphics buffer stores"));
        }
        let wide = s.u64();
        s.helper("graphics_mem_read", wide, &[(wide, va)], |s, p| {
            self.mem_read_body(s, p[0])
        })
    }
}
impl GraphicsAbi {
    /// A vector hint on span misses, including fragmented imported buffers.
    /// Consult the authoritative MAP table once for the whole naturally aligned
    /// block. Partial coverage, cross-page loads and any dirty feedback page
    /// retain the ordered word path and its exact first-fault behaviour.
    fn mapped_block(&self, s: &mut Spv, va: Word, bytes: u32) -> R<Word> {
        if bytes > 4096 {
            return Ok(s.u64c(0));
        }
        let root = self.address(s, 0)?;
        let (address, l2, off2) = opgpu_gcn_spirv::mem::map_walk_4k_details(s, root, va)?;
        let wide = s.u64();
        let zero = s.u64c(0);
        let present = s.nz64(l2)?;
        let l2 = s.select(wide, present, l2, root)?;
        let coverage = s.u64c(crate::mirror::COVERAGE_OFFSET as u64);
        let entry = s.add(wide, l2, coverage)?;
        let entry = s.add(wide, entry, off2)?;
        let coverage = s.load_u64_at(entry)?;
        let full = s.cmp(Op::IEqual, coverage, zero)?;
        let low = s.u64c(4095);
        let offset = s.and(wide, va, low)?;
        let last = s.u64c(u64::from(4096 - bytes));
        let within = s.cmp(Op::ULessThanEqual, offset, last)?;
        let feedback = self.address(s, 48)?;
        let clean = crate::feedback::page_clean(s, va, feedback)?;
        let allowed = s.op2(Op::LogicalAnd, s.t.bool, full, within)?;
        let allowed = s.op2(Op::LogicalAnd, s.t.bool, allowed, clean)?;
        Ok(s.select(wide, allowed, address, zero)?)
    }
    /// One shared lookup/coverage/feedback implementation per module. Every
    /// access still invokes it: no MAP or feedback result is cached across
    /// accesses, and the caller retains its existing fault-stop behavior.
    fn mem_read_body(&self, s: &mut Spv, va: Word) -> R<Word> {
        let root = self.address(s, 0)?;
        let (addr, l2, off2) = opgpu_gcn_spirv::mem::map_walk_4k_details(s, root, va)?;
        // Extended L2 second half: per-byte coverage bitmap for partial pages.
        // The ordinary 8d walk is necessary but not sufficient: its READ bit
        // means *some* bytes on this page are readable, not the whole page.
        let u64 = s.u64();
        let zero = s.u64c(0);
        let has_l2 = s.cmp(Op::INotEqual, l2, zero)?;
        // The root also provides safe storage for absent coverage metadata.
        let l2 = s.select(u64, has_l2, l2, root)?;
        let coverage = s.u64c(crate::mirror::COVERAGE_OFFSET as u64);
        let entry2 = s.add(u64, l2, coverage)?;
        let entry2 = s.add(u64, entry2, off2)?;
        let mask = s.load_u64_at(entry2)?;
        let mask = s.select(u64, has_l2, mask, zero)?;
        let full = s.cmp(Op::IEqual, mask, zero)?;
        let safe_mask = s.select(u64, full, root, mask)?;
        let low = s.u64c(4095);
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
        let feedback = self.address(s, 48)?;
        let hit = crate::feedback::hit(s, va, feedback)?;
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
    fn reused_runtime_words_discard_old_parameters_and_table_tail() {
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0x4000,
            rsrc1: 0x002c0000,
            rsrc2: 0,
            user_data: vec![],
        };
        let launch = opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 0, 0).unwrap();
        let mut abi = GraphicsAbi::new(shader, launch, 9, true);
        let mut words = Vec::with_capacity(4096);
        let allocation = words.as_ptr();
        abi.set_subroutines([0x123456789abcdef0, 0xabcdef0123456789].into_iter());
        abi.runtime_words_into(&mut words);
        assert_eq!(
            &words[..4],
            &[0x9abcdef0, 0x12345678, 0x23456789, 0xabcdef01]
        );
        words[4..].fill(u32::MAX);
        abi.set_subroutines([0x55].into_iter());
        abi.runtime_words_into(&mut words);
        assert_eq!(words.as_ptr(), allocation);
        assert_eq!(words.len(), 2 + crate::buffer_ranges::TABLE_WORDS);
        assert_eq!(&words[..2], &[0x55, 0]);
        assert!(words[2..].iter().all(|&v| v == 0));
    }

    #[test]
    fn compilation_key_covers_abi_specialization_and_image_catalogues() {
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0x4000,
            rsrc1: 0x002c0000,
            rsrc2: 0,
            user_data: vec![],
        };
        let launch = opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 0, 0).unwrap();
        let make = || GraphicsAbi::new(shader.clone(), launch.clone(), 9, true);
        let key = make().compilation_key();
        macro_rules! distinct { ($($field:ident = $value:expr),* $(,)?) => { $(
            let mut changed = make(); changed.$field = $value;
            assert_ne!(key, changed.compilation_key(), stringify!($field));
        )* }; }
        distinct! { col_format = 4, no_params = false, depth_before_shader = true, depth_clear = Some(0.75f32.to_bits()) }
        assert_ne!(
            make().with_depth_clear(Some(0.25)).compilation_key(),
            make().with_depth_clear(Some(0.75)).compilation_key()
        );
        assert_eq!(key, make().with_dx_clip(true).compilation_key());
        let mut vs = make();
        vs.shader.stage = Stage::Vs;
        assert_ne!(vs.compilation_key(), {
            let mut v = make().with_dx_clip(true);
            v.shader.stage = Stage::Vs;
            v.compilation_key()
        });
        let mut changed = make();
        changed.shader.stage = Stage::Vs;
        assert_ne!(key, changed.compilation_key());
        // Every ShaderIo register, including all interpolator selectors.
        let zero = opgpu_drawstate::state::ShaderIo {
            vs_out_config: 0,
            pos_format: 0,
            ps_input_ena: 0,
            ps_input_addr: 0,
            ps_in_control: 0,
            baryc_cntl: 0,
            z_format: 0,
            col_format: 0,
            ps_input_cntl: [0; 32],
            primitive_id_en: 0,
        };
        let io_key = make().with_io(zero).compilation_key();
        assert_ne!(key, io_key);
        // Inactive I/O registers do not alter generated code. Active parameter
        // offsets/flat selection and the PS front-face representation still do.
        for field in 0..41 {
            let mut io = zero;
            match field {
                0 => io.vs_out_config = 1,
                1 => io.pos_format = 1,
                2 => io.ps_input_ena = 1,
                3 => io.ps_input_addr = 1,
                4 => io.ps_in_control = 0x10000,
                5 => io.baryc_cntl = 1,
                6 => io.z_format = 1,
                7 => io.col_format = 1,
                8 => io.primitive_id_en = 1,
                _ => io.ps_input_cntl[field - 9] = 1,
            }
            assert_eq!(
                io_key,
                make().with_io(io).compilation_key(),
                "inactive IO {field}"
            );
        }
        let mut active = zero;
        active.ps_in_control = 2;
        let active_key = make().with_io(active).compilation_key();
        for n in 0..2 {
            for bits in [1, 1 << 10] {
                let mut changed = active;
                changed.ps_input_cntl[n] ^= bits;
                assert_ne!(active_key, make().with_io(changed).compilation_key());
            }
        }
        let mut front = zero;
        front.baryc_cntl = 1 << 24;
        assert_ne!(io_key, make().with_io(front).compilation_key());
        let sampler = |words| opgpu_gcn_spirv::image::Sampler::new(words).unwrap();
        let mut a = make();
        a.images.insert(
            3,
            opgpu_gcn_spirv::image::Bindings {
                resources: vec![],
                samplers: vec![sampler([0; 4])],
            },
        );
        assert_ne!(key, a.compilation_key());
        let image_key = a.compilation_key();
        a.images.get_mut(&3).unwrap().samplers[0] = sampler([0, 0, 0x00400000, 0]);
        assert_ne!(image_key, a.compilation_key());
        let raw = [
            0x100,
            10 << 20,
            127 | (63 << 14),
            4 | (5 << 3) | (6 << 6) | (7 << 9) | (14 << 20) | (9 << 28),
            127 << 13,
            0,
            0,
            0,
        ];
        let resource = |words: &[u32]| opgpu_gcn_spirv::image::Resource::new(words).unwrap();
        a.images.get_mut(&3).unwrap().resources.push(resource(&raw));
        let resource_key = a.compilation_key();
        let mut moved = raw;
        moved[0] += 0x80;
        a.images.get_mut(&3).unwrap().resources[0] = resource(&moved);
        assert_eq!(
            resource_key,
            a.compilation_key(),
            "resource relocation is runtime data"
        );
        assert_ne!(a.images[&3].resources[0].words(), &raw);
        let mut resized = moved;
        resized[2] = 63 | (31 << 14);
        a.images.get_mut(&3).unwrap().resources[0] = resource(&resized);
        assert_eq!(
            resource_key,
            a.compilation_key(),
            "dimensions are runtime data"
        );
        let mut numeric = [0, 16 << 12, 1, 0];
        // Preserve the current minification filter when varying only numeric LOD.
        numeric[2] |= 0x00400000;
        a.images.get_mut(&3).unwrap().samplers[0] = sampler(numeric);
        assert_eq!(
            resource_key,
            a.compilation_key(),
            "numeric LOD is runtime data"
        );
        let mut format = resized;
        format[1] |= 2 << 26;
        a.images.get_mut(&3).unwrap().resources[0] = resource(&format);
        assert_ne!(
            resource_key,
            a.compilation_key(),
            "format conversion remains structural"
        );
        a.images.get_mut(&3).unwrap().samplers.push(sampler([0; 4]));
        assert_ne!(image_key, a.compilation_key());
        let binding = a.images.remove(&3).unwrap();
        a.images.insert(4, binding);
        assert_ne!(image_key, a.compilation_key());
    }
    #[test]
    fn single_effective_instance_has_zero_vertex_fetch_instance_inputs() {
        // NUM_INSTANCES 0 and 1 both reach this one-instance ABI. Step rates
        // cannot change instance index 0, including in the export prepass.
        for mode in [VertexMode::Direct, VertexMode::Precompute] {
            let shader = Shader {
                stage: Stage::Vs,
                addr: 0,
                rsrc1: 3 << 24,
                rsrc2: 0,
                user_data: vec![],
            };
            let launch = opgpu_drawstate::launch::vertex(shader.rsrc1, 0, Some(0)).unwrap();
            let mut abi = GraphicsAbi::new(shader, launch, 0, false).with_vertex_mode(mode);
            let mut s = Spv::new();
            let zero = s.u32c(0);
            for n in 1..=3 {
                assert_eq!(abi.initial(&mut s, StateReg::Vgpr(n)).unwrap(), zero);
            }
        }
    }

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

/// Cheap fragment diagnostic retaining every user varying. Consuming their bits
/// prevents the driver from eliminating the colour VS's coefficient exports and
/// its extra corner executions merely because the replacement FS ignores them.
/// This intentionally changes colour and never participates in live execution.
pub fn diagnostic_fragment(original: &[u32]) -> Result<Vec<u32>, String> {
    use opgpu_gcn_spirv::rspirv::{binary::Assemble, dr::load_words};
    fn build(original: &[u32]) -> Result<Vec<u32>, Box<dyn std::error::Error>> {
        let module = load_words(original)?;
        let definitions: std::collections::BTreeMap<_, _> = module
            .types_global_values
            .iter()
            .filter_map(|i| i.result_id.map(|id| (id, i)))
            .collect();
        let locations: std::collections::BTreeMap<_, _> = module.annotations.iter()
            .filter_map(|i| match i.operands.as_slice() {
                [Operand::IdRef(id), Operand::Decoration(Decoration::Location), Operand::LiteralBit32(location)] => Some((*id,*location)),
                _ => None,
            }).collect();
        let mut s = Spv::new();
        let v4 = s.b.type_vector(s.t.f32, 4);
        let output = s.global(v4, StorageClass::Output);
        s.b.decorate(output, Decoration::Location, [Operand::LiteralBit32(0)]);
        let mut interface = vec![output];
        let mut inputs = Vec::new();
        for var in &module.types_global_values {
            if var.class.opcode != Op::Variable
                || var.operands.first() != Some(&Operand::StorageClass(StorageClass::Input))
            {
                continue;
            }
            let id = var.result_id.unwrap();
            let Some(&location) = locations.get(&id) else {
                continue;
            };
            let pointer = definitions[&var.result_type.unwrap()];
            let Operand::IdRef(pointee) = pointer.operands[1] else {
                return Err("diagnostic input pointer".into());
            };
            let ty = definitions[&pointee];
            let (scalar, count) = if ty.class.opcode == Op::TypeVector {
                let [Operand::IdRef(scalar), Operand::LiteralBit32(count)] = ty.operands.as_slice()
                else {
                    return Err("diagnostic input vector".into());
                };
                (*scalar, *count)
            } else {
                (pointee, 1)
            };
            if definitions[&scalar].class.opcode != Op::TypeFloat
                || definitions[&scalar].operands != [Operand::LiteralBit32(32)]
            {
                return Err("diagnostic requires f32 user varyings".into());
            }
            let ty = if count == 1 {
                s.t.f32
            } else {
                s.b.type_vector(s.t.f32, count)
            };
            let input = s.global(ty, StorageClass::Input);
            s.b.decorate(
                input,
                Decoration::Location,
                [Operand::LiteralBit32(location)],
            );
            for annotation in &module.annotations {
                if let [Operand::IdRef(target), Operand::Decoration(decoration)] =
                    annotation.operands.as_slice()
                {
                    if *target == id
                        && matches!(
                            decoration,
                            Decoration::Flat
                                | Decoration::NoPerspective
                                | Decoration::Centroid
                                | Decoration::Sample
                        )
                    {
                        s.b.decorate(input, *decoration, []);
                    }
                }
            }
            inputs.push((input, ty, count));
            interface.push(input);
        }
        let ft = s.b.type_function(s.t.void, []);
        let main =
            s.b.begin_function(s.t.void, None, FunctionControl::NONE, ft)?;
        s.b.begin_block(None)?;
        let mut checksum = s.u32c(0);
        for (input, ty, count) in inputs {
            let loaded = s.load(ty, input)?;
            for component in 0..count {
                let value = if count == 1 {
                    loaded
                } else {
                    s.b.composite_extract(s.t.f32, None, loaded, [component])?
                };
                let bits = s.op1(Op::Bitcast, s.t.u32, value)?;
                checksum = s.xor(s.t.u32, checksum, bits)?;
            }
        }
        let mask = s.u32c(255);
        let low = s.and(s.t.u32, checksum, mask)?;
        let value = s.op1(Op::ConvertUToF, s.t.f32, low)?;
        let scale = s.f32c((1f32 / 255.).to_bits());
        let value = s.op2(Op::FMul, s.t.f32, value, scale)?;
        let one = s.f32c(1f32.to_bits());
        let colour =
            s.b.composite_construct(v4, None, [value, value, value, one])?;
        s.store(output, colour)?;
        s.b.ret()?;
        s.b.end_function()?;
        s.b.entry_point(ExecutionModel::Fragment, main, "main", interface);
        s.b.execution_mode(main, ExecutionMode::OriginUpperLeft, []);
        if module.execution_modes.iter().any(|i| {
            i.operands.get(1) == Some(&Operand::ExecutionMode(ExecutionMode::EarlyFragmentTests))
        }) {
            s.b.execution_mode(main, ExecutionMode::EarlyFragmentTests, []);
        }
        Ok(s.b.module().assemble())
    }
    build(original).map_err(|e| format!("fragment diagnostic: {e}"))
}
