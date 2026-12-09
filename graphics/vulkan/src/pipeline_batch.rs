// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Submit-local pipeline work. Only pointer-free recipes cross thread boundaries.
use super::*;
use std::sync::{Arc, OnceLock, Weak};

type Fallback = Option<fn(&[u32]) -> Result<Vec<u32>, String>>;
pub(crate) type Creation = Result<Vec<vk::Pipeline>, (Vec<vk::Pipeline>, vk::Result)>;

/// Colour attachments of a multiple-render-target pipeline (S35 MRT): one
/// entry per fragment output location (= CB slot = subpass colour attachment
/// index). `vk::Format::UNDEFINED` marks a location without an attachment
/// (`VK_ATTACHMENT_UNUSED`); its blend state has an empty write mask.
#[derive(Clone, Debug)]
pub(crate) struct MrtLayout {
    pub formats: Vec<vk::Format>,
    pub blend: Vec<vk::PipelineColorBlendAttachmentState>,
}

#[derive(Clone)]
pub(crate) struct GraphicsRecipe {
    modules: [vk::ShaderModule; 2],
    layout: vk::PipelineLayout,
    renderpass: vk::RenderPass,
    colour_format: vk::Format,
    counts: [u32; 2],
    raster_discard: bool,
    cull: u32,
    clockwise: bool,
    blend: vk::PipelineColorBlendAttachmentState,
    dynamic_blend: bool,
    stencil: super::super::StencilState,
    depth_format: Option<vk::Format>,
    depth_test: bool,
    depth_write: bool,
    depth_compare: i32,
    /// DB depth-bounds test (S35 ln19). Its range is dynamic state, so the
    /// create info and key never hold guest bound values; draws without the
    /// test keep exactly their previous create info and key.
    depth_bounds: bool,
    /// None for the single colour attachment of every other draw, whose
    /// create info and key stay exactly as before.
    mrt: Option<Arc<MrtLayout>>,
}
impl GraphicsRecipe {
    pub fn new(
        info: &super::super::Draw<'_>,
        modules: [vk::ShaderModule; 2],
        layout: vk::PipelineLayout,
        renderpass: vk::RenderPass,
        colour_format: vk::Format,
        dynamic_blend: bool,
        mrt: Option<Arc<MrtLayout>>,
    ) -> Self {
        Self {
            mrt,
            modules,
            layout,
            renderpass,
            colour_format,
            counts: info.textures.map(|s| s.len() as u32),
            raster_discard: info.raster_discard,
            cull: info.cull,
            clockwise: info.clockwise,
            // All attachment blend values are ignored by Vulkan when these
            // three states are dynamic. Canonicalize them in the actual create
            // info as well as the key; retain the guest values in Prepared.
            blend: if dynamic_blend {
                vk::PipelineColorBlendAttachmentState::default()
            } else {
                info.blend
                    .0
                    .color_write_mask(vk::ColorComponentFlags::from_raw(info.write_mask))
            },
            dynamic_blend,
            stencil: info.depth_buffer.map_or(Default::default(), |d| d.stencil),
            depth_format: info.depth_buffer.map(|d| d.format.vk()),
            depth_test: info.depth_buffer.is_some_and(|d| d.test),
            depth_write: info.depth_buffer.is_some_and(|d| d.write),
            depth_compare: info.depth_buffer.map_or(7, |d| d.compare) as i32,
            depth_bounds: info.depth_buffer.is_some_and(|d| d.bounds.is_some()),
        }
    }
    fn with_info<T>(&self, f: impl FnOnce(&[vk::GraphicsPipelineCreateInfo<'_>]) -> T) -> T {
        let stages = [vk::ShaderStageFlags::VERTEX, vk::ShaderStageFlags::FRAGMENT].map(|stage| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(stage)
                .module(self.modules[usize::from(stage == vk::ShaderStageFlags::FRAGMENT)])
                .name(c"main")
        });
        let vertex = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        // Values are dynamic; only the counts participate in pipeline identity.
        let viewport = [vk::Viewport::default()];
        let scissor = [vk::Rect2D::default()];
        let vp = vk::PipelineViewportStateCreateInfo::default()
            .viewports(&viewport)
            .scissors(&scissor);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .rasterizer_discard_enable(self.raster_discard)
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::from_raw(self.cull))
            .front_face(if self.clockwise {
                vk::FrontFace::CLOCKWISE
            } else {
                vk::FrontFace::COUNTER_CLOCKWISE
            })
            .line_width(1.0);
        let ms = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let blend = [self.blend];
        // MRT: one state per location. Dynamic blend canonicalizes them like
        // the single attachment; Prepared keeps the guest values.
        let canonical;
        let blend: &[vk::PipelineColorBlendAttachmentState] = match &self.mrt {
            None => &blend,
            Some(m) if self.dynamic_blend => {
                canonical = vec![Default::default(); m.formats.len()];
                &canonical
            }
            Some(m) => &m.blend,
        };
        let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(blend);
        let depth = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(self.depth_test)
            .depth_write_enable(self.depth_write)
            .depth_compare_op(vk::CompareOp::from_raw(self.depth_compare))
            .stencil_test_enable(self.stencil.enabled)
            .depth_bounds_test_enable(self.depth_bounds)
            .front(self.stencil.front)
            .back(self.stencil.back);
        // This bounded list stays on the stack: warm pipeline lookups build
        // create infos twice per draw, including when bounds testing is off.
        let mut dynamic_states = [
            vk::DynamicState::VIEWPORT,
            vk::DynamicState::SCISSOR,
            vk::DynamicState::BLEND_CONSTANTS,
            vk::DynamicState::STENCIL_REFERENCE,
            vk::DynamicState::DEPTH_BIAS,
            vk::DynamicState::COLOR_BLEND_ENABLE_EXT,
            vk::DynamicState::COLOR_BLEND_EQUATION_EXT,
            vk::DynamicState::COLOR_WRITE_MASK_EXT,
            vk::DynamicState::DEPTH_BOUNDS,
        ];
        let mut dynamic_count = if self.dynamic_blend { 8 } else { 5 };
        // Appended last so every pipeline without the test keeps its key.
        // min/max stay 0 in the create info; Prepared sets them per draw.
        if self.depth_bounds {
            dynamic_states[dynamic_count] = vk::DynamicState::DEPTH_BOUNDS;
            dynamic_count += 1;
        }
        let dynamic = vk::PipelineDynamicStateCreateInfo::default()
            .dynamic_states(&dynamic_states[..dynamic_count]);
        f(&[vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex)
            .input_assembly_state(&assembly)
            .viewport_state(&vp)
            .rasterization_state(&raster)
            .multisample_state(&ms)
            .color_blend_state(&cb)
            .depth_stencil_state(&depth)
            .dynamic_state(&dynamic)
            .layout(self.layout)
            .render_pass(self.renderpass)
            .subpass(0)])
    }
    fn key(&self) -> PipelineKey {
        self.with_info(|infos| {
            let i = &infos[0];
            // SAFETY: with_info owns every pointed-to array for this callback.
            let mut key = unsafe {
                PipelineKey::new(
                    std::slice::from_raw_parts(i.p_stages, i.stage_count as usize),
                    &*i.p_vertex_input_state,
                    &*i.p_input_assembly_state,
                    &*i.p_viewport_state,
                    &*i.p_rasterization_state,
                    &*i.p_multisample_state,
                    &*i.p_color_blend_state,
                    &*i.p_depth_stencil_state,
                    &*i.p_dynamic_state,
                    self.colour_format,
                    self.depth_format,
                )
            };
            key.texture_counts(self.counts);
            if let Some(m) = &self.mrt {
                key.colour_attachments(&m.formats);
            }
            key
        })
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum CompileKey {
    Graphics(PipelineKey),
    Compute(vk::ShaderModule, vk::PipelineLayout),
}
enum Recipe {
    Graphics(GraphicsRecipe, [Arc<[u32]>; 2]),
    Compute(vk::ShaderModule, vk::PipelineLayout, Arc<[u32]>),
}
pub(crate) struct Request {
    key: CompileKey,
    recipe: Recipe,
    fallback: Fallback,
    result: OnceLock<Result<vk::Pipeline, String>>,
}
impl Request {
    unsafe fn create(&self, device: &ash::Device, cache: vk::PipelineCache) -> Creation {
        // SAFETY: recipes reconstruct local create infos; all handles are owned
        // by the locked PipelineStore and live until every worker is joined.
        unsafe {
            match &self.recipe {
                Recipe::Graphics(recipe, _) => {
                    recipe.with_info(|infos| device.create_graphics_pipelines(cache, infos, None))
                }
                Recipe::Compute(module, layout, _) => device.create_compute_pipelines(
                    cache,
                    &[vk::ComputePipelineCreateInfo::default()
                        .stage(
                            vk::PipelineShaderStageCreateInfo::default()
                                .stage(vk::ShaderStageFlags::COMPUTE)
                                .module(*module)
                                .name(c"main"),
                        )
                        .layout(*layout)],
                    None,
                ),
            }
        }
    }
}
pub(crate) enum PipelineRef {
    Ready(vk::Pipeline),
    Pending(Arc<Request>),
}
// Private status only: route a compiler failure through the existing ordered
// prefix recovery. The runtime returns the retained compiler error at that
// draw, after resolving its predecessors and before publishing its outputs.
pub(crate) const COMPILE_FAILURE: u32 = 1 << 27;
impl PipelineRef {
    #[cfg(test)]
    pub fn failed_for_test(error: &str) -> Self {
        Self::Pending(Arc::new(Request {
            key: CompileKey::Compute(vk::ShaderModule::null(), vk::PipelineLayout::null()),
            recipe: Recipe::Compute(
                vk::ShaderModule::null(),
                vk::PipelineLayout::null(),
                Arc::from([]),
            ),
            fallback: None,
            result: OnceLock::from(Err(error.into())),
        }))
    }
    pub fn needs_compile(&self) -> bool {
        matches!(self, Self::Pending(r) if r.result.get().is_none())
    }
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Pending(r) => r
                .result
                .get()
                .and_then(|r| r.as_ref().err())
                .map(String::as_str),
            _ => None,
        }
    }
    pub fn handle(&self) -> vk::Pipeline {
        match self {
            Self::Ready(p) => *p,
            Self::Pending(r) => *r
                .result
                .get()
                .expect("pipelines compiled before recording")
                .as_ref()
                .expect("pipeline errors checked before recording"),
        }
    }
}

