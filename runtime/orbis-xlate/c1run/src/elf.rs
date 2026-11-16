// SPDX-License-Identifier: BSD-2-Clause
//! Deliberately narrower than a general ELF loader. Only approved own static fixtures.
use crate::sha256;
use std::collections::BTreeMap;

pub const MEMORY_SIZE: u64 = 64 * 1024 * 1024;
pub const STACK_BASE: u64 = MEMORY_SIZE - 0x20000;
pub const STACK_SIZE: usize = 0x10000;
pub const MAX_FILE: usize = 16 * 1024 * 1024;

pub fn number(text: &str) -> Result<u64, &'static str> {
    if let Some(hex) = text.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).map_err(|_| "invalid hex number")
    } else {
        text.parse().map_err(|_| "invalid decimal number")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub offset: u64,
    pub address: u64,
    pub file_size: u64,
    pub memory_size: u64,
    pub flags: u64,
}

#[derive(Clone, Debug)]
pub struct Manifest {
    pub hash: String,
    pub fixture_manifest_hash: String,
    pub payload_instructions: u64,
    pub entry: u64,
    pub workload: u64,
    pub iterations: u64,
    pub work: u64,
    pub checksum: u64,
    pub warm: bool,
    pub loads: Vec<Segment>,
}

impl Manifest {
    pub fn threads(&self) -> usize {
        if self.workload == 9 {
            2
        } else {
            1
        }
    }

    pub fn approve_timing(&self, primary: bool) -> Result<(), &'static str> {
        if self.threads() == 2 && primary {
            return Err("contention requires diagnostic timing");
        }
        Ok(())
    }

    /// Strict key=value transport. Repeated load rows are an ordered exact whitelist.
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut values = BTreeMap::new();
        let mut loads = Vec::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (key, value) = line.split_once('=').ok_or("expected key=value")?;
            if key == "load" {
                let row = value
                    .split(',')
                    .map(number)
                    .collect::<Result<Vec<_>, _>>()?;
                if row.len() != 5 || loads.len() == 8 {
                    return Err("invalid load row");
                }
                loads.push(Segment {
                    offset: row[0],
                    address: row[1],
                    file_size: row[2],
                    memory_size: row[3],
                    flags: row[4],
                });
            } else if values.insert(key, value).is_some() {
                return Err("duplicate manifest key");
            }
        }
        let contention = values.get("workload").and_then(|v| number(v).ok()) == Some(9);
        if values.get("protocol").copied() != Some(if contention { "c1-f2" } else { "c1-f1" }) {
            return Err("workload/protocol mismatch");
        }
        let mut take = |key| values.remove(key).ok_or("missing manifest key");
        if take("c1_manifest")? != "1"
            || take("fixture")? != "xlate_c1_static"
            || !["c1-f1", "c1-f2"].contains(&take("protocol")?)
        {
            return Err("unsupported fixture/protocol");
        }
        let hash = take("elf_sha256")?.to_string();
        let fixture_manifest_hash = take("fixture_manifest_sha256")?.to_string();
        for hash in [&hash, &fixture_manifest_hash] {
            if hash.len() != 64
                || !hash
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            {
                return Err("invalid SHA-256");
            }
        }
        let payload_instructions = number(take("payload_instructions")?)?;
        let entry = number(take("entry")?)?;
        let workload = number(take("workload")?)?;
        let iterations = number(take("iterations")?)?;
        let work = number(take("expected_work")?)?;
        let checksum = number(take("expected_checksum")?)?;
        let warm = match take("temperature")? {
            "warm" => true,
            "cold" => false,
            _ => return Err("invalid temperature"),
        };
        if !values.is_empty()
            || loads.is_empty()
            || !((1..=6).contains(&workload) || workload == 9)
            || !(1..=2147483647).contains(&iterations)
            || payload_instructions == 0
            || (workload != 6 && work == 0)
            || (workload == 6 && work != 0)
        {
            return Err("invalid/unknown manifest field");
        }
        Ok(Self {
            hash,
            fixture_manifest_hash,
            payload_instructions,
            entry,
            workload,
            iterations,
            work,
            checksum,
            warm,
            loads,
        })
    }
}

fn uint(bytes: &[u8], offset: usize, len: usize) -> Result<u64, &'static str> {
    let slice = bytes
        .get(offset..offset.checked_add(len).ok_or("ELF overflow")?)
        .ok_or("truncated ELF")?;
    let mut value = [0; 8];
    value[..len].copy_from_slice(slice);
    Ok(u64::from_le_bytes(value))
}

