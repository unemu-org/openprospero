// SPDX-License-Identifier: BSD-2-Clause
//! E1 authored faithful/resident differential tests. No private capture required.
use super::*;
use opgpu_runtime::draw::{DrawEngine, GpuMode};

struct Points {
    pages: LabelPages,
    spans: Vec<(u32, u64, usize)>,
    bytes: Vec<Vec<Vec<u8>>>,
    events: Vec<Event>,
    labels: Vec<Vec<u8>>,
    maps: Vec<(u32, u64, u64, u32, u64)>,
}
impl Points {
    fn snapshot(&self) -> Vec<Vec<u8>> {
        self.spans
            .iter()
            .map(|&(id, off, len)| {
                let mut out = vec![0; len];
                self.pages.read(id, off, &mut out).unwrap();
                out
            })
            .collect()
    }
}
impl Sink for Points {
    fn event(&mut self, event: Event) {
        if let Event::Label { ctx, va, width, .. } = &event {
            // Labels occupy the authored fixture's label allocation. Compare
            // the exact release word during the callback, even with lazy CB/DB.
            let mut word = vec![0; *width as usize];
            let &(_, base, _, id, offset) = self
                .maps
                .iter()
                .find(|&&(c, base, size, _, _)| {
                    c == *ctx && *va >= base && va.saturating_add(u64::from(*width)) <= base + size
                })
                .expect("mapped label");
            self.pages.read(id, offset + va - base, &mut word).unwrap();
            self.labels.push(word);
        }
        self.events.push(event);
    }
    fn log(&mut self, log: Log) {
        if matches!(
            log.action,
            "dma_data" | "load_const_ram" | "dump_const_ram" | "wait_reg_mem"
        ) {
            self.bytes.push(self.snapshot());
        }
    }
}
struct ResultMode {
    runtime: Runtime,
    pages: LabelPages,
    output: Points,
    error: Option<opgpu_runtime::Fault>,
}
fn replay_mode(dump: &Dump, mode: GpuMode) -> ResultMode {
    let mut runtime = Runtime::default();
    let mut engine = DrawEngine::default();
    engine.mode = mode;
    runtime.lane.draws = Some(engine);
    let mut pages = LabelPages(Default::default());
    let mut output = Points {
        pages: pages.clone(),
        spans: dump
            .records
            .iter()
            .filter_map(|r| match r {
                Record::Page { id, offset, bytes } => Some((*id, *offset, bytes.len())),
                _ => None,
            })
            .collect(),
        bytes: vec![],
        events: vec![],
        labels: vec![],
        maps: dump
            .records
            .iter()
            .filter_map(|r| {
                let Record::Message(b) = r else { return None };
                if b.len() != 52 || u16::from_le_bytes(b[6..8].try_into().unwrap()) != 0x20 {
                    return None;
                }
                Some((
                    u32::from_le_bytes(b[16..20].try_into().unwrap()),
                    u64::from_le_bytes(b[20..28].try_into().unwrap()),
                    u64::from_le_bytes(b[28..36].try_into().unwrap()),
                    u32::from_le_bytes(b[40..44].try_into().unwrap()),
                    u64::from_le_bytes(b[44..52].try_into().unwrap()),
                ))
            })
            .collect(),
    };
    let mut error = None;
    for record in &dump.records {
        match record {
            Record::Page { id, offset, bytes } => pages
                .0
                .borrow_mut()
                .insert(*id, *offset, bytes.clone())
                .unwrap(),
            Record::Message(bytes) => {
                if let Err(e) =
                    dump::execute_message(&mut runtime, &mut pages, bytes, &mut Time, &mut output)
                {
                    error = Some(e);
                    break;
                }
            }
            Record::Expected(_) => (),
        }
    }
    ResultMode {
        runtime,
        pages,
        output,
        error,
    }
}
fn capture(result: &mut ResultMode) {
    result
        .runtime
        .lane
        .draws
        .as_mut()
        .unwrap()
        .flush_for(
            "byte_capture",
            &result.runtime.device.mappings,
            &mut result.pages,
        )
        .unwrap();
    result.output.bytes.push(result.output.snapshot());
}

const REFUSED_INDEX_VA: u64 = 0x1_0090_0000;
fn refused_index_packet() -> Vec<u32> {
    vec![
        pkt3(opcode::INDEX_TYPE, 0, false),
        1,
        pkt3(opcode::DRAW_INDEX_2, 4, false),
        2, // mapped indices exist, but max_size cannot admit count=3
        REFUSED_INDEX_VA as u32,
        (REFUSED_INDEX_VA >> 32) as u32,
        3,
        0,
    ]
}
fn refused_after_label_fixture(kind: u8) -> Dump {
    let mut dump = match kind {
        0 => setup_depth_fixture(0x76, false),
        1 => d32_only_fixture(0x76),
        2 => d32s8(0x00700777),
        3 => {
            let mut dump = htile_fixture(true, false);
            inject_setup_context(&mut dump, &[(reg::CB_TARGET_MASK, 0)]);
            dump
        }
        _ => resident_texture_feedback_fixture(),
    };
    inject_setup_context(
        &mut dump,
        &[
            (reg::VGT_INDX_OFFSET, 0),
            (reg::VGT_MULTI_PRIM_IB_RESET_EN, 0),
        ],
    );
    if kind == 4 {
        // The refused consumer plans native forwarding and pins the producer's
        // version before index admission. It must release those pins on exit.
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap();
            let mut refused = refused_index_packet();
            refused.extend(refused_index_packet());
            words.splice(at..at + 3, refused);
        });
        label_after_first_draw(&mut dump, |_| {});
    } else {
        label_after_first_draw(&mut dump, |extra| {
            extra.extend(refused_index_packet());
            extra.extend(refused_index_packet());
        });
    }
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: REFUSED_INDEX_VA,
            size: 4096,
            attr: opgpu_runtime::GPU_READ,
            backing: 19,
            backing_offset: 0,
        },
        2,
    )));
    let mut indices = vec![0; 4096];
    indices[..12].copy_from_slice(&to_bytes(&[0, 1, 2]));
    dump.records.push(Record::Page {
        id: 19,
        offset: 0,
        bytes: indices,
    });
    dump.records.push(submit);
    dump
}

#[test]
fn resident_review5_refusal_fixtures_have_disjoint_mapped_indices_and_compile() {
    for kind in 0..5 {
        let dump = refused_after_label_fixture(kind);
        let (runtime, pages, states) = rectangle_capture_states(&dump);
        assert_eq!(states.len(), 3);
        let ctx = 2;
        let indices = runtime
            .device
            .mappings
            .read_segments(ctx, REFUSED_INDEX_VA, 12)
            .unwrap();
        assert_eq!(indices, vec![(19, 0, 12)]);
        let mut bytes = [0; 12];
        runtime
            .device
            .mappings
            .read(&pages, ctx, REFUSED_INDEX_VA, &mut bytes)
            .unwrap();
        assert_eq!(bytes.as_slice(), to_bytes(&[0, 1, 2]));
        for d in &states[1..] {
            assert_eq!(d.draw.count, 3);
            assert!(matches!(
                d.draw.kind,
                opgpu_drawstate::state::DrawKind::Index2 {
                    index_addr: REFUSED_INDEX_VA,
                    max_size: 2
                }
            ));
            assert!(d.restart_index.is_none());
        }
        for (regs, packets, packet) in rectangle_capture_snapshots(&dump).2 {
            assert_eq!(DrawEngine::state_refusal(&regs, &packets, packet), None);
        }
        compile_frame(dump);
    }
}

