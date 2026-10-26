// SPDX-License-Identifier: BSD-2-Clause
//! Read-only shader VA mirror. The 8d word walk is followed by exact MAP-byte
//! coverage, so fragmented permissions never become full-page permissions.
use crate::{
    draw::{skip, DrawError},
    Backing, Mappings, GPU_READ,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PAGE: usize = 16384;
pub(crate) const ROOT_BYTES: usize = 131072;
// The first half is the ordinary 8d L2 table. The second half holds pointers
// to 2048-byte read-coverage bitmaps; zero means a fully readable page.
pub(crate) const COVERAGE_OFFSET: usize = 32768;
const L2_BYTES: usize = 65536;
pub(crate) const MIRROR_BUDGET: usize = 256 * 1024 * 1024;
const MASK_BYTES: usize = PAGE / 8;

pub(crate) struct Mirror {
    pub bytes: Vec<u8>,
    pub addresses: Vec<(usize, usize)>,
}
impl Mirror {
    pub fn build(maps: &Mappings, backing: &impl Backing, ctx: u32) -> Result<Self, DrawError> {
        // Mirror all readable MAP bytes, including dynamic shader reads. Stores
        // are refused by the graphics ABI, so read-only aliases stay coherent.
        // Keep segments at their actual offsets; do not round a MAP's permission.
        let mut pages: BTreeMap<u64, Vec<(usize, usize)>> = BTreeMap::new();
        for m in maps.entries(ctx)?.iter().filter(|m| m.attr & GPU_READ != 0) {
            let end = m.va + m.size;
            let mut page = m.va & !(PAGE as u64 - 1);
            while page < end {
                pages.entry(page).or_default().push((
                    (m.va.max(page) - page) as usize,
                    (end.min(page + PAGE as u64) - page) as usize,
                ));
                if pages.len() > MIRROR_BUDGET / PAGE {
                    return skip("skipped_shader_mirror_budget");
                }
                page += PAGE as u64;
            }
        }
        let roots: BTreeSet<_> = pages.keys().map(|va| va >> 26).collect();
        let full = |spans: &[(usize, usize)]| {
            let mut end = 0;
            for &(lo, hi) in spans {
                if lo != end {
                    return false;
                }
                end = hi;
            }
            end == PAGE
        };
        let partial = pages.values().filter(|spans| !full(spans)).count();
        let data_start = ROOT_BYTES + roots.len() * L2_BYTES;
        let mask_start = data_start + pages.len() * PAGE;
        let size = mirror_size(pages.len(), roots.len(), partial);
        if size > MIRROR_BUDGET {
            return skip("skipped_shader_mirror_budget");
        }
        let mut bytes = vec![0; size];
        let mut addresses = Vec::new();
        let mut tables = BTreeMap::new();
        for (i, root) in roots.into_iter().enumerate() {
            let offset = ROOT_BYTES + i * L2_BYTES;
            tables.insert(root, offset);
            addresses.push((root as usize * 8, offset));
        }
        let mut mask_at = mask_start;
        for (i, (va, spans)) in pages.into_iter().enumerate() {
            let offset = data_start + i * PAGE;
            let entry = tables[&(va >> 26)] + ((va >> 14) & 4095) as usize * 8;
            // READ only, even if a guest MAP is also writable. The additional
            // coverage check in GraphicsAbi::mem_word is mandatory on this table.
            addresses.push((entry, offset + 1));
            let partial = !full(&spans);
            if partial {
                addresses.push((entry + COVERAGE_OFFSET, mask_at));
            }
            for (lo, hi) in spans {
                maps.read(
                    backing,
                    ctx,
                    va + lo as u64,
                    &mut bytes[offset + lo..offset + hi],
                )?;
                if partial {
                    set_coverage(&mut bytes[mask_at..mask_at + MASK_BYTES], lo, hi);
                }
            }
            if partial {
                mask_at += MASK_BYTES;
            }
        }
        Ok(Self { bytes, addresses })
    }
}

/// Count all metadata, byte-coverage masks and the fault/launch tail before
/// allocation. The caller also accounts for its bounded expanded index stream.
fn mirror_size(pages: usize, roots: usize, partial: usize) -> usize {
    (ROOT_BYTES + roots * L2_BYTES + pages * PAGE + partial * MASK_BYTES).next_multiple_of(PAGE)
        + PAGE
}

fn set_coverage(mask: &mut [u8], mut lo: usize, hi: usize) {
    while lo < hi && !lo.is_multiple_of(8) {
        mask[lo / 8] |= 1 << (lo % 8);
        lo += 1;
    }
    let end = hi / 8 * 8;
    if lo < end {
        mask[lo / 8..end / 8].fill(255);
        lo = end;
    }
    while lo < hi {
        mask[lo / 8] |= 1 << (lo % 8);
        lo += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_WRITE};
    fn mapping(va: u64, size: u64, attr: u32, backing: u32) -> Map {
        Map {
            va,
            size,
            attr,
            backing,
            backing_offset: 0,
        }
    }
    // CPU oracle for the graphics ABI's exact word lookup, after address fixups.
    fn word(m: &Mirror, va: u64, write: bool) -> Option<[u8; 4]> {
        if va >= 1 << 40 || !va.is_multiple_of(4) || write {
            return None;
        }
        let fixup = |at| m.addresses.iter().find(|(a, _)| *a == at).map(|(_, v)| *v);
        let l2 = fixup((va >> 26) as usize * 8)?;
        let at = l2 + ((va >> 14) & 4095) as usize * 8;
        let frame = fixup(at)? & !(PAGE - 1);
        let off = (va & (PAGE as u64 - 1)) as usize;
        if let Some(mask) = fixup(at + COVERAGE_OFFSET) {
            for i in off..off + 4 {
                if m.bytes[mask + i / 8] & (1 << (i % 8)) == 0 {
                    return None;
                }
            }
        }
        Some(m.bytes[frame + off..frame + off + 4].try_into().unwrap())
    }
    #[test]
    fn context_permissions_aliases_partial_bytes_and_top_page_are_exact() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.create(2).unwrap();
        let top = (1u64 << 40) - PAGE as u64;
        maps.map(1, mapping(top, PAGE as u64, GPU_READ, 1)).unwrap();
        maps.map(2, mapping(top, PAGE as u64, GPU_READ, 2)).unwrap();
        maps.map(1, mapping(0x4003, 9, GPU_READ, 3)).unwrap();
        maps.map(1, mapping(0x400c, 4, GPU_WRITE, 4)).unwrap();
        maps.map(1, mapping(0x4010, 8, GPU_READ | GPU_WRITE, 3))
            .unwrap();
        // Adjacent readable fragments, backed by different byte ranges, share a
        // word only when *every* byte has read permission. Include a backing offset.
        maps.map(1, mapping(0x5000, 2, GPU_READ, 3)).unwrap();
        let mut adjacent = mapping(0x5002, 2, GPU_READ, 3);
        adjacent.backing_offset = 6;
        maps.map(1, adjacent).unwrap();
        let mut backing = PageImages::default();
        backing.insert(1, 0, vec![0xa5; PAGE]).unwrap();
        backing.insert(2, 0, vec![0x5a; PAGE]).unwrap();
        backing.insert(3, 0, (1..=9).collect()).unwrap();
        // No backing for GPU_WRITE-only mapping: the mirror must never read it.
        let a = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        let b = Mirror::build(&maps, &backing, 2).unwrap_or_else(|_| panic!("mirror"));
        assert_eq!(word(&a, top, false), Some([0xa5; 4]));
        assert_eq!(word(&b, top, false), Some([0x5a; 4]));
        assert_eq!(word(&a, (1 << 40) - 4, false), Some([0xa5; 4]));
        assert_eq!(word(&a, 1 << 40, false), None);
        assert_eq!(word(&a, 0x4000, false), None);
        assert_eq!(word(&a, 0x4004, false), Some([2, 3, 4, 5]));
        assert_eq!(word(&a, 0x4008, false), Some([6, 7, 8, 9]));
        assert_eq!(word(&a, 0x400c, false), None);
        assert_eq!(word(&a, 0x4010, false), Some([1, 2, 3, 4]));
        assert_eq!(word(&a, 0x4014, false), Some([5, 6, 7, 8]));
        assert_eq!(word(&a, 0x4018, false), None);
        assert_eq!(word(&a, 0x5000, false), Some([1, 2, 7, 8]));
        assert_eq!(word(&a, 0x5004, false), None);
        assert_eq!(word(&a, 0x4004, true), None);
        assert_eq!(word(&b, 0x4004, false), None);
        // ATTR revocation and UNMAP are reflected by a new mirror, never cached.
        maps.attr(1, 0x4007, 1, GPU_WRITE).unwrap();
        maps.unmap(1, 0x4017, 1).unwrap();
        let c = Mirror::build(&maps, &backing, 1).unwrap_or_else(|_| panic!("mirror"));
        assert_eq!(word(&c, 0x4004, false), None);
        assert_eq!(word(&c, 0x4014, false), None);
    }
    #[test]
    fn measured_s24_layouts_fit_the_new_bound_including_all_partial_masks() {
        for (pages, roots) in [(11906, 8), (11650, 8), (11394, 8), (11266, 7)] {
            assert!(mirror_size(pages, roots, 0) > 128 * 1024 * 1024);
            // Even one mask on every page, plus maximum admitted index data,
            // fits. The measured maps coalesce to mostly full pages.
            assert!(mirror_size(pages, roots, pages) + 65536 * 3 * 4 < MIRROR_BUDGET);
        }
        assert_eq!(mirror_size(11906, 8, 0), 195739648);
        assert!(mirror_size(16384, 1, 0) > MIRROR_BUDGET);
    }
    #[test]
    #[ignore = "requires OPGPU_RECT_FRAME; CPU MAP/mirror timing, no GPU"]
    fn private_rectangle_mirror_profile() {
        struct Clock;
        impl crate::clock::Clock for Clock {
            fn elapsed_ns(&mut self) -> u128 {
                1000000
            }
        }
        struct Sink;
        impl crate::Sink for Sink {
            fn event(&mut self, _: crate::Event) {}
            fn log(&mut self, _: crate::Log) {}
        }
        let file = std::env::var_os("OPGPU_RECT_FRAME").expect("OPGPU_RECT_FRAME");
        let dump = crate::dump::Dump::decode(&std::fs::read(file).unwrap()).unwrap();
        let mut runtime = crate::Runtime::default();
        let mut backing = crate::PageImages::default();
        let begin = std::time::Instant::now();
        dump.replay(&mut runtime, &mut backing, &mut Clock, &mut Sink)
            .unwrap();
        let setup = begin.elapsed();
        let start = std::time::Instant::now();
        let mirror =
            Mirror::build(&runtime.mappings, &backing, 2).unwrap_or_else(|_| panic!("mirror"));
        let elapsed = start.elapsed();
        let readable: Vec<_> = runtime
            .mappings
            .entries(2)
            .unwrap()
            .iter()
            .filter(|m| m.attr & GPU_READ != 0)
            .collect();
        let page_set: BTreeSet<_> = readable
            .iter()
            .flat_map(|m| (m.va / PAGE as u64)..((m.va + m.size - 1) / PAGE as u64 + 1))
            .collect();
        eprintln!(
            "private capture: setup_us={} mirror_us={} bytes={} readable_maps={} readable_bytes={} mirrored_pages={} roots={}",
            setup.as_micros(),
            elapsed.as_micros(),
            mirror.bytes.len(),
            readable.len(),
            readable.iter().map(|m| m.size).sum::<u64>(),
            page_set.len(),
            page_set.iter().map(|page| page >> 12).collect::<BTreeSet<_>>().len()
        );
    }
    #[test]
    fn mirror_checks_budget_before_reading_backing() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(1, mapping(0, 32769 * PAGE as u64, GPU_READ, 0))
            .unwrap();
        assert!(matches!(
            Mirror::build(&maps, &PageImages::default(), 1),
            Err(DrawError::Skip("skipped_shader_mirror_budget"))
        ));
    }
}
