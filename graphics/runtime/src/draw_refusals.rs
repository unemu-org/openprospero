// SPDX-License-Identifier: BSD-2-Clause
//! Compact admission diagnostics, independent of verbose state inventories.
use opgpu_drawstate::{
    descriptor::ImageRsrc,
    regs::{fields, reg},
    state::{DrawKind, DrawState, Stage},
};
use opgpu_pm4::ShadowRegs;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Summaries {
    // Lifetime counts: batch boundaries must not restart the signature limiter.
    signatures: BTreeMap<String, u64>,
    batch: BTreeMap<u32, BTreeMap<&'static str, u64>>,
}
impl Summaries {
    fn occurrence(&mut self, signature: &str) -> Option<u64> {
        let count = self.signatures.entry(signature.to_owned()).or_default();
        *count += 1;
        (*count == 1 || *count % 1000 == 0).then_some(*count)
    }
    pub(super) fn report(&mut self, signature: String) {
        if let Some(count) = self.occurrence(&signature) {
            eprintln!("opgpu: {signature} occurrences={count}");
        }
    }
    pub(super) fn record_refusal(&mut self, ctx: u32, reason: &'static str) {
        *self
            .batch
            .entry(ctx)
            .or_default()
            .entry(reason)
            .or_default() += 1;
    }
    pub(super) fn end_batch(&mut self) {
        for (ctx, reasons) in std::mem::take(&mut self.batch) {
            eprintln!("opgpu: draw refusal batch ctx={ctx} refusals={reasons:?}");
        }
    }
}

