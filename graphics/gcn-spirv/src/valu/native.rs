// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Native arithmetic with the instruction's bit modifiers.

use super::{fp, Lane, Out};
use crate::{
    regs::{CResult, Ctx},
    spv::glsl,
};
use rspirv::spirv::Op;

/// Only non-legacy arithmetic changes policy; legacy operations, conversions,
/// compares and bit operations keep their original lowering and MODE admission.
pub(super) fn handles(name: &str) -> bool {
    matches!(
        name,
        "v_add_f32"
            | "v_sub_f32"
            | "v_subrev_f32"
            | "v_mul_f32"
            | "v_mad_f32"
            | "v_mac_f32"
            | "v_fma_f32"
            | "v_min_f32"
            | "v_max_f32"
    )
}

pub(super) fn lane(c: &mut Ctx, l: &mut Lane) -> CResult<Out> {
    let name = l.v.name;
    let e = l.e();
    let minmax = name.contains("min") || name.contains("max");
    let mut args = Vec::new();
    for k in 0..l.v.nsrc {
        // MIN/MAX preserve MODE and operand NaN choice, both inexpensive on bits.
        args.push(if minmax { l.f(c, k)? } else { l.a(c, k)? });
    }
    let (a, b) = (args[0], args[1]);
    let s = &mut c.s;
    let r = match name {
        "v_add_f32" | "v_sub_f32" | "v_subrev_f32" | "v_mul_f32" => fp::binary(s, e, name, a, b)?,
        "v_mad_f32" | "v_mac_f32" => fp::mad(s, e, a, b, args[2])?,
        "v_fma_f32" => fp::native_ext(s, glsl::FMA, &args)?,
        _ => {
            let max = name.contains("max");
            let (fa, fb) = (fp::to_f(s, a)?, fp::to_f(s, b)?);
            let op = if max {
                if e.m.ieee {
                    Op::FOrdGreaterThan
                } else {
                    Op::FOrdGreaterThanEqual
                }
            } else {
                Op::FOrdLessThan
            };
            let pick = s.cmp(op, fa, fb)?;
            let mut r = s.select(s.t.u32, pick, a, b)?;
            let nb = fp::is_nan(s, b)?;
            r = s.select(s.t.u32, nb, a, r)?;
            let na = fp::is_nan(s, a)?;
            r = s.select(s.t.u32, na, b, r)?;
            if e.m.ieee {
                // Signalling NaNs take precedence, in source order.
                for x in [b, a] {
                    let snan = fp::is_snan(s, x)?;
                    let q = fp::quiet(s, x)?;
                    r = s.select(s.t.u32, snan, q, r)?;
                }
            }
            fp::output_exact(s, e, r)?
        }
    };
    Ok(Out::D(r))
}
