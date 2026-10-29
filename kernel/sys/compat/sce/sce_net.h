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

/* READ 11.00 callers; provenance and ASSUMED semantics in s27-netcheck.md. */
struct sce_net_ifinfo {
	char name[16];
	uint8_t reserved0[16];
	uint32_t index;
	uint32_t reserved1;
	uint8_t inet[32];
	uint32_t flags;
	uint32_t kind;
	uint8_t mac[6];
	uint8_t reserved2[2];
	uint32_t mtu;
	uint8_t reserved3[388];
};
struct sce_net_registration {
	int32_t socket;
	uint32_t update;
};
struct sce_net_callback {
	struct sce_net_registration registration;
	uint64_t reserved;
	uint64_t events;
	int32_t error;
	uint32_t reserved2;
};
struct sce_net_dns_info {
	uint32_t address[2];
	uint8_t changed;
	uint8_t reserved[31];
};
#include <compat/sce/sce_net_layout.h>

#ifdef _KERNEL
struct thread;
int sce_net_local_ioctl(struct thread *, int, unsigned long, void *);
int sce_net_ioctl(struct thread *td, int fd, const void *data);
int sce_netif_socket(struct thread *);
int sce_netif_control(struct thread *, int, unsigned int, void *, unsigned int);
bool sce_netif_busy(void);
#endif
#endif
