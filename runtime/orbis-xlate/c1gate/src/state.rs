// SPDX-License-Identifier: BSD-2-Clause
//! Own deterministic state and independent checks of significant FXSAVE fields.
//! The native adapter also compares every byte to x86jit's canonical serializer.
use xi_abi::{XiCtx, XI_CTX_FP, XI_GPR_R11, XI_GPR_RCX};

pub const RIP: u64 = 0x1234_5678;
pub const FSBASE: u64 = 0x1234_0000;
pub const GSBASE: u64 = 0x5678_0000;
pub const RFLAGS: u64 = 0x247;
pub const FP_CW: u16 = 0x37f;
pub const FP_SW: u16 = 0x21;
pub const FP_TOP: usize = 5;
pub const FP_EMPTY: u8 = 0x5a;
pub const FP_FOP: u16 = 0x5ab;
pub const FP_FIP: u64 = 0x1234_5678_9abc_def0;
pub const FP_FDP: u64 = 0xfedc_ba98_7654_3210;
pub const MXCSR: u32 = 0x5fa0;
pub const POISON: u8 = 0xa5;

pub fn gpr() -> [u64; 16] {
    let mut gpr = core::array::from_fn(|i| 0x1122_0000 + i as u64 * 0x101);
    gpr[0] = 20; // SYS_getpid, as in the corresponding dispatch boundary.
    gpr
}
pub fn xmm(i: usize) -> u128 {
    // Four finite, exactly representable f32 lanes, distinct in every register.
    let mut bytes = [0; 16];
    for lane in 0..4 {
        bytes[lane * 4..lane * 4 + 4]
            .copy_from_slice(&(1.0f32 + (i * 4 + lane) as f32).to_bits().to_le_bytes());
    }
    u128::from_le_bytes(bytes)
}
pub fn ymm_hi(i: usize) -> u128 {
    xmm(16 + i)
}
pub fn fpr(i: usize) -> [u8; 10] {
    let mut value = [0; 10];
    value[7] = 0x80;
    value[8..10].copy_from_slice(&(0x3fffu16 + i as u16).to_le_bytes());
    value
}

/// This deliberately does not supply a second publication implementation.
pub fn validate_fx_fields(fx: &[u8; 512]) -> Result<(), &'static str> {
    if fx[..2] != FP_CW.to_le_bytes()
        || fx[2..4] != (FP_SW | ((FP_TOP as u16) << 11)).to_le_bytes()
        || fx[4] != !FP_EMPTY
        || fx[6..8] != FP_FOP.to_le_bytes()
        || fx[8..16] != FP_FIP.to_le_bytes()
        || fx[16..24] != FP_FDP.to_le_bytes()
        || fx[24..28] != MXCSR.to_le_bytes()
    {
        return Err("FXSAVE control/status mismatch");
    }
    for i in 0..8 {
        if fx[32 + i * 16..42 + i * 16] != fpr((FP_TOP + i) & 7) {
            return Err("FXSAVE x87 stack mismatch");
        }
    }
    for i in 0..16 {
        if fx[160 + i * 16..176 + i * 16] != xmm(i).to_le_bytes() {
            return Err("FXSAVE XMM mismatch");
        }
    }
    Ok(())
}

