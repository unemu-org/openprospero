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
#[path = "shader_ancillary.rs"]
mod ancillary;
use ancillary::ancillary_layer_only;
#[path = "shader_exports.rs"]
pub(crate) mod exports;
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

// SPI_PS_INPUT_CNTL offsets name parameters independently of their input slot.
// Compact only the stage interface; private VS storage retains hardware indices.
pub(crate) fn parameter_mask(io: &ShaderIo) -> u32 {
    io.ps_input_cntl[..io.ps_inputs().min(32) as usize]
        .iter()
        .fold(0, |mask, ctl| mask | (1 << (ctl & 31)))
}

/// Components required by the corner interface, including location padding and
/// builtins (Position in VS; FragCoord and FrontFacing in PS).
pub(crate) fn varying_components(io: &ShaderIo, rectlist: bool) -> (u32, u32) {
    if io.ps_inputs() == 0 {
        return (4, 5);
    }
    let used = parameter_mask(io).count_ones();
    let flat = if rectlist {
        io.ps_input_cntl[..io.ps_inputs().min(32) as usize]
            .iter()
            .filter(|ctl| **ctl & (1 << 10) != 0)
            .fold(0u32, |mask, ctl| mask | (1 << (ctl & 31)))
            .count_ones()
    } else {
        0
    };
    // Two vec2 barycentrics each consume a Location; their four unused
    // components cover Position, but FragCoord + FrontFacing need five.
    let locations = used * 3 + 2 + flat;
    (locations * 4, locations * 4 + 1)
}

/// Components required by the stored-corner interface (`with_stored_corners`):
/// the two barycentric Locations and one flat Location for the host
/// triangle's first record index, whatever the parameter count.
pub(crate) fn stored_varying_components(io: &ShaderIo) -> (u32, u32) {
    if io.ps_inputs() == 0 {
        return (4, 5);
    }
    (3 * 4, 3 * 4 + 1)
}

/// Bytes of one vertex-prepass record: the position and every parameter up
/// to the highest one the PS reads, 16 bytes each.
pub(crate) fn vertex_record_bytes(io: &ShaderIo) -> usize {
    let used = io.ps_input_cntl[..io.ps_inputs() as usize]
        .iter()
        .map(|v| (v & 31) + 1)
        .max()
        .unwrap_or(0);
    (used as usize + 1) * 16
}

/// Compilation-key flag for the stored-corner route. It hashes nothing when
/// off, so every key without the route keeps its previous hash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StoredCorners(pub(crate) bool);
impl std::hash::Hash for StoredCorners {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        if self.0 {
            state.write_u8(1);
        }
    }
}

/// Compilation-key flag for the render-target layer output of a layered GS copy
/// draw (`GraphicsAbi::with_layer`). It hashes nothing when off, so every key
/// without a layer output keeps its previous hash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LayerOutput(pub(crate) bool);
impl std::hash::Hash for LayerOutput {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        if self.0 {
            state.write_u8(1);
        }
    }
}

/// Compilation-key field of a depth-export draw (`GraphicsAbi::with_depth_export`):
/// whether the draw's pixel shader exports depth (every stage of the draw
/// then masks `NONFINITE_DEPTH_EXPORT` as a refusal), and for the pixel
/// shader the PA_SC_VPORT_ZMIN/ZMAX clamp bits. It hashes nothing when off,
/// so every key without a depth export keeps its previous hash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DepthExport {
    pub(crate) draw: bool,
    pub(crate) range: Option<[u32; 2]>,
}
impl std::hash::Hash for DepthExport {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        if self.draw || self.range.is_some() {
            (self.draw, self.range).hash(state);
        }
    }
}

// Executor refusal bits, separate from the recompiler's program-fault bits.
pub(crate) const LANE_DESCRIPTOR: u32 = 1 << 30;
pub(crate) const NONFINITE_POSITION: u32 = 1 << 31;
pub(crate) const RESIDENT_FEEDBACK: u32 = 1 << 29;
/// A fragment executed some but not all of its MRT exports (S35 MRT): the
/// CB slots it skipped would receive undefined values.
pub(crate) const PARTIAL_MRT_EXPORT: u32 = 1 << 27;
/// A fragment exported a NaN or infinite depth (`exp mrtz`). The admitted
/// depth-export gap (ADR-019 amendment 2026-12-09) covers finite depths only.
pub(crate) const NONFINITE_DEPTH_EXPORT: u32 = 1 << 26;
pub(crate) const REFUSALS: u32 = LANE_DESCRIPTOR
    | NONFINITE_POSITION
    | RESIDENT_FEEDBACK
    | PARTIAL_MRT_EXPORT
    | NONFINITE_DEPTH_EXPORT;
/// Non-fatal: an image coordinate was converted by the float-to-fixed rule
/// (`Diagnostic::ImageCoordinate`). The draw completes; reported once per shader.
pub(crate) const COORDINATE_CONVERTED: u32 = opgpu_vulkan::DIAGNOSTIC_STATUS;
/// Status bits that neither fail nor skip a draw.
pub(crate) const DIAGNOSTICS: u32 = COORDINATE_CONVERTED;

/// Export rounding per CB slot: none (the target stores the export as is).
pub(crate) const EXPORT_ROUND_NONE: u32 = 0;
/// GCN `CB_COLOR*_INFO.ROUND_MODE` = 1 (ROUND_TRUNCATE) into binary16: every
/// carried component is truncated toward zero to a 10-bit mantissa.
pub(crate) const EXPORT_ROUND_HALF_TRUNCATE: u32 = 1;
/// ROUND_TRUNCATE into the unsigned 11/11/10-bit floats of COLOR_10_11_11
/// (R and G 6-bit, B 5-bit mantissas; alpha is not stored).
pub(crate) const EXPORT_ROUND_UFLOAT_11_11_10_TRUNCATE: u32 = 2;

/// Round-toward-zero of an f32 (bits as `u32`) to a binary float with a
/// 5-bit exponent (bias 15, like binary16 and the unsigned 11/10-bit
/// floats) and `mantissa` bits, returned as f32 bits whose value the
/// narrow format represents exactly. Integer operations only, so no host
/// float mode is involved. NaN and infinities pass unchanged; finite
/// magnitudes above the largest finite value become that value (RTZ, the
/// same as Mesa's `_mesa_float_to_half_rtz_slow`, i.e. v_cvt_pkrtz); results
/// below the smallest denormal become a signed zero. The sign is kept:
/// Vulkan converts negative values to zero for unsigned formats.
pub(crate) fn truncate_to_narrow_float(s: &mut Spv, bits: Word, mantissa: u32) -> R<Word> {
    debug_assert!((1..=10).contains(&mantissa));
    let u32t = s.t.u32;
    let sign_mask = s.u32c(0x8000_0000);
    let sign = s.and(u32t, bits, sign_mask)?;
    let mag_mask = s.u32c(0x7fff_ffff);
    let mag = s.and(u32t, bits, mag_mask)?;
    // Biased f32 exponent 113 = 2^-14, the smallest normal of the format:
    // above it the format keeps `mantissa` bits, below it the quantum is
    // fixed at 2^-(14+mantissa), i.e. 136 - mantissa - E low bits go.
    let exponent = {
        let shift = s.u32c(23);
        s.shr(u32t, mag, shift)?
    };
    let min_normal = s.u32c(113);
    let normal = s.cmp(Op::UGreaterThanEqual, exponent, min_normal)?;
    let normal_clear = s.u32c(23 - mantissa);
    let denormal_base = s.u32c(136 - mantissa);
    let denormal_clear = s.sub(u32t, denormal_base, exponent)?;
    let clear = s.select(u32t, normal, normal_clear, denormal_clear)?;
    let all = s.u32c(24);
    let zero = s.cmp(Op::UGreaterThanEqual, clear, all)?;
    let none = s.u32c(0);
    let clear = s.select(u32t, zero, none, clear)?;
    let one = s.u32c(1);
    let low = s.shl(u32t, one, clear)?;
    let low = s.sub(u32t, low, one)?;
    let keep = s.not(u32t, low)?;
    let truncated = s.and(u32t, mag, keep)?;
    let truncated = s.select(u32t, zero, none, truncated)?;
    let max = s.u32c((142 << 23) | (((1 << mantissa) - 1) << (23 - mantissa)));
    let over = s.cmp(Op::UGreaterThanEqual, mag, max)?;
    let truncated = s.select(u32t, over, max, truncated)?;
    let infinity = s.u32c(0x7f80_0000);
    let special = s.cmp(Op::UGreaterThanEqual, mag, infinity)?;
    let result = s.select(u32t, special, mag, truncated)?;
    Ok(s.or(u32t, sign, result)?)
}

