// SPDX-License-Identifier: BSD-2-Clause
//! CPU index/prepass inputs only. Shader exports still execute on the GPU:
//! unknown vertex-buffer generations never justify reusing computed exports.
use super::*;
use std::{collections::VecDeque, sync::Arc};

#[derive(PartialEq, Eq)]
struct Key {
    ctx: u32,
    draw: state::Draw,
    primitive: u32,
    offset: u32,
    restart: Option<u32>,
    last: bool,
}
pub(super) struct Geometry {
    pub vertices: Vec<u32>,
    pub bytes: Arc<[u8]>,
}
impl Geometry {
    fn storage_bytes(&self) -> usize {
        self.vertices.capacity() * std::mem::size_of::<u32>() + self.bytes.len()
    }
}
struct Entry {
    key: Key,
    spans: Vec<(u32, u64, usize, Option<u64>)>,
    input: Vec<u8>,
    output: Arc<Geometry>,
}
#[derive(Default)]
pub(super) struct Cache {
    entries: VecDeque<Entry>,
    bytes: usize,
}
const BUDGET: usize = 16 * 1024 * 1024;
impl Cache {
    pub fn prepare(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
        profile: &opgpu_vulkan::PreparationProfile,
    ) -> Result<Arc<Geometry>, DrawError> {
        let key = Key {
            ctx,
            draw: d.draw,
            primitive: d.primitive_type,
            offset: d.index_offset,
            restart: d.restart_index,
            last: d.raster.su_sc_mode_cntl & (1 << 19) != 0,
        };
        let range = index_range(d)?;
        let mark = profile.mark();
        // Revalidate MAP authority, backing extent, and the pending-output read
        // barrier on every hit. Generation values never bypass a host consumer.
        let spans = if let Some((va, len)) = range {
            maps.read_segments(ctx, va, len)?
                .into_iter()
                .map(|(id, off, n)| {
                    backing
                        .check(id, off, n, false)
                        .and_then(|()| backing.guard_read(id, off, n))
                        .and_then(|()| backing.generation(id, off, n))
                        .map(|v| (id, off, n, v))
                        .map_err(|e| DrawError::Fault(Fault::address(va, len as u64, e)))
                })
                .collect::<Result<Vec<_>, _>>()?
        } else {
            Vec::new()
        };
        let candidate = self.entries.iter().position(|e| e.key == key);
        let tracked = spans.iter().all(|s| s.3.is_some());
        let mut input = Vec::new();
        if !candidate.is_some_and(|i| tracked && self.entries[i].spans == spans) {
            if let Some((va, len)) = range {
                input.resize(len, 0);
                maps.read(backing, ctx, va, &mut input)?;
            }
        } else {
            let output = self.entries[candidate.unwrap()].output.clone();
            profile.count(opgpu_vulkan::PrepCounter::GeometryHits, 1);
            profile.finish(mark, PrepPhase::VertexInput, 0);
            return Ok(output);
        }
        profile.finish(mark, PrepPhase::VertexInput, 0);
        if let Some(i) = candidate.filter(|&i| self.entries[i].input == input) {
            let entry = &mut self.entries[i];
            // A remap can fragment equal index bytes into many more spans.
            // Keep the metadata bound even on this content-equality path.
            entry.spans = if spans.len() <= 4096 {
                spans
            } else {
                Vec::new()
            };
            profile.count(opgpu_vulkan::PrepCounter::GeometryHits, 1);
            return Ok(entry.output.clone());
        }
        profile.count(opgpu_vulkan::PrepCounter::GeometryMisses, 1);
        let vertices = triangle_vertices_from(d, &input)?;
        let bytes = vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
        let output = Arc::new(Geometry { vertices, bytes });
        let size = input.capacity() + output.storage_bytes();
        if size <= BUDGET && spans.len() <= 4096 {
            if let Some(i) = candidate {
                let old = self.entries.remove(i).unwrap();
                self.bytes -= old.input.capacity() + old.output.storage_bytes();
            }
            while self.entries.len() >= 64 || self.bytes + size > BUDGET {
                let old = self.entries.pop_front().unwrap();
                self.bytes -= old.input.capacity() + old.output.storage_bytes();
            }
            self.bytes += size;
            self.entries.push_back(Entry {
                key,
                spans,
                input,
                output: output.clone(),
            });
        }
        Ok(output)
    }
}

