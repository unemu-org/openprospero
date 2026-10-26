/* SPDX-License-Identifier: BSD-2-Clause
 * VM ONLY. Compiled into the experiment title with REGMGR_POLICY_GUEST=ON.
 * Checks the original library against our policy, including refused writes.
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

void ps4abi_main(void)
{
    typedef int (*load_fn)(const char *, ps4abi_size, const void *, unsigned, const void *, int *);
    typedef int (*sym_fn)(int, const char *, void **);
    static const char *const names[] = {
        "sceRegMgrGetInt", "sceRegMgrGetStr", "sceRegMgrGetBin",
        "sceRegMgrGetIntInitVal", "sceRegMgrGetStrInitVal", "sceRegMgrGetBinInitVal",
        "sceRegMgrNonSysGetStr", "sceRegMgrSetInt", "sceRegMgrSetStr",
        "sceRegMgrIsInitOK"
    };
    void *getter[10] = {0};
    _Alignas(8) unsigned char buf[SCE_REGMGR_MAX_SIZE + 32];
    unsigned char numeric[17];
    static const char rejected[17] = "invalid";
    unsigned completed = 0, failures = 0, edges = 0;
    int handle, start = -1;
    load_fn load = (load_fn)ps4abi_resolve("sceKernelLoadStartModule");
    sym_fn sym = (sym_fn)ps4abi_resolve("sceKernelDlsym");
    if (!load || !sym) goto done;
    handle = find_module();
    if (handle < 0)
        handle = load("/system/common/lib/libSceRegMgr.sprx", 0, 0, 0, 0, &start);
    if (handle < 0) goto done;
    for (unsigned i = 0; i < 10; i++)
        if (sym(handle, names[i], &getter[i]) != 0 || !getter[i]) goto done;
    if (((int (*)(void))getter[9])() != 0) goto done;
    edges++;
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
            if (rc != 0 || !guards(buf, p->size) ||
                !same(buf + 16, initial ? p->initial : p->current, p->size)) {
                failures++;
                ps4abi_record("regpolicy_failure", "id %08x initial %u rc %x", p->id, initial, (unsigned)rc);
                goto done;
            }
            completed++;
        }
    }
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
    /* These setters must remain unsuccessful and must not alter the table. */
    if ((unsigned)((int (*)(unsigned, int))getter[7])(0x02020000, 7) != 0x80020002U) goto done;
    edges++;
    if ((unsigned)((int (*)(unsigned, const char *, ps4abi_size))getter[8])(
            0x19800000, rejected, 17) != SCE_REGMGR_NOTSUPPORTED) goto done;
    edges++;
    if (getstr(0x19800000, buf + 16, 17) != 0 || !same(numeric, buf + 16, 17)) goto done;
    edges++;
done:
    ps4abi_record("regpolicy_summary", "completed %u edges %u failures %u ok %d",
        completed, edges, failures,
        completed == 2 * SCE_REGMGR_NPOLICIES && edges == 8 && failures == 0);
}
