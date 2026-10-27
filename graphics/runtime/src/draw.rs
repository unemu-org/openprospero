// SPDX-License-Identifier: BSD-2-Clause
//! Triangle lists/strips, MAP-backed fetch calls, VINTRP and guest-VA textures,
//! with one BGRA8 target. Unsupported state is refused before GPU work.
use crate::{mirror::Mirror, Backing, Fault, Mappings};
use opgpu_drawstate::{
    regs::{fields, reg},
    state::{self, DrawKind, DrawPacket, DrawState, Missing, PacketState, Stage},
};
use opgpu_gcn::{
    cfg::{Kind, Program, Terminator},
    decode::{Body, Format},
    operand::Operand,
};
#[path = "draw_cache.rs"]
mod cache;
#[cfg(test)]
#[path = "draw_host_tests.rs"]
mod host_tests;
pub use cache::{KeyHistogramStats, TranslationStats};
use opgpu_tiling::{RowSize, Tables};
use std::collections::{BTreeMap, BTreeSet};

/// Host-only phases, separate from the Vulkan staging/record/wait/readback clocks.
#[derive(Clone, Copy, Debug, Default)]
pub struct HostStats {
    pub tiling_us: u64,
    pub refresh_us: u64,
    pub log_us: u64,
    pub writeback_us: u64,
    pub target_written_bytes: u64,
    pub unchanged_publications: u64,
}
#[derive(Default)]
pub struct DrawEngine {
    /// Expensive draw/MAP inventories and detail logs. Counters stay enabled.
    pub verbose: bool,
    pub host: HostStats,
    gpu: Option<opgpu_vulkan::Vk>,
    translations: cache::Translations,
    native_textures: crate::native_textures::Cache,
    pub texture_mode: crate::native_textures::TextureMode,
    /// Differential diagnostic: zero the resolved table and use exact VA walks.
    pub page_walk_buffers: bool,
    pub buffer_stats: crate::buffer_ranges::BufferStats,
    batching: bool,
    serial: u64,
    last_textured: bool,
    pub(crate) fault_serial: Option<u64>,
    pending: Vec<Pending>,
    depth_resident: Option<ResidentDepth>,
    pub sync_points: u64,
    pub resource_drains: u64,
    pub executed: u64,
    pub textured_executed: u64,
    pub native_attempts: u64,
    pub refusals: BTreeMap<&'static str, u64>,
    pub shader_refusals: BTreeMap<&'static str, u64>,
    resident: Option<Resident>,
    uploaded: Option<(u32, u64)>,
    mirror: Option<Mirror>,
    pub mirror_stats: crate::mirror::MirrorStats,
    pub mirror_wide_reasons: BTreeMap<&'static str, u64>,
    pub target_loads: u64,
    pub target_readbacks: u64,
    pub mirror_uploaded_bytes: u64,
    pub feedback_retries: u64,
    inventory: BTreeMap<String, (bool, bool, u64)>,
    pub uncatalogued: u64,
    pub packets: BTreeMap<(u32, u8), u64>,
    pub executed_by_packet: BTreeMap<(u32, &'static str, u32, u32, u32), u64>,
    pub draws_by_packet: BTreeMap<(u32, &'static str, u32, u32, u32), u64>,
    reported: BTreeSet<String>,
    reported_maps: BTreeSet<String>,
}
// Canonical neighbouring bytes make rounded transfers safe for partial MAPs.
// Merge overlaps so a full upload plus table fixups is counted/copied only once.
fn upload_ranges(ranges: Vec<(usize, usize)>, size: usize) -> Vec<(usize, usize)> {
    let mut ranges: Vec<_> = ranges
        .into_iter()
        .filter(|&(_, len)| len != 0)
        .map(|(at, len)| (at / 4 * 4, (at + len).next_multiple_of(4).min(size)))
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (lo, hi) in ranges {
        if let Some(last) = merged.last_mut().filter(|(at, len)| lo <= *at + *len) {
            last.1 = hi.max(last.0 + last.1) - last.0;
        } else {
            merged.push((lo, hi - lo));
        }
    }
    merged
}

struct Pending {
    serial: u64,
    ctx: u32,
    regs: opgpu_pm4::ShadowRegs,
    packets: PacketState,
    packet: DrawPacket,
    key: (u32, &'static str, u32, u32, u32),
    textured: bool,
    refusals: BTreeMap<&'static str, u64>,
    depth_write: bool,
}
struct ResidentDepth {
    frame: DepthFrame,
    ctx: u32,
    read_base: u64,
    versions: Vec<Option<u64>>,
    revision: Option<u64>,
    aliases: Vec<(u64, u64)>,
    dirty: bool,
}
struct Resident {
    colour: bool,
    ctx: u32,
    surface: opgpu_surface::resolve::Resolved,
    comp_swap: u32,
    baseline: Vec<u8>,
    baseline_pixels: Vec<u8>,
    aliases: Vec<(u64, u64)>,
    colour_alias_count: usize,
    dirty: bool,
    versions: Vec<Option<u64>>,
    revision: Option<u64>,
}
impl DrawEngine {
    pub fn begin_submit(&mut self) {
        self.batching = true;
        self.fault_serial = None;
        if let Some(gpu) = &self.gpu {
            gpu.begin_submit();
        }
    }
    pub fn end_submit(&mut self) {
        self.batching = false;
        if let Some(gpu) = &self.gpu {
            gpu.set_deferred(false);
        }
    }
    pub(crate) fn needs_host_read(&self, va: u64, len: u64) -> bool {
        self.resident.as_ref().is_some_and(|r| {
            r.dirty
                && r.aliases
                    .iter()
                    .any(|&(lo, hi)| va < hi && va.saturating_add(len) > lo)
        })
    }
    pub(crate) fn has_pending_serial(&self, serial: u64) -> bool {
        self.pending.iter().any(|p| p.serial == serial)
    }
    pub(crate) fn next_serial(&self) -> u64 {
        self.serial + 1
    }
    pub fn host_stats(&self) -> HostStats {
        let mut stats = self.host;
        stats.tiling_us += self.native_textures.stats.tiling_us;
        stats.refresh_us += self.native_textures.stats.refresh_us;
        stats
    }
    pub fn phase_stats(&self) -> opgpu_vulkan::PhaseStats {
        self.gpu
            .as_ref()
            .map(|g| g.phase_stats())
            .unwrap_or_default()
    }

    pub fn pipeline_key_histogram(&self) -> opgpu_vulkan::PipelineKeyStats {
        self.gpu
            .as_ref()
            .map(|g| g.pipeline_key_histogram())
            .unwrap_or_default()
    }
    pub fn pipeline_stats(&self) -> opgpu_vulkan::PipelineStats {
        self.gpu
            .as_ref()
            .map(|gpu| gpu.pipeline_stats())
            .unwrap_or_default()
    }
    pub fn translation_key_histogram(&self) -> KeyHistogramStats {
        self.translations.histogram.stats()
    }
    pub fn pipeline_compilations(&self) -> Vec<opgpu_vulkan::PipelineCompilation> {
        self.gpu
            .as_ref()
            .map(|g| g.pipeline_compilations())
            .unwrap_or_default()
    }
    pub fn native_texture_stats(&self) -> &crate::native_textures::NativeTextureStats {
        &self.native_textures.stats
    }
    pub fn texture_stats(&self) -> opgpu_vulkan::TextureStats {
        self.gpu
            .as_ref()
            .map(|g| g.texture_stats())
            .unwrap_or_default()
    }
    pub fn translation_stats(&self) -> TranslationStats {
        self.translations.stats
    }
    pub fn save_pipeline_cache(&self) -> Result<(), String> {
        self.gpu
            .as_ref()
            .map_or(Ok(()), |gpu| gpu.save_pipeline_cache())
    }

    /// Publish all completed colour writes before a guest-visible dependency.
    /// Guest CPU writes synchronized through EOP see this publication. For
    /// unsynchronized writes, preserve changed bytes observed since target LOAD;
    /// equal-value racing writes cannot be detected without guest DIRTY events.
    pub fn flush(&mut self, maps: &Mappings, backing: &mut impl Backing) -> Result<(), Fault> {
        let Some(mut target) = self.resident.take() else {
            self.depth_resident = None;
            return Ok(());
        };
        if !target.dirty {
            self.depth_resident = None;
            return Ok(());
        }
        self.sync_points += 1;
        let level = &target.surface.levels[0];
        let mut pixels = vec![0; level.pitch as usize * level.height as usize * 4];
        let pending = std::mem::take(&mut self.pending);
        let mut depth_pixels = None;
        let bad = if pending.is_empty() {
            self.gpu
                .as_ref()
                .unwrap()
                .read_target(&mut pixels)
                .map_err(|e| Fault::packet(0, e))?;
            None
        } else {
            let result = self
                .gpu
                .as_ref()
                .unwrap()
                .finish_batch(&mut pixels)
                .map_err(|e| Fault::packet(0, e))?;
            assert_eq!(result.flags.len(), pending.len());
            depth_pixels = result.depth;
            if result
                .first_bad
                .is_some_and(|bad| result.flags[bad] & crate::shader::RESIDENT_FEEDBACK != 0)
            {
                // The rejected draw is retried below, after publishing its
                // completed predecessors. Count the actual GPU dependency even
                // though the synchronous retry now reads freshly published RAM.
                self.feedback_retries += 1;
            }
            result.first_bad
        };
        let mut depth = self.depth_resident.take();
        if pending[..bad.unwrap_or(pending.len())]
            .iter()
            .any(|p| p.depth_write)
        {
            if let (Some(depth), Some(pixels)) = (depth.as_mut(), depth_pixels.as_ref()) {
                depth
                    .frame
                    .store(maps, backing, depth.ctx, pixels, &mut self.host)
                    .map_err(|e| match e {
                        DrawError::Fault(e) => e,
                        DrawError::Skip(e) => Fault::packet(0, e),
                    })?;
            }
        }
        if bad == Some(0) {
            target.dirty = false;
        }
        if target.dirty {
            self.publish_target(maps, backing, target, pixels)?;
        }
        if let Some(bad) = bad {
            // Discard every speculative counter after the last good draw. The
            // Vulkan recovery already restored that exact prefix, including its
            // original LOAD, shader inputs and upload bytes. Replay only the
            // exceptional suffix synchronously, using the existing refusal,
            // fault and resident-feedback retry paths.
            let original_refusals = self.refusals.clone();
            self.refusals = pending[bad].refusals.clone();
            for p in &pending[bad..] {
                self.executed -= 1;
                self.textured_executed -= u64::from(p.textured);
                if let Some(n) = self.executed_by_packet.get_mut(&p.key) {
                    *n -= 1;
                }
                if let Some(n) = self.draws_by_packet.get_mut(&p.key) {
                    *n -= 1;
                }
            }
            let batching = self.batching;
            self.batching = false;
            self.gpu.as_ref().unwrap().set_deferred(false);
            let result = (|| {
                let mut previous = &pending[bad].refusals;
                for p in &pending[bad..] {
                    for (&reason, &count) in &p.refusals {
                        *self.refusals.entry(reason).or_default() +=
                            count - previous.get(reason).copied().unwrap_or(0);
                    }
                    previous = &p.refusals;
                    if let Err(e) =
                        self.execute(maps, backing, p.ctx, &p.regs, &p.packets, p.packet)
                    {
                        self.fault_serial = Some(p.serial);
                        return Err(e);
                    }
                }
                for (&reason, &count) in &original_refusals {
                    *self.refusals.entry(reason).or_default() +=
                        count - previous.get(reason).copied().unwrap_or(0);
                }
                self.flush(maps, backing)
            })();
            self.batching = batching;
            return result;
        }
        Ok(())
    }
    fn publish_target(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        target: Resident,
        mut pixels: Vec<u8>,
    ) -> Result<(), Fault> {
        if !target.colour {
            return Ok(());
        }
        self.target_readbacks += 1;
        // Do not defer publication past a label/interrupt. Prove the GPU made
        // no change instead: guest CPU changes are then already authoritative
        // and must not be overwritten, even if they equal a previous baseline.
        let started = std::time::Instant::now();
        let unchanged = pixels == target.baseline_pixels;
        self.host.writeback_us += started.elapsed().as_micros() as u64;
        // Preserve the old read-before-write validation even when no data copy
        // is necessary. Skipping bytes must not skip MAP/backing permissions.
        for (id, off, len) in
            maps.read_segments(target.ctx, target.surface.base, target.baseline.len())?
        {
            backing.check(id, off, len, false).map_err(|e| {
                Fault::address(target.surface.base, target.baseline.len() as u64, e)
            })?;
        }
        maps.check_write(
            backing,
            target.ctx,
            target.surface.base,
            target.baseline.len(),
        )?;
        if unchanged {
            self.host.unchanged_publications += 1;
            backing.publish().map_err(|e| Fault::packet(0, e))?;
            return Ok(());
        }
        let level = &target.surface.levels[0];
        let mut current = vec![0; target.baseline.len()];
        let started = std::time::Instant::now();
        maps.read(backing, target.ctx, target.surface.base, &mut current)?;
        self.host.refresh_us += started.elapsed().as_micros() as u64;
        let started = std::time::Instant::now();
        convert_component_order(&mut pixels, target.comp_swap);
        let mut tiled = target.baseline.clone();
        level
            .layout
            .tile(&pixels, level.pitch, level.height, 1, &mut tiled)
            .map_err(|e| Fault::packet(0, format!("resident target tile: {e:?}")))?;
        self.host.tiling_us += started.elapsed().as_micros() as u64;
        let started = std::time::Instant::now();
        for ((byte, &now), old) in tiled.iter_mut().zip(&current).zip(&target.baseline) {
            if now != *old {
                *byte = now;
            }
        }
        // Full destination permissions were checked above. Coalesce changed
        // cache lines; unchanged target bytes need no guest store/invalidation.
        let mut start = None;
        for at in (0..tiled.len()).step_by(256) {
            let end = (at + 256).min(tiled.len());
            if tiled[at..end] != current[at..end] {
                start.get_or_insert(at);
            } else if let Some(lo) = start.take() {
                maps.write(
                    backing,
                    target.ctx,
                    target.surface.base + lo as u64,
                    &tiled[lo..at],
                )?;
                self.host.target_written_bytes += (at - lo) as u64;
            }
        }
        if let Some(lo) = start {
            maps.write(
                backing,
                target.ctx,
                target.surface.base + lo as u64,
                &tiled[lo..],
            )?;
            self.host.target_written_bytes += (tiled.len() - lo) as u64;
        }
        backing.publish().map_err(|e| Fault::packet(0, e))?;
        self.host.writeback_us += started.elapsed().as_micros() as u64;
        Ok(())
    }
    pub fn discard_pending(&mut self) {
        self.resident = None;
        self.pending.clear();
        self.depth_resident = None;
        if let Some(gpu) = &self.gpu {
            gpu.discard_batch();
        }
    }
    /// Check effective fixed-function state without creating a Vulkan device.
    /// This does not compile shaders or admit unsupported draw packet classes.
    pub fn state_refusal(
        regs: &opgpu_pm4::ShadowRegs,
        packets: &PacketState,
        packet: DrawPacket,
    ) -> Option<&'static str> {
        let d = state::derive(regs, packets, packet);
        match validate_state(regs, &d) {
            Ok(()) => None,
            Err(DrawError::Skip(reason)) => Some(reason),
            Err(DrawError::Fault(_)) => {
                unreachable!("fixed-function gate performs no memory or GPU operations")
            }
        }
    }
    /// Instruction/EXEC gate shared by private CPU audits and device execution.
    pub fn program_refusal(program: &Program) -> Option<&'static str> {
        match validate_program(program) {
            Ok(()) => None,
            Err(DrawError::Skip(why)) => Some(why),
            Err(DrawError::Fault(_)) => unreachable!("program gate performs no memory operations"),
        }
    }

    pub fn execute(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        packets: &PacketState,
        packet: DrawPacket,
    ) -> Result<&'static str, Fault> {
        self.serial += 1;
        let serial = self.serial;
        let d = state::derive(regs, packets, packet);
        let kind = match d.draw.kind {
            DrawKind::Auto => "auto",
            DrawKind::Index2 { .. } => "index2",
            DrawKind::IndexOffset2 { .. } => "offset2",
            DrawKind::Indirect { .. } => "indirect",
        };
        let key = (ctx, kind, d.primitive_type, d.draw.count, d.draw.instances);
        if self.draws_by_packet.len() < 256 || self.draws_by_packet.contains_key(&key) {
            *self.draws_by_packet.entry(key).or_default() += 1;
        }
        let mut outcome = self.run(maps, backing, ctx, regs, &d);
        if matches!(outcome, Err(DrawError::Skip("retry_resident_feedback"))) {
            self.feedback_retries += 1;
            self.flush(maps, backing)?;
            outcome = self.run(maps, backing, ctx, regs, &d);
        }
        if outcome.is_err() {
            if let Some(gpu) = &self.gpu {
                if gpu.discard_unfinished_draw() {
                    if self.pending.is_empty() {
                        self.resident = None;
                        self.depth_resident = None;
                    }
                }
            }
        }
        match outcome {
            Ok(()) => {
                if self.gpu.as_ref().is_some_and(|gpu| gpu.deferred()) {
                    self.pending.push(Pending {
                        serial,
                        ctx,
                        regs: regs.clone(),
                        packets: *packets,
                        packet,
                        key,
                        textured: self.last_textured,
                        refusals: self.refusals.clone(),
                        depth_write: d.depth.depth_test() && d.depth.depth_write(),
                    });
                }
                self.executed += 1;
                if self.executed_by_packet.len() < 256 || self.executed_by_packet.contains_key(&key)
                {
                    *self.executed_by_packet.entry(key).or_default() += 1;
                }
                Ok("draw_executed")
            }
            Err(DrawError::Skip(reason)) => {
                let count = self.refusals.entry(reason).or_default();
                *count += 1;
                if self.verbose && self.reported.len() < 256 {
                    let log_started = std::time::Instant::now();
                    let class = refusal_class(ctx, reason, regs, &d, maps);
                    if !self.reported.contains(&class) {
                        self.report_class(class, refusal_detail(ctx, reason, regs, &d, maps));
                    }
                    self.host.log_us += log_started.elapsed().as_micros() as u64;
                }
                Ok(reason)
            }
            Err(DrawError::Fault(e)) => Err(e),
        }
    }
    fn report_map(&mut self, detail: String) {
        if self.reported_maps.len() < 128 && self.reported_maps.insert(detail.clone()) {
            eprintln!("opgpu: {detail}");
            if self.reported_maps.len() == 128 {
                eprintln!("opgpu: subpage MAP detail catalogue full (128)");
            }
        }
    }
    fn report_class(&mut self, class: String, detail: String) {
        // Separate from counts: changed offending values form a new diagnostic
        // class, even when earlier draws exhausted a reason's old eight-log limit.
        if self.reported.len() < 256 && self.reported.insert(class) {
            eprintln!("opgpu: {detail}");
            if self.reported.len() == 256 {
                eprintln!("opgpu: refusal/MAP detail catalogue full (256); counters continue");
            }
        }
    }
    fn inventory(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
    ) -> (bool, bool) {
        let kind = match d.draw.kind {
            DrawKind::Auto => "auto",
            DrawKind::Index2 { .. } => "index2",
            DrawKind::IndexOffset2 { .. } => "offset2",
            DrawKind::Indirect { .. } => "indirect",
        };
        let key = format!(
            "ctx={ctx} kind={kind} prim={} shaders={:?} targets={:?} depth={} io={}/{}/{}",
            d.primitive_type,
            d.shaders
                .iter()
                .map(|s| (s.stage, s.addr, s.rsrc1, s.rsrc2))
                .collect::<Vec<_>>(),
            d.targets
                .iter()
                .map(|t| (t.info, t.attrib, t.blend, t.write_mask))
                .collect::<Vec<_>>(),
            d.depth.depth_control,
            d.io.col_format,
            d.io.z_format,
            d.io.ps_in_control
        );
        if let Some((images, lds, count)) = self.inventory.get_mut(&key) {
            *count += 1;
            return (*images, *lds);
        }
        if self.inventory.len() >= 64 {
            self.uncatalogued += 1;
            return (false, false);
        }
        eprintln!("opgpu draw inventory {key} count={} instances={} viewport={:?} targets={:?} missing={:?}",d.draw.count,d.draw.instances,d.viewport,d.targets,d.missing.iter().map(|m|m.name()).collect::<Vec<_>>());
        eprintln!(
            "opgpu draw inventory state depth={:?} blend={:?} io={:?}",
            d.depth, d.blend, d.io
        );
        let mut images = false;
        let mut lds = false;
        for shader in &d.shaders {
            match read_program(maps, backing, ctx, shader.addr) {
                Ok(p) => {
                    let mut programs = vec![("main", p)];
                    let calls: Vec<_> = programs[0]
                        .1
                        .blocks
                        .iter()
                        .filter_map(|b| match b.term {
                            Terminator::Call { target, .. } => shader.user_pointer(target as usize),
                            _ => None,
                        })
                        .collect();
                    for va in calls {
                        match read_program_kind(maps, backing, ctx, va, Kind::Subroutine) {
                            Ok(p) => programs.push(("fetch", p)),
                            Err(e) => eprintln!("opgpu draw inventory fetch unavailable {e}"),
                        }
                    }
                    for (kind, p) in programs {
                        let mut names = BTreeMap::new();
                        for (_, i) in &p.insts {
                            *names.entry(i.name()).or_insert(0u32) += 1;
                            images |= i.format == Format::Mimg;
                            lds |= i.format == Format::Ds
                                || matches!(i.body, Body::Buffer { lds: true, .. });
                        }
                        let images_slots: BTreeSet<_> = p
                            .insts
                            .iter()
                            .filter_map(|(_, i)| match i.body {
                                Body::Mimg { srsrc, ssamp, .. } => Some((srsrc, ssamp)),
                                _ => None,
                            })
                            .collect();
                        if !images_slots.is_empty() {
                            eprintln!("opgpu draw inventory T#/S# SGPR starts={images_slots:?}");
                        }
                        let exports: Vec<_> = p
                            .insts
                            .iter()
                            .filter_map(|(_, i)| {
                                if let Body::Exp {
                                    target, en, compr, ..
                                } = i.body
                                {
                                    Some((target, en, compr))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        eprintln!("opgpu draw inventory stage={:?} kind={kind} code_va={:#x} dwords={} ops={names:?} exports={exports:?} launch={:?}",shader.stage,shader.addr,p.extent(),d.launch(shader.stage));
                    }
                }
                Err(e) => eprintln!(
                    "opgpu draw inventory stage={:?} unavailable {e}",
                    shader.stage
                ),
            }
        }
        self.inventory.insert(key, (images, lds, 1));
        (images, lds)
    }
    pub fn inventory_counts(&self) -> impl Iterator<Item = (&str, u64)> {
        self.inventory.iter().map(|(s, (_, _, n))| (s.as_str(), *n))
    }
    fn run(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        d: &DrawState,
    ) -> Result<(), DrawError> {
        let started = std::time::Instant::now();
        if self.pending.len() >= 1024
            || self
                .gpu
                .as_ref()
                .is_some_and(|g| g.recorded_bytes() > 512 * 1024 * 1024)
        {
            self.resource_drains += 1;
            self.flush(maps, backing)?;
        }
        if d.draw.count == 0 || d.draw.instances == 0 {
            return skip("skipped_empty_draw");
        }
        if d.stages_en.0 != 0 {
            return skip("skipped_graphics_stage");
        }
        let draw_class = (matches!(d.draw.kind, DrawKind::Auto) && d.draw.initiator == 2
            || matches!(
                d.draw.kind,
                DrawKind::IndexOffset2 { .. } | DrawKind::Index2 { .. }
            ) && d.draw.initiator == 0)
            && d.draw.count <= 65536
            && d.draw.instances == 1
            && matches!(d.primitive_type, 4 | 6)
            && !d.draw.predicate;
        if !draw_class {
            return skip("skipped_draw_class");
        }
        validate_state(regs, d)?;
        // Host-side shader/IB/index fetches must also observe resident writes.
        // Conservatively cover the bounded program extent and user pointers;
        // dynamically addressed buffer feedback is handled by the shader hook.
        if self.resident.as_ref().is_some_and(|r| {
            r.dirty && {
                let overlaps = |va: u64, size: u64| {
                    r.aliases
                        .iter()
                        .any(|&(lo, hi)| va < hi && va.saturating_add(size) > lo)
                };
                d.shaders.iter().any(|s| {
                    overlaps(s.addr, 16384)
                        || s.user_data.windows(2).any(|pair| {
                            pair[1] < 256
                                && overlaps(u64::from(pair[0]) | (u64::from(pair[1]) << 32), 16384)
                        })
                }) || d.draw.first_index_addr().is_some_and(|va| {
                    overlaps(
                        va,
                        u64::from(d.draw.count) * u64::from(d.draw.index_bytes()),
                    )
                })
            }
        }) {
            self.flush(maps, backing)?;
        }
        if self.verbose {
            let log_started = std::time::Instant::now();
            self.inventory(maps, backing, ctx, d);
            self.host.log_us += log_started.elapsed().as_micros() as u64;
        }
        let mut programs = Vec::new();
        for shader in &d.shaders {
            let p = read_program(maps, backing, ctx, shader.addr).map_err(|e| match e {
                Fault::BadPacket { .. } => {
                    self.report_class(
                        format!(
                            "cfg ctx={ctx} stage={:?} va={:#x} {e}",
                            shader.stage, shader.addr
                        ),
                        format!(
                            "shader CFG refusal ctx={ctx} stage={:?} va={:#x} error={e}",
                            shader.stage, shader.addr
                        ),
                    );
                    DrawError::Skip("skipped_shader_cfg")
                }
                _ => DrawError::Fault(e),
            })?;
            if p.insts.iter().any(|(_, i)| {
                i.format == Format::Ds || matches!(i.body, Body::Buffer { lds: true, .. })
            }) {
                return skip("skipped_lds_8f");
            }
            programs.push(p);
        }
        let mut subroutines = Vec::new();
        for (shader, p) in d.shaders.iter().zip(&programs) {
            let mut subs = BTreeMap::new();
            for block in &p.blocks {
                if let Terminator::Call { target, .. } = block.term {
                    let va = shader
                        .user_pointer(target as usize)
                        .ok_or(DrawError::Skip("skipped_fetch_target_not_user_pointer"))?;
                    let sub = read_program_kind(maps, backing, ctx, va, Kind::Subroutine).map_err(
                        |e| match e {
                            Fault::BadPacket { .. } => DrawError::Skip("skipped_fetch_shader_cfg"),
                            _ => DrawError::Fault(e),
                        },
                    )?;
                    subs.insert(va, sub);
                }
            }
            for (code_va, q) in
                std::iter::once((shader.addr, p)).chain(subs.iter().map(|(&va, p)| (va, p)))
            {
                if let Err(error) = validate_program(q) {
                    if let DrawError::Skip(reason) = &error {
                        if let Some((offset, instruction)) = q
                            .insts
                            .iter()
                            .find(|(_, i)| buffer_exec_refusal(i) == Some(*reason))
                        {
                            self.report_class(
                                format!("exec ctx={ctx} {:?} {code_va:#x} {offset} {reason}", shader.stage),
                                format!("shader EXEC refusal ctx={ctx} stage={:?} code_va={code_va:#x} offset_dw={offset} opcode={} reason={reason}; buffer-only graphics requires lane-invariant EXEC",shader.stage,instruction.name()),
                            );
                        }
                    }
                    return Err(error);
                }
            }
            subroutines.push(subs);
        }
        for (shader, p) in d.shaders.iter().zip(&programs) {
            if shader.stage == Stage::Vs && d.io.ps_inputs() != 0 {
                if p.blocks
                    .iter()
                    .any(|b| matches!(b.term, Terminator::Branch { .. }))
                {
                    return skip("skipped_conditional_parameter_exports");
                }
                for param in 0..d.io.vs_exports() {
                    if p.insts.iter().filter(|(_, i)| matches!(i.body, Body::Exp { target: opgpu_gcn::decode::ExportTarget::Param(n), en: 15, compr: false, .. } if u32::from(n) == param)).count() != 1 {
                        return skip("skipped_parameter_export_sequence");
                    }
                }
            }
            let target = if shader.stage == Stage::Vs {
                opgpu_gcn::decode::ExportTarget::Pos(0)
            } else {
                opgpu_gcn::decode::ExportTarget::Mrt(0)
            };
            if p.insts
                .iter()
                .filter(|(_, i)| matches!(i.body,Body::Exp{target:t,..} if t==target))
                .count()
                != 1
            {
                return skip("skipped_graphics_export_sequence");
            }
        }
        if d.targets.is_empty() && !d.depth.depth_test() {
            // Absence of attachments does not prove supported shaders or valid
            // memory accesses. Until full no-effect execution is implemented,
            // keep this an explicit refusal, including for otherwise valid code.
            return skip("skipped_no_output_contract");
        }
        let t = d.targets.first();
        let depth_surface = resolve_depth(d)?;
        let surface = if let Some(t) = t {
            opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), t)
                .map_err(|_| DrawError::Skip("skipped_target_layout"))?
        } else {
            // Depth-only prepasses still rasterize and update DB. Their Vulkan
            // colour attachment is private scratch with every colour write masked.
            depth_surface.as_ref().unwrap().clone()
        };
        if surface.metadata != Default::default() || surface.bytes > 128 * 1024 * 1024 {
            return skip("skipped_target_metadata_or_extent");
        }
        if let (Some(depth), Some(resident)) = (&depth_surface, &self.resident) {
            let read_base = u64::from(d.depth.target.unwrap().z_read_base) << 8;
            let aliases = maps.read_aliases(ctx, read_base, depth.bytes as usize)?;
            if resident.dirty
                && aliases.iter().any(|&(a, b)| {
                    resident.aliases[..resident.colour_alias_count]
                        .iter()
                        .any(|&(lo, hi)| a < hi && lo < b)
                })
            {
                self.flush(maps, backing)?;
            }
        }
        // Compile first; unsupported instructions never allocate a device or change pixels.
        let mut shaders = Vec::new();
        let mut runtime_parameters = Vec::new();
        let mut has_images = false;
        let mut native_bindings = [Vec::new(), Vec::new()];
        for (shader, p) in d.shaders.iter().zip(&programs) {
            let launch = d.launch(shader.stage).map_err(|e| {
                self.report_class(
                    format!(
                        "launch ctx={ctx} stage={:?} va={:#x} {e:?}",
                        shader.stage, shader.addr
                    ),
                    format!(
                        "shader launch refusal ctx={ctx} stage={:?} va={:#x} error={e:?}",
                        shader.stage, shader.addr
                    ),
                );
                DrawError::Skip("skipped_shader_launch")
            })?;
            let image_bindings = if p.insts.iter().any(|(_, i)| i.format == Format::Mimg) {
                has_images = true;
                if shader.stage != Stage::Ps {
                    return skip("skipped_images_vertex_stage");
                }
                let aliases = self
                    .resident
                    .as_ref()
                    .filter(|r| r.dirty)
                    .map(|r| r.aliases.as_slice())
                    .unwrap_or_default();
                crate::textures::discover(maps, backing, ctx, shader, p, aliases).map_err(|e| {
                    match e {
                        crate::textures::Error::Memory(e) => DrawError::Fault(e),
                        crate::textures::Error::Resident => {
                            DrawError::Skip("retry_resident_feedback")
                        }
                        crate::textures::Error::Unresolved(why) => DrawError::Skip(why),
                        crate::textures::Error::Admission(e) => {
                            self.report_class(
                                format!(
                                    "image ctx={ctx} stage={:?} va={:#x} {e}",
                                    shader.stage, shader.addr
                                ),
                                format!(
                                    "image admission ctx={ctx} stage={:?} va={:#x} reason={e}",
                                    shader.stage, shader.addr
                                ),
                            );
                            DrawError::Skip(e.reason())
                        }
                    }
                })?
            } else {
                Default::default()
            };
            let (native_routes, textures) = if self.texture_mode
                == crate::native_textures::TextureMode::Hybrid
                && !image_bindings.is_empty()
            {
                let gpu = self.gpu.as_ref();
                self.native_textures
                    .plan(&image_bindings, p, maps, backing, ctx, |f, l, w, h| {
                        gpu.is_none_or(|g| g.supports_texture(f, l, w, h))
                    })
            } else {
                (Default::default(), Vec::new())
            };
            native_bindings[shaders.len()] = textures;
            let mut abi =
                crate::shader::GraphicsAbi::new(shader.clone(), launch, d.io.col_format, true)
                    .with_io(d.io)
                    .with_dx_clip(d.viewport.clip_cntl & (1 << 19) != 0)
                    .with_depth_before_shader(
                        fields::db_shader_control::DEPTH_BEFORE_SHADER.get(d.depth.shader_control)
                            != 0,
                    )
                    .with_images(image_bindings)
                    .with_native_images(native_routes);
            let words = self
                .translations
                .compile(p, &subroutines[shaders.len()], &mut abi)
                .map_err(|e| {
                    let n = self.shader_refusals.entry(e.reason()).or_default();
                    *n += 1;
                    self.report_class(
                        format!(
                            "compiler ctx={ctx} stage={:?} va={:#x} {e}",
                            shader.stage, shader.addr
                        ),
                        format!(
                            "shader compile refusal ctx={ctx} stage={:?} va={:#x} error={e}",
                            shader.stage, shader.addr
                        ),
                    );
                    DrawError::Skip("skipped_shader_compile")
                })?;
            runtime_parameters.push(abi.runtime_words());
            shaders.push(words);
        }
        let defer = self.batching;
        if self.verbose && self.reported_maps.len() < 128 {
            let log_started = std::time::Instant::now();
            for m in maps.entries(ctx)? {
                if m.va % 16384 != 0 || m.size % 16384 != 0 {
                    self.report_map(format!("shader mirror subpage ctx={ctx}{}", map_detail(m)));
                }
            }
            self.host.log_us += log_started.elapsed().as_micros() as u64;
        }
        if self.resident.as_ref().is_some_and(|old| {
            old.ctx != ctx
                || old.surface != surface
                || old.comp_swap != t.map_or(1, |t| t.comp_swap())
        }) {
            self.flush(maps, backing)?;
        }
        if let Some(old) = &self.resident {
            if old.colour && (backing.revision().is_none() || backing.revision() != old.revision) {
                let versions =
                    target_versions(maps, backing, ctx, surface.base, old.baseline.len())?;
                if versions.iter().any(Option::is_none) || versions != old.versions {
                    let mut current = vec![0; old.baseline.len()];
                    let refresh_started = std::time::Instant::now();
                    maps.read(backing, ctx, surface.base, &mut current)?;
                    let changed = current != old.baseline;
                    self.host.refresh_us += refresh_started.elapsed().as_micros() as u64;
                    if changed {
                        self.flush(maps, backing)?;
                    }
                }
            }
        }
        if defer {
            if let Some(depth) = &depth_surface {
                let read_base = u64::from(d.depth.target.unwrap().z_read_base) << 8;
                let level = &surface.levels[0];
                if let Some(old) = &self.depth_resident {
                    let changed_layout = old.ctx != ctx
                        || old.read_base != read_base
                        || old.frame.surface != *depth
                        || old.frame.width != level.pitch
                        || old.frame.height != level.height;
                    let versions = if changed_layout {
                        Vec::new()
                    } else {
                        target_versions(maps, backing, ctx, read_base, depth.bytes as usize)?
                    };
                    let mut changed = changed_layout;
                    if !changed_layout
                        && (backing.revision().is_none() || backing.revision() != old.revision)
                        && (versions.iter().any(Option::is_none) || versions != old.versions)
                    {
                        let mut current = vec![0; old.frame.tiled.len()];
                        let refresh_started = std::time::Instant::now();
                        maps.read(backing, ctx, read_base, &mut current)?;
                        changed = current != old.frame.tiled;
                        self.host.refresh_us += refresh_started.elapsed().as_micros() as u64;
                    }
                    if changed {
                        self.flush(maps, backing)?;
                    }
                }
                if d.depth.depth_write() {
                    maps.check_write(backing, ctx, depth.base, depth.bytes as usize)?;
                }
                if self.depth_resident.is_none() {
                    let frame = DepthFrame::load(
                        maps,
                        backing,
                        ctx,
                        d,
                        depth.clone(),
                        level.pitch,
                        level.height,
                        &mut self.host,
                    )?;
                    let versions =
                        target_versions(maps, backing, ctx, read_base, depth.bytes as usize)?;
                    let aliases = maps.read_aliases(ctx, depth.base, depth.bytes as usize)?;
                    self.depth_resident = Some(ResidentDepth {
                        frame,
                        ctx,
                        read_base,
                        versions,
                        revision: backing.revision(),
                        aliases,
                        dirty: false,
                    });
                }
            }
        }
        let translated = std::time::Instant::now();
        let vertices = triangle_vertices(maps, backing, ctx, d)?;
        let aliases = self
            .resident
            .as_ref()
            .filter(|r| r.dirty)
            .map(|r| r.aliases.clone())
            .unwrap_or_default();
        let buffer_started = std::time::Instant::now();
        let (reads, discoveries) =
            read_set(maps, backing, ctx, d, &programs, &subroutines, &aliases)?;
        self.buffer_stats.host_us += buffer_started.elapsed().as_micros() as u64;
        if reads.wide_reasons.is_empty() {
            self.mirror_stats.bounded_draws += 1;
        } else {
            self.mirror_stats.wide_draws += 1;
            for &why in &reads.wide_reasons {
                *self.mirror_wide_reasons.entry(why).or_default() += 1;
            }
        }
        let refresh_started = std::time::Instant::now();
        let mut changed;
        let mut mirror = if let Some(mut mirror) = self.mirror.take() {
            changed = mirror.refresh_ranges(
                maps,
                backing,
                ctx,
                reads.bounded(),
                &mut self.mirror_stats,
            )?;
            mirror
        } else {
            let mut mirror = Mirror::layout(maps, ctx)?;
            mirror.refresh_ranges(maps, backing, ctx, reads.bounded(), &mut self.mirror_stats)?;
            self.mirror_stats.rebuilds += 1;
            changed = vec![(0, mirror.bytes.len())];
            mirror
        };
        self.host.refresh_us += refresh_started.elapsed().as_micros() as u64;
        if mirror.bytes.len() + vertices.len() * 4 > crate::mirror::MIRROR_BUDGET {
            return skip("skipped_shader_mirror_budget");
        }
        let fault_offset = mirror.bytes.len() - 16384;
        let indices_offset = mirror.bytes.len();
        let parameters_offset = (indices_offset + vertices.len() * 4).next_multiple_of(8);
        let parameters_bytes: usize = runtime_parameters.iter().map(|v| v.len() * 4).sum();
        let feedback_offset = (parameters_offset + parameters_bytes).next_multiple_of(8);

        let buffer_started = std::time::Instant::now();
        for (index, bases) in discoveries.iter().enumerate() {
            let mut table = mirror.buffer_table(bases, &aliases);
            if self.page_walk_buffers {
                table.fill(0);
            }
            let known = bases.iter().filter(|b| b.is_some()).count() as u64;
            let resolved = table
                .chunks_exact(6)
                .filter(|w| w[2] != 0 || w[3] != 0)
                .count() as u64;
            self.buffer_stats.catalogued += known;
            self.buffer_stats.resolved += resolved;
            self.buffer_stats.unresolved += known - resolved;
            let at = runtime_parameters[index].len() - crate::buffer_ranges::TABLE_WORDS;
            runtime_parameters[index][at..].copy_from_slice(&table);
        }
        self.buffer_stats.host_us += buffer_started.elapsed().as_micros() as u64;
        let mut feedback = crate::feedback::Table::new(&aliases);
        let heap_extent = feedback_offset + feedback.bytes.len();
        if mirror.bytes.len() > crate::mirror::MIRROR_BUDGET {
            return skip("skipped_shader_mirror_budget");
        }
        let mirrored = std::time::Instant::now();
        // A target change has already drained and published the old resident.
        // Allocate/LOAD its replacement before staging this draw's heap writes;
        // those writes must never be mistaken for users of the retired image.
        let cold_device = self.gpu.is_none();
        if self.gpu.is_none() {
            self.gpu = Some(opgpu_vulkan::Vk::new().map_err(gpu_fault)?);
        }
        let gpu = self.gpu.as_ref().unwrap();
        if native_bindings.iter().flatten().any(|b| {
            !gpu.supports_texture(b.data.format, b.sampler.linear, b.data.width, b.data.height)
        }) {
            *self
                .native_textures
                .stats
                .fallbacks
                .entry("native_device_format")
                .or_default() += 1;
            let mode = std::mem::replace(
                &mut self.texture_mode,
                crate::native_textures::TextureMode::Software,
            );
            let result = self.run(maps, backing, ctx, regs, d);
            self.texture_mode = mode;
            return result;
        }
        gpu.set_deferred(defer);
        if has_images && !gpu.fragment_quads {
            return skip("skipped_images_fragment_quads_unavailable");
        }
        let level = &surface.levels[0];
        let width = level.pitch;
        let height = level.height;
        if let Some(t) = t {
            if self.resident.is_none() {
                let mut tiled = vec![0; surface.bytes as usize];
                let refresh_started = std::time::Instant::now();
                maps.read(backing, ctx, surface.base, &mut tiled)?;
                self.host.refresh_us += refresh_started.elapsed().as_micros() as u64;
                maps.check_write(backing, ctx, surface.base, tiled.len())?;
                let mut pixels = vec![0; width as usize * height as usize * 4];
                let tiling_started = std::time::Instant::now();
                level
                    .layout
                    .detile(&tiled, width, height, 1, &mut pixels)
                    .map_err(|_| DrawError::Skip("skipped_target_detile"))?;
                convert_component_order(&mut pixels, t.comp_swap());
                self.host.tiling_us += tiling_started.elapsed().as_micros() as u64;
                gpu.load_target(width, height, &pixels).map_err(gpu_fault)?;
                let versions = target_versions(maps, backing, ctx, surface.base, tiled.len())?;
                let aliases = maps.read_aliases(ctx, surface.base, tiled.len())?;
                let colour_alias_count = aliases.len();
                self.resident = Some(Resident {
                    colour: true,
                    ctx,
                    surface: surface.clone(),
                    comp_swap: t.comp_swap(),
                    aliases,
                    colour_alias_count,
                    baseline: tiled,
                    baseline_pixels: pixels,
                    dirty: false,
                    versions,
                    revision: backing.revision(),
                });
                self.target_loads += 1;
            }
        } else if self.resident.is_none() {
            gpu.load_target(
                width,
                height,
                &vec![0; width as usize * height as usize * 4],
            )
            .map_err(gpu_fault)?;
            self.resident = Some(Resident {
                colour: false,
                ctx,
                surface: surface.clone(),
                comp_swap: 1,
                baseline: Vec::new(),
                baseline_pixels: Vec::new(),
                aliases: Vec::new(),
                colour_alias_count: 0,
                dirty: false,
                versions: Vec::new(),
                revision: backing.revision(),
            });
        }
        let device_ready = std::time::Instant::now();
        let heap_bytes = if defer {
            // Private compiler parameters do not reduce the admitted guest
            // mirror budget. Exceptional larger records grow/retire the native
            // heap; earlier draw owners survive the batch fence as before.
            (crate::mirror::MIRROR_BUDGET + 1024 * 1024).max(heap_extent)
        } else {
            heap_extent
        };
        let mut heap = gpu.heap(heap_bytes).map_err(gpu_fault)?;
        let aligned = heap.aligned_offset();
        let base = heap.address() + aligned as u64;
        if self.uploaded != Some((ctx, heap.generation())) {
            changed = vec![(0, mirror.bytes.len())];
        }
        changed.extend(mirror.relocate(base));
        for (off, len) in gpu.take_invalidated_uploads(&heap) {
            // Indices and SGPR/status uploads are regenerated separately. Only
            // invalidate the portion covered by the current mirror.
            let lo = off.max(aligned);
            let hi = (off + len).min(aligned + mirror.bytes.len());
            if lo < hi {
                changed.push((lo - aligned, hi - lo));
            }
        }
        // The private tail is mutated by launch/status writes, so it is never
        // eligible for canonical-mirror reuse, including after a shrinking MAP.
        changed.push((fault_offset, 16384));
        let changed = upload_ranges(changed, mirror.bytes.len());
        let ranges: Vec<_> = changed
            .iter()
            .map(|&(off, len)| (aligned + off, &mirror.bytes[off..off + len]))
            .collect();
        heap.write_ranges(&ranges).map_err(gpu_fault)?;
        self.mirror_uploaded_bytes += changed.iter().map(|(_, n)| *n as u64).sum::<u64>();
        self.uploaded = Some((ctx, heap.generation()));
        self.mirror = Some(mirror);
        let indices: Vec<u8> = vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
        heap.write(aligned + indices_offset, &indices)
            .map_err(gpu_fault)?;
        // Reset status for this draw, independently of the cached mirror prefix.
        heap.write(aligned + fault_offset, &[0; 4])
            .map_err(gpu_fault)?;

        let mut push = vec![0; 96];
        let mut at = parameters_offset;
        for (i, values) in runtime_parameters.iter().enumerate() {
            let bytes: Vec<_> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            heap.write(aligned + at, &bytes).map_err(gpu_fault)?;
            push[80 + i * 8..88 + i * 8].copy_from_slice(&(base + at as u64).to_le_bytes());
            at += bytes.len();
        }
        for (i, stage) in [Stage::Vs, Stage::Ps].into_iter().enumerate() {
            push[64 + i * 8..72 + i * 8]
                .copy_from_slice(&d.shader(stage).unwrap().addr.to_le_bytes());
        }
        if !feedback.bytes.is_empty() {
            let root = base + feedback_offset as u64;
            feedback.relocate(root);
            heap.write(aligned + feedback_offset, &feedback.bytes)
                .map_err(gpu_fault)?;
            push[48..56].copy_from_slice(&root.to_le_bytes());
        }
        // Push bytes 56..60 are reserved; feedback uses the sparse root at 48.
        push[40..48].copy_from_slice(&(base + indices_offset as u64).to_le_bytes());
        push[0..8].copy_from_slice(&base.to_le_bytes());
        push[8..16].copy_from_slice(&(base + fault_offset as u64).to_le_bytes());
        for (i, stage) in [Stage::Vs, Stage::Ps].into_iter().enumerate() {
            let s = d.shader(stage).unwrap();
            let off = fault_offset + 16 + i * 64;
            let values: Vec<u8> = s.user_data.iter().flat_map(|v| v.to_le_bytes()).collect();
            heap.write(aligned + off, &values).map_err(gpu_fault)?;
            push[16 + i * 8..24 + i * 8].copy_from_slice(&(base + off as u64).to_le_bytes());
        }
        let uploaded = std::time::Instant::now();
        let (x, y, w, h) = d.viewport.rect();
        let (near, far) = d.viewport.depth_range();
        let scissor = effective_scissor(d);
        let target_ready = std::time::Instant::now();
        let mut depth_frame = if defer {
            None
        } else {
            depth_surface
                .map(|surface| {
                    DepthFrame::load(
                        maps,
                        backing,
                        ctx,
                        d,
                        surface,
                        width,
                        height,
                        &mut self.host,
                    )
                })
                .transpose()?
        };
        let depth_pixels = if defer && d.depth.depth_test() {
            self.depth_resident
                .as_ref()
                .map(|r| r.frame.pixels.as_slice())
        } else {
            depth_frame.as_ref().map(|d| d.pixels.as_slice())
        };
        // Prefer scalar promotion; retry driver compiler refusals with S21's
        // register array before recording a draw or committing attachments.
        let info = opgpu_vulkan::Draw {
            pipeline_fallback: Some(crate::spill::register_array),
            textures: [&native_bindings[0], &native_bindings[1]],
            vs: &shaders[0],
            ps: &shaders[1],
            push: &push,
            width,
            height,
            viewport: [x, y, w, h],
            depth: [near, far],
            scissor,
            cull: (d.raster.su_sc_mode_cntl & 3),
            clockwise: d.raster.su_sc_mode_cntl & 4 != 0,
            write_mask: t.map_or(0, |t| u32::from(t.write_mask) & d.blend.shader_mask & 15),
            count: vertices.len() as u32,
            instances: 1,
            blend: t.is_some_and(|t| t.blend_enabled()),
            blend_alpha_src: t.is_some_and(|t| t.blend & (1 << 29) == 0),
            depth_buffer: depth_pixels.map(|pixels| opgpu_vulkan::DepthBuffer {
                pixels,
                compare: d.depth.depth_func(),
                write: d.depth.depth_write(),
            }),
        };
        self.native_attempts += 1;
        let depth_output = gpu.draw_resident(&info).map_err(gpu_fault)?;
        let mut fault = [0; 4];
        if !defer {
            heap.read(aligned + fault_offset, &mut fault)
                .map_err(gpu_fault)?;
        }
        let flags = u32::from_le_bytes(fault);
        if flags & crate::shader::RESIDENT_FEEDBACK != 0 {
            return skip("retry_resident_feedback");
        }
        if flags & !crate::shader::REFUSALS != 0 {
            let names = crate::shader::fault_names(flags);
            return Err(gpu_fault(format!(
                "graphics shader fault mask {flags:#x} {names:?}"
            )));
        }
        if flags & crate::shader::UNDEFINED_SCALAR_OOB != 0 {
            return skip("skipped_undefined_scalar_buffer_oob");
        }
        if flags & crate::shader::LANE_DESCRIPTOR != 0 {
            return skip("skipped_graphics_ADD_TID_ENABLE");
        }
        if flags & crate::shader::NONFINITE_POSITION != 0 {
            return skip("skipped_PA_CL_NANINF_CNTL_nonfinite_position");
        }
        let rendered = std::time::Instant::now();
        if let Some(pixels) = depth_output {
            depth_frame
                .as_mut()
                .unwrap()
                .store(maps, backing, ctx, &pixels, &mut self.host)?;
        }
        gpu.commit_target().map_err(gpu_fault)?;
        self.last_textured = has_images;
        self.textured_executed += u64::from(has_images);
        if let Some(resident) = &mut self.resident {
            resident.dirty = true;
            if defer && d.depth.depth_test() && d.depth.depth_write() {
                if let Some(depth) = &mut self.depth_resident {
                    if !depth.dirty {
                        resident.aliases.extend_from_slice(&depth.aliases);
                    }
                    depth.dirty = true;
                }
            }
        }
        if self.verbose && self.executed < 4 {
            let log_started = std::time::Instant::now();
            eprintln!("opgpu: draw phases ctx={ctx} cold_device={cold_device} translate_us={} mirror_us={} device_us={} upload_us={} target_read_detile_us={} vk_draw_us={} resident_commit_us={} pipelines={:?} translations={:?}",
                (translated - started).as_micros(), (mirrored - translated).as_micros(),
                (device_ready - mirrored).as_micros(), (uploaded - device_ready).as_micros(),
                (target_ready - uploaded).as_micros(), (rendered - target_ready).as_micros(),
                rendered.elapsed().as_micros(), gpu.pipeline_stats(), self.translations.stats);
            self.host.log_us += log_started.elapsed().as_micros() as u64;
        }
        Ok(())
    }
}

fn target_versions(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    base: u64,
    len: usize,
) -> Result<Vec<Option<u64>>, Fault> {
    maps.read_segments(ctx, base, len)?
        .into_iter()
        .map(|(id, off, len)| {
            backing
                .generation(id, off, len)
                .map_err(|e| Fault::address(base, len as u64, e))
        })
        .collect()
}

pub(crate) fn read_set(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    d: &DrawState,
    programs: &[Program],
    subroutines: &[BTreeMap<u64, Program>],
    aliases: &[(u64, u64)],
) -> Result<
    (
        crate::buffer_ranges::ReadSet,
        Vec<[Option<u64>; crate::buffer_ranges::SLOTS]>,
    ),
    DrawError,
> {
    let mut reads = crate::buffer_ranges::ReadSet::default();
    let bases = d
        .shaders
        .iter()
        .zip(programs)
        .enumerate()
        .map(|(index, (shader, program))| {
            let discovery = crate::buffer_ranges::analyze(
                maps,
                backing,
                ctx,
                shader,
                program,
                &subroutines[index],
                aliases,
            );
            reads.merge(discovery.reads);
            discovery.bases
        })
        .collect();
    // CP IBs, host program discovery and indices already use ordered MAP reads,
    // independently of the shader mirror. Include active index/attachment
    // allocations conservatively, without refreshing unrelated context MAPs.
    if let Some(va) = d.draw.first_index_addr() {
        reads.add(
            va,
            u64::from(d.draw.count) * u64::from(d.draw.index_bytes()),
        );
    }
    if let Some(target) = d.targets.first() {
        let surface =
            opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), target)
                .map_err(|_| DrawError::Skip("skipped_target_layout"))?;
        reads.add(surface.base, surface.bytes);
    }
    if let Some(depth) = resolve_depth(d)? {
        reads.add(
            u64::from(d.depth.target.unwrap().z_read_base) << 8,
            depth.bytes,
        );
        reads.add(depth.base, depth.bytes);
    }
    reads.normalize();
    Ok((reads, bases))
}