fn thread_limit(available: usize, requested: Option<&str>) -> usize {
    let bound = available.saturating_sub(1).clamp(1, 4);
    requested
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n != 0)
        .unwrap_or(bound)
        .clamp(1, bound)
}
pub(super) fn compile_threads() -> usize {
    thread_limit(
        std::thread::available_parallelism().map_or(1, usize::from),
        std::env::var("OPGPU_PIPELINE_COMPILE_THREADS")
            .ok()
            .as_deref(),
    )
}

// Work is assigned dynamically, while results retain first-use order.
// The single-thread helper uses no workers.
#[cfg(test)]
fn scoped_map<T: Sync, R: Send + Sync>(
    items: &[T],
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    scoped_map_with_spawn(items, threads, f, |_| Ok(()))
}

// The admission hook exercises OS spawn failures without exhausting host
// resources. Real failures from Builder take exactly the same recovery path.
fn scoped_map_with_spawn<T: Sync, R: Send + Sync>(
    items: &[T],
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
    mut admit: impl FnMut(usize) -> std::io::Result<()>,
) -> Vec<R> {
    if threads == 1 || items.len() <= 1 {
        return items.iter().map(f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<_> = items.iter().map(|_| OnceLock::new()).collect();
    let work = || loop {
        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(item) = items.get(i) else { break };
        let _ = slots[i].set(f(item));
    };
    std::thread::scope(|scope| {
        for worker in 0..threads.min(items.len()) {
            if admit(worker)
                .and_then(|()| {
                    std::thread::Builder::new()
                        .name(format!("opgpu-compile-{worker}"))
                        .spawn_scoped(scope, || {
                            // Recording waits for every pipeline worker to join.
                            crate::host_sched::latency_critical_thread();
                            work();
                        })
                })
                .is_err()
            {
                // Already-started workers keep their slots. The caller drains
                // the same queue, and scope joins every worker before return.
                work();
                break;
            }
        }
    });
    slots.into_iter().map(|s| s.into_inner().unwrap()).collect()
}

impl PipelineStore {
    pub unsafe fn request_graphics(
        &mut self,
        device: &ash::Device,
        recipe: GraphicsRecipe,
        info: &super::super::Draw<'_>,
        shader_owners: Option<&[Arc<[u32]>]>,
        defer: bool,
    ) -> Result<PipelineRef, String> {
        let key = recipe.key();
        if !defer
            || self.compile_threads == 1
            || self.pipelines.contains_key(&key)
            || self.failed.contains_key(&key)
            || self.alternates.contains_key(&key)
        {
            return recipe
                .with_info(|infos| unsafe {
                    self.pipeline_with_fallback(
                        device,
                        key,
                        infos,
                        [info.vs, info.ps],
                        info.pipeline_fallback,
                    )
                })
                .map(PipelineRef::Ready);
        }
        Ok(PipelineRef::Pending(Arc::new(Request {
            key: CompileKey::Graphics(key),
            recipe: Recipe::Graphics(
                recipe,
                shader_owners.map_or_else(
                    || [Arc::from(info.vs), Arc::from(info.ps)],
                    |words| [words[0].clone(), words[1].clone()],
                ),
            ),
            fallback: info.pipeline_fallback,
            result: OnceLock::new(),
        })))
    }
    pub unsafe fn request_compute(
        &mut self,
        device: &ash::Device,
        words: &[u32],
        layout: vk::PipelineLayout,
        fallback: Fallback,
        defer: bool,
    ) -> Result<PipelineRef, String> {
        if !defer || self.compile_threads == 1 {
            return unsafe { self.vertex_compute_pipeline(device, words, layout, fallback) }
                .map(PipelineRef::Ready);
        }
        let module = unsafe { self.shader(device, words)? };
        if let Some(&pipeline) = self.vertex_compute.get(&compute_key(module, layout)) {
            self.stats.compute_pipeline_hits += 1;
            return Ok(PipelineRef::Ready(pipeline));
        }
        let key = compute_key(module, layout);
        // Intern before copying SPIR-V: repeated cold draws retain one shader
        // copy, not draw_count copies outside the recording budget.
        if let Some(request) = self.pending_compute.get(&key).and_then(Weak::upgrade) {
            return Ok(PipelineRef::Pending(request));
        }
        let request = Arc::new(Request {
            key: CompileKey::Compute(module, layout),
            recipe: Recipe::Compute(module, layout, Arc::from(words)),
            fallback,
            result: OnceLock::new(),
        });
        self.pending_compute.insert(key, Arc::downgrade(&request));
        Ok(PipelineRef::Pending(request))
    }
    unsafe fn resolve_request(
        &mut self,
        device: &ash::Device,
        r: &Request,
        primary: Option<Result<vk::Pipeline, String>>,
    ) -> Result<vk::Pipeline, String> {
        match &r.recipe {
            Recipe::Graphics(recipe, words) => recipe.with_info(|infos| unsafe {
                self.pipeline_with_fallback_compiled(
                    device,
                    recipe.key(),
                    infos,
                    [words[0].as_ref(), words[1].as_ref()],
                    r.fallback,
                    primary,
                )
            }),
            Recipe::Compute(module, layout, words) => unsafe {
                let primary = primary.unwrap_or_else(|| {
                    self.vertex_compute_pipeline_primary(device, *module, *layout, None)
                });
                self.vertex_compute_fallback(device, words, *layout, r.fallback, primary)
            },
        }
    }
    pub unsafe fn compile_pending<'a>(
        &mut self,
        device: &ash::Device,
        pipelines: impl Iterator<Item = &'a PipelineRef>,
    ) -> Result<(), String> {
        unsafe { self.compile_pending_with_threads(device, pipelines, self.compile_threads) }
    }
    unsafe fn compile_pending_with_threads<'a>(
        &mut self,
        device: &ash::Device,
        pipelines: impl Iterator<Item = &'a PipelineRef>,
        threads: usize,
    ) -> Result<(), String> {
        unsafe { self.compile_pending_with_spawn(device, pipelines, threads, |_| Ok(())) }
    }
    unsafe fn compile_pending_with_spawn<'a>(
        &mut self,
        device: &ash::Device,
        pipelines: impl Iterator<Item = &'a PipelineRef>,
        threads: usize,
        admit: impl FnMut(usize) -> std::io::Result<()>,
    ) -> Result<(), String> {
        let requests: Vec<_> = pipelines
            .filter_map(|p| match p {
                PipelineRef::Pending(r) => Some(r),
                _ => None,
            })
            .collect();
        for r in &requests {
            if r.result.get().is_none() {
                let cached = match &r.key {
                    CompileKey::Graphics(key) => {
                        self.pipelines.contains_key(key)
                            || self.failed.contains_key(key)
                            || self.alternates.contains_key(key)
                    }
                    CompileKey::Compute(module, layout) => self
                        .vertex_compute
                        .contains_key(&compute_key(*module, *layout)),
                };
                if cached {
                    let result = unsafe { self.resolve_request(device, r, None) };
                    let _ = r.result.set(result);
                }
            }
        }
        let mut seen = HashSet::new();
        let missing: Vec<_> = requests
            .iter()
            .filter(|r| r.result.get().is_none() && seen.insert(r.key.clone()))
            .copied()
            .collect();
        if !missing.is_empty() {
            let before = self.stats.compile_us;
            let sum_before = self.stats.compile_sum_us;
            let count = missing.len();
            let started = Instant::now();
            // Cache flags are zero: Vulkan internally synchronizes concurrent
            // vkCreate*Pipelines calls on this SAME VkPipelineCache. Never add
            // EXTERNALLY_SYNCHRONIZED without also changing this contract.
            // https://docs.vulkan.org/spec/latest/chapters/pipelines.html#pipelines-cache
            let compiled = scoped_map_with_spawn(
                &missing,
                threads,
                |r| {
                    let start = Instant::now();
                    let result = unsafe { r.create(device, self.driver) };
                    (result, start.elapsed().as_micros() as u64)
                },
                admit,
            );
            // Publish every primary before running fallbacks: a spilled shader
            // can be another draw's primary, so merging one at a time could
            // compile it twice or orphan an already-created worker handle.
            let primaries: Vec<_> = missing
                .iter()
                .zip(compiled)
                .map(|(r, compiled)| match &r.recipe {
                    Recipe::Graphics(recipe, _) => recipe.with_info(|infos| unsafe {
                        self.pipeline_compiled(device, recipe.key(), infos, Some(compiled))
                    }),
                    Recipe::Compute(module, layout, _) => unsafe {
                        self.vertex_compute_pipeline_primary(
                            device,
                            *module,
                            *layout,
                            Some(compiled),
                        )
                    },
                })
                .collect();
            let mut results = HashMap::new();
            for (r, primary) in missing.into_iter().zip(primaries) {
                let result = unsafe { self.resolve_request(device, r, Some(primary)) };
                results.insert(r.key.clone(), result);
            }
            // Merge ALL results, including errors, so no successful handle leaks
            // and transient errors are returned once rather than recompiled here.
            let mut delivered = HashSet::new();
            for r in &requests {
                if let Some(result) = results.get(&r.key) {
                    if !delivered.insert(r.key.clone()) && result.is_ok() {
                        match r.key {
                            CompileKey::Graphics(_) => self.stats.pipeline_hits += 1,
                            CompileKey::Compute(..) => self.stats.compute_pipeline_hits += 1,
                        }
                    }
                    let _ = r.result.set(result.clone());
                }
            }
            let wall_us = started.elapsed().as_micros() as u64;
            self.stats.compile_us = before + wall_us;
            crate::profile_eprintln!("opgpu: phase=pipeline_compile_batch pipelines={count} threads={threads} compile_us={wall_us} compile_sum_us={}", self.stats.compile_sum_us - sum_before);
        }
        self.pending_compute.retain(|_, r| r.strong_count() != 0);
        for r in requests {
            r.result
                .get()
                .expect("compiled request")
                .as_ref()
                .map_err(Clone::clone)?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for PipelineRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready(p) => p.fmt(f),
            Self::Pending(r) => r.result.get().fmt(f),
        }
    }
}

#[cfg(test)]
#[path = "pipeline_batch_tests.rs"]
mod tests;
