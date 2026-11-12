// SPDX-License-Identifier: BSD-2-Clause
//! Guest stores without MAP/DIRTY/generation notifications, between submits.
use super::*;
use opgpu_drawstate::regs::reg;
use opgpu_runtime::{
    dump::{self, Dump, Record},
    Backing, Map, GPU_READ,
};

const INPUT_VA: u64 = 0x1_0005_0000;
const INPUT_OFFSET: usize = 8 * 16384 + 64;

fn input_fixture(kind: usize) -> Dump {
    if kind == 2 {
        return textured_fixture(false, 8);
    }
    let mut dump = if kind == 0 {
        fixture::fixture()
    } else {
        rectangle_fixture(false, false, false, false)
    };
    let (old, n, register) = if kind == 0 {
        (512, 48, reg::SPI_SHADER_USER_DATA_VS_0)
    } else {
        (1024, 16, reg::SPI_SHADER_USER_DATA_PS_0)
    };
    let mut data = vec![0; 16 * 16384];
    data[INPUT_OFFSET..INPUT_OFFSET + n].copy_from_slice(&page_mut(&mut dump, 0)[old..old + n]);
    edit_register(&mut dump, register, (INPUT_VA + INPUT_OFFSET as u64) as u32);
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &Map {
            va: INPUT_VA,
            size: data.len() as u64,
            attr: GPU_READ,
            backing: 4,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(Record::Page {
        id: 4,
        offset: 0,
        bytes: data,
    });
    dump.records.push(submit);
    dump
}

fn wide_fixture() -> Dump {
    use opgpu_pm4::words::to_bytes;
    let mut dump = fixture::fixture();
    let page = page_mut(&mut dump, 0);
    let vs = page[..24].to_vec();
    // Two NOTs preserve the descriptor base, but the conservative host scalar
    // analysis deliberately does not model NOT. Execute via the full mirror.
    let mut code = to_bytes(&[0xbe84_0300, 0xbe80_0704, 0xbe80_0700]);
    code.extend(vs);
    page[..code.len()].copy_from_slice(&code);
    dump
}

#[test]
fn bounded_mirror_isolated_guest_input_modules_validate_without_gpu() {
    for kind in 0..3 {
        compile_frame(input_fixture(kind));
    }
    compile_frame(wide_fixture());
}

#[test]
#[ignore = "requires Vulkan; unproven scalar construction uses a counted full refresh and still renders/completes"]
fn bounded_mirror_full_fallback_executes_without_skipping_or_faulting() {
    let (pixels, engine) = hybrid_run_pixels(wide_fixture(), Default::default());
    assert!(pixels.chunks_exact(4).any(|p| p == [0, 255, 128, 255]));
    assert!(pixels
        .chunks_exact(4)
        .all(|p| p == [17; 4] || p == [0, 255, 128, 255]));
    assert_eq!(engine.mirror_stats.wide_draws, 1);
    assert_eq!(engine.mirror_stats.bounded_draws, 0);
    assert_eq!(
        engine.mirror_wide_reasons.get("buffer_descriptor"),
        Some(&1)
    );
    assert_eq!(engine.executed, 1);
}

#[test]
#[ignore = "requires Vulkan; untracked texture, isolated vertex and scalar constant stores must change the next submit, without MAP/DIRTY notifications"]
fn bounded_mirror_observes_untracked_guest_writes_between_submits() {
    use opgpu_runtime::{draw::DrawEngine, native_textures::TextureMode};
    struct Untracked(PageImages);
    impl Backing for Untracked {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.0.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.0.write(id, off, bytes)
        }
    }
    for (kind, mode) in [
        (0, TextureMode::Hybrid),
        (1, TextureMode::Hybrid),
        (2, TextureMode::Software),
        (2, TextureMode::Hybrid),
    ] {
        let mut dump = input_fixture(kind);
        let texture_bytes = if kind == 2 {
            page_mut(&mut dump, 3).len()
        } else {
            0
        };
        let Some(Record::Message(mut command)) = dump.records.pop() else {
            panic!("submit")
        };
        let mut runtime = Runtime::default();
        let mut pages = PageImages::default();
        dump.replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
            .unwrap();
        let mut backing = Untracked(pages);
        let mut engine = DrawEngine::default();
        engine.texture_mode = mode;
        runtime.lane.draws = Some(engine);
        let mut images = Vec::new();
        for pass in 0..2 {
            if pass == 1 {
                // No remap or dirty event is sent. The same command and bindings
                // are reused; only ordinary guest RAM stores change the input.
                backing.write(2, 0, &vec![17; 16384]).unwrap();
                match kind {
                    0 => {
                        // Move all three positions entirely outside the viewport.
                        for vertex in 0..3 {
                            backing
                                .write(4, (INPUT_OFFSET + vertex * 16) as u64, &10f32.to_le_bytes())
                                .unwrap();
                        }
                    }
                    1 => backing
                        .write(4, INPUT_OFFSET as u64, &0f32.to_le_bytes())
                        .unwrap(),
                    2 => {
                        let data: Vec<_> = [17u8, 31, 61, 255]
                            .into_iter()
                            .cycle()
                            .take(texture_bytes)
                            .collect();
                        backing.write(3, 0, &data).unwrap();
                    }
                    _ => unreachable!(),
                }
            }
            command[24..32].copy_from_slice(&(pass as u64 + 1).to_le_bytes());
            let mut out = Output::default();
            let summary =
                dump::execute_message(&mut runtime, &mut backing, &command, &mut Time, &mut out)
                    .unwrap()
                    .unwrap();
            assert_eq!(summary.faults, 0);
            assert_eq!(summary.executed_draws, 1);
            assert_eq!(summary.skipped_draws, 0);
            assert_label_and_interrupt(&out);
            let d = captured_state(&runtime);
            let surface = opgpu_surface::resolve::color_target(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                &d.targets[0],
            )
            .unwrap();
            let mut tiled = vec![0; surface.bytes as usize];
            runtime
                .device
                .mappings
                .read(&backing, 2, fixture::TARGET, &mut tiled)
                .unwrap();
            let mut pixels = vec![0; 64 * 64 * 4];
            surface.levels[0]
                .layout
                .detile(&tiled, 64, 64, 1, &mut pixels)
                .unwrap();
            images.push(pixels);
        }
        assert_ne!(images[0], images[1], "stale kind={kind} mode={mode:?}");
        match kind {
            0 => {
                assert!(images[0].chunks_exact(4).any(|p| p != [17; 4]));
                assert!(images[1].iter().all(|v| *v == 17), "stale vertex positions");
            }
            1 => {
                assert!(images[0].chunks_exact(4).any(|p| p[2] > 17));
                assert!(
                    images[1].chunks_exact(4).all(|p| p[2] <= 17),
                    "stale scalar constant"
                );
            }
            2 => assert!(
                images[1].chunks_exact(4).all(|p| p == [61, 31, 17, 255]),
                "stale texture"
            ),
            _ => unreachable!(),
        }
        let stats = runtime.lane.draws.as_ref().unwrap().mirror_stats;
        assert_eq!(stats.bounded_draws, 2);
        assert_eq!(stats.wide_draws, 0);
    }
}

