// SPDX-License-Identifier: BSD-2-Clause
//! FreeBSD syscall boundary. Translated mode never writes diagnostics to fds.
use core::arch::asm;
use xi_abi::*;

#[path = "syscall.rs"]
mod native;
pub use native::syscall6;

fn control(op: u32, args: [u64; 6]) -> (u64, u64, bool) {
    // Control pointers, when present, are valid for this synchronous call.
    unsafe {
        syscall6(
            (u64::from(XI_TAG_CTL) << XI_TAG_SHIFT) | u64::from(op),
            args,
        )
    }
}

/// Called outside signal context and engine locks. Map permission and valid-PTE
/// presence are separate outputs; neither query faults in guest memory.
fn query_fetch(page: u64) -> (x86jit_core::FetchVerdict, bool) {
    let (value, present, error) = control(XI_CTL_QUERY_FETCH, [page, 0, 0, 0, 0, 0]);
    decode_fetch_query(value, present, error).unwrap_or_else(|| {
        // A query failure is a broken runtime/kernel contract, not a guest P=0.
        report(
            XI_REPORT_INIT,
            u64::from(XI_INIT_MAP),
            value,
            u64::from(error),
        );
        native_exit(70)
    })
}

fn decode_fetch_query(
    value: u64,
    present: u64,
    error: bool,
) -> Option<(x86jit_core::FetchVerdict, bool)> {
    if error || present > 1 || (value == u64::from(XI_FETCH_NOT_PRESENT) && present != 0) {
        return None;
    }
    match value {
        v if v == u64::from(XI_FETCH_ALLOW) => {
            Some((x86jit_core::FetchVerdict::Allow, present != 0))
        }
        v if v == u64::from(XI_FETCH_PROTECTION) => {
            Some((x86jit_core::FetchVerdict::DenyProtection, present != 0))
        }
        v if v == u64::from(XI_FETCH_NOT_PRESENT) => {
            Some((x86jit_core::FetchVerdict::DenyNotPresent, false))
        }
        _ => None,
    }
}

pub fn fetch_verdict(page: u64) -> x86jit_core::FetchVerdict {
    query_fetch(page).0
}

pub fn fetch_page_present(page: u64, expected: u32) -> Result<bool, crate::run::PageErrorFailure> {
    let (verdict, present) = query_fetch(page);
    qualify_fetch_presence(expected, verdict, present)
}

fn qualify_fetch_presence(
    expected: u32,
    verdict: x86jit_core::FetchVerdict,
    present: bool,
) -> Result<bool, crate::run::PageErrorFailure> {
    let matches = match verdict {
        x86jit_core::FetchVerdict::DenyProtection => expected == XI_FETCH_PROTECTION,
        x86jit_core::FetchVerdict::DenyNotPresent => expected == XI_FETCH_NOT_PRESENT,
        x86jit_core::FetchVerdict::Allow => false,
    };
    if matches {
        Ok(present)
    } else {
        // Mapping changed since refusal: do not project stale denial evidence.
        Err(crate::run::PageErrorFailure::InvalidGuestMap)
    }
}

pub fn register_process(start: &mut XiStart, registration: &XiRegistration) -> Result<(), u64> {
    let (value, _, error) = control(
        XI_CTL_REGISTER_PROCESS,
        [
            u64::from(XI_VERSION),
            start as *mut XiStart as u64,
            core::mem::size_of::<XiStart>() as u64,
            registration as *const XiRegistration as u64,
            0,
            0,
        ],
    );
    if error {
        Err(value)
    } else {
        Ok(())
    }
}

pub fn thr_prepare(start: &mut XiStart, registration: &XiRegistration) -> Result<(), u64> {
    let (value, _, error) = control(
        XI_CTL_THR_PREPARE,
        [
            registration as *const XiRegistration as u64,
            start as *mut XiStart as u64,
            core::mem::size_of::<XiStart>() as u64,
            0,
            0,
            0,
        ],
    );
    if error {
        Err(value)
    } else {
        Ok(())
    }
}

