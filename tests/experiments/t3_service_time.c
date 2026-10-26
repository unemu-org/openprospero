/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * BUILD ONLY. Pure conversions of stack/literal times; no clock/timezone setters.
 * READ libkernel_sys +15d40/+15e00, libc +c364/+c37f and Rtc +531/+5e7.
 * Candidate raw output layouts from the wrappers/consumers, not retail results:
 * 638(utc64, local64*, info16*, dst32*)
 * 639(local64, isdst32, utc64*, info16*, dst32*)
 * Public wrappers may fall back to gettimeofday(NULL,tz) after a syscall error.
 * ps4-abi table
 */
#include "t3_service_probe.h"

struct timeinfo { Q pre; unsigned char bytes[32]; Q post; };
static void query(long nr, long seconds, int isdst, unsigned mode)
{
    struct scalar converted = scalar(), dst = scalar();
    struct timeinfo info;
    info.pre = info.post = GUARD;
    fill(info.bytes, 0xa5, sizeof info.bytes);
    void *cp = mode == 1 || mode == 4 ? 0 : &converted.value;
    void *ip = mode == 2 || mode == 4 ? 0 : info.bytes;
    void *dp = mode == 3 || mode == 4 ? 0 : &dst.value;
    long rc; int carry = -1;
    if (mode < 5) {
        struct answer r = nr == 638 ?
            raw6(nr, seconds, (long)cp, (long)ip, (long)dp, 0, 0) :
            raw6(nr, seconds, isdst, (long)cp, (long)ip, (long)dp, 0);
        rc = r.value; carry = r.carry;
    } else if (nr == 638) {
        int (*get)(long, void *, void *, void *) =
            (int (*)(long, void *, void *, void *))ps4abi_resolve("sceKernelConvertUtcToLocaltime");
        if (!get) { ps4abi_record("svc", "638 wrapper unavailable"); return; }
        rc = get(seconds, cp, ip, dp);
    } else {
        int (*get)(long, int, void *, void *, void *) =
            (int (*)(long, int, void *, void *, void *))ps4abi_resolve("sceKernelConvertLocaltimeToUtc");
        if (!get) { ps4abi_record("svc", "639 wrapper unavailable"); return; }
        rc = get(seconds, isdst, cp, ip, dp);
    }
    ps4abi_record("svc", "%ld seconds %ld isdst %d mode %u rc %ld carry %d guards %d converted %lx dst %lx",
                  nr, seconds, isdst, mode, rc, carry,
                  intact(&converted) && intact(&dst) && info.pre == GUARD && info.post == GUARD,
                  converted.value, dst.value);
    ps4abi_record("svc", "%ld info words %lx %lx tail %lx %lx", nr,
                  word(info.bytes), word(info.bytes+8), word(info.bytes+16), word(info.bytes+24));
}
void ps4abi_main(void)
{
    for (unsigned i = 0; i < 6; ++i) {
        long seconds;
        switch (i) {
        case 0: seconds = 0; break;
        case 1: seconds = 1; break;
        case 2: seconds = -1; break;
        case 3: seconds = 1704067200; break;
        case 4: seconds = 1711846800; break;
        default: seconds = 1720051200; break;
        }
        query(638, seconds, -1, 0);
        query(638, seconds, -1, 5);
        query(639, seconds, -1, 0);
        query(639, seconds, -1, 5);
    }
    for (unsigned mode = 1; mode <= 4; ++mode) {
        query(638, 0, -1, mode);
        query(639, 0, -1, mode);
    }
    for (int isdst = 0; isdst <= 1; ++isdst) {
        query(639, 1704067200, isdst, 0);
        query(639, 1720051200, isdst, 0);
    }
    ps4abi_record("svc", "638/639 complete");
}
