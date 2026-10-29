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
#include <sys/mman.h>
#include "host.h"
static unsigned long fake_time = 1000000;
static int test_clock(clockid_t, struct timespec *);
static int test_usleep(useconds_t);
static int test_open(const char *, int, ...);
static ssize_t test_read(int, void *, size_t);
static int test_close(int);
static unsigned test_sleep(unsigned);
static void *test_mmap(void *, size_t, int, int, int, off_t);
#define main title_main
#define clock_gettime test_clock
#define usleep test_usleep
#define open test_open
#define read test_read
#define close test_close
#define sleep test_sleep
#define mmap test_mmap
#include "main.c"
#undef main
#undef mmap
static const char *mode;
static jmp_buf idle;
static int finished;
static unsigned calls, wrong_calls, pad_reads, pause_reads, terminations;
static int raw_owned, lib_owned, queue_owned, event_sent;
static void *test_mmap(void *p, size_t n, int prot, int flags, int fd, off_t off)
{
    if (!strcmp(mode, "allocation_error")) return MAP_FAILED;
    return mmap(p, n, prot, flags, fd, off);
}
static int test_clock(clockid_t id, struct timespec *t)
{
    (void)id; t->tv_sec = fake_time / 1000000; t->tv_nsec = (fake_time % 1000000) * 1000; return 0;
}
static int test_usleep(useconds_t n) { fake_time += n == 50000 ? 1000000 : n; return 0; }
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
int screen_open(void) { assert(!unsafe); return !strcmp(mode, "screen") ? -1 : 0; }
int screen_show(const char *p, const char *a, const char *d)
{
    assert(!unsafe);
    (void)d;
    if (!strcmp(p, "FINISHED")) {
        assert(finished);
        printf("TEST_UI %s\n", a);
    }
    return 0;
}
static unsigned test_sleep(unsigned n) { (void)n; longjmp(idle, 1); }
int sceSystemServiceHideSplashScreen(void) { assert(!unsafe); return 0; }
int sceUserServiceInitialize(void *p)
{
    assert(!unsafe); (void)p; return !strcmp(mode, "init") ? -1 : 0;
}
int sceUserServiceTerminate(void) { assert(!unsafe); terminations++; return 0; }
int sceUserServiceGetInitialUser(int32_t *p) { assert(!unsafe); *p = 0x12345678; return 0; }
int sceUserServiceGetLoginUserIdList(OrbisUserServiceLoginUserIdList *p)
{
    assert(!unsafe); memset(p, 0xff, sizeof *p); p->userId[0] = 0x12345678; return 0;
}
int sceUserServiceGetEvent(OrbisUserServiceEvent *p) { assert(!unsafe); (void)p; return (int)0x80960007; }
int scePadInit(void) { assert(!unsafe); calls++; return 0; }
int scePadOpen(int32_t id, int32_t type, int32_t index, void *param)
{
    assert(!unsafe && id == 0x12345678 && type == 0 && index == 0 && !param); calls++;
    lib_owned = strcmp(mode, "nohandle") && strcmp(phase, "detach");
    return lib_owned ? 17 : -1;
}
int scePadClose(int32_t h) { assert(!unsafe && h == 17 && lib_owned); lib_owned = 0; calls++; return 0; }
int scePadGetControllerInformation(int32_t h, OrbisPadInformation *p)
{
    assert(!unsafe && h == 17); memset(p, 0, sizeof *p); p->connected = strcmp(phase, "unplug") != 0;
    p->connectionType = 0; return 0;
}
int scePadReadState(int32_t h, OrbisPadData *p)
{
    assert(!unsafe && h == 17); calls++; pad_reads++;
    if (!strcmp(stage, "reader_pause")) pause_reads++;
    memset(p, 0, sizeof *p); p->connected = strcmp(phase, "unplug") != 0;
    p->timestamp = fake_time; p->count = 1;
    if (!strcmp(stage, "hold")) {
        if (!strcmp(phase, "cross") || !strcmp(phase, "reconnect_cross")) p->buttons = 0x4000;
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
static void corrupt(const char *target, unsigned char *p, size_t n)
{
    char expected[100]; snprintf(expected, sizeof expected, "guard_%s", target);
    if (!strcmp(mode, expected)) p[n] ^= 0xff;
}
struct raw raw3(long nr, long a, long b, long c)
{
    assert(!unsafe);
    if (nr == 5) {
        assert(c == 0);
        if (!strcmp((const char *)a, "/dev/hid")) {
            assert(b == O_RDONLY);
            if (!strcmp(mode, "nohid")) return (struct raw){ 13, 1 };
            return (struct raw){ 23, 0 };
        }
        assert(!strcmp((const char *)a, "/dev/mbus") && b == O_RDWR);
        return !strcmp(mode, "mbus_denied") ? (struct raw){13, 1} : (struct raw){24, 0};
    }
    assert(a == 23 || a == 24);
    if (nr == 6) { assert(a != 23 || !raw_owned); return (struct raw){ 0, 0 }; }
    assert(nr == 54);
    unsigned char *q = (void *)c;
    if (a == 24) {
        assert(b == 0xc0288c01 && get32(q, 8) == 0 && get32(q, 12) <= 1);
        for (unsigned i = 16; i < 40; ++i) assert(q[i] == 0);
        assert(get64(q, 0) == (get32(q, 12) ? 0x4567 : 0x2345));
        q[28] = 3; q[29] = 4; put32(q, 32, 0x054c0102);
        corrupt("mbus_info", q, 40);
        return (struct raw){0, 0};
    }
    if (b == 0x800c4802) {
        assert(get32(q, 0) == 3 && get32(q, 4) == UINT32_MAX && get32(q, 8) == 0 && !raw_owned);
        corrupt("register", q, 12);
        if (!strcmp(mode, "raw_handle_range")) return (struct raw){2147483648L, 0};
        if (!strcmp(mode, "noregister")) return (struct raw){19, 1};
        raw_owned = 1; return (struct raw){31, 0};
    }
    if (b == 0x80084803) {
        assert(get32(q, 0) == 3 && get32(q, 4) == 31 && raw_owned);
        raw_owned = 0; corrupt("unregister", q, 8); return (struct raw){0, 0};
    }
    if (b == 0x8030482e) {
        assert(raw_owned && get32(q, 0) == 31 && get32(q, 16) == 1);
        assert(!get32(q, 4) && !get32(q, 20) && !get32(q, 40) && !get32(q, 44));
        unsigned char *out = (void *)(uintptr_t)get64(q, 8);
        unsigned char *aout = (void *)(uintptr_t)get64(q, 24), *bout = (void *)(uintptr_t)get64(q, 32);
        assert(out != aout && out != bout && aout != bout);
        if (!strcmp(mode, "raw_error")) return (struct raw){19, 1};
        memset(out, 0, 168); out[167] = 0x89; out[10751] = 0x12;
        if (!strcmp(stage, "hold")) out[80] = 0x40;
        put32(aout, 0, 1); put32(bout, 0, 2);
        corrupt("samples", out, REPORT_BYTES); corrupt("scalar_a", aout, 4); corrupt("scalar_b", bout, 4); corrupt("sample_outer", q, 48);
        return (struct raw){1, 0};
    }
    unsigned char *out = (void *)(uintptr_t)get64(q, b == 0x8010480f ? 0 : 8);
    assert(get32(q, b == 0x8010480f ? 12 : 4) == 0);
    if (b == 0x80104801 || b == 0x80104823) {
        assert(logical_valid && get32(q, 0) == 0x2345);
        memset(out, 0, 80); out[22] = 3; out[23] = 4;
        corrupt(b == 0x80104801 ? "info" : "calibration", out, 512);
    } else if (b == 0x8010480e) {
        assert(lib_owned && get32(q, 0) == 17); memset(out, 0, 64); corrupt("controller_info", out, 64);
    } else if (b == 0x8010480f) {
        assert(get32(q, 8) == 3); memset(out, 0, 8); corrupt("idle", out, 8);
    } else { wrong_calls++; abort(); }
    if (!strcmp(mode, "ioctl_error")) return (struct raw){19, 1};
    return (struct raw){0, 0};
}
static int fake_mb_init(void) { assert(!unsafe); return !strcmp(mode, "mbus_init_error") ? -1 : 0; }
static int fake_pad_device(int h, void *p)
{
    assert(!unsafe && lib_owned && h == 17);
    put32(p, 0, !strcmp(mode, "sentinel") ? UINT32_MAX : 0x2345);
    corrupt("key", p, 4); return !strcmp(mode, "key_error") ? -1 : 0;
}
static int fake_convert2(uint64_t id, unsigned bus, void *p)
{
    assert(!unsafe && (id == 0x8877665544332211ULL || id == 0x8877665544332212ULL) && bus <= 1);
    put64(p, 0, !strcmp(mode, "conversion_sentinel") ? UINT64_MAX : bus ? 0x4567 : 0x2345);
    corrupt("convert2", p, 8); return !strcmp(mode, "conversion_error") ? -1 : 0;
}
static int fake_convert(uint64_t id, void *key, void *bus)
{
    assert(!unsafe && id == 0x8877665544332211ULL); put32(key, 0, 0x2345); put32(bus, 0, 0);
    corrupt("convert", key, 4); corrupt("convert_bus", bus, 4); return 0;
}
static int fake_info(uint64_t id, void *p, int n)
{
    assert(!unsafe && id == 0x8877665544332211ULL && n == 256);
    memset(p, 0, 256); put64(p, 0, id); corrupt("public_info", p, 256); return 0;
}
static int fake_enum(const void *cond, int start, void *p, int cap, void *count, void *aux, int stride)
{
    assert(!unsafe && start == 0 && cap == 16 && stride == 256);
    for (unsigned i = 0; i < 16; ++i) assert(((const unsigned char *)cond)[i] == 255);
    assert(get32(cond, 200) == UINT32_MAX);
    memset(p, 0, 256); put64(p, 0, 0x8877665544332211ULL);
    put32(count, 0, 1); put32(aux, 0, 1);
    corrupt("enumeration", p, 4096); corrupt("enum_count", count, 4); corrupt("enum_aux", aux, 4);
    corrupt("condition", (void *)cond, 256);
    if (!strcmp(mode, "enumeration_error")) return -1;
    if (!strcmp(mode, "enumeration_empty")) { put32(count, 0, 0); return 0; }
    if (!strcmp(mode, "enumeration_ambiguous")) {
        memset((char *)p+256, 0, 256); put64(p, 256, 0x8877665544332212ULL); put32(count, 0, 2); return 2;
    }
    return 1;
}
static struct callbacks fake_callbacks;
static int fake_create(unsigned mask, void *queue, int count, const void *cb, void *arg)
{
    assert(!unsafe && mask == 0x5fffff && !queue && count == 32 && !arg && !queue_owned);
    fake_callbacks = *(const struct callbacks *)cb;
    assert(!fake_callbacks.direct && fake_callbacks.ready);
    if (!strcmp(mode, "subscription_error")) return -1;
    if (!strcmp(mode, "subscription_range")) return 8;
    queue_owned = 1; return 2;
}
static int fake_destroy(int h) { assert(!unsafe && queue_owned && h == 2); queue_owned = 0; return 0; }
static int fake_receive(int h, void *p, int count, int blocking)
{
    assert(!unsafe && queue_owned && h == 2 && count == 1 && !blocking);
    if (!strcmp(mode, "receive_error")) return -1;
    if (event_sent++) return 0;
    fake_callbacks.ready(2, 0); memset(p, 0, 48); put64(p, 8, 0x8877665544332211ULL);
    corrupt("notification", p, 48); return 1;
}
static int firmware(void *p)
{
    assert(!unsafe);
    uint32_t v = !strcmp(mode, "firmware") ? 0x12000000 : 0x11008001;
    memset(p, 0, 40); memcpy((unsigned char *)p + 36, &v, 4); return 0;
}
ps4abi_fn ps4abi_resolve(const char *s)
{
    if (!strcmp(mode, "absent")) return 0;
    if (!strncmp(mode, "absent:", 7) && !strcmp(mode+7, s)) return 0;
    if (!strcmp(s, "sceMbusInit")) return (ps4abi_fn)fake_mb_init;
    if (!strcmp(s, "sceMbusGetDeviceInfoByCondition_")) return (ps4abi_fn)fake_enum;
    if (!strcmp(s, "sceMbusGetDeviceInfo_")) return (ps4abi_fn)fake_info;
    if (!strcmp(s, "sceMbusConvertToLocalDeviceId2")) return (ps4abi_fn)fake_convert2;
    if (!strcmp(s, "sceMbusConvertToLocalDeviceId")) return (ps4abi_fn)fake_convert;
    if (!strcmp(s, "sceMbusEventCreate_")) return (ps4abi_fn)fake_create;
    if (!strcmp(s, "sceMbusEventDestroy")) return (ps4abi_fn)fake_destroy;
    if (!strcmp(s, "sceMbusEventReceive")) return (ps4abi_fn)fake_receive;
    if (!strcmp(s, "scePadGetDeviceId")) return (ps4abi_fn)fake_pad_device;
    assert(0); return 0;
}
ps4abi_fn ps4abi_call(const char *tag, const char *s)
{
    assert(!strcmp(tag, "s27_firmware") && !strcmp(s, "sceKernelGetSystemSwVersion"));
    return (ps4abi_fn)firmware;
}
void ps4abi_record(const char *tag, const char *fmt, ...)
{
    char line[1024]; va_list ap; va_start(ap, fmt);
    int n = vsnprintf(line, sizeof line, fmt, ap); va_end(ap);
    assert(n >= 0 && n < (int)sizeof line);
    printf("<118>sce.%s %s\n", tag, line);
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
    if (!strcmp(mode, "guard") || !strncmp(mode, "guard_", 6)) {
        assert(failed && unsafe && finished);
        /* A later phase UI request must also stay away from VideoOut. */
        ui("FORBIDDEN AFTER UNSAFE", "");
    }
    if (!strcmp(mode, "timeout")) assert(failed && terminations == 1);
    return 0;
}
