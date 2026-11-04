// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Translation cache with equality-checked, hashed compiler inputs. Guest code,
//! fetch subroutines and image descriptors are still read/admitted each draw;
//! code changes cannot reuse a stale translation; runtime values and addresses
//! are refreshed even when the structural program hits the cache.
use crate::shader::{AbiKey, GraphicsAbi};
use opgpu_gcn::{cfg::Program, decode::Instruction};
use opgpu_gcn_spirv::{compile_full_shape, shape::ShaderShape, CompileError, Options};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::Instant,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TranslationStats {
    pub compiled: u64,
    pub hits: u64,
    pub compile_us: u64,
}

/// Bounded telemetry of observed field fingerprints and changes between uses
/// of the same main code/stage. Hashes never decide translation reuse.
#[derive(Default)]
pub struct KeyHistogram {
    values: BTreeMap<&'static str, BTreeSet<u64>>,
    changes: BTreeMap<&'static str, u64>,
    previous: BTreeMap<(u64, u64), BTreeMap<&'static str, u64>>,
    saturated: bool,
}
#[derive(Clone, Debug, Default)]
pub struct KeyHistogramStats {
    pub distinct: BTreeMap<&'static str, usize>,
    pub changes: BTreeMap<&'static str, u64>,
    pub saturated: bool,
}
impl KeyHistogram {
    pub fn observe(&mut self, fields: BTreeMap<&'static str, u64>) {
        let group = (fields["stage"], fields["code"]);
        let previous = self.previous.get(&group);
        for (&name, &value) in &fields {
            let set = self.values.entry(name).or_default();
            if set.len() < 16384 {
                set.insert(value);
            } else {
                self.saturated = true;
            }
            if previous
                .and_then(|p| p.get(name))
                .is_some_and(|old| *old != value)
            {
                *self.changes.entry(name).or_default() += 1;
            }
        }
        if self.previous.len() < 16384 || self.previous.contains_key(&group) {
            self.previous.insert(group, fields);
        } else {
            self.saturated = true;
        }
    }
    pub fn stats(&self) -> KeyHistogramStats {
        KeyHistogramStats {
            distinct: self.values.iter().map(|(&n, v)| (n, v.len())).collect(),
            changes: self.changes.clone(),
            saturated: self.saturated,
        }
    }
}

