/* SPDX-License-Identifier: BSD-2-Clause
 * Authored M3t-4 fixture. No libc, LOCK operations, or retail inputs.
 * The rfork wrapper switches the guest child stack before any C stack store;
 * its dedicated host stack is independently supplied by XI/runtime.
 */
#include "sce_test.h"

static volatile struct {
    u64 phase, heartbeat, child_pid, failed, expected_tls, expected_base;
    u64 fill[32], copy[32];
} shared;
__attribute__((aligned(16), used)) unsigned char rfmem_guest_stack[16384];
static u64 parent_tls[3] = { 0, 0, 0xfedcba9876543210UL };
static u64 thread_tls[3] = { 0, 0, 0x8877665544332211UL };
static unsigned char thread_stack[32768] __attribute__((aligned(16)));
static volatile u64 thread_done, thread_result;
static u64 child_tls[3] = { 0, 0, 0x123456789abcdef0UL };
extern i64 rfmem_spawn(void);

__asm__(
    ".text\n.globl rfmem_spawn\n.type rfmem_spawn,@function\n"
    "rfmem_spawn:\n"
    "mov $251,%eax\nmov $0x1030,%edi\nsyscall\n"
    "jc 1f\ntest %rax,%rax\njnz 2f\n"
    "mov %fs:0x10,%rsi\n"
    "mov %rdx,%rdi\nlea rfmem_guest_stack+16384(%rip),%rsp\n"
    "and $-16,%rsp\ncall rfmem_child\nud2\n"
    "1: neg %rax\n2: ret\n.size rfmem_spawn,.-rfmem_spawn\n");

__attribute__((noreturn, used)) void rfmem_child(u64 fork_second, u64 inherited_tls)
{
    int f;
    /* The wrapper read inherited TLS before any child syscall or C call. */
    if (fork_second != 1 || inherited_tls != shared.expected_tls) sys_exit(91);
    shared.child_pid = (u64)sc6(20,0,0,0,0,0,0,&f);
    if (f || !shared.child_pid) sys_exit(92);
    u64 got = 0;
    sc6(165,128,(i64)&got,0,0,0,0,&f);
    if (f || got != shared.expected_base) sys_exit(99);
    u64 mask[2] = { 0, 0 };
    sc6(340,1,0,(i64)mask,0,0,0,&f);
    if (f) sys_exit(100);
    u64 value;
    __asm__ volatile("movq %%fs:0x10,%0" : "=r"(value) : : "memory");
    if (value != shared.expected_tls) sys_exit(101);
    /* RFCFDG clears descriptors without clearing shared VM. */
    i64 r = sc6(6,0,0,0,0,0,0,&f);
    if (!f || r != 9) sys_exit(93);
    u64 base = (u64)child_tls;
    sc6(165,129,(i64)&base,0,0,0,0,&f);
    if (f) sys_exit(94);
    sc6(165,128,(i64)&got,0,0,0,0,&f);
    if (f || got != base) sys_exit(95);
    __asm__ volatile("movq %%fs:0x10,%0" : "=r"(value) : : "memory");
    if (value != child_tls[2]) sys_exit(96);
    shared.phase = 1;
    /* Child cannot finish until parent has executed after rfork return. */
    while (shared.heartbeat < 32) __asm__ volatile("pause" ::: "memory");
    u64 *dst = (u64 *)shared.fill;
    u64 n = 32;
    __asm__ volatile("cld; rep stosq" : "+D"(dst), "+c"(n)
                     : "a"(0x0123456789abcdefUL) : "memory", "cc");
    const u64 *src = (const u64 *)shared.fill;
    dst = (u64 *)shared.copy; n = 32;
    __asm__ volatile("rep movsq" : "+D"(dst), "+S"(src), "+c"(n) : : "memory", "cc");
    for (unsigned i=0; i<32; i++)
        if (shared.copy[i] != 0x0123456789abcdefUL) shared.failed = 1;
    /* Failed exec must retain the child arena/registration and parent engine. */
    static const char missing[] = "/__m3t4_missing_executable__";
    const char *argv[] = { missing, 0 };
    r = sc6(59,(i64)missing,(i64)argv,0,0,0,0,&f);
    if (!f || r != 2) sys_exit(97);
    shared.phase = 2;
    sys_exit(shared.failed ? 98 : 37);
}

