// SPDX-License-Identifier: BSD-2-Clause
//! Arrays, cubes, volumes and views based past level 0 (S35 port batches 5a and
//! 5b). These T#s have exactly one route: the host texture unit samples a native
//! Vulkan view of the matching type (2D array, cube, cube array, 3D) holding the
//! view's levels and layers. The shader keeps GCN's LOD selection, its quantized
//! bilinear weights and its mip blend, as the host-format route does (host.rs).
//! There is no software unit for them; every other feature refuses by name.
//!
//! Address registers (CI ISA 8.2.2/8.2.3, tables 8.8 and 8.9; mod.rs body_count):
//! 1D array `x, slice`; 2D array `x, y, slice`; cube `x, y, face_id`; 3D `x, y,
//! z`. With DA=0 an array reads slice zero (8.2.5); a volume's `z` is sent under
//! either DA. Rules, with their sources:
//!
//! * Array slice: view-relative (`BASE_ARRAY` is added; Mesa ac_descriptors.c
//!   programs BASE_ARRAY/LAST_ARRAY with view-relative shader layers), truncated
//!   and clamped to the view: GCN does not round (Mesa ac_nir_lower_tex_coords
//!   `lower_array_layer_round_even` exists because GFX6-8 hardware truncates), and
//!   GFX6-8 clamp the slice in hardware (Mesa `prepare_cube_coords` comment).
//!   The shader floors the coordinate; Vulkan's `clamp(RNE(a), 0, layers - 1)`
//!   then equals truncation followed by the clamp (they differ only below zero,
//!   where both clamp to layer 0).
//! * Cube: the shader has already projected the direction (v_cubeid/sc/tc/ma);
//!   `x`/`y` are the face coordinates biased into [1, 2]: Mesa prepare_cube_coords
//!   emits `sc * rcp(|cubema|) + 1.5` with V_CUBEMA = 2 * major axis, so the face
//!   coordinate is `x - 1`. `face_id = slice * 8 + face` (8.2.3). The route rebuilds
//!   the direction from (face, x - 1, y - 1) with Vulkan's face table ("Cube Map
//!   Face Selection"), which is the same table as V_CUBESC/TC/ID (valu/ops.rs), and
//!   samples a Vulkan cube view: seamless, as DISABLE_CUBE_WRAP=0 (Mesa writes
//!   `DISABLE_CUBE_WRAP(!seamless_cube_map)`). No guest idiom is recognised.
//!   GFX6-8 clamp the combined `face_id` (Mesa prepare_cube_coords comment): the
//!   route clamps `floor(face_id)` to [0, 8 * cubes - 3]. ASSUMED: face 6 or 7 of
//!   an in-range slice (not produced by V_CUBEID) reads face 5.
//! * Cube with DA clear (docs/research/s35-cube-no-da.md): the third register is
//!   still face_id (tables 8.8/8.9 have no DA condition on the cube row; Mesa
//!   radeonsi sampled one-cube views with DA clear on GFX6-8, 2014-2018). Admitted
//!   for explicit-LOD/LOD-zero samples on one cube at slices 0..5 (mod.rs
//!   `cube_without_da`); implicit LOD across faces remains refused. A
//!   live face_id outside [0, 6) faults (ImageCoordinate) rather than guessing
//!   whether the hardware clamps it or drops its slice part.
//! * Volume: TYPE 3D is a true volume, `z` normalised by the level's depth
//!   `max(DEPTH + 1 >> level, 1)` (Shape::Volume). Z_FILTER NONE follows the XY
//!   filter: Mesa (radeonsi, radv) never programs Z_FILTER and relies on 3D linear
//!   filtering; an explicit Z_FILTER different from the XY filter refuses.
//! * BASE_LEVEL (ASSUMED relative model, from radv's GFX6-8 sampled views:
//!   BASE_LEVEL = baseMipLevel with WIDTH of level 0, sampler LOD clamps and
//!   explicit LOD passed unchanged, which Vulkan defines relative to the base
//!   level): explicit and implicit LOD are relative to BASE_LEVEL, the implicit
//!   one computed from level 0's extent minus BASE_LEVEL, clamped to
//!   [0, LAST_LEVEL - BASE_LEVEL]; LZ and MIP_FILTER none select BASE_LEVEL;
//!   `load_mip` adds BASE_LEVEL.
//! * Loads read the raw element through an unsigned view and convert it exactly
//!   (mem::image_to_reg); anything outside the view (x, y, slice, z or mip) reads
//!   zero, the storage-image rule of the compute path.
use super::*;

/// Vulkan view type of a shaped (or plain) admitted T#. The runtime declares
/// and creates exactly this view; the translator emits coordinates for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViewDim {
    /// 1D or 2D (1D as height one).
    D2,
    /// 1D or 2D array (1D as height one).
    D2Array,
    /// One cube (six faces).
    Cube,
    /// Several cubes.
    CubeArray,
    /// A volume.
    D3,
}

