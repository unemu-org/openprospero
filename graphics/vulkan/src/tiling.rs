// SPDX-License-Identifier: BSD-2-Clause
//! Raw GFX7 transfers on the draw queue. No guest-format floating point arithmetic.
use super::*;
use opgpu_tiling::{ArrayMode, Layout, PipeConfig};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct TransferPlan {
    pub layout: Layout,
    /// Optional retained GPU source for attachment LOAD. No CPU pixel snapshot.
    pub source: Option<SurfaceSource>,
    /// Immutable colour/depth image for reattachment. Raw source/plane_sources
    /// still snapshot RAM on the queue for eager publication and recovery.
    pub attachment: Option<SurfaceResult>,
    /// Complete independent imported planes, copied at the ordered LOAD point.
    /// Offsets concatenate Z, S8 and metadata in the private snapshot.
    pub plane_sources: Vec<(usize, ImportedRange)>,
    pub width: u32,
    pub height: u32,
    pub slices: u32,
    pub swap_rb: bool,
    /// Host colour attachment storage for colour LOAD/STORE/native plans.
    /// Only `Bgra8` admits `swap_rb`; other formats move raw texel bits.
    pub colour: ColourFormat,
    /// Native four-component expansion. None means a raw bit permutation.
    pub conversion: Option<TransferConversion>,
    /// Optional independent S8 guest plane following depth in both buffers.
    /// Only raw D32/S8 transfers admit this; neither plane is interleaved.
    pub stencil_layout: Option<Layout>,
    /// Raw D32 clear of the complete padded logical input, recorded on the queue.
    /// Retained images keep this value to reconstruct pixels outside their crop;
    /// the original publication/recovery baseline remains physical and unchanged.
    pub depth_clear: Option<u32>,
    /// Private expanded HTILE words appended after the guest planes on STORE.
    /// They are published only after the runtime validates the recovered prefix.
    pub htile_bytes: usize,
    pub role: TransferRole,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransferRole {
    #[default]
    Other,
    Depth,
    Stencil,
}
#[derive(Clone, Copy, Debug)]
pub struct TransferConversion {
    pub bits: u32,
    pub components: u32,
    pub integer: bool,
    pub lookup: bool,
}
#[derive(Clone, Debug)]
pub struct TiledData {
    /// Copy the compatible retained native colour image, without byte expansion.
    pub native: bool,
    pub plan: TransferPlan,
    pub bytes: std::sync::Arc<[u8]>,
    pub imported: Option<ImportedRange>,
    /// Validated private guest-layout conversion; never points at guest RAM.
    pub retained: Option<(SurfaceResult, usize)>,
    pub lookup: std::sync::Arc<[u32]>,
}
impl TransferPlan {
    pub fn new(layout: Layout, width: u32, height: u32, slices: u32) -> Result<Self, String> {
        let s = layout.surface();
        if width == 0
            || height == 0
            || slices == 0
            || width > s.pitch
            || height > s.height
            || u64::from(s.pitch)
                .checked_mul(u64::from(s.height))
                .and_then(|n| n.checked_mul(u64::from(s.element_bytes)))
                .and_then(|n| n.checked_mul(u64::from(slices)))
                .is_none_or(|n| n > 256 * 1024 * 1024)
        {
            return Err("compute surface extent".into());
        }
        Ok(Self {
            layout,
            source: None,
            attachment: None,
            plane_sources: Vec::new(),
            width,
            height,
            slices,
            swap_rb: false,
            colour: ColourFormat::Bgra8,
            conversion: None,
            stencil_layout: None,
            depth_clear: None,
            htile_bytes: 0,
            role: TransferRole::Other,
        })
    }
    /// Plan independent guest DB planes without broadening surface admission.
    pub fn depth_planes(
        layout: Layout,
        stencil: Option<Layout>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let mut p = Self::new(layout, width, height, 1)?;
        p.role = TransferRole::Depth;
        p.stencil_layout = stencil;
        p.key(0)?;
        p.key(1)?;
        Ok(p)
    }
    pub fn validate_depth(
        &self,
        format: DepthFormat,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        self.key(0)?;
        self.key(1)?;
        if self.width != width
            || self.height != height
            || self.slices != 1
            || self.conversion.is_some()
            || self.swap_rb
            || self.layout.surface().element_bytes as usize
                != if format == DepthFormat::D16 { 2 } else { 4 }
            || self.stencil_layout.is_some() != (format == DepthFormat::D32S8)
        {
            return Err("depth transfer plan".into());
        }
        Ok(())
    }
    pub(super) fn native_source(&self) -> Option<SurfaceSource> {
        self.attachment.map(SurfaceSource::Native).or(self.source)
    }
    pub fn tiled_bytes(&self) -> usize {
        self.htile_bytes
            + self.layout.size_bytes(self.slices) as usize
            + self
                .stencil_layout
                .map_or(0, |s| s.size_bytes(self.slices) as usize)
    }
    pub fn linear_bytes(&self) -> usize {
        self.width as usize
            * self.height as usize
            * self.slices as usize
            * (self.layout.surface().element_bytes as usize
                + usize::from(self.stencil_layout.is_some()))
    }
    pub fn output_bytes(&self) -> usize {
        self.conversion.map_or_else(
            || self.linear_bytes(),
            |c| {
                self.width as usize
                    * self.height as usize
                    * self.slices as usize
                    * 4
                    * if c.integer { c.bits as usize / 8 } else { 4 }
            },
        )
    }
    pub(super) fn key(&self, direction: u32) -> Result<[u32; 20], String> {
        Self::new(self.layout, self.width, self.height, self.slices)?;
        if self.attachment.is_some()
            && (self.depth_clear.is_some()
                || (self.source.is_none() && self.plane_sources.is_empty())
                || (self.role != TransferRole::Depth
                    && (self.role != TransferRole::Other
                        || self.layout.surface().element_bytes as usize != self.colour.bytes()
                        || self.slices != 1
                        || self.conversion.is_some()
                        || self.stencil_layout.is_some()
                        || self.htile_bytes != 0)))
        {
            return Err("native attachment baseline profile".into());
        }
        let s = self.layout.surface();
        if self.swap_rb && self.colour != ColourFormat::Bgra8 {
            return Err("component swap requires a BGRA8 colour plan".into());
        }
        if !self.plane_sources.is_empty() {
            let mut end = 0usize;
            for &(offset, range) in &self.plane_sources {
                if self.source.is_some()
                    || self.role != TransferRole::Depth
                    || offset != end
                    || !range.is_word_aligned()
                    || !range.len().is_multiple_of(4)
                {
                    return Err("depth plane source profile".into());
                }
                end = end
                    .checked_add(range.len())
                    .ok_or("depth plane source overflow")?;
            }
            if end != self.tiled_bytes() {
                return Err("depth plane source extent".into());
            }
        }
        // The clear is a 32-bit fill word over the plane: D32 bits, or the
        // UNORM16 value in both halves for D16 (S35 ln19).
        if (self.depth_clear.is_some() || self.htile_bytes != 0)
            && (self.role != TransferRole::Depth
                || !matches!(s.element_bytes, 2 | 4)
                || self
                    .source
                    .is_some_and(|s| !matches!(s, SurfaceSource::Native(_)))
                || self.conversion.is_some()
                || self.swap_rb
                || self.slices != 1
                || !self.htile_bytes.is_multiple_of(4)
                || self.htile_bytes > 64 * 1024 * 1024)
        {
            return Err("compute HTILE transfer profile".into());
        }
        if let Some(stencil) = self.stencil_layout {
            if self.conversion.is_some()
                || self.swap_rb
                || self
                    .source
                    .is_some_and(|s| !matches!(s, SurfaceSource::Native(_)))
                || s.element_bytes != 4
                || stencil.surface().element_bytes != 1
                || self.slices != 1
            {
                return Err("compute depth/stencil planes".into());
            }
            Self::new(stencil, self.width, self.height, self.slices)?.key(direction)?;
        }
        if direction > 2 || (direction == 2 && self.conversion.is_none()) {
            return Err("compute transfer direction".into());
        }
        let mut k = [0; 20];
        k[0] = direction;
        k[1] = s.element_bytes;
        k[2] = match self.layout.tile_mode().array_mode {
            ArrayMode::LinearGeneral | ArrayMode::LinearAligned => 0,
            ArrayMode::Tiled1dThin1 => 1,
            ArrayMode::Tiled2dThin1 => 2,
            _ => return Err("compute surface array mode".into()),
        };
        k[3..9].copy_from_slice(&[1, 1, 2, 1, 256, 0]);
        if let Some(g) = self.layout.macro_geometry() {
            k[3..9].copy_from_slice(&[
                g.banks.bank_width,
                g.banks.bank_height,
                g.banks.banks,
                g.banks.macro_aspect,
                g.tile_split_bytes,
                match g.pipe_config {
                    PipeConfig::P8_32x32_16x16 => 0,
                    PipeConfig::P8_32x32_8x16 => 1,
                    _ => return Err("compute pipe configuration".into()),
                },
            ]);
            // A colour view of slices SLICE_START.. (opgpu-tiling `Layout::slice_view`): the
            // bank rotation counts slices from it. Only its residue modulo the bank count
            // changes an address, which bounds the pipeline variants.
            k[19] = self.layout.first_slice() % g.banks.banks;
        } else if self.layout.first_slice() != 0 {
            return Err("compute slice view without bank rotation".into());
        }
        for (axis, (x, y)) in [(1, 0), (2, 0), (4, 0), (0, 1), (0, 2), (0, 4)]
            .into_iter()
            .enumerate()
        {
            k[9 + axis] =
                opgpu_tiling::element_index(self.layout.micro_order(), s.element_bytes, x, y)
                    .unwrap_or(1 << axis)
                    .trailing_zeros();
        }
        if let Some(c) = self.conversion {
            if !matches!(c.bits, 8 | 16 | 32)
                || !matches!(c.components, 1 | 2 | 4)
                || c.bits / 8 * c.components != s.element_bytes
                || (c.lookup && (c.bits == 32 || c.integer))
            {
                return Err("compute surface conversion".into());
            }
            k[15..19].copy_from_slice(&[
                c.bits,
                c.components,
                u32::from(c.integer),
                u32::from(c.lookup),
            ]);
        } else {
            k[15..19].copy_from_slice(&[8, 4, 0, 0]);
        }
        if self.output_bytes() > 256 * 1024 * 1024 {
            return Err("compute expanded extent".into());
        }
        Ok(k)
    }
    fn invocations(&self, direction: u32) -> u32 {
        if direction == 2 {
            return self.width * self.height * self.slices;
        }
        if direction == 0 {
            return (self.width as usize
                * self.height as usize
                * self.slices as usize
                * self.layout.surface().element_bytes as usize)
                .div_ceil(4) as u32;
        }
        if matches!(
            self.layout.tile_mode().array_mode,
            ArrayMode::LinearGeneral | ArrayMode::LinearAligned
        ) {
            return self.layout.size_bytes(self.slices).div_ceil(4) as u32;
        }
        self.width.div_ceil(8)
            * self.height.div_ceil(8)
            * self.slices
            * (64 * self.layout.surface().element_bytes / 4)
    }
}
#[derive(Default)]
pub(super) struct ComputeStore {
    module: vk::ShaderModule,
    layout: vk::PipelineLayout,
    pipelines: BTreeMap<[u32; 21], vk::Pipeline>,
    counters: std::sync::Arc<SurfaceCounters>,
}
impl ComputeStore {
    pub fn destroy(&mut self, d: &ash::Device) {
        unsafe {
            for (_, p) in std::mem::take(&mut self.pipelines) {
                d.destroy_pipeline(p, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_shader_module(self.module, None);
            self.layout = vk::PipelineLayout::null();
            self.module = vk::ShaderModule::null();
        }
    }
    fn pipeline(&mut self, d: &ash::Device, key: [u32; 21]) -> Result<vk::Pipeline, String> {
        unsafe {
            if let Some(p) = self.pipelines.get(&key) {
                return Ok(*p);
            }
            if self.module == vk::ShaderModule::null() {
                let code: Vec<_> = include_bytes!("../shaders/tiling.spv")
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .collect();
                self.module = d
                    .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)
                    .map_err(err("surface compute module"))?;
            }
            if self.layout == vk::PipelineLayout::null() {
                let ranges = [vk::PushConstantRange::default()
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
                    .offset(0)
                    .size(48)];
                self.layout = d
                    .create_pipeline_layout(
                        &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges),
                        None,
                    )
                    .map_err(err("surface compute layout"))?;
            }
            let entries: Vec<_> = (0..21)
                .map(|i| vk::SpecializationMapEntry {
                    constant_id: i,
                    offset: i * 4,
                    size: 4,
                })
                .collect();
            let data: Vec<_> = key.into_iter().flat_map(u32::to_le_bytes).collect();
            let specs = vk::SpecializationInfo::default()
                .map_entries(&entries)
                .data(&data);
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(self.module)
                .name(c"main")
                .specialization_info(&specs);
            let info = vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(self.layout);
            let pipeline =
                match d.create_compute_pipelines(vk::PipelineCache::null(), &[info], None) {
                    Ok(p) => p[0],
                    Err((partial, e)) => {
                        for p in partial {
                            d.destroy_pipeline(p, None);
                        }
                        return Err(format!("surface compute pipeline: {e:?}"));
                    }
                };
            self.pipelines.insert(key, pipeline);
            Ok(pipeline)
        }
    }
}
#[derive(Default)]
struct SurfaceCounters {
    calls: [std::sync::atomic::AtomicU64; 3],
    gpu_ns: std::sync::atomic::AtomicU64,
    plane_bytes: [[std::sync::atomic::AtomicU64; 2]; 2],
}
#[derive(Clone, Copy, Debug, Default)]
pub struct SurfaceStats {
    pub detiles: u64,
    pub tiles: u64,
    pub expansions: u64,
    pub gpu_ns: u64,
    pub depth_detile_bytes: u64,
    pub depth_tile_bytes: u64,
    pub stencil_detile_bytes: u64,
    pub stencil_tile_bytes: u64,
}
pub(super) struct SurfaceTimer {
    device: ash::Device,
    pool: vk::QueryPool,
    capacity: u32,
    roles: Vec<(&'static str, Option<usize>)>,
    pub command: Option<usize>,
    bits: u32,
    period: f32,
    counters: std::sync::Arc<SurfaceCounters>,
}
impl Drop for SurfaceTimer {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_query_pool(self.pool, None);
        }
    }
}
impl SurfaceTimer {
    pub fn reset(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        unsafe {
            d.cmd_reset_query_pool(cmd, self.pool, 0, self.capacity);
        }
    }
    fn slot(&mut self, role: &'static str) -> (vk::QueryPool, u32) {
        let i = self.roles.len() as u32 * 2;
        assert!(i + 2 <= self.capacity, "surface timestamp budget");
        self.roles.push((role, self.command));
        (self.pool, i)
    }
    /// Coarse operation intervals include their dependencies. Nested detile,
    /// tile and expand intervals remain details, not additive operation costs.
    pub fn span(
        timer: Option<&mut Self>,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        operation: &'static str,
    ) -> Option<OperationSpan> {
        timer.map(|t| {
            let (pool, index) = t.slot(operation);
            unsafe {
                d.cmd_write_timestamp(cmd, vk::PipelineStageFlags::TOP_OF_PIPE, pool, index);
            }
            OperationSpan {
                device: d.clone(),
                cmd,
                pool,
                index,
            }
        })
    }
    pub fn finish_batch(&self, batch: u64, recovery: bool) -> Result<(), String> {
        if self.roles.is_empty() {
            return Ok(());
        }
        let mut ticks = vec![0u64; self.roles.len() * 2];
        unsafe {
            self.device
                .get_query_pool_results(self.pool, 0, &mut ticks, vk::QueryResultFlags::TYPE_64)
                .map_err(err("surface timestamp read"))?;
        }
        let mask = if self.bits == 64 {
            u64::MAX
        } else {
            (1u64 << self.bits) - 1
        };
        let mut total = 0;
        for (event, (&(role, command), pair)) in
            self.roles.iter().zip(ticks.chunks_exact(2)).enumerate()
        {
            let ns = ((pair[1].wrapping_sub(pair[0]) & mask) as f64 * self.period as f64) as u64;
            let detail = matches!(role, "detile" | "tile" | "expand");
            if detail {
                total += ns;
            }
            crate::profile_eprintln!(
                "opgpu: phase=gpu_surface operation={role} gpu_ns={ns} scope={} batch={batch} recovery={recovery} command={} event={event}",
                if detail { "detail" } else { "operation" },
                command.map_or_else(|| "end".into(), |i| i.to_string())
            );
        }
        self.counters
            .gpu_ns
            .fetch_add(total, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}
pub(super) struct OperationSpan {
    device: ash::Device,
    cmd: vk::CommandBuffer,
    pool: vk::QueryPool,
    index: u32,
}
impl Drop for OperationSpan {
    fn drop(&mut self) {
        unsafe {
            self.device.cmd_write_timestamp(
                self.cmd,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.pool,
                self.index + 1,
            );
        }
    }
}
pub(super) struct SurfaceDispatch {
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    push: Vec<u8>,
    groups: [u32; 3],
    direction: u32,
    role: TransferRole,
    bytes: u64,
    stencil: Option<Box<SurfaceDispatch>>,
    counters: std::sync::Arc<SurfaceCounters>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum DispatchMode {
    #[cfg(test)]
    Reference,
    #[cfg(test)]
    RoundOne,
    Optimized,
}
fn dispatch_profile(
    plan: &TransferPlan,
    base: &[u32; 20],
    direction: u32,
    dst: u64,
    mode: DispatchMode,
) -> (u32, [u32; 3]) {
    let mut groups = [plan.width.div_ceil(8), plan.height.div_ceil(8), plan.slices];
    #[cfg(test)]
    if mode == DispatchMode::Reference {
        return (0, groups);
    }
    if base[2] == 0
        || (direction == 2 && dst & 15 != 0)
        || (direction != 2 && !(plan.width * base[1]).is_multiple_of(4))
    {
        return (0, groups);
    }
    if mode == DispatchMode::Optimized {
        // Supervisor timestamps: original S8 stores take 0.032 ms versus
        // 0.070 ms for one micro-tile/group. D32 keeps its faster mapping,
        // including when a combined transfer recursively dispatches S8.
        if direction == 1 && base[1] == 1 {
            return (0, groups);
        }
        if direction == 2 && base[1] == 4 && base[15..18] == [8, 4, 0] && base[7] >= 64 {
            groups[0] = plan.width.div_ceil(32);
            return (2, groups);
        }
    }
    (1, groups)
}
impl SurfaceDispatch {
    pub fn record(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        self.record_timed(d, cmd, None)
    }
    pub fn record_timed(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        timer: Option<&mut SurfaceTimer>,
    ) {
        // Two independent raw permutations, in order, sharing the command buffer.
        let mut timer = timer;
        if let Some(stencil) = &self.stencil {
            stencil.record_timed(d, cmd, timer.as_deref_mut());
        }
        if self.direction < 2 {
            let plane = match self.role {
                TransferRole::Depth => Some(0),
                TransferRole::Stencil => Some(1),
                TransferRole::Other => None,
            };
            if let Some(plane) = plane {
                self.counters.plane_bytes[plane][self.direction as usize]
                    .fetch_add(self.bytes, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let timing = timer.map(|t| t.slot(["detile", "tile", "expand"][self.direction as usize]));
        self.counters.calls[self.direction as usize]
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        unsafe {
            if let Some((pool, i)) = timing {
                d.cmd_write_timestamp(cmd, vk::PipelineStageFlags::COMPUTE_SHADER, pool, i);
            }
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            d.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                &self.push,
            );
            d.cmd_dispatch(cmd, self.groups[0], self.groups[1], self.groups[2]);
            if let Some((pool, i)) = timing {
                d.cmd_write_timestamp(cmd, vk::PipelineStageFlags::COMPUTE_SHADER, pool, i + 1);
            }
            let barriers = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::TRANSFER_READ
                        | vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::HOST_READ,
                )];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &barriers,
                &[],
                &[],
            );
        }
    }
}
impl Vk {
    pub fn surface_stats(&self) -> SurfaceStats {
        let c = &self.compute.lock().unwrap().counters;
        use std::sync::atomic::Ordering::Relaxed;
        SurfaceStats {
            detiles: c.calls[0].load(Relaxed),
            tiles: c.calls[1].load(Relaxed),
            expansions: c.calls[2].load(Relaxed),
            gpu_ns: c.gpu_ns.load(Relaxed),
            depth_detile_bytes: c.plane_bytes[0][0].load(Relaxed),
            depth_tile_bytes: c.plane_bytes[0][1].load(Relaxed),
            stencil_detile_bytes: c.plane_bytes[1][0].load(Relaxed),
            stencil_tile_bytes: c.plane_bytes[1][1].load(Relaxed),
        }
    }
    pub(super) fn surface_timer(&self, count: u32) -> Result<SurfaceTimer, String> {
        let capacity = count * 2;
        let pool = unsafe {
            self.device.create_query_pool(
                &vk::QueryPoolCreateInfo::default()
                    .query_type(vk::QueryType::TIMESTAMP)
                    .query_count(capacity),
                None,
            )
        }
        .map_err(err("surface timestamps"))?;
        Ok(SurfaceTimer {
            device: self.device.clone(),
            pool,
            capacity,
            roles: Vec::new(),
            command: None,
            bits: self.timestamp_bits,
            period: self.limits.timestamp_period,
            counters: self.compute.lock().unwrap().counters.clone(),
        })
    }
    pub(super) fn surface_dispatch(
        &self,
        plan: &TransferPlan,
        direction: u32,
        src: u64,
        dst: u64,
        lut: u64,
    ) -> Result<SurfaceDispatch, String> {
        self.surface_dispatch_impl(plan, direction, src, dst, lut, DispatchMode::Optimized)
    }
    // Reference and round-one modes are private to the differential/timing
    // harness. Production selects the measured mapping for each transfer kind.
    fn surface_dispatch_impl(
        &self,
        plan: &TransferPlan,
        direction: u32,
        src: u64,
        dst: u64,
        lut: u64,
        mode: DispatchMode,
    ) -> Result<SurfaceDispatch, String> {
        plan.key(direction)?;
        let stencil = if let Some(layout) = plan.stencil_layout {
            let mut child = TransferPlan::new(layout, plan.width, plan.height, plan.slices)?;
            child.role = TransferRole::Stencil;
            let tiled = plan.layout.size_bytes(plan.slices);
            let linear =
                u64::from(plan.width) * u64::from(plan.height) * u64::from(plan.slices) * 4;
            Some(Box::new(self.surface_dispatch_impl(
                &child,
                direction,
                src + if direction == 0 { tiled } else { linear },
                dst + if direction == 0 { linear } else { tiled },
                0,
                mode,
            )?))
        } else {
            None
        };
        let mut store = self
            .compute
            .lock()
            .map_err(|_| "surface compute cache poisoned")?;
        let base = plan.key(direction)?;
        let (profile, tile_groups) = dispatch_profile(plan, &base, direction, dst, mode);
        // Packed detiles own complete linear words; expanded vector stores
        // require 16-byte alignment. Other profiles keep the original dispatch.
        let fast = profile != 0
            && tile_groups
                .iter()
                .zip(self.limits.max_compute_work_group_count)
                .all(|(&groups, limit)| groups <= limit);
        // Specialization constants 0..18 are the plan, 19 FAST, 20 FIRST_SLICE.
        let mut key = [0; 21];
        key[..19].copy_from_slice(&base[..19]);
        key[19] = if fast { profile } else { 0 };
        key[20] = base[19];
        let pipeline = store.pipeline(&self.device, key)?;
        let mut push: Vec<_> = [src, dst, lut]
            .into_iter()
            .flat_map(u64::to_le_bytes)
            .collect();
        let s = plan.layout.surface();
        push.extend(
            [
                plan.width,
                plan.height,
                s.pitch,
                s.height,
                plan.slices,
                u32::from(plan.swap_rb),
            ]
            .into_iter()
            .flat_map(u32::to_le_bytes),
        );
        let groups = if fast {
            tile_groups
        } else {
            let groups = plan.invocations(direction).div_ceil(64);
            let gx = groups.min(self.limits.max_compute_work_group_count[0]);
            let gy = groups.div_ceil(gx);
            if gy > self.limits.max_compute_work_group_count[1] {
                return Err("surface dispatch extent".into());
            }
            [gx, gy, 1]
        };
        Ok(SurfaceDispatch {
            pipeline,
            layout: store.layout,
            push,
            groups,
            direction,
            role: plan.role,
            bytes: u64::from(plan.width)
                * u64::from(plan.height)
                * u64::from(plan.slices)
                * u64::from(plan.layout.surface().element_bytes),
            stencil,
            counters: store.counters.clone(),
        })
    }
    /// Public differential harness; production records these in execute_batch.
    pub fn transfer_surface(
        &self,
        plan: &TransferPlan,
        tile: bool,
        source: &[u8],
        baseline: &[u8],
        lookup: &[u32],
    ) -> Result<Vec<u8>, String> {
        let direction = if tile {
            1
        } else if plan.conversion.is_some() {
            2
        } else {
            0
        };
        plan.key(direction)?;
        if plan
            .conversion
            .is_some_and(|c| c.lookup && lookup.len() != 1usize << c.bits)
        {
            return Err("surface lookup extent".into());
        }
        let output = if tile {
            plan.tiled_bytes()
        } else {
            plan.output_bytes()
        };
        let input = if tile {
            plan.linear_bytes()
        } else {
            plan.tiled_bytes()
        };
        if source.len() != input || (!baseline.is_empty() && baseline.len() != output) {
            return Err("surface transfer buffers".into());
        }
        let usage =
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let mut src = Buffer::new(self, input.next_multiple_of(4), usage)?;
        src.write(0, source)?;
        let mut dst = Buffer::new(self, output.next_multiple_of(4), usage)?;
        dst.write(0, &vec![0; output.next_multiple_of(4)])?;
        if !baseline.is_empty() {
            dst.write(0, baseline)?;
        }
        let mut table = Buffer::new(self, (lookup.len() * 4).max(4), usage)?;
        if !lookup.is_empty() {
            table.write(
                0,
                &lookup
                    .iter()
                    .copied()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )?;
        }
        let direction = if tile {
            1
        } else if plan.conversion.is_some() {
            2
        } else {
            0
        };
        let dispatch = self.surface_dispatch(
            plan,
            direction,
            src.address(),
            dst.address(),
            table.address(),
        )?;
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        self.commands(|d, cmd| dispatch.record(d, cmd))?;
        let mut bytes = vec![0; output];
        dst.read(0, &mut bytes)?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_tiling::{RowSize, Surface, Tables};
    #[test]
    fn authored_compute_shader_validates() {
        for (name, bytes) in [
            ("tiling", include_bytes!("../shaders/tiling.spv").as_slice()),
            (
                "publish",
                include_bytes!("../shaders/publish.spv").as_slice(),
            ),
        ] {
            let path =
                std::env::temp_dir().join(format!("opgpu-{name}-{}.spv", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let output = std::process::Command::new("spirv-val")
                .args(["--target-env", "vulkan1.1"])
                .arg(&path)
                .output()
                .unwrap();
            let _ = std::fs::remove_file(path);
            assert!(
                output.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
    #[test]
    #[ignore = "requires Vulkan compute; every admitted layout, packed words, crop padding and split/sliced depth"]
    fn gpu_transfers_match_cpu_layout_for_every_admitted_surface() {
        let gpu = Vk::new().unwrap();
        let mut count = 0;
        for row in [RowSize::Kib2, RowSize::Kib4] {
            let tables = Tables::liverpool(row);
            for slot in 0..32 {
                for element_bytes in [1, 2, 4, 8, 16] {
                    let Ok(probe) = Layout::new(
                        &tables,
                        Surface {
                            tile_index: slot,
                            element_bytes,
                            pitch: 4096,
                            height: 4096,
                        },
                    ) else {
                        continue;
                    };
                    for (width, height, slices) in [(1u32, 1u32, 1), (13, 9, 2), (37, 19, 3)] {
                        let l = Layout::new(
                            &tables,
                            Surface {
                                pitch: width.next_multiple_of(probe.pitch_align()),
                                height: height.next_multiple_of(probe.height_align()),
                                ..probe.surface()
                            },
                        )
                        .unwrap();
                        let plan = TransferPlan::new(l, width, height, slices).unwrap();
                        let source: Vec<_> = (0..plan.linear_bytes())
                            .map(|i| (i.wrapping_mul(37) ^ i >> 9) as u8)
                            .collect();
                        let baseline: Vec<_> = (0..plan.tiled_bytes())
                            .map(|i| (i * 13 + 0xa5) as u8)
                            .collect();
                        let mut expected = baseline.clone();
                        l.tile(&source, width, height, slices, &mut expected)
                            .unwrap();
                        let actual = gpu
                            .transfer_surface(&plan, true, &source, &baseline, &[])
                            .unwrap();
                        assert_eq!(
                            actual, expected,
                            "tile {row:?} {l:?} {width}x{height} slices={slices}"
                        );
                        let actual = gpu
                            .transfer_surface(&plan, false, &expected, &[], &[])
                            .unwrap();
                        assert_eq!(
                            actual, source,
                            "detile {row:?} {l:?} {width}x{height} slices={slices}"
                        );
                        count += 1;
                    }
                }
            }
        }
        crate::profile_eprintln!("compute differential surfaces={count}");
        assert!(count > 300);
    }
}

#[cfg(test)]
mod conversion_tests {
    use super::*;
    use opgpu_tiling::{RowSize, Surface, Tables};
    #[test]
    #[ignore = "requires Vulkan compute; exact native component expansion against software, exhaustive half/byte values"]
    fn gpu_native_expansion_matches_software_component_bits() {
        let gpu = Vk::new().unwrap();
        let tables = Tables::liverpool(RowSize::Kib2);
        let mut count = 0;
        for bits in [8, 16, 32] {
            for components in [1, 2, 4] {
                for number in [0, 1, 4, 5, 7] {
                    if opgpu_gcn::interp::texture::component(0, bits, number).is_err() {
                        continue;
                    }
                    let integer = matches!(number, 4 | 5);
                    let (width, height) = if bits == 16 {
                        (257u32, 257u32)
                    } else {
                        (67, 19)
                    };
                    let lookup: Vec<u32> = if !integer && bits < 32 {
                        (0..1u32 << bits)
                            .map(|v| {
                                opgpu_gcn::interp::texture::component(v, bits, number).unwrap()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    // Slots 0 and 1 split Z16/Z32 micro tiles: depth planes sampled
                    // as 16 UNORM / 32 FLOAT textures (S35).
                    for slot in [8, 13, 14, 0, 1] {
                        let e = bits / 8 * components;
                        let probe = Layout::new(
                            &tables,
                            Surface {
                                tile_index: slot,
                                element_bytes: e,
                                pitch: 4096,
                                height: 4096,
                            },
                        )
                        .unwrap();
                        let layout = Layout::new(
                            &tables,
                            Surface {
                                pitch: width.next_multiple_of(probe.pitch_align()),
                                height: height.next_multiple_of(probe.height_align()),
                                ..probe.surface()
                            },
                        )
                        .unwrap();
                        let mut plan = TransferPlan::new(layout, width, height, 1).unwrap();
                        plan.conversion = Some(TransferConversion {
                            bits,
                            components,
                            integer,
                            lookup: !lookup.is_empty(),
                        });
                        let mut source = Vec::new();
                        let mut expected = Vec::new();
                        for p in 0..width * height {
                            let mut values = [0, 0, 0, if integer { 1 } else { 1f32.to_bits() }];
                            for c in 0..components {
                                let raw = if bits == 32 {
                                    p.wrapping_mul(0x9e3779b9).wrapping_add(c * 137)
                                } else {
                                    (p + c * 137) & ((1 << bits) - 1)
                                };
                                source.extend_from_slice(&raw.to_le_bytes()[..bits as usize / 8]);
                                values[c as usize] =
                                    opgpu_gcn::interp::texture::component(raw, bits, number)
                                        .unwrap();
                            }
                            for v in values {
                                expected.extend_from_slice(
                                    &v.to_le_bytes()[..if integer { bits as usize / 8 } else { 4 }],
                                );
                            }
                        }
                        let mut tiled = vec![0xa5; plan.tiled_bytes()];
                        layout.tile(&source, width, height, 1, &mut tiled).unwrap();
                        let actual = gpu
                            .transfer_surface(&plan, false, &tiled, &[], &lookup)
                            .unwrap();
                        let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
                        assert!(actual.len()==expected.len()&&mismatch.is_none(),"slot={slot} bits={bits} components={components} number={number} first different byte={mismatch:?}");
                        count += 1;
                    }
                }
            }
        }
        crate::profile_eprintln!("compute exact expansion profiles={count}");
        assert!(count > 100);
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;
    use opgpu_tiling::{RowSize, Surface, Tables};

    fn layout(row: RowSize, slot: u8, bytes: u32, width: u32, height: u32, extra: u32) -> Layout {
        let tables = Tables::liverpool(row);
        let probe = Layout::new(
            &tables,
            Surface {
                tile_index: slot,
                element_bytes: bytes,
                pitch: 4096,
                height: 4096,
            },
        )
        .unwrap();
        Layout::new(
            &tables,
            Surface {
                pitch: width.next_multiple_of(probe.pitch_align()) + extra * probe.pitch_align(),
                height: height.next_multiple_of(probe.height_align())
                    + extra * probe.height_align(),
                ..probe.surface()
            },
        )
        .unwrap()
    }

    #[test]
    fn colour_plans_permute_components_only_for_bgra8() {
        for (format, bytes) in [
            (ColourFormat::R8Unorm, 1),
            (ColourFormat::R16Float, 2),
            (ColourFormat::Rg16Unorm, 4),
            (ColourFormat::R32Float, 4),
            (ColourFormat::Rgba16Float, 8),
            (ColourFormat::Rg16Float, 4),
            (ColourFormat::B10G11R11Float, 4),
            (ColourFormat::A2B10G10R10Unorm, 4),
            (ColourFormat::Rg32Float, 8),
            (ColourFormat::Rgba32Float, 16),
            // sRGB storage is raw in both swaps (no permutation).
            (ColourFormat::Rgba8Srgb, 4),
            (ColourFormat::Bgra8Srgb, 4),
        ] {
            let mut p = TransferPlan::new(layout(RowSize::Kib2, 13, bytes, 13, 9, 0), 13, 9, 1).unwrap();
            assert_eq!(p.colour, ColourFormat::Bgra8);
            p.colour = format;
            assert_eq!(p.linear_bytes(), 13 * 9 * bytes as usize);
            p.key(0).unwrap();
            p.swap_rb = true;
            assert!(p.key(0).is_err(), "{format:?}");
        }
        let mut p = TransferPlan::new(layout(RowSize::Kib2, 13, 4, 13, 9, 0), 13, 9, 1).unwrap();
        p.swap_rb = true;
        p.key(0).unwrap();
    }
    #[test]
    #[ignore = "requires Vulkan; typed linear upload and readback of every colour storage format"]
    fn gpu_colour_formats_round_trip_authored_texels() {
        let gpu = Vk::new().unwrap();
        for format in ColourFormat::ALL {
            let (w, h) = (5, 3);
            // Distinct bytes per channel and texel, including HDR halves
            // (0x7bff = 65504) and NaN-free f32 patterns.
            // Packed unsigned floats keep every exponent below 31 (no
            // Inf/NaN): 11-bit R/G and 10-bit B with distinct mantissas.
            let texels: Vec<u8> = (0..w * h * format.bytes())
                .map(|i| match format {
                    ColourFormat::R32Float
                    | ColourFormat::Rg32Float
                    | ColourFormat::Rgba32Float => [0x00, 0x00, 0x50, 0x40][i % 4] ^ (i / 4) as u8,
                    ColourFormat::R16Float
                    | ColourFormat::Rg16Float
                    | ColourFormat::Rgba16Float => {
                        [0xff, 0x7b, 0x80, 0x42][i % 4] ^ (i / 4) as u8 & 0x0f
                    }
                    ColourFormat::B10G11R11Float => {
                        let t = (i / 4) as u32;
                        let word = (t % 30 + 1) << 6
                            | t % 64
                            | ((t + 7) % 30 + 1) << 17
                            | ((t * 3) % 64) << 11
                            | ((t + 13) % 30 + 1) << 27
                            | ((t * 5) % 32) << 22;
                        word.to_le_bytes()[i % 4]
                    }
                    _ => (i * 37 + 11) as u8,
                })
                .collect();
            if !gpu.supports_colour(format, false) {
                eprintln!("skip {format:?}: no host colour attachment support");
                continue;
            }
            gpu.load_target_format(format, w as u32, h as u32, &texels).unwrap();
            let mut back = vec![0; texels.len()];
            gpu.read_target(&mut back).unwrap();
            assert_eq!(back, texels, "{format:?}");
            // A wrong-size extent is refused for the format's texel size.
            assert!(gpu
                .load_target_format(format, w as u32, h as u32, &texels[1..])
                .is_err());
        }
    }
    #[test]
    fn depth_plan_checks_independent_planes_extents_and_formats() {
        let z = layout(RowSize::Kib2, 0, 4, 13, 9, 0);
        let s = layout(RowSize::Kib2, 5, 1, 13, 9, 1);
        let mut p = TransferPlan::depth_planes(z, Some(s), 13, 9).unwrap();
        p.validate_depth(DepthFormat::D32S8, 13, 9).unwrap();
        assert_eq!(p.linear_bytes(), 13 * 9 * 5);
        assert_eq!(
            p.tiled_bytes(),
            (z.size_bytes(1) + s.size_bytes(1)) as usize
        );
        assert!(p.validate_depth(DepthFormat::D32, 13, 9).is_err());
        assert!(p.validate_depth(DepthFormat::D32S8, 12, 9).is_err());
        p.swap_rb = true;
        assert!(p.key(0).is_err());
        p.swap_rb = false;
        p.stencil_layout = Some(z);
        assert!(p.key(0).is_err());
        assert!(TransferPlan::depth_planes(z, Some(s), s.surface().pitch + 1, 9).is_err());
        assert!(TransferPlan::depth_planes(z, Some(s), 0, 9).is_err());
        let z16 = layout(RowSize::Kib2, 0, 2, 13, 9, 0);
        assert!(TransferPlan::depth_planes(z16, Some(s), 13, 9).is_err());
        TransferPlan::depth_planes(z16, None, 13, 9)
            .unwrap()
            .validate_depth(DepthFormat::D16, 13, 9)
            .unwrap();
    }

    #[test]
    #[ignore = "requires Vulkan compute; independent D32/S8 layouts, raw bits, crops, pitches and padding"]
    fn gpu_depth_stencil_planes_match_cpu() {
        let gpu = Vk::new().unwrap();
        let mut count = 0;
        for row in [RowSize::Kib2, RowSize::Kib4] {
            for slot in 0..=5 {
                for stencil_slot in [0, 3, 5] {
                    for (width, height, extra) in
                        [(1, 1, 0), (13, 9, 1), (127, 65, 1), (257, 129, 0)]
                    {
                        let z = layout(row, slot, 4, width, height, extra);
                        let s = layout(row, stencil_slot, 1, width, height, extra);
                        let p = TransferPlan::depth_planes(z, Some(s), width, height).unwrap();
                        let linear: Vec<_> = (0..p.linear_bytes())
                            .map(|i| (i.wrapping_mul(79) ^ i >> 8) as u8)
                            .collect();
                        let baseline: Vec<_> = (0..p.tiled_bytes())
                            .map(|i| (i.wrapping_mul(37) ^ i >> 9) as u8)
                            .collect();
                        let mut expected = baseline.clone();
                        let depth_linear = width as usize * height as usize * 4;
                        let depth_tiled = z.size_bytes(1) as usize;
                        z.tile(
                            &linear[..depth_linear],
                            width,
                            height,
                            1,
                            &mut expected[..depth_tiled],
                        )
                        .unwrap();
                        s.tile(
                            &linear[depth_linear..],
                            width,
                            height,
                            1,
                            &mut expected[depth_tiled..],
                        )
                        .unwrap();
                        let tiled = gpu
                            .transfer_surface(&p, true, &linear, &baseline, &[])
                            .unwrap();
                        assert_eq!(
                            tiled, expected,
                            "tile {row:?} Z={slot} S={stencil_slot} {width}x{height} extra={extra}"
                        );
                        // Detile arbitrary guest bytes too, including NaN payloads;
                        // the transfer performs no floating-point conversion.
                        let mut expected_linear = vec![0; linear.len()];
                        z.detile(
                            &baseline[..depth_tiled],
                            width,
                            height,
                            1,
                            &mut expected_linear[..depth_linear],
                        )
                        .unwrap();
                        s.detile(
                            &baseline[depth_tiled..],
                            width,
                            height,
                            1,
                            &mut expected_linear[depth_linear..],
                        )
                        .unwrap();
                        assert_eq!(
                            gpu.transfer_surface(&p, false, &baseline, &[], &[])
                                .unwrap(),
                            expected_linear
                        );
                        assert_eq!(
                            gpu.transfer_surface(&p, false, &tiled, &[], &[]).unwrap(),
                            linear
                        );
                        count += 1;
                    }
                }
            }
        }
        crate::profile_eprintln!("depth/stencil differential surfaces={count}");
        assert_eq!(count, 144);
        let stats = gpu.surface_stats();
        assert!(stats.depth_detile_bytes > 0 && stats.depth_tile_bytes > 0);
        assert!(stats.stencil_detile_bytes > 0 && stats.stencil_tile_bytes > 0);
    }
}

#[cfg(test)]
mod htile_plan_tests {
    use super::*;
    #[test]
    fn metadata_tail_is_disjoint_from_planes_and_excluded_from_tiling_dispatches() {
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let layout = |element_bytes| {
            opgpu_tiling::Layout::new(
                &tables,
                opgpu_tiling::Surface {
                    tile_index: 0,
                    element_bytes,
                    pitch: 256,
                    height: 256,
                },
            )
            .unwrap()
        };
        let mut plan = TransferPlan::depth_planes(layout(4), Some(layout(1)), 32, 16).unwrap();
        let before = (
            plan.tiled_bytes(),
            plan.linear_bytes(),
            plan.invocations(0),
            plan.invocations(1),
        );
        plan.depth_clear = Some(0.75f32.to_bits());
        plan.htile_bytes = 16384;
        plan.validate_depth(DepthFormat::D32S8, 32, 16).unwrap();
        assert_eq!(plan.tiled_bytes(), before.0 + 16384);
        assert_eq!(
            (
                plan.linear_bytes(),
                plan.invocations(0),
                plan.invocations(1)
            ),
            (before.1, before.2, before.3)
        );
        plan.htile_bytes = 3;
        assert!(plan.validate_depth(DepthFormat::D32S8, 32, 16).is_err());
        plan.htile_bytes = 16384;
        plan.role = TransferRole::Other;
        assert!(plan.key(0).is_err());
    }
}

#[cfg(test)]
#[path = "tiling_throughput_tests.rs"]
mod throughput_tests;
