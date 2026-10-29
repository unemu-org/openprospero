/* SPDX-License-Identifier: BSD-2-Clause
 * Offline test double, never part of the console title. Runs the real phase
 * controller against synthetic reports; raw.c is deliberately NOT linked.
 */
#include <assert.h>
#include <setjmp.h>
#include <stdarg.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "host.h"
static unsigned long fake_time = 1000000;
static int test_clock(clockid_t, struct timespec *);
static int test_usleep(useconds_t);
static int test_open(const char *, int, ...);
static ssize_t test_read(int, void *, size_t);
static int test_close(int);
static unsigned test_sleep(unsigned);
#define main title_main
#define clock_gettime test_clock
#define usleep test_usleep
#define open test_open
#define read test_read
#define close test_close
#define sleep test_sleep
#include "main.c"
#undef main
static const char *mode;
static jmp_buf idle;
static int finished;
static unsigned calls, wrong_calls, pad_reads, pause_reads, terminations;
static int test_clock(clockid_t id, struct timespec *t)
{
    (void)id; t->tv_sec = fake_time / 1000000; t->tv_nsec = (fake_time % 1000000) * 1000; return 0;
}
static int test_usleep(useconds_t n) { fake_time += n; return 0; }
static int test_open(const char *p, int flags, ...)
{
    assert(!strcmp(p, "/data/s27-pad-probe.next") && flags == (O_RDONLY | O_NONBLOCK));
    if (!strcmp(mode, "timeout")) { errno = ENOENT; return -1; }
    return 777;
}
static ssize_t test_read(int fd, void *b, size_t cap)
{
    assert(fd == 777 && cap > strlen(phase));
    memcpy(b, phase, strlen(phase)); return (ssize_t)strlen(phase);
}
static int test_close(int fd) { assert(fd == 777); return 0; }
int s27_stat_mode(const char *p, unsigned *m) { (void)p; *m = 0600; return 0; }
int screen_open(void) { return !strcmp(mode, "screen") ? -1 : 0; }
int screen_show(const char *p, const char *a, const char *d)
{
    (void)d;
    if (!strcmp(p, "FINISHED")) {
        assert(finished);
        printf("TEST_UI %s\n", a);
    }
    return 0;
}
static unsigned test_sleep(unsigned n) { (void)n; longjmp(idle, 1); }
int sceSystemServiceHideSplashScreen(void) { return 0; }
int sceUserServiceInitialize(void *p)
{
    (void)p; return !strcmp(mode, "init") ? -1 : 0;
}
int sceUserServiceTerminate(void) { terminations++; return 0; }
int sceUserServiceGetInitialUser(int32_t *p) { *p = 0x12345678; return 0; }
int sceUserServiceGetLoginUserIdList(OrbisUserServiceLoginUserIdList *p)
{
    memset(p, 0xff, sizeof *p); p->userId[0] = 0x12345678; return 0;
}
int sceUserServiceGetEvent(OrbisUserServiceEvent *p) { (void)p; return (int)0x80960007; }
int scePadInit(void) { calls++; return 0; }
int scePadOpen(int32_t id, int32_t type, int32_t index, void *param)
{
    assert(id == 0x12345678 && type == 0 && index == 0 && !param); calls++;
    return !strcmp(mode, "nohandle") ? -1 : 17;
}
int scePadClose(int32_t h) { assert(h == 17); calls++; return 0; }
int scePadGetControllerInformation(int32_t h, OrbisPadInformation *p)
{
    assert(h == 17); memset(p, 0, sizeof *p); p->connected = strcmp(phase, "unplug") != 0;
    p->connectionType = 0; return 0;
}
int scePadReadState(int32_t h, OrbisPadData *p)
{
    assert(h == 17); calls++; pad_reads++;
    if (!strcmp(stage, "reader_pause")) pause_reads++;
    memset(p, 0, sizeof *p); p->connected = strcmp(phase, "unplug") != 0;
    p->timestamp = fake_time; p->count = 1;
    if (!strcmp(stage, "hold")) {
        if (!strcmp(phase, "cross")) p->buttons = 0x4000;
        if (!strcmp(phase, "circle")) p->buttons = 0x2000;
        if (!strcmp(phase, "dpad_up")) p->buttons = 0x10;
        if (!strcmp(phase, "dpad_right")) p->buttons = 0x20;
        if (!strcmp(phase, "dpad_down")) p->buttons = 0x40;
        if (!strcmp(phase, "dpad_left")) p->buttons = 0x80;
    }
    if (!strcmp(mode, "guard")) ((unsigned char *)p)[sizeof *p] = 0;
    return 0;
}
int scePadRead(int32_t h, OrbisPadData *p, int32_t count)
{
    assert(count == 1); scePadReadState(h, p); return 1;
}
struct raw raw3(long nr, long a, long b, long c)
{
    if (nr == 5) {
        assert(!strcmp((const char *)a, "/dev/hid") && b == O_RDONLY && c == 0);
        if (!strcmp(mode, "nohid")) return (struct raw){ 13, 1 };
        return (struct raw){ 23, 0 };
    }
    assert(a == 23);
    if (nr == 6) return (struct raw){ 0, 0 };
    if (nr == 54) {
        assert(b == 0x8010480c);
        struct { uint32_t id, subtype; uintptr_t address; } *q = (void *)c;
        assert(q->id == 0 && q->subtype == 1);
        return (struct raw){ 19, 1 }; /* raw ENODEV; output stays filled */
    }
    wrong_calls++; abort();
}
static int firmware(void *p)
{
    uint32_t v = !strcmp(mode, "firmware") ? 0x12000000 : 0x11008001;
    memset(p, 0, 40); memcpy((unsigned char *)p + 36, &v, 4); return 0;
}
ps4abi_fn ps4abi_resolve(const char *s) { (void)s; return 0; }
ps4abi_fn ps4abi_call(const char *tag, const char *s)
{
    assert(!strcmp(tag, "s27_firmware") && !strcmp(s, "sceKernelGetSystemSwVersion"));
    return (ps4abi_fn)firmware;
}
void ps4abi_record(const char *tag, const char *fmt, ...)
{
    va_list ap; va_start(ap, fmt); printf("<118>sce.%s ", tag); vprintf(fmt, ap); puts(""); va_end(ap);
}
int ps4abi_host_log_ok(void) { return 1; }
int ps4abi_host_flush(void) { return 1; }
void ps4abi_host_incomplete(const char *why) { (void)why; }
int ps4abi_host_arm(ps4abi_u64 n) { (void)n; return 1; }
int ps4abi_host_open(void) { return 1; }
int ps4abi_host_run(const struct experiment *e) { e->main(); return !failed; }
int ps4abi_host_finish(int n)
{
    finished = 1;
    if (!strcmp(mode, "finalize_fsync") || !strcmp(mode, "finalize_close")) return 0;
    if (n) puts("<118>run.end s27_pad_probe");
    return n;
}
int main(int argc, char **argv)
{
    assert(argc == 2); mode = argv[1];
    puts("<118>run.begin s27_pad_probe");
    puts("<118>stamp    commit synthetic   package IV0000-TMPS10060_00-OPS27PADPROBE000.pkg   title TMPS10060");
    puts("<118>stamp    firmware 11.00 (0x11008001), rc 0");
    if (!setjmp(idle)) title_main();
    assert(wrong_calls == 0 && pause_reads == 0);
    if (!strcmp(mode, "ok")) assert(!failed && pad_reads && terminations == 1);
    if (!strcmp(mode, "firmware") || !strcmp(mode, "screen") || !strcmp(mode, "init")) assert(failed && !calls);
    if (!strcmp(mode, "guard") || !strcmp(mode, "timeout")) assert(failed && terminations == 1);
    return 0;
}
