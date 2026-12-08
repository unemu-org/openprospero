// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Launch inputs: what the SPI writes into a wave's registers before its first instruction.
//!
//! A GCN program does not receive its system values through an API. The SPI preloads them:
//! first `USER_SGPR` user-data words in `s0..`, then the system SGPRs the stage's
//! `PGM_RSRC2` enables, packed into consecutive registers in a fixed order, and the system
//! VGPRs from `v0`. The same binary under different enable bits reads its workgroup id or
//! its barycentrics out of different registers, so [`Launch`] is part of what a recompiled
//! shader is keyed on.
//!
//! Field positions come from Mesa `gfx7.json` ([`crate::regs`]). The ORDER of the system
//! registers, which no register description states, comes from the two drivers that
//! program these fields for GFX7 and from LLVM (`docs/research/port-rsrc2.md`):
//!
//! * compute: user data, `TGID_X/Y/Z` (each only when enabled), `TG_SIZE`, the scratch
//!   wave offset; VGPRs `v0..=v{TIDIG_COMP_CNT}` are the thread id in the group, x, y, z
//!   (radeonsi `si_shader_args.c`; LLVM `amdhsa` kernels for gfx701, checked in
//!   `tests/launch.rs`). LLVM never produces `TG_SIZE_EN` or `TGID_X_EN` = 0: the place of
//!   `TG_SIZE` is from radeonsi only (ASSUMED);
//! * vertex (the VS hardware stage): user data, the streamout config and write index
//!   (`SO_EN`), one buffer offset per `SO_BASEn_EN`, the scratch wave offset; VGPRs
//!   vertex id, `InstanceID / StepRate0`, primitive id (or `InstanceID / StepRate1` when
//!   `VGT_PRIMITIVEID_EN` is clear), instance id, `VGPR_COMP_CNT + 1` of them (radeonsi,
//!   radv `radv_shader.c`). No independent oracle: ASSUMED;
//! * pixel: user data, the primitive mask (always), the scratch wave offset; VGPRs one
//!   group per `SPI_PS_INPUT_ADDR` bit in bit order, `SPI_PS_INPUT_ENA` saying which
//!   allocated groups the SPI actually writes (radeonsi, `ac_compact_ps_vgpr_args`; LLVM
//!   `amdpal` pixel shaders for gfx701). LLVM shows the scratch offset right after the
//!   SGPR arguments; that the primitive mask is the last of them is radeonsi's
//!   (`SI_PARAM_PRIM_MASK`), so its place is ASSUMED.
//!
//! * export (the ES hardware stage, GFX6-8 legacy geometry): user data, the ES→GS ring
//!   offset (always), the scratch wave offset; VGPRs as the vertex stage, `VGPR_COMP_CNT + 1`
//!   of them (radeonsi `si_shader_args.c` `es2gs_offset` and `si_get_vs_vgpr_comp_cnt`, "GFX6-9
//!   ES,VS (VertexID, InstanceID / StepRate0, VSPrimID, InstanceID)"; radv
//!   `radv_shader_args.c`). The scratch offset after the ring offset is ASSUMED (ACO order);
//! * geometry (the GS hardware stage, legacy): user data, the GS→VS ring offset, the GS wave
//!   id, the scratch wave offset; eight VGPRs, always: vertex offsets 0 and 1, the primitive
//!   id, vertex offsets 2 to 5, the invocation id (radeonsi and radv agree; `PGM_RSRC1_GS`
//!   has no `VGPR_COMP_CNT`). No independent oracle: ASSUMED.
//!
//! The LS and HS hardware stages are not decoded yet: [`LaunchError::Stage`].

use crate::regs::{enums, fields as f, reg};
use crate::state::{DrawState, Stage};

/// User-data registers a GFX7 stage has (`SPI_SHADER_USER_DATA_*_0..15`,
/// `COMPUTE_USER_DATA_0..15`). `USER_SGPR` is a 5-bit field, so larger values are encodable
/// but name registers that do not exist.
pub const MAX_USER_SGPRS: u8 = 16;

/// LDS a GFX7 workgroup can allocate (Mesa `ac_gpu_info.c`, `lds_size_per_workgroup`).
pub const MAX_LDS_BYTES: u32 = 64 * 1024;

/// Bytes per `LDS_SIZE` unit on GFX7 (Mesa `ac_shader_util.h`,
/// `ac_shader_encode_lds_size`).
pub const LDS_GRANULE_BYTES: u32 = 512;

/// A component of a 3D id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Axis {
    /// x.
    X,
    /// y.
    Y,
    /// z.
    Z,
}

