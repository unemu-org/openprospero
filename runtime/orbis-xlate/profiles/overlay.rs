// SPDX-License-Identifier: BSD-2-Clause
//! Permit only the S24 signatures and the source-reviewed QEMU range correction.
use super::profile::Profile;

pub const CAPTURE: &str = include_str!("o6.cpuid");
pub const CAPTURE_SHA256: &str = "9c065b44e44867adbec72137aee4093950f9710b5bd4b1ae33432b5c426d0391";
pub const SUFFIX: &str = ",family=22,model=19,stepping=1";

pub fn validate(text: &str) -> Result<(), &'static str> {
    let actual = Profile::parse(text)?;
    let mut expected = Profile::parse(CAPTURE)?;
    // AMD/QEMU encoding: target/i386/cpu.c:7546-7550,7584-7585,7618-7619.
    let (family, model, stepping) = (22, 19, 1);
    let signature =
        (15 << 8) | ((family - 15) << 20) | ((model & 15) << 4) | ((model >> 4) << 16) | stepping;
    // cpu.c:8651,9109 both return env->cpuid_version.
    for leaf in [1, 0x8000_0001] {
        let r = expected
            .constants
            .get_mut(&leaf)
            .ok_or("missing overlay signature")?;
        r[0] = (r[0] & !0x0fff_0fff) | signature;
    }
    // QEMU 11.1.2 target/i386/cpu.c:8624-8641: basic, hypervisor,
    // extended and Centaur overflow all redirect to cpuid_level, preserving
    // count (ECX). The legacy fallback remains evidence for subleaf zero only.
    expected.highest_basic = true;
    if actual != expected {
        return Err("reference differs from O6 capture plus exactly the S24 EAX overlay and QEMU range rule");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const REFERENCE: &str = include_str!("reference.cpuid");

    #[test]
    fn exact_overlay_only_even_when_a_hash_is_recomputed() {
        validate(REFERENCE).unwrap();
        assert!(validate(CAPTURE).is_err());
        for (from, to) in [
            ("xcr0=0x7", "xcr0=0x3"),
            ("0x219c01a9", "0x219c01a8"),
            ("fallback=0x7", "fallback=0x6"),
            ("out_of_range=highest-basic\n", ""),
            ("out_of_range=highest-basic", "out_of_range=fixed"),
            (
                "constant=0x1,0x710f31,0x80800",
                "constant=0x1,0x710f31,0x80801",
            ),
            (
                "indexed=0x7,0x9,0x0,0x0,0x0,0x0",
                "indexed=0x7,0x9,0x0,0x1,0x0,0x0",
            ),
            ("invalid=0xd,0x0,0x0,0x0,0x0", "invalid=0xd,0x0,0x1,0x0,0x0"),
            (
                "topology=0xb,0x2,0x0,0x0,0x2,0x0",
                "topology=0xb,0x2,0x0,0x0,0x2,0x1",
            ),
            ("constant=0x3,0x0,0x0,0x0,0x0\n", ""),
        ] {
            let bad = REFERENCE.replace(from, to);
            assert_ne!(bad, REFERENCE);
            assert!(validate(&bad).is_err(), "{from}");
        }
        assert!(validate(&(REFERENCE.to_owned() + "constant=0x1f,0,0,0,0\n")).is_err());
    }
}
