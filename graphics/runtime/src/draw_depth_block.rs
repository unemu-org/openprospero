// SPDX-License-Identifier: BSD-2-Clause
//! DB block operations: draws whose `DB_RENDER_CONTROL` sets
//! DEPTH_COMPRESS_DISABLE and/or STENCIL_COMPRESS_DISABLE. The DB then
//! decompresses its own bound depth/stencil surface in place, so the surface
//! can be sampled; the pixel shader is null and no colour is written. GNM's
//! `DecompressDepth` pass (S35 ln10, Little Nightmares) is a RECTLIST with a
//! null PS, CB_TARGET_MASK 0, CB mode 0, DB_DEPTH_CONTROL 0 and
//! DB_RENDER_CONTROL 0x60.
//! READ: Mesa radeonsi gfx/si_blit.c `si_blit_decompress_zs_planes_in_place`
//! (sets `db_flush_depth_inplace` / `db_flush_stencil_inplace`, draws
//! `util_blitter_custom_depth_stencil` with `custom_dsa_flush`, an all-zero
//! DSA state, i.e. every test off) and si_state.c DB render state (exactly
//! these two bits); radv meta/radv_meta_decompress.c (the same pass with
//! depth/stencil tests disabled). gfx7.json DB_RENDER_CONTROL fields:
//! STENCIL_COMPRESS_DISABLE [5], DEPTH_COMPRESS_DISABLE [6].
//! https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/gfx/si_blit.c
//! https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/meta/radv_meta_decompress.c
//!
//! The profile is the Z-only HTILE of `draw_htile.rs` (TILE_STENCIL_DISABLE)
//! on a Z_32_FLOAT or Z_16 plane: a uniformly cleared HTILE is materialised
//! (the clear depth, in the plane's format, into every element, then HTILE
//! marked expanded), an expanded one is a no-op, and every other metadata
//! state is a named refusal, never a guess. Stencil has no metadata in this
//! profile, so its decompress is a no-op. A Z_16 clear is admitted only where
//! its UNORM code does not depend on rounding (`htile::Layout::clear_bits`).
use super::*;
#[cfg(test)]
#[path = "../tests/support/draw_fixture.rs"]
mod fixture;

/// Flush reason: every earlier draw completes and every resident reaches RAM
/// before the DB reads and rewrites the surface (as for DMA_DATA).
const REASON: &str = "db_decompress_in_place";

/// Outcomes of a completed DB block operation (`draw::completed_action`).
pub(super) const COMPLETED: [&str; 4] = [
    REASON,
    "db_decompress_expanded",
    "db_decompress_uncompressed",
    "db_decompress_stencil_uncompressed",
];

/// Whether the draw is an in-place DB decompress. One decoded register field.
pub(super) fn operation(d: &DrawState) -> bool {
    use fields::db_render_control as r;
    d.depth.render_control & (r::DEPTH_COMPRESS_DISABLE.mask() | r::STENCIL_COMPRESS_DISABLE.mask())
        != 0
}

/// Registers needed to validate the operation; absent ones refuse it.
const STATE: [u32; 13] = [
    reg::SPI_SHADER_PGM_LO_PS,
    reg::SPI_SHADER_PGM_HI_PS,
    reg::DB_RENDER_CONTROL,
    reg::DB_DEPTH_CONTROL,
    reg::DB_Z_INFO,
    reg::DB_STENCIL_INFO,
    reg::DB_DEPTH_INFO,
    reg::DB_Z_READ_BASE,
    reg::DB_Z_WRITE_BASE,
    reg::DB_DEPTH_SIZE,
    reg::DB_DEPTH_SLICE,
    reg::DB_DEPTH_VIEW,
    reg::DB_HTILE_DATA_BASE,
];

