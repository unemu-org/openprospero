// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Legacy geometry-shader draws, S35 batch 15: the ES and GS run on the CPU
//! (`crate::gs`), then each GS wave's output is drawn by the title's VS copy shader
//! through the ordinary VS/PS draw path, with the wave's copy-shader vertex ids as an
//! explicit vertex list (`docs/research/s35-esgs.md`).
//!
//! Order. Earlier draws are drained first: the ES reads memory they may write, and
//! resident attachments must reach guest memory. All GS waves then run on the CPU
//! before anything is drawn, so every CPU-side refusal leaves memory and targets
//! untouched. Every wave runs at ring offset 0, so per wave, in order: the wave's ring
//! stores are written, its copy draw runs unbatched, and the draw is flushed before
//! the next wave overwrites the ring (the drain the hardware does by ring
//! back-pressure). Draws without extra stages never reach this module.
//!
//! Layered draws (`PA_CL_VS_OUT_CNTL.USE_VTX_RENDER_TARGET_INDX`, S35,
//! `docs/research/s35-gs-layer.md`): the copy shader's POS1.z selects the CB slice
//! per primitive. Each copy draw renders through the immediate MRT route into array
//! attachments covering the targets' views, with the copy VS writing `Layer`, so
//! primitive order is the rasterizer's own. Before any wave's stores are replayed,
//! the copy shader runs on the CPU over a cumulative journal of every wave's stores
//! (the bytes each host copy draw reads) and every triangle's layer is checked: one
//! layer per triangle, inside every attached view. The CPU run may not read the
//! targets, which earlier copy draws of the same GS draw write.
use super::*;
use crate::compute::Transaction;
use crate::gs::{self, Output};
use opgpu_gcn::interp::Memory;
use std::sync::Arc;

impl DrawEngine {
    /// A draw with any stage beyond VS/PS (`VGT_SHADER_STAGES_EN != 0`).
    pub(super) fn run_staged(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        d: &DrawState,
    ) -> Result<(), DrawError> {
        if d.draw.count == 0 || d.draw.instances == 0 {
            return skip("skipped_empty_draw");
        }
        if !gs::is_legacy_gs(d) {
            return skip("skipped_graphics_stage");
        }
        let layered =
            fields::pa_cl_vs_out_cntl::USE_VTX_RENDER_TARGET_INDX.is_set(d.raster.vs_out_cntl);
        let cfg = gs::config(regs, d)?;
        // The draw path assembles triangle lists only.
        if cfg.output != Output::TriangleStrip {
            return skip("skipped_gs_copy_output_prim");
        }
        let (copy_regs, packets) = copy_state(regs)?;
        let probe = state::derive(&copy_regs, &packets, copy_packet(3));
        // Fixed-function refusals before any CPU wave runs.
        validate_state_route(&copy_regs, &probe, layered)?;
        let layer_limit = layered.then(|| layer_limit(&probe)).transpose()?;
        self.flush_for("gs_draw", maps, backing)?;
        let mut detail = None;
        let waves = (|| {
            let mut front = gs::Frontend::prepare(maps, backing, ctx, regs, d, 0, &mut detail)?;
            let mut waves = Vec::new();
            loop {
                // A fresh journal per wave: every wave reuses ring offset 0, and the
                // replay below writes each wave's stores just before its copy draw.
                let mut txn = Transaction::new(maps, &mut *backing, ctx, 0);
                let wave = front.run_wave(&mut txn);
                if let Some(why) = front.detail.take() {
                    detail = Some(why);
                }
                match wave? {
                    Some(w) => waves.push(w),
                    None => return Ok(waves),
                }
            }
        })();
        let waves = match waves {
            Ok(waves) => waves,
            Err(DrawError::Skip(reason)) => {
                if let Some(detail) = detail.filter(|_| self.verbose) {
                    self.report_class(
                        format!("gs ctx={ctx} {reason} {detail}"),
                        format!("GS refusal ctx={ctx} reason={reason} detail={detail}"),
                    );
                }
                return skip(reason);
            }
            Err(e) => return Err(e),
        };
        if let Some(limit) = layer_limit {
            let mut detail = None;
            let checked = check_layers(
                maps,
                backing,
                ctx,
                &copy_regs,
                &probe,
                &waves,
                limit,
                &mut detail,
            );
            if let Err(DrawError::Skip(reason)) = checked {
                if let Some(detail) = detail.filter(|_| self.verbose) {
                    self.report_class(
                        format!("gs layer ctx={ctx} {reason} {detail}"),
                        format!("GS layer refusal ctx={ctx} reason={reason} detail={detail}"),
                    );
                }
            }
            checked?;
            // Host refusals of the layered route before the first ring replay.
            if self.gpu.is_none() {
                self.gpu = Some(self.create_gpu()?);
            }
            let gpu = self.gpu.as_ref().expect("created above");
            if !gpu.supports_layer_output() {
                return skip("skipped_host_shader_output_layer");
            }
            if colour::mrt_attachments(&probe).any(|t| t.slices().1 > gpu.max_colour_layers()) {
                return skip("skipped_host_colour_attachment_layers");
            }
        }
        // Every static and CPU-side refusal of the GS draw is behind; expand the
        // copy draws' fast-cleared targets under the copy draw's own rules before
        // the first ring store. Layered draws never get here with FAST_CLEAR
        // (layer_limit).
        self.expand_before_draw(maps, backing, ctx, &copy_regs, &probe)?;
        let batching = self.batching;
        self.batching = false;
        let result = (|| {
            for wave in waves {
                replay_stores(maps, &mut *backing, ctx, &wave.stores)?;
                if wave.vertices.is_empty() {
                    continue;
                }
                let count = u32::try_from(wave.vertices.len())
                    .map_err(|_| DrawError::Skip("skipped_gs_output_budget"))?;
                let copy = state::derive(&copy_regs, &packets, copy_packet(count));
                let bytes: Arc<[u8]> = wave.vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
                self.gs_geometry = Some(Arc::new(geometry::Geometry {
                    vertices: wave.vertices,
                    bytes,
                }));
                self.gs_layered = layered;
                let mut outcome = self.run(maps, backing, ctx, &copy_regs, &copy);
                if matches!(outcome, Err(DrawError::Skip("retry_resident_feedback"))) {
                    self.feedback_retries += 1;
                    outcome = self
                        .flush_for("shader_feedback", maps, backing)
                        .map_err(DrawError::Fault)
                        .and_then(|()| self.run(maps, backing, ctx, &copy_regs, &copy));
                }
                self.gs_geometry = None;
                self.gs_layered = false;
                outcome?;
                self.flush_for("gs_wave", maps, backing)?;
            }
            Ok(())
        })();
        self.gs_geometry = None;
        self.gs_layered = false;
        self.batching = batching;
        result
    }
}

