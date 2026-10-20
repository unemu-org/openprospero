/* Offline safety regression doubles. Never invoke a real experiment syscall. */
#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "../s22_common.h"
static long fake_raw(u32, int, int *, void *, u64, u64, int *);
#define s22_raw fake_raw
#include "../s22_ipmi_impl.h"
#include "../s22_evf_sema_impl.h"

static const char *scenario;
static int incomplete, destroyed, flushed, next_kid = 100;
static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cv = PTHREAD_COND_INITIALIZER;
static int pending, connect_reply, disconnect_reply, sync_reply, async_reply;
static void *sync_args;
static struct s22_data async_data[2];
static unsigned async_count;
static int queue_count, receive_attempts;
static unsigned logger_blocked;
static int blocked_pipe[2];
static u64 flag_bits;
static struct timespec origin;
struct thread { pthread_t id; void *(*fn)(void *); void *arg; unsigned done, joined; };
static struct thread threads[64];
static unsigned thread_count;
static void *thread_entry(void *p)
{
    struct thread *t = p;
    void *r = t->fn(t->arg);
    __atomic_store_n(&t->done, 1, __ATOMIC_RELEASE);
    return r;
}
static int create_thread(void **out, const void *attr, void *(*fn)(void *), void *arg, const char *name)
{
    (void)attr; (void)name;
    assert(thread_count < 64);
    struct thread *t = &threads[thread_count++];
    t->fn = fn; t->arg = arg; *out = t;
    return pthread_create(&t->id, 0, thread_entry, t);
}
static int join_thread(void *p, void **out, const struct s22_timespec *until)
{
    struct thread *t = p;
    struct timespec now;
    if (!strcmp(scenario, "join_fail")) return 60;
    do {
        if (__atomic_load_n(&t->done, __ATOMIC_ACQUIRE)) { assert(!t->joined); t->joined = 1; return pthread_join(t->id, out); }
        clock_gettime(CLOCK_REALTIME, &now);
        usleep(100);
    } while (now.tv_sec < until->sec || (now.tv_sec == until->sec && now.tv_nsec < until->nsec));
    return 60;
}
static u64 elapsed(void)
{
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    /* Accelerate offline deadlines; leave the blocked logger 10 ms of grace. */
    unsigned speed = strstr(scenario, "blocked_logger") ? 10 : 100;
    return ((now.tv_sec-origin.tv_sec)*1000000UL + (now.tv_nsec-origin.tv_nsec)/1000)*speed;
}
static int wall(int clock, struct s22_timespec *out)
{
    struct timespec now;
    assert(clock == 0);
    int r = clock_gettime(CLOCK_REALTIME, &now);
    out->sec = now.tv_sec; out->nsec = now.tv_nsec;
    return r;
}
static int pause_us(unsigned usec) { usleep(usec > 1000 ? usec/100 : 100); return 0; }
static int thread_id(void) { return 7; }
static int *error_ptr(void) { return &errno; }
static void exit_process(int status)
{
    if (strstr(scenario, "blocked_logger")) {
        /* No stdio: the stuck logger deliberately owns stdout's lock. */
        static const char evidence[] = "TEST blocked logger entered; hard exit without flush or cleanup\n";
        assert(status == 1 && __atomic_load_n(&logger_blocked, __ATOMIC_ACQUIRE));
        assert(!destroyed && !flushed);
        assert(write(STDOUT_FILENO, evidence, sizeof(evidence)-1) == sizeof(evidence)-1);
        _Exit(42);
    }
    printf("TEST process_exit %d destroyed %d flushed %d\n", status, destroyed, flushed);
    _Exit(42);
}
static int firmware(void *out) { s22_put32(out, 0x24, 0x11000000); return 0; }
void ps4abi_host_incomplete(const char *reason) { (void)reason; incomplete = 1; }
int ps4abi_host_flush(void)
{
    /* Blocked checkpoint: fsync never returns. Only the independent enforcer
     * can still exit the process, which is exactly what this exercises. */
    if (strstr(scenario, "blocked_flush")) for (;;) usleep(1000);
    ++flushed;
    return strcmp(scenario, "recreate_flush_fail") != 0;
}
void ps4abi_record(const char *tag, const char *fmt, ...)
{
    va_list ap;
    /* Blocked post-worker join logging (before any stdout lock is taken, so the
     * fatal logger can still print the watchdog line). The enforcer must exit. */
    if (strstr(scenario, "blocked_join_log") && strstr(fmt, "bounded join"))
        for (;;) usleep(1000);
    flockfile(stdout);
    if (strstr(scenario, "blocked_logger") && !strcmp(fmt, "%s")) {
        /* A full pipe blocks write indefinitely while stdout is locked. */
        __atomic_store_n(&logger_blocked, 1, __ATOMIC_RELEASE);
        (void)write(blocked_pipe[1], "x", 1);
        abort(); /* Nobody drains this pipe. */
    }
    printf("<118>sce.%s ", tag);
    va_start(ap, fmt); vprintf(fmt, ap); va_end(ap);
    putchar('\n'); funlockfile(stdout);
}
void ps4abi_note(const char *fmt, ...) { (void)fmt; }
static int getter_stub(u32 op, int kid, int *out, void *args, u64 size, u64 cookie)
{
    int cf;
    long r = fake_raw(op, kid, out, args, size, cookie, &cf);
    return cf ? -1 : (int)r;
}
static int sync_create(void **out, const char *name, unsigned attr, u64 initial, const void *opt)
{ (void)name; (void)attr; (void)opt; flag_bits = initial; *out = &flag_bits; return 0; }
static int sem_create(void **out, const char *name, unsigned attr, int initial, int max, const void *opt)
{ (void)max; return sync_create(out, name, attr, (u64)initial, opt); }
static int sync_open(void **out, const char *name) { (void)name; *out = &flag_bits; return 0; }
static int sync_close(void *h) { assert(h == &flag_bits); return 0; }
static int sync_delete(void *h) { assert(h == &flag_bits); ++destroyed; return 0; }
static int ev_set(void *h, u64 bits) { assert(h == &flag_bits); flag_bits |= bits; return 0; }
static int ev_clear(void *h, u64 bits) { assert(h == &flag_bits); flag_bits &= bits; return 0; }
static int ev_poll(void *h, u64 bits, unsigned mode, u64 *out)
{
    assert(h == &flag_bits);
    *out = flag_bits;
    int match = (mode & 2) ? (flag_bits & bits) != 0 : (flag_bits & bits) == bits;
    if (!match) return (int)0x80020010U;
    if (mode & 0x10) flag_bits = 0;
    if (mode & 0x20) flag_bits &= ~bits;
    return 0;
}
static int ev_wait(void *h, u64 bits, unsigned mode, u64 *out, u32 *timeout)
{
    int r = ev_poll(h, bits, mode, out);
    if (!strcmp(scenario, "evf_guard")) ((u32 *)timeout)[1] = 0;
    *timeout = 0;
    return r ? (int)0x8002003cU : 0;
}
static int sem_poll(void *h, int count)
{
    assert(h == &flag_bits);
    if (flag_bits < (u64)count) return (int)0x80020010U;
    flag_bits -= count; return 0;
}
static int sem_wait(void *h, int count, u32 *timeout)
{ *timeout = 0; return sem_poll(h, count) ? (int)0x8002003cU : 0; }
static int sem_post(void *h, int count)
{ assert(h == &flag_bits); if (flag_bits+count > 3) return (int)0x80020054U; flag_bits += count; return 0; }
static int ev_cancel(void *h, u64 bits, int *out)
{ assert(h == &flag_bits); *out = 0; flag_bits = bits; return 0; }
static int sem_cancel(void *h, int count, int *out) { return ev_cancel(h, (u64)count, out); }
ps4abi_fn ps4abi_resolve(const char *name)
{
#define RES(n, f) if (!strcmp(name, n)) return (ps4abi_fn)(f)
    RES("sceKernelGetSystemSwVersion", firmware); RES("sceKernelGetProcessTime", elapsed);
    RES("sceKernelUsleep", pause_us); RES("scePthreadGetthreadid", thread_id);
    RES("scePthreadCreate", create_thread); RES("pthread_timedjoin_np", join_thread);
    RES("clock_gettime", wall); RES("_exit", exit_process); RES("__error", error_ptr);
    RES("ipmimgr_call", getter_stub);
    RES("sceKernelCreateEventFlag", sync_create); RES("sceKernelCreateSema", sem_create);
    RES("sceKernelOpenEventFlag", sync_open); RES("sceKernelOpenSema", sync_open);
    RES("sceKernelCloseEventFlag", sync_close); RES("sceKernelCloseSema", sync_close);
    RES("sceKernelDeleteEventFlag", sync_delete); RES("sceKernelDeleteSema", sync_delete);
    RES("sceKernelSetEventFlag", ev_set); RES("sceKernelClearEventFlag", ev_clear);
    RES("sceKernelPollEventFlag", ev_poll); RES("sceKernelWaitEventFlag", ev_wait);
    RES("sceKernelPollSema", sem_poll); RES("sceKernelWaitSema", sem_wait); RES("sceKernelSignalSema", sem_post);
    RES("sceKernelCancelEventFlag", ev_cancel); RES("sceKernelCancelSema", sem_cancel);
#undef RES
    fprintf(stderr, "unexpected resolve %s\n", name); abort();
}
ps4abi_fn ps4abi_call(const char *tag, const char *name)
{
    printf("<118>run.call %s %s\n", tag, name);
    return ps4abi_resolve(name);
}
static void enqueue(int kind) { assert(!pending); pending = kind; pthread_cond_broadcast(&cv); }
static void wait_flag(int *flag) { while (!*flag) pthread_cond_wait(&cv, &mu); *flag = 0; }
static void output_buffers(void *args, unsigned count_off, unsigned ptr_off, int async)
{
    struct s22_buffer *out = (void *)s22_u64(args, ptr_off);
    unsigned count = s22_u32(args, count_off);
    for (unsigned i = 0; i < count; ++i) {
        const void *data = async ? async_data[i].data : ((struct s22_buffer *)(void *)s22_u64(sync_args, 24))[i].data;
        (void)data;
        /* Filled by response handler, not a self-echo in the client fake. */
        if (async) { memcpy(out[i].data, async_data[i].data, async_data[i].size); out[i].actual = async_data[i].size; }
    }
}
static long fake_raw(u32 op, int kid, int *result, void *args, u64 size, u64 cookie, int *cf)
{
    (void)kid;
    /* Sixth argument per firmware wrapper: block +0 for 320/241/242/243
     * (Ipmi+0x4725, +0x48b4, +0x4984, +0x4ac4), the method id for 444
     * (Ipmi+0x2be2-0x2bed -> +0x4a02), the fixed library cookie otherwise. */
    u64 want = S22_COOKIE;
    if (op == 0x320 || op == 0x241 || op == 0x242 || op == 0x243) want = s22_u32(args, 0);
    if (op == 0x444) want = 0x22550002;
    if (cookie != want) { fprintf(stderr, "op %x cookie 0x%lx want 0x%lx\n", op, cookie, want); abort(); }
    *cf = 0; *result = 0;
    pthread_mutex_lock(&mu);
    long rax = 0;
    if (op == 0 || op == 2 || op == 4) {
        if ((!strcmp(scenario, "server_fail") && op == 0) || (!strcmp(scenario, "client_fail") && op == 2)) { *cf = 1; rax = 1; }
        else if (size == 23) { *cf = 1; rax = 22; }
        else *result = next_kid++;
    } else if (op == 1 || op == 3 || op == 5) ++destroyed;
    else if (op == 0x467) {
        if (!strcmp(scenario, "stale") && destroyed) { *cf = 1; rax = 2; }
        else *(u64 *)(void *)s22_u64(args, 0) = 0x22552255UL;
        if (!strcmp(scenario, "raw_guard")) ((u64 *)(void *)s22_u64(args, 0))[1] = 0;
    } else if (op == 0x400) {
        if (!strcmp(scenario, "bad_name")) { *cf = 1; rax = 2; }
        else {
            if (s22.mode != S22_LNC) { enqueue(1); wait_flag(&connect_reply); }
            *(int *)(void *)s22_u64(args, 16) = s22.mode == S22_REJECT ? -7 : 0;
        }
    } else if (op == 0x201) {
        if (!strcmp(scenario, "watch_201")) { for (;;) pthread_cond_wait(&cv, &mu); }
        if (!strcmp(scenario, "error_201")) { *cf = 1; rax = ++receive_attempts <= 2 ? 35 : 4; }
        else {
            while (!pending) pthread_cond_wait(&cv, &mu);
            void *control = (void *)s22_u64(args, 16);
            s22_put32(control, 8, (u32)pending); s22_put32(control, 12, 77);
            pending = 0;
        }
    } else if (op == 0x212) { connect_reply = 1; pthread_cond_broadcast(&cv); }
    else if (op == 0x222) { disconnect_reply = 1; pthread_cond_broadcast(&cv); }
    else if (op == 0x310) {
        if (s22.mode != S22_LNC) { enqueue(3); wait_flag(&disconnect_reply); }
    } else if (op == 0x320) {
        assert(size == 48 && s22_u32(args, 40) == 1 && s22_u32(args, 44) == 0);
        assert(s22_u32(args, 12) == 0);
        assert(s22_u64(args, 24) && s22_u64(args, 32));
        assert(s22_u64(args, 32) != (u64)result);
        assert(s22_u64(args, 32) != s22_u64(args, 24));
        sync_args = args;
        if (s22.mode == S22_LNC) {
            struct s22_buffer *out = (void *)s22_u64(args, 24);
            assert(s22_u32(args, 0) == 0x30013 && s22_u32(args, 4) == 0);
            assert(s22_u64(args, 16) == 0 && s22_u32(args, 8) == 1);
            assert(out[0].data && out[0].capacity == 12);
            memset(out[0].data, 0x11, 12); out[0].actual = 12;
            *(int *)(void *)s22_u64(args, 32) = 0;
        } else {
            assert(s22_u32(args, 4) == s22_u32(args, 8));
            assert(s22_u32(args, 4) >= 1 && s22_u32(args, 4) <= 2);
            if (!strcmp(scenario, "watch_320") || !strcmp(scenario, "blocked_logger")) {
                for (;;) pthread_cond_wait(&cv, &mu);
            }
            enqueue(0x41); wait_flag(&sync_reply);
        }
    } else if (op == 0x232) {
        struct s22_buffer *response = (void *)s22_u64(args, 8), *out = (void *)s22_u64(sync_args, 24);
        assert(size == 24 && s22_u32(args, 16) == 1 && s22_u32(args, 20) == 0);
        assert(s22_u32(args, 4) == s22_u32(sync_args, 8));
        for (unsigned i = 0; i < s22_u32(args, 4); ++i) {
            memcpy(out[i].data, response[i].data, response[i].actual); out[i].actual = response[i].actual;
        }
        *(int *)(void *)s22_u64(sync_args, 32) = (int)s22_u32(args, 0);
        sync_reply = 1; pthread_cond_broadcast(&cv);
    } else if (op == 0x241) {
        /* Descriptor invoke mode 1 at +40 (Ipmi+0xcd0/+0x4850); mode 0 traps. */
        assert(size == 48 && s22_u32(args, 40) == 1 && s22_u32(args, 44) == 0);
        async_reply = 0; *(u32 *)(void *)s22_u64(args, 32) = 123; enqueue(0x43);
    } else if (op == 0x242) {
        /* Descriptor reply mode 1 at +24 (Ipmi+0x3ac0/+0x4920); mode 0 = kind 0x53. */
        assert(size == 32 && s22_u32(args, 24) == 1 && s22_u32(args, 28) == 0);
        async_count = s22_u32(args, 12);
        memcpy(async_data, (void *)s22_u64(args, 16), async_count*sizeof(async_data[0]));
        async_reply = 1;
    } else if (op == 0x243) {
        /* Descriptor result mode 1 at +32 (Ipmi+0xdb0/+0x4a60). */
        assert(size == 40 && s22_u32(args, 32) == 1 && s22_u32(args, 36) == 0);
        if (!async_reply) { *cf = 1; rax = 35; }
        else { output_buffers(args, 16, 24, 1); *(int *)(void *)s22_u64(args, 8) = 0x2256; }
    } else if (op == 0x202) { if (!pending) enqueue(0xb0); }
    else if (op == 0x302) *(int *)(void *)s22_u64(args, 0) = 1234;
    else if (op == 0x465) *(u64 *)(void *)s22_u64(args, 0) = (u64)s22.server_object;
    else if (op == 0x520 || op == 0x444 || op == 0x255) { /* no output */ }
    else if (op == 0x254) { if (queue_count == 3) { *cf = 1; rax = 35; } else ++queue_count; }
    else if (op == 0x252 || op == 0x251) {
        if (!queue_count) { *cf = 1; rax = op == 0x251 ? 60 : 35; }
        else { --queue_count; memset((void *)s22_u64(args, 8), 0x42, 17); *(u64 *)(void *)s22_u64(args, 16) = 17; }
    } else if (op == 0x493) flag_bits = s22_u64(args, 8);
    else if (op == 0x491 || op == 0x490) {
        if (!(flag_bits & s22_u64(args, 8))) { *cf = 1; rax = op == 0x490 ? 60 : 35; }
        else { *(u64 *)(void *)s22_u64(args, 24) = flag_bits; if (s22_u32(args, 16) & 0x20) flag_bits = 0; }
    } else { fprintf(stderr, "unexpected raw op %x\n", op); abort(); }
    pthread_mutex_unlock(&mu);
    return rax;
}
/* Mirrors the host's process-wide run enforcer: armed before the run, never
 * disarmed, no I/O except this final marker, then a hard exit. */
