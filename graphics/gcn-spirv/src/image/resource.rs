// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Draw-time admission. Fields come from Mesa sid.h's S/G_008F14..30 names
//! (now generated into amdgfxregs.h from gfx7.json), via drawstate's decoder.

use opgpu_drawstate::descriptor::{ImageRsrc, Sampler as SSharp};
use opgpu_surface::{mip, resolve, Resolved, Shape};
use opgpu_tiling::{RowSize, Tables};

/// A named refusal before a shader or draw is admitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdmissionError {
    /// A descriptor field or sampling mode not implemented by this port.
    Unsupported(&'static str),
    /// The surface resolver's detailed tiling/format/address error.
    Surface(resolve::Refusal),
}

impl AdmissionError {
    /// Stable label for the draw admission diagnostic, retaining detail in Display.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Unsupported(why) => why,
            Self::Surface(r) => r.reason(),
        }
    }
}

impl std::fmt::Display for AdmissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(s) => f.write_str(s),
            Self::Surface(r) => write!(f, "image {}: {r:?}", r.reason()),
        }
    }
}
impl std::error::Error for AdmissionError {}

/// An admitted T#. Fields are private: construct with [`Resource::new`], so an ABI
/// cannot accidentally bypass format, tiling or reserved-field admission.
#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub(super) raw: Vec<u32>,
    pub(super) desc: ImageRsrc,
    pub(super) surface: Resolved,
    pub(super) bits: u32,
    pub(super) components: u32,
    pub(super) parameters: Vec<u32>,
    pub(super) parameter_base: usize,
    /// Block-compressed or packed format decoded only by the host format.
    pub(super) host: Option<super::HostFormat>,
}

