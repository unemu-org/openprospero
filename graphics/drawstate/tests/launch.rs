// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Launch registers (`opgpu_drawstate::launch`) against two oracles:
//!
//! * words built with Mesa's `S_xxx_` macros the way radeonsi/radv build them
//!   (`tests/data/mesa_fields.txt`, `oracle/build.sh`). These check the ENCODING (that the
//!   decoder reads the fields Mesa writes), not the register map: Mesa's macros and our
//!   field positions both come from gfx7.json, and the expected layouts in those tests are
//!   the decoder's own rule;
//! * LLVM 21 for gfx701 (`tests/data/launch_llvm.txt`, `oracle/launch_corpus.py`): the
//!   register map. For each program, the PGM_RSRC words LLVM wrote, what it says it enabled
//!   and allocated, and the register it reads each system value from.
//!
//! What has no independent oracle (ASSUMED, from Mesa only; `docs/research/port-rsrc2.md`):
//! the VS SGPR order (streamout config, write index, buffer offsets, scratch) and VGPR order
//! (vertex id, instance id / step rate 0, primitive id or instance id / step rate 1,
//! instance id); the PS primitive mask directly after the user data; `TG_SIZE` between
//! the workgroup ids and the scratch offset; `TGID_X_EN` = 0.

use opgpu_drawstate::launch::{
    self, Axis, LaunchError, PsInput, SgprInput, VgprInput, MAX_USER_SGPRS,
};

const MESA: &str = include_str!("data/mesa_fields.txt");
const LLVM: &str = include_str!("data/launch_llvm.txt");

fn mesa(name: &str) -> u32 {
    let l = MESA
        .lines()
        .find(|l| l.starts_with("CASE ") && l.split_whitespace().nth(1) == Some(name))
        .unwrap_or_else(|| panic!("no CASE {name}"));
    u32::from_str_radix(l.split_whitespace().nth(3).unwrap(), 16).unwrap()
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap_or_else(|_| panic!("{s}"))
}

const PS_NAMES: [&str; 16] = [
    "persp_sample",
    "persp_center",
    "persp_centroid",
    "persp_pull_model",
    "linear_sample",
    "linear_center",
    "linear_centroid",
    "line_stipple_tex",
    "pos_x_float",
    "pos_y_float",
    "pos_z_float",
    "pos_w_float",
    "front_face",
    "ancillary",
    "sample_coverage",
    "pos_fixed_pt",
];

fn ps_input(name: &str) -> PsInput {
    PsInput::ALL[PS_NAMES.iter().position(|n| *n == name).unwrap()]
}

#[test]
fn compute_words_built_by_mesa() {
    let l = launch::compute(
        mesa("cs_rsrc1"),
        mesa("cs_rsrc2"),
        [mesa("cs_num_thread_x"), 1, 1],
    )
    .unwrap();
    assert_eq!(l.user_sgprs, 12);
    assert_eq!(
        l.sgprs,
        vec![
            (12, SgprInput::WorkgroupId(Axis::X)),
            (13, SgprInput::WorkgroupId(Axis::Z)),
            (14, SgprInput::TgSize),
            (15, SgprInput::ScratchWaveOffset),
        ]
    );
    assert_eq!(
        l.vgprs,
        vec![
            (0, VgprInput::ThreadId(Axis::X)),
            (1, VgprInput::ThreadId(Axis::Y))
        ]
    );
    let g = l.group.unwrap();
    assert_eq!(g.threads, [8, 1, 1]);
    assert_eq!(g.lds_bytes, 2048);
    assert_eq!((l.rsrc1.vgprs, l.rsrc1.sgprs), (32, 24));
    assert!(l.rsrc1.dx10_clamp && l.rsrc1.ieee_mode);
    assert_eq!(l.rsrc1.float_mode, 0xc0);
    assert!(l.sgprs_outside_allocation().is_empty());
}

