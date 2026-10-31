/* SPDX-License-Identifier: BSD-2-Clause
 * op-hdt.8: raw registry policy and persistent overlay checks in the Sony jail.
 * Expectations come solely from the owner-reviewed policy, never a console dump.
 */
#include "sce_test.h"
typedef unsigned int uint32_t;
typedef unsigned short uint16_t;
typedef u64 uint64_t;
#define __offsetof __builtin_offsetof
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>
#include "regmgr_user_fixture.h"
#include "regmgr_persist_fixture.h"
static int fails;

static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n"); fails += !ok;
}

static void fill(unsigned char *p, unsigned n)
{
    for (unsigned i = 0; i < n; i++) p[i] = 0xa5;
}

static int same(const unsigned char *a, const unsigned char *b, unsigned n)
{
    for (unsigned i = 0; i < n; i++) if (a[i] != b[i]) return 0;
    return 1;
}

static int untouched(const unsigned char *p, unsigned n)
{
    for (unsigned i = 0; i < n; i++) if (p[i] != 0xa5) return 0;
    return 1;
}

static int call(int op, uint32_t id, void *buf, u64 len, uint32_t want)
{
    uint32_t result[3] = {0x13579bdf, 0x5a5aa55a, 0x2468ace0};
    int f;
    i64 r = sc6(532, op, id, (i64)&result[1], (i64)buf, len, 0, &f);
    return !f && r == 0 && result[1] == want && result[0] == 0x13579bdf && result[2] == 0x2468ace0;
}

static unsigned user_call(void *ctx, unsigned op, unsigned id, void *value, unsigned long size)
{
    uint32_t result[3] = {0x13579bdf, 0x5a5aa55a, 0x2468ace0};
    int cf;
    (void)ctx;
    i64 rc = sc6(532, op, id, (i64)&result[1], (i64)value, size, 0, &cf);
    return cf || rc || result[0] != 0x13579bdf || result[2] != 0x2468ace0 ?
        0xffffffffU : result[1];
}

