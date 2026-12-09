// SPDX-License-Identifier: BSD-2-Clause
//! S35 ln25: Little Nightmares' anisotropic S# profiles against the plain
//! (unpacked, non-host) mip-chain T# profiles of the board run's requirement
//! inventory (descriptor fields only, no title data), checked against the
//! native route admission (docs/research/s35-aniso-route.md).
use opgpu_gcn_spirv::image::{
    host_sampler_levels, native_format_reason, AdmissionError, NativeReason, Resource, Sampler,
};

/// A 2D T# at VA 0x10000 with the inventory's fields; PITCH is found from the
/// resolver's own refusal, as in host_routes_ln21.rs.
fn tsharp(dfmt: u32, nfmt: u32, w: u32, h: u32, last: u32, tile: u32, sel: [u32; 4]) -> [u32; 8] {
    let mut pitch = w;
    loop {
        let words = [
            0x10000 >> 8,
            dfmt << 20 | nfmt << 26,
            (w - 1) | (h - 1) << 14,
            sel[0]
                | sel[1] << 3
                | sel[2] << 6
                | sel[3] << 9
                | last << 16
                | tile << 20
                | u32::from(last > 0) << 25
                | 9 << 28,
            (pitch - 1) << 13,
            0,
            0,
            0,
        ];
        match Resource::new(&words) {
            Ok(_) => return words,
            Err(AdmissionError::Surface(opgpu_surface::resolve::Refusal::Pitch {
                layout, ..
            })) if layout != pitch => pitch = layout,
            Err(e) => panic!("T# dfmt={dfmt}: {e}"),
        }
    }
}

fn reason(name: u32, t: [u32; 8], s: [u32; 4]) -> Option<NativeReason> {
    let i = opgpu_gcn::decode::decode(&[0xf000_0f00 | name << 18, 0x0040_0604]).unwrap();
    native_format_reason(
        &i,
        &Resource::new(&t).unwrap(),
        Some(&Sampler::new(s).unwrap()),
    )
    .err()
}

const SAMPLE: u32 = 32;
const SAMPLE_B: u32 = 37;
const SAMPLE_LZ: u32 = 39;
/// The two anisotropic S#s of the inventory (8x, filters [3,3,2,1], MAX_LOD
/// 4095/256): wrap, and CLAMP_LAST_TEXEL on X/Y/Z.
const ANISO: [[u32; 4]; 2] = [
    [1536, 16773120, 116391936, 0],
    [1682, 16773120, 116391936, 0],
];
/// Trilinear wrap S# of the inventory: isotropic, so still no chain route.
const TRILINEAR: [u32; 4] = [146, 16773120, 156237824, 0];

/// The inventory's plain mip chains in pixel shaders (`type` 9, not
/// host-decoded): 8_8_8_8 UNORM with DST_SEL [Z,Y,X,W], and 16 FLOAT [X,0,0,1].
fn chains() -> Vec<[u32; 8]> {
    vec![
        tsharp(10, 0, 64, 32, 6, 13, [6, 5, 4, 7]),
        tsharp(10, 0, 128, 64, 7, 13, [6, 5, 4, 7]),
        tsharp(10, 0, 1024, 512, 10, 13, [6, 5, 4, 7]),
        tsharp(2, 7, 64, 64, 5, 14, [4, 0, 0, 1]),
        tsharp(2, 7, 1024, 1024, 9, 14, [4, 0, 0, 1]),
    ]
}

#[test]
fn ln25_anisotropic_samples_of_plain_mip_chains_have_a_route() {
    for t in chains() {
        let r = Resource::new(&t).unwrap();
        assert!(r.host_format().is_none() && !r.shaped());
        for s in ANISO {
            // Before S35 ln25 this was Multilevel, and translation refused with
            // "sampler anisotropy requires a supported native route".
            assert_eq!(reason(SAMPLE, t, s), None);
            // MIP_FILTER point: the sampler may select every level.
            let sampler = Sampler::new(s).unwrap();
            assert_eq!(
                host_sampler_levels(&r, Some(&sampler)),
                (r.descriptor().last_level(), false)
            );
        }
    }
}

#[test]
fn ln25_chain_forms_outside_the_anisotropic_profile_keep_their_reasons() {
    for t in chains() {
        assert_eq!(reason(SAMPLE, t, TRILINEAR), Some(NativeReason::Multilevel));
        for s in ANISO {
            assert_eq!(reason(SAMPLE_LZ, t, s), Some(NativeReason::Anisotropy));
            assert_eq!(reason(SAMPLE_B, t, s), Some(NativeReason::Anisotropy));
        }
    }
}
