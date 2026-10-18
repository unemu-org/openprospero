/* Freestanding helpers for Sony-typed test executables (tests/orbis).
 * No libc: raw syscalls with FreeBSD's convention (number in rax, arguments
 * in rdi rsi rdx r10 r8 r9, carry = error). r8-r10 are clobbered as on the
 * console (ps4-abi-console-run docs/console-experiments.md).
 */
#ifndef SCE_TEST_H
#define SCE_TEST_H

typedef unsigned long u64;
typedef long i64;

#define NR_EXIT 1
#define NR_WRITE 4
#define NR_MUNMAP 73
#define NR_MPROTECT 74
#define NR_MMAP 477
#define NR_MDBG 601
#define MDBG_OUT_TEXT 7

#define PROT_READ 1
#define PROT_WRITE 2
#define PROT_EXEC 4
#define MAP_PRIVATE 0x0002
#define MAP_ANON 0x1000

#define ENOMEM 12
#define EINVAL 22
#define ENOSYS 78

static inline i64 sc6(i64 nr, i64 a, i64 b, i64 c, i64 d, i64 e, i64 f, int *failed)
{
    register i64 r10 __asm__("r10") = d;
    register i64 r8 __asm__("r8") = e;
    register i64 r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static inline __attribute__((noreturn)) void sys_exit(int code)
{
    int f;
    sc6(NR_EXIT, code, 0, 0, 0, 0, 0, &f);
    __builtin_unreachable();
}

static inline u64 slen(const char *s)
{
    u64 n = 0;
    while (s[n])
        n++;
    return n;
}

static inline void out(const char *s)
{
    int f;
    sc6(NR_WRITE, 1, (i64)s, (i64)slen(s), 0, 0, 0, &f);
}

/* One klog line through mdbg_service op 7, the way sceKernelDebugOutText does. */
static inline i64 klog(const char *s, int *failed)
{
    return sc6(NR_MDBG, MDBG_OUT_TEXT, (i64)s, 0, 0, 0, 0, failed);
}

#endif