const LARGE_MAP_VA: u64 = 0x20_0000_0000;
const LARGE_MAP_BYTES: u64 = 3 * 1024 * 1024 * 1024;

fn with_large_unrelated_map(mut dump: Dump) -> Dump {
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &Map {
            va: LARGE_MAP_VA,
            size: LARGE_MAP_BYTES,
            attr: GPU_READ,
            backing: 99,
            backing_offset: 0,
        },
        2,
    )));
    // Deliberately no backing payload for proven unreachable pages. A wide
    // draw must refuse on copies before trying to read this allocation.
    dump.records.push(submit);
    dump
}

#[test]
fn bounded_mirror_large_maps_do_not_change_read_proofs_or_completion_without_gpu() {
    use opgpu_runtime::buffer_ranges::{analyze, ReadSet};
    let fixtures = [
        input_fixture(0),
        input_fixture(1),
        input_fixture(2),
        resident_texture_feedback_fixture(),
        wide_fixture(),
    ];
    for (kind, dump) in fixtures.into_iter().enumerate() {
        let mut proofs = Vec::new();
        for dump in [dump.clone(), with_large_unrelated_map(dump)] {
            let (runtime, pages, states) = rectangle_capture_states(&dump);
            let mut draws = Vec::new();
            for draw in states {
                let mut reads = ReadSet::default();
                for shader in &draw.shaders {
                    let program = opgpu_runtime::draw::read_program(
                        &runtime.device.mappings,
                        &pages,
                        2,
                        shader.addr,
                    )
                    .unwrap();
                    let mut subs = std::collections::BTreeMap::new();
                    for block in &program.blocks {
                        if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                            let va = shader.user_pointer(target as usize).unwrap();
                            subs.insert(
                                va,
                                opgpu_runtime::draw::read_subroutine(
                                    &runtime.device.mappings,
                                    &pages,
                                    2,
                                    va,
                                )
                                .unwrap(),
                            );
                        }
                    }
                    reads.merge(
                        analyze(
                            &runtime.device.mappings,
                            &pages,
                            2,
                            shader,
                            &program,
                            &subs,
                            &[],
                        )
                        .reads,
                    );
                }
                reads.normalize();
                assert_eq!(reads.bounded().is_some(), kind != 4, "fixture {kind}");
                assert!(reads
                    .ranges
                    .iter()
                    .all(|&(lo, hi)| hi <= LARGE_MAP_VA || lo >= LARGE_MAP_VA + LARGE_MAP_BYTES));
                draws.push((reads.ranges, reads.wide_reasons));
            }
            proofs.push(draws);
            let mut runtime = Runtime::default();
            let mut pages = PageImages::default();
            let mut out = Output::default();
            let summaries = dump
                .replay(&mut runtime, &mut pages, &mut Time, &mut out)
                .unwrap();
            assert!(summaries.iter().all(|s| s.faults == 0));
            assert_label_and_interrupt(&out);
        }
        assert_eq!(
            proofs[0], proofs[1],
            "large unrelated MAP changed proof {kind}"
        );
    }
}

