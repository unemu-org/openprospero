// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Conservative definite-initialization gate for compute. Unlike the interpreter's
//! test Wave, guest launches do not promise zero-filled temporary registers.
//! Scalar instructions execute for the whole wave; vector writes initialize the
//! active lanes only (AMD CI ISA chapters 3, 5 and 6). No gcn-spirv changes needed.
use crate::Fault;
use opgpu_drawstate::launch::{Launch, SgprInput};
use opgpu_gcn::{
    cfg::Program,
    decode::{Body, Format, Instruction},
    operand::Operand,
};
use std::collections::{BTreeMap, VecDeque};

const VCC: usize = 360;
const SCC: usize = 362;
const M0: usize = 363;
const EXEC: usize = 364;

/// Address words of one MIMG instruction that are not definitely initialized
/// (or not allocated) at that instruction. Bit `k` of `undefined` is the
/// address VGPR `vaddr + k` of the instruction's DA span (x, y, slice when DA,
/// mip id for `_mip`; disasm::mimg_addr_dwords). Word 0 is always read and is
/// required by admission, so it never appears here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageCoords {
    pub vaddr: u16,
    pub undefined: u8,
}

impl ImageCoords {
    /// The first undefined address VGPR among the words in `read` (bit k =
    /// word k), the ones the executed T# actually consumes.
    pub fn first_undefined(self, read: u8) -> Option<u16> {
        let bad = self.undefined & read;
        (bad != 0).then(|| self.vaddr + bad.trailing_zeros() as u16)
    }
}

/// MIMG offsets with undefined address words beyond word 0. Which words the
/// hardware reads depends on the executed T# TYPE (a 1D view reads no y, a
/// non-array view ignores the DA slice word: ISA 8.2.5), so the image unit
/// rejects a request only when one of the words its view reads is listed.
pub(crate) type MissingImageCoords = BTreeMap<usize, ImageCoords>;

