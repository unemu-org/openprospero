// SPDX-License-Identifier: BSD-2-Clause
//! Ordered display completion; pixel observation is handed off by the adapter.
use crate::{clock::Clock, Event, Fault, Runtime, Sink};
use std::collections::BTreeMap;

pub const POLICY: &str = "synthetic display: 60000/1001 Hz (59.94); optional asynchronous scanout; mode 3 immediate; modes 1/2/4/5/6 next ordered display tick (ASSUMED); vblank is a separate guest DCE timer";
const TICK_NUM: u128 = 1_001_000_000_000;
const TICK_DEN: u128 = 60_000;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registration {
    pub videoout: u32,
    pub index: u32,
    pub va: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub format: u32,
    pub tiling: u32,
}
#[derive(Debug, Clone, Copy)]
pub struct Flip {
    pub videoout: u32,
    pub index: u32,
    pub mode: u32,
    pub argument: u64,
    pub submit_id: u64,
}
#[derive(Default)]
pub(crate) struct Display {
    surfaces: BTreeMap<(u32, u32, u32), Registration>,
    completed: BTreeMap<u32, u64>,
    ticks: BTreeMap<(u32, u32), u128>,
    titles: BTreeMap<(u32, u32), bool>,
    selected: Option<(u32, u32)>,
    policy_revision: u64,
}
impl Display {
    pub(crate) fn destroy(&mut self, ctx: u32) {
        self.surfaces.retain(|key, _| key.0 != ctx);
        self.ticks.retain(|key, _| key.0 != ctx);
        self.completed.remove(&ctx);
        self.titles.retain(|key, _| key.0 != ctx);
        if self.selected.is_some_and(|key| key.0 == ctx) {
            self.selected = None;
        }
    }
    pub(crate) fn failed_or_started(&mut self, ctx: u32) {
        self.completed.remove(&ctx);
    }
    pub(crate) fn completed(&mut self, ctx: u32, id: u64) {
        self.completed.insert(ctx, id);
    }
}
impl Runtime {
    /// Kernel supplies exact-jail focus and image roles. ASSUMED presentation
    /// policy, independent of faithful flip completion and vblank.
    pub fn scanout_policy(
        &mut self,
        ctx: u32,
        videoout: u32,
        title: u32,
        selected: u32,
        selected_port: u32,
    ) -> Result<(), Fault> {
        if self.state(ctx).is_none() {
            return Err(Fault::NoContext(ctx));
        }
        if videoout > 3 || title > 1 || selected_port > 3 || (selected == 0 && selected_port != 0) {
            return Err(Fault::BadMessage("invalid scanout policy".into()));
        }
        if selected != 0 && self.state(selected).is_none() {
            return Err(Fault::NoContext(selected));
        }
        let selected = (selected != 0).then_some((selected, selected_port));
        if self.display.titles.insert((ctx, videoout), title != 0) != Some(title != 0)
            || self.display.selected != selected
        {
            self.display.policy_revision = self.display.policy_revision.wrapping_add(1);
        }
        self.display.selected = selected;
        Ok(())
    }
    pub(crate) fn scanout_selection(&self) -> Option<(u32, u32)> {
        self.display.selected
    }
    pub(crate) fn scanout_policy_revision(&self) -> u64 {
        self.display.policy_revision
    }
    pub fn scanout_allowed(&self, ctx: u32, videoout: u32) -> bool {
        match self.display.selected {
            Some(selected) => selected == (ctx, videoout),
            None => !self
                .display
                .titles
                .get(&(ctx, videoout))
                .copied()
                .unwrap_or(false),
        }
    }
    pub fn unregister(&mut self, ctx: u32, videoout: u32, index: u32) -> Result<(), Fault> {
        if self.state(ctx).is_none() {
            return Err(Fault::NoContext(ctx));
        }
        if videoout > 3 || index >= 16 {
            return Err(Fault::BadMessage("invalid scanout unregister".into()));
        }
        self.display.surfaces.remove(&(ctx, videoout, index));
        if !self
            .display
            .surfaces
            .keys()
            .any(|k| k.0 == ctx && k.1 == videoout)
        {
            self.display.ticks.remove(&(ctx, videoout));
            self.display.titles.remove(&(ctx, videoout));
            if self.display.selected == Some((ctx, videoout)) {
                self.display.selected = None;
            }
        }
        Ok(())
    }
    pub fn registration(&self, ctx: u32, videoout: u32, index: u32) -> Option<Registration> {
        self.display.surfaces.get(&(ctx, videoout, index)).copied()
    }
    pub fn register(&mut self, ctx: u32, r: Registration) -> Result<(), Fault> {
        if self.state(ctx).is_none() {
            return Err(Fault::NoContext(ctx));
        }
        // Retain verbatim. The optional presenter validates geometry separately;
        // an unsupported scanout must not turn successful flips into faults.
        if r.videoout > 3 || r.index >= 16 || r.va == 0 || r.va & 3 != 0 {
            return Err(Fault::BadMessage(
                "VIDEOOUT_REGISTER port/index/address".into(),
            ));
        }
        self.display.surfaces.insert((ctx, r.videoout, r.index), r);
        Ok(())
    }
    pub fn flip(
        &mut self,
        ctx: u32,
        f: Flip,
        clock: &mut impl Clock,
        sink: &mut impl Sink,
    ) -> Result<(), Fault> {
        if self.state(ctx).is_none() {
            return Err(Fault::NoContext(ctx));
        }
        if f.videoout > 3
            || !(1..=6).contains(&f.mode)
            || (f.index != u32::MAX
                && !self
                    .display
                    .surfaces
                    .contains_key(&(ctx, f.videoout, f.index)))
        {
            return Err(Fault::BadMessage(
                "FLIP mode/port/unregistered buffer".into(),
            ));
        }
        // The synchronous adapter sends a dependent FLIP only after successful
        // SUBMIT_COMPLETE. Reject early/stale dependencies, including faults.
        if f.submit_id != 0 && self.display.completed.get(&ctx) != Some(&f.submit_id) {
            return Err(Fault::BadMessage(
                "FLIP dependency has not completed".into(),
            ));
        }
        if f.mode != 3 {
            let now = clock.elapsed_ns();
            let tick = now
                .checked_mul(TICK_DEN)
                .map(|n| n / TICK_NUM + 1)
                .ok_or_else(|| Fault::BadMessage("display clock overflow".into()))?;
            let last = self.display.ticks.entry((ctx, f.videoout)).or_default();
            let tick = tick.max(*last + 1);
            let deadline = tick
                .checked_mul(TICK_NUM)
                .map(|n| n.div_ceil(TICK_DEN))
                .ok_or_else(|| Fault::BadMessage("display clock overflow".into()))?;
            clock.wait_until_ns(deadline)?;
            *last = tick;
        }
        sink.event(Event::FlipDone {
            ctx,
            videoout: f.videoout,
            buffer_index: f.index,
            flip_arg: f.argument,
        });
        Ok(())
    }
}
