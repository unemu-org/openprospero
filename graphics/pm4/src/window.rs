// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The four register windows that `SET_*_REG` packets address.
//!
//! Byte ranges are Mesa `src/amd/common/sid.h` (`SI_CONFIG_REG_OFFSET`/`_END`,
//! `SI_SH_REG_OFFSET`/`_END`, `SI_CONTEXT_REG_OFFSET`/`_END`, `CIK_UCONFIG_REG_OFFSET`/`_END`).
//! The kernel's cikd.h uses the same starts but shorter ends for its command checker
//! (context ends at 0x29000, uconfig at 0x31000); Mesa's ends are the ones that cover
//! every register gfx7.json defines (uconfig registers reach 0x31084).

use crate::opcode;

/// A register window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Window {
    /// `SET_CONFIG_REG`, bytes 0x8000..0xB000.
    Config,
    /// `SET_SH_REG`, bytes 0xB000..0xC000.
    Sh,
    /// `SET_CONTEXT_REG`, bytes 0x28000..0x30000.
    Context,
    /// `SET_UCONFIG_REG`, bytes 0x30000..0x40000.
    Uconfig,
}

impl Window {
    /// All four windows.
    pub const ALL: [Window; 4] = [Window::Config, Window::Sh, Window::Context, Window::Uconfig];

    /// Byte address range `[start, end)`.
    pub const fn byte_range(self) -> (u32, u32) {
        match self {
            Window::Config => (0x8000, 0xB000),
            Window::Sh => (0xB000, 0xC000),
            Window::Context => (0x28000, 0x30000),
            Window::Uconfig => (0x30000, 0x40000),
        }
    }

    /// First dword index of the window (byte start / 4). A `SET_*_REG` offset is relative
    /// to this.
    pub const fn first_dword(self) -> u32 {
        self.byte_range().0 / 4
    }

    /// Window size in dwords.
    pub const fn dwords(self) -> u32 {
        let (s, e) = self.byte_range();
        (e - s) / 4
    }

    /// Position in [`Window::ALL`].
    pub const fn slot(self) -> usize {
        match self {
            Window::Config => 0,
            Window::Sh => 1,
            Window::Context => 2,
            Window::Uconfig => 3,
        }
    }

    /// The window a `SET_*_REG` opcode writes, or `None` for any other opcode.
    pub const fn of_set_opcode(op: u8) -> Option<Window> {
        match op {
            opcode::SET_CONFIG_REG => Some(Window::Config),
            opcode::SET_SH_REG => Some(Window::Sh),
            opcode::SET_CONTEXT_REG => Some(Window::Context),
            opcode::SET_UCONFIG_REG => Some(Window::Uconfig),
            _ => None,
        }
    }

    /// The window holding absolute dword index `index`, with the offset inside it.
    pub fn locate(index: u32) -> Option<(Window, u32)> {
        Window::ALL.into_iter().find_map(|w| {
            let off = index.checked_sub(w.first_dword())?;
            (off < w.dwords()).then_some((w, off))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dword_bases_match_sid_h() {
        assert_eq!(Window::Config.first_dword(), 0x2000);
        assert_eq!(Window::Sh.first_dword(), 0x2C00);
        assert_eq!(Window::Context.first_dword(), 0xA000);
        assert_eq!(Window::Uconfig.first_dword(), 0xC000);
        assert_eq!(Window::Sh.dwords(), 0x400);
        assert_eq!(Window::Context.dwords(), 0x2000);
    }

    #[test]
    fn locate_edges() {
        assert_eq!(Window::locate(0x1FFF), None);
        assert_eq!(Window::locate(0x2000), Some((Window::Config, 0)));
        assert_eq!(Window::locate(0x2BFF), Some((Window::Config, 0xBFF)));
        assert_eq!(Window::locate(0x2C00), Some((Window::Sh, 0)));
        assert_eq!(Window::locate(0x3000), None);
        assert_eq!(Window::locate(0xA000 + 0x8D), Some((Window::Context, 0x8D)));
        assert_eq!(Window::locate(0xFFFF), Some((Window::Uconfig, 0x3FFF)));
        assert_eq!(Window::locate(0x10000), None);
    }

    #[test]
    fn set_opcodes() {
        assert_eq!(Window::of_set_opcode(0x69), Some(Window::Context));
        assert_eq!(Window::of_set_opcode(0x76), Some(Window::Sh));
        assert_eq!(Window::of_set_opcode(0x79), Some(Window::Uconfig));
        assert_eq!(Window::of_set_opcode(0x68), Some(Window::Config));
        assert_eq!(Window::of_set_opcode(0x77), None);
    }
}
