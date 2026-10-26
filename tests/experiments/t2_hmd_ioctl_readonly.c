/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 60000000
 * op-mol.84: owner runs in the payload's own process, PS VR disconnected.
 * READ: SysAvControl +0x13750 and libSceHmd +0x29af: GET_MENU_SETTING
 * copies in an eight-byte pointer to a caller-owned 16-byte output record.
 * One raw GET only; no library initializer, setters, polling or retries.
 * Returned bytes are printed: a 16-byte menu-settings record, not an identifier
 * (supervisor decision 2026-10-26).
 * State and guards live on the stack; no pointer tables or static objects.
 * See t2_hmd_ioctl_readonly.md for evidence, protocol and incomplete runs.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define RESULT_BYTES 16u
#define GUARD_BYTES 32u
#define GUARD 0xa5u
#define GET_MENU_SETTING 0x8008a018UL

struct guarded_result {
    unsigned char pre[GUARD_BYTES];
    unsigned char bytes[RESULT_BYTES];
    unsigned char post[GUARD_BYTES];
};

struct guarded_argument {
    unsigned char pre[GUARD_BYTES];
    ps4abi_u64 pointer;
    unsigned char post[GUARD_BYTES];
};

_Static_assert(sizeof(ps4abi_u64) == 8, "ioctl copies in one 64-bit pointer");
_Static_assert(__builtin_offsetof(struct guarded_result, bytes) == GUARD_BYTES,
    "leading result guard");
_Static_assert(__builtin_offsetof(struct guarded_result, post) ==
    GUARD_BYTES + RESULT_BYTES, "trailing result guard");
_Static_assert(__builtin_offsetof(struct guarded_argument, pointer) == GUARD_BYTES,
    "leading argument guard");
_Static_assert(__builtin_offsetof(struct guarded_argument, post) == GUARD_BYTES + 8,
    "trailing argument guard");

void ps4abi_main(void)
{
    volatile struct guarded_result result;
    volatile struct guarded_argument argument;
    ps4abi_u64 owned_pointer = (ps4abi_u64)&result.bytes[0];
    int failed, result_guards = 1, argument_guards = 1, cleanup_ok = 1;
    int pointer_unchanged;
    long fd, rc;

    for (unsigned i = 0; i < GUARD_BYTES; i++) {
        result.pre[i] = result.post[i] = GUARD;
        argument.pre[i] = argument.post[i] = GUARD;
    }
    for (unsigned i = 0; i < RESULT_BYTES; i++)
        result.bytes[i] = 0;
    argument.pointer = owned_pointer;

    ps4abi_record("hmdio", "begin disconnected-required 1 own-buffers 1 allowed-commands 1 no-retries 1");
    ps4abi_record("hmdio", "open-enter path /dev/hmd_cmd flags 2 mode 0");
    rc = ps4abi_syscall3(5, (long)"/dev/hmd_cmd", 2, 0, &failed);
    ps4abi_record("hmdio", "open-return fd %ld errno %ld carry %d",
        failed ? -1L : rc, failed ? rc : 0L, failed);
    if (failed) {
        ps4abi_record("hmdio", "end opened 0 attempted 0 cleanup-ok 1");
        return;
    }
    fd = rc;

    ps4abi_record("hmdio", "ioctl-enter cmd 0x8008a018 outer-bytes 8 nested-bytes 16 attempt 1");
    rc = ps4abi_syscall3(54, fd, (long)GET_MENU_SETTING,
        (long)&argument.pointer, &failed);
    ps4abi_record("hmdio", "ioctl-return cmd 0x8008a018 rc %ld errno %ld carry %d",
        failed ? -1L : rc, failed ? rc : 0L, failed);

    for (unsigned i = 0; i < GUARD_BYTES; i++) {
        if (result.pre[i] != GUARD || result.post[i] != GUARD)
            result_guards = 0;
        if (argument.pre[i] != GUARD || argument.post[i] != GUARD)
            argument_guards = 0;
    }
    pointer_unchanged = argument.pointer == owned_pointer;
    ps4abi_record("hmdio", "buffers result-guards-ok %d argument-guards-ok %d pointer-unchanged %d",
        result_guards, argument_guards, pointer_unchanged);
    /* Inspect our original storage, never follow a returned pointer. Zero
     * initialization means an unchanged zero is not proof of a kernel write. */
    for (unsigned i = 0; i < RESULT_BYTES; i++)
        ps4abi_record("hmdio", "buffer-byte offset 0x%02x value 0x%02x ioctl-success %d",
            i, (unsigned)result.bytes[i], !failed);
    for (unsigned i = 0; i < RESULT_BYTES; i++)
        result.bytes[i] = 0;
    argument.pointer = 0;
    owned_pointer = 0;

    ps4abi_record("hmdio", "close-enter path /dev/hmd_cmd fd %ld", fd);
    rc = ps4abi_syscall3(6, fd, 0, 0, &failed);
    ps4abi_record("hmdio", "close-return rc %ld errno %ld carry %d",
        failed ? -1L : rc, failed ? rc : 0L, failed);
    if (failed || rc != 0)
        cleanup_ok = 0;
    ps4abi_record("hmdio", "end opened 1 attempted 1 buffers-ok %d cleanup-ok %d",
        result_guards && argument_guards && pointer_unchanged, cleanup_ok);
}