impl Axis {
    /// x, y, z.
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];
}

/// A system value the SPI writes into an SGPR after the user data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SgprInput {
    /// The workgroup id along one axis (compute, `TGID_*_EN`).
    WorkgroupId(Axis),
    /// The threadgroup-size word (compute, `TG_SIZE_EN`). Its bit layout is not decoded
    /// here (`docs/research/port-rsrc2.md`).
    TgSize,
    /// The scratch wave offset (`SCRATCH_EN`).
    ScratchWaveOffset,
    /// The primitive mask a pixel shader moves into M0 for `v_interp_*` (always loaded).
    PrimMask,
    /// The streamout configuration word (vertex, `SO_EN`).
    StreamoutConfig,
    /// The streamout write index (vertex, `SO_EN`).
    StreamoutWriteIndex,
    /// The offset of streamout buffer `n` (vertex, `SO_BASEn_EN`).
    StreamoutOffset(u8),
    /// The byte offset of the wave's ES→GS ring region (export, always loaded).
    EsGsOffset,
    /// The byte offset of the wave's GS→VS ring region (geometry, always loaded).
    GsVsOffset,
    /// The GS wave id `s_sendmsg` GS messages carry in `M0[7:0]` (geometry, always loaded).
    GsWaveId,
}

/// A pixel-shader input group (`SPI_PS_INPUT_ENA` / `SPI_PS_INPUT_ADDR`), in bit order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PsInput {
    /// Perspective barycentrics at the sample (I, J).
    PerspSample,
    /// Perspective barycentrics at the pixel centre (I, J).
    PerspCenter,
    /// Perspective barycentrics at the centroid (I, J).
    PerspCentroid,
    /// Pull-model perspective (I/W, J/W, 1/W).
    PerspPullModel,
    /// Linear barycentrics at the sample (I, J).
    LinearSample,
    /// Linear barycentrics at the pixel centre (I, J).
    LinearCenter,
    /// Linear barycentrics at the centroid (I, J).
    LinearCentroid,
    /// Line stipple texture coordinate.
    LineStippleTex,
    /// Fragment position x (float).
    PosXFloat,
    /// Fragment position y (float).
    PosYFloat,
    /// Fragment position z (float).
    PosZFloat,
    /// Fragment position w (float).
    PosWFloat,
    /// Front-face flag.
    FrontFace,
    /// Ancillary word (sample id, render-target index).
    Ancillary,
    /// Sample coverage.
    SampleCoverage,
    /// Fixed-point position.
    PosFixedPt,
}

impl PsInput {
    /// Every group in `SPI_PS_INPUT_ADDR` bit order (bit `n` is `ALL[n]`).
    pub const ALL: [PsInput; 16] = [
        PsInput::PerspSample,
        PsInput::PerspCenter,
        PsInput::PerspCentroid,
        PsInput::PerspPullModel,
        PsInput::LinearSample,
        PsInput::LinearCenter,
        PsInput::LinearCentroid,
        PsInput::LineStippleTex,
        PsInput::PosXFloat,
        PsInput::PosYFloat,
        PsInput::PosZFloat,
        PsInput::PosWFloat,
        PsInput::FrontFace,
        PsInput::Ancillary,
        PsInput::SampleCoverage,
        PsInput::PosFixedPt,
    ];

    /// The group's enable field in `SPI_PS_INPUT_ENA` (and `SPI_PS_INPUT_ADDR`).
    pub fn field(self) -> crate::Field {
        use f::spi_ps_input_ena as e;
        match self {
            PsInput::PerspSample => e::PERSP_SAMPLE_ENA,
            PsInput::PerspCenter => e::PERSP_CENTER_ENA,
            PsInput::PerspCentroid => e::PERSP_CENTROID_ENA,
            PsInput::PerspPullModel => e::PERSP_PULL_MODEL_ENA,
            PsInput::LinearSample => e::LINEAR_SAMPLE_ENA,
            PsInput::LinearCenter => e::LINEAR_CENTER_ENA,
            PsInput::LinearCentroid => e::LINEAR_CENTROID_ENA,
            PsInput::LineStippleTex => e::LINE_STIPPLE_TEX_ENA,
            PsInput::PosXFloat => e::POS_X_FLOAT_ENA,
            PsInput::PosYFloat => e::POS_Y_FLOAT_ENA,
            PsInput::PosZFloat => e::POS_Z_FLOAT_ENA,
            PsInput::PosWFloat => e::POS_W_FLOAT_ENA,
            PsInput::FrontFace => e::FRONT_FACE_ENA,
            PsInput::Ancillary => e::ANCILLARY_ENA,
            PsInput::SampleCoverage => e::SAMPLE_COVERAGE_ENA,
            PsInput::PosFixedPt => e::POS_FIXED_PT_ENA,
        }
    }

