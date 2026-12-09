// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! ES/GS front end (S35 batches 13 and 14) with authored gfx701 fixtures
//! (`tests/support/gs/*.s`, encoded by LLVM 21 llvm-mc). The GS→VS ring is read back the
//! way the Mesa copy shader reads it (`ac_nir_create_gs_copy_shader.c`), so each test
//! checks the ES store layout, the GS input offsets, the GS store layout and the
//! copy-shader vertex ids against one another. No Vulkan, title data or unemups4.
use super::*;
use crate::{Map, PageImages, GPU_READ, GPU_WRITE};
use opgpu_drawstate::state::{self, DrawPacket, PacketState};
use std::collections::HashMap;

const ES: u64 = 0x10000;
const FETCH: u64 = 0x11000;
const GS: u64 = 0x12000;
const TABLE: u64 = 0x20000;
const ESGS: u64 = 0x30000;
const GSVS: u64 = 0x40000;
const RING: u32 = 0x10000;
const VB: u64 = 0x50000;
const IB: u64 = 0x60000;
const END: u64 = 0x70000;

fn es_basic() -> Vec<u32> {
    include!("../tests/support/gs/es_basic.inc")
}
fn es_fetch() -> Vec<u32> {
    include!("../tests/support/gs/es_fetch.inc")
}
fn fetch() -> Vec<u32> {
    include!("../tests/support/gs/fetch.inc")
}
fn gs_tri() -> Vec<u32> {
    include!("../tests/support/gs/gs_tri.inc")
}
fn gs_quad() -> Vec<u32> {
    include!("../tests/support/gs/gs_quad.inc")
}
fn gs_cut() -> Vec<u32> {
    include!("../tests/support/gs/gs_cut.inc")
}
fn gs_cond() -> Vec<u32> {
    include!("../tests/support/gs/gs_cond.inc")
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A V#: base, stride, swizzle, records and word 3 (`0x24fac`: XYZW, FLOAT, 32 bits).
fn vsharp(va: u64, stride: u32, swizzle: bool, records: u32, word3: u32) -> [u32; 4] {
    [
        va as u32,
        (va >> 32) as u32 | stride << 16 | u32::from(swizzle) << 31,
        records,
        word3,
    ]
}

struct Fx {
    maps: Mappings,
    pages: PageImages,
    regs: ShadowRegs,
    packets: PacketState,
    packet: DrawPacket,
    max_vert: u32,
    vert_items: u32,
}

impl Fx {
    /// ES user data: s[0:1] table, s[2:3] fetch pointer. GS user data: s[0:1] table.
    fn new(es: &[u32], gs: &[u32], max_vert: u32, vert_items: u32) -> Fx {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            Map {
                va: ES,
                size: END - ES,
                attr: GPU_READ | GPU_WRITE,
                backing: 1,
                backing_offset: ES,
            },
        )
        .unwrap();
        let mut pages = PageImages::default();
        pages
            .insert(1, ES, vec![0xa5; (END - ES) as usize])
            .unwrap();
        let itemsize = vert_items * max_vert;
        let mut table = Vec::new();
        // ES write: swizzled, ELEMENT_SIZE 4 bytes, INDEX_STRIDE 64, ADD_TID (radeonsi).
        table.extend(vsharp(
            ESGS,
            0,
            true,
            RING,
            0x24fac | 1 << 19 | 3 << 21 | 1 << 23,
        ));
        // GS read: linear.
        table.extend(vsharp(ESGS, 0, false, RING, 0x24fac));
        // GS write: swizzled, STRIDE 4 * itemsize, ELEMENT_SIZE 4, INDEX_STRIDE 16, ADD_TID,
        // NUM_RECORDS 64 (radeonsi build_gsvs_ring_desc).
        table.extend(vsharp(
            GSVS,
            4 * itemsize,
            true,
            64,
            0x24fac | 1 << 19 | 1 << 21 | 1 << 23,
        ));
        // Vertex buffer: dword i = 1000 + i.
        table.extend(vsharp(VB, 4, false, 1024, 0x24fac));
        let vb: Vec<u32> = (0..1024).map(|i| 1000 + i).collect();
        for (va, data) in [
            (ES, words(es)),
            (FETCH, words(&fetch())),
            (GS, words(gs)),
            (TABLE, words(&table)),
            (VB, words(&vb)),
        ] {
            pages.write(1, va, &data).unwrap();
        }
        let mut regs = ShadowRegs::new();
        let w = |regs: &mut ShadowRegs, r: u32, v: &[u32]| {
            regs.write(r, v.iter().copied()).unwrap();
        };
        // ES: 16 VGPRs, 24 SGPRs, VGPR_COMP_CNT 3; four user SGPRs.
        w(&mut regs, reg::SPI_SHADER_PGM_LO_ES, &[(ES >> 8) as u32, 0]);
        w(
            &mut regs,
            reg::SPI_SHADER_PGM_RSRC1_ES,
            &[3 | 2 << 6 | 3 << 24, 4 << 1],
        );
        w(
            &mut regs,
            reg::SPI_SHADER_USER_DATA_ES_0,
            &[TABLE as u32, 0, FETCH as u32, 0],
        );
        // GS: 16 VGPRs, 24 SGPRs; two user SGPRs.
        w(&mut regs, reg::SPI_SHADER_PGM_LO_GS, &[(GS >> 8) as u32, 0]);
        w(
            &mut regs,
            reg::SPI_SHADER_PGM_RSRC1_GS,
            &[3 | 2 << 6, 2 << 1],
        );
        w(
            &mut regs,
            reg::SPI_SHADER_USER_DATA_GS_0,
            &[TABLE as u32, 0],
        );
        // ES real, GS on, VS copy shader; GS_SCENARIO_G, CUT_128, write optimizations
        // (the evidence's 0xb0 and 0x180033).
        w(&mut regs, reg::VGT_SHADER_STAGES_EN, &[0xb0]);
        w(&mut regs, reg::VGT_GS_MODE, &[0x180033]);
        w(&mut regs, reg::VGT_GS_OUT_PRIM_TYPE, &[2]);
        w(&mut regs, reg::VGT_GS_MAX_VERT_OUT, &[max_vert]);
        w(&mut regs, reg::VGT_GS_INSTANCE_CNT, &[0]);
        w(&mut regs, reg::VGT_ESGS_RING_ITEMSIZE, &[4]);
        w(&mut regs, reg::VGT_GSVS_RING_ITEMSIZE, &[itemsize]);
        w(&mut regs, reg::VGT_GS_VERT_ITEMSIZE, &[vert_items, 0, 0, 0]);
        w(&mut regs, reg::VGT_PRIMITIVEID_EN, &[0]);
        w(&mut regs, VGT_INSTANCE_STEP_RATE_0, &[1, 1]);
        w(&mut regs, reg::VGT_PRIMITIVE_TYPE, &[4]);
        w(&mut regs, reg::PA_SU_SC_MODE_CNTL, &[0]);
        Fx {
            maps,
            pages,
            regs,
            packets: PacketState {
                num_instances: Some(1),
                index_type: Some(0),
                ..PacketState::default()
            },
            packet: DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
            max_vert,
            vert_items,
        }
    }

    fn reg(&mut self, r: u32, v: u32) -> &mut Self {
        self.regs.write(r, [v]).unwrap();
        self
    }

    fn auto(&mut self, prim: u32, count: u32) -> &mut Self {
        self.reg(reg::VGT_PRIMITIVE_TYPE, prim);
        self.packet = DrawPacket {
            kind: DrawKind::Auto,
            count,
            initiator: 2,
            predicate: false,
        };
        self
    }

    fn indexed(&mut self, prim: u32, indices: &[u16]) -> &mut Self {
        self.reg(reg::VGT_PRIMITIVE_TYPE, prim);
        let bytes: Vec<u8> = indices.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.pages.write(1, IB, &bytes).unwrap();
        self.packet = DrawPacket {
            kind: DrawKind::Index2 {
                index_addr: IB,
                max_size: indices.len() as u32,
            },
            count: indices.len() as u32,
            initiator: 0,
            predicate: false,
        };
        self
    }

    fn draw(&self) -> DrawState {
        state::derive(&self.regs, &self.packets, self.packet)
    }

    fn prepare(&self) -> Result<Frontend, DrawError> {
        Frontend::prepare(
            &self.maps,
            &self.pages,
            1,
            &self.regs,
            &self.draw(),
            0,
            &mut None,
        )
    }

    /// Every GS wave of the draw; nothing is committed.
    fn run(&mut self) -> Result<Vec<GsWave>, DrawError> {
        let mut front = self.prepare()?;
        let mut txn = Transaction::new(&self.maps, &mut self.pages, 1, 0);
        let mut waves = Vec::new();
        while let Some(w) = front.run_wave(&mut txn)? {
            waves.push(w);
        }
        assert_eq!(front.remaining(), 0);
        Ok(waves)
    }

    /// Output dword `j` of copy-shader vertex `vid`, as the copy shader loads it, from
    /// the wave's own stores only (a byte the wave did not write panics).
    fn component(&self, wave: &GsWave, vid: u32, j: u32) -> u32 {
        let mut bytes = HashMap::new();
        for (va, data) in &wave.stores {
            for (i, b) in data.iter().enumerate() {
                bytes.insert(va + i as u64, *b);
            }
        }
        let va = GSVS + u64::from(vid) * 4 + u64::from(j * self.max_vert * 64);
        let b: Vec<u8> = (0..4)
            .map(|i| {
                *bytes
                    .get(&(va + i))
                    .unwrap_or_else(|| panic!("vertex {vid} dword {j} not written"))
            })
            .collect();
        u32::from_le_bytes(b.try_into().unwrap())
    }

    /// Output primitives of all waves as their component tuples.
    fn primitives(&self, waves: &[GsWave], per: usize) -> Vec<Vec<Vec<u32>>> {
        let mut out = Vec::new();
        for w in waves {
            assert_eq!(w.vertices.len() % per, 0);
            for prim in w.vertices.chunks(per) {
                out.push(
                    prim.iter()
                        .map(|&v| {
                            (0..self.vert_items)
                                .map(|j| self.component(w, v, j))
                                .collect()
                        })
                        .collect(),
                );
            }
        }
        out
    }
}

