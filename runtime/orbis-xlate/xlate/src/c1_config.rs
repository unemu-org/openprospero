// SPDX-License-Identifier: BSD-2-Clause
//! Explicit test-only plans. No environment reads, XI bit assignments or production policy.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    E0,
    E1,
    T,
    R,
}

impl Mode {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "E0" => Ok(Self::E0),
            "E1" => Ok(Self::E1),
            "T" => Ok(Self::T),
            "R" => Ok(Self::R),
            _ => Err("mode must be E0, E1, T or R"),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::E0 => "E0",
            Self::E1 => "E1",
            Self::T => "T",
            Self::R => "R",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ordering {
    FullTso,
    EntsoVerified,
}

impl Ordering {
    pub fn name(self) -> &'static str {
        match self {
            Self::FullTso => "full-tso",
            Self::EntsoVerified => "entso-verified",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub mode: Mode,
    pub count: bool,
    pub observer: bool,
    pub primary: bool,
    pub ordering: Ordering,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub optimize: bool,
    pub threshold: Option<u32>,
    pub background: bool,
    pub regions: bool,
    pub region_max_blocks: u32,
    pub region_max_instructions: u32,
}

impl Config {
    pub fn plan(self) -> Result<Plan, &'static str> {
        if self.primary && (self.count || self.observer) {
            return Err("primary timing requires count and observer off");
        }
        Ok(Plan {
            optimize: self.mode != Mode::E0,
            threshold: match self.mode {
                Mode::T | Mode::R => Some(50),
                _ => None,
            },
            background: self.mode == Mode::R,
            regions: self.mode == Mode::R,
            region_max_blocks: if self.mode == Mode::R { 16 } else { 0 },
            region_max_instructions: if self.mode == Mode::R { 256 } else { 0 },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_modes_and_instrumentation() {
        for mode in [Mode::E0, Mode::E1, Mode::T, Mode::R] {
            assert_eq!(Mode::parse(mode.name()), Ok(mode));
            for count in [false, true] {
                for observer in [false, true] {
                    let config = Config {
                        mode,
                        count,
                        observer,
                        primary: true,
                        ordering: Ordering::FullTso,
                    };
                    assert_eq!(config.plan().is_ok(), !(count || observer));
                    let plan = Config {
                        primary: false,
                        ..config
                    }
                    .plan()
                    .unwrap();
                    assert_eq!(
                        plan.threshold,
                        if matches!(mode, Mode::T | Mode::R) {
                            Some(50)
                        } else {
                            None
                        }
                    );
                    assert_eq!(plan.regions, mode == Mode::R);
                    assert_eq!(plan.background, plan.regions);
                    assert_eq!(plan.optimize, mode != Mode::E0);
                }
            }
        }
        for invalid in ["", "e0", "bg", "R50", "E2"] {
            assert!(Mode::parse(invalid).is_err());
        }
    }
}
