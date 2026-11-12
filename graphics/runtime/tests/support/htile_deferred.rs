// SPDX-License-Identifier: BSD-2-Clause
//! Authored HTILE interval fixtures; differential controls never select by title.
use super::*;
use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
use opgpu_runtime::Backing;

const COPY: u64 = 0x1_0040_0000;
const METADATA_ALIAS: u64 = COPY + 65536;

fn context(words: &mut Vec<u32>, r: u32, v: u32) {
    words.extend([pkt3(opcode::SET_CONTEXT_REG, 1, false), r - 0xa000, v]);
}
fn sh(words: &mut Vec<u32>, r: u32, v: u32) {
    words.extend([pkt3(opcode::SET_SH_REG, 1, false), r - 0x2c00, v]);
}

pub(crate) fn two_draws(clear: bool, covered_clear: bool) -> Dump {
    let mut dump = htile_fixture(clear, covered_clear);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let mut extra = words[at..at + 3].to_vec();
        // The first draw expands metadata in program order. The second must
        // retain that state while guest RAM still contains the original clear.
        context(&mut extra, reg::DB_DEPTH_CLEAR, 0.125f32.to_bits());
        context(&mut extra, reg::DB_RENDER_CONTROL, 0);
        extra.extend_from_slice(&words[at..at + 3]);
        words.splice(at..at + 3, extra);
    });
    dump
}

pub(crate) fn metadata_copy(alias: bool) -> Dump {
    let source = if alias { METADATA_ALIAS } else { HTILE_VA };
    let mut dump = two_draws(true, false);
    edit_fixture_ib(&mut dump, |words| {
        let last = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let mut extra = vec![pkt3(opcode::DMA_DATA, 5, false)];
        extra.extend([
            0,
            source as u32,
            (source >> 32) as u32,
            COPY as u32,
            (COPY >> 32) as u32,
            16384,
        ]);
        // READ_TAGS is also a CP read of the attachment, even with no memory sink.
        extra.push(pkt3(opcode::DMA_DATA, 5, false));
        extra.extend(read_tags_dma(HTILE_VA));
        extra.extend_from_slice(&words[last - 3..last]);
        words.splice(last..last, extra);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: COPY,
            size: 16384,
            attr: opgpu_runtime::GPU_READ | opgpu_runtime::GPU_WRITE,
            backing: 7,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 7,
        offset: 0,
        bytes: vec![0xa5; 16384],
    });
    dump.records.push(submit);
    if alias {
        map_metadata_alias(&mut dump);
    }
    dump
}