trait Must<T> {
    fn must(self) -> T;
}
impl<T> Must<T> for Result<T, DrawError> {
    fn must(self) -> T {
        match self {
            Ok(v) => v,
            Err(DrawError::Skip(why)) => panic!("refused: {why}"),
            Err(DrawError::Fault(f)) => panic!("fault: {f:?}"),
        }
    }
}

fn refused<T>(r: Result<T, DrawError>, reason: &str) {
    match r {
        Err(DrawError::Skip(why)) => assert_eq!(why, reason),
        Err(DrawError::Fault(f)) => panic!("expected {reason}, got fault {f:?}"),
        Ok(_) => panic!("expected {reason}, got success"),
    }
}

/// Input vertex `v` of instance `i` through es_basic + gs_tri at primitive `p`.
fn tri_vertex(v: u32, instance: u32, p: u32) -> Vec<u32> {
    vec![10 * v, 10 * v + 1, instance, p]
}

#[test]
fn triangle_list_passthrough_across_waves_and_ring_sizes() {
    // 70 triangles. With 210 distinct vertices one ES wave (64 vertices, the ring size
    // unknown) holds 21 triangles and three ES waves hold 64. With a shared 40-vertex
    // pattern the deduplicated ES vertices always fit and only the GS wave limit applies.
    let distinct: Vec<u16> = (0..210).collect();
    let shared: Vec<u16> = (0..70u16)
        .flat_map(|t| [t % 40, (t * 7 + 1) % 40, (t * 13 + 2) % 40])
        .collect();
    for (indices, ring, per_wave) in [
        (&distinct, None, 21usize),
        (&distinct, Some(0x10000 / 256), 64),
        (&shared, None, 64),
    ] {
        let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
        fx.indexed(4, indices);
        if let Some(size) = ring {
            fx.reg(VGT_ESGS_RING_SIZE, size)
                .reg(VGT_GSVS_RING_SIZE, size);
        }
        let waves = fx.run().must();
        assert_eq!(
            waves.iter().map(|w| w.lanes as usize).collect::<Vec<_>>(),
            (0..70)
                .step_by(per_wave)
                .map(|s| per_wave.min(70 - s))
                .collect::<Vec<_>>()
        );
        assert!(waves.iter().all(|w| w.emitted.iter().all(|&n| n == 3)));
        let prims = fx.primitives(&waves, 3);
        assert_eq!(prims.len(), 70);
        for (t, prim) in prims.iter().enumerate() {
            let tri = &indices[t * 3..t * 3 + 3];
            for k in 0..3 {
                assert_eq!(
                    prim[k],
                    tri_vertex(u32::from(tri[k]), 0, t as u32),
                    "{t}/{k}"
                );
            }
        }
        // Copy-shader ids follow the swizzled layout: lane t, vertex k at
        // (t / 16) * ITEMSIZE * 16 + k * 16 + t % 16.
        assert_eq!(&waves[0].vertices[..6], &[0, 16, 32, 1, 17, 33]);
        assert_eq!(waves[0].vertices[16 * 3], 12 * 16);
    }
}