/// The view a T# describes, in the units of its host image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewShape {
    /// View type.
    pub dim: ViewDim,
    /// Extent of BASE_LEVEL (the host image's level 0).
    pub width: u32,
    /// Extent of BASE_LEVEL; one for 1D views.
    pub height: u32,
    /// Volume depth at BASE_LEVEL; one otherwise.
    pub depth: u32,
    /// Array layers or cube faces of the view.
    pub layers: u32,
    /// First guest slice of the view (BASE_ARRAY).
    pub first_layer: u32,
    /// BASE_LEVEL.
    pub base_level: u32,
    /// LAST_LEVEL - BASE_LEVEL + 1.
    pub levels: u32,
}

/// The host view of an admitted T#. Plain 1D/2D T#s at BASE_LEVEL 0 are `D2`.
pub fn view_shape(r: &Resource) -> ViewShape {
    let t = r.desc;
    let base = t.base_level();
    let ty = t.rsrc_type();
    let (dim, first_layer, layers, depth) = match ty {
        12 | 13 => (
            ViewDim::D2Array,
            t.base_array(),
            t.last_array() - t.base_array() + 1,
            1,
        ),
        11 => {
            let faces = t.last_array() - t.base_array() + 1;
            let dim = if faces == 6 {
                ViewDim::Cube
            } else {
                ViewDim::CubeArray
            };
            (dim, t.base_array(), faces, 1)
        }
        10 => (ViewDim::D3, 0, 1, (t.depth() >> base).max(1)),
        _ => (ViewDim::D2, 0, 1, 1),
    };
    ViewShape {
        dim,
        width: (t.width() >> base).max(1),
        height: if matches!(ty, 8 | 12) {
            1
        } else {
            (t.height() >> base).max(1)
        },
        depth,
        layers,
        first_layer,
        base_level: base,
        levels: t.last_level() - base + 1,
    }
}

/// The SPIR-V image type (sampled, format Unknown) of a view. `D2` is the
/// declaration every plain binding has always used; the runtime declares each
/// native binding with this type and the routes below use the same one.
pub fn view_image_type(s: &mut Spv, scalar: Word, dim: ViewDim) -> Word {
    use rspirv::spirv::Dim;
    let (d, arrayed) = match dim {
        ViewDim::D2 => (Dim::Dim2D, 0),
        ViewDim::D2Array => (Dim::Dim2D, 1),
        ViewDim::Cube => (Dim::DimCube, 0),
        ViewDim::CubeArray => (Dim::DimCube, 1),
        ViewDim::D3 => (Dim::Dim3D, 0),
    };
    if dim == ViewDim::CubeArray {
        s.need(rspirv::spirv::Capability::SampledCubeArray);
    }
    s.b.type_image(
        scalar,
        d,
        0,
        arrayed,
        0,
        1,
        rspirv::spirv::ImageFormat::Unknown,
        None,
    )
}

/// S# CLAMP_Z, Z_FILTER and DISABLE_CUBE_WRAP (gfx7.json SQ_IMG_SAMP_WORD0/2),
/// which the common decoder leaves to the views that use them.
fn sampler_extra(w: [u32; 4]) -> (u32, u32, bool) {
    (w[0] >> 6 & 7, w[2] >> 24 & 3, w[0] >> 28 & 1 != 0)
}

/// A depth-compare sample of a 16-bit UNORM cube (`Z_16` depth cube; ADR-019 amendment
/// 2026-12-10): the runtime binds a D16 host view with a comparison sampler, and
/// [`sample`] clamps the reference to [0, 1] as GCN does for fixed-point depth (per
/// Mesa radeonsi `si_nir_clamp_shadow_comparison_value.c`) before the host compares.
/// One cube (no cube array), one result channel read through DST_SEL X, normalized
/// coordinates, no offset, bias, gradient or gather. Planning and translation share it.
pub fn depth16_cube_compare(i: &Instruction, r: &Resource) -> bool {
    let Some(op) = Operation::parse(i.name()) else {
        return false;
    };
    let Body::Mimg { dmask, unorm, .. } = i.body else {
        return false;
    };
    op.compare
        && !op.offset
        && !op.bias
        && !op.advanced()
        && !op.query
        && !op.load
        && dmask == 1
        && !unorm
        && r.host.is_none()
        && view_shape(r).dim == ViewDim::Cube
        && r.bits == 16
        && r.components == 1
        && r.desc.num_format() == 0
        && r.desc.dst_sel()[0] == 4
}