/// The layers a layered copy draw may select: the smallest slice count of the views of
/// the attached targets (`CB_COLOR*_VIEW`). Static refusals of the layered route come
/// first, before any CPU wave runs.
pub(super) fn layer_limit(d: &DrawState) -> Result<u32, DrawError> {
    // Array depth attachments are not modelled.
    if resolve_depth(d)?.is_some() {
        return skip("skipped_gs_layer_depth");
    }
    // More than four parameters may need the stored-corner route, which runs the VS
    // on the vertex prepass; Layer is written by the direct VS only.
    if d.io.ps_inputs() > 4 {
        return skip("skipped_gs_layer_vertex_route");
    }
    // The CMASK expansion (colour_block::expand_before_draw) resolves one slice:
    // `Cmask` models a single slice, and the CMASK slice stride of slices past the
    // first is not settled (CMASK_SLICE.TILE_MAX admits the legacy Mesa, corrected
    // Mesa and AddrLib paddings, which agree only for one slice). A fast-cleared
    // target of a layered draw is refused here, before any memory access.
    if d.targets
        .iter()
        .any(|t| fields::cb_color0_info::FAST_CLEAR.is_set(t.info))
    {
        return skip("skipped_gs_layer_fast_clear");
    }
    colour::mrt_attachments(d)
        .map(|t| t.slices().1)
        .min()
        .ok_or(DrawError::Skip("skipped_mrt_no_written_target"))
}