#[test]
fn triangle_strip_input_presents_odd_primitives_in_vulkan_order() {
    let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
    fx.auto(6, 6);
    let waves = fx.run().must();
    let prims = fx.primitives(&waves, 3);
    // Khronos "Triangle Strips": p_i = {v_i, v_{i+1+i%2}, v_{i+2-i%2}}.
    let expected = [[0, 1, 2], [1, 3, 2], [2, 3, 4], [3, 5, 4]];
    assert_eq!(prims.len(), 4);
    for (p, (prim, e)) in prims.iter().zip(expected).enumerate() {
        for k in 0..3 {
            assert_eq!(prim[k], tri_vertex(e[k], 0, p as u32));
        }
    }
}

#[test]
fn point_to_quad_expansion_keeps_strip_winding_and_provoking_vertex() {
    for last in [false, true] {
        let mut fx = Fx::new(&es_basic(), &gs_quad(), 4, 2);
        fx.auto(1, 70)
            .reg(reg::PA_SU_SC_MODE_CNTL, u32::from(last) << 19);
        let waves = fx.run().must();
        assert_eq!(waves.len(), 2);
        let prims = fx.primitives(&waves, 3);
        assert_eq!(prims.len(), 140);
        for (p, pair) in prims.chunks(2).enumerate() {
            let k = |k: u32| vec![10 * p as u32 + k, k];
            // Both list triangles put the selected flat corner first. Rotations keep
            // the winding, including the reversed odd strip triangle.
            if last {
                assert_eq!(pair[0], [k(2), k(0), k(1)]);
                assert_eq!(pair[1], [k(3), k(2), k(1)]);
            } else {
                assert_eq!(pair[0], [k(0), k(1), k(2)]);
                assert_eq!(pair[1], [k(1), k(3), k(2)]);
            }
        }
    }
}