pub fn validate_context(
    ctx: &XiCtx,
    fp: bool,
    canonical_fx: &[u8; 512],
) -> Result<(), &'static str> {
    let mut expected_gpr = gpr();
    expected_gpr[XI_GPR_RCX as usize] = expected_gpr[10]; // R10 argument convention.
    expected_gpr[XI_GPR_R11 as usize] = RFLAGS;
    if ctx.xc_size as usize != core::mem::size_of::<XiCtx>()
        || ctx.xc_gpr != expected_gpr
        || ctx.xc_rip != RIP
        || ctx.xc_rflags != RFLAGS
        || ctx.xc_fsbase != FSBASE
        || ctx.xc_gsbase != GSBASE
        || ctx.xc_ret != 0
        || ctx.xc_aux != [0; 2]
        || ctx.xc_pad0 != 0
        || ctx.xc_flags != if fp { XI_CTX_FP } else { 0 }
    {
        return Err("published GPR/control mismatch");
    }
    if fp {
        validate_fx_fields(&ctx.xc_fx)?;
        if &ctx.xc_fx != canonical_fx {
            return Err("512-byte canonical FXSAVE mismatch");
        }
        for i in 0..16 {
            if ctx.xc_ymmh[i * 16..(i + 1) * 16] != ymm_hi(i).to_le_bytes() {
                return Err("256-byte YMM high-half mismatch");
            }
        }
    } else if ctx.xc_fx != [POISON; 512] || ctx.xc_ymmh != [POISON; 256] {
        return Err("FP-off publication wrote FP state");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(fp: bool) -> XiCtx {
        let mut ctx = XiCtx {
            xc_size: core::mem::size_of::<XiCtx>() as u32,
            xc_flags: if fp { XI_CTX_FP } else { 0 },
            xc_gpr: gpr(),
            xc_rip: RIP,
            xc_rflags: RFLAGS,
            xc_fsbase: FSBASE,
            xc_gsbase: GSBASE,
            xc_ret: 0,
            xc_pad0: 0,
            xc_aux: [0; 2],
            xc_fx: [POISON; 512],
            xc_ymmh: [POISON; 256],
            // V3 appended metadata is outside this C1 publication fixture.
            ..unsafe { core::mem::zeroed() }
        };
        ctx.xc_gpr[1] = ctx.xc_gpr[10];
        ctx.xc_gpr[11] = RFLAGS;
        if fp {
            ctx.xc_fx[..2].copy_from_slice(&FP_CW.to_le_bytes());
            ctx.xc_fx[2..4].copy_from_slice(&(FP_SW | ((FP_TOP as u16) << 11)).to_le_bytes());
            ctx.xc_fx[4] = !FP_EMPTY;
            ctx.xc_fx[6..8].copy_from_slice(&FP_FOP.to_le_bytes());
            ctx.xc_fx[8..16].copy_from_slice(&FP_FIP.to_le_bytes());
            ctx.xc_fx[16..24].copy_from_slice(&FP_FDP.to_le_bytes());
            ctx.xc_fx[24..28].copy_from_slice(&MXCSR.to_le_bytes());
            for i in 0..8 {
                ctx.xc_fx[32 + i * 16..42 + i * 16].copy_from_slice(&fpr((FP_TOP + i) & 7));
            }
            for i in 0..16 {
                ctx.xc_fx[160 + i * 16..176 + i * 16].copy_from_slice(&xmm(i).to_le_bytes());
                ctx.xc_ymmh[i * 16..(i + 1) * 16].copy_from_slice(&ymm_hi(i).to_le_bytes());
            }
        }
        ctx
    }
    #[test]
    fn catches_corruption_in_every_fp_byte_including_reserved_bytes() {
        let good = fixture(true);
        assert!(validate_context(&good, true, &good.xc_fx).is_ok());
        for byte in 0..768 {
            let mut bad = good;
            if byte < 512 {
                bad.xc_fx[byte] ^= 1;
            } else {
                bad.xc_ymmh[byte - 512] ^= 1;
            }
            assert!(
                validate_context(&bad, true, &good.xc_fx).is_err(),
                "byte {byte}"
            );
        }
        let off = fixture(false);
        assert!(validate_context(&off, false, &good.xc_fx).is_ok());
        for byte in 0..768 {
            let mut bad = off;
            if byte < 512 {
                bad.xc_fx[byte] ^= 1;
            } else {
                bad.xc_ymmh[byte - 512] ^= 1;
            }
            assert!(validate_context(&bad, false, &good.xc_fx).is_err());
        }
    }
    #[test]
    fn catches_gpr_control_and_publication_flag_corruption() {
        let good = fixture(true);
        for reg in 0..16 {
            let mut bad = good;
            bad.xc_gpr[reg] ^= 1;
            assert!(validate_context(&bad, true, &good.xc_fx).is_err());
        }
        for kind in 0..9 {
            let mut bad = good;
            match kind {
                0 => bad.xc_size = 768,
                1 => bad.xc_flags = 0,
                2 => bad.xc_rip ^= 1,
                3 => bad.xc_rflags ^= 1,
                4 => bad.xc_fsbase ^= 1,
                5 => bad.xc_gsbase ^= 1,
                6 => bad.xc_ret = 1,
                7 => bad.xc_aux[0] = 1,
                _ => bad.xc_aux[1] = 1,
            }
            assert!(validate_context(&bad, true, &good.xc_fx).is_err());
        }
        assert_eq!(core::mem::size_of::<XiCtx>(), 1024);
        assert_eq!(core::mem::align_of::<XiCtx>(), 64);
        assert!(ymm_hi(0).to_le_bytes().iter().any(|b| *b != 0));
        assert_ne!(ymm_hi(0), ymm_hi(15));
    }
}
