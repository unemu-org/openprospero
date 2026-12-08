// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Known answers from Mesa: `tests/data/mesa_pm4.txt` holds packets built by Mesa's
//! emitters (`oracle/mesa_pm4.c`, regenerated with `oracle/build.sh`) together with the
//! parameters that went in. Each buffer is decoded here and every field compared.

use std::collections::HashMap;

use opgpu_pm4::header::{ShaderType, PKT2_NOP_PAD};
use opgpu_pm4::packet::{Compare, DispatchArgs, Engine};
use opgpu_pm4::words::to_bytes;
use opgpu_pm4::{Item, Op, ShadowRegs, Walker, Window};

struct Case {
    params: HashMap<String, String>,
    bytes: Vec<u8>,
}

impl Case {
    fn hex(&self, key: &str) -> u64 {
        let v = self.params.get(key).unwrap_or_else(|| panic!("no {key}"));
        u64::from_str_radix(v, 16).unwrap_or_else(|_| panic!("{key}={v}"))
    }
    fn u(&self, key: &str) -> u32 {
        self.hex(key) as u32
    }
    fn flag(&self, key: &str) -> bool {
        self.hex(key) != 0
    }
    fn list(&self, key: &str) -> Vec<u32> {
        self.params[key]
            .split(',')
            .map(|v| u32::from_str_radix(v, 16).unwrap())
            .collect()
    }
    fn items(&self) -> Vec<Item<'_>> {
        let items: Vec<_> = Walker::new(&self.bytes, 0x4000_0000).collect();
        assert!(items.iter().all(|i| !i.is_terminal()), "{items:?}");
        items
    }
}

fn cases() -> HashMap<String, Case> {
    let text = include_str!("data/mesa_pm4.txt");
    let mut out = HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut parts = line.split('|');
        let name = parts.next().unwrap().to_string();
        let params = parts
            .next()
            .unwrap()
            .split_whitespace()
            .map(|kv| {
                let (k, v) = kv.split_once('=').unwrap();
                (k.to_string(), v.to_string())
            })
            .collect();
        let words: Vec<u32> = parts
            .next()
            .unwrap()
            .split_whitespace()
            .map(|w| u32::from_str_radix(w, 16).unwrap())
            .collect();
        out.insert(
            name,
            Case {
                params,
                bytes: to_bytes(&words),
            },
        );
    }
    out
}

fn case(name: &str) -> Case {
    cases()
        .remove(name)
        .unwrap_or_else(|| panic!("no case {name}"))
}