int main(long *ap)
{
    int argc = (int)ap[0];
    char **argv = (char **)(ap + 1);
    if (argc == 2 && (argv[1][0] == 's' || argv[1][0] == 'v')) {
        int ok = regpersist_fixture(user_call, 0, argv[1][0] == 's');
        out(ok ? "registry persistence fixture PASS\n" : "registry persistence fixture FAIL\n");
        return !ok;
    }
    if (argc == 2 && (argv[1][0] == 'n' || argv[1][0] == 'e')) {
        uint32_t status = 0x5a5a5a5a;
        int cf;
        i64 rc = sc6(532, 0x11, 0, (i64)&status, 0, 0, 0, &cf);
        /* Native FreeBSD EAGAIN=35: readiness must not publish success. */
        return !(cf && rc == (argv[1][0] == 'n' ? 35 : 5) && status == 0x5a5a5a5a);
    }
    struct reguser_snapshot snapshot;
    unsigned char buf[SCE_REGMGR_MAX_SIZE + 32];
    uint32_t saved[SCE_REGMGR_OVERLAY_KEYS] = {0};
    check(call(0x11, 0, 0, 0, 0) && call(0x11, 0, 0, 0, 0),
          "532 IsInitOK reports loaded registry store through result word");
    int ok = 1;
    for (unsigned i = 0; i < SCE_REGMGR_OVERLAY_KEYS; i++)
        ok &= call(2, sce_regmgr_overlay_ids[i], &saved[i], 4, 0);
    ok &= reguser_save(user_call, 0, &snapshot);
    check(ok, "532 snapshot all available currents before VM-only registry checks");
    if (!ok) return 1;
    for (unsigned i = 0; i < SCE_REGMGR_NPOLICIES; i++) {
        const struct sce_regmgr_policy *p = &sce_regmgr_policies[i];
        for (int initial = 0; initial < 2; initial++) {
            fill(buf, sizeof buf);
            const unsigned char *expected = reguser_expected(&snapshot, p, initial);
            ok &= call(initial ? 7 + p->type : 2 + 2 * p->type,
                       p->id, buf + 16, p->size, expected ? 0 : SCE_REGMGR_PRM_REGID);
            ok &= expected ? same(buf + 16, expected, p->size) : untouched(buf, sizeof buf);
            ok &= untouched(buf, 16) && untouched(buf + 16 + p->size, sizeof buf - 16 - p->size);
        }
    }
    check(ok, "532 immutable initials and baseline or existing persistent currents with guards");
    ok = 1;
    for (unsigned i = 0; i < SCE_REGMGR_OVERLAY_KEYS; i++) {
        uint32_t id = sce_regmgr_overlay_ids[i], value = 0x12345678U + i, initial = 0;
        const struct sce_regmgr_policy *p = 0;
        for (unsigned j = 0; j < SCE_REGMGR_NPOLICIES; j++)
            if (sce_regmgr_policies[j].id == id) p = &sce_regmgr_policies[j];
        ok &= p && p->type == 0 && p->size == 4;
        ok &= call(1, id, &value, 4, 0);
        fill(buf, sizeof buf);
        ok &= call(2, id, buf + 16, 4, 0) && same(buf + 16, (unsigned char *)&value, 4);
        ok &= untouched(buf, 16) && untouched(buf + 20, sizeof buf - 20);
        ok &= call(7, id, &initial, 4, 0) && p && same((unsigned char *)&initial, p->initial, 4);
        ok &= call(1, id, &saved[i], 4, 0); /* Restore the jail's pre-test current. */
    }
    check(ok, "532 seven persistent integer writes read back and preserve immutable initials");
    ok = 1;
    const unsigned lengths[] = {0, 3, 8};
    for (unsigned i = 0; i < 3; i++) {
        fill(buf, sizeof buf);
        ok &= call(2, 0x7802c801, buf, lengths[i], 0);
        for (unsigned j = 0; j < 4; j++) ok &= buf[j] == 0;
        ok &= untouched(buf + 4, sizeof buf - 4);
    }
    ok &= call(2, 0x7802c801, 0, 4, SCE_REGMGR_PARAM);
    check(ok, "532 measured integer length 0/3/8 and NULL result-channel behavior");
    fill(buf, sizeof buf);
    check(call(4, 0x19800000, buf, 1, SCE_REGMGR_PRM_SIZE) &&
          call(4, 0x19800000, buf, 16, SCE_REGMGR_PRM_SIZE) && untouched(buf, sizeof buf),
          "532 NP_env capacities 1/16 fail PRM_SIZE without changing output");
    struct { struct sce_regmgr_bytes_packet header; unsigned char data[17], guard[16]; } packet;
    packet.header = (struct sce_regmgr_bytes_packet){0x6b976df7f847ea43UL, 0, 0xa5a5a5a5, 17};
    fill(packet.data, 17); fill(packet.guard, 16);
    ok = call(4, 0x19800000, buf, 17, 0) && call(0x1b, 0, &packet, 41, 0);
    ok &= same(buf, packet.data, 17) && untouched(packet.guard, 16);
    ok &= packet.header.padding == 0xa5a5a5a5 && packet.header.capacity == 17 &&
          packet.header.token == 0x6b976df7f847ea43UL && packet.header.selector == 0;
    check(ok, "532 NonSys NP token equals numeric NP_env and preserves packet header");
    fill(buf, sizeof buf);
    ok = call(1, 0x02020000, buf, 4, SCE_REGMGR_NOTSUPPORTED);
    ok &= call(3, 0x19800000, buf, 17, SCE_REGMGR_NOTSUPPORTED) && untouched(buf, sizeof buf);
    for (unsigned i = 0; i < 16; i++) {
        uint32_t id = 0x07801234U + (i << 16);
        ok &= call(1, id, buf, 4, SCE_REGMGR_PRM_REGID) &&
            call(2, id, buf, 4, SCE_REGMGR_PRM_REGID) && untouched(buf, sizeof buf);
    }
    check(ok, "532 unapproved writes and unknown USER fields remain errors");
    check(reguser_exercise(user_call, 0, &snapshot),
          "532 two typed USER slots read back, retain initials, reject faults and restore currents");
    check(fails == 0, "Orbis persistent registry overlay");
    return fails != 0;
}