// Program::build deterministically derives blocks from reachable instructions
// and Kind. Main programs are always Shader; fetched programs always Subroutine.
// Include instruction offsets and ordered subroutine bodies. Runtime target
// addresses are checked against the per-draw target table, not baked into code.
type Code = Vec<(usize, Instruction)>;
#[derive(Hash, PartialEq, Eq)]
struct Key {
    program: Code,
    subroutines: Vec<Code>,
    abi: AbiKey,
    // Options::default currently has exactly one input: NanMode::Gcn.
    // Persist nothing here, so ABI/compiler versions cannot cross process runs.
    gcn_nan: bool,
}
#[derive(Default)]
pub(super) struct Translations {
    words: HashMap<Key, (Arc<[u32]>, ShaderShape)>,
    pub stats: TranslationStats,
    pub histogram: KeyHistogram,
}
impl Translations {
    pub fn compile(
        &mut self,
        p: &Program,
        subs: &BTreeMap<u64, Program>,
        abi: &mut GraphicsAbi,
    ) -> Result<Arc<[u32]>, CompileError> {
        debug_assert_eq!(p.kind, opgpu_gcn::cfg::Kind::Shader);
        debug_assert!(subs
            .values()
            .all(|p| p.kind == opgpu_gcn::cfg::Kind::Subroutine));
        abi.set_subroutines(subs.keys().copied());
        let options = Options::default();
        let key = Key {
            program: p.insts.clone(),
            subroutines: subs.values().map(|p| p.insts.clone()).collect(),
            abi: abi.compilation_key(),
            gcn_nan: options.nan == opgpu_gcn_spirv::NanMode::Gcn,
        };
        let mut fields = abi.specialization_fields();
        fields.insert("code", crate::shader::key_fingerprint(&key.program));
        fields.insert(
            "subroutine_code",
            crate::shader::key_fingerprint(&key.subroutines),
        );
        fields.insert(
            "subroutine_addresses",
            crate::shader::key_fingerprint(&subs.keys().collect::<Vec<_>>()),
        );
        fields.insert(
            "legacy_key",
            crate::shader::key_fingerprint(&(
                &key.program,
                subs.iter()
                    .map(|(va, p)| (*va, &p.insts))
                    .collect::<Vec<_>>(),
                fields["legacy_abi"],
            )),
        );
        self.histogram.observe(fields);
        if let Some((words, shape)) = self.words.get(&key) {
            self.stats.hits += 1;
            abi.shape = *shape;
            return Ok(words.clone());
        }
        let started = Instant::now();
        let result = if abi.cached_vertex() {
            abi.cached_vertex_module()
                .map(|words| opgpu_gcn_spirv::shape::Compilation {
                    shape: ShaderShape {
                        guest_sgprs: abi.launch.rsrc1.sgprs.min(104),
                        guest_vgprs: abi.launch.rsrc1.vgprs.min(256),
                        spirv: opgpu_gcn_spirv::shape::SpirvShape::from_words(&words)
                            .expect("builder produced a valid module"),
                        ..Default::default()
                    },
                    words,
                })
                .map_err(|error| CompileError::Abi {
                    offset: None,
                    error,
                })
        } else {
            compile_full_shape(p, subs, abi, &options)
        };
        self.stats.compile_us += started.elapsed().as_micros() as u64;
        let compiled = result?;
        abi.shape = compiled.shape;
        let words: Arc<[u32]> = compiled.words.into();
        self.stats.compiled += 1;
        self.words.insert(key, (words.clone(), compiled.shape));
        Ok(words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_drawstate::{
        launch,
        state::{Shader, Stage},
    };
    use opgpu_gcn::cfg::Kind;
    fn abi() -> GraphicsAbi {
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0x4000,
            rsrc1: 0x002c0000,
            rsrc2: 0,
            user_data: vec![],
        };
        GraphicsAbi::new(
            shader.clone(),
            launch::pixel(shader.rsrc1, 0, 0, 0).unwrap(),
            9,
            true,
        )
    }
    #[test]
    fn translation_cache_reuses_words_but_observes_code_launch_and_subroutine_changes() {
        // Authored mov/export/end shader, shared with the synthetic draw fixture.
        let code = [
            0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
        ];
        let p = Program::build(&code, Kind::Shader).unwrap();
        let mut cache = Translations::default();
        let subs = BTreeMap::new();
        let mut first_abi = abi();
        let first = cache.compile(&p, &subs, &mut first_abi).unwrap();
        let mut cached_abi = abi();
        let same = cache.compile(&p, &subs, &mut cached_abi).unwrap();
        assert_eq!(first_abi.shape, cached_abi.shape);
        assert_eq!(cached_abi.shape.spirv.bytes, same.len() * 4);
        assert!(cached_abi.shape.spirv.instructions > 0);
        assert!(Arc::ptr_eq(&first, &same));
        assert_eq!(cache.stats.compiled, 1);
        assert_eq!(cache.stats.hits, 1);
        let mut changed = code;
        changed[0] = 0x7e0002f2;
        let second = cache
            .compile(
                &Program::build(&changed, Kind::Shader).unwrap(),
                &subs,
                &mut abi(),
            )
            .unwrap();
        assert_ne!(first, second);
        let mut early = abi().with_depth_before_shader(true);
        let third = cache.compile(&p, &subs, &mut early).unwrap();
        assert_ne!(first, third);
        let mut launch = abi();
        launch.launch.rsrc1.float_mode ^= 1;
        cache.compile(&p, &subs, &mut launch).unwrap();
        let mut address = abi();
        address.shader.addr += 256;
        assert!(Arc::ptr_eq(
            &first,
            &cache.compile(&p, &subs, &mut address).unwrap()
        ));
        // Runtime SGPR values, resource numbers and subroutine addresses are
        // data. Subroutine bodies and resource structural classes stay keyed.
        let mut user = abi();
        user.shader.user_data.push(123);
        assert!(Arc::ptr_eq(
            &first,
            &cache.compile(&p, &subs, &mut user).unwrap()
        ));
        let mut subs = BTreeMap::from([(
            0x8000,
            Program::build(&[0xbe802000], Kind::Subroutine).unwrap(),
        )]);
        cache.compile(&p, &subs, &mut abi()).unwrap();
        subs.insert(
            0x8000,
            Program::build(&[0x7e0002f2, 0xbe802000], Kind::Subroutine).unwrap(),
        );
        cache.compile(&p, &subs, &mut abi()).unwrap();
        let sub = subs.remove(&0x8000).unwrap();
        subs.insert(0x9000, sub);
        cache.compile(&p, &subs, &mut abi()).unwrap();
        assert_eq!(cache.stats.compiled, 6);
        assert_eq!(cache.stats.hits, 4);
    }
}
