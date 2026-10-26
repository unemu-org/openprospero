// SPDX-License-Identifier: BSD-2-Clause
//! CI defaults are an imported amdgpu image, not verified Sony reset values.
use opgpu_pm4::{clear_state_ci, ShadowRegs, Window};

#[test]
fn pinned_ci_words_offsets_and_extent_boundaries_match_source() {
    let spans: Vec<_> = clear_state_ci::EXTENTS
        .iter()
        .map(|e| (e.offset, e.values.len()))
        .collect();
    assert_eq!(
        spans,
        [
            (0x000, 212),
            (0x0d6, 274),
            (0x1f5, 6),
            (0x200, 157),
            (0x2a0, 2),
            (0x2a3, 1),
            (0x2a5, 233)
        ]
    );
    // Independently computed from all pinned C-source words in extent order,
    // including each LE context DWORD offset followed by its LE value.
    let mut checksum = 0xcbf29ce484222325u64;
    let mut count = 0;
    for (offset, value) in clear_state_ci::image() {
        for byte in offset.to_le_bytes().into_iter().chain(value.to_le_bytes()) {
            checksum = (checksum ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        count += 1;
    }
    assert_eq!(count, 885);
    assert_eq!(checksum, 0x49e9185cc3bec18d);
}

#[test]
fn ci_image_is_not_applied_until_clear_and_restores_only_context_extents() {
    let mut regs = ShadowRegs::with_ci_clear_state();
    assert_eq!(regs.get(0xa080), None);
    regs.write(0xa081, [0]).unwrap();
    regs.write(0xa0d4, [123, 456]).unwrap(); // CI deliberately omits chip raster config.
    regs.write(0xa38e, [999]).unwrap(); // one past the last transmitted extent.
    regs.write(0x2c48, [17]).unwrap();
    regs.write(0xc242, [6]).unwrap();
    regs.write(0x2000, [9]).unwrap();
    regs.clear_state();
    for (index, expected) in [
        (0xa000, 0),
        (0xa00d, 0x40004000),
        (0xa080, 0),
        (0xa081, 0x80000000),
        (0xa082, 0x40004000),
        (0xa083, 0xffff),
        (0xa090, 0x80000000),
        (0xa091, 0x40004000),
        (0xa1e0, 0),
        (0xa204, 0x90000),
        (0xa205, 4),
        (0xa2d5, 0),
    ] {
        assert_eq!(regs.get(index), Some(expected), "register {index:#x}");
    }
    for index in [
        0xa0d4, 0xa0d5, 0xa1e8, 0xa1f4, 0xa1fb, 0xa1ff, 0xa29d, 0xa29f, 0xa2a2, 0xa2a4, 0xa38e,
        0xbfff,
    ] {
        assert_eq!(regs.get(index), None, "uncovered register {index:#x}");
    }
    // HOLE slots *inside* the transmitted extent contain explicit CI zero words.
    assert_eq!(regs.get(0xa006), Some(0));
    assert_eq!(regs.written(Window::Context), 885);
    assert_eq!(regs.get(0x2c48), Some(17));
    assert_eq!(regs.get(0xc242), Some(6));
    assert_eq!(regs.get(0x2000), Some(9));
    regs.write(0xa081, [42]).unwrap();
    regs.clear_state();
    assert_eq!(regs.get(0xa081), Some(0x80000000));
    // An explicit replacement remains authoritative; no hidden CI fill is left.
    regs.set_clear_state(&[(0x081, 7)]).unwrap();
    regs.clear_state();
    assert_eq!(regs.get(0xa081), Some(7));
    assert_eq!(regs.get(0xa082), None);
}

#[test]
fn ps4_override_changes_only_measured_naninf_word_and_restores_it_on_clear() {
    let ci: Vec<_> = clear_state_ci::image().collect();
    let ps4: Vec<_> = opgpu_pm4::clear_state_ps4::image().collect();
    let differences: Vec<_> = ci.iter().zip(&ps4).filter(|(a, b)| a != b).collect();
    assert_eq!(ci.len(), ps4.len());
    assert_eq!(differences, [(&(0x208, 0), &(0x208, 0x8b47008d))]);
    let mut regs = ShadowRegs::with_ps4_clear_state();
    assert_eq!(regs.get(0xa208), None);
    regs.clear_state();
    assert_eq!(regs.get(0xa208), Some(0x8b47008d));
    regs.write(0xa208, [0]).unwrap();
    regs.clear_state();
    assert_eq!(regs.get(0xa208), Some(0x8b47008d));
    assert_eq!(regs.get(0xa0d4), None);
    regs.set_clear_state(&[]).unwrap();
    regs.clear_state();
    assert_eq!(regs.get(0xa208), None);
}