static u64 run_budget;
static void *run_enforcer(void *unused)
{
    static const char evidence[] = "TEST run enforcer exit\n";
    (void)unused;
    while (elapsed() < run_budget) usleep(1000);
    assert(write(STDOUT_FILENO, evidence, sizeof(evidence)-1) == sizeof(evidence)-1);
    _Exit(42);
}
int main(int argc, char **argv)
{
    assert(argc == 2); scenario = argv[1]; setvbuf(stdout, 0, _IONBF, 0);
    if (strstr(scenario, "blocked_logger")) {
        char fill[4096] = { 0 };
        assert(pipe(blocked_pipe) == 0);
        assert(fcntl(blocked_pipe[1], F_SETFL, O_NONBLOCK) == 0);
        while (write(blocked_pipe[1], fill, sizeof(fill)) > 0) {}
        assert(errno == EAGAIN);
        assert(fcntl(blocked_pipe[1], F_SETFL, 0) == 0);
    }
    clock_gettime(CLOCK_MONOTONIC, &origin);
    {   /* Same budgets as the exp-host budget-us markers in the sources. */
        pthread_t enforcer;
        run_budget = !strcmp(scenario, "sync_all") ? 150000000 : !strcmp(scenario, "ipmi_all") ? 135000000 : 45000000;
        assert(pthread_create(&enforcer, 0, run_enforcer, 0) == 0 && pthread_detach(enforcer) == 0);
    }
    if (!strcmp(scenario, "sync_all") || !strcmp(scenario, "evf_guard")) {
        const enum s22_sync_mode modes[] = { S22_EVF, S22_SEMA, S22_EVF_WAIT, S22_SEMA_WAIT,
            S22_EVF_PRIO, S22_SEMA_PRIO, S22_EVF_DELETE, S22_SEMA_DELETE };
        for (unsigned i = 0; i < 8; ++i) if (!s22_sync_run(modes[i])) break;
    } else if (!strcmp(scenario, "ipmi_all")) {
        const enum s22_mode modes[] = { S22_CONNECT, S22_SYNC, S22_ASYNC, S22_QUEUE, S22_FLAGS, S22_RECREATE, S22_REJECT };
        for (unsigned i = 0; i < 7; ++i) if (!s22_run(modes[i])) break;
    } else {
        enum s22_mode mode = S22_CONNECT;
        if (!strcmp(scenario, "watch_320") || !strcmp(scenario, "blocked_logger")) mode = S22_SYNC;
        if (!strcmp(scenario, "lnc")) mode = S22_LNC;
        if (!strcmp(scenario, "abi") || !strcmp(scenario, "raw_guard") ||
            !strcmp(scenario, "blocked_join_log")) mode = S22_ABI;
        if (!strcmp(scenario, "bad_name")) mode = S22_BAD_NAME;
        if (!strcmp(scenario, "bad_size")) mode = S22_BAD_SIZE;
        if (!strcmp(scenario, "stale")) mode = S22_STALE;
        if (!strcmp(scenario, "recreate_flush_fail")) mode = S22_RECREATE;
        s22_run(mode);
    }
    printf("TEST finished incomplete %d destroyed %d threads %u flushed %d\n", incomplete, destroyed, thread_count, flushed);
    for (unsigned i = 0; i < thread_count; ++i) assert(__atomic_load_n(&threads[i].done, __ATOMIC_ACQUIRE) && threads[i].joined);
    if (!incomplete) puts("<118>run.end test");
    return 0;
}
