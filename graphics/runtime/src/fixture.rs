// SPDX-License-Identifier: BSD-2-Clause
//! Public synthetic r86 equivalent and an explicit private-capture loader.
//!
//! Provenance: S24 r86 GnmCompositor pid 1403, ioctl queue 3, captured IB
//! indices 0/1/2 (gpu-captures.json records 143/144/145), all marked complete,
//! not truncated, with captured=recovered=size. The source stays outside git at
//! ~/src/orbkit-dev/obj/s24/runs/r86/gpu-ibs. Reference SHA-256 fingerprints:
//! - ib-0143.bin (144 bytes): 1c488daff0cdad2bb9db72430e343f537fd65ac8532996d81a3e50cd2d73b5c5
//! - ib-0144.bin (1024 bytes): c6f4246811b26e938bbd7ff32f927f2bae43fa9f2695b64df3e979d729c92763
//! - ib-0145.bin (880 bytes): 00e5725b364e556f152a40c2cf5d71a8d7f0164d8a228091287048dc046d3053
//!
//! The loader checks exact lengths, packet coverage and the EOP/draw/barrier
//! signature; these fingerprints record provenance, not an authentication check.
//! The writable page is synthesized as zero-filled replay backing, with IB2
//! overlaid at its original VA. No shader or surface data is needed in no-draw.
//! No measured flip association exists: replay uses flip_token=0.
//! `tests/data/synthetic-r86.opgpdump` is entirely authored from `synthetic()`;
//! default tests verify its bytes agree with that generator.
use crate::{
    dump::{self, Dump, Record},
    Fault, Ib, Map, Submit, GPU_READ, GPU_WRITE,
};
use opgpu_pm4::{header::pkt3, opcode as op, packet::Op, words::to_bytes, Item, Walker};
use std::path::Path;

pub const IB_VAS: [u64; 3] = [0xff2_ff801c, 0xff8_000000, 0xff2_ff80ac];
pub const LABELS: [u64; 6] = [
    0xff8_000600,
    0xff8_000500,
    0xff8_000610,
    0xff8_000618,
    0xff8_000508,
    0xff8_000608,
];

fn eop(va: u64, int: u32) -> Vec<u32> {
    vec![
        pkt3(op::EVENT_WRITE_EOP, 4, false),
        0x514,
        va as u32,
        (va >> 32) as u32 | (4 << 29) | (int << 24),
        0,
        0,
    ]
}
/// Authored PM4, no captured bytes. Three original VAs, six system-clock EOPs,
/// one draw, two barriers, zero immediates and only the final interrupt enabled.
pub fn synthetic() -> Dump {
    let mut a = eop(LABELS[0], 0);
    a.extend([pkt3(op::SET_SH_REG, 1, false), 0x47, 0]);
    let b = vec![
        pkt3(op::CONTEXT_CONTROL, 1, false),
        0x80000000,
        0x80000000,
        pkt3(op::CLEAR_STATE, 0, false),
        0,
        pkt3(op::ACQUIRE_MEM, 5, false),
        0,
        0,
        0,
        0,
        0,
        10,
    ];
    let mut c = eop(LABELS[1], 0);
    c.extend(eop(LABELS[2], 0));
    c.extend([pkt3(op::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    c.extend(eop(LABELS[3], 0));
    c.extend([pkt3(op::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 10]);
    c.extend(eop(LABELS[4], 0));
    c.extend(eop(LABELS[5], 2));
    from_ibs([to_bytes(&a), to_bytes(&b), to_bytes(&c)], 1001)
}

fn from_ibs(ibs: [Vec<u8>; 3], pid: u32) -> Dump {
    // IB2 occupies the first 1024 bytes of this same allocation in the capture;
    // labels at +0x500/+0x600 are separate from those executable bytes.
    let mut label_page = vec![0; 4096];
    label_page[..ibs[1].len()].copy_from_slice(&ibs[1]);
    let mut d = Dump {
        records: vec![
            Record::Message(dump::create_message(1, pid, 1)),
            Record::Page {
                id: 0,
                offset: 0x5000,
                bytes: label_page,
            },
            Record::Message(dump::map_message(
                1,
                &Map {
                    va: IB_VAS[1],
                    size: 4096,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 0,
                    backing_offset: 0x5000,
                },
                2,
            )),
        ],
    };
    let mut descriptors = Vec::new();
    for (i, bytes) in ibs.into_iter().enumerate() {
        descriptors.push(Ib {
            va: IB_VAS[i],
            dwords: (bytes.len() / 4) as u32,
            kind: 0,
        });
        if i == 1 {
            continue;
        }
        let m = Map {
            va: IB_VAS[i],
            size: bytes.len() as u64,
            attr: GPU_READ,
            backing: 0,
            backing_offset: 0x10000 + i as u64 * 0x1000,
        };
        d.records.push(Record::Page {
            id: 0,
            offset: m.backing_offset,
            bytes,
        });
        d.records.push(Record::Message(dump::map_message(
            1,
            &m,
            if i == 0 { 3 } else { 4 },
        )));
    }
    d.records.push(Record::Message(dump::submit_message(
        &Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: descriptors,
        },
        5,
    )));
    d
}

/// Explicitly invoked by the ignored test; never searches private data by default.
/// Known filenames, exact complete lengths, complete PM4 coverage and the measured
/// EOP/draw signature prevent accepting partial captures as successful replay.
pub fn load_r86_capture(directory: &Path) -> Result<Dump, Fault> {
    let mut ibs = Vec::new();
    let mut labels = Vec::new();
    let mut draws = 0;
    let mut barriers = 0;
    for (i, (name, len)) in [
        ("ib-0143.bin", 144),
        ("ib-0144.bin", 1024),
        ("ib-0145.bin", 880),
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = std::fs::read(directory.join(name))
            .map_err(|e| Fault::BadMessage(format!("{name}: {e}")))?;
        if bytes.len() != len {
            return Err(Fault::BadMessage(format!(
                "{name}: incomplete capture (expected {len} bytes)"
            )));
        }
        for item in Walker::new(&bytes, IB_VAS[i]) {
            match item {
                Item::Type3 {
                    op: Op::EndOfPipe(e),
                    ..
                } => {
                    if e.release_mem || e.data_sel() != 4 || e.data != 0 {
                        return Err(Fault::BadMessage("r86 EOP signature differs".into()));
                    }
                    labels.push((e.addr, e.int_sel()));
                }
                Item::Type3 {
                    op: Op::DrawIndexAuto { .. },
                    ..
                } => draws += 1,
                Item::Type3 {
                    op: Op::AcquireMem(_),
                    ..
                } => barriers += 1,
                Item::Type3 {
                    op: Op::Unknown { .. } | Op::Short { .. },
                    ..
                }
                | Item::Truncated { .. }
                | Item::TrailingBytes { .. }
                | Item::Type1 { .. } => {
                    return Err(Fault::BadMessage(format!("{name}: incomplete/invalid PM4")))
                }
                _ => {}
            }
        }
        ibs.push(bytes);
    }
    let expected: Vec<_> = LABELS
        .iter()
        .enumerate()
        .map(|(i, &va)| (va, if i == 5 { 2 } else { 0 }))
        .collect();
    if labels != expected || draws != 1 || barriers != 2 {
        return Err(Fault::BadMessage(
            "r86 target/order/interrupt/draw/barrier signature differs".into(),
        ));
    }
    Ok(from_ibs(ibs.try_into().unwrap(), 1403))
}
