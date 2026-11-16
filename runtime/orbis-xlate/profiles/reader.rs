// SPDX-License-Identifier: BSD-2-Clause
//! Explicit oracle CPUID snapshot: never substitute Apple host CPUID for guest CPUID.
fn number(text: &str) -> Result<u64, &'static str> {
    if let Some(hex) = text.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).map_err(|_| "invalid hex number")
    } else {
        text.parse().map_err(|_| "invalid decimal number")
    }
}
use std::collections::BTreeMap;

#[path = "../xlate/src/cpuid_topology.rs"]
mod topology;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedLeaf {
    pub subleaves: BTreeMap<u32, [u32; 4]>,
    pub invalid: [u32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub xcr0: u64,
    pub constants: BTreeMap<u32, [u32; 4]>,
    pub indexed: BTreeMap<u32, IndexedLeaf>,
    /// Fixed reply for legacy profiles; subleaf-zero evidence for a redirect.
    pub fallback: [u32; 4],
    /// Redirect any out-of-range basic/extended/software leaf to leaf 0 EAX,
    /// retaining input ECX. QEMU 11.1.2 cpu.c:8624-8641 also does this for
    /// Centaur overflow; the effective O6 CPU has no Centaur range.
    pub highest_basic: bool,
}

fn row(value: &str, size: usize) -> Result<Vec<u32>, &'static str> {
    let values = value
        .split(',')
        .map(|s| u32::try_from(number(s)?).map_err(|_| "CPUID value overflow"))
        .collect::<Result<Vec<_>, _>>()?;
    if values.len() != size {
        return Err("invalid CPUID row");
    }
    Ok(values)
}

