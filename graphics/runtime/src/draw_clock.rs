// SPDX-License-Identifier: BSD-2-Clause
//! Optional draw diagnostic clocks. Disabled scopes never query the clock.
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) struct PhaseClock(Option<Instant>);
impl PhaseClock {
    pub fn new(enabled: bool) -> Self {
        Self::with_clock(enabled, Instant::now)
    }
    fn with_clock(enabled: bool, now: impl FnOnce() -> Instant) -> Self {
        Self(enabled.then(now))
    }
    pub fn elapsed(self) -> Duration {
        self.0.map_or(Duration::ZERO, |start| start.elapsed())
    }
}
impl std::ops::Sub for PhaseClock {
    type Output = Duration;
    fn sub(self, other: Self) -> Duration {
        self.0.zip(other.0).map_or(Duration::ZERO, |(a, b)| a - b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_phase_marks_never_read_the_clock() {
        let mark = PhaseClock::with_clock(false, || panic!("disabled clock read"));
        assert_eq!(mark.elapsed(), Duration::ZERO);
        assert_eq!(mark - mark, Duration::ZERO);
        let mut reads = 0;
        let now = Instant::now();
        let first = PhaseClock::with_clock(true, || {
            reads += 1;
            now
        });
        let second = PhaseClock::with_clock(true, || {
            reads += 1;
            now + Duration::from_micros(17)
        });
        assert_eq!(reads, 2);
        assert_eq!(second - first, Duration::from_micros(17));
    }
}
