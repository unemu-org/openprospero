// SPDX-License-Identifier: BSD-2-Clause
//! Permit only S24 signatures, KVM alignment and the source-reviewed QEMU range correction.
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
        // QEMU kvm/kvm-cpu.c:175-187 defaults; cpu.c:880-890 TCG mask.
        // Clear MONITOR/X2APIC in leaf 1 and SVM in the extended leaf.
        r[2] &= if leaf == 1 {
            !((1 << 3) | (1 << 21))
        } else {
            !(1 << 2)
        };
        // cpu.c:10150-10156: AMD VME alias follows leaf 1 EDX[1].
        r[3] &= !(1 << 1);
    }
    // cpu.c:9236-9248: disabling SVM zeros every register of its dependent leaf.
    // All KVM-alignment fields are ASSUMED until validation V recaptures.
    *expected
        .constants
        .get_mut(&0x8000_000a)
        .ok_or("missing SVM dependent leaf")? = [0; 4];
    // cpu.c:9072-9094; kvm/kvm.c:2383-2397: kvm=off,tcg-cpuid=off.
    for leaf in [0x4000_0000, 0x4000_0001] {
        *expected.constants.get_mut(&leaf).ok_or("missing accelerator leaf")? = [0; 4];
    }
    // kvm-cpu.c:90-93; cpu.c:9203-9211: guest-phys-bits=0 bypasses
    // automatic KVM host-width reporting, retaining the TCG value of zero.
    expected.constants.get_mut(&0x8000_0008).ok_or("missing address-width leaf")?[0]
        &= !0x00ff_0000;
    // level=0xe (cpu.c:8646-8650,10802) raises the maximum to a reserved
    // zero-valued leaf (cpu.c:9339-9345). TCG overflow now returns the same
    // zeros as AMD KVM without changing either accelerator's range semantics.
    expected.constants.get_mut(&0).ok_or("missing basic range leaf")?[0] = 0xe;
    if expected.constants.insert(0xe, [0; 4]).is_some()
        || expected.indexed.contains_key(&0xe)
    {
        return Err("O6 capture unexpectedly contains the added terminal leaf");
    }
    expected.fallback = [0; 4];
    // QEMU target/i386/cpu.c:1185-1202 and cpu.h:921: -rdseed clears
    // only CPUID[7,0].EBX[18]. ASSUMED until validation V recaptures.
    let leaf7 = expected.indexed.get_mut(&7).ok_or("missing RDSEED leaf")?;
    let sub0 = leaf7.subleaves.get_mut(&0).ok_or("missing RDSEED subleaf")?;
    sub0[1] &= !(1 << 18);
    // QEMU 11.1.2 target/i386/cpu.c:8624-8641: basic, hypervisor,
    // extended and Centaur overflow all redirect to cpuid_level, preserving
    // count (ECX). The amended fallback is the zero sample of terminal leaf E.
    expected.highest_basic = true;
    if actual != expected {
        return Err("reference differs from O6 capture plus exactly the S24 EAX overlay, disabled RDSEED/MONITOR/X2APIC/VME/SVM, accelerator leaves/guest physical width/zero terminal leaf and QEMU range rule");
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
            ("0x219801a9", "0x219801a8"),
            ("0x219801a9", "0x219c01a9"),
            ("0xfed83203", "0xfed8320b"),
            ("0xfed83203", "0xfef83203"),
            ("0x178bfbfd", "0x178bfbff"),
            ("0x173,0x2dd3fbfd", "0x177,0x2dd3fbfd"),
            ("0x173,0x2dd3fbfd", "0x173,0x2dd3fbff"),
            ("0xfed83203", "0xfed83202"),
            ("0x173,0x2dd3fbfd", "0x172,0x2dd3fbfd"),
            ("constant=0x8000000a,0x0,0x0,0x0,0x0", "constant=0x8000000a,0x1,0x0,0x0,0x0"),
            ("constant=0x8000000a,0x0,0x0,0x0,0x0", "constant=0x8000000a,0x0,0x10,0x0,0x0"),
            ("constant=0x8000000a,0x0,0x0,0x0,0x0", "constant=0x8000000a,0x0,0x0,0x1,0x0"),
            ("constant=0x8000000a,0x0,0x0,0x0,0x0", "constant=0x8000000a,0x0,0x0,0x0,0x1"),
            ("constant=0x8000000a,0x0,0x0,0x0,0x0\n", ""),

            ("constant=0x40000000,0x0,0x0,0x0,0x0", "constant=0x40000000,0x40000001,0x54474354,0x43544743,0x47435447"),
            ("constant=0x40000001,0x0,0x0,0x0,0x0", "constant=0x40000001,0x1,0x0,0x0,0x0"),
            ("constant=0x80000008,0x3028,", "constant=0x80000008,0x283028,"),
            ("indexed=0xd,0x3,0x40,0x3c0,0x0,0x0", "indexed=0xd,0x3,0x0,0x0,0x0,0x0"),
            ("constant=0x40000000,0x0,0x0,0x0,0x0\n", ""),
            ("constant=0x40000001,0x0,0x0,0x0,0x0\n", ""),
            ("constant=0x80000008,0x3028,0x204,0x3007,0x0\n", ""),
            ("fallback=0x0,0x0,0x0,0x0", "fallback=0x1,0x0,0x0,0x0"),
            ("constant=0x0,0xe,", "constant=0x0,0xd,"),
            ("constant=0xe,0x0,0x0,0x0,0x0\n", ""),
            ("constant=0xe,0x0,0x0,0x0,0x0", "constant=0xe,0x1,0x0,0x0,0x0"),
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