impl Profile {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut version = false;
        let mut name = false;
        let mut xcr0 = None;
        let mut fallback = None;
        let mut range_policy = None;
        let mut constants: BTreeMap<u32, [u32; 4]> = BTreeMap::new();
        let mut indexed: BTreeMap<u32, BTreeMap<u32, [u32; 4]>> = BTreeMap::new();
        let mut invalid = BTreeMap::new();
        let mut topology = BTreeMap::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (key, value) = line.split_once('=').ok_or("invalid CPUID line")?;
            match key {
                "c1_cpuid" if !version && value == "1" => version = true,
                "profile" if !name && value == "EPYC-Rome-v1" => name = true,
                "xcr0" if xcr0.is_none() => xcr0 = Some(number(value)?),
                "fallback" if fallback.is_none() => {
                    let r = row(value, 4)?;
                    fallback = Some(r.try_into().unwrap());
                }
                "out_of_range" if range_policy.is_none() => {
                    range_policy = Some(match value {
                        "fixed" => false,
                        "highest-basic" => true,
                        _ => return Err("unknown out-of-range policy"),
                    });
                }
                "constant" => {
                    let r = row(value, 5)?;
                    if constants.insert(r[0], r[1..].try_into().unwrap()).is_some() {
                        return Err("duplicate CPUID leaf");
                    }
                }
                "indexed" => {
                    let r = row(value, 6)?;
                    if indexed
                        .entry(r[0])
                        .or_default()
                        .insert(r[1], r[2..].try_into().unwrap())
                        .is_some()
                    {
                        return Err("duplicate CPUID subleaf");
                    }
                }
                "invalid" => {
                    let r = row(value, 5)?;
                    if invalid.insert(r[0], r[1..].try_into().unwrap()).is_some() {
                        return Err("duplicate invalid reply");
                    }
                }
                "topology" => {
                    let r = row(value, 6)?;
                    if !matches!(r[0], 0xb | 0x1f) || r[1] > 255 || r[2..5] != [0, 0, r[1]] {
                        return Err("invalid topology terminator");
                    }
                    if topology
                        .insert(r[0], (r[1], r[2..].try_into().unwrap()))
                        .is_some()
                    {
                        return Err("duplicate topology terminator");
                    }
                }
                _ => return Err("unknown/duplicate CPUID field"),
            }
        }
        for (leaf, (terminator, terminal)) in topology {
            let terminal: [u32; 4] = terminal;
            let subleaves = indexed.entry(leaf).or_default();
            if constants.contains_key(&leaf)
                || invalid.contains_key(&leaf)
                || subleaves.len() != terminator as usize
                || (0..terminator).any(|subleaf| {
                    subleaves
                        .get(&subleaf)
                        .is_none_or(|r| r[2] & 0xff != subleaf || r[2] & 0xff00 == 0)
                })
            {
                return Err("incomplete/conflicting topology snapshot");
            }
            subleaves.insert(terminator, terminal);
            subleaves.extend(topology::topology_tail(terminator, terminal[3]));
            // Same sampled first-invalid reply as the translator. XI.md, N3:
            // inputs >255 use this fixed reply instead of echoing their input.
            invalid.insert(leaf, [0, 0, (terminator + 1) & 0xff, terminal[3]]);
        }
        let xcr0 = xcr0.ok_or("missing xcr0")?;
        if !version
            || !name
            || xcr0 & 3 != 3
            || !constants.contains_key(&0)
            || !constants.contains_key(&1)
            || !constants.contains_key(&0x80000000)
            || constants.keys().any(|k| indexed.contains_key(k))
            || indexed.keys().any(|k| !invalid.contains_key(k))
            || invalid.keys().any(|k| !indexed.contains_key(k))
        {
            return Err("incomplete/conflicting CPUID snapshot");
        }
        let fallback = fallback.ok_or("missing fallback")?;
        let highest_basic = range_policy.unwrap_or(false);
        if highest_basic {
            let highest = constants[&0][0];
            let zero = constants
                .get(&highest)
                .or_else(|| indexed.get(&highest)?.get(&0));
            if zero != Some(&fallback) {
                return Err("redirect fallback disagrees with highest basic subleaf zero");
            }
        }
        Ok(Self {
            xcr0,
            constants,
            indexed: indexed
                .into_iter()
                .map(|(leaf, subleaves)| {
                    (
                        leaf,
                        IndexedLeaf {
                            subleaves,
                            invalid: invalid[&leaf],
                        },
                    )
                })
                .collect(),
            fallback,
            highest_basic,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "c1_cpuid=1\nprofile=EPYC-Rome-v1\nxcr0=7\nfallback=0,0,0,0\nconstant=0,31,1,2,3\nconstant=1,0,0,0,0\nconstant=0x80000000,0,0,0,0\n";

    #[test]
    fn range_policy_defaults_to_legacy_fixed_and_rejects_ambiguous_metadata() {
        assert!(!Profile::parse(BASE).unwrap().highest_basic);
        let redirect = BASE.to_owned() + "constant=31,0,0,0,0\nout_of_range=highest-basic\n";
        assert!(Profile::parse(&redirect).unwrap().highest_basic);
        assert!(Profile::parse(&redirect.replace("fallback=0,0,0,0", "fallback=1,0,0,0")).is_err());
        assert!(Profile::parse(&redirect.replace("constant=31,0,0,0,0\n", "")).is_err());
        for extra in [
            "out_of_range=unknown\n",
            "out_of_range=fixed\nout_of_range=highest-basic\n",
        ] {
            assert!(Profile::parse(&(BASE.to_owned() + extra)).is_err());
        }
    }

    fn topology_fixture(leaf: u32, terminator: u32) -> String {
        let mut text = BASE.to_string();
        for subleaf in 0..terminator {
            // Valid levels deliberately carry a different APIC ID: the
            // captured terminator, not the first level, owns the tail's ID.
            text += &format!("indexed={leaf},{subleaf},1,2,{},123\n", 0x100 | subleaf);
        }
        text + &format!("topology={leaf},{terminator},0,0,{terminator},305419896\n")
    }

    #[test]
    fn topology_tail_and_fixed_fallback_match_translator_policy() {
        for leaf in [0xb, 0x1f] {
            for terminator in [0, 2, 5, 255] {
                let profile = Profile::parse(&topology_fixture(leaf, terminator)).unwrap();
                let snapshot = &profile.indexed[&leaf];
                assert_eq!(snapshot.subleaves.len(), 256);
                for subleaf in 0..=255 {
                    let expected = if subleaf < terminator {
                        [1, 2, 0x100 | subleaf, 123]
                    } else {
                        [0, 0, subleaf, 0x1234_5678]
                    };
                    assert_eq!(snapshot.subleaves[&subleaf], expected);
                }
                // XI.md N3: the table's fallback cannot echo arbitrary input.
                for subleaf in [256, 257, 4096, u32::MAX] {
                    assert_eq!(
                        snapshot
                            .subleaves
                            .get(&subleaf)
                            .copied()
                            .unwrap_or(snapshot.invalid),
                        [0, 0, (terminator + 1) & 0xff, 0x1234_5678]
                    );
                }
            }
        }
        let both = topology_fixture(0xb, 0) + "topology=31,0,0,0,0,99\n";
        assert_eq!(Profile::parse(&both).unwrap().indexed.len(), 2);
    }

    #[test]
    fn topology_schema_rejects_incomplete_conflicting_and_malformed_rows() {
        let text = topology_fixture(0xb, 2);
        for extra in [
            "topology=11,2,0,0,2,305419896\n", // Duplicate rule.
            "constant=11,0,0,0,0\n",
            "invalid=11,0,0,3,305419896\n",   // Two fallback policies.
            "indexed=11,2,0,0,2,305419896\n", // Explicit terminator.
            "indexed=11,200,0,0,200,305419896\n", // Explicit derived tail.
        ] {
            assert!(Profile::parse(&(text.clone() + extra)).is_err(), "{extra}");
        }
        for (from, to) in [
            ("indexed=11,1,1,2,257,123\n", ""),
            ("indexed=11,1", "indexed=11,3"),
            ("1,2,257,123", "1,2,256,123"), // Wrong echoed index.
            ("1,2,257,123", "0,0,1,123"),   // An earlier terminator.
            ("topology=11,2,0,0,2", "topology=11,2,1,0,2"),
            ("topology=11,2,0,0,2", "topology=11,2,0,1,2"),
            ("topology=11,2,0,0,2", "topology=11,2,0,0,258"),
            ("topology=11,2,0,0,2", "topology=11,2,0,0,3"),
            ("topology=11,2,0,0,2", "topology=11,256,0,0,256"),
            ("topology=11,2", "topology=7,2"),
        ] {
            assert_ne!(text.replace(from, to), text, "fixture must change");
            assert!(Profile::parse(&text.replace(from, to)).is_err(), "{to}");
        }
        for bad in ["topology=11,0,0,0,0\n", "topology=11,0,0,0,0,0x100000000\n"] {
            assert!(Profile::parse(&(BASE.to_string() + bad)).is_err());
        }
    }

    #[test]
    fn absent_topology_and_non_topology_leaves_keep_explicit_replies() {
        let text = BASE.to_string()
            + "constant=11,0,0,0,0\nindexed=31,0,0,0,0,0\ninvalid=31,0,0,0,0\n"
            + "indexed=7,0,0,2,0,0\ninvalid=7,0,0,0,0\n";
        let profile = Profile::parse(&text).unwrap();
        assert_eq!(profile.constants[&11], [0; 4]);
        for leaf in [7, 31] {
            assert_eq!(profile.indexed[&leaf].subleaves.len(), 1);
            assert_eq!(profile.indexed[&leaf].invalid, [0; 4]);
        }
    }

    #[test]
    fn exporter_hex_records_parse_independently_of_row_order() {
        let text = BASE.to_string()
            + "topology=0x1f,0x2,0x0,0x0,0x2,0x12345678\n"
            + "indexed=0x1f,0x1,0x1,0x2,0x101,0x12345678\n"
            + "indexed=0x1f,0x0,0x1,0x2,0x100,0x12345678\n";
        let profile = Profile::parse(&text).unwrap();
        assert_eq!(
            profile.indexed[&0x1f].subleaves[&200],
            [0, 0, 200, 0x1234_5678]
        );
        assert_eq!(profile.indexed[&0x1f].invalid, [0, 0, 3, 0x1234_5678]);
    }

    #[test]
    fn explicit_profile_and_indexed_replies() {
        // Invented arithmetic/transport fixture, not the actual EPYC profile.
        let text="c1_cpuid=1\nprofile=EPYC-Rome-v1\nxcr0=7\nfallback=0,0,0,0\nconstant=0,7,1,2,3\nconstant=1,0,0,0,0\nconstant=0x80000000,0,0,0,0\nindexed=7,0,0,2,0,0\ninvalid=7,0,0,0,0\n";
        let p = Profile::parse(text).unwrap();
        assert_eq!(p.indexed[&7].subleaves[&0][1], 2);
        for extra in [
            "profile=EPYC-Rome-v1\n",
            "constant=7,0,0,0,0\n",
            "indexed=7,0,0,0,0,0\n",
            "unknown=1\n",
        ] {
            assert!(Profile::parse(&(text.to_string() + extra)).is_err());
        }
        for (from, to) in [
            ("EPYC-Rome-v1", "host"),
            ("xcr0=7", "xcr0=0"),
            ("invalid=7,0,0,0,0\n", ""),
        ] {
            assert!(Profile::parse(&text.replace(from, to)).is_err());
        }
    }
}
