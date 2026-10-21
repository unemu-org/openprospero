/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * T1 (op-gf6.2): a differential experiment for Sony libraries other than libkernel. Every line
 * depends only on the code of libSceRtc and libSceLibcInternal 11.00 and on fixed inputs: no
 * service, no network, no current clock, no user, no time zone. The console's
 * /data/opexp.log and the VM's must be equal line for line (t1_sonylib.app.expected).
 *
 * The modules are reached the way a title reaches them: libSceRtc through libSceSysmodule
 * (sceSysmoduleLoadModuleInternal with libSceSysmodule 11.00's table id 0x80000020; a title on
 * 11.00 already has it loaded, so this only adds a reference), libSceLibcInternal as the process
 * already has it. Each module's handle is found by name in the process's module list (dynlib
 * 592 and 608), and every function is looked up with sceKernelDlsym on that handle, so the code
 * measured is the named module's and never the libc.prx of the title's sce_module. A path load
 * (sceKernelLoadStartModule("/system/common/lib/...")) is not used: on the console a title gets
 * 0x80020002 for it (2026-10-21). Module handles and addresses are not printed: they are not the
 * library's result.
 *
 *  R  libSceRtc: leap years, days in a month, day of the week, date <-> tick, validity checks,
 *     RFC 3339 / RFC 2822 formatting with fixed offsets, RFC 3339 parsing, tick arithmetic,
 *     time_t conversion and tick comparison.
 *  L  libSceLibcInternal: snprintf with %f %e %g %a and edge values, truncation, integer flags;
 *     strtod/strtof/strtol on tricky inputs (the double's bits are printed in hex); qsort and
 *     bsearch on distinct keys; strftime of a fixed struct tm in the C locale (no %Z/%z);
 *     sscanf. %n and %t are left out of strftime: a newline or tab would split the log line.
 *
 * Signatures are this experiment's claim (ps4abi.h): SceRtcDateTime is six u16 and a u32
 * microsecond, SceRtcTick a u64 of microseconds since 0001-01-01.
 * Expected output: tests/experiments/t1_sonylib.app.expected (PS4 11.00 console record, 2026-10-21).
 */
#include "dynlib_common.h"

#define T1_MAX_MODULES 128
#define T1_SYSMODULE_RTC 0x80000020u /* libSceSysmodule 11.00 table entry for libSceRtc */

typedef long long t1_i64;
typedef unsigned long long t1_u64;

struct t1_dt {
    unsigned short year, month, day, hour, minute, second;
    unsigned int microsecond;
};

typedef int (*t1_dlsym_fn)(int, const char *, void **);

static t1_dlsym_fn t1_dlsym;

static void *t1_sym(int handle, const char *tag, const char *name)
{
    void *address = 0;
    int rc = t1_dlsym(handle, name, &address);
    if (rc != 0 || address == 0)
        ps4abi_record(tag, "%s unresolved rc 0x%08x", name, (unsigned)rc);
    return address;
}

/* 608's name is the file name on the console ("libSceRtc.sprx", m2_unresolved.app.expected);
 * the VM gives the module name ("libSceRtc") as of 2026-10-21. Either names the module; the
 * printed line is the same. */
static int t1_names(const char *got, const char *file)
{
    while (*got && *got == *file) {
        got++;
        file++;
    }
    return *got == 0 && (*file == 0 || (file[0] == '.' && file[1] == 's' && file[2] == 'p' &&
                                         file[3] == 'r' && file[4] == 'x' && file[5] == 0));
}

/* The handle of the loaded module whose 608 name is `name`, or -1. */
static int t1_find(const char *tag, const char *name)
{
    static struct s04_info_ex info;
    int handles[T1_MAX_MODULES];
    ps4abi_u64 count = 0, i;
    int failed;
    long rc = s04_sys4(592, (long)handles, T1_MAX_MODULES, (long)&count, 0, &failed);
    if (failed || rc || count > T1_MAX_MODULES) {
        ps4abi_record(tag, "module list rc %ld failed %d", rc, failed);
        return -1;
    }
    for (i = 0; i < count; i++) {
        s04_zero(&info, sizeof info);
        info.size = sizeof info;
        rc = s04_sys4(608, handles[i], 1, (long)&info, 0, &failed);
        if (!failed && rc == 0 && t1_names(info.name, name)) {
            ps4abi_record(tag, "module %s loaded", name);
            return handles[i];
        }
    }
    ps4abi_record(tag, "module %s not loaded", name);
    return -1;
}

static void t1_dt_set(struct t1_dt *d, int y, int mo, int da, int h, int mi, int s, unsigned us)
{
    d->year = (unsigned short)y;
    d->month = (unsigned short)mo;
    d->day = (unsigned short)da;
    d->hour = (unsigned short)h;
    d->minute = (unsigned short)mi;
    d->second = (unsigned short)s;
    d->microsecond = us;
}

static void t1_fill(char *buf, int n)
{
    int i;
    for (i = 0; i < n - 1; i++)
        buf[i] = '#';
    buf[n - 1] = 0;
}

static void t1_rtc(int h)
{
    int (*is_leap)(int) = (int (*)(int))t1_sym(h, "rtc", "sceRtcIsLeapYear");
    int (*days_in)(int, int) = (int (*)(int, int))t1_sym(h, "rtc", "sceRtcGetDaysInMonth");
    int (*dow)(int, int, int) = (int (*)(int, int, int))t1_sym(h, "rtc", "sceRtcGetDayOfWeek");
    int (*get_tick)(const struct t1_dt *, t1_u64 *) =
        (int (*)(const struct t1_dt *, t1_u64 *))t1_sym(h, "rtc", "sceRtcGetTick");
    int (*set_tick)(struct t1_dt *, const t1_u64 *) =
        (int (*)(struct t1_dt *, const t1_u64 *))t1_sym(h, "rtc", "sceRtcSetTick");
    int (*check)(const struct t1_dt *) =
        (int (*)(const struct t1_dt *))t1_sym(h, "rtc", "sceRtcCheckValid");
    int (*f3339)(char *, const t1_u64 *, int) =
        (int (*)(char *, const t1_u64 *, int))t1_sym(h, "rtc", "sceRtcFormatRFC3339");
    int (*f2822)(char *, const t1_u64 *, int) =
        (int (*)(char *, const t1_u64 *, int))t1_sym(h, "rtc", "sceRtcFormatRFC2822");
    int (*p3339)(t1_u64 *, const char *) =
        (int (*)(t1_u64 *, const char *))t1_sym(h, "rtc", "sceRtcParseRFC3339");
    int (*add_months)(t1_u64 *, const t1_u64 *, int) =
        (int (*)(t1_u64 *, const t1_u64 *, int))t1_sym(h, "rtc", "sceRtcTickAddMonths");
    int (*add_days)(t1_u64 *, const t1_u64 *, int) =
        (int (*)(t1_u64 *, const t1_u64 *, int))t1_sym(h, "rtc", "sceRtcTickAddDays");
    int (*set_time_t)(struct t1_dt *, t1_i64) =
        (int (*)(struct t1_dt *, t1_i64))t1_sym(h, "rtc", "sceRtcSetTime_t");
    int (*get_time_t)(const struct t1_dt *, t1_i64 *) =
        (int (*)(const struct t1_dt *, t1_i64 *))t1_sym(h, "rtc", "sceRtcGetTime_t");
    int (*compare)(const t1_u64 *, const t1_u64 *) =
        (int (*)(const t1_u64 *, const t1_u64 *))t1_sym(h, "rtc", "sceRtcCompareTick");
    static const char *const parse_in[] = {
        "2024-02-29T12:34:56.789+05:30", "1970-01-01T00:00:00Z", "2024-13-01T00:00:00Z",
    };
    struct t1_dt d, e;
    t1_u64 t = 0, u = 0, v = 0;
    t1_i64 tt = 0;
    char buf[80];
    int rc, i;

    if (is_leap)
        ps4abi_record("rtc", "R1 leap 1900 %d 2000 %d 2023 %d 2024 %d 2100 %d", is_leap(1900),
                      is_leap(2000), is_leap(2023), is_leap(2024), is_leap(2100));
    if (days_in)
        ps4abi_record("rtc", "R2 days 2024-02 %d 2023-02 %d 1900-02 %d 2000-02 %d 2024-04 %d "
                      "2024-13 0x%08x", days_in(2024, 2), days_in(2023, 2), days_in(1900, 2),
                      days_in(2000, 2), days_in(2024, 4), (unsigned)days_in(2024, 13));
    if (dow)
        ps4abi_record("rtc", "R3 dow 0001-01-01 %d 1970-01-01 %d 2000-01-01 %d 2024-02-29 %d "
                      "9999-12-31 %d", dow(1, 1, 1), dow(1970, 1, 1), dow(2000, 1, 1),
                      dow(2024, 2, 29), dow(9999, 12, 31));
    if (get_tick) {
        t1_dt_set(&d, 2024, 2, 29, 12, 34, 56, 789012);
        rc = get_tick(&d, &t);
        ps4abi_record("rtc", "R4 tick 2024-02-29T12:34:56.789012 rc 0x%08x tick %lu", (unsigned)rc,
                      (ps4abi_u64)t);
        t1_dt_set(&d, 1970, 1, 1, 0, 0, 0, 0);
        rc = get_tick(&d, &u);
        ps4abi_record("rtc", "R4 tick 1970-01-01 rc 0x%08x tick %lu", (unsigned)rc, (ps4abi_u64)u);
    }
    if (set_tick) {
        for (i = 0; i < 2; i++) {
            v = i == 0 ? 0 : 315537897599999999ull;
            d.year = d.month = d.day = d.hour = d.minute = d.second = 0xffff;
            d.microsecond = 0xffffffffu;
            rc = set_tick(&d, &v);
            ps4abi_record("rtc", "R5 settick %lu rc 0x%08x %u-%u-%u %u:%u:%u.%u", (ps4abi_u64)v,
                          (unsigned)rc, d.year, d.month, d.day, d.hour, d.minute, d.second,
                          d.microsecond);
        }
    }
    if (check) {
        t1_dt_set(&d, 2023, 2, 29, 0, 0, 0, 0);
        t1_dt_set(&e, 2024, 2, 29, 23, 59, 59, 999999);
        rc = check(&d);
        ps4abi_record("rtc", "R6 valid 2023-02-29 0x%08x 2024-02-29 0x%08x", (unsigned)rc,
                      (unsigned)check(&e));
        t1_dt_set(&d, 2024, 1, 1, 24, 0, 0, 0);
        t1_dt_set(&e, 2024, 1, 1, 0, 0, 0, 1000000);
        rc = check(&d);
        ps4abi_record("rtc", "R6 valid hour24 0x%08x us1000000 0x%08x", (unsigned)rc,
                      (unsigned)check(&e));
    }
    if (f3339) {
        static const int offs[] = { 0, 330, -480 };
        for (i = 0; i < 3; i++) {
            t1_fill(buf, sizeof buf);
            rc = f3339(buf, &t, offs[i]);
            ps4abi_record("rtc", "R7 rfc3339 off %d rc 0x%08x '%s'", offs[i], (unsigned)rc, buf);
        }
    }
    if (f2822) {
        static const int offs[] = { 0, 60, -570 };
        for (i = 0; i < 3; i++) {
            t1_fill(buf, sizeof buf);
            rc = f2822(buf, &t, offs[i]);
            ps4abi_record("rtc", "R8 rfc2822 off %d rc 0x%08x '%s'", offs[i], (unsigned)rc, buf);
        }
    }
    if (p3339) {
        for (i = 0; i < 3; i++) {
            v = 0x5a5a5a5a5a5a5a5aull;
            rc = p3339(&v, parse_in[i]);
            ps4abi_record("rtc", "R9 parse '%s' rc 0x%08x tick %lu", parse_in[i], (unsigned)rc,
                          (ps4abi_u64)v);
        }
    }
    if (get_tick && set_tick && add_months && add_days) {
        t1_dt_set(&d, 2024, 1, 31, 10, 0, 0, 0);
        get_tick(&d, &u);
        rc = add_months(&v, &u, 1);
        set_tick(&e, &v);
        ps4abi_record("rtc", "R10 2024-01-31 +1 month rc 0x%08x %u-%u-%u", (unsigned)rc,
                      e.year, e.month, e.day);
        rc = add_months(&v, &u, -13);
        set_tick(&e, &v);
        ps4abi_record("rtc", "R10 2024-01-31 -13 months rc 0x%08x %u-%u-%u", (unsigned)rc,
                      e.year, e.month, e.day);
        t1_dt_set(&d, 2000, 3, 1, 0, 0, 0, 0);
        get_tick(&d, &u);
        rc = add_days(&v, &u, -1);
        set_tick(&e, &v);
        ps4abi_record("rtc", "R10 2000-03-01 -1 day rc 0x%08x %u-%u-%u", (unsigned)rc, e.year,
                      e.month, e.day);
    }
    if (set_time_t && get_time_t) {
        rc = set_time_t(&d, 2147483647ll);
        ps4abi_record("rtc", "R11 time_t 2147483647 rc 0x%08x %u-%u-%u %u:%u:%u", (unsigned)rc,
                      d.year, d.month, d.day, d.hour, d.minute, d.second);
        t1_dt_set(&d, 2024, 2, 29, 12, 34, 56, 0);
        tt = -1;
        rc = get_time_t(&d, &tt);
        ps4abi_record("rtc", "R11 get time_t 2024-02-29T12:34:56 rc 0x%08x %ld", (unsigned)rc,
                      (long)tt);
    }
    if (compare) {
        u = 1;
        v = 2;
        ps4abi_record("rtc", "R12 compare 1,2 %d 2,1 %d 2,2 %d", compare(&u, &v), compare(&v, &u),
                      compare(&v, &v));
    }
}

static int t1_cmp_int(const void *a, const void *b)
{
    int x = *(const int *)a, y = *(const int *)b;
    return x < y ? -1 : x > y;
}

static ps4abi_u64 t1_bits(double x)
{
    union { double d; ps4abi_u64 u; } b;
    b.d = x;
    return b.u;
}

static void t1_libc(int h)
{
    typedef int (*snprintf_fn)(char *, ps4abi_size, const char *, ...);
    snprintf_fn sn = (snprintf_fn)t1_sym(h, "libc", "snprintf");
    double (*sd)(const char *, char **) =
        (double (*)(const char *, char **))t1_sym(h, "libc", "strtod");
    float (*sf)(const char *, char **) = (float (*)(const char *, char **))t1_sym(h, "libc", "strtof");
    long (*sl)(const char *, char **, int) =
        (long (*)(const char *, char **, int))t1_sym(h, "libc", "strtol");
    void (*qs)(void *, ps4abi_size, ps4abi_size, int (*)(const void *, const void *)) =
        (void (*)(void *, ps4abi_size, ps4abi_size, int (*)(const void *, const void *)))
            t1_sym(h, "libc", "qsort");
    void *(*bs)(const void *, const void *, ps4abi_size, ps4abi_size,
                int (*)(const void *, const void *)) =
        (void *(*)(const void *, const void *, ps4abi_size, ps4abi_size,
                   int (*)(const void *, const void *)))t1_sym(h, "libc", "bsearch");
    ps4abi_size (*sft)(char *, ps4abi_size, const char *, const void *) =
        (ps4abi_size (*)(char *, ps4abi_size, const char *, const void *))
            t1_sym(h, "libc", "strftime");
    int (*ss)(const char *, const char *, ...) =
        (int (*)(const char *, const char *, ...))t1_sym(h, "libc", "sscanf");
    static const char *const sd_in[] = {
        "0.1", "2.2250738585072011e-308", "0x1p-1074", "1e-400", "1e400", "  -inf",
        "nan", "4.9406564584124654e-324xyz", "1.7976931348623157e308", "-0.0", "1e",
    };
    static const char *const sl_in[] = { "0777", "-0x80", "9223372036854775808", "  +12abc" };
    char buf[512];
    char *end;
    int rc, i;

    if (sn) {
        rc = sn(buf, sizeof buf, "%f|%e|%g|%a|%.17g", 1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0,
                1.0 / 3.0);
        ps4abi_record("libc", "L1 snprintf third rc %d '%s'", rc, buf);
        rc = sn(buf, sizeof buf, "%.0f %.0f %.0f %.1f %.2f %.3e %g %g %g", 0.5, 1.5, 2.5, 0.25,
                1.005, 12345.6789, 1e-5, 123456789.0, 0.0001);
        ps4abi_record("libc", "L2 snprintf rounding rc %d '%s'", rc, buf);
        rc = sn(buf, sizeof buf, "%f %F %e %g %f %g %+.3f % f", __builtin_inf(), -__builtin_inf(),
                __builtin_inf(), __builtin_nan(""), __builtin_nan(""), -0.0, -0.0, 0.0);
        ps4abi_record("libc", "L3 snprintf inf nan zero rc %d '%s'", rc, buf);
        rc = sn(buf, sizeof buf, "%.17g %.17g %.17g %a %a", 0x1.fffffffffffffp+1023,
                0x1p-1022, 0x1p-1074, 0x1p-1074, 0x1.fffffffffffffp+1023);
        ps4abi_record("libc", "L4 snprintf limits rc %d '%s'", rc, buf);
        rc = sn(buf, sizeof buf, "%.30f", 0.1);
        ps4abi_record("libc", "L5 snprintf %%.30f 0.1 rc %d '%s'", rc, buf);
        rc = sn(buf, sizeof buf, "%lld|%llx|%#o|%+d|% d|%05d|%-5d|%.3s|%5.1s|%c|%%|%#x|%lu",
                -9223372036854775807ll - 1, 0xdeadbeefcafebabeull, 8, 7, 7, -42, 42, "abcdef",
                "xyz", 'Q', 0, 18446744073709551615ul);
        ps4abi_record("libc", "L6 snprintf ints rc %d '%s'", rc, buf);
        t1_fill(buf, 8);
        rc = sn(buf, 4, "abcdef%d", 12345);
        ps4abi_record("libc", "L7 snprintf truncate n 4 rc %d '%s'", rc, buf);
    }
    if (sd) {
        for (i = 0; i < (int)(sizeof sd_in / sizeof sd_in[0]); i++) {
            double x = sd(sd_in[i], &end);
            ps4abi_record("libc", "L8 strtod '%s' bits %016lx end +%d", sd_in[i], t1_bits(x),
                          (int)(end - sd_in[i]));
        }
    }
    if (sf) {
        union { float f; unsigned u; } a, b;
        a.f = sf("3.4028235e38", 0);
        b.f = sf("1e-46", 0);
        ps4abi_record("libc", "L9 strtof 3.4028235e38 bits %08x 1e-46 bits %08x", a.u, b.u);
    }
    if (sl) {
        for (i = 0; i < (int)(sizeof sl_in / sizeof sl_in[0]); i++) {
            long x = sl(sl_in[i], &end, 0);
            ps4abi_record("libc", "L10 strtol '%s' base 0 %ld end +%d", sl_in[i], x,
                          (int)(end - sl_in[i]));
        }
    }
    if (qs && bs && sn) {
        int a[16] = { 42, -7, 1000, 3, 0, -2147483647 - 1, 99, 17, 2147483647, 5, -100, 64, 1, 8,
                      -1, 23 };
        static const int keys[] = { 17, 4, -2147483647 - 1 };
        int n = 0;
        qs(a, 16, sizeof a[0], t1_cmp_int);
        for (i = 0; i < 16; i++)
            n += sn(buf + n, sizeof buf - (ps4abi_size)n, "%s%d", i ? "," : "", a[i]);
        ps4abi_record("libc", "L11 qsort %s", buf);
        for (i = 0; i < 3; i++) {
            const int *p = (const int *)bs(&keys[i], a, 16, sizeof a[0], t1_cmp_int);
            ps4abi_record("libc", "L12 bsearch %d index %d", keys[i], p ? (int)(p - a) : -1);
        }
    }
    if (sft) {
        /* struct tm as nine ints, then FreeBSD's tm_gmtoff and tm_zone; zeroed spare room. */
        int tm[16] = { 0 };
        ps4abi_size n;
        tm[0] = 9;    /* sec */
        tm[1] = 5;    /* min */
        tm[2] = 13;   /* hour */
        tm[3] = 29;   /* mday */
        tm[4] = 1;    /* mon (February) */
        tm[5] = 124;  /* year 2024 */
        tm[6] = 4;    /* wday (Thursday) */
        tm[7] = 59;   /* yday */
        tm[8] = 0;    /* isdst */
        n = sft(buf, sizeof buf, "%Y-%m-%d %H:%M:%S|%a %A %b %B|%j %U %W %w %u|%y %C %e %I %p", tm);
        ps4abi_record("libc", "L13 strftime n %lu '%s'", n, buf);
        n = sft(buf, sizeof buf, "%c|%x|%X|%D|%T|%R|%V %G %g|%%", tm);
        ps4abi_record("libc", "L14 strftime n %lu '%s'", n, buf);
        t1_fill(buf, 8);
        n = sft(buf, 5, "%Y-%m", tm);
        ps4abi_record("libc", "L15 strftime too small n %lu", n);
    }
    if (ss) {
        int x = 0, y = 0;
        double z = 0;
        char word[8] = "";
        rc = ss("  -12 0x1f abcdefghij 6.25e-1", "%d %x %7s %*s %lf", &x, &y, word, &z);
        ps4abi_record("libc", "L16 sscanf rc %d x %d y %d word '%s' z bits %016lx", rc, x, y, word,
                      t1_bits(z));
    }
}

void ps4abi_main(void)
{
    int (*load_internal)(unsigned) =
        (int (*)(unsigned))ps4abi_resolve("sceSysmoduleLoadModuleInternal");
    int rtc, libc;

    t1_dlsym = (t1_dlsym_fn)ps4abi_resolve("sceKernelDlsym");
    if (t1_dlsym == 0) {
        ps4abi_record("t1", "sceKernelDlsym did not resolve");
        return;
    }
    if (load_internal)
        ps4abi_record("rtc", "sceSysmoduleLoadModuleInternal 0x%x rc 0x%08x", T1_SYSMODULE_RTC,
                      (unsigned)load_internal(T1_SYSMODULE_RTC));
    else
        ps4abi_record("rtc", "sceSysmoduleLoadModuleInternal did not resolve");
    rtc = t1_find("rtc", "libSceRtc.sprx");
    if (rtc >= 0)
        t1_rtc(rtc);
    libc = t1_find("libc", "libSceLibcInternal.sprx");
    if (libc >= 0)
        t1_libc(libc);
}