    /// VGPRs the group occupies (radeonsi `si_shader_args.c`, `MESA_SHADER_FRAGMENT`).
    pub fn vgprs(self) -> u8 {
        match self {
            PsInput::PerspSample
            | PsInput::PerspCenter
            | PsInput::PerspCentroid
            | PsInput::LinearSample
            | PsInput::LinearCenter
            | PsInput::LinearCentroid => 2,
            PsInput::PerspPullModel => 3,
            _ => 1,
        }
    }
}

/// A system value the SPI writes into a VGPR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VgprInput {
    /// The thread id in the group along one axis (compute).
    ThreadId(Axis),
    /// Vertex id (vertex, `v0`).
    VertexId,
    /// `InstanceID / VGT_INSTANCE_STEP_RATE_0` (vertex, `v1`).
    InstanceIdStepRate0,
    /// Primitive id (vertex, `v2` when `VGT_PRIMITIVEID_EN.PRIMITIVEID_EN` is set).
    PrimitiveId,
    /// `InstanceID / VGT_INSTANCE_STEP_RATE_1` (vertex, `v2` when `PRIMITIVEID_EN` is clear).
    InstanceIdStepRate1,
    /// Vertex `v2` when `VGT_PRIMITIVEID_EN` was never written: [`VgprInput::PrimitiveId`]
    /// or [`VgprInput::InstanceIdStepRate1`], unknown which. Listed in
    /// [`Launch::ambiguous`].
    PrimitiveIdOrInstanceStep1,
    /// Instance id (vertex, `v3`).
    InstanceId,
    /// Component `component` of a pixel input group the SPI writes.
    Ps {
        /// The group.
        input: PsInput,
        /// Component within the group (0 for I, 1 for J, ...).
        component: u8,
    },
    /// The ES→GS ring dword offset of input vertex `n` of the primitive (geometry).
    GsVertexOffset(u8),
    /// The input primitive id (geometry, `v2`).
    GsPrimitiveId,
    /// The GS invocation (instance) id (geometry, `v7`).
    GsInstanceId,
    /// Component of a group `SPI_PS_INPUT_ADDR` allocates and `SPI_PS_INPUT_ENA` leaves
    /// clear: the register is reserved and the SPI writes nothing into it. Source (READ):
    /// radv `nir/radv_nir_lower_opt_fs_frag_pos.c` ("SPI_PS_INPUT_ENA is used to disable
    /// VGPR initialization ... while SPI_PS_INPUT_ADDR keeps them at the same VGPR
    /// locations", the reads then return "uninitialized values"); radeonsi `si_shader.c`
    /// asserts ENA ⊆ ADDR.
    PsUnwritten {
        /// The group.
        input: PsInput,
        /// Component within the group.
        component: u8,
    },
}

/// The `PGM_RSRC1` fields a wave starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rsrc1 {
    /// VGPRs allocated per lane: `(VGPRS + 1) * 4`.
    pub vgprs: u32,
    /// SGPRs allocated: `(SGPRS + 1) * 8`.
    pub sgprs: u32,
    /// `FLOAT_MODE`, raw (round and denorm bits as the MODE register holds them).
    pub float_mode: u8,
    /// `DX10_CLAMP`.
    pub dx10_clamp: bool,
    /// `IEEE_MODE`.
    pub ieee_mode: bool,
}

impl Rsrc1 {
    /// Decode a `PGM_RSRC1` word. Every stage's register has these fields at the same
    /// bits (gfx7.json); `COMPUTE_PGM_RSRC1` is used for the positions.
    pub fn decode(rsrc1: u32) -> Self {
        use f::compute_pgm_rsrc1 as r;
        Rsrc1 {
            vgprs: (r::VGPRS.get(rsrc1) + 1) * 4,
            sgprs: (r::SGPRS.get(rsrc1) + 1) * 8,
            float_mode: r::FLOAT_MODE.get(rsrc1) as u8,
            dx10_clamp: r::DX10_CLAMP.is_set(rsrc1),
            ieee_mode: r::IEEE_MODE.is_set(rsrc1),
        }
    }
}

/// The compute workgroup a dispatch launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Group {
    /// `COMPUTE_NUM_THREAD_X/Y/Z.NUM_THREAD_FULL`.
    pub threads: [u32; 3],
    /// LDS bytes: `COMPUTE_PGM_RSRC2.LDS_SIZE * 512`.
    pub lds_bytes: u32,
}

