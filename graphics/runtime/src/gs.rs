// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Legacy (GFX6-8) geometry pipeline front end, S35 batches 13 and 14: the ES and GS
//! hardware stages run on the CPU wave interpreter, through the guest's own ring
//! descriptors, and the VGT's part (vertex grouping, ring offsets, GS messages, output
//! primitive assembly) is done here. The VS copy-shader draw of each wave is batch 15
//! (`draw_gs.rs`, `docs/research/s35-esgs.md`).
//!
//! Ring contract (Mesa, read-only oracle `fbae286f`; the shaders bring their own
//! descriptors, this module only chooses the offsets the SPI would preload):
//!
//! * ES→GS: the ES stores output dword `c` of slot `p` through a swizzled V#
//!   (`ELEMENT_SIZE` 4 bytes, `INDEX_STRIDE` 64, `ADD_TID`) at `SOFFSET = es2gs_offset`,
//!   byte offset `(4p + c) * 4` (radeonsi `si_nir_lower_abi.c` `build_esgs_ring_desc`,
//!   `ac_nir_lower_esgs_io_to_mem.c`). Dword `es2gs/4 + (4p + c) * 64 + lane` of the
//!   ring. A wave's region is `VGT_ESGS_RING_ITEMSIZE * 64` dwords (radeonsi
//!   `si_emit_shader_es`: ITEMSIZE = `esgs_vertex_stride / 4`).
//! * The GS reads input vertex `n` through a linear V# at
//!   `gs_vtx_offset[n] * 4 + (4p + c) * 256` (`lower_gs_per_vertex_input_load`,
//!   `base_stride` 64 on GFX6-8): `gs_vtx_offset[n] = es2gs/4 + lane` of the vertex.
//! * GS→VS: emitted vertex `k`, output dword `j` (0..`VGT_GS_VERT_ITEMSIZE`) of GS lane
//!   `t` is stored through a swizzled V# (`STRIDE` = 4 * `VGT_GSVS_RING_ITEMSIZE`,
//!   `ELEMENT_SIZE` 4, `INDEX_STRIDE` 16, `ADD_TID`, `NUM_RECORDS` 64) at voffset
//!   `(j * max_vert_out + k) * 4`, `SOFFSET = gs2vs_offset` ("t0v0c0 .. t15v0c0 t0v1c0
//!   ..", radeonsi `build_gsvs_ring_desc`, `ac_nir_lower_legacy_gs.c`).
//! * The copy shader loads dword `j` at `vertex_id * 4 + j * max_vert_out * 64` from the
//!   linear ring (`ac_nir_create_gs_copy_shader.c`), so the VGT's vertex id of that vertex
//!   is `gs2vs/4 + (t / 16) * ITEMSIZE * 16 + k * 16 + t % 16` ([`ring_vertex`]).
//! * Messages (AMD Sea Islands ISA, S_SENDMSG): id 2 GS with op 1 cut, 2 emit, 3 emit-cut
//!   and the stream in SIMM[9:8]; id 3 GS_DONE with op 0; `M0[7:0]` = the GS wave id;
//!   "EXEC is also sent" (only lanes in EXEC emit or cut).
//! * GS input order (Khronos Vulkan, "Triangle Strips"): odd strip primitive `i` presents
//!   `(v_i, v_{i+2}, v_{i+1})`. GS output strips become lists keeping winding and the
//!   provoking vertex (`PA_SU_SC_MODE_CNTL.PROVOKING_VTX_LAST`).
//!
//! The VGT is free to group vertices and choose ring offsets; this one serializes: one GS
//! wave at a time at `gs2vs_offset` 0, its ES vertices (deduplicated) in at most
//! [`MAX_ES_WAVES`] ES waves from `es2gs_offset` 0. The ring sizes are known only when
//! `VGT_ESGS_RING_SIZE` / `VGT_GSVS_RING_SIZE` were written; otherwise one ES wave and one
//! GS wave, the least any working ring holds, is all that is used.
//!
//! Partial waves start with only the launched lanes in EXEC. Unlaunched lanes have copies
//! of lane 0's inputs in case the shader explicitly enables them; their messages are
//! ignored. `v_mbcnt` (lane identity) is refused while those inputs are duplicated.
use crate::compute::{self, Allow, Transaction};
use crate::compute_inputs::{self, Access};
use crate::draw::{skip, DrawError};
use crate::{Backing, Fault, Mappings};
use opgpu_drawstate::{
    launch::{Launch, SgprInput, VgprInput},
    regs::reg,
    state::{DrawKind, DrawState, Shader, Stage},
};
use opgpu_gcn::{
    cfg::{Program, Terminator},
    decode::ExportTarget,
    interp::{self, Env, InterpError, MemFault, Memory, Wave},
};
use opgpu_pm4::ShadowRegs;
use std::collections::{BTreeMap, HashMap};

/// ES waves one GS wave may draw its input vertices from (64 triangles need three).
pub(crate) const MAX_ES_WAVES: u32 = 3;
/// Input primitives a draw may run, over all instances.
const MAX_PRIMS: u64 = 65_536;
/// Wave instructions a draw may execute (ES and GS together).
const MAX_STEPS: u64 = 4_000_000;
/// Emitted vertices a draw may produce.
const MAX_EMITS: u64 = 1 << 20;
/// Bytes the per-wave store logs may hold.
const MAX_LOG: usize = 64 << 20;
/// Distinct ring bytes one draw's journal may dirty (the compute journal's own cap is
/// 1 MiB; the rings reuse their regions, so this bounds their footprint).
const MAX_RING_BYTES: u64 = 1 << 20;