#[test]
fn partial_es_and_gs_waves_observe_only_launched_lanes_in_exec() {
    let mut es = es_basic();
    // s_bcnt1_i32_b64 s16, exec; v_mov_b32 v3, s16. Export the ES population in c2.
    es.splice(0..0, [0xbe90107e, 0x7e060210]);
    let mut gs = gs_tri();
    // s_bcnt1_i32_b64 s16, exec; v_mov_b32 v2, s16. Export the GS population in c3.
    gs.splice(0..0, [0xbe90107e, 0x7e040210]);
    for triangles in [1, 21, 22, 64, 70] {
        for ring in [None, Some(0x10000 / 256)] {
            let mut fx = Fx::new(&es, &gs, 3, 4);
            fx.auto(4, triangles * 3);
            if let Some(size) = ring {
                fx.reg(VGT_ESGS_RING_SIZE, size);
            }
            let waves = fx.run().must();
            let mut first = 0;
            for w in &waves {
                for (lane, prim) in w.vertices.as_chunks::<3>().0.iter().enumerate() {
                    for (k, &vid) in prim.iter().enumerate() {
                        let vertex = 3 * (first + lane as u32) + k as u32;
                        let es_chunk = (3 * lane as u32 + k as u32) / 64;
                        let es_lanes = (w.lanes * 3 - es_chunk * 64).min(64);
                        assert_eq!(fx.component(w, vid, 0), 10 * vertex);
                        assert_eq!(fx.component(w, vid, 2), es_lanes);
                        assert_eq!(fx.component(w, vid, 3), w.lanes);
                    }
                }
                // Inactive lanes also must not perform stores under the initial EXEC.
                let bytes = |lo, hi| {
                    w.stores
                        .iter()
                        .filter(|(va, _)| (lo..hi).contains(va))
                        .map(|(_, b)| b.len())
                        .sum::<usize>()
                };
                assert_eq!(bytes(ESGS, GSVS), w.lanes as usize * 3 * 3 * 4);
                assert_eq!(bytes(GSVS, VB), w.lanes as usize * 3 * 4 * 4);
                first += w.lanes;
            }
            assert_eq!(first, triangles);
        }
    }
    // Include a single ES lane as well as a full wave followed by one active lane.
    // Replace the vertex-id multiplication with the scalar population in c0.
    let mut es = es_basic();
    es.splice(2..3, [0xbe90107e, 0x7e080210]);
    for points in [1, 63, 64, 65] {
        let mut fx = Fx::new(&es, &gs_quad(), 4, 2);
        fx.auto(1, points);
        let waves = fx.run().must();
        for w in &waves {
            for quad in w.vertices.as_chunks::<6>().0 {
                assert_eq!(fx.component(w, quad[0], 0), w.lanes);
            }
        }
    }
}

