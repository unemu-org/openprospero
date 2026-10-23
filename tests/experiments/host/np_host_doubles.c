/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * Synthetic process snapshots only. No console or firmware input.
 */
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define T2_NP_HOST_TEST
static long np_sys6(long, long, long, long, long, long, long, int *);
#include "../t2_np_host.c"

static unsigned char scratch[NP_MAP_SIZE];
static const char *scenario;
static unsigned queries, maps, releases;

static int is(const char *name) { return !strcmp(scenario, name); }
static void require(int condition) { if (!condition) abort(); }

static void record(unsigned char *p, unsigned pid, const char *name, long sec, long usec)
{
    unsigned size = NP_KINFO_SIZE;
    memset(p, 0, NP_KINFO_SIZE);
    memcpy(p, &size, 4);
    memcpy(p + NP_PID, &pid, 4);
    memcpy(p + NP_START, &sec, 8);
    memcpy(p + NP_START + 8, &usec, 8);
    require(strlen(name) < NP_COMM_SIZE);
    memcpy(p + NP_COMM, name, strlen(name) + 1);
    /* Sensitive synthetic bytes: neither summary nor private output may dump
     * these unused parts of kinfo_proc (credentials, pointers, login, etc.). */
    memcpy(p + 0x20, "SECRET_ACCOUNT", 14);
}

static long np_sys6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    *cf = 0;
    switch (nr) {
    case 20:
        require(!a && !b && !c && !d && !e && !f);
        if (is("getpid_fail")) { *cf = 1; return 1; }
        return 99;
    case 477:
        require(!a && b == NP_MAP_SIZE && c == 3 && d == 0x1002 && e == -1 && !f);
        maps++;
        if (is("mmap_fail")) { *cf = 1; return 12; }
        return (long)scratch;
    case 73:
        require(a == (long)scratch && b == NP_MAP_SIZE && !c && !d && !e && !f);
        releases++;
        return 0;
    case 202: {
        const int *mib = (const int *)a;
        unsigned char *out = (unsigned char *)c;
        unsigned long *len = (unsigned long *)d;
        require(b == 4 && mib[0] == 1 && mib[1] == 14 && !e && !f);
        require(c == (long)(scratch + NP_GUARD) && *len == NP_CAP);
        queries++;
        if (queries == 1) {
            require(mib[2] == 1 && mib[3] == 99);
            record(out, 99, "GoldHENLoader", 500, 0);
            *len = NP_KINFO_SIZE;
            if (is("self_denied")) { *cf = 1; return 1; }
            if (is("self_short")) --*len;
            if (is("self_stride")) out[0] = 1;
            if (is("self_pid")) out[NP_PID] = 98;
            return 0;
        }
        require(queries == 2 && mib[2] == 8 && mib[3] == 0);
        record(out, 42, "SceSysCore.elf", 100, 999999);
        record(out + NP_KINFO_SIZE, 43, "SceShellCore.elf", 101, 1);
        record(out + 2 * NP_KINFO_SIZE, 99, "GoldHENLoader", 500, 0);
        record(out + 3 * NP_KINFO_SIZE, 44, "SceNpService", 101, 0);
        record(out + 4 * NP_KINFO_SIZE, 45, "SceOther.elf", 101, 1);
        *len = 5 * NP_KINFO_SIZE;
        if (is("denied")) { *cf = 1; return 1; }
        if (is("partial")) { *cf = 1; return 12; }
        if (is("oversized")) *len = NP_CAP + 1;
        if (is("truncated")) --*len;
        if (is("empty")) *len = 0;
        if (is("guard")) scratch[NP_GUARD + NP_CAP] = 0;
        if (is("stride")) memset(out + NP_KINFO_SIZE, 0, 4);
        if (is("pid_reuse")) out[2 * NP_KINFO_SIZE + NP_START] ^= 1;
        if (is("self_name")) out[2 * NP_KINFO_SIZE + NP_COMM] = 'X';
        if (is("self_absent")) *len = 2 * NP_KINFO_SIZE;
        if (is("duplicate_pid")) memcpy(out + NP_KINFO_SIZE + NP_PID, out + NP_PID, 4);
        if (is("shell_absent")) out[NP_KINFO_SIZE + NP_COMM] = 'X';
        if (is("shell_duplicate")) record(out + 4 * NP_KINFO_SIZE, 45, "SceShellCore.elf", 102, 0);
        if (is("redacted_time")) memset(out + NP_KINFO_SIZE + NP_START, 0, 16);
        if (is("invalid_usec")) {
            long usec = 1000000;
            memcpy(out + NP_KINFO_SIZE + NP_START + 8, &usec, 8);
        }
        if (is("bad_name")) memcpy(out + NP_COMM, "bad\nname", 9);
        if (is("unterminated")) memset(out + NP_COMM, 'X', NP_COMM_SIZE);
        return 0;
    }
    default:
        /* In particular: no IPMI, named-object, service, debug or write calls. */
        abort();
    }
}

void ps4abi_record(const char *tag, const char *fmt, ...)
{
    va_list ap;
    printf("sce.%s ", tag);
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    putchar('\n');
}

int main(int argc, char **argv)
{
    require(argc == 2);
    scenario = argv[1];
    ps4abi_main();
    require(queries <= 2 && maps <= 1 && releases <= 1);
    require(releases == (maps && !is("mmap_fail")));
    return 0;
}