const VGT_ESGS_RING_SIZE: u32 = 0xc240;
const VGT_GSVS_RING_SIZE: u32 = 0xc241;
const VGT_GS_VERT_ITEMSIZE_1: u32 = 0xa2d8;
const VGT_INSTANCE_STEP_RATE_0: u32 = 0xa2a8;
const VGT_INSTANCE_STEP_RATE_1: u32 = 0xa2a9;

/// GS input topology (`VGT_PRIMITIVE_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Input {
    Points,
    Lines,
    Triangles,
    TriangleStrip,
}
impl Input {
    /// Number of complete primitives, without allocating from the packet count.
    fn primitives(self, count: u32) -> u64 {
        u64::from(match self {
            Input::Points => count,
            Input::Lines => count / 2,
            Input::Triangles => count / 3,
            Input::TriangleStrip => count.saturating_sub(2),
        })
    }

    fn vertices(self) -> usize {
        match self {
            Input::Points => 1,
            Input::Lines => 2,
            Input::Triangles | Input::TriangleStrip => 3,
        }
    }
}

/// GS output topology (`VGT_GS_OUT_PRIM_TYPE.OUTPRIM_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Output {
    Points,
    LineStrip,
    TriangleStrip,
}

/// The register state of a legacy GS draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Config {
    pub input: Input,
    pub output: Output,
    /// `VGT_GS_MAX_VERT_OUT`.
    pub max_vert_out: u32,
    /// `VGT_ESGS_RING_ITEMSIZE`: dwords per ES vertex.
    pub esgs_itemsize: u32,
    /// `VGT_GSVS_RING_ITEMSIZE`: dwords per GS thread (stream 0 only).
    pub gsvs_itemsize: u32,
    /// `VGT_GS_VERT_ITEMSIZE`: dwords per emitted vertex.
    pub vert_itemsize: u32,
    /// ES waves the ESGS ring region may hold at once.
    pub es_waves: u32,
    /// `PA_SU_SC_MODE_CNTL.PROVOKING_VTX_LAST`.
    pub provoking_last: bool,
}

impl Config {
    fn es_wave_bytes(&self) -> u64 {
        u64::from(self.esgs_itemsize) * 4 * 64
    }
    fn gs_wave_bytes(&self) -> u64 {
        u64::from(self.gsvs_itemsize) * 4 * 64
    }
}

fn need(regs: &ShadowRegs, index: u32, why: &'static str) -> Result<u32, DrawError> {
    regs.get(index).ok_or(DrawError::Skip(why))
}

/// Whether the draw is the legacy geometry pipeline this module runs: ES real, GS on,
/// VS copy shader, no tessellation. One comparison; the caller tests `stages_en != 0`.
pub(crate) fn is_legacy_gs(d: &DrawState) -> bool {
    use opgpu_drawstate::regs::enums::{vgt_stages_es_en as es, vgt_stages_vs_en as vs};
    d.stages_en.ls() == 0
        && !d.stages_en.hs()
        && d.stages_en.es() == es::ES_STAGE_REAL
        && d.stages_en.gs()
        && d.stages_en.vs() == vs::VS_STAGE_COPY_SHADER
}

