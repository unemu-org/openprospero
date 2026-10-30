/* SPDX-License-Identifier: BSD-2-Clause
 * VM-only shared acceptance cases, never a console experiment.
 * Preserve the domain's pre-test currents, including unavailable markers.
 */
#ifndef REGMGR_USER_FIXTURE_H
#define REGMGR_USER_FIXTURE_H

typedef unsigned (*reguser_call_fn)(void *, unsigned, unsigned, void *, unsigned long);
struct reguser_snapshot {
    unsigned char values[SCE_REGMGR_LEGACY_BYTES + SCE_REGMGR_USER_BYTES];
    unsigned char available[(SCE_REGMGR_NPOLICIES + 7) / 8];
};

static void reguser_fill(unsigned char *p, unsigned n, unsigned char value)
{
    for (unsigned i = 0; i < n; i++) p[i] = value;
}

static int reguser_same(const unsigned char *a, const unsigned char *b, unsigned n)
{
    for (unsigned i = 0; i < n; i++) if (a[i] != b[i]) return 0;
    return 1;
}

static const struct sce_regmgr_policy *reguser_find(unsigned id)
{
    for (unsigned i = 0; i < SCE_REGMGR_NPOLICIES; i++)
        if (sce_regmgr_policies[i].id == id) return &sce_regmgr_policies[i];
    return 0;
}

static const unsigned char *reguser_expected(const struct reguser_snapshot *saved,
                                            const struct sce_regmgr_policy *key,
                                            unsigned initial)
{
    unsigned i = (unsigned)(key - sce_regmgr_policies);
    int offset = sce_regmgr_overlay_offset(key);
    if (initial) return key->initial;
    if (offset < 0) return key->current;
    return saved->available[i / 8] & (1U << (i % 8)) ? saved->values + offset : 0;
}

static int reguser_save(reguser_call_fn call, void *ctx, struct reguser_snapshot *saved)
{
    _Alignas(8) unsigned char buf[SCE_REGMGR_MAX_SIZE + 32];
    reguser_fill(saved->available, sizeof saved->available, 0);
    for (unsigned i = 0; i < SCE_REGMGR_NPOLICIES; i++) {
        const struct sce_regmgr_policy *p = &sce_regmgr_policies[i];
        int offset = sce_regmgr_overlay_offset(p);
        if (offset < 0) continue;
        reguser_fill(buf, sizeof buf, 0xa5);
        unsigned rc = call(ctx, 2 + 2 * p->type, p->id, buf + 16, p->size);
        if (rc != 0 && !(rc == SCE_REGMGR_PRM_REGID && p->current == 0)) return 0;
        for (unsigned j = 0; j < sizeof buf; j++)
            if ((j < 16 || j >= 16 + p->size || rc != 0) && buf[j] != 0xa5) return 0;
        if (rc == 0) {
            saved->available[i / 8] |= 1U << (i % 8);
            for (unsigned j = 0; j < p->size; j++) saved->values[offset + j] = buf[16 + j];
        }
    }
    return 1;
}

static int reguser_verify(reguser_call_fn call, void *ctx, unsigned op,
                          const struct sce_regmgr_policy *p, const unsigned char *want)
{
    _Alignas(8) unsigned char buf[SCE_REGMGR_MAX_SIZE + 32];
    reguser_fill(buf, sizeof buf, 0xa5);
    unsigned rc = call(ctx, op, p->id, buf + 16, p->size);
    if (rc != (want ? 0 : SCE_REGMGR_PRM_REGID)) return 0;
    if (want && !reguser_same(buf + 16, want, p->size)) return 0;
    for (unsigned j = 0; j < sizeof buf; j++)
        if ((j < 16 || j >= 16 + p->size || !want) && buf[j] != 0xa5) return 0;
    return 1;
}

/* Two synthetic registry users, not UserService/IPMI success fabrication.
 * Every touched field has an available pre-test current and is restored. */
static int reguser_exercise(reguser_call_fn call, void *ctx,
                            const struct reguser_snapshot *saved)
{
    const unsigned fields[] = {0x200, 0x800, 0xf00, 0x500, 0x100};
    int ok = 1;
    unsigned char word[4] = {1, 0, 0, 0x10};
    for (unsigned slot = 0; slot < 2; slot++) {
        for (unsigned f = 0; f < sizeof fields / sizeof fields[0]; f++) {
            const struct sce_regmgr_policy *p = reguser_find(0x07800000 + (slot << 16) + fields[f]);
            if (!p || !reguser_expected(saved, p, 0)) return 0;
        }
    }
    for (unsigned slot = 0; slot < 2; slot++) {
        unsigned char name[17] = "VM registry user";
        unsigned char flags[4] = {1, 0, 0, 0}, status[4] = {0};
        unsigned char binary[8];
        name[15] = (unsigned char)('1' + slot);
        reguser_fill(binary, sizeof binary, (unsigned char)(slot + 1));
        word[0] = (unsigned char)(slot + 1);
        for (unsigned f = 0; f < sizeof fields / sizeof fields[0]; f++) {
            const struct sce_regmgr_policy *p = reguser_find(0x07800000 + (slot << 16) + fields[f]);
            unsigned char *value = fields[f] == 0x200 ? name : fields[f] == 0x800 ? flags :
                fields[f] == 0xf00 ? status : fields[f] == 0x500 ? binary : word;
            ok &= call(ctx, 1 + 2 * p->type, p->id, value, p->size) == 0;
            ok &= reguser_verify(call, ctx, 2 + 2 * p->type, p, value);
            ok &= reguser_verify(call, ctx, 7 + p->type, p, p->initial);
        }
    }
    const struct sce_regmgr_policy *name = reguser_find(0x07800200);
    const struct sce_regmgr_policy *bin = reguser_find(0x07800500);
    unsigned char bad[17];
    reguser_fill(bad, sizeof bad, 'x');
    ok &= call(ctx, 3, name->id, (void *)1, 17) == SCE_REGMGR_COPYIN;
    ok &= call(ctx, 5, bin->id, (void *)1, 8) == SCE_REGMGR_COPYIN;
    ok &= call(ctx, 3, name->id, bad, 17) == SCE_REGMGR_PARAM;
    ok &= call(ctx, 1, 0x07801234, word, 4) == SCE_REGMGR_PRM_REGID;
    ok &= call(ctx, 2, 0x07801234, word, 4) == SCE_REGMGR_PRM_REGID;
    unsigned char first_name[17] = "VM registry use1";
    unsigned char first_bin[8];
    reguser_fill(first_bin, sizeof first_bin, 1);
    ok &= reguser_verify(call, ctx, 4, name, first_name);
    ok &= reguser_verify(call, ctx, 6, bin, first_bin);
    /* Restore both slots even when a check failed; publish each ID last. */
    for (unsigned slot = 0; slot < 2; slot++)
        for (unsigned f = 0; f < sizeof fields / sizeof fields[0]; f++) {
            const struct sce_regmgr_policy *p = reguser_find(0x07800000 + (slot << 16) + fields[f]);
            const unsigned char *value = reguser_expected(saved, p, 0);
            ok &= call(ctx, 1 + 2 * p->type, p->id, (void *)value, p->size) == 0;
            ok &= reguser_verify(call, ctx, 2 + 2 * p->type, p, value);
        }
    return ok;
}
#endif