/// A validated decompress. No memory access yet.
#[derive(Debug)]
enum Plan {
    /// Nothing is compressed: the DB writes nothing.
    NoOp(&'static str),
    /// Z-only HTILE: expand it into the depth plane.
    Expand {
        layout: htile::Layout,
        plane: opgpu_surface::resolve::Resolved,
    },
}

fn plan(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> Result<Plan, DrawError> {
    use fields::{db_depth_control as dc, db_render_control as rc};
    let decompress = rc::DEPTH_COMPRESS_DISABLE.mask() | rc::STENCIL_COMPRESS_DISABLE.mask();
    // Copy, resummarize and clear enables are other DB operations.
    if d.depth.render_control & !decompress != 0 {
        return skip("skipped_db_decompress_render_control");
    }
    if d.draw.predicate {
        return skip("skipped_db_decompress_predicated");
    }
    if d.stages_en.0 != 0 {
        return skip("skipped_db_decompress_stages");
    }
    // A colour output in the same draw would need the pixel shader.
    if !d.targets.is_empty() {
        return skip("skipped_db_decompress_colour_output");
    }
    if colour_mode_operation(d) {
        return skip("skipped_db_decompress_cb_mode");
    }
    // Mesa's pass runs with every test off; a test would make the DB's
    // writes depend on the rasterized fragments.
    let tests = dc::Z_ENABLE.mask()
        | dc::Z_WRITE_ENABLE.mask()
        | dc::STENCIL_ENABLE.mask()
        | dc::DEPTH_BOUNDS_ENABLE.mask();
    if d.depth.depth_control & tests != 0 {
        return skip("skipped_db_decompress_depth_test");
    }
    if d.missing
        .iter()
        .any(|m| matches!(m, Missing::Reg(r) if STATE.contains(r)))
    {
        return skip("skipped_db_decompress_state_missing");
    }
    // This shortcut never executes shaders. No colour output does not prove
    // that a bound PS is inert: EXEC_ON_NOOP can request UAV side effects.
    // Require a known null address before even the uncompressed no-op paths.
    if !d.null_ps {
        return skip("skipped_db_decompress_pixel_shader");
    }
    let Some(t) = d.depth.target else {
        return skip("skipped_db_decompress_no_target");
    };
    if !t.htile() {
        // No metadata: memory already holds every value.
        return Ok(Plan::NoOp("db_decompress_uncompressed"));
    }
    // Refuses combined Z/S metadata (skipped_htile_combined_z_stencil) and
    // every layout outside the Z-only profile.
    let layout = htile::Layout::resolve_target(regs, &t)?;
    if d.depth.render_control & rc::DEPTH_COMPRESS_DISABLE.mask() == 0 {
        // Z-only HTILE leaves stencil uncompressed.
        return Ok(Plan::NoOp("db_decompress_stencil_uncompressed"));
    }
    if !db_render_override_inert(regs) {
        return skip("skipped_db_decompress_render_override");
    }
    if fields::db_depth_view::Z_READ_ONLY.is_set(t.view) {
        return skip("skipped_db_decompress_read_only_view");
    }
    if t.z_read_base != t.z_write_base {
        return skip("skipped_depth_separate_read_write_planes");
    }
    if !t.size_consistent() {
        return skip("skipped_depth_target_slice_size");
    }
    let plane = opgpu_surface::resolve::depth_plane(&Tables::liverpool(RowSize::Kib2), &t)
        .map_err(|_| DrawError::Skip("skipped_depth_target_layout"))?;
    if !(u64::from(t.z_read_base) << 8).is_multiple_of(u64::from(plane.levels[0].base_align)) {
        return skip("skipped_depth_read_base_swizzle");
    }
    validate_depth_storage(&plane, false)?;
    // Z_32_FLOAT or Z_16: the fill word from clear_bits covers either.
    if !matches!(plane.format.element.bytes, 2 | 4) {
        return skip("skipped_db_decompress_element_size");
    }
    Ok(Plan::Expand { layout, plane })
}

/// CB_COLOR_CONTROL.MODE other than CB_DISABLE/CB_NORMAL: a colour-block
/// operation in the same draw.
fn colour_mode_operation(d: &DrawState) -> bool {
    d.blend.mode() > opgpu_drawstate::regs::enums::cbmode::CB_NORMAL
}

impl DrawEngine {
    /// Execute an in-place DB decompress. It never reads a shader program and
    /// is never queued as a draw: it completes here, in packet order, or is a
    /// named refusal.
    pub(super) fn depth_block(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        d: &DrawState,
    ) -> Result<&'static str, DrawError> {
        if d.draw.count == 0 || d.draw.instances == 0 {
            return skip("skipped_empty_draw");
        }
        let (layout, plane) = match plan(regs, d)? {
            Plan::NoOp(action) => return Ok(action),
            Plan::Expand { layout, plane } => (layout, plane),
        };
        // Metadata and pixels sharing physical bytes have no DB interpretation.
        let metadata = maps.read_aliases(ctx, layout.base, layout.bytes)?;
        let pixels = maps.read_aliases(ctx, plane.base, plane.bytes as usize)?;
        if metadata
            .iter()
            .any(|&(a, b)| pixels.iter().any(|&(lo, hi)| a < hi && lo < b))
        {
            return skip("skipped_htile_plane_alias");
        }
        // Queued draws and GPU-owned residents of this surface publish their
        // planes and expanded metadata first; the HTILE read below then sees
        // the surface's current state.
        self.flush_for(REASON, maps, backing)?;
        let mut htile = vec![0; layout.bytes];
        maps.read(backing, ctx, layout.base, &mut htile)?;
        if !htile::uniform_clear(&htile)? {
            // Every tile already holds its depth: the DB writes nothing.
            return Ok("db_decompress_expanded");
        }
        let clear = layout.clear_bits()?;
        // Permissions of both destinations before any write.
        maps.check_write(backing, ctx, plane.base, plane.bytes as usize)?;
        maps.check_write(backing, ctx, layout.base, layout.bytes)?;
        // Every tile reads as the clear value, so every element of the
        // (single-slice, padded) plane becomes it; tiling is then immaterial.
        // ASSUMED: as for the CB elimination, a tile the rectangle would not
        // cover keeps its logical value: memory now holds the clear depth and
        // the tag says the memory is valid.
        const CHUNK: usize = 1 << 22;
        let total = plane.bytes as usize;
        let chunk = clear.to_le_bytes().repeat(CHUNK.min(total) / 4);
        let mut at = 0;
        while at < total {
            let n = chunk.len().min(total - at);
            maps.write(backing, ctx, plane.base + at as u64, &chunk[..n])?;
            at += n;
        }
        // Then the tags, in the expanded encoding draw_htile publishes.
        maps.write(
            backing,
            ctx,
            layout.base,
            &htile::EXPANDED.to_le_bytes().repeat(layout.bytes / 4),
        )?;
        self.host.target_written_bytes += (total + layout.bytes) as u64;
        Ok("db_decompress_in_place")
    }
}

#[cfg(test)]
mod tests {
    use super::fixture;
    use super::*;
    use crate::{Map, PageImages, Runtime, GPU_READ, GPU_WRITE};