#[test]
fn vertex_words_built_by_mesa() {
    let l = launch::vertex(
        mesa("vs_rsrc1_prim_id"),
        mesa("vs_rsrc2_so"),
        Some(mesa("primitiveid_en")),
    )
    .unwrap();
    assert_eq!(l.user_sgprs, 6);
    assert_eq!(
        l.sgprs,
        vec![
            (6, SgprInput::StreamoutConfig),
            (7, SgprInput::StreamoutWriteIndex),
            (8, SgprInput::StreamoutOffset(0)),
            (9, SgprInput::StreamoutOffset(2)),
            (10, SgprInput::ScratchWaveOffset),
        ]
    );
    assert_eq!(
        l.vgprs,
        vec![
            (0, VgprInput::VertexId),
            (1, VgprInput::InstanceIdStepRate0),
            (2, VgprInput::PrimitiveId),
        ]
    );
    // SGPRS = 0 allocates 8: the offsets and the scratch word lie past it.
    assert_eq!(
        l.sgprs_outside_allocation(),
        vec![
            (8, SgprInput::StreamoutOffset(0)),
            (9, SgprInput::StreamoutOffset(2)),
            (10, SgprInput::ScratchWaveOffset),
        ]
    );
    // Without PRIMITIVEID_EN, v2 is InstanceID / StepRate1.
    let l = launch::vertex(mesa("vs_rsrc1_prim_id"), mesa("vs_rsrc2_so"), Some(0)).unwrap();
    assert_eq!(l.vgpr(VgprInput::InstanceIdStepRate1), Some(2));
    assert_eq!(l.vgpr(VgprInput::PrimitiveId), None);
    // VGPR_COMP_CNT 3 adds the instance id in v3; 0 leaves only the vertex id.
    let l = launch::vertex(3 << 24, 0, Some(1)).unwrap();
    assert_eq!(l.vgpr(VgprInput::InstanceId), Some(3));
    // VGT_PRIMITIVEID_EN never written: v2 is listed as ambiguous, the rest decodes.
    let l = launch::vertex(3 << 24, 0, None).unwrap();
    assert_eq!(l.vgpr(VgprInput::PrimitiveIdOrInstanceStep1), Some(2));
    assert_eq!(l.vgpr(VgprInput::InstanceId), Some(3));
    assert_eq!(
        l.ambiguous,
        vec![launch::Ambiguous {
            vgpr: 2,
            input: VgprInput::PrimitiveIdOrInstanceStep1,
            missing: opgpu_drawstate::regs::reg::VGT_PRIMITIVEID_EN
        }]
    );
    // With VGPR_COMP_CNT < 2, v2 is not loaded and nothing is ambiguous.
    assert!(launch::vertex(1 << 24, 0, None)
        .unwrap()
        .ambiguous
        .is_empty());
    let l = launch::vertex(0, 0, None).unwrap();
    assert_eq!(l.vgprs, vec![(0, VgprInput::VertexId)]);
}

#[test]
fn pixel_words_built_by_mesa() {
    let addr = mesa("ps_input_addr");
    let l = launch::pixel(0, mesa("ps_rsrc2"), addr, addr).unwrap();
    assert_eq!(l.user_sgprs, 12);
    assert_eq!(l.sgprs, vec![(12, SgprInput::PrimMask)]);
    let ps = |input, component| VgprInput::Ps { input, component };
    assert_eq!(
        l.vgprs,
        vec![
            (0, ps(PsInput::LinearCenter, 0)),
            (1, ps(PsInput::LinearCenter, 1)),
            (2, ps(PsInput::PosYFloat, 0)),
            (3, ps(PsInput::Ancillary, 0)),
        ]
    );
    // A group ADDR allocates and ENA leaves clear keeps its VGPRs, unwritten.
    let ena = 1 << 13;
    let l = launch::pixel(0, 0, ena, addr).unwrap();
    assert_eq!(
        l.vgprs[0],
        (
            0,
            VgprInput::PsUnwritten {
                input: PsInput::LinearCenter,
                component: 0
            }
        )
    );
    assert_eq!(l.vgpr(ps(PsInput::Ancillary, 0)), Some(3));
}

