// SPDX-License-Identifier: BSD-2-Clause
//! All durations are batch nanoseconds; corrected values remain signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    PublishOff,
    PublishOn,
    Native,
    CombinedOff,
    CombinedOn,
}

impl Cell {
    pub fn name(self) -> &'static str {
        match self {
            Self::PublishOff => "publication_off",
            Self::PublishOn => "publication_on",
            Self::Native => "native_getpid",
            Self::CombinedOff => "combined_off",
            Self::CombinedOn => "combined_on",
        }
    }
    pub fn publishes(self) -> bool {
        self != Self::Native
    }
    pub fn fp(self) -> bool {
        matches!(self, Self::PublishOn | Self::CombinedOn)
    }
    pub fn calls(self) -> bool {
        matches!(self, Self::Native | Self::CombinedOff | Self::CombinedOn)
    }
    pub fn order(on_first: bool) -> [Self; 5] {
        if on_first {
            [
                Self::PublishOn,
                Self::PublishOff,
                Self::Native,
                Self::CombinedOn,
                Self::CombinedOff,
            ]
        } else {
            [
                Self::PublishOff,
                Self::PublishOn,
                Self::Native,
                Self::CombinedOff,
                Self::CombinedOn,
            ]
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub iterations: u64,
    pub raw_ns: u64,
    pub empty_ns: u64,
}

impl Timing {
    pub fn new(iterations: u64, raw_ns: u64, empty_ns: u64) -> Result<Self, &'static str> {
        if iterations == 0 {
            return Err("zero-work timing");
        }
        Ok(Self {
            iterations,
            raw_ns,
            empty_ns,
        })
    }
    pub fn corrected_ns(self) -> i128 {
        i128::from(self.raw_ns) - i128::from(self.empty_ns)
    }
    pub fn per_operation_ns(self) -> f64 {
        self.corrected_ns() as f64 / self.iterations as f64
    }
    pub fn fp_delta_ns(on: Self, off: Self) -> Result<i128, &'static str> {
        if on.iterations != off.iterations {
            return Err("FP pair has different work");
        }
        Ok(on.corrected_ns() - off.corrected_ns())
    }
}

/// Scalar getpid has no specified secondary return; keep it raw, never assume zero.
pub fn validate_native_returns(
    pid: u64,
    success: (u64, u64, bool),
    error: (u64, u64, bool),
) -> Result<(), &'static str> {
    if pid == 0 || success.0 != pid || success.2 {
        return Err("getpid value/carry mismatch");
    }
    if error.0 != 9 || !error.2 {
        return Err("close(-1) must return EBADF with carry set");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subtraction_is_signed_and_uses_batch_denominator() {
        let off = Timing::new(100, 900, 1000).unwrap();
        let on = Timing::new(100, 2500, 1200).unwrap();
        assert_eq!(off.corrected_ns(), -100);
        assert_eq!(off.per_operation_ns(), -1.0);
        assert_eq!(Timing::fp_delta_ns(on, off), Ok(1400));
        assert_eq!(Timing::fp_delta_ns(off, on), Ok(-1400));
        assert_eq!(Timing::new(1, 100, 100).unwrap().corrected_ns(), 0);
        assert!(Timing::new(0, 100, 100).is_err());
        assert!(Timing::fp_delta_ns(on, Timing::new(99, 1, 2).unwrap()).is_err());
        assert_eq!(
            Timing::new(1, 0, u64::MAX).unwrap().corrected_ns(),
            -i128::from(u64::MAX)
        );
    }
    #[test]
    fn return_checks_reject_both_value_and_carry_errors() {
        assert!(validate_native_returns(42, (42, 99, false), (9, 88, true)).is_ok());
        for (success, error) in [
            ((42, 0, true), (9, 0, true)),
            ((43, 0, false), (9, 0, true)),
            ((42, 0, false), (9, 0, false)),
            ((42, 0, false), (22, 0, true)),
        ] {
            assert!(validate_native_returns(42, success, error).is_err());
        }
    }
    #[test]
    fn five_cells_and_explicit_fp_order() {
        let a = Cell::order(false);
        let b = Cell::order(true);
        assert_eq!(a[0], b[1]);
        assert_eq!(a[3], b[4]);
        assert_eq!(a.iter().filter(|c| c.publishes()).count(), 4);
        assert_eq!(a.iter().filter(|c| c.calls()).count(), 3);
        assert_eq!(a.iter().filter(|c| c.fp()).count(), 2);
    }
}
