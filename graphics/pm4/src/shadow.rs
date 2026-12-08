// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! A shadow copy of the CP-visible register windows.
//!
//! [`ShadowRegs::apply`] takes walker items and applies the ones that write registers:
//! `SET_*_REG`, Type-0 runs and `CLEAR_STATE`. Every register remembers whether it has
//! been written, so "never written" is not confused with zero.
//!
//! `CLEAR_STATE` restores the context registers to the clear-state image the kernel
//! loaded into the CP (radeon `cik_get_csb_buffer` loads only `SECT_CONTEXT` extents).
//! The image the PS4 kernel loads is not known yet, so by default `CLEAR_STATE` marks the
//! whole context window unwritten; [`ShadowRegs::set_clear_state`] installs an image when
//! one is known. Production uses [`ShadowRegs::with_ps4_clear_state`]: READ from
//! amdgpu CI, ASSUMED for PS4, with the MEASURED PA_CL_NANINF_CNTL override
//! (owner decision 2026-10-26). SH, config and
//! uconfig registers are left as they are.

use crate::packet::Op;
use crate::walk::Item;
use crate::window::Window;
use std::sync::Arc;

/// Why a register write was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegError {
    /// A `SET_*_REG` run that does not fit in its window. Nothing was written.
    PastWindow {
        /// The window.
        window: Window,
        /// First register as a dword offset in the window.
        offset: u32,
        /// Number of values.
        count: usize,
    },
    /// A Type-0 run or single write outside the four windows. Nothing was written.
    OutsideWindows {
        /// First register as an absolute dword index.
        index: u32,
        /// Number of values.
        count: usize,
    },
}

impl core::fmt::Display for RegError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match *self {
            RegError::PastWindow {
                window,
                offset,
                count,
            } => write!(
                f,
                "{count} register(s) at {window:?}+{offset:#x} run past the window end"
            ),
            RegError::OutsideWindows { index, count } => write!(
                f,
                "{count} register(s) at dword {index:#x} lie outside the register windows"
            ),
        }
    }
}

impl std::error::Error for RegError {}

/// What [`ShadowRegs::apply`] did with an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// Wrote this many registers.
    Wrote(usize),
    /// Ran `CLEAR_STATE`.
    ClearState,
    /// The item does not write registers.
    Ignored,
}

#[derive(Debug, Clone)]
struct Bank {
    values: Vec<u32>,
    written: Vec<u64>,
}

impl Bank {
    fn new(window: Window) -> Self {
        let n = window.dwords() as usize;
        Self {
            values: vec![0; n],
            written: vec![0; n.div_ceil(64)],
        }
    }

    fn get(&self, off: usize) -> Option<u32> {
        let set = self.written.get(off / 64)? & (1 << (off % 64)) != 0;
        set.then(|| self.values[off])
    }

    fn set(&mut self, off: usize, value: u32) {
        self.values[off] = value;
        self.written[off / 64] |= 1 << (off % 64);
    }

    fn forget_all(&mut self) {
        self.values.fill(0);
        self.written.fill(0);
    }

    fn count(&self) -> usize {
        self.written.iter().map(|w| w.count_ones() as usize).sum()
    }
}

/// The four register windows with a written flag per register.
#[derive(Debug, Clone)]
pub struct ShadowRegs {
    banks: [Arc<Bank>; 4],
    clear_state: Arc<[(u32, u32)]>,
}

impl Default for ShadowRegs {
    fn default() -> Self {
        Self::new()
    }
}

impl ShadowRegs {
    /// Every register unwritten, no clear-state image.
    pub fn new() -> Self {
        Self {
            banks: Window::ALL.map(|w| Arc::new(Bank::new(w))),
            clear_state: Arc::from([]),
        }
    }

