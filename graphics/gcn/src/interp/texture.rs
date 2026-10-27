// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Software 2D texture rules for the interpreter and recompiler differential.
//!
//! READ: Sea Islands ISA 8.2.6; Mesa gfx7.json, ac_descriptors.c and RADV's
//! eight-bit subTexelPrecisionBits/mipmapPrecisionBits. ASSUMED: exact rounding,
//! fine-quad Euclidean footprint, RTE/FTZ float filtering and the deterministic
//! log approximation below. See `docs/research/port-8e-images.md` for sources
//! and the supervisor's accepted precision deviation. These are not PS4 measurements.

use super::{fp, ImageRequest};

/// Fraction bits for spatial/mip weights (Mesa RADV reports eight for GFX7).
pub const WEIGHT_BITS: u32 = 8;
/// Iterations extracting log2 fractional bits; shared by SPIR-V lowering.
pub const LOG_STEPS: u32 = 8;

/// Validated S# modes. Admission is shared with gcn-spirv; fields retain GFX7 enums.
#[derive(Clone, Copy, Debug)]
pub struct Sampler {
    /// Clamp/wrap X and Y (0..7).
    pub clamp: [u32; 2],
    /// Magnification/minification filter: point 0, linear 1.
    pub xy: [u32; 2],
    /// Mip filter: none 0, point 1, linear 2.
    pub mip: u32,
    /// Unnormalized coordinates.
    pub unnormalized: bool,
    /// Minimum/maximum LOD, 4.8 converted to f32.
    pub lod: [f32; 2],
    /// Signed primary LOD bias.
    pub bias: f32,
    /// Eight comparison functions.
    pub compare: u32,
    /// Transparent black, opaque black, opaque white.
    pub border: u32,
    /// Add half before point-mip clamp (ISA field MIP_POINT_PRECLAMP).
    pub preclamp: bool,
    /// Suppress the ISA's upward filter rounding; use RTE (ASSUMED).
    pub disable_lsb_ceil: bool,
}
impl Sampler {
    /// Validate semantic modes; anisotropy, reduction and custom borders stay errors.
    pub fn decode(w: [u32; 4]) -> Result<Self, &'static str> {
        let xy = [w[2] >> 20 & 3, w[2] >> 22 & 3];
        if w[0] >> 9 & 7 != 0 || xy.iter().any(|v| *v >= 2) {
            return Err("sampler anisotropic filtering");
        }
        let mip = w[2] >> 26 & 3;
        if mip == 3 {
            return Err("sampler reserved MIP_FILTER");
        }
        if w[2] >> 24 & 3 == 3 {
            return Err("sampler reserved Z_FILTER");
        }
        // Z filtering is unused by a 2D view. Coordinate truncation, degamma,
        // secondary bias/reduction and perf snapping have no guessed semantics.
        if w[0] & 0xefff_0e00 != 0 {
            return Err("sampler threshold/bias/truncation/degamma/FILTER_MODE");
        }
        if w[2] & 0x800f_c000 != 0 || w[3] & 0x3fff_f000 != 0 {
            return Err("sampler secondary bias/UPGRADED_DEPTH/reserved mode");
        }
        if w[1] >> 24 & 15 != 0 {
            return Err("sampler PERF_MIP snapping");
        }
        let border = w[3] >> 30;
        if border == 3 {
            return Err("sampler custom border colour table");
        }
        let lod = [
            (w[1] & 4095) as f32 / 256.0,
            (w[1] >> 12 & 4095) as f32 / 256.0,
        ];
        if lod[0] > lod[1] {
            return Err("sampler MIN_LOD exceeds MAX_LOD");
        }
        Ok(Self {
            clamp: [w[0] & 7, w[0] >> 3 & 7],
            xy,
            mip,
            unnormalized: w[0] & (1 << 15) != 0,
            lod,
            bias: ((w[2] << 18) as i32 >> 18) as f32 / 256.0,
            compare: w[0] >> 12 & 7,
            border,
            preclamp: w[2] & (1 << 28) != 0,
            disable_lsb_ceil: w[2] & (1 << 29) != 0,
        })
    }
}