#[test]
#[ignore = "requires Mac Vulkan; refused admission preserves completed Z/S8/HTILE/colour and releases texture planning pins before publication or eviction"]
fn gpu_resident_review5_refused_admission_materializes_completed_versions() {
    for kind in 0..5 {
        for evict in [false, true] {
            let dump = refused_after_label_fixture(kind);
            let mut faithful = replay_mode(&dump, GpuMode::Faithful);
            let mut resident = replay_mode(&dump, GpuMode::Resident);
            for result in [&faithful, &resident] {
                assert!(result.error.is_none(), "kind={kind}: {:?}", result.error);
                let engine = result.runtime.lane.draws.as_ref().unwrap();
                assert_eq!(engine.executed, 1);
                assert_eq!(engine.refusals.get("skipped_index_extent"), Some(&2));
                assert_eq!(engine.feedback_retries, 0);
            }
            let engine = resident.runtime.lane.draws.as_ref().unwrap();
            assert!(engine.resident_stats.publications_avoided > 0);
            assert!(engine.resident_stats.hits >= 2);
            assert!(engine.resident_stats.bytes > 0);
            if evict {
                resident
                    .runtime
                    .lane
                    .draws
                    .as_mut()
                    .unwrap()
                    .resident_budget_bytes = Some(0);
                resident
                    .runtime
                    .lane
                    .draws
                    .as_mut()
                    .unwrap()
                    .flush_for(
                        "submit_completion",
                        &resident.runtime.device.mappings,
                        &mut resident.pages,
                    )
                    .unwrap();
                assert!(
                    resident
                        .runtime
                        .lane
                        .draws
                        .as_ref()
                        .unwrap()
                        .resident_stats
                        .evictions
                        > 0
                );
            }
            capture(&mut faithful);
            capture(&mut resident);
            assert_eq!(resident.output.bytes, faithful.output.bytes, "kind={kind}");
            assert_eq!(resident.output.events, faithful.output.events);
            assert_eq!(resident.output.labels, faithful.output.labels);
            assert_eq!(resident.runtime.last_summary, faithful.runtime.last_summary);
            assert_eq!(resident.runtime.lane.draws.as_ref().unwrap().resident_stats.bytes, 0,
                "publication must retire every native allocation, including planned texture sources");

            let memory = resident.output.snapshot();
            if (1..=3).contains(&kind) {
                let (_, _, states) = rectangle_capture_states(&dump);
                let target = states[0].depth.target.unwrap();
                let z = opgpu_surface::resolve::depth_plane(
                    &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                    &target,
                )
                .unwrap();
                let at = z.levels[0].layout.offset(8, 55, 0) as usize;
                assert_eq!(
                    &allocation(&dump, &memory, 4)[at..at + 4],
                    &0.5f32.to_le_bytes()
                );
                if kind >= 2 {
                    let s = opgpu_surface::resolve::stencil_plane(
                        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                        &target,
                    )
                    .unwrap();
                    assert_eq!(
                        allocation(&dump, &memory, 5)[s.levels[0].layout.offset(8, 55, 0) as usize],
                        42
                    );
                }
                if kind == 3 {
                    assert_metadata(&dump, &memory, HTILE_EXPANDED);
                }
            }
        }
    }
}
#[test]
#[ignore = "requires Mac Vulkan; E1 faithful/resident bytes at CP reads, capture, labels/events and fault prefixes"]
fn gpu_resident_materialization_and_fault_prefix_differential() {
    let mut cases = vec![
        fixture::fixture(),
        setup_depth_fixture(6 | (7 << 4), true),
        two_draws(false, false),
        two_draws(true, true),
        labels_and_submit_end(),
        metadata_copy(false),
        metadata_copy(true),
        metadata_alias_read_tags(),
        depth_texture_read(),
        depth_handoff_fixture(false, false),
    ];
    cases.extend(fault_prefix_from(htile_fixture(true, false)));
    cases.extend(nonwriting_fault_prefix(true));
    for (index, fixture) in cases.into_iter().enumerate() {
        let mut faithful = replay_mode(&fixture, GpuMode::Faithful);
        let mut resident = replay_mode(&fixture, GpuMode::Resident);
        assert_eq!(resident.error, faithful.error, "case={index}");
        capture(&mut faithful);
        capture(&mut resident);
        assert_eq!(
            resident.output.events, faithful.output.events,
            "case={index}"
        );
        assert_eq!(
            resident.output.labels, faithful.output.labels,
            "case={index}"
        );
        assert_eq!(resident.output.bytes, faithful.output.bytes, "case={index}");
        assert_eq!(
            resident.runtime.last_summary, faithful.runtime.last_summary,
            "case={index}"
        );
    }
}
#[test]
#[ignore = "requires Mac Vulkan; E1 attachment texture aliases use private GPU conversions with no RAM publication"]
fn gpu_resident_attachment_texture_differential() {
    for fixture in [
        resident_texture_feedback_fixture(),
        setup_rgba_feedback_fixture(),
    ] {
        let mut faithful = replay_mode(&fixture, GpuMode::Faithful);
        let mut resident = replay_mode(&fixture, GpuMode::Resident);
        assert!(faithful.error.is_none());
        assert!(resident.error.is_none());
        let engine = resident.runtime.lane.draws.as_ref().unwrap();
        assert!(engine.resident_stats.publications_avoided > 0);
        assert_eq!(engine.feedback_retries, 0);
        assert_eq!(
            engine
                .resident_stats
                .materializations
                .get("shader_feedback"),
            None
        );
        capture(&mut faithful);
        capture(&mut resident);
        assert_eq!(resident.output.bytes, faithful.output.bytes);
        assert_eq!(resident.output.events, faithful.output.events);
    }
}
#[test]
#[ignore = "requires Mac Vulkan; E1 versions survive submits, detect CPU writes and materialize before flip"]
fn gpu_resident_cross_submit_cpu_invalidation_and_flip() {
    let fixture = fixture::fixture();
    let mut result = replay_mode(&fixture, GpuMode::Resident);
    assert!(result.error.is_none());
    let initial = result.output.snapshot();
    let target = result.output.spans.iter().position(|s| s.0 == 2).unwrap();
    assert!(initial[target].iter().all(|v| *v == 17));
    let Record::Message(submit) = fixture.records.last().unwrap() else {
        panic!("submit")
    };
    dump::execute_message(
        &mut result.runtime,
        &mut result.pages,
        submit,
        &mut Time,
        &mut result.output,
    )
    .unwrap();
    assert!(
        result
            .runtime
            .lane
            .draws
            .as_ref()
            .unwrap()
            .resident_stats
            .hits
            > 0
    );
    result
        .runtime
        .device
        .mappings
        .write(&mut result.pages, 2, fixture::TARGET, &vec![73; 16384])
        .unwrap();
    dump::execute_message(
        &mut result.runtime,
        &mut result.pages,
        submit,
        &mut Time,
        &mut result.output,
    )
    .unwrap();
    assert!(
        result
            .runtime
            .lane
            .draws
            .as_ref()
            .unwrap()
            .resident_stats
            .invalidations
            > 0
    );
    result
        .runtime
        .register(
            2,
            opgpu_runtime::display::Registration {
                videoout: 0,
                index: 0,
                va: fixture::TARGET,
                width: 64,
                height: 64,
                pitch: 64,
                format: 0x80000000,
                tiling: 0,
            },
        )
        .unwrap();
    result
        .runtime
        .flip(
            2,
            opgpu_runtime::display::Flip {
                videoout: 0,
                index: 0,
                mode: 3,
                argument: 7,
                submit_id: 1,
                labels: None,
            },
            &mut result.pages,
            &mut Time,
            &mut result.output,
        )
        .unwrap();
    let mut changed_fixture = fixture::fixture();
    for record in &mut changed_fixture.records {
        if let Record::Page { id: 2, bytes, .. } = record {
            bytes.fill(73);
        }
    }
    let faithful = replay_mode(&changed_fixture, GpuMode::Faithful);
    assert_eq!(
        result.output.snapshot()[target],
        faithful.output.snapshot()[target]
    );
    assert_eq!(
        result
            .runtime
            .lane
            .draws
            .as_ref()
            .unwrap()
            .resident_stats
            .bytes,
        0
    );
}

