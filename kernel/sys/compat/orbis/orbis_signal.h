/*-
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef _COMPAT_ORBIS_SIGNAL_H_
#define _COMPAT_ORBIS_SIGNAL_H_
void orbis_sendsig_abi(sig_t, ksiginfo_t *, sigset_t *);
/* Sony siginfo fields (S28, docs/research/s28-signal-frame.md); here so that
 * every architecture's build checks them (orbis_sysvec.c includes this file). */
_Static_assert(__offsetof(siginfo_t, si_code) == 8, "Sony siginfo code");
_Static_assert(__offsetof(siginfo_t, si_addr) == 0x18, "Sony siginfo address");
#endif
