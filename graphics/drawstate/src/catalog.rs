// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Register names and families over the generated catalog.

use crate::field::Field;
use crate::regs::{reg, CATALOG, FIELDS_BY_INDEX};

/// The gfx7.json name of the register at dword index `index`.
pub fn name(index: u32) -> Option<&'static str> {
    CATALOG
        .binary_search_by_key(&index, |&(i, _)| i)
        .ok()
        .map(|k| CATALOG[k].1)
}

/// The dword index of the register called `name`.
pub fn index(name: &str) -> Option<u32> {
    CATALOG.iter().find(|&&(_, n)| n == name).map(|&(i, _)| i)
}

/// The fields of the register at `index`, when its type is one this crate decodes.
pub fn fields(index: u32) -> Option<&'static [Field]> {
    FIELDS_BY_INDEX
        .binary_search_by_key(&index, |&(i, _)| i)
        .ok()
        .map(|k| FIELDS_BY_INDEX[k].1)
}

/// Dwords between `CB_COLOR<n>_*` and `CB_COLOR<n+1>_*` (gfx7.json: 0x28C60, 0x28C9C).
pub const CB_COLOR_STRIDE: u32 = 15;

/// Number of colour targets.
pub const COLOR_TARGETS: usize = 8;

/// User-data SGPR registers per graphics stage on GFX7 (`SPI_SHADER_USER_DATA_*_0..15`).
pub const USER_DATA_SLOTS: usize = 16;

/// `SPI_PS_INPUT_CNTL_0..31`.
pub const PS_INPUT_SLOTS: usize = 32;

/// `CB_COLOR<target>_<field>`, from the `CB_COLOR0_<field>` index.
pub const fn cb_color(color0_reg: u32, target: usize) -> u32 {
    color0_reg + CB_COLOR_STRIDE * target as u32
}

/// `CB_BLEND<target>_CONTROL`.
pub const fn cb_blend_control(target: usize) -> u32 {
    reg::CB_BLEND0_CONTROL + target as u32
}

/// `SPI_PS_INPUT_CNTL_<slot>`.
pub const fn spi_ps_input_cntl(slot: usize) -> u32 {
    reg::SPI_PS_INPUT_CNTL_0 + slot as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_indices() {
        assert_eq!(name(0xA31C), Some("CB_COLOR0_INFO"));
        assert_eq!(index("CB_COLOR0_INFO"), Some(0xA31C));
        assert_eq!(name(0xA000), Some("DB_RENDER_CONTROL"));
        assert_eq!(name(0x1), None);
        assert!(CATALOG.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(FIELDS_BY_INDEX.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn families_match_the_catalog() {
        for t in 0..COLOR_TARGETS {
            for (r0, suffix) in [
                (reg::CB_COLOR0_BASE, "BASE"),
                (reg::CB_COLOR0_PITCH, "PITCH"),
                (reg::CB_COLOR0_SLICE, "SLICE"),
                (reg::CB_COLOR0_VIEW, "VIEW"),
                (reg::CB_COLOR0_INFO, "INFO"),
                (reg::CB_COLOR0_ATTRIB, "ATTRIB"),
                (reg::CB_COLOR0_CMASK, "CMASK"),
                (reg::CB_COLOR0_FMASK, "FMASK"),
                (reg::CB_COLOR0_CLEAR_WORD0, "CLEAR_WORD0"),
                (reg::CB_COLOR0_CLEAR_WORD1, "CLEAR_WORD1"),
            ] {
                let want = format!("CB_COLOR{t}_{suffix}");
                assert_eq!(name(cb_color(r0, t)), Some(want.as_str()));
            }
            let want = format!("CB_BLEND{t}_CONTROL");
            assert_eq!(name(cb_blend_control(t)), Some(want.as_str()));
            assert!(fields(cb_color(reg::CB_COLOR0_INFO, t)).is_some());
        }
        for s in 0..PS_INPUT_SLOTS {
            let want = format!("SPI_PS_INPUT_CNTL_{s}");
            assert_eq!(name(spi_ps_input_cntl(s)), Some(want.as_str()));
        }
        for (r0, stage) in [
            (reg::SPI_SHADER_USER_DATA_PS_0, "PS"),
            (reg::SPI_SHADER_USER_DATA_VS_0, "VS"),
            (reg::SPI_SHADER_USER_DATA_GS_0, "GS"),
            (reg::SPI_SHADER_USER_DATA_ES_0, "ES"),
            (reg::SPI_SHADER_USER_DATA_HS_0, "HS"),
            (reg::SPI_SHADER_USER_DATA_LS_0, "LS"),
        ] {
            for n in 0..USER_DATA_SLOTS {
                let want = format!("SPI_SHADER_USER_DATA_{stage}_{n}");
                assert_eq!(name(r0 + n as u32), Some(want.as_str()));
            }
        }
    }
}
