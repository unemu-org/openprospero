// SPDX-License-Identifier: BSD-2-Clause
//! Join aggregate translation counts to actual driver compile attempts. This is
//! used only with draw profiling enabled, once per new compile (never per hit).
use opgpu_gcn_spirv::shape::{ShaderShape, SpirvShape};

pub(crate) struct StageShape<'a> {
    pub stage: u32,
    pub words: &'a [u32],
    pub shape: ShaderShape,
}

fn fingerprint(words: &[u32]) -> u64 {
    // Same diagnostic FNV-1a as PipelineShaderInput; never used for cache reuse.
    words
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
}

/// Count the module actually handed to the driver. Only a byte-count AND hash
/// match admits a shape; fallback is deterministic and reconstructed only for
/// a new nonmatching compile record. No code is logged or retained here.
pub(crate) fn pipeline_shape_lines(
    profile_key: u64,
    compilation: &opgpu_vulkan::PipelineCompilation,
    stages: &[StageShape<'_>],
) -> Vec<String> {
    let mut lines = Vec::new();
    for input in &compilation.shaders {
        let name = match input.stage {
            1 => "vs",
            16 => "ps",
            32 => "vertex_prepass",
            _ => "unknown",
        };
        let prefix = format!(
            "opgpu: phase=pipeline_shape profile_key={profile_key:016x} ordinal={} success={} stage={name} spirv_bytes={}",
            compilation.ordinal, compilation.success, input.spirv_bytes
        );
        let Some(stage) = stages.iter().find(|s| s.stage == input.stage) else {
            lines.push(format!("{prefix} shape=unavailable"));
            continue;
        };
        let Some((spirv, spill)) = submitted_shape(stage, input) else {
            lines.push(format!("{prefix} shape=unavailable"));
            continue;
        };
        let s = stage.shape;
        let l = s.lowering;
        lines.push(format!(concat!(
            "{} register_array_spill={} guest_vgprs={} guest_sgprs={}",
            " native_sample_sites={} compact_native_sites={} hybrid_sample_sites={} software_sample_sites={}",
            " buffer_sites={} scalar_memory_sites={} relative_register_sites={}",
            " source_loops={} spirv_loops={} duplicated_blocks={} block_instances={}",
            " inlined_subroutines={} software_levels={} software_taps={}",
            " inst_total={} inst_memory={} inst_arithmetic={} inst_control_flow={} inst_image={} inst_other={}",
            " software_reasons={:?} hybrid_reasons={:?}"
            ),
            prefix, spill, s.guest_vgprs, s.guest_sgprs, l.native_samples, l.compact_native_sites, l.hybrid_samples, l.software_samples,
            l.buffer_sites, l.scalar_memory_sites, l.relative_register_sites, l.source_loops, spirv.loops, l.duplicated_blocks,
            l.block_instances, l.inlined_subroutines, l.software_levels, l.software_taps,
            spirv.instructions, spirv.memory, spirv.arithmetic, spirv.control_flow, spirv.image, spirv.other,
            l.software_reasons, l.hybrid_reasons));
    }
    lines
}

fn submitted_shape(
    stage: &StageShape<'_>,
    input: &opgpu_vulkan::PipelineShaderInput,
) -> Option<(SpirvShape, bool)> {
    let matches = |words: &[u32]| {
        words.len() * 4 == input.spirv_bytes && fingerprint(words) == input.spirv_fingerprint
    };
    if matches(stage.words) {
        return Some((stage.shape.spirv, false));
    }
    // The backend currently has exactly this fallback. Reconstruct only on a
    // new nonmatching compile record; this does not affect executable modules.
    let words = crate::spill::register_array(stage.words).ok()?;
    if !matches(&words) {
        return None;
    }
    Some((SpirvShape::from_words(&words).ok()?, true))
}

#[cfg(test)]
#[path = "shader_shape_tests.rs"]
mod tests;
