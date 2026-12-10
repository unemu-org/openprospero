// SPDX-License-Identifier: BSD-2-Clause
//! Byte-checked program analysis shared by dependency probing and execution.
use super::{cache::Code, read_program_prefix_words, validate_program, DrawError};
use crate::{Backing, Fault, Mappings};
use opgpu_gcn::{
    cfg::{Kind, Program, Terminator},
    decode::{Body, ExportTarget, Format},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    hash::{Hash, Hasher},
    sync::{Arc, OnceLock},
};

// Bound both caches independently. Eviction loses only host preparation work;
// active draws and translations retain their immutable inputs through Arc.
const CAPACITY: usize = 256;

pub(super) struct Analyzed {
    pub program: Program,
    pub analysis: Arc<crate::shader_analysis::Plan>,
    pub code: Arc<Code>,
    pub calls: Vec<u8>,
    pub images: bool,
    /// Lazily scanned only when a caller needs image descriptor discovery.
    /// Byte changes replace this Analyzed, including this cached result.
    call_clobbers: OnceLock<Option<u128>>,
    pub lds: bool,
    pub conditional: bool,
    /// For a program with branches: every parameter export runs exactly once
    /// on every path (`shader::exports::parameter_exports_once`). True
    /// without branches, where the static count already decides.
    pub parameters_once: bool,
    pub parameter_exports: BTreeMap<u32, usize>,
    /// Static `exp` instructions to `pos0` (index 0) and to `mrt0..7` (1..=8),
    /// Count only data-bearing exports; the decoder visits only reachable code.
    pub output_exports: [usize; 9],
    /// The program side of a pixel depth export (`depth_export_proof`):
    /// Ok, or the refusal a draw with Z export enabled gets.
    pub depth_export: Result<(), &'static str>,
    pub validation: Result<(), &'static str>,
    /// Scalar loads without a static cover whose draw-time no-fault proof the
    /// per-lane SCC rule may consult
    /// (`opgpu_gcn_spirv::scc_scalar_load_sites`).
    pub scc_loads: std::collections::BTreeSet<usize>,
    pub exec_mask_refusal: Option<(crate::textures::MaskRefusal, Vec<u32>)>,
    /// A buffer-only main program admitted by the EXEC proof
    /// (`draw::buffer_exec_proof`): its first discharged reason. Its callees
    /// must meet the image programs' callee contract; a violation keeps this
    /// reason. None when no proof was needed, and for image programs.
    pub buffer_exec_proved: Option<&'static str>,
    /// A subroutine's refusal as the callee of an image program
    /// (`textures::coverage_callee_refusal`), with its words like
    /// `exec_mask_refusal`. Always None for a main program.
    pub callee_coverage_refusal: Option<(crate::textures::MaskRefusal, Vec<u32>)>,
}
/// ADR-019 amendment 2026-12-09 "pixel-shader depth export into 16-bit
/// depth": a single depth export on every path. Exactly one `exp mrtz`
/// (X enabled, not compressed, not DONE), in a block that runs once on every
/// entry-to-`s_endpgm` path (`shader::exports::once_on_every_path`), and no
/// EXEC write, so every lane the guest keeps exports its depth (no partial
/// depth export). A program with calls refuses: a callee could export or
/// write EXEC. Run once per analysed program; a program without `exp mrtz`
/// costs one scan.
pub(super) fn depth_export_proof(program: &Program) -> Result<(), &'static str> {
    let mut sites = program
        .insts
        .iter()
        .enumerate()
        .filter_map(|(k, (_, i))| match i.body {
            Body::Exp {
                target: ExportTarget::MrtZ,
                en,
                compr,
                done,
                ..
            } => Some((k, en, compr, done)),
            _ => None,
        });
    let Some((at, en, compr, done)) = sites.next() else {
        return Err("skipped_depth_export_sequence");
    };
    if sites.next().is_some() {
        return Err("skipped_depth_export_sequence");
    }
    if en & 1 == 0 || compr || done {
        return Err("skipped_depth_export_partial");
    }
    if program
        .blocks
        .iter()
        .any(|b| matches!(b.term, Terminator::Call { .. }))
    {
        return Err("skipped_depth_export_call");
    }
    if program
        .insts
        .iter()
        .any(|(_, i)| opgpu_gcn::cfg::exec::scalar_writes(i).regs & (3 << 126) != 0)
    {
        return Err("skipped_depth_export_exec");
    }
    let block = program
        .blocks
        .iter()
        .position(|b| b.insts.contains(&at))
        .ok_or("skipped_depth_export_sequence")?;
    let graph = opgpu_gcn::cfg::Graph::of(program);
    let exits = crate::shader::exports::exits(program);
    if !crate::shader::exports::once_on_every_path(&graph, &exits, block) {
        return Err("skipped_depth_export_sequence");
    }
    Ok(())
}

impl Analyzed {
    /// Use the cached classification before descriptor discovery, including on
    /// translation hits. `None` disables proof collection and its allocations.
    pub fn scalar_load_proofs(&self) -> Option<std::collections::BTreeSet<usize>> {
        (!self.scc_loads.is_empty()).then(std::collections::BTreeSet::new)
    }