pub(super) fn draw_signature(
    ctx: u32,
    reason: &str,
    regs: &ShadowRegs,
    d: &DrawState,
) -> Option<String> {
    let mut signature = format!("draw refusal ctx={ctx} reason={reason}");
    if matches!(
        reason,
        "skipped_draw_class" | "skipped_geometry_resource_budget"
    ) {
        // Addresses/offsets in DrawKind do not decide this admission gate.
        let kind = match d.draw.kind {
            DrawKind::Auto => "auto",
            DrawKind::Index2 { .. } => "index2",
            DrawKind::IndexOffset2 { .. } => "offset2",
            DrawKind::Indirect { indexed: false, .. } => "indirect",
            DrawKind::Indirect { indexed: true, .. } => "index_indirect",
        };
        signature.push_str(&format!(
            " kind={kind} initiator={:#x} count={} instances={} primitive_type={} predicate={}",
            d.draw.initiator, d.draw.count, d.draw.instances, d.primitive_type, d.draw.predicate,
        ));
    } else if reason.starts_with("skipped_blend_")
        || matches!(
            reason,
            "skipped_target_format_or_blend"
                | "skipped_multiple_colour_targets"
                | "skipped_CB_COLOR0_INFO_ENDIAN"
                | "skipped_CB_COLOR0_INFO_ROUND_MODE"
                | "skipped_CB_COLOR0_INFO_BLEND_OPT"
        )
    {
        signature.push_str(&format!(" targets={}", d.targets.len()));
        for t in &d.targets {
            signature.push_str(&format!(
                " [slot={} format={} number_type={} comp_swap={} slices={:?} info={:#010x} blend={:#010x}]",
                t.slot, t.format(), t.number_type(), t.comp_swap(), t.slices(), t.info, t.blend,
            ));
        }
        signature.push_str(&format!(" color_control={:#010x}", d.blend.color_control));
    } else if reason.starts_with("skipped_depth_")
        || reason.starts_with("skipped_htile_")
        || reason.starts_with("skipped_stencil_")
        || reason == "skipped_missing_depth_target_state"
    {
        signature.push_str(&format!(
            " depth_control={:#010x} render_control={:#010x}",
            d.depth.depth_control, d.depth.render_control,
        ));
        if reason.contains("clear") || reason == "skipped_depth_render_control" {
            signature.push_str(&format!(
                " depth_clear={:#010x} stencil_clear={:#010x} render_override={:#010x} render_override2={:#010x} shader_control={:#010x}",
                d.depth.depth_clear.to_bits(), d.depth.stencil_clear,
                regs.get(0xa003).unwrap_or(0), regs.get(0xa004).unwrap_or(0), d.depth.shader_control,
            ));
        }
        if reason.starts_with("skipped_stencil_") {
            signature.push_str(&format!(
                " stencil_control={:#010x} stencil_ref_mask={:#010x} stencil_ref_mask_bf={:#010x}",
                d.depth.stencil_control, d.depth.stencil_ref_mask, d.depth.stencil_ref_mask_bf
            ));
        }
        if let Some(t) = d.depth.target {
            signature.push_str(&format!(
                " target=present z_format={} stencil_format={} slices={:?} z_read_write_equal={} stencil_read_write_equal={}",
                t.z_format(), t.stencil_format(), t.slices(),
                t.z_read_base == t.z_write_base, t.stencil_read_base == t.stencil_write_base,
            ));
            if reason.contains("htile")
                || reason.contains("metadata")
                || reason.contains("budget")
                || reason.contains("extent")
            {
                let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
                signature.push_str(&format!(
                    " z_info={:#010x} stencil_info={:#010x} depth_size={:#010x} depth_slice={:#010x} htile={} htile_base={:#x} htile_surface={:#010x}",
                    t.z_info, t.stencil_info, t.size, t.slice, t.htile(),
                    u64::from(t.htile_base) << 8, regs.get(reg::DB_HTILE_SURFACE).unwrap_or(0),
                ));
                for (name, result) in [
                    ("z", opgpu_surface::resolve::depth_plane(&tables, &t)),
                    ("s", opgpu_surface::resolve::stencil_plane(&tables, &t)),
                ] {
                    match result {
                        Ok(surface) => signature.push_str(&format!(
                            " {name}_bytes={} {name}_pitch={} {name}_height={} {name}_metadata={:?} {name}_over_128mib={} {name}_budget_bytes={} {name}_over_budget={}",
                            surface.bytes, surface.levels[0].pitch, surface.levels[0].height,
                            surface.metadata, surface.bytes > 128 * 1024 * 1024,
                            super::DEPTH_PLANE_BUDGET, surface.bytes > super::DEPTH_PLANE_BUDGET,
                        )),
                        Err(error) => signature.push_str(&format!(" {name}_resolve={error:?}")),
                    }
                }
                if let Ok(surface) = opgpu_surface::resolve::depth_plane(&tables, &t) {
                    signature.push_str(&format!(
                        " scratch_bytes={}",
                        u64::from(surface.levels[0].pitch)
                            * u64::from(surface.levels[0].height)
                            * 4
                    ));
                }
            }
        } else {
            // A missing target is distinct from an absent register or format 0.
            signature.push_str(&format!(
                " target=none z_format={:?} stencil_format={:?} slices={:?} z_read_write_equal={:?} stencil_read_write_equal={:?}",
                regs.get(reg::DB_Z_INFO).map(|v| fields::db_z_info::FORMAT.get(v)),
                regs.get(reg::DB_STENCIL_INFO).map(|v| fields::db_stencil_info::FORMAT.get(v)),
                regs.get(reg::DB_DEPTH_VIEW).map(|v| {
                    let first = fields::db_depth_view::SLICE_START.get(v);
                    (first, fields::db_depth_view::SLICE_MAX.get(v).saturating_sub(first) + 1)
                }),
                regs.get(reg::DB_Z_READ_BASE).zip(regs.get(reg::DB_Z_WRITE_BASE)).map(|(r, w)| r == w),
                regs.get(reg::DB_STENCIL_READ_BASE).zip(regs.get(reg::DB_STENCIL_WRITE_BASE)).map(|(r, w)| r == w),
            ));
        }
    } else if reason.starts_with("skipped_PA_SU_VTX_CNTL") {
        signature.push_str(&format!(" vtx_cntl={:?}", regs.get(0xa2f9)));
        if let Some(v) = regs.get(0xa2f9) {
            signature.push_str(&format!(
                " raw={v:#010x} pix_center={} round_mode={} quant_mode={}",
                v & 1,
                (v >> 1) & 3,
                (v >> 3) & 7
            ));
        }
    } else {
        return None;
    }
    Some(signature)
}