pub fn sig_deliver(expected: u64) -> Result<(), u64> {
    let (value, _, error) = control(XI_CTL_SIG_DELIVER, [expected, 0, 0, 0, 0, 0]);
    if error {
        Err(value)
    } else {
        Ok(())
    }
}

// No shared-block borrow survives this call. The registered owner publication
// is implicit; CHECKPOINT takes no arguments and returns no replacement image.
fn checkpoint_with(mut call: impl FnMut(u32, [u64; 6]) -> (u64, u64, bool)) -> Result<(), u64> {
    let (value, second, error) = call(XI_CTL_CHECKPOINT, [0; 6]);
    if error {
        Err(value)
    } else if value != 0 || second != 0 {
        Err(92) // EPROTO: CHECKPOINT success must be RAX0/RDX0/CF0.
    } else {
        Ok(())
    }
}

pub fn checkpoint() -> Result<(), u64> {
    checkpoint_with(control)
}

// RDX is the kernel's current image generation, checked independently of the
// copied record; CTL also matches it against the per-thread slot before consume.
fn dynlib_record_with(
    sequence: u64,
    mut call: impl FnMut(u32, [u64; 6]) -> (u64, u64, bool),
) -> Option<XiDynlibRecord> {
    if sequence == 0 {
        return None;
    }
    let mut record = XiDynlibRecord::default();
    let (value, generation, error) = call(
        XI_CTL_DYNLIB_RECORD,
        [
            XI_DYNLIB_VERSION as u64,
            &mut record as *mut XiDynlibRecord as u64,
            core::mem::size_of::<XiDynlibRecord>() as u64,
            sequence,
            0,
            0,
        ],
    );
    if error || value != 0 {
        return None;
    }
    if generation == 0 || record.generation != generation {
        // Preserve a rejected record for the mismatch diagnostic. A zero
        // generation can never pass coherence's complete-record validation.
        record.generation = 0;
    }
    Some(record)
}

pub fn dynlib_record(sequence: u64) -> Option<XiDynlibRecord> {
    dynlib_record_with(sequence, control)
}

pub fn report(kind: u32, a: u64, b: u64, c: u64) {
    control(XI_CTL_REPORT, [u64::from(kind), a, b, c, 0, 0]);
}

pub fn native_exit(status: u64) -> ! {
    unsafe {
        syscall6(1, [status, 0, 0, 0, 0, 0]);
        // SYS_exit cannot return; avoid a Rust panic if the kernel is broken.
        #[cfg(target_arch = "x86_64")]
        asm!("ud2", options(noreturn, nostack));
        #[cfg(target_arch = "aarch64")]
        asm!("brk #0", options(noreturn, nostack));
    }
}

pub fn raise_trap(form: u32, detail: u32, addr: u64) -> Result<(), u64> {
    let (value, _, error) = control(
        XI_CTL_RAISE_TRAP,
        [u64::from(form), u64::from(detail), addr, 0, 0, 0],
    );
    if error {
        Err(value)
    } else {
        Ok(())
    }
}

// READ: FreeBSD sys/sys/signal.h:354: handler, flags, four-word sigset, tail padding.
// The Orbis 416 entry uses the same native struct sigaction (syscalls.master:1081).
#[repr(C)]
#[derive(Default)]
struct Sigaction {
    handler: u64,
    flags: u32,
    mask: [u32; 4],
    pad: u32,
}