#[test]
fn named_errors() {
    let user = |n: u32| n << 1;
    assert_eq!(
        launch::compute(0, user(17), [1, 1, 1]),
        Err(LaunchError::UserSgprs { count: 17 })
    );
    assert!(launch::compute(0, user(u32::from(MAX_USER_SGPRS)), [1, 1, 1]).is_ok());
    assert_eq!(
        launch::compute(0, 3 << 11, [1, 1, 1]),
        Err(LaunchError::TidigCompCnt)
    );
    assert_eq!(
        launch::compute(0, 0, [8, 0, 1]),
        Err(LaunchError::NoThreads { axis: Axis::Y })
    );
    assert_eq!(
        launch::compute(0, 0, [8 | (3 << 16), 1, 1]),
        Err(LaunchError::PartialThreads {
            axis: Axis::X,
            partial: 3
        })
    );
    assert_eq!(
        launch::compute(0, 129 << 15, [1, 1, 1]),
        Err(LaunchError::Lds { bytes: 129 * 512 })
    );
    assert!(launch::compute(0, 128 << 15, [1, 1, 1]).is_ok());
    assert_eq!(
        launch::vertex(0, 1 << 9, None),
        Err(LaunchError::StreamoutBase { buffer: 1 })
    );
    assert_eq!(
        launch::pixel(0, 0, 0b11, 0b01),
        Err(LaunchError::PsInputEna {
            ena: 0b11,
            addr: 0b01
        })
    );
    assert_eq!(
        launch::vertex(0, 1 << 7, None),
        Err(LaunchError::OffchipLds)
    );
    assert_eq!(
        launch::pixel(0, 0, 1 << 16, 1 << 16),
        Err(LaunchError::PsInputReserved {
            ena: 1 << 16,
            addr: 1 << 16
        })
    );
    assert_eq!(
        launch::pixel(0, 0, 1, 1 | 1 << 31),
        Err(LaunchError::PsInputReserved {
            ena: 1,
            addr: 1 | 1 << 31
        })
    );
    assert_eq!(
        launch::vertex(0, user(31), None),
        Err(LaunchError::UserSgprs { count: 31 })
    );
}

/// One corpus line: kind, name and `key=value` fields.
struct Line<'a> {
    kind: &'a str,
    name: &'a str,
    kv: Vec<(&'a str, &'a str)>,
}

impl<'a> Line<'a> {
    fn parse(line: &'a str) -> Self {
        let mut it = line.split_whitespace();
        let kind = it.next().unwrap();
        let name = it.next().unwrap();
        let kv = it.map(|t| t.split_once('=').unwrap()).collect();
        Line { kind, name, kv }
    }
    fn str(&self, k: &str) -> &'a str {
        self.kv
            .iter()
            .find(|(a, _)| *a == k)
            .unwrap_or_else(|| panic!("{}: no {k}", self.name))
            .1
    }
    fn hex(&self, k: &str) -> u32 {
        hex(self.str(k))
    }
    fn num(&self, k: &str) -> u32 {
        self.str(k).parse().unwrap()
    }
    fn reg(&self, k: &str) -> u8 {
        self.str(k)[1..].parse().unwrap()
    }
    /// The `<value>=<reg>` fields.
    fn values(&self) -> impl Iterator<Item = (&'a str, u8)> + '_ {
        const META: [&str; 16] = [
            "rsrc1",
            "rsrc2",
            "ena",
            "addr",
            "threads",
            "user",
            "en_wg",
            "en_info",
            "en_offset",
            "en_tid",
            "sgpr_blocks",
            "vgpr_blocks",
            "num_sgprs",
            "num_vgprs",
            "args",
            "scratch",
        ];
        self.kv
            .iter()
            .filter(|(k, _)| !META.contains(k))
            .map(|(k, r)| (*k, r[1..].parse().unwrap()))
    }
    /// The allocation LLVM states (`SGPRBlocks`, `VGPRBlocks`) against the decoded one, and
    /// LLVM's register counts within it.
    fn check_allocation(&self, l: &launch::Launch) {
        assert_eq!(
            l.rsrc1.sgprs,
            (self.num("sgpr_blocks") + 1) * 8,
            "{}",
            self.name
        );
        assert_eq!(
            l.rsrc1.vgprs,
            (self.num("vgpr_blocks") + 1) * 4,
            "{}",
            self.name
        );
        assert!(self.num("num_sgprs") <= l.rsrc1.sgprs, "{}", self.name);
        assert!(self.num("num_vgprs") <= l.rsrc1.vgprs, "{}", self.name);
    }
}

fn axis(c: char) -> Axis {
    match c {
        'x' => Axis::X,
        'y' => Axis::Y,
        _ => Axis::Z,
    }
}

