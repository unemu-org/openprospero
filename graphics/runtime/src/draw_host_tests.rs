// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
use super::*;
use crate::PageImages;
use std::cell::Cell;

#[path = "../tests/support/draw_fixture.rs"]
mod fixture;

struct Counted {
    pages: PageImages,
    reads: Cell<usize>,
    writes: Vec<(u64, usize)>,
    publishes: usize,
}
impl Backing for Counted {
    fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
        self.pages.check(id, off, len, write)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.reads.set(self.reads.get() + out.len());
        self.pages.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.writes.push((off, bytes.len()));
        self.pages.write(id, off, bytes)
    }
    fn publish(&mut self) -> Result<(), String> {
        self.publishes += 1;
        Ok(())
    }
}
fn setup(swap: u32) -> (Mappings, Counted, Resident) {
    let (runtime, pages, draws) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let surface = opgpu_surface::resolve::color_target(
        &Tables::liverpool(RowSize::Kib2),
        &draws.last().unwrap().targets[0],
    )
    .unwrap();
    let baseline = vec![17; surface.bytes as usize];
    let resident = Resident {
        imported: None,
        result: None,
        ctx: fixture::CTX,
        colour: true,
        gpu_tiled: false,
        surface,
        comp_swap: swap,
        baseline_pixels: baseline.clone(),
        baseline,
        aliases: Vec::new(),
        colour_alias_count: 0,
        dirty: true,
        versions: Vec::new(),
        revision: None,
    };
    (
        runtime.mappings,
        Counted {
            pages,
            reads: Cell::new(0),
            writes: Vec::new(),
            publishes: 0,
        },
        resident,
    )
}

#[test]
fn unchanged_publication_preserves_guest_edits_without_read_tile_or_store() {
    let (maps, mut backing, resident) = setup(1);
    backing.pages.write(2, 101, &[99]).unwrap(); // Ordinary guest CPU store since LOAD.
    let pixels = resident.baseline_pixels.clone();
    let mut engine = DrawEngine::default();
    engine
        .publish_target(&maps, &mut backing, resident, pixels)
        .unwrap();
    assert_eq!(backing.reads.get(), 0);
    assert!(backing.writes.is_empty());
    assert_eq!(backing.publishes, 1);
    assert_eq!(engine.host.unchanged_publications, 1);
    assert_eq!(engine.host.tiling_us, 0);
    let mut byte = [0];
    backing.pages.read(2, 101, &mut byte).unwrap();
    assert_eq!(byte, [99]);
}

#[test]
fn changed_publication_writes_only_differences_and_preserves_cpu_winner() {
    for swap in [0, 1] {
        let (maps, mut backing, resident) = setup(swap);
        backing.pages.write(2, 1, &[88]).unwrap();
        let mut pixels = resident.baseline_pixels.clone();
        pixels[..4].copy_from_slice(&[1, 2, 3, 4]);
        let mut engine = DrawEngine::default();
        engine
            .publish_target(&maps, &mut backing, resident, pixels)
            .unwrap();
        let mut actual = vec![0; 16384];
        backing.pages.read(2, 0, &mut actual).unwrap();
        assert_eq!(
            &actual[..4],
            if swap == 0 {
                &[3, 88, 1, 4]
            } else {
                &[1, 88, 3, 4]
            }
        );
        assert!(actual[4..].iter().all(|&b| b == 17));
        assert_eq!(backing.writes, [(0, 256)]);
        assert_eq!(engine.host.target_written_bytes, 256);
        assert_eq!(backing.publishes, 1);
    }
}

#[test]
fn unchanged_publication_still_checks_destination_permissions() {
    for attr in [0, crate::GPU_READ, crate::GPU_WRITE] {
        let (mut maps, mut backing, resident) = setup(1);
        let pixels = resident.baseline_pixels.clone();
        maps.attr(fixture::CTX, fixture::TARGET, 16384, attr)
            .unwrap();
        assert!(DrawEngine::default()
            .publish_target(&maps, &mut backing, resident, pixels)
            .is_err());
        assert!(backing.writes.is_empty());
        assert_eq!(backing.publishes, 0);
    }
}