/// Described image view. Addressing/format decoding belongs to the texture backend.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Level-zero width and height.
    pub size: [u32; 2],
    /// Last accessible mip (base level is zero).
    pub last: u32,
    /// T# minimum LOD.
    pub min_lod: f32,
    /// Integer formats cannot be linearly filtered or depth-compared.
    pub integer: bool,
    /// T# destination selectors.
    pub swizzle: [u32; 4],
}

/// Backend for software sampling: descriptor admission and converted texels only.
pub trait Texels {
    /// Resolve the raw T# (R128 has zero upper words).
    fn view(&mut self, request: &ImageRequest) -> Result<View, &'static str>;
    /// Read a valid in-range texel, with missing components defaulted, before swizzle.
    fn texel(
        &mut self,
        request: &ImageRequest,
        level: u32,
        xy: [u32; 2],
    ) -> Result<[u32; 4], &'static str>;
}

/// Exact CPU-side float primitive used by the assumed texture arithmetic: RTE, FTZ,
/// signed zero and GCN NaN propagation. The texture unit does not use wave MODE.
pub fn add(a: u32, b: u32) -> u32 {
    let m = fp::Mode::of(0xc0);
    m.output(m.input(a) + m.input(b), &[a, b])
}
/// Texture float multiply, with the same policy as [`add`].
pub fn mul(a: u32, b: u32) -> u32 {
    let m = fp::Mode::of(0xc0);
    m.output(m.input(a) * m.input(b), &[a, b])
}
fn sub(a: u32, b: u32) -> u32 {
    add(a, b ^ 0x8000_0000)
}
/// Lerp in a fixed multiply/multiply/add order, with exact endpoint selection.
pub fn lerp(a: u32, b: u32, w: f32) -> u32 {
    if w == 0.0 {
        return a;
    }
    if w == 1.0 {
        return b;
    }
    add(
        mul(a, sub(1f32.to_bits(), w.to_bits())),
        mul(b, w.to_bits()),
    )
}
/// Quantize a fraction to the eight-bit grid; RTE or the ISA's upward rounding.
pub fn weight(x: f32, disable_ceil: bool) -> f32 {
    let v = x * (1u32 << WEIGHT_BITS) as f32;
    (if disable_ceil {
        v.round_ties_even()
    } else {
        v.ceil()
    }) / (1u32 << WEIGHT_BITS) as f32
}
/// Deterministic 1/256 LOD from a squared footprint; integer Q31 log2 iterations.
/// Zero footprint returns negative infinity. No host log2 or sqrt approximation.
pub fn log_lod(rho2: u32) -> u32 {
    if rho2 & 0x7fff_ffff == 0 {
        return f32::NEG_INFINITY.to_bits();
    }
    let exponent = ((rho2 >> 23) & 255) as i32 - 127;
    let mut x = u64::from((rho2 & 0x7f_ffff) | 0x80_0000) << 8;
    let mut fraction = 0;
    for _ in 0..LOG_STEPS {
        let square = x * x;
        let bit = square >> 63;
        x = square >> (31 + bit);
        fraction = (fraction << 1) | bit as i32;
    }
    ((exponent * 128 + (fraction + 1) / 2) as f32 / 256.0).to_bits()
}
/// General fine-quad footprint: max squared lengths of the X/Y derivative vectors.
pub fn implicit_lod(q: [[u32; 4]; 2], lane: usize, size: [u32; 2], unnormalized: bool) -> u32 {
    let mut lengths = [0u32; 2];
    for (axis, length) in lengths.iter_mut().enumerate() {
        let a = if axis == 0 { lane & 2 } else { lane & 1 };
        let b = a | (1 << axis);
        for k in 0..2 {
            let mut d = sub(q[k][b], q[k][a]);
            if !unnormalized {
                d = mul(d, (size[k] as f32).to_bits());
            }
            *length = add(*length, mul(d, d));
        }
    }
    log_lod(lengths[0].max(lengths[1]))
}
fn finite(bits: u32) -> Result<f32, &'static str> {
    let abs = bits & 0x7fff_ffff;
    if (abs > 0 && abs < 0x0080_0000) || abs >= 1_048_576f32.to_bits() {
        return Err("image coordinate outside the admitted finite domain");
    }
    Ok(f32::from_bits(bits))
}
fn wrap(x: i32, n: u32, mode: u32) -> Option<u32> {
    let n = n as i32;
    Some(match mode {
        0 => x.rem_euclid(n) as u32,
        1 => {
            let a = x.rem_euclid(2 * n);
            (if a < n { a } else { 2 * n - 1 - a }) as u32
        }
        2 | 3 => x.clamp(0, n - 1) as u32,
        _ => {
            if x < 0 || x >= n {
                return None;
            }
            x as u32
        }
    })
}
fn compare(a: f32, b: f32, f: u32) -> bool {
    match f {
        0 => false,
        1 => a < b,
        2 => a == b,
        3 => a <= b,
        4 => a > b,
        5 => a != b,
        6 => a >= b,
        _ => true,
    }
}

