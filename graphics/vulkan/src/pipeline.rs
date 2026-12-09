// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Device-owned objects, never retired while synchronous draws can use them.
use super::err;
use ash::vk::{self, Handle};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::CStr,
    path::PathBuf,
    time::Instant,
};

#[path = "pipeline_batch.rs"]
mod batch;
use batch::Creation;
pub(super) use batch::{GraphicsRecipe, MrtLayout, PipelineRef, COMPILE_FAILURE};
#[path = "pipeline_diagnostics.rs"]
mod diagnostics;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineStats {
    pub shader_modules_created: u64,
    pub shader_module_hits: u64,
    pub pipelines_created: u64,
    /// Graphics pipeline hits; compute pre-passes are counted separately.
    pub pipeline_hits: u64,
    pub compute_pipeline_hits: u64,
    pub distinct_keys: u64,
    pub pipeline_failures: u64,
    pub cached_failures: u64,
    pub spill_attempts: u64,
    /// Elapsed creation time: serial calls plus wall time of parallel phases.
    pub compile_us: u64,
    /// Sum of individual vkCreate*Pipelines durations, including failed attempts.
    pub compile_sum_us: u64,
    pub persistent_bytes_loaded: u64,
    pub persistence_disabled_moltenvk: bool,
}

#[derive(Clone, Debug)]
pub struct PipelineShaderInput {
    pub module_id: u64,
    pub stage: u32,
    pub spirv_bytes: usize,
    /// FNV-1a of the actual SPIR-V bytes; diagnostics, never cache identity.
    pub spirv_fingerprint: u64,
}

/// One actual vkCreateGraphicsPipelines call, including conversion, library
/// and native pipeline compilation. Cache hits never produce a record.
#[derive(Clone, Debug)]
pub struct PipelineCompilation {
    pub ordinal: u64,
    pub shaders: Vec<PipelineShaderInput>,
    pub compile_us: u64,
    pub success: bool,
}

