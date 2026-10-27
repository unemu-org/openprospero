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
        ctx: fixture::CTX,
        colour: true,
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