    fn new(program: Program) -> Self {
        let validation = match validate_program(&program) {
            Ok(()) => Ok(()),
            Err(DrawError::Skip(reason)) => Err(reason),
            Err(DrawError::Fault(_)) => unreachable!("program validation is byte-only"),
        };
        let images = program.insts.iter().any(|(_, i)| i.format == Format::Mimg);
        let mut parameter_exports = BTreeMap::new();
        let mut output_exports = [0; 9];
        for (_, instruction) in &program.insts {
            if let Body::Exp {
                target, en, compr, ..
            } = instruction.body
            {
                match target {
                    ExportTarget::Param(n) if en == 15 && !compr => {
                        *parameter_exports.entry(u32::from(n)).or_default() += 1;
                    }
                    _ => {
                        if en != 0 {
                            if let Some(k) = crate::shader::exports::output_slot(target) {
                                output_exports[k] += 1;
                            }
                        }
                    }
                }
            }
        }
        let conditional = program
            .blocks
            .iter()
            .any(|b| matches!(b.term, Terminator::Branch { .. }));
        Self {
            parameters_once: !conditional
                || crate::shader::exports::parameter_exports_once(&program),
            scc_loads: opgpu_gcn_spirv::scc_scalar_load_sites(&program),
            analysis: Arc::new(crate::shader_analysis::Plan::new(&program)),
            conditional,
            parameter_exports,
            output_exports,
            depth_export: depth_export_proof(&program),
            code: Arc::new(Code::new(&program)),
            calls: program
                .blocks
                .iter()
                .filter_map(|b| match b.term {
                    Terminator::Call { target, .. } => Some(target),
                    _ => None,
                })
                .collect(),
            images,
            call_clobbers: OnceLock::new(),
            lds: program.insts.iter().any(|(_, i)| {
                i.format == Format::Ds || matches!(i.body, Body::Buffer { lds: true, .. })
            }),
            exec_mask_refusal: match validation {
                Err(reason) if reason.starts_with("skipped_image_exec_") => {
                    crate::textures::validate_masks_detail(&program)
                        .err()
                        .map(|why| (why, Vec::new()))
                }
                // A buffer-only refusal by an EXEC reason the proof could
                // discharge: the proof failed. Report where, under the
                // counted reason.
                Err(reason) if super::BUFFER_EXEC_PROVABLE.contains(&reason) => {
                    super::buffer_exec_proof(&program)
                        .err()
                        .map(|why| (crate::textures::MaskRefusal { reason, ..why }, Vec::new()))
                }
                _ => None,
            },
            buffer_exec_proved: if validation.is_ok() && !images {
                program
                    .insts
                    .iter()
                    .filter_map(|(_, i)| super::instruction_refusal(i, false))
                    .find(|reason| super::BUFFER_EXEC_PROVABLE.contains(reason))
            } else {
                None
            },
            callee_coverage_refusal: if program.kind == Kind::Subroutine {
                crate::textures::coverage_callee_refusal(&program).map(|why| (why, Vec::new()))
            } else {
                None
            },
            program,
            validation,
        }
    }

    pub(super) fn call_clobbers(&self) -> Option<u128> {
        *self
            .call_clobbers
            .get_or_init(|| crate::textures::call_clobbers([&self.program]))
    }
}
impl std::ops::Deref for Analyzed {
    type Target = Program;
    fn deref(&self) -> &Program {
        &self.program
    }
}

struct Entry {
    bytes: Vec<u8>,
    analyzed: Arc<Analyzed>,
}
// Identity keys own their Arc: allocator address reuse cannot alias a live key.
#[derive(Clone)]
struct Identity(Arc<Analyzed>);
impl PartialEq for Identity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Identity {}
impl Hash for Identity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}
#[derive(Hash, PartialEq, Eq)]
struct PreparationKey {
    main: Identity,
    subs: Vec<(u64, Identity)>,
}
pub(super) struct Prepared {
    pub main: Arc<Analyzed>,
    pub subroutines: BTreeMap<u64, Program>,
    pub subcodes: Vec<Arc<Code>>,
    pub subanalyses: BTreeMap<u64, Arc<crate::shader_analysis::Plan>>,
    pub export_checks: crate::shader::exports::ExportChecks,
    pub image_call_clobbers: Option<u128>,
}
impl Prepared {
    #[cfg(test)]
    pub fn for_test(main: &Program, subs: &BTreeMap<u64, Program>) -> Self {
        Self {
            export_checks: crate::shader::exports::ExportChecks::new(main, subs),
            image_call_clobbers: crate::textures::call_clobbers(subs.values()),
            main: Arc::new(Analyzed::new(main.clone())),
            subroutines: subs.clone(),
            subanalyses: subs
                .iter()
                .map(|(&va, p)| (va, Arc::new(crate::shader_analysis::Plan::new(p))))
                .collect(),
            subcodes: subs.values().map(|p| Arc::new(Code::new(p))).collect(),
        }
    }
}