fn map_metadata_alias(dump: &mut Dump) {
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &opgpu_runtime::Map {
            va: METADATA_ALIAS,
            size: 16384,
            attr: opgpu_runtime::GPU_READ,
            backing: 6,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(submit);
}

fn metadata_alias_read_tags() -> Dump {
    let mut dump = two_draws(true, false);
    insert_dma_after_draw(&mut dump, read_tags_dma(METADATA_ALIAS), false);
    map_metadata_alias(&mut dump);
    dump
}

// All these boundaries follow a pending draw, before the fixture's first EOP.
// Each separate submit starts with cleared metadata and untouched physical Z.
pub(crate) fn silent_boundaries() -> Vec<(u8, Dump)> {
    let (depth, _) = htile_planes();
    let sample = depth.base + depth.levels[0].layout.offset(8, 55, 0);
    let mut cases = Vec::new();
    for (op, body) in [
        (
            opcode::WAIT_REG_MEM,
            vec![
                0x13,
                HTILE_VA as u32,
                (HTILE_VA >> 32) as u32,
                HTILE_EXPANDED,
                !0,
                0,
            ],
        ),
        (
            opcode::WAIT_REG_MEM,
            vec![
                0x13,
                sample as u32,
                (sample >> 32) as u32,
                0.5f32.to_bits(),
                !0,
                0,
            ],
        ),
        (opcode::ACQUIRE_MEM, vec![0; 6]),
        (opcode::WAIT_ON_CE_COUNTER, vec![1]),
        (opcode::INCREMENT_DE_COUNTER, vec![0]),
    ] {
        let mut dump = htile_fixture(true, false);
        edit_fixture_ib(&mut dump, |words| {
            let at = words
                .iter()
                .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                .unwrap()
                + 3;
            let mut boundary = vec![pkt3(op, body.len() as u16 - 1, false)];
            boundary.extend(body);
            words.splice(at..at, boundary);
        });
        if matches!(
            op,
            opcode::WAIT_ON_CE_COUNTER | opcode::INCREMENT_DE_COUNTER
        ) {
            let mut ce = vec![pkt3(opcode::INCREMENT_CE_COUNTER, 0, false), 1];
            if op == opcode::INCREMENT_DE_COUNTER {
                // CE yields until the DE draw and increment have completed.
                ce.extend([pkt3(opcode::WAIT_ON_DE_COUNTER_DIFF, 0, false), 1]);
            }
            add_ce_ib(&mut dump, &ce);
        }
        cases.push((op, dump));
    }
    cases
}

fn add_ce_ib(dump: &mut Dump, words: &[u32]) {
    let Record::Message(message) = dump.records.pop().unwrap() else {
        panic!("submit")
    };
    let (
        _,
        opgpu_vhost::proto::Message::Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            packets,
        },
    ) = opgpu_vhost::proto::Message::parse(&message)
        .unwrap()
        .unwrap()
    else {
        panic!("submit")
    };
    let va = COPY + 2 * 65536;
    dump.records.push(Record::Message(dump::map_message(
        ctx,
        &opgpu_runtime::Map {
            va,
            size: 16384,
            attr: opgpu_runtime::GPU_READ,
            backing: 8,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 8,
        offset: 0,
        bytes: to_bytes(words),
    });
    let mut ibs = vec![opgpu_runtime::Ib {
        va,
        dwords: words.len() as u32,
        kind: 1,
    }];
    ibs.extend(packets.iter().map(|ib| opgpu_runtime::Ib {
        va: ib.va,
        dwords: ib.dwords,
        kind: ib.kind,
    }));
    dump.records.push(Record::Message(dump::submit_message(
        &opgpu_runtime::Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            flags: 0,
            ibs,
        },
        3,
    )));
}

pub(crate) fn labels_and_submit_end() -> Dump {
    let mut dump = two_draws(true, true);
    edit_fixture_ib(&mut dump, |words| {
        let first = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let last = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[first..first + 3].to_vec();
        let mut end = words[last + 3..].to_vec(); // original EOP with interrupt
                                                  // A distinct draw after EOP has to publish at submit end without a label.
        context(&mut end, reg::PA_CL_VPORT_ZSCALE, 0.25f32.to_bits());
        context(&mut end, reg::PA_CL_VPORT_ZOFFSET, 0.625f32.to_bits());
        end.extend(draw);
        words.splice(last + 3.., end);
        // WRITE_DATA emits an ordinary label between the first two draws.
        words.splice(
            first + 3..first + 3,
            [
                pkt3(opcode::WRITE_DATA, 3, false),
                5 << 8,
                (0x1_0000_a000u64 + 8) as u32,
                ((0x1_0000_a000u64 + 8) >> 32) as u32,
                0x5566,
            ],
        );
    });
    dump
}

pub(crate) fn depth_texture_read() -> Dump {
    let mut dump = two_draws(true, true);
    // Slot 2 has an unsplit 256-byte D32 micro tile, already admitted by
    // both DB and T# paths. Slots 0/1 remain refused as sampled images.
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    let layout = opgpu_tiling::Layout::new(
        &tables,
        opgpu_tiling::Surface {
            tile_index: 2,
            element_bytes: 4,
            pitch: 256,
            height: 256,
        },
    )
    .unwrap();
    let b = layout.macro_geometry().unwrap().banks;
    let depth_info = 0xc40
        | b.bank_width.trailing_zeros() << 13
        | b.bank_height.trailing_zeros() << 15
        | b.macro_aspect.trailing_zeros() << 17
        | (b.banks.trailing_zeros() - 1) << 19;
    inject_setup_context(
        &mut dump,
        &[
            (reg::DB_Z_INFO, 0xa0204003),
            (reg::DB_DEPTH_INFO, depth_info),
            (reg::DB_STENCIL_INFO, 0x20000000),
            (reg::DB_DEPTH_CONTROL, 0x76),
            (reg::DB_RENDER_CONTROL, 1),
        ],
    );
    let tex = textured_fixture(false, 2);
    let source = tex
        .records
        .iter()
        .find_map(|r| match r {
            Record::Page { id: 0, bytes, .. } => Some(bytes),
            _ => None,
        })
        .unwrap();
    let page = page_mut(&mut dump, 0);
    page[8192..8192 + 1792].copy_from_slice(&source[256..2048]);
    page[12288..12544].copy_from_slice(&source[..256]);
    page[4096..4224].copy_from_slice(&source[4096..4224]);
    let desc = [
        (0x1_0010_0000u64 >> 8) as u32,
        4 << 20 | 7 << 26,
        255 | 255 << 14,
        0xfac | 2 << 20 | 9 << 28,
        255 << 13,
        0,
        0,
        0,
    ];
    page[3072..3104].copy_from_slice(&to_bytes(&desc));
    page[3104..3120].copy_from_slice(&source[3104..3120]);
    edit_fixture_ib(&mut dump, |words| {
        let last = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let draw = words[last - 3..last].to_vec();
        let mut next = Vec::new();
        context(&mut next, reg::DB_DEPTH_CONTROL, 0); // texture consumes physical depth
        context(&mut next, reg::DB_RENDER_CONTROL, 0);
        for (r, v) in [
            (reg::SPI_SHADER_COL_FORMAT, 9),
            (reg::SPI_VS_OUT_CONFIG, 2),
            (reg::SPI_PS_INPUT_ENA, 2),
            (reg::SPI_PS_INPUT_ADDR, 2),
            (reg::SPI_PS_IN_CONTROL, 2),
            (reg::SPI_PS_INPUT_CNTL_0, 1),
            (reg::SPI_PS_INPUT_CNTL_0 + 1, 0),
        ] {
            context(&mut next, r, v);
        }
        for (r, v) in [
            (
                reg::SPI_SHADER_PGM_LO_PS,
                ((0x1_0000_4000u64 + 8192) >> 8) as u32,
            ),
            (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0042),
            (reg::SPI_SHADER_PGM_RSRC2_PS, 4),
            (
                reg::SPI_SHADER_USER_DATA_PS_0,
                (0x1_0000_4000u64 + 3072) as u32,
            ),
            (reg::SPI_SHADER_USER_DATA_PS_0 + 1, 1),
            (
                reg::SPI_SHADER_PGM_LO_VS,
                ((0x1_0000_4000u64 + 12288) >> 8) as u32,
            ),
            (reg::SPI_SHADER_PGM_RSRC1_VS, 0x002c0002),
            (reg::SPI_SHADER_PGM_RSRC2_VS, 12),
            (
                reg::SPI_SHADER_USER_DATA_VS_0,
                (0x1_0000_4000u64 + 4096) as u32,
            ),
            (reg::SPI_SHADER_USER_DATA_VS_0 + 1, 1 | (32 << 16)),
            (reg::SPI_SHADER_USER_DATA_VS_0 + 2, 4),
            (
                reg::SPI_SHADER_USER_DATA_VS_0 + 3,
                0x20000000 | (14 << 15) | (7 << 12) | 0xfac,
            ),
            (
                reg::SPI_SHADER_USER_DATA_VS_0 + 4,
                (0x1_0000_4000u64 + 12416) as u32,
            ),
            (reg::SPI_SHADER_USER_DATA_VS_0 + 5, 1),
        ] {
            sh(&mut next, r, v);
        }
        next.extend(draw);
        words.splice(last..last, next);
    });
    dump
}

struct Observations {
    pages: LabelPages,
    spans: Vec<(u32, u64, usize)>,
    bytes: Vec<Vec<Vec<u8>>>,
    boundaries: Vec<(u8, u32, usize)>,
    points: Vec<SnapshotPoint>,
    event_packets: Vec<usize>,
    last_packet: Option<Log>,
    output: Output,
}
#[derive(Debug, PartialEq, Eq)]
struct SnapshotPoint {
    kind: String,
    packet: Option<Log>,
}
impl SnapshotPoint {
    fn describe(&self) -> String {
        match &self.packet {
            Some(p) => format!(
                "{} packet_va={:#x} opcode={:#x?} ib_index={} engine_kind={} call_depth={} action={}",
                self.kind, p.packet_va, p.opcode, p.ib_index, p.kind, p.depth, p.action
            ),
            None => format!("{}; no preceding packet", self.kind),
        }
    }
}
impl Observations {
    fn snapshot(&mut self, kind: String, packet: Option<Log>) {
        self.points.push(SnapshotPoint { kind, packet });
        self.bytes.push(
            self.spans
                .iter()
                .map(|&(id, off, len)| {
                    let mut bytes = vec![0; len];
                    self.pages.read(id, off, &mut bytes).unwrap();
                    bytes
                })
                .collect(),
        );
    }
}
impl Sink for Observations {
    fn event(&mut self, event: Event) {
        if matches!(
            event,
            Event::Label { .. }
                | Event::SubmitComplete { .. }
                | Event::FlipDone { .. }
                | Event::Error { .. }
        ) {
            if matches!(event, Event::Label { .. }) {
                // The executor emits the label event before logging its packet.
                self.event_packets.push(self.bytes.len());
                self.snapshot(format!("{event:?}"), None);
            } else {
                self.snapshot(format!("{event:?}; after packet"), self.last_packet.clone());
            }
        }
        self.output.event(event);
    }
    fn log(&mut self, log: Log) {
        for index in self.event_packets.drain(..) {
            self.points[index].packet = Some(log.clone());
        }
        self.last_packet = Some(log.clone());
        if log.action != "fault"
            && log.action != "deferred_shader_fault"
            && matches!(
                log.opcode,
                Some(
                    opcode::WAIT_REG_MEM
                        | opcode::ACQUIRE_MEM
                        | opcode::WAIT_ON_CE_COUNTER
                        | opcode::INCREMENT_DE_COUNTER
                        | opcode::WAIT_ON_DE_COUNTER_DIFF
                        | opcode::DMA_DATA
                )
            )
        {
            // Called synchronously after this packet, before any later packet
            // (especially EOP) can conceal missing materialization here.
            self.boundaries
                .push((log.opcode.unwrap(), log.kind, self.bytes.len()));
            self.snapshot("after successful packet".into(), Some(log.clone()));
        }
        self.output.log(log);
    }
}
struct ResultAtBoundaries {
    error: Option<opgpu_runtime::Fault>,
    summary: opgpu_runtime::Summary,
    snapshots: Vec<Vec<Vec<u8>>>,
    boundaries: Vec<(u8, u32, usize)>,
    points: Vec<SnapshotPoint>,
    spans: Vec<(u32, u64, usize)>,
    final_bytes: Vec<Vec<u8>>,
    events: Vec<Event>,
    phases: opgpu_vulkan::PhaseStats,
    immediate: u64,
    deferred: u64,
    sync_reasons: std::collections::BTreeMap<&'static str, u64>,
}
fn run(dump: &Dump, immediate: bool, flip: bool) -> ResultAtBoundaries {
    let mut runtime = Runtime::default();
    let mut engine = opgpu_runtime::draw::DrawEngine::default();
    engine.immediate_htile = immediate;
    runtime.lane.draws = Some(engine);
    let mut pages = LabelPages(Default::default());
    let spans = dump
        .records
        .iter()
        .filter_map(|r| match r {
            Record::Page { id, offset, bytes } => Some((*id, *offset, bytes.len())),
            _ => None,
        })
        .collect();
    let mut out = Observations {
        pages: pages.clone(),
        spans,
        bytes: Vec::new(),
        boundaries: Vec::new(),
        points: Vec::new(),
        event_packets: Vec::new(),
        last_packet: None,
        output: Output::default(),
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
                    dump::execute_message(&mut runtime, &mut pages, bytes, &mut Time, &mut out)
                {
                    error = Some(e);
                    break;
                }
            }
            Record::Expected(_) => (),
        }
    }
    let summary = runtime.last_summary;
    if error.is_none() && flip {
        let completed_id = out
            .output
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::SubmitComplete { submit_id, .. } => Some(*submit_id),
                _ => None,
            })
            .expect("successful submit completion before dependent flip");
        runtime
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
        runtime
            .flip(
                2,
                opgpu_runtime::display::Flip {
                    videoout: 0,
                    index: 0,
                    mode: 3,
                    argument: 7,
                    submit_id: completed_id,
                    labels: None,
                },
                &mut pages,
                &mut Time,
                &mut out,
            )
            .unwrap();
    }
    out.snapshot("final memory; after packet".into(), out.last_packet.clone());
    out.points.pop();
    let engine = runtime.lane.draws.as_ref().unwrap();
    ResultAtBoundaries {
        error,
        summary,
        final_bytes: out.bytes.pop().unwrap(),
        snapshots: out.bytes,
        boundaries: out.boundaries,
        points: out.points,
        spans: out.spans,
        events: out.output.events,
        phases: engine.phase_stats(),
        immediate: engine.immediate_draws,
        deferred: engine.deferred_htile_draws,
        sync_reasons: engine.sync_reasons.clone(),
    }
}
fn memory_difference(
    spans: &[(u32, u64, usize)],
    immediate: &[Vec<u8>],
    deferred: &[Vec<u8>],
) -> Option<String> {
    assert_eq!(immediate.len(), spans.len());
    assert_eq!(deferred.len(), spans.len());
    let mut differences = Vec::new();
    let mut total = 0;
    for (&(id, base, len), (a, b)) in spans.iter().zip(immediate.iter().zip(deferred)) {
        assert_eq!(a.len(), len);
        assert_eq!(b.len(), len);
        if let Some(first) = a.iter().zip(b).position(|(a, b)| a != b) {
            let count = a.iter().zip(b).filter(|(a, b)| a != b).count();
            total += count;
            let plane = match id {
                2 => "colour",
                4 => "depth D32",
                5 => "stencil S8",
                6 => "HTILE metadata",
                7 => "HTILE metadata CP copy",
                0 => "shader/vertex data",
                1 => "IB/labels",
                _ => "other guest memory",
            };
            let word = first & !3;
            let end = (word + 4).min(len);
            differences.push(format!(
                "plane={plane} backing={id} span_offset={base:#x} first_offset={first:#x} backing_offset={:#x} immediate={:#04x} deferred={:#04x} differing_bytes={count} word_offset={word:#x} immediate_word={:02x?} deferred_word={:02x?}",
                base + first as u64, a[first], b[first], &a[word..end], &b[word..end]
            ));
        }
    }
    (!differences.is_empty())
        .then(|| format!("total_differing_bytes={total}\n{}", differences.join("\n")))
}

