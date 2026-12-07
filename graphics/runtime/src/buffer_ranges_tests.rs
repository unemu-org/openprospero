// SPDX-License-Identifier: BSD-2-Clause
//! Authored GFX7 programs. The independent interpreter records actual VMEM
//! addresses; every accessible word must be covered or explicitly fall back.
use super::*;
use crate::PageImages;
use opgpu_drawstate::state::Stage;
use opgpu_gcn::{
    cfg::Kind,
    interp::{self, Env, MemFault, Memory, Wave},
};

fn shader(data: Vec<u32>) -> Shader {
    Shader {
        stage: Stage::Vs,
        addr: 0x2000,
        rsrc1: 0x002c0002,
        rsrc2: (data.len() as u32) << 1,
        user_data: data,
    }
}

#[test]
fn conservative_buffer_ranges_cover_the_interpreters_actual_reads() {
    #[derive(Default)]
    struct Reads(Vec<(u64, usize)>);
    impl Memory for Reads {
        fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
            self.0.push((va, out.len()));
            out.fill(0);
            Ok(())
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
    }
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    let pages = PageImages::default();
    for idxen in [false, true] {
        for offen in [false, true] {
            for stride in [0, 1, 16, 16383] {
                for records in [0, 1, 4, 32769, u32::MAX] {
                    for base in [0x4000u64, 0xffff_fff0, (1 << 40) - 64] {
                        for soff in [0, 32, u32::MAX] {
                            for offset in [0, 4095] {
                                for add_tid in [false, true] {
                                    // buffer_load_dword v4, v0, s[0:3], s4, idxen/offen.
                                    let code = [
                                        0xe030_0000
                                            | u32::from(idxen) << 13
                                            | u32::from(offen) << 12
                                            | offset,
                                        0x0400_0400,
                                        0xbf81_0000,
                                    ];
                                    let p = Program::build(&code, Kind::Shader).unwrap();
                                    let words = vec![
                                        base as u32,
                                        (base >> 32) as u32 | stride << 16,
                                        records,
                                        (4 << 15) | (4 << 12) | 0xfac | u32::from(add_tid) << 23,
                                        soff,
                                    ];
                                    let s = shader(words.clone());
                                    let found =
                                        analyze(&maps, &pages, 1, &s, &p, &BTreeMap::new(), &[]);
                                    let mut wave = Wave {
                                        exec: u64::MAX,
                                        ..Wave::default()
                                    };
                                    wave.sgpr[..5].copy_from_slice(&words);
                                    let edges = [
                                        0,
                                        1,
                                        3,
                                        15,
                                        16,
                                        31,
                                        32,
                                        63,
                                        64,
                                        4095,
                                        0x7fff_ffff,
                                        u32::MAX,
                                    ];
                                    for lane in 0..64 {
                                        wave.vgpr[0][lane] = edges[lane % edges.len()];
                                        wave.vgpr[1][lane] = edges[(lane * 7) % edges.len()];
                                    }
                                    let mut actual = Reads::default();
                                    interp::run(
                                        &mut wave,
                                        &p,
                                        &mut Env {
                                            code_va: s.addr,
                                            subroutines: &BTreeMap::new(),
                                            memory: &mut actual,
                                            images: None,
                                            max_instructions: 10,
                                            memtime: 0,
                                        },
                                    )
                                    .unwrap();
                                    for (va, n) in actual.0 {
                                        // Non-40-bit reads cannot reach any mirror page; the
                                        // graphics ABI reports Memory before a physical load.
                                        if va < 1 << 40 && va + n as u64 <= 1 << 40 {
                                            assert!(found.reads.bounded().is_none_or(|rs| rs.iter().any(|&(lo, hi)| lo <= va && va + n as u64 <= hi)),
                                "missing read va={va:#x} n={n} indexed={idxen} offen={offen} stride={stride} records={records} soff={soff} offset={offset} add_tid={add_tid}");
                                        }
                                    }
                                    if stride > 0 && offen && !idxen && !add_tid {
                                        assert!(found
                                            .reads
                                            .wide_reasons
                                            .contains("buffer_voffset"));
                                    } else {
                                        assert!(found.reads.wide_reasons.is_empty());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn descriptor_pointer_addc_and_movk_keep_exact_carry_and_neighbour_words() {
    // LLVM gfx701 authored: mov s3,0x24000; add s0,s4,32; addc s1,s5,0;
    // movk s2,64; buffer_load_dword v4,v0,s[0:3],0 offen; end.
    let code = [
        0xbe83_03ff,
        0x0002_4000,
        0x8000_a004,
        0x8201_8005,
        0xb002_0040,
        0xe030_1000,
        0x8000_0400,
        0xbf81_0000,
    ];
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    let p = Program::build(&code, Kind::Shader).unwrap();
    let plan = crate::shader_analysis::Plan::new(&p);
    for lo in [0xffff_fff0u32, 0x1000] {
        let s = shader(vec![0, 0, 0, 0, lo, 1]);
        let found = analyze_plan(
            &maps,
            &PageImages::default(),
            1,
            &s,
            &plan,
            &BTreeMap::new(),
            &[],
        );
        let base = (1u64 << 32 | u64::from(lo)) + 32;
        assert_eq!(found.bases[0], Some(base));
        assert!(
            found.reads.wide_reasons.is_empty(),
            "{:?}",
            found.reads.wide_reasons
        );
        assert!(found
            .reads
            .ranges
            .iter()
            .any(|&(a, b)| a <= base && b >= base + 64));
    }
    let mut unknown = code.to_vec();
    unknown.insert(3, 0xbf80_0000); // No SCC proof crosses another instruction.
    let found = analyze(
        &maps,
        &PageImages::default(),
        1,
        &shader(vec![0, 0, 0, 0, 0xffff_fff0, 1]),
        &Program::build(&unknown, Kind::Shader).unwrap(),
        &BTreeMap::new(),
        &[],
    );
    assert!(found.reads.wide_reasons.contains("buffer_descriptor"));
}

#[test]
fn unknown_scalar_address_requires_full_refresh() {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    // s_load_dwordx4 s[0:3],s[4:5],0 with no known pointer, then buffer load.
    let code = [0xc080_0500, 0xe030_1000, 0x8000_0400, 0xbf81_0000];
    let found = analyze(
        &maps,
        &PageImages::default(),
        1,
        &shader(vec![]),
        &Program::build(&code, Kind::Shader).unwrap(),
        &BTreeMap::new(),
        &[],
    );
    assert!(found.reads.bounded().is_none());
    assert!(found.reads.wide_reasons.contains("scalar_address"));
    assert!(found.reads.wide_reasons.contains("buffer_descriptor"));
}

#[test]
fn descriptor_memory_is_read_again_before_selecting_the_next_draws_pages() {
    use crate::{Map, GPU_READ};
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(
        1,
        Map {
            va: 0x10000,
            size: 16384,
            attr: GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let mut pages = PageImages::default();
    pages.insert(1, 0, vec![0; 16384]).unwrap();
    let s = shader(vec![0, 0, 0, 0, 0x10000, 0]);
    let p = Program::build(
        &[0xc080_0500, 0xe030_2000, 0x8000_0400, 0xbf81_0000],
        Kind::Shader,
    )
    .unwrap();
    let plan = crate::shader_analysis::Plan::new(&p);
    for address in [0x20000u32, 0x30000] {
        let descriptor = [address, 16 << 16, 4, (4 << 15) | (4 << 12) | 0xfac];
        pages
            .write(
                1,
                0,
                &descriptor
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        let d = analyze_plan(&maps, &pages, 1, &s, &plan, &BTreeMap::new(), &[]);
        assert!(d.reads.wide_reasons.is_empty());
        assert_eq!(d.bases[0], Some(u64::from(address)));
        assert!(
            d.reads
                .ranges
                .iter()
                .any(|&(lo, hi)| lo <= 0x10000 && hi >= 0x10010),
            "descriptor table omitted"
        );
        assert!(d
            .reads
            .ranges
            .iter()
            .any(|&(lo, hi)| lo <= u64::from(address) && hi >= u64::from(address) + 64));
        let old = if address == 0x20000 { 0x30000 } else { 0x20000 };
        assert!(
            !d.reads.ranges.iter().any(|&(lo, hi)| lo <= old && old < hi),
            "stale descriptor catalogue"
        );
    }
}

#[test]
fn omitted_vector_instructions_still_spend_the_read_analysis_budget() {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    for vector_count in [8191, 8192] {
        let mut words = vec![0x7e0002f0; vector_count];
        words.push(0xbf810000);
        let p = Program::build(&words, Kind::Shader).unwrap();
        let plan = crate::shader_analysis::Plan::new(&p);
        let discovery = analyze_plan(
            &maps,
            &PageImages::default(),
            1,
            &shader(vec![]),
            &plan,
            &BTreeMap::new(),
            &[],
        );
        assert_eq!(
            discovery.reads.wide_reasons.contains("analysis_budget"),
            vector_count == 8192
        );
    }
}
