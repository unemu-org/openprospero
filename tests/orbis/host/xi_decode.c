/* SPDX-License-Identifier: BSD-2-Clause */
static unsigned checks;
#define CHECK(test) do { assert(test); checks++; } while (0)

static uint64_t
tagged(uint32_t tag, uint32_t code)
{
    return ((uint64_t)tag << XI_TAG_SHIFT) | code;
}

static void
check(uint32_t tag, uint32_t code, bool registered, bool has_ctx, u_int size,
    enum sce_xi_class class, int error, uint32_t reason)
{
    struct sce_xi_decoded d = sce_xi_decode(tagged(tag, code), registered, has_ctx, size);
    CHECK(d.class == class);
    CHECK(d.error == error);
    CHECK(d.reason == reason);
    CHECK(d.code == code);
}

static void
gate_rows(void)
{
    /* CHECKPOINT requires the current thread's owned publication. */
    CHECK(XI_VERSION == 5 && XI_CTL_CHECKPOINT == 8 && XI_CTL_COUNT == 18);
    check(XI_TAG_CTL, 0, true, true, 700, SCE_XI_REFUSED, EINVAL, XI_REFUSE_CTL);
    check(XI_TAG_CTL, XI_CTL_COUNT, true, true, 700, SCE_XI_REFUSED, EINVAL, XI_REFUSE_CTL);
    const uint32_t escapes[] = {2, 66, 251};
    const uint32_t unknown_tags[] = {1, 0x58490000, 0x58490003, UINT32_MAX};
    const uint32_t bounds[] = {700, 701, UINT32_MAX};

    for (uint32_t code = 0; code <= 701; code++) {
        uint32_t reason = code == 0 || code == 198 ? XI_REFUSE_INDIRECT : 0;
        for (unsigned i = 0; i < sizeof(escapes) / sizeof(escapes[0]); i++)
            if (code == escapes[i]) reason = XI_REFUSE_ESCAPE;
        for (unsigned has_ctx = 0; has_ctx < 2; has_ctx++) {
            check(XI_TAG_GUEST, code, false, has_ctx, 700, SCE_XI_REFUSED,
                EPROTO, XI_REFUSE_UNREGISTERED);
            check(XI_TAG_GUEST, code, true, has_ctx, 700,
                !has_ctx || reason ? SCE_XI_REFUSED : code >= 700 ? SCE_XI_NOSYS : SCE_XI_GUEST,
                !has_ctx ? EPROTO : reason ? ENOSYS : 0,
                !has_ctx ? XI_REFUSE_NO_CTX : reason);
            for (unsigned registered = 0; registered < 2; registered++) {
                check(XI_TAG_NATIVE, code, registered, has_ctx, 700,
                    code == 0 || code == 198 ? SCE_XI_NATIVE_INDIRECT : SCE_XI_NATIVE, 0, 0);
                bool needs_ctx = code == 3 || code == 6 || code == 7 || code == 8 || code == XI_CTL_DYNLIB_RECORD;
                bool ctl = code == 1 || code == 2 || code == 4 || code == 5 ||
                    (needs_ctx && has_ctx);
                check(XI_TAG_CTL, code, registered, has_ctx, 700,
                    ctl ? SCE_XI_CTL : SCE_XI_REFUSED,
                    ctl ? 0 : needs_ctx ? EPROTO : EINVAL,
                    ctl ? 0 : needs_ctx ? XI_REFUSE_NO_CTX : XI_REFUSE_CTL);
                for (unsigned i = 0; i < sizeof(unknown_tags) / sizeof(unknown_tags[0]); i++)
                    check(unknown_tags[i], code, registered, has_ctx, 700,
                        SCE_XI_REFUSED, ENOSYS, XI_REFUSE_TAG);
            }
        }
    }
    for (unsigned i = 0; i < sizeof(escapes) / sizeof(escapes[0]); i++)
        check(XI_TAG_GUEST, escapes[i], true, true, 0, SCE_XI_REFUSED, ENOSYS, XI_REFUSE_ESCAPE);
    check(XI_TAG_GUEST, 0, true, true, 0, SCE_XI_REFUSED, ENOSYS, XI_REFUSE_INDIRECT);
    check(XI_TAG_GUEST, 198, true, true, 0, SCE_XI_REFUSED, ENOSYS, XI_REFUSE_INDIRECT);
    check(XI_TAG_GUEST, 4, true, true, 0, SCE_XI_NOSYS, 0, 0);
    check(XI_TAG_GUEST, 4, true, true, 4, SCE_XI_NOSYS, 0, 0);
    check(XI_TAG_GUEST, 4, true, true, 5, SCE_XI_GUEST, 0, 0);
    for (unsigned i = 0; i < sizeof(bounds) / sizeof(bounds[0]); i++) {
        check(XI_TAG_GUEST, bounds[i], true, true, 700, SCE_XI_NOSYS, 0, 0);
        check(XI_TAG_GUEST, bounds[i], false, true, 700, SCE_XI_REFUSED, EPROTO, XI_REFUSE_UNREGISTERED);
        check(XI_TAG_CTL, bounds[i], false, true, 700, SCE_XI_REFUSED, EINVAL, XI_REFUSE_CTL);
        check(XI_TAG_NATIVE, bounds[i], false, false, 700, SCE_XI_NATIVE, 0, 0);
    }
}