pub(super) fn index_range(d: &DrawState) -> Result<Option<(u64, usize)>, DrawError> {
    if draw_vertex_count(d)? == 0 {
        return Ok(None);
    }
    let offset_and_size = match d.draw.kind {
        DrawKind::Auto => return Ok(None),
        DrawKind::IndexOffset2 { offset, max_size } => (offset, max_size),
        DrawKind::Index2 { max_size, .. } => (0, max_size),
        _ => return skip("skipped_draw_class"),
    };
    if d.draw.index_type & !1 != 0 || d.restart_index.is_some() {
        return skip("skipped_index_type_or_restart");
    }
    let input = draw_input_count(d);
    if offset_and_size
        .0
        .checked_add(input)
        .is_none_or(|n| n > offset_and_size.1)
    {
        return skip("skipped_index_extent");
    }
    Ok(Some((
        d.draw.first_index_addr().unwrap(),
        input as usize * d.draw.index_bytes() as usize,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};

    #[test]
    #[ignore = "CPU-only preparation microbenchmark; run in release mode with --nocapture"]
    fn cpu_preparation_hot_benchmark() {
        use std::{hint::black_box, time::Instant};
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for n in 0..4096 {
            maps.map(
                1,
                Map {
                    va: 0x10000000 + n * 4096,
                    size: 4096,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 1,
                    backing_offset: n * 4096,
                },
            )
            .unwrap();
        }
        let pending: Vec<_> = (0..32)
            .map(|n| (1, n * 131072, n * 131072 + 262144))
            .collect();
        let aliases = maps.physical_aliases(1, &pending).unwrap();
        let mut d = state();
        d.draw.kind = DrawKind::Auto;
        d.draw.count = 8192;
        let pages = PageImages::default();
        let mut geometry = Cache::default();
        let mut feedback = crate::feedback::Cache::default();
        let profile = Default::default();
        let mut timings = [[0u128; 3]; 2];
        const SUBMITS: usize = 128;
        for hot in [false, true] {
            for _ in 0..SUBMITS {
                for _ in 0..22 {
                    let at = Instant::now();
                    if hot {
                        black_box(prepare(&mut geometry, &maps, &pages, 1, &d));
                    } else {
                        let vertices = triangle_vertices(&maps, &pages, 1, &d).unwrap_or_default();
                        let bytes: Vec<u8> =
                            vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
                        black_box((vertices, bytes));
                    }
                    timings[hot as usize][0] += at.elapsed().as_nanos();
                    let at = Instant::now();
                    if hot {
                        black_box(maps.physical_aliases(1, &pending).unwrap());
                    } else {
                        let mut a = Vec::new();
                        for m in maps.entries(1).unwrap().iter() {
                            for &(id, lo, hi) in &pending {
                                let lo = lo.max(m.backing_offset);
                                let hi = hi.min(m.backing_offset + m.size);
                                if id == m.backing && lo < hi {
                                    a.push((
                                        m.va + lo - m.backing_offset,
                                        m.va + hi - m.backing_offset,
                                    ));
                                }
                            }
                        }
                        a.sort_unstable();
                        a.dedup();
                        black_box(a);
                    }
                    timings[hot as usize][1] += at.elapsed().as_nanos();
                    let at = Instant::now();
                    if hot {
                        black_box(feedback.get(&aliases, &profile));
                    } else {
                        black_box(crate::feedback::Table::new(&aliases));
                    }
                    timings[hot as usize][2] += at.elapsed().as_nanos();
                }
            }
        }
        for (arm, phases) in ["uncached", "cached"].iter().zip(timings) {
            eprintln!("cpu_prep_bench arm={arm} submits={SUBMITS} draws=22 geometry_us={} aliases_us={} feedback_us={}",
                phases[0] / SUBMITS as u128 / 1000, phases[1] / SUBMITS as u128 / 1000,
                phases[2] / SUBMITS as u128 / 1000);
        }
    }

    fn state() -> DrawState {
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::VGT_PRIMITIVE_TYPE, [6]).unwrap();
        let mut d = state::derive(
            &regs,
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 4,
                initiator: 2,
                predicate: false,
            },
        );
        d.draw.kind = DrawKind::Index2 {
            index_addr: 4096,
            max_size: 4,
        };
        d.draw.index_type = 1;
        d
    }
    fn fixture() -> (Mappings, PageImages, DrawState) {
        let mut maps = Mappings::default();
        for ctx in [1, 2] {
            maps.create(ctx).unwrap();
            maps.map(
                ctx,
                Map {
                    va: 4096,
                    size: 64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: ctx,
                    backing_offset: 0,
                },
            )
            .unwrap();
        }
        let mut pages = PageImages::default();
        for id in [1, 2] {
            let mut bytes = vec![0; 64];
            for (i, v) in [1u32, 2, 3, 4].iter().enumerate() {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            pages.insert(id, 0, bytes).unwrap();
        }
        (maps, pages, state())
    }
    fn prepare(
        cache: &mut Cache,
        maps: &Mappings,
        b: &impl Backing,
        ctx: u32,
        d: &DrawState,
    ) -> Arc<Geometry> {
        cache
            .prepare(maps, b, ctx, d, &Default::default())
            .unwrap_or_else(|_| panic!("geometry"))
    }
    // The live shared backing deliberately exposes no generation proof.
    struct Untracked<'a>(&'a PageImages);
    impl Backing for Untracked<'_> {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.0.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, out)
        }
        fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
            unreachable!()
        }
    }
    #[test]
    fn geometry_tracked_and_untracked_hits_recheck_bytes_aliases_and_authority() {
        for tracked in [false, true] {
            let (mut maps, mut pages, d) = fixture();
            let mut cache = Cache::default();
            let get = |cache: &mut Cache, maps: &Mappings, pages: &PageImages| {
                if tracked {
                    prepare(cache, maps, pages, 1, &d)
                } else {
                    prepare(cache, maps, &Untracked(pages), 1, &d)
                }
            };
            let first = get(&mut cache, &maps, &pages);
            assert_eq!(first.vertices, [1, 2, 3, 2, 4, 3]);
            assert_eq!(
                first.bytes.as_ref(),
                [1u32, 2, 3, 2, 4, 3]
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>()
            );
            assert!(Arc::ptr_eq(&first, &get(&mut cache, &maps, &pages)));
            pages.write(1, 0, &9u32.to_le_bytes()).unwrap();
            let changed = get(&mut cache, &maps, &pages);
            assert!(!Arc::ptr_eq(&first, &changed));
            assert_eq!(changed.vertices, [9, 2, 3, 2, 4, 3]);
            // Same VA in another context names another physical input.
            let other = prepare(&mut cache, &maps, &pages, 2, &d);
            assert_eq!(other.vertices, first.vertices);
            // A pending publication must block even a generation-certified hit.
            let backing = DrawBacking::new(&mut pages, vec![(1, 0, 16)], vec![]);
            assert!(cache
                .prepare(&maps, &backing, 1, &d, &Default::default())
                .is_err());
            assert!(backing.blocked());
            drop(backing);
            maps.attr(1, 4096, 64, GPU_WRITE).unwrap();
            assert!(cache
                .prepare(&maps, &pages, 1, &d, &Default::default())
                .is_err());
            maps.unmap(1, 4096, 64).unwrap();
            maps.map(
                1,
                Map {
                    va: 4096,
                    size: 64,
                    attr: GPU_READ,
                    backing: 2,
                    backing_offset: 0,
                },
            )
            .unwrap();
            assert_eq!(get(&mut cache, &maps, &pages).vertices, first.vertices);
            maps.destroy(1).unwrap();
            assert!(cache
                .prepare(&maps, &pages, 1, &d, &Default::default())
                .is_err());
        }
    }
    #[test]
    fn geometry_every_expansion_state_input_and_bounds() {
        let (maps, pages, d) = fixture();
        let mut cache = Cache::default();
        let first = prepare(&mut cache, &maps, &pages, 1, &d);
        for which in 0..5 {
            let mut d = d.clone();
            match which {
                0 => d.primitive_type = 4,
                1 => d.index_offset = 8,
                2 => d.raster.su_sc_mode_cntl ^= 1 << 19,
                3 => d.draw.count = 3,
                _ => d.draw.kind = DrawKind::Auto,
            }
            let next = prepare(&mut cache, &maps, &pages, 1, &d);
            assert!(!Arc::ptr_eq(&first, &next));
            assert_eq!(
                next.vertices,
                triangle_vertices(&maps, &pages, 1, &d).unwrap_or_default()
            );
        }
        let mut bad = d.clone();
        bad.restart_index = Some(4);
        assert!(cache
            .prepare(&maps, &pages, 1, &bad, &Default::default())
            .is_err());
        bad = d.clone();
        bad.draw.index_type = 8;
        assert!(cache
            .prepare(&maps, &pages, 1, &bad, &Default::default())
            .is_err());
        for n in 0..100 {
            let mut d = d.clone();
            d.index_offset = n;
            prepare(&mut cache, &maps, &pages, 1, &d);
        }
        assert!(cache.entries.len() <= 64 && cache.bytes <= BUDGET);
    }
    #[test]
    fn equal_index_bytes_after_fragmented_remap_keep_the_metadata_bound() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            Map {
                va: 4096,
                size: 8192,
                attr: GPU_READ,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![0; 8192]).unwrap();
        let mut d = state();
        d.draw.count = 1250;
        d.draw.kind = DrawKind::Index2 {
            index_addr: 4096,
            max_size: 1250,
        };
        let mut cache = Cache::default();
        let first = prepare(&mut cache, &maps, &pages, 1, &d);
        maps.unmap(1, 4096, 8192).unwrap();
        for n in 0..5000 {
            maps.map(
                1,
                Map {
                    va: 4096 + n,
                    size: 1,
                    attr: GPU_READ,
                    backing: 1,
                    backing_offset: n,
                },
            )
            .unwrap();
        }
        let next = prepare(&mut cache, &maps, &pages, 1, &d);
        assert!(Arc::ptr_eq(&first, &next));
        assert!(cache.entries.iter().all(|e| e.spans.len() <= 4096));
        assert_eq!(
            cache.bytes,
            cache
                .entries
                .iter()
                .map(|e| e.input.capacity() + e.output.storage_bytes())
                .sum::<usize>()
        );
    }
    #[test]
    fn geometry_cp_write_dma_and_eop_invalidate_through_physical_aliases() {
        use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
        struct Sink;
        impl crate::Sink for Sink {
            fn event(&mut self, _: crate::Event) {}
            fn log(&mut self, _: crate::Log) {}
        }
        for tracked in [true, false] {
            let (mut maps, mut pages, d) = fixture();
            maps.map(
                1,
                Map {
                    va: 8192,
                    size: 64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 1,
                    backing_offset: 0,
                },
            )
            .unwrap();
            maps.map(
                1,
                Map {
                    va: 0x10000,
                    size: 4096,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 9,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(9, 0, vec![0; 4096]).unwrap();
            let mut runtime = crate::Runtime::default();
            runtime.create(1).unwrap();
            runtime.device.mappings = maps;
            let maps = &runtime.device.mappings;
            let mut cache = Cache::default();
            let mut old = prepare(&mut cache, maps, &pages, 1, &d);
            for (n, opcode) in [op::WRITE_DATA, op::DMA_DATA, op::EVENT_WRITE_EOP]
                .into_iter()
                .enumerate()
            {
                let value = n as u32 + 9;
                let commands = if opcode == op::WRITE_DATA {
                    vec![pkt3(opcode, 3, false), 1 << 8, 8192, 0, value]
                } else if opcode == op::DMA_DATA {
                    pages.write(9, 256, &value.to_le_bytes()).unwrap();
                    vec![pkt3(opcode, 5, false), 0x60000000, 0x10100, 0, 8192, 0, 4]
                } else {
                    vec![pkt3(opcode, 4, false), 0x514, 8192, 1 << 29, value, 0]
                };
                pages.write(9, 0, &to_bytes(&commands)).unwrap();
                runtime
                    .submit(
                        &crate::Submit {
                            ctx: 1,
                            queue: 0,
                            submit_id: n as u64,
                            flip_token: 0,
                            flags: 0,
                            ibs: vec![crate::Ib {
                                va: 0x10000,
                                dwords: commands.len() as u32,
                                kind: 0,
                            }],
                        },
                        &mut pages,
                        &mut crate::clock::HostClock::default(),
                        &mut Sink,
                    )
                    .unwrap();
                let next = if tracked {
                    prepare(&mut cache, &runtime.device.mappings, &pages, 1, &d)
                } else {
                    prepare(
                        &mut cache,
                        &runtime.device.mappings,
                        &Untracked(&pages),
                        1,
                        &d,
                    )
                };
                assert!(!Arc::ptr_eq(&old, &next));
                assert_eq!(next.vertices, [value, 2, 3, 2, 4, 3]);
                old = next;
            }
        }
    }
}