/// Value key taken from the actual create infos, without pointers, padding or
/// dynamic values. HashMap compares the complete key after hashing, including
/// shader words in the module cache: hash collisions cannot alias shaders.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) struct PipelineKey(Vec<u64>);
/// Marks the colour attachment formats of an MRT key ("MRT\0").
const MRT_KEY_TAG: u64 = 0x4d52_5400;
impl PipelineKey {
    pub(super) fn texture_counts(&mut self, counts: [u32; 2]) {
        self.0.extend(counts.map(u64::from));
    }
    /// Render-pass compatibility of a multiple-render-target pipeline: the
    /// format of every colour attachment location (UNDEFINED = unused).
    /// Appended after the texture counts, only for MRT pipelines, so every
    /// single-attachment key is unchanged.
    pub(super) fn colour_attachments(&mut self, formats: &[vk::Format]) {
        self.0.push(MRT_KEY_TAG);
        self.0.push(formats.len() as u64);
        self.0.extend(formats.iter().map(|f| f.as_raw() as u64));
    }
    #[allow(clippy::too_many_arguments)]
    /// # Safety
    /// All create-info arrays and entry names must be live and valid for their
    /// counts, as required by vkCreateGraphicsPipelines.
    pub unsafe fn new(
        stages: &[vk::PipelineShaderStageCreateInfo<'_>],
        vertex: &vk::PipelineVertexInputStateCreateInfo<'_>,
        assembly: &vk::PipelineInputAssemblyStateCreateInfo<'_>,
        viewport: &vk::PipelineViewportStateCreateInfo<'_>,
        raster: &vk::PipelineRasterizationStateCreateInfo<'_>,
        ms: &vk::PipelineMultisampleStateCreateInfo<'_>,
        blend: &vk::PipelineColorBlendStateCreateInfo<'_>,
        depth: &vk::PipelineDepthStencilStateCreateInfo<'_>,
        dynamic: &vk::PipelineDynamicStateCreateInfo<'_>,
        colour_attachment: vk::Format,
        depth_attachment: Option<vk::Format>,
    ) -> Self {
        // This backend's immutable render-pass/layout contract: one colour
        // attachment of `colour_attachment` (BGRA8 for RGBA8 targets), optional
        // depth/stencil format, one subpass, one sample, no resolves/input/preserve attachments,
        // 96 push bytes for VS|PS|CS, entry main. prepare appends the per-stage
        // combined-image-sampler layout cardinalities to this complete key. No
        // specialization/tessellation/derivatives/extensions, create flags zero.
        // Load/store ops, layouts, dimensions and framebuffer handles do not
        // affect render-pass compatibility. Extend this recipe if that changes.
        let mut k = vec![
            colour_attachment.as_raw() as u64,
            depth_attachment.map_or(0, |format| format.as_raw() as u64),
            0,
            1,
            96,
            (vk::ShaderStageFlags::VERTEX
                | vk::ShaderStageFlags::FRAGMENT
                | vk::ShaderStageFlags::COMPUTE)
                .as_raw() as u64,
            stages.len() as u64,
        ];
        for s in stages {
            assert!(s.p_next.is_null() && s.p_specialization_info.is_null());
            // SAFETY: draw_resident supplies a static main entry name.
            assert_eq!(unsafe { CStr::from_ptr(s.p_name) }, c"main");
            k.extend([
                s.flags.as_raw() as u64,
                s.stage.as_raw() as u64,
                s.module.as_raw(),
            ]);
        }
        assert!(
            vertex.p_next.is_null()
                && assembly.p_next.is_null()
                && viewport.p_next.is_null()
                && raster.p_next.is_null()
                && ms.p_next.is_null()
                && blend.p_next.is_null()
                && depth.p_next.is_null()
                && dynamic.p_next.is_null()
        );
        k.extend([
            vertex.flags.as_raw() as u64,
            vertex.vertex_binding_description_count as u64,
        ]);
        // SAFETY: create infos point to live draw-local arrays. Zero counts may
        // carry null pointers, which must not be passed to from_raw_parts.
        unsafe {
            for i in 0..vertex.vertex_binding_description_count as usize {
                let b = &*vertex.p_vertex_binding_descriptions.add(i);
                k.extend([
                    b.binding as u64,
                    b.stride as u64,
                    b.input_rate.as_raw() as u64,
                ]);
            }
            k.push(vertex.vertex_attribute_description_count as u64);
            for i in 0..vertex.vertex_attribute_description_count as usize {
                let a = &*vertex.p_vertex_attribute_descriptions.add(i);
                k.extend([
                    a.location as u64,
                    a.binding as u64,
                    a.format.as_raw() as u64,
                    a.offset as u64,
                ]);
            }
            k.extend([
                assembly.flags.as_raw() as u64,
                assembly.topology.as_raw() as u64,
                assembly.primitive_restart_enable as u64,
                viewport.flags.as_raw() as u64,
                viewport.viewport_count as u64,
                viewport.scissor_count as u64,
                raster.flags.as_raw() as u64,
                raster.depth_clamp_enable as u64,
                raster.rasterizer_discard_enable as u64,
                raster.polygon_mode.as_raw() as u64,
                raster.cull_mode.as_raw() as u64,
                raster.front_face.as_raw() as u64,
                raster.depth_bias_enable as u64,
                raster.line_width.to_bits() as u64,
                ms.flags.as_raw() as u64,
                ms.rasterization_samples.as_raw() as u64,
                ms.sample_shading_enable as u64,
                ms.min_sample_shading.to_bits() as u64,
                ms.alpha_to_coverage_enable as u64,
                ms.alpha_to_one_enable as u64,
            ]);
            for i in 0..ms.rasterization_samples.as_raw().div_ceil(32) as usize {
                k.push(if ms.p_sample_mask.is_null() {
                    u32::MAX
                } else {
                    *ms.p_sample_mask.add(i)
                } as u64);
            }
            k.extend([
                blend.flags.as_raw() as u64,
                blend.logic_op_enable as u64,
                blend.logic_op.as_raw() as u64,
                blend.attachment_count as u64,
            ]);
            for i in 0..blend.attachment_count as usize {
                let b = &*blend.p_attachments.add(i);
                k.extend([
                    b.blend_enable as u64,
                    b.src_color_blend_factor.as_raw() as u64,
                    b.dst_color_blend_factor.as_raw() as u64,
                    b.color_blend_op.as_raw() as u64,
                    b.src_alpha_blend_factor.as_raw() as u64,
                    b.dst_alpha_blend_factor.as_raw() as u64,
                    b.alpha_blend_op.as_raw() as u64,
                    b.color_write_mask.as_raw() as u64,
                ]);
            }
            k.extend([
                depth.flags.as_raw() as u64,
                depth.depth_test_enable as u64,
                depth.depth_write_enable as u64,
                depth.depth_compare_op.as_raw() as u64,
                depth.depth_bounds_test_enable as u64,
                depth.stencil_test_enable as u64,
                depth.min_depth_bounds.to_bits() as u64,
                depth.max_depth_bounds.to_bits() as u64,
            ]);
            for s in [depth.front, depth.back] {
                k.extend([
                    s.fail_op.as_raw() as u64,
                    s.pass_op.as_raw() as u64,
                    s.depth_fail_op.as_raw() as u64,
                    s.compare_op.as_raw() as u64,
                    s.compare_mask as u64,
                    s.write_mask as u64,
                ]);
            }
            k.extend([
                dynamic.flags.as_raw() as u64,
                dynamic.dynamic_state_count as u64,
            ]);
            let states: Vec<_> = (0..dynamic.dynamic_state_count as usize)
                .map(|i| *dynamic.p_dynamic_states.add(i))
                .collect();
            // Only these five values are excluded from the key. All must be
            // dynamic; otherwise excluding their static values would be wrong.
            for state in [
                vk::DynamicState::VIEWPORT,
                vk::DynamicState::SCISSOR,
                vk::DynamicState::BLEND_CONSTANTS,
                vk::DynamicState::STENCIL_REFERENCE,
                vk::DynamicState::DEPTH_BIAS,
            ] {
                assert!(states.contains(&state));
            }
            k.extend(states.iter().map(|s| s.as_raw() as u64));
        }
        k.push(
            crate::float_mode::FloatMode::global().expect("validated OPGPU_FLOAT at startup")
                as u64,
        );
        Self(k)
    }
}

#[derive(Clone, Debug, Default)]
pub struct PipelineKeyStats {
    pub distinct: BTreeMap<String, usize>,
    pub changes: BTreeMap<String, u64>,
}
#[derive(Default)]
struct KeyHistogram {
    values: BTreeMap<String, HashSet<u64>>,
    changes: BTreeMap<String, u64>,
    previous: BTreeMap<String, u64>,
}
impl KeyHistogram {
    fn record(&mut self, key: &PipelineKey) {
        let fields = key.field_values().unwrap_or_else(|| {
            key.0
                .iter()
                .enumerate()
                .map(|(i, &v)| (format!("word.{i}"), v))
                .collect()
        });
        for (name, value) in &fields {
            self.values.entry(name.clone()).or_default().insert(*value);
            if self.previous.get(name).is_some_and(|v| v != value) {
                *self.changes.entry(name.clone()).or_default() += 1;
            }
        }
        self.previous = fields.into_iter().collect();
    }
    fn stats(&self) -> PipelineKeyStats {
        PipelineKeyStats {
            distinct: self
                .values
                .iter()
                .map(|(n, v)| (n.clone(), v.len()))
                .collect(),
            changes: self.changes.clone(),
        }
    }
}
impl PipelineKey {
    // Names follow the complete create-info recipe above, including variable
    // vertex/stage/attachment arrays. Only used on actual creations.
    fn field_values(&self) -> Option<Vec<(String, u64)>> {
        let mut at = 0;
        let mut fields = Vec::new();
        let mut take = |name: String| -> Option<u64> {
            let v = *self.0.get(at)?;
            at += 1;
            fields.push((name, v));
            Some(v)
        };
        let mut n = 0;
        for name in [
            "colour_format",
            "depth_format",
            "subpass",
            "samples",
            "push_bytes",
            "push_stages",
            "stage_count",
        ] {
            n = take(name.into())?;
        }
        for stage in 0..n {
            for name in ["flags", "stage", "module"] {
                take(format!("stage.{stage}.{name}"))?;
            }
        }
        take("vertex.flags".into())?;
        let n = take("vertex.binding_count".into())?;
        for i in 0..n {
            for f in ["binding", "stride", "rate"] {
                take(format!("vertex.binding.{i}.{f}"))?;
            }
        }
        let n = take("vertex.attribute_count".into())?;
        for i in 0..n {
            for f in ["location", "binding", "format", "offset"] {
                take(format!("vertex.attribute.{i}.{f}"))?;
            }
        }
        for name in [
            "assembly.flags",
            "topology",
            "primitive_restart",
            "viewport.flags",
            "viewport.count",
            "scissor.count",
            "raster.flags",
            "raster.depth_clamp",
            "raster.discard",
            "raster.polygon_mode",
            "raster.cull_mode",
            "raster.front_face",
            "raster.depth_bias",
            "raster.line_width",
            "ms.flags",
        ] {
            take(name.into())?;
        }
        let samples = take("ms.samples".into())?;
        for name in [
            "ms.sample_shading",
            "ms.min_sample_shading",
            "ms.alpha_to_coverage",
            "ms.alpha_to_one",
        ] {
            take(name.into())?;
        }
        for i in 0..samples.div_ceil(32) {
            take(format!("ms.sample_mask.{i}"))?;
        }
        for name in ["blend.flags", "blend.logic_enable", "blend.logic_op"] {
            take(name.into())?;
        }
        let n = take("blend.attachment_count".into())?;
        for i in 0..n {
            for name in [
                "enable",
                "src_colour",
                "dst_colour",
                "colour_op",
                "src_alpha",
                "dst_alpha",
                "alpha_op",
                "write_mask",
            ] {
                take(format!("blend.{i}.{name}"))?;
            }
        }
        for name in [
            "depth.flags",
            "depth.test",
            "depth.write",
            "depth.compare",
            "depth.bounds",
            "stencil.test",
            "depth.min_bounds",
            "depth.max_bounds",
        ] {
            take(name.into())?;
        }
        for face in ["front", "back"] {
            for name in [
                "fail",
                "pass",
                "depth_fail",
                "compare",
                "compare_mask",
                "write_mask",
            ] {
                take(format!("stencil.{face}.{name}"))?;
            }
        }
        take("dynamic.flags".into())?;
        let n = take("dynamic.count".into())?;
        for i in 0..n {
            take(format!("dynamic.state.{i}"))?;
        }
        take("float_mode".into())?;
        drop(take);
        if at + 2 <= self.0.len() {
            fields.push(("textures.vs".into(), self.0[at]));
            fields.push(("textures.ps".into(), self.0[at + 1]));
            at += 2;
        }
        if self.0.get(at) == Some(&MRT_KEY_TAG) {
            let n = *self.0.get(at + 1)? as usize;
            for i in 0..n {
                fields.push((format!("colour_attachment.{i}"), *self.0.get(at + 2 + i)?));
            }
            at += 2 + n;
        }
        if at == self.0.len() {
            Some(fields)
        } else {
            None
        }
    }
}

pub(super) fn dynamic_blend_supported(
    extension: bool,
    features: &vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT<'_>,
) -> bool {
    extension
        && features.extended_dynamic_state3_color_blend_enable != 0
        && features.extended_dynamic_state3_color_blend_equation != 0
        && features.extended_dynamic_state3_color_write_mask != 0
}

fn compute_key(
    module: vk::ShaderModule,
    layout: vk::PipelineLayout,
) -> (
    vk::ShaderModule,
    vk::PipelineLayout,
    crate::float_mode::FloatMode,
) {
    (
        module,
        layout,
        crate::float_mode::FloatMode::global().expect("validated OPGPU_FLOAT at startup"),
    )
}

pub(super) struct PipelineStore {
    pub layout: vk::PipelineLayout,
    texture_layouts: HashMap<[u32; 2], (vk::PipelineLayout, [vk::DescriptorSetLayout; 2])>,
    vertex_compute: HashMap<
        (
            vk::ShaderModule,
            vk::PipelineLayout,
            crate::float_mode::FloatMode,
        ),
        vk::Pipeline,
    >,
    pending_compute: HashMap<
        (
            vk::ShaderModule,
            vk::PipelineLayout,
            crate::float_mode::FloatMode,
        ),
        std::sync::Weak<batch::Request>,
    >,
    driver: vk::PipelineCache,
    compile_threads: usize,
    shaders: HashMap<Vec<u32>, vk::ShaderModule>,
    pub(super) shader_identities:
        super::preparation::Cache<super::preparation::ShaderIdentity, vk::ShaderModule, 128>,
    shader_inputs: HashMap<vk::ShaderModule, (u64, usize, u64)>,
    pub compilations: Vec<PipelineCompilation>,
    pipelines: HashMap<PipelineKey, vk::Pipeline>,
    failed: HashMap<PipelineKey, String>,
    // Successful scalar -> alternate-key aliases. The alternate pipeline and
    // its shader modules still live under their own complete cache identities.
    alternates: HashMap<PipelineKey, PipelineKey>,
    seen: HashSet<PipelineKey>,
    path: Option<PathBuf>,
    pub stats: PipelineStats,
    histogram: KeyHistogram,
    diagnostics: diagnostics::PipelineDiagnostics,
}
impl PipelineStore {
    pub fn key_stats(&self) -> PipelineKeyStats {
        self.histogram.stats()
    }
    pub fn begin_submit(&mut self) {
        self.pending_compute.retain(|_, r| r.strong_count() != 0);
        self.seen.clear();
        self.stats.distinct_keys = 0;
    }
    fn seen(&mut self, key: &PipelineKey) {
        self.seen.insert(key.clone());
        self.stats.distinct_keys = self.seen.len() as u64;
    }