#[test]
#[ignore = "requires Mac Vulkan; E1 capacity eviction publishes before retiring the final owner"]
fn gpu_resident_eviction_publishes_first() {
    let fixture = fixture::fixture();
    let mut faithful = replay_mode(&fixture, GpuMode::Faithful);
    let mut resident = replay_mode(&fixture, GpuMode::Resident);
    resident
        .runtime
        .lane
        .draws
        .as_mut()
        .unwrap()
        .resident_budget_bytes = Some(1);
    let Record::Message(submit) = fixture.records.last().unwrap() else {
        panic!("submit")
    };
    dump::execute_message(
        &mut resident.runtime,
        &mut resident.pages,
        submit,
        &mut Time,
        &mut resident.output,
    )
    .unwrap();
    let stats = &resident.runtime.lane.draws.as_ref().unwrap().resident_stats;
    assert!(stats.evictions > 0);
    assert_eq!(stats.bytes, 0);
    capture(&mut faithful);
    assert_eq!(resident.output.snapshot(), faithful.output.snapshot());
}

#[test]
#[ignore = "requires Mac imported shared RAM; E1 GPU publication of colour, independent Z/S planes, and HTILE word merge"]
fn gpu_resident_imported_planes_differential() {
    require_host_import();
    for fixture in [
        two_draws(true, true),
        metadata_copy(true),
        labels_and_submit_end(),
        resident_texture_feedback_fixture(),
        setup_rgba_feedback_fixture(),
    ] {
        compare_imported(&fixture, false);
    }
}

fn require_host_import() {
    let probe = opgpu_vulkan::Vk::new().unwrap();
    assert!(probe
        .host_import_probe()
        .unwrap()
        .contains("supported=true"));
}

fn compare_imported(fixture: &Dump, require_native_reload: bool) -> Vec<Vec<u8>> {
    let mut results = Vec::new();
    for mode in [GpuMode::Faithful, GpuMode::Resident] {
        let regions: Vec<_> = fixture
            .records
            .iter()
            .filter_map(|r| match r {
                Record::Page { id, offset, bytes } => Some((*id, *offset, bytes.clone())),
                _ => None,
            })
            .collect();
        let mut pages = shared_ram::SharedRam::new(&regions, 64 * 1024 * 1024).unwrap();
        let mut engine = DrawEngine::default();
        engine.mode = mode;
        let mut runtime = Runtime::default();
        runtime.lane.draws = Some(engine);
        let mut output = Output::default();
        for record in &fixture.records {
            if let Record::Message(bytes) = record {
                dump::execute_message(&mut runtime, &mut pages, bytes, &mut Time, &mut output)
                    .unwrap();
            }
        }
        runtime
            .lane
            .draws
            .as_mut()
            .unwrap()
            .flush_for("byte_capture", &runtime.device.mappings, &mut pages)
            .unwrap();
        let stats = runtime.lane.draws.as_ref().unwrap().host_import_stats();
        if require_native_reload && mode == GpuMode::Resident {
            let stats = &runtime.lane.draws.as_ref().unwrap().resident_stats;
            assert!(stats.publications_avoided > 0);
            assert!(
                stats.hits > 0,
                "must exercise the native-backed second draw"
            );
        }
        assert!(
            stats.published_bytes > 0,
            "native outputs must use imported GPU publication"
        );
        let bytes: Vec<_> = regions
            .iter()
            .map(|(id, offset, original)| {
                let mut bytes = vec![0; original.len()];
                pages.read(*id, *offset, &mut bytes).unwrap();
                bytes
            })
            .collect();
        results.push((bytes, output.events, runtime.last_summary));
    }
    assert_eq!(results[0], results[1]);
    results.remove(0).0
}

fn label_after_first_draw(dump: &mut Dump, suffix: impl FnOnce(&mut Vec<u32>)) {
    edit_fixture_ib(dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let mut extra = vec![
            pkt3(opcode::WRITE_DATA, 3, false),
            5 << 8,
            (0x1_0000_a000u64 + 8) as u32,
            ((0x1_0000_a000u64 + 8) >> 32) as u32,
            0x7733,
        ];
        suffix(&mut extra);
        words.splice(at + 3..at + 3, extra);
    });
}
fn native_depth_reload_fixture(htile: bool) -> Dump {
    let mut dump = if htile {
        htile_fixture(true, false)
    } else {
        d32s8(0x00700777)
    };
    label_after_first_draw(&mut dump, |extra| {
        context(extra, reg::PA_CL_VPORT_ZSCALE, 0.25f32.to_bits());
        context(extra, reg::PA_CL_VPORT_ZOFFSET, 0.625f32.to_bits());
        extra.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    });
    dump
}

fn native_depth_byte_consumer_fixture(htile: bool, consumer: u8) -> Dump {
    let mut dump = native_depth_reload_fixture(htile);
    let (_, _, states) = rectangle_capture_states(&dump);
    let z = opgpu_surface::resolve::depth_plane(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        &states[0].depth.target.unwrap(),
    )
    .unwrap();
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let packet = match consumer {
            opcode::WAIT_REG_MEM => {
                let sample = z.base + z.levels[0].layout.offset(8, 55, 0);
                vec![
                    pkt3(consumer, 5, false),
                    0x13,
                    sample as u32,
                    (sample >> 32) as u32,
                    0.625f32.to_bits(),
                    !0,
                    0,
                ]
            }
            opcode::DMA_DATA => vec![
                pkt3(consumer, 5, false),
                0,
                z.base as u32,
                (z.base >> 32) as u32,
                COPY as u32,
                (COPY >> 32) as u32,
                z.bytes as u32,
            ],
            _ => {
                // Use a distinct selector for READ_TAGS, whose packet is DMA_DATA.
                let mut read = vec![pkt3(opcode::DMA_DATA, 5, false)];
                read.extend(read_tags_dma(if htile { HTILE_VA } else { z.base }));
                read
            }
        };
        words.splice(at..at, packet);
    });
    if consumer == opcode::DMA_DATA {
        let submit = dump.records.pop().unwrap();
        dump.records.push(Record::Message(dump::map_message(
            2,
            &opgpu_runtime::Map {
                va: COPY,
                size: z.bytes,
                attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                backing: 7,
                backing_offset: 0,
            },
            2,
        )));
        dump.records.push(Record::Page {
            id: 7,
            offset: 0,
            bytes: vec![0xa5; z.bytes as usize],
        });
        dump.records.push(submit);
    }
    dump
}

fn readonly_htile_texture_fixture(stencil_write: bool) -> Dump {
    let mut dump = depth_texture_read();
    inject_setup_context(
        &mut dump,
        &[
            // Z tests against the logical clear but never writes physical Z.
            (
                reg::DB_DEPTH_CONTROL,
                if stencil_write { 0x00700773 } else { 0x32 },
            ),
            (reg::DB_RENDER_CONTROL, 0),
        ],
    );
    label_after_first_draw(&mut dump, |_| {});
    dump
}