impl Group {
    /// Threads in the group.
    pub fn size(&self) -> u32 {
        self.threads.iter().product()
    }
}

/// The registers one wave starts with.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Launch {
    /// The hardware stage (`None`: compute).
    pub stage: Option<Stage>,
    /// User-data SGPRs: `s0..s{user_sgprs - 1}`.
    pub user_sgprs: u8,
    /// System SGPRs in register order, all after the user data.
    pub sgprs: Vec<(u8, SgprInput)>,
    /// System VGPRs in register order, from `v0`.
    pub vgprs: Vec<(u8, VgprInput)>,
    /// `PGM_RSRC1`.
    pub rsrc1: Rsrc1,
    /// The workgroup (compute only).
    pub group: Option<Group>,
    /// VGPRs whose meaning depends on a register the state does not have. A program that
    /// reads one cannot be translated; one that does not read it can.
    pub ambiguous: Vec<Ambiguous>,
}

/// A launch VGPR whose meaning depends on an unwritten register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ambiguous {
    /// The VGPR.
    pub vgpr: u8,
    /// The input it is listed as.
    pub input: VgprInput,
    /// Dword index of the register that would decide it.
    pub missing: u32,
}

impl Launch {
    /// The SGPR holding `input`, if the launch loads it.
    pub fn sgpr(&self, input: SgprInput) -> Option<u8> {
        self.sgprs
            .iter()
            .find(|(_, i)| *i == input)
            .map(|(r, _)| *r)
    }

    /// The VGPR holding `input`, if the launch loads it.
    pub fn vgpr(&self, input: VgprInput) -> Option<u8> {
        self.vgprs
            .iter()
            .find(|(_, i)| *i == input)
            .map(|(r, _)| *r)
    }

    /// SGPRs the SPI writes: user data plus system values.
    pub fn loaded_sgprs(&self) -> u32 {
        u32::from(self.user_sgprs) + self.sgprs.len() as u32
    }

    /// VGPRs the SPI reserves (written or not).
    pub fn loaded_vgprs(&self) -> u32 {
        self.vgprs.len() as u32
    }

    /// System SGPRs at or past the `PGM_RSRC1.SGPRS` allocation. LLVM counts only the
    /// registers a program uses into the allocation, so an enabled but unread system value
    /// can lie past it (`docs/research/port-rsrc2.md`, MEASURED). A program that reads one
    /// reads outside its allocation; deciding that is the consumer's job.
    pub fn sgprs_outside_allocation(&self) -> Vec<(u8, SgprInput)> {
        self.sgprs
            .iter()
            .filter(|(r, _)| u32::from(*r) >= self.rsrc1.sgprs)
            .copied()
            .collect()
    }

    /// System VGPRs at or past the `PGM_RSRC1.VGPRS` allocation.
    pub fn vgprs_outside_allocation(&self) -> Vec<(u8, VgprInput)> {
        self.vgprs
            .iter()
            .filter(|(r, _)| u32::from(*r) >= self.rsrc1.vgprs)
            .copied()
            .collect()
    }
}