    #[cfg(test)]
    pub fn empty_for_teardown_test() -> Self {
        Self {
            layout: vk::PipelineLayout::null(),
            texture_layouts: HashMap::new(),
            vertex_compute: HashMap::new(),
            pending_compute: HashMap::new(),
            driver: vk::PipelineCache::null(),
            compile_threads: batch::compile_threads(),
            shaders: HashMap::new(),
            shader_identities: Default::default(),
            shader_inputs: HashMap::new(),
            compilations: Vec::new(),
            pipelines: HashMap::new(),
            failed: HashMap::new(),
            alternates: HashMap::new(),
            seen: HashSet::new(),
            path: None,
            stats: PipelineStats::default(),
            histogram: KeyHistogram::default(),
            diagnostics: Default::default(),
        }
    }

    pub unsafe fn new(
        device: &ash::Device,
        props: &vk::PhysicalDeviceProperties,
        driver_uuid: [u8; 16],
        moltenvk: bool,
    ) -> Result<Self, String> {
        // An explicitly supplied directory is the only persistence opt-in.
        let requested = std::env::var_os("OPGPU_PIPELINE_CACHE_DIR");
        // MEASURED S24 r13: 140 MB of cached MSL eagerly recompiled for 258 s
        // before submit 1, exceeding the transport completion timeout. Never
        // read, create a directory, or save a persistent cache on MoltenVK.
        let path = if persistence_allowed(moltenvk) {
            requested
                .map(|p| cache_path(PathBuf::from(p), props, driver_uuid))
                .transpose()?
        } else {
            if requested.is_some() {
                crate::profile_eprintln!("opgpu: ignoring OPGPU_PIPELINE_CACHE_DIR: persistence disabled on MoltenVK (eager library compilation); in-process caches remain enabled");
            }
            None
        };
        let bytes = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_default();
        let bytes = if compatible(&bytes, props) {
            bytes
        } else {
            Vec::new()
        };
        // SAFETY: driver cache data was checked against Vulkan's version-one
        // header. Rejected driver payloads fall back to an empty driver cache.
        let (driver, loaded) = match unsafe {
            device.create_pipeline_cache(
                &vk::PipelineCacheCreateInfo::default().initial_data(&bytes),
                None,
            )
        } {
            Ok(driver) => (driver, bytes.len() as u64),
            Err(_) => (
                unsafe {
                    device.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(), None)
                }
                .map_err(err("pipeline cache"))?,
                0,
            ),
        };
        let push = [vk::PushConstantRange::default()
            .stage_flags(
                vk::ShaderStageFlags::VERTEX
                    | vk::ShaderStageFlags::FRAGMENT
                    | vk::ShaderStageFlags::COMPUTE,
            )
            .size(96)];
        let layout = match unsafe {
            device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&push),
                None,
            )
        } {
            Ok(layout) => layout,
            Err(e) => {
                unsafe {
                    device.destroy_pipeline_cache(driver, None);
                }
                return Err(format!("pipeline layout: {e:?}"));
            }
        };
        Ok(Self {
            layout,
            texture_layouts: HashMap::new(),
            vertex_compute: HashMap::new(),
            pending_compute: HashMap::new(),
            driver,
            compile_threads: batch::compile_threads(),
            shaders: HashMap::new(),
            shader_identities: Default::default(),
            shader_inputs: HashMap::new(),
            compilations: Vec::new(),
            pipelines: HashMap::new(),
            failed: HashMap::new(),
            alternates: HashMap::new(),
            seen: HashSet::new(),
            path,
            histogram: KeyHistogram::default(),
            diagnostics: diagnostics::PipelineDiagnostics::from_env(),
            stats: PipelineStats {
                persistent_bytes_loaded: loaded,
                persistence_disabled_moltenvk: moltenvk,
                ..Default::default()
            },
        })
    }
    pub unsafe fn texture_layout(
        &mut self,
        d: &ash::Device,
        counts: [u32; 2],
    ) -> Result<(vk::PipelineLayout, [vk::DescriptorSetLayout; 2]), String> {
        if counts == [0, 0] {
            return Ok((self.layout, [vk::DescriptorSetLayout::null(); 2]));
        }
        if let Some(v) = self.texture_layouts.get(&counts) {
            return Ok(*v);
        }
        let mut sets = [vk::DescriptorSetLayout::null(); 2];
        for stage in 0..2 {
            let bindings: Vec<_> = (0..counts[stage])
                .map(|n| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(n)
                        .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                        .descriptor_count(1)
                        .stage_flags(if stage == 0 {
                            // The VS set is also read by the VS export
                            // prepass (a compute pipeline on this layout).
                            vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::COMPUTE
                        } else {
                            vk::ShaderStageFlags::FRAGMENT
                        })
                })
                .collect();
            match unsafe {
                d.create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
            } {
                Ok(layout) => sets[stage] = layout,
                Err(e) => {
                    for old in sets {
                        unsafe {
                            d.destroy_descriptor_set_layout(old, None);
                        }
                    }
                    return Err(format!("texture descriptor layout: {e:?}"));
                }
            }
        }
        let push = [vk::PushConstantRange::default()
            .stage_flags(
                vk::ShaderStageFlags::VERTEX
                    | vk::ShaderStageFlags::FRAGMENT
                    | vk::ShaderStageFlags::COMPUTE,
            )
            .size(96)];
        let layout = match unsafe {
            d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&sets)
                    .push_constant_ranges(&push),
                None,
            )
        } {
            Ok(layout) => layout,
            Err(e) => {
                for set in sets {
                    unsafe {
                        d.destroy_descriptor_set_layout(set, None);
                    }
                }
                return Err(format!("texture pipeline layout: {e:?}"));
            }
        };
        self.texture_layouts.insert(counts, (layout, sets));
        Ok((layout, sets))
    }
    pub unsafe fn vertex_compute_pipeline(
        &mut self,
        device: &ash::Device,
        words: &[u32],
        layout: vk::PipelineLayout,
        fallback: Option<fn(&[u32]) -> Result<Vec<u32>, String>>,
    ) -> Result<vk::Pipeline, String> {
        let module = unsafe { self.shader(device, words)? };
        let primary = unsafe { self.vertex_compute_pipeline_primary(device, module, layout, None) };
        unsafe { self.vertex_compute_fallback(device, words, layout, fallback, primary) }
    }
    unsafe fn vertex_compute_fallback(
        &mut self,
        device: &ash::Device,
        words: &[u32],
        layout: vk::PipelineLayout,
        fallback: Option<fn(&[u32]) -> Result<Vec<u32>, String>>,
        primary: Result<vk::Pipeline, String>,
    ) -> Result<vk::Pipeline, String> {
        match (primary, fallback) {
            (Err(_), Some(fallback)) => {
                self.stats.spill_attempts += 1;
                let alternate = fallback(words)?;
                let p = unsafe { self.vertex_compute_pipeline(device, &alternate, layout, None) }?;
                let key = compute_key(self.shaders[words], layout);
                self.vertex_compute.insert(key, p);
                // Both shader keys alias the same owned pipeline; teardown deduplicates.
                Ok(p)
            }
            (result, _) => result,
        }
    }
    pub unsafe fn vertex_compute_pipeline_primary(
        &mut self,
        device: &ash::Device,
        module: vk::ShaderModule,
        layout: vk::PipelineLayout,
        compiled: Option<(Creation, u64)>,
    ) -> Result<vk::Pipeline, String> {
        unsafe {
            let key = compute_key(module, layout);
            if let Some(&p) = self.vertex_compute.get(&key) {
                self.stats.compute_pipeline_hits += 1;
                return Ok(p);
            }
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main");
            let (result, compile_us) = compiled.unwrap_or_else(|| {
                let started = Instant::now();
                let result = device.create_compute_pipelines(
                    self.driver,
                    &[vk::ComputePipelineCreateInfo::default()
                        .stage(stage)
                        .layout(layout)],
                    None,
                );
                (result, started.elapsed().as_micros() as u64)
            });
            self.stats.compile_us += compile_us;
            self.stats.compile_sum_us += compile_us;
            let (module_id, spirv_bytes, spirv_fingerprint) = self.shader_inputs[&module];
            let measurement = PipelineCompilation {
                ordinal: self.compilations.len() as u64 + 1,
                shaders: vec![PipelineShaderInput {
                    module_id,
                    stage: vk::ShaderStageFlags::COMPUTE.as_raw(),
                    spirv_bytes,
                    spirv_fingerprint,
                }],
                compile_us,
                success: result.is_ok(),
            };
            crate::profile_eprintln!("opgpu: phase=pipeline_compile {measurement:?}");
            self.diagnostics.compute(module, layout, &measurement);
            self.compilations.push(measurement);
            match result {
                Ok(p) => {
                    self.stats.pipelines_created += 1;
                    self.vertex_compute.insert(key, p[0]);
                    Ok(p[0])
                }
                Err((pipelines, error)) => {
                    for p in pipelines {
                        device.destroy_pipeline(p, None);
                    }
                    self.stats.pipeline_failures += 1;
                    Err(format!("vertex prepass pipeline: {error:?}"))
                }
            }
        }
    }
    pub unsafe fn shader_owned(
        &mut self,
        device: &ash::Device,
        words: &std::sync::Arc<[u32]>,
    ) -> Result<vk::ShaderModule, String> {
        let key = super::preparation::ShaderIdentity(words.clone());
        if let Some(module) = self.shader_identities.get(&key) {
            self.stats.shader_module_hits += 1;
            return Ok(module);
        }
        let module = unsafe { self.shader(device, words) }?;
        self.shader_identities.insert(key, module);
        Ok(module)
    }
    pub unsafe fn shader(
        &mut self,
        device: &ash::Device,
        words: &[u32],
    ) -> Result<vk::ShaderModule, String> {
        if let Some(&module) = self.shaders.get(words) {
            self.stats.shader_module_hits += 1;
            return Ok(module);
        }
        let module = unsafe {
            device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(words), None)
        }
        .map_err(err("shader module"))?;
        self.shaders.insert(words.to_vec(), module);
        self.stats.shader_modules_created += 1;
        let fingerprint = words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            });
        self.shader_inputs.insert(
            module,
            (
                self.stats.shader_modules_created,
                words.len() * 4,
                fingerprint,
            ),
        );
        Ok(module)
    }
    /// Retry only the deterministic AGX compiler refusal, before any commands
    /// are recorded. Transient allocation/device failures retain their cause.
    pub unsafe fn pipeline_with_fallback(
        &mut self,
        device: &ash::Device,
        key: PipelineKey,
        infos: &[vk::GraphicsPipelineCreateInfo<'_>],
        words: [&[u32]; 2],
        fallback: Option<fn(&[u32]) -> Result<Vec<u32>, String>>,
    ) -> Result<vk::Pipeline, String> {
        unsafe { self.pipeline_with_fallback_compiled(device, key, infos, words, fallback, None) }
    }
    pub unsafe fn pipeline_with_fallback_compiled(
        &mut self,
        device: &ash::Device,
        key: PipelineKey,
        infos: &[vk::GraphicsPipelineCreateInfo<'_>],
        words: [&[u32]; 2],
        fallback: Option<fn(&[u32]) -> Result<Vec<u32>, String>>,
        primary: Option<Result<vk::Pipeline, String>>,
    ) -> Result<vk::Pipeline, String> {
        if let Some(alternate) = self.alternates.get(&key).cloned() {
            // An alias is installed only for a cached success or deterministic
            // rejection, so this lookup cannot create using the scalar infos.
            return unsafe { self.pipeline(device, alternate, infos) }
                .map_err(|e| format!("graphics pipeline spill failed: {e}"));
        }
        let primary =
            primary.unwrap_or_else(|| unsafe { self.pipeline(device, key.clone(), infos) });
        let error = match primary {
            Ok(pipeline) => return Ok(pipeline),
            Err(e) => e,
        };
        let Some(fallback) =
            fallback.filter(|_| error == "graphics pipeline: ERROR_INITIALIZATION_FAILED")
        else {
            return Err(error);
        };
        self.stats.spill_attempts += 1;
        let result = (|| {
            let vs = fallback(words[0])?;
            let ps = fallback(words[1])?;
            let modules = [unsafe { self.shader(device, &vs)? }, unsafe {
                self.shader(device, &ps)?
            }];
            assert_eq!(infos.len(), 1);
            assert_eq!(infos[0].stage_count, 2);
            let mut stages = unsafe { std::slice::from_raw_parts(infos[0].p_stages, 2) }.to_vec();
            for (stage, module) in stages.iter_mut().zip(modules) {
                stage.module = module;
            }
            let mut alternate = key.clone();
            assert_eq!(alternate.0[6], 2);
            for (i, module) in modules.iter().enumerate() {
                alternate.0[9 + i * 3] = module.as_raw();
            }
            let retry = [vk::GraphicsPipelineCreateInfo {
                p_stages: stages.as_ptr(),
                ..infos[0]
            }];
            let result = unsafe { self.pipeline(device, alternate.clone(), &retry) };
            if result.is_ok() || self.failed.contains_key(&alternate) {
                self.alternates.insert(key.clone(), alternate);
            }
            result
        })();
        result.map_err(|e| format!("graphics pipeline spill failed: {e}"))
    }

    pub unsafe fn pipeline(
        &mut self,
        device: &ash::Device,
        key: PipelineKey,
        infos: &[vk::GraphicsPipelineCreateInfo<'_>],
    ) -> Result<vk::Pipeline, String> {
        unsafe { self.pipeline_compiled(device, key, infos, None) }
    }
    pub unsafe fn pipeline_compiled(
        &mut self,
        device: &ash::Device,
        key: PipelineKey,
        infos: &[vk::GraphicsPipelineCreateInfo<'_>],
        compiled: Option<(Creation, u64)>,
    ) -> Result<vk::Pipeline, String> {
        if let Some(&pipeline) = self.pipelines.get(&key) {
            self.seen(&key);
            self.stats.pipeline_hits += 1;
            return Ok(pipeline);
        }
        if let Some(error) = self.failed.get(&key) {
            self.stats.cached_failures += 1;
            return Err(error.clone());
        }
        let (result, compile_us) = compiled.unwrap_or_else(|| {
            let started = Instant::now();
            let result = unsafe { device.create_graphics_pipelines(self.driver, infos, None) };
            (result, started.elapsed().as_micros() as u64)
        });
        self.stats.compile_us += compile_us;
        self.stats.compile_sum_us += compile_us;
        // SAFETY: as for vkCreateGraphicsPipelines, the caller keeps these
        // stage arrays live. Each graphics pipeline in this backend has stages.
        let shaders = infos
            .iter()
            .filter(|info| info.stage_count != 0)
            .flat_map(|info| unsafe {
                std::slice::from_raw_parts(info.p_stages, info.stage_count as usize)
            })
            .filter_map(|s| {
                self.shader_inputs.get(&s.module).map(
                    |&(module_id, spirv_bytes, spirv_fingerprint)| PipelineShaderInput {
                        module_id,
                        stage: s.stage.as_raw(),
                        spirv_bytes,
                        spirv_fingerprint,
                    },
                )
            })
            .collect();
        let measurement = PipelineCompilation {
            ordinal: self.compilations.len() as u64 + 1,
            shaders,
            compile_us,
            success: result.is_ok(),
        };
        crate::profile_eprintln!("opgpu: phase=pipeline_compile {measurement:?}");
        self.diagnostics.graphics(&key, &measurement);
        self.compilations.push(measurement);
        match result {
            Ok(pipelines) => {
                self.stats.pipelines_created += 1;
                self.histogram.record(&key);
                self.seen(&key);
                self.pipelines.insert(key, pipelines[0]);
                Ok(pipelines[0])
            }
            Err((pipelines, error)) => {
                for p in pipelines {
                    unsafe {
                        device.destroy_pipeline(p, None);
                    }
                }
                self.stats.pipeline_failures += 1;
                let message = format!("graphics pipeline: {error:?}");
                // Cache only deterministic compiler rejection. Do not turn
                // transient device/allocation failures into permanent failures.
                if error == vk::Result::ERROR_INITIALIZATION_FAILED {
                    self.failed.insert(key, message.clone());
                }
                Err(message)
            }
        }
    }
    pub fn save(&self, device: &ash::Device) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let bytes = unsafe { device.get_pipeline_cache_data(self.driver) }
            .map_err(err("pipeline cache data"))?;
        // A sibling temporary file makes interrupted writes harmless; independent
        // runtimes may replace one another's compatible cache (performance only).
        static NEXT_SAVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let serial = NEXT_SAVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = path.with_extension(format!("{}-{serial}.tmp", std::process::id()));
        std::fs::write(&temp, bytes).map_err(|e| format!("{}: {e}", temp.display()))?;
        std::fs::rename(&temp, path).map_err(|e| format!("{}: {e}", path.display()))
    }
    pub unsafe fn destroy(&mut self, device: &ash::Device) {
        self.shader_identities.clear();
        unsafe {
            let mut compute = HashSet::new();
            for (_, p) in self.vertex_compute.drain() {
                if compute.insert(p) {
                    device.destroy_pipeline(p, None);
                }
            }
            for (_, p) in self.pipelines.drain() {
                device.destroy_pipeline(p, None);
            }
            for (_, (layout, sets)) in self.texture_layouts.drain() {
                device.destroy_pipeline_layout(layout, None);
                for set in sets {
                    device.destroy_descriptor_set_layout(set, None);
                }
            }
            for (_, s) in self.shaders.drain() {
                device.destroy_shader_module(s, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_pipeline_cache(self.driver, None);
        }
    }
}

fn persistence_allowed(moltenvk: bool) -> bool {
    !moltenvk
}

fn cache_path(
    dir: PathBuf,
    props: &vk::PhysicalDeviceProperties,
    driver: [u8; 16],
) -> Result<PathBuf, String> {
    cache_path_for_mode(dir, props, driver, crate::float_mode::FloatMode::global()?)
}

fn cache_path_for_mode(
    dir: PathBuf,
    props: &vk::PhysicalDeviceProperties,
    driver: [u8; 16],
    float_mode: crate::float_mode::FloatMode,
) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err(
            "OPGPU_PIPELINE_CACHE_DIR must be an absolute host directory outside git repositories"
                .into(),
        );
    }
    // Reject repo paths, including paths reached through symlinks, before writing
    // a compiler cache that may contain guest shader material.
    let mut ancestor = dir.as_path();
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or("cache directory has no existing ancestor")?;
    }
    let root = ancestor.canonicalize().map_err(|e| e.to_string())?;
    if root.ancestors().any(|p| p.join(".git").exists()) {
        return Err("OPGPU_PIPELINE_CACHE_DIR must be outside git repositories".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("pipeline cache directory: {e}"))?;
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(dir.join(format!(
        "opgpu-float-v1-{}-{}-{}-{:08x}-{:08x}-{:08x}.bin",
        float_mode.name(),
        hex(&driver),
        hex(&props.pipeline_cache_uuid),
        props.vendor_id,
        props.device_id,
        props.driver_version
    )))
}
fn compatible(bytes: &[u8], props: &vk::PhysicalDeviceProperties) -> bool {
    if bytes.len() < 32 {
        return false;
    }
    let word = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    word(0) == 32
        && word(4) == 1
        && word(8) == props.vendor_id
        && word(12) == props.device_id
        && bytes[16..32] == props.pipeline_cache_uuid
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn float_policy_separates_pipeline_keys_and_persistent_namespaces() {
        use crate::float_mode::FloatMode;
        let states = [
            vk::DynamicState::VIEWPORT,
            vk::DynamicState::SCISSOR,
            vk::DynamicState::BLEND_CONSTANTS,
            vk::DynamicState::STENCIL_REFERENCE,
            vk::DynamicState::DEPTH_BIAS,
        ];
        let mut recipe = Recipe::default();
        recipe.stages =
            [vk::ShaderStageFlags::VERTEX, vk::ShaderStageFlags::FRAGMENT].map(|stage| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(stage)
                    .name(c"main")
            });
        recipe.dynamic = recipe.dynamic.dynamic_states(&states);
        recipe.ms.rasterization_samples = vk::SampleCountFlags::TYPE_1;
        let mut fast = recipe.key();
        let mut exact = fast.clone();
        *fast.0.last_mut().unwrap() = FloatMode::Fast as u64;
        *exact.0.last_mut().unwrap() = FloatMode::Exact as u64;
        assert_ne!(fast, exact);
        assert_ne!(fast.field_values(), exact.field_values());
        let dir = std::env::temp_dir();
        let props = vk::PhysicalDeviceProperties::default();
        assert_ne!(
            cache_path_for_mode(dir.clone(), &props, [0; 16], FloatMode::Fast).unwrap(),
            cache_path_for_mode(dir, &props, [0; 16], FloatMode::Exact).unwrap()
        );
    }

    #[derive(Clone, Default)]
    struct Recipe<'a> {
        stages: [vk::PipelineShaderStageCreateInfo<'a>; 2],
        vertex: vk::PipelineVertexInputStateCreateInfo<'a>,
        assembly: vk::PipelineInputAssemblyStateCreateInfo<'a>,
        viewport: vk::PipelineViewportStateCreateInfo<'a>,
        raster: vk::PipelineRasterizationStateCreateInfo<'a>,
        ms: vk::PipelineMultisampleStateCreateInfo<'a>,
        blend: vk::PipelineColorBlendStateCreateInfo<'a>,
        depth: vk::PipelineDepthStencilStateCreateInfo<'a>,
        dynamic: vk::PipelineDynamicStateCreateInfo<'a>,
        colour_attachment: vk::Format,
        depth_attachment: Option<vk::Format>,
    }
    impl Recipe<'_> {
        fn key(&self) -> PipelineKey {
            // SAFETY: test arrays outlive each fixture key calculation.
            unsafe {
                PipelineKey::new(
                    &self.stages,
                    &self.vertex,
                    &self.assembly,
                    &self.viewport,
                    &self.raster,
                    &self.ms,
                    &self.blend,
                    &self.depth,
                    &self.dynamic,
                    self.colour_attachment,
                    self.depth_attachment,
                )
            }
        }
    }
    #[test]
    fn shader_and_pipeline_lookups_reuse_handles_and_remember_compiler_rejections() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static MODULE_CALLS: AtomicU64 = AtomicU64::new(0);
        static PIPELINE_CALLS: AtomicU64 = AtomicU64::new(0);
        static PIPELINE_DESTROYS: AtomicU64 = AtomicU64::new(0);
        static MODULE_DESTROYS: AtomicU64 = AtomicU64::new(0);
        unsafe extern "system" fn shader(
            _: vk::Device,
            _: *const vk::ShaderModuleCreateInfo<'_>,
            _: *const vk::AllocationCallbacks<'_>,
            out: *mut vk::ShaderModule,
        ) -> vk::Result {
            unsafe {
                *out = vk::ShaderModule::from_raw(MODULE_CALLS.fetch_add(1, Relaxed) + 1);
            }
            vk::Result::SUCCESS
        }
        unsafe extern "system" fn pipeline(
            _: vk::Device,
            _: vk::PipelineCache,
            count: u32,
            info: *const vk::GraphicsPipelineCreateInfo<'_>,
            _: *const vk::AllocationCallbacks<'_>,
            out: *mut vk::Pipeline,
        ) -> vk::Result {
            assert_eq!(count, 1);
            let call = PIPELINE_CALLS.fetch_add(1, Relaxed) + 1;
            unsafe {
                if (*info).flags.is_empty() {
                    *out = vk::Pipeline::from_raw(call);
                    vk::Result::SUCCESS
                } else {
                    *out = vk::Pipeline::null();
                    vk::Result::ERROR_INITIALIZATION_FAILED
                }
            }
        }
        unsafe extern "system" fn destroy(
            _: vk::Device,
            pipeline: vk::Pipeline,
            _: *const vk::AllocationCallbacks<'_>,
        ) {
            if pipeline != vk::Pipeline::null() {
                PIPELINE_DESTROYS.fetch_add(1, Relaxed);
            }
        }
        unsafe extern "system" fn destroy_module(
            _: vk::Device,
            _: vk::ShaderModule,
            _: *const vk::AllocationCallbacks<'_>,
        ) {
            MODULE_DESTROYS.fetch_add(1, Relaxed);
        }
        unsafe extern "system" fn destroy_layout(
            _: vk::Device,
            _: vk::PipelineLayout,
            _: *const vk::AllocationCallbacks<'_>,
        ) {
        }
        unsafe extern "system" fn destroy_cache(
            _: vk::Device,
            _: vk::PipelineCache,
            _: *const vk::AllocationCallbacks<'_>,
        ) {
        }
        // SAFETY: the cache calls only these typed mock entry points. No loader,
        // GPU or submit is involved; all returned handles are owned by the test.
        let device = unsafe {
            ash::Device::load_with(
                |name| {
                    if name == c"vkCreateShaderModule" {
                        shader as *const () as *const _
                    } else if name == c"vkCreateGraphicsPipelines" {
                        pipeline as *const () as *const _
                    } else if name == c"vkDestroyPipeline" {
                        destroy as *const () as *const _
                    } else if name == c"vkDestroyShaderModule" {
                        destroy_module as *const () as *const _
                    } else if name == c"vkDestroyPipelineLayout" {
                        destroy_layout as *const () as *const _
                    } else if name == c"vkDestroyPipelineCache" {
                        destroy_cache as *const () as *const _
                    } else {
                        std::ptr::null()
                    }
                },
                vk::Device::null(),
            )
        };
        let mut cache = PipelineStore::empty_for_teardown_test();
        unsafe {
            let first = cache.shader(&device, &[1, 2, 3]).unwrap();
            assert_eq!(first, cache.shader(&device, &[1, 2, 3]).unwrap());
            assert_ne!(first, cache.shader(&device, &[1, 2, 4]).unwrap());
            assert_eq!(MODULE_CALLS.load(Relaxed), 2);
            let owned: std::sync::Arc<[u32]> = vec![1, 2, 3].into();
            assert_eq!(cache.shader_owned(&device, &owned).unwrap(), first);
            assert_eq!(cache.shader_owned(&device, &owned.clone()).unwrap(), first);
            let changed: std::sync::Arc<[u32]> = vec![1, 2, 4].into();
            assert_ne!(cache.shader_owned(&device, &changed).unwrap(), first);
            assert_eq!(cache.shader_identities.stats.hits, 1);
            assert_eq!(cache.shader_identities.stats.misses, 2);
            assert_eq!(MODULE_CALLS.load(Relaxed), 2);
            let infos = [vk::GraphicsPipelineCreateInfo::default()];
            let a = cache
                .pipeline(&device, PipelineKey(vec![1]), &infos)
                .unwrap();
            assert_eq!(
                a,
                cache
                    .pipeline(&device, PipelineKey(vec![1]), &infos)
                    .unwrap()
            );
            let b = cache
                .pipeline(&device, PipelineKey(vec![2]), &infos)
                .unwrap();
            assert_ne!(a, b);
            let rejected = [vk::GraphicsPipelineCreateInfo::default()
                .flags(vk::PipelineCreateFlags::DISABLE_OPTIMIZATION)];
            let first_error = cache
                .pipeline(&device, PipelineKey(vec![3]), &rejected)
                .unwrap_err();
            assert_eq!(
                first_error,
                cache
                    .pipeline(&device, PipelineKey(vec![3]), &rejected)
                    .unwrap_err()
            );
            assert_eq!(PIPELINE_CALLS.load(Relaxed), 3);
            assert_eq!(cache.stats.pipelines_created, 2);
            assert_eq!(cache.stats.pipeline_hits, 1);
            assert_eq!(cache.stats.pipeline_failures, 1);
            assert_eq!(cache.stats.cached_failures, 1);
            assert_eq!(cache.stats.distinct_keys, 2);
            cache.begin_submit();
            assert_eq!(cache.stats.distinct_keys, 0);
            assert_eq!(
                a,
                cache
                    .pipeline(&device, PipelineKey(vec![1]), &infos)
                    .unwrap()
            );
            assert_eq!(cache.stats.distinct_keys, 1);
            assert_eq!(cache.stats.pipelines_created, 2);
            assert_eq!(cache.stats.pipeline_hits, 2);
            // Creation, hits, deterministic rejection and begin_submit never
            // retire successful pipelines/modules. Only device teardown does.
            assert_eq!(PIPELINE_DESTROYS.load(Relaxed), 0);
            assert_eq!(MODULE_DESTROYS.load(Relaxed), 0);
            cache.destroy(&device);
            assert_eq!(PIPELINE_DESTROYS.load(Relaxed), 2);
            assert_eq!(MODULE_DESTROYS.load(Relaxed), 2);
        }
    }
    #[test]
    fn compiler_refusal_retries_and_caches_spilled_pipeline_under_its_own_key() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static CALLS: AtomicU64 = AtomicU64::new(0);
        unsafe extern "system" fn shader(
            _: vk::Device,
            info: *const vk::ShaderModuleCreateInfo<'_>,
            _: *const vk::AllocationCallbacks<'_>,
            out: *mut vk::ShaderModule,
        ) -> vk::Result {
            unsafe {
                *out = vk::ShaderModule::from_raw(*(*info).p_code as u64);
            }
            vk::Result::SUCCESS
        }
        unsafe extern "system" fn pipeline(
            _: vk::Device,
            _: vk::PipelineCache,
            _: u32,
            info: *const vk::GraphicsPipelineCreateInfo<'_>,
            _: *const vk::AllocationCallbacks<'_>,
            out: *mut vk::Pipeline,
        ) -> vk::Result {
            CALLS.fetch_add(1, Relaxed);
            unsafe {
                *out = vk::Pipeline::null();
                if (*info)
                    .flags
                    .contains(vk::PipelineCreateFlags::ALLOW_DERIVATIVES)
                {
                    return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
                }
                if (*(*info).p_stages).module.as_raw() < 200 || !(*info).flags.is_empty() {
                    return vk::Result::ERROR_INITIALIZATION_FAILED;
                }
                *out = vk::Pipeline::from_raw(999);
            }
            vk::Result::SUCCESS
        }
        unsafe extern "system" fn destroy(
            _: vk::Device,
            _: vk::Pipeline,
            _: *const vk::AllocationCallbacks<'_>,
        ) {
        }
        let device = unsafe {
            ash::Device::load_with(
                |name| {
                    if name == c"vkCreateShaderModule" {
                        shader as *const () as *const _
                    } else if name == c"vkCreateGraphicsPipelines" {
                        pipeline as *const () as *const _
                    } else if name == c"vkDestroyPipeline" {
                        destroy as *const () as *const _
                    } else {
                        std::ptr::null()
                    }
                },
                vk::Device::null(),
            )
        };
        for flags in [
            vk::PipelineCreateFlags::empty(),
            vk::PipelineCreateFlags::DISABLE_OPTIMIZATION,
            vk::PipelineCreateFlags::ALLOW_DERIVATIVES,
        ] {
            let mut cache = PipelineStore::empty_for_teardown_test();
            let before = CALLS.load(Relaxed);
            unsafe {
                let modules = [
                    cache.shader(&device, &[100]).unwrap(),
                    cache.shader(&device, &[101]).unwrap(),
                ];
                let stages = [
                    vk::PipelineShaderStageCreateInfo::default().module(modules[0]),
                    vk::PipelineShaderStageCreateInfo::default().module(modules[1]),
                ];
                let infos = [vk::GraphicsPipelineCreateInfo::default()
                    .stages(&stages)
                    .flags(flags)];
                let mut key = PipelineKey(vec![0; 13]);
                key.0[6] = 2;
                key.0[9] = 100;
                key.0[12] = 101;
                for _ in 0..2 {
                    let result = cache.pipeline_with_fallback(
                        &device,
                        key.clone(),
                        &infos,
                        [&[100], &[101]],
                        Some(|w| Ok(vec![w[0] + 100])),
                    );
                    if flags.is_empty() {
                        assert_eq!(result.unwrap(), vk::Pipeline::from_raw(999));
                    } else if flags == vk::PipelineCreateFlags::DISABLE_OPTIMIZATION {
                        assert_eq!(result.unwrap_err(),
                            "graphics pipeline spill failed: graphics pipeline: ERROR_INITIALIZATION_FAILED");
                    } else {
                        assert_eq!(
                            result.unwrap_err(),
                            "graphics pipeline: ERROR_OUT_OF_DEVICE_MEMORY"
                        );
                    }
                }
                assert_eq!(CALLS.load(Relaxed) - before, 2);
                if flags == vk::PipelineCreateFlags::ALLOW_DERIVATIVES {
                    assert_eq!(cache.stats.spill_attempts, 0);
                    assert!(cache.alternates.is_empty());
                } else {
                    assert_eq!(cache.stats.spill_attempts, 1);
                    assert_eq!(cache.alternates[&key].0[9], 200);
                    assert_eq!(cache.alternates[&key].0[12], 201);
                    assert!(cache.failed.contains_key(&key));
                    assert!(!cache.pipelines.contains_key(&key));
                    if flags.is_empty() {
                        assert!(cache.pipelines.contains_key(&cache.alternates[&key]));
                        assert_eq!(cache.stats.pipeline_hits, 1);
                        assert_eq!(cache.stats.pipelines_created, 1);
                    } else {
                        assert!(cache.failed.contains_key(&cache.alternates[&key]));
                    }
                }
            }
        }
    }

    #[test]
    fn pipeline_key_separates_all_static_create_info_values_and_ignores_dynamic_values() {
        let states = [
            vk::DynamicState::VIEWPORT,
            vk::DynamicState::SCISSOR,
            vk::DynamicState::BLEND_CONSTANTS,
            vk::DynamicState::STENCIL_REFERENCE,
            vk::DynamicState::DEPTH_BIAS,
        ];
        let mut base = Recipe::default();
        base.dynamic = base.dynamic.dynamic_states(&states);
        base.stages = [vk::ShaderStageFlags::VERTEX, vk::ShaderStageFlags::FRAGMENT].map(|stage| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(stage)
                .name(c"main")
        });
        base.ms.rasterization_samples = vk::SampleCountFlags::TYPE_1;
        let key = base.key();
        let mut sampled = key.clone();
        sampled.texture_counts([0, 1]);
        let mut same = key.clone();
        same.texture_counts([0, 1]);
        assert_eq!(sampled, same);
        for counts in [[0, 0], [1, 0], [0, 2], [1, 1]] {
            let mut changed = key.clone();
            changed.texture_counts(counts);
            assert_ne!(sampled, changed, "descriptor layout {counts:?}");
        }
        assert!(sampled
            .field_values()
            .unwrap()
            .iter()
            .any(|(k, v)| k == "textures.ps" && *v == 1));
        let fields = key
            .field_values()
            .expect("every create-info word has a diagnostic field");
        assert_eq!(fields.len(), key.0.len());
        let mut histogram = KeyHistogram::default();
        histogram.record(&key);
        let mut other = base.clone();
        other.raster.cull_mode = vk::CullModeFlags::BACK;
        histogram.record(&other.key());
        assert_eq!(histogram.stats().distinct["raster.cull_mode"], 2);
        assert_eq!(histogram.stats().changes["raster.cull_mode"], 1);
        assert_eq!(histogram.stats().distinct["depth.compare"], 1);
        let mut slots = HashMap::new();
        slots.insert(key.clone(), 1);
        assert_eq!(slots.get(&base.clone().key()), Some(&1));
        macro_rules! distinct {
            ($($field:ident.$member:ident = $value:expr),* $(,)?) => { $(
                let mut changed = base.clone();
                changed.$field.$member = $value;
                assert_ne!(key, changed.key(), "{}.{}", stringify!($field), stringify!($member));
                assert!(!slots.contains_key(&changed.key()));
            )* };
        }
        distinct! {
            vertex.flags = vk::PipelineVertexInputStateCreateFlags::from_raw(1),
            assembly.flags = vk::PipelineInputAssemblyStateCreateFlags::from_raw(1),
            assembly.topology = vk::PrimitiveTopology::TRIANGLE_LIST,
            assembly.primitive_restart_enable = 1,
            viewport.flags = vk::PipelineViewportStateCreateFlags::from_raw(1),
            viewport.viewport_count = 1,
            viewport.scissor_count = 1,
            raster.flags = vk::PipelineRasterizationStateCreateFlags::from_raw(1),
            raster.depth_clamp_enable = 1,
            raster.rasterizer_discard_enable = 1,
            raster.polygon_mode = vk::PolygonMode::LINE,
            raster.cull_mode = vk::CullModeFlags::BACK,
            raster.front_face = vk::FrontFace::CLOCKWISE,
            raster.depth_bias_enable = 1,
            raster.line_width = 2.0,
            ms.flags = vk::PipelineMultisampleStateCreateFlags::from_raw(1),
            ms.rasterization_samples = vk::SampleCountFlags::TYPE_2,
            ms.sample_shading_enable = 1,
            ms.min_sample_shading = 0.5,
            ms.alpha_to_coverage_enable = 1,
            ms.alpha_to_one_enable = 1,
            blend.flags = vk::PipelineColorBlendStateCreateFlags::from_raw(1),
            blend.logic_op_enable = 1,
            blend.logic_op = vk::LogicOp::COPY,
            depth.flags = vk::PipelineDepthStencilStateCreateFlags::from_raw(1),
            depth.depth_test_enable = 1,
            depth.depth_write_enable = 1,
            depth.depth_compare_op = vk::CompareOp::ALWAYS,
            depth.depth_bounds_test_enable = 1,
            depth.stencil_test_enable = 1,
            depth.min_depth_bounds = 0.25,
            depth.max_depth_bounds = 0.75,
            dynamic.flags = vk::PipelineDynamicStateCreateFlags::from_raw(1),
        }
        for stage in 0..2 {
            let mut changed = base.clone();
            changed.stages[stage].module = vk::ShaderModule::from_raw(77);
            assert_ne!(key, changed.key());
            changed = base.clone();
            changed.stages[stage].flags = vk::PipelineShaderStageCreateFlags::from_raw(1);
            assert_ne!(key, changed.key());
            changed = base.clone();
            changed.stages[stage].stage = vk::ShaderStageFlags::GEOMETRY;
            assert_ne!(key, changed.key());
        }
        let mut changed = base.clone();
        changed.depth_attachment = Some(vk::Format::D16_UNORM);
        let d16 = changed.key();
        changed.depth_attachment = Some(vk::Format::D32_SFLOAT);
        assert_ne!(d16, changed.key());
        let d32 = changed.key();
        changed.depth_attachment = Some(vk::Format::D32_SFLOAT_S8_UINT);
        assert_ne!(d32, changed.key());
        assert_ne!(key, changed.key());
        // Render-pass compatibility includes the colour attachment format.
        let mut colours = std::collections::BTreeSet::new();
        for format in crate::ColourFormat::ALL {
            let mut changed = base.clone();
            changed.colour_attachment = format.vk();
            assert!(colours.insert(changed.key().0));
        }
        let bindings = [vk::VertexInputBindingDescription {
            binding: 1,
            stride: 16,
            input_rate: vk::VertexInputRate::VERTEX,
        }];
        let attributes = [vk::VertexInputAttributeDescription {
            location: 0,
            binding: 1,
            format: vk::Format::R32_SFLOAT,
            offset: 4,
        }];
        let mut with_vertex = base.clone();
        with_vertex.vertex = with_vertex
            .vertex
            .vertex_binding_descriptions(&bindings)
            .vertex_attribute_descriptions(&attributes);
        assert_ne!(key, with_vertex.key());
        for field in 0..7 {
            let mut b = bindings;
            let mut a = attributes;
            match field {
                0 => b[0].binding += 1,
                1 => b[0].stride += 4,
                2 => b[0].input_rate = vk::VertexInputRate::INSTANCE,
                3 => a[0].location += 1,
                4 => a[0].binding += 1,
                5 => a[0].format = vk::Format::R32G32_SFLOAT,
                _ => a[0].offset += 4,
            }
            let mut changed = base.clone();
            changed.vertex = changed
                .vertex
                .vertex_binding_descriptions(&b)
                .vertex_attribute_descriptions(&a);
            assert_ne!(with_vertex.key(), changed.key());
        }
        let attachment = [vk::PipelineColorBlendAttachmentState::default()];
        let mut with_blend = base.clone();
        with_blend.blend = with_blend.blend.attachments(&attachment);
        assert_ne!(key, with_blend.key());
        for field in 0..8 {
            let mut a = attachment;
            match field {
                0 => a[0].blend_enable = 1,
                1 => a[0].src_color_blend_factor = vk::BlendFactor::ONE,
                2 => a[0].dst_color_blend_factor = vk::BlendFactor::ONE,
                3 => a[0].color_blend_op = vk::BlendOp::MAX,
                4 => a[0].src_alpha_blend_factor = vk::BlendFactor::ONE,
                5 => a[0].dst_alpha_blend_factor = vk::BlendFactor::ONE,
                6 => a[0].alpha_blend_op = vk::BlendOp::MAX,
                _ => a[0].color_write_mask = vk::ColorComponentFlags::RGBA,
            }
            let mut changed = base.clone();
            changed.blend = changed.blend.attachments(&a);
            assert_ne!(with_blend.key(), changed.key());
        }
        for front in [true, false] {
            for field in 0..6 {
                let mut changed = base.clone();
                let face = if front {
                    &mut changed.depth.front
                } else {
                    &mut changed.depth.back
                };
                match field {
                    0 => face.fail_op = vk::StencilOp::REPLACE,
                    1 => face.pass_op = vk::StencilOp::REPLACE,
                    2 => face.depth_fail_op = vk::StencilOp::REPLACE,
                    3 => face.compare_op = vk::CompareOp::ALWAYS,
                    4 => face.compare_mask = 255,
                    _ => face.write_mask = 255,
                }
                assert_ne!(key, changed.key());
            }
        }
        let mask = [0x55];
        let mut changed = base.clone();
        changed.ms.p_sample_mask = mask.as_ptr();
        assert_ne!(key, changed.key());
        let mut reordered = states;
        reordered.swap(0, 1);
        changed = base.clone();
        changed.dynamic = changed.dynamic.dynamic_states(&reordered);
        assert_ne!(key, changed.key());
        // Values actually sent via vkCmdSet*, rather than static pipeline data.
        changed = base.clone();
        let viewport = [vk::Viewport {
            x: 20.,
            y: 30.,
            width: 40.,
            height: -50.,
            min_depth: 0.1,
            max_depth: 0.9,
        }];
        let scissor = [vk::Rect2D::default()];
        changed.viewport.p_viewports = viewport.as_ptr();
        changed.viewport.p_scissors = scissor.as_ptr();
        changed.blend.blend_constants = [0.5; 4];
        changed.depth.front.reference = 123;
        changed.depth.back.reference = 234;
        changed.raster.depth_bias_constant_factor = 1.;
        changed.raster.depth_bias_clamp = 2.;
        changed.raster.depth_bias_slope_factor = 3.;
        assert_eq!(key, changed.key());
    }
    #[test]
    fn moltenvk_never_enables_persistent_cache() {
        assert!(!persistence_allowed(true));
        assert!(persistence_allowed(false));
    }

    #[test]
    fn persisted_cache_checks_header_and_rejects_repository_directories() {
        let props = vk::PhysicalDeviceProperties {
            vendor_id: 1,
            device_id: 2,
            pipeline_cache_uuid: [3; 16],
            ..Default::default()
        };
        let mut bytes = [32u32, 1, 1, 2]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        bytes.extend([3; 16]);
        assert!(compatible(&bytes, &props));
        for offset in [0, 4, 8, 12, 16, 31] {
            let mut bad = bytes.clone();
            bad[offset] ^= 1;
            assert!(!compatible(&bad, &props));
        }
        assert!(!compatible(&bytes[..31], &props));
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("unused-cache-directory");
        assert!(cache_path(repo.clone(), &props, [0; 16])
            .unwrap_err()
            .contains("outside git"));
        assert!(!repo.exists());
        assert!(cache_path(PathBuf::from("relative-cache"), &props, [0; 16]).is_err());
        let dir = std::env::temp_dir();
        let a = cache_path(dir.clone(), &props, [0; 16]).unwrap();
        let b = cache_path(dir.clone(), &props, [1; 16]).unwrap();
        assert_ne!(a, b);
        let mut newer = props;
        newer.driver_version += 1;
        assert_ne!(a, cache_path(dir, &newer, [0; 16]).unwrap());
    }
}