#[test]
fn normal_verbosity_keeps_named_refusal_counters_without_formatted_catalogues() {
    let (runtime, mut pages, _) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
    regs.write(reg::CB_TARGET_MASK, [0]).unwrap();
    let mut engine = DrawEngine::default();
    let reason = engine
        .execute(
            &runtime.mappings,
            &mut pages,
            fixture::CTX,
            &regs,
            &PacketState {
                num_instances: Some(1),
                ..Default::default()
            },
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
        )
        .unwrap();
    assert_eq!(reason, "skipped_no_output_contract");
    assert_eq!(engine.refusals[reason], 1);
    assert!(
        engine.reported.is_empty()
            && engine.inventory.is_empty()
            && engine.reported_maps.is_empty()
    );
    assert_eq!(engine.host.log_us, 0);
    assert!(
        engine.gpu.is_none(),
        "this regression must never need Vulkan"
    );
}

#[test]
fn compact_refusal_signatures_include_decisive_draw_target_and_depth_fields() {
    let (runtime, _, draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let regs = &runtime.state(fixture::CTX).unwrap().regs;
    let mut d = draws.last().unwrap().clone();
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x1000,
        max_size: 20,
    };
    d.draw.initiator = 7;
    d.draw.count = 17;
    d.draw.instances = 2;
    d.draw.predicate = true;
    d.primitive_type = 6;
    let signature = refusal_summary::draw_signature(3, "skipped_draw_class", regs, &d).unwrap();
    assert_eq!(signature, "draw refusal ctx=3 reason=skipped_draw_class kind=index2 initiator=0x7 count=17 instances=2 primitive_type=6 predicate=true");
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x2000,
        max_size: 40,
    };
    assert_eq!(
        Some(signature.clone()),
        refusal_summary::draw_signature(3, "skipped_draw_class", regs, &d)
    );
    d.draw.predicate = false;
    assert_ne!(
        Some(signature),
        refusal_summary::draw_signature(3, "skipped_draw_class", regs, &d)
    );

    let mut target = d.targets[0];
    target.info = (10 << 2) | (1 << 8) | (2 << 11) | (1 << 18);
    target.view = 0;
    target.blend = 0x65010504;
    d.targets = vec![target, state::ColorTarget { slot: 3, ..target }];
    d.blend.color_control = 0xcc0010;
    assert_eq!(refusal_summary::draw_signature(3, "skipped_target_format_or_blend", regs, &d).unwrap(),
        "draw refusal ctx=3 reason=skipped_target_format_or_blend targets=2 [slot=0 format=10 number_type=1 comp_swap=2 slices=(0, 1) info=0x00041128 blend=0x65010504] [slot=3 format=10 number_type=1 comp_swap=2 slices=(0, 1) info=0x00041128 blend=0x65010504] color_control=0x00cc0010");

    d.depth.depth_control = 0x12;
    d.depth.render_control = 3;
    d.depth.target = Some(state::DepthTarget {
        z_info: 3,
        stencil_info: 1,
        depth_info: 0,
        z_read_base: 5,
        z_write_base: 6,
        stencil_read_base: 7,
        stencil_write_base: 7,
        size: 0,
        slice: 0,
        view: 0,
        htile_base: 0,
    });
    for reason in ["skipped_depth_stencil", "skipped_depth_target_format"] {
        assert_eq!(refusal_summary::draw_signature(3, reason, regs, &d).unwrap(),
            format!("draw refusal ctx=3 reason={reason} depth_control=0x00000012 render_control=0x00000003 target=present z_format=3 stencil_format=1 slices=(0, 1) z_read_write_equal=false stencil_read_write_equal=true"));
    }
    d.depth.target = None;
    let signature = refusal_summary::draw_signature(
        3,
        "skipped_depth_stencil",
        &opgpu_pm4::ShadowRegs::default(),
        &d,
    )
    .unwrap();
    assert!(signature.ends_with("target=none z_format=None stencil_format=None slices=None z_read_write_equal=None stencil_read_write_equal=None"));
}