/// Number of CB colour slots (`CB_COLOR0..7`).
pub(crate) const COLOUR_SLOTS: usize = 8;

/// CB slot and SPI_SHADER_COL_FORMAT nibble of PS export `mrt{k}`. Exports
/// are compacted: `mrtK` addresses the K-th slot whose format is not
/// SPI_SHADER_ZERO (Mesa ac_nir_lower_ps_late.c get_ps_color_export_target,
/// radeonsi si_shader_llvm_ps.c; slots with format ZERO take no export).
pub(crate) fn mrt_slot(col_format: u32, k: usize) -> Option<(usize, u32)> {
    (0..COLOUR_SLOTS)
        .map(|slot| (slot, (col_format >> (4 * slot)) & 0xf))
        .filter(|(_, nibble)| *nibble != 0)
        .nth(k)
}

/// Name every set status bit. Reserved or otherwise unknown bits retain their
/// exact masks instead of producing an empty or incomplete diagnostic.
pub(crate) fn fault_names(flags: u32) -> Vec<String> {
    let refusals = [
        (PARTIAL_MRT_EXPORT, "PartialMrtExport"),
        (NONFINITE_DEPTH_EXPORT, "NonfiniteDepthExport"),
        (COORDINATE_CONVERTED, "ImageCoordinateConverted"),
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
    /// Corner parameters come from the vertex-prepass records, not from the
    /// varying interface (`with_stored_corners`).
    stored_corners: bool,
    /// Layered GS copy draw (`with_layer`): the VS `exp pos1` Z is the
    /// render-target array index; a PS that reads ANCILLARY gets that index.
    layer: bool,
    /// The `BuiltIn Layer` output when `layer` is set.
    layer_output: Word,
    /// The PS `BuiltIn Layer` input when `layer` is set and `ancillary_layer` holds.
    layer_input: Word,
    /// The PS reads only the render-target index bits of its ANCILLARY VGPR
    /// (`ancillary_layer_only`, decided in `prepare_program`).
    ancillary_layer: bool,
    /// Flat u32 varying of the stored-corner route: the record index of the
    /// host triangle's first corner.
    triangle: Word,
    /// VS of a draw with more than one instance: `VGT_INSTANCE_STEP_RATE_0/1`
    /// for the `v1`/`v2` step-rate inputs (1 where the launch does not load
    /// that VGPR). None: one effective instance, every instance input is 0.
    instancing: Option<[u32; 2]>,
    /// The `InstanceIndex` input of an instanced vertex module (0 otherwise).
    instance: Word,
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
    /// A pixel depth export (`exp mrtz`) and its PA_SC_VPORT_ZMIN/ZMAX clamp,
    /// as f32 bits (`with_depth_export`). Pixel shader only.
    depth_export: Option<[u32; 2]>,
    /// The draw's pixel shader exports depth (`with_depth_export`), for every
    /// stage: all stages of a draw share its fault word, so each one treats
    /// `NONFINITE_DEPTH_EXPORT` as a refusal, not as a fatal fault.
    depth_export_draw: bool,
    /// Per CB slot (one nibble each, like SPI_SHADER_COL_FORMAT): the GCN
    /// CB conversion the pixel export performs in the shader, so the host
    /// attachment stores the value exactly. See `EXPORT_ROUND_*`.
    export_rounding: u32,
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
    shader_resource_min_lod: bool,
    native_reasons: NativeReasons,
    native_variables: std::collections::BTreeMap<u32, (Word, Word)>,
    /// Main-program scalar loads descriptor discovery read in full for this draw
    /// ([`HostAbi::scalar_load_mapped`]).
    scalar_loads: std::collections::BTreeSet<usize>,
    subroutines: Vec<u64>,
    exported: Word,
    /// MRT shaders (any CB slot above 0 has an export format): one output
    /// per slot at Location = slot (slot 0 is `output`), the slots whose
    /// export sites were compiled, and a private bit set of executed ones.
    mrt_outputs: [Word; COLOUR_SLOTS],
    mrt_sites: u32,
    mrt_written: Word,
    checked_exports: u16,
    pub(crate) export_checks: Option<exports::ExportChecks>,
    counted_exports: u16,
    /// A VS whose program writes EXEC: every parameter export checks per
    /// lane that the lane is in EXEC (S35 exports). Set from `export_checks`.
    parameter_lanes: bool,
    export_counts: [Word; 9],
    export_seen: [Word; 9],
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
    stored_corners: StoredCorners,
    instancing: Instancing,
    layer: LayerOutput,
    rectlist: bool,
    rect_last: bool,
    io: Option<Vec<u32>>,
    dx_clip: bool,
    depth_before_shader: bool,
    depth_clear: Option<u32>,
    depth_export: DepthExport,
    export_rounding: u32,
    images: Vec<(usize, Vec<Vec<u32>>, Vec<Vec<u32>>)>,
    /// Admission of a per-lane SCC branch depends on these proofs.
    scalar_loads: ScalarLoadProofs,
}
/// The scalar-load proofs of a key. Hashes nothing when empty, so draws without a
/// per-lane SCC branch keep their historical fingerprints.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ScalarLoadProofs(Vec<usize>);
impl std::hash::Hash for ScalarLoadProofs {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        if !self.0.is_empty() {
            self.0.hash(h);
        }
    }
}
/// The instancing specialization of an [`AbiKey`]. A single-instance key
/// hashes nothing for it, so single-instance fingerprints (diagnostic hashes
/// of the key) keep their pre-instancing values; equality still compares it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Instancing(pub Option<[u32; 2]>);
impl std::hash::Hash for Instancing {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        if let Some(rates) = self.0 {
            rates.hash(state);
        }
    }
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
            // The prepass module is the same for both routes.
            stored_corners: StoredCorners(
                self.stored_corners && self.vertex_mode != VertexMode::Precompute,
            ),
            instancing: Instancing(if self.shader.stage == Stage::Vs {
                self.instancing
            } else {
                None
            }),
            layer: LayerOutput(self.layer),
            rectlist: self.rectlist,
            rect_last: self.rect_last,
            dx_clip: self.shader.stage == Stage::Vs && self.dx_clip,
            depth_before_shader: self.shader.stage == Stage::Ps && self.depth_before_shader,
            depth_clear: self.depth_clear,
            depth_export: DepthExport {
                draw: self.depth_export_draw,
                range: self.depth_export,
            },
            export_rounding: if self.shader.stage == Stage::Ps {
                self.export_rounding
            } else {
                0
            },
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
            scalar_loads: ScalarLoadProofs(self.scalar_loads.iter().copied().collect()),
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
        if self.depth_export_draw {
            // Only depth-export draws carry this field.
            fields.insert("depth_export", key_fingerprint(&self.depth_export));
        }
        if let Some(rates) = self.instancing {
            // Only instanced draws carry this field: single-instance maps are unchanged.
            fields.insert("instancing", key_fingerprint(&rates));
        }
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

    /// MRT targets a zero-enable PS completion export may name: mrt0, and in
    /// an MRT shader every compacted slot with an export format. An export
    /// past them keeps the "export target" refusal.
    fn completion_target(&self, target: ExportTarget) -> bool {
        match target {
            ExportTarget::Mrt(0) => true,
            ExportTarget::Mrt(k) => {
                self.is_mrt() && mrt_slot(self.col_format, usize::from(k)).is_some()
            }
            _ => false,
        }
    }

    /// A pixel shader whose SPI_SHADER_COL_FORMAT gives any slot above 0 an
    /// export format. Single-slot shaders keep their exact module.
    fn is_mrt(&self) -> bool {
        self.shader.stage == Stage::Ps
            && self.vertex_mode != VertexMode::Precompute
            && self.col_format >> 4 != 0
    }

    pub fn new(shader: Shader, launch: Launch, col_format: u32, no_params: bool) -> Self {
        Self {
            shape: Default::default(),
            shader,
            launch,
            col_format,
            no_params,
            vertex_mode: VertexMode::Direct,
            stored_corners: false,
            layer: false,
            layer_output: 0,
            layer_input: 0,
            ancillary_layer: false,
            triangle: 0,
            instancing: None,
            instance: 0,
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
            depth_export: None,
            depth_export_draw: false,
            export_rounding: 0,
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
            shader_resource_min_lod: false,
            native_images: Default::default(),
            native_reasons: Default::default(),
            native_variables: Default::default(),
            scalar_loads: Default::default(),
            subroutines: Vec::new(),
            exported: 0,
            mrt_outputs: [0; COLOUR_SLOTS],
            mrt_sites: 0,
            mrt_written: 0,
            checked_exports: 0,
            export_checks: None,
            counted_exports: 0,
            parameter_lanes: false,
            export_counts: [0; 9],
            export_seen: [0; 9],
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
    /// Exact interpolation without the per-corner varyings: the VS runs on
    /// the vertex prepass (`VertexMode::Cached`) and passes only the
    /// barycentrics and its triangle's first record index; the PS reads the
    /// three corner records the cached VS would have passed. For draws whose
    /// corner interface exceeds the device's varying limits.
    pub fn with_stored_corners(mut self, enabled: bool) -> Self {
        self.stored_corners = enabled;
        self
    }
    /// Layered GS copy draw (S35, `draw_gs.rs`): the VS writes `exp pos1` Z, the
    /// render-target array index of GFX6-8 (Mesa `ac_nir_export_position`: the
    /// misc vector is point size, edge flag, layer, viewport index), as an integer
    /// to `BuiltIn Layer` (`SPV_EXT_shader_viewport_index_layer`); the caller
    /// admits only the direct vertex route. A PS that loads ANCILLARY reads the
    /// same index as its `BuiltIn Layer` input (`docs/research/s35-ps-ancillary.md`);
    /// every other PS ignores the flag.
    pub fn with_layer(mut self, enabled: bool) -> Self {
        self.layer = enabled
            && match self.shader.stage {
                Stage::Vs => true,
                Stage::Ps => self.launch.vgprs.iter().any(|(_, i)| {
                    matches!(
                        i,
                        VgprInput::Ps {
                            input: PsInput::Ancillary,
                            ..
                        }
                    )
                }),
                _ => false,
            };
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
    /// A pixel shader depth export (`exp mrtz`, ADR-019 amendment 2026-12-09
    /// "pixel-shader depth export into 16-bit depth"): the export writes
    /// `FragDepth` with the depth-replacing mode, clamped to
    /// `[zmin, zmax]` (PA_SC_VPORT_ZMIN_0/ZMAX_0) as the DB does. Draw
    /// admission (`draw.rs`, `validate_depth_export` and
    /// `depth_export_proof`) decides the subset: 32_R, late Z, one export on
    /// every path, no EXEC write, a clamp range inside the host viewport's.
    /// Set it on every stage of such a draw: they share the draw's fault
    /// word, and a stage without it would read the pixel shader's
    /// `NONFINITE_DEPTH_EXPORT` refusal as a fatal fault (`wave_faulted`).
    pub fn with_depth_export(mut self, range: Option<(f32, f32)>) -> Self {
        self.depth_export_draw = range.is_some();
        self.depth_export = range
            .filter(|_| self.shader.stage == Stage::Ps)
            .map(|(lo, hi)| [lo.to_bits(), hi.to_bits()]);
        self
    }
    /// GCN CB conversion of pixel exports per slot (`EXPORT_ROUND_*`
    /// nibbles); admission (draw_colour.rs) decides it. Zero for every
    /// target that stores the exported value unchanged (RGBA8 included).
    pub fn with_export_rounding(mut self, rounding: u32) -> Self {
        self.export_rounding = if self.shader.stage == Stage::Ps {
            rounding
        } else {
            0
        };
        self
    }
    pub fn with_images(
        mut self,
        images: std::collections::BTreeMap<usize, opgpu_gcn_spirv::image::Bindings>,
    ) -> Self {
        self.images = images;
        self
    }
    /// Scalar loads (main-program dword offsets) whose every word this draw's
    /// descriptor discovery read at the address every wave computes.
    pub fn with_scalar_loads(mut self, loads: std::collections::BTreeSet<usize>) -> Self {
        self.scalar_loads = loads;
        self
    }
    pub fn with_shader_resource_min_lod(mut self, enabled: bool) -> Self {
        self.shader_resource_min_lod = enabled;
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
    /// `exp mrtz` under `with_depth_export` (32_R: X is the depth). Draw
    /// admission proves one such export on every path of a program without
    /// EXEC writes, so every fragment the guest keeps writes `FragDepth` here.
    /// The DB clamps the exported depth to PA_SC_VPORT_ZMIN/ZMAX; the host
    /// then converts it to the attachment format (Z_16: the accepted gap of
    /// at most one UNORM16 code). A NaN or infinite depth refuses the draw.
    fn export_depth(&mut self, s: &mut Spv, e: &ExportSite, x: Word, live: Word) -> R<()> {
        let Some([zmin, zmax]) = self.depth_export else {
            return Err(AbiError::Unsupported("export target"));
        };
        if e.compr || e.en & 1 == 0 || e.done {
            return Err(AbiError::Unsupported("partial depth export"));
        }
        let z = s.op1(Op::Bitcast, s.t.f32, x)?;
        let finite = self.finite(s, z)?;
        let bad = s.op1(Op::LogicalNot, s.t.bool, finite)?;
        let bad = s.op2(Op::LogicalAnd, s.t.bool, live, bad)?;
        self.record(s, NONFINITE_DEPTH_EXPORT, bad)?;
        let lo = s.b.constant_bit32(s.t.f32, zmin);
        let hi = s.b.constant_bit32(s.t.f32, zmax);
        // GLSL.std.450 FClamp (43) is min(max(z, lo), hi) for finite z.
        let clamped = s.b.ext_inst(
            s.t.f32,
            None,
            s.glsl,
            43,
            [Operand::IdRef(z), Operand::IdRef(lo), Operand::IdRef(hi)],
        )?;
        // A defined value for a refused invocation.
        let depth = s.select(s.t.f32, finite, clamped, lo)?;
        if e.vm {
            // VM on the depth export: the valid mask is EXEC here, as for a
            // completion export.
            let exported = s.load(s.t.bool, self.exported)?;
            let valid = s.op2(Op::LogicalAnd, s.t.bool, exported, live)?;
            s.store(self.exported, valid)?;
        }
        let yes = s.b.id();
        let merge = s.b.id();
        s.b.selection_merge(merge, SelectionControl::NONE)?;
        s.b.branch_conditional(live, yes, merge, [])?;
        s.b.begin_block(Some(yes))?;
        s.store(self.fragdepth, depth)?;
        s.b.branch(merge)?;
        s.b.begin_block(Some(merge))?;
        Ok(())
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
    /// The ANCILLARY VGPR of a PS that reads only its render-target index
    /// (`ancillary::ancillary_layer_only`): the layer in bits [26:16] of a layered
    /// GS copy draw, the host `Layer` input. The other bits are never observed.
    fn ancillary(&mut self, s: &mut Spv) -> R<Word> {
        if !self.ancillary_layer {
            return Err(AbiError::Unsupported("PS system input (ANCILLARY)"));
        }
        if !self.layer {
            return Err(AbiError::Unsupported(
                "PS system input (ANCILLARY) outside a layered draw",
            ));
        }
        let layer = s.load(s.t.i32, self.layer_input)?;
        let layer = s.op1(Op::Bitcast, s.t.u32, layer)?;
        let k16 = s.u32c(16);
        Ok(s.shl(s.t.u32, layer, k16)?)
    }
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
        if self.stored_corners {
            // The corner loop below selects this corner's own record; the PS
            // reads all three records' parameters itself.
            self.load_cached_position(s, vi)?;
            self.corner_barycentrics(s, corner)?;
            // The PS has no instance index: pass the flat record index of
            // this instance's corner 0 (instance * count + first).
            let first = self.instance_record(s, first)?;
            s.store(self.triangle, first)?;
            s.b.ret()?;
            s.b.end_function()?;
            return Ok(outer);
        }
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
                if vars[corner] != 0 {
                    let value = s.load(self.v4, *param)?;
                    s.store(vars[corner], value)?;
                }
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
        self.corner_barycentrics(s, corner)?;
        s.b.ret()?;
        s.b.end_function()?;
        Ok(outer)
    }
    /// Corner 0, 1, 2 of the host triangle gets barycentrics (0,0), (1,0), (0,1).
    fn corner_barycentrics(&self, s: &mut Spv, corner: Word) -> R<()> {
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
        Ok(())
    }
}
impl HostAbi for GraphicsAbi {
    fn shader_resource_min_lod(&self) -> bool {
        self.shader_resource_min_lod
    }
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
    fn native_image_dref(&self, site: usize, resource: usize, sampler: usize) -> bool {
        self.native_images
            .get(&(site, resource, sampler))
            .is_some_and(|(_, kind)| *kind == opgpu_gcn_spirv::image::SampleType::NativeDepth)
    }
    fn native_image_hardware(&self, site: usize, resource: usize, sampler: usize) -> bool {
        use opgpu_gcn_spirv::image::SampleType;
        self.native_images
            .get(&(site, resource, sampler))
            .is_some_and(|(_, kind)| {
                matches!(
                    kind,
                    SampleType::NativeDepth
                        | SampleType::NativeFloat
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
        if self.stored_corners
            && (self.no_params
                || (self.shader.stage == Stage::Vs && self.vertex_mode == VertexMode::Direct))
        {
            return Err(AbiError::Unsupported(
                "stored corners require parameters and the vertex prepass",
            ));
        }
        self.triangle = 0;
        self.interface.clear();
        self.buffer_spans.clear();
        let zero = s.u32c(0);
        self.pending_faults = s.global_init(s.t.u32, StorageClass::Private, zero);
        self.export_counts = std::array::from_fn(|k| {
            if self.counted_exports & (1 << k) != 0 {
                s.global_init(s.t.u32, StorageClass::Private, zero)
            } else {
                0
            }
        });
        self.export_seen = std::array::from_fn(|k| {
            if (self.checked_exports & !self.counted_exports) & (1 << k) != 0 {
                let no = s.boolc(false);
                s.global_init(s.t.bool, StorageClass::Private, no)
            } else {
                0
            }
        });
        self.native_variables.clear();
        for (&(site, resource, _), &(binding, kind)) in &self.native_images {
            if self.native_variables.contains_key(&binding) {
                continue;
            }
            // Arrays, cubes and volumes declare their view type (S35 batch 5);
            // every other binding keeps the plain 2D declaration.
            let dim = self
                .images
                .get(&site)
                .and_then(|b| b.resources.get(resource))
                .map_or(opgpu_gcn_spirv::image::ViewDim::D2, |r| {
                    opgpu_gcn_spirv::image::view_shape(r).dim
                });
            use opgpu_gcn_spirv::image::SampleType;
            let scalar = match kind {
                SampleType::NativeDepth
                | SampleType::Float
                | SampleType::FloatBounded
                | SampleType::NativeFloat
                | SampleType::CompactNativeFloat => s.t.f32,
                SampleType::Uint | SampleType::Raw | SampleType::NativeUint => s.t.u32,
                SampleType::Sint | SampleType::NativeSint => s.t.i32,
            };
            let image = if kind == SampleType::NativeDepth {
                s.b.type_image(
                    s.t.f32,
                    // A 16-bit depth cube compare (shaped.rs depth16_cube_compare).
                    if dim == opgpu_gcn_spirv::image::ViewDim::Cube {
                        opgpu_gcn_spirv::rspirv::spirv::Dim::DimCube
                    } else {
                        opgpu_gcn_spirv::rspirv::spirv::Dim::Dim2D
                    },
                    1,
                    0,
                    0,
                    1,
                    opgpu_gcn_spirv::rspirv::spirv::ImageFormat::Unknown,
                    None,
                )
            } else {
                opgpu_gcn_spirv::image::view_image_type(s, scalar, dim)
            };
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
        self.mrt_outputs = [0; COLOUR_SLOTS];
        self.mrt_sites = 0;
        self.mrt_written = 0;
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
        if self.shader.stage == Stage::Ps && self.checked_exports != 0 && self.helper == 0 {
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
            self.instance = 0;
            if self.instancing.is_some() && !compute {
                self.instance = s.global(s.t.i32, StorageClass::Input);
                s.b.decorate(
                    self.instance,
                    Decoration::BuiltIn,
                    [Operand::BuiltIn(BuiltIn::InstanceIndex)],
                );
                self.interface.push(self.instance);
            }
            self.layer_output = 0;
            if self.layer {
                if self.vertex_mode != VertexMode::Direct || self.stored_corners {
                    return Err(AbiError::Unsupported("layer output vertex route"));
                }
                // Vulkan VK_EXT_shader_viewport_index_layer (also promoted to the
                // 1.2 shaderOutputLayer feature): Layer from a vertex shader.
                s.b.extension("SPV_EXT_shader_viewport_index_layer");
                s.b.capability(Capability::ShaderViewportIndexLayerEXT);
                self.layer_output = s.global(s.t.i32, StorageClass::Output);
                s.b.decorate(
                    self.layer_output,
                    Decoration::BuiltIn,
                    [Operand::BuiltIn(BuiltIn::Layer)],
                );
                self.interface.push(self.layer_output);
            }
        } else {
            if self.depth_clear.is_some() && self.depth_export.is_some() {
                return Err(AbiError::Unsupported("depth export with a depth clear"));
            }
            if self.depth_clear.is_some() || self.depth_export.is_some() {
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
            self.layer_input = 0;
            if self.layer && self.ancillary_layer {
                // Fragment `Layer` input: the layer of the primitive, which the copy
                // VS writes (`with_layer`). The capability of the VS output also
                // enables the builtin here, without `Geometry`.
                s.b.extension("SPV_EXT_shader_viewport_index_layer");
                s.b.capability(Capability::ShaderViewportIndexLayerEXT);
                self.layer_input = s.global(s.t.i32, StorageClass::Input);
                s.b.decorate(
                    self.layer_input,
                    Decoration::BuiltIn,
                    [Operand::BuiltIn(BuiltIn::Layer)],
                );
                s.b.decorate(self.layer_input, Decoration::Flat, []);
                self.interface.push(self.layer_input);
            }
            s.b.decorate(
                self.output,
                Decoration::Location,
                [Operand::LiteralBit32(0)],
            );
            if self.is_mrt() {
                self.mrt_outputs[0] = self.output;
                for slot in 1..COLOUR_SLOTS {
                    if (self.col_format >> (4 * slot)) & 0xf == 0 {
                        continue;
                    }
                    let out = s.global(self.v4, StorageClass::Output);
                    s.b.decorate(
                        out,
                        Decoration::Location,
                        [Operand::LiteralBit32(slot as u32)],
                    );
                    self.interface.push(out);
                    self.mrt_outputs[slot] = out;
                }
                self.mrt_written = s.global(s.t.u32, StorageClass::Private);
            }
        }
        self.params.clear();
        self.corners.clear();
        self.rect_flat.clear();
        if self.shader.stage == Stage::Vs {
            self.corner_vertex = s.global(s.t.u32, StorageClass::Private);
        }
        if self.io.is_some_and(|io| io.ps_inputs() > 32) {
            return Err(AbiError::Unsupported("graphics parameter allocation"));
        }
        // Stored corners read RECTLIST flat parameters from the provoking record.
        if self.rectlist && !compute && !self.stored_corners {
            let io = self.io.unwrap();
            for ctl in &io.ps_input_cntl[..io.ps_inputs() as usize] {
                let param = ctl & 31;
                if ctl & (1 << 10) != 0 && !self.rect_flat.contains_key(&param) {
                    let used = parameter_mask(&io).count_ones();
                    let location = used * 3 + 2 + self.rect_flat.len() as u32;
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
            // Only distinct parameters consumed by the PS cross the stage boundary.
            let mask = parameter_mask(io);
            let used = mask.count_ones();
            let last = 32 - mask.leading_zeros();
            let mut location = 0;
            let v2 = s.b.type_vector(s.t.f32, 2);
            for n in 0..count {
                self.params.push(s.global(self.v4, StorageClass::Private));
                if n >= last {
                    continue;
                }
                let mut vars = [0; 3];
                if mask & (1 << n) != 0 {
                    for (k, var) in vars.iter_mut().enumerate() {
                        if !compute && !self.stored_corners {
                            *var = self.varying(s, self.v4, location * 3 + k as u32, true, false);
                        }
                    }
                    location += 1;
                }
                self.corners.push(vars);
            }
            if !compute && self.stored_corners {
                // All three host vertices of a triangle write the same index,
                // so the provoking-vertex convention cannot change it.
                self.bary[0] = self.varying(s, v2, 0, false, false);
                self.bary[1] = self.varying(s, v2, 1, false, true);
                self.triangle = self.varying(s, s.t.u32, 2, true, false);
            } else if !compute {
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
                    if *input == PsInput::Ancillary {
                        return self.ancillary(s);
                    }
                    if matches!(input, PsInput::PosXFloat | PsInput::PosYFloat) {
                        let v = s.load(self.v4, self.fragcoord)?;
                        let component = u32::from(*input == PsInput::PosYFloat);
                        let value = s.b.composite_extract(s.t.f32, None, v, [component])?;
                        return Ok(s.op1(Op::Bitcast, s.t.u32, value)?);
                    }
                    // POS_Z_FLOAT is the window depth interpolated linearly in
                    // screen space, Vulkan's FragCoord.z. POS_W_FLOAT is the
                    // perspective-interpolated clip W itself, not 1/W: Mesa loads
                    // that VGPR as load_frag_coord_w_rcp and takes rcp for
                    // gl_FragCoord.w, while Vulkan's FragCoord.w is 1/W.
                    // validate_state admits only the exact subset (pixel centre,
                    // no depth bias, host viewport depth scale equal to the
                    // guest's); docs/research/s35-ps-pos-zw.md.
                    if matches!(input, PsInput::PosZFloat | PsInput::PosWFloat) {
                        let v = s.load(self.v4, self.fragcoord)?;
                        let w = *input == PsInput::PosWFloat;
                        let value =
                            s.b.composite_extract(s.t.f32, None, v, [if w { 3 } else { 2 }])?;
                        let value = if w {
                            let one = s.b.constant_bit32(s.t.f32, 1f32.to_bits());
                            s.op2(Op::FDiv, s.t.f32, one, value)?
                        } else {
                            value
                        };
                        return Ok(s.op1(Op::Bitcast, s.t.u32, value)?);
                    }
                    if self.no_params {
                        return Err(AbiError::Undefined(r));
                    }
                    let slot = match input {
                        PsInput::PerspCenter | PsInput::PerspCentroid => 0,
                        PsInput::LinearCenter | PsInput::LinearCentroid => 1,
                        // Named per SPI_PS_INPUT_ENA group: the bare message did
                        // not say which input a title reads (S35 ln25).
                        other => {
                            return Err(AbiError::Unsupported(match other {
                                PsInput::PerspSample => "PS system input (PERSP_SAMPLE)",
                                PsInput::PerspPullModel => "PS system input (PERSP_PULL_MODEL)",
                                PsInput::LinearSample => "PS system input (LINEAR_SAMPLE)",
                                PsInput::LineStippleTex => "PS system input (LINE_STIPPLE_TEX)",
                                PsInput::Ancillary => "PS system input (ANCILLARY)",
                                PsInput::SampleCoverage => "PS system input (SAMPLE_COVERAGE)",
                                PsInput::PosFixedPt => "PS system input (POS_FIXED_PT)",
                                _ => "PS system input",
                            }))
                        }
                    };
                    let v2 = s.b.type_vector(s.t.f32, 2);
                    let v = s.load(v2, self.bary[slot])?;
                    let v =
                        s.b.composite_extract(s.t.f32, None, v, [u32::from(*component)])?;
                    Ok(s.op1(Op::Bitcast, s.t.u32, v)?)
                }
                // One effective instance (NUM_INSTANCES 0 or 1): every
                // instance input is 0, in direct and precomputed vertex fetch.
                // Instanced draws read the host instance (shader_vertex.rs).
                Some(
                    input @ (VgprInput::InstanceId
                    | VgprInput::InstanceIdStepRate0
                    | VgprInput::InstanceIdStepRate1),
                ) => match self.instancing {
                    None => Ok(s.u32c(0)),
                    Some(rates) => self.instance_input(s, *input, rates),
                },
                _ => Err(AbiError::Undefined(r)),
            },
            _ => Err(AbiError::Undefined(r)),
        }
    }
    // Image PSs use native per-invocation predicate bits. Every other stage and
    // buffer-only PSs use bit 0 for every invocation: the mask gate (images, or
    // `draw::buffer_exec_proof` for buffer-only EXEC use) forbids lane-selection
    // values and whole-wave observations, so only each invocation's own bit is
    // read. Neither path assumes a wave64 subgroup.
    fn lane(&mut self, s: &mut Spv) -> R<Word> {
        if self.subgroup_lane != 0 {
            return Ok(s.load(s.t.u32, self.subgroup_lane)?);
        }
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
        self.address(
            s,
            if self.shader.stage == Stage::Vs {
                64
            } else {
                72
            },
        )
    }
    fn prepare_program(
        &mut self,
        program: &opgpu_gcn::cfg::Program,
        subs: &std::collections::BTreeMap<u64, opgpu_gcn::cfg::Program>,
    ) -> R<()> {
        self.prepare_export_checks(program, subs);
        self.ancillary_layer = self.shader.stage == Stage::Ps
            && self.launch.vgprs.iter().any(|(v, i)| {
                matches!(
                    i,
                    VgprInput::Ps {
                        input: PsInput::Ancillary,
                        ..
                    }
                ) && ancillary_layer_only(program, *v)
            });
        Ok(())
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
    fn image_parameter_root(&mut self, s: &mut Spv) -> R<Option<Word>> {
        Ok(Some(self.runtime_root(s)?))
    }
    fn diagnostic(
        &mut self,
        s: &mut Spv,
        kind: opgpu_gcn_spirv::abi::Diagnostic,
        _: usize,
        when: Word,
    ) -> R<()> {
        match kind {
            opgpu_gcn_spirv::abi::Diagnostic::ImageCoordinate => {
                self.record(s, COORDINATE_CONVERTED, when)
            }
        }
    }
    fn image_parameter_indexed(
        &mut self,
        s: &mut Spv,
        root: Option<Word>,
        site: usize,
        word: usize,
        index: Word,
        stride: usize,
        values: &[u32],
    ) -> R<Word> {
        let before: usize = self
            .images
            .range(..site)
            .map(|(_, b)| b.parameter_len())
            .sum();
        let record = self
            .images
            .get(&site)
            .ok_or(AbiError::Unsupported("missing image parameter record"))?;
        if values.is_empty() || word + (values.len() - 1) * stride >= record.parameter_len() {
            return Err(AbiError::Unsupported("image parameter extent"));
        }
        let root = match root {
            Some(root) => root,
            None => self.runtime_root(s)?,
        };
        let wide = s.u64();
        let first = s.u64c((self.subroutines.len() * 8 + (before + word) * 4) as u64);
        let index = s.op1(Op::UConvert, wide, index)?;
        let stride = s.u64c((stride * 4) as u64);
        let offset = s.op2(Op::IMul, wide, index, stride)?;
        let at = s.add(wide, root, first)?;
        let at = s.add(wide, at, offset)?;
        Ok(s.load_u32_at(at)?)
    }
    fn image_parameter(
        &mut self,
        s: &mut Spv,
        root: Option<Word>,
        site: usize,
        word: usize,
        _: u32,
    ) -> R<Word> {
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
        let root = match root {
            Some(root) => root,
            None => self.runtime_root(s)?,
        };
        let offset = s.u64c((self.subroutines.len() * 8 + (before + word) * 4) as u64);
        let wide = s.u64();
        let at = s.add(wide, root, offset)?;
        Ok(s.load_u32_at(at)?)
    }
    fn export(&mut self, s: &mut Spv, e: &ExportSite, data: [Word; 4], live: Word) -> R<()> {
        if self.shader.stage == Stage::Ps
            && (e.target == ExportTarget::Null || (e.en == 0 && self.completion_target(e.target)))
        {
            // A NULL/zero-enable completion sends no color. VM updates the final
            // valid mask, including the all-dead kill/discard completion. DONE
            // marks the final export; scalar instructions continue to endpgm.
            // The PS4 compiler's kill exit (`s_mov_b64 exec, 0; exp mrtK off,
            // off, off, off compr done vm; s_endpgm`) names the first-exported
            // formatted slot K, not mrt0 (S35 exports); GCN3 ISA 11.1: EN=0
            // exports no VSRC, so K receives no data either way.
            if e.vm {
                let exported = s.load(s.t.bool, self.exported)?;
                let valid = s.op2(Op::LogicalAnd, s.t.bool, exported, live)?;
                s.store(self.exported, valid)?;
            }
            return Ok(());
        }
        if self.shader.stage == Stage::Ps && e.target == ExportTarget::MrtZ {
            return self.export_depth(s, e, data[0], live);
        }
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
            if self.parameter_lanes {
                // Draw admission proves this export runs once on every path
                // (`exports::parameter_exports_once`); EXEC may still have
                // dropped the lane, and the PA would then read a parameter
                // this vertex never wrote. Fail the draw by name instead.
                let dead = s.op1(Op::LogicalNot, s.t.bool, live)?;
                let target = s.u32c(exports::PARAM_FAULT_TARGET + u32::from(n));
                self.fault_value(s, Fault::MissingExport, e.offset, dead, target)?;
            }
            let mut values = [0; 4];
            for (v, bits) in values.iter_mut().zip(data) {
                *v = s.op1(Op::Bitcast, s.t.f32, bits)?;
            }
            let value = s.b.composite_construct(self.v4, None, values)?;
            s.store(dest, value)?;
            return Ok(());
        }
        // A layered GS copy draw (`with_layer`): the PA reads only POS1.z, the
        // render-target array index, as an integer (Mesa ac_nir_export_position,
        // GFX6-8). Admission (draw.rs validate_raster) admits exactly
        // USE_VTX_RENDER_TARGET_INDX with the misc vector, so X, Y and W have no
        // consumer. The CPU copy-shader run (gs.rs CopyLayers) refuses the same
        // partial or compressed export before the draw.
        if self.layer && e.target == ExportTarget::Pos(1) {
            if e.compr || e.en & 4 == 0 {
                return Err(AbiError::Unsupported("layer export without POS1.z"));
            }
            let layer = s.op1(Op::Bitcast, s.t.i32, data[2])?;
            let yes = s.b.id();
            let merge = s.b.id();
            s.b.selection_merge(merge, SelectionControl::NONE)?;
            s.b.branch_conditional(live, yes, merge, [])?;
            s.b.begin_block(Some(yes))?;
            s.store(self.layer_output, layer)?;
            s.b.branch(merge)?;
            s.b.begin_block(Some(merge))?;
            return Ok(());
        }
        // POS1-3 feed only PA_CL_VS_OUT_CNTL's misc and clip/cull vectors; draw
        // admission (draw.rs, pos_format_admitted and validate_raster) requires that
        // register to be 0, so these exports have no consumer.
        if self.shader.stage == Stage::Vs && matches!(e.target, ExportTarget::Pos(1..=3)) {
            return Ok(());
        }
        // Pixel exports: the CB slot and its export format nibble. A
        // single-slot shader keeps slot 0 and the plain register value.
        let (slot, nibble) = match (self.shader.stage, e.target) {
            (Stage::Vs, ExportTarget::Pos(0)) => (0, 0),
            (Stage::Ps, ExportTarget::Mrt(0)) if !self.is_mrt() => (0, self.col_format),
            (Stage::Ps, ExportTarget::Mrt(k)) if self.is_mrt() => {
                mrt_slot(self.col_format, k as usize)
                    .ok_or(AbiError::Unsupported("export target"))?
            }
            _ => return Err(AbiError::Unsupported("export target")),
        };
        // SPI_SHADER_COL_FORMAT selects which export components reach the CB
        // (Mesa ac_nir_lower_ps_late.c, GFX6-9: 32_R = X, 32_GR = XY,
        // 32_AR = X and W, the 16-bit and 32_ABGR formats all four). Every
        // component the format carries must be enabled; EN bits outside it
        // are not delivered. VS POS0 keeps the complete four-component rule.
        let carried = match (self.shader.stage, nibble) {
            (Stage::Ps, 1) => 0x1,
            (Stage::Ps, 2) => 0x3,
            (Stage::Ps, 3) => 0x9,
            (Stage::Ps, 4 | 5 | 9) | (Stage::Vs, _) => 0xf,
            _ => return Err(AbiError::Unsupported("export format")),
        };
        if e.en & carried != carried || (self.shader.stage == Stage::Vs && e.en != 15) {
            return Err(AbiError::Unsupported("partial export"));
        }
        self.count_export(s, e.target, live)?;
        let values = if e.compr {
            // FP16_ABGR packs halves (UnpackHalf2x16, GLSL.std.450 62);
            // UNORM16_ABGR packs unorm16 pairs (UnpackUnorm2x16, 61). The
            // low half of each VGPR is R (B), the high half G (A).
            let unpack = match (self.shader.stage, nibble) {
                (Stage::Ps, 4) => 62,
                (Stage::Ps, 5) => 61,
                _ => return Err(AbiError::Unsupported("compressed export format")),
            };
            if e.en != 15 {
                return Err(AbiError::Unsupported("partial export"));
            }
            let v2 = s.b.type_vector(s.t.f32, 2);
            let a =
                s.b.ext_inst(v2, None, s.glsl, unpack, [Operand::IdRef(data[0])])?;
            let b =
                s.b.ext_inst(v2, None, s.glsl, unpack, [Operand::IdRef(data[1])])?;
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
            if self.shader.stage == Stage::Ps && !matches!(nibble, 1 | 2 | 3 | 9) {
                return Err(AbiError::Unsupported("32-bit export format"));
            }
            // Components outside a partial 32-bit format do not exist for
            // the CB; their attachments (single/dual channel) have no such
            // component, and admission refuses blending that reads the
            // missing source alpha. Write a defined zero. Four-component
            // exports emit exactly the previous module (no extra constant).
            let mut out = [0; 4];
            for (i, value) in out.iter_mut().enumerate() {
                *value = if carried & (1 << i) != 0 {
                    s.op1(Op::Bitcast, s.t.f32, data[i])?
                } else {
                    s.b.constant_bit32(s.t.f32, 0)
                };
            }
            out
        };
        let mut values = values;
        // GCN CB conversion that Vulkan leaves undefined ("Floating-Point
        // Format Conversions"): round here, so the attachment receives a
        // value it represents exactly (exact values convert exactly).
        if self.shader.stage == Stage::Ps {
            let rounding = (self.export_rounding >> (4 * slot)) & 0xf;
            for (i, value) in values.iter_mut().enumerate() {
                let mantissa = match (rounding, i) {
                    (EXPORT_ROUND_NONE, _) => break,
                    _ if carried & (1 << i) == 0 => continue,
                    (EXPORT_ROUND_HALF_TRUNCATE, _) => 10,
                    (EXPORT_ROUND_UFLOAT_11_11_10_TRUNCATE, 0 | 1) => 6,
                    (EXPORT_ROUND_UFLOAT_11_11_10_TRUNCATE, 2) => 5,
                    (EXPORT_ROUND_UFLOAT_11_11_10_TRUNCATE, _) => continue,
                    _ => return Err(AbiError::Unsupported("export rounding")),
                };
                let bits = s.op1(Op::Bitcast, s.t.u32, *value)?;
                let bits = truncate_to_narrow_float(s, bits, mantissa)?;
                *value = s.op1(Op::Bitcast, s.t.f32, bits)?;
            }
        }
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
        // Image shaders may narrow EXEC: only surviving lanes write outputs.
        let yes = s.b.id();
        let merge = s.b.id();
        s.b.selection_merge(merge, SelectionControl::NONE)?;
        s.b.branch_conditional(live, yes, merge, [])?;
        s.b.begin_block(Some(yes))?;
        let output = if self.mrt_written != 0 {
            self.mrt_outputs[slot]
        } else {
            self.output
        };
        s.store(output, value)?;
        if self.shader.stage == Stage::Ps {
            let yes = s.boolc(true);
            s.store(self.exported, yes)?;
        }
        if self.mrt_written != 0 {
            self.mrt_sites |= 1 << slot;
            let bits = s.load(s.t.u32, self.mrt_written)?;
            let bit = s.u32c(1 << slot);
            let bits = s.op2(Op::BitwiseOr, s.t.u32, bits, bit)?;
            s.store(self.mrt_written, bits)?;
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
        if self.stored_corners {
            // The same prepass records the cached VS passes as corner varyings:
            // first + k for the triangle, the provoking record for RECTLIST flat.
            let (param, chan) = (ctl & 63, u32::from(i.chan));
            let first = s.load(s.t.u32, self.triangle)?;
            let flat = ctl & (1 << 10) != 0;
            if self.rectlist && flat {
                let six = s.u32c(6);
                let local = s.op2(Op::UMod, s.t.u32, first, six)?;
                let base = s.sub(s.t.u32, first, local)?;
                let provoking = s.u32c(if self.rect_last { 2 } else { 0 });
                let index = s.add(s.t.u32, base, provoking)?;
                p[0] = self.stored_corner(s, index, param, chan)?;
            } else {
                // FLAT_SHADE reads only P0 below.
                for (k, value) in p.iter_mut().enumerate().take(if flat { 1 } else { 3 }) {
                    let k = s.u32c(k as u32);
                    let index = s.add(s.t.u32, first, k)?;
                    *value = self.stored_corner(s, index, param, chan)?;
                }
            }
        } else {
            for (value, var) in p.iter_mut().zip(vars) {
                let v = s.load(self.v4, var)?;
                let v =
                    s.b.composite_extract(s.t.f32, None, v, [u32::from(i.chan)])?;
                *value = s.op1(Op::Bitcast, s.t.u32, v)?;
            }
        }
        if self.rectlist && ctl & (1 << 10) != 0 && !self.stored_corners {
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
        // Only a depth-export draw can raise NONFINITE_DEPTH_EXPORT, and every
        // stage of it (they share the fault word) must not stop on it. Every
        // other module keeps its previous constant (and bytes).
        let refusals = if self.depth_export_draw {
            REFUSALS
        } else {
            REFUSALS & !NONFINITE_DEPTH_EXPORT
        };
        let mask = s.u32c(!(refusals | DIAGNOSTICS));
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
    fn end(&mut self, state: &mut dyn State) -> R<()> {
        self.check_exports(state)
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
            if self.mrt_written != 0 {
                let none = s.u32c(0);
                s.store(self.mrt_written, none)?;
            }
            s.b.function_call(void, None, main, [])?;
            if self.mrt_written != 0 {
                // Every compiled MRT export or none (the latter keeps the
                // CB through the kill below). A partial set is refused.
                let bits = s.load(s.t.u32, self.mrt_written)?;
                let none = s.u32c(0);
                let all = s.u32c(self.mrt_sites);
                let some = s.op2(Op::INotEqual, s.t.bool, bits, none)?;
                let short = s.op2(Op::INotEqual, s.t.bool, bits, all)?;
                let partial = s.op2(Op::LogicalAnd, s.t.bool, some, short)?;
                self.record(s, PARTIAL_MRT_EXPORT, partial)?;
            }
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
            if self.depth_clear.is_some() || self.depth_export.is_some() {
                s.b.execution_mode(main, ExecutionMode::DepthReplacing, []);
            }
            if self.depth_before_shader && self.depth_clear.is_none() && self.depth_export.is_none()
            {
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
    fn scalar_load_mapped(&self, offset: usize) -> bool {
        self.scalar_loads.contains(&offset)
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
        let (addr, allowed) = mirror_word(s, root, va)?;
        let (u64, zero) = (s.u64(), s.u64c(0));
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

/// The MAP mirror's 4 KiB walk of `va` (u64) from `root`, with the exact byte
/// coverage of partially mapped pages: the device address (u64, zero for absent
/// pages, non-40-bit VAs and no READ) and whether the word is fully covered (bool).
/// Shared by the graphics and compute ABIs; callers add their own policies.
pub(crate) fn mirror_word(s: &mut Spv, root: Word, va: Word) -> R<(Word, Word)> {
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
    Ok((addr, allowed))
}

#[cfg(test)]
mod export_rounding_tests {
    use super::*;
    use opgpu_gcn_spirv::rspirv::dr::Module;

    /// `truncate_to_narrow_float` as a one-parameter function, evaluated on
    /// the CPU (integer instructions only, like the emitter promises).
    fn module(mantissa: u32) -> (Module, Vec<u32>) {
        let mut s = Spv::new();
        let t = s.t.u32;
        let ty = s.b.type_function(t, [t]);
        s.b.begin_function(t, None, FunctionControl::NONE, ty)
            .unwrap();
        let p = s.b.function_parameter(t).unwrap();
        s.b.begin_block(None).unwrap();
        let r = truncate_to_narrow_float(&mut s, p, mantissa).unwrap();
        s.b.ret_value(r).unwrap();
        s.b.end_function().unwrap();
        let m = s.b.module();
        let mut constants = vec![0; m.header.as_ref().unwrap().bound as usize];
        for i in &m.types_global_values {
            if let (Op::Constant, Some(id), Some(Operand::LiteralBit32(x))) =
                (i.class.opcode, i.result_id, i.operands.first())
            {
                constants[id as usize] = *x;
            }
        }
        (m, constants)
    }

    fn eval(m: &Module, constants: &[u32], arg: u32) -> u32 {
        let mut v = constants.to_vec();
        let f = &m.functions[0];
        v[f.parameters[0].result_id.unwrap() as usize] = arg;
        assert_eq!(f.blocks.len(), 1);
        for i in &f.blocks[0].instructions {
            let a = |k: usize| match i.operands[k] {
                Operand::IdRef(id) => v[id as usize],
                _ => panic!("{i:?}"),
            };
            let x = match i.class.opcode {
                Op::ReturnValue => return a(0),
                Op::ISub => a(0).wrapping_sub(a(1)),
                Op::BitwiseAnd => a(0) & a(1),
                Op::BitwiseOr => a(0) | a(1),
                Op::Not => !a(0),
                Op::ShiftLeftLogical => a(0).checked_shl(a(1)).expect("defined u32 shift"),
                Op::ShiftRightLogical => a(0).checked_shr(a(1)).expect("defined u32 shift"),
                Op::UGreaterThanEqual => u32::from(a(0) >= a(1)),
                Op::Select => {
                    if a(0) != 0 {
                        a(1)
                    } else {
                        a(2)
                    }
                }
                op => panic!("unexpected instruction {op:?}: only integer operations"),
            };
            v[i.result_id.unwrap() as usize] = x;
        }
        panic!("missing return")
    }

    /// Independent oracle: the largest finite value of the format (5-bit
    /// exponent, bias 15, `mantissa` bits) not above |x|, found by search
    /// over the encodings; NaN and infinities unchanged; the sign kept.
    fn oracle(bits: u32, mantissa: u32) -> u32 {
        let x = f32::from_bits(bits);
        if !x.is_finite() {
            return bits;
        }
        let decode = |e: u32| -> f64 {
            let (exp, m) = (e >> mantissa, e & ((1 << mantissa) - 1));
            let frac = f64::from(m) / f64::from(1u32 << mantissa);
            if exp == 0 {
                frac * 2f64.powi(-14)
            } else {
                (1.0 + frac) * 2f64.powi(exp as i32 - 15)
            }
        };
        let magnitude = f64::from(x).abs();
        let finite = (31u32 << mantissa) - 1;
        // Binary search: decode is monotonic in the encoding.
        let (mut lo, mut hi) = (0u32, finite);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if decode(mid) <= magnitude {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let value = decode(lo) as f32;
        assert_eq!(f64::from(value), decode(lo), "f32 holds every narrow value");
        value.to_bits() | (bits & 0x8000_0000)
    }

    #[test]
    fn truncation_matches_a_search_oracle_without_gpu() {
        let mut inputs = vec![
            0,
            1,
            0x0080_0000,
            0x3380_0000, // 2^-24, smallest binary16 denormal
            0x337f_ffff,
            0x3880_0000, // 2^-14
            0x387f_ffff,
            0x3f80_1800, // 1 + 3 * 2^-12 (review 1: truncate 0x3c00)
            0x3dcc_cccd, // 0.1
            0x477f_e000, // 65504
            0x477f_efff,
            0x477f_f000,
            0x4780_0000,
            0x4f80_0000,
            0x7f7f_ffff,
            0x7f80_0000,
            0x7fc0_0000,
            0x7f80_0001,
        ];
        let mut x = 0x1234_5678u32;
        for _ in 0..4000 {
            // xorshift32: deterministic samples over every exponent.
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            inputs.push(x);
        }
        for e in 0..=255u32 {
            inputs.push(e << 23 | 0x0055_5555);
        }
        let signed: Vec<u32> = inputs.iter().map(|v| v | 0x8000_0000).collect();
        inputs.extend(signed);
        for mantissa in [10, 6, 5] {
            let (m, constants) = module(mantissa);
            for &bits in &inputs {
                assert_eq!(
                    eval(&m, &constants, bits),
                    oracle(bits, mantissa),
                    "bits={bits:#010x} mantissa={mantissa}"
                );
            }
        }
        // Binary16 spot checks against v_cvt_pkrtz semantics.
        let (m, constants) = module(10);
        assert_eq!(eval(&m, &constants, 0x3f80_1800), 1f32.to_bits());
        assert_eq!(eval(&m, &constants, 70000f32.to_bits()), 65504f32.to_bits());
        assert_eq!(
            eval(&m, &constants, (-1.0e9f32).to_bits()),
            (-65504f32).to_bits()
        );
        assert_eq!(
            eval(&m, &constants, 3.0e-6f32.to_bits()),
            (50.0f32 * 2f32.powi(-24)).to_bits()
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mrt_exports_compact_over_slots_with_an_export_format() {
        // Slots 0 and 2 (slot 1 ZERO): mrt0 -> 0, mrt1 -> 2, no mrt2.
        assert_eq!(mrt_slot(0x904, 0), Some((0, 4)));
        assert_eq!(mrt_slot(0x904, 1), Some((2, 9)));
        assert_eq!(mrt_slot(0x904, 2), None);
        // Slot 0 ZERO: mrt0 is the first slot with a format.
        assert_eq!(mrt_slot(0x10, 0), Some((1, 1)));
        assert_eq!(mrt_slot(0x9000_0000, 0), Some((7, 9)));
        assert_eq!(mrt_slot(0, 0), None);
    }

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
        distinct! { scalar_loads = std::collections::BTreeSet::from([7]) }
        // A depth export and its clamp range change the module; none is the
        // historical key and fingerprint.
        distinct! { depth_export = Some([0, 1f32.to_bits()]), depth_export_draw = true }
        assert_ne!(
            make().with_depth_export(Some((0.0, 1.0))).compilation_key(),
            make().with_depth_export(Some((0.0, 0.5))).compilation_key()
        );
        assert_eq!(key, make().with_depth_export(None).compilation_key());
        assert_eq!(
            key_fingerprint(&DepthExport::default()),
            key_fingerprint(&())
        );
        assert!(make()
            .with_depth_export(Some((0.0, 1.0)))
            .specialization_fields()
            .contains_key("depth_export"));
        assert!(!make().specialization_fields().contains_key("depth_export"));
        // No proofs: the key's fingerprint is the historical one.
        assert_eq!(
            key_fingerprint(&ScalarLoadProofs(vec![])),
            key_fingerprint(&())
        );
        // GCN CB export rounding changes the module; zero (RGBA8 and every
        // target storing exports as is) is the historical key.
        distinct! { export_rounding = EXPORT_ROUND_HALF_TRUNCATE }
        assert_eq!(key, make().with_export_rounding(0).compilation_key());
        assert_ne!(
            make()
                .with_export_rounding(EXPORT_ROUND_HALF_TRUNCATE)
                .compilation_key(),
            make()
                .with_export_rounding(EXPORT_ROUND_UFLOAT_11_11_10_TRUNCATE)
                .compilation_key()
        );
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
            (1 << 9, "MissingExport"),
            (1 << 10, "DuplicateExport"),
            (1 << 11, "ImageDescriptor"),
            (1 << 12, "ImageQuad"),
            (1 << 13, "ImageCoordinate"),
            (1 << 14, "ImageLod"),
            (1 << 28, "ImageCoordinateConverted"),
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
        assert_eq!(known, 0x7fff);
        assert_eq!(known & (REFUSALS | DIAGNOSTICS), 0);
        for bit in 0..32 {
            let mask = 1u32 << bit;
            let names = fault_names(mask);
            assert_eq!(names.len(), 1);
            if mask & (known | REFUSALS | DIAGNOSTICS) == 0 {
                assert_eq!(names, [format!("Unknown({mask:#x})")]);
            }
        }
        assert!(fault_names(0).is_empty());
        assert_eq!(fault_names(u32::MAX).len(), 32);
        assert_eq!(fault_names(0x310), ["Memory", "Interp", "MissingExport"]);
        assert!(!opgpu_vulkan::draw_failed(COORDINATE_CONVERTED));
        assert!(opgpu_vulkan::draw_failed(COORDINATE_CONVERTED | 16));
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

    /// MRT0 export lowering per SPI_SHADER_COL_FORMAT (Mesa
    /// ac_nir_lower_ps_late.c): each format needs its carried components,
    /// compression only for FP16/UNORM16, and others are refused by name.
    #[test]
    fn mrt0_export_formats_require_their_components_and_unpack() {
        let export = |col_format: u32, en: u8, compr: bool| {
            let shader = Shader {
                stage: Stage::Ps,
                addr: 0,
                rsrc1: 0x002c0001,
                rsrc2: 0,
                user_data: vec![],
            };
            let launch = opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 2, 2).unwrap();
            let mut abi = GraphicsAbi::new(shader, launch, col_format, true);
            let mut s = Spv::new();
            abi.begin(&mut s).unwrap();
            let ty = s.b.type_function(s.t.void, []);
            s.b.begin_function(s.t.void, None, FunctionControl::NONE, ty)
                .unwrap();
            s.b.begin_block(None).unwrap();
            let inputs = [1, 2, 3, 4].map(|bits| s.u32c(bits));
            let live = s.boolc(true);
            let site = ExportSite {
                offset: 0,
                index: 0,
                target: ExportTarget::Mrt(0),
                en,
                compr,
                done: true,
                vm: true,
            };
            abi.export(&mut s, &site, inputs, live).map(|()| {
                let module = s.b.module();
                module
                    .functions
                    .iter()
                    .flat_map(|f| &f.blocks)
                    .flat_map(|b| &b.instructions)
                    .filter(|i| i.class.opcode == Op::ExtInst)
                    .map(|i| match i.operands[1] {
                        Operand::LiteralExtInstInteger(n) => n,
                        _ => panic!("ext inst"),
                    })
                    .collect::<Vec<_>>()
            })
        };
        let refused = |r: Result<Vec<u32>, AbiError>, why: &str| {
            assert!(matches!(r, Err(AbiError::Unsupported(w)) if w == why), "{why}")
        };
        // 32_R / 32_GR / 32_AR / 32_ABGR: carried components must be enabled.
        for (col, carried) in [(1u32, 1u8), (2, 3), (3, 9), (9, 15)] {
            for en in 0..16u8 {
                let r = export(col, en, false);
                // EN=0 is a zero-enable completion (no data), not a partial export.
                if en == 0 || en & carried == carried {
                    assert_eq!(r.unwrap(), [0u32; 0], "col={col} en={en:#x}");
                } else {
                    refused(r, "partial export");
                }
            }
            refused(export(col, 15, true), "compressed export format");
        }
        // FP16_ABGR unpacks halves (62), UNORM16_ABGR unorm16 pairs (61).
        assert_eq!(export(4, 15, true).unwrap(), [62, 62]);
        assert_eq!(export(5, 15, true).unwrap(), [61, 61]);
        refused(export(4, 3, true), "partial export");
        refused(export(4, 15, false), "32-bit export format");
        refused(export(5, 15, false), "32-bit export format");
        // Slot 1 (MRT) formats compact: with slot 0 ZERO, mrt0 is slot 1.
        for col in [0, 6, 7, 8, 0x60] {
            refused(export(col, 15, false), "export format");
            refused(export(col, 15, true), "export format");
        }
        assert_eq!(export(0x19, 15, false).unwrap(), [0u32; 0]);
        assert_eq!(export(0x10, 1, false).unwrap(), [0u32; 0]);
        assert_eq!(export(0x40, 15, true).unwrap(), [62, 62]);
    }
}

/// The fragment stage of a draw bound to GNM's null pixel shader (PS address
/// 0): no guest program runs, so no colour is exported and the DB receives the
/// rasterized depth of each covered sample. The module reads no input and
/// writes no colour; a draw's colour writes are all masked (it has no CB
/// target). With a DB_RENDER_CONTROL depth clear it replaces the fragment depth
/// with DB_DEPTH_CLEAR, exactly as the guest-PS path does (`depth_clear`).
///
/// The Vulkan pipeline layer always builds a VS+FS pair (keys, spill fallback,
/// batched pipeline creation). An FS without outputs or side effects is
/// observably the same as no fragment stage for a pass whose colour writes are
/// masked: Vulkan then also takes depth from rasterization and leaves colour
/// undefined (Vulkan spec, "Fragment Shaders" / "No Fragment Shader").
pub fn null_fragment(depth_clear: Option<u32>) -> Vec<u32> {
    use opgpu_gcn_spirv::rspirv::binary::Assemble;
    fn build(depth_clear: Option<u32>) -> Result<Vec<u32>, opgpu_gcn_spirv::rspirv::dr::Error> {
        let mut s = Spv::new();
        let mut interface = Vec::new();
        let depth = depth_clear.map(|bits| {
            let var = s.global(s.t.f32, StorageClass::Output);
            s.b.decorate(
                var,
                Decoration::BuiltIn,
                [Operand::BuiltIn(BuiltIn::FragDepth)],
            );
            interface.push(var);
            (var, bits)
        });
        let ft = s.b.type_function(s.t.void, []);
        let main =
            s.b.begin_function(s.t.void, None, FunctionControl::NONE, ft)?;
        s.b.begin_block(None)?;
        if let Some((var, bits)) = depth {
            let clear = s.b.constant_bit32(s.t.f32, bits);
            s.store(var, clear)?;
        }
        s.b.ret()?;
        s.b.end_function()?;
        s.b.entry_point(ExecutionModel::Fragment, main, "main", interface);
        s.b.execution_mode(main, ExecutionMode::OriginUpperLeft, []);
        if depth.is_some() {
            s.b.execution_mode(main, ExecutionMode::DepthReplacing, []);
        }
        Ok(s.b.module().assemble())
    }
    build(depth_clear).expect("the null fragment module uses only fixed builder operations")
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
