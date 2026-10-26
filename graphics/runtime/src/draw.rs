// SPDX-License-Identifier: BSD-2-Clause
//! First graphics slice: direct triangle lists, read-only VA buffers, no PS parameters,
//! one uncompressed BGRA8 target. Unsupported state is refused before GPU work.
use crate::{mirror::Mirror, Backing, Fault, Mappings};
use opgpu_drawstate::{
    regs::reg,
    state::{self, DrawKind, DrawPacket, DrawState, Missing, PacketState, Stage},
};
use opgpu_gcn::{
    cfg::{Kind, Program, Terminator},
    decode::{Body, Format},
    operand::Operand,
};
use opgpu_gcn_spirv::compile;
use opgpu_tiling::{RowSize, Tables};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct DrawEngine {
    gpu: Option<opgpu_vulkan::Vk>,
    pub executed: u64,
    pub native_attempts: u64,
    pub spill_attempts: u64,
    pub refusals: BTreeMap<&'static str, u64>,
    pub shader_refusals: BTreeMap<&'static str, u64>,
    inventory: BTreeMap<String, (bool, bool, u64)>,
    pub uncatalogued: u64,
    pub packets: BTreeMap<(u32, u8), u64>,
    pub draws_by_packet: BTreeMap<(u32, &'static str, u32, u32, u32), u64>,
    reported: BTreeSet<String>,
    reported_maps: BTreeSet<String>,
}
impl DrawEngine {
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

    pub fn execute(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        packets: &PacketState,
        packet: DrawPacket,
    ) -> Result<&'static str, Fault> {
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
        let outcome = self.run(maps, backing, ctx, regs, &d);
        match outcome {
            Ok(()) => {
                self.executed += 1;
                Ok("draw_executed")
            }
            Err(DrawError::Skip(reason)) => {
                let count = self.refusals.entry(reason).or_default();
                *count += 1;
                let class = refusal_class(ctx, reason, regs, &d, maps);
                if self.reported.len() < 256 && !self.reported.contains(&class) {
                    self.report_class(class, refusal_detail(ctx, reason, regs, &d, maps));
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
        if d.draw.count == 0 || d.draw.instances == 0 {
            return skip("skipped_empty_draw");
        }
        if d.stages_en.0 != 0 {
            return skip("skipped_graphics_stage");
        }
        let draw_class = matches!(d.draw.kind, DrawKind::Auto)
            && d.draw.initiator == 2
            && d.draw.count <= 65536
            && d.draw.instances == 1
            && d.primitive_type == 4;
        if !draw_class {
            return skip("skipped_draw_class");
        }
        validate_state(regs, d)?;
        self.inventory(maps, backing, ctx, d);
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
            if p.insts.iter().any(|(_, i)| i.format == Format::Mimg) {
                return skip("skipped_images_8e");
            }
            if p.insts.iter().any(|(_, i)| {
                i.format == Format::Ds || matches!(i.body, Body::Buffer { lds: true, .. })
            }) {
                return skip("skipped_lds_8f");
            }
            programs.push(p);
        }
        for p in &programs {
            // The first slice has no lane-dependent state, calls, loops or divergent
            // control. A virtual lane 0 is exact for these lane-invariant programs.
            if p.blocks
                .iter()
                .any(|b| !matches!(b.term, Terminator::End | Terminator::Fall(_)))
            {
                return skip("skipped_graphics_control_flow_slice");
            }
            if p.insts.iter().any(|(_, i)| {
                i.name().contains("store")
                    || i.name().contains("atomic")
                    || i.name().contains("mbcnt")
                    || i.name().contains("readlane")
                    || i.name().contains("readfirstlane")
                    || i.name().contains("writelane")
                    || i.name().contains("cmp")
                    || i.name().contains("saveexec")
                    || i.name().contains("wqm")
            }) {
                return skip("skipped_graphics_lane_or_write_slice");
            }
            if p.insts.iter().any(|(_, i)| explicit_exec(i.body)) {
                return skip("skipped_graphics_exec_slice");
            }
            if p.insts
                .iter()
                .any(|(_, i)| matches!(i.body, Body::Buffer { lds: true, .. }))
            {
                return skip("skipped_lds_8f");
            }
        }
        for (shader, p) in d.shaders.iter().zip(&programs) {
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
        let t = &d.targets[0];
        let surface = opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), t)
            .map_err(|_| DrawError::Skip("skipped_target_layout"))?;
        if surface.metadata != Default::default() || surface.bytes > 128 * 1024 * 1024 {
            return skip("skipped_target_metadata_or_extent");
        }
        // Compile first; unsupported instructions never allocate a device or change pixels.
        let mut shaders = Vec::new();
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
            let mut abi =
                crate::shader::GraphicsAbi::new(shader.clone(), launch, d.io.col_format, true);
            let words = compile(p, &mut abi).map_err(|e| {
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
            shaders.push(words);
        }
        for m in maps.entries(ctx)? {
            if m.va % 16384 != 0 || m.size % 16384 != 0 {
                self.report_map(format!("shader mirror subpage ctx={ctx}{}", map_detail(m)));
            }
        }
        let translated = std::time::Instant::now();
        let mirror = Mirror::build(maps, backing, ctx)?;
        let mirrored = std::time::Instant::now();
        let cold_device = self.gpu.is_none();
        if self.gpu.is_none() {
            self.gpu = Some(opgpu_vulkan::Vk::new().map_err(gpu_fault)?);
        }
        let gpu = self.gpu.as_ref().unwrap();
        let device_ready = std::time::Instant::now();
        let mut heap = gpu.heap(mirror.bytes.len()).map_err(gpu_fault)?;
        let aligned = heap.aligned_offset();
        let base = heap.address() + aligned as u64;
        let mut data = mirror.bytes;
        for (offset, value) in mirror.addresses {
            data[offset..offset + 8].copy_from_slice(&(base + value as u64).to_le_bytes());
        }
        heap.write(aligned, &data).map_err(gpu_fault)?;
        let fault_offset = data.len() - 16384;
        let mut push = vec![0; 96];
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
        let level = &surface.levels[0];
        let width = level.pitch;
        let height = level.height;
        let mut tiled = vec![0; surface.bytes as usize];
        maps.read(backing, ctx, surface.base, &mut tiled)?;
        // Validate write access before submission, including the entire destination.
        maps.check_write(backing, ctx, surface.base, tiled.len())?;
        let mut pixels = vec![0; width as usize * height as usize * 4];
        level
            .layout
            .detile(&tiled, width, height, 1, &mut pixels)
            .map_err(|_| DrawError::Skip("skipped_target_detile"))?;
        let (x, y, w, h) = d.viewport.rect();
        let (near, far) = d.viewport.depth_range();
        let scissor = effective_scissor(d);
        let target_ready = std::time::Instant::now();
        let info = opgpu_vulkan::Draw {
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
            write_mask: u32::from(t.write_mask) & d.blend.shader_mask & 15,
            count: d.draw.count,
            instances: 1,
        };
        self.native_attempts += 1;
        if let Err(e) = gpu.draw(&info, &mut pixels) {
            // A pipeline compiler failure is retried once using dynamic register
            // indexing. There is no interpreter fallback in normal execution.
            if !e.starts_with("graphics pipeline: ERROR_INITIALIZATION_FAILED") {
                return Err(gpu_fault(e));
            }
            self.spill_attempts += 1;
            let vs = crate::spill::register_array(&shaders[0]).map_err(gpu_fault)?;
            let ps = crate::spill::register_array(&shaders[1]).map_err(gpu_fault)?;
            let retry = opgpu_vulkan::Draw {
                vs: &vs,
                ps: &ps,
                ..info
            };
            gpu.draw(&retry, &mut pixels)
                .map_err(|e| gpu_fault(format!("graphics pipeline spill failed: {e}")))?;
        }
        let mut fault = [0; 4];
        heap.read(aligned + fault_offset, &mut fault)
            .map_err(gpu_fault)?;
        let flags = u32::from_le_bytes(fault);
        if flags & !crate::shader::REFUSALS != 0 {
            return Err(gpu_fault(format!(
                "graphics shader fault mask {:#x}",
                u32::from_le_bytes(fault)
            )));
        }
        if flags & crate::shader::LANE_DESCRIPTOR != 0 {
            return skip("skipped_graphics_ADD_TID_ENABLE");
        }
        if flags & crate::shader::NONFINITE_POSITION != 0 {
            return skip("skipped_PA_CL_NANINF_CNTL_nonfinite_position");
        }
        let rendered = std::time::Instant::now();
        level
            .layout
            .tile(&pixels, width, height, 1, &mut tiled)
            .map_err(|_| DrawError::Skip("skipped_target_tile"))?;
        maps.write(backing, ctx, surface.base, &tiled)?;
        backing.publish().map_err(gpu_fault)?;
        if self.executed < 4 {
            eprintln!("opgpu: draw phases ctx={ctx} cold_device={cold_device} translate_us={} mirror_us={} device_us={} upload_us={} target_read_detile_us={} vk_draw_us={} retile_writeback_us={}",
                (translated - started).as_micros(), (mirrored - translated).as_micros(),
                (device_ready - mirrored).as_micros(), (uploaded - device_ready).as_micros(),
                (target_ready - uploaded).as_micros(), (rendered - target_ready).as_micros(),
                rendered.elapsed().as_micros());
        }
        Ok(())
    }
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
    if d.depth.depth_control != 0 || regs.get(reg::DB_RENDER_CONTROL).is_some_and(|x| x != 0) {
        return skip("skipped_depth_stencil");
    }
    if d.targets.len() != 1 {
        return skip("skipped_target_count");
    }
    let t = &d.targets[0];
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
        || t.comp_swap() != 1
        || t.slices() != (0, 1)
        || t.blend_enabled()
        || d.blend.color_control != 0xcc0010
    {
        return skip("skipped_target_format_or_blend");
    }
    if d.io.ps_inputs() != 0
        || d.io.pos_format != 4
        || d.io.z_format != 0
        || !matches!(d.io.col_format, 4 | 9)
    {
        return skip("skipped_graphics_io");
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
    if d.viewport.vte_cntl != 0x43f || d.viewport.clip_cntl != 0 {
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
    let t = &d.targets[0];
    s.x1 = s.x1.min(t.pitch_px());
    s.y1 = s.y1.min(t.height_px());
    [
        s.x0,
        s.y0,
        s.x1.saturating_sub(s.x0),
        s.y1.saturating_sub(s.y0),
    ]
}
pub fn read_program(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
) -> Result<Program, Fault> {
    read_program_kind(maps, backing, ctx, va, Kind::Shader)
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

fn explicit_exec(body: Body) -> bool {
    let is_exec = |o: Operand| matches!(o, Operand::ExecLo | Operand::ExecHi | Operand::Execz);
    match body {
        Body::Sop1 { sdst, ssrc0 } => is_exec(sdst) || is_exec(ssrc0),
        Body::Sop2 { sdst, ssrc0, ssrc1 } => [sdst, ssrc0, ssrc1].into_iter().any(is_exec),
        Body::Sopc { ssrc0, ssrc1 } => is_exec(ssrc0) || is_exec(ssrc1),
        Body::Sopk { sdst, .. } | Body::Smrd { sdst, .. } => is_exec(sdst),
        Body::Vop1 { vdst, src0 } => is_exec(vdst) || is_exec(src0),
        Body::Vop2 {
            vdst, src0, vsrc1, ..
        } => [vdst, src0, vsrc1].into_iter().any(is_exec),
        Body::Vop3 {
            vdst, sdst, src, ..
        } => is_exec(vdst) || sdst.is_some_and(is_exec) || src.into_iter().any(is_exec),
        Body::Buffer { soffset, .. } => is_exec(soffset),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn explicit_exec_reads_and_writes_are_outside_virtual_lane_slice() {
        assert!(explicit_exec(Body::Sop1 {
            sdst: Operand::Sgpr(0),
            ssrc0: Operand::ExecLo
        }));
        assert!(explicit_exec(Body::Sop1 {
            sdst: Operand::ExecLo,
            ssrc0: Operand::Sgpr(0)
        }));
        assert!(!explicit_exec(Body::Sop1 {
            sdst: Operand::VccHi,
            ssrc0: Operand::Sgpr(0)
        }));
    }
}