fn readonly_htile_reload_fixture() -> Dump {
    let mut dump = htile_fixture(true, false);
    inject_setup_context(
        &mut dump,
        &[(reg::DB_DEPTH_CONTROL, 0x32), (reg::CB_TARGET_MASK, 0)],
    );
    label_after_first_draw(&mut dump, |extra| {
        context(extra, reg::DB_DEPTH_CLEAR, 0.125f32.to_bits());
        context(extra, reg::CB_TARGET_MASK, 15);
        extra.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    });
    dump
}
fn clear_depth_test_fixture() -> Dump {
    let mut dump = htile_fixture(true, false);
    // Fragment Z=.5 passes logical clear=.75, but fails physical Z=.25.
    inject_setup_context(&mut dump, &[(reg::DB_DEPTH_CONTROL, 0x00700737)]);
    dump
}
fn cropped_clear_reload_fixture() -> Dump {
    let mut dump = two_draws(true, false);
    label_after_first_draw(&mut dump, |_| {});
    dump
}
const SWITCH_Z: u64 = 0x1_0060_0000;
const SWITCH_PLANE_ALIAS: u64 = 0x1_0070_0000;
fn depth_plane_switch_fixture(stencil: bool, alias: bool) -> Dump {
    let mut dump = if stencil {
        d32s8(0x00700777)
    } else {
        htile_fixture(true, false)
    };
    let (_, _, states) = rectangle_capture_states(&dump);
    let target = states[0].depth.target.unwrap();
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let z = opgpu_surface::resolve::depth_plane(&tables, &target).unwrap();
    let s = opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap();
    // Only the second draw can write colour, making stale LOADs observable.
    inject_setup_context(&mut dump, &[(reg::CB_TARGET_MASK, 0)]);
    label_after_first_draw(&mut dump, |extra| {
        context(extra, reg::DB_Z_READ_BASE, (SWITCH_Z >> 8) as u32);
        context(extra, reg::DB_Z_WRITE_BASE, (SWITCH_Z >> 8) as u32);
        context(extra, reg::CB_TARGET_MASK, 15);
        if stencil {
            // EQUAL 42 sees the first draw's REPLACE, rather than initial S=7.
            context(extra, reg::DB_DEPTH_CONTROL, 0x00200277);
            if alias {
                context(
                    extra,
                    reg::DB_STENCIL_READ_BASE,
                    (SWITCH_PLANE_ALIAS >> 8) as u32,
                );
                context(
                    extra,
                    reg::DB_STENCIL_WRITE_BASE,
                    (SWITCH_PLANE_ALIAS >> 8) as u32,
                );
            }
        } else {
            // Expanded metadata must leave Z_B=.25 physical. A stale clear
            // would substitute .75 and incorrectly pass LEQUAL for Z=.5.
            context(extra, reg::DB_DEPTH_CONTROL, 0x36);
            if alias {
                context(
                    extra,
                    reg::DB_HTILE_DATA_BASE,
                    (SWITCH_PLANE_ALIAS >> 8) as u32,
                );
            }
        }
        extra.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: SWITCH_Z,
            size: z.bytes,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 8,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 8,
        offset: 0,
        bytes: 0.25f32.to_le_bytes().repeat(z.bytes as usize / 4),
    });
    if alias {
        dump.records.push(Record::Message(dump::map_message(
            2,
            &opgpu_runtime::Map {
                va: SWITCH_PLANE_ALIAS,
                size: if stencil { s.bytes } else { 16384 },
                attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                backing: if stencil { 5 } else { 6 },
                backing_offset: 0,
            },
            2,
        )));
    }
    dump.records.push(submit);
    dump
}
fn compare_at_capture(dump: &Dump) -> (ResultMode, ResultMode) {
    let mut faithful = replay_mode(dump, GpuMode::Faithful);
    let mut resident = replay_mode(dump, GpuMode::Resident);
    assert!(faithful.error.is_none(), "faithful: {:?}", faithful.error);
    assert!(resident.error.is_none(), "resident: {:?}", resident.error);
    capture(&mut faithful);
    capture(&mut resident);
    assert_eq!(resident.output.bytes, faithful.output.bytes);
    assert_eq!(resident.output.events, faithful.output.events);
    assert_eq!(resident.output.labels, faithful.output.labels);
    assert_eq!(resident.runtime.last_summary, faithful.runtime.last_summary);
    (faithful, resident)
}
// CB and DB use distinct VAs over the same physical bytes. The second draw
// switches CB to disjoint storage while preserving the DB view across a label.
fn overlapping_attachment_fixture(stencil: bool, writable: bool) -> Dump {
    let mut dump = d32s8(if stencil {
        0x00700773
    } else if writable {
        0x76
    } else {
        0x72
    });
    inject_setup_context(
        &mut dump,
        &[
            (reg::CB_COLOR0_BASE, (SWITCH_PLANE_ALIAS >> 8) as u32),
            (
                reg::DB_STENCIL_INFO,
                if stencil { 1 | (5 << 20) } else { 0 },
            ),
            (reg::DB_STENCIL_CONTROL, if writable { 3 << 4 } else { 0 }),
        ],
    );
    // Zero RGBA encodes physical Z=0 and S8=0, with no NaN depth comparisons.
    page_mut(&mut dump, 0)[256..272]
        .copy_from_slice(&to_bytes(&[0x7e000280, 0x7e020280, 0x7e040280, 0x7e060280]));
    page_mut(&mut dump, 4).copy_from_slice(&0.75f32.to_le_bytes().repeat(4096));
    if stencil {
        page_mut(&mut dump, 5).resize(16384, 7);
        for record in &mut dump.records {
            if let Record::Message(m) = record {
                if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 5u32.to_le_bytes() {
                    m[28..36].copy_from_slice(&16384u64.to_le_bytes());
                }
            }
        }
    }
    label_after_first_draw(&mut dump, |extra| {
        context(extra, reg::CB_COLOR0_BASE, (fixture::TARGET >> 8) as u32);
        // Stencil EQUAL 0 passes colour-written bytes unless the faithful
        // byte-wise merge preserves a preceding stencil REPLACE. Z LEQUAL .5
        // fails against colour's physical zero, but passes the old native Z.
        context(
            extra,
            reg::DB_DEPTH_CONTROL,
            if stencil { 0x00200273 } else { 0x36 },
        );
        context(extra, reg::DB_STENCIL_CONTROL, 0);
        context(extra, reg::DB_STENCILREFMASK, 0x00ff_ff00);
        context(extra, reg::DB_STENCILREFMASK_BF, 0x00ff_ff00);
        extra.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: SWITCH_PLANE_ALIAS,
            size: 16384,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: if stencil { 5 } else { 4 },
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(submit);
    dump
}

fn overlapping_texture_fixture() -> Dump {
    let mut dump = depth_texture_read();
    // Keep only the first attachment draw and the final texture draw.
    edit_fixture_ib(&mut dump, |words| {
        let draws: Vec<_> = words
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| (w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false)).then_some(i))
            .collect();
        assert_eq!(draws.len(), 3);
        words.drain(draws[0] + 3..draws[1] + 3);
    });
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_Z_INFO, 0x80204003), // sampled Z layout, HTILE disabled
            (reg::DB_RENDER_CONTROL, 0),
            (reg::CB_COLOR0_BASE, (SWITCH_PLANE_ALIAS >> 8) as u32),
        ],
    );
    page_mut(&mut dump, 0)[256..272]
        .copy_from_slice(&to_bytes(&[0x7e000280, 0x7e020280, 0x7e040280, 0x7e060280]));
    label_after_first_draw(&mut dump, |extra| {
        context(extra, reg::CB_COLOR0_BASE, (fixture::TARGET >> 8) as u32);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: SWITCH_PLANE_ALIAS,
            size: 16384,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 4,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(submit);
    dump
}

fn overlapping_compatible_colour_fixture() -> Dump {
    let mut dump = overlapping_attachment_fixture(false, false);
    inject_setup_context(&mut dump, &[(reg::DB_DEPTH_CONTROL, 0)]);
    // First draw retains colour alone. The second uses the same colour view
    // and adds an aliased depth LOAD, so the pre-LOAD guard must publish it.
    page_mut(&mut dump, 0)[2048..2076].copy_from_slice(&to_bytes(&[
        0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
    ]));
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let mut extra = Vec::new();
        context(
            &mut extra,
            reg::CB_COLOR0_BASE,
            (SWITCH_PLANE_ALIAS >> 8) as u32,
        );
        sh(
            &mut extra,
            reg::SPI_SHADER_PGM_LO_PS,
            ((0x1_0000_4000u64 + 2048) >> 8) as u32,
        );
        words.splice(at..at, extra);
    });
    dump
}