/// Whether the shaped route can execute this instruction and sampler. Runtime
/// planning and translation share this decision.
pub(super) fn route_reason(
    i: &Instruction,
    r: &Resource,
    sampler: Option<&Sampler>,
) -> Result<(), NativeReason> {
    use NativeReason as N;
    let op = Operation::parse(i.name()).ok_or(N::Opcode)?;
    if op.query {
        return Err(N::Query);
    }
    if op.advanced() {
        return Err(N::GradientFeature);
    }
    let ty = r.desc.rsrc_type();
    if r.host.is_none() && matches!(r.desc.num_format(), 2 | 3 | 6) {
        // Scaled/OGL conversions happen before filtering; no native format has them.
        return Err(N::NumberFormat);
    }
    if op.load {
        if r.host.is_some() {
            return Err(N::Load);
        }
        if ty == 11 {
            // OpImageFetch has no cube form; a 2D-array view would be a second image.
            return Err(N::ShapeFeature);
        }
        return Ok(());
    }
    if op.compare && !depth16_cube_compare(i, r) {
        return Err(N::Comparison);
    }
    let sampler = sampler.ok_or(N::SamplerFeature)?;
    let w = sampler.words();
    let s = opgpu_gcn::interp::texture::Sampler::decode_native(w).map_err(|_| N::SamplerFeature)?;
    // A compare result is not blended between two levels here (the shader's mip
    // lerp is for colour views): one level per sample.
    if op.compare
        && s.mip == 2
        && !(op.zero || r.desc.last_level() == r.desc.base_level())
    {
        return Err(N::Comparison);
    }
    // An anisotropic sampler with an explicit level (ADR-019 amendment 2026-12-10):
    // the host sampler keeps the guest's maxAnisotropy and filters the level the
    // shader selects exactly, which is the accepted gap. With an implicit level the
    // shaped route computes the isotropic GCN LOD itself, not the anisotropic level
    // selection the gap admits, so that form keeps the refusal. Integer views have no
    // anisotropic host sampler (Vulkan filters only float views; the plain route in
    // native.rs refuses formats 4 and 5 the same way), even with ANISO_POINT.
    if opgpu_gcn::interp::texture::Sampler::anisotropy(w).map_err(|_| N::SamplerFeature)? != 0
        && (!(op.lod || op.zero) || matches!(r.desc.num_format(), 4 | 5))
    {
        return Err(N::Anisotropy);
    }
    let (clamp_z, z_filter, no_cube_wrap) = sampler_extra(w);
    let unnormalized = matches!(i.body, Body::Mimg { unorm: true, .. }) || s.unnormalized;
    let clamp = [s.clamp[0], s.clamp[1], clamp_z];
    let axes = match ty {
        8 | 12 => 1,
        10 => 3,
        _ => 2,
    };
    if ty == 11 {
        if unnormalized || op.offset || no_cube_wrap {
            return Err(N::ShapeFeature);
        }
        // Vulkan cube sampling ignores address modes (clamp to edge, seamless).
        // Admit the mode that has the same meaning inside a face.
        if clamp[..2].iter().any(|&m| m != 2) {
            return Err(N::AddressMode);
        }
    } else if clamp[..axes].iter().any(|m| !matches!(m, 0 | 1 | 2 | 6)) {
        return Err(N::AddressMode);
    }
    if s.xy[0] != s.xy[1] {
        return Err(N::MixedMinMag);
    }
    if ty == 10 && z_filter != 0 && z_filter != if s.xy[0] == 1 { 2 } else { 1 } {
        return Err(N::ShapeFeature);
    }
    if matches!(r.desc.num_format(), 4 | 5) && (s.xy[0] == 1 || s.mip == 2) {
        return Err(N::IntegerFiltering);
    }
    // GCN applies missing-component defaults before the border colour; a host
    // view may substitute them afterwards (as host.rs).
    if r.components < 4 && clamp[..axes].contains(&6) {
        return Err(N::ShapeFeature);
    }
    Ok(())
}

/// Spatial axes the coordinate carries: 1D, 2D (and cube faces), volume.
fn axes(r: &Resource) -> usize {
    match r.desc.rsrc_type() {
        8 | 12 => 1,
        10 => 3,
        _ => 2,
    }
}

fn level_extent(c: &mut Ctx, size0: Word, level: Word) -> CResult<Word> {
    let t = c.s.t.u32;
    let size = c.s.shr(t, size0, level)?;
    let one = c.s.u32c(1);
    Ok(c.s.ext(t, crate::spv::glsl::U_MAX, &[size, one])?)
}