/// Decode and check the GS register state. Every refusal is named.
pub(crate) fn config(regs: &ShadowRegs, d: &DrawState) -> Result<Config, DrawError> {
    use opgpu_drawstate::regs::fields as f;
    if !is_legacy_gs(d) {
        return skip("skipped_gs_stage_combination");
    }
    let mode = need(regs, reg::VGT_GS_MODE, "skipped_gs_missing_mode")?;
    // GS_SCENARIO_G with CUT_MODE and the write-optimize hints (ac_vgt_gs_mode on GFX6-8).
    // Scenarios A-C, sprites, compute/passthru modes, cut suppression and on-chip GS
    // change what the VGT does and are not modelled.
    if f::vgt_gs_mode::MODE.get(mode) != 3
        || mode
            & !(f::vgt_gs_mode::MODE.mask()
                | f::vgt_gs_mode::CUT_MODE.mask()
                | f::vgt_gs_mode::ES_WRITE_OPTIMIZE.mask()
                | f::vgt_gs_mode::GS_WRITE_OPTIMIZE.mask())
            != 0
    {
        return skip("skipped_gs_mode");
    }
    let max_vert_out = f::vgt_gs_max_vert_out::MAX_VERT_OUT.get(need(
        regs,
        reg::VGT_GS_MAX_VERT_OUT,
        "skipped_gs_missing_max_vert_out",
    )?);
    // CUT_MODE: GS_CUT_1024, _512, _256, _128 (gfx7.json VGT_GS_CUT_MODE); radeonsi picks
    // the smallest that holds VGT_GS_MAX_VERT_OUT.
    let cut_limit = 1024 >> f::vgt_gs_mode::CUT_MODE.get(mode);
    if max_vert_out == 0 || max_vert_out > cut_limit {
        return skip("skipped_gs_max_vert_out");
    }
    let instance_cnt = need(
        regs,
        reg::VGT_GS_INSTANCE_CNT,
        "skipped_gs_missing_instance_cnt",
    )?;
    if f::vgt_gs_instance_cnt::ENABLE.is_set(instance_cnt) {
        return skip("skipped_gs_instancing");
    }
    let out = need(
        regs,
        reg::VGT_GS_OUT_PRIM_TYPE,
        "skipped_gs_missing_out_prim",
    )?;
    let output = match out {
        0 => Output::Points,
        1 => Output::LineStrip,
        2 => Output::TriangleStrip,
        _ => return skip("skipped_gs_out_prim"),
    };
    // Streams 1-3 need per-stream ring offsets and a stream-selecting copy shader.
    for n in 0..3 {
        if regs.get(VGT_GS_VERT_ITEMSIZE_1 + n).is_some_and(|v| v != 0) {
            return skip("skipped_gs_stream");
        }
    }
    let esgs_itemsize = need(
        regs,
        reg::VGT_ESGS_RING_ITEMSIZE,
        "skipped_gs_missing_itemsize",
    )?;
    let gsvs_itemsize = need(
        regs,
        reg::VGT_GSVS_RING_ITEMSIZE,
        "skipped_gs_missing_itemsize",
    )?;
    let vert_itemsize = need(
        regs,
        reg::VGT_GS_VERT_ITEMSIZE,
        "skipped_gs_missing_itemsize",
    )?;
    if esgs_itemsize >> 15 != 0 || gsvs_itemsize >> 15 != 0 || vert_itemsize >> 15 != 0 {
        return skip("skipped_gs_itemsize");
    }
    // One stream: the thread's ring item is its vertices (si_shader_gs). The copy-shader
    // vertex id below depends on it.
    if gsvs_itemsize != vert_itemsize * max_vert_out {
        return skip("skipped_gs_itemsize");
    }
    let input = match d.primitive_type {
        1 => Input::Points,
        2 => Input::Lines,
        4 => Input::Triangles,
        6 => Input::TriangleStrip,
        // Line strips: no source fixes what the VGT gives a GS for an odd segment.
        // Adjacency and the rest: not assembled here.
        _ => return skip("skipped_gs_input_prim"),
    };
    let mut cfg = Config {
        input,
        output,
        max_vert_out,
        esgs_itemsize,
        gsvs_itemsize,
        vert_itemsize,
        es_waves: 1,
        provoking_last: d.raster.su_sc_mode_cntl & (1 << 19) != 0,
    };
    // VGT_*_RING_SIZE are in 256-byte units (radeonsi si_update_gs_ring_buffers).
    if let Some(size) = regs.get(VGT_ESGS_RING_SIZE) {
        let bytes = u64::from(size) * 256;
        if cfg.es_wave_bytes() > bytes {
            return skip("skipped_gs_esgs_ring_overflow");
        }
        cfg.es_waves = bytes
            .checked_div(cfg.es_wave_bytes())
            .map_or(MAX_ES_WAVES, |n| n.min(u64::from(MAX_ES_WAVES)) as u32);
    }
    if let Some(size) = regs.get(VGT_GSVS_RING_SIZE) {
        if cfg.gs_wave_bytes() > u64::from(size) * 256 {
            return skip("skipped_gs_gsvs_ring_overflow");
        }
    }
    if cfg.es_wave_bytes() * u64::from(cfg.es_waves) + cfg.gs_wave_bytes() > MAX_RING_BYTES {
        return skip("skipped_gs_ring_budget");
    }
    Ok(cfg)
}

/// The VGT's copy-shader vertex id (ring dword) of vertex `k` emitted by GS lane `lane`
/// of a wave at `gs2vs_offset` bytes.
pub(crate) fn ring_vertex(cfg: &Config, gs2vs_offset: u32, lane: u32, k: u32) -> u32 {
    gs2vs_offset / 4 + (lane / 16) * cfg.gsvs_itemsize * 16 + k * 16 + lane % 16
}

/// One stage's program, subroutines and launch.
struct StageProgram {
    code_va: u64,
    program: Program,
    subroutines: BTreeMap<u64, Program>,
    launch: Launch,
    user: Vec<u32>,
    mode: u32,
}

fn stage_shader(d: &DrawState, stage: Stage) -> Result<&Shader, DrawError> {
    d.shaders
        .iter()
        .find(|s| s.stage == stage)
        .ok_or(DrawError::Skip("skipped_gs_stage_combination"))
}