/// Read indices through MAPs, apply OFFSET_2's element offset and INDX_OFFSET,
/// then expand strips preserving winding and the selected provoking vertex.
fn triangle_vertices(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    d: &DrawState,
) -> Result<Vec<u32>, DrawError> {
    let mut input = match d.draw.kind {
        DrawKind::Auto => (0..d.draw.count).collect::<Vec<_>>(),
        DrawKind::IndexOffset2 { .. } | DrawKind::Index2 { .. } => {
            let (offset, max_size) = match d.draw.kind {
                DrawKind::IndexOffset2 { offset, max_size } => (offset, max_size),
                DrawKind::Index2 { max_size, .. } => (0, max_size),
                _ => unreachable!(),
            };
            if d.draw.index_type & !1 != 0 || d.restart_index.is_some() {
                return skip("skipped_index_type_or_restart");
            }
            if offset
                .checked_add(d.draw.count)
                .is_none_or(|n| n > max_size)
            {
                return skip("skipped_index_extent");
            }
            let size = d.draw.index_bytes() as usize;
            let mut bytes = vec![0; d.draw.count as usize * size];
            maps.read(backing, ctx, d.draw.first_index_addr().unwrap(), &mut bytes)?;
            bytes
                .chunks_exact(size)
                .map(|b| {
                    if size == 2 {
                        u32::from(u16::from_le_bytes(b.try_into().unwrap()))
                    } else {
                        u32::from_le_bytes(b.try_into().unwrap())
                    }
                })
                .collect()
        }
        _ => return skip("skipped_draw_class"),
    };
    for index in &mut input {
        *index = index.wrapping_add(d.index_offset);
    }
    let mut output = Vec::new();
    let last = d.raster.su_sc_mode_cntl & (1 << 19) != 0;
    let mut emit = |mut tri: [u32; 3], provoking: u32| {
        while tri[0] != provoking {
            tri.rotate_left(1);
        }
        output.extend(tri);
    };
    if d.primitive_type == 6 {
        for (n, v) in input.windows(3).enumerate() {
            let mut tri = [v[0], v[1], v[2]];
            if n % 2 != 0 {
                tri.swap(0, 1);
            }
            emit(tri, v[if last { 2 } else { 0 }]);
        }
    } else {
        for v in input.as_chunks::<3>().0 {
            emit([v[0], v[1], v[2]], v[if last { 2 } else { 0 }]);
        }
    }
    Ok(output)
}
fn validate_program(p: &Program) -> Result<(), DrawError> {
    let images = p.insts.iter().any(|(_, i)| i.format == Format::Mimg);
    if images {
        crate::textures::validate_masks(p).map_err(DrawError::Skip)?;
    }
    // Back edges require the separately owned dispatch timeout work. Forward,
    // whole-wave SCC/VCC branches retain the recompiler's uniformity proof.
    for b in &p.blocks {
        if b.term
            .successors()
            .iter()
            .any(|&to| p.blocks[to].start <= b.start)
        {
            return skip("skipped_graphics_loop");
        }
    }
    for (_, i) in &p.insts {
        if i.format == Format::Ds || matches!(i.body, Body::Buffer { lds: true, .. }) {
            return skip("skipped_lds_8f");
        }
        // Batched rollback is valid because shaders write only private colour,
        // depth and status storage. Guest stores/atomics need a new commit
        // contract before this gate can be broadened.
        if [
            "store",
            "atomic",
            "sendmsg",
            "mbcnt",
            "readlane",
            "readfirstlane",
            "writelane",
        ]
        .iter()
        .any(|n| i.name().contains(n))
        {
            return skip("skipped_graphics_lane_or_write_slice");
        }
        if !images {
            if let Some(reason) = buffer_exec_refusal(i) {
                return skip(reason);
            }
        }
    }
    Ok(())
}

