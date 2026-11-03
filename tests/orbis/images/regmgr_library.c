/* SPDX-License-Identifier: BSD-2-Clause
 * VM ONLY. Compiled into the experiment title with REGMGR_POLICY_GUEST=ON.
 * Checks immutable initials, baseline/volatile currents and bounded writes.
 * Kept outside tests/experiments so console-probe discovery cannot select it.
 * exp-host budget-us 60000000
 */
#include "../../../tests/experiments/dynlib_common.h"
#include <stdint.h>
#include <stddef.h>
#ifndef __offsetof
#define __offsetof offsetof
#endif
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>
#include "regmgr_user_fixture.h"

static void fill(unsigned char *p, unsigned n)
{
    for (unsigned i = 0; i < n; i++) p[i] = 0xa5;
}

static int same(const unsigned char *a, const unsigned char *b, unsigned n)
{
    for (unsigned i = 0; i < n; i++) if (a[i] != b[i]) return 0;
    return 1;
}

static int guards(const unsigned char *buf, unsigned size)
{
    for (unsigned i = 0; i < SCE_REGMGR_MAX_SIZE + 32; i++)
        if ((i < 16 || i >= 16 + size) && buf[i] != 0xa5) return 0;
    return 1;
}

static int find_module(void)
{
    struct s04_info_ex info;
    int handles[128], cf;
    ps4abi_u64 count = 0;
    long rc = s04_sys4(592, (long)handles, 128, (long)&count, 0, &cf);
    if (cf || rc || count > 128) return -1;
    for (unsigned i = 0; i < count; i++) {
        s04_zero(&info, sizeof info);
        info.size = sizeof info;
        rc = s04_sys4(608, handles[i], 1, (long)&info, 0, &cf);
        static const char name[] = "libSceRegMgr.sprx";
        if (!cf && !rc && same((const unsigned char *)info.name,
                (const unsigned char *)name, sizeof name)) return handles[i];
    }
    return -1;
}

static unsigned user_call(void *ctx, unsigned op, unsigned id, void *value, unsigned long size)
{
    void **getter = ctx;
    if (op == 1) {
        const unsigned char *p = value;
        unsigned word = (unsigned)p[0] | ((unsigned)p[1] << 8) |
            ((unsigned)p[2] << 16) | ((unsigned)p[3] << 24);
        return (unsigned)((int (*)(unsigned, int))getter[7])(id, (int)word);
    }
    if (op == 3 || op == 5)
        return (unsigned)((int (*)(unsigned, const void *, ps4abi_size))getter[op == 3 ? 8 : 10])(
            id, value, size);
    unsigned index = op >= 7 ? op - 7 + 3 : op / 2 - 1;
    if (op == 2 || op == 7)
        return (unsigned)((int (*)(unsigned, int *))getter[index])(id, value);
    return (unsigned)((int (*)(unsigned, void *, ps4abi_size))getter[index])(id, value, size);
}