/// GCN implicit LOD (sampling.rs implicit_lod) over the view's spatial axes,
/// including a volume's `z`. Level-zero extents; the caller subtracts BASE_LEVEL.
fn implicit_lod(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    q: Quad,
    unnorm: bool,
    go: Word,
) -> CResult<Word> {
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let t = c.s.t.u32;
    let lane = c.lane(o)?;
    let (one, two) = (c.s.u32c(1), c.s.u32c(2));
    let row = c.s.and(t, lane, two)?;
    let row = c.s.nz(row)?;
    let col = c.s.and(t, lane, one)?;
    let col = c.s.nz(col)?;
    let mut sources = vec![q.xy[0]];
    if axes(r) >= 2 {
        sources.push(q.xy[1]);
    }
    if let Some(z) = q.z {
        sources.push(z);
    }
    let mut length = [c.s.u32c(0); 2];
    for (k, source) in sources.iter().enumerate() {
        let mut v = [0; 4];
        for m in 0..4 {
            let f = finite(c, o, source[m], go)?;
            v[m] = c.s.op1(Op::Bitcast, t, f)?;
        }
        let x0 = c.s.select(t, row, v[2], v[0])?;
        let x1 = c.s.select(t, row, v[3], v[1])?;
        let y0 = c.s.select(t, col, v[1], v[0])?;
        let y1 = c.s.select(t, col, v[3], v[2])?;
        for (axis, (a, b)) in [(x0, x1), (y0, y1)].into_iter().enumerate() {
            let mut d = sampling::sub(&mut c.s, b, a)?;
            if !unnorm {
                let size = if k < 2 {
                    r.parameter(c, o, r.raw.len() + k)?
                } else {
                    r.parameter(c, o, r.depth_parameter())?
                };
                let scale = c.s.op1(Op::ConvertUToF, c.s.t.f32, size)?;
                let scale = c.s.op1(Op::Bitcast, t, scale)?;
                d = sampling::arithmetic(&mut c.s, d, scale, true)?;
            }
            let square = sampling::arithmetic(&mut c.s, d, d, true)?;
            length[axis] = sampling::arithmetic(&mut c.s, length[axis], square, false)?;
        }
    }
    let rho = c.s.ext(t, crate::spv::glsl::U_MAX, &length)?;
    let bits = sampling::log_lod(&mut c.s, rho)?;
    let lod = c.s.op1(Op::Bitcast, c.s.t.f32, bits)?;
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let zero = fc(&mut c.s, 0.0);
    Ok(c.s.b.phi(c.s.t.f32, None, [(lod, tail), (zero, head)])?)
}

/// sampling::clamp with the level range of the view: T# MIN_LOD and the S#
/// MIN/MAX_LOD, then [0, LAST_LEVEL - BASE_LEVEL] (relative LOD).
fn clamp(c: &mut Ctx, o: usize, r: &Resource, sampler: &Sampler, v: Word) -> CResult<Word> {
    let f32t = c.s.t.f32;
    let tmin = r.parameter(c, o, r.raw.len() + 2)?;
    let min = sampler.parameter(c, o, 4)?;
    let max = sampler.parameter(c, o, 5)?;
    let tmin = c.s.op1(Op::Bitcast, f32t, tmin)?;
    let min = c.s.op1(Op::Bitcast, f32t, min)?;
    let max = c.s.op1(Op::Bitcast, f32t, max)?;
    let lo = c.s.ext(f32t, crate::spv::glsl::FCLAMP, &[tmin, min, max])?;
    let v = c.s.ext(f32t, crate::spv::glsl::FCLAMP, &[v, lo, max])?;
    let z = fc(&mut c.s, 0.0);
    let last = fc(&mut c.s, (r.desc.last_level() - r.desc.base_level()) as f32);
    Ok(c.s.ext(f32t, crate::spv::glsl::FCLAMP, &[v, z, last])?)
}

/// Texel offset of axis `k` (8.2.4: six-bit signed X [5:0], Y [13:8], Z [21:16]).
fn offset(c: &mut Ctx, word: Word, k: usize) -> CResult<Word> {
    let t = c.s.t.u32;
    let shift = c.s.u32c((26 - 8 * k) as u32);
    let v = c.s.shl(t, word, shift)?;
    let v = c.s.as_i32(v)?;
    let shift = c.s.u32c(26);
    let v = c.s.sar(c.s.t.i32, v, shift)?;
    Ok(c.s.op1(Op::ConvertSToF, c.s.t.f32, v)?)
}

