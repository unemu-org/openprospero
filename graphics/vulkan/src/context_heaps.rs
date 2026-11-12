// SPDX-License-Identifier: BSD-2-Clause
//! Each lane's idle owners follow its runtime engine's two host-mirror slots.
//! Checked-out owners
//! carry a slot generation so revocation cannot resurrect an old context heap.
pub(super) struct ContextHeaps<T> {
    entries: Vec<(u32, u64, Option<T>)>,
    generation: u64,
}

impl<T> Default for ContextHeaps<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            generation: 0,
        }
    }
}

impl<T> ContextHeaps<T> {
    pub fn retain(&mut self, contexts: &[u32]) -> Vec<T> {
        assert!(contexts.len() <= 2);
        let mut removed = Vec::new();
        self.entries.retain_mut(|(ctx, _, owner)| {
            if contexts.contains(ctx) {
                true
            } else {
                removed.extend(owner.take());
                false
            }
        });
        for &ctx in contexts {
            if !self.entries.iter().any(|e| e.0 == ctx) {
                self.generation = self
                    .generation
                    .checked_add(1)
                    .expect("heap slot generation");
                self.entries.push((ctx, self.generation, None));
            }
        }
        removed
    }

    pub fn take(&mut self, ctx: u32) -> Option<(u64, Option<T>)> {
        let (_, generation, owner) = self.entries.iter_mut().find(|e| e.0 == ctx)?;
        Some((*generation, owner.take()))
    }

    /// Returns the displaced/revoked owner for ordinary batch retirement.
    pub fn put(&mut self, ctx: u32, generation: u64, owner: T) -> Option<T> {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.0 == ctx && e.1 == generation)
        {
            entry.2.replace(owner)
        } else {
            Some(owner)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_preserves_distinct_owners_and_host_lru_selects_eviction() {
        let mut heaps = ContextHeaps::default();
        heaps.retain(&[3, 2]);
        let (a, _) = heaps.take(3).unwrap();
        let (b, _) = heaps.take(2).unwrap();
        heaps.put(3, a, "title");
        heaps.put(2, b, "compositor");
        for _ in 0..4 {
            for (ctx, expected) in [(3, "title"), (2, "compositor")] {
                let (generation, owner) = heaps.take(ctx).unwrap();
                assert_eq!(owner, Some(expected));
                assert_eq!(heaps.put(ctx, generation, owner.unwrap()), None);
            }
        }
        assert_eq!(heaps.retain(&[3, 4]), ["compositor"]);
        assert!(heaps.take(2).is_none());
        assert_eq!(heaps.take(3).unwrap().1, Some("title"));
    }

    #[test]
    fn destroy_or_revoke_does_not_resurrect_a_checked_out_owner() {
        let mut heaps = ContextHeaps::default();
        heaps.retain(&[2, 3]);
        let (old, _) = heaps.take(2).unwrap();
        assert!(heaps.retain(&[3]).is_empty());
        heaps.retain(&[2, 3]);
        let (new, owner) = heaps.take(2).unwrap();
        assert_ne!(old, new);
        assert!(owner.is_none());
        assert_eq!(
            heaps.put(2, old, "still referenced"),
            Some("still referenced")
        );
        assert!(heaps.take(2).unwrap().1.is_none());
    }
}
