// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Encode an AddrLib-checked Layout as a numeric plan; graphics uploads it per
//! draw instead of specializing addresses/dimensions or maintaining a tile table.
//! A macro tile has a power-of-two footprint. The macro row is ordinary arithmetic;
//! within it the thin single-slice address is an XOR permutation of coordinate bits
//! (including bank/pipe XORs from higher coordinates). Basis vectors are evaluated
//! by Layout itself. Tests compare this decomposition with Layout at every texel.
//!
//! Split micro tiles (a 2D slot whose `tileSplitBytes` is smaller than the 8x8
//! micro tile, e.g. Z32 on the 64-byte depth slot 0): AddrLib
//! (`EgBasedLib::ComputeSurfaceAddrFromCoordMacroTiled`) stores micro tile bytes
//! `[k * split, (k + 1) * split)` in split plane `k`, a whole surface slice of
//! `split`-byte tiles further on, with the bank rotated by `(banks / 2 + 1) * k`.
//! The plane index is a selection of micro tile coordinate bits (the micro order
//! is a bit permutation), so the plan adds `k * stride` to the macro row term and
//! keeps the XOR basis for everything else. That is exact only while the bank
//! rotation is linear in `k`: `(B/2 + 1) * k mod B = k + (B/2) * (k & 1) mod B`,
//! whose only carry leaves the bank field, so it is linear for every power-of-two
//! bank count. [`Plan::new`] still checks the decomposition against Layout and
//! refuses by name rather than trusting that argument for a table it was not
//! tested with. Non-split layouts produce exactly the previous parameters, key and
//! instructions.

use opgpu_tiling::{element_index, ArrayMode, Layout};
use rspirv::spirv::{Op, Word};

/// Split-plane selection: the plane index bits contributed by coordinate bits
/// 0..2 (inside one micro tile) and the byte stride between planes.
#[derive(Clone, Copy, Debug)]
struct Split {
    x: [u32; 3],
    y: [u32; 3],
    stride: u64,
}

/// Named refusal of a split layout this decomposition cannot express.
pub(super) const NONLINEAR_SPLIT: &str =
    "image tiling: split micro tiles whose plane bank rotation is not linear";

#[derive(Debug)]
pub(super) struct Plan {
    pitch: u32,
    width: u32,
    height: u32,
    /// Bytes of one macro tile (of one split plane of it, for a split layout).
    bytes: u64,
    x: [u64; 14],
    y: [u64; 14],
    split: Option<Split>,
}

