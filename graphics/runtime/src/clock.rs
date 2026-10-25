// SPDX-License-Identifier: BSD-2-Clause
//! Connection-wide synthetic system clock. This is an assumption, not retail timing.
use crate::Fault;
use std::time::Instant;

pub const HZ: u128 = 27_000_000;
pub const OFFSET: u64 = 1;
pub const POLICY: &str =
    "synthetic system clock: 27000000 Hz, offset=1, epoch=connection creation (ASSUMED)";

/// Injectable monotonic elapsed nanoseconds, shared across contexts by the caller.
pub trait Clock {
    fn elapsed_ns(&mut self) -> u128;
    /// Test clocks can advance directly; live display waits use host monotonic time.
    fn wait_until_ns(&mut self, deadline: u128) -> Result<(), Fault> {
        let now = self.elapsed_ns();
        if deadline > now {
            let ns = u64::try_from(deadline - now)
                .map_err(|_| Fault::BadMessage("display deadline overflow".into()))?;
            std::thread::sleep(std::time::Duration::from_nanos(ns));
        }
        if self.elapsed_ns() < deadline {
            return Err(Fault::BadMessage("display clock did not advance".into()));
        }
        Ok(())
    }
}

pub struct HostClock(Instant);
impl Default for HostClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}
impl Clock for HostClock {
    fn elapsed_ns(&mut self) -> u128 {
        self.0.elapsed().as_nanos()
    }
}

/// Checked u128 scaling; exhaustion faults rather than wrapping time backwards.
pub fn ticks(ns: u128) -> Result<u64, Fault> {
    let value = ns
        .checked_mul(HZ)
        .map(|n| n / 1_000_000_000)
        .and_then(|n| n.checked_add(OFFSET as u128))
        .and_then(|n| u64::try_from(n).ok());
    value.ok_or_else(|| Fault::packet(0, "synthetic clock overflow"))
}