fn only<'a>(items: &[Item<'a>]) -> (opgpu_pm4::Header, Op<'a>) {
    assert_eq!(items.len(), 1, "{items:?}");
    match items[0] {
        Item::Type3 { header, op, .. } => (header, op),
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn every_case_is_checked() {
    let names: Vec<String> = cases().into_keys().collect();
    let checked = [
        "ib_call",
        "ib_chain",
        "write_data",
        "write_data_imm",
        "wait_mem_eq_pfp",
        "wait_mem_ne",
        "wait_mem_ge",
        "eop_gfx7",
        "release_mem_gfx7_compute",
        "eos_gfx8",
        "eos_cs_gfx6",
        "eos_gds",
        "event_flush_0",
        "event_flush_1",
        "event_flush_2",
        "event_flush_3",
        "acquire_mem_gfx7_compute",
        "surface_sync_gfx7",
        "pfp_sync_me",
        "nop",
        "set_ctx_reg",
        "set_ctx_reg_idx",
        "set_sh_reg_seq",
        "set_ucfg_reg",
        "set_cfg_reg",
        "dma_clear",
        "dma_copy_to_reg",
        "draws",
        "draw_indirect",
        "dispatch",
        "preamble",
    ];
    for n in &names {
        assert!(checked.contains(&n.as_str()), "case {n} has no test");
    }
    assert_eq!(names.len(), checked.len());
}

#[test]
fn indirect_buffers() {
    for name in ["ib_call", "ib_chain"] {
        let c = case(name);
        let (h, op) = only(&c.items());
        let Op::Jump(j) = op else { panic!("{op:?}") };
        assert_eq!(j.engine, Engine::Draw);
        assert_eq!(j.target(), c.hex("target"));
        assert_eq!(j.size_dw(), c.u("size"));
        assert_eq!(j.chain(), c.flag("chain"));
        assert_eq!(j.valid(), c.flag("valid"));
        assert_eq!(h.predicate(), c.flag("pred"));
        assert_eq!(j.swap(), 0);
    }
}

#[test]
fn write_data() {
    for name in ["write_data", "write_data_imm"] {
        let c = case(name);
        let (h, op) = only(&c.items());
        let Op::WriteData(w) = op else { panic!() };
        assert_eq!(w.engine_sel() as u32, c.u("engine"));
        assert_eq!(w.dst_sel() as u32, c.u("dst_sel"));
        assert_eq!(w.addr(), c.hex("addr"));
        assert_eq!(w.wr_confirm(), c.flag("confirm"));
        assert!(!w.wr_one_addr());
        assert_eq!(w.data.to_vec(), c.list("data"));
        assert_eq!(h.predicate(), c.flag("pred"));
    }
}

#[test]
fn wait_reg_mem() {
    for (name, f) in [
        ("wait_mem_eq_pfp", Compare::Equal),
        ("wait_mem_ne", Compare::NotEqual),
        ("wait_mem_ge", Compare::GreaterEqual),
    ] {
        let c = case(name);
        let (_, op) = only(&c.items());
        let Op::WaitRegMem(w) = op else { panic!() };
        assert_eq!(w.function(), f);
        assert_eq!(w.function() as u32, c.u("function"));
        assert_eq!(w.mem_space() as u32, c.u("mem_space"));
        assert_eq!(w.pfp(), c.flag("pfp"));
        assert_eq!(w.operation(), 0);
        assert_eq!(w.addr(), c.hex("addr"));
        assert_eq!(w.reference, c.u("ref"));
        assert_eq!(w.mask, c.u("mask"));
        assert_eq!(w.poll_interval, c.u("poll"));
    }
}

#[test]
fn end_of_pipe_graphics_gfx7() {
    let c = case("eop_gfx7");
    let items = c.items();
    assert_eq!(items.len(), 2, "GFX7 emits two EOPs");
    let ends: Vec<_> = items
        .iter()
        .map(|i| match i {
            Item::Type3 {
                op: Op::EndOfPipe(e),
                ..
            } => *e,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(ends[0].addr, c.hex("bug_addr"));
    assert_eq!(ends[0].data, 0);
    let e = ends[1];
    assert!(!e.release_mem);
    assert_eq!(e.event_type() as u32, c.u("event"));
    assert_eq!(e.event_index() as u32, c.u("index"));
    assert_eq!(e.cache_actions(), c.u("actions"));
    assert_eq!(e.dst_sel() as u32, c.u("dst_sel"));
    assert_eq!(e.int_sel() as u32, c.u("int_sel"));
    assert_eq!(e.data_sel() as u32, c.u("data_sel"));
    assert_eq!(e.addr, c.hex("addr"));
    assert_eq!(e.data, c.hex("data"));
}

#[test]
fn release_mem_compute_gfx7() {
    let c = case("release_mem_gfx7_compute");
    let (_, op) = only(&c.items());
    let Op::EndOfPipe(e) = op else { panic!() };
    assert!(e.release_mem);
    assert_eq!(e.event_type() as u32, c.u("event"));
    assert_eq!(e.event_index() as u32, c.u("index"));
    assert_eq!(e.cache_actions(), c.u("actions"));
    assert_eq!(e.dst_sel() as u32, c.u("dst_sel"));
    assert_eq!(e.int_sel() as u32, c.u("int_sel"));
    assert_eq!(e.data_sel() as u32, c.u("data_sel"));
    assert_eq!(e.addr, c.hex("addr"));
    assert_eq!(e.data, c.hex("data"));
}

#[test]
fn end_of_shader() {
    for name in ["eos_gfx8", "eos_cs_gfx6", "eos_gds"] {
        let c = case(name);
        let (_, op) = only(&c.items());
        let Op::EndOfShader(e) = op else { panic!() };
        assert_eq!(e.event_type() as u32, c.u("event"));
        assert_eq!(e.event_index() as u32, c.u("index"));
        assert_eq!(e.data_sel as u32, c.u("data_sel"));
        assert_eq!(e.addr, c.hex("addr"));
        assert_eq!(e.data, c.u("data"));
        assert_eq!(e.reserved, 0);
    }
}

#[test]
fn simple_events() {
    for name in [
        "event_flush_0",
        "event_flush_1",
        "event_flush_2",
        "event_flush_3",
    ] {
        let c = case(name);
        let (_, op) = only(&c.items());
        let Op::EventWrite {
            event_type,
            event_index,
            reserved,
            addr,
        } = op
        else {
            panic!()
        };
        assert_eq!(u32::from(event_type), c.u("event"));
        assert_eq!(u32::from(event_index), c.u("index"));
        assert_eq!(reserved, c.u("control"));
        assert_eq!(addr, None);
    }
}

#[test]
fn acquire_mem_and_surface_sync() {
    let c = case("acquire_mem_gfx7_compute");
    let (h, op) = only(&c.items());
    let Op::AcquireMem(a) = op else { panic!() };
    assert_eq!(h.shader_type(), ShaderType::Compute);
    assert_eq!(a.coher_cntl, c.u("coher_cntl"));
    assert_eq!(a.size_256b, c.hex("size"));
    assert!(a.is_full_range());
    assert_eq!(a.base_256b, c.hex("base"));
    assert_eq!(a.poll_interval, c.u("poll"));

    let c = case("surface_sync_gfx7");
    let (h, op) = only(&c.items());
    assert_eq!(h.shader_type(), ShaderType::Graphics);
    assert_eq!(
        op,
        Op::SurfaceSync {
            coher_cntl: c.u("coher_cntl"),
            size_256b: c.u("size"),
            base_256b: c.u("base"),
            poll_interval: c.u("poll"),
        }
    );
}

#[test]
fn pfp_sync_me_and_nop() {
    let c = case("pfp_sync_me");
    let (h, op) = only(&c.items());
    assert_eq!(op, Op::PfpSyncMe);
    assert_eq!(h.predicate(), c.flag("pred"));
    let c = case("nop");
    let (_, op) = only(&c.items());
    let Op::Nop { body } = op else { panic!() };
    assert_eq!(body.to_vec(), vec![c.u("value")]);
}

#[test]
fn set_registers() {
    for (name, window) in [
        ("set_ctx_reg", Window::Context),
        ("set_ctx_reg_idx", Window::Context),
        ("set_sh_reg_seq", Window::Sh),
        ("set_ucfg_reg", Window::Uconfig),
        ("set_cfg_reg", Window::Config),
    ] {
        let c = case(name);
        let items = c.items();
        let (_, op) = only(&items);
        let Op::SetReg(s) = op else { panic!() };
        assert_eq!(s.window, window, "{name}");
        assert_eq!(s.first_dword(), c.u("reg") / 4, "{name}");
        assert_eq!(s.index as u32, c.u("index"), "{name}");
        assert_eq!(s.reserved, 0);
        let values = c.list("values");
        assert_eq!(s.values.to_vec(), values);
        let mut regs = ShadowRegs::new();
        regs.apply(&items[0]).unwrap();
        for (i, v) in values.iter().enumerate() {
            assert_eq!(regs.get(c.u("reg") / 4 + i as u32), Some(*v), "{name}");
        }
    }
}

#[test]
fn dma_data() {
    let c = case("dma_clear");
    let (_, op) = only(&c.items());
    let Op::DmaData(d) = op else { panic!() };
    assert_eq!(d.src_sel() as u32, c.u("src_sel"));
    assert_eq!(d.dst_sel() as u32, c.u("dst_sel"));
    assert_eq!(d.cp_sync(), c.flag("cp_sync"));
    assert_eq!(d.fill(), Some(c.u("fill")));
    assert_eq!(d.dst(), c.hex("dst"));
    assert_eq!(d.byte_count(), c.u("bytes"));
    assert_eq!(d.raw_wait(), c.flag("raw_wait"));
    assert_eq!(d.das(), c.flag("das"));
    assert_eq!(d.daic(), c.flag("daic"));
    assert!(!d.pfp());

    let c = case("dma_copy_to_reg");
    let (_, op) = only(&c.items());
    let Op::DmaData(d) = op else { panic!() };
    assert_eq!(d.src_sel() as u32, c.u("src_sel"));
    assert_eq!(d.dst_sel() as u32, c.u("dst_sel"));
    assert_eq!(d.cp_sync(), c.flag("cp_sync"));
    assert_eq!(d.pfp(), c.flag("pfp"));
    assert_eq!(d.fill(), None);
    assert_eq!(d.src(), c.hex("src"));
    assert_eq!(d.dst(), c.hex("dst"));
    assert_eq!(d.byte_count(), c.u("bytes"));
    assert_eq!(d.das(), c.flag("das"));
    assert_eq!(d.daic(), c.flag("daic"));
    assert!(!d.sas() && !d.saic() && !d.dis_wc());
    assert_eq!((d.src_swap(), d.dst_swap()), (0, 0));
    assert_eq!((d.src_cache_policy(), d.dst_cache_policy()), (0, 0));
}

fn ops(c: &Case) -> Vec<(opgpu_pm4::Header, Op<'_>)> {
    c.items()
        .iter()
        .map(|i| match i {
            Item::Type3 { header, op, .. } => (*header, *op),
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn draws() {
    let c = case("draws");
    let got = ops(&c);
    let size = c.u("index_size");
    assert_eq!(
        got[0].1,
        Op::IndexType {
            value: c.u("index_type")
        }
    );
    assert_eq!(
        got[1].1,
        Op::NumInstances {
            count: c.u("instances")
        }
    );
    assert_eq!(
        got[2].1,
        Op::IndexBase {
            addr: c.hex("index_base")
        }
    );
    assert_eq!(got[3].1, Op::IndexBufferSize { count: size });
    assert_eq!(
        got[4].1,
        Op::DrawIndex2 {
            max_size: size,
            index_addr: c.hex("d2_addr"),
            count: c.u("d2_count"),
            initiator: 0
        }
    );
    assert_eq!(got[4].0.predicate(), c.flag("d2_pred"));
    assert_eq!(
        got[5].1,
        Op::DrawIndexOffset2 {
            max_size: size,
            offset: c.u("o2_offset"),
            count: c.u("o2_count"),
            initiator: 0
        }
    );
    assert_eq!(
        got[6].1,
        Op::DrawIndexAuto {
            count: c.u("auto_count"),
            initiator: c.u("auto_init")
        }
    );
    assert_eq!(got.len(), 7);
}

#[test]
fn draw_indirect() {
    let c = case("draw_indirect");
    let got = ops(&c);
    assert_eq!(
        got[0].1,
        Op::SetBase {
            index: c.u("base_index"),
            addr: c.hex("base")
        }
    );
    assert_eq!(
        got[1].1,
        Op::DrawIndirect {
            indexed: c.flag("indexed"),
            data_offset: c.u("offset"),
            base_vertex_reg: c.u("base_vtx"),
            start_instance_reg: c.u("start_inst"),
            initiator: 0
        }
    );
}

#[test]
fn dispatch() {
    let c = case("dispatch");
    let got = ops(&c);
    let init = c.u("init");
    assert!(got
        .iter()
        .all(|(h, _)| h.shader_type() == ShaderType::Compute));
    assert_eq!(
        got[0].1,
        Op::DispatchDirect {
            x: c.u("x"),
            y: c.u("y"),
            z: c.u("z"),
            initiator: init
        }
    );
    assert_eq!(
        got[1].1,
        Op::DispatchIndirect {
            args: DispatchArgs::Offset(c.u("offset")),
            initiator: init
        }
    );
    assert_eq!(
        got[2].1,
        Op::DispatchIndirect {
            args: DispatchArgs::Addr(c.hex("addr")),
            initiator: init
        }
    );
}

#[test]
fn preamble_and_pads() {
    let c = case("preamble");
    let items = c.items();
    assert_eq!(items.len(), 6);
    let op = |i: usize| match items[i] {
        Item::Type3 { op, .. } => op,
        ref other => panic!("{other:?}"),
    };
    assert_eq!(
        op(0),
        Op::ContextControl {
            load: c.u("load"),
            shadow: c.u("shadow")
        }
    );
    assert_eq!(op(1), Op::ClearState);
    assert_eq!(
        op(2),
        Op::EventWrite {
            reserved: 0,
            event_type: c.u("flush_event") as u8,
            event_index: 4,
            addr: None
        }
    );
    assert_eq!(
        op(3),
        Op::EventWrite {
            reserved: 0,
            event_type: c.u("zpass_event") as u8,
            event_index: 1,
            addr: Some(c.hex("zpass_addr"))
        }
    );
    assert!(matches!(items[4], Item::NopPad { .. }));
    assert!(matches!(items[5], Item::Type2 { header, .. } if header.0 == PKT2_NOP_PAD));
}
