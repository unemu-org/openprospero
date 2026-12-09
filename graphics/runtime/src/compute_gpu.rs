// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! The GPU route for graphics-queue compute dispatches (S35 GPU compute, phase 1;
//! docs/research/s35-gpu-compute.md). Admission is the interpreter's static
//! admission (compute.rs) plus the recompiler: anything it refuses runs on the
//! interpreter, and a GPU run that reports any fault, refusal or uncommittable
//! store is discarded whole and the interpreter decides the dispatch. Nothing is
//! published from the GPU before the executor's checked, all-or-nothing commit.
use crate::compute_abi::{self, ComputeAbi, STORE_MASK, STORE_PAGE};
use crate::{draw::DrawEngine, Backing, Mappings};
use opgpu_drawstate::launch::Launch;
use opgpu_gcn::{
    cfg::{Graph, Program},
    decode::Format,
};
use opgpu_gcn_spirv::{compute::Group, FloatMode, NanMode, Options};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Store pool slots: one staged 4 KiB guest page each (64 MiB of stores).
pub(crate) const STORE_SLOTS: usize = 16384;
const MAX_MODULES: usize = 64;
// The mirror reserves this tail for launch words (mirror::TAIL).
const LAUNCH_TAIL: usize = 16384;

/// Where graphics-queue compute dispatches run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComputeRoute {
    /// The bounded CPU interpreter only (library default; needs no Vulkan device).
    #[default]
    Interpreter,
    /// Admitted buffer-only programs on Vulkan, everything else on the interpreter.
    Gpu,
    /// Tests only: run both routes and fail the dispatch unless the GPU's staged bytes
    /// equal the interpreter's exactly. The GPU route must admit the program.
    Compare,
}
impl ComputeRoute {
    /// The live frontend's choice: `OPGPU_COMPUTE=interpreter` keeps the interpreter;
    /// unset or `gpu` selects the GPU route. Compare is not selectable here.
    pub fn from_env() -> Result<Self, String> {
        match std::env::var("OPGPU_COMPUTE").as_deref() {
            Err(_) | Ok("gpu") => Ok(Self::Gpu),
            Ok("interpreter") => Ok(Self::Interpreter),
            Ok(other) => Err(format!(
                "OPGPU_COMPUTE={other}: expected gpu or interpreter"
            )),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputeStats {
    pub gpu_dispatches: u64,
    pub interpreter_dispatches: u64,
    pub compared_dispatches: u64,
    /// GPU route refusals and discarded GPU runs, by reason class.
    pub refusals: BTreeMap<String, u64>,
}

struct ModuleKey {
    program: Program,
    rsrc: (u32, u32),
    threads: [u32; 3],
    float_mode: FloatMode,
}
impl PartialEq for ModuleKey {
    fn eq(&self, o: &Self) -> bool {
        self.rsrc == o.rsrc
            && self.threads == o.threads
            && self.float_mode == o.float_mode
            && self.program == o.program
    }
}

#[derive(Default)]
pub(crate) struct State {
    // A separate host mirror: the draw path's mirror and its device upload
    // certificates are never touched by a dispatch.
    mirrors: crate::mirror::Cache,
    mirror_stats: crate::mirror::MirrorStats,
    uploaded: Option<(u32, u64)>,
    modules: Vec<(ModuleKey, Result<Arc<[u32]>, String>)>,
    pub unavailable: Option<String>,
    pub stats: ComputeStats,
}

impl State {
    pub(crate) fn forget_context(&mut self, ctx: u32) {
        // Dispatches observe their fence before returning. Dropping this mirror
        // therefore releases its import pins without leaving an in-flight BDA.
        self.mirrors.remove(ctx);
        if self.uploaded.is_some_and(|(id, _)| id == ctx) {
            self.uploaded = None;
        }
    }
}

/// One dispatch, decoded and admitted by compute.rs.
pub(crate) struct Dispatch<'a> {
    pub program: &'a Program,
    pub launch: &'a Launch,
    pub rsrc: (u32, u32),
    pub threads: [u32; 3],
    pub code_va: u64,
    pub user: &'a [u32],
    pub start: [u32; 3],
    pub end: [u32; 3],
}

/// Checked physical writes `(backing, offset, bytes)`, sorted and disjoint.
pub(crate) type Runs = Vec<(u32, u64, Vec<u8>)>;

pub(crate) enum Outcome {
    Staged(Runs),
    /// Reason class (bounded, for counters) and detail.
    Refused(&'static str, String),
}

fn refused(class: &'static str, detail: impl Into<String>) -> Outcome {
    Outcome::Refused(class, detail.into())
}

/// Translate (or reuse) the module for this program and launch.
pub(crate) fn module(
    state: &mut State,
    d: &Dispatch,
    float_mode: FloatMode,
) -> Result<Arc<[u32]>, (&'static str, String)> {
    let key = ModuleKey {
        program: d.program.clone(),
        rsrc: d.rsrc,
        threads: d.threads,
        float_mode,
    };
    if let Some(at) = state.modules.iter().position(|(k, _)| *k == key) {
        let entry = state.modules.remove(at);
        let result = entry.1.clone();
        state.modules.push(entry);
        return result.map_err(|e| ("recompiler refusal", e));
    }
    let result = Group::new(d.threads)
        .map_err(|e| e.to_string())
        .and_then(|group| {
            let mut abi = ComputeAbi::new(d.launch.clone(), group);
            let options = Options {
                nan: NanMode::Gcn,
                float_mode,
            };
            opgpu_gcn_spirv::compile_full_shape(d.program, &BTreeMap::new(), &mut abi, &options)
                .map(|c| Arc::from(c.words))
                .map_err(|e| e.to_string())
        });
    if state.modules.len() == MAX_MODULES {
        drop(state.modules.remove(0));
    }
    state.modules.push((key, result.clone()));
    result.map_err(|e| ("recompiler refusal", e))
}

/// Static GPU admission beyond the shared interpreter admission. The shared
/// admission also accepts LDS, `s_barrier` and images for the interpreter
/// (compute_lds.rs, compute_images.rs); this route takes none of them.
pub(crate) fn admit(program: &Program, launch: &Launch) -> Result<(), (&'static str, String)> {
    let lds_bytes = launch.group.map_or(0, |g| g.lds_bytes);
    if lds_bytes != 0 {
        return Err((
            "compute LDS on the GPU route is phase 2",
            format!("{lds_bytes} LDS bytes per workgroup"),
        ));
    }
    if let Some((offset, i)) = program
        .insts
        .iter()
        .find(|(_, i)| i.format == Format::Ds || i.name() == "s_barrier")
    {
        return Err((
            "compute LDS on the GPU route is phase 2",
            format!("{} at dword {offset}", i.name()),
        ));
    }
    // No loop bound is proved by this route. Even a conditional loop with a
    // syntactic exit can run forever for its launch inputs. Keep every CFG cycle
    // on the instruction-budgeted interpreter, before creating a Vulkan device.
    if let Some(&(from, to)) = Graph::of(program).retreating.first() {
        return Err((
            "GPU compute loop without a proven bound",
            format!(
                "edge from dword {} to {}",
                program.blocks[from].start, program.blocks[to].start
            ),
        ));
    }
    if let Some((offset, i)) = program.insts.iter().find(|(_, i)| i.format == Format::Mimg) {
        return Err((
            "compute images on the GPU route are phase 2",
            format!("{} at dword {offset}", i.name()),
        ));
    }
    Ok(())
}

pub(crate) fn run(
    engine: &mut DrawEngine,
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    d: &Dispatch,
) -> Outcome {
    if let Err((class, detail)) = admit(d.program, d.launch) {
        return refused(class, detail);
    }
    let float_mode = engine.float_mode();
    let import = engine.host_import();
    // Translate before touching Vulkan: a refused program never creates a device.
    let module = match module(engine.compute_state(), d, float_mode) {
        Ok(m) => m,
        Err((class, detail)) => return refused(class, detail),
    };
    let (gpu, state) = match engine.compute_device() {
        Ok(parts) => parts,
        Err(e) => return refused("no Vulkan device", e),
    };
    let limits = gpu.guest_compute_limits();
    let groups: [u32; 3] = std::array::from_fn(|i| d.end[i] - d.start[i]);
    if d.threads
        .iter()
        .zip(limits.max_local_size)
        .any(|(&t, max)| t > max)
        || d.threads.iter().product::<u32>() > limits.max_local_invocations
        || groups
            .iter()
            .zip(limits.max_groups)
            .any(|(&g, max)| g > max)
    {
        return refused(
            "dispatch outside the device limits",
            format!(
                "threads={:?} groups={groups:?} limits={limits:?}",
                d.threads
            ),
        );
    }
    // A wide selection: buffer addresses are only known when the program runs.
    let changed = match state.mirrors.refresh_cached(
        maps,
        backing,
        ctx,
        None,
        &mut state.mirror_stats,
        import.then_some(gpu),
    ) {
        Ok(changed) => changed,
        Err(e) => {
            state.uploaded = None;
            return refused("guest memory mirror", format!("{e:?}"));
        }
    };
    let mirror = state.mirrors.entry(ctx).as_mut().unwrap();
    let pool_masks = STORE_SLOTS * 4;
    let pool_data = pool_masks + STORE_SLOTS * STORE_MASK;
    let pool_bytes = pool_data + STORE_SLOTS * STORE_PAGE;
    let buffers = match gpu.guest_compute_buffers(mirror.bytes.len(), pool_bytes) {
        Ok(b) => b,
        Err(e) => {
            state.uploaded = None;
            return refused("guest compute buffers", e);
        }
    };
    let base = buffers.heap_address;
    let mut changed = changed;
    changed.extend(mirror.relocate(base));
    if state.uploaded != Some((ctx, buffers.heap_generation)) {
        changed = vec![(0, mirror.bytes.len())];
    }
    let tail = mirror.bytes.len() - LAUNCH_TAIL;
    let mut launch_words = [0u8; 16 + 64];
    for (dst, v) in launch_words[16..].chunks_exact_mut(4).zip(d.user) {
        dst.copy_from_slice(&v.to_le_bytes());
    }
    let mut writes: Vec<(usize, &[u8])> = changed
        .iter()
        .map(|&(off, len)| (off, &mirror.bytes[off..off + len]))
        .collect();
    // After the mirror ranges: status cleared, user data, every dispatch.
    writes.push((tail, &launch_words));
    state.uploaded = None;
    if let Err(e) = gpu.guest_compute_write_heap(&writes) {
        return refused("guest compute upload", e);
    }
    state.uploaded = Some((ctx, buffers.heap_generation));
    let mut push = [0u32; opgpu_vulkan::GUEST_COMPUTE_PUSH_BYTES / 4];
    let mut address = |at: usize, value: u64| {
        push[at] = value as u32;
        push[at + 1] = (value >> 32) as u32;
    };
    let pool = buffers.scratch_address;
    address(compute_abi::PUSH_ROOT, base);
    address(compute_abi::PUSH_STATUS, base + tail as u64);
    address(compute_abi::PUSH_USER, base + tail as u64 + 16);
    address(compute_abi::PUSH_KEYS, pool);
    address(compute_abi::PUSH_MASKS, pool + pool_masks as u64);
    address(compute_abi::PUSH_DATA, pool + pool_data as u64);
    address(compute_abi::PUSH_CODE, d.code_va);
    push[compute_abi::PUSH_START..compute_abi::PUSH_START + 3].copy_from_slice(&d.start);
    push[compute_abi::PUSH_SLOT_MASK] = STORE_SLOTS as u32 - 1;
    let mut bytes = [0u8; opgpu_vulkan::GUEST_COMPUTE_PUSH_BYTES];
    for (dst, v) in bytes.chunks_exact_mut(4).zip(push) {
        dst.copy_from_slice(&v.to_le_bytes());
    }
    if let Err(e) = gpu.guest_compute_dispatch(&module, &bytes, groups, pool_data) {
        return refused("guest compute dispatch", e);
    }
    let mut status = [0; 4];
    if let Err(e) = gpu.guest_compute_read(true, tail, &mut status) {
        return refused("guest compute readback", e);
    }
    let status = u32::from_le_bytes(status);
    if status != 0 {
        return refused(
            "GPU run reported a fault",
            compute_abi::status_names(status).join(","),
        );
    }
    let mut keys = vec![0; pool_masks];
    if let Err(e) = gpu.guest_compute_read(false, 0, &mut keys) {
        return refused("guest compute readback", e);
    }
    let mut pages = Vec::new();
    for (slot, key) in keys.chunks_exact(4).enumerate() {
        let key = u32::from_le_bytes(key.try_into().unwrap());
        if key == 0 {
            continue;
        }
        let mut mask = vec![0; STORE_MASK];
        let mut data = vec![0; STORE_PAGE];
        let read = gpu
            .guest_compute_read(false, pool_masks + slot * STORE_MASK, &mut mask)
            .and_then(|_| gpu.guest_compute_read(false, pool_data + slot * STORE_PAGE, &mut data));
        if let Err(e) = read {
            return refused("guest compute readback", e);
        }
        pages.push((u64::from(key - 1), mask, data));
    }
    match staged_runs(maps, backing, ctx, &pages) {
        Ok(runs) => Outcome::Staged(runs),
        Err((class, detail)) => refused(class, detail),
    }
}

/// Marked bytes of staged pages as checked physical runs. Every run passes the same
/// MAP write translation and backing check as an interpreter store. Two VAs reaching
/// one physical byte have no defined order between invocations: refused.
pub(crate) fn staged_runs(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    pages: &[(u64, Vec<u8>, Vec<u8>)],
) -> Result<Runs, (&'static str, String)> {
    let mut runs: Runs = Vec::new();
    for (page, mask, data) in pages {
        let marked = |i: usize| mask[i / 8] & (1 << (i % 8)) != 0;
        let mut i = 0;
        while i < STORE_PAGE {
            if !marked(i) {
                i += 1;
                continue;
            }
            let lo = i;
            while i < STORE_PAGE && marked(i) {
                i += 1;
            }
            let va = (page << 12) + lo as u64;
            let len = i - lo;
            let spans = maps
                .check_write(backing, ctx, va, len)
                .and_then(|_| maps.write_segments(ctx, va, len))
                .map_err(|e| ("GPU store outside writable MAPs", format!("{e:?}")))?;
            let mut at = lo;
            for (id, off, n) in spans {
                runs.push((id, off, data[at..at + n].to_vec()));
                at += n;
            }
        }
    }
    runs.sort_by_key(|r| (r.0, r.1));
    for pair in runs.windows(2) {
        if pair[0].0 == pair[1].0 && pair[0].1 + pair[0].2.len() as u64 > pair[1].1 {
            return Err((
                "GPU stores reach one physical byte through two VAs",
                format!("backing {} offset {:#x}", pair[1].0, pair[1].1),
            ));
        }
    }
    Ok(runs)
}

#[cfg(test)]
#[path = "../tests/support/shared_ram.rs"]
mod shared_ram;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};
    use opgpu_gcn::cfg::Kind;

    include!("../tests/support/compute_gpu_kernels.rs");

    /// A launch with no LDS allocation and no user SGPRs.
    fn buffer_launch() -> Launch {
        opgpu_drawstate::launch::compute(1 | 1 << 6, 0, [64, 1, 1]).unwrap()
    }

    fn compile(
        code: &[u32],
        users: u32,
        flags: u32,
        threads: [u32; 3],
        mode: FloatMode,
    ) -> (Program, Result<Arc<[u32]>, (&'static str, String)>) {
        let program = Program::build(code, Kind::Shader).unwrap();
        let (rsrc1, rsrc2) = (1 | 1 << 6, users << 1 | flags);
        let launch = opgpu_drawstate::launch::compute(rsrc1, rsrc2, threads).unwrap();
        let d = Dispatch {
            program: &program,
            launch: &launch,
            rsrc: (rsrc1, rsrc2),
            threads,
            code_va: 0x20000,
            user: &[],
            start: [0; 3],
            end: [1; 3],
        };
        let result = module(&mut State::default(), &d, mode);
        (program, result)
    }

    fn validate(words: &[u32], label: &str) {
        let path =
            std::env::temp_dir().join(format!("opgpu-compute-{}-{label}.spv", std::process::id()));
        let bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(&path, bytes).unwrap();
        let result = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.1"])
            .arg(&path)
            .output()
            .expect("spirv-val is required");
        std::fs::remove_file(path).unwrap();
        assert!(
            result.status.success(),
            "{label}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[test]
    fn admitted_buffer_kernels_validate_as_glcompute() {
        for (label, code, users, flags, threads) in [
            ("fill64", FILL, 4, 1 << 7, [64, 1, 1]),
            ("fill_partial", FILL, 4, 1 << 7, [48, 1, 1]),
            ("fill1024", FILL, 4, 1 << 7, [1024, 1, 1]),
            ("fill3d", FILL, 4, 1 << 7, [10, 10, 10]),
            ("scalar_store", SCALAR_THEN_STORE, 8, 0, [64, 1, 1]),
            ("copy", COPY, 8, 1 << 7, [64, 1, 1]),
            ("strided", STRIDED, 4, 0, [64, 1, 1]),
            ("clear", CLEAR, 4, 3 << 7 | 1 << 11, [8, 8, 1]),
            ("racing_bytes", RACING_BYTES, 4, 1 << 7, [2, 1, 1]),
            ("packed_bytes", PACKED_BYTES, 4, 0, [64, 1, 1]),
        ] {
            for mode in [FloatMode::Exact, FloatMode::Fast] {
                let (_, words) = compile(code, users, flags, threads, mode);
                let words = words.unwrap_or_else(|e| panic!("{label}: {e:?}"));
                validate(&words, label);
            }
        }
    }

    #[test]
    fn store_pool_writes_are_indivisible_for_full_and_partial_words() {
        use opgpu_gcn_spirv::rspirv::{
            dr::{load_words, Operand},
            spirv::{Op, StorageClass},
        };
        use std::collections::BTreeSet;
        for code in [FILL, STRIDED, RACING_BYTES, PACKED_BYTES] {
            let (_, words) = compile(code, 4, 1 << 7, [64, 1, 1], FloatMode::Exact);
            let module = load_words(&*words.unwrap()).unwrap();
            let physical: BTreeSet<_> = module
                .types_global_values
                .iter()
                .filter(|i| {
                    i.class.opcode == Op::TypePointer
                        && i.operands.first()
                            == Some(&Operand::StorageClass(StorageClass::PhysicalStorageBuffer))
                })
                .map(|i| i.result_id.unwrap())
                .collect();
            let pointers: BTreeSet<_> = module
                .all_inst_iter()
                .filter(|i| i.result_type.is_some_and(|ty| physical.contains(&ty)))
                .filter_map(|i| i.result_id)
                .collect();
            let ops: Vec<_> = module.all_inst_iter().map(|i| i.class.opcode).collect();
            assert!(!ops.contains(&Op::AtomicAnd), "split masked replacement");
            assert!(
                ops.iter()
                    .filter(|&&op| op == Op::AtomicCompareExchange)
                    .count()
                    >= 2
            );
            for i in module
                .all_inst_iter()
                .filter(|i| i.class.opcode == Op::Store)
            {
                if let Some(Operand::IdRef(ptr)) = i.operands.first() {
                    assert!(
                        !pointers.contains(ptr),
                        "non-atomic store races with masked CAS"
                    );
                }
            }
        }
    }

    #[test]
    fn cycles_are_refused_but_backward_acyclic_edges_are_allowed() {
        for code in [STORE_THEN_LOOP, &[0xbf82ffff]] {
            let program = Program::build(code, Kind::Shader).unwrap();
            assert_eq!(
                admit(&program, &buffer_launch()).unwrap_err().0,
                "GPU compute loop without a proven bound"
            );
        }
        // 0 -> 2 -> 1 -> end: a backward branch is not necessarily a loop.
        let program = Program::build(&[0xbf820001, 0xbf810000, 0xbf82fffe], Kind::Shader).unwrap();
        assert!(admit(&program, &buffer_launch()).is_ok());
    }

    #[test]
    fn refusals_name_their_reason_without_a_device() {
        let (_, r) = compile(LOAD_AFTER_STORE, 4, 0, [64, 1, 1], FloatMode::Exact);
        let (class, detail) = r.unwrap_err();
        assert_eq!(class, "recompiler refusal");
        assert!(!detail.is_empty());
        let (_, r) = compile(BARRIER, 4, 0, [64, 1, 1], FloatMode::Exact);
        assert!(r
            .unwrap_err()
            .1
            .contains("s_barrier on the GPU compute route (phase 2)"));
        let program = Program::build(IMAGE_STORE, Kind::Shader).unwrap();
        let (class, detail) = admit(&program, &buffer_launch()).unwrap_err();
        assert_eq!(class, "compute images on the GPU route are phase 2");
        assert!(detail.starts_with("image_store"), "{detail}");
        let fill = Program::build(FILL, Kind::Shader).unwrap();
        assert!(admit(&fill, &buffer_launch()).is_ok());
        // The shared admission takes LDS and s_barrier for the interpreter's
        // workgroups; the GPU route refuses both before translation.
        let barrier = Program::build(BARRIER, Kind::Shader).unwrap();
        let (class, detail) = admit(&barrier, &buffer_launch()).unwrap_err();
        assert_eq!(class, "compute LDS on the GPU route is phase 2");
        assert!(detail.starts_with("s_barrier"), "{detail}");
        // LDS_SIZE = 1 (512 bytes), COMPUTE_PGM_RSRC2 bits 15..23.
        let lds = opgpu_drawstate::launch::compute(1 | 1 << 6, 1 << 15, [64, 1, 1]).unwrap();
        let (class, detail) = admit(&fill, &lds).unwrap_err();
        assert_eq!(class, "compute LDS on the GPU route is phase 2");
        assert_eq!(detail, "512 LDS bytes per workgroup");
    }

    #[test]
    fn module_cache_reuses_results_and_negative_results() {
        let program = Program::build(FILL, Kind::Shader).unwrap();
        let launch = opgpu_drawstate::launch::compute(65, 8 | 1 << 7, [64, 1, 1]).unwrap();
        let d = Dispatch {
            program: &program,
            launch: &launch,
            rsrc: (65, 8 | 1 << 7),
            threads: [64, 1, 1],
            code_va: 0,
            user: &[],
            start: [0; 3],
            end: [1; 3],
        };
        let mut state = State::default();
        let a = module(&mut state, &d, FloatMode::Exact).unwrap();
        let b = module(&mut state, &d, FloatMode::Exact).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        let c = module(
            &mut state,
            &Dispatch {
                threads: [32, 1, 1],
                ..d
            },
            FloatMode::Exact,
        );
        assert!(!Arc::ptr_eq(&a, &c.unwrap()));
        assert_eq!(state.modules.len(), 2);
    }

    fn memory() -> (Mappings, PageImages) {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        let mut p = PageImages::default();
        p.insert(1, 0, vec![0; 0x4000]).unwrap();
        for (va, off, size, attr) in [
            (0x30000, 0, 0x2000, GPU_READ | GPU_WRITE),
            (0x40000, 0, 0x2000, GPU_READ | GPU_WRITE),
            (0x50000, 0x2000, 0x1000, GPU_READ),
        ] {
            maps.map(
                1,
                Map {
                    va,
                    size,
                    attr,
                    backing: 1,
                    backing_offset: off,
                },
            )
            .unwrap();
        }
        (maps, p)
    }

    #[test]
    fn context_teardown_removes_compute_mirror_and_matching_upload_only() {
        let (mut maps, p) = memory();
        maps.create(2).unwrap();
        maps.map(2, maps.entries(1).unwrap()[0].clone()).unwrap();
        let mut engine = DrawEngine::default();
        let state = engine.compute_state();
        for ctx in [1, 2] {
            state
                .mirrors
                .refresh_cached(&maps, &p, ctx, None, &mut state.mirror_stats, None)
                .unwrap();
        }
        state.uploaded = Some((2, 77));
        engine.forget_context(1);
        assert_eq!(engine.compute_state().mirrors.contexts(), [2]);
        assert_eq!(engine.compute_state().uploaded, Some((2, 77)));
        engine.forget_context(2);
        assert!(engine.compute_state().mirrors.contexts().is_empty());
        assert_eq!(engine.compute_state().uploaded, None);
        engine.forget_context(2); // Repeated revocation is harmless.
    }

    #[test]
    #[ignore = "requires Vulkan host import (MoltenVK); compute context destruction releases its pinned windows"]
    fn destroyed_compute_context_releases_imports_without_another_dispatch() {
        let mut runtime = crate::Runtime::default();
        runtime.create(1).unwrap();
        let size = 2 * 1024 * 1024;
        let backing = shared_ram::SharedRam::new(&[(1, 0, vec![0; size])], size as u64).unwrap();
        runtime
            .device
            .mappings
            .map(
                1,
                Map {
                    va: 0x30000,
                    size: size as u64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 1,
                    backing_offset: 0,
                },
            )
            .unwrap();
        let mut engine = DrawEngine::default();
        if !engine.compute_device().unwrap().0.supports_host_import() {
            eprintln!("SKIP unsupported host import platform");
            return;
        }
        let program = Program::build(FILL, Kind::Shader).unwrap();
        let launch = opgpu_drawstate::launch::compute(1 | 1 << 6, 8 | 1 << 7, [64, 1, 1]).unwrap();
        let user = [0x30000, 4 << 16, 4096, 0x24fac];
        let dispatch = Dispatch {
            program: &program,
            launch: &launch,
            rsrc: (1 | 1 << 6, 8 | 1 << 7),
            threads: [64, 1, 1],
            code_va: 0x20000,
            user: &user,
            start: [0; 3],
            end: [1; 3],
        };
        match run(
            &mut engine,
            &runtime.device.mappings,
            &backing,
            1,
            &dispatch,
        ) {
            Outcome::Staged(runs) => assert!(!runs.is_empty()),
            Outcome::Refused(class, detail) => panic!("{class}: {detail}"),
        }
        assert!(engine.host_import_stats().regions > 0);
        for _ in 0..opgpu_vulkan::IMPORT_RELEASE_AGE {
            engine.end_submit();
        }
        let (gpu, _) = engine.compute_device().unwrap();
        gpu.override_memory_scale_for_tests(1);
        assert!(
            !gpu.import_release_pending(),
            "compute mirror pins the window"
        );
        runtime.lane.draws = Some(engine);
        runtime.destroy(1).unwrap();
        let engine = runtime.lane.draws.as_mut().unwrap();
        // Only draw submit boundaries follow teardown; the compute cache must
        // release now rather than waiting for its next dispatch/LRU eviction.
        engine.end_submit();
        let (gpu, _) = engine.compute_device().unwrap();
        gpu.override_memory_scale_for_tests(1);
        gpu.release_idle_import_windows();
        assert_eq!(gpu.host_import_stats().regions, 0);
        assert!(gpu.host_import_stats().released_windows > 0);
    }

    fn page(page: u64, marked: &[std::ops::Range<usize>]) -> (u64, Vec<u8>, Vec<u8>) {
        let mut mask = vec![0; STORE_MASK];
        let data: Vec<u8> = (0..STORE_PAGE).map(|i| i as u8).collect();
        for r in marked {
            for i in r.clone() {
                mask[i / 8] |= 1 << (i % 8);
            }
        }
        (page, mask, data)
    }

    #[test]
    fn staged_pages_become_checked_disjoint_runs() {
        let (maps, p) = memory();
        let runs = staged_runs(
            &maps,
            &p,
            1,
            &[page(0x31, &[0..3, 5..6, 4090..4096]), page(0x30, &[8..12])],
        )
        .unwrap();
        assert_eq!(
            runs,
            [
                (1, 0x8, vec![8, 9, 10, 11]),
                (1, 0x1000, vec![0, 1, 2]),
                (1, 0x1005, vec![5]),
                (1, 0x1ffa, (4090..4096).map(|i| i as u8).collect()),
            ]
        );
        // One physical byte through two VAs has no defined order: refused.
        let e = staged_runs(&maps, &p, 1, &[page(0x30, &[0..4]), page(0x40, &[3..4])]).unwrap_err();
        assert_eq!(e.0, "GPU stores reach one physical byte through two VAs");
        // Disjoint bytes through aliases are fine.
        assert!(staged_runs(&maps, &p, 1, &[page(0x30, &[0..4]), page(0x40, &[4..8])]).is_ok());
        // Unmapped and read-only destinations go to the interpreter for its exact fault.
        for bad in [0x60, 0x50] {
            let e = staged_runs(&maps, &p, 1, &[page(bad, &[0..1])]).unwrap_err();
            assert_eq!(e.0, "GPU store outside writable MAPs");
        }
    }
}
