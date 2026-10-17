// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Floating-point rules shared by the VALU: MODE (guide table 3.3), denormal flushing, NaN
//! results, minimum and maximum, half precision.
//!
//! Choices the guide does not make (open questions for the console,
//! `docs/research/port-gcn-interp.md`):
//!
//! * A flushed denormal becomes a zero of the same sign.
//! * A NaN result is the first NaN operand, quieted; a NaN produced from non-NaN operands
//!   (`inf - inf`, `0 * inf`, `sqrt(-1)`) is [`DEFAULT_NAN`], the value the guide gives for
//!   `0/0` in `V_DIV_FIXUP_F32`.

/// The NaN the guide's `V_DIV_FIXUP_F32` produces for `0/0` and `inf/inf`.
pub(crate) const DEFAULT_NAN: u32 = 0xffc0_0000;

/// The single-precision fields of MODE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mode {
    /// FP_ROUND[1:0]: 0 nearest even, 1 +inf, 2 -inf, 3 toward zero.
    pub round: u32,
    /// Flush denormal inputs (FP_DENORM[1:0] = 0 or 2).
    pub flush_in: bool,
    /// Flush denormal outputs (FP_DENORM[1:0] = 0 or 1).
    pub flush_out: bool,
    /// DX10_CLAMP: the CLAMP output modifier turns NaN into 0.
    pub dx10_clamp: bool,
    /// IEEE.
    pub ieee: bool,
}

impl Mode {
    pub fn of(mode: u32) -> Mode {
        let d = mode >> 4 & 3;
        Mode {
            round: mode & 3,
            flush_in: d == 0 || d == 2,
            flush_out: d == 0 || d == 1,
            dx10_clamp: mode >> 8 & 1 == 1,
            ieee: mode >> 9 & 1 == 1,
        }
    }
}

pub(crate) fn is_nan(x: u32) -> bool {
    x & 0x7fff_ffff > 0x7f80_0000
}

pub(crate) fn is_snan(x: u32) -> bool {
    is_nan(x) && x & 0x0040_0000 == 0
}

pub(crate) fn quiet(x: u32) -> u32 {
    x | 0x0040_0000
}

pub(crate) fn is_denorm(x: u32) -> bool {
    x & 0x7f80_0000 == 0 && x & 0x007f_ffff != 0
}

/// Flush a denormal to a zero of the same sign.
pub(crate) fn flush(x: u32) -> u32 {
    if is_denorm(x) {
        x & 0x8000_0000
    } else {
        x
    }
}

impl Mode {
    /// An input as the ALU sees it.
    pub fn input(&self, x: u32) -> f32 {
        f32::from_bits(if self.flush_in { flush(x) } else { x })
    }

    /// The bits of a result computed from `inputs` (bit patterns as given): NaN rule and
    /// output flushing.
    pub fn output(&self, r: f32, inputs: &[u32]) -> u32 {
        let r = r.to_bits();
        if is_nan(r) {
            return inputs
                .iter()
                .copied()
                .find(|&x| is_nan(x))
                .map_or(DEFAULT_NAN, quiet);
        }
        if self.flush_out {
            flush(r)
        } else {
            r
        }
    }
}

/// `V_MIN_F32` (guide 12-63), with the IEEE bit.
pub(crate) fn min(a: u32, b: u32, ieee: bool) -> u32 {
    minmax(a, b, ieee, |x, y| x < y)
}

/// `V_MAX_F32` (guide 12-60). Without IEEE the guide compares with `>=`, with IEEE `>`;
/// for the equal non-NaN values this changes only which signed zero is returned.
pub(crate) fn max(a: u32, b: u32, ieee: bool) -> u32 {
    if ieee {
        minmax(a, b, true, |x, y| x > y)
    } else {
        minmax(a, b, false, |x, y| x >= y)
    }
}

fn minmax(a: u32, b: u32, ieee: bool, pick_a: impl Fn(f32, f32) -> bool) -> u32 {
    if ieee {
        if is_snan(a) {
            return quiet(a);
        }
        if is_snan(b) {
            return quiet(b);
        }
    }
    if is_nan(a) {
        return b;
    }
    if is_nan(b) {
        return a;
    }
    if pick_a(f32::from_bits(a), f32::from_bits(b)) {
        a
    } else {
        b
    }
}