fn refusal_class(
    ctx: u32,
    reason: &str,
    regs: &opgpu_pm4::ShadowRegs,
    d: &DrawState,
    maps: &Mappings,
) -> String {
    let values = if reason.starts_with("skipped_PA_") || reason == "skipped_raster_state" {
        format!(
            "{:x?}/{:x?}",
            [
                d.raster.su_sc_mode_cntl,
                d.raster.aa_config,
                d.raster.sc_mode_cntl_0,
                d.raster.vs_out_cntl
            ],
            [0xa2f9, 0xa2fe, 0xa302, 0xa306, 0xa30a, 0xa30e, 0xa30f].map(|r| regs.get(r))
        )
    } else if reason.contains("mirror") || reason.contains("shader_page") {
        format!("{:?}", maps.entries(ctx))
    } else if reason.contains("missing") || reason.contains("clear_state") {
        format!("{:?}", d.missing)
    } else if reason.contains("shader")
        || reason.contains("images")
        || reason.contains("lds")
        || reason == "skipped_draw_class"
        || reason.contains("graphics_")
    {
        // Shader addresses/launch flags and packet class, not changing user
        // resource pointers, viewport positions or inactive stale index bases.
        format!(
            "{:?}/{}/{}/{} {:?}",
            std::mem::discriminant(&d.draw.kind),
            d.primitive_type,
            d.draw.initiator,
            d.draw.instances,
            d.shaders
                .iter()
                .map(|s| (s.stage, s.addr, s.rsrc1, s.rsrc2))
                .collect::<Vec<_>>()
        )
    } else {
        format!(
            "{:?}/{:?}/{:?}/{:?}/{:?}/{:?}",
            d.raster, d.depth, d.blend, d.targets, d.viewport, d.unknown
        )
    };
    format!("ctx={ctx} {reason} {values}")
}