pub fn validate(bytes: &[u8], manifest: &Manifest) -> Result<(), &'static str> {
    if bytes.len() > MAX_FILE || bytes.len() < 64 || sha256::digest(bytes) != manifest.hash {
        return Err("ELF size/hash mismatch");
    }
    if &bytes[..7] != b"\x7fELF\x02\x01\x01"
        || ![0, 9].contains(&bytes[7])
        || bytes[8..16] != [0; 8]
        || ![2, 0xfe10].contains(&uint(bytes, 16, 2)?)
        || uint(bytes, 18, 2)? != 62
        || uint(bytes, 20, 4)? != 1
        || uint(bytes, 24, 8)? != manifest.entry
        || uint(bytes, 48, 4)? != 0
        || uint(bytes, 52, 2)? != 64
        || uint(bytes, 54, 2)? != 56
    {
        return Err("unsupported ELF header");
    }
    let offset = usize::try_from(uint(bytes, 32, 8)?).map_err(|_| "ELF offset overflow")?;
    let count = uint(bytes, 56, 2)? as usize;
    if offset < 64
        || count == 0
        || count > 16
        || offset
            .checked_add(count * 56)
            .is_none_or(|end| end > bytes.len())
    {
        return Err("invalid program headers");
    }
    let mut loads: Vec<Segment> = Vec::new();
    let mut executable_entry = false;
    for i in 0..count {
        let at = offset + i * 56;
        let kind = uint(bytes, at, 4)?;
        let flags = uint(bytes, at + 4, 4)?;
        let off = uint(bytes, at + 8, 8)?;
        let address = uint(bytes, at + 16, 8)?;
        let filesz = uint(bytes, at + 32, 8)?;
        let memsz = uint(bytes, at + 40, 8)?;
        let align = uint(bytes, at + 48, 8)?;
        if off
            .checked_add(filesz)
            .is_none_or(|end| end > bytes.len() as u64)
        {
            return Err("segment outside file");
        }
        match kind {
            1 => {
                let end = address.checked_add(memsz).ok_or("segment overflow")?;
                if address < 0x10000
                    || end > STACK_BASE - 0x1000
                    || memsz == 0
                    || filesz > memsz
                    || ![4, 5, 6].contains(&flags)
                    || address % 4096 != 0
                    || memsz > 32 * 1024 * 1024
                    || (align > 1 && (!align.is_power_of_two() || address % align != off % align))
                {
                    return Err("invalid LOAD bounds/permissions");
                }
                let page_end = (end + 4095) & !4095;
                if loads.iter().any(|s| {
                    address < ((s.address + s.memory_size + 4095) & !4095) && s.address < page_end
                }) {
                    return Err("overlapping LOAD pages");
                }
                if flags == 5 && (address..address + filesz).contains(&manifest.entry) {
                    executable_entry = true;
                }
                loads.push(Segment {
                    offset: off,
                    address,
                    file_size: filesz,
                    memory_size: memsz,
                    flags,
                });
            }
            4 | 6 => {} // NOTE/PHDR metadata, never mapped on its own.
            0x61000001 if flags == 4 && filesz == 64 && memsz == 64 => {
                // Our own sce.ld process-param metadata. No loader/HLE interpretation.
                if !manifest.loads.iter().any(|s| {
                    address >= s.address
                        && address
                            .checked_add(64)
                            .zip(s.address.checked_add(s.file_size))
                            .is_some_and(|(end, load_end)| end <= load_end)
                }) {
                    return Err("process param outside LOAD");
                }
            }
            0x6474e551 if flags == 6 && filesz == 0 => {} // Non-executable GNU_STACK.
            _ => return Err("unsupported program header (dynamic/TLS/interpreter forbidden)"),
        }
    }
    if !executable_entry || loads != manifest.loads {
        return Err("LOAD whitelist or entry mismatch");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn own_elf() -> (Vec<u8>, Manifest) {
        let mut b = vec![0; 0x1001];
        b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        fn put(b: &mut [u8], at: usize, value: u64, len: usize) {
            b[at..at + len].copy_from_slice(&value.to_le_bytes()[..len]);
        }
        for (at, v, len) in [
            (16, 2, 2),
            (18, 62, 2),
            (20, 1, 4),
            (24, 0x10000, 8),
            (32, 64, 8),
            (52, 64, 2),
            (54, 56, 2),
            (56, 1, 2),
            (64, 1, 4),
            (68, 5, 4),
            (72, 0x1000, 8),
            (80, 0x10000, 8),
            (96, 1, 8),
            (104, 4096, 8),
            (112, 4096, 8),
        ] {
            put(&mut b, at, v, len);
        }
        // Synthetic source-owned ELF metadata: never executed by these tests.
        let m = Manifest {
            hash: sha256::digest(&b),
            fixture_manifest_hash: "0".repeat(64),
            payload_instructions: 10,
            entry: 0x10000,
            workload: 1,
            iterations: 1,
            work: 1,
            checksum: 0,
            warm: false,
            loads: vec![Segment {
                offset: 0x1000,
                address: 0x10000,
                file_size: 1,
                memory_size: 4096,
                flags: 5,
            }],
        };
        (b, m)
    }
    #[test]
    fn exact_image_and_segment_whitelist() {
        let (mut b, mut m) = own_elf();
        assert!(validate(&b, &m).is_ok());
        b[0x1000] = 1;
        assert!(validate(&b, &m).is_err());
        m.hash = sha256::digest(&b);
        assert!(validate(&b, &m).is_ok());
        m.loads[0].flags = 6;
        assert!(validate(&b, &m).is_err());
    }

    #[test]
    fn own_sce_metadata_is_inert_and_must_be_inside_a_load() {
        let (mut bytes, mut m) = own_elf();
        bytes[16..18].copy_from_slice(&0xfe10u16.to_le_bytes());
        bytes[56..58].copy_from_slice(&2u16.to_le_bytes());
        bytes[96..104].copy_from_slice(&64u64.to_le_bytes());
        m.loads[0].file_size = 64;
        bytes.resize(0x1040, 0);
        let mut header = [0u8; 56];
        header[..4].copy_from_slice(&0x61000001u32.to_le_bytes());
        header[4..8].copy_from_slice(&4u32.to_le_bytes());
        for (at, value) in [(8, 0x1000u64), (16, 0x10000), (32, 64), (40, 64), (48, 8)] {
            header[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[120..176].copy_from_slice(&header);
        m.hash = sha256::digest(&bytes);
        assert!(validate(&bytes, &m).is_ok());
        bytes[136..144].copy_from_slice(&u64::MAX.to_le_bytes());
        m.hash = sha256::digest(&bytes);
        assert!(validate(&bytes, &m).is_err());
    }

    #[test]
    fn overlapping_pages_bss_entry_and_overflow_fail() {
        let (bytes, m) = own_elf();
        let mut bad_entry = m.clone();
        bad_entry.entry += 1;
        let mut bss = bytes.clone();
        bss[24..32].copy_from_slice(&bad_entry.entry.to_le_bytes());
        bad_entry.hash = sha256::digest(&bss);
        assert!(validate(&bss, &bad_entry).is_err());
        let mut overflow = bytes.clone();
        overflow[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
        let mut approved = m.clone();
        approved.hash = sha256::digest(&overflow);
        assert!(validate(&overflow, &approved).is_err());
        let mut overlap = bytes.clone();
        overlap[56..58].copy_from_slice(&2u16.to_le_bytes());
        let header: Vec<_> = overlap[64..120].to_vec();
        overlap[120..176].copy_from_slice(&header);
        let mut approved = m;
        approved.loads.push(approved.loads[0].clone());
        approved.hash = sha256::digest(&overlap);
        assert_eq!(validate(&overlap, &approved), Err("overlapping LOAD pages"));
    }
    #[test]
    fn reject_truncation_and_disallowed_headers_even_with_approved_hash() {
        let (b, m) = own_elf();
        for n in [0, 7, 63, 64, 119, 0x1000] {
            let mut m = m.clone();
            m.hash = sha256::digest(&b[..n]);
            assert!(validate(&b[..n], &m).is_err());
        }
        for (offset, value) in [
            (4, 1),
            (7, 3),
            (16, 3),
            (18, 183),
            (54, 55),
            (56, 17),
            (64, 2),
            (68, 7),
            (82, 0),
            (111, 255),
        ] {
            let mut b = b.clone();
            b[offset] = value;
            let mut m = m.clone();
            m.hash = sha256::digest(&b);
            assert!(validate(&b, &m).is_err(), "offset {offset}");
        }
    }
    #[test]
    fn manifest_is_strict() {
        let (b, m) = own_elf();
        let text=format!("c1_manifest=1\nfixture=xlate_c1_static\nprotocol=c1-f1\nelf_sha256={}\nfixture_manifest_sha256={}\npayload_instructions=10\nentry=0x10000\nworkload=1\niterations=1\nexpected_work=1\nexpected_checksum=0\ntemperature=cold\nload=4096,65536,1,4096,5\n",m.hash,m.fixture_manifest_hash);
        assert!(validate(&b, &Manifest::parse(&text).unwrap()).is_ok());
        assert!(Manifest::parse(
            &text
                .replace("workload=1", "workload=6")
                .replace("expected_work=1", "expected_work=0")
        )
        .is_ok());
        let contention = text
            .replace("workload=1", "workload=9")
            .replace("protocol=c1-f1", "protocol=c1-f2");
        let approved = Manifest::parse(&contention).unwrap();
        assert_eq!(approved.threads(), 2);
        assert!(approved.approve_timing(true).is_err());
        assert!(approved.approve_timing(false).is_ok());
        assert!(Manifest::parse(&contention.replace("protocol=c1-f2", "protocol=c1-f1")).is_err());
        assert!(Manifest::parse(&text.replace("protocol=c1-f1", "protocol=c1-f2")).is_err());
        for extra in ["workload=1\n", "extra=1\n", "load=1,2,3\n"] {
            assert!(Manifest::parse(&(text.clone() + extra)).is_err());
        }
        assert!(Manifest::parse(&text.replace("expected_work=1", "expected_work=0")).is_err());
    }
}
