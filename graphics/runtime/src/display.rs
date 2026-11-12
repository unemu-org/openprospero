// SPDX-License-Identifier: BSD-2-Clause
//! Ordered display completion; pixel observation is handed off by the adapter.
use crate::{clock::Clock, Backing, Event, Fault, Runtime, Sink};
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
/// Explicit per-context, per-port binding; never inferred from a MAP's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelBinding {
    pub base: u64,
    pub slots: u32,
}
/// Initial publication history for offline replay, independent of label bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelPublication {
    pub videoout: u32,
    pub binding: LabelBinding,
    pub published: u16,
}
impl LabelPublication {
    pub(crate) fn validate(&self) -> Result<(), Fault> {
        let b = self.binding;
        if self.videoout > 3
            || b.base == 0
            || b.base & 7 != 0
            || !(1..=16).contains(&b.slots)
            || b.base.checked_add(u64::from(b.slots) * 8).is_none()
            || u32::from(self.published) >> b.slots != 0
        {
            return Err(Fault::BadMessage("capture label publication".into()));
        }
        Ok(())
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LabelStats {
    pub released: u64,
    pub skipped: u64,
}
#[derive(Default, Clone)]
struct PortLabels {
    binding: Option<LabelBinding>,
    published: u16,
}
#[derive(Debug, Clone, Copy)]
pub struct Flip {
    pub videoout: u32,
    pub index: u32,
    pub mode: u32,
    pub argument: u64,
    pub submit_id: u64,
    pub labels: Option<LabelBinding>,
}
#[derive(Default)]
pub(crate) struct Display {
    labels: BTreeMap<(u32, u32), PortLabels>,
    label_stats: LabelStats,
    surfaces: BTreeMap<(u32, u32, u32), Registration>,
    completed: BTreeMap<u32, u64>,
    ticks: BTreeMap<(u32, u32), u128>,
    titles: BTreeMap<(u32, u32), bool>,
    selected: Option<(u32, u32)>,
    policy_revision: u64,
}
impl Display {
    pub(crate) fn destroy(&mut self, ctx: u32) {
        self.labels.retain(|key, _| key.0 != ctx);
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
        if let Some(labels) = self.display.labels.get_mut(&(ctx, videoout)) {
            labels.published &= !(1 << index);
        }
        if !self
            .display
            .surfaces
            .keys()
            .any(|k| k.0 == ctx && k.1 == videoout)
        {
            self.display.labels.remove(&(ctx, videoout));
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
    pub fn registrations(&self, ctx: u32) -> Vec<Registration> {
        self.display
            .surfaces
            .range((ctx, 0, 0)..=(ctx, u32::MAX, u32::MAX))
            .map(|(_, registration)| *registration)
            .collect()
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
    pub fn label_publications(&self, ctx: u32) -> Vec<LabelPublication> {
        self.display
            .labels
            .range((ctx, 0)..=(ctx, u32::MAX))
            .filter_map(|((_, videoout), labels)| {
                Some(LabelPublication {
                    videoout: *videoout,
                    binding: labels.binding?,
                    published: labels.published,
                })
            })
            .collect()
    }
    /// Restore snapshot history once, before the first replayed admission.
    /// Subsequent snapshots are continuity checks, never per-frame reseeding.
    pub fn restore_label_publications(
        &mut self,
        ctx: u32,
        history: &[LabelPublication],
    ) -> Result<(), Fault> {
        if self.state(ctx).is_none() {
            return Err(Fault::NoContext(ctx));
        }
        let mut ports = std::collections::BTreeSet::new();
        for entry in history {
            entry.validate()?;
            if !ports.insert(entry.videoout) {
                return Err(Fault::BadMessage("duplicate capture label port".into()));
            }
        }
        self.display.labels.retain(|key, _| key.0 != ctx);
        for entry in history {
            self.display.labels.insert(
                (ctx, entry.videoout),
                PortLabels {
                    binding: Some(entry.binding),
                    published: entry.published,
                },
            );
        }
        Ok(())
    }
    pub fn flip_label_stats(&self) -> LabelStats {
        self.display.label_stats
    }
    /// Validate at dependency readiness, without retaining a borrowed backing.
    pub(crate) fn prepare_flip(
        &self,
        ctx: u32,
        f: Flip,
        clock: &mut impl Clock,
    ) -> Result<PreparedFlip, Fault> {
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
        if let Some(labels) = f.labels {
            if labels.base == 0
                || labels.base & 7 != 0
                || !(1..=16).contains(&labels.slots)
                || labels
                    .base
                    .checked_add(u64::from(labels.slots) * 8)
                    .is_none()
                || (f.index != u32::MAX && f.index >= labels.slots)
            {
                return Err(Fault::BadMessage("FLIP label binding".into()));
            }
        }
        // The synchronous adapter sends a dependent FLIP only after successful
        // SUBMIT_COMPLETE. Reject early/stale dependencies, including faults.
        if f.submit_id != 0 && self.display.completed.get(&ctx) != Some(&f.submit_id) {
            return Err(Fault::BadMessage(
                "FLIP dependency has not completed".into(),
            ));
        }
        // Timed flips need this read for scheduling. Immediate flips only
        // sample the clock inside the enabled trace closure.
        let mut ready = (f.mode != 3).then(|| clock.elapsed_ns());
        opgpu_vulkan::trace::fields("flip_ready", || {
            let ready = *ready.get_or_insert_with(|| clock.elapsed_ns());
            format!(
                "clock_ns={ready} port={} index={} argument={}",
                f.videoout, f.index, f.argument
            )
        });
        let (deadline, tick) = if f.mode != 3 {
            let now = ready.unwrap();
            let tick = now
                .checked_mul(TICK_DEN)
                .map(|n| n / TICK_NUM + 1)
                .ok_or_else(|| Fault::BadMessage("display clock overflow".into()))?;
            let last = self
                .display
                .ticks
                .get(&(ctx, f.videoout))
                .copied()
                .unwrap_or(0);
            let tick = tick.max(last + 1);
            let deadline = tick
                .checked_mul(TICK_NUM)
                .map(|n| n.div_ceil(TICK_DEN))
                .ok_or_else(|| Fault::BadMessage("display clock overflow".into()))?;
            opgpu_vulkan::trace::fields("flip_deadline", || {
                format!("clock_ns={now} deadline_ns={deadline}")
            });
            (Some(deadline), Some(tick))
        } else {
            opgpu_vulkan::trace::fields("flip_deadline", || {
                let ready = ready.unwrap();
                format!("clock_ns={ready} deadline_ns={ready}")
            });
            (None, None)
        };
        let mut releases = Vec::new();
        // ASSUMED (op-q8o.28; proper path op-q8o.29): a completed flip
        // supersedes every other slot published by this port's earlier flips.
        // Never clear an unflipped slot or the newly displayed buffer. Blanking
        // has no buffer label. A changed binding starts a fresh publication set.
        let mut labels = self
            .display
            .labels
            .get(&(ctx, f.videoout))
            .cloned()
            .unwrap_or_default();
        if labels.binding != f.labels {
            labels.binding = f.labels;
            labels.published = 0;
        }
        if let Some(binding) = f.labels.filter(|_| f.index != u32::MAX) {
            labels.published |= 1 << f.index;
            for index in 0..binding.slots {
                if index == f.index || labels.published & (1 << index) == 0 {
                    continue;
                }
                releases.push(binding.base + u64::from(index) * 8);
            }
        }
        Ok(PreparedFlip {
            ctx,
            flip: f,
            deadline,
            tick,
            labels,
            releases,
        })
    }
    /// E1 retains RAM scanout. A prepared FLIP materializes resident results
    /// before label rotation, FLIP_DONE and RAM scanout, including physical
    /// aliases of a registered surface in another context. Called after
    /// prepare_flip succeeded; a failure leaves no display state changed.
    pub(crate) fn materialize_for_flip(&mut self, backing: &mut impl Backing) -> Result<(), Fault> {
        if let Some(engine) = &mut self.lane.draws {
            if engine.mode == crate::draw::GpuMode::Resident {
                engine.flush_for("flip_scanout", &self.device.mappings, backing)?;
            }
        }
        Ok(())
    }
    pub(crate) fn retire_flip(&mut self, prepared: PreparedFlip, stats: LabelStats) {
        let key = (prepared.ctx, prepared.flip.videoout);
        if let Some(tick) = prepared.tick {
            self.display.ticks.insert(key, tick);
        }
        self.display.labels.insert(key, prepared.labels);
        self.display.label_stats.released += stats.released;
        self.display.label_stats.skipped += stats.skipped;
    }
    pub fn flip(
        &mut self,
        ctx: u32,
        f: Flip,
        backing: &mut impl Backing,
        clock: &mut impl Clock,
        sink: &mut impl Sink,
    ) -> Result<(), Fault> {
        let prepared = self.prepare_flip(ctx, f, clock)?;
        self.materialize_for_flip(backing)?;
        if let Some(deadline) = prepared.deadline {
            clock.wait_until_ns(deadline)?;
        }
        let (stats, event) = prepared.complete(&self.device.mappings, backing);
        self.retire_flip(prepared, stats);
        sink.event(event);
        Ok(())
    }
}

/// A context stays suspended until this job retires. Its registration, label
/// binding and MAP authority therefore cannot change underneath this snapshot.
pub(crate) struct PreparedFlip {
    pub ctx: u32,
    pub flip: Flip,
    pub deadline: Option<u128>,
    tick: Option<u128>,
    labels: PortLabels,
    releases: Vec<u64>,
}
impl PreparedFlip {
    pub fn complete(
        &self,
        maps: &crate::Mappings,
        backing: &mut impl Backing,
    ) -> (LabelStats, Event) {
        let mut stats = LabelStats::default();
        for &va in &self.releases {
            // Unavailable label exports remain best effort, as on the sync path.
            if maps
                .write_release(backing, self.ctx, va, &0u64.to_le_bytes())
                .is_ok()
            {
                stats.released += 1;
            } else {
                stats.skipped += 1;
            }
        }
        opgpu_vulkan::trace::mark("flip_completion", "");
        (
            stats,
            Event::FlipDone {
                ctx: self.ctx,
                videoout: self.flip.videoout,
                buffer_index: self.flip.index,
                flip_arg: self.flip.argument,
            },
        )
    }
}
