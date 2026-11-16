// SPDX-License-Identifier: BSD-2-Clause
// Keep the parked C1 format and CLI compatible with the runtime's pure reader.
#[path = "../../profiles/reader.rs"]
mod shared;
pub use shared::IndexedLeaf;
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Profile {
    pub xcr0: u64,
    pub constants: BTreeMap<u32, [u32; 4]>,
    pub indexed: BTreeMap<u32, IndexedLeaf>,
    pub fallback: [u32; 4],
}

impl Profile {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let profile = shared::Profile::parse(text)?;
        if profile.highest_basic {
            return Err("parked C1 runner supports only fixed CPUID fallback");
        }
        Ok(Self {
            xcr0: profile.xcr0,
            constants: profile.constants,
            indexed: profile.indexed,
            fallback: profile.fallback,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_fixed_profiles_remain_compatible_and_new_redirect_is_explicitly_refused() {
        let legacy = "c1_cpuid=1\nprofile=EPYC-Rome-v1\nxcr0=7\nfallback=0,0,0,0\nconstant=0,1,1,2,3\nconstant=1,0,0,0,0\nconstant=0x80000000,0,0,0,0\n";
        Profile::parse(legacy).unwrap();
        assert!(Profile::parse(&(legacy.to_owned() + "out_of_range=fixed\n")).is_ok());
        assert!(
            Profile::parse(&(legacy.to_owned() + "out_of_range=highest-basic\n"))
                .unwrap_err()
                .contains("parked C1 runner")
        );
    }
}