#[test]
fn primitive_budget_precedes_index_allocations_and_reads() {
    for prim in [1, 2, 4, 6] {
        for kind in [
            DrawKind::Auto,
            DrawKind::Index2 {
                index_addr: IB,
                max_size: u32::MAX,
            },
            DrawKind::IndexOffset2 {
                offset: 0,
                max_size: u32::MAX,
            },
        ] {
            let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
            fx.auto(prim, u32::MAX);
            fx.packet.kind = kind;
            fx.packet.initiator = if matches!(kind, DrawKind::Auto) { 2 } else { 0 };
            // No shader or index fetch may happen for an over-budget packet.
            fx.maps.unmap(1, ES, END - ES).unwrap();
            refused(fx.prepare(), "skipped_gs_primitive_budget");
        }
    }
}

#[test]
fn primitive_budget_counts_complete_primitives_and_instances() {
    let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
    fx.auto(4, 3);
    fx.packets.num_instances = Some(0);
    assert_eq!(fx.prepare().must().remaining(), 1);
    for (prim, count) in [
        (1, MAX_PRIMS),
        (2, MAX_PRIMS * 2 + 1),
        (4, MAX_PRIMS * 3 + 2),
        (6, MAX_PRIMS + 2),
    ] {
        let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
        fx.auto(prim, count as u32);
        assert_eq!(fx.prepare().must().remaining() as u64, MAX_PRIMS);
        fx.packet.count += if prim == 6 { 1 } else { prim.min(3) };
        refused(fx.prepare(), "skipped_gs_primitive_budget");
        fx.auto(prim, count as u32);
        fx.packets.num_instances = Some(2);
        refused(fx.prepare(), "skipped_gs_primitive_budget");
        fx.auto(prim, 3);
        fx.packets.num_instances = Some(u32::MAX);
        refused(fx.prepare(), "skipped_gs_primitive_budget");
    }
    // Incomplete trailing vertices do not make a draw empty: its complete
    // primitives still count once per instance, before any shader/index reads.
    // Packet NUM_INSTANCES=0 is one effective instance (CIK VGT_NUM_INSTANCES).
    // Only zero complete primitives make these packet-derived draws empty.
    for (prim, count, instances, reason) in [
        (2, 3, u32::MAX, "skipped_gs_primitive_budget"),
        (4, 4, u32::MAX, "skipped_gs_primitive_budget"),
        (4, 5, u32::MAX, "skipped_gs_primitive_budget"),
        (6, 3, u32::MAX, "skipped_gs_primitive_budget"),
        (1, u32::MAX, 0, "skipped_gs_primitive_budget"),
        (1, 0, u32::MAX, "skipped_empty_draw"),
        (2, 1, u32::MAX, "skipped_empty_draw"),
        (4, 2, u32::MAX, "skipped_empty_draw"),
        (6, 2, u32::MAX, "skipped_empty_draw"),
    ] {
        let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
        fx.auto(prim, count);
        fx.packets.num_instances = Some(instances);
        fx.maps.unmap(1, ES, END - ES).unwrap();
        refused(fx.prepare(), reason);
    }

    // A genuinely zero effective count still short-circuits before any reads.
    let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
    fx.auto(1, u32::MAX);
    let mut d = state::derive(&fx.regs, &fx.packets, fx.packet);
    d.draw.instances = 0;
    fx.maps.unmap(1, ES, END - ES).unwrap();
    refused(
        Frontend::prepare(&fx.maps, &fx.pages, 1, &fx.regs, &d, 0, &mut None),
        "skipped_empty_draw",
    );
}

