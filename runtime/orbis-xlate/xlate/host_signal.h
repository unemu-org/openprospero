/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef XLATE_HOST_SIGNAL_H
#define XLATE_HOST_SIGNAL_H
#include <stdatomic.h>
#include <stddef.h>
#include <stdint.h>
#include <compat/sce/sce_xi.h>

/* Runtime slot, mirrored by signals.rs. K writes service on owner return. */
struct xlate_slot {
    _Atomic uintptr_t fault, exit;
    _Atomic uint32_t pending, depth;
    _Atomic uint64_t tid, sequence;
    _Atomic uint32_t fatal_reason, fatal_count, async_enabled;
    _Atomic uint32_t service;
    uint8_t reserved[8];
} __attribute__((aligned(64)));

/* x86jit's public repr(C) HostRegisters; unused amd64 fields stay zero. */
struct xlate_host_registers {
    uint64_t pc, sp, fp, lr, callee_saved[10], simd[8], scratch;
};
enum xlate_host_failure {
    XI_HOST_BAD_EVENT = 1,
    XI_HOST_RECURSION = 2,
    XI_HOST_NOT_OURS = 3,
    XI_HOST_RETURN_FAILED = 4,
    XI_ASYNC_EXIT_UNCONFIRMED = 5
};
_Static_assert(sizeof(struct xlate_slot) == XI_HOST_SLOT_SIZE, "slot size");
_Static_assert(_Alignof(struct xlate_slot) == XI_HOST_SLOT_ALIGN, "slot alignment");
_Static_assert(offsetof(struct xlate_slot, fault) == 0, "slot fault");
_Static_assert(offsetof(struct xlate_slot, exit) == 8, "slot exit");
_Static_assert(offsetof(struct xlate_slot, pending) == 16, "slot pending");
_Static_assert(offsetof(struct xlate_slot, depth) == 20, "slot depth");
_Static_assert(offsetof(struct xlate_slot, tid) == 24, "slot tid");
_Static_assert(offsetof(struct xlate_slot, sequence) == 32, "slot sequence");
_Static_assert(offsetof(struct xlate_slot, fatal_reason) == 40, "slot fatal reason");
_Static_assert(offsetof(struct xlate_slot, fatal_count) == 44, "slot fatal count");
_Static_assert(offsetof(struct xlate_slot, async_enabled) == 48, "slot async gate");
_Static_assert(offsetof(struct xlate_slot, service) == XI_SERVICE_WORD_OFFSET, "slot service");
_Static_assert(sizeof(struct xlate_host_registers) == 184, "HostRegisters size");
_Static_assert(offsetof(struct xlate_host_registers, scratch) == 176, "scratch");
_Static_assert(ATOMIC_POINTER_LOCK_FREE == 2 && ATOMIC_INT_LOCK_FREE == 2 &&
    ATOMIC_LONG_LOCK_FREE == 2, "callback atomics must be lock free");

uint32_t orbis_xlate_host_event(const struct xlate_slot *,
    const struct xi_host_event *, struct xlate_host_registers *);
void orbis_xlate_set_slot(const struct xlate_slot *);
void orbis_xlate_host_upcall(const struct xi_host_event *);
void orbis_xlate_host_return(const struct xi_host_event *) __attribute__((noreturn));
void orbis_xlate_host_trampoline(void);
#endif