#[derive(Default)]
pub(super) struct Programs {
    entries: RefCell<HashMap<(u32, u64, Kind), Entry>>,
    prepared: RefCell<HashMap<PreparationKey, Arc<Prepared>>>,
}
impl Programs {
    pub fn read(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        kind: Kind,
        limit: usize,
    ) -> Result<Option<Arc<Analyzed>>, Fault> {
        let key = (ctx, va, kind);
        let mut entries = self.entries.borrow_mut();
        if let Some(entry) = entries.get(&key) {
            // Re-read through current MAP permissions/backing, including for
            // untracked/volatile guests and remaps. Never cross a pending span.
            if entry.bytes.len() / 4 <= limit {
                let mut bytes = vec![0; entry.bytes.len()];
                if maps.read(backing, ctx, va, &mut bytes).is_ok() && bytes == entry.bytes {
                    return Ok(Some(entry.analyzed.clone()));
                }
            }
        }
        // A shorter program or MAP can replace the old extent. Preserve the
        // incremental reader's boundary/fault behavior after any failed check.
        let Some((program, words)) =
            read_program_prefix_words(maps, backing, ctx, va, kind, limit)?
        else {
            return Ok(None);
        };
        let mut analyzed = Analyzed::new(program);
        let insts = &analyzed.program.insts;
        for (why, raw) in [
            &mut analyzed.exec_mask_refusal,
            &mut analyzed.callee_coverage_refusal,
        ]
        .into_iter()
        .flatten()
        {
            let instruction = &insts
                .iter()
                .find(|(offset, _)| *offset == why.instruction)
                .unwrap()
                .1;
            raw.extend_from_slice(
                &words[why.instruction..why.instruction + usize::from(instruction.dwords)],
            );
        }
        let analyzed = Arc::new(analyzed);
        if entries.len() >= CAPACITY {
            entries.clear();
        }
        entries.insert(
            key,
            Entry {
                bytes: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
                analyzed: analyzed.clone(),
            },
        );
        Ok(Some(analyzed))
    }

    pub fn prepare(
        &self,
        main: Arc<Analyzed>,
        subs: BTreeMap<u64, Arc<Analyzed>>,
    ) -> Arc<Prepared> {
        let key = PreparationKey {
            main: Identity(main.clone()),
            subs: subs
                .iter()
                .map(|(&va, p)| (va, Identity(p.clone())))
                .collect(),
        };
        let mut prepared = self.prepared.borrow_mut();
        if let Some(p) = prepared.get(&key) {
            return p.clone();
        }
        let subroutines: BTreeMap<_, _> = subs
            .iter()
            .map(|(&va, p)| (va, p.program.clone()))
            .collect();
        let result = Arc::new(Prepared {
            export_checks: crate::shader::exports::ExportChecks::new(&main, &subroutines),
            image_call_clobbers: if main.images {
                subs.values()
                    .try_fold(0, |mask, sub| Some(mask | sub.call_clobbers()?))
            } else {
                Some(0)
            },
            subanalyses: subs
                .iter()
                .map(|(&va, p)| (va, p.analysis.clone()))
                .collect(),
            main,
            subroutines,
            subcodes: subs.values().map(|p| p.code.clone()).collect(),
        });
        if prepared.len() >= CAPACITY {
            prepared.clear();
        }
        prepared.insert(key, result.clone());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};