fn retained_htile_colour_alias_fixture() -> Dump {
    let mut dump = htile_fixture(true, false);
    inject_setup_context(&mut dump, &[(reg::CB_TARGET_MASK, 0)]);
    page_mut(&mut dump, 0)[256..272]
        .copy_from_slice(&to_bytes(&[0x7e000280, 0x7e020280, 0x7e040280, 0x7e060280]));
    // Oversized triangle covers every metadata byte through the 64x64 CB.
    // All-zero CB bytes turn the whole HTILE allocation back into a clear.
    page_mut(&mut dump, 0)[528..532].copy_from_slice(&3f32.to_le_bytes());
    page_mut(&mut dump, 0)[548..552].copy_from_slice(&3f32.to_le_bytes());
    label_after_first_draw(&mut dump, |extra| {
        context(extra, reg::DB_DEPTH_CONTROL, 0);
        context(extra, reg::DB_RENDER_CONTROL, 0);
        context(extra, reg::CB_TARGET_MASK, 15);
        context(extra, reg::CB_COLOR0_BASE, (SWITCH_PLANE_ALIAS >> 8) as u32);
        extra.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
        extra.extend([
            pkt3(opcode::WRITE_DATA, 3, false),
            5 << 8,
            (0x1_0000_a000u64 + 12) as u32,
            ((0x1_0000_a000u64 + 12) >> 32) as u32,
            0x7744,
        ]);
        context(extra, reg::CB_COLOR0_BASE, (fixture::TARGET >> 8) as u32);
        context(extra, reg::DB_DEPTH_CONTROL, 0x36);
        context(extra, reg::DB_DEPTH_CLEAR, 0.125f32.to_bits());
        extra.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: SWITCH_PLANE_ALIAS,
            size: 16384,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 6,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(submit);
    dump
}

// Keep both IBs' complete register setup so the second submit may use another
// context. Its MAPs refer to the same backing IDs, with no RAM reset in between.
fn split_alias_submits(mut dump: Dump, cross_context: bool) -> Dump {
    let mut first = Vec::new();
    let mut second = Vec::new();
    edit_fixture_ib(&mut dump, |words| {
        let draw = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let split = draw + 3 + 5; // first draw and its ordinary label
        assert_eq!(words[draw + 3], pkt3(opcode::WRITE_DATA, 3, false));
        first.extend_from_slice(&words[..split]);
        second.extend_from_slice(&words[..draw]);
        second.extend_from_slice(&words[split..]);
        *words = first.clone();
    });
    let submit = dump.records.pop().unwrap();
    let ctx: u32 = if cross_context { 3 } else { 2 };
    if cross_context {
        let aliases: Vec<_> = dump
            .records
            .iter()
            .filter_map(|r| {
                let Record::Message(m) = r else { return None };
                if m[6..8] != 0x20u16.to_le_bytes() {
                    return None;
                }
                let mut m = m.clone();
                m[16..20].copy_from_slice(&ctx.to_le_bytes());
                Some(Record::Message(m))
            })
            .collect();
        dump.records
            .push(Record::Message(dump::create_message(ctx, 1, 1)));
        dump.records.extend(aliases);
    }
    let va = 0x1_0090_0000;
    dump.records.push(Record::Message(dump::map_message(
        ctx,
        &opgpu_runtime::Map {
            va,
            size: 16384,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 9,
            backing_offset: 0,
        },
        2,
    )));
    let mut bytes = vec![0; 16384];
    bytes[..second.len() * 4].copy_from_slice(&to_bytes(&second));
    dump.records.push(Record::Page {
        id: 9,
        offset: 0,
        bytes,
    });
    dump.records.push(submit);
    dump.records.push(Record::Message(dump::submit_message(
        &opgpu_runtime::Submit {
            ctx,
            queue: 0,
            submit_id: 2,
            flip_token: 0,
            flags: 0,
            ibs: vec![opgpu_runtime::Ib {
                va,
                dwords: second.len() as u32,
                kind: 0,
            }],
        },
        4,
    )));
    dump
}

fn overlapping_attachment_sample(dump: &Dump, stencil: bool) -> (usize, usize) {
    let (_, _, states) = rectangle_capture_states(dump);
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let colour = opgpu_surface::resolve::color_target(&tables, &states[0].targets[0]).unwrap();
    let target = states[0].depth.target.unwrap();
    let plane = if stencil {
        opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap()
    } else {
        opgpu_surface::resolve::depth_plane(&tables, &target).unwrap()
    };
    // Find an interior DB sample whose physical byte is also an interior CB
    // store. Layouts need not assign the same coordinates to the same bytes.
    let layout = colour.levels[0].layout;
    let written: std::collections::BTreeSet<_> = (8..56)
        .flat_map(|y| {
            (8..y - 4).flat_map(move |x| {
                let offset = layout.offset(x, y, 0) as usize;
                offset..offset + 4
            })
        })
        .collect();
    for y in 8..56 {
        for x in 8..y - 4 {
            let offset = plane.levels[0].layout.offset(x, y, 0) as usize;
            let size = if stencil { 1 } else { 4 };
            if (offset..offset + size).all(|at| written.contains(&at)) {
                return ((y * 64 + x) as usize * 4, offset);
            }
        }
    }
    panic!("fixture must expose an overlapping covered sample")
}

#[test]
fn resident_overlapping_attachment_fixtures_admit_and_compile() {
    let htile = retained_htile_colour_alias_fixture();
    for dump in [
        htile.clone(),
        split_alias_submits(htile.clone(), false),
        split_alias_submits(htile, true),
    ] {
        assert_eq!(rectangle_capture_states(&dump).2.len(), 3);
        compile_frame(dump);
    }
    for fixture in [
        overlapping_texture_fixture(),
        overlapping_compatible_colour_fixture(),
    ] {
        for dump in [
            fixture.clone(),
            split_alias_submits(fixture.clone(), false),
            split_alias_submits(fixture, true),
        ] {
            assert_eq!(rectangle_capture_states(&dump).2.len(), 2);
            compile_frame(dump);
        }
    }
    for stencil in [false, true] {
        for writable in [false, true] {
            let dump = overlapping_attachment_fixture(stencil, writable);
            overlapping_attachment_sample(&dump, stencil);
            for dump in [
                dump.clone(),
                split_alias_submits(dump.clone(), false),
                split_alias_submits(dump, true),
            ] {
                let states = rectangle_capture_snapshots(&dump).2;
                assert_eq!(states.len(), 2);
                for (regs, packets, draw) in states {
                    assert_eq!(DrawEngine::state_refusal(&regs, &packets, draw), None);
                }
                compile_frame(dump);
            }
        }
    }
}

#[test]
#[ignore = "requires Mac Vulkan; overlapping colour/Z/S8 versions publish in faithful order across labels, submits and contexts"]
fn gpu_resident_review3_overlapping_attachment_versions() {
    for stencil in [false, true] {
        for writable in [false, true] {
            let dump = overlapping_attachment_fixture(stencil, writable);
            let (sample, _) = overlapping_attachment_sample(&dump, stencil);
            for dump in [
                dump.clone(),
                split_alias_submits(dump.clone(), false),
                split_alias_submits(dump, true),
            ] {
                let (faithful, resident) = compare_at_capture(&dump);
                assert_eq!(faithful.runtime.lane.draws.as_ref().unwrap().executed, 2);
                assert_eq!(resident.runtime.lane.draws.as_ref().unwrap().executed, 2);
                assert!(
                    resident
                        .runtime
                        .lane
                        .draws
                        .as_ref()
                        .unwrap()
                        .resident_stats
                        .materializations
                        .get("attachment_overlap")
                        .copied()
                        .unwrap_or(0)
                        > 0
                );
                let memory = faithful.output.snapshot();
                assert_eq!(
                    &allocation(&dump, &memory, 2)[sample..sample + 4],
                    if stencil && !writable {
                        &[0; 4]
                    } else {
                        &[17; 4]
                    }
                );
            }
        }
    }
}

#[test]
#[ignore = "requires Mac Vulkan; texture reads the faithful physical result of overlapping writable colour/Z versions"]
fn gpu_resident_review3_overlapping_texture_versions() {
    let dump = overlapping_texture_fixture();
    for dump in [
        dump.clone(),
        split_alias_submits(dump.clone(), false),
        split_alias_submits(dump, true),
    ] {
        let (faithful, resident) = compare_at_capture(&dump);
        assert_eq!(faithful.runtime.lane.draws.as_ref().unwrap().executed, 2);
        let engine = resident.runtime.lane.draws.as_ref().unwrap();
        assert_eq!(engine.executed, 2);
        assert_eq!(engine.textured_executed, 1);
        assert!(
            engine
                .resident_stats
                .materializations
                .get("attachment_overlap")
                .copied()
                .unwrap_or(0)
                > 0
        );
    }
}

#[test]
#[ignore = "requires Mac Vulkan; compatible colour restore publishes before a newly enabled aliased depth LOAD"]
fn gpu_resident_review3_compatible_colour_new_depth_alias() {
    let (sample, _) =
        overlapping_attachment_sample(&overlapping_attachment_fixture(false, false), false);
    let fixture = overlapping_compatible_colour_fixture();
    for dump in [
        fixture.clone(),
        split_alias_submits(fixture.clone(), false),
        split_alias_submits(fixture, true),
    ] {
        let (faithful, resident) = compare_at_capture(&dump);
        assert_eq!(resident.runtime.lane.draws.as_ref().unwrap().executed, 2);
        assert!(
            resident
                .runtime
                .lane
                .draws
                .as_ref()
                .unwrap()
                .resident_stats
                .materializations
                .get("attachment_overlap")
                .copied()
                .unwrap_or(0)
                > 0
        );
        assert_eq!(
            &allocation(&dump, &faithful.output.snapshot(), 4)[sample..sample + 4],
            &[0; 4]
        );
    }
}

#[test]
#[ignore = "requires Mac Vulkan; colour aliases retained HTILE through another VA/context before a fresh logical clear LOAD"]
fn gpu_resident_review3_retained_htile_colour_alias() {
    let dump = retained_htile_colour_alias_fixture();
    for dump in [
        dump.clone(),
        split_alias_submits(dump.clone(), false),
        split_alias_submits(dump, true),
    ] {
        let (faithful, resident) = compare_at_capture(&dump);
        assert_eq!(faithful.runtime.lane.draws.as_ref().unwrap().executed, 3);
        assert_eq!(resident.runtime.lane.draws.as_ref().unwrap().executed, 3);
        let memory = faithful.output.snapshot();
        assert_eq!(allocation(&dump, &memory, 2), &[17; 16384]);
        // The final LEQUAL draw has Z writes enabled. Even though all its
        // fragments fail against the new .125 clear, publication expands the
        // logical clear across the padded Z plane and pairs it with expanded
        // metadata. The preceding colour alias's zero words are an input state.
        assert_eq!(
            allocation(&dump, &memory, 4),
            0.125f32.to_le_bytes().repeat(256 * 256)
        );
        assert_metadata(&dump, &memory, HTILE_EXPANDED);
    }
}
fn cropped_clear_cp_read_fixture() -> Dump {
    let mut dump = cropped_clear_reload_fixture();
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let mut read = vec![pkt3(opcode::DMA_DATA, 5, false)];
        read.extend(read_tags_dma(HTILE_VA));
        words.splice(at..at, read);
    });
    dump
}
#[test]
fn resident_review_fixtures_admit_and_compile() {
    let mut fixtures = vec![
        native_depth_reload_fixture(false),
        native_depth_reload_fixture(true),
        clear_depth_test_fixture(),
        cropped_clear_reload_fixture(),
        cropped_clear_cp_read_fixture(),
        readonly_htile_texture_fixture(false),
        readonly_htile_texture_fixture(true),
        readonly_htile_reload_fixture(),
    ];
    for htile in [false, true] {
        for consumer in [opcode::WAIT_REG_MEM, opcode::DMA_DATA, 0] {
            let dump = native_depth_byte_consumer_fixture(htile, consumer);
            // CPU admission cannot satisfy a GPU-produced equality wait.
            let mut admission = dump.clone();
            if consumer == opcode::WAIT_REG_MEM {
                edit_fixture_ib(&mut admission, |words| {
                    let at = words
                        .iter()
                        .position(|&w| w == pkt3(consumer, 5, false))
                        .unwrap();
                    assert_eq!(words[at + 1], 0x13);
                    assert_eq!(words[at + 4], 0.625f32.to_bits());
                    words[at + 1] = 0x10;
                });
            }
            fixtures.push(admission);
        }
    }
    for stencil in [false, true] {
        for alias in [false, true] {
            fixtures.push(depth_plane_switch_fixture(stencil, alias));
        }
    }
    for dump in fixtures {
        for (regs, packets, draw) in rectangle_capture_snapshots(&dump).2 {
            assert_eq!(
                opgpu_runtime::draw::DrawEngine::state_refusal(&regs, &packets, draw),
                None
            );
        }
        compile_frame(dump);
    }
}

