// SPDX-License-Identifier: BSD-2-Clause
//! Aggregate translation diagnostics. No identifiers, operands, addresses or code
//! are retained in these reports. Counts describe static emission, not execution.

use rspirv::{binary::Assemble, dr::Module, spirv::Op};

/// Counts of lowering routes in the final successful translation attempt.
/// A descriptor candidate or duplicated region can emit more than one route for
/// one source instruction. These are emitted sites, never dynamic sample counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoweringShape {
    /// First blocking decision for every emitted software candidate route.
    pub software_reasons: crate::image::ReasonCounts,
    /// Semantics retained in the shader for every emitted hybrid candidate.
    pub hybrid_reasons: crate::image::ReasonCounts,
    /// Native hardware sampling, including ordinary and anisotropic filtering.
    pub native_samples: usize,
    /// Over-budget compact hardware samples; subset of native_samples.
    pub compact_native_sites: usize,
    /// Native image fetches with addressing/filtering in the shader.
    pub hybrid_samples: usize,
    /// Software image sampling/loading/query over guest buffer memory.
    pub software_samples: usize,
    /// MUBUF/MTBUF instructions (loads/stores, not texture instructions).
    pub buffer_sites: usize,
    /// SMRD instructions, including descriptor loads.
    pub scalar_memory_sites: usize,
    /// SGPR/VGPR relative moves expanded across the launch allocation.
    pub relative_register_sites: usize,
    /// Software mip-level slots set up (one, or two when mips interpolate); each slot
    /// reads its level's record at run time.
    pub software_levels: usize,
    /// Software texture tap bodies emitted: one per site, run in a loop over every
    /// (level slot, tap) pair.
    pub software_taps: usize,
    /// Natural loops, counted again for each inlined subroutine instance.
    pub source_loops: usize,
    /// Extra block appearances introduced by acyclic tail duplication.
    pub duplicated_blocks: usize,
    /// Source block bodies emitted, including inlining and duplication.
    pub block_instances: usize,
    /// Subroutine candidates inlined at call sites.
    pub inlined_subroutines: usize,
}

/// Static SPIR-V counts. Categories partition *all* module instructions,
/// including declarations and helper bodies. They are not a GPU cost model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpirvShape {
    /// Serialized module bytes, including the five-word header.
    pub bytes: usize,
    /// All instructions (excludes the header).
    pub instructions: usize,
    /// Variables, loads/stores, address chains, atomics and barriers.
    pub memory: usize,
    /// Numeric/conversion/bit/logical/composite/derivative operations and ExtInst.
    pub arithmetic: usize,
    /// Functions/calls, labels, merges, branches, Phi and termination.
    pub control_flow: usize,
    /// Image operations, including sampled-image construction and queries.
    pub image: usize,
    /// Declarations, debug/annotation instructions and uncategorized operations.
    pub other: usize,
    /// OpLoopMerge count, including synthetic subroutine wrapper loops.
    pub loops: usize,
}

impl SpirvShape {
    /// Inspect only aggregate counts of a serialized module. Parse errors never
    /// expose an instruction or its operands to the caller.
    pub fn from_words(words: &[u32]) -> Result<Self, &'static str> {
        let module = rspirv::dr::load_words(words).map_err(|_| "invalid SPIR-V shape input")?;
        Ok(Self::of(&module, words.len() * 4))
    }

    pub(crate) fn of(module: &Module, bytes: usize) -> Self {
        let mut out = Self {
            bytes,
            ..Self::default()
        };
        for i in module.all_inst_iter() {
            let op = i.class.opcode;
            out.instructions += 1;
            out.loops += usize::from(op == Op::LoopMerge);
            // Core opcode ranges are fixed by SPIR-V. New extension operations
            // remain in `other` unless explicitly admitted here. ExtInst is the
            // translator's GLSL.std.450 arithmetic, not an opcode expansion count.
            if i.class.opname.starts_with("Image") || op == Op::SampledImage {
                out.image += 1;
            } else if matches!(op as u32, 59..=70 | 224..=242) {
                out.memory += 1;
            } else if matches!(op as u32, 54..=57 | 245..=257) {
                out.control_flow += 1;
            } else if op == Op::ExtInst || matches!(op as u32, 77..=84 | 109..=215) {
                out.arithmetic += 1;
            } else {
                out.other += 1;
            }
        }
        out
    }
}

/// A translation's aggregate shape. Guest allocations are not host GPU register
/// usage, occupancy or a count of live registers after driver optimization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderShape {
    /// Launch allocation, capped to the translator's supported SGPR file.
    pub guest_sgprs: u32,
    /// Launch allocation, capped to the translator's supported VGPR file.
    pub guest_vgprs: u32,
    /// Translator route/expansion counters.
    pub lowering: LoweringShape,
    /// Counts of the emitted module before any runtime fallback.
    pub spirv: SpirvShape,
}

/// Code plus aggregates, for callers that retain translation diagnostics.
pub struct Compilation {
    /// The unchanged executable module.
    pub words: Vec<u32>,
    /// Aggregate diagnostics only.
    pub shape: ShaderShape,
}

pub(crate) fn finish(
    module: Module,
    lowering: LoweringShape,
    sgprs: u32,
    vgprs: u32,
) -> Compilation {
    let words = module.assemble();
    let spirv = SpirvShape::of(&module, words.len() * 4);
    Compilation {
        words,
        shape: ShaderShape {
            guest_sgprs: sgprs,
            guest_vgprs: vgprs,
            lowering,
            spirv,
        },
    }
}