#[test]
#[ignore = "requires Vulkan; 3 GiB unrelated MAP admits bounded shader reads with identical pixels, labels and feedback"]
fn bounded_mirror_large_map_admits_draws_and_preserves_feedback() {
    for dump in [
        input_fixture(0),
        input_fixture(1),
        input_fixture(2),
        resident_texture_feedback_fixture(),
    ] {
        let (expected, control) = hybrid_run_pixels(dump.clone(), Default::default());
        let (pixels, engine) =
            hybrid_run_pixels(with_large_unrelated_map(dump), Default::default());
        assert_eq!(pixels, expected);
        assert_eq!(engine.executed, control.executed);
        assert_eq!(engine.feedback_retries, control.feedback_retries);
        assert_eq!(engine.mirror_stats.wide_draws, 0);
        assert_eq!(
            engine.mirror_stats.copied_payload_bytes,
            control.mirror_stats.copied_payload_bytes
        );
        assert!(engine.mirror_stats.copied_payload_bytes < 1024 * 1024);
        assert!(engine.mirror_stats.metadata_bytes > 12 * 1024 * 1024);
    }
}

#[test]
#[ignore = "requires Vulkan; unknown shader reads retain full residency and the named budget refusal, pixels and EOP"]
fn bounded_mirror_large_map_unknown_reads_refuse_and_preserve_completion() {
    assert_refusal_preserves_pixels_and_eop(
        with_large_unrelated_map(wide_fixture()),
        "skipped_shader_mirror_budget",
    );
}
