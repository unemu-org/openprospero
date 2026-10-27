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
}

impl Resource {
    /// Decode four (R128) or eight words. R128 contains no PITCH; this port admits
    /// it only when WIDTH itself is the AddrLib-aligned pitch, avoiding an assumed
    /// allocation pitch. 2D, one slice, unpacked formats only; errors are explicit.
    pub fn new(words: &[u32]) -> Result<Self, AdmissionError> {
        use AdmissionError::Unsupported as U;
        if !matches!(words.len(), 4 | 8) {
            return Err(U("T# must be 128 or 256 bits"));
        }
        let mut raw = [0; 8];
        raw[..words.len()].copy_from_slice(words);
        let mut t = ImageRsrc(raw);
        if !matches!(t.rsrc_type(), 8 | 9) {
            return Err(U("image TYPE: only non-array 1D/2D is admitted"));
        }
        if t.rsrc_type() == 8 && t.height() != 1 {
            return Err(U("1D image HEIGHT must be one"));
        }
        if raw[2] >> 31 != 0 || raw[3] & (1 << 27) != 0 {
            return Err(U("image INTERLACED/ATC"));
        }
        if words.len() == 8 && (t.depth() != 1 || t.base_array() != 0 || t.last_array() != 0) {
            return Err(U("2D image depth/array range"));
        }
        if raw[6] & (1 << 20) != 0 {
            return Err(U("image LOD_HDW_CNT_EN"));
        }
        if t.base_level() > t.last_level() {
            return Err(U("image BASE_LEVEL exceeds LAST_LEVEL"));
        }
        if t.base_level() != 0 {
            return Err(U(
                "image nonzero BASE_LEVEL: relative LOD behaviour unmeasured",
            ));
        }
        if t.last_level() > t.width().max(t.height()).ilog2() {
            return Err(U("image LAST_LEVEL exceeds the dimension's mip chain"));
        }
        let (bits, components) = super::format(t.data_format())
            .ok_or(U("image packed, compressed or invalid DATA_FORMAT"))?;
        let nf = t.num_format();
        if nf > 7 || (bits == 8 && nf == 7) || (bits == 32 && !matches!(nf, 4 | 5 | 7)) {
            return Err(U(
                "image NUM_FORMAT at this component width (including sRGB)",
            ));
        }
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
        if surface.levels.iter().any(|l| {
            l.layout
                .macro_geometry()
                .is_some_and(|g| g.tile_split_bytes < 64 * l.layout.surface().element_bytes)
        }) {
            return Err(U("image tiling: split micro tiles"));
        }
        if surface.range().end > 1 << 40 {
            return Err(U("image range exceeds the 40-bit guest VA space"));
        }
        Ok(Self {
            raw: words.to_vec(),
            desc: t,
            surface,
            bits,
            components,
        })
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

/// An admitted S#: point/linear spatial and mip filtering; anisotropy remains
/// a named error. Precision assumptions are documented in port-8e-images.md.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sampler(pub(super) SSharp);

impl Sampler {
    /// Decode S# with named errors for unsupported semantic modes, including
    /// PERF_MIP snapping. DISABLE_CUBE_WRAP, PERF_Z and fixed-colour border
    /// pointers have no effect on the admitted 2D views.
    pub fn new(raw: [u32; 4]) -> Result<Self, AdmissionError> {
        use AdmissionError::Unsupported as U;
        let s = SSharp(raw);
        opgpu_gcn::interp::texture::Sampler::decode(raw).map_err(U)?;
        Ok(Self(s))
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

/// Runtime hook: finite draw-time catalogue, included in the shader compilation key.
/// Empty catalogues refuse compilation; a value outside them faults the draw.
#[derive(Clone, Debug, Default)]
pub struct Bindings {
    /// T# candidates, independently selected by SGPR contents.
    pub resources: Vec<Resource>,
    /// S# candidates, independently selected by SGPR contents.
    pub samplers: Vec<Sampler>,
}
