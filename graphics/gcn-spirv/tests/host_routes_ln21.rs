// SPDX-License-Identifier: BSD-2-Clause
//! S35 ln21: Little Nightmares' host-decoded T#/S# profiles from the board
//! run's requirement inventory (descriptor fields only, no title data),
//! checked against the host route admission (docs/research/s35-bcn-route.md).
use opgpu_gcn_spirv::image::{
    native_format_reason, AdmissionError, NativeReason, Resource, Sampler,
};

/// A 2D T# at VA 0x10000 with the inventory's fields; PITCH is found from the
/// resolver's own refusal, as in the runtime host-format tests.
fn tsharp(dfmt: u32, nfmt: u32, w: u32, h: u32, last: u32, tile: u32, sel: [u32; 4]) -> [u32; 8] {
    let edge = if matches!(dfmt, 35..=41) { 4 } else { 1 };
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
            })) if layout * edge != pitch => pitch = layout * edge,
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
const SAMPLE_LZ: u32 = 39;
/// Bilinear, mip point, CLAMP_BORDER X/Y, transparent black (S# raw words).
const BORDER: [u32; 4] = [182, 16773120, 105906176, 0];
/// Anisotropic 8x, filters [3,3,2,1], wrap.
const ANISO: [u32; 4] = [1536, 16773120, 116391936, 0];

#[test]
fn ln21_border_profiles_have_a_host_route() {
    // BC5 normal maps DST_SEL [X,Y,0,1]; 10_11_11 targets [X,Y,Z,1].
    let bc5 = tsharp(39, 0, 1024, 1024, 10, 13, [4, 5, 0, 1]);
    let rgb11 = tsharp(6, 7, 960, 540, 0, 14, [4, 5, 6, 1]);
    for t in [bc5, rgb11] {
        for op in [SAMPLE, SAMPLE_LZ] {
            assert_eq!(reason(op, t, BORDER), None);
        }
    }
    // Before S35 ln21 both refused as HostFormatFeature; a DST_SEL reading a
    // missing component still does.
    let bc5_w = tsharp(39, 0, 1024, 1024, 10, 13, [4, 5, 6, 7]);
    assert_eq!(
        reason(SAMPLE, bc5_w, BORDER),
        Some(NativeReason::HostFormatFeature)
    );
}

#[test]
fn ln21_anisotropic_zero_lod_keeps_its_named_refusal() {
    let bc3 = tsharp(37, 0, 1024, 1024, 10, 13, [4, 5, 6, 7]);
    assert_eq!(reason(SAMPLE, bc3, ANISO), None);
    assert_eq!(
        reason(SAMPLE_LZ, bc3, ANISO),
        Some(NativeReason::Anisotropy)
    );
}
