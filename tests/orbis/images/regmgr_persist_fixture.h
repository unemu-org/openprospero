/* SPDX-License-Identifier: BSD-2-Clause
 * VM-only persistence fixture: seed before domain teardown/reboot, verify after.
 * Include after regmgr_user_fixture.h. No Sony data or fabricated service reply.
 */
#ifndef REGMGR_PERSIST_FIXTURE_H
#define REGMGR_PERSIST_FIXTURE_H
static int
regpersist_fixture(reguser_call_fn call, void *ctx, int seed)
{
    unsigned char expected[SCE_REGMGR_MAX_SIZE], got[SCE_REGMGR_MAX_SIZE];
    unsigned value, readback, initial;
    int ok = call(ctx, 0x11, 0, 0, 0) == 0;
    for (unsigned i = 0; i < SCE_REGMGR_OVERLAY_KEYS; i++) {
        unsigned id = sce_regmgr_overlay_ids[i];
        value = i == 0 ? 1 : 0x12340000U + i;
        if (seed) ok &= call(ctx, 1, id, &value, 4) == 0;
        ok &= call(ctx, 2, id, &readback, 4) == 0 && readback == value;
        ok &= call(ctx, 7, id, &initial, 4) == 0 &&
            reguser_same((unsigned char *)&initial, reguser_find(id)->initial, 4);
    }
    for (unsigned slot = 0; slot < 16; slot++) {
        unsigned delta = slot << 16;
        const unsigned fields[] = {0x100, 0x400, 0x200, 0x500, 0xc041};
        const unsigned types[] = {0, 0, 1, 2, 1};
        const unsigned sizes[] = {4, 4, 17, 8, 841};
        for (unsigned field = 0; field < 5; field++) {
            unsigned id = 0x07800000U + delta + fields[field];
            unsigned size = sizes[field], type = types[field];
            reguser_fill(expected, size, (unsigned char)('A' + slot));
            if (type == 0) {
                value = field == 0 ? 0x10000001U + slot : slot;
                for (unsigned b = 0; b < 4; b++) expected[b] = value >> (8 * b);
            } else if (type == 1) expected[size - 1] = 0;
            if (seed) ok &= call(ctx, 1 + 2 * type, id, expected, size) == 0;
            ok &= call(ctx, 2 + 2 * type, id, got, size) == 0 &&
                reguser_same(got, expected, size);
            ok &= call(ctx, 7 + type, id, got, size) == 0 &&
                reguser_same(got, reguser_find(id)->initial, size);
        }
    }
    return ok;
}
#endif