#[test]
#[ignore = "requires Mac imported shared RAM; native-backed D32/S8 and HTILE publish independent planes before WAIT/DMA/READ_TAGS"]
fn gpu_resident_review2_imported_native_depth_byte_consumers() {
    require_host_import();
    for htile in [false, true] {
        // Derive layouts before adding the GPU-produced equality wait: the CPU
        // state walker skips draws and cannot satisfy that wait. Both GPU replays
        // below still execute the original Equal packet with the .625 reference.
        let (_, _, states) = rectangle_capture_states(&native_depth_reload_fixture(htile));
        let target = states[0].depth.target.unwrap();
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let z = opgpu_surface::resolve::depth_plane(&tables, &target).unwrap();
        let s = opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap();
        for consumer in [opcode::WAIT_REG_MEM, opcode::DMA_DATA, 0] {
            let dump = native_depth_byte_consumer_fixture(htile, consumer);
            let memory = compare_imported(&dump, true);
            let at = z.levels[0].layout.offset(8, 55, 0) as usize;
            assert_eq!(
                &allocation(&dump, &memory, 4)[at..at + 4],
                &0.625f32.to_le_bytes()
            );
            let at = s.levels[0].layout.offset(8, 55, 0) as usize;
            assert_eq!(allocation(&dump, &memory, 5)[at], 42);
            if htile {
                assert_metadata(&dump, &memory, HTILE_EXPANDED);
            }
            if consumer == opcode::DMA_DATA {
                assert_eq!(allocation(&dump, &memory, 7), allocation(&dump, &memory, 4));
            }
        }
    }
}