fn selftest(
    start: &XiStart,
    mut call: impl FnMut(u64, [u64; 6]) -> (u64, u64, bool),
) -> (u64, u64) {
    const RW: u64 = 3;
    const ANON_PRIVATE: u64 = 0x1002;
    const FIXED_EXCL: u64 = 0x4010;
    let mut bitmap = 0;
    for i in 0..8 {
        let passed = match i {
            0 => {
                let (value, _, error) = call(73, [0x1000_0000, 0x4000, 0, 0, 0, 0]);
                error && value == 12 // ENOMEM
            }
            1 => {
                let (value, _, error) = call(
                    477,
                    [
                        0x1000_0000,
                        0x4000,
                        RW,
                        ANON_PRIVATE | FIXED_EXCL,
                        u64::MAX,
                        0,
                    ],
                );
                if !error {
                    call(73, [value, 0x4000, 0, 0, 0, 0]);
                }
                error && value == 12
            }
            2 => {
                let (value, _, error) = call(74, [start.xs_rsp & !0xfff, 4096, RW, 0, 0, 0]);
                error && value == 12
            }
            3 => {
                let (value, _, error) =
                    call(499, [(-100i64) as u64, c"".as_ptr() as u64, 0, 0, 0, 0]);
                error && value == 1 // EPERM, rather than native ENOENT.
            }
            4 => {
                let mut word = 0u32;
                // READ: FreeBSD kern/kern_sig.c:3983-4070 has no FETCH command.
                // Invalid command 0 is read-only and returns EINVAL natively.
                let (value, _, error) =
                    call(573, [0, core::ptr::addr_of_mut!(word) as u64, 0, 0, 0, 0]);
                error && value == 78 // ENOSYS
            }
            5 => {
                let mut fd = -1i32;
                // READ: sys/sys/procdesc.h:167-168: PD_ALLOWED_AT_FORK = 0xf.
                // kern/kern_fork.c:978 rejects all other bits before copying.
                let (value, _, error) = call(
                    518,
                    [
                        core::ptr::addr_of_mut!(fd) as u64,
                        u64::from(!0xfu32),
                        0,
                        0,
                        0,
                        0,
                    ],
                );
                error && value == 78
            }
            6 => {
                let (value, _, error) = call(477, [0, 4096, RW, ANON_PRIVATE, u64::MAX, 0]);
                if !error {
                    let (unmap, _, failed) = call(73, [value, 4096, 0, 0, 0, 0]);
                    value >= start.xs_band_lo
                        && value
                            .checked_add(4096)
                            .is_some_and(|end| end <= start.xs_band_hi)
                        && !failed
                        && unmap == 0
                } else {
                    false
                }
            }
            7 => {
                let ignore = Sigaction {
                    handler: 1,
                    ..Sigaction::default()
                };
                let mut queried = Sigaction {
                    handler: u64::MAX,
                    ..Sigaction::default()
                };
                let (_, _, failed) =
                    call(416, [30, core::ptr::addr_of!(ignore) as u64, 0, 0, 0, 0]);
                if failed {
                    false
                } else {
                    let (_, _, failed) = call(
                        (u64::from(XI_TAG_GUEST) << XI_TAG_SHIFT) | 416,
                        [30, 0, core::ptr::addr_of_mut!(queried) as u64, 0, 0, 0],
                    );
                    !failed && queried.handler == 0
                }
            }
            _ => unreachable!(),
        };
        if !passed {
            return (i + 1, bitmap);
        }
        bitmap |= 1 << i;
    }
    (8, bitmap)
}

/// Run before the first guest instruction; the 416 query needs a published block.
///
/// # Safety
/// `ctx` must be this thread's registered context block, valid and exclusively
/// owned as required by run::dispatch. This function executes native syscalls.
pub unsafe fn run_selftest(start: &XiStart, vcpu: &mut x86jit_core::Vcpu, ctx: *mut XiCtx) {
    let (checks, bitmap) = selftest(start, |number, args| {
        if number >> XI_TAG_SHIFT == u64::from(XI_TAG_GUEST) {
            let saved = vcpu.cpu.clone();
            vcpu.set_reg(x86jit_core::Reg::Rax, number as u32 as u64);
            for (reg, arg) in [
                x86jit_core::Reg::Rdi,
                x86jit_core::Reg::Rsi,
                x86jit_core::Reg::Rdx,
                x86jit_core::Reg::R10,
                x86jit_core::Reg::R8,
                x86jit_core::Reg::R9,
            ]
            .into_iter()
            .zip(args)
            {
                vcpu.set_reg(reg, arg);
            }
            crate::run::publish(ctx, vcpu, start.xs_flags, start.xs_rip, true);
            vcpu.cpu = saved;
        }
        syscall6(number, args)
    });
    report(XI_REPORT_SELFTEST, checks, bitmap, 0);
    if bitmap != 0xff {
        native_exit(70);
    }
}