impl Plan {
    pub fn new(l: Layout) -> Result<Self, &'static str> {
        let surf = l.surface();
        let (width, height) = match l.tile_mode().array_mode {
            ArrayMode::LinearGeneral | ArrayMode::LinearAligned => (1, 1),
            ArrayMode::Tiled1dThin1 => (8, 8),
            _ => (l.pitch_align(), l.height_align()),
        };
        let micro = 64 * surf.element_bytes;
        let split_bytes = l
            .macro_geometry()
            .map(|g| g.tile_split_bytes)
            .filter(|&s| s < micro);
        let planes = split_bytes.map_or(1, |s| micro / s);
        let bytes = u64::from(width) * u64::from(height) * u64::from(surf.element_bytes)
            / u64::from(planes);
        let pitch = surf.pitch / width;
        let split = split_bytes.map(|s| {
            // Layout::new admitted the micro order for this element size.
            let plane = |x: u32, y: u32| {
                element_index(l.micro_order(), surf.element_bytes, x, y).unwrap_or(0)
                    * surf.element_bytes
                    / s
            };
            Split {
                x: std::array::from_fn(|b| plane(1 << b, 0)),
                y: std::array::from_fn(|b| plane(0, 1 << b)),
                stride: u64::from(pitch) * u64::from(surf.height / height) * bytes,
            }
        });
        let base = |x: u32, y: u32| {
            let k = split.map_or(0, |s| {
                let mut k = 0u64;
                for b in 0..3 {
                    if x >> b & 1 != 0 {
                        k ^= u64::from(s.x[b]);
                    }
                    if y >> b & 1 != 0 {
                        k ^= u64::from(s.y[b]);
                    }
                }
                k * s.stride
            });
            (u64::from(y / height) * u64::from(pitch) + u64::from(x / width)) * bytes + k
        };
        let plan = Self {
            pitch,
            width,
            height,
            bytes,
            x: std::array::from_fn(|b| l.offset(1 << b, 0, 0) ^ base(1 << b, 0)),
            y: std::array::from_fn(|b| l.offset(0, 1 << b, 0) ^ base(0, 1 << b)),
            split,
        };
        if split.is_some() {
            // Every plane index occurs in the first micro tile with bank and pipe
            // bits zero, so a non-linear rotation shows there. Points in other
            // macro tiles and rows check the additive plane/row terms as well.
            let edge = |n: u32, step: u32| {
                (0..8)
                    .chain([step - 1, step, step + 9, n - 1])
                    .filter(move |&v| v < n)
            };
            for y in edge(surf.height, height) {
                for x in edge(surf.pitch, width) {
                    if plan.offset(x, y) != l.offset(x, y, 0) {
                        return Err(NONLINEAR_SPLIT);
                    }
                }
            }
        }
        Ok(plan)
    }

    // Host-validated runtime addressing plan. Keeping all 28 basis vectors
    // makes dimensions/pitch/tiling permutations data rather than program text.
    pub(super) fn parameters(&self) -> Vec<u32> {
        let mut v = vec![
            self.pitch,
            self.width.trailing_zeros(),
            self.height.trailing_zeros(),
            self.bytes as u32,
            (self.bytes >> 32) as u32,
        ];
        for d in self.x.into_iter().chain(self.y) {
            v.extend([d as u32, (d >> 32) as u32]);
        }
        v
    }

    /// The split-plane stride words. Resources append them after every level's
    /// block, so a non-split resource keeps its exact parameter layout.
    pub(super) fn split_parameters(&self) -> [u32; 2] {
        let stride = self.split.map_or(0, |s| s.stride);
        [stride as u32, (stride >> 32) as u32]
    }

    pub(super) fn is_split(&self) -> bool {
        self.split.is_some()
    }

    /// Whether every split level of a chain selects planes with the same
    /// coordinate masks: a run-time level index (sampling.rs `Level::Dynamic`)
    /// keeps the masks as structure and reads only the stride as data.
    pub(super) fn shared_split(plans: &[Self]) -> bool {
        let mut splits = plans.iter().filter_map(|p| p.split);
        let first = splits.next();
        splits.all(|s| first.is_some_and(|f| f.x == s.x && f.y == s.y))
    }

    /// Tile footprint and sparse XOR support select emitted instructions. The
    /// numeric coefficients/pitch remain data. This is a small addressing-mode
    /// family, independent of texture addresses and dimensions. A split layout
    /// marks word 0 and appends its plane-selection masks. Append directly so
    /// shader-cache lookups need no temporary allocation per mip level.
    pub(super) fn append_structural_key(&self, key: &mut Vec<u32>) {
        key.extend([
            self.width.trailing_zeros() | (u32::from(self.is_split()) << 8),
            self.height.trailing_zeros(),
            self.x
                .iter()
                .enumerate()
                .fold(0, |m, (b, &v)| m | (u32::from(v != 0) << b)),
            self.y
                .iter()
                .enumerate()
                .fold(0, |m, (b, &v)| m | (u32::from(v != 0) << b)),
        ]);
        if let Some(s) = self.split {
            key.extend(s.x);
            key.extend(s.y);
        }
    }

    /// The byte offset of texel `(x, y)` (u32 each) of `level` from its base.
    /// A static level uses its own plan's footprint and XOR support as
    /// instruction structure; a dynamic one reads the footprint shifts from the
    /// level record and applies every XOR bit any level of `r` uses (a bit whose
    /// basis vector is zero at the selected level XORs zero: the same offset).
    pub(super) fn emit(
        c: &mut crate::regs::Ctx,
        o: usize,
        r: &super::Resource,
        level: super::sampling::Level,
        x: Word,
        y: Word,
    ) -> crate::regs::CResult<Word> {
        use super::sampling::{level_word, level_word64, Level};
        const PLAN: usize = 4;
        let t = c.s.u64();
        let x = c.s.op1(Op::UConvert, t, x)?;
        let y = c.s.op1(Op::UConvert, t, y)?;
        let (sx, sy, support) = match level {
            Level::Static(l) => {
                let plan = super::Resource::plan(&r.surface.levels[l as usize]);
                (
                    c.s.u32c(plan.width.trailing_zeros()),
                    c.s.u32c(plan.height.trailing_zeros()),
                    [plan.x, plan.y].map(|v| v.map(|d| d != 0)),
                )
            }
            Level::Dynamic(_) => {
                let mut support = [[false; 14]; 2];
                for l in &r.surface.levels {
                    let plan = super::Resource::plan(l);
                    for b in 0..14 {
                        support[0][b] |= plan.x[b] != 0;
                        support[1][b] |= plan.y[b] != 0;
                    }
                }
                (
                    level_word(c, o, r, level, PLAN + 1)?,
                    level_word(c, o, r, level, PLAN + 2)?,
                    support,
                )
            }
        };
        // Split planes: the plane-selection masks are structure, the stride is
        // data. A dynamic level uses the masks its split levels share (a level
        // that does not split has stride 0, so its plane term is zero).
        let split = match level {
            Level::Static(l) => super::Resource::plan(&r.surface.levels[l as usize]).split,
            // Admission (`Plan::shared_split`) refused levels whose masks differ.
            Level::Dynamic(_) => r
                .surface
                .levels
                .iter()
                .find_map(|l| super::Resource::plan(l).split),
        };
        let pitch = level_word(c, o, r, level, PLAN)?;
        let pitch = c.s.op1(Op::UConvert, t, pitch)?;
        let col = c.s.shr(t, x, sx)?;
        let row = c.s.shr(t, y, sy)?;
        let row = c.s.op2(Op::IMul, t, row, pitch)?;
        let index = c.s.add(t, row, col)?;
        let bytes = level_word64(c, o, r, level, PLAN + 3)?;
        let mut off = c.s.op2(Op::IMul, t, index, bytes)?;
        if let Some(s) = split {
            // Plane index from micro tile coordinate bits; masks are structural.
            let mut k = c.s.u64c(0);
            for (axis, v) in [x, y].into_iter().enumerate() {
                for b in 0..3 {
                    let mask = [s.x[b], s.y[b]][axis];
                    if mask == 0 {
                        continue;
                    }
                    let bit = c.s.u64c(1 << b);
                    let bit = c.s.and(t, v, bit)?;
                    let set = c.s.nz64(bit)?;
                    let mask = c.s.u64c(u64::from(mask));
                    let zero = c.s.u64c(0);
                    let mask = c.s.select(t, set, mask, zero)?;
                    k = c.s.xor(t, k, mask)?;
                }
            }
            let stride = split_word64(c, o, r, level)?;
            let plane = c.s.op2(Op::IMul, t, k, stride)?;
            off = c.s.add(t, off, plane)?;
        }
        for (axis, v) in [x, y].into_iter().enumerate() {
            for b in 0..14 {
                if !support[axis][b] {
                    continue;
                }
                let bit = c.s.u64c(1 << b);
                let bit = c.s.and(t, v, bit)?;
                let set = c.s.nz64(bit)?;
                let delta = level_word64(c, o, r, level, PLAN + 5 + (axis * 14 + b) * 2)?;
                let zero = c.s.u64c(0);
                let delta = c.s.select(t, set, delta, zero)?;
                off = c.s.xor(t, off, delta)?;
            }
        }
        Ok(off)
    }

    /// The address the emitted code computes, for host validation and tests.
    fn offset(&self, x: u32, y: u32) -> u64 {
        let mut off = (u64::from(y / self.height) * u64::from(self.pitch)
            + u64::from(x / self.width))
            * self.bytes;
        if let Some(s) = self.split {
            let mut k = 0u64;
            for b in 0..3 {
                if x >> b & 1 != 0 {
                    k ^= u64::from(s.x[b]);
                }
                if y >> b & 1 != 0 {
                    k ^= u64::from(s.y[b]);
                }
            }
            off += k * s.stride;
        }
        for b in 0..14 {
            if x >> b & 1 != 0 {
                off ^= self.x[b];
            }
            if y >> b & 1 != 0 {
                off ^= self.y[b];
            }
        }
        off
    }
}