impl Resource {
    /// The host-decoded format (BCn or 2_10_10_10 UNORM), if any. Such images
    /// have no software sampling path; `component_layout` is (0, channels).
    pub fn host_format(&self) -> Option<super::HostFormat> {
        self.host
    }
    /// Admitted unpacked component width and count, for native uploads.
    pub fn component_layout(&self) -> (u32, u32) {
        (self.bits, self.components)
    }
    /// Decode four (R128) or eight words. R128 contains no PITCH; this port admits
    /// it only when WIDTH itself is the AddrLib-aligned pitch, avoiding an assumed
    /// allocation pitch. R128 describes 1D/2D only (ISA table 8.11). Arrays,
    /// cubes, volumes and a nonzero BASE_LEVEL are admitted here and sampled only
    /// by the hardware route of `shaped.rs`; errors are explicit.
    pub fn new(words: &[u32]) -> Result<Self, AdmissionError> {
        use AdmissionError::Unsupported as U;
        if !matches!(words.len(), 4 | 8) {
            return Err(U("T# must be 128 or 256 bits"));
        }
        let mut raw = [0; 8];
        raw[..words.len()].copy_from_slice(words);
        let mut t = ImageRsrc(raw);
        let ty = t.rsrc_type();
        match ty {
            8..=13 => {}
            14 | 15 => return Err(U("image TYPE: multisampled 2D views are not admitted")),
            _ => return Err(U("image TYPE: not an image")),
        }
        if words.len() == 4 && ty >= 10 {
            return Err(U(
                "R128 T# cannot describe an array, cube or volume (ISA table 8.11)",
            ));
        }
        if matches!(ty, 8 | 12) && t.height() != 1 {
            return Err(U("1D image HEIGHT must be one"));
        }
        if raw[2] >> 31 != 0 || raw[3] & (1 << 27) != 0 {
            return Err(U("image INTERLACED/ATC"));
        }
        if words.len() == 8 {
            // The resource's slice count is DEPTH + 1 (cubes: six faces each, see
            // opgpu_surface::resolve::image); BASE_ARRAY..=LAST_ARRAY is the view.
            match ty {
                8 | 9 => {
                    if t.depth() != 1 || t.base_array() != 0 || t.last_array() != 0 {
                        return Err(U("2D image depth/array range"));
                    }
                }
                10 => {
                    if t.base_array() != 0 {
                        return Err(U("3D image nonzero BASE_ARRAY (slice views of a volume)"));
                    }
                }
                _ => {
                    let slices = if ty == 11 { 6 * t.depth() } else { t.depth() };
                    if t.base_array() > t.last_array() || t.last_array() >= slices {
                        return Err(U("image BASE_ARRAY/LAST_ARRAY outside DEPTH"));
                    }
                    if ty == 11 && !(t.last_array() - t.base_array() + 1).is_multiple_of(6) {
                        return Err(U("cube view BASE_ARRAY..=LAST_ARRAY is not whole cubes"));
                    }
                    if ty == 11 && t.width() != t.height() {
                        return Err(U("cube faces are not square"));
                    }
                }
            }
        }
        if raw[6] & (1 << 20) != 0 {
            return Err(U("image LOD_HDW_CNT_EN"));
        }
        if t.base_level() > t.last_level() {
            return Err(U("image BASE_LEVEL exceeds LAST_LEVEL"));
        }
        if t.base_level() != 0 && t.min_lod() != 0 {
            // ASSUMED relative LOD model (shaped.rs) has no rule for the T#
            // MIN_LOD clamp of a view based past level 0.
            return Err(U("image nonzero BASE_LEVEL with nonzero MIN_LOD"));
        }
        let extent = if ty == 10 {
            t.width().max(t.height()).max(t.depth())
        } else {
            t.width().max(t.height())
        };
        if t.last_level() > extent.ilog2() {
            return Err(U("image LAST_LEVEL exceeds the dimension's mip chain"));
        }
        let host = super::HostFormat::classify(t.data_format(), t.num_format()).map_err(U)?;
        let (bits, components) = if let Some(host) = host {
            if words.len() == 4 {
                return Err(U("R128 host-decoded (BCn/2_10_10_10) image"));
            }
            (0, host.components())
        } else {
            let (bits, components) = super::format(t.data_format())
                .ok_or(U("image packed, compressed or invalid DATA_FORMAT"))?;
            let nf = t.num_format();
            if nf > 7 || (bits == 8 && nf == 7) || (bits == 32 && !matches!(nf, 4 | 5 | 7)) {
                return Err(U(
                    "image NUM_FORMAT at this component width (including sRGB)",
                ));
            }
            (bits, components)
        };
        if t.dst_sel().iter().any(|x| matches!(x, 2 | 3)) {
            return Err(U("image reserved DST_SEL"));
        }
        let tables = Tables::liverpool(RowSize::Kib2);
        if words.len() == 4 {
            let element = opgpu_surface::format::image_element(t.data_format())
                .map_err(|e| AdmissionError::Surface(resolve::Refusal::Format(e)))?;
            let levels = mip::chain(
                &tables,
                &mip::ChainInput {
                    tile_index: t.tiling_index() as u8,
                    element,
                    base_pitch: t.width(),
                    height: t.height(),
                    shape: Shape::Array(1),
                    levels: t.last_level() + 1,
                    pow2_pad: t.pow2_pad(),
                },
            )
            .map_err(|e| AdmissionError::Surface(resolve::Refusal::Mip(e)))?;
            if levels[0].pitch != t.width() {
                return Err(U("R128 implicit pitch requires an already aligned WIDTH"));
            }
            t.0[4] = (t.width() - 1) << 13;
        }
        if t.width() > t.pitch() {
            return Err(U("image WIDTH exceeds PITCH"));
        }
        let surface = resolve::image(&tables, &t).map_err(AdmissionError::Surface)?;
        // Split micro tiles (depth slots 0/1 at Z32, slot 0 at Z16) are addressed
        // through split planes. A plane bank rotation that is not linear in the
        // plane index would stay a named refusal; no Liverpool layout has one.
        let plans = surface
            .levels
            .iter()
            .map(|l| super::address::Plan::new(l.layout))
            .collect::<Result<Vec<_>, _>>()
            .map_err(U)?;
        if !super::address::Plan::shared_split(&plans) {
            return Err(U(
                "image tiling: split plane masks differ between mip levels",
            ));
        }
        // ImageRsrc::base drops the L2 memory type (word1[7:6]); a nonzero
        // word1[5:0] is an address at or above 2^40 and stays refused.
        if surface.range().end > 1 << 40 {
            return Err(U("image range exceeds the 40-bit guest VA space"));
        }
        if matches!(ty, 11..=13) && surface.levels.iter().any(|l| l.slices <= t.last_array()) {
            return Err(U("image level holds fewer slices than LAST_ARRAY"));
        }
        let mut resource = Self {
            raw: words.to_vec(),
            desc: t,
            surface,
            bits,
            components,
            parameters: Vec::new(),
            parameter_base: 0,
            host,
        };
        let mut parameters = words.to_vec();
        parameters.extend([
            t.width(),
            t.height(),
            (t.min_lod() as f32 / 256.0).to_bits(),
        ]);
        for (level, l) in resource.surface.levels.iter().enumerate() {
            let base = resource.surface.base + l.offset;
            parameters.extend([
                (t.width() >> level).max(1),
                (t.height() >> level).max(1),
                base as u32,
                (base >> 32) as u32,
            ]);
            parameters.extend(plans[level].parameters());
        }
        // Split-plane strides follow every level block, so resources without a
        // split layout keep their exact parameter record.
        if plans.iter().any(|p| p.is_split()) {
            for plan in &plans {
                parameters.extend(plan.split_parameters());
            }
        }
        if ty == 10 {
            // Volume depth, appended after the level records: the 1D/2D layout
            // (and so the Celeste parameter record) is unchanged.
            parameters.push(t.depth());
        }
        resource.parameters = parameters;
        Ok(resource)
    }