#[allow(clippy::too_many_arguments)]
fn prepare_stage(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    regs: &ShadowRegs,
    d: &DrawState,
    stage: Stage,
    at: u64,
    detail: &mut Option<String>,
) -> Result<StageProgram, DrawError> {
    let shader = stage_shader(d, stage)?;
    let sr = stage.regs();
    for r in [sr.pgm_lo, sr.pgm_hi, sr.rsrc1, sr.rsrc2] {
        need(regs, r, "skipped_gs_missing_program")?;
    }
    let launch = d.launch(stage).map_err(|e| {
        *detail = Some(format!("{stage:?} launch: {e}"));
        DrawError::Skip("skipped_gs_launch")
    })?;
    if !launch.ambiguous.is_empty() {
        return skip("skipped_gs_es_ambiguous_v2");
    }
    if launch.vgpr(VgprInput::PrimitiveId).is_some() {
        // A VS primitive id has no single value for a vertex the ES shares.
        return skip("skipped_gs_es_primitive_id");
    }
    // RSRC2: SCRATCH_EN (bit 0), TRAP_PRESENT (6) and EXCP_EN (ES 16:8, GS 15:7,
    // VS 21:13) have no CPU backing, nor have the VS streamout enables (SO_BASE0..3_EN,
    // SO_EN: 12:8) or OC_LDS_EN (7). RSRC1: PRIV (20), DEBUG_MODE (22) and CDBG_USER
    // (ES/VS 30, GS 28). Mesa gfx7.json SPI_SHADER_PGM_RSRC1/2_{ES,GS,VS}.
    let (excp, cdbg) = match stage {
        Stage::Es => (0x1ff << 8, 1 << 30),
        Stage::Vs => (0x1ff << 13 | 0x1f << 8 | 1 << 7, 1 << 30),
        _ => (0x1ff << 7, 1 << 28),
    };
    if shader.rsrc2 & (1 | 1 << 6 | excp) != 0 || shader.rsrc1 & (1 << 20 | 1 << 22 | cdbg) != 0 {
        return skip("skipped_gs_scratch_trap_debug");
    }
    let mut user = Vec::new();
    for i in 0..u32::from(launch.user_sgprs) {
        user.push(need(
            regs,
            sr.user_data_0 + i,
            "skipped_gs_missing_user_data",
        )?);
    }
    let cfg_err = |e: Fault, detail: &mut Option<String>| match e {
        Fault::BadPacket { reason, .. } => {
            *detail = Some(format!("{stage:?} program: {reason}"));
            DrawError::Skip("skipped_gs_shader_cfg")
        }
        e => DrawError::Fault(e),
    };
    let program = crate::draw::read_program(maps, backing, ctx, shader.addr)
        .map_err(|e| cfg_err(e, detail))?;
    let allow = Allow {
        stage: match stage {
            Stage::Es => "es",
            Stage::Vs => "vs copy",
            _ => "gs",
        },
        messages: stage == Stage::Gs,
        calls: stage == Stage::Es,
        lds: false,
        images: false,
        exports: stage == Stage::Vs,
    };
    let refused = |e: Fault, detail: &mut Option<String>| match e {
        Fault::BadPacket { reason, .. } => {
            *detail = Some(reason);
            DrawError::Skip("skipped_gs_admission")
        }
        e => DrawError::Fault(e),
    };
    let lane_identity = |p: &Program| p.insts.iter().any(|(_, i)| i.name().starts_with("v_mbcnt"));
    if lane_identity(&program) {
        return skip("skipped_gs_lane_identity");
    }
    let mut accesses =
        compute::accesses(&program, &launch, at, allow).map_err(|e| refused(e, detail))?;
    let mut subroutines = BTreeMap::new();
    for (b, block) in program.blocks.iter().enumerate() {
        let Terminator::Call { target, .. } = block.term else {
            continue;
        };
        // GNM fetch shaders are called through a user-data pointer (as the VS draw path).
        if u32::from(target) + 1 >= u32::from(launch.user_sgprs) {
            return skip("skipped_gs_fetch_target_not_user_pointer");
        }
        let va =
            u64::from(user[usize::from(target)]) | u64::from(user[usize::from(target) + 1]) << 32;
        let sub =
            crate::draw::read_subroutine(maps, backing, ctx, va).map_err(|e| cfg_err(e, detail))?;
        if sub.blocks.len() != 1 || lane_identity(&sub) {
            return skip("skipped_gs_fetch_control_flow");
        }
        let sub_accesses =
            compute::accesses(&sub, &launch, at, allow).map_err(|e| refused(e, detail))?;
        let Some(summary) = Access::sequence(sub.insts.iter().map(|(o, _)| &sub_accesses[o]))
        else {
            return skip("skipped_gs_fetch_control_flow");
        };
        let (call, _) = *program.instructions(b).last().unwrap();
        accesses.get_mut(&call).unwrap().then(summary);
        subroutines.insert(va, sub);
    }
    compute_inputs::validate(&program, &launch, &accesses, at).map_err(|e| refused(e, detail))?;
    let mode = u32::from(launch.rsrc1.float_mode)
        | (u32::from(launch.rsrc1.dx10_clamp) << 8)
        | (u32::from(launch.rsrc1.ieee_mode) << 9);
    Ok(StageProgram {
        code_va: shader.addr,
        program,
        subroutines,
        launch,
        user,
        mode,
    })
}

/// One GS wave's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GsWave {
    /// `gs2vs_offset` the wave ran at (bytes).
    pub gs2vs_offset: u32,
    /// Input primitives the wave ran (lanes).
    pub lanes: u32,
    /// Vertices each lane emitted.
    pub emitted: Vec<u32>,
    /// Output primitives as copy-shader vertex ids, [`Output::vertices`] per primitive,
    /// in lane order then emission order; strips converted to lists.
    pub vertices: Vec<u32>,
    /// Every store the wave's ES and GS waves made, in order (VA, bytes). Replaying it
    /// recreates the wave's ring contents before its copy draw (batch 15).
    pub stores: Vec<(u64, Vec<u8>)>,
}

/// The ES and GS waves of one draw, run before any guest-visible effect.
pub(crate) struct Frontend {
    cfg: Config,
    es: StageProgram,
    gs: StageProgram,
    /// Input primitives, all instances: (instance, primitive id, input vertex ids).
    prims: Vec<(u32, u32, [u32; 3])>,
    next: usize,
    steps: u64,
    emits: u64,
    logged: usize,
    step_rates: [u32; 2],
    at: u64,
    /// Detail of the last named refusal.
    pub detail: Option<String>,
}