/// Execute supported MIMG over a backend, including bilinear/trilinear and PCF.
/// The interpreter supplies quad snapshots, so loops and aliases see current VGPRs.
pub fn sample(backend: &mut dyn Texels, q: &ImageRequest) -> Result<[u32; 4], &'static str> {
    if !matches!(
        q.name,
        "image_load"
            | "image_load_mip"
            | "image_get_lod"
            | "image_sample"
            | "image_sample_l"
            | "image_sample_b"
            | "image_sample_lz"
            | "image_sample_c"
            | "image_sample_c_l"
            | "image_sample_c_b"
            | "image_sample_c_lz"
            | "image_sample_o"
            | "image_sample_l_o"
            | "image_sample_b_o"
            | "image_sample_lz_o"
            | "image_sample_c_o"
            | "image_sample_c_l_o"
            | "image_sample_c_b_o"
            | "image_sample_c_lz_o"
    ) {
        return Err("software texture opcode");
    }
    if q.da || q.tfe || q.lwe {
        return Err("software texture DA/TFE/LWE");
    }
    let view = backend.view(q)?;
    if view.size.iter().any(|n| *n == 0 || *n > 16384)
        || view.last > view.size[0].max(view.size[1]).ilog2()
        || !view.min_lod.is_finite()
        || !(0.0..16.0).contains(&view.min_lod)
        || view.swizzle.iter().any(|s| !matches!(s, 0 | 1 | 4..=7))
    {
        return Err("software texture view");
    }
    let load = matches!(q.name, "image_load" | "image_load_mip");
    let query = q.name == "image_get_lod";
    let parts: Vec<_> = q.name.split('_').collect();
    let offset = parts.contains(&"o");
    let cmp = parts.contains(&"c");
    let bias = parts.contains(&"b");
    let explicit = parts.contains(&"l");
    let zero = parts.contains(&"lz");
    if q.dmask == 0 || (query && q.dmask & !3 != 0) || (cmp && q.dmask != 1) {
        return Err("software texture DMASK");
    }
    let s = if load {
        None
    } else {
        Some(Sampler::decode(q.sampler.ok_or("missing S#")?)?)
    };
    if let Some(s) = s {
        if view.integer && (s.xy.contains(&1) || s.mip == 2 || cmp) {
            return Err("linear/comparison sampling of an integer image");
        }
    }
    let dimensions = if q.resource[3] >> 28 == 8 { 1 } else { 2 };
    let body = usize::from(offset) + usize::from(cmp) + usize::from(bias);
    let count = body + dimensions + usize::from(explicit || q.name == "image_load_mip");
    if q.addr.len() != count || q.quad_addr.len() != count {
        return Err("software texture address span");
    }
    let xy = [
        q.addr[body],
        if dimensions == 1 { 0 } else { q.addr[body + 1] },
    ];
    let implicit = !load
        && !explicit
        && !zero
        && (query
            || s.unwrap().xy[0] != s.unwrap().xy[1]
            || (s.unwrap().mip != 0 && view.last != 0));
    let mut raw = 0.0;
    if !load {
        for v in xy {
            finite(v)?;
        }
        if implicit {
            if q.quad_exec != 15 {
                return Err("image derivatives require a complete quad");
            }
            let quad = [
                q.quad_addr[body],
                if dimensions == 1 {
                    [0; 4]
                } else {
                    q.quad_addr[body + 1]
                },
            ];
            for a in quad {
                for v in a {
                    finite(v)?;
                }
            }
            raw = f32::from_bits(implicit_lod(
                quad,
                q.lane & 3,
                view.size,
                q.unorm || s.unwrap().unnormalized,
            ));
        }
        if bias {
            raw = f32::from_bits(add(
                raw.to_bits(),
                finite(q.addr[usize::from(offset)])?.to_bits(),
            ));
        }
        if explicit {
            raw = finite(*q.addr.last().unwrap())?;
        }
        if !explicit && !zero {
            raw = f32::from_bits(add(raw.to_bits(), s.unwrap().bias.to_bits()));
        }
    }
    let clamped = s.map_or(raw, |s| {
        raw.max(s.lod[0].max(view.min_lod))
            .min(s.lod[1])
            .clamp(0.0, view.last as f32)
    });
    if query {
        return Ok([clamped.to_bits(), raw.to_bits(), 0, 0]);
    }
    let linear = s.is_some_and(|s| s.xy[usize::from(clamped > 0.0)] == 1);
    let (l0, l1, mw) = if load {
        let l = if q.name.ends_with("_mip") {
            *q.addr.last().unwrap()
        } else {
            0
        };
        (l, l, 0.0)
    } else {
        let s = s.unwrap();
        if zero || s.mip == 0 {
            (0, 0, 0.0)
        } else if s.mip == 1 {
            let l = if s.preclamp {
                (raw + 0.5)
                    .max(s.lod[0].max(view.min_lod))
                    .min(s.lod[1])
                    .clamp(0.0, view.last as f32)
                    .floor()
            } else {
                (clamped + 0.5).floor()
            } as u32;
            (l, l, 0.0)
        } else {
            let l = clamped.floor() as u32;
            (
                l,
                (l + 1).min(view.last),
                weight(clamped - l as f32, s.disable_lsb_ceil),
            )
        }
    };
    let mut values = [[0; 4]; 2];
    for (li, level) in [l0, l1].into_iter().enumerate() {
        if li == 1 && (mw == 0.0 || l1 == l0) {
            values[1] = values[0];
            continue;
        }
        if li == 0 && mw == 1.0 {
            continue;
        }
        if level > view.last {
            continue;
        }
        let size = view.size.map(|n| (n >> level).max(1));
        let mut base = [0i32; 2];
        let mut w = [0f32; 2];
        for k in 0..dimensions {
            if load {
                base[k] = xy[k] as i32;
                continue;
            }
            let s = s.unwrap();
            let mode = s.clamp[k];
            let mut v = finite(xy[k])?;
            if !(q.unorm || s.unnormalized) {
                v = f32::from_bits(mul(v.to_bits(), (size[k] as f32).to_bits()));
            }
            finite(v.to_bits())?;
            if offset {
                let o = ((q.addr[0] << (26 - 8 * k)) as i32) >> 26;
                v = f32::from_bits(add(v.to_bits(), (o as f32).to_bits()));
            }
            if matches!(mode, 3 | 5 | 7) {
                v = v.abs();
            }
            if matches!(mode, 4 | 5) {
                v = v.clamp(0.0, size[k] as f32);
            }
            if linear {
                v = f32::from_bits(sub(v.to_bits(), 0.5f32.to_bits()));
            }
            base[k] = v.floor() as i32;
            if linear {
                w[k] = weight(v - v.floor(), s.disable_lsb_ceil);
            }
        }
        let mut taps = [[0; 4]; 4];
        for (tap, result) in taps.iter_mut().enumerate() {
            if (tap & 1 == 0 && w[0] == 1.0)
                || (tap & 1 != 0 && w[0] == 0.0)
                || (tap & 2 == 0 && w[1] == 1.0)
                || (tap & 2 != 0 && w[1] == 0.0)
            {
                continue;
            }
            let mut coord = [0; 2];
            let mut inside = true;
            for k in 0..dimensions {
                let x = base[k] + ((tap >> k) & 1) as i32;
                let mapped = if load {
                    (x >= 0 && x < size[k] as i32).then_some(x as u32)
                } else {
                    let mode = s.unwrap().clamp[k];
                    wrap(
                        x,
                        size[k],
                        if !linear && matches!(mode, 4 | 5) {
                            2
                        } else {
                            mode
                        },
                    )
                };
                if let Some(x) = mapped {
                    coord[k] = x
                } else {
                    inside = false
                }
            }
            let one = if view.integer { 1 } else { 1f32.to_bits() };
            let raw = if inside {
                backend.texel(q, level, coord)?
            } else {
                match s.map_or(0, |s| s.border) {
                    0 => [0; 4],
                    1 => [0, 0, 0, one],
                    _ => [one; 4],
                }
            };
            *result = view.swizzle.map(|v| match v {
                0 => 0,
                1 => one,
                _ => raw[(v - 4) as usize],
            });
            if load && !inside {
                *result = [0; 4];
            }
            if cmp {
                result[0] = if compare(
                    finite(q.addr[usize::from(offset) + usize::from(bias)])?,
                    f32::from_bits(result[0]),
                    s.unwrap().compare,
                ) {
                    1f32.to_bits()
                } else {
                    0
                };
            }
        }
        for k in 0..4 {
            values[li][k] = lerp(
                lerp(taps[0][k], taps[1][k], w[0]),
                lerp(taps[2][k], taps[3][k], w[0]),
                w[1],
            );
        }
    }
    Ok(std::array::from_fn(|k| {
        lerp(values[0][k], values[1][k], mw)
    }))
}