pub(super) fn image_signature(
    ctx: u32,
    stage: Stage,
    va: u64,
    reason: &str,
    t: ImageRsrc,
    words: usize,
    site: usize,
    sampler: Option<[u32; 4]>,
) -> String {
    let hex = |raw: &[u32]| {
        raw.iter()
            .map(|w| format!("{w:#010x}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let sampler = sampler.map_or_else(
        || "unresolved_or_unused".into(),
        |raw| format!("[{}]", hex(&raw)),
    );
    format!(
        "image admission ctx={ctx} stage={stage:?} va={va:#x} reason={reason} DATA_FORMAT={} NUM_FORMAT={} tiling_index={} dimensions={}x{}x{} type={} descriptor_words={words} site_dw={site:#x} T#=[{}] S#={sampler}",
        t.data_format(), t.num_format(), t.tiling_index(), t.width(), t.height(), t.depth(), t.rsrc_type(),
        hex(&t.0[..words]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_counts_are_independent_and_survive_batch_boundaries() {
        let mut summaries = Summaries::default();
        assert_eq!(summaries.occurrence("ctx=3 reason=a"), Some(1));
        for _ in 2..1000 {
            assert_eq!(summaries.occurrence("ctx=3 reason=a"), None);
        }
        assert_eq!(summaries.occurrence("ctx=3 reason=a"), Some(1000));
        assert_eq!(summaries.occurrence("ctx=4 reason=a"), Some(1));
        summaries.record_refusal(3, "a");
        summaries.record_refusal(3, "a");
        summaries.record_refusal(3, "b");
        summaries.record_refusal(4, "a");
        assert_eq!(summaries.batch[&3], BTreeMap::from([("a", 2), ("b", 1)]));
        assert_eq!(summaries.batch[&4], BTreeMap::from([("a", 1)]));
        summaries.end_batch();
        assert!(summaries.batch.is_empty());
        for _ in 1001..2000 {
            assert_eq!(summaries.occurrence("ctx=3 reason=a"), None);
        }
        assert_eq!(summaries.occurrence("ctx=3 reason=a"), Some(2000));
    }

    #[test]
    fn image_signature_includes_rejected_format_and_shape() {
        let t = ImageRsrc([
            123,
            (35 << 20) | (4 << 26),
            63 | (31 << 14),
            (13 << 20) | (9 << 28),
            2,
            0,
            0,
            0,
        ]);
        let signature = image_signature(
            3,
            Stage::Ps,
            0x400,
            "image packed, compressed or invalid DATA_FORMAT",
            t,
            8,
            0x20,
            Some([0x12345678, 0x9abcdef0, 0x00a00000, 0x80000000]),
        );
        assert!(signature.starts_with("image admission ctx=3 stage=Ps va=0x400 reason=image packed, compressed or invalid DATA_FORMAT DATA_FORMAT=35 NUM_FORMAT=4 tiling_index=13 dimensions=64x32x3 type=9 descriptor_words=8 site_dw=0x20"));
        assert!(signature.contains("T#=[0x0000007b,0x12300000,0x0007c03f,0x90d00000,0x00000002,0x00000000,0x00000000,0x00000000]"));
        assert!(signature.contains("S#=[0x12345678,0x9abcdef0,0x00a00000,0x80000000]"));
        assert!(!signature.contains('\n'));
        let short = image_signature(3, Stage::Ps, 0x400, "bad", t, 4, 0x40, None);
        assert!(short
            .contains("T#=[0x0000007b,0x12300000,0x0007c03f,0x90d00000] S#=unresolved_or_unused"));
        let mut moved = t;
        moved.0[0] += 1;
        assert_ne!(
            signature,
            image_signature(
                3,
                Stage::Ps,
                0x400,
                "image packed, compressed or invalid DATA_FORMAT",
                moved,
                8,
                0x20,
                Some([0x12345678, 0x9abcdef0, 0x00a00000, 0x80000000]),
            )
        );
    }
}