/// The split-plane stride of `level` (`Resource::split_parameter`), as a u64.
fn split_word64(
    c: &mut crate::regs::Ctx,
    o: usize,
    r: &super::Resource,
    level: super::sampling::Level,
) -> crate::regs::CResult<Word> {
    use super::sampling::Level;
    let mut words = [0; 2];
    for (w, word) in words.iter_mut().enumerate() {
        *word = match level {
            Level::Static(l) => r.parameter(c, o, r.split_parameter(l) + w)?,
            Level::Dynamic(index) => {
                let values: Vec<u32> = (0..=r.desc.last_level())
                    .map(|l| r.parameters[r.split_parameter(l) + w])
                    .collect();
                c.image_parameter_indexed(
                    o,
                    r.parameter_base + r.split_parameter(0) + w,
                    index,
                    r.split_parameter(1) - r.split_parameter(0),
                    &values,
                )?
            }
        };
    }
    Ok(c.s.pack(words[0], words[1])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_tiling::{RowSize, Surface, Tables};

    /// `EgBasedLib::ComputeBankFromCoord`'s split rotation is linear in the plane
    /// index exactly when no two plane indices carry into a shared bank bit.
    fn rotation_is_linear(banks: u32, planes: u32) -> bool {
        let rot = |k: u32| ((banks / 2 + 1) * k) & (banks - 1);
        (0..planes).all(|a| (0..planes).all(|b| rot(a ^ b) == rot(a) ^ rot(b)))
    }

    #[test]
    fn basis_is_the_checked_layout_including_non_power_of_two_macro_rows() {
        let mut checked = 0;
        let mut split = 0;
        let mut refused = Vec::new();
        for row in [RowSize::Kib2, RowSize::Kib4] {
            let tables = Tables::liverpool(row);
            for tile_index in 0..32 {
                for element_bytes in [1, 2, 4, 8, 16] {
                    let Ok(base) = Layout::new(
                        &tables,
                        Surface {
                            tile_index,
                            element_bytes,
                            pitch: 1024,
                            height: 1024,
                        },
                    ) else {
                        continue;
                    };
                    let planes = base
                        .macro_geometry()
                        .map_or(1, |g| (64 * element_bytes / g.tile_split_bytes).max(1));
                    let linear = base
                        .macro_geometry()
                        .is_none_or(|g| rotation_is_linear(g.banks.banks, planes));
                    for cols in [1, 3, 5] {
                        let l = Layout::new(
                            &tables,
                            Surface {
                                pitch: base.pitch_align() * cols,
                                height: base.height_align() * 3,
                                ..base.surface()
                            },
                        )
                        .unwrap();
                        let p = match Plan::new(l) {
                            Ok(p) => p,
                            Err(why) => {
                                assert_eq!(why, NONLINEAR_SPLIT);
                                assert!(!linear, "refused a linear split: {l:?}");
                                refused.push((row, tile_index, element_bytes));
                                continue;
                            }
                        };
                        assert!(linear, "admitted a non-linear split: {l:?}");
                        assert_eq!(p.is_split(), planes > 1);
                        split += usize::from(planes > 1);
                        for y in 0..l.surface().height {
                            for x in 0..l.surface().pitch {
                                assert_eq!(p.offset(x, y), l.offset(x, y, 0), "{l:?}: {x},{y}");
                                checked += 1;
                            }
                        }
                        // High bits exercise bank/pipe XOR beyond the first macro row.
                        for y in [127, 1023, 8191, 16383] {
                            for x in [127, 1023, 8191, 16383] {
                                assert_eq!(p.offset(x, y), l.offset(x, y, 0));
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 100_000);
        // Z16 on slot 0, Z32 on slots 0 and 1, and the wider elements on slots 0-3
        // under both row sizes.
        assert!(split >= 30, "{split}");
        // The rotation is linear for every Liverpool split, 128-bit elements on the
        // 64-byte slot (16 planes) included; the guard never fires here.
        assert!(refused.is_empty(), "{refused:?}");
        assert!(rotation_is_linear(16, 16) && rotation_is_linear(8, 8));
    }

    /// AMD AddrLib's own addresses (`graphics/tiling/tests/data/addrlib_cik.txt`,
    /// generated by `graphics/tiling/oracle/build.sh`), sampled in slice 0, for every
    /// surface the plan admits, including the split depth slots 0 and 1.
    #[test]
    fn plan_matches_addrlib_sample_addresses_including_split_depth() {
        let tables = Tables::liverpool(RowSize::Kib2);
        let mut checked = 0;
        let mut split = 0;
        for line in include_str!("../../../tiling/tests/data/addrlib_cik.txt")
            .lines()
            .filter(|l| l.starts_with("surface "))
        {
            let kv: std::collections::HashMap<&str, &str> = line
                .split_whitespace()
                .filter_map(|t| t.split_once('='))
                .collect();
            let num = |k: &str| -> u64 { kv[k].parse().unwrap() };
            let (w, h) = (num("w") as u32, num("h") as u32);
            let l = Layout::new(
                &tables,
                Surface {
                    tile_index: num("tile") as u8,
                    element_bytes: num("bpp") as u32 / 8,
                    pitch: num("pitch") as u32,
                    height: num("height") as u32,
                },
            )
            .unwrap();
            let Ok(p) = Plan::new(l) else {
                assert_eq!((num("tile"), num("bpp")), (0, 128), "{line}");
                continue;
            };
            assert_eq!(p.offset(w / 2, h / 2), num("sample_mid0"), "{line}");
            assert_eq!(p.offset(w - 1, h - 1), num("sample_end0"), "{line}");
            split += usize::from(p.is_split());
            checked += 1;
        }
        assert!(checked >= 180, "{checked}");
        // Slot 0 at 16/32 bpp and slot 1 at 32 bpp, four sizes each.
        assert!(split >= 12, "{split}");
    }

    #[test]
    fn non_split_plans_keep_the_previous_key_and_parameter_shape() {
        let tables = Tables::liverpool(RowSize::Kib2);
        let l = Layout::new(
            &tables,
            Surface {
                tile_index: 14,
                element_bytes: 4,
                pitch: 1920,
                height: 1088,
            },
        )
        .unwrap();
        let p = Plan::new(l).unwrap();
        assert!(!p.is_split());
        let mut key = Vec::new();
        p.append_structural_key(&mut key);
        assert_eq!(key.len(), 4);
        assert_eq!(p.parameters().len(), 61);
        assert_eq!(p.split_parameters(), [0, 0]);
        // Little Nightmares' Z32 T#: slot 0, pitch 2048, 1080 rows padded to 1152.
        let z = Layout::new(
            &tables,
            Surface {
                tile_index: 0,
                element_bytes: 4,
                pitch: 2048,
                height: 1152,
            },
        )
        .unwrap();
        let p = Plan::new(z).unwrap();
        assert!(p.is_split());
        let mut key = Vec::new();
        p.append_structural_key(&mut key);
        assert_eq!(key.len(), 10);
        assert_eq!(key[0] >> 8, 1);
        // Four 64-byte planes of a 256-byte Z32 micro tile: plane = (x2, y2).
        assert_eq!(&key[4..], &[0, 0, 1, 0, 0, 2]);
        // One plane of a 32 KiB slice-plane footprint per macro tile.
        assert_eq!(p.parameters()[3], 32 * 1024);
        let stride = u64::from(p.split_parameters()[0]) | u64::from(p.split_parameters()[1]) << 32;
        assert_eq!(stride, 2048 * 1152 * 4 / 4);
    }
}
