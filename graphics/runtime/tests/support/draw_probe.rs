// SPDX-License-Identifier: BSD-2-Clause
//! CPU diagnostic oracle. Executes captured programs, never identifies a shader
//! by bytes/name. Prints aggregate colours only; captures remain external.
use opgpu_drawstate::{
    launch::{Launch, PsInput, VgprInput},
    state::{DrawState, Stage},
};
use opgpu_gcn::{
    cfg::{Program, Terminator},
    decode::ExportTarget,
    interp::{self, Env, ImageRequest, Images, MemFault, Memory, Wave},
};
use opgpu_gcn_spirv::image::{Bindings, Resource};
use opgpu_runtime::{Mappings, PageImages};
use std::collections::BTreeMap;

struct Mem<'a>(&'a Mappings, &'a PageImages);
impl Memory for Mem<'_> {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        self.0.read(self.1, 2, va, out).map_err(|_| MemFault)
    }
    fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
        Err(MemFault)
    }
}
struct Unit<'a> {
    mem: Mem<'a>,
    bindings: &'a BTreeMap<usize, Bindings>,
    samples: usize,
    sample_min: [f32; 4],
    sample_max: [f32; 4],
}
impl Unit<'_> {
    fn resource(&self, q: &ImageRequest) -> Result<&Resource, &'static str> {
        self.bindings
            .get(&q.offset)
            .and_then(|b| {
                b.resources
                    .iter()
                    .find(|r| q.resource[..r.words().len()] == *r.words())
            })
            .ok_or("probe unresolved image")
    }
}
impl interp::texture::Texels for Unit<'_> {
    fn view(&mut self, q: &ImageRequest) -> Result<interp::texture::View, &'static str> {
        let t = self.resource(q)?.descriptor();
        Ok(interp::texture::View {
            size: [t.width(), t.height()],
            last: t.last_level(),
            min_lod: t.min_lod() as f32 / 256.,
            integer: matches!(t.num_format(), 4 | 5),
            swizzle: t.dst_sel(),
        })
    }
    fn texel(
        &mut self,
        q: &ImageRequest,
        level: u32,
        xy: [u32; 2],
    ) -> Result<[u32; 4], &'static str> {
        let r = self.resource(q)?;
        let t = r.descriptor();
        let (bits, n) = match t.data_format() {
            1 => (8, 1),
            2 => (16, 1),
            3 => (8, 2),
            4 => (32, 1),
            5 => (16, 2),
            10 => (8, 4),
            11 => (32, 2),
            12 => (16, 4),
            14 => (32, 4),
            _ => return Err("probe packed format"),
        };
        let l = &r.surface().levels[level as usize];
        let va = r.surface().base + l.offset + l.layout.offset(xy[0], xy[1], 0);
        let mut out = [
            0,
            0,
            0,
            if matches!(t.num_format(), 4 | 5) {
                1
            } else {
                1f32.to_bits()
            },
        ];
        for (k, v) in out.iter_mut().enumerate().take(n) {
            let mut bytes = [0; 4];
            self.mem
                .read(va + (k * bits / 8) as u64, &mut bytes[..bits / 8])
                .map_err(|_| "probe texel memory")?;
            *v = interp::texture::component(
                u32::from_le_bytes(bytes),
                bits as u32,
                t.num_format() as u8,
            )?;
        }
        Ok(out)
    }
}
impl Images for Unit<'_> {
    fn image(&mut self, q: &ImageRequest) -> Result<[u32; 4], &'static str> {
        let out = interp::texture::sample(self, q)?;
        if q.name.starts_with("image_sample") {
            self.samples += 1;
            for (k, v) in out.map(f32::from_bits).iter().enumerate() {
                self.sample_min[k] = self.sample_min[k].min(*v);
                self.sample_max[k] = self.sample_max[k].max(*v);
            }
        }
        Ok(out)
    }
}
fn wave(shader: &opgpu_drawstate::state::Shader, launch: &Launch, exec: u64) -> Wave {
    let mut w = Wave {
        exec,
        mode: u32::from(launch.rsrc1.float_mode)
            | u32::from(launch.rsrc1.dx10_clamp) << 8
            | u32::from(launch.rsrc1.ieee_mode) << 9,
        ..Default::default()
    };
    let n = launch.user_sgprs as usize;
    w.sgpr[..n].copy_from_slice(&shader.user_data[..n]);
    w
}