/// Why the launch registers do not describe a wave this module can state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LaunchError {
    /// `USER_SGPR` names more user-data registers than GFX7 has.
    UserSgprs {
        /// The field value.
        count: u8,
    },
    /// `TIDIG_COMP_CNT` = 3: there is no fourth thread-id component.
    TidigCompCnt,
    /// `NUM_THREAD_FULL` is zero.
    NoThreads {
        /// The axis.
        axis: Axis,
    },
    /// `NUM_THREAD_PARTIAL` is set: partial edge groups are not modelled.
    PartialThreads {
        /// The axis.
        axis: Axis,
        /// The field value.
        partial: u32,
    },
    /// `LDS_SIZE` asks for more LDS than a GFX7 workgroup has.
    Lds {
        /// Bytes asked for.
        bytes: u32,
    },
    /// A streamout buffer offset is enabled without `SO_EN`.
    StreamoutBase {
        /// The buffer.
        buffer: u8,
    },
    /// `SPI_PS_INPUT_ENA` enables a group `SPI_PS_INPUT_ADDR` does not allocate.
    PsInputEna {
        /// `SPI_PS_INPUT_ENA`.
        ena: u32,
        /// `SPI_PS_INPUT_ADDR`.
        addr: u32,
    },
    /// A hardware stage whose launch layout is not decoded yet.
    Stage(Stage),
    /// The VS hardware stage runs a domain shader (`VGT_SHADER_STAGES_EN.VS_EN` =
    /// `VS_STAGE_DS`), whose VGPRs are tessellation coordinates; not decoded yet.
    DomainShader,
    /// The VS hardware stage runs the GS copy shader (`VGT_SHADER_STAGES_EN.VS_EN` =
    /// `VS_STAGE_COPY_SHADER`); its launch is not decoded yet.
    CopyShader,
    /// `SPI_SHADER_PGM_RSRC2_VS.OC_LDS_EN`: the VS stage reads off-chip LDS (tessellation);
    /// what the SPI loads for it is not decoded yet.
    OffchipLds,
    /// `OC_LDS_EN` or `LDS_SIZE` on the ES stage: the ES reads tessellation off-chip LDS or
    /// writes its outputs to on-chip LDS (GFX9 merged stages); neither is decoded.
    EsLds,
    /// `VGT_SHADER_STAGES_EN.ES_EN` is not `ES_STAGE_REAL`: the ES runs a domain shader.
    EsDomainShader,
    /// `SPI_PS_INPUT_ENA` or `SPI_PS_INPUT_ADDR` sets a bit above the 16 input groups.
    PsInputReserved {
        /// `SPI_PS_INPUT_ENA`.
        ena: u32,
        /// `SPI_PS_INPUT_ADDR`.
        addr: u32,
    },
    /// The stage is not active in the draw.
    Inactive(Stage),
    /// A register the launch depends on was never written ([`DrawState::missing`]); its
    /// value would be a guess.
    Missing {
        /// Dword index of the register.
        reg: u32,
    },
}

impl LaunchError {
    /// A short name for counting refusals by reason.
    pub fn reason(&self) -> &'static str {
        match self {
            LaunchError::UserSgprs { .. } => "user sgprs",
            LaunchError::TidigCompCnt => "tidig comp cnt",
            LaunchError::NoThreads { .. } => "no threads",
            LaunchError::PartialThreads { .. } => "partial threads",
            LaunchError::Lds { .. } => "lds size",
            LaunchError::StreamoutBase { .. } => "streamout base",
            LaunchError::PsInputEna { .. } => "ps input ena",
            LaunchError::Stage(_) => "stage",
            LaunchError::DomainShader => "domain shader",
            LaunchError::CopyShader => "copy shader",
            LaunchError::OffchipLds => "offchip lds",
            LaunchError::EsLds => "es lds",
            LaunchError::EsDomainShader => "es domain shader",
            LaunchError::PsInputReserved { .. } => "ps input reserved",
            LaunchError::Inactive(_) => "inactive",
            LaunchError::Missing { .. } => "missing register",
        }
    }
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, fm: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchError::UserSgprs { count } => {
                write!(fm, "USER_SGPR = {count}, more than {MAX_USER_SGPRS}")
            }
            LaunchError::TidigCompCnt => write!(fm, "TIDIG_COMP_CNT = 3"),
            LaunchError::NoThreads { axis } => write!(fm, "NUM_THREAD_{axis:?}.FULL = 0"),
            LaunchError::PartialThreads { axis, partial } => {
                write!(fm, "NUM_THREAD_{axis:?}.PARTIAL = {partial}")
            }
            LaunchError::Lds { bytes } => {
                write!(
                    fm,
                    "LDS_SIZE asks for {bytes} bytes, more than {MAX_LDS_BYTES}"
                )
            }
            LaunchError::StreamoutBase { buffer } => {
                write!(fm, "SO_BASE{buffer}_EN without SO_EN")
            }
            LaunchError::PsInputEna { ena, addr } => {
                write!(
                    fm,
                    "SPI_PS_INPUT_ENA {ena:#x} outside SPI_PS_INPUT_ADDR {addr:#x}"
                )
            }
            LaunchError::Stage(s) => write!(fm, "launch layout of the {s:?} stage not decoded"),
            LaunchError::DomainShader => write!(fm, "the VS stage runs a domain shader"),
            LaunchError::CopyShader => write!(fm, "the VS stage runs the GS copy shader"),
            LaunchError::OffchipLds => write!(fm, "OC_LDS_EN on the VS stage"),
            LaunchError::EsLds => write!(fm, "OC_LDS_EN or LDS_SIZE on the ES stage"),
            LaunchError::EsDomainShader => write!(fm, "the ES stage runs a domain shader"),
            LaunchError::PsInputReserved { ena, addr } => write!(
                fm,
                "SPI_PS_INPUT_ENA {ena:#x} / SPI_PS_INPUT_ADDR {addr:#x} set bits above the 16 groups"
            ),
            LaunchError::Inactive(s) => write!(fm, "the {s:?} stage is not active"),
            LaunchError::Missing { reg } => write!(
                fm,
                "{} was never written",
                crate::catalog::name(*reg).unwrap_or("register")
            ),
        }
    }
}