#[test]
fn emit_cut_restarts_the_strip() {
    for last in [false, true] {
        let mut fx = Fx::new(&es_basic(), &gs_cut(), 7, 2);
        fx.auto(1, 3)
            .reg(reg::PA_SU_SC_MODE_CNTL, u32::from(last) << 19);
        let waves = fx.run().must();
        assert_eq!(waves[0].emitted, [7, 7, 7]);
        let prims = fx.primitives(&waves, 3);
        assert_eq!(prims.len(), 9);
        for (p, three) in prims.chunks(3).enumerate() {
            let k = |k: u32| vec![10 * p as u32 + k, k];
            let expected = if last {
                [[2, 0, 1], [3, 2, 1], [6, 4, 5]]
            } else {
                [[0, 1, 2], [1, 3, 2], [4, 5, 6]]
            };
            // No triangle joins vertex 3 to vertices 4 and 5 across the cut.
            for (tri, ids) in three.iter().zip(expected) {
                assert_eq!(*tri, ids.map(k));
            }
        }
    }
}

#[test]
fn emits_follow_exec_and_points_and_lines_assemble() {
    let mut fx = Fx::new(&es_basic(), &gs_cond(), 1, 1);
    fx.auto(1, 10).reg(reg::VGT_GS_OUT_PRIM_TYPE, 0);
    let waves = fx.run().must();
    assert_eq!(waves[0].emitted, [1, 0, 1, 0, 1, 0, 1, 0, 1, 0]);
    let points = fx.primitives(&waves, 1);
    assert_eq!(
        points,
        (0..10)
            .step_by(2)
            .map(|p| vec![vec![10 * p]])
            .collect::<Vec<_>>()
    );
    // The same quad emitted as a line strip: three segments per point.
    let mut fx = Fx::new(&es_basic(), &gs_quad(), 4, 2);
    fx.auto(1, 2).reg(reg::VGT_GS_OUT_PRIM_TYPE, 1);
    let waves = fx.run().must();
    assert_eq!(
        waves[0].vertices,
        [0, 16, 16, 32, 32, 48, 1, 17, 17, 33, 33, 49]
    );
}

#[test]
fn instanced_draw_with_fetch_subroutine() {
    let mut fx = Fx::new(&es_fetch(), &gs_tri(), 3, 4);
    fx.indexed(4, &[0, 1, 2, 2, 1, 3]);
    fx.packets.num_instances = Some(3);
    fx.reg(VGT_INSTANCE_STEP_RATE_0, 2);
    let waves = fx.run().must();
    assert_eq!(waves.len(), 1);
    let prims = fx.primitives(&waves, 3);
    assert_eq!(prims.len(), 6);
    for (n, prim) in prims.iter().enumerate() {
        let (instance, p) = (n as u32 / 2, n as u32 % 2);
        let tri = [[0, 1, 2], [2, 1, 3]][p as usize];
        for k in 0..3 {
            // The fetch shader loaded 1000 + v; primitive ids restart per instance.
            let v = 1000 + tri[k];
            assert_eq!(prim[k], vec![v, v + 1, instance, p]);
        }
    }
    // A zero step rate is refused (v1 = InstanceID / StepRate0).
    fx.reg(VGT_INSTANCE_STEP_RATE_0, 0);
    refused(fx.prepare(), "skipped_gs_step_rate");
}

