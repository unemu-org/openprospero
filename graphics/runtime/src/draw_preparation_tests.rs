// SPDX-License-Identifier: BSD-2-Clause
use super::*;
#[path = "../tests/support/shared_ram.rs"]
mod shared_ram;

// Directly exercises the production MAP/capability/view path. Pixel, label and
// fault-prefix equivalence is additionally covered by the interval goldens and
// public host-import differentials, which run through the complete executor.
#[test]
#[ignore = "requires MoltenVK host import; production read/write view reuse and authority changes"]
fn writable_import_cache_revalidates_capabilities_aliases_and_replaced_files() {
    use crate::{Map, GPU_READ, GPU_WRITE};
    let gpu = opgpu_vulkan::Vk::new().unwrap();
    assert!(gpu.host_import_probe().unwrap().contains("supported=true"));
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.create(2).unwrap();
    let data = vec![(0, 0, vec![17; 32768])];
    let mut backing = shared_ram::SharedRam::new(&data, 65536).unwrap();
    for ctx in [1, 2] {
        for (n, off) in [0, 8192, 16384].into_iter().enumerate() {
            maps.map(
                ctx,
                Map {
                    va: 0x1000 + n as u64 * 4096,
                    size: 4096,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 0,
                    backing_offset: off,
                },
            )
            .unwrap();
        }
    }
    let get = |b: &_, write| {
        import_range(&maps, b, &gpu, 1, 0x1000, 12288, write)
            .unwrap()
            .unwrap()
    };
    let first = get(&backing, false);
    let before = gpu.host_import_stats();
    assert_eq!(get(&backing, true), first);
    assert_eq!(
        gpu.host_import_stats().read_view_hits,
        before.read_view_hits + 1
    );
    gpu.begin_submit();
    gpu.end_submit();
    backing.write(0, 0, &[91; 4]).unwrap();
    assert_eq!(
        get(&backing, true),
        first,
        "bytes do not change address identity"
    );
    assert_eq!(gpu.host_import_stats().active_views, before.active_views);
    // The same physical assembly in another context can share address metadata
    // only after that context's complete MAP permission checks have succeeded.
    assert_eq!(
        import_range(&maps, &backing, &gpu, 2, 0x1000, 12288, true).unwrap(),
        Some(first)
    );

    struct ReadOnly<'a>(&'a shared_ram::SharedRam);
    impl Backing for ReadOnly<'_> {
        fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
            self.0.shared_regions()
        }
        fn shared_region(&self, id: u32, off: u64, n: usize) -> Option<opgpu_vulkan::SharedRegion> {
            self.0.shared_region(id, off, n)
        }
        fn shared_write_region(
            &self,
            _: u32,
            _: u64,
            _: usize,
        ) -> Result<opgpu_vulkan::SharedRegion, &'static str> {
            Err("test_root_overlap")
        }
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.0.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, out)
        }
        fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
            unreachable!()
        }
    }
    assert!(
        import_range(&maps, &ReadOnly(&backing), &gpu, 1, 0x1000, 12288, true)
            .unwrap()
            .is_none(),
        "a cached read capability cannot bypass root-IB write bookkeeping"
    );
    let replaced = shared_ram::SharedRam::new(&data, 65536).unwrap();
    assert_ne!(get(&replaced, false), first);
    maps.attr(1, 0x1000, 4096, GPU_READ).unwrap();
    assert!(import_range(&maps, &backing, &gpu, 1, 0x1000, 12288, true).is_err());
    maps.unmap(1, 0x2000, 4096).unwrap();
    maps.map(
        1,
        Map {
            va: 0x2000,
            size: 4096,
            attr: GPU_READ | GPU_WRITE,
            backing: 0,
            backing_offset: 0,
        },
    )
    .unwrap();
    assert!(import_range(&maps, &backing, &gpu, 1, 0x1000, 12288, false).unwrap() != Some(first));
    // Even if a read view exists, self-aliasing stores must take ordered CPU
    // publication rather than parallel scatter stores to overlapping words.
    maps.attr(1, 0x1000, 4096, GPU_READ | GPU_WRITE).unwrap();
    assert!(import_range(&maps, &backing, &gpu, 1, 0x1000, 12288, true)
        .unwrap()
        .is_none());
    gpu.retire_import_views();
    assert!(import_range(&maps, &backing, &gpu, 2, 0x1000, 12288, true)
        .unwrap()
        .is_some());
    maps.destroy(2).unwrap();
    assert!(import_range(&maps, &backing, &gpu, 2, 0x1000, 12288, true).is_err());
}
