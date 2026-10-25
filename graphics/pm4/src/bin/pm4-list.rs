//! Bounded packet listing for captured little-endian IB bytes; never follows jumps.
use opgpu_pm4::{opcode, Item, Op, Walker};
use std::io::{self, Read};

fn listing(bytes: &[u8], base: u64) -> String {
    let mut lines = String::new();
    for item in Walker::new(bytes, base) {
        let detail = match item {
            Item::Type3 { header, op, .. } => {
                let name = opcode::name(header.opcode()).unwrap_or("UNKNOWN");
                let fields = match op {
                    Op::EndOfPipe(e) => format!(
                        "target=0x{:x} value=0x{:016x} data_sel={} int_sel={}",
                        e.addr,
                        e.data,
                        e.data_sel(),
                        e.int_sel()
                    ),
                    Op::WriteData(w) => format!(
                        "target=0x{:x} dst_sel={} one_addr={} values={:?}",
                        w.addr(),
                        w.dst_sel(),
                        w.wr_one_addr(),
                        w.data
                    ),
                    Op::WaitRegMem(w) => format!(
                        "address=0x{:x} space={} reference=0x{:x} mask=0x{:x}",
                        if w.mem_space() == 1 {
                            w.addr()
                        } else {
                            u64::from(w.addr_lo)
                        },
                        w.mem_space(),
                        w.reference,
                        w.mask
                    ),
                    _ => format!("{op:?}"),
                };
                format!("{name} opcode=0x{:02x} {fields}", header.opcode())
            }
            _ => format!("{item:?}"),
        };
        lines.push_str(&format!("0x{:016x} {detail}\n", item.va()));
    }
    lines
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: pm4-list <ib.bin> <base-address (hex or decimal)>".into());
    }
    let base = if let Some(hex) = args[1].strip_prefix("0x") {
        u64::from_str_radix(hex, 16)?
    } else {
        args[1].parse()?
    };
    let mut bytes = Vec::new();
    std::fs::File::open(&args[0])?
        .take(65537)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "IB exceeds 64 KiB").into());
    }
    print!("{}", listing(&bytes, base));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_pm4::words::to_bytes;

    #[test]
    fn lists_signals_waits_and_malformed_suffix() {
        let bytes = to_bytes(&[
            0xc0044700, 0x514, 0x1234, 0x40000002, 0xaabbccdd, 0x11223344, 0xc0054900, 0x514,
            0x40000000, 0x5678, 2, 0x89abcdef, 0x12345678, 0xc0033700, 0x500, 0x9000, 3,
            0xdeadbeef, 0xc0053c00, 0x13, 0xabcc, 4, 0x55, 0xff, 4, 0xc0044700,
        ]);
        let text = listing(&bytes, 0x200000000);
        for expected in [
            "EVENT_WRITE_EOP",
            "target=0x200001234",
            "value=0x11223344aabbccdd",
            "RELEASE_MEM",
            "target=0x200005678",
            "value=0x1234567889abcdef",
            "WRITE_DATA",
            "target=0x300009000",
            "0xdeadbeef",
            "WAIT_REG_MEM",
            "address=0x40000abcc",
            "Truncated",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        assert!(listing(&[1, 2, 3], 0).contains("TrailingBytes"));
    }
}
