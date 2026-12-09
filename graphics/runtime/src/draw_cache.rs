// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Translation cache with equality-checked, hashed compiler inputs. Guest code,
//! fetch subroutines and image descriptors are still read/admitted each draw;
//! code changes cannot reuse a stale translation; runtime values and addresses
//! are refreshed even when the structural program hits the cache.
use crate::shader::{AbiKey, GraphicsAbi};
use opgpu_gcn::{cfg::Program, decode::Instruction};
use opgpu_gcn_spirv::{compile_full_shape, shape::ShaderShape, CompileError, FloatMode, Options};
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
pub(super) struct Code {
    insts: Vec<(usize, Instruction)>,
    hash: u64,
}
impl PartialEq for Code {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.hash == other.hash && self.insts == other.insts
    }
}
impl Eq for Code {}
impl Code {
    pub fn new(p: &Program) -> Self {
        Self {
            insts: p.insts.clone(),
            hash: crate::shader::key_fingerprint(&p.insts),
        }
    }
}
impl std::hash::Hash for Code {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.hash);
    }
}
#[derive(Hash, PartialEq, Eq)]
struct Key {
    program: Arc<Code>,
    subroutines: Vec<Arc<Code>>,
    abi: AbiKey,
    float_mode: FloatMode,
    // The NaN policy is independent of the arithmetic policy.
    // Persist nothing here, so ABI/compiler versions cannot cross process runs.
    gcn_nan: bool,
}
pub(super) struct Translations {
    pub(super) float_mode: FloatMode,
    words: HashMap<Key, (Arc<[u32]>, ShaderShape)>,
    pub stats: TranslationStats,
    pub histogram: KeyHistogram,
    diagnostic_hits: bool,
}
impl Default for Translations {
    fn default() -> Self {
        Self {
            float_mode: FloatMode::Exact,
            words: HashMap::new(),
            stats: TranslationStats::default(),
            histogram: KeyHistogram::default(),
            diagnostic_hits: std::env::var_os("OPGPU_CACHE_KEY_DIAGNOSTICS").is_some(),
        }
    }
}
impl Translations {
    #[cfg(test)]
    pub fn compile(
        &mut self,
        p: &Program,
        subs: &BTreeMap<u64, Program>,
        abi: &mut GraphicsAbi,
    ) -> Result<Arc<[u32]>, CompileError> {
        let prepared = super::program_cache::Prepared::for_test(p, subs);
        self.compile_profiled(&prepared, abi, &opgpu_vulkan::PreparationProfile::default())
    }
    pub fn compile_profiled(
        &mut self,
        prepared: &super::program_cache::Prepared,
        abi: &mut GraphicsAbi,
        profile: &opgpu_vulkan::PreparationProfile,
    ) -> Result<Arc<[u32]>, CompileError> {
        let p = &prepared.main.program;
        let subs = &prepared.subroutines;
        // Device admission must also run on translation-cache hits. Keep the
        // established keys for shaders without MinLod unchanged.
        if prepared.main.images && !opgpu_gcn_spirv::HostAbi::shader_resource_min_lod(abi) {
            for program in std::iter::once(p).chain(subs.values()) {
                if let Some((offset, i)) = program.insts.iter().find(|(_, i)| {
                    i.name().starts_with("image_") && i.name().split('_').any(|p| p == "cl")
                }) {
                    return Err(CompileError::Unsupported {
                        offset: *offset,
                        name: i.name(),
                        why: "shaderResourceMinLod is unavailable",
                    });
                }
            }
        }
        let prep = profile.mark();
        debug_assert_eq!(p.kind, opgpu_gcn::cfg::Kind::Shader);
        debug_assert!(subs
            .values()
            .all(|p| p.kind == opgpu_gcn::cfg::Kind::Subroutine));
        abi.set_subroutines(subs.keys().copied());
        let options = Options {
            float_mode: self.float_mode,
            ..Options::default()
        };
        let key = Key {
            program: prepared.main.code.clone(),
            subroutines: prepared.subcodes.clone(),
            abi: abi.compilation_key(),
            float_mode: options.float_mode,
            gcn_nan: options.nan == opgpu_gcn_spirv::NanMode::Gcn,
        };
        let cached = self.words.get(&key);
        if cached.is_none() || self.diagnostic_hits {
            let mut fields = abi.specialization_fields();
            fields.insert("float_mode", key.float_mode as u64);
            fields.insert("code", fingerprint(&key.program.insts, profile));
            fields.insert(
                "subroutine_code",
                fingerprint(
                    &key.subroutines.iter().map(|p| &p.insts).collect::<Vec<_>>(),
                    profile,
                ),
            );
            fields.insert(
                "subroutine_addresses",
                fingerprint(&subs.keys().collect::<Vec<_>>(), profile),
            );
            fields.insert(
                "legacy_key",
                fingerprint(
                    &(
                        &key.program.insts,
                        subs.iter()
                            .map(|(va, p)| (*va, &p.insts))
                            .collect::<Vec<_>>(),
                        fields["legacy_abi"],
                    ),
                    profile,
                ),
            );
            self.histogram.observe(fields);
        }
        profile.finish(prep, opgpu_vulkan::PrepPhase::TranslationKey, 0);
        if let Some((words, shape)) = cached {
            profile.count(opgpu_vulkan::PrepCounter::TranslationHits, 1);
            self.stats.hits += 1;
            abi.shape = *shape;
            return Ok(words.clone());
        }
        profile.count(opgpu_vulkan::PrepCounter::TranslationMisses, 1);
        // The immutable classification belongs to Prepared and is consumed only
        // on compilation. Cache hits above do no export-check preparation.
        abi.export_checks = Some(prepared.export_checks);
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

fn fingerprint(value: &impl std::hash::Hash, profile: &opgpu_vulkan::PreparationProfile) -> u64 {
    if !profile.enabled() {
        return crate::shader::key_fingerprint(value);
    }
    use std::hash::Hasher;
    struct Counted {
        inner: std::collections::hash_map::DefaultHasher,
        bytes: u64,
    }
    macro_rules! forward {
        ($($method:ident: $ty:ty),*) => {$(
            fn $method(&mut self, value: $ty) {
                self.bytes += std::mem::size_of::<$ty>() as u64;
                self.inner.$method(value);
            }
        )*};
    }
    impl Hasher for Counted {
        fn finish(&self) -> u64 {
            self.inner.finish()
        }
        fn write(&mut self, bytes: &[u8]) {
            self.bytes += bytes.len() as u64;
            self.inner.write(bytes);
        }
        forward!(write_u8: u8, write_u16: u16, write_u32: u32, write_u64: u64, write_u128: u128, write_usize: usize,
                 write_i8: i8, write_i16: i16, write_i32: i32, write_i64: i64, write_i128: i128, write_isize: isize);
    }
    let mut hasher = Counted {
        inner: Default::default(),
        bytes: 0,
    };
    value.hash(&mut hasher);
    profile.count(
        opgpu_vulkan::PrepCounter::TranslationFingerprintBytes,
        hasher.bytes,
    );
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_drawstate::{
        launch,
        state::{Shader, Stage},
    };
    use opgpu_gcn::cfg::Kind;
    #[test]
    fn float_policy_separates_translations_even_for_identical_word_streams() {
        // This shader has no float arithmetic: differing modes must still miss.
        let p = Program::build(&[0xbf810000], Kind::Shader).unwrap();
        let mut cache = Translations::default();
        cache.float_mode = FloatMode::Exact;
        let exact = cache.compile(&p, &BTreeMap::new(), &mut abi()).unwrap();
        cache.float_mode = FloatMode::Fast;
        let fast = cache.compile(&p, &BTreeMap::new(), &mut abi()).unwrap();
        assert_eq!(&*exact, &*fast);
        assert!(!Arc::ptr_eq(&exact, &fast));
        assert_eq!(cache.stats.compiled, 2);
        cache.float_mode = FloatMode::Exact;
        assert!(Arc::ptr_eq(
            &exact,
            &cache.compile(&p, &BTreeMap::new(), &mut abi()).unwrap()
        ));
        assert_eq!(cache.stats.hits, 1);
    }

    #[test]
    fn counted_fingerprints_preserve_hashes() {
        let profile = opgpu_vulkan::PreparationProfile::default();
        profile.set_enabled(true);
        let value = (vec![1u32, 2, 3], 7u8, -9i64, Some("structural state"));
        assert_eq!(
            fingerprint(&value, &profile),
            crate::shader::key_fingerprint(&value)
        );
        let fields = profile.stats().fields_since(Default::default(), 0);
        assert!(!fields.contains("prep_translation_fingerprint_bytes=0"));
    }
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
    fn cube_without_da_translation_cache_preserves_view_admission() {
        use opgpu_gcn_spirv::image::{Bindings, Resource, SampleType, Sampler};

        for op in [0x24, 0x27] {
            // image_sample_l, image_sample_lz
            let mut code: Vec<u32> = (0..4)
                .flat_map(|v| [0x7e00_02ff | v << 17, 1.5f32.to_bits()])
                .collect();
            let site = code.len();
            code.extend([
                0xf000_0f00 | op << 18, // DA clear, DMASK XYZW
                4 << 8 | 2 << 21,       // vaddr v0, vdata v4, T# s0, S# s8
                0xf800_180f,
                0x0706_0504,
                0xbf81_0000, // export v4..7, end
            ]);
            let p = Program::build(&code, Kind::Shader).unwrap();
            let name = p.insts.iter().find(|(o, _)| *o == site).unwrap().1.name();
            assert!(matches!(name, "image_sample_l" | "image_sample_lz"));
            let make = |size: u32, cubes: u32, base: u32, last: u32| {
                // Authored linear RGBA8 T#, with two or three cubes of backing.
                let t = [
                    0x10000 >> 8,
                    10 << 20,
                    (size - 1) | (size - 1) << 14,
                    4 | 5 << 3 | 6 << 6 | 7 << 9 | 8 << 20 | 11 << 28,
                    (cubes - 1) | (size - 1) << 13,
                    base | last << 13,
                    0,
                    0,
                ];
                let r = Resource::new(&t).unwrap();
                let s = Sampler::new([2 | 2 << 3 | 2 << 6, 15 * 256 << 12, 0, 0]).unwrap();
                let shader = Shader {
                    stage: Stage::Ps,
                    addr: 0x4000,
                    rsrc1: 0x002c_0000 | 7 | 3 << 6,
                    rsrc2: 13 << 1,
                    user_data: vec![0; 13],
                };
                // All views have the same valid hardware route. The compiler's
                // DA-clear admission must distinguish them independently of it.
                GraphicsAbi::new(
                    shader.clone(),
                    launch::pixel(shader.rsrc1, shader.rsrc2, 0, 0).unwrap(),
                    9,
                    true,
                )
                .with_images(BTreeMap::from([(
                    site,
                    Bindings {
                        resources: vec![r],
                        samplers: vec![s],
                    },
                )]))
                .with_native_images(BTreeMap::from([(
                    (site, 0, 0),
                    (0, SampleType::NativeFloat),
                )]))
            };
            let subs = BTreeMap::new();
            let mut cache = Translations::default();
            let words = cache.compile(&p, &subs, &mut make(16, 2, 0, 5)).unwrap();
            // A different T# shape in the admitted domain must still hit.
            assert!(Arc::ptr_eq(
                &words,
                &cache.compile(&p, &subs, &mut make(32, 3, 0, 5)).unwrap()
            ));
            assert_eq!(cache.stats.hits, 1);
            for (base, last) in [(6, 11), (0, 11)] {
                let warm = cache
                    .compile(&p, &subs, &mut make(16, 2, base, last))
                    .expect_err("cached DA-clear sampling must not admit another cube view")
                    .to_string();
                let cold = Translations::default()
                    .compile(&p, &subs, &mut make(16, 2, base, last))
                    .unwrap_err()
                    .to_string();
                assert_eq!(warm, cold);
                assert!(warm.contains(name), "{warm}");
                assert!(
                    warm.contains("view other than one cube at slices 0..5"),
                    "{warm}"
                );
            }
            assert_eq!(cache.stats.compiled, 1);
            assert_eq!(
                cache.stats.hits, 1,
                "refused views must never reuse the module"
            );
            assert!(Arc::ptr_eq(
                &words,
                &cache.compile(&p, &subs, &mut make(16, 2, 0, 5)).unwrap()
            ));
        }
    }

    #[test]
    fn min_lod_device_refusal_precedes_cached_words() {
        // Prepopulate an entry to exercise device admission on an actual hit;
        // translation's descriptor/initialization checks have already happened.
        let p = Program::build(&[0xf084_0100, 0x0040_0400, 0xbf81_0000], Kind::Shader).unwrap();
        assert_eq!(p.insts[0].1.name(), "image_sample_cl");
        let prepared = super::super::program_cache::Prepared::for_test(&p, &BTreeMap::new());
        let mut a = abi().with_shader_resource_min_lod(true);
        let mut cache = Translations::default();
        let options = Options::default();
        let key = Key {
            program: prepared.main.code.clone(),
            subroutines: prepared.subcodes.clone(),
            abi: a.compilation_key(),
            float_mode: cache.float_mode,
            gcn_nan: options.nan == opgpu_gcn_spirv::NanMode::Gcn,
        };
        cache
            .words
            .insert(key, (Arc::from([123u32]), ShaderShape::default()));
        assert_eq!(
            &*cache.compile(&p, &BTreeMap::new(), &mut a).unwrap(),
            &[123]
        );
        let err = cache.compile(&p, &BTreeMap::new(), &mut abi()).unwrap_err();
        assert_eq!(err.instruction(), Some((0, "image_sample_cl")));
        assert!(err.reason().contains("shaderResourceMinLod"));
    }

    #[test]
    fn shared_code_hash_collisions_still_compare_instructions() {
        let first = Program::build(&[0x7e0002f0, 0xbf810000], Kind::Shader).unwrap();
        let second = Program::build(&[0x7e0002f2, 0xbf810000], Kind::Shader).unwrap();
        let first = Code::new(&first);
        let mut second = Code::new(&second);
        second.hash = first.hash;
        assert!(first != second);
    }

    #[test]
    fn hits_only_fingerprint_and_observe_histograms_when_diagnostics_are_enabled() {
        let p = Program::build(
            &[
                0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
            ],
            Kind::Shader,
        )
        .unwrap();
        let prepared = super::super::program_cache::Prepared::for_test(&p, &BTreeMap::new());
        let profile = opgpu_vulkan::PreparationProfile::default();
        profile.set_enabled(true);
        let mut cache = Translations {
            diagnostic_hits: false,
            ..Default::default()
        };
        let first = cache
            .compile_profiled(&prepared, &mut abi(), &profile)
            .unwrap();
        // Clear telemetry to make any hit-side observation visible.
        cache.histogram = KeyHistogram::default();
        let before = profile.stats();
        let hit = cache
            .compile_profiled(&prepared, &mut abi(), &profile)
            .unwrap();
        assert!(Arc::ptr_eq(&first, &hit));
        assert!(cache.histogram.stats().distinct.is_empty());
        assert!(profile
            .stats()
            .fields_since(before, 0)
            .contains("prep_translation_fingerprint_bytes=0"));
        cache.diagnostic_hits = true;
        let before = profile.stats();
        cache
            .compile_profiled(&prepared, &mut abi(), &profile)
            .unwrap();
        assert!(!cache.histogram.stats().distinct.is_empty());
        assert!(!profile
            .stats()
            .fields_since(before, 0)
            .contains("prep_translation_fingerprint_bytes=0"));
    }
    #[test]
    fn translation_hits_do_no_export_check_preparation() {
        let p = Program::build(
            &[
                0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf068080,
                0xbf850001, 0xbf800000, 0xbf810000,
            ],
            Kind::Shader,
        )
        .unwrap();
        let prepared = super::super::program_cache::Prepared::for_test(&p, &BTreeMap::new());
        let mut cache = Translations::default();
        let mut first_abi = abi();
        let key = first_abi.compilation_key();
        let first = cache
            .compile_profiled(&prepared, &mut first_abi, &Default::default())
            .unwrap();
        assert!(first_abi.export_checks.is_some());
        assert_eq!(
            key,
            first_abi.compilation_key(),
            "classification is derived from code, never a new key input"
        );
        let mut hit_abi = abi();
        let hit = cache
            .compile_profiled(&prepared, &mut hit_abi, &Default::default())
            .unwrap();
        assert!(Arc::ptr_eq(&first, &hit));
        assert!(
            hit_abi.export_checks.is_none(),
            "cache hits bypass export-check preparation"
        );
        assert_eq!((cache.stats.compiled, cache.stats.hits), (1, 1));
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
