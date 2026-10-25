/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Minimal 11.00 network initialization ABI; docs/research/t2-net-init.md.
 */
#ifndef _COMPAT_SCE_SCE_NET_H_
#define _COMPAT_SCE_SCE_NET_H_

#define SCE_NET_NAME_MAX 32       /* 31 characters plus NUL (orbsdk) */
#define SCE_NET_P2P_INIT 0x802450c9U

#define SCE_LOCAL_PEER_ENABLE 0x80049301UL
#define SCE_LOCAL_PEER_PID 0x40049303UL

#ifdef _KERNEL
struct thread;
int sce_net_local_ioctl(struct thread *, int, unsigned long, void *);
int sce_net_ioctl(struct thread *td, int fd, const void *data);
#endif
#endif