/// Compute: the whole decoded launch equals the one built from what LLVM says it enabled
/// (the `.amdhsa_*` directives, in the order of LLVM's "Initial Kernel Execution State":
/// workgroup ids, workgroup info, private segment wave offset; work-item ids from v0), the
/// group is the kernel's `reqd_work_group_size`, the allocation is LLVM's, and every tagged
/// value is in the register LLVM reads it from.
fn check_compute(c: &Line) -> usize {
    let t: Vec<u32> = c
        .str("threads")
        .split(',')
        .map(|x| x.parse().unwrap())
        .collect();
    let threads = [t[0], t[1], t[2]];
    let l = launch::compute(c.hex("rsrc1"), c.hex("rsrc2"), threads)
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    let user = c.num("user") as u8;
    let mut sgprs: Vec<SgprInput> = c
        .str("en_wg")
        .chars()
        .filter(|a| *a != '-')
        .map(|a| SgprInput::WorkgroupId(axis(a)))
        .collect();
    if c.num("en_info") == 1 {
        sgprs.push(SgprInput::TgSize);
    }
    if c.num("en_offset") == 1 {
        sgprs.push(SgprInput::ScratchWaveOffset);
    }
    let sgprs: Vec<(u8, SgprInput)> = sgprs
        .into_iter()
        .enumerate()
        .map(|(n, i)| (user + n as u8, i))
        .collect();
    let vgprs: Vec<(u8, VgprInput)> = Axis::ALL[..=c.num("en_tid") as usize]
        .iter()
        .enumerate()
        .map(|(n, a)| (n as u8, VgprInput::ThreadId(*a)))
        .collect();
    assert_eq!(l.user_sgprs, user, "{}", c.name);
    assert_eq!(l.sgprs, sgprs, "{}", c.name);
    assert_eq!(l.vgprs, vgprs, "{}", c.name);
    assert_eq!(l.group.unwrap().threads, threads, "{}", c.name);
    c.check_allocation(&l);
    let outside: Vec<_> = sgprs
        .iter()
        .filter(|(r, _)| u32::from(*r) >= l.rsrc1.sgprs)
        .copied()
        .collect();
    assert_eq!(l.sgprs_outside_allocation(), outside, "{}", c.name);
    for (k, n) in c.values() {
        let got = match k {
            k if k.starts_with("wg_") => {
                l.sgpr(SgprInput::WorkgroupId(axis(k.as_bytes()[3] as char)))
            }
            k => l.vgpr(VgprInput::ThreadId(axis(k.as_bytes()[4] as char))),
        };
        assert_eq!(got, Some(n), "{}: {k}", c.name);
    }
    if c.kv.iter().any(|(k, _)| *k == "scratch") {
        assert_eq!(
            l.sgpr(SgprInput::ScratchWaveOffset),
            Some(c.reg("scratch")),
            "{}",
            c.name
        );
    }
    outside.len()
}

/// Pixel: every tagged input component is in the VGPR LLVM reads it from; the allocation is
/// LLVM's. The full VGPR list is the `SPI_PS_INPUT_ADDR` groups in bit order with Mesa's
/// group sizes, which is the decoder's own rule: only the tagged positions are independent.
fn check_pixel(c: &Line) {
    let l = launch::pixel(c.hex("rsrc1"), 0, c.hex("ena"), c.hex("addr"))
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    assert_eq!(l.sgprs, vec![(0, SgprInput::PrimMask)], "{}", c.name);
    let sizes: u32 = PsInput::ALL
        .iter()
        .filter(|i| i.field().is_set(c.hex("addr")))
        .map(|i| u32::from(i.vgprs()))
        .sum();
    assert_eq!(l.loaded_vgprs(), sizes, "{}", c.name);
    assert!(l.vgprs_outside_allocation().is_empty(), "{}", c.name);
    c.check_allocation(&l);
    for (k, n) in c.values() {
        let (group, comp) = k.split_once('.').unwrap();
        let input = VgprInput::Ps {
            input: ps_input(group),
            component: comp.parse().unwrap(),
        };
        assert_eq!(l.vgpr(input), Some(n), "{}: {k}", c.name);
    }
}

/// Pixel scratch: LLVM puts the scratch wave offset right after the shader's SGPR
/// arguments. Under Mesa's convention that the last SGPR argument is the primitive mask
/// (radeonsi `SI_PARAM_PRIM_MASK`), that is `USER_SGPR = args - 1`, the primitive mask in
/// `s{args-1}` and the offset in `s{args}`. LLVM does not know which argument is the mask,
/// so the mask's position is ASSUMED from Mesa; the offset following it is MEASURED.
fn check_pixel_scratch(c: &Line) {
    let args = c.num("args") as u8;
    let rsrc2 = c.hex("rsrc2") | (u32::from(args) - 1) << 1;
    let l = launch::pixel(c.hex("rsrc1"), rsrc2, c.hex("ena"), c.hex("addr"))
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    assert_eq!(
        l.sgprs,
        vec![
            (args - 1, SgprInput::PrimMask),
            (args, SgprInput::ScratchWaveOffset)
        ],
        "{}",
        c.name
    );
    assert_eq!(c.reg("scratch"), args, "{}", c.name);
    c.check_allocation(&l);
}