    /// Unwritten registers with the CI image installed for future CLEAR_STATE packets.
    /// READ: amdgpu GFX7 CI; ASSUMED for PS4 (owner decision 2026-10-26).
    /// This does not apply the image at creation, widen its extents, or touch SH/
    /// config/uconfig registers. The PS4 console verification is a separate task.
    pub fn with_ci_clear_state() -> Self {
        Self {
            clear_state: crate::clear_state_ci::image().collect(),
            ..Self::new()
        }
    }

    /// CI image plus the MEASURED PS4 PA_CL_NANINF_CNTL override. The image is
    /// installed, not applied; all uncovered context registers remain unknown.
    pub fn with_ps4_clear_state() -> Self {
        Self {
            clear_state: crate::clear_state_ps4::image().collect(),
            ..Self::new()
        }
    }

    /// Install the clear-state image as `(context dword offset, value)` pairs. Offsets
    /// outside the context window are refused.
    pub fn set_clear_state(&mut self, image: &[(u32, u32)]) -> Result<(), RegError> {
        if let Some(&(off, _)) = image.iter().find(|(o, _)| *o >= Window::Context.dwords()) {
            return Err(RegError::PastWindow {
                window: Window::Context,
                offset: off,
                count: 1,
            });
        }
        self.clear_state = image.into();
        Ok(())
    }

    /// The register at absolute dword index `index` (byte address / 4), if written.
    pub fn get(&self, index: u32) -> Option<u32> {
        let (w, off) = Window::locate(index)?;
        self.get_in(w, off)
    }

    /// The register at dword offset `offset` in `window`, if written.
    pub fn get_in(&self, window: Window, offset: u32) -> Option<u32> {
        self.banks[window.slot()].get(offset as usize)
    }

    /// Write consecutive registers from absolute dword index `index`. All of them must
    /// lie in one window.
    pub fn write(
        &mut self,
        index: u32,
        values: impl IntoIterator<Item = u32>,
    ) -> Result<usize, RegError> {
        let values: Vec<u32> = values.into_iter().collect();
        let (w, off) = Window::locate(index).ok_or(RegError::OutsideWindows {
            index,
            count: values.len(),
        })?;
        self.write_in(w, off, &values)
            .map_err(|_| RegError::OutsideWindows {
                index,
                count: values.len(),
            })
    }

    fn write_in(&mut self, window: Window, offset: u32, values: &[u32]) -> Result<usize, RegError> {
        let start = offset as usize;
        if start + values.len() > window.dwords() as usize {
            return Err(RegError::PastWindow {
                window,
                offset,
                count: values.len(),
            });
        }
        if values
            .iter()
            .enumerate()
            .all(|(i, &v)| self.banks[window.slot()].get(start + i) == Some(v))
        {
            return Ok(values.len());
        }
        let bank = Arc::make_mut(&mut self.banks[window.slot()]);
        for (i, &v) in values.iter().enumerate() {
            bank.set(start + i, v);
        }
        Ok(values.len())
    }

    /// Run `CLEAR_STATE`: the context window becomes the clear-state image.
    pub fn clear_state(&mut self) {
        let bank = Arc::make_mut(&mut self.banks[Window::Context.slot()]);
        bank.forget_all();
        for &(off, v) in self.clear_state.iter() {
            bank.set(off as usize, v);
        }
    }

    /// Apply one walker item.
    pub fn apply(&mut self, item: &Item<'_>) -> Result<Applied, RegError> {
        match item {
            Item::Type3 {
                op: Op::SetReg(s), ..
            } => {
                let values = s.values.to_vec();
                self.write_in(s.window, s.offset as u32, &values)
                    .map(Applied::Wrote)
            }
            Item::Type3 {
                op: Op::ClearState, ..
            } => {
                self.clear_state();
                Ok(Applied::ClearState)
            }
            Item::Type0 { header, values, .. } => self
                .write(header.type0_base(), values.iter())
                .map(Applied::Wrote),
            _ => Ok(Applied::Ignored),
        }
    }

    /// Number of written registers in `window`.
    pub fn written(&self, window: Window) -> usize {
        self.banks[window.slot()].count()
    }