    /// DB_RENDER_OVERRIDE (gfx7.json 0x2800C); the generated `reg` list names
    /// only registers the draw state derives.
    const DB_RENDER_OVERRIDE: u32 = 0xa003;

    const PLANE: u64 = 0x1_0400_0000;
    const PLANE_ID: u32 = 300;
    const HTILE: u64 = 0x1_0300_0000;
    const HTILE_ID: u32 = 301;
    // 2048x1152 Z32 in tile index 0 (the draw_htile profile): 9 MiB plane,
    // 512x512-aligned HTILE of 196608 bytes.
    const PLANE_BYTES: usize = 9437184;
    const HTILE_BYTES: usize = 196608;
    const STALE: u8 = 0xa5;
    // Mesa HTILE_Z_CLEAR_REG(.75): ZMASK 0, MINZ = MAXZ = round(.75 * 0x3fff).
    const CLEAR_WORD: u32 = (0x2fff << 4) | (0x2fff << 18);

    struct Case {
        runtime: Runtime,
        pages: PageImages,
        regs: opgpu_pm4::ShadowRegs,
        packets: PacketState,
        packet: DrawPacket,
    }

    fn put(regs: &mut opgpu_pm4::ShadowRegs, r: u32, v: u32) {
        regs.write(r, [v]).unwrap();
    }

    /// The fixture's rectangle draw turned into Little Nightmares'
    /// `DecompressDepth`: null PS, no colour, DB tests off, 0x60.
    fn case(htile_word: u32, htile_attr: u32) -> Case {
        case_with(htile_word, htile_attr, true)
    }

    fn case_with(htile_word: u32, htile_attr: u32, clear_register: bool) -> Case {
        case_format(htile_word, htile_attr, clear_register.then_some(0.75), 3)
    }

