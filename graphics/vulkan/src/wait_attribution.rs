// SPDX-License-Identifier: BSD-2-Clause
//! Fence attribution only. No resource inventory or guest-memory inspection.
use std::{
    collections::BTreeMap,
    panic::Location,
    sync::{Arc, Mutex},
};

/// Stable attribution for waits moved by the ownership refactor. Existing
/// consumers compare these identifiers across revisions.
#[derive(Clone, Copy)]
pub(crate) struct Site {
    file: &'static str,
    line: u32,
}
impl Site {
    pub(crate) const fn new(file: &'static str, line: u32) -> Self {
        Self { file, line }
    }
}
impl From<&'static Location<'static>> for Site {
    fn from(site: &'static Location<'static>) -> Self {
        Self {
            file: site.file(),
            line: site.line(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Context {
    reason: &'static str,
    host_read: &'static str,
    overlap: &'static str,
    draw: u64,
    recovery: bool,
}
impl Default for Context {
    fn default() -> Self {
        Self {
            reason: "device_preparation",
            host_read: "none",
            overlap: "none",
            draw: 0,
            recovery: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Origin {
    file: &'static str,
    line: u32,
    reason: &'static str,
    interval: u64,
    draw: u64,
    host_read: &'static str,
    overlap: &'static str,
    recovery: bool,
}

#[derive(Default)]
struct WaitTotals {
    count: u64,
    micros: u64,
}

#[derive(Default)]
pub(crate) struct Attribution {
    context: Context,
    interval: u64,
    origins: BTreeMap<Origin, WaitTotals>,
    joins: Vec<(Context, u64, usize, Vec<(usize, usize)>)>,
}

/// Owns only diagnostic state, so callers can continue mutating their renderer.
/// Nested recovery/publication scopes restore the enclosing boundary reason.
pub struct WaitScope {
    state: Arc<Mutex<Attribution>>,
    previous: Context,
}
impl Drop for WaitScope {
    fn drop(&mut self) {
        self.state.lock().unwrap().context = self.previous;
    }
}

impl Attribution {
    pub(crate) fn begin_submit(&mut self) {
        self.context = Context::default();
        self.interval = 0;
        self.origins.clear();
        self.joins.clear();
    }
    pub(crate) fn advance_interval(&mut self) {
        self.interval += 1;
    }
    pub(crate) fn prepare_draw(&mut self, draw: u64) {
        self.context = Context {
            reason: "draw_preparation",
            draw,
            ..Context::default()
        };
    }
    pub(crate) fn record(&mut self, site: impl Into<Site>, micros: u64) {
        let site = site.into();
        let c = self.context;
        let totals = self
            .origins
            .entry(Origin {
                file: site.file,
                line: site.line,
                reason: c.reason,
                interval: self.interval,
                draw: c.draw,
                host_read: c.host_read,
                overlap: c.overlap,
                recovery: c.recovery,
            })
            .or_default();
        totals.count += 1;
        totals.micros += micros;
    }
    pub(crate) fn summary(&self) -> String {
        self.summary_by(|totals| totals.count)
    }
    pub(crate) fn duration_summary(&self) -> String {
        self.summary_by(|totals| totals.micros)
    }
    fn summary_by(&self, value: impl Fn(&WaitTotals) -> u64) -> String {
        let entries = self
            .origins
            .iter()
            .map(|(o, totals)| {
                let count = value(totals);
                // Call sites are static compiler locations; no stack walk or format
                // work occurs on the wait path itself.
                let file = o.file.rsplit('/').next().unwrap_or(o.file);
                format!(
                    "{file}:{}@{}/i{}/d{}/{}/{}/r{}:{count}",
                    o.line,
                    o.reason,
                    o.interval,
                    o.draw,
                    o.host_read,
                    o.overlap,
                    u8::from(o.recovery)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("{{{entries}}}")
    }
    pub(crate) fn count(&self) -> u64 {
        self.origins.values().map(|t| t.count).sum()
    }
    pub(crate) fn join(&mut self, submitted: usize, outstanding: Vec<(usize, usize)>) {
        self.joins
            .push((self.context, self.interval, submitted, outstanding));
    }
    pub(crate) fn join_summary(&self) -> String {
        let entries = self
            .joins
            .iter()
            .map(|(c, interval, submitted, ranges)| {
                let outstanding: usize = ranges.iter().map(|(first, end)| end - first).sum();
                let ranges = ranges.iter().map(|(first, end)| format!("{first}..{end}")).collect::<Vec<_>>().join("+");
                format!(
                    "{}/{}/i{interval}/d{}:prefix[0..{submitted}]/outstanding={outstanding}/ranges[{ranges}]/overlap={}/recovery={}",
                    c.reason, c.host_read, c.draw, c.overlap, c.recovery
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("[{entries}]")
    }
}

pub(crate) fn scope(
    state: &Arc<Mutex<Attribution>>,
    reason: &'static str,
    host_read: &'static str,
    overlap: &'static str,
    draw: u64,
) -> WaitScope {
    let previous = {
        let mut state = state.lock().unwrap();
        let previous = state.context;
        state.context = Context {
            reason,
            host_read,
            overlap,
            draw,
            recovery: previous.recovery,
        };
        previous
    };
    WaitScope {
        state: state.clone(),
        previous,
    }
}

pub(crate) fn host_read_scope(
    state: &Arc<Mutex<Attribution>>,
    category: &'static str,
) -> WaitScope {
    let previous = {
        let mut state = state.lock().unwrap();
        let previous = state.context;
        state.context.host_read = category;
        previous
    };
    WaitScope {
        state: state.clone(),
        previous,
    }
}

pub(crate) fn recovery_scope(state: &Arc<Mutex<Attribution>>) -> WaitScope {
    let previous = {
        let mut state = state.lock().unwrap();
        let previous = state.context;
        state.context.recovery = true;
        previous
    };
    WaitScope {
        state: state.clone(),
        previous,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wait_is_counted_and_nested_recovery_restores_the_consumer() {
        let state = Arc::new(Mutex::new(Attribution::default()));
        let site = Location::caller();
        {
            let _boundary = scope(
                &state,
                "host_read_alias",
                "shader_code",
                "candidate_alias",
                7,
            );
            state.lock().unwrap().record(site, 7);
            {
                let _recovery = recovery_scope(&state);
                state.lock().unwrap().record(site, 7);
                state.lock().unwrap().record(site, 7);
            }
            state.lock().unwrap().record(site, 7);
        }
        let state = state.lock().unwrap();
        assert_eq!(state.origins.values().map(|t| t.count).sum::<u64>(), 4);
        assert_eq!(state.origins.len(), 2);
        assert_eq!(
            state
                .origins
                .iter()
                .find(|(o, _)| o.recovery)
                .map(|(_, n)| n.count),
            Some(2)
        );
        assert!(state
            .summary()
            .contains("@host_read_alias/i0/d7/shader_code/candidate_alias/r0:2"));
        assert!(state
            .duration_summary()
            .contains("@host_read_alias/i0/d7/shader_code/candidate_alias/r0:14"));
        assert!(state
            .duration_summary()
            .contains("@host_read_alias/i0/d7/shader_code/candidate_alias/r1:14"));
        assert_eq!(state.context.reason, "device_preparation");
    }

    #[test]
    fn host_categories_preserve_boundary_draw_and_nested_recovery() {
        let state = Arc::new(Mutex::new(Attribution::default()));
        let _boundary = scope(&state, "eop_label", "status_and_publication", "none", 19);
        {
            let _recovery = recovery_scope(&state);
            let _read = host_read_scope(&state, "depth_plane_publication");
            state.lock().unwrap().record(Location::caller(), 11);
        }
        let state = state.lock().unwrap();
        assert!(state
            .summary()
            .contains("@eop_label/i0/d19/depth_plane_publication/none/r1:1"));
        assert_eq!(state.context.host_read, "status_and_publication");
        assert!(!state.context.recovery);
    }

    #[test]
    fn intervals_and_sites_remain_distinct_and_submit_reset_removes_stale_waits() {
        let mut state = Attribution::default();
        state.record(Location::caller(), 11);
        state.advance_interval();
        state.record(Location::caller(), 11);
        assert_eq!(state.origins.len(), 2);
        assert!(state.summary().contains("/i1/"));
        state.begin_submit();
        assert_eq!(state.summary(), "{}");
        assert_eq!(state.duration_summary(), "{}");
        assert_eq!(state.interval, 0);
    }
}