fn read_indices(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    d: &DrawState,
) -> Result<Vec<u32>, DrawError> {
    let count = d.draw.count;
    match d.draw.kind {
        DrawKind::Auto if d.draw.initiator == 2 => Ok((0..count).collect()),
        DrawKind::Index2 { max_size, .. } | DrawKind::IndexOffset2 { max_size, .. }
            if d.draw.initiator == 0 =>
        {
            if d.draw.index_type & !1 != 0 || d.restart_index.is_some() {
                return skip("skipped_gs_index_type_or_restart");
            }
            let first = match d.draw.kind {
                DrawKind::IndexOffset2 { offset, .. } => offset,
                _ => 0,
            };
            if first.checked_add(count).is_none_or(|n| n > max_size) {
                return skip("skipped_gs_index_extent");
            }
            let size = d.draw.index_bytes() as usize;
            let mut bytes = vec![0; count as usize * size];
            maps.read(backing, ctx, d.draw.first_index_addr().unwrap(), &mut bytes)?;
            Ok(bytes
                .chunks_exact(size)
                .map(|b| {
                    let v = if size == 2 {
                        u32::from(u16::from_le_bytes([b[0], b[1]]))
                    } else {
                        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                    };
                    v.wrapping_add(d.index_offset)
                })
                .collect())
        }
        _ => skip("skipped_gs_draw_class"),
    }
}

/// Input primitives of one instance in GS order (Vulkan "Triangle Strips" for odd ones).
fn assemble(input: Input, ids: &[u32]) -> Vec<[u32; 3]> {
    match input {
        Input::Points => ids.iter().map(|&v| [v, 0, 0]).collect(),
        Input::Lines => ids
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| [v[0], v[1], 0])
            .collect(),
        Input::Triangles => ids.as_chunks::<3>().0.to_vec(),
        Input::TriangleStrip => ids
            .windows(3)
            .enumerate()
            .map(|(i, v)| {
                if i % 2 == 0 {
                    [v[0], v[1], v[2]]
                } else {
                    [v[0], v[2], v[1]]
                }
            })
            .collect(),
    }
}

/// Memory that journals through the transaction and logs every store.
struct Logged<'t, 'a, B> {
    txn: &'t mut Transaction<'a, B>,
    log: &'t mut Vec<(u64, Vec<u8>)>,
    bytes: &'t mut usize,
}
impl<B: Backing> Memory for Logged<'_, '_, B> {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        self.txn.read(va, out)
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault> {
        *self.bytes += data.len();
        if *self.bytes > MAX_LOG {
            return Err(MemFault);
        }
        self.txn.write(va, data)?;
        self.log.push((va, data.to_vec()));
        Ok(())
    }
}