fn refusal_detail(
    ctx: u32,
    reason: &str,
    regs: &opgpu_pm4::ShadowRegs,
    d: &DrawState,
    maps: &Mappings,
) -> String {
    let mut detail = format!(
        "draw refusal ctx={ctx} reason={reason} draw={:?} prim={} stages_en={:#x} su_sc_mode_cntl={:#010x} aa_config={:#010x} sc_mode_cntl_0={:#010x} vs_out_cntl={:#010x} cliprect_rule={:x?} naninf_cntl={:x?} raster={:?} viewport={:?} scissors={:?} depth={:?} blend={:?} targets={:?} io={:?} missing={:?} unknown={:?}",
        d.draw, d.primitive_type, d.stages_en.0, d.raster.su_sc_mode_cntl,
        d.raster.aa_config, d.raster.sc_mode_cntl_0, d.raster.vs_out_cntl,
        regs.get(0xa083), regs.get(0xa208), d.raster, d.viewport, d.scissors,
        d.depth, d.blend, d.targets, d.io,
        d.missing.iter().map(|m|m.name()).collect::<Vec<_>>(), d.unknown,
    );
    for s in &d.shaders {
        detail.push_str(&format!(
            " shader={:?}@{:#x} rsrc1={:#010x} rsrc2={:#010x}",
            s.stage, s.addr, s.rsrc1, s.rsrc2
        ));
    }
    for r in [0xa2f9, 0xa2fe, 0xa302, 0xa306, 0xa30a, 0xa30e, 0xa30f] {
        detail.push_str(&format!(" {}={:x?}", Missing::Reg(r).name(), regs.get(r)));
    }
    if matches!(
        reason,
        "skipped_no_colour_target" | "skipped_multiple_colour_targets"
    ) {
        for slot in 0..8 {
            let info = opgpu_drawstate::catalog::cb_color(reg::CB_COLOR0_INFO, slot);
            detail.push_str(&format!(" CB_COLOR{slot}_INFO={:x?}", regs.get(info)));
        }
    }
    if reason.contains("shader_page") || reason.contains("mirror") {
        if let Ok(entries) = maps.entries(ctx) {
            for m in entries {
                detail.push_str(&map_detail(m));
            }
        }
    }
    detail
}
fn map_detail(m: &crate::Map) -> String {
    format!(
        " MAP va={:#x} size={:#x} attr={:#x} backing={} backing_offset={:#x}",
        m.va, m.size, m.attr, m.backing, m.backing_offset
    )
}