/// Execute every distinct indexed vertex against the captured MAPs on the CPU.
/// Keep the shader and data external; failures report only instruction/address metadata.
pub fn vertex_memory(maps: &Mappings, pages: &PageImages, d: &DrawState) -> usize {
    assert_eq!(d.draw.instances, 1, "CPU probe models one instance");
    let vs = d.shader(Stage::Vs).unwrap();
    let program = opgpu_runtime::draw::read_program(maps, pages, 2, vs.addr).unwrap();
    let launch = d.launch(Stage::Vs).unwrap();
    let mut subs = BTreeMap::new();
    for block in &program.blocks {
        if let Terminator::Call { target, .. } = block.term {
            let va = vs.user_pointer(target as usize).unwrap();
            subs.insert(
                va,
                opgpu_runtime::draw::read_subroutine(maps, pages, 2, va).unwrap(),
            );
        }
    }
    let ids: std::collections::BTreeSet<u32> = if let Some(va) = d.draw.first_index_addr() {
        let size = d.draw.index_bytes() as usize;
        let mut bytes = vec![0; size * d.draw.count as usize];
        maps.read(pages, 2, va, &mut bytes).unwrap();
        bytes
            .chunks_exact(size)
            .map(|b| {
                if size == 2 {
                    u32::from(u16::from_le_bytes(b.try_into().unwrap()))
                } else {
                    u32::from_le_bytes(b.try_into().unwrap())
                }
            })
            .collect()
    } else {
        (0..d.draw.count).collect()
    };
    for &id in &ids {
        let mut w = wave(vs, &launch, 1);
        w.sgprs = launch.rsrc1.sgprs as usize;
        w.vgprs = launch.rsrc1.vgprs as usize;
        for &(reg, input) in &launch.vgprs {
            if input == VgprInput::VertexId {
                w.vgpr[reg as usize][0] = id.wrapping_add(d.index_offset);
            }
        }
        let result = interp::run(
            &mut w,
            &program,
            &mut Env {
                code_va: vs.addr,
                subroutines: &subs,
                memory: &mut Mem(maps, pages),
                images: None,
                max_instructions: 10000,
                memtime: 0,
            },
        );
        if let Err(interp::InterpError::Memory { offset, .. }) = &result {
            let instruction = program.insts.iter().find(|(o, _)| o == offset).unwrap();
            eprintln!("failing opcode={}", instruction.1.name());
        }
        assert!(
            result.is_ok(),
            "VS code_va={:#x} vertex={id} index_offset={} count={} result={:?}",
            vs.addr,
            d.index_offset,
            d.draw.count,
            result.err()
        );
    }
    ids.len()
}
fn half(v: u16) -> f32 {
    let sign = if v >> 15 == 0 { 1. } else { -1. };
    let exp = (v >> 10) & 31;
    let frac = (v & 1023) as f32;
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 => {
            if frac == 0. {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => (1. + frac / 1024.) * 2f32.powi(i32::from(exp) - 15),
    }
}
fn screen(d: &DrawState, p: [f32; 4]) -> [f32; 2] {
    [
        p[0] / p[3] * d.viewport.xscale + d.viewport.xoffset,
        p[1] / p[3] * d.viewport.yscale + d.viewport.yoffset,
    ]
}
fn bary(p: [f32; 2], tri: [[f32; 2]; 3]) -> [f32; 3] {
    let [a, b, c] = tri;
    let den = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    let x = ((b[1] - c[1]) * (p[0] - c[0]) + (c[0] - b[0]) * (p[1] - c[1])) / den;
    let y = ((c[1] - a[1]) * (p[0] - c[0]) + (a[0] - c[0]) * (p[1] - c[1])) / den;
    [x, y, 1. - x - y]
}

pub struct Point {
    pub xy: [u32; 2],
    pub rgba: [f32; 4],
}

pub struct Stats {
    pub points: Vec<Point>,
    pub probes: usize,
    pub source_min: [f32; 4],
    pub source_max: [f32; 4],
    pub black_min: [f32; 3],
    pub black_max: [f32; 3],
    pub vertex_min: [f32; 4],
    pub vertex_max: [f32; 4],
    pub samples: usize,
    pub sample_min: [f32; 4],
    pub sample_max: [f32; 4],
    pub bounds: [f32; 4],
}
/// Sample a 9x9 grid and edge bands over the visible draw bounds. This is a diagnostic, not a
/// renderer: it does not replace runtime pixels, coverage or draw admission.
pub fn colours(maps: &Mappings, pages: &PageImages, d: &DrawState) -> Stats {
    colours_at(maps, pages, d, None)
}

pub fn colours_at(
    maps: &Mappings,
    pages: &PageImages,
    d: &DrawState,
    queries: Option<&[[u32; 2]]>,
) -> Stats {
    colours_result(maps, pages, d, queries).unwrap()
}

pub fn colours_result(
    maps: &Mappings,
    pages: &PageImages,
    d: &DrawState,
    queries: Option<&[[u32; 2]]>,
) -> Result<Stats, interp::InterpError> {
    let vs = d.shader(Stage::Vs).unwrap();
    let ps = d.shader(Stage::Ps).unwrap();
    let vp = opgpu_runtime::draw::read_program(maps, pages, 2, vs.addr).unwrap();
    let pp = opgpu_runtime::draw::read_program(maps, pages, 2, ps.addr).unwrap();
    let mut subs = BTreeMap::<u64, Program>::new();
    for b in &vp.blocks {
        if let Terminator::Call { target, .. } = b.term {
            let va = vs.user_pointer(target as usize).unwrap();
            subs.insert(
                va,
                opgpu_runtime::draw::read_subroutine(maps, pages, 2, va).unwrap(),
            );
        }
    }
    let vl = d.launch(Stage::Vs).unwrap();
    let pl = d.launch(Stage::Ps).unwrap();
    let ids: Vec<u32> = if let Some(va) = d.draw.first_index_addr() {
        let size = d.draw.index_bytes() as usize;
        let mut bytes = vec![0; size * d.draw.count as usize];
        maps.read(pages, 2, va, &mut bytes).unwrap();
        bytes
            .chunks_exact(size)
            .map(|b| {
                if size == 2 {
                    u32::from(u16::from_le_bytes(b.try_into().unwrap()))
                } else {
                    u32::from_le_bytes(b.try_into().unwrap())
                }
            })
            .collect()
    } else {
        (0..d.draw.count).collect()
    };
    let mut positions = BTreeMap::new();
    let mut params = BTreeMap::new();
    let mut stats = Stats {
        points: Vec::new(),
        probes: 0,
        source_min: [f32::INFINITY; 4],
        source_max: [f32::NEG_INFINITY; 4],
        black_min: [f32::INFINITY; 3],
        black_max: [f32::NEG_INFINITY; 3],
        vertex_min: [f32::INFINITY; 4],
        vertex_max: [f32::NEG_INFINITY; 4],
        samples: 0,
        sample_min: [f32::INFINITY; 4],
        sample_max: [f32::NEG_INFINITY; 4],
        bounds: [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ],
    };
    for id in &ids {
        if positions.contains_key(id) {
            continue;
        }
        let mut w = wave(vs, &vl, 1);
        for (reg, input) in &vl.vgprs {
            if *input == VgprInput::VertexId {
                w.vgpr[*reg as usize][0] = id.wrapping_add(d.index_offset);
            }
        }
        let out = interp::run(
            &mut w,
            &vp,
            &mut Env {
                code_va: vs.addr,
                subroutines: &subs,
                memory: &mut Mem(maps, pages),
                images: None,
                max_instructions: 10000,
                memtime: 0,
            },
        )?;
        for e in out.exports {
            match e.target {
                ExportTarget::Pos(0) => {
                    let pos = e.data[0].map(f32::from_bits);
                    let s = screen(d, pos);
                    for (k, value) in s.iter().enumerate() {
                        stats.bounds[k] = stats.bounds[k].min(*value);
                        stats.bounds[k + 2] = stats.bounds[k + 2].max(*value);
                    }
                    positions.insert(*id, pos);
                }
                ExportTarget::Param(n) => {
                    let colour = e.data[0].map(f32::from_bits);
                    if n == 0 {
                        for (k, v) in colour.iter().enumerate() {
                            stats.vertex_min[k] = stats.vertex_min[k].min(*v);
                            stats.vertex_max[k] = stats.vertex_max[k].max(*v);
                        }
                    }
                    params.insert((*id, n), colour);
                }
                _ => (),
            }
        }
    }
    let bindings = opgpu_runtime::textures::discover(maps, pages, 2, ps, &pp, &[]).unwrap();
    let mut unit = Unit {
        mem: Mem(maps, pages),
        bindings: &bindings,
        samples: 0,
        sample_min: [f32::INFINITY; 4],
        sample_max: [f32::NEG_INFINITY; 4],
    };
    let mut triangles = vec![];
    if d.primitive_type == 6 {
        for (i, v) in ids.windows(3).enumerate() {
            let mut tri = [v[0], v[1], v[2]];
            if i % 2 != 0 {
                tri.swap(0, 1);
            }
            let provoking = v[if d.raster.su_sc_mode_cntl & (1 << 19) != 0 {
                2
            } else {
                0
            }];
            while tri[0] != provoking {
                tri.rotate_left(1);
            }
            triangles.push(tri);
        }
    } else {
        triangles.extend(ids.as_chunks::<3>().0.iter().copied());
    }
    let bounds = [
        stats.bounds[0].max(0.),
        stats.bounds[1].max(0.),
        stats.bounds[2].min(d.scissors.screen.x1 as f32),
        stats.bounds[3].min(d.scissors.screen.y1 as f32),
    ];
    let axis = |lo: f32, hi: f32| {
        let mut out = Vec::new();
        if hi <= lo {
            return out;
        }
        for offset in [0.5, 1.5, 3.5, 5.5] {
            out.push((lo + offset).floor() + 0.5);
            out.push((hi - offset).floor() + 0.5);
        }
        for i in 0..9 {
            out.push((lo + (hi - lo) * (i as f32 + 0.5) / 9.).floor() + 0.5);
        }
        out.retain(|v| *v >= lo && *v < hi);
        out.sort_by(f32::total_cmp);
        out.dedup();
        out
    };
    let grid: Vec<_> = axis(bounds[1], bounds[3])
        .into_iter()
        .flat_map(|y| axis(bounds[0], bounds[2]).into_iter().map(move |x| [x, y]))
        .collect();
    let probes = queries
        .map(|q| q.iter().map(|p| p.map(|x| x as f32 + 0.5)).collect())
        .unwrap_or(grid);
    for xy in probes {
        if xy[0] < bounds[0] || xy[0] >= bounds[2] || xy[1] < bounds[1] || xy[1] >= bounds[3] {
            continue;
        }
        let Some(tri) = triangles.iter().find(|t| {
            bary(xy, t.map(|i| screen(d, positions[&i])))
                .iter()
                .all(|w| w.is_finite() && *w >= 0.)
        }) else {
            continue;
        };
        let mut w = wave(ps, &pl, 15);
        w.lds = vec![0; d.io.ps_inputs() as usize * 48];
        for attr in 0..d.io.ps_inputs() as usize {
            let ctl = d.io.ps_input_cntl[attr];
            let n = (ctl & 31) as u8;
            let flat = ctl & (1 << 10) != 0;
            let p = tri.map(|id| params[&(id, n)]);
            for (channel, _) in p[0].iter().enumerate() {
                for k in 0..3 {
                    let v = if k == 0 {
                        p[0][channel]
                    } else if flat {
                        0.
                    } else {
                        p[k][channel] - p[0][channel]
                    };
                    let at = attr * 48 + k * 16 + channel * 4;
                    w.lds[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        // Lanes have the interpreter's real raster quad arrangement. Values
        // outside the primitive are helper coordinates, extrapolated exactly.
        for lane in 0..4 {
            let p = [xy[0].floor() / 2., xy[1].floor() / 2.].map(|x| x.floor() * 2. + 0.5);
            let p = [p[0] + (lane % 2) as f32, p[1] + (lane / 2) as f32];
            let linear = bary(p, tri.map(|id| screen(d, positions[&id])));
            let unnorm = std::array::from_fn::<_, 3, _>(|k| linear[k] / positions[&tri[k]][3]);
            let den: f32 = unnorm.iter().sum();
            let persp = unnorm.map(|x| x / den);
            for (reg, input) in &pl.vgprs {
                if let VgprInput::Ps { input, component } = *input {
                    let v = match input {
                        PsInput::PerspCenter | PsInput::PerspCentroid => {
                            persp[component as usize + 1]
                        }
                        PsInput::LinearCenter | PsInput::LinearCentroid => {
                            linear[component as usize + 1]
                        }
                        PsInput::PosXFloat => p[0],
                        PsInput::PosYFloat => p[1],
                        _ => panic!("probe unsupported PS input"),
                    };
                    w.vgpr[*reg as usize][lane] = v.to_bits();
                }
            }
        }
        let out = interp::run(
            &mut w,
            &pp,
            &mut Env {
                code_va: ps.addr,
                subroutines: &BTreeMap::new(),
                memory: &mut Mem(maps, pages),
                images: Some(&mut unit),
                max_instructions: 10000,
                memtime: 0,
            },
        )?;
        let lane = (xy[0].floor() as usize % 2) + (xy[1].floor() as usize % 2) * 2;
        for e in out.exports {
            if e.target != ExportTarget::Mrt(0) || e.exec >> lane & 1 == 0 {
                continue;
            }
            let raw = e.data[lane];
            let rgba = if e.compr {
                [
                    half(raw[0] as u16),
                    half((raw[0] >> 16) as u16),
                    half(raw[1] as u16),
                    half((raw[1] >> 16) as u16),
                ]
            } else {
                raw.map(f32::from_bits)
            };
            stats.points.push(Point {
                xy: xy.map(|v| v.floor() as u32),
                rgba,
            });
            stats.probes += 1;
            for (k, v) in rgba.iter().enumerate() {
                assert!(v.is_finite());
                stats.source_min[k] = stats.source_min[k].min(*v);
                stats.source_max[k] = stats.source_max[k].max(*v);
            }
            let alpha = rgba[3].clamp(0., 1.);
            for (k, v) in rgba.iter().enumerate().take(3) {
                let black = if d.targets[0].blend_enabled() {
                    v.clamp(0., 1.) * alpha
                } else {
                    v.clamp(0., 1.)
                };
                stats.black_min[k] = stats.black_min[k].min(black * 255.);
                stats.black_max[k] = stats.black_max[k].max(black * 255.);
            }
        }
    }

    stats.samples = unit.samples;
    stats.sample_min = unit.sample_min;
    stats.sample_max = unit.sample_max;
    Ok(stats)
}