#[test]
fn vertex_export_prepass_validates_and_preserves_the_raster_interface() {
    use crate::shader::{GraphicsAbi, VertexMode};
    use opgpu_gcn_spirv::{
        compile_full,
        rspirv::{
            dr::{load_words, Operand},
            spirv::{ExecutionModel, Op, StorageClass},
        },
    };
    let (runtime, pages, states) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let d = states.last().unwrap();
    let vs = d.shader(Stage::Vs).unwrap();
    // Authored base VS plus a PARAM export of the same fetched float4.
    let program = Program::build(
        &[
            0xe00c2000, 0x80000400, 0xbf8c0f70, 0xf80008cf, 0x07060504, 0xf800020f, 0x07060504,
            0xbf810000,
        ],
        Kind::Shader,
    )
    .unwrap();
    let mut io = d.io;
    io.ps_in_control = 1;
    io.ps_input_cntl[0] = 0;
    let make = |mode| {
        GraphicsAbi::new(
            vs.clone(),
            d.launch(Stage::Vs).unwrap(),
            d.io.col_format,
            true,
        )
        .with_io(io)
        .with_vertex_mode(mode)
    };
    let mut cache = cache::Translations::default();
    let subs = BTreeMap::new();
    let direct = cache
        .compile(&program, &subs, &mut make(VertexMode::Direct))
        .unwrap();
    let producer = cache
        .compile(&program, &subs, &mut make(VertexMode::Precompute))
        .unwrap();
    let consumer = cache
        .compile(&program, &subs, &mut make(VertexMode::Cached))
        .unwrap();
    assert_eq!(
        cache.stats.compiled, 3,
        "execution mode must be part of the translation key"
    );
    assert_eq!(
        consumer.as_ref(),
        make(VertexMode::Cached).cached_vertex_module().unwrap()
    );
    for (name, words, model) in [
        ("direct", &direct, ExecutionModel::Vertex),
        ("producer", &producer, ExecutionModel::GLCompute),
        ("consumer", &consumer, ExecutionModel::Vertex),
    ] {
        let module = load_words(words).unwrap();
        assert_eq!(
            module.entry_points[0].operands[0],
            Operand::ExecutionModel(model)
        );
        let path =
            std::env::temp_dir().join(format!("opgpu-vertex-{name}-{}.spv", std::process::id()));
        std::fs::write(
            &path,
            words
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let output = std::process::Command::new("spirv-val")
            .args(["--target-env", "vulkan1.1"])
            .arg(&path)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(path);
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        if model == ExecutionModel::GLCompute {
            assert!(module
                .types_global_values
                .iter()
                .all(|i| i.class.opcode != Op::Variable
                    || i.operands.first() != Some(&Operand::StorageClass(StorageClass::Output))));
        }
    }
    let interface = |words: &[u32]| {
        let module = load_words(words).unwrap();
        module
            .types_global_values
            .iter()
            .filter(|i| {
                i.class.opcode == Op::Variable
                    && i.operands.first() == Some(&Operand::StorageClass(StorageClass::Output))
            })
            .map(|i| {
                module
                    .annotations
                    .iter()
                    .filter(|a| a.operands.first() == Some(&Operand::IdRef(i.result_id.unwrap())))
                    .map(|a| a.operands[1..].to_vec())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(interface(&direct), interface(&consumer));
    // The fragment module is compiled with the same ABI; no interpolation or
    // texture instruction is changed by selecting the vertex execution mode.
    let ps = d.shader(Stage::Ps).unwrap();
    let p = read_program(&runtime.mappings, &pages, fixture::CTX, ps.addr).unwrap();
    let mut abi = GraphicsAbi::new(
        ps.clone(),
        d.launch(Stage::Ps).unwrap(),
        d.io.col_format,
        true,
    )
    .with_io(d.io);
    assert!(compile_full(&p, &subs, &mut abi, &Default::default()).is_ok());
}

#[test]
fn held_depth_flush_without_colour_publishes_full_extent_and_clears_aliases() {
    let (maps, mut backing, _) = setup(1);
    let target = state::DepthTarget {
        z_info: 1 | (5 << 20),
        stencil_info: 0,
        depth_info: 0xc20,
        z_read_base: (fixture::TARGET >> 8) as u32,
        z_write_base: (fixture::TARGET >> 8) as u32,
        stencil_read_base: 0,
        stencil_write_base: 0,
        size: 15 | (7 << 11),
        slice: 127,
        view: 0,
        htile_base: 0,
    };
    let surface =
        opgpu_surface::resolve::depth_plane(&Tables::liverpool(RowSize::Kib2), &target).unwrap();
    assert_eq!(surface.bytes, 16384);
    let pixels: Vec<u8> = (0..8192u16).flat_map(u16::to_le_bytes).collect();
    let depth = ResidentDepth {
        aliases: maps
            .read_aliases(fixture::CTX, surface.base, surface.bytes as usize)
            .unwrap(),
        ctx: fixture::CTX,
        read_base: surface.base,
        frame: DepthFrame {
            source: None,
            result: None,
            gpu_tiled: false,
            surface,
            tiled: vec![17; 16384],
            pixels: vec![17; 16384],
            width: 128,
            height: 64,
        },
        versions: Vec::new(),
        revision: None,
        dirty: true,
    };
    let mut engine = DrawEngine::default();
    engine.held_depth = Some((depth, pixels.clone()));
    assert!(engine.needs_host_read(fixture::TARGET + 16380, 4));
    engine
        .flush_for("submit_completion", &maps, &mut backing)
        .unwrap();
    assert!(engine.held_depth.is_none());
    assert!(!engine.needs_host_read(fixture::TARGET, 16384));
    let mut tiled = vec![0; 16384];
    maps.read(&backing, fixture::CTX, fixture::TARGET, &mut tiled)
        .unwrap();
    let surface =
        opgpu_surface::resolve::depth_plane(&Tables::liverpool(RowSize::Kib2), &target).unwrap();
    let mut actual = vec![0; 16384];
    surface.levels[0]
        .layout
        .detile(&tiled, 128, 64, 1, &mut actual)
        .unwrap();
    assert_eq!(
        actual, pixels,
        "cropped consumers must not truncate the eventual publication"
    );
    assert_eq!(engine.host.target_written_bytes, 16384);
    let stores = backing.writes.len();
    engine
        .flush_for("guest_label", &maps, &mut backing)
        .unwrap();
    assert_eq!(backing.writes.len(), stores);
}

#[test]
fn sparse_mirror_initialization_clears_unknown_bytes_and_rebuilds_revoked_maps() {
    let (runtime, pages, _) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut maps = runtime.mappings;
    let mut mirror =
        Mirror::build(&maps, &pages, fixture::CTX).unwrap_or_else(|_| panic!("mirror build"));
    mirror.relocate(0x10000);
    let size = mirror.bytes.len();
    assert!(
        size > 400000,
        "reproduce the enlarged 4 KiB mirror's initial-upload regression"
    );
    let mut gpu = vec![0xa5; size + 16384];
    let apply = |gpu: &mut [u8], mirror: &Mirror, dirty: Vec<(usize, usize)>| {
        let dirty = upload_ranges(dirty, mirror.bytes.len());
        let (uploads, clears) = sparse_mirror_ranges(&mirror.bytes, &dirty);
        for &(at, n) in &clears {
            gpu[at..at + n].fill(0);
        }
        for &(at, n) in &uploads {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(&gpu[..mirror.bytes.len()], &mirror.bytes);
        (
            uploads.iter().map(|p| p.1).sum::<usize>(),
            clears.iter().map(|p| p.1).sum::<usize>(),
        )
    };
    let (uploaded, cleared) = apply(&mut gpu, &mirror, vec![(0, size)]);
    assert_eq!(
        uploaded + cleared,
        size,
        "account for every initialized byte"
    );
    assert!(
        uploaded < 400000,
        "original renderer gate remains strict: {uploaded}"
    );
    assert!(
        cleared > 400000,
        "zero metadata and placeholders never enter staging"
    );
    let mut stats = crate::mirror::MirrorStats::default();
    let dirty = mirror
        .refresh(&maps, &pages, fixture::CTX, &mut stats)
        .unwrap_or_else(|_| panic!("mirror refresh"));
    assert!(dirty.is_empty());
    let fault = size - 16384;
    gpu[fault..size].fill(0xa5); // prior GPU status and CPU launch uploads
    let (second_upload, second_clear) = apply(&mut gpu, &mirror, vec![(fault, 16384)]);
    assert_eq!((second_upload, second_clear), (0, 16384));
    assert!(uploaded + second_upload < 400000);
    eprintln!("sparse_mirror_cpu initial_bytes={size} staged_bytes={uploaded} gpu_clear_bytes={cleared} unchanged_staged_bytes={second_upload} unchanged_gpu_clear_bytes={second_clear}");
    // Revocation and relocation can turn old nonzero pointers into zeros.
    // Clearing dirty ranges must revoke those addresses on recycled GPU memory.
    maps.attr(fixture::CTX, fixture::TARGET, 16384, crate::GPU_WRITE)
        .unwrap();
    let mut dirty = mirror
        .refresh(&maps, &pages, fixture::CTX, &mut stats)
        .unwrap_or_else(|_| panic!("mirror refresh"));
    dirty.extend(mirror.relocate(0x20000));
    dirty.push((mirror.bytes.len() - 16384, 16384));
    apply(&mut gpu, &mirror, dirty);
    let mut denied = [0; 4];
    assert!(maps
        .read(&pages, fixture::CTX, fixture::TARGET, &mut denied)
        .is_err());
}

#[test]
fn sparse_mirror_shrink_and_remap_preserve_tail_bytes_and_incremental_upload_bound() {
    let (runtime, mut pages, _) =
        crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut maps = runtime.mappings;
    let high = 0x1_0003_0000;
    let shader = 0x1_0000_4000;
    maps.map(
        fixture::CTX,
        crate::Map {
            va: high,
            size: 16384,
            attr: crate::GPU_READ,
            backing: 3,
            backing_offset: 0,
        },
    )
    .unwrap();
    pages.insert(3, 0, vec![0; 16384]).unwrap();
    // Match the renderer fixture's bounded shader inputs: the vertex allocation
    // and the scalar word in the high zero page, without loading target/IB data.
    let inputs = [(shader + 512, shader + 560), (high + 88, high + 92)];
    let mut mirror = Mirror::layout(&maps, fixture::CTX).unwrap_or_else(|_| panic!("layout"));
    let mut stats = crate::mirror::MirrorStats::default();
    mirror
        .refresh_ranges(&maps, &pages, fixture::CTX, Some(&inputs), &mut stats)
        .unwrap_or_else(|_| panic!("inputs"));
    mirror.relocate(0x1234_0001_0000);
    let initial = mirror.bytes.len();
    let mut gpu = vec![0xa5; initial + 16384];
    let mut uploaded = 0;
    let mut first_upload = 0;
    let mut former_tail = 0;
    for pass in 0..3 {
        let mut dirty = if pass == 0 {
            vec![(0, initial)]
        } else {
            if pass == 1 {
                maps.unmap(fixture::CTX, high, 16384).unwrap();
                pages.write(0, 256, &0xbe820380u32.to_le_bytes()).unwrap();
            } else {
                pages.insert(4, 0, vec![0; 16384]).unwrap();
                maps.map(
                    fixture::CTX,
                    crate::Map {
                        va: high,
                        size: 16384,
                        attr: crate::GPU_READ,
                        backing: 4,
                        backing_offset: 0,
                    },
                )
                .unwrap();
                pages.write(0, 256, &0xc0010100u32.to_le_bytes()).unwrap();
            }
            let reads = if pass == 1 { &inputs[..1] } else { &inputs[..] };
            mirror
                .refresh_ranges(&maps, &pages, fixture::CTX, Some(reads), &mut stats)
                .unwrap_or_else(|_| panic!("refresh"))
        };
        dirty.extend(mirror.relocate(0x1234_0001_0000));
        let fault = mirror.bytes.len() - 16384;
        dirty.push((fault, 16384));
        let dirty = upload_ranges(dirty, mirror.bytes.len());
        let (uploads, clears) = sparse_mirror_ranges(&mirror.bytes, &dirty);
        let staged = uploads.iter().map(|p| p.1).sum::<usize>();
        let cleared = clears.iter().map(|p| p.1).sum::<usize>();
        for &(at, n) in &clears {
            gpu[at..at + n].fill(0);
        }
        for &(at, n) in &uploads {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(
            &gpu[..mirror.bytes.len()],
            &mirror.bytes,
            "complete device bytes pass={pass}"
        );
        if pass == 2 {
            assert_eq!(
                &gpu[former_tail + 88..former_tail + 92],
                &[0; 4],
                "remapped guest page inherited launch SGPRs"
            );
        }
        uploaded += staged;
        if pass == 0 {
            first_upload = uploaded;
        }
        eprintln!("sparse_remap_cpu pass={pass} mirror_bytes={} staged_bytes={staged} clear_bytes={cleared} total_uploaded={uploaded} first_upload={first_upload}",mirror.bytes.len());
        former_tail = fault;
        // Exact poison from the Metal regression: PS launch SGPR2 at tail+88.
        gpu[fault + 88..fault + 92].copy_from_slice(&0x11223344u32.to_le_bytes());
    }
    assert!(
        uploaded < first_upload * 2,
        "original reused-heap bound: uploaded={uploaded} first_upload={first_upload}"
    );
    assert!(uploaded < 400000, "original resident submit upload bound");
}

#[test]
fn host_fetch_guard_includes_held_depth_without_resident_colour() {
    let (_, _, resident) = setup(1);
    let (_, _, mut draws) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
    let mut d = draws.pop().unwrap();
    let mut engine = DrawEngine::default();
    // State left by a refused consumer after a deferred depth handoff.
    engine.held_depth = Some((
        ResidentDepth {
            ctx: fixture::CTX,
            read_base: 0x800000,
            frame: DepthFrame {
                source: None,
                result: None,
                gpu_tiled: false,
                surface: resident.surface,
                tiled: vec![],
                pixels: vec![],
                width: 64,
                height: 64,
            },
            versions: vec![],
            revision: None,
            aliases: vec![(0x800000, 0x802000)],
            dirty: true,
        },
        vec![],
    ));
    assert!(engine.resident.is_none());
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x800100,
        max_size: 3,
    };
    d.draw.count = 3;
    d.draw.index_type = 0;
    assert!(engine.needs_draw_host_read(&d));
    d.draw.kind = DrawKind::Index2 {
        index_addr: 0x802000,
        max_size: 3,
    };
    assert!(!engine.needs_draw_host_read(&d));
    d.draw.kind = DrawKind::Auto;
    d.shaders[0].addr = 0x800100;
    assert!(engine.needs_draw_host_read(&d));
    engine.held_depth = None;
    assert!(!engine.needs_draw_host_read(&d));
}

#[test]
fn three_gib_ring_selections_keep_metadata_slots_and_only_upload_differing_pages() {
    use crate::mirror::{MirrorStats, PAGE};
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(
        1,
        crate::Map {
            va: 0,
            size: 3 * 1024 * 1024 * 1024,
            attr: crate::GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let (a, b, common) = (20 * PAGE as u64, 200 * PAGE as u64, 100 * PAGE as u64);
    let mut backing = PageImages::default();
    for (va, value) in [(a, 17), (b, 53), (common, 91)] {
        backing.insert(1, va, vec![value; PAGE]).unwrap();
    }
    let mut cache = None;
    let mut stats = MirrorStats::default();
    let mut gpu = Vec::new();
    let mut common_slot = None;
    let mut rotating_slots = std::collections::BTreeMap::new();
    let mut staged = 0;
    let mut transfers = 0;
    let (mut cold_refresh_us, mut warm_refresh_us) = (0, 0);
    let offset = |m: &Mirror, va| {
        let mut bases = [None; crate::buffer_ranges::SLOTS];
        bases[0] = Some(va);
        let words = m.buffer_table(&bases, &[]);
        u64::from(words[4]) | (u64::from(words[5]) << 32)
    };
    for pass in 0..33 {
        let rotating = if pass % 2 == 0 { a } else { b };
        let ranges = [(rotating, rotating + 4), (common, common + 4)];
        let before = stats.refreshed_bytes;
        let start = std::time::Instant::now();
        let mut dirty = Mirror::refresh_cached(
            &mut cache,
            &maps,
            &backing,
            1,
            Some(&ranges),
            &mut stats,
            None,
        )
        .unwrap_or_else(|_| panic!("draw {pass}"));
        let elapsed = start.elapsed().as_micros();
        if pass == 0 {
            cold_refresh_us = elapsed;
        } else {
            warm_refresh_us += elapsed;
        }
        let mirror = cache.as_mut().unwrap();
        dirty.extend(mirror.relocate(0x10000000));
        assert_eq!(
            stats.rebuilds, 1,
            "ring allocation must never rebuild metadata"
        );
        assert_eq!(
            mirror.copied_bytes,
            if pass == 0 { 2 * PAGE } else { 3 * PAGE }
        );
        let stable = offset(mirror, common);
        let recycled = offset(mirror, rotating);
        assert_eq!(*common_slot.get_or_insert(stable), stable);
        assert_eq!(
            *rotating_slots.entry(rotating).or_insert(recycled),
            recycled
        );
        let dirty = upload_ranges(dirty, mirror.bytes.len());
        let (uploads, clears) = sparse_mirror_ranges(&mirror.bytes, &dirty);
        gpu.resize(mirror.bytes.len(), 0xa5);
        for &(at, n) in &clears {
            gpu[at..at + n].fill(0);
        }
        for &(at, n) in &uploads {
            gpu[at..at + n].copy_from_slice(&mirror.bytes[at..at + n]);
        }
        assert_eq!(gpu, mirror.bytes, "complete simulated heap draw={pass}");
        if pass != 0 {
            assert!(clears.is_empty());
            assert_eq!(
                uploads.len(),
                if pass == 1 { 2 } else { 0 },
                "cache misses alone upload payload and L2"
            );
            assert_eq!(
                uploads.iter().map(|p| p.1).sum::<usize>(),
                if pass == 1 { PAGE + 8 } else { 0 }
            );
            assert_eq!(
                stats.refreshed_bytes - before,
                if pass == 1 { PAGE as u64 } else { 0 },
                "re-entering cached pages retains loaded generations"
            );
            assert!(uploads
                .iter()
                .all(|&(at, n)| at + n <= stable as usize || at >= stable as usize + PAGE));
            transfers += uploads.len();
            staged += uploads.iter().map(|p| p.1).sum::<usize>();
        }
        if pass == 8 {
            // Exercise the same cache helper used by the draw path. Wide
            // admission must not evict slots, invalidate versions or lose the
            // heap's trusted upload baseline, even on repeated refusals.
            let pointer = mirror.bytes.as_ptr();
            for _ in 0..3 {
                assert!(matches!(
                    Mirror::refresh_cached(&mut cache, &maps, &backing, 1, None, &mut stats, None),
                    Err(DrawError::Skip("skipped_shader_mirror_budget"))
                ));
                assert_eq!(cache.as_ref().unwrap().bytes.as_ptr(), pointer);
                assert_eq!(cache.as_ref().unwrap().bytes, gpu);
            }
            let dirty = Mirror::refresh_cached(
                &mut cache,
                &maps,
                &backing,
                1,
                Some(&ranges),
                &mut stats,
                None,
            )
            .unwrap_or_else(|_| panic!("resume cache"));
            assert!(
                dirty.is_empty(),
                "resuming the refused cache must upload nothing"
            );
        }
    }
    assert_eq!(transfers, 2);
    assert_eq!(staged, PAGE + 8);
    assert_eq!(stats.rebuilds, 1);
    assert_eq!(stats.residency_entered_pages, 3);
    assert_eq!(stats.residency_left_pages, 0);
    assert!(
        stats.residency_checked_pages <= 70,
        "each bounded admission checks only its two selected pages"
    );
    eprintln!("ring_residency_cpu draws=33 metadata_rebuilds=1 warm_uploads={transfers} warm_upload_bytes={staged} cold_refresh_us={cold_refresh_us} warm_refresh_us={warm_refresh_us}");
}

#[test]
fn residency_growth_invalidates_former_launch_tail_without_metadata_rebuild() {
    use crate::mirror::{MirrorStats, PAGE};
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(
        1,
        crate::Map {
            va: 0,
            size: 8 * PAGE as u64,
            attr: crate::GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let mut pages = PageImages::default();
    pages.insert(1, 0, vec![0; 8 * PAGE]).unwrap();
    let mut cache = None;
    let mut stats = MirrorStats::default();
    Mirror::refresh_cached(
        &mut cache,
        &maps,
        &pages,
        1,
        Some(&[(0, 4)]),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("initial"));
    let m = cache.as_mut().unwrap();
    m.relocate(0x10000000);
    let former_tail = m.bytes.len() - 16384;
    let mut gpu = m.bytes.clone();
    gpu[former_tail..].fill(0xa5);
    let dirty = Mirror::refresh_cached(
        &mut cache,
        &maps,
        &pages,
        1,
        Some(&[(0, 5 * PAGE as u64)]),
        &mut stats,
        None,
    )
    .unwrap_or_else(|_| panic!("grow resident slots"));
    let m = cache.as_ref().unwrap();
    assert!(m.bytes.len() - 16384 > former_tail);
    assert_eq!(stats.rebuilds, 1);
    let dirty = upload_ranges(dirty, m.bytes.len());
    let (uploads, clears) = sparse_mirror_ranges(&m.bytes, &dirty);
    gpu.resize(m.bytes.len(), 0xa5);
    for (at, n) in clears {
        gpu[at..at + n].fill(0);
    }
    for (at, n) in uploads {
        gpu[at..at + n].copy_from_slice(&m.bytes[at..at + n]);
    }
    assert_eq!(gpu, m.bytes);
}