    /// Sampled only by the hardware route of `shaped.rs`: an array, cube or
    /// volume T#, or a view based past level 0. Never by the software unit.
    pub fn shaped(&self) -> bool {
        self.desc.rsrc_type() >= 10 || self.desc.base_level() != 0
    }
    /// The view domain established for cube samples with DA clear. Keep the
    /// compiler admission and translation-cache classification on one predicate.
    pub(super) fn cube_without_da_view(&self) -> bool {
        self.desc.rsrc_type() == 11 && self.desc.base_array() == 0 && self.desc.last_array() == 5
    }
    /// Parameter index of the volume depth (TYPE 3D only). It follows the
    /// split-plane strides when some level splits.
    pub(super) fn depth_parameter(&self) -> usize {
        let split = if self.surface.levels.iter().any(|l| Self::plan(l).is_split()) {
            self.surface.levels.len() * 2
        } else {
            0
        };
        self.raw.len() + 3 + self.surface.levels.len() * 65 + split
    }

    /// Fields that change admission, emitted control flow, register spans or
    /// format conversion. Addresses, dimensions, pitch and complete XOR plans are data.
    pub fn structural_key(&self) -> Vec<u32> {
        let mut v = vec![
            self.raw.len() as u32,
            self.desc.rsrc_type(),
            self.bits,
            self.components,
            self.desc.num_format(),
            // BASE_LEVEL shifts the emitted level arithmetic; zero keeps old keys.
            self.desc.last_level() | self.desc.base_level() << 16,
        ];
        v.extend(self.desc.dst_sel());
        if self.host.is_some() {
            // Distinguishes host formats; unpacked keys are unchanged.
            v.push(self.desc.data_format());
        }
        if self.desc.rsrc_type() == 11 {
            // A cube view of more than one cube declares a cube-array image.
            // DA-clear admission also distinguishes slices 0..5 from a shifted
            // single-cube view. Key that domain so a hit cannot bypass refusal.
            v.push(
                u32::from(super::view_shape(self).dim == super::ViewDim::CubeArray)
                    | u32::from(!self.cube_without_da_view()) << 1,
            );
        }
        for l in &self.surface.levels {
            Self::plan(l).append_structural_key(&mut v);
        }
        v
    }
    pub(super) fn level_parameter(&self, level: u32) -> usize {
        self.raw.len() + 3 + level as usize * 65
    }
    /// The level's split-plane stride words; present only when some level splits.
    pub(super) fn split_parameter(&self, level: u32) -> usize {
        self.raw.len() + 3 + self.surface.levels.len() * 65 + level as usize * 2
    }
    /// The admitted addressing plan of a level.
    pub(super) fn plan(level: &opgpu_surface::mip::Level) -> super::address::Plan {
        super::address::Plan::new(level.layout).expect("plan checked at admission")
    }
    pub(super) fn parameter(
        &self,
        c: &mut crate::regs::Ctx,
        o: usize,
        word: usize,
    ) -> crate::regs::CResult<rspirv::spirv::Word> {
        c.image_parameter(o, self.parameter_base + word, self.parameters[word])
    }
    /// The exact words compared against the shader's SGPRs (no host binding identity).
    pub fn words(&self) -> &[u32] {
        &self.raw
    }
    /// Resolved guest VA, mip offsets and AddrLib-checked layouts.
    pub fn surface(&self) -> &Resolved {
        &self.surface
    }
    /// Decoded descriptor (R128's implicit pitch has been materialized).
    pub fn descriptor(&self) -> ImageRsrc {
        self.desc
    }
}