/// (face, guest layer as f32) of a cube `face_id`, clamped as described above.
fn cube_face(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    dim: ViewDim,
    face_id: Word,
) -> CResult<(Word, Word)> {
    let t = c.s.t.u32;
    let f32t = c.s.t.f32;
    let v = c.s.ext(f32t, crate::spv::glsl::FLOOR, &[face_id])?;
    let zmax = if dim == ViewDim::Cube {
        fc(&mut c.s, 5.0)
    } else {
        // 8 * cubes - 3 from the exact T# word 5: (LAST - BASE + 1) / 6 cubes.
        let w5 = r.parameter(c, o, 5)?;
        let mask = c.s.u32c(0x1fff);
        let base = c.s.and(t, w5, mask)?;
        let sh = c.s.u32c(13);
        let last = c.s.shr(t, w5, sh)?;
        let last = c.s.and(t, last, mask)?;
        let faces = c.s.sub(t, last, base)?;
        let one = c.s.u32c(1);
        let faces = c.s.add(t, faces, one)?;
        let six = c.s.u32c(6);
        let cubes = c.s.op2(Op::UDiv, t, faces, six)?;
        let three = c.s.u32c(3);
        let k8 = c.s.u32c(8);
        let eight = c.s.op2(Op::IMul, t, cubes, k8)?;
        let zmax = c.s.sub(t, eight, three)?;
        c.s.op1(Op::ConvertUToF, f32t, zmax)?
    };
    let zero = fc(&mut c.s, 0.0);
    let v = c.s.ext(f32t, crate::spv::glsl::FCLAMP, &[v, zero, zmax])?;
    let zi = c.s.op1(Op::ConvertFToU, t, v)?;
    let seven = c.s.u32c(7);
    let face = c.s.and(t, zi, seven)?;
    let five = c.s.u32c(5);
    let face = c.s.ext(t, crate::spv::glsl::U_MIN, &[face, five])?;
    let three = c.s.u32c(3);
    let layer = c.s.shr(t, zi, three)?;
    let layer = c.s.op1(Op::ConvertUToF, f32t, layer)?;
    Ok((face, layer))
}

/// Vulkan direction for face-space (u, v) in [0, 1] on `face` (+X, -X, +Y, -Y,
/// +Z, -Z): the inverse of the "Cube Map Face Selection" table with |ma| = 1.
fn cube_direction(c: &mut Ctx, face: Word, u: Word, v: Word) -> CResult<[Word; 3]> {
    let f32t = c.s.t.f32;
    let two = fc(&mut c.s, 2.0);
    let one = fc(&mut c.s, 1.0);
    let sc = fop(&mut c.s, Op::FMul, u, two)?;
    let sc = fop(&mut c.s, Op::FSub, sc, one)?;
    let tc = fop(&mut c.s, Op::FMul, v, two)?;
    let tc = fop(&mut c.s, Op::FSub, tc, one)?;
    let nsc = c.s.op1(Op::FNegate, f32t, sc)?;
    let ntc = c.s.op1(Op::FNegate, f32t, tc)?;
    let minus = fc(&mut c.s, -1.0);
    let is: Vec<Word> = (0..6)
        .map(|f| {
            let k = c.s.u32c(f);
            c.s.cmp(Op::IEqual, face, k)
        })
        .collect::<R<_>>()?;
    // +X ( 1, -tc, -sc)  -X (-1, -tc,  sc)  +Y ( sc,  1,  tc)
    // -Y ( sc, -1, -tc)  +Z ( sc, -tc,  1)  -Z (-sc, -tc, -1)
    let x = c.s.select(f32t, is[5], nsc, sc)?;
    let x = c.s.select(f32t, is[1], minus, x)?;
    let x = c.s.select(f32t, is[0], one, x)?;
    let y = c.s.select(f32t, is[3], minus, ntc)?;
    let y = c.s.select(f32t, is[2], one, y)?;
    let z = c.s.select(f32t, is[5], minus, one)?;
    let z = c.s.select(f32t, is[3], ntc, z)?;
    let z = c.s.select(f32t, is[2], tc, z)?;
    let z = c.s.select(f32t, is[1], sc, z)?;
    let z = c.s.select(f32t, is[0], nsc, z)?;
    Ok([x, y, z])
}