#[test]
#[ignore = "requires Mac Vulkan; read-only logical HTILE clear must sample physical Z bytes"]
fn gpu_resident_review2_readonly_htile_texture() {
    for stencil_write in [false, true] {
        let dump = readonly_htile_texture_fixture(stencil_write);
        let (faithful, _) = compare_at_capture(&dump);
        let memory = faithful.output.snapshot();
        assert_eq!(
            allocation(&dump, &memory, 4),
            0.25f32.to_le_bytes().repeat(256 * 256)
        );
        assert_metadata(&dump, &memory, (0x2fffu32 << 4) | (0x2fff << 18));
        // clear_draw's inherited scissor is [16,48) on both axes. Sample an
        // interior fragment; (8,55) is outside it and must retain the CB baseline.
        // D32 samples into red, with zero G/B and A=1; CB stores BGRA bytes.
        let at = (40 * 64 + 24) * 4;
        assert_eq!(&allocation(&dump, &memory, 2)[at..at + 4], &[0, 0, 64, 255]);
        let outside = (55 * 64 + 8) * 4;
        assert_eq!(
            &allocation(&dump, &memory, 2)[outside..outside + 4],
            &[17; 4]
        );
    }
}

#[test]
#[ignore = "requires Mac Vulkan; read-only HTILE attachment reload uses the current clear register"]
fn gpu_resident_review2_readonly_htile_reload() {
    let dump = readonly_htile_reload_fixture();
    let (faithful, _) = compare_at_capture(&dump);
    let memory = faithful.output.snapshot();
    let at = (55 * 64 + 8) * 4;
    assert_eq!(&allocation(&dump, &memory, 2)[at..at + 4], &[17; 4]);
    assert_eq!(
        allocation(&dump, &memory, 4),
        0.25f32.to_le_bytes().repeat(256 * 256)
    );
    assert_metadata(&dump, &memory, (0x2fffu32 << 4) | (0x2fff << 18));
}
#[test]
#[ignore = "requires Mac Vulkan; review #2 native D32/S8 and HTILE reload after label and submit"]
fn gpu_resident_review_native_depth_reload() {
    for htile in [false, true] {
        let dump = native_depth_reload_fixture(htile);
        let (_, resident) = compare_at_capture(&dump);
        assert!(
            resident
                .runtime
                .lane
                .draws
                .as_ref()
                .unwrap()
                .resident_stats
                .hits
                > 0
        );
        // Exercise submit LOAD independently of label LOAD, without a capture
        // between the two submits retiring the retained version.
        let mut faithful = replay_mode(&dump, GpuMode::Faithful);
        let mut resident = replay_mode(&dump, GpuMode::Resident);
        let Record::Message(submit) = dump.records.last().unwrap() else {
            panic!("submit")
        };
        for result in [&mut faithful, &mut resident] {
            dump::execute_message(
                &mut result.runtime,
                &mut result.pages,
                submit,
                &mut Time,
                &mut result.output,
            )
            .unwrap();
            capture(result);
        }
        assert_eq!(resident.output.bytes, faithful.output.bytes);
        assert_eq!(resident.output.events, faithful.output.events);
    }
}
#[test]
#[ignore = "requires Mac Vulkan; review #3 retained detile must use DB_DEPTH_CLEAR rather than physical Z"]
fn gpu_resident_review_clear_depth_test() {
    let dump = clear_depth_test_fixture();
    let (faithful, _) = compare_at_capture(&dump);
    assert_htile_samples(&dump, &faithful.output.snapshot(), 0.5, 0.75, 42);
}
#[test]
#[ignore = "requires Mac Vulkan; review #4 whole padded Z clear survives cropped native images and repeated versions"]
fn gpu_resident_review_cropped_clear_materialization() {
    for dump in [
        htile_fixture(true, false),
        cropped_clear_reload_fixture(),
        cropped_clear_cp_read_fixture(),
    ] {
        let (faithful, _) = compare_at_capture(&dump);
        let (z, _) = htile_planes();
        let bytes = faithful.output.snapshot();
        for (x, y) in [(200, 200), (255, 255)] {
            let at = z.levels[0].layout.offset(x, y, 0) as usize;
            assert_eq!(
                &allocation(&dump, &bytes, 4)[at..at + 4],
                &0.75f32.to_le_bytes()
            );
        }
        assert_metadata(&dump, &bytes, HTILE_EXPANDED);
    }
}
#[test]
#[ignore = "requires Mac Vulkan; review #5 disjoint Z with shared/aliased stencil or HTILE materializes all incoming planes"]
fn gpu_resident_review_depth_plane_alias_switch() {
    for stencil in [false, true] {
        for alias in [false, true] {
            let dump = depth_plane_switch_fixture(stencil, alias);
            let (faithful, resident) = compare_at_capture(&dump);
            assert!(
                resident
                    .runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .resident_stats
                    .materializations
                    .get("depth_view_change")
                    .copied()
                    .unwrap_or(0)
                    > 0
            );
            let bytes = faithful.output.snapshot();
            let colour = allocation(&dump, &bytes, 2);
            let at = (55 * 64 + 8) * 4;
            assert_eq!(
                &colour[at..at + 4],
                if stencil {
                    &[0, 255, 128, 255]
                } else {
                    &[17; 4]
                }
            );
        }
    }
}

fn flip_for_cpu_merge(result: &mut ResultMode) {
    use opgpu_runtime::display::{Flip, Registration};
    result
        .runtime
        .register(
            2,
            Registration {
                videoout: 0,
                index: 0,
                va: fixture::TARGET,
                width: 64,
                height: 64,
                pitch: 64,
                format: 0x80000000,
                tiling: 0,
            },
        )
        .unwrap();
    result
        .runtime
        .flip(
            2,
            Flip {
                videoout: 0,
                index: 0,
                mode: 3,
                argument: 7,
                submit_id: 1,
                labels: None,
            },
            &mut result.pages,
            &mut Time,
            &mut result.output,
        )
        .unwrap();
}

#[test]
#[ignore = "requires Mac Vulkan; partial CPU stores preserve native colour/Z/S8/HTILE at flip and attachment reload"]
fn gpu_resident_review4_partial_cpu_write_differential() {
    for plane in ["colour", "z", "stencil", "htile"] {
        let dump = if plane == "colour" {
            fixture::fixture()
        } else {
            htile_fixture(true, false)
        };
        let (z, s) = htile_planes();
        // Outside the authored triangle: another draw must preserve this CPU
        // edit, while the covered native pixels must survive materialization.
        let (id, offset, edit) = match plane {
            "colour" => (2, (8 * 64 + 55) * 4, vec![99, 98, 97, 96]),
            "z" => (
                4,
                z.levels[0].layout.offset(55, 8, 0) as usize,
                0.875f32.to_le_bytes().to_vec(),
            ),
            "stencil" => (5, s.levels[0].layout.offset(55, 8, 0) as usize, vec![99]),
            _ => (6, 0, HTILE_EXPANDED.to_le_bytes().to_vec()),
        };
        for reload in [false, true] {
            let mut faithful = replay_mode(&dump, GpuMode::Faithful);
            let mut resident = replay_mode(&dump, GpuMode::Resident);
            assert!(faithful.error.is_none());
            assert!(resident.error.is_none());
            assert!(
                resident
                    .runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .resident_stats
                    .publications_avoided
                    > 0
            );
            for result in [&mut faithful, &mut resident] {
                result.pages.write(id, offset as u64, &edit).unwrap();
                if reload {
                    let Record::Message(submit) = dump.records.last().unwrap() else {
                        panic!("submit")
                    };
                    dump::execute_message(
                        &mut result.runtime,
                        &mut result.pages,
                        submit,
                        &mut Time,
                        &mut result.output,
                    )
                    .unwrap();
                }
                flip_for_cpu_merge(result);
                capture(result);
                let bytes = result.output.snapshot();
                assert_eq!(
                    &allocation(&dump, &bytes, id)[offset..offset + edit.len()],
                    &edit,
                    "{plane}, reload={reload}"
                );
                let at = (55 * 64 + 8) * 4;
                assert_eq!(
                    &allocation(&dump, &bytes, 2)[at..at + 4],
                    &[0, 255, 128, 255]
                );
            }
            assert_eq!(
                resident.output.bytes, faithful.output.bytes,
                "{plane}, reload={reload}"
            );
            assert_eq!(resident.output.events, faithful.output.events);
            assert_eq!(resident.output.labels, faithful.output.labels);
            assert_eq!(resident.runtime.last_summary, faithful.runtime.last_summary);
            assert!(
                resident
                    .runtime
                    .lane
                    .draws
                    .as_ref()
                    .unwrap()
                    .resident_stats
                    .invalidations
                    > 0
            );
        }
    }
}