/// f32 to binary16, round to nearest even or toward zero.
pub(crate) fn f32_to_f16(x: u32, rtz: bool) -> u16 {
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xff) as i32;
    let man = x & 0x007f_ffff;
    if exp == 0xff {
        // inf, or NaN: keep the top mantissa bits, quiet.
        return if man == 0 {
            sign | 0x7c00
        } else {
            sign | 0x7e00 | (man >> 13) as u16
        };
    }
    let e = exp - 127 + 15;
    let full = man | 0x0080_0000; // 24-bit significand (exp != 0); denormal inputs underflow
    if exp == 0 {
        return sign; // f32 denormals are far below the f16 range
    }
    if e >= 0x1f {
        // overflow: RNE goes to inf, RTZ to the largest finite value
        return if rtz { sign | 0x7bff } else { sign | 0x7c00 };
    }
    let (mant, shift) = if e <= 0 {
        // f16 denormal: significand shifted right by 14 - e
        (full, (14 - e) as u32)
    } else {
        (full, 13)
    };
    if shift > 24 {
        return sign;
    }
    let mut q = mant >> shift;
    let rem = mant & ((1 << shift) - 1);
    let half = 1 << (shift - 1);
    if !rtz && (rem > half || (rem == half && q & 1 == 1)) {
        q += 1;
    }
    if e <= 0 {
        sign | q as u16
    } else {
        // q includes the implicit bit; adding it to the exponent field carries correctly
        sign | (((e as u32) << 10) + (q - 0x400)) as u16
    }
}

/// binary16 to f32 (exact).
pub(crate) fn f16_to_f32(h: u16) -> u32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = u32::from(h >> 10 & 0x1f);
    let man = u32::from(h & 0x3ff);
    if exp == 0x1f {
        return sign | 0x7f80_0000 | man << 13;
    }
    if exp == 0 {
        if man == 0 {
            return sign;
        }
        // denormal: value = man * 2^-24
        let v = man as f32 * f32::from_bits(0x3380_0000);
        return sign | v.to_bits();
    }
    sign | (exp + 112) << 23 | man << 13
}

/// The VOP3 output modifier: 1 `*2`, 2 `*4`, 3 `/2`.
pub(crate) fn omod(x: f32, omod: u8) -> f32 {
    match omod {
        1 => x * 2.0,
        2 => x * 4.0,
        3 => x * 0.5,
        _ => x,
    }
}

/// The VOP3 CLAMP modifier on a float result: `[0, 1]`. The guide (6.2.2) says
/// "clamped ... to the range [-1.0, +1.0]"; `[0, 1]` is what LLVM and DX use (open
/// question). NaN becomes 0 with DX10_CLAMP, else stays NaN.
pub(crate) fn clamp(x: u32, dx10: bool) -> u32 {
    if is_nan(x) {
        return if dx10 { 0 } else { x };
    }
    let f = f32::from_bits(x);
    if f < 0.0 || x == 0x8000_0000 {
        0
    } else if f > 1.0 {
        0x3f80_0000
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_conversions_round_trip_every_half() {
        for h in 0..=u16::MAX {
            let f = f16_to_f32(h);
            let back = f32_to_f16(f, false);
            if is_nan(f) {
                assert_eq!(back & 0x7e00, 0x7e00, "{h:#x}");
            } else {
                assert_eq!(back, h, "{h:#x}");
            }
        }
    }

    #[test]
    fn half_rounding_matches_ieee() {
        // 1 + 2^-11 is halfway between 1 and the next half: ties to even (1.0).
        assert_eq!(f32_to_f16(0x3f80_1000, false), 0x3c00);
        // 1 + 3*2^-11 ties up to 1 + 2^-9.
        assert_eq!(f32_to_f16(0x3f80_3000, false), 0x3c02);
        assert_eq!(f32_to_f16(0x3f80_3000, true), 0x3c01);
        // 65520 rounds to inf; toward zero it is 65504.
        assert_eq!(f32_to_f16(65520f32.to_bits(), false), 0x7c00);
        assert_eq!(f32_to_f16(65520f32.to_bits(), true), 0x7bff);
        // the smallest half denormal 2^-24, and half of it ties to zero.
        assert_eq!(f32_to_f16(0x3380_0000, false), 0x0001);
        assert_eq!(f32_to_f16(0x3300_0000, false), 0x0000);
    }
}