/// An admitted S#: exact software filtering or the bounded native anisotropy
/// profile. Unsupported native routes must refuse; they cannot use isotropic taps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sampler(pub(super) SSharp, pub(super) usize);

impl Sampler {
    /// Decode S# with named errors for unsupported semantic modes, including
    /// PERF_MIP snapping. DISABLE_CUBE_WRAP, PERF_Z and fixed-colour border
    /// pointers have no effect on the admitted 2D views.
    pub fn new(raw: [u32; 4]) -> Result<Self, AdmissionError> {
        use AdmissionError::Unsupported as U;
        let s = SSharp(raw);
        opgpu_gcn::interp::texture::Sampler::decode_native(raw).map_err(U)?;
        Ok(Self(s, 0))
    }
    /// Sampling modes that change emitted control flow; numeric LOD values are data.
    pub fn structural_key(&self) -> Vec<u32> {
        let s = opgpu_gcn::interp::texture::Sampler::decode_native(self.words())
            .expect("admitted sampler");
        vec![
            s.clamp[0],
            s.clamp[1],
            s.xy[0],
            s.xy[1],
            s.mip,
            u32::from(s.unnormalized),
            s.compare,
            s.border,
            u32::from(s.preclamp),
            u32::from(s.disable_lsb_ceil),
            u32::from(
                opgpu_gcn::interp::texture::Sampler::anisotropy(self.words())
                    .expect("admitted sampler")
                    != 0,
            ),
        ]
    }
    fn parameters(&self) -> Vec<u32> {
        let s = opgpu_gcn::interp::texture::Sampler::decode_native(self.words())
            .expect("admitted sampler");
        let mut words = self.words().to_vec();
        words.extend([s.lod[0].to_bits(), s.lod[1].to_bits(), s.bias.to_bits()]);
        words
    }
    pub(super) fn parameter(
        &self,
        c: &mut crate::regs::Ctx,
        o: usize,
        word: usize,
    ) -> crate::regs::CResult<rspirv::spirv::Word> {
        c.image_parameter(o, self.1 + word, self.parameters()[word])
    }

    /// The raw S# compared against the shader's four SGPRs.
    pub fn words(&self) -> [u32; 4] {
        self.0 .0
    }
    /// Mesa's decoded sampler fields.
    pub fn descriptor(&self) -> SSharp {
        self.0
    }
}

/// Finite admitted draw-time catalogue. Graphics keys structural classes and
/// uploads exact values separately; static ABIs may embed them. Empty catalogues
/// refuse compilation, and a value outside the current catalogue faults the draw.
#[derive(Clone, Debug, Default)]
pub struct Bindings {
    /// T# candidates, independently selected by SGPR contents.
    pub resources: Vec<Resource>,
    /// S# candidates, independently selected by SGPR contents.
    pub samplers: Vec<Sampler>,
}

impl Bindings {
    /// Exact admitted descriptor values and derived numeric layout facts. The
    /// graphics ABI uploads this privately at the draw's ordered use point.
    pub fn parameters(&self) -> Vec<u32> {
        self.resources
            .iter()
            .flat_map(|r| r.parameters.iter().copied())
            .chain(self.samplers.iter().flat_map(Sampler::parameters))
            .collect()
    }
    /// Number of words in the private runtime parameter record.
    pub fn parameter_len(&self) -> usize {
        self.resources
            .iter()
            .map(|r| r.parameters.len())
            .sum::<usize>()
            + self.samplers.len() * 7
    }
    pub(super) fn assign_parameters(&mut self) {
        let mut at = 0;
        for r in &mut self.resources {
            r.parameter_base = at;
            at += r.parameters.len();
        }
        for s in &mut self.samplers {
            s.1 = at;
            at += 7;
        }
    }
}