pub struct KernelForwarder;

impl crate::run::Forwarder for KernelForwarder {
    fn checkpoint(&mut self, _ctx: *mut XiCtx) -> Result<(), u64> {
        checkpoint()
    }
    fn sig_deliver(&mut self, expected: u64, _ctx: *mut XiCtx) -> Result<(), u64> {
        sig_deliver(expected)
    }
    fn native_exit(&mut self, status: u64) -> ! {
        native_exit(status)
    }

    fn forward(&mut self, number: u64, args: [u64; 6], _ctx: *mut XiCtx) -> (u64, u64, bool) {
        // Guest memory is identity-mapped by the kernel; it validates user pointers.
        unsafe { syscall6(number, args) }
    }

    fn raise_trap(
        &mut self,
        form: u32,
        detail: u32,
        addr: u64,
        _ctx: *mut XiCtx,
    ) -> Result<(), u64> {
        raise_trap(form, detail, addr)
    }

    fn report(&mut self, kind: u32, a: u64, b: u64, c: u64) {
        report(kind, a, b, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_uses_zero_argument_ctl8_and_preserves_control_errors() {
        for result in [
            (0, 0, false),
            (4, 0, true),
            (22, 0, true),
            (92, 0, true),
            (14, 0, true),
            (85, 0, true),
            (0, 1, false),
            (1, 0, false),
        ] {
            let observed = checkpoint_with(|op, args| {
                assert_eq!(op, XI_CTL_CHECKPOINT);
                assert_eq!(op, 8);
                assert_eq!(args, [0; 6]);
                result
            });
            assert_eq!(
                observed,
                if result.2 {
                    Err(result.0)
                } else if result.0 != 0 || result.1 != 0 {
                    Err(92)
                } else {
                    Ok(())
                }
            );
        }
    }

    #[test]
    fn fetch_query_keeps_permissions_separate_from_valid_ptes() {
        use x86jit_core::FetchVerdict::*;
        for (value, pte, verdict) in [
            (XI_FETCH_NOT_PRESENT, 0, DenyNotPresent), // unmapped
            (XI_FETCH_PROTECTION, 0, DenyProtection),  // PROT_NONE / untouched R
            (XI_FETCH_PROTECTION, 1, DenyProtection),  // R with valid PTE
            (XI_FETCH_ALLOW, 0, Allow),                // demand-paged X must be allowed
            (XI_FETCH_ALLOW, 1, Allow),
        ] {
            assert_eq!(
                decode_fetch_query(value.into(), pte, false),
                Some((verdict, pte != 0))
            );
        }
        for (value, pte, error) in [
            (XI_FETCH_NOT_PRESENT, 1, false),
            (XI_FETCH_PROTECTION, 2, false),
            (XI_FETCH_PROTECTION, 0, true),
            (99, 0, false),
        ] {
            assert_eq!(decode_fetch_query(value.into(), pte, error), None);
        }
        for present in [false, true] {
            assert_eq!(
                qualify_fetch_presence(XI_FETCH_PROTECTION, DenyProtection, present),
                Ok(present)
            );
            assert_eq!(
                qualify_fetch_presence(XI_FETCH_PROTECTION, Allow, present),
                Err(crate::run::PageErrorFailure::InvalidGuestMap)
            );
            assert_eq!(
                qualify_fetch_presence(XI_FETCH_PROTECTION, DenyNotPresent, present),
                Err(crate::run::PageErrorFailure::InvalidGuestMap)
            );
            assert_eq!(
                qualify_fetch_presence(XI_FETCH_NOT_PRESENT, DenyProtection, present),
                Err(crate::run::PageErrorFailure::InvalidGuestMap)
            );
        }
    }

    fn start() -> XiStart {
        XiStart {
            xs_rsp: 0x7fff_ffff_c000,
            xs_band_lo: XI_AMD64_BAND_LO,
            xs_band_hi: XI_AMD64_BAND_HI,
            ..XiStart::default()
        }
    }

    fn policy(number: u64, args: [u64; 6]) -> (u64, u64, bool) {
        match number {
            73 if args[0] == XI_AMD64_BAND_LO => (0, 0, false),
            73 | 74 => (12, 0, true),
            477 if args[0] == 0 => (XI_AMD64_BAND_LO, 0, false),
            477 => (12, 0, true),
            499 => (1, 0, true),
            573 | 518 => (78, 0, true),
            416 => {
                let act = unsafe { &*(args[1] as *const Sigaction) };
                assert_eq!(act.handler, 1);
                assert_eq!((act.flags, act.mask, act.pad), (0, [0; 4], 0));
                (0, 0, false)
            }
            0x5849_0001_0000_01a0 => {
                unsafe { core::ptr::write(args[2] as *mut Sigaction, Sigaction::default()) };
                (0, 0, false)
            }
            _ => panic!("unexpected selftest call: {number:x} {args:x?}"),
        }
    }

    #[test]
    fn selftest_uses_native_calls_except_the_guest_signal_query() {
        let mut calls = Vec::new();
        assert_eq!(
            selftest(&start(), |number, args| {
                calls.push((number, args));
                policy(number, args)
            }),
            (8, 0xff)
        );
        assert_eq!(
            calls.iter().map(|c| c.0).collect::<Vec<_>>(),
            [
                73,
                477,
                74,
                499,
                573,
                518,
                477,
                73,
                416,
                0x5849_0001_0000_01a0
            ]
        );
        assert_eq!(calls[0].1, [0x1000_0000, 0x4000, 0, 0, 0, 0]);
        assert_eq!(calls[1].1, [0x1000_0000, 0x4000, 3, 0x5012, u64::MAX, 0]);
        assert_eq!(calls[2].1, [start().xs_rsp & !0xfff, 4096, 3, 0, 0, 0]);
        assert_eq!(calls[3].1[0], (-100i64) as u64);
        assert_eq!(calls[4].1[0], 0); // Invalid command, no sigfastblock state change.
        assert_eq!(calls[5].1[1], u64::from(!0xfu32));
        assert_eq!(calls[6].1, [0, 4096, 3, 0x1002, u64::MAX, 0]);
        assert_eq!(calls[7].1, [XI_AMD64_BAND_LO, 4096, 0, 0, 0, 0]);
        assert_eq!(calls[8].1[0], 30);
        assert_eq!(calls[9].1[..2], [30, 0]);
        assert_eq!(core::mem::size_of::<Sigaction>(), 32);
    }

    #[test]
    fn selftest_stops_at_each_first_failure() {
        // Each row introduces the corresponding native result, never a destructive
        // fork. Extra calls are only cleanup of mappings the mock just allocated.
        for bit in 0..8 {
            let mut current = 0;
            let mut failed = false;
            let mut cleanup = false;
            let (checks, bitmap) = selftest(&start(), |number, args| {
                if cleanup {
                    assert_eq!(
                        (number, args[1]),
                        (73, if bit == 1 { 0x4000 } else { 4096 })
                    );
                    cleanup = false;
                    return (0, 0, false);
                }
                assert!(!failed, "selftest continued after bit {bit}");
                if current == bit {
                    failed = true;
                    return match bit {
                        0 | 2 => (0, 0, false),
                        1 => {
                            cleanup = true;
                            (0x1000_0000, 0, false)
                        }
                        3 => (2, 0, true),      // ENOENT
                        4 | 5 => (22, 0, true), // EINVAL
                        6 => {
                            cleanup = true;
                            (0x1000_0000, 0, false)
                        }
                        7 => (22, 0, true),
                        _ => unreachable!(),
                    };
                }
                let result = policy(number, args);
                if current == 6 && number == 477 {
                    cleanup = true;
                }
                current += 1;
                result
            });
            assert_eq!((checks, bitmap), (bit + 1, (1 << bit) - 1));
        }
    }

    #[test]
    fn selftest_detects_a_native_sigaction_escape() {
        assert_eq!(
            selftest(&start(), |number, args| {
                if number == 0x5849_0001_0000_01a0 {
                    unsafe { (*(args[2] as *mut Sigaction)).handler = 1 };
                    (0, 0, false)
                } else {
                    policy(number, args)
                }
            }),
            (8, 0x7f)
        );
    }

    #[test]
    fn selftest_rejects_wrong_errno_or_missing_carry() {
        for wrong in [(12, 0, false), (1, 0, true), (0, 0, false)] {
            assert_eq!(selftest(&start(), |_, _| wrong), (1, 0));
        }
    }
}

/// Exactly the v5 narg3 lifecycle control. Never import host RAX/RDX as guest CPU.
pub fn lifecycle_control(op: u32, descriptor: &mut XiLifecycle) -> Result<(), u64> {
    if !matches!(op, XI_CTL_LIFECYCLE_BEGIN..=XI_CTL_LIFECYCLE_ABORT) {
        return Err(22);
    }
    let input = *descriptor;
    lifecycle_retry(op, &input, || {
        *descriptor = input;
        let (value, second, failed) = control(
            op,
            [
                u64::from(XI_VERSION),
                descriptor as *mut XiLifecycle as u64,
                u64::from(XI_LIFECYCLE_SIZE),
                0,
                0,
                0,
            ],
        );
        if failed {
            Err(value)
        } else if value != 0 || second != 0 {
            Err(92)
        } else {
            Ok(())
        }
    })
}

// These operations can collide with another member's staged REBOUND copyout.
// EBUSY commits nothing. ACK/ARM and BEGIN have separate drain/retry policies.
fn lifecycle_retry(
    op: u32,
    input: &XiLifecycle,
    mut call: impl FnMut() -> Result<(), u64>,
) -> Result<(), u64> {
    loop {
        let result = call();
        if result == Err(16)
            && (op == XI_CTL_LIFECYCLE_FINISH
                || (op == XI_CTL_LIFECYCLE_QUIESCE
                    && matches!(
                        input.xl_command,
                        XI_LIFECYCLE_QUIESCE_REBOUND | XI_LIFECYCLE_QUIESCE_WAIT
                    )))
        {
            std::thread::yield_now();
            continue;
        }
        if let Err(error) = result {
            crate::lifecycle::witness::record(
                crate::lifecycle::witness::CONTROL_ERROR,
                u64::from(op),
                u64::from(input.xl_command),
                error,
            );
        }
        return result;
    }
}

#[cfg(test)]
#[test]
fn member_copyout_contention_retries_without_hiding_stale_or_protocol_errors() {
    for op in [XI_CTL_LIFECYCLE_FINISH, XI_CTL_LIFECYCLE_QUIESCE] {
        for command in [XI_LIFECYCLE_QUIESCE_REBOUND, XI_LIFECYCLE_QUIESCE_WAIT] {
            let input = XiLifecycle {
                xl_command: command,
                ..Default::default()
            };
            let mut replies = [Err(16), Err(16), Ok(())].into_iter();
            assert_eq!(
                lifecycle_retry(op, &input, || replies.next().unwrap()),
                Ok(())
            );
            for errno in [37, 92, 14] {
                assert_eq!(lifecycle_retry(op, &input, || Err(errno)), Err(errno));
            }
        }
    }
    let input = XiLifecycle::default();
    for op in [
        XI_CTL_LIFECYCLE_BEGIN,
        XI_CTL_LIFECYCLE_ARM,
        XI_CTL_LIFECYCLE_QUIESCE,
    ] {
        assert_eq!(lifecycle_retry(op, &input, || Err(16)), Err(16));
    }
}

#[cfg(any(test, target_os = "freebsd"))]
pub mod libthr_lifecycle {
    use core::ffi::c_int;
    extern "C" {
        fn fork() -> c_int;
        fn pthread_setcancelstate(state: c_int, old: *mut c_int) -> c_int;
    }
    use std::sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        OnceLock,
    };
    static OBSERVE: AtomicBool = AtomicBool::new(false);
    static PREPARE: AtomicU64 = AtomicU64::new(0);
    static PARENT: AtomicU64 = AtomicU64::new(0);
    static CHILD: AtomicU64 = AtomicU64::new(0);
    static HOOKS: OnceLock<Result<(), u64>> = OnceLock::new();
    extern "C" {
        fn pthread_atfork(
            prepare: extern "C" fn(),
            parent: extern "C" fn(),
            child: extern "C" fn(),
        ) -> c_int;
        fn malloc(size: usize) -> *mut u8;
        fn free(ptr: *mut u8);
    }
    fn allocator_roundtrip() -> bool {
        unsafe {
            let p = malloc(65536);
            if p.is_null() {
                return false;
            }
            p.write_volatile(0x32);
            p.add(65535).write_volatile(0x63);
            let ok = p.read_volatile() == 0x32 && p.add(65535).read_volatile() == 0x63;
            free(p);
            ok
        }
    }
    // User hooks execute inside the actual linked fork wrapper, after native
    // libthr initialization. They do not replace its internal allocator hooks.
    extern "C" fn prepare() {
        PREPARE.fetch_add(u64::from(allocator_roundtrip()), Ordering::Relaxed);
    }
    extern "C" fn parent() {
        PARENT.fetch_add(u64::from(allocator_roundtrip()), Ordering::Relaxed);
    }
    extern "C" fn child() {
        CHILD.fetch_add(u64::from(allocator_roundtrip()), Ordering::Relaxed);
    }
    pub fn observe(flags: u32) -> Result<(), u64> {
        let enabled = flags & (xi_abi::XI_START_M3_WITNESS | xi_abi::XI_START_M3_COMPILE_HOLD)
            == xi_abi::XI_START_M3_WITNESS | xi_abi::XI_START_M3_COMPILE_HOLD;
        if enabled {
            (*HOOKS.get_or_init(|| {
                let error = unsafe { pthread_atfork(prepare, parent, child) };
                if error == 0 {
                    Ok(())
                } else {
                    Err(error as u64)
                }
            }))?;
        }
        OBSERVE.store(enabled, Ordering::Relaxed);
        Ok(())
    }
    pub fn renewed_activity(side: crate::lifecycle::transaction::Side) -> Result<(), u64> {
        if !OBSERVE.load(Ordering::Relaxed) {
            return Ok(());
        }
        // FINISH has reopened native creation admission. This is a real new
        // masked host pthread with native malloc/free on both sides of fork.
        let thread =
            crate::worker::spawn(Box::new(|| assert!(allocator_roundtrip()))).map_err(|_| 12u64)?;
        thread.join().map_err(|_| 12u64)?;
        if !allocator_roundtrip() {
            return Err(12);
        }
        crate::lifecycle::witness::record(
            crate::lifecycle::witness::HOST_ACTIVITY,
            u64::from(side == crate::lifecycle::transaction::Side::Child) + 1,
            0,
            1,
        );
        Ok(())
    }
    /// Hold over BEGIN through FINISH/ROLLBACK, including all libthr callbacks.
    pub struct CancellationDisabled(c_int);
    impl CancellationDisabled {
        pub fn new() -> Result<Self, u64> {
            let mut previous = 0;
            // FreeBSD pthread.h: PTHREAD_CANCEL_DISABLE=1.
            let error = unsafe { pthread_setcancelstate(1, &mut previous) };
            if error == 0 {
                Ok(Self(previous))
            } else {
                Err(error as u64)
            }
        }
    }
    impl Drop for CancellationDisabled {
        fn drop(&mut self) {
            unsafe {
                pthread_setcancelstate(self.0, core::ptr::null_mut());
            }
        }
    }
    /// No raw syscall substitute: linked libthr owns malloc/rtld/atfork repair.
    /// Negative return is a consumed parent's native failure, NEVER a retry.
    pub fn fork_once() -> crate::lifecycle::transaction::Side {
        let observe = OBSERVE.load(Ordering::Relaxed);
        if observe {
            for counter in [&PREPARE, &PARENT, &CHILD] {
                counter.store(0, Ordering::Relaxed);
            }
        }
        let side = if unsafe { fork() } == 0 {
            crate::lifecycle::transaction::Side::Child
        } else {
            crate::lifecycle::transaction::Side::Parent
        };
        if observe {
            let post = if side == crate::lifecycle::transaction::Side::Child {
                &CHILD
            } else {
                &PARENT
            };
            crate::lifecycle::witness::record(
                crate::lifecycle::witness::HOST_ATFORK,
                u64::from(side == crate::lifecycle::transaction::Side::Child) + 1,
                PREPARE.load(Ordering::Relaxed),
                post.load(Ordering::Relaxed),
            );
        }
        side
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn native_hooks_allocator_and_fresh_thread_on_both_sides() {
            const ENV: &str = "OP_M3_HOST_FORK_TEST";
            // Isolate real fork from the parallel Cargo test process. This
            // validates our hook plumbing, not FreeBSD libthr/jemalloc proof.
            if std::env::var_os(ENV).is_none() {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "sys::libthr_lifecycle::tests::native_hooks_allocator_and_fresh_thread_on_both_sides", "--nocapture"])
                    .env(ENV, "1").output().unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                return;
            }
            extern "C" {
                fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
                fn _exit(status: c_int) -> !;
            }
            observe(xi_abi::XI_START_M3_WITNESS | xi_abi::XI_START_M3_COMPILE_HOLD).unwrap();
            let (side, rows) = crate::lifecycle::witness::capture(|| {
                let side = fork_once();
                renewed_activity(side).unwrap();
                side
            });
            let role = u64::from(side == crate::lifecycle::transaction::Side::Child) + 1;
            let ok = rows
                == vec![
                    (crate::lifecycle::witness::HOST_ATFORK, role, 1, 1),
                    (crate::lifecycle::witness::HOST_ACTIVITY, role, 0, 1),
                ];
            if side == crate::lifecycle::transaction::Side::Child {
                unsafe { _exit(if ok { 0 } else { 101 }) }
            }
            let mut status = -1;
            assert!(unsafe { waitpid(-1, &mut status, 0) } > 0);
            assert_eq!(status, 0);
            assert!(ok);
        }
    }
}

#[test]
fn loader_record_transport_checks_current_generation_sequence_and_errors() {
    for case in 0..6 {
        let r = dynlib_record_with(8, |op, args| {
            assert_eq!(op, XI_CTL_DYNLIB_RECORD);
            assert_eq!(args[0], XI_DYNLIB_VERSION as u64);
            assert_eq!(args[2], core::mem::size_of::<XiDynlibRecord>() as u64);
            assert_eq!(args[3], 8);
            unsafe {
                *(args[1] as *mut XiDynlibRecord) = XiDynlibRecord {
                    generation: if case == 1 { 6 } else { 7 },
                    sequence: if case == 2 { 9 } else { 8 },
                    ..Default::default()
                };
            }
            (
                if case == 3 { 22 } else { 0 },
                if case == 4 { 0 } else { 7 },
                case == 5,
            )
        });
        assert_eq!(r.is_some(), !matches!(case, 3 | 5));
        if matches!(case, 1 | 4) {
            assert_eq!(r.unwrap().generation, 0);
        } else if case == 2 {
            assert_eq!(r.unwrap().sequence, 9);
        }
    }
    assert!(dynlib_record_with(0, |_, _| panic!(
        "old ABI requires full fallback without CTL"
    ))
    .is_none());
}