fn same(case: &str, a: &ResultAtBoundaries, b: &ResultAtBoundaries) {
    assert_eq!(a.error, b.error, "{case}: fault");
    assert_eq!(a.summary, b.summary, "{case}: summary");
    assert_eq!(a.boundaries, b.boundaries, "{case}: packet boundaries");
    assert_eq!(
        a.points.len(),
        b.points.len(),
        "{case}: snapshot boundaries"
    );
    assert_eq!(a.spans, b.spans, "{case}: guest spans");
    assert_eq!(
        a.snapshots.len(),
        b.snapshots.len(),
        "{case}: snapshot count"
    );
    for (index, (left, right)) in a.snapshots.iter().zip(&b.snapshots).enumerate() {
        if let Some(diff) = memory_difference(&a.spans, left, right) {
            panic!(
                "{case}: boundary_index={index} (zero based)\nimmediate: {}\ndeferred: {}\n{diff}",
                a.points[index].describe(),
                b.points[index].describe()
            );
        }
    }
    if let Some(diff) = memory_difference(&a.spans, &a.final_bytes, &b.final_bytes) {
        panic!("{case}: final guest bytes\n{diff}");
    }
    assert_eq!(a.events, b.events, "{case}: events");
}

fn nonwriting_fault_prefix(clear: bool) -> [Dump; 3] {
    let mut fixtures = fault_prefix_from(htile_fixture(clear, false));
    for (index, dump) in fixtures.iter_mut().enumerate() {
        inject_setup_context(dump, &[(reg::DB_DEPTH_CONTROL, 0x00700773)]);
        if index != 0 {
            edit_fixture_ib(dump, |words| {
                let at = words
                    .iter()
                    .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
                    .unwrap()
                    + 3;
                let mut enable = Vec::new();
                context(&mut enable, reg::DB_DEPTH_CONTROL, 0x00700777);
                words.splice(at..at, enable);
            });
        }
    }
    fixtures
}