static void
native_check(u_int code, const uint64_t args[6], enum sce_xi_native_class class,
    int error, uint32_t reason, uint64_t start, uint64_t end)
{
    uint64_t before[6];
    memcpy(before, args, sizeof(before));
    struct sce_xi_native_decoded d = sce_xi_native_decode(code, args);
    CHECK(d.class == class);
    CHECK(d.error == error);
    CHECK(d.reason == reason);
    CHECK(d.start == start);
    CHECK(d.end == end);
    CHECK(memcmp(args, before, sizeof(before)) == 0);
}

static void
native_rows(void)
{
    /* READ: FreeBSD 15 syscall.h; includes aliases and indirect fd paths
     * omitted by the original design table (review of b1436c98). */
    const u_int fd[] = {5, 499, 97, 135, 542, 362, 583, 41, 90, 30, 541, 571,
        298, 504, 577, 585, 457, 603, 604, 471, 506, 507, 6, 575,
        42, 482, 509, 27, 404, 405, 400, 408};
    const u_int proc[] = {2, 66, 251, 518, 600, 59, 492, 430};
    const u_int va[] = {17, 228, 324, 197};
    const u_int signal[] = {416, 340, 53, 573, 417, 342, 344, 422, 423};
    const u_int range[] = {477, 73, 74, 75, 250, 65, 203, 204};
    uint64_t args[6] = {0};
    for (u_int code = 0; code <= 700; code++) {
        enum sce_xi_native_class class = SCE_XI_ALLOW;
        int error = 0;
        uint32_t reason = 0;
        for (unsigned i = 0; i < sizeof(fd) / sizeof(fd[0]); i++)
            if (code == fd[i]) { class = SCE_XI_NATIVE_REFUSED; error = EPERM; reason = XI_REFUSE_NATIVE_FD; }
        for (unsigned i = 0; i < sizeof(proc) / sizeof(proc[0]); i++)
            if (code == proc[i]) { class = SCE_XI_NATIVE_REFUSED; error = ENOSYS; reason = XI_REFUSE_NATIVE_PROC; }
        for (unsigned i = 0; i < sizeof(va) / sizeof(va[0]); i++)
            if (code == va[i]) { class = SCE_XI_NATIVE_REFUSED; error = ENOMEM; reason = XI_REFUSE_NATIVE_VA; }
        for (unsigned i = 0; i < sizeof(signal) / sizeof(signal[0]); i++)
            if (code == signal[i]) class = SCE_XI_SIGNAL;
        for (unsigned i = 0; i < sizeof(range) / sizeof(range[0]); i++)
            if (code == range[i]) class = SCE_XI_CHECK_VA; /* len zero */
        if (code == 477) class = SCE_XI_PLACE;
        if (code == 65) { class = SCE_XI_NATIVE_REFUSED; error = ENOMEM; reason = XI_REFUSE_NATIVE_VA; }
        if (code == 92) { class = SCE_XI_NATIVE_REFUSED; error = EPERM; reason = XI_REFUSE_NATIVE_FD; }
        native_check(code, args, class, error, reason, code == 477 ? XI_AMD64_BAND_LO : 0, 0);
    }
    /* Explicit review regressions independent of the exhaustive row lists.
     * Refuse aliases with valid-looking arguments as well as all zeroes. */
    const u_int missing_fd[] = {42, 482, 509, 27, 404, 405, 400, 408};
    for (unsigned i = 0; i < sizeof(missing_fd) / sizeof(missing_fd[0]); i++) {
        native_check(missing_fd[i], args, SCE_XI_NATIVE_REFUSED,
            EPERM, XI_REFUSE_NATIVE_FD, 0, 0);
        args[0] = 3; args[1] = XI_AMD64_BAND_LO;
        native_check(missing_fd[i], args, SCE_XI_NATIVE_REFUSED,
            EPERM, XI_REFUSE_NATIVE_FD, 0, 0);
        memset(args, 0, sizeof(args));
    }
    args[0] = 0x10000; args[1] = 4096;
    native_check(197, args, SCE_XI_NATIVE_REFUSED, ENOMEM, XI_REFUSE_NATIVE_VA, 0, 0);
    args[3] = MAP_FIXED;
    native_check(197, args, SCE_XI_NATIVE_REFUSED, ENOMEM, XI_REFUSE_NATIVE_VA, 0, 0);
    memset(args, 0, sizeof(args));
    /* All defined fcntl commands and an unknown command; DUP3FD's high flag bits. */
    for (u_int cmd = 0; cmd <= 25; cmd++) {
        bool denied = cmd == 0 || cmd == 10 || cmd == 17 || cmd == 18 || cmd == 23 || cmd == 24;
        args[1] = cmd;
        native_check(92, args, denied ? SCE_XI_NATIVE_REFUSED : SCE_XI_ALLOW,
            denied ? EPERM : 0, denied ? XI_REFUSE_NATIVE_FD : 0, 0, 0);
    }
    const uint64_t flags[] = {0, 1, 0x100, 0x100000, 0x100100, 0x80000000, 0xffffffff};
    for (unsigned i = 0; i < sizeof(flags) / sizeof(flags[0]); i++) {
        args[1] = 24 | (flags[i] << 16);
        native_check(92, args, SCE_XI_NATIVE_REFUSED, EPERM, XI_REFUSE_NATIVE_FD, 0, 0);
    }
    args[1] = UINT32_MAX;
    native_check(92, args, SCE_XI_ALLOW, 0, 0, 0, 0);
    /* Non-DUP3FD commands use the native int command, not a masked command. */
    args[1] = 17 | (1UL << 16);
    native_check(92, args, SCE_XI_ALLOW, 0, 0, 0, 0);
    const uint64_t hints[] = {0, XI_AMD64_HOLE_LO, XI_AMD64_BAND_LO - 1,
        XI_AMD64_BAND_LO, XI_AMD64_BAND_LO + 1, XI_AMD64_BAND_HI - 1,
        XI_AMD64_BAND_HI, UINT64_MAX};
    args[1] = 4096;
    for (unsigned i = 0; i < sizeof(hints) / sizeof(hints[0]); i++) {
        args[0] = hints[i];
        native_check(477, args, SCE_XI_PLACE, 0, 0,
            hints[i] >= XI_AMD64_BAND_LO && hints[i] < XI_AMD64_BAND_HI ? hints[i] : XI_AMD64_BAND_LO, 0);
    }
    const struct { uint64_t start, len; bool allowed; } ranges[] = {
        {XI_AMD64_HOLE_LO - 1, 1, false}, {XI_AMD64_HOLE_LO, 1, true},
        {XI_AMD64_HOLE_HI - 1, 1, true}, {XI_AMD64_HOLE_HI - 1, 2, false},
        {XI_AMD64_HOLE_HI, 1, false}, {XI_AMD64_BAND_LO - 1, 1, false},
        {XI_AMD64_BAND_LO, 1, true}, {XI_AMD64_BAND_HI - 1, 1, true},
        {XI_AMD64_BAND_HI - 1, 2, false}, {XI_AMD64_BAND_HI, 1, false},
        {XI_AMD64_HOLE_LO, XI_AMD64_HOLE_HI - XI_AMD64_HOLE_LO, true},
        {XI_AMD64_BAND_LO, XI_AMD64_BAND_HI - XI_AMD64_BAND_LO, true},
        {XI_AMD64_HOLE_LO, XI_AMD64_BAND_HI - XI_AMD64_HOLE_LO, false},
        {0, 1, false}, {0, 0, true}, {UINT64_MAX, 0, true},
        {0x10000, 0, true}, {XI_AMD64_BAND_LO, 0, true},
        {XI_AMD64_BAND_HI, 0, true}, {UINT64_MAX, 1, false},
        {UINT64_MAX - 1, 1, false}, {1, UINT64_MAX, false},
        {0, UINT64_MAX, false}
    };
    args[3] = MAP_FIXED;
    for (unsigned i = 0; i < sizeof(range) / sizeof(range[0]); i++)
        for (unsigned j = 0; j < sizeof(ranges) / sizeof(ranges[0]); j++) {
            args[0] = ranges[j].start;
            args[1] = ranges[j].len;
            bool allowed = ranges[j].allowed && (range[i] != 65 || args[1] != 0);
            native_check(range[i], args,
                allowed ? SCE_XI_CHECK_VA : SCE_XI_NATIVE_REFUSED,
                allowed ? 0 : ENOMEM, allowed ? 0 : XI_REFUSE_NATIVE_VA,
                trunc_page(args[0]), args[1] || range[i] == 65 ?
                round_page(args[0] + args[1]) : trunc_page(args[0]));
        }
}

