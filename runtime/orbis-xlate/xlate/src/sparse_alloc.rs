// SPDX-License-Identifier: BSD-2-Clause
//! Keep huge engine bitmaps demand-zero across disposal and reconstruction.
//! libc calloc may recycle a dirty extent by clearing its entire size. Four
//! 4-GiB tables per identity VM make that an OOM hazard even with no guest copy.
//! Fresh anonymous mappings avoid both allocator retention and eager clearing.
use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::{c_int, c_void};

const LARGE: usize = 64 << 20;
// The production embedding is FreeBSD amd64 (4-KiB pages). Host tests use the
// same alignment floor; mmap provides at least this much on their OS too.
fn mapped(layout: Layout) -> bool {
    layout.size() >= LARGE && layout.align() <= 4096
}

extern "C" {
    fn mmap(
        addr: *mut c_void,
        len: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        off: i64,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
}
#[cfg(any(target_os = "freebsd", target_os = "macos"))]
const ANON: c_int = 0x1000;
#[cfg(target_os = "linux")]
const ANON: c_int = 0x20;

struct Sparse;
// Also install in the runtime's host test binary so full-span engine tests
// exercise the same allocation/deallocation path as the translated entry.
#[global_allocator]
static ALLOCATOR: Sparse = Sparse;

unsafe impl GlobalAlloc for Sparse {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        #[cfg(test)]
        observe();
        if !mapped(layout) {
            return System.alloc(layout);
        }
        // Native XI policy places this mapping in the runtime band. No MAP_FIXED
        // or guest mapping mutation, lock, allocation, or inherited metadata.
        let p = mmap(std::ptr::null_mut(), layout.size(), 3, 2 | ANON, -1, 0);
        if p as usize == usize::MAX {
            std::ptr::null_mut()
        } else {
            p.cast()
        }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        #[cfg(test)]
        observe();
        if mapped(layout) {
            self.alloc(layout)
        } else {
            System.alloc_zeroed(layout)
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        #[cfg(test)]
        observe();
        if mapped(layout) {
            // Layout selects the same backend for alloc, alloc_zeroed, dealloc
            // and default realloc (including transitions across LARGE).
            munmap(p.cast(), layout.size());
        } else {
            System.dealloc(p, layout);
        }
    }
}

#[cfg(test)]
std::thread_local! { static EVENTS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
fn observe() {
    let _ = EVENTS.try_with(|n| {
        if let Some(v) = n.get() {
            n.set(Some(v + 1));
        }
    });
}
#[cfg(test)]
pub(crate) fn allocator_events<T>(f: impl FnOnce() -> T) -> (T, usize) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            EVENTS.with(|n| n.set(None));
        }
    }
    EVENTS.with(|n| {
        assert!(n.get().is_none());
        n.set(Some(0));
    });
    let reset = Reset;
    let result = f();
    let events = EVENTS.with(|n| n.get().unwrap());
    drop(reset);
    (result, events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use x86jit_core::{HostRam, InterpreterBackend, Prot, RegionKind, Vm, VmConfig};

    #[test]
    fn full_identity_generation_reconstructs_repeatedly() {
        // Actual production-sized metadata; no guest memory is dereferenced.
        // The old libc-recycled zeroing path could commit GiBs on iteration 2.
        for _ in 0..3 {
            let mut vm = Vm::with_backend_host_ram(
                VmConfig::reserved(1 << 47),
                Box::new(InterpreterBackend),
                HostRam {
                    ptr: 0x10000 as *mut u8,
                    len: (1usize << 47) - 0x10000,
                    guest_base: 0x10000,
                    dtor: Box::new(|_, _| {}),
                    protect: None,
                },
            )
            .unwrap();
            // ARM host mappings live above the identity view. Verify the
            // actual engine tags admit our fixed guest stack, signal page
            // and fallback mmap base without dereferencing sparse backing.
            for (lo, hi) in crate::view::guest_regions(
                0x10000,
                1 << 47,
                (0x800000000000, 0x800010000000),
                (0x810000000000, 0x820000000000),
            )
            .unwrap()
            {
                if lo != hi {
                    vm.map(lo, (hi - lo) as usize, Prot::RWX, RegionKind::Ram)
                        .unwrap();
                }
            }
            let stack_top = (1u64 << 47) - 16384;
            for addr in [
                stack_top - (2 << 20),
                stack_top - 264,
                stack_top,
                0x880000000,
            ] {
                assert!(vm.mem.probe_write(addr, 8).is_ok(), "guest tag {addr:#x}");
            }
            for addr in [1 << 47, 0x80000f7fff00, 0x810000000000] {
                assert!(vm.mem.probe_write(addr, 8).is_err(), "host tag {addr:#x}");
            }
            crate::fetch::FetchPages::install(&mut vm, |_| x86jit_core::FetchVerdict::Allow);
            // Make the retired table dirty, as actual execution does.
            vm.mem.watch_range(0x10000, 4096);
            vm.mem.note_write(0x10000, 8);
            vm.shutdown().unwrap();
        }
    }

    #[test]
    fn zeroed_recycling_and_realloc_across_backend_boundary() {
        extern "C" {
            fn getpagesize() -> c_int;
            fn mincore(addr: *mut c_void, len: usize, pages: *mut u8) -> c_int;
        }
        unsafe {
            let big = Layout::from_size_align(LARGE, 8).unwrap();
            for _ in 0..3 {
                let p = ALLOCATOR.alloc_zeroed(big);
                assert!(!p.is_null());
                let mut pages = vec![0; LARGE / getpagesize() as usize];
                assert_eq!(mincore(p.cast(), LARGE, pages.as_mut_ptr()), 0);
                assert!(
                    pages.iter().filter(|&&v| v & 1 != 0).count() <= 16,
                    "fresh or recycled bitmap was eagerly committed"
                );
                for at in [0, 4096, LARGE - 1] {
                    assert_eq!(*p.add(at), 0);
                    *p.add(at) = 0xa5;
                }
                ALLOCATOR.dealloc(p, big);
            }
            let small = Layout::from_size_align(16, 8).unwrap();
            let p = ALLOCATOR.alloc(small);
            p.write_bytes(0xa5, 16);
            let p = ALLOCATOR.realloc(p, small, LARGE);
            assert!(!p.is_null());
            assert_eq!(std::slice::from_raw_parts(p, 16), &[0xa5; 16]);
            let p = ALLOCATOR.realloc(p, big, 16);
            assert!(!p.is_null());
            assert_eq!(std::slice::from_raw_parts(p, 16), &[0xa5; 16]);
            ALLOCATOR.dealloc(p, small);
        }
    }
}