/// Run the copy shader of every wave on the CPU and check each triangle's layer
/// (`gs::check_primitive_layers`), before any wave's stores are replayed. One journal
/// accumulates every wave's ES/GS stores in order, so wave `k` reads exactly the bytes
/// its host copy draw will: guest memory after the flush plus the stores of waves
/// `1..=k`. It is dropped, never committed. The only other writes before copy draw `k`
/// are the attachments of copy draws `1..k`; reading them is refused
/// (`skipped_gs_layer_copy_reads_target`).
#[allow(clippy::too_many_arguments)]
fn check_layers(
    maps: &Mappings,
    backing: &mut impl Backing,
    ctx: u32,
    copy_regs: &opgpu_pm4::ShadowRegs,
    probe: &DrawState,
    waves: &[gs::GsWave],
    limit: u32,
    detail: &mut Option<String>,
) -> Result<(), DrawError> {
    let mut copy = gs::CopyLayers::prepare(maps, &*backing, ctx, copy_regs, probe, 0, detail)?;
    // The journal's distinct-byte and I/O budgets fault; stay inside both by name.
    let stored: usize = waves
        .iter()
        .flat_map(|w| &w.stores)
        .map(|(_, bytes)| bytes.len())
        .sum();
    if stored > crate::compute::MAX_DIRTY {
        return skip("skipped_gs_layer_overlay_budget");
    }
    let mut budget = crate::compute::MAX_IO - stored;
    let mut reads = Vec::new();
    {
        let mut journal = Transaction::new(maps, &mut *backing, ctx, 0);
        for wave in waves {
            // The run() route caches large vertex lists on the prepass (no Layer).
            if wave.vertices.len() >= 4096 {
                return skip("skipped_gs_layer_vertex_route");
            }
            for (va, bytes) in &wave.stores {
                if journal.write(*va, bytes).is_err() {
                    return Err(DrawError::Fault(journal.take_fault().unwrap_or_else(
                        || Fault::packet(0, "GS layer journal write failed"),
                    )));
                }
            }
            if wave.vertices.is_empty() {
                continue;
            }
            let mut ids = wave.vertices.clone();
            ids.sort_unstable();
            ids.dedup();
            let layers = copy.layers(&mut journal, &mut budget, &mut reads, &ids);
            if let Some(why) = copy.detail.take() {
                *detail = Some(why);
            }
            let layers = layers?;
            gs::check_primitive_layers(
                &wave.vertices,
                |v| layers[ids.binary_search(&v).expect("every id ran")],
                limit,
            )?;
        }
    }
    let targets = colour::mrt_attachments(probe)
        .map(|t| {
            opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), t)
                .map_err(|_| DrawError::Skip("skipped_target_layout"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Every slice of every view on distinct backing bytes: the run() check, here
    // before any ring replay. Slices publish whole, so two aliased slices would not
    // keep primitive order between them.
    let surfaces: Vec<_> = targets.iter().collect();
    if residency::attachments_overlap(maps, ctx, &surfaces, None, probe, None).unwrap_or(true) {
        return skip("skipped_mrt_target_overlap");
    }
    if reads_overlap_targets(maps, ctx, &targets, reads)? {
        return skip("skipped_gs_layer_copy_reads_target");
    }
    Ok(())
}

/// Whether any guest range the CPU copy-shader runs read shares backing bytes with an
/// attached target (every slice of its view), through any MAP alias.
fn reads_overlap_targets(
    maps: &Mappings,
    ctx: u32,
    surfaces: &[opgpu_surface::resolve::Resolved],
    mut reads: Vec<(u64, u64)>,
) -> Result<bool, DrawError> {
    reads.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (lo, hi) in reads {
        match merged.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    let mut targets = Vec::new();
    for surface in surfaces {
        targets.extend(maps.read_segments(ctx, surface.base, surface.bytes as usize)?);
    }
    for (lo, hi) in merged {
        for (id, off, n) in maps.read_segments(ctx, lo, (hi - lo) as usize)? {
            let end = off + n as u64;
            if targets
                .iter()
                .any(|&(t, o, m)| t == id && o < end && off < o + m as u64)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The copy draw's registers: the GS draw's state with only the VS (copy shader) and
/// PS stages, drawing a triangle list.
fn copy_state(
    regs: &opgpu_pm4::ShadowRegs,
) -> Result<(opgpu_pm4::ShadowRegs, PacketState), DrawError> {
    let mut copy = regs.clone();
    for (r, v) in [(reg::VGT_SHADER_STAGES_EN, 0), (reg::VGT_PRIMITIVE_TYPE, 4)] {
        copy.write(r, [v])
            .map_err(|_| DrawError::Skip("skipped_gs_copy_state"))?;
    }
    let packets = PacketState {
        num_instances: Some(1),
        ..PacketState::default()
    };
    Ok((copy, packets))
}

fn copy_packet(count: u32) -> DrawPacket {
    DrawPacket {
        kind: DrawKind::Auto,
        count,
        initiator: 2,
        predicate: false,
    }
}

/// Write one wave's ES and GS stores, in order, as one checked commit.
fn replay_stores<B: Backing>(
    maps: &Mappings,
    backing: &mut B,
    ctx: u32,
    stores: &[(u64, Vec<u8>)],
) -> Result<(), DrawError> {
    let mut txn = Transaction::new(maps, backing, ctx, 0);
    for (va, bytes) in stores {
        if txn.write(*va, bytes).is_err() {
            return Err(DrawError::Fault(
                txn.take_fault()
                    .unwrap_or_else(|| Fault::packet(0, "GS ring replay failed")),
            ));
        }
    }
    txn.commit().map_err(DrawError::Fault)
}