#[derive(Default)]
pub(crate) struct Access {
    reads: Vec<usize>,
    writes: Vec<usize>,
    /// READFIRSTLANE reads lane zero even if EXEC is empty (CI ISA, p. 12-102).
    /// Active-lane definitions alone cannot prove its VGPR source valid.
    reads_whole_wave: bool,
    changes_exec: bool,
    /// Every EXEC change of this instruction leaves a subset of the incoming
    /// EXEC active (`exec & x`): lanes it keeps were active before.
    narrows_exec: bool,
}
impl Access {
    pub fn operand(&mut self, o: Operand, width: u8, read: bool) {
        let (first, count) = match o {
            Operand::Sgpr(r) => (usize::from(r), usize::from(width)),
            Operand::Vgpr(r) => (104 + usize::from(r), usize::from(width)),
            Operand::VccLo | Operand::Vccz => (
                VCC,
                if width == 2 || o == Operand::Vccz {
                    2
                } else {
                    1
                },
            ),
            Operand::VccHi => (VCC + 1, 1),
            Operand::Scc => (SCC, 1),
            Operand::M0 => (M0, 1),
            Operand::ExecLo | Operand::Execz => (
                EXEC,
                if width == 2 || o == Operand::Execz {
                    2
                } else {
                    1
                },
            ),
            Operand::ExecHi => (EXEC + 1, 1),
            _ => return,
        };
        let target = if read {
            &mut self.reads
        } else {
            &mut self.writes
        };
        target.extend(first..first + count);
        if !read && first >= EXEC {
            self.changes_exec = true;
        }
    }
    pub fn implicit(&mut self, i: &Instruction) {
        let n = i.name();
        self.reads_whole_wave = n == "v_readfirstlane_b32";
        // SCC writes follow AMD table 5.2. Unimplemented opcodes still fail in
        // the interpreter, so they cannot make any initialized result visible.
        let sets_scc = match i.format {
            Format::Sopc => true,
            Format::Sop2 => {
                !n.starts_with("s_cselect") && !n.starts_with("s_bfm") && n != "s_mul_i32"
            }
            Format::Sop1 => {
                n.starts_with("s_not_")
                    || n.starts_with("s_wqm_")
                    || n.starts_with("s_bcnt")
                    || n.starts_with("s_quadmask")
                    || n == "s_abs_i32"
                    || n.contains("saveexec")
            }
            Format::Sopk => n.starts_with("s_cmpk") || n == "s_addk_i32",
            _ => false,
        };
        if sets_scc {
            self.writes.push(SCC);
        }
        if n.starts_with("s_cselect")
            || n.starts_with("s_cmov")
            || matches!(
                n,
                "s_addc_u32" | "s_subb_u32" | "s_cbranch_scc0" | "s_cbranch_scc1"
            )
        {
            self.reads.push(SCC);
        }
        if n.starts_with("s_cmov") || n.starts_with("s_bitset") {
            let (Body::Sop1 { sdst, .. } | Body::Sopk { sdst, .. }) = i.body else {
                unreachable!()
            };
            self.operand(sdst, opgpu_gcn::disasm::widths::alu(n)[0], true);
        }
        if n.contains("saveexec") {
            self.changes_exec = true;
        }
        if matches!(
            n,
            "s_cbranch_vccz" | "s_cbranch_vccnz" | "v_div_fmas_f32" | "v_div_fmas_f64"
        ) {
            self.operand(Operand::VccLo, 2, true);
        }
        if i.format == Format::Vopc {
            self.operand(Operand::VccLo, 2, false);
        }
        if i.format == Format::Vop2 {
            if matches!(
                n,
                "v_cndmask_b32" | "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32"
            ) {
                self.operand(Operand::VccLo, 2, true);
            }
            if matches!(
                n,
                "v_add_i32"
                    | "v_sub_i32"
                    | "v_subrev_i32"
                    | "v_addc_u32"
                    | "v_subb_u32"
                    | "v_subbrev_u32"
            ) {
                self.operand(Operand::VccLo, 2, false);
            }
        }
        if matches!(n, "v_mac_f32" | "v_mac_legacy_f32") {
            let (Body::Vop2 { vdst, .. } | Body::Vop3 { vdst, .. }) = i.body else {
                unreachable!()
            };
            self.operand(vdst, 1, true);
        }
        if n.starts_with("v_cmpx") || n.starts_with("v_cmpsx") {
            self.changes_exec = true;
        }
        // Narrowing forms only (CI ISA S_AND_SAVEEXEC_B64: EXEC = S0 & EXEC;
        // V_CMPX: EXEC = EXEC & test, the interpreter's VCC rule; S_AND_B64 and
        // S_ANDN2_B64 with EXEC as the kept operand). Every other EXEC write,
        // including the else/restore forms, may enable lanes that were off.
        self.narrows_exec = n == "s_and_saveexec_b64"
            || n.starts_with("v_cmpx")
            || n.starts_with("v_cmpsx")
            || match i.body {
                Body::Sop2 {
                    sdst: Operand::ExecLo,
                    ssrc0,
                    ssrc1,
                } if n == "s_and_b64" => ssrc0 == Operand::ExecLo || ssrc1 == Operand::ExecLo,
                Body::Sop2 {
                    sdst: Operand::ExecLo,
                    ssrc0: Operand::ExecLo,
                    ..
                } => n == "s_andn2_b64",
                _ => false,
            };
    }
    /// One access for a straight-line sequence (a fetch subroutine summarized at its call
    /// site, `crate::gs`): what it reads before writing, and everything it writes. A step
    /// that changes EXEC or reads inactive lanes has no such summary under the
    /// conservative gate: preceding vector writes may only define active lanes.
    pub fn sequence<'a>(steps: impl IntoIterator<Item = &'a Access>) -> Option<Access> {
        let mut out = Access::default();
        for step in steps {
            if step.changes_exec || step.reads_whole_wave {
                return None;
            }
            for &r in &step.reads {
                if !out.writes.contains(&r) {
                    out.reads.push(r);
                }
            }
            out.writes.extend_from_slice(&step.writes);
        }
        Some(out)
    }
    /// Merge `other` after this access (a call followed by its callee's summary).
    pub fn then(&mut self, other: Access) {
        for r in other.reads {
            if !self.writes.contains(&r) {
                self.reads.push(r);
            }
        }
        self.writes.extend(other.writes);
        self.reads_whole_wave |= other.reads_whole_wave;
        if other.changes_exec {
            self.narrows_exec = (!self.changes_exec || self.narrows_exec) && other.narrows_exec;
        }
        self.changes_exec |= other.changes_exec;
    }
}

/// `bits`: defined in every lane EXEC currently enables (what ordinary reads need).
/// `all`: defined in every lane of the wave. Scalars are always in both;
/// `all` is a subset of `bits`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Known {
    bits: [u64; 6],
    all: [u64; 6],
    full_exec: bool,
}
impl Known {
    fn set(&mut self, r: usize) {
        self.bits[r / 64] |= 1 << (r % 64);
    }
    fn set_all(&mut self, r: usize) {
        self.set(r);
        self.all[r / 64] |= 1 << (r % 64);
    }
    fn has(self, r: usize) -> bool {
        self.bits[r / 64] >> (r % 64) & 1 != 0
    }
    fn has_all(self, r: usize) -> bool {
        self.all[r / 64] >> (r % 64) & 1 != 0
    }
    fn join(&mut self, other: Self) {
        // A join is reached with the EXEC of the path taken (branches are
        // scalar), and each path's `bits` describe that path's EXEC.
        for (a, b) in self.bits.iter_mut().zip(other.bits) {
            *a &= b;
        }
        for (a, b) in self.all.iter_mut().zip(other.all) {
            *a &= b;
        }
        self.full_exec &= other.full_exec;
    }
    fn apply(&mut self, access: &Access) {
        for &r in &access.writes {
            // A vector write under a changed EXEC defines the active lanes
            // only; already initialized VGPRs remain initialized under it.
            if !(104..360).contains(&r) || self.full_exec {
                self.set_all(r);
            } else {
                self.set(r);
            }
        }
        if access.changes_exec {
            self.full_exec = false;
            // A narrowed EXEC keeps a subset of the lanes `bits` covered. Any
            // other EXEC write (else, restore, move) may enable lanes that were
            // off, so only whole-wave definitions survive it.
            if !access.narrows_exec {
                self.bits = self.all;
            }
        }
    }
}