fn htile_planes() -> (opgpu_surface::Resolved, opgpu_surface::Resolved) {
    let (_, _, states) = rectangle_capture_states(&htile_fixture(false, false));
    let target = states[0].depth.target.unwrap();
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    (
        opgpu_surface::resolve::depth_plane(&tables, &target).unwrap(),
        opgpu_surface::resolve::stencil_plane(&tables, &target).unwrap(),
    )
}

fn allocation<'a>(dump: &Dump, memory: &'a [Vec<u8>], id: u32) -> &'a [u8] {
    dump.records
        .iter()
        .filter_map(|r| match r {
            Record::Page { id, .. } => Some(*id),
            _ => None,
        })
        .zip(memory)
        .find(|(i, _)| *i == id)
        .unwrap()
        .1
}

fn assert_metadata(dump: &Dump, memory: &[Vec<u8>], word: u32) {
    assert_eq!(allocation(dump, memory, 6), word.to_le_bytes().repeat(4096));
}

fn assert_htile_samples(dump: &Dump, memory: &[Vec<u8>], z: f32, outside_z: f32, s: u8) {
    let (depth, stencil) = htile_planes();
    for (x, y, z, s) in [(8, 55, z, s), (55, 8, outside_z, 7)] {
        let at = depth.levels[0].layout.offset(x, y, 0) as usize;
        assert_eq!(
            &allocation(dump, memory, 4)[at..at + 4],
            &z.to_le_bytes(),
            "D32 sample at {x},{y}"
        );
        let at = stencil.levels[0].layout.offset(x, y, 0) as usize;
        assert_eq!(allocation(dump, memory, 5)[at], s, "S8 sample at {x},{y}");
    }
}