impl std::error::Error for LaunchError {}

fn user_sgprs(field: u32) -> Result<u8, LaunchError> {
    let count = field as u8;
    if count > MAX_USER_SGPRS {
        return Err(LaunchError::UserSgprs { count });
    }
    Ok(count)
}

/// Assign consecutive SGPRs from `user` to `sgprs` and consecutive VGPRs from `v0` to
/// `vgprs`.
fn pack(
    stage: Option<Stage>,
    rsrc1: u32,
    user: u8,
    sgprs: Vec<SgprInput>,
    vgprs: Vec<VgprInput>,
    group: Option<Group>,
) -> Launch {
    Launch {
        stage,
        user_sgprs: user,
        sgprs: sgprs
            .into_iter()
            .enumerate()
            .map(|(n, i)| (user + n as u8, i))
            .collect(),
        vgprs: vgprs
            .into_iter()
            .enumerate()
            .map(|(n, i)| (n as u8, i))
            .collect(),
        rsrc1: Rsrc1::decode(rsrc1),
        group,
        ambiguous: Vec::new(),
    }
}

/// The launch of a compute dispatch from `COMPUTE_PGM_RSRC1`, `COMPUTE_PGM_RSRC2` and
/// `COMPUTE_NUM_THREAD_X/Y/Z`.
pub fn compute(rsrc1: u32, rsrc2: u32, num_thread: [u32; 3]) -> Result<Launch, LaunchError> {
    use f::compute_num_thread_x as t;
    use f::compute_pgm_rsrc2 as r;
    let user = user_sgprs(r::USER_SGPR.get(rsrc2))?;
    let mut threads = [0u32; 3];
    for (axis, (n, &reg)) in Axis::ALL.iter().zip(threads.iter_mut().zip(&num_thread)) {
        let partial = t::NUM_THREAD_PARTIAL.get(reg);
        if partial != 0 {
            return Err(LaunchError::PartialThreads {
                axis: *axis,
                partial,
            });
        }
        *n = t::NUM_THREAD_FULL.get(reg);
        if *n == 0 {
            return Err(LaunchError::NoThreads { axis: *axis });
        }
    }
    let lds_bytes = r::LDS_SIZE.get(rsrc2) * LDS_GRANULE_BYTES;
    if lds_bytes > MAX_LDS_BYTES {
        return Err(LaunchError::Lds { bytes: lds_bytes });
    }
    let tidig = r::TIDIG_COMP_CNT.get(rsrc2);
    if tidig == 3 {
        return Err(LaunchError::TidigCompCnt);
    }
    let mut sgprs = Vec::new();
    for (axis, en) in Axis::ALL
        .iter()
        .zip([r::TGID_X_EN, r::TGID_Y_EN, r::TGID_Z_EN])
    {
        if en.is_set(rsrc2) {
            sgprs.push(SgprInput::WorkgroupId(*axis));
        }
    }
    if r::TG_SIZE_EN.is_set(rsrc2) {
        sgprs.push(SgprInput::TgSize);
    }
    if r::SCRATCH_EN.is_set(rsrc2) {
        sgprs.push(SgprInput::ScratchWaveOffset);
    }
    let vgprs = Axis::ALL[..=tidig as usize]
        .iter()
        .map(|a| VgprInput::ThreadId(*a))
        .collect();
    Ok(pack(
        None,
        rsrc1,
        user,
        sgprs,
        vgprs,
        Some(Group { threads, lds_bytes }),
    ))
}