fn validate_state(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> Result<(), DrawError> {
    // Depth register formats are immaterial with every DB test/write disabled;
    // PS inputs may be allocated but unread. Every effective raster/scissor input
    // must be present, either explicitly written or restored from the installed
    // CI image (READ amdgpu / ASSUMED PS4). Uncovered inputs remain unknown.
    let irrelevant = [
        reg::DB_Z_INFO,
        reg::DB_STENCIL_INFO,
        reg::VGT_PRIMITIVEID_EN,
        reg::SPI_BARYC_CNTL,
    ];
    let cp = [
        reg::DB_RENDER_CONTROL,
        reg::PA_SU_SC_MODE_CNTL,
        reg::VGT_SHADER_STAGES_EN,
        reg::CB_BLEND0_CONTROL,
        reg::PA_SC_WINDOW_OFFSET,
        reg::PA_SC_WINDOW_SCISSOR_TL,
        reg::PA_SC_WINDOW_SCISSOR_BR,
        reg::PA_SC_GENERIC_SCISSOR_TL,
        reg::PA_SC_GENERIC_SCISSOR_BR,
    ];
    if d.missing
        .iter()
        .any(|m| matches!(m,Missing::Reg(r) if cp.contains(r)))
    {
        return skip("skipped_clear_state_raster");
    }
    for missing in &d.missing {
        if let Missing::Reg(r) = missing {
            if irrelevant.contains(r) {
                continue;
            }
        }
        return skip("skipped_missing_draw_state");
    }
    if !d.unknown.is_empty() {
        return skip("skipped_unknown_draw_state");
    }
    if d.depth.depth_control != 0
        && [reg::DB_Z_INFO, reg::DB_STENCIL_INFO]
            .iter()
            .any(|r| regs.get(*r).is_none())
    {
        return skip("skipped_missing_depth_target_state");
    }
    // Comparison functions and backface selection cannot run while their
    // tests are disabled. With no DB target the disabled-Z write bit has no
    // destination either. Keep bounds/tests, colour gating and reserved bits
    // outside this no-depth path (GFX7 DB_DEPTH_CONTROL field definitions).
    let inactive_depth = fields::db_depth_control::ZFUNC.mask()
        | fields::db_depth_control::BACKFACE_ENABLE.mask()
        | fields::db_depth_control::STENCILFUNC.mask()
        | fields::db_depth_control::STENCILFUNC_BF.mask();
    let depth_bits = inactive_depth
        | fields::db_depth_control::Z_ENABLE.mask()
        | fields::db_depth_control::Z_WRITE_ENABLE.mask();
    if !d.depth.depth_test() && d.depth.depth_write() && d.depth.target.is_some() {
        return skip("skipped_depth_stencil");
    }
    if d.depth.depth_control & !depth_bits != 0 || d.depth.render_control != 0 {
        return skip("skipped_depth_stencil");
    }
    if d.depth.depth_test() && d.depth.target.is_none() {
        return skip("skipped_depth_stencil");
    }
    resolve_depth(d)?;
    if d.targets.is_empty() && !d.depth.depth_test() {
        return Ok(());
    }
    if d.targets.len() > 1 {
        return skip("skipped_multiple_colour_targets");
    }
    if let Some(t) = d.targets.first() {
        if t.info & 3 != 0 {
            return skip("skipped_CB_COLOR0_INFO_ENDIAN");
        }
        // GFX7 ROUND_MODE=1 is ROUND_TRUNCATE. Vulkan's UNORM conversion
        // cannot implement it (e.g. 0.5 must become 127, not 128).
        if t.info & (1 << 18) != 0 {
            return skip("skipped_CB_COLOR0_INFO_ROUND_MODE");
        }
        if t.slot != 0
            || t.format() != 10
            || t.number_type() != 0
            || !matches!(t.comp_swap(), 0 | 1)
            || t.slices() != (0, 1)
            || (t.blend_enabled() && !matches!(t.blend, 0x65010504 | 0x40000504))
            || d.blend.color_control != 0xcc0010
        {
            return skip("skipped_target_format_or_blend");
        }
    }
    if d.io.ps_inputs() > 5
        || d.io.pos_format != 4
        || d.io.z_format != 0
        || !matches!(d.io.col_format, 4 | 9)
    {
        return skip("skipped_graphics_io");
    }
    if d.io.ps_input_ena & 0xf00 != 0 && d.io.baryc_cntl & ((3 << 16) | (1 << 20)) != 0 {
        return skip("skipped_pixel_position_location");
    }
    if d.io.ps_inputs() != 0 {
        if d.io.vs_out_config & !0x3e != 0
            || (d.io.vs_out_config >> 1) & 31 > 4
            || d.io.ps_in_control & !0x403f != 0
            || d.io.baryc_cntl & !(1 << 24) != 0
            || d.raster.su_sc_mode_cntl & (1 << 20) != 0
        {
            return skip("skipped_interpolation_state");
        }
        let count = ((d.io.vs_out_config >> 1) & 31) + 1;
        for &ctl in &d.io.ps_input_cntl[..d.io.ps_inputs() as usize] {
            if ctl & !(31 | (1 << 10)) != 0 || ctl & 31 >= count {
                return skip("skipped_SPI_PS_INPUT_CNTL");
            }
        }
    }
    if regs.get(0xa083) != Some(0xffff) {
        return skip("skipped_cliprect_rule");
    }
    // CIK PA_SU_VTX_CNTL: PIX_CENTER=0 adds 0.5 to window X/Y;
    // ROUND_MODE/QUANT_MODE control coverage through float-to-fixed conversion.
    // Only the captured 0x2d contract is admitted: pixel center 0.5,
    // round-to-even, 16.8 fixed point using all eight fractional bits.
    // Missing state is not a default. Refuse before shader reads/device creation.
    let vtx = regs
        .get(0xa2f9)
        .ok_or(DrawError::Skip("skipped_PA_SU_VTX_CNTL_missing"))?;
    if vtx & 1 == 0 {
        return skip("skipped_PA_SU_VTX_CNTL_PIX_CENTER");
    }
    if (vtx >> 1) & 3 != 2 {
        return skip("skipped_PA_SU_VTX_CNTL_ROUND_MODE");
    }
    if (vtx >> 3) & 7 != 5 {
        return skip("skipped_PA_SU_VTX_CNTL_QUANT_MODE");
    }
    if vtx & !0x3f != 0 {
        return skip("skipped_PA_SU_VTX_CNTL_bits");
    }
    validate_raster(&d.raster)?;
    if d.raster.sc_mode_cntl_0 & 1 != 0 {
        // Vulkan's one sample is at pixel center. With MSAA enabled GFX7's
        // programmed sample-0 locations and the parity-specific masks matter.
        // Nonzero locations or a disabled sample need additional raster logic.
        for r in [0xa2fe, 0xa302, 0xa306, 0xa30a] {
            if !regs.get(r).is_some_and(|v| v & 255 == 0) {
                return skip("skipped_PA_SC_AA_SAMPLE_LOCS_single_sample");
            }
        }
        for r in [0xa30e, 0xa30f] {
            if !regs.get(r).is_some_and(|v| v & 0x10001 == 0x10001) {
                return skip("skipped_PA_SC_AA_MASK_single_sample");
            }
        }
    }
    if d.viewport.vte_cntl != 0x43f || d.viewport.clip_cntl & !(1 << 19) != 0 {
        return skip("skipped_viewport_clip");
    }
    let (x, y, w, h) = d.viewport.rect();
    let (a, b) = d.viewport.depth_range();
    if [x, y, w, h, a, b].iter().any(|x| !x.is_finite())
        || w <= 0.0
        || h == 0.0
        || !(0.0..=1.0).contains(&a)
        || !(0.0..=1.0).contains(&b)
    {
        return skip("skipped_viewport_range");
    }
    // Window-relative scissors require raw TL flags, retained in the shadow.
    for r in [reg::PA_SC_WINDOW_SCISSOR_TL, reg::PA_SC_GENERIC_SCISSOR_TL] {
        if regs.get(r).unwrap() & 0x80000000 == 0 && d.scissors.window_offset != (0, 0) {
            return skip("skipped_scissor_offset");
        }
    }
    Ok(())
}

/// Triangle-list, no-interpolant, single-sample raster contract. Field definitions
/// are from the MIT Mesa gfx7 catalogue used by drawstate; no per-title policy.
fn validate_raster(r: &state::Raster) -> Result<(), DrawError> {
    let su = r.su_sc_mode_cntl;
    // CULL_FRONT/BACK map directly to Vulkan FRONT/BACK; FACE selects CW.
    // POLYMODE_FRONT/BACK_PTYPE have no effect with POLY_MODE disabled (the
    // captured 0x240 clear). Dual-mode triangle/triangle is ordinary filled
    // rasterization too; asymmetric points/lines need a different pipeline.
    match (su >> 3) & 3 {
        0 => (),
        1 if (su >> 5) & 7 == 2 && (su >> 8) & 7 == 2 => (),
        _ => return skip("skipped_PA_SU_SC_MODE_CNTL_polygon_mode"),
    }
    if su & 0x3800 != 0 {
        return skip("skipped_PA_SU_SC_MODE_CNTL_polygon_offset");
    }
    if su & (1 << 16) != 0 {
        return skip("skipped_PA_SU_SC_MODE_CNTL_window_offset");
    }
    // PROVOKING_VTX_LAST and PERSP_CORR_DIS cannot change a PS with no
    // parameters. MULTI_PRIM_IB_ENA cannot change a direct non-indexed draw.
    if su & !0x003907ff != 0 {
        return skip("skipped_PA_SU_SC_MODE_CNTL_bits");
    }
    // Sample counts are log2(encoded): zero is one sample, not no samples.
    // Centroid/max-distance/EQAA detail controls do not change this no-input,
    // one-detail/one-exposed-sample pipeline. Storage MSAA is refused separately.
    if r.aa_config & 0x00700007 != 0 {
        return skip("skipped_PA_SC_AA_CONFIG_sample_count");
    }
    if r.aa_config & !0x0371e017 != 0 {
        return skip("skipped_PA_SC_AA_CONFIG_bits");
    }
    // MSAA_ENABLE with one sample uses the same single-sample pipeline.
    // VPORT_SCISSOR_ENABLE is consumed by effective_scissor. LINE_STIPPLE is
    // inactive for filled triangles; SEND_UNLIT_STILES_TO_PKR is a work-routing
    // control with no output effect for this side-effect-free, no-input PS.
    if r.sc_mode_cntl_0 & !15 != 0 {
        return skip("skipped_PA_SC_MODE_CNTL_0_bits");
    }
    // Clip/cull distances and misc/viewport/layer/kill exports have real effects
    // and are not provided by this POS0-only graphics ABI.
    if r.vs_out_cntl != 0 {
        return skip("skipped_PA_CL_VS_OUT_CNTL_exports");
    }
    Ok(())
}
fn effective_scissor(d: &DrawState) -> [u32; 4] {
    let mut s = d
        .scissors
        .screen
        .intersect(d.scissors.window)
        .intersect(d.scissors.generic);
    if d.scissors.viewport_enable {
        s = s.intersect(d.scissors.viewport);
    }
    let (width, height) = if let Some(t) = d.targets.first() {
        (t.pitch_px(), t.height_px())
    } else {
        let depth = d.depth.target.as_ref().unwrap();
        (depth.pitch_px(), depth.height_px())
    };
    s.x1 = s.x1.min(width);
    s.y1 = s.y1.min(height);
    [
        s.x0,
        s.y0,
        s.x1.saturating_sub(s.x0),
        s.y1.saturating_sub(s.y0),
    ]
}
/// Vulkan uses BGRA8 for its retained image. NORMAL RGBA targets need a
/// reversible conversion at upload/writeback, including RTT sampled through T#.
fn convert_component_order(pixels: &mut [u8], swap: u32) {
    if swap == 0 {
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
    }
}
fn resolve_depth(d: &DrawState) -> Result<Option<opgpu_surface::resolve::Resolved>, DrawError> {
    if !d.depth.depth_test() {
        return Ok(None);
    }
    let target = d
        .depth
        .target
        .as_ref()
        .ok_or(DrawError::Skip("skipped_depth_stencil"))?;
    if target.z_format() != 1 || target.stencil_format() != 0 || target.slices() != (0, 1) {
        return skip("skipped_depth_target_format");
    }
    if d.depth.depth_write() && target.z_read_base != target.z_write_base {
        return skip("skipped_depth_separate_read_write_planes");
    }
    let surface = opgpu_surface::resolve::depth_plane(&Tables::liverpool(RowSize::Kib2), target)
        .map_err(|_| DrawError::Skip("skipped_depth_target_layout"))?;
    if surface.metadata != Default::default() || surface.bytes > 128 * 1024 * 1024 {
        return skip("skipped_depth_target_metadata_or_extent");
    }
    Ok(Some(surface))
}
struct DepthFrame {
    surface: opgpu_surface::resolve::Resolved,
    tiled: Vec<u8>,
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}
impl DepthFrame {
    fn load(
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
        surface: opgpu_surface::resolve::Resolved,
        width: u32,
        height: u32,
        host: &mut HostStats,
    ) -> Result<Self, DrawError> {
        let level = &surface.levels[0];
        if width > level.pitch || height > level.height {
            return skip("skipped_depth_target_extent");
        }
        let read_base = u64::from(d.depth.target.unwrap().z_read_base) << 8;
        let mut tiled = vec![0; surface.bytes as usize];
        let started = std::time::Instant::now();
        maps.read(backing, ctx, read_base, &mut tiled)?;
        host.refresh_us += started.elapsed().as_micros() as u64;
        if d.depth.depth_write() {
            maps.check_write(backing, ctx, surface.base, tiled.len())?;
        }
        let mut pixels = vec![0; width as usize * height as usize * 2];
        let started = std::time::Instant::now();
        level
            .layout
            .detile(&tiled, width, height, 1, &mut pixels)
            .map_err(|_| DrawError::Skip("skipped_depth_target_detile"))?;
        host.tiling_us += started.elapsed().as_micros() as u64;
        Ok(Self {
            surface,
            tiled,
            pixels,
            width,
            height,
        })
    }
    fn store(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        pixels: &[u8],
        host: &mut HostStats,
    ) -> Result<(), DrawError> {
        // A completed GPU draw can leave DB unchanged (depth disabled writes,
        // rejected fragments, or equal depth). Do not retile/write it then.
        maps.check_write(backing, ctx, self.surface.base, self.tiled.len())?;
        if pixels == self.pixels {
            host.unchanged_publications += 1;
            return Ok(());
        }
        let started = std::time::Instant::now();
        self.surface.levels[0]
            .layout
            .tile(pixels, self.width, self.height, 1, &mut self.tiled)
            .map_err(|_| DrawError::Skip("skipped_depth_target_tile"))?;
        host.tiling_us += started.elapsed().as_micros() as u64;
        let started = std::time::Instant::now();
        maps.write(backing, ctx, self.surface.base, &self.tiled)?;
        host.target_written_bytes += self.tiled.len() as u64;
        host.writeback_us += started.elapsed().as_micros() as u64;
        Ok(())
    }
}

pub fn read_program(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
) -> Result<Program, Fault> {
    read_program_kind(maps, backing, ctx, va, Kind::Shader)
}
/// Read a fetch subroutine's reachable extent through the same MAP boundary.
pub fn read_subroutine(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
) -> Result<Program, Fault> {
    read_program_kind(maps, backing, ctx, va, Kind::Subroutine)
}
fn read_program_kind(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    kind: Kind,
) -> Result<Program, Fault> {
    // Grow the prefix geometrically to bound decoding cost. Failed speculative
    // reads fall back to one word, so code ending before a MAP hole still works.
    // Only reachable instructions are part of Program, including when a prefix
    // also contains embedded vertex data. There is no identity VA access.
    let mut words = Vec::new();
    let mut goal = 1usize;
    loop {
        let mut bytes = vec![0; (goal - words.len()) * 4];
        let at = va
            .checked_add(words.len() as u64 * 4)
            .ok_or_else(|| Fault::packet(va, "shader address overflow"))?;
        if let Err(error) = maps.read(backing, ctx, at, &mut bytes) {
            if goal > words.len() + 1 {
                goal = words.len() + 1;
                continue;
            }
            return Err(error);
        }
        words.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| u32::from_le_bytes(*v)),
        );
        match Program::build(&words, kind) {
            Ok(p) => return Ok(p),
            Err(opgpu_gcn::cfg::CfgError::RunsOffEnd { .. })
            | Err(opgpu_gcn::cfg::CfgError::TargetOutOfRange { target: 0.., .. })
            | Err(opgpu_gcn::cfg::CfgError::Decode {
                error: opgpu_gcn::decode::DecodeError::Truncated { .. },
                ..
            }) => (),
            Err(e) => return Err(Fault::packet(va, format!("shader CFG: {e:?}"))),
        }
        if words.len() == 4096 {
            return Err(Fault::packet(va, "shader CFG exceeds 16 KiB"));
        }
        goal = (words.len() * 2).min(4096);
    }
}