static int run_shared(u64 before, u64 expected)
{
    int f, status = 0;
    u64 after = 1;
    shared.phase = shared.heartbeat = shared.child_pid = shared.failed = 0;
    shared.expected_tls = expected;
    shared.expected_base = before;
    u64 got = 0;
    sc6(165,128,(i64)&got,0,0,0,0,&f);
    if (f || got != before) return 1;
    i64 pid = rfmem_spawn();
    if (pid <= 0) return 2;
    /* Progress is observable by the child; no RFPPWAIT and no parent freeze. */
    for (u64 spins=0; shared.phase != 2 && spins<100000000; spins++)
        shared.heartbeat = shared.heartbeat + 1;
    if (shared.phase != 2) {
        sc6(37,pid,9,0,0,0,0,&f); return 3;
    }
    i64 waited = sc6(7,pid,(i64)&status,0,0,0,0,&f);
    if (f || waited != pid || status != (37 << 8)) return 4;
    sc6(165,128,(i64)&after,0,0,0,0,&f);
    if (f || after != before || shared.child_pid != (u64)pid || shared.failed) return 5;
    for (unsigned i=0; i<32; i++)
        if (shared.fill[i] != 0x0123456789abcdefUL || shared.copy[i] != shared.fill[i]) return 6;
    return 0;
}

static __attribute__((noreturn)) void thread_caller(void *arg)
{
    (void)arg;
    int f;
    u64 initial;
    /* No SET in this thread. Test tls_base before its very first syscall. */
    __asm__ volatile("movq %%fs:0x10,%0" : "=r"(initial));
    int result = initial == thread_tls[2] ? run_shared((u64)thread_tls, thread_tls[2]) : 7;
    thread_result = (u64)result;
    sc6(431,(i64)&thread_done,0,0,0,0,0,&f);
    __builtin_unreachable();
}

int main(long *ap)
{
    (void)ap;
    int f;
    /* imgact_sce currently starts the main thread with FS=0, including
     * images with PT_TLS. There is no nonzero exec-TLS fixture convention. */
    u64 got = 1;
    sc6(165,128,(i64)&got,0,0,0,0,&f);
    if (f || got != 0) return 8;
    u64 base = (u64)parent_tls;
    sc6(165,129,(i64)&base,0,0,0,0,&f);
    if (f) return 1;
    int result = run_shared(base, parent_tls[2]);
    if (result) return result;

    struct thr_param {
        void (*entry)(void *); void *arg, *stack; u64 stack_size;
        void *tls; u64 tls_size; i64 *child_tid, *parent_tid;
        int flags, pad; void *rtp, *spare[3];
    } param = { .entry = thread_caller, .stack = thread_stack,
        .stack_size = sizeof(thread_stack), .tls = thread_tls,
        .tls_size = sizeof(thread_tls) };
    _Static_assert(sizeof(param) == 104, "Orbis thr_param size");
    sc6(455,(i64)&param,sizeof(param),0,0,0,0,&f);
    if (f) return 9;
    /* thr_exit publishes done=1 and wakes waiters. No main-thread SET can
     * repair the worker's base; that worker makes and reaps its own child. */
    sc6(454,(i64)&thread_done,2,0,0,0,0,&f);
    if (f || thread_done != 1 || thread_result) return 10;
    sc6(165,128,(i64)&got,0,0,0,0,&f);
    if (f || got != base) return 11;
    out("xlate_rfork_mem: shared child ok\n");
    return 0;
}
