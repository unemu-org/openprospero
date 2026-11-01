/*-
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef _COMPAT_ORBIS_SIGNAL_H_
#define _COMPAT_ORBIS_SIGNAL_H_
void orbis_sendsig_abi(sig_t, ksiginfo_t *, sigset_t *);
#endif
