// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! A bit field of a register, as gfx7.json describes it.

/// Bits `lo..=hi` of a register, with the enum table the field uses, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    /// Field name in gfx7.json.
    pub name: &'static str,
    /// Lowest bit.
    pub lo: u8,
    /// Highest bit (inclusive).
    pub hi: u8,
    /// `(name, value)` pairs of the field's enum.
    pub values: Option<&'static [(&'static str, u32)]>,
}

impl Field {
    /// A field over bits `lo..=hi`.
    pub const fn new(
        name: &'static str,
        lo: u8,
        hi: u8,
        values: Option<&'static [(&'static str, u32)]>,
    ) -> Self {
        Self {
            name,
            lo,
            hi,
            values,
        }
    }

    /// The field's bits in place.
    pub const fn mask(self) -> u32 {
        let width = (self.hi - self.lo + 1) as u32;
        let ones = if width == 32 {
            u32::MAX
        } else {
            (1 << width) - 1
        };
        ones << self.lo
    }

    /// The field value of register value `reg`.
    pub const fn get(self, reg: u32) -> u32 {
        (reg & self.mask()) >> self.lo
    }

    /// Whether a one-bit field is set.
    pub const fn is_set(self, reg: u32) -> bool {
        self.get(reg) != 0
    }

    /// `reg` with this field replaced by `value` (truncated to the field width).
    pub const fn set(self, reg: u32, value: u32) -> u32 {
        (reg & !self.mask()) | ((value << self.lo) & self.mask())
    }

    /// The enum name of `value`, if the field has an enum and the value is in it.
    pub fn value_name(self, value: u32) -> Option<&'static str> {
        self.values?
            .iter()
            .find(|&&(_, v)| v == value)
            .map(|&(n, _)| n)
    }

    /// Whether the field's enum is a set of non-overlapping bit masks rather than a list of
    /// values (gfx7.json uses enums for masks too: `EXCP_EN` single bits, `FLOAT_MODE` bit
    /// pairs).
    pub fn is_flags(self) -> bool {
        self.values.is_some_and(|v| {
            let mut seen = 0u32;
            v.iter().all(|&(_, x)| {
                let ok = x != 0 && seen & x == 0;
                seen |= x;
                ok
            })
        })
    }

    /// Whether `value` is outside the field's enum: not an entry, or for a flag enum, a bit
    /// no entry names. False for fields without an enum.
    pub fn is_unknown_value(self, value: u32) -> bool {
        match self.values {
            None => false,
            Some(v) if self.is_flags() => value & !v.iter().fold(0, |a, &(_, x)| a | x) != 0,
            Some(_) => self.value_name(value).is_none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_set_mask() {
        let f = Field::new("F", 2, 6, None);
        assert_eq!(f.mask(), 0x7C);
        assert_eq!(f.get(0x28), 0xA);
        assert_eq!(f.set(0xFFFF_FFFF, 0), 0xFFFF_FF83);
        assert_eq!(Field::new("W", 0, 31, None).mask(), u32::MAX);
        let e = Field::new("E", 0, 1, Some(&[("A", 0), ("B", 2)]));
        assert_eq!(e.value_name(2), Some("B"));
        assert!(e.is_unknown_value(1));
        assert!(!f.is_unknown_value(99));
        let flags = Field::new("X", 0, 3, Some(&[("A", 1), ("B", 4)]));
        assert!(flags.is_flags() && !e.is_flags());
        assert!(!flags.is_unknown_value(0) && !flags.is_unknown_value(5));
        assert!(flags.is_unknown_value(2));
    }
}