fn cp_alias_store_fixture(kind: u8, cross_context: bool, value: u32) -> Dump {
    let mut dump = fixture::fixture();
    let alias = SWITCH_PLANE_ALIAS;
    let offset = ((55 * 64 + 8) * 4) as u64;
    let va = alias + offset;
    let commands = match kind {
        opcode::WRITE_DATA => vec![
            pkt3(kind, 3, false),
            5 << 8,
            va as u32,
            (va >> 32) as u32,
            value,
        ],
        opcode::EVENT_WRITE_EOP => vec![
            pkt3(kind, 4, false),
            0x514,
            va as u32,
            (va >> 32) as u32 | (2 << 29) | (2 << 24),
            value,
            value,
        ],
        opcode::DMA_DATA => vec![
            pkt3(kind, 5, false),
            2 << 29,
            value,
            0,
            va as u32,
            (va >> 32) as u32,
            4,
        ],
        _ => unreachable!(),
    };
    if !cross_context {
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap()
                + 3;
            words.splice(at..at, commands.clone());
        });
    }
    let submit = dump.records.pop().unwrap();
    let ctx = if cross_context { 3 } else { 2 };
    if cross_context {
        dump.records
            .push(Record::Message(dump::create_message(ctx, 1, 1)));
    }
    // Deliberately write-only: destination dependency checks must use physical
    // write spans, independently of read permissions and VA/context identity.
    dump.records.push(Record::Message(dump::map_message(
        ctx,
        &opgpu_runtime::Map {
            va: alias,
            size: 16384,
            attr: opgpu_runtime::GPU_WRITE,
            backing: 2,
            backing_offset: 0,
        },
        2,
    )));
    if cross_context {
        let ib = 0x1_0090_0000;
        dump.records.push(Record::Message(dump::map_message(
            ctx,
            &opgpu_runtime::Map {
                va: ib,
                size: 16384,
                attr: opgpu_runtime::GPU_READ,
                backing: 9,
                backing_offset: 0,
            },
            2,
        )));
        let mut bytes = vec![0; 16384];
        bytes[..commands.len() * 4].copy_from_slice(&to_bytes(&commands));
        dump.records.push(Record::Page {
            id: 9,
            offset: 0,
            bytes,
        });
        dump.records.push(submit);
        dump.records.push(Record::Message(dump::submit_message(
            &opgpu_runtime::Submit {
                ctx,
                queue: 0,
                submit_id: 2,
                flip_token: 0,
                flags: 0,
                ibs: vec![opgpu_runtime::Ib {
                    va: ib,
                    dwords: commands.len() as u32,
                    kind: 0,
                }],
            },
            4,
        )));
    } else {
        dump.records.push(submit);
    }
    dump
}

#[test]
#[ignore = "requires Mac Vulkan; WRITE_DATA/EOP/DMA destinations materialize physical aliases before stores, including equal-baseline labels"]
fn gpu_resident_review4_cp_alias_store_differential() {
    for kind in [
        opcode::WRITE_DATA,
        opcode::EVENT_WRITE_EOP,
        opcode::DMA_DATA,
    ] {
        for cross_context in [false, true] {
            for value in [0x11111111, 0x12345678] {
                let dump = cp_alias_store_fixture(kind, cross_context, value);
                let (faithful, resident) = compare_at_capture(&dump);
                let bytes = faithful.output.snapshot();
                let at = (55 * 64 + 8) * 4;
                assert_eq!(
                    &allocation(&dump, &bytes, 2)[at..at + 4],
                    &value.to_le_bytes()
                );
                // A separate covered pixel still contains the rendered colour.
                let at = (54 * 64 + 8) * 4;
                assert_eq!(
                    &allocation(&dump, &bytes, 2)[at..at + 4],
                    &[0, 255, 128, 255]
                );
                let reason = if kind == opcode::DMA_DATA {
                    "dma_data"
                } else {
                    "cp_write_overlap"
                };
                assert!(
                    resident
                        .runtime
                        .lane
                        .draws
                        .as_ref()
                        .unwrap()
                        .resident_stats
                        .materializations
                        .get(reason)
                        .copied()
                        .unwrap_or(0)
                        > 0
                );
            }
        }
    }
}

fn duplicate_target_spans(mut dump: Dump) -> Dump {
    let mut records = Vec::new();
    for mut record in dump.records {
        let duplicate = matches!(&record, Record::Message(m) if m.len() == 52
            && m[6..8] == 0x20u16.to_le_bytes() && m[20..28] == fixture::TARGET.to_le_bytes());
        if duplicate {
            let Record::Message(m) = &mut record else {
                unreachable!()
            };
            m[28..36].copy_from_slice(&8192u64.to_le_bytes());
        }
        records.push(record);
        if duplicate {
            records.push(Record::Message(dump::map_message(
                2,
                &opgpu_runtime::Map {
                    va: fixture::TARGET + 8192,
                    size: 8192,
                    attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
                    backing: 2,
                    backing_offset: 0,
                },
                2,
            )));
        }
    }
    dump.records = records;
    dump
}

#[test]
fn resident_review4_fixtures_admit_and_compile() {
    let mut fixtures = vec![
        duplicate_target_spans(fixture::fixture()),
        duplicate_target_spans(resident_texture_feedback_fixture()),
    ];
    for kind in [
        opcode::WRITE_DATA,
        opcode::EVENT_WRITE_EOP,
        opcode::DMA_DATA,
    ] {
        for cross_context in [false, true] {
            fixtures.push(cp_alias_store_fixture(kind, cross_context, 0x11111111));
        }
    }
    for dump in fixtures {
        for (regs, packets, draw) in rectangle_capture_snapshots(&dump).2 {
            assert_eq!(DrawEngine::state_refusal(&regs, &packets, draw), None);
        }
        compile_frame(dump);
    }
}

#[test]
#[ignore = "requires Mac Vulkan; duplicated backing spans publish/reload through ordered CPU fallback and cannot forward private textures"]
fn gpu_resident_review4_duplicate_backing_spans_differential() {
    for textured in [false, true] {
        let dump = duplicate_target_spans(if textured {
            resident_texture_feedback_fixture()
        } else {
            fixture::fixture()
        });
        let (faithful, resident) = compare_at_capture(&dump);
        let engine = resident.runtime.lane.draws.as_ref().unwrap();
        assert_eq!(engine.resident_stats.hits, 0);
        assert_eq!(engine.resident_stats.publications_avoided, 0);
        assert!(
            engine
                .resident_stats
                .materializations
                .get("attachment_overlap")
                .copied()
                .unwrap_or(0)
                > 0
        );
        assert!(engine
            .host_import_fallbacks()
            .get("overlapping_publication_fragments")
            .is_some());
        assert_eq!(
            engine.host_import_stats().published_bytes,
            0,
            "must use ordered CPU stores"
        );
        if !textured {
            let bytes = faithful.output.snapshot();
            let at = (55 * 64 + 8) * 4 - 8192;
            assert_eq!(
                &allocation(&dump, &bytes, 2)[at..at + 4],
                &[0, 255, 128, 255]
            );
        }
    }
}
