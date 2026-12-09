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
        // Layered copy draws need ordered writes across physical aliases and a
        // cumulative ring view; per-slice splitting does not provide either.
        if fields::pa_cl_vs_out_cntl::USE_VTX_RENDER_TARGET_INDX.is_set(d.raster.vs_out_cntl) {
            return skip("skipped_gs_layer");
        }
        let cfg = gs::config(regs, d)?;
        // The draw path assembles triangle lists only.
        if cfg.output != Output::TriangleStrip {
            return skip("skipped_gs_copy_output_prim");
        }
        let (copy_regs, packets) = copy_state(regs)?;
        let probe = state::derive(&copy_regs, &packets, copy_packet(3));
        // Fixed-function refusals before any CPU wave runs.
        validate_state(&copy_regs, &probe)?;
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
                let mut outcome = self.run(maps, backing, ctx, &copy_regs, &copy);
                if matches!(outcome, Err(DrawError::Skip("retry_resident_feedback"))) {
                    self.feedback_retries += 1;
                    outcome = self
                        .flush_for("shader_feedback", maps, backing)
                        .map_err(DrawError::Fault)
                        .and_then(|()| self.run(maps, backing, ctx, &copy_regs, &copy));
                }
                self.gs_geometry = None;
                outcome?;
                self.flush_for("gs_wave", maps, backing)?;
            }
            Ok(())
        })();
        self.gs_geometry = None;
        self.batching = batching;
        result
    }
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