    /// `z_format` 3 (Z_32_FLOAT) or 1 (Z_16, S35 ln19 shadow maps).
    fn case_format(htile_word: u32, htile_attr: u32, clear: Option<f32>, z_format: u32) -> Case {
        let (mut runtime, mut pages, snapshots) =
            crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
        let (mut regs, packets, packet) = snapshots[0].clone();
        let tables = Tables::liverpool(RowSize::Kib2);
        let tiling = opgpu_tiling::Layout::new(
            &tables,
            opgpu_tiling::Surface {
                tile_index: 0,
                element_bytes: if z_format == 1 { 2 } else { 4 },
                pitch: 2048,
                height: 1152,
            },
        )
        .unwrap();
        let b = tiling.macro_geometry().unwrap().banks;
        for (r, v) in [
            (reg::CB_TARGET_MASK, 0),
            (reg::CB_COLOR_CONTROL, 0x00cc_0000),
            (reg::SPI_SHADER_PGM_LO_PS, 0),
            (reg::SPI_SHADER_PGM_HI_PS, 0),
            (reg::DB_RENDER_CONTROL, 0x60),
            (reg::DB_DEPTH_CONTROL, 0),
            (reg::DB_Z_INFO, 0xa000_0000 | z_format),
            // Z_16: the ln19 shadow maps have no stencil plane.
            (
                reg::DB_STENCIL_INFO,
                if z_format == 1 {
                    0x2000_0000
                } else {
                    0x2000_0001
                },
            ),
            (
                reg::DB_DEPTH_INFO,
                0xc40
                    | b.bank_width.trailing_zeros() << 13
                    | b.bank_height.trailing_zeros() << 15
                    | b.macro_aspect.trailing_zeros() << 17
                    | (b.banks.trailing_zeros() - 1) << 19,
            ),
            (reg::DB_Z_READ_BASE, (PLANE >> 8) as u32),
            (reg::DB_Z_WRITE_BASE, (PLANE >> 8) as u32),
            // Declared, never accessed: stencil has no metadata here.
            (reg::DB_STENCIL_READ_BASE, 0xdead_0001),
            (reg::DB_STENCIL_WRITE_BASE, 0xbeef_0001),
            (reg::DB_DEPTH_SIZE, 0x478ff),
            (reg::DB_DEPTH_SLICE, 0x8fff),
            (reg::DB_DEPTH_VIEW, 0),
            (reg::DB_HTILE_DATA_BASE, (HTILE >> 8) as u32),
            (reg::DB_HTILE_SURFACE, 8),
        ] {
            put(&mut regs, r, v);
        }
        if let Some(clear) = clear {
            put(&mut regs, reg::DB_DEPTH_CLEAR, clear.to_bits());
        }
        for (id, va, bytes, attr) in [
            (
                PLANE_ID,
                PLANE,
                vec![STALE; PLANE_BYTES],
                GPU_READ | GPU_WRITE,
            ),
            (
                HTILE_ID,
                HTILE,
                htile_word.to_le_bytes().repeat(HTILE_BYTES / 4),
                htile_attr,
            ),
        ] {
            runtime
                .device
                .mappings
                .map(
                    fixture::CTX,
                    Map {
                        va,
                        size: bytes.len() as u64,
                        attr,
                        backing: id,
                        backing_offset: 0,
                    },
                )
                .unwrap();
            pages.insert(id, 0, bytes).unwrap();
        }
        Case {
            runtime,
            pages,
            regs,
            packets,
            packet,
        }
    }

    fn execute(engine: &mut DrawEngine, c: &mut Case) -> Result<&'static str, Fault> {
        engine.execute(
            &c.runtime.device.mappings,
            &mut c.pages,
            fixture::CTX,
            &c.regs,
            &c.packets,
            c.packet,
        )
    }

    fn read(c: &Case, va: u64, n: usize) -> Vec<u8> {
        let mut bytes = vec![0; n];
        c.runtime
            .device
            .mappings
            .read(&c.pages, fixture::CTX, va, &mut bytes)
            .unwrap();
        bytes
    }

    fn overwrite(c: &mut Case, va: u64, bytes: &[u8]) {
        c.runtime
            .device
            .mappings
            .write(&mut c.pages, fixture::CTX, va, bytes)
            .unwrap();
    }

    fn untouched(c: &Case, htile_word: u32) {
        assert!(read(c, PLANE, PLANE_BYTES).iter().all(|&b| b == STALE));
        assert_eq!(
            read(c, HTILE, HTILE_BYTES),
            htile_word.to_le_bytes().repeat(HTILE_BYTES / 4)
        );
    }