fn image_scalar(c: &mut Ctx, r: &Resource) -> Word {
    match r.desc.num_format() {
        4 if r.host.is_none() => c.s.t.u32,
        5 if r.host.is_none() => c.s.t.i32,
        _ => c.s.t.f32,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sample(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: &Sampler,
    image: Word,
    addr: &[Word],
    xy: [Word; 2],
    third: Option<Word>,
    da: bool,
    quad: Option<Quad>,
    unorm: bool,
    go: Word,
) -> CResult<[Word; 4]> {
    let modes = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words())
        .expect("admitted sampler");
    c.s.shape.native_samples += 1;
    let shape = view_shape(r);
    let cube = matches!(shape.dim, ViewDim::Cube | ViewDim::CubeArray);
    let t = c.s.t.u32;
    let f32t = c.s.t.f32;
    let n = axes(r);
    let base = r.desc.base_level();
    let unnormalized = unorm || modes.unnormalized;
    // Validate coordinates and level-zero texel coordinates as the other
    // hardware routes do, before any descriptor-dependent branch.
    let zero_u = c.s.u32c(0);
    let source = [xy[0], xy[1], third.unwrap_or(zero_u)];
    let mut size0 = [c.s.u32c(1); 3];
    let mut coords = [fc(&mut c.s, 0.0); 3];
    let mut offsets = [fc(&mut c.s, 0.0); 3];
    for k in 0..n {
        size0[k] = if k < 2 {
            r.parameter(c, o, r.raw.len() + k)?
        } else {
            r.parameter(c, o, r.depth_parameter())?
        };
        let mut value = finite(c, o, source[k], go)?;
        if cube {
            let one = fc(&mut c.s, 1.0);
            value = fop(&mut c.s, Op::FSub, value, one)?;
        }
        let texel = if unnormalized {
            value
        } else {
            let size = c.s.op1(Op::ConvertUToF, f32t, size0[k])?;
            fop(&mut c.s, Op::FMul, value, size)?
        };
        let bits = c.s.op1(Op::Bitcast, t, texel)?;
        finite(c, o, bits, go)?;
        coords[k] = value;
        if op.offset {
            offsets[k] = offset(c, addr[0], k)?;
        }
    }
    // The array slice or cube face_id (validated like any coordinate).
    let index = match (shape.dim, third) {
        (ViewDim::D2Array | ViewDim::Cube | ViewDim::CubeArray, Some(v)) => {
            Some(finite(c, o, v, go)?)
        }
        _ => None,
    };
    // DA clear on a cube (mod.rs cube_without_da: one cube at slices 0..5): the
    // public evidence covers the faces V_CUBEID produces. Whether the hardware
    // clamps a larger face_id or drops its slice part without DA is unmeasured,
    // so a live invocation outside [0, 6) stops instead of picking either rule.
    if let (true, false, Some(v)) = (cube, da, index) {
        let lo = fc(&mut c.s, 0.0);
        let hi = fc(&mut c.s, 6.0);
        let ge = c.s.cmp(Op::FOrdGreaterThanEqual, v, lo)?;
        let lt = c.s.cmp(Op::FOrdLessThan, v, hi)?;
        let inside = and(&mut c.s, ge, lt)?;
        let outside = not(&mut c.s, inside)?;
        let bad = and(&mut c.s, go, outside)?;
        c.fault_stop(Fault::ImageCoordinate, o, bad)?;
    }
    // GCN LOD relative to BASE_LEVEL (host.rs sample, module comment).
    let single = op.zero || modes.mip == 0 || r.desc.last_level() == base;
    let mut raw = fc(&mut c.s, 0.0);
    if let Some(q) = quad.filter(|_| !single && !op.lod) {
        let partial = not(&mut c.s, q.complete)?;
        let bad = and(&mut c.s, go, partial)?;
        c.fault_stop(Fault::ImageQuad, o, bad)?;
        raw = implicit_lod(c, o, r, q, unnormalized, go)?;
        if base != 0 {
            let b = fc(&mut c.s, base as f32);
            raw = fop(&mut c.s, Op::FSub, raw, b)?;
        }
    }
    if op.bias {
        let b = finite(c, o, addr[usize::from(op.offset)], go)?;
        raw = fop(&mut c.s, Op::FAdd, raw, b)?;
    }
    if op.lod {
        raw = finite(c, o, *addr.last().unwrap(), go)?;
    }
    let zero = c.s.u32c(0);
    let (l0, l1, weight) = if single {
        (zero, zero, None)
    } else {
        if !op.lod {
            let b = sampler.parameter(c, o, 6)?;
            let b = c.s.op1(Op::Bitcast, f32t, b)?;
            raw = fop(&mut c.s, Op::FAdd, raw, b)?;
        }
        let clamped = clamp(c, o, r, sampler, raw)?;
        if modes.mip == 1 {
            let half = fc(&mut c.s, 0.5);
            let round = if modes.preclamp {
                let v = fop(&mut c.s, Op::FAdd, raw, half)?;
                clamp(c, o, r, sampler, v)?
            } else {
                fop(&mut c.s, Op::FAdd, clamped, half)?
            };
            let l = c.s.op1(Op::ConvertFToU, t, round)?;
            (l, l, None)
        } else {
            let floor = c.s.ext(f32t, crate::spv::glsl::FLOOR, &[clamped])?;
            let l = c.s.op1(Op::ConvertFToU, t, floor)?;
            let one = c.s.u32c(1);
            let next = c.s.add(t, l, one)?;
            let last = c.s.u32c(r.desc.last_level() - base);
            let next = c.s.ext(t, crate::spv::glsl::U_MIN, &[next, last])?;
            let frac = fop(&mut c.s, Op::FSub, clamped, floor)?;
            let w = sampling::weight(&mut c.s, frac, modes.disable_lsb_ceil)?;
            (l, next, Some(w))
        }
    };
    let scalar = image_scalar(c, r);
    let integer = scalar != f32t;
    // The comparison reference (`depth16_cube_compare`), clamped to [0, 1] as GCN
    // does for fixed-point depth.
    let reference = if op.compare {
        let d = finite(c, o, addr[op.prefix() - 1], go)?;
        let (lo, hi) = (fc(&mut c.s, 0.0), fc(&mut c.s, 1.0));
        Some(c.s.ext(f32t, crate::spv::glsl::FCLAMP, &[d, lo, hi])?)
    } else {
        None
    };
    let v4 = c.s.b.type_vector(scalar, 4);
    let result_type = if reference.is_some() { f32t } else { v4 };
    let empty = c.s.b.constant_null(result_type);
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    // Slice/face selection is level independent.
    let (face, layer) = match (shape.dim, index) {
        (ViewDim::Cube | ViewDim::CubeArray, Some(v)) => {
            let (face, layer) = cube_face(c, o, r, shape.dim, v)?;
            (Some(face), Some(layer))
        }
        (ViewDim::D2Array, Some(v)) => (None, Some(c.s.ext(f32t, crate::spv::glsl::FLOOR, &[v])?)),
        (ViewDim::D2Array, None) => (None, Some(fc(&mut c.s, 0.0))),
        _ => (None, None),
    };
    let mut levels = vec![l0];
    if weight.is_some() {
        levels.push(l1);
    }
    let mut values = Vec::new();
    for &level in &levels {
        let absolute = if base == 0 {
            level
        } else {
            let b = c.s.u32c(base);
            c.s.add(t, level, b)?
        };
        let mut uv = [fc(&mut c.s, 0.5); 3];
        for k in 0..n {
            let size = level_extent(c, size0[k], absolute)?;
            let size = c.s.op1(Op::ConvertUToF, f32t, size)?;
            let mut value = if unnormalized {
                coords[k]
            } else {
                fop(&mut c.s, Op::FMul, coords[k], size)?
            };
            if op.offset {
                value = fop(&mut c.s, Op::FAdd, value, offsets[k])?;
            }
            if modes.xy[0] == 1 {
                // GCN's quantized bilinear (and Z) weight at this level's grid.
                let half = fc(&mut c.s, 0.5);
                let at = fop(&mut c.s, Op::FSub, value, half)?;
                let floor = c.s.ext(f32t, crate::spv::glsl::FLOOR, &[at])?;
                let frac = fop(&mut c.s, Op::FSub, at, floor)?;
                let w = sampling::weight(&mut c.s, frac, modes.disable_lsb_ceil)?;
                let w = c.s.op1(Op::Bitcast, f32t, w)?;
                value = fop(&mut c.s, Op::FAdd, floor, half)?;
                value = fop(&mut c.s, Op::FAdd, value, w)?;
            }
            uv[k] = fop(&mut c.s, Op::FDiv, value, size)?;
        }
        let components: Vec<Word> = match shape.dim {
            ViewDim::D2 => uv[..2].to_vec(),
            ViewDim::D2Array => vec![uv[0], uv[1], layer.unwrap()],
            ViewDim::D3 => uv.to_vec(),
            ViewDim::Cube | ViewDim::CubeArray => {
                let mut d = cube_direction(c, face.unwrap(), uv[0], uv[1])?.to_vec();
                if shape.dim == ViewDim::CubeArray {
                    d.push(layer.unwrap());
                }
                d
            }
        };
        let vty = c.s.b.type_vector(f32t, components.len() as u32);
        let coord = c.s.b.composite_construct(vty, None, components)?;
        let lod = c.s.op1(Op::ConvertUToF, f32t, level)?;
        values.push(if let Some(reference) = reference {
            c.s.b.image_sample_dref_explicit_lod(
                f32t,
                None,
                image,
                coord,
                reference,
                rspirv::spirv::ImageOperands::LOD,
                [rspirv::dr::Operand::IdRef(lod)],
            )?
        } else {
            c.s.b.image_sample_explicit_lod(
                v4,
                None,
                image,
                coord,
                rspirv::spirv::ImageOperands::LOD,
                [rspirv::dr::Operand::IdRef(lod)],
            )?
        });
    }
    let value = if let Some(w) = weight {
        // GCN's exact mip lerp on the two host-filtered levels (float views only).
        let mut out = [zero; 4];
        for (k, v) in out.iter_mut().enumerate() {
            let a = c.s.b.composite_extract(f32t, None, values[0], [k as u32])?;
            let a = c.s.op1(Op::Bitcast, t, a)?;
            let b = c.s.b.composite_extract(f32t, None, values[1], [k as u32])?;
            let b = c.s.op1(Op::Bitcast, t, b)?;
            let mixed = sampling::lerp(&mut c.s, a, b, w)?;
            *v = c.s.op1(Op::Bitcast, f32t, mixed)?;
        }
        c.s.b.composite_construct(v4, None, out)?
    } else {
        values[0]
    };
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let value = c.s.b.phi(result_type, None, [(value, tail), (empty, head)])?;
    if reference.is_some() {
        // DMASK 1 through DST_SEL X (`depth16_cube_compare`): the compare result.
        let mut out = [zero; 4];
        out[0] = c.s.op1(Op::Bitcast, t, value)?;
        return Ok(out);
    }
    let one = c.s.u32c(if integer { 1 } else { 1f32.to_bits() });
    let mut out = [zero; 4];
    for (k, sel) in r.desc.dst_sel().into_iter().enumerate() {
        out[k] = match sel {
            0 => zero,
            1 => one,
            n => {
                let component = c.s.b.composite_extract(scalar, None, value, [n - 4])?;
                if scalar == t {
                    component
                } else {
                    c.s.op1(Op::Bitcast, t, component)?
                }
            }
        };
    }
    Ok(out)
}

/// `image_load`/`image_load_mip` of a shaped view through its unsigned raw view.
#[allow(clippy::too_many_arguments)]
pub(super) fn load(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    image: Word,
    addr: &[Word],
    xy: [Word; 2],
    third: Option<Word>,
    go: Word,
) -> CResult<[Word; 4]> {
    c.s.shape.native_samples += 1;
    let shape = view_shape(r);
    let t = c.s.t.u32;
    let base = r.desc.base_level();
    let zero = c.s.u32c(0);
    let mip = if op.lod { *addr.last().unwrap() } else { zero };
    let rel_last = c.s.u32c(r.desc.last_level() - base);
    let mut inside = c.s.cmp(Op::ULessThanEqual, mip, rel_last)?;
    // Never shift by an out-of-range level: SPIR-V leaves shifts >= 32 undefined.
    let level = c.s.select(t, inside, mip, zero)?;
    let b = c.s.u32c(base);
    let absolute = c.s.add(t, level, b)?;
    let n = axes(r);
    let source = [xy[0], xy[1], third.unwrap_or(zero)];
    let mut coord = vec![zero; 2];
    for k in 0..n {
        let size0 = if k < 2 {
            r.parameter(c, o, r.raw.len() + k)?
        } else {
            r.parameter(c, o, r.depth_parameter())?
        };
        let size = level_extent(c, size0, absolute)?;
        let ok = c.s.cmp(Op::ULessThan, source[k], size)?;
        inside = and(&mut c.s, inside, ok)?;
        if k < 2 {
            coord[k] = source[k];
        } else {
            coord.push(source[k]);
        }
    }
    if shape.dim == ViewDim::D2Array {
        // View-relative slice (DA=0: slice zero), bounded by LAST - BASE.
        let slice = third.unwrap_or(zero);
        let w5 = r.parameter(c, o, 5)?;
        let mask = c.s.u32c(0x1fff);
        let first = c.s.and(t, w5, mask)?;
        let sh = c.s.u32c(13);
        let last = c.s.shr(t, w5, sh)?;
        let last = c.s.and(t, last, mask)?;
        let span = c.s.sub(t, last, first)?;
        let ok = c.s.cmp(Op::ULessThanEqual, slice, span)?;
        inside = and(&mut c.s, inside, ok)?;
        coord.push(slice);
    }
    let read = and(&mut c.s, go, inside)?;
    let ty = view_image_type(&mut c.s, t, shape.dim);
    let v4 = c.s.b.type_vector(t, 4);
    let empty = c.s.b.constant_null(v4);
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(read, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let raw_image = c.s.b.image(ty, None, image)?;
    let ivec = c.s.b.type_vector(t, coord.len() as u32);
    let coords = c.s.b.composite_construct(ivec, None, coord)?;
    let value = c.s.b.image_fetch(
        v4,
        None,
        raw_image,
        coords,
        Some(rspirv::spirv::ImageOperands::LOD),
        [rspirv::dr::Operand::IdRef(level)],
    )?;
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let value = c.s.b.phi(v4, None, [(value, tail), (empty, head)])?;
    let integer = matches!(r.desc.num_format(), 4 | 5);
    let one = c.s.u32c(if integer { 1 } else { 1f32.to_bits() });
    let mut canonical = [zero, zero, zero, one];
    for (k, v) in canonical.iter_mut().enumerate().take(r.components as usize) {
        let raw = c.s.b.composite_extract(t, None, value, [k as u32])?;
        *v = mem::image_to_reg(&mut c.s, raw, r.bits, r.desc.num_format())?;
    }
    let mut out = [zero; 4];
    for (k, sel) in r.desc.dst_sel().into_iter().enumerate() {
        let v = match sel {
            0 => zero,
            1 => one,
            n => canonical[(n - 4) as usize],
        };
        out[k] = c.s.select(t, inside, v, zero)?;
    }
    Ok(out)
}
