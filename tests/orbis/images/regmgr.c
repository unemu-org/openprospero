/* SPDX-License-Identifier: BSD-2-Clause
 * op-mol.26: raw registry read/status/capacity checks inside the Sony jail.
 * Expectations come solely from the owner-reviewed policy, never a console dump.
 */
#include "sce_test.h"
typedef unsigned int uint32_t;
typedef unsigned short uint16_t;
typedef u64 uint64_t;
#define __offsetof __builtin_offsetof
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>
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

int main(void)
{
    unsigned char buf[SCE_REGMGR_MAX_SIZE + 32];
    check(call(0x11, 0, 0, 0, 0) && call(0x11, 0, 0, 0, 0),
          "532 IsInitOK reports available immutable policy through result word");
    int ok = 1;
    for (unsigned i = 0; i < SCE_REGMGR_NPOLICIES; i++) {
        const struct sce_regmgr_policy *p = &sce_regmgr_policies[i];
        for (int initial = 0; initial < 2; initial++) {
            fill(buf, sizeof buf);
            ok &= call(initial ? 7 + p->type : 2 + 2 * p->type,
                       p->id, buf + 16, p->size, 0);
            ok &= same(buf + 16, initial ? p->initial : p->current, p->size);
            ok &= untouched(buf, 16) && untouched(buf + 16 + p->size, sizeof buf - 16 - p->size);
        }
    }
    check(ok, "532 policy current and initial bytes for every admitted key with guards");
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
    int f;
    uint32_t result = 0xa5a5a5a5;
    fill(buf, sizeof buf);
    i64 r = sc6(532, 1, 0x02020000, (i64)&result, (i64)buf, 4, 0, &f);
    ok = f && r == 2 && result == 0xa5a5a5a5;
    ok &= call(3, 0x19800000, buf, 17, SCE_REGMGR_NOTSUPPORTED) && untouched(buf, sizeof buf);
    check(ok, "532 writes fail ENOENT for existing boot op1 and NOTSUPPORTED for op3");
    check(fails == 0, "Orbis read-only registry policy");
    return fails != 0;
}