/// The launch of the VS hardware stage from `SPI_SHADER_PGM_RSRC1_VS`,
/// `SPI_SHADER_PGM_RSRC2_VS` and `VGT_PRIMITIVEID_EN` (read only when `VGPR_COMP_CNT` ≥ 2).
///
/// `primitiveid_en` is `None` when the register was never written: `v2` is then
/// [`VgprInput::PrimitiveIdOrInstanceStep1`] and listed in [`Launch::ambiguous`]. The
/// register's value after `CLEAR_STATE` is not known here (`docs/research/port-rsrc2.md`).
pub fn vertex(rsrc1: u32, rsrc2: u32, primitiveid_en: Option<u32>) -> Result<Launch, LaunchError> {
    use f::spi_shader_pgm_rsrc2_vs as r;
    let user = user_sgprs(r::USER_SGPR.get(rsrc2))?;
    if r::OC_LDS_EN.is_set(rsrc2) {
        return Err(LaunchError::OffchipLds);
    }
    let so = r::SO_EN.is_set(rsrc2);
    let mut sgprs = Vec::new();
    if so {
        sgprs.push(SgprInput::StreamoutConfig);
        sgprs.push(SgprInput::StreamoutWriteIndex);
    }
    for (n, base) in [
        r::SO_BASE0_EN,
        r::SO_BASE1_EN,
        r::SO_BASE2_EN,
        r::SO_BASE3_EN,
    ]
    .iter()
    .enumerate()
    {
        if base.is_set(rsrc2) {
            if !so {
                return Err(LaunchError::StreamoutBase { buffer: n as u8 });
            }
            sgprs.push(SgprInput::StreamoutOffset(n as u8));
        }
    }
    if r::SCRATCH_EN.is_set(rsrc2) {
        sgprs.push(SgprInput::ScratchWaveOffset);
    }
    let (vgprs, ambiguous) = vertex_vgprs(rsrc1, primitiveid_en);
    let mut l = pack(Some(Stage::Vs), rsrc1, user, sgprs, vgprs, None);
    l.ambiguous.extend(ambiguous);
    Ok(l)
}

/// The VS-layout VGPRs (`VGPR_COMP_CNT + 1` of them) of a stage that runs a vertex shader,
/// with `v2` resolved from `VGT_PRIMITIVEID_EN` (`None`: never written, ambiguous).
fn vertex_vgprs(rsrc1: u32, primitiveid_en: Option<u32>) -> (Vec<VgprInput>, Option<Ambiguous>) {
    let v2 = match primitiveid_en {
        Some(r) if f::vgt_primitiveid_en::PRIMITIVEID_EN.is_set(r) => VgprInput::PrimitiveId,
        Some(_) => VgprInput::InstanceIdStepRate1,
        None => VgprInput::PrimitiveIdOrInstanceStep1,
    };
    let all = [
        VgprInput::VertexId,
        VgprInput::InstanceIdStepRate0,
        v2,
        VgprInput::InstanceId,
    ];
    let count = f::spi_shader_pgm_rsrc1_vs::VGPR_COMP_CNT.get(rsrc1) as usize + 1;
    let ambiguous =
        (count > 2 && v2 == VgprInput::PrimitiveIdOrInstanceStep1).then_some(Ambiguous {
            vgpr: 2,
            input: v2,
            missing: reg::VGT_PRIMITIVEID_EN,
        });
    (all[..count].to_vec(), ambiguous)
}

/// The launch of the ES hardware stage (legacy geometry: the ES runs the vertex shader and
/// writes the ES→GS ring) from `SPI_SHADER_PGM_RSRC1_ES`, `SPI_SHADER_PGM_RSRC2_ES` and
/// `VGT_PRIMITIVEID_EN` (as [`vertex`]). `RSRC1_ES` has the `RSRC1_VS` layout and `RSRC2_ES`
/// the `RSRC2_ES_VS` one (gfx7.json).
pub fn export(rsrc1: u32, rsrc2: u32, primitiveid_en: Option<u32>) -> Result<Launch, LaunchError> {
    use f::spi_shader_pgm_rsrc2_es_vs as r;
    let user = user_sgprs(r::USER_SGPR.get(rsrc2))?;
    if r::OC_LDS_EN.is_set(rsrc2) || r::LDS_SIZE.get(rsrc2) != 0 {
        return Err(LaunchError::EsLds);
    }
    let mut sgprs = vec![SgprInput::EsGsOffset];
    if r::SCRATCH_EN.is_set(rsrc2) {
        sgprs.push(SgprInput::ScratchWaveOffset);
    }
    let (vgprs, ambiguous) = vertex_vgprs(rsrc1, primitiveid_en);
    let mut l = pack(Some(Stage::Es), rsrc1, user, sgprs, vgprs, None);
    l.ambiguous.extend(ambiguous);
    Ok(l)
}

/// The launch of the GS hardware stage (legacy geometry) from `SPI_SHADER_PGM_RSRC1_GS` and
/// `SPI_SHADER_PGM_RSRC2_GS`.
pub fn geometry(rsrc1: u32, rsrc2: u32) -> Result<Launch, LaunchError> {
    use f::spi_shader_pgm_rsrc2_gs as r;
    let user = user_sgprs(r::USER_SGPR.get(rsrc2))?;
    let mut sgprs = vec![SgprInput::GsVsOffset, SgprInput::GsWaveId];
    if r::SCRATCH_EN.is_set(rsrc2) {
        sgprs.push(SgprInput::ScratchWaveOffset);
    }
    let vgprs = vec![
        VgprInput::GsVertexOffset(0),
        VgprInput::GsVertexOffset(1),
        VgprInput::GsPrimitiveId,
        VgprInput::GsVertexOffset(2),
        VgprInput::GsVertexOffset(3),
        VgprInput::GsVertexOffset(4),
        VgprInput::GsVertexOffset(5),
        VgprInput::GsInstanceId,
    ];
    Ok(pack(Some(Stage::Gs), rsrc1, user, sgprs, vgprs, None))
}