#[test]
fn max_vertex_bound_is_enforced() {
    // VGT_GS_MAX_VERT_OUT 3 but the quad GS emits four vertices.
    let mut fx = Fx::new(&es_basic(), &gs_quad(), 3, 2);
    fx.auto(1, 1);
    refused(fx.run(), "skipped_gs_max_vert_out_exceeded");
    // CUT_MODE 128 cannot hold 129 vertices.
    let mut fx = Fx::new(&es_basic(), &gs_quad(), 129, 2);
    fx.auto(1, 1);
    refused(fx.prepare(), "skipped_gs_max_vert_out");
}

#[test]
fn ring_overflow_is_refused_by_name() {
    // One ES wave needs ITEMSIZE 4 * 4 * 64 = 1024 bytes; one GS wave 4 * 12 * 64 = 3072.
    let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
    fx.reg(VGT_ESGS_RING_SIZE, 1024 / 256 - 1);
    refused(fx.prepare(), "skipped_gs_esgs_ring_overflow");
    let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
    fx.reg(VGT_ESGS_RING_SIZE, 1024 / 256)
        .reg(VGT_GSVS_RING_SIZE, 3072 / 256 - 1);
    refused(fx.prepare(), "skipped_gs_gsvs_ring_overflow");
    // Exactly one wave of each fits.
    fx.reg(VGT_GSVS_RING_SIZE, 3072 / 256);
    assert_eq!(fx.prepare().must().config().es_waves, 1);
    // A ring larger than the region the module may journal.
    let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
    fx.reg(reg::VGT_ESGS_RING_ITEMSIZE, 0x7fff);
    refused(fx.prepare(), "skipped_gs_ring_budget");
}

#[test]
fn register_state_refusals() {
    let cases: [(u32, u32, &str); 7] = [
        (reg::VGT_GS_MODE, 0x180031, "skipped_gs_mode"),
        (reg::VGT_GS_MODE, 0x180033 | 1 << 18, "skipped_gs_mode"),
        (reg::VGT_GS_MODE, 0x180033 | 1 << 21, "skipped_gs_mode"),
        (
            reg::VGT_GS_INSTANCE_CNT,
            1 | 2 << 2,
            "skipped_gs_instancing",
        ),
        (reg::VGT_GSVS_RING_ITEMSIZE, 13, "skipped_gs_itemsize"),
        (VGT_GS_VERT_ITEMSIZE_1, 1, "skipped_gs_stream"),
        (reg::VGT_GS_OUT_PRIM_TYPE, 3, "skipped_gs_out_prim"),
    ];
    for (r, v, reason) in cases {
        let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
        fx.reg(r, v);
        refused(fx.prepare(), reason);
        refused(config(&fx.regs, &fx.draw()), reason);
    }
    let mut fx = Fx::new(&es_basic(), &gs_tri(), 3, 4);
    assert!(config(&fx.regs, &fx.draw()).is_ok());
    for (prim, reason) in [(3, "skipped_gs_input_prim"), (12, "skipped_gs_input_prim")] {
        fx.auto(prim, 4);
        refused(fx.prepare(), reason);
    }
    // Tessellation or a real VS is not this pipeline.
    fx.reg(reg::VGT_SHADER_STAGES_EN, 0xb0 | 1 << 2);
    assert!(!is_legacy_gs(&fx.draw()));
    fx.reg(reg::VGT_SHADER_STAGES_EN, 0x30);
    assert!(!is_legacy_gs(&fx.draw()));
    // Missing state is never a zero.
    let mut regs = ShadowRegs::new();
    regs.write(reg::VGT_SHADER_STAGES_EN, [0xb0]).unwrap();
    let d = state::derive(&regs, &fx.packets, fx.packet);
    refused(config(&regs, &d), "skipped_gs_missing_mode");
}