static void
conflict_rows(void)
{
    const struct { uint64_t start, end; bool conflict; } rows[] = {
        {0, XI_AMD64_HOLE_LO, false}, {XI_AMD64_HOLE_LO - 1, XI_AMD64_HOLE_LO, false},
        {XI_AMD64_HOLE_LO - 1, XI_AMD64_HOLE_LO + 1, true},
        {XI_AMD64_HOLE_LO, XI_AMD64_HOLE_LO + 1, true},
        {XI_AMD64_HOLE_HI - 1, XI_AMD64_HOLE_HI, true},
        {XI_AMD64_HOLE_HI, XI_AMD64_BAND_LO, false},
        {XI_AMD64_BAND_LO - 1, XI_AMD64_BAND_LO + 1, true},
        {XI_AMD64_BAND_LO, XI_AMD64_BAND_LO + 1, true},
        {XI_AMD64_BAND_HI - 1, XI_AMD64_BAND_HI, true},
        {XI_AMD64_BAND_HI, UINT64_MAX, false}, {0, UINT64_MAX, true},
        {XI_AMD64_BAND_HI, XI_AMD64_HOLE_LO, true}, {UINT64_MAX, 0, true},
        {0, 0, false}, {XI_AMD64_HOLE_LO, XI_AMD64_HOLE_LO, false},
        {XI_AMD64_BAND_LO, XI_AMD64_BAND_LO, false}, {UINT64_MAX, UINT64_MAX, false}
    };
    for (unsigned i = 0; i < sizeof(rows) / sizeof(rows[0]); i++)
        CHECK(sce_xi_va_conflict(rows[i].start, rows[i].end) == rows[i].conflict);
}

int
main(void)
{
    CHECK(xi_start_flags_valid(0));
    gate_rows();
    native_rows();
    conflict_rows();
    printf("xi decode: all XI v5 rows PASS (%u checks)\n", checks);
    return 0;
}