#[test]
fn htile_silent_boundary_fixtures_admit_and_compile() {
    for (op, mut dump) in silent_boundaries() {
        if op == opcode::WAIT_REG_MEM {
            // A CPU-only walk skips draws. Check the real equality control first,
            // then use Always solely for admission/shader compilation below.
            edit_fixture_ib(&mut dump, |words| {
                let at = words
                    .iter()
                    .position(|&w| w == pkt3(opcode::WAIT_REG_MEM, 5, false))
                    .unwrap();
                assert_eq!(words[at + 1], 0x13);
                words[at + 1] = 0x10;
            });
        }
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
#[ignore = "requires Vulkan; WAIT polls expanded HTILE/D32 and no-event ACQUIRE/CE/DE boundaries publish before EOP"]
fn gpu_htile_silent_boundaries_materialize_before_next_packet() {
    for (op, dump) in silent_boundaries() {
        let immediate = run(&dump, true, false);
        let deferred = run(&dump, false, false);
        assert!(
            immediate.error.is_none(),
            "immediate boundary {op:#x}: {:?}",
            immediate.error
        );
        assert!(
            deferred.error.is_none(),
            "deferred boundary {op:#x}: {:?}",
            deferred.error
        );
        same(
            &format!("silent boundary opcode={op:#x}"),
            &immediate,
            &deferred,
        );
        assert_eq!(deferred.summary.executed_draws, 1);
        assert_eq!((deferred.immediate, deferred.deferred), (0, 1));
        let marks: Vec<_> = deferred
            .boundaries
            .iter()
            .filter(|(code, kind, _)| *code == op && *kind == 0)
            .collect();
        assert_eq!(marks.len(), 1, "missing successful boundary observation");
        // No event has been emitted: this is the first snapshot, before EOP.
        assert_eq!(marks[0].2, 0);
        let memory = &deferred.snapshots[marks[0].2];
        assert_htile_samples(&dump, memory, 0.5, 0.75, 42);
        assert_metadata(&dump, memory, HTILE_EXPANDED);
    }
}

#[test]
fn htile_interval_fixtures_admit_and_compile() {
    let mut fixtures = vec![
        two_draws(true, false),
        two_draws(false, true),
        labels_and_submit_end(),
        metadata_copy(false),
        metadata_copy(true),
        metadata_alias_read_tags(),
        depth_texture_read(),
    ];
    for triplet in [
        fault_prefix_from(htile_fixture(false, false)),
        fault_prefix_from(htile_fixture(true, false)),
        nonwriting_fault_prefix(true),
    ] {
        for (index, dump) in triplet.into_iter().enumerate() {
            assert_fault_suffix_access(&dump, index == 2);
            fixtures.push(dump);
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
#[ignore = "requires Vulkan; immediate/deferred guest bytes at every release and CP metadata copy"]
fn gpu_htile_intervals_match_immediate_at_every_boundary() {
    for clear in [false, true] {
        for covered in [false, true] {
            let dump = two_draws(clear, covered);
            let immediate = run(&dump, true, false);
            let deferred = run(&dump, false, false);
            same(
                &format!("two draws clear={clear} covered={covered}"),
                &immediate,
                &deferred,
            );
            assert!(deferred.error.is_none());
            assert_eq!(deferred.summary.executed_draws, 2);
            assert_eq!(deferred.immediate, 0);
            assert_eq!(deferred.deferred, 2);
            assert_eq!(deferred.phases.fence_waits, 1);
            assert!(deferred.phases.fence_waits < immediate.phases.fence_waits);
        }
    }
    for (case, dump) in [
        ("labels and submit end", labels_and_submit_end()),
        ("metadata copy", metadata_copy(false)),
        ("metadata alias copy", metadata_copy(true)),
        ("metadata alias READ_TAGS", metadata_alias_read_tags()),
        ("depth texture read", depth_texture_read()),
        (
            "depth clear then colour",
            depth_clear_then_colour_fixture(true, true),
        ),
    ] {
        let immediate = run(&dump, true, true);
        let deferred = run(&dump, false, true);
        same(case, &immediate, &deferred);
        assert!(deferred.error.is_none());
        assert_eq!(deferred.immediate, 0);
        assert!(deferred.deferred >= 2);
        assert_eq!(deferred.summary.skipped_draws, 0);
        if deferred.summary.dma_read_tags != 0 {
            assert!(
                deferred.sync_reasons.get("dma_data").copied().unwrap_or(0) > 0,
                "CP attachment reader must drain retained metadata, including physical aliases"
            );
        }
        if dump
            .records
            .iter()
            .any(|r| matches!(r, Record::Page { id: 7, .. }))
        {
            assert_eq!(deferred.summary.dma_memory, 1);
            let copies: Vec<_> = deferred
                .boundaries
                .iter()
                .filter(|(op, _, _)| *op == opcode::DMA_DATA)
                .collect();
            assert_eq!(copies.len(), 2);
            assert_eq!(copies[0].2, 0, "copy must precede the first emitted event");
            for (_, _, index) in copies {
                let memory = &deferred.snapshots[*index];
                assert_eq!(
                    allocation(&dump, memory, 7),
                    HTILE_EXPANDED.to_le_bytes().repeat(4096),
                    "CP copy, including through a metadata alias, must see expansion before EOP"
                );
                assert_metadata(&dump, memory, HTILE_EXPANDED);
            }
            assert_eq!(
                allocation(&dump, &deferred.final_bytes, 7),
                HTILE_EXPANDED.to_le_bytes().repeat(4096)
            );
        }
    }
}

#[test]
#[ignore = "requires Vulkan; distinguishable speculative Z/S writes and HTILE expansion are withheld on faults"]
fn gpu_htile_fault_recovery_restores_exact_valid_prefix() {
    let fixtures = [
        fault_prefix_from(htile_fixture(false, false)),
        fault_prefix_from(htile_fixture(true, false)),
        nonwriting_fault_prefix(true),
    ];
    for (index, [prefix, completed, faulting]) in fixtures.into_iter().enumerate() {
        let reference = run(&prefix, true, false);
        let suffix = run(&completed, true, false);
        assert!(reference.error.is_none());
        assert!(suffix.error.is_none());
        assert_eq!(reference.summary.executed_draws, 1);
        assert_eq!(suffix.summary.executed_draws, 2);
        // Prove the successful suffix really writes each speculative plane;
        // colour changes alone cannot establish the recovery prerequisite.
        let nonwriting = index == 2;
        assert_htile_samples(
            &prefix,
            &reference.final_bytes,
            if nonwriting { 0.25 } else { 0.5 },
            if index == 0 || nonwriting { 0.25 } else { 0.75 },
            42,
        );
        assert_htile_samples(
            &completed,
            &suffix.final_bytes,
            0.75,
            if index == 0 { 0.25 } else { 0.75 },
            99,
        );
        assert_metadata(
            &prefix,
            &reference.final_bytes,
            if nonwriting {
                (0x2fff << 4) | (0x2fff << 18)
            } else {
                HTILE_EXPANDED
            },
        );
        assert_metadata(&completed, &suffix.final_bytes, HTILE_EXPANDED);
        let eager = run(&faulting, true, false);
        let recovered = run(&faulting, false, false);
        same(&format!("fault prefix fixture={index}"), &eager, &recovered);
        assert!(
            matches!(&recovered.error, Some(opgpu_runtime::Fault::BadPacket { reason, .. }) if reason.contains("Memory"))
        );
        assert_eq!(recovered.summary.executed_draws, 1);
        assert_eq!(recovered.phases.recovery_waits, 1);
        assert!(matches!(recovered.events.as_slice(), [Event::Error { .. }]));
        // Compare only output allocations: faulting shader and IB intentionally differ.
        let outputs = |dump: &Dump, result: &ResultAtBoundaries| -> Vec<Vec<u8>> {
            dump.records
                .iter()
                .filter_map(|r| match r {
                    Record::Page { id, .. } => Some(*id),
                    _ => None,
                })
                .zip(&result.final_bytes)
                .filter(|(id, _)| matches!(id, 2 | 4 | 5 | 6))
                .map(|(_, bytes)| bytes.clone())
                .collect()
        };
        assert!(
            outputs(&prefix, &reference) == outputs(&faulting, &recovered),
            "speculative output survived prefix replay"
        );
    }
}

#[test]
#[ignore = "requires Vulkan; first-draw failure must leave physical depth, S8 and cleared HTILE untouched"]
fn gpu_htile_first_fault_withholds_all_speculative_outputs() {
    let mut dump = fault_prefix_from(htile_fixture(true, false))[2].clone();
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        words.drain(at..at + 3);
    });
    let eager = run(&dump, true, false);
    let recovered = run(&dump, false, false);
    same("first draw fault", &eager, &recovered);
    assert!(
        matches!(&recovered.error, Some(opgpu_runtime::Fault::BadPacket { reason, .. }) if reason.contains("Memory")),
        "expected GPU shader memory fault: {:?}",
        recovered.error
    );
    assert_eq!(recovered.summary.executed_draws, 0);
    assert_eq!(recovered.phases.recovery_waits, 1);
    let originals = dump.records.iter().filter_map(|r| match r {
        Record::Page { id, bytes, .. } => Some((*id, bytes)),
        _ => None,
    });
    for ((id, before), after) in originals.zip(&recovered.final_bytes) {
        if matches!(id, 2 | 4 | 5 | 6) {
            assert!(before == after, "first fault published backing {id}");
        }
    }
}

#[path = "resident.rs"]
mod resident;
