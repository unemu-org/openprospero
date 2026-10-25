/* op-mol.16: run from an unlisted path, then the listed SysCore path.
 * Own data only; no Sony runtime. See docs/research/t2-appinfo-write.md. */
#include "sce_test.h"

static int fails;
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
static volatile int go;
struct child_args { int shared, pipefd, exec; };
extern i64 fork_child(i64, i64, void *, int (*)(void *), void *);

static void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL "); out(what); out("\n");
    if (!ok) fails++;
}

static i64 setinfo(int pid, const void *info, u64 size, int *f)
{
    int mib[4] = {1, 14, 35, pid};
    return sc6(202, (i64)mib, 4, 0, 0, (i64)info, size, f);
}

static void fill(unsigned char *info, unsigned char seed)
{
    for (int i = 0; i < 72; i++) info[i] = seed + i;
    /* Synthetic launcher ids with the same shape as LNC's ShellUI ids. */
    info[0] = 1;
    info[1] = seed == 0x20 ? 1 : seed == 0x60 ? 2 : seed == 0x90 ? 3 : 4;
    info[2] = 0;
    info[3] = 0x60;
}

static int matches(int pid, unsigned char seed)
{
    int mib[4] = {1, 14, 35, pid}, f;
    unsigned char info[73], expected[72];
    u64 len = sizeof(info);
    info[72] = 0xa5;
    i64 rc = sc6(202, (i64)mib, 4, (i64)info, (i64)&len, 0, 0, &f);
    if (f || rc || len != 72 || info[72] != 0xa5) return 0;
    fill(expected, seed);
    for (int i = 0; i < 72; i++) if (info[i] != expected[i]) return 0;
    return 1;
}

static int await_info(int pid, unsigned char seed)
{
    for (int i = 0; i < 500; i++) {
        if (matches(pid, seed)) return 1;
        i64 ts[2] = {0, 10000000};
        int f;
        sc6(240, (i64)ts, 0, 0, 0, 0, 0, &f);
    }
    return 0;
}

static int child(void *arg)
{
    struct child_args *a = arg;
    int f;
    if (a->shared) {
        while (!__atomic_load_n(&go, __ATOMIC_ACQUIRE))
            sc6(331, 0, 0, 0, 0, 0, 0, &f);
    } else {
        char token;
        i64 rc = sc6(3, a->pipefd, (i64)&token, 1, 0, 0, 0, &f);
        if (f || rc != 1) return 70;
    }
    int pid = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f || !matches(pid, 0x60)) return 71;
    if (a->exec) {
        char *argv[] = {"appinfo_write", "after-exec", 0};
        char *env[] = {0};
        sc6(59, (i64)"/system/sys/SceSysCore.elf", (i64)argv, (i64)env, 0, 0, 0, &f);
        return 73;
    }
    /* rfork 0x1030 has no descriptors; only wait4 reports this result. */
    unsigned char info[72];
    fill(info, 0x90);
    i64 rc = setinfo(pid, info, sizeof(info), &f);
    if (f || rc || !matches(pid, 0x90)) return 72;
    return 0;
}

static int pipe_pair(int fds[2])
{
    i64 nr = 42, second = 0;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1" : "+a"(nr), "=qm"(carry), "+d"(second)
                     : : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    if (carry) return 0;
    fds[0] = nr; fds[1] = second;
    return 1;
}

static int spawn(int self, int shared, int exec)
{
    int f, fds[2] = {-1, -1}, status = -1;
    if (!shared && !pipe_pair(fds)) return 0;
    struct child_args a = {shared, fds[0], exec};
    __atomic_store_n(&go, 0, __ATOMIC_RELEASE);
    i64 pid = fork_child(shared ? 251 : 2, shared ? 0x1030 : 0,
                        child_stack + sizeof(child_stack), child, &a);
    int ok = pid > 0;
    if (ok) {
        /* The child waits before reading: parent writes the child's record. */
        unsigned char info[72];
        fill(info, 0x60);
        i64 rc = setinfo(pid, info, sizeof(info), &f);
        ok = !f && rc == 0 && matches(pid, 0x60) && matches(self, 0x20);
        if (shared) __atomic_store_n(&go, 1, __ATOMIC_RELEASE);
        else {
            char token = 'G';
            sc6(4, fds[1], (i64)&token, 1, 0, 0, 0, &f);
            ok &= !f;
        }
        if (exec) {
            /* The new image verifies the launch bytes, then publishes a
             * different record and waits for this independent reader. */
            int ready = await_info(pid, 0x90);
            ok &= ready && matches(self, 0x20);
            if (ready) {
                fill(info, 0xa0);
                rc = setinfo(pid, info, sizeof(info), &f);
                ok &= !f && rc == 0;
            }
        }
        i64 reaped = sc6(7, pid, (i64)&status, 0, 0, 0, 0, &f);
        ok &= !f && reaped == pid && status == 0 && matches(self, 0x20);
    }
    for (int i = 0; i < 2; i++) if (fds[i] >= 0) sc6(6, fds[i], 0, 0, 0, 0, 0, &f);
    return ok;
}

int main(long *ap)
{
    char **argv = (char **)(ap + 1);
    int f, system = ap[0] == 2;
    int pid = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f || pid <= 0) return 1;
    if (ap[0] == 2 && argv[1][0] == 'a') {
        if (!matches(pid, 0x60)) return 74;
        unsigned char info[72];
        fill(info, 0x90);
        i64 rc = setinfo(pid, info, sizeof(info), &f);
        return f || rc || !await_info(pid, 0xa0);
    }
    i64 ptype = sc6(610, pid, 0, 0, 0, 0, 0, &f);
    if (f || ptype != (system ? 2 : 0)) return 2;
    unsigned char info[73];
    fill(info, 0x20);
    i64 rc = setinfo(pid, info, 72, &f);
    if (!system) {
        check(f && rc == 1, "title appinfo self write is EPERM");
        return fails != 0;
    }
    check(!f && rc == 0 && matches(pid, 0x20), "system appinfo self write reads back all 72 bytes");
    int ok = 1;
    const u64 sizes[] = {0, 1, 71, 73};
    for (u64 i = 0; i < sizeof(sizes) / sizeof(sizes[0]); i++) {
        rc = setinfo(pid, info, sizes[i], &f);
        ok &= f && rc == EINVAL && matches(pid, 0x20);
    }
    check(ok, "appinfo invalid write sizes are EINVAL without mutation");
    check(spawn(pid, 0, 0), "system parent writes fork child appinfo and child reads and writes independently");
    check(spawn(pid, 1, 0), "system parent writes rfork 0x1030 child appinfo and child reads and writes independently");
    check(spawn(pid, 0, 1), "launcher appinfo survives fork and Sony exec with child and parent readback");
    check(spawn(pid, 1, 1), "launcher appinfo survives rfork 0x1030 and Sony exec with independent records");
    return fails != 0;
}