/// Reuse the interpreter's exact unpacked format conversion for a texture backend.
pub fn component(raw: u32, bits: u32, nfmt: u8) -> Result<u32, &'static str> {
    if !matches!(bits, 8 | 16 | 32) {
        return Err("image component width");
    }
    if nfmt > 7 || (bits == 8 && nfmt == 7) || (bits == 32 && !matches!(nfmt, 4 | 5 | 7)) {
        return Err("image component format");
    }
    super::vmem::to_reg(raw, bits, nfmt).ok_or("image component format")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_log_is_within_the_eight_bit_lod_grid() {
        for e in -120..=120 {
            for m in (0..=0x7f_ffffu32).step_by(8191) {
                let bits = ((e + 127) as u32) << 23 | m;
                let got = f64::from(f32::from_bits(log_lod(bits)));
                let expected = f64::from(f32::from_bits(bits)).log2() / 2.0;
                assert!(
                    (got - expected).abs() < 1.0 / 512.0 + 1e-6,
                    "{bits:x}: {got} vs {expected}"
                );
            }
        }
        assert_eq!(log_lod(0), f32::NEG_INFINITY.to_bits());
        for e in -60..60 {
            assert_eq!(log_lod(((2 * e + 127) as u32) << 23), (e as f32).to_bits());
        }
    }

    #[test]
    fn weight_endpoints_ties_rounding_and_wrap() {
        assert_eq!(weight(0.5 / 256.0, true), 0.0);
        assert_eq!(weight(1.5 / 256.0, true), 2.0 / 256.0);
        assert_eq!(weight(0.25 / 256.0, false), 1.0 / 256.0);
        assert_eq!(weight(255.75 / 256.0, false), 1.0);
        assert_eq!(
            lerp(1f32.to_bits(), f32::NAN.to_bits(), 0.0),
            1f32.to_bits()
        );
        assert_eq!(lerp(0f32.to_bits(), 2f32.to_bits(), 0.25), 0.5f32.to_bits());
        assert_eq!(wrap(-1, 4, 0), Some(3));
        assert_eq!(wrap(-1, 4, 1), Some(0));
        assert_eq!(wrap(4, 4, 1), Some(3));
        assert_eq!(wrap(8, 4, 1), Some(0));
        assert_eq!(wrap(-1, 4, 2), Some(0));
        assert_eq!(wrap(-1, 4, 6), None);
    }
}