    // Deliberately expose no revisions/generations, like volatile guest RAM.
    struct Memory {
        pages: PageImages,
        reads: RefCell<Vec<(u64, usize)>>,
    }
    impl Backing for Memory {
        fn check(&self, id: u32, at: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, at, n, write)
        }
        fn read(&self, id: u32, at: u64, bytes: &mut [u8]) -> Result<(), String> {
            self.reads.borrow_mut().push((at, bytes.len()));
            self.pages.read(id, at, bytes)
        }
        fn write(&mut self, id: u32, at: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.write(id, at, bytes)
        }
    }
    fn memory(code: &[u32]) -> (Mappings, Memory) {
        let mut maps = Mappings::default();
        maps.create(7).unwrap();
        maps.map(
            7,
            Map {
                va: 0x4000,
                size: 4096,
                attr: GPU_READ | GPU_WRITE,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![0; 4096]).unwrap();
        let mut mem = Memory {
            pages,
            reads: RefCell::new(Vec::new()),
        };
        mem.write(
            1,
            0,
            &code
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        (maps, mem)
    }
    fn read(cache: &Programs, maps: &Mappings, mem: &Memory, va: u64, kind: Kind) -> Arc<Analyzed> {
        cache.read(maps, mem, 7, va, kind, 4096).unwrap().unwrap()
    }

    #[test]
    fn scalar_proof_collection_is_disabled_on_cached_programs_without_unproven_loads() {
        const LOAD: u32 = 0xc014_0502; // s_load_dword s40, s[4:5], 2
        const END: u32 = 0xbf81_0000;
        // Save the live mask, kill lanes, then branch on its SCC. Both paths end.
        let kill = [
            0xbe82_047e,
            0x8a82_6a02,
            0xbf84_0002,
            0xbefe_0a02,
            LOAD,
            END,
        ];
        let covered: Vec<_> = [LOAD].into_iter().chain(kill).collect();
        for (code, needed) in [
            (&[LOAD, END][..], false),
            (&[0xbf06_8000, 0xbf85_0001, LOAD, LOAD, END][..], false),
            (&covered, false),
            (&kill, true),
        ] {
            let (maps, mem) = memory(code);
            let cache = Programs::default();
            let first = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
            let hit = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
            assert!(Arc::ptr_eq(&first, &hit));
            for p in [&first, &hit] {
                let proofs = p.scalar_load_proofs();
                assert_eq!(proofs.is_some(), needed);
                if let Some(proofs) = proofs {
                    assert!(proofs.is_empty());
                    assert_eq!(p.scc_loads, std::collections::BTreeSet::from([4]));
                }
            }
        }
    }

    #[test]
    fn dependency_probe_warms_the_execution_cache() {
        let (maps, mem) = memory(&[0x7e0002f0, 0xbf810000]);
        let engine = super::super::DrawEngine::default();
        let shader = opgpu_drawstate::state::Shader {
            stage: opgpu_drawstate::state::Stage::Ps,
            addr: 0x4000,
            rsrc1: 0,
            rsrc2: 0,
            user_data: vec![],
        };
        assert!(!engine.needs_shader_host_read(&maps, &mem, 7, &shader));
        mem.reads.borrow_mut().clear();
        let execution = engine
            .read_current_program(&maps, &mem, 7, shader.addr, Kind::Shader)
            .unwrap();
        assert_eq!(*mem.reads.borrow(), [(0, 8)]);
        assert!(Arc::ptr_eq(
            &execution,
            &read(&engine.programs, &maps, &mem, shader.addr, Kind::Shader)
        ));
    }

    #[test]
    fn image_free_probe_and_preparation_never_scan_callee_writes() {
        use opgpu_drawstate::state::{Shader, Stage};
        for code in [&[0xbf810000][..], &[0xbe862104, 0xbf810000][..]] {
            let (maps, mut mem) = memory(code);
            mem.write(
                1,
                256,
                &opgpu_pm4::words::to_bytes(&[0xbe880380, 0xbe802006]),
            )
            .unwrap();
            let engine = super::super::DrawEngine::default();
            let shader = Shader {
                stage: Stage::Vs,
                addr: 0x4000,
                rsrc1: 0,
                rsrc2: 6 << 1,
                user_data: vec![0, 0, 0, 0, 0x4100, 0],
            };
            let main = read(&engine.programs, &maps, &mem, shader.addr, Kind::Shader);
            let sub = read(&engine.programs, &maps, &mem, 0x4100, Kind::Subroutine);
            for _ in 0..2 {
                mem.reads.borrow_mut().clear();
                assert!(!engine.needs_shader_host_read(&maps, &mem, 7, &shader));
                let expected = if main.calls.is_empty() {
                    vec![(0, code.len() * 4)]
                } else {
                    vec![(0, code.len() * 4), (256, 8)]
                };
                assert_eq!(*mem.reads.borrow(), expected);
                let prepared = engine
                    .programs
                    .prepare(main.clone(), BTreeMap::from([(0x4100, sub.clone())]));
                assert_eq!(prepared.image_call_clobbers, Some(0));
                assert_eq!(main.call_clobbers.get(), None);
                assert_eq!(sub.call_clobbers.get(), None);
            }
        }
    }

    #[test]
    fn image_probe_and_preparation_share_byte_checked_callee_clobbers() {
        use opgpu_drawstate::state::{Shader, Stage};
        let (maps, mut mem) = memory(&[0xbe862104, 0xf0000f00, 0x0002_0000, 0xbf810000]);
        let engine = super::super::DrawEngine::default();
        let shader = Shader {
            stage: Stage::Vs,
            addr: 0x4000,
            rsrc1: 0,
            rsrc2: 6 << 1,
            user_data: vec![0, 0, 0, 0, 0x4100, 0],
        };
        let main = read(&engine.programs, &maps, &mem, shader.addr, Kind::Shader);
        let mut previous = None;
        for (code, mask) in [
            (vec![0xe00c2000, 0x80000400, 0xbe802006], Some(0)),
            (vec![0xbe880380, 0xbe802006], Some(1 << 8)),
            (vec![0xbe890380, 0xbe802006], Some(1 << 9)),
            (vec![0xf0000f00, 0x0002_0000, 0xbe802006], None),
        ] {
            mem.write(1, 256, &opgpu_pm4::words::to_bytes(&code))
                .unwrap();
            let sub = read(&engine.programs, &maps, &mem, 0x4100, Kind::Subroutine);
            if let Some(old) = previous {
                assert!(!Arc::ptr_eq(&old, &sub));
            }
            assert_eq!(sub.call_clobbers.get(), None);
            for _ in 0..2 {
                assert!(!engine.needs_shader_host_read(&maps, &mem, 7, &shader));
                assert_eq!(sub.call_clobbers.get(), Some(&mask));
                let prepared = engine
                    .programs
                    .prepare(main.clone(), BTreeMap::from([(0x4100, sub.clone())]));
                assert_eq!(prepared.image_call_clobbers, mask);
                assert!(Arc::ptr_eq(
                    &sub,
                    &read(&engine.programs, &maps, &mem, 0x4100, Kind::Subroutine)
                ));
            }
            previous = Some(sub);
        }
    }

    #[test]
    fn changed_guest_shader_byte_cannot_reuse_the_old_translation() {
        use opgpu_drawstate::{
            launch,
            state::{Shader, Stage},
        };
        let (maps, mut mem) = memory(&[
            0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
        ]);
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0x4000,
            rsrc1: 0x002c0000,
            rsrc2: 0,
            user_data: vec![],
        };
        let abi = || {
            crate::shader::GraphicsAbi::new(
                shader.clone(),
                launch::pixel(shader.rsrc1, 0, 0, 0).unwrap(),
                9,
                true,
            )
        };
        let cache = Programs::default();
        let mut translations = super::super::cache::Translations::default();
        let profile = opgpu_vulkan::PreparationProfile::default();
        let prepare = |mem: &Memory| {
            cache.prepare(
                read(&cache, &maps, mem, shader.addr, Kind::Shader),
                BTreeMap::new(),
            )
        };
        let first = translations
            .compile_profiled(&prepare(&mem), &mut abi(), &profile)
            .unwrap();
        let same = translations
            .compile_profiled(&prepare(&mem), &mut abi(), &profile)
            .unwrap();
        assert!(Arc::ptr_eq(&first, &same));
        mem.write(1, 0, &[0xf2]).unwrap();
        let changed = translations
            .compile_profiled(&prepare(&mem), &mut abi(), &profile)
            .unwrap();
        assert_ne!(first, changed);
        assert_eq!(translations.stats.compiled, 2);
        assert_eq!(translations.stats.hits, 1);
    }

    #[test]
    fn exec_mask_diagnostic_keeps_snapshot_and_reports_once_per_code_va() {
        // Authored image instruction, WQM of EXEC, ANDN2, branch, restore, export.
        let code = [
            0xf0800f00, 0, 0xbe900a7e, 0x8afe7e10, 0xbf880003, 0xbefe0410, 0xf800180f, 0x07060504,
            0xbf810000,
        ];
        let (maps, mut mem) = memory(&code);
        let cache = Programs::default();
        let first = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(first.validation, Err("skipped_image_exec_coverage"));
        let (why, words) = first.exec_mask_refusal.as_ref().unwrap();
        assert_eq!(why.instruction, 3);
        assert_eq!(
            why.rule,
            "instruction is not an admitted use of EXEC-derived state"
        );
        assert_eq!(words, &code[3..4]);
        let mut engine = super::super::DrawEngine::default();
        engine.report_exec_mask(7, opgpu_drawstate::state::Stage::Ps, 0x4000, &first);
        let count = engine.reported.len();
        assert_eq!(count, 1);
        engine.report_exec_mask(8, opgpu_drawstate::state::Stage::Vs, 0x4000, &first);
        assert_eq!(engine.reported.len(), count);
        engine.report_exec_mask(7, opgpu_drawstate::state::Stage::Ps, 0x5000, &first);
        assert_eq!(engine.reported.len(), count + 1);
        let replacement = 0x89fe7e10u32; // XOR of WQM and initial EXEC
        mem.write(1, 3 * 4, &replacement.to_le_bytes()).unwrap();
        let changed = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(first.exec_mask_refusal.as_ref().unwrap().1, code[3..4]);
        assert_eq!(changed.exec_mask_refusal.as_ref().unwrap().1, [replacement]);
        // The pre-existing silent image-mask refusal gains the same detail.
        mem.write(1, 2 * 4, &0xbefe04ffu32.to_le_bytes()).unwrap(); // literal -> EXEC
        let unsupported = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(unsupported.validation, Err("skipped_image_exec_mask"));
        assert_eq!(
            unsupported.exec_mask_refusal.as_ref().unwrap().1,
            [0xbefe04ff, replacement]
        );
        assert_eq!(
            unsupported
                .exec_mask_refusal
                .as_ref()
                .unwrap()
                .0
                .instruction,
            2
        );
    }

    #[test]
    fn buffer_exec_refusal_names_the_unproved_instruction_and_proof_records_its_reason() {
        // s_mov_b64 s[24:25],exec; s_xor_b64 s[10:11],exec,-1; s_cbranch_scc1 +1;
        // v_mul_f32 v4,0.5,v4; s_mov_b64 exec,s[24:25]; s_endpgm. Buffer-only.
        let code = [
            0xbe98047e, 0x898ac17e, 0xbf850001, 0x100808f0, 0xbefe0418, 0xbf810000,
        ];
        let (maps, mut mem) = memory(&code);
        let cache = Programs::default();
        let refused = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(refused.validation, Err("skipped_graphics_exec_read"));
        assert_eq!(refused.buffer_exec_proved, None);
        let (why, words) = refused.exec_mask_refusal.as_ref().unwrap();
        assert_eq!(
            (why.reason, why.instruction, &words[..]),
            ("skipped_graphics_exec_read", 1, &code[1..2])
        );
        let mut engine = super::super::DrawEngine::default();
        engine.report_exec_mask(7, opgpu_drawstate::state::Stage::Vs, 0x4000, &refused);
        assert_eq!(engine.reported.len(), 1);
        // XOR with 0 instead: an exact copy of EXEC, admitted by the proof.
        mem.write(1, 4, &0x898a807eu32.to_le_bytes()).unwrap();
        let admitted = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(admitted.validation, Ok(()));
        assert!(admitted.exec_mask_refusal.is_none());
        assert_eq!(
            admitted.buffer_exec_proved,
            Some("skipped_graphics_exec_read")
        );
    }

    #[test]
    fn callee_coverage_refusal_is_a_subroutine_snapshot_and_reports_once_per_callee_va() {
        // v_cmp_eq_u32 vcc,0,v0; s_setpc_b64 s[6:7]: valid buffer-only code.
        let code = [0x7d840080, 0xbe802006];
        let (maps, mut mem) = memory(&code);
        let cache = Programs::default();
        let sub = read(&cache, &maps, &mem, 0x4000, Kind::Subroutine);
        assert_eq!(sub.validation, Ok(()));
        assert!(sub.exec_mask_refusal.is_none());
        let refusal = sub.callee_coverage_refusal.as_ref().unwrap();
        assert_eq!(
            (refusal.0.reason, refusal.0.instruction, &refusal.1[..]),
            ("skipped_image_exec_coverage", 0, &code[..1])
        );
        let mut engine = super::super::DrawEngine::default();
        let stage = opgpu_drawstate::state::Stage::Vs;
        engine.report_mask_refusal(7, stage, 0x4000, &sub, refusal);
        engine.report_mask_refusal(7, stage, 0x4000, &sub, refusal);
        assert_eq!(engine.reported.len(), 1);
        // A main program never carries the callee-side refusal.
        mem.write(1, 4, &0xbf810000u32.to_le_bytes()).unwrap();
        let main = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert!(main.callee_coverage_refusal.is_none());
    }

    #[test]
    fn same_bytes_share_analysis_and_preparation_but_one_changed_byte_revalidates() {
        let (maps, mut mem) = memory(&[0x7e0002f0, 0xbf810000]);
        let cache = Programs::default();
        let first = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(first.validation, Ok(()));
        let prepared = cache.prepare(first.clone(), BTreeMap::new());
        mem.reads.borrow_mut().clear();
        let same = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert!(Arc::ptr_eq(&first, &same));
        assert!(Arc::ptr_eq(&first.analysis, &same.analysis));
        assert_eq!(*mem.reads.borrow(), [(0, 8)]);
        assert!(Arc::ptr_eq(
            &prepared,
            &cache.prepare(same, BTreeMap::new())
        ));

        // Change just the source byte: inline float -> EXEC read.
        mem.write(1, 0, &[0x7e]).unwrap();
        let changed = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert!(!Arc::ptr_eq(&first, &changed));
        assert!(!Arc::ptr_eq(&first.analysis, &changed.analysis));
        assert_ne!(first.insts, changed.insts);
        assert_eq!(changed.validation, Err("skipped_graphics_exec_read"));
        assert!(!Arc::ptr_eq(
            &prepared,
            &cache.prepare(changed, BTreeMap::new())
        ));
    }

    #[test]
    fn changed_subroutine_byte_and_target_address_invalidate_preparation() {
        let (maps, mut mem) = memory(&[0xbe862104, 0xbf810000]);
        mem.write(1, 256, &0xbe802006u32.to_le_bytes()).unwrap();
        let cache = Programs::default();
        let main = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(main.calls, [4]);
        let sub = read(&cache, &maps, &mem, 0x4100, Kind::Subroutine);
        let first = cache.prepare(main.clone(), BTreeMap::from([(0x4100, sub.clone())]));
        assert!(Arc::ptr_eq(&first.subanalyses[&0x4100], &sub.analysis));
        assert!(Arc::ptr_eq(
            &first,
            &cache.prepare(main.clone(), BTreeMap::from([(0x4100, sub.clone())]))
        ));
        // Same body at another address still needs a fresh runtime target map.
        let moved = cache.prepare(main.clone(), BTreeMap::from([(0x4200, sub)]));
        assert!(!Arc::ptr_eq(&first, &moved));
        assert!(moved.subroutines.contains_key(&0x4200));
        mem.write(1, 256, &[8]).unwrap(); // setpc s[8:9], one changed byte.
        let changed = read(&cache, &maps, &mem, 0x4100, Kind::Subroutine);
        let next = cache.prepare(main, BTreeMap::from([(0x4100, changed)]));
        assert!(!Arc::ptr_eq(&first, &next));
        assert_ne!(
            first.subroutines[&0x4100].insts,
            next.subroutines[&0x4100].insts
        );
    }

    #[test]
    fn cached_extent_respects_pending_limit_and_program_growth_and_shrinkage() {
        let (mut maps, mut mem) = memory(&[0xbf800000, 0xbf810000, 0xbf810000]);
        let cache = Programs::default();
        let first = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        mem.reads.borrow_mut().clear();
        // Only the first word is current. The cached end cannot bypass the cut.
        assert!(cache
            .read(&maps, &mem, 7, 0x4000, Kind::Shader, 1)
            .unwrap()
            .is_none());
        assert_eq!(*mem.reads.borrow(), [(0, 4)]);
        // Replacing endpgm with nop grows the reachable extent.
        mem.write(1, 6, &[0x80]).unwrap();
        let grown = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(grown.extent(), 3);
        assert!(!Arc::ptr_eq(&first, &grown));
        // A shorter program must work even when its old tail is now unmapped.
        mem.write(1, 2, &[0x81]).unwrap();
        maps.unmap(7, 0x4004, 4092).unwrap();
        let short = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert_eq!(short.extent(), 1);
        assert!(!Arc::ptr_eq(&grown, &short));
    }

    #[test]
    fn cache_does_not_bypass_remaps_permissions_or_bad_current_code() {
        let (mut maps, mut mem) = memory(&[0x7e0002f0, 0xbf810000]);
        let cache = Programs::default();
        let first = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        mem.pages.insert(2, 0, vec![0; 4096]).unwrap();
        mem.write(2, 0, &0xbf810000u32.to_le_bytes()).unwrap();
        maps.unmap(7, 0x4000, 4096).unwrap();
        maps.map(
            7,
            Map {
                va: 0x4000,
                size: 4096,
                attr: GPU_READ,
                backing: 2,
                backing_offset: 0,
            },
        )
        .unwrap();
        let remapped = read(&cache, &maps, &mem, 0x4000, Kind::Shader);
        assert!(!Arc::ptr_eq(&first, &remapped));
        assert_eq!(remapped.extent(), 1);
        mem.write(2, 0, &0xffffffffu32.to_le_bytes()).unwrap();
        assert!(cache
            .read(&maps, &mem, 7, 0x4000, Kind::Shader, 4096)
            .is_err());
        maps.unmap(7, 0x4000, 4096).unwrap();
        maps.map(
            7,
            Map {
                va: 0x4000,
                size: 4096,
                attr: GPU_WRITE,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        assert!(cache
            .read(&maps, &mem, 7, 0x4000, Kind::Shader, 4096)
            .is_err());
    }

    /// Authored gfx701 shaders (LLVM 23 `llvm-mc -mcpu=gfx701 -show-encoding`),
    /// shared with tests/draws.rs. Colour moves: v0 = 0.5, v1 = 1, v2 = 0, v3 = 1.
    const MOVES: [u32; 4] = [0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2];
    const S_CMP_EQ_0_0: u32 = 0xbf068080;
    const EXP_MRT0_DONE: [u32; 2] = [0xf800180f, 0x03020100];
    const EXP_MRT0: [u32; 2] = [0xf800100f, 0x03020100];
    const END: u32 = 0xbf810000;

    fn outputs(body: &[u32]) -> Analyzed {
        let code = [&MOVES[..], body].concat();
        Analyzed::new(Program::build(&code, Kind::Shader).unwrap())
    }

    /// ADR-019 amendment 2026-12-09: one 32_R depth export on every path of
    /// a program without EXEC writes or calls. Encodings from LLVM
    /// `llvm-mc -mcpu=gfx701`.
    #[test]
    fn depth_export_proof_admits_one_unconditional_export() {
        const Z_VM: [u32; 2] = [0xf8001081, 4]; // exp mrtz v4, off, off, off vm
        const Z: [u32; 2] = [0xf8000081, 4]; // exp mrtz v4, off, off, off
        let proof = |body: &[u32]| {
            let code = [&MOVES[..], &[0x7e0802ff, 0x3e99999a], body].concat();
            let program = Program::build(&code, Kind::Shader).unwrap();
            assert_eq!(
                Analyzed::new(program.clone()).depth_export,
                depth_export_proof(&program)
            );
            depth_export_proof(&program)
        };
        let tail = [EXP_MRT0_DONE[0], EXP_MRT0_DONE[1], END];
        assert_eq!(proof(&[&Z_VM[..], &tail].concat()), Ok(()));
        assert_eq!(proof(&[&Z[..], &tail].concat()), Ok(()));
        // After a selection, in the common tail.
        assert_eq!(
            proof(&[&[S_CMP_EQ_0_0, 0xbf840000][..], &Z_VM, &tail].concat()),
            Ok(())
        );
        let sequence = Err("skipped_depth_export_sequence");
        assert_eq!(proof(&tail), sequence, "no depth export");
        assert_eq!(proof(&[&Z_VM[..], &Z_VM, &tail].concat()), sequence);
        // In one arm only: s_cbranch_scc0 over the export.
        assert_eq!(
            proof(&[&[S_CMP_EQ_0_0, 0xbf840002][..], &Z_VM, &tail].concat()),
            sequence
        );
        // In both arms: two static exports.
        assert_eq!(
            proof(
                &[
                    &[S_CMP_EQ_0_0, 0xbf840003][..],
                    &Z_VM,
                    &[0xbf820002],
                    &Z_VM,
                    &tail
                ]
                .concat()
            ),
            sequence
        );
        let partial = Err("skipped_depth_export_partial");
        for z in [
            [0xf8001080, 0],      // exp mrtz off, off, off, off vm
            [0xf800148f, 0x0404], // exp mrtz v4, v4, v4, v4 compr vm
            [0xf8001881, 4],      // exp mrtz v4, off, off, off done vm
        ] {
            assert_eq!(proof(&[&z[..], &tail].concat()), partial, "{z:x?}");
        }
        // A call: the callee could export or write EXEC
        // (s_swappc_b64 s[2:3], s[0:1]).
        assert_eq!(
            proof(&[&[0xbe822100][..], &Z_VM, &tail].concat()),
            Err("skipped_depth_export_call")
        );
        // EXEC writes: s_mov_b64 exec, -1 and s_wqm_b64 exec, exec.
        for write in [0xbefe04c1, 0xbefe0a7e] {
            assert_eq!(
                proof(&[&[write][..], &Z_VM, &tail].concat()),
                Err("skipped_depth_export_exec")
            );
        }
    }

    #[test]
    fn static_exports_require_only_reachable_presence() {
        let straight = outputs(&[EXP_MRT0_DONE[0], EXP_MRT0_DONE[1], END]);
        assert_eq!(straight.output_exports[1], 1);
        let double = outputs(&[
            EXP_MRT0[0],
            EXP_MRT0[1],
            EXP_MRT0_DONE[0],
            EXP_MRT0_DONE[1],
            END,
        ]);
        assert_eq!(double.output_exports[1], 2);
        // Split the two exports across blocks: only run time decides whether
        // the lane executes both. SCC=0 takes the fall-through and duplicates.
        let branchy = outputs(&[
            EXP_MRT0[0],
            EXP_MRT0[1],
            0xbf068180,
            0xbf850002,
            EXP_MRT0_DONE[0],
            EXP_MRT0_DONE[1],
            END,
        ]);
        assert_eq!(branchy.output_exports[1], 2);
        let absent = outputs(&[0xbf820002, EXP_MRT0_DONE[0], EXP_MRT0_DONE[1], END]);
        assert_eq!(
            absent.output_exports[1], 0,
            "unreachable bytes are not exports"
        );
        let completions = outputs(&[0xf800189f, u32::MAX, 0xf8001800, u32::MAX, END]);
        assert_eq!(completions.output_exports[1], 0);
    }

    #[test]
    fn scc_guarded_and_disjoint_exports_need_no_static_path_proof() {
        // Review 2: s_and_b64 exec,exec,-1; s_cbranch_scc0 END.
        let guarded = outputs(&[
            0x87fec17e,
            0xbf840002,
            EXP_MRT0_DONE[0],
            EXP_MRT0_DONE[1],
            END,
        ]);
        assert_eq!(guarded.output_exports[1], 1);
        let either = outputs(&[
            S_CMP_EQ_0_0,
            0xbf850003,
            EXP_MRT0_DONE[0],
            EXP_MRT0_DONE[1],
            0xbf820002,
            EXP_MRT0_DONE[0],
            EXP_MRT0_DONE[1],
            END,
        ]);
        assert_eq!(either.output_exports[1], 2);
    }

    /// S35 exports: the two VS of `tests/draws.rs`
    /// (`VS_PARAMETERS_AFTER_SELECTION`, `VS_PARAMETER_IN_ARM`), authored with
    /// LLVM `llvm-mc -mcpu=gfx701`: fetch call, s_cmp_eq_u32 0,1,
    /// s_cbranch_scc0, then the exports in the common tail or param0 in the arm.
    #[test]
    fn parameters_once_is_cached_for_branched_programs() {
        let analyzed = |code: &[u32]| {
            Analyzed::new(Program::build(code, opgpu_gcn::cfg::Kind::Shader).unwrap())
        };
        let tail = analyzed(&[
            0xbe862104, 0xbf068180, 0xbf840001, 0x7e100280, 0xf80008cf, 0x07060504, 0xf800020f,
            0x0b0a0908, 0xf800021f, 0x07060504, 0xbf810000,
        ]);
        assert!(tail.conditional && tail.parameters_once);
        let arm = analyzed(&[
            0xbe862104, 0xbf068180, 0xbf840002, 0xf800020f, 0x0b0a0908, 0xf80008cf, 0x07060504,
            0xf800021f, 0x07060504, 0xbf810000,
        ]);
        assert!(arm.conditional && !arm.parameters_once);
        // Without branches the static count decides alone.
        let straight = analyzed(&[
            0xbe862104, 0xf80008cf, 0x07060504, 0xf800020f, 0x0b0a0908, 0xf800021f, 0x07060504,
            0xbf810000,
        ]);
        assert!(!straight.conditional && straight.parameters_once);
    }
}