#[test]
fn message_contract_violations_are_refused() {
    let patch = |from: u32, to: u32| {
        let mut gs = gs_quad();
        let at = gs.iter().position(|&w| w == from).unwrap();
        gs[at] = to;
        gs
    };
    const DONE: u32 = 0xbf900003;
    const EMIT: u32 = 0xbf900022;
    const NOP: u32 = 0xbf800000;
    for (gs, reason) in [
        (patch(DONE, NOP), "skipped_gs_done_missing"),
        // Stream 1.
        (patch(EMIT, EMIT | 1 << 8), "skipped_gs_stream"),
        // GS op NOP is for GS_DONE only.
        (patch(EMIT, 0xbf900002), "skipped_gs_message"),
        // Interrupt message.
        (patch(EMIT, 0xbf900001), "skipped_gs_message"),
        // M0 from gs2vs_offset (0) instead of the wave id: s_mov_b32 m0, s2.
        (patch(0xbefc0303, 0xbefc0302), "skipped_gs_message_wave_id"),
    ] {
        let mut fx = Fx::new(&es_basic(), &gs, 4, 2);
        fx.auto(1, 1);
        refused(fx.run(), reason);
    }
    // The ES may not send messages.
    let mut es = es_basic();
    es.insert(es.len() - 1, EMIT);
    let mut fx = Fx::new(&es, &gs_quad(), 4, 2);
    fx.auto(1, 1);
    refused(fx.prepare(), "skipped_gs_admission");
}

#[test]
fn undefined_launch_registers_and_lane_identity_are_refused() {
    // gs_quad reads s3 (wave id) and v0; with an ES that reads s5 (outside its launch).
    let mut es = es_basic();
    // v_mov_b32 v6, s5 ; buffer_store would not be needed: a read is enough.
    es.insert(0, 0x7e0c0205);
    let mut fx = Fx::new(&es, &gs_quad(), 4, 2);
    fx.auto(1, 1);
    refused(fx.prepare(), "skipped_gs_admission");
    // v_mbcnt_lo_u32_b32 v6, -1, 0 (VOP3).
    let mut gs = gs_quad();
    gs.splice(0..0, [0xd2460006, 0x000100c1]);
    let mut fx = Fx::new(&es_basic(), &gs, 4, 2);
    fx.auto(1, 1);
    refused(fx.prepare(), "skipped_gs_lane_identity");
}

#[test]
fn prepare_writes_nothing_and_commit_publishes_the_last_wave() {
    let mut fx = Fx::new(&es_basic(), &gs_quad(), 4, 2);
    fx.auto(1, 70);
    let before = {
        let mut b = vec![0; 0x20000];
        fx.maps.read(&fx.pages, 1, ESGS, &mut b).unwrap();
        b
    };
    let mut front = fx.prepare().must();
    let mut txn = Transaction::new(&fx.maps, &mut fx.pages, 1, 0);
    let mut last = None;
    while let Some(w) = front.run_wave(&mut txn).must() {
        last = Some(w);
    }
    let last = last.unwrap();
    txn.commit().unwrap();
    let mut after = vec![0; 0x20000];
    fx.maps.read(&fx.pages, 1, ESGS, &mut after).unwrap();
    assert_ne!(before, after);
    // The committed GSVS ring holds the last wave (points 64..69) at its vertex ids.
    let vid = last.vertices[0];
    let at = (GSVS - ESGS) as usize + vid as usize * 4;
    assert_eq!(after[at..at + 4], 640u32.to_le_bytes());
}

#[test]
fn unmapped_ring_is_a_fault_not_a_refusal() {
    let mut fx = Fx::new(&es_basic(), &gs_quad(), 4, 2);
    fx.auto(1, 1);
    fx.maps.unmap(1, GSVS, 0x10000).unwrap();
    assert!(matches!(fx.run(), Err(DrawError::Fault(_))));
}

#[test]
fn primitive_layers_are_uniform_and_inside_the_view() {
    let layer = |v: u32| [0, 0, 0, 3, 3, 3, 1, 2, 1][v as usize];
    let check = |vertices: &[u32], limit| match check_primitive_layers(vertices, layer, limit) {
        Ok(()) => "ok",
        Err(DrawError::Skip(reason)) => reason,
        Err(e) => panic!("{e:?}"),
    };
    assert_eq!(check(&[0, 1, 2, 3, 4, 5], 4), "ok");
    // Layer 3 of a three-slice view.
    assert_eq!(check(&[0, 1, 2, 3, 4, 5], 3), "skipped_gs_layer_range");
    // Mixed layers in one triangle, even when every value is in range.
    assert_eq!(check(&[0, 1, 2, 6, 7, 8], 4), "skipped_gs_layer_varying");
    // A shared vertex with one layer serves triangles of that layer only.
    assert_eq!(check(&[6, 8, 6], 2), "ok");
    assert_eq!(check(&[], 1), "ok");
}