void ps4abi_main(void)
{
    typedef int (*load_fn)(const char *, ps4abi_size, const void *, unsigned, const void *, int *);
    typedef int (*sym_fn)(int, const char *, void **);
    static const char *const names[] = {
        "sceRegMgrGetInt", "sceRegMgrGetStr", "sceRegMgrGetBin",
        "sceRegMgrGetIntInitVal", "sceRegMgrGetStrInitVal", "sceRegMgrGetBinInitVal",
        "sceRegMgrNonSysGetStr", "sceRegMgrSetInt", "sceRegMgrSetStr",
        "sceRegMgrIsInitOK", "sceRegMgrSetBin", "sceRegMgrNonSysGetInt"
    };
    void *getter[12] = {0};
    struct reguser_snapshot snapshot;
    _Alignas(8) unsigned char buf[SCE_REGMGR_MAX_SIZE + 32];
    unsigned char numeric[17];
    static const char rejected[17] = "invalid";
    int saved[SCE_REGMGR_OVERLAY_KEYS] = {0};
    unsigned completed = 0, failures = 0, edges = 0, overlay = 0, users = 0;
    int handle, start = -1;
    load_fn load = (load_fn)ps4abi_resolve("sceKernelLoadStartModule");
    sym_fn sym = (sym_fn)ps4abi_resolve("sceKernelDlsym");
    if (!load || !sym) goto done;
    handle = find_module();
    if (handle < 0)
        handle = load("/system/common/lib/libSceRegMgr.sprx", 0, 0, 0, 0, &start);
    if (handle < 0) goto done;
    for (unsigned i = 0; i < 12; i++)
        if (sym(handle, names[i], &getter[i]) != 0 || !getter[i]) goto done;
    if (((int (*)(void))getter[9])() != 0) goto done;
    edges++;
    for (unsigned i = 0; i < SCE_REGMGR_OVERLAY_KEYS; i++)
        if (((int (*)(unsigned, int *))getter[0])(sce_regmgr_overlay_ids[i], &saved[i]) != 0)
            goto done;
    if (!reguser_save(user_call, getter, &snapshot)) goto done;
    for (unsigned i = 0; i < SCE_REGMGR_NPOLICIES; i++) {
        const struct sce_regmgr_policy *p = &sce_regmgr_policies[i];
        for (unsigned initial = 0; initial < 2; initial++) {
            int rc;
            fill(buf, sizeof buf);
            void *fn = getter[p->type + 3 * initial];
            if (p->type == 0)
                rc = ((int (*)(unsigned, int *))fn)(p->id, (int *)(buf + 16));
            else
                rc = ((int (*)(unsigned, void *, ps4abi_size))fn)(p->id, buf + 16, p->size);
            const unsigned char *expected = reguser_expected(&snapshot, p, initial);
            int denied = p->id == 0x03800a00 || p->id == 0x03800100;
            unsigned want = denied ? 0x80020001U : expected ? 0 : SCE_REGMGR_PRM_REGID;
            if ((unsigned)rc != want ||
                !guards(buf, expected && !denied ? p->size : 0) ||
                (expected && !denied && !same(buf + 16, expected, p->size))) {
                failures++;
                ps4abi_record("regpolicy_failure", "id %08x initial %u rc %x", p->id, initial, (unsigned)rc);
                goto done;
            }
            completed++;
        }
    }
    /* This original-library gate runs as a title: numeric parental getters
     * above must yield native EPERM, while these NonSys calls remain usable. */
    const ps4abi_u64 tokens[] = {0x17ac623a5b4a4093UL, 0x6b9c6df7f846f043UL, 0x12356328ecf5617bUL};
    const unsigned values[] = {0, 9, 18};
    int (*nonsys_int)(ps4abi_u64, unsigned, int *) = getter[11];
    for (unsigned i = 0; i < sizeof tokens / sizeof tokens[0]; ++i) {
        fill(buf, sizeof buf);
        if (nonsys_int(tokens[i], 0, (int *)(buf + 16)) != 0 ||
            *(unsigned *)(buf + 16) != values[i] || !guards(buf, 4)) {
            failures++; goto done;
        }
        fill(buf, sizeof buf);
        if ((unsigned)nonsys_int(tokens[i], 1, (int *)(buf + 16)) != SCE_REGMGR_PRM_REGID ||
            !guards(buf, 0)) { failures++; goto done; }
    }
    /* The other nine Blocker 6 reads remain refused with unchanged output:
     * tests/experiments/t6_nonsys_tokens.expected, PS4 11.00 title. */
    const ps4abi_u64 rejected_tokens[] = {
        0x0c82671adf0eeb34UL, 0x1ac46343411b3f40UL, 0x503f69bde385a6acUL,
        0x2d946f62aef8f878UL, 0x68436eecf1cfd447UL, 0x1be26343c3d71f40UL,
        0x32ab6083911038b2UL, 0x1867623ad98d3b92UL, 0x29b56169422aa3ddUL
    };
    for (unsigned i = 0; i < sizeof rejected_tokens / sizeof rejected_tokens[0]; ++i) {
        fill(buf, sizeof buf);
        if ((unsigned)nonsys_int(rejected_tokens[i], 0, (int *)(buf + 16)) != SCE_REGMGR_PRM_REGID ||
            !guards(buf, 0)) { failures++; goto done; }
    }
    fill(buf, sizeof buf);
    if ((unsigned)nonsys_int(0, 0, (int *)(buf + 16)) != SCE_REGMGR_PRM_REGID ||
        !guards(buf, 0)) { failures++; goto done; }
    ps4abi_record("regpolicy_parental", "numeric title EPERM and NonSys 0/9 guards ok 1");
    ps4abi_record("regpolicy_language", "NonSys 18 and nine measured PRM_REGID refusals guards ok 1");
    int (*getstr)(unsigned, void *, ps4abi_size) = getter[1];
    int (*nonsys)(ps4abi_u64, unsigned, void *, ps4abi_size) = getter[6];
    fill(buf, sizeof buf);
    if (getstr(0x19800000, numeric, 17) != 0 ||
        nonsys(0x6b976df7f847ea43ULL, 0, buf + 16, 17) != 0 ||
        !same(numeric, buf + 16, 17) || !guards(buf, 17)) goto done;
    edges++;
    for (unsigned n = 1; n <= 16; n += 15) {
        fill(buf, sizeof buf);
        if ((unsigned)getstr(0x19800000, buf + 16, n) != SCE_REGMGR_PRM_SIZE || !guards(buf, 0)) goto done;
        edges++;
    }
    if ((unsigned)((int (*)(unsigned, int *))getter[0])(0x7802c801, 0) != SCE_REGMGR_PARAM) goto done;
    edges++;
    /* Original non-USER write allowlist remains narrow. */
    if ((unsigned)((int (*)(unsigned, int))getter[7])(0x02020000, 7) != SCE_REGMGR_NOTSUPPORTED) goto done;
    edges++;
    if ((unsigned)((int (*)(unsigned, const char *, ps4abi_size))getter[8])(
            0x19800000, rejected, 17) != SCE_REGMGR_NOTSUPPORTED) goto done;
    edges++;
    if (getstr(0x19800000, buf + 16, 17) != 0 || !same(numeric, buf + 16, 17)) goto done;
    edges++;
    for (unsigned i = 0; i < SCE_REGMGR_OVERLAY_KEYS; i++) {
        unsigned id = sce_regmgr_overlay_ids[i];
        int value = 0x12345678 + (int)i, current = 0, initial = 0;
        const struct sce_regmgr_policy *p = 0;
        for (unsigned j = 0; j < SCE_REGMGR_NPOLICIES; j++)
            if (sce_regmgr_policies[j].id == id) p = &sce_regmgr_policies[j];
        int ok = p && p->type == 0 && p->size == 4;
        ok &= ((int (*)(unsigned, int))getter[7])(id, value) == 0;
        ok &= ((int (*)(unsigned, int *))getter[0])(id, &current) == 0 && current == value;
        ok &= ((int (*)(unsigned, int *))getter[3])(id, &initial) == 0 && p &&
            same((unsigned char *)&initial, p->initial, 4);
        /* Restore even if verification failed; test values are volatile. */
        ok &= ((int (*)(unsigned, int))getter[7])(id, saved[i]) == 0;
        if (!ok) { failures++; goto done; }
        overlay++;
    }
    for (unsigned i = 0; i < 16; i++) {
        int value = 0;
        unsigned id = 0x07801234U + (i << 16);
        if ((unsigned)((int (*)(unsigned, int *))getter[0])(id, &value) != SCE_REGMGR_PRM_REGID ||
            (unsigned)((int (*)(unsigned, int))getter[7])(id, 7) != SCE_REGMGR_PRM_REGID) {
            failures++; goto done;
        }
    }
    if (!reguser_exercise(user_call, getter, &snapshot)) { failures++; goto done; }
    users = 2;
done:
    ps4abi_record("regpolicy_summary", "completed %u edges %u overlay %u users %u failures %u ok %d",
        completed, edges, overlay, users, failures,
        completed == 2 * SCE_REGMGR_NPOLICIES && edges == 8 &&
        overlay == SCE_REGMGR_OVERLAY_KEYS && users == 2 && failures == 0);
}
