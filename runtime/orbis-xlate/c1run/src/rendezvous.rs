// SPDX-License-Identifier: BSD-2-Clause
//! A bounded, cancellable one-shot barrier. A failed peer never strands a worker.
use std::{
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct Rendezvous {
    state: Mutex<(usize, bool)>,
    changed: Condvar,
}
impl Rendezvous {
    pub fn cancel(&self) {
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
    }
    pub fn arrive(&self, deadline: Instant) -> Result<(), &'static str> {
        let mut state = self.state.lock().unwrap();
        if state.1 {
            return Err("peer failed");
        }
        state.0 += 1;
        if state.0 > 2 {
            return Err("duplicate barrier arrival");
        }
        self.changed.notify_all();
        while state.0 != 2 && !state.1 {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or(Duration::ZERO);
            if remaining.is_zero() {
                state.1 = true;
                self.changed.notify_all();
                return Err("barrier timeout");
            }
            state = self.changed.wait_timeout(state, remaining).unwrap().0;
        }
        if state.1 {
            Err("peer failed")
        } else {
            Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_arrivals_release_and_failure_is_cancellable() {
        let barrier = Rendezvous::default();
        let deadline = Instant::now() + Duration::from_secs(2);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| barrier.arrive(deadline));
            assert!(barrier.arrive(deadline).is_ok());
            assert!(peer.join().unwrap().is_ok());
        });
        assert!(barrier.arrive(deadline).is_err());
        let failed = Rendezvous::default();
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| failed.arrive(deadline));
            failed.cancel();
            assert!(peer.join().unwrap().is_err());
        });
        assert!(Rendezvous::default().arrive(Instant::now()).is_err());
    }
}
