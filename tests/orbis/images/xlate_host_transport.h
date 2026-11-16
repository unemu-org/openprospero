/* SPDX-License-Identifier: BSD-2-Clause
 * Native-host fixture adapter for packet R's probe runner, NOT guest code.
 * R supplies live band storage and a raw tagged CTL invoker. No native host
 * ucontext layout or Rust handle representation is duplicated here.
 */
#ifndef XLATE_HOST_TRANSPORT_H
#define XLATE_HOST_TRANSPORT_H
#include <compat/sce/sce_xi.h>
struct m3_host_driver {
    /* Returns positive native errno, or zero. Callback MUST NOT turn a
     * successful HOST_SIGRETURN into a returning C call. */
    int (*ctl)(unsigned op, const uint64_t args[4]);
    /* During an upcall, record to preallocated storage only. The dispatcher
     * emits symbolic output later; no formatting/locks/allocation here. */
    void (*result)(const char *cell, int ok);
    struct xi_registration *scratch; /* descriptor in live writable band */
    struct xi_start *start; /* disjoint writable hole/band output */
};
/* Before registration on a fresh translated main thread; final positive
 * control registers it, proving the negative tests had valid resources. */
int m3_host_registration_cases(const struct m3_host_driver *,
    const struct xi_registration *valid);
/* Called in an actual HOST_FAULT/ASYNC upcall. Errors must leave the token
 * live; caller finishes with its ordinary, successful host return. */
int m3_host_active_token_cases(const struct m3_host_driver *, const struct xi_host_event *);
/* Called after a successful round trip in normal dispatcher context. */
int m3_host_replayed_token_case(const struct m3_host_driver *, uint64_t token, uint64_t context);
#endif