    /// Written registers in `window` as `(absolute dword index, value)`, in index order.
    /// Walks the written bitmap, so the cost follows the written count rather
    /// than the window size (16 Ki dwords for UCONFIG).
    pub fn iter(&self, window: Window) -> impl Iterator<Item = (u32, u32)> + '_ {
        let bank = &self.banks[window.slot()];
        bank.written
            .iter()
            .enumerate()
            .flat_map(move |(word, &bits)| {
                let mut bits = bits;
                std::iter::from_fn(move || {
                    if bits == 0 {
                        return None;
                    }
                    let off = word * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    Some(off)
                })
            })
            .map(move |off| (window.first_dword() + off as u32, bank.values[off]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::{pkt0, pkt3};
    use crate::opcode as op;
    use crate::walk::Walker;
    use crate::words::to_bytes;

    fn run(regs: &mut ShadowRegs, words: &[u32]) -> Vec<Result<Applied, RegError>> {
        let b = to_bytes(words);
        Walker::new(&b, 0).map(|it| regs.apply(&it)).collect()
    }

    #[test]
    fn snapshots_share_banks_and_isolate_writes_and_clear_state() {
        let mut live = ShadowRegs::with_ps4_clear_state();
        live.write_in(Window::Sh, 0, &[7]).unwrap();
        live.write_in(Window::Context, 0, &[9]).unwrap();
        let checkpoint = live.clone();
        let pending = checkpoint.clone();
        for i in 0..4 {
            assert!(Arc::ptr_eq(&live.banks[i], &pending.banks[i]));
        }
        assert!(Arc::ptr_eq(&live.clear_state, &pending.clear_state));
        live.write_in(Window::Sh, 0, &[7]).unwrap();
        assert!(Arc::ptr_eq(
            &live.banks[Window::Sh.slot()],
            &pending.banks[Window::Sh.slot()]
        ));
        live.write_in(Window::Sh, 0, &[11]).unwrap();
        assert_eq!(pending.get_in(Window::Sh, 0), Some(7));
        assert_eq!(live.get_in(Window::Sh, 0), Some(11));
        assert!(!Arc::ptr_eq(
            &live.banks[Window::Sh.slot()],
            &pending.banks[Window::Sh.slot()]
        ));
        for window in [Window::Context, Window::Config, Window::Uconfig] {
            assert!(Arc::ptr_eq(
                &live.banks[window.slot()],
                &pending.banks[window.slot()]
            ));
        }
        live.set_clear_state(&[(1, 123)]).unwrap();
        live.clear_state();
        assert_eq!(live.get_in(Window::Context, 0), None);
        assert_eq!(live.get_in(Window::Context, 1), Some(123));
        assert_eq!(checkpoint.get_in(Window::Context, 0), Some(9));
        assert_eq!(checkpoint.get_in(Window::Context, 1), None);
        let mut replay = checkpoint;
        replay.write_in(Window::Config, 0, &[42]).unwrap();
        assert_eq!(pending.get_in(Window::Config, 0), None);
    }

    #[test]
    fn set_reg_lands_at_window_offsets() {
        let mut r = ShadowRegs::new();
        let out = run(
            &mut r,
            &[
                pkt3(op::SET_CONTEXT_REG, 2, false),
                0x10,
                0xAA,
                0xBB,
                pkt3(op::SET_SH_REG, 1, false),
                0x4C,
                7,
                pkt3(op::SET_UCONFIG_REG, 1, false),
                0x242,
                4,
                pkt3(op::SET_CONFIG_REG, 1, false),
                0x3,
                9,
            ],
        );
        assert_eq!(
            out,
            vec![
                Ok(Applied::Wrote(2)),
                Ok(Applied::Wrote(1)),
                Ok(Applied::Wrote(1)),
                Ok(Applied::Wrote(1))
            ]
        );
        assert_eq!(r.get(0xA010), Some(0xAA));
        assert_eq!(r.get_in(Window::Context, 0x11), Some(0xBB));
        assert_eq!(r.get(0x2C4C), Some(7));
        assert_eq!(r.get(0xC242), Some(4));
        assert_eq!(r.get(0x2003), Some(9));
        assert_eq!(r.get(0xA012), None);
        assert_eq!(r.written(Window::Context), 2);
    }

    #[test]
    fn index_bits_are_not_part_of_the_offset() {
        let mut r = ShadowRegs::new();
        run(
            &mut r,
            &[pkt3(op::SET_CONTEXT_REG, 1, false), 0x2000_0010, 5],
        );
        assert_eq!(r.get(0xA010), Some(5));
    }

    #[test]
    fn past_window_writes_nothing() {
        let mut r = ShadowRegs::new();
        let out = run(&mut r, &[pkt3(op::SET_SH_REG, 2, false), 0x3FF, 1, 2]);
        assert_eq!(
            out,
            vec![Err(RegError::PastWindow {
                window: Window::Sh,
                offset: 0x3FF,
                count: 2
            })]
        );
        assert_eq!(r.written(Window::Sh), 0);
    }

    #[test]
    fn set_reg_with_offset_only_writes_nothing() {
        let mut r = ShadowRegs::new();
        assert_eq!(
            run(&mut r, &[pkt3(op::SET_SH_REG, 0, false), 0x40]),
            vec![Ok(Applied::Wrote(0))]
        );
        assert_eq!(r.written(Window::Sh), 0);
    }

    #[test]
    fn type0_uses_absolute_indices() {
        let mut r = ShadowRegs::new();
        assert_eq!(
            run(&mut r, &[pkt0(0xA0B4, 1), 1, 2]),
            vec![Ok(Applied::Wrote(2))]
        );
        assert_eq!(r.get(0xA0B5), Some(2));
        assert_eq!(
            run(&mut r, &[pkt0(0x1000, 0), 1]),
            vec![Err(RegError::OutsideWindows {
                index: 0x1000,
                count: 1
            })]
        );
    }

    #[test]
    fn clear_state_touches_only_context() {
        let mut r = ShadowRegs::new();
        r.set_clear_state(&[(0x202, 0xCC)]).unwrap();
        run(
            &mut r,
            &[
                pkt3(op::SET_CONTEXT_REG, 1, false),
                0x10,
                1,
                pkt3(op::SET_SH_REG, 1, false),
                0x10,
                2,
                pkt3(op::CLEAR_STATE, 0, false),
                0,
            ],
        );
        assert_eq!(r.get(0xA010), None);
        assert_eq!(r.get(0xA202), Some(0xCC));
        assert_eq!(r.get(0x2C10), Some(2));
        assert!(r.set_clear_state(&[(0x2000, 0)]).is_err());
    }

    #[test]
    fn iter_is_in_index_order() {
        let mut r = ShadowRegs::new();
        r.write(0xA020, [3]).unwrap();
        r.write(0xA010, [1, 2]).unwrap();
        assert_eq!(
            r.iter(Window::Context).collect::<Vec<_>>(),
            vec![(0xA010, 1), (0xA011, 2), (0xA020, 3)]
        );
    }

    #[test]
    fn bitmap_iter_matches_every_written_register_at_word_and_window_edges() {
        let mut r = ShadowRegs::new();
        for window in Window::ALL {
            let (first, n) = (window.first_dword(), window.dwords());
            for off in [0, 1, 62, 63, 64, 65, 127, 128, n / 2, n - 2, n - 1] {
                r.write(first + off, [off ^ 0x5a5a]).unwrap();
            }
            let expected: Vec<_> = (0..n)
                .filter_map(|off| r.get(first + off).map(|v| (first + off, v)))
                .collect();
            assert_eq!(r.iter(window).collect::<Vec<_>>(), expected);
            assert_eq!(expected.len(), r.written(window));
        }
    }
}