#[test]
fn llvm_programs() {
    let (mut cs, mut ps, mut pss, mut outside) = (0, 0, 0, 0);
    for line in LLVM.lines().filter(|l| !l.starts_with('#')) {
        let c = Line::parse(line);
        match c.kind {
            "CS" => {
                outside += check_compute(&c);
                cs += 1;
            }
            "PS" => {
                check_pixel(&c);
                ps += 1;
            }
            "PSS" => {
                check_pixel_scratch(&c);
                pss += 1;
            }
            k => panic!("{k}"),
        }
    }
    assert_eq!((cs, ps, pss), (224, 72, 16));
    // Enabled system SGPRs LLVM leaves outside its own SGPR allocation (MEASURED).
    assert_eq!(outside, OUTSIDE);
}

const OUTSIDE: usize = 8;

/// Legacy geometry stages (S35 batch 13/14). Layouts from radeonsi/radv `si_shader_args.c`
/// and `radv_shader_args.c` (ASSUMED: no LLVM oracle states the SPI order of these stages).
#[test]
fn export_and_geometry_launch_layouts() {
    // ES: USER_SGPR 4, VGPR_COMP_CNT 3, VGT_PRIMITIVEID_EN written and clear.
    let es = launch::export(3 << 24, 4 << 1, Some(0)).unwrap();
    assert_eq!(es.user_sgprs, 4);
    assert_eq!(es.sgprs, vec![(4, SgprInput::EsGsOffset)]);
    assert_eq!(
        es.vgprs,
        vec![
            (0, VgprInput::VertexId),
            (1, VgprInput::InstanceIdStepRate0),
            (2, VgprInput::InstanceIdStepRate1),
            (3, VgprInput::InstanceId),
        ]
    );
    // Scratch follows the ring offset; v2 is ambiguous without VGT_PRIMITIVEID_EN.
    let es = launch::export(2 << 24, 2 << 1 | 1, None).unwrap();
    assert_eq!(
        es.sgprs,
        vec![
            (2, SgprInput::EsGsOffset),
            (3, SgprInput::ScratchWaveOffset)
        ]
    );
    assert_eq!(es.ambiguous.len(), 1);
    // Tessellation/on-chip ES forms are named refusals.
    assert_eq!(launch::export(0, 1 << 7, None), Err(LaunchError::EsLds));
    assert_eq!(launch::export(0, 1 << 20, None), Err(LaunchError::EsLds));
    // GS: eight VGPRs regardless of RSRC1; ring offset, then wave id.
    let gs = launch::geometry(0, 6 << 1).unwrap();
    assert_eq!(
        gs.sgprs,
        vec![(6, SgprInput::GsVsOffset), (7, SgprInput::GsWaveId)]
    );
    assert_eq!(gs.vgpr(VgprInput::GsVertexOffset(0)), Some(0));
    assert_eq!(gs.vgpr(VgprInput::GsVertexOffset(1)), Some(1));
    assert_eq!(gs.vgpr(VgprInput::GsPrimitiveId), Some(2));
    assert_eq!(gs.vgpr(VgprInput::GsVertexOffset(5)), Some(6));
    assert_eq!(gs.vgpr(VgprInput::GsInstanceId), Some(7));
    assert_eq!(gs.loaded_vgprs(), 8);
    assert_eq!(
        launch::geometry(0, 17 << 1),
        Err(LaunchError::UserSgprs { count: 17 })
    );
}

#[test]
fn pixel_position_groups_pack_in_addr_bit_order() {
    // PERSP_CENTER, POS_X..POS_W, FRONT_FACE, ANCILLARY, POS_FIXED_PT; POS_Z is
    // allocated but not written. Mesa ac_shader_util.c counts VGPRs in this order.
    let addr = (1 << 1) | (0xf << 8) | (1 << 12) | (1 << 13) | (1 << 15);
    let ena = addr & !(1 << 10);
    let l = launch::pixel(0, 0, ena, addr).unwrap();
    let ps = |input, component| VgprInput::Ps { input, component };
    assert_eq!(
        l.vgprs,
        vec![
            (0, ps(PsInput::PerspCenter, 0)),
            (1, ps(PsInput::PerspCenter, 1)),
            (2, ps(PsInput::PosXFloat, 0)),
            (3, ps(PsInput::PosYFloat, 0)),
            (
                4,
                VgprInput::PsUnwritten {
                    input: PsInput::PosZFloat,
                    component: 0
                }
            ),
            (5, ps(PsInput::PosWFloat, 0)),
            (6, ps(PsInput::FrontFace, 0)),
            (7, ps(PsInput::Ancillary, 0)),
            (8, ps(PsInput::PosFixedPt, 0)),
        ]
    );
}
