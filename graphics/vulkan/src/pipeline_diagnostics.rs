// SPDX-License-Identifier: BSD-2-Clause
//! Creation-only diagnostics. Never part of cache identity or the warm lookup path.
use super::*;

#[derive(Default)]
pub(super) struct PipelineDiagnostics {
    enabled: bool,
    previous: Vec<KeyProfile>,
}

struct KeyProfile {
    ordinal: u64,
    kind: &'static str,
    // Stage and native module handles, sorted as a set. The module cache uses
    // full SPIR-V equality; fingerprints are deliberately not identity here.
    modules: Vec<(u64, u64)>,
    fields: BTreeMap<String, u64>,
    dynamic: Vec<vk::DynamicState>,
}

impl PipelineDiagnostics {
    pub fn from_env() -> Self {
        Self {
            // Same presence-based switch as runtime CPU/batch profiling.
            enabled: super::super::environment::settings().profile_sync,
            ..Default::default()
        }
    }

    pub fn graphics(&mut self, key: &PipelineKey, measurement: &PipelineCompilation) {
        if !self.enabled {
            return;
        }
        let fields = key.field_values().unwrap_or_else(|| {
            key.0
                .iter()
                .enumerate()
                .map(|(i, &v)| (format!("word.{i}"), v))
                .collect()
        });
        let mut modules = Vec::new();
        let count = key.0.get(6).copied().unwrap_or(0) as usize;
        if let Some(stages) = count
            .checked_mul(3)
            .and_then(|n| n.checked_add(7))
            .and_then(|end| key.0.get(7..end))
        {
            modules.extend(stages.chunks_exact(3).map(|s| (s[1], s[2])));
        }
        modules.sort_unstable();
        let dynamic = fields
            .iter()
            .filter(|(name, _)| name.starts_with("dynamic.state."))
            .map(|(_, v)| vk::DynamicState::from_raw(*v as i32))
            .collect();
        self.record(
            KeyProfile {
                ordinal: measurement.ordinal,
                kind: "graphics",
                modules,
                fields: fields.into_iter().collect(),
                dynamic,
            },
            measurement.success,
        );
    }

    pub fn compute(
        &mut self,
        module: vk::ShaderModule,
        layout: vk::PipelineLayout,
        measurement: &PipelineCompilation,
    ) {
        if !self.enabled {
            return;
        }
        self.record(
            KeyProfile {
                ordinal: measurement.ordinal,
                kind: "vertex_prepass",
                modules: vec![(
                    vk::ShaderStageFlags::COMPUTE.as_raw() as u64,
                    module.as_raw(),
                )],
                fields: BTreeMap::from([("layout".into(), layout.as_raw())]),
                dynamic: Vec::new(),
            },
            measurement.success,
        );
    }

    fn record(&mut self, profile: KeyProfile, success: bool) {
        crate::profile_eprintln!("{} success={success}", self.describe(&profile));
        // Compare only with existing successful native pipelines. Publication
        // is in first-use order even when compilation ran on parallel workers.
        if success {
            self.previous.push(profile);
        }
    }

    fn describe(&self, profile: &KeyProfile) -> String {
        let nearest = self
            .previous
            .iter()
            .filter(|p| {
                p.kind == profile.kind && !p.modules.is_empty() && p.modules == profile.modules
            })
            .map(|p| (p, differing_fields(&p.fields, &profile.fields)))
            .min_by_key(|(p, diff)| (diff.len(), p.ordinal));
        let (nearest, diff) = nearest.map_or_else(
            || ("none".into(), "no_same_modules".into()),
            |(p, diff)| {
                let value = |v: Option<&u64>| v.map_or_else(|| "-".into(), |v| format!("{v:#x}"));
                let diff = diff
                    .iter()
                    .map(|name| {
                        format!(
                            "{name}:{}->{}",
                            value(p.fields.get(*name)),
                            value(profile.fields.get(*name))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                (p.ordinal.to_string(), diff)
            },
        );
        format!(
            "opgpu: phase=pipeline_key ordinal={} kind={} dynamic={:?} nearest={} diff=[{}]",
            profile.ordinal, profile.kind, profile.dynamic, nearest, diff
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(ordinal: u64, fields: &[(&str, u64)]) -> KeyProfile {
        KeyProfile {
            ordinal,
            kind: "graphics",
            modules: vec![(1, 2), (16, 3)],
            fields: fields.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            dynamic: Vec::new(),
        }
    }

    #[test]
    fn nearest_counts_added_and_removed_fields_and_breaks_ties_by_ordinal() {
        let diagnostics = PipelineDiagnostics {
            enabled: true,
            previous: vec![
                profile(2, &[("blend.attachment_count", 1), ("blend.0.enable", 1)]),
                profile(1, &[("blend.attachment_count", 1), ("blend.0.enable", 0)]),
            ],
        };
        let current = profile(3, &[("blend.attachment_count", 0), ("textures.ps", 2)]);
        let line = diagnostics.describe(&current);
        assert!(line.contains("nearest=1 diff=[blend.0.enable:0x0->-,blend.attachment_count:0x1->0x0,textures.ps:-->0x2]"), "{line}");
    }
}

fn differing_fields<'a>(
    old: &'a BTreeMap<String, u64>,
    new: &'a BTreeMap<String, u64>,
) -> Vec<&'a String> {
    old.keys()
        .chain(new.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|name| old.get(*name) != new.get(*name))
        .collect()
}
