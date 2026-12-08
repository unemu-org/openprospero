// SPDX-License-Identifier: BSD-2-Clause
//! GCN ROUND_TRUNCATE oracle for narrow float colour targets (binary16 and
//! the unsigned 11/10-bit floats of COLOR_10_11_11), shared by the colour
//! format and MRT tests. Search over the encodings, not bit manipulation, so
//! it is independent of the shader's integer implementation.

/// The largest-magnitude finite encoding of a float format with a 5-bit
/// exponent (bias 15) and `mantissa` bits whose value does not exceed |v|
/// (round toward zero, overflow to the largest finite value). Signed formats
/// set `sign_bit` for negative inputs; unsigned formats store 0 for them, as
/// Vulkan converts a negative value to an unsigned format.
pub fn truncated(v: f32, mantissa: u32, sign_bit: Option<u32>) -> u32 {
    let decode = |e: u32| -> f64 {
        let (exp, m) = (e >> mantissa, e & ((1 << mantissa) - 1));
        let frac = f64::from(m) / f64::from(1u32 << mantissa);
        if exp == 0 {
            frac * 2f64.powi(-14)
        } else {
            (1.0 + frac) * 2f64.powi(exp as i32 - 15)
        }
    };
    let finite = (31 << mantissa) - 1;
    let magnitude = f64::from(v).abs();
    let best = (0..=finite)
        .rev()
        .find(|&e| decode(e) <= magnitude)
        .unwrap();
    match sign_bit {
        Some(bit) if v.is_sign_negative() => best | 1 << bit,
        Some(_) => best,
        None if v < 0.0 => 0,
        None => best,
    }
}

/// Binary16 bits of `v` under ROUND_TRUNCATE (infinities kept).
pub fn half_bits(v: f32) -> u16 {
    if v.is_infinite() {
        return if v > 0.0 { 0x7c00 } else { 0xfc00 };
    }
    truncated(v, 10, Some(15)) as u16
}

/// COLOR_10_11_11 (B10G11R11 UFLOAT) texel of truncated R, G, B.
pub fn b10g11r11_bytes([r, g, b, _]: [f32; 4]) -> Vec<u8> {
    (truncated(r, 6, None) | truncated(g, 6, None) << 11 | truncated(b, 5, None) << 22)
        .to_le_bytes()
        .to_vec()
}