    #[test]
    fn decompress_is_classified_by_render_control_alone() {
        let c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
        let mut d = state::derive(&c.regs, &c.packets, c.packet);
        assert!(operation(&d));
        for (control, op) in [
            (0x20, true),
            (0x40, true),
            (0, false),
            (3, false),
            (0x10, false),
        ] {
            d.depth.render_control = control;
            assert_eq!(operation(&d), op, "{control:#x}");
        }
    }

    #[test]
    fn uniform_clear_is_materialised_and_marked_expanded() {
        let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
        let mut engine = DrawEngine::default();
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "db_decompress_in_place"
        );
        assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
        assert!(engine.gpu.is_none(), "a DB block operation needs no Vulkan");
        assert_eq!(
            read(&c, PLANE, PLANE_BYTES),
            0.75f32.to_le_bytes().repeat(PLANE_BYTES / 4)
        );
        assert_eq!(
            read(&c, HTILE, HTILE_BYTES),
            htile::EXPANDED.to_le_bytes().repeat(HTILE_BYTES / 4)
        );
        // A second decompress finds the surface expanded and writes nothing.
        overwrite(&mut c, PLANE, &vec![STALE; PLANE_BYTES]);
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "db_decompress_expanded"
        );
        untouched(&c, htile::EXPANDED);
    }

    #[test]
    fn z16_uniform_clear_is_materialised_as_unorm16_or_refused_by_name() {
        // Little Nightmares' Z_16 shadow maps (S35 ln19): DB_Z_INFO 0xa0000001,
        // DB_STENCIL_INFO 0x20000000 (Z-only HTILE), DB_HTILE_SURFACE 8.
        const Z16_BYTES: usize = PLANE_BYTES / 2;
        for (clear, pixel) in [(1.0f32, 0xffffu16), (0.0, 0)] {
            let mut c = case_format(CLEAR_WORD, GPU_READ | GPU_WRITE, Some(clear), 1);
            let mut engine = DrawEngine::default();
            assert_eq!(
                execute(&mut engine, &mut c).unwrap(),
                "db_decompress_in_place",
                "{clear}"
            );
            assert!(engine.refusals.is_empty(), "{:?}", engine.refusals);
            assert_eq!(
                read(&c, PLANE, Z16_BYTES),
                pixel.to_le_bytes().repeat(Z16_BYTES / 2)
            );
            // Bytes past the Z_16 plane belong to nothing the DB writes.
            assert!(read(&c, PLANE, PLANE_BYTES)[Z16_BYTES..]
                .iter()
                .all(|&b| b == STALE));
            assert_eq!(
                read(&c, HTILE, HTILE_BYTES),
                htile::EXPANDED.to_le_bytes().repeat(HTILE_BYTES / 4)
            );
            // The next decompress of the same surface is a no-op.
            overwrite(&mut c, PLANE, &vec![STALE; PLANE_BYTES]);
            assert_eq!(
                execute(&mut engine, &mut c).unwrap(),
                "db_decompress_expanded"
            );
            untouched(&c, htile::EXPANDED);
        }
        // 0.75 * 65535 is not an integer: the DB's rounding is unknown.
        for clear in [0.75f32, 0.5, 0.25, 1.0 / 65535.0] {
            let mut c = case_format(CLEAR_WORD, GPU_READ | GPU_WRITE, Some(clear), 1);
            assert_eq!(
                execute(&mut DrawEngine::default(), &mut c).unwrap(),
                "skipped_htile_clear_value_z16_rounding",
                "{clear}"
            );
            untouched(&c, CLEAR_WORD);
        }
        // Expanded Z_16 metadata: memory already holds every depth.
        let mut c = case_format(htile::EXPANDED, GPU_READ | GPU_WRITE, Some(1.0), 1);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "db_decompress_expanded"
        );
        untouched(&c, htile::EXPANDED);
        // Compressed tiles and a missing or out-of-range clear register keep
        // the Z_32 names.
        for (word, clear, reason) in [
            (0x5, Some(1.0), "skipped_htile_compressed_zmask"),
            (CLEAR_WORD, None, "skipped_htile_clear_register_missing"),
            (CLEAR_WORD, Some(1.5), "skipped_htile_clear_value_range"),
            (CLEAR_WORD, Some(-0.0), "db_decompress_in_place"),
        ] {
            let mut c = case_format(word, GPU_READ | GPU_WRITE, clear, 1);
            let action = execute(&mut DrawEngine::default(), &mut c).unwrap();
            assert_eq!(action, reason, "{clear:?}");
            if action != "db_decompress_in_place" {
                untouched(&c, word);
            } else {
                // -0.0 is the code 0 under every conversion.
                assert!(read(&c, PLANE, Z16_BYTES).iter().all(|&b| b == 0));
            }
        }
        // Z_16 with combined Z/S metadata keeps its refusal; Z_24 is outside
        // the HTILE profile.
        let mut c = case_format(CLEAR_WORD, GPU_READ | GPU_WRITE, Some(1.0), 1);
        put(&mut c.regs, reg::DB_STENCIL_INFO, 0x0000_0001);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "skipped_htile_combined_z_stencil"
        );
        untouched(&c, CLEAR_WORD);
        let mut c = case_format(CLEAR_WORD, GPU_READ | GPU_WRITE, Some(1.0), 2);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "skipped_htile_layout"
        );
        untouched(&c, CLEAR_WORD);
    }

    #[test]
    fn completed_outcomes_are_not_discovery_skips() {
        for action in COMPLETED {
            assert!(crate::draw::completed_action(action), "{action}");
        }
        for refusal in [
            "skipped_db_decompress_pixel_shader",
            "skipped_htile_clear_value_z16_rounding",
            "skipped_empty_draw",
        ] {
            assert!(!crate::draw::completed_action(refusal), "{refusal}");
        }
        // Every outcome a decompress returns is in the list.
        let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
        let mut engine = DrawEngine::default();
        for _ in 0..2 {
            let action = execute(&mut engine, &mut c).unwrap();
            assert!(crate::draw::completed_action(action), "{action}");
        }
        for (control, z_info) in [(0x60, 0x8000_0003), (0x20, 0xa000_0003)] {
            let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
            put(&mut c.regs, reg::DB_RENDER_CONTROL, control);
            put(&mut c.regs, reg::DB_Z_INFO, z_info);
            let action = execute(&mut DrawEngine::default(), &mut c).unwrap();
            assert!(crate::draw::completed_action(action), "{action}");
        }
    }

    #[test]
    fn non_uniform_metadata_and_state_outside_the_pass_are_named_refusals() {
        // Compressed and mixed metadata are never guessed at.
        let mut c = case(0x5, GPU_READ | GPU_WRITE);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "skipped_htile_compressed_zmask"
        );
        untouched(&c, 0x5);
        let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
        let mut mixed = CLEAR_WORD.to_le_bytes().repeat(HTILE_BYTES / 4);
        mixed[..4].copy_from_slice(&htile::EXPANDED.to_le_bytes());
        overwrite(&mut c, HTILE, &mixed);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "skipped_htile_mixed_clear_expanded"
        );
        assert!(read(&c, PLANE, PLANE_BYTES).iter().all(|&b| b == STALE));
        for (r, v, reason) in [
            (
                reg::DB_RENDER_CONTROL,
                0x70,
                "skipped_db_decompress_render_control",
            ),
            (
                reg::DB_RENDER_CONTROL,
                0x61,
                "skipped_db_decompress_render_control",
            ),
            (
                reg::DB_DEPTH_CONTROL,
                0x2,
                "skipped_db_decompress_depth_test",
            ),
            (
                reg::DB_DEPTH_CONTROL,
                0x1,
                "skipped_db_decompress_depth_test",
            ),
            (
                reg::CB_COLOR_CONTROL,
                0x00cc_0020,
                "skipped_db_decompress_cb_mode",
            ),
            (
                reg::DB_STENCIL_INFO,
                0x0000_0001,
                "skipped_htile_combined_z_stencil",
            ),
            (
                reg::DB_DEPTH_VIEW,
                1 << 24,
                "skipped_db_decompress_read_only_view",
            ),
            (
                reg::DB_Z_WRITE_BASE,
                0x1234,
                "skipped_depth_separate_read_write_planes",
            ),
            (
                DB_RENDER_OVERRIDE,
                3,
                "skipped_db_decompress_render_override",
            ),
            (
                reg::VGT_SHADER_STAGES_EN,
                0xb0,
                "skipped_db_decompress_stages",
            ),
        ] {
            let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
            put(&mut c.regs, r, v);
            assert_eq!(
                execute(&mut DrawEngine::default(), &mut c).unwrap(),
                reason,
                "{r:#x}={v:#x}"
            );
            untouched(&c, CLEAR_WORD);
        }
        // A bound colour target needs the (null) pixel shader.
        let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
        put(&mut c.regs, reg::CB_TARGET_MASK, 0xf);
        put(&mut c.regs, reg::CB_COLOR_CONTROL, 0x00cc_0010);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "skipped_db_decompress_colour_output"
        );
        // Without the clear register a cleared HTILE has no value.
        let mut c = case_with(CLEAR_WORD, GPU_READ | GPU_WRITE, false);
        assert!(c.regs.get(reg::DB_DEPTH_CLEAR).is_none());
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "skipped_htile_clear_register_missing"
        );
        untouched(&c, CLEAR_WORD);
    }

    #[test]
    fn uncompressed_surfaces_are_no_ops() {
        // HTILE disabled: memory already holds every depth.
        let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
        put(&mut c.regs, reg::DB_Z_INFO, 0x8000_0003);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "db_decompress_uncompressed"
        );
        untouched(&c, CLEAR_WORD);
        // Stencil only, with Z-only metadata: stencil is not compressed.
        let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
        put(&mut c.regs, reg::DB_RENDER_CONTROL, 0x20);
        assert_eq!(
            execute(&mut DrawEngine::default(), &mut c).unwrap(),
            "db_decompress_stencil_uncompressed"
        );
        untouched(&c, CLEAR_WORD);
    }

    #[test]
    fn bound_pixel_shader_is_refused_before_any_decompression_or_no_op() {
        // Every shortcut must refuse a bound PS, including an EXEC_ON_NOOP
        // shader whose UAV side effects do not require colour/depth output.
        for (control, z_info, metadata) in [
            (0x40, 0xa000_0003, CLEAR_WORD),
            (0x60, 0xa000_0003, htile::EXPANDED),
            (0x40, 0x8000_0003, CLEAR_WORD),
            (0x20, 0xa000_0003, CLEAR_WORD),
        ] {
            for exec_on_noop in [0, fields::db_shader_control::EXEC_ON_NOOP.mask()] {
                for (lo, hi) in [(0x0100_0041, 0), (0, 1)] {
                    let mut c = case(metadata, GPU_READ | GPU_WRITE);
                    put(&mut c.regs, reg::DB_RENDER_CONTROL, control);
                    put(&mut c.regs, reg::DB_Z_INFO, z_info);
                    put(&mut c.regs, reg::DB_SHADER_CONTROL, exec_on_noop);
                    put(&mut c.regs, reg::SPI_SHADER_PGM_LO_PS, lo);
                    put(&mut c.regs, reg::SPI_SHADER_PGM_HI_PS, hi);
                    let mut engine = DrawEngine::default();
                    assert_eq!(
                        execute(&mut engine, &mut c).unwrap(),
                        "skipped_db_decompress_pixel_shader",
                        "control={control:#x} exec_on_noop={exec_on_noop:#x} ps={hi:#x}:{lo:#x}"
                    );
                    assert_eq!(engine.refusals["skipped_db_decompress_pixel_shader"], 1);
                    assert!(engine.gpu.is_none());
                    untouched(&c, metadata);
                }
            }
        }
    }

    #[test]
    fn unwritten_pixel_shader_address_is_not_a_known_null_shader() {
        for missing in [
            vec![reg::SPI_SHADER_PGM_LO_PS],
            vec![reg::SPI_SHADER_PGM_HI_PS],
            vec![reg::SPI_SHADER_PGM_LO_PS, reg::SPI_SHADER_PGM_HI_PS],
        ] {
            let mut c = case(CLEAR_WORD, GPU_READ | GPU_WRITE);
            let mut regs = opgpu_pm4::ShadowRegs::new();
            for window in opgpu_pm4::Window::ALL {
                for (r, v) in c.regs.iter(window) {
                    if !missing.contains(&r) {
                        put(&mut regs, r, v);
                    }
                }
            }
            c.regs = regs;
            assert_eq!(
                execute(&mut DrawEngine::default(), &mut c).unwrap(),
                "skipped_db_decompress_state_missing",
                "{missing:?}"
            );
            untouched(&c, CLEAR_WORD);
        }
    }

    #[test]
    fn metadata_permission_failure_precedes_any_plane_write() {
        let mut c = case(CLEAR_WORD, GPU_READ);
        assert!(execute(&mut DrawEngine::default(), &mut c).is_err());
        untouched(&c, CLEAR_WORD);
    }
}
