/* SPDX-License-Identifier: BSD-2-Clause
 * Live addresses in this own-fixture record belong in private VM traces only.
 */
#ifndef XLATE_LAZY_H
#define XLATE_LAZY_H

struct xlate_lazy_state {
    unsigned long slot, pending, continuation, plt0, resolver;
    unsigned long ordinal, handle;
};

int xlate_lazy_inspect(struct xlate_lazy_state *);
int xlate_lazy_call(void);

#endif