impl Frontend {
    /// Check the state, read and admit both programs and assemble the input primitives.
    /// No wave runs and nothing is written. A refusal may leave its detail in `detail`.
    pub(crate) fn prepare(
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        regs: &ShadowRegs,
        d: &DrawState,
        at: u64,
        detail: &mut Option<String>,
    ) -> Result<Frontend, DrawError> {
        let cfg = config(regs, d)?;
        if d.draw.predicate {
            return skip("skipped_gs_draw_class");
        }
        let primitives = cfg.input.primitives(d.draw.count);
        let instances = d.draw.instances;
        if primitives == 0 || instances == 0 {
            return skip("skipped_empty_draw");
        }
        // Check before read_indices or assemble allocate from the untrusted count.
        // Both factors originate in u32 packet fields, so their product fits in u64.
        if primitives * u64::from(instances) > MAX_PRIMS {
            return skip("skipped_gs_primitive_budget");
        }
        let es = prepare_stage(maps, backing, ctx, regs, d, Stage::Es, at, detail)?;
        let gs = prepare_stage(maps, backing, ctx, regs, d, Stage::Gs, at, detail)?;
        let comp = es.launch.loaded_vgprs();
        let mut step_rates = [1, 1];
        if instances > 1 {
            for (n, r) in [(1, VGT_INSTANCE_STEP_RATE_0), (2, VGT_INSTANCE_STEP_RATE_1)] {
                if comp > n {
                    let rate = need(regs, r, "skipped_gs_missing_step_rate")?;
                    if rate == 0 {
                        return skip("skipped_gs_step_rate");
                    }
                    step_rates[n as usize - 1] = rate;
                }
            }
        }
        let ids = read_indices(maps, backing, ctx, d)?;
        let per = assemble(cfg.input, &ids);
        debug_assert_eq!(per.len() as u64, primitives);
        let mut prims = Vec::with_capacity(per.len() * instances as usize);
        for instance in 0..instances {
            for (id, p) in per.iter().enumerate() {
                prims.push((instance, id as u32, *p));
            }
        }
        Ok(Frontend {
            cfg,
            es,
            gs,
            prims,
            next: 0,
            steps: 0,
            emits: 0,
            logged: 0,
            step_rates,
            at,
            detail: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn config(&self) -> &Config {
        &self.cfg
    }

    /// Input primitives left to run.
    #[cfg(test)]
    pub(crate) fn remaining(&self) -> usize {
        self.prims.len() - self.next
    }

    /// Run the next GS wave and the ES waves it reads, through `txn`. `None` when every
    /// input primitive has run.
    pub(crate) fn run_wave<B: Backing>(
        &mut self,
        txn: &mut Transaction<'_, B>,
    ) -> Result<Option<GsWave>, DrawError> {
        if self.next == self.prims.len() {
            return Ok(None);
        }
        let cfg = self.cfg;
        let verts = cfg.input.vertices();
        let capacity = cfg.es_waves as usize * 64;
        // Greedy grouping: at most 64 primitives, their distinct vertices in the ES waves.
        let mut unique: HashMap<(u32, u32), u32> = HashMap::new();
        let mut order: Vec<(u32, u32)> = Vec::new();
        let mut lanes = Vec::new();
        while lanes.len() < 64 && self.next < self.prims.len() {
            let (instance, id, v) = self.prims[self.next];
            let new = v[..verts]
                .iter()
                .filter(|&&x| !unique.contains_key(&(instance, x)))
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            if order.len() + new > capacity {
                break;
            }
            let mut offsets = [0u32; 6];
            for (n, &x) in v[..verts].iter().enumerate() {
                let u = *unique.entry((instance, x)).or_insert_with(|| {
                    order.push((instance, x));
                    order.len() as u32 - 1
                });
                // gs_vtx_offset: es2gs/4 of the vertex's ES wave plus its lane (dwords).
                offsets[n] = (u / 64) * cfg.esgs_itemsize * 64 + u % 64;
            }
            lanes.push((instance, id, offsets));
            self.next += 1;
        }
        let mut stores = Vec::new();
        // ES waves.
        for (w, chunk) in order.chunks(64).enumerate() {
            let mut wave = self.wave(&self.es, chunk.len());
            let es2gs = (w as u64 * cfg.es_wave_bytes()) as u32;
            for &(r, input) in &self.es.launch.sgprs {
                if input == SgprInput::EsGsOffset {
                    wave.sgpr[r as usize] = es2gs;
                }
            }
            for lane in 0..64 {
                let (instance, vertex) = chunk.get(lane).copied().unwrap_or(chunk[0]);
                for &(r, input) in &self.es.launch.vgprs {
                    wave.vgpr[r as usize][lane] = match input {
                        VgprInput::VertexId => vertex,
                        VgprInput::InstanceIdStepRate0 => instance / self.step_rates[0],
                        VgprInput::InstanceIdStepRate1 => instance / self.step_rates[1],
                        VgprInput::InstanceId => instance,
                        _ => unreachable!("prepare refused other ES inputs"),
                    };
                }
            }
            self.execute(Stage::Es, &mut wave, txn, &mut stores)?;
        }
        // The GS wave.
        let wave_id = 1;
        let mut wave = self.wave(&self.gs, lanes.len());
        for &(r, input) in &self.gs.launch.sgprs {
            wave.sgpr[r as usize] = match input {
                SgprInput::GsVsOffset => 0,
                SgprInput::GsWaveId => wave_id,
                _ => unreachable!("prepare refused scratch"),
            };
        }
        for lane in 0..64 {
            let (_, id, offsets) = lanes.get(lane).copied().unwrap_or(lanes[0]);
            for &(r, input) in &self.gs.launch.vgprs {
                wave.vgpr[r as usize][lane] = match input {
                    // Unused vertex slots of a smaller primitive read as 0 (ASSUMED).
                    VgprInput::GsVertexOffset(n) => offsets[usize::from(n)],
                    // Restarts per instance (GL/Vulkan primitive id).
                    VgprInput::GsPrimitiveId => id,
                    // VGT_GS_INSTANCE_CNT.ENABLE is refused: one invocation.
                    VgprInput::GsInstanceId => 0,
                    _ => unreachable!("geometry launch has no other VGPRs"),
                };
            }
        }
        let launched = wave.exec;
        let messages = self.execute(Stage::Gs, &mut wave, txn, &mut stores)?;
        let emitted_events = self.messages(&messages, launched, wave_id)?;
        let mut emitted = vec![0u32; lanes.len()];
        let mut vertices = Vec::new();
        for (lane, events) in emitted_events.iter().enumerate().take(lanes.len()) {
            let mut strip: Vec<u32> = Vec::new();
            for &event in events {
                match event {
                    Event::Emit => {
                        let k = emitted[lane];
                        if k >= cfg.max_vert_out {
                            return skip("skipped_gs_max_vert_out_exceeded");
                        }
                        emitted[lane] += 1;
                        strip.push(ring_vertex(&cfg, 0, lane as u32, k));
                    }
                    Event::Cut => {
                        list(cfg, &strip, &mut vertices);
                        strip.clear();
                    }
                }
            }
            list(cfg, &strip, &mut vertices);
        }
        self.emits += emitted.iter().map(|&n| u64::from(n)).sum::<u64>();
        if self.emits > MAX_EMITS {
            return skip("skipped_gs_output_budget");
        }
        Ok(Some(GsWave {
            gs2vs_offset: 0,
            lanes: lanes.len() as u32,
            emitted,
            vertices,
            stores,
        }))
    }

    fn wave(&self, s: &StageProgram, lanes: usize) -> Wave {
        new_wave(s, lanes)
    }

    fn execute<B: Backing>(
        &mut self,
        stage: Stage,
        wave: &mut Wave,
        txn: &mut Transaction<'_, B>,
        stores: &mut Vec<(u64, Vec<u8>)>,
    ) -> Result<Vec<interp::Message>, DrawError> {
        let s = if stage == Stage::Es {
            &self.es
        } else {
            &self.gs
        };
        let mut memory = Logged {
            txn,
            log: stores,
            bytes: &mut self.logged,
        };
        let result = interp::run(
            wave,
            &s.program,
            &mut Env {
                code_va: s.code_va,
                subroutines: &s.subroutines,
                memory: &mut memory,
                images: None,
                max_instructions: MAX_STEPS - self.steps,
                memtime: 0,
            },
        );
        if let Some(fault) = txn.take_fault() {
            return Err(DrawError::Fault(fault));
        }
        if self.logged > MAX_LOG {
            return skip("skipped_gs_output_budget");
        }
        match result {
            Ok(out) => {
                self.steps += out.instructions;
                if !out.exports.is_empty() {
                    return skip("skipped_gs_export");
                }
                if stage == Stage::Es && !out.messages.is_empty() {
                    unreachable!("ES admission refuses messages");
                }
                Ok(out.messages)
            }
            Err(InterpError::StepLimit) => skip("skipped_gs_step_budget"),
            Err(e) => {
                self.detail = Some(format!("{stage:?} at {:#x}: {e:?}", self.at));
                skip("skipped_gs_interpreter")
            }
        }
    }

    /// Per-lane emit/cut events from the wave's messages, in order. Lanes outside
    /// `launched` (padding) are ignored.
    fn messages(
        &mut self,
        messages: &[interp::Message],
        launched: u64,
        wave_id: u32,
    ) -> Result<Vec<Vec<Event>>, DrawError> {
        let mut events = vec![Vec::new(); 64];
        let mut done = false;
        for m in messages {
            if done {
                return skip("skipped_gs_message_after_done");
            }
            if m.m0 & 0xff != wave_id {
                return skip("skipped_gs_message_wave_id");
            }
            let (id, op, stream) = (m.simm16 & 0xf, m.simm16 >> 4 & 3, m.simm16 >> 8 & 3);
            if m.simm16 & !0x33f != 0 {
                return skip("skipped_gs_message");
            }
            match (id, op) {
                (2, 1..=3) => {
                    if stream != 0 {
                        return skip("skipped_gs_stream");
                    }
                    for (lane, events) in events.iter_mut().enumerate() {
                        if (m.exec & launched) >> lane & 1 == 0 {
                            continue;
                        }
                        if op & 2 != 0 {
                            events.push(Event::Emit);
                        }
                        if op & 1 != 0 {
                            events.push(Event::Cut);
                        }
                    }
                }
                (3, 0) if stream == 0 => done = true,
                _ => return skip("skipped_gs_message"),
            }
        }
        if !done {
            return skip("skipped_gs_done_missing");
        }
        Ok(events)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Emit,
    Cut,
}

/// Append one emitted strip as a primitive list. Triangles keep the strip's winding (odd
/// triangle `i` is `(v_i, v_{i+2}, v_{i+1})`) and put the provoking vertex (`v_i`, or
/// `v_{i+2}` with PROVOKING_VTX_LAST) first, as required by the copy draw's interpolation
/// ABI. Cyclic rotation preserves winding, just like ordinary geometry preparation.
fn list(cfg: Config, strip: &[u32], out: &mut Vec<u32>) {
    match cfg.output {
        Output::Points => out.extend_from_slice(strip),
        Output::LineStrip => {
            for v in strip.windows(2) {
                out.extend_from_slice(v);
            }
        }
        Output::TriangleStrip => {
            for (i, v) in strip.windows(3).enumerate() {
                let tri = match (i % 2 == 0, cfg.provoking_last) {
                    (true, false) => [v[0], v[1], v[2]],
                    (true, true) => [v[2], v[0], v[1]],
                    (false, false) => [v[0], v[2], v[1]],
                    (false, true) => [v[2], v[1], v[0]],
                };
                out.extend_from_slice(&tri);
            }
        }
    }
}

/// Wave instructions the CPU copy-shader runs of one layered draw may execute.
const MAX_COPY_STEPS: u64 = 4_000_000;

/// The render-target array index of every vertex of a layered GS copy draw
/// (S35, `docs/research/s35-gs-layer.md`): the title's VS copy shader runs on the CPU
/// wave interpreter over the same ring bytes the host copy draw reads, and its
/// `exp pos1` Z (the misc vector's layer, Mesa `ac_nir_export_position` on GFX6-8) is
/// collected per vertex. Nothing is written: a store is a named refusal.
pub(crate) struct CopyLayers {
    vs: StageProgram,
    steps: u64,
    at: u64,
    /// Detail of the last named refusal.
    pub detail: Option<String>,
}

/// Memory of a copy-shader run: reads through the draw's cumulative ring overlay,
/// recording every guest range; any store is refused.
struct CopyReads<'t, 'a, B> {
    txn: &'t mut Transaction<'a, B>,
    budget: &'t mut usize,
    reads: &'t mut Vec<(u64, u64)>,
    refused: &'t mut Option<&'static str>,
}
impl<B: Backing> Memory for CopyReads<'_, '_, B> {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        // The transaction's own I/O budget would fault; refuse by name first.
        if out.len() > *self.budget || self.reads.len() >= MAX_COPY_READS {
            *self.refused = Some("skipped_gs_layer_overlay_budget");
            return Err(MemFault);
        }
        *self.budget -= out.len();
        self.reads.push((va, va + out.len() as u64));
        self.txn.read(va, out)
    }
    fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
        *self.refused = Some("skipped_gs_layer_copy_store");
        Err(MemFault)
    }
}

/// Recorded copy-shader read ranges one layered draw may keep.
const MAX_COPY_READS: usize = 1 << 20;

impl CopyLayers {
    /// Read and admit the copy shader of the copy draw state `d` (VS and PS only).
    pub(crate) fn prepare(
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        regs: &ShadowRegs,
        d: &DrawState,
        at: u64,
        detail: &mut Option<String>,
    ) -> Result<CopyLayers, DrawError> {
        let named = |e: DrawError, detail: &mut Option<String>| match e {
            DrawError::Skip(reason) => {
                detail.get_or_insert_with(|| reason.to_string());
                DrawError::Skip("skipped_gs_layer_copy_shader")
            }
            e => e,
        };
        let vs = prepare_stage(maps, backing, ctx, regs, d, Stage::Vs, at, detail)
            .map_err(|e| named(e, detail))?;
        // User data only: streamout and scratch inputs have no CPU backing.
        // The host copy draw runs one instance, so every instance input is 0.
        if !vs.launch.sgprs.is_empty()
            || vs.launch.vgprs.iter().any(|&(_, input)| {
                !matches!(
                    input,
                    VgprInput::VertexId
                        | VgprInput::InstanceId
                        | VgprInput::InstanceIdStepRate0
                        | VgprInput::InstanceIdStepRate1
                )
            })
        {
            return skip("skipped_gs_layer_copy_shader");
        }
        Ok(CopyLayers {
            vs,
            steps: 0,
            at,
            detail: None,
        })
    }

    /// The layer each copy-shader vertex id of `ids` exports, reading guest memory
    /// through `txn`. `budget` is the transaction I/O the caller still allows; every
    /// read is appended to `reads` (VA ranges).
    pub(crate) fn layers<B: Backing>(
        &mut self,
        txn: &mut Transaction<'_, B>,
        budget: &mut usize,
        reads: &mut Vec<(u64, u64)>,
        ids: &[u32],
    ) -> Result<Vec<u32>, DrawError> {
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(64) {
            let mut wave = new_wave(&self.vs, chunk.len());
            for lane in 0..64 {
                let id = chunk.get(lane).copied().unwrap_or(chunk[0]);
                for &(r, input) in &self.vs.launch.vgprs {
                    wave.vgpr[r as usize][lane] = if input == VgprInput::VertexId { id } else { 0 };
                }
            }
            let launched = wave.exec;
            let mut refused = None;
            let mut memory = CopyReads {
                txn,
                budget,
                reads,
                refused: &mut refused,
            };
            let result = interp::run(
                &mut wave,
                &self.vs.program,
                &mut Env {
                    code_va: self.vs.code_va,
                    subroutines: &self.vs.subroutines,
                    memory: &mut memory,
                    images: None,
                    max_instructions: MAX_COPY_STEPS - self.steps,
                    memtime: 0,
                },
            );
            if let Some(reason) = refused {
                return skip(reason);
            }
            if let Some(fault) = txn.take_fault() {
                return Err(DrawError::Fault(fault));
            }
            let outcome = match result {
                Ok(outcome) => outcome,
                Err(InterpError::StepLimit) => return skip("skipped_gs_layer_copy_budget"),
                Err(e) => {
                    self.detail = Some(format!("VS copy at {:#x}: {e:?}", self.at));
                    return skip("skipped_gs_layer_copy_interpreter");
                }
            };
            self.steps += outcome.instructions;
            let mut layer = [None; 64];
            for e in outcome
                .exports
                .iter()
                .filter(|e| e.target == ExportTarget::Pos(1))
            {
                for (lane, slot) in layer.iter_mut().enumerate().take(chunk.len()) {
                    if (e.exec & launched) >> lane & 1 == 0 {
                        continue;
                    }
                    // The host lowering stores Z only from an uncompressed export
                    // that enables it (shader.rs `GraphicsAbi::export`).
                    if e.compr || e.en & 4 == 0 {
                        return skip("skipped_gs_layer_export");
                    }
                    // Which of two POS1 exports the PA keeps is not established.
                    if slot.replace(e.data[lane][2]).is_some() {
                        return skip("skipped_gs_layer_export_count");
                    }
                }
            }
            for slot in layer.iter().take(chunk.len()) {
                out.push(slot.ok_or(DrawError::Skip("skipped_gs_layer_missing"))?);
            }
        }
        Ok(out)
    }
}

/// Check one copy draw's triangle list (`vertices`, three ids per triangle) against
/// the per-vertex `layer`: every triangle has one layer, and it is below `limit`, the
/// smallest slice count of the attached targets' views (`CB_COLOR*_VIEW`).
///
/// Vulkan requires the same `Layer` at every vertex of a primitive and leaves every
/// layer undefined for a value outside the framebuffer ("Layer" built-in). GCN takes
/// slice `SLICE_START + index`; neither its choice for mixed values in a primitive
/// nor its behaviour past `SLICE_MAX` (clamp or drop) is established, so both refuse.
pub(crate) fn check_primitive_layers(
    vertices: &[u32],
    layer: impl Fn(u32) -> u32,
    limit: u32,
) -> Result<(), DrawError> {
    for triangle in vertices.chunks(3) {
        let first = layer(triangle[0]);
        if triangle[1..].iter().any(|&v| layer(v) != first) {
            return skip("skipped_gs_layer_varying");
        }
        if first >= limit {
            return skip("skipped_gs_layer_range");
        }
    }
    Ok(())
}

fn new_wave(s: &StageProgram, lanes: usize) -> Wave {
    debug_assert!((1..=64).contains(&lanes));
    let mut wave = Wave {
        exec: u64::MAX >> (64 - lanes),
        sgprs: (s.launch.rsrc1.sgprs as usize).min(104),
        vgprs: s.launch.rsrc1.vgprs as usize,
        mode: s.mode,
        ..Wave::default()
    };
    wave.sgpr[..s.user.len()].copy_from_slice(&s.user);
    wave
}

#[cfg(test)]
#[path = "gs_tests.rs"]
mod tests;