/// The launch of the PS hardware stage from `SPI_SHADER_PGM_RSRC1_PS`,
/// `SPI_SHADER_PGM_RSRC2_PS`, `SPI_PS_INPUT_ENA` and `SPI_PS_INPUT_ADDR`.
pub fn pixel(rsrc1: u32, rsrc2: u32, ena: u32, addr: u32) -> Result<Launch, LaunchError> {
    use f::spi_shader_pgm_rsrc2_ps as r;
    let user = user_sgprs(r::USER_SGPR.get(rsrc2))?;
    let all = PsInput::ALL.iter().fold(0, |m, i| m | i.field().mask());
    if (ena | addr) & !all != 0 {
        return Err(LaunchError::PsInputReserved { ena, addr });
    }
    if ena & !addr != 0 {
        return Err(LaunchError::PsInputEna { ena, addr });
    }
    let mut sgprs = vec![SgprInput::PrimMask];
    if r::SCRATCH_EN.is_set(rsrc2) {
        sgprs.push(SgprInput::ScratchWaveOffset);
    }
    let mut vgprs = Vec::new();
    for input in PsInput::ALL {
        if !input.field().is_set(addr) {
            continue;
        }
        let written = input.field().is_set(ena);
        for component in 0..input.vgprs() {
            vgprs.push(if written {
                VgprInput::Ps { input, component }
            } else {
                VgprInput::PsUnwritten { input, component }
            });
        }
    }
    Ok(pack(Some(Stage::Ps), rsrc1, user, sgprs, vgprs, None))
}

impl DrawState {
    /// The launch of one of the draw's active stages.
    ///
    /// Every register the launch reads must have been written: one listed in
    /// [`DrawState::missing`] is [`LaunchError::Missing`], not a zero. The exception is
    /// `VGT_PRIMITIVEID_EN`, which decides only the meaning of VS `v2`: when it is missing,
    /// `v2` is listed in [`Launch::ambiguous`] instead.
    pub fn launch(&self, stage: Stage) -> Result<Launch, LaunchError> {
        let s = self
            .shaders
            .iter()
            .find(|s| s.stage == stage)
            .ok_or(LaunchError::Inactive(stage))?;
        let need = |reg: u32| {
            if self.missing.contains(&crate::Missing::Reg(reg)) {
                Err(LaunchError::Missing { reg })
            } else {
                Ok(())
            }
        };
        let regs = stage.regs();
        need(regs.rsrc1)?;
        need(regs.rsrc2)?;
        match stage {
            Stage::Vs if self.stages_en.vs() == enums::vgt_stages_vs_en::VS_STAGE_DS => {
                Err(LaunchError::DomainShader)
            }
            Stage::Vs if self.stages_en.vs() == enums::vgt_stages_vs_en::VS_STAGE_COPY_SHADER => {
                Err(LaunchError::CopyShader)
            }
            Stage::Vs => {
                let written = !self
                    .missing
                    .contains(&crate::Missing::Reg(reg::VGT_PRIMITIVEID_EN));
                vertex(s.rsrc1, s.rsrc2, written.then_some(self.io.primitive_id_en))
            }
            Stage::Es if self.stages_en.es() != enums::vgt_stages_es_en::ES_STAGE_REAL => {
                Err(LaunchError::EsDomainShader)
            }
            Stage::Es => {
                let written = !self
                    .missing
                    .contains(&crate::Missing::Reg(reg::VGT_PRIMITIVEID_EN));
                export(s.rsrc1, s.rsrc2, written.then_some(self.io.primitive_id_en))
            }
            Stage::Gs => geometry(s.rsrc1, s.rsrc2),
            Stage::Ps => {
                need(reg::SPI_PS_INPUT_ENA)?;
                need(reg::SPI_PS_INPUT_ADDR)?;
                pixel(
                    s.rsrc1,
                    s.rsrc2,
                    self.io.ps_input_ena,
                    self.io.ps_input_addr,
                )
            }
            _ => Err(LaunchError::Stage(stage)),
        }
    }
}
