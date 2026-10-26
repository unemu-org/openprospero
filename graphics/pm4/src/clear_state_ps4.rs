// SPDX-License-Identifier: BSD-2-Clause
//! amdgpu CI image plus independently measured PS4 context defaults.
//!
//! MEASURED (mesa-ps4, retail PS4; supervisor source 2026-10-26):
//! ps4-mesa-docs/docs/HANDOFF.md, "CLEAR_STATE does not cover
//! PA_CL_NANINF_CNTL here". Eleven RADV-written controls all matched;
//! eight of nine RADV-omitted registers matched the amdgpu defaults.
//! PA_CL_NANINF_CNTL read back 0x8b47008d, including reserved bits.
//! Preserve the measurement; do not assign semantics to those reserved bits.
//! The rest of the CI image remains READ (amdgpu) / ASSUMED (PS4).

/// Context DWORD offset 0x208 = absolute DWORD 0xa208 = byte register 0x28820.
pub const NANINF_OFFSET: u32 = 0x208;
/// Full retail readback, including bits whose semantics are undocumented.
pub const NANINF_MEASURED: u32 = 0x8b47008d;

/// Context image with exactly one measured override; uncovered gaps stay unknown.
pub fn image() -> impl Iterator<Item = (u32, u32)> {
    crate::clear_state_ci::image().map(|(offset, value)| {
        (
            offset,
            if offset == NANINF_OFFSET {
                NANINF_MEASURED
            } else {
                value
            },
        )
    })
}