pub(crate) fn validate(
    p: &Program,
    launch: &Launch,
    accesses: &BTreeMap<usize, Access>,
    at: u64,
) -> Result<MissingImageCoords, Fault> {
    let mut initial = Known {
        bits: [0; 6],
        all: [0; 6],
        full_exec: true,
    };
    for r in 0..usize::from(launch.user_sgprs) {
        initial.set_all(r);
    }
    for &(r, input) in &launch.sgprs {
        // The ES/GS ring offsets and wave id are written by the CPU launch (`crate::gs`).
        if matches!(
            input,
            SgprInput::WorkgroupId(_)
                | SgprInput::EsGsOffset
                | SgprInput::GsVsOffset
                | SgprInput::GsWaveId
        ) {
            initial.set_all(usize::from(r));
        }
    }
    for &(r, _) in &launch.vgprs {
        initial.set_all(104 + usize::from(r));
    }
    initial.set_all(EXEC);
    initial.set_all(EXEC + 1);
    // ES/GS launches have no workgroup; their caller masks messages to launched lanes.
    if launch.group.is_some_and(|g| !g.size().is_multiple_of(64))
        && accesses.values().any(|a| a.changes_exec)
    {
        return Err(Fault::packet(
            at,
            "compute EXEC writes in a partial wave need a lane-validity proof",
        ));
    }
    let mut predecessors = vec![Vec::new(); p.blocks.len()];
    for (b, block) in p.blocks.iter().enumerate() {
        for s in block.term.successors() {
            predecessors[s].push(b);
        }
    }
    // Must-analysis starts at top and descends. Entry always joins the actual
    // launch, even when a backedge targets block zero: loops cannot manufacture
    // initialization from their own writes on the first iteration.
    let top = Known {
        bits: [u64::MAX; 6],
        all: [u64::MAX; 6],
        full_exec: true,
    };
    let mut outputs = vec![top; p.blocks.len()];
    let input = |b: usize, outputs: &[Known]| {
        let mut known = if b == 0 { initial } else { top };
        for &pred in &predecessors[b] {
            known.join(outputs[pred]);
        }
        known
    };
    let mut queue: VecDeque<_> = (0..p.blocks.len()).collect();
    let mut queued = vec![true; p.blocks.len()];
    let mut budget = 1_000_000usize;
    while let Some(b) = queue.pop_front() {
        queued[b] = false;
        let mut known = input(b, &outputs);
        for (o, _) in p.instructions(b) {
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| Fault::packet(at, "compute input-analysis budget exhausted"))?;
            known.apply(&accesses[o]);
        }
        if known != outputs[b] {
            outputs[b] = known;
            for s in p.blocks[b].term.successors() {
                if !queued[s] {
                    queue.push_back(s);
                    queued[s] = true;
                }
            }
        }
    }
    let mut missing_image_coords = BTreeMap::new();
    for b in 0..p.blocks.len() {
        let mut known = input(b, &outputs);
        for (o, i) in p.instructions(b) {
            let access = &accesses[o];
            for &r in &access.reads {
                if !known.has(r)
                    || (access.reads_whole_wave && (104..360).contains(&r) && !known.has_all(r))
                {
                    let name = match r {
                        0..104 => format!("s{r}"),
                        104..360 => format!("v{}", r - 104),
                        360..362 => "VCC".into(),
                        SCC => "SCC".into(),
                        M0 => "M0".into(),
                        _ => "EXEC".into(),
                    };
                    return Err(Fault::packet(
                        at,
                        format!(
                            "compute {} at dword {o}: undefined initial register {name}",
                            i.name()
                        ),
                    ));
                }
            }
            if let Body::Mimg { vaddr, da, .. } = i.body {
                // Admission checks word 0 (x) unconditionally. Every other
                // word of the DA span is read or ignored depending on the
                // run-time descriptor, which can be loaded or changed by the
                // shader. Capture the same CFG must-proof here, before this
                // load's result writes.
                let span = opgpu_gcn::disasm::mimg_addr_dwords(i.name(), da);
                let mut undefined = 0u8;
                for k in 1..span {
                    let r = u16::from(vaddr) + u16::from(k);
                    if u32::from(r) >= launch.rsrc1.vgprs || !known.has(104 + usize::from(r)) {
                        undefined |= 1 << k;
                    }
                }
                if undefined != 0 {
                    missing_image_coords.insert(
                        *o,
                        ImageCoords {
                            vaddr: u16::from(vaddr),
                            undefined,
                        },
                    );
                }
            }
            known.apply(access);
        }
    }
    Ok(missing_image_coords)
}