fn gpu_fault(e: String) -> DrawError {
    DrawError::Fault(Fault::packet(0, e))
}
pub(crate) enum DrawError {
    Skip(&'static str),
    Fault(Fault),
}
impl From<Fault> for DrawError {
    fn from(f: Fault) -> Self {
        Self::Fault(f)
    }
}
pub(crate) fn skip<T>(s: &'static str) -> Result<T, DrawError> {
    Err(DrawError::Skip(s))
}

fn buffer_exec_refusal(i: &opgpu_gcn::decode::Instruction) -> Option<&'static str> {
    if i.name().starts_with("v_cmpx") {
        return Some("skipped_graphics_exec_cmpx");
    }
    if i.name().contains("saveexec") {
        return Some("skipped_graphics_exec_saveexec");
    }
    if i.name().contains("wqm") {
        return Some("skipped_graphics_exec_wqm");
    }
    match exec_access(i.body) {
        (true, true) => Some("skipped_graphics_exec_read_write"),
        (true, false) => Some("skipped_graphics_exec_read"),
        (false, true) => Some("skipped_graphics_exec_write"),
        _ => None,
    }
}

pub(crate) fn explicit_exec(body: Body) -> bool {
    let (read, write) = exec_access(body);
    read || write
}

fn exec_access(body: Body) -> (bool, bool) {
    let is_exec = |o: Operand| matches!(o, Operand::ExecLo | Operand::ExecHi | Operand::Execz);
    match body {
        Body::Sop1 { sdst, ssrc0 } => (is_exec(ssrc0), is_exec(sdst)),
        Body::Sop2 { sdst, ssrc0, ssrc1 } => (is_exec(ssrc0) || is_exec(ssrc1), is_exec(sdst)),
        Body::Sopc { ssrc0, ssrc1 } => (is_exec(ssrc0) || is_exec(ssrc1), false),
        Body::Sopk { sdst, .. } | Body::Smrd { sdst, .. } => (false, is_exec(sdst)),
        Body::Vop1 { vdst, src0 } => (is_exec(src0), is_exec(vdst)),
        Body::Vop2 {
            vdst, src0, vsrc1, ..
        } => (is_exec(src0) || is_exec(vsrc1), is_exec(vdst)),
        Body::Vop3 {
            vdst, sdst, src, ..
        } => (
            src.into_iter().any(is_exec),
            is_exec(vdst) || sdst.is_some_and(is_exec),
        ),
        Body::Buffer { soffset, .. } => (is_exec(soffset), false),
        _ => (false, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uploads_round_partial_words_and_merge_overlapping_fixups_once() {
        assert_eq!(
            upload_ranges(vec![(0, 64), (8, 8), (63, 1), (64, 8), (101, 1)], 128),
            [(0, 72), (100, 4)]
        );
        assert!(upload_ranges(vec![(3, 0)], 128).is_empty());
    }

    #[test]
    fn refusal_details_include_values_and_map_permissions_and_classes_deduplicate() {
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::PA_SU_SC_MODE_CNTL, [0x240]).unwrap();
        let mut d = state::derive(
            &regs,
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
        );
        let mut maps = Mappings::default();
        maps.create(2).unwrap();
        maps.map(
            2,
            crate::Map {
                va: 0x4003,
                size: 9,
                attr: crate::GPU_WRITE,
                backing: 7,
                backing_offset: 13,
            },
        )
        .unwrap();
        let text = refusal_detail(2, "skipped_partial_shader_page", &regs, &d, &maps);
        for expected in [
            "su_sc_mode_cntl=0x00000240",
            "aa_config=0x00000000",
            "sc_mode_cntl_0=0x00000000",
            "vs_out_cntl=0x00000000",
            "MAP va=0x4003 size=0x9 attr=0x20 backing=7 backing_offset=0xd",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        let mut engine = DrawEngine::default();
        let a = refusal_class(2, "skipped_raster_state", &regs, &d, &maps);
        engine.report_class(a.clone(), text.clone());
        // Inactive index bases / moving viewport don't create new raster classes.
        d.draw.index_base = 12345;
        d.viewport.xoffset = 11.;
        let b = refusal_class(2, "skipped_raster_state", &regs, &d, &maps);
        assert_eq!(a, b);
        engine.report_class(b, text.clone());
        assert_eq!(engine.reported.len(), 1);
        d.raster.su_sc_mode_cntl = 0x800;
        engine.report_class(
            refusal_class(2, "skipped_raster_state", &regs, &d, &maps),
            text,
        );
        assert_eq!(engine.reported.len(), 2);
    }
    #[test]
    fn offset2_indices_are_elements_and_strips_preserve_winding_and_provoking_vertex() {
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::VGT_PRIMITIVE_TYPE, [6]).unwrap();
        let mut d = state::derive(
            &regs,
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 4,
                initiator: 2,
                predicate: false,
            },
        );
        let mut maps = Mappings::default();
        maps.create(2).unwrap();
        let mut pages = crate::PageImages::default();
        for index_type in [0, 1] {
            let values = [99u32, 98, 3, 5, 7, 9];
            let bytes: Vec<_> = values
                .into_iter()
                .flat_map(|n| {
                    if index_type == 0 {
                        (n as u16).to_le_bytes().to_vec()
                    } else {
                        n.to_le_bytes().to_vec()
                    }
                })
                .collect();
            let va = 0x4000 + u64::from(index_type) * 0x4000;
            maps.map(
                2,
                crate::Map {
                    va,
                    size: bytes.len() as u64,
                    attr: crate::GPU_READ,
                    backing: index_type,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(index_type, 0, bytes).unwrap();
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 2,
                max_size: 6,
            };
            d.draw.index_base = va;
            d.draw.index_type = index_type;
            d.index_offset = 10;
            d.raster.su_sc_mode_cntl = 0;
            let indices =
                triangle_vertices(&maps, &pages, 2, &d).unwrap_or_else(|_| panic!("indices"));
            assert_eq!(indices, [13, 15, 17, 15, 19, 17]);
            d.draw.kind = DrawKind::Index2 {
                index_addr: va + 2 * u64::from(d.draw.index_bytes()),
                max_size: 4,
            };
            // DRAW_INDEX_2 owns its address; stale INDEX_BASE is irrelevant.
            d.draw.index_base = 0xdead0000;
            assert_eq!(
                triangle_vertices(&maps, &pages, 2, &d)
                    .unwrap_or_else(|_| panic!("Index2 indices")),
                indices
            );
            d.draw.kind = DrawKind::Index2 {
                index_addr: va,
                max_size: 3,
            };
            assert!(matches!(
                triangle_vertices(&maps, &pages, 2, &d),
                Err(DrawError::Skip("skipped_index_extent"))
            ));
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 2,
                max_size: 6,
            };
            d.draw.index_base = va;
            d.raster.su_sc_mode_cntl = 1 << 19;
            let indices =
                triangle_vertices(&maps, &pages, 2, &d).unwrap_or_else(|_| panic!("indices"));
            assert_eq!(indices, [17, 13, 15, 19, 17, 15]);
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 3,
                max_size: 6,
            };
            assert!(matches!(
                triangle_vertices(&maps, &pages, 2, &d),
                Err(DrawError::Skip("skipped_index_extent"))
            ));
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 2,
                max_size: 6,
            };
            d.restart_index = Some(65535);
            assert!(matches!(
                triangle_vertices(&maps, &pages, 2, &d),
                Err(DrawError::Skip("skipped_index_type_or_restart"))
            ));
            d.restart_index = None;
        }
    }
    fn raster(su: u32, aa: u32, sc: u32, vs: u32) -> state::Raster {
        state::Raster {
            su_sc_mode_cntl: su,
            aa_config: aa,
            sc_mode_cntl_0: sc,
            vs_out_cntl: vs,
            sc_mode_cntl_1: 0,
            poly_offset: [0.; 4],
            poly_offset_db_fmt_cntl: 0,
        }
    }
    #[test]
    fn triangle_raster_honours_cull_face_and_disabled_polygon_fields() {
        for winding_cull in 0..8 {
            let r = raster(0x240 | winding_cull, 0, 0, 0);
            assert!(validate_raster(&r).is_ok());
            // These are the exact selectors passed to Vulkan, no mask swap.
            assert_eq!(r.cull_front(), winding_cull & 1 != 0);
            assert_eq!(r.cull_back(), winding_cull & 2 != 0);
            assert_eq!(r.front_cw(), winding_cull & 4 != 0);
        }
        for su in [4, 0x240, 0x248, 0x380240] {
            assert!(validate_raster(&raster(su, 0, 0, 0)).is_ok());
        }
        assert!(matches!(
            validate_raster(&raster(8, 0, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SU_SC_MODE_CNTL_polygon_mode"))
        ));
        assert!(matches!(
            validate_raster(&raster(0x240 | 0x800, 0, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SU_SC_MODE_CNTL_polygon_offset"))
        ));
        assert!(matches!(
            validate_raster(&raster(1 << 16, 0, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SU_SC_MODE_CNTL_window_offset"))
        ));
    }
    #[test]
    fn single_sample_control_bits_are_distinguished_from_real_unsupported_outputs() {
        assert!(validate_raster(&raster(0x240, 0x0301e010, 15, 0)).is_ok());
        for aa in [1, 2, 3, 1 << 20] {
            assert!(matches!(
                validate_raster(&raster(0, aa, 0, 0)),
                Err(DrawError::Skip("skipped_PA_SC_AA_CONFIG_sample_count"))
            ));
        }
        assert!(matches!(
            validate_raster(&raster(0, 8, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SC_AA_CONFIG_bits"))
        ));
        assert!(matches!(
            validate_raster(&raster(0, 0, 16, 0)),
            Err(DrawError::Skip("skipped_PA_SC_MODE_CNTL_0_bits"))
        ));
        for vs in [1, 1 << 8, 1 << 16, 1 << 20, 1 << 24] {
            assert!(matches!(
                validate_raster(&raster(0, 0, 0, vs)),
                Err(DrawError::Skip("skipped_PA_CL_VS_OUT_CNTL_exports"))
            ));
        }
    }
    #[test]
    fn buffer_exec_refusals_distinguish_each_predicate_operation() {
        // Authored LLVM gfx701 instructions, one operation plus s_endpgm.
        for (word, name) in [
            (0xbe80047e, "read"),
            (0xbefe0400, "write"),
            (0x87fe007e, "read_write"),
            (0xbe80246a, "saveexec"),
            (0xbefe0a7e, "wqm"),
            (0x7c220300, "cmpx"),
        ] {
            let p = Program::build(&[word, 0xbf810000], Kind::Shader).unwrap();
            let expected = format!("skipped_graphics_exec_{name}");
            assert_eq!(DrawEngine::program_refusal(&p), Some(expected.as_str()));
        }
    }
    #[test]
    fn explicit_exec_reads_and_writes_are_outside_virtual_lane_slice() {
        assert_eq!(
            exec_access(Body::Sop1 {
                sdst: Operand::Sgpr(0),
                ssrc0: Operand::ExecLo
            }),
            (true, false)
        );
        assert_eq!(
            exec_access(Body::Sop1 {
                sdst: Operand::ExecLo,
                ssrc0: Operand::Sgpr(0)
            }),
            (false, true)
        );
        assert_eq!(
            exec_access(Body::Sop1 {
                sdst: Operand::VccHi,
                ssrc0: Operand::Sgpr(0)
            }),
            (false, false)
        );
    }
}
