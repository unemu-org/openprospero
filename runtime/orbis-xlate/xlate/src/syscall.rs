// SPDX-License-Identifier: BSD-2-Clause
//! Raw FreeBSD boundary shared by XI forwarding and the native C1 proxy.
use core::arch::asm;

/// The FreeBSD return convention is (retval0, retval1, carry), including errno.
///
/// # Safety
/// The caller must satisfy the syscall's pointer, lifetime and ABI requirements.
#[cfg(target_arch = "x86_64")]
pub unsafe fn syscall6(number: u64, args: [u64; 6]) -> (u64, u64, bool) {
    let mut rax = number;
    let mut rdx = args[2];
    let carry: u8;
    asm!(
        "syscall",
        "setc {carry}",
        inlateout("rax") rax,
        in("rdi") args[0],
        in("rsi") args[1],
        inlateout("rdx") rdx,
        inlateout("r10") args[3] => _,
        inlateout("r8") args[4] => _,
        inlateout("r9") args[5] => _,
        lateout("rcx") _,
        lateout("r11") _,
        carry = lateout(reg_byte) carry,
        options(nostack),
    );
    (rax, rdx, carry != 0)
}

/// # Safety
/// The caller must satisfy the syscall's pointer, lifetime and ABI requirements.
#[cfg(target_arch = "aarch64")]
pub unsafe fn syscall6(number: u64, args: [u64; 6]) -> (u64, u64, bool) {
    // READ: FreeBSD sys/arm64/arm64/trap.c:147, lib/libsys/aarch64/SYS.h:34-48,
    // sys/arm64/arm64/vm_machdep.c:149-165: x8, svc #0, x0/x1, NZCV.C.
    // ASSUMED M7a gate: inspect the full 64-bit x8 before truncating sa->code;
    // XI tags stay in bits 63..32, exactly as in sce_xi.h (research note 3.1).
    let mut x0 = args[0];
    let mut x1 = args[1];
    let carry: u64;
    asm!(
        "svc #0",
        "cset {carry}, cs",
        inlateout("x8") number => _,
        inlateout("x0") x0,
        inlateout("x1") x1,
        inlateout("x2") args[2] => _,
        inlateout("x3") args[3] => _,
        inlateout("x4") args[4] => _,
        inlateout("x5") args[5] => _,
        carry = lateout(reg) carry,
        options(nostack),
    );
    (x0, x1, carry != 0)
}
