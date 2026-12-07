/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Cable-less Orbis Ethernet and callback ABI. s27-netcheck.md, ADR-010.
 * No host interface, peer, bridge, DHCP client or packet transport.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/condvar.h>
#include <sys/eventhandler.h>
#include <sys/epoch.h>
#include <sys/fcntl.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/jail.h>
#include <sys/kernel.h>
#include <sys/khelp.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mbuf.h>
#include <sys/mutex.h>
#include <sys/module.h>
#include <sys/module_khelp.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/protosw.h>
#include <sys/refcount.h>
#include <sys/syscallsubr.h>
#include <sys/socket.h>
#include <sys/socketvar.h>
#include <sys/sockbuf.h>
#include <sys/sockio.h>
#include <sys/sx.h>
#include <sys/taskqueue.h>
#include <net/if.h>
#include <net/if_var.h>
#include <net/if_private.h>
#include <net/if_media.h>
#include <net/if_types.h>
#include <net/ethernet.h>
#include <net/vnet.h>
#include <netinet/in.h>
#include <compat/sce/sce_net.h>
#include <compat/orbis/orbis_proto.h>

struct net_callback {
	TAILQ_ENTRY(net_callback) entry;
	struct sx control;
	struct socket *so;
	int index;
	bool registered, outstanding;
	uint64_t pending, delivered, later;
};
struct net_vnet {
	struct sx create;
	struct mtx lock;
	struct cv drained;
	u_int ioctls;
	bool detaching;
	struct ifnet *ether;
	TAILQ_HEAD(, net_callback) callbacks;
	uint8_t policy[4][160], defaults[32];
};
VNET_DEFINE_STATIC(struct net_vnet, sce_net);
#define V_sce_net VNET(sce_net)
static eventhandler_tag link_tag, addr_tag, flags_tag;
static bool protocol_registered;
/* No automatic allocation on unrelated native sockets. Only our attach adds
 * OSD. khelp_destroy_osd(), in sodealloc(), frees it and drops h_refcount AFTER
 * sofree's last protosw access. No module callback drops the last reference. */
static struct helper socket_lifetime = {
	.h_name = "sce_net_socket",
	.h_flags = HELPER_NEEDS_OSD,
};
static bool lifetime_registered;
extern struct sysentvec orbis_sysvec;

bool
sce_netif_busy(void)
{
	return (refcount_load(&socket_lifetime.h_refcount) != 0);
}

static int
net_transmit(struct ifnet *ifp __unused, struct mbuf *m)
{
	m_freem(m);
	return (ENETDOWN);
}

static void
net_init(void *arg)
{
	struct ifnet *ifp = arg;
	if_setdrvflagbits(ifp, IFF_DRV_RUNNING, 0);
}

static int
net_ioctl_body(struct ifnet *ifp, u_long command, caddr_t data)
{
	struct ifdrv *d = (struct ifdrv *)data;
	struct ifmediareq *m = (struct ifmediareq *)data;
	uint32_t mode;
	int count, media;

	switch (command) {
	case SIOCGDRVSPEC: /* READ: N+237e0, nested 4-byte output. */
		if (d->ifd_cmd != 0x40200001UL)
			return (EOPNOTSUPP);
		if (d->ifd_len != sizeof(mode))
			return (EINVAL);
		/* Only bit 0 is sourced; this device never negotiates a speed. */
		mode = if_getlinkstate(ifp) == LINK_STATE_UP ? 1 : 0;
		return (copyout(&mode, d->ifd_data, sizeof(mode)));
	case SIOCGIFMEDIA:
		count = m->ifm_count;
		if (count < 0)
			return (EINVAL);
		m->ifm_current = IFM_ETHER | IFM_AUTO;
		m->ifm_active = IFM_ETHER | IFM_NONE;
		m->ifm_status = IFM_AVALID;
		m->ifm_mask = 0;
		m->ifm_count = 1;
		media = m->ifm_current;
		return (count == 0 ? 0 : copyout(&media, m->ifm_ulist, sizeof(media)));
	case SIOCSIFFLAGS:
		if_setdrvflagbits(ifp,
		    (if_getflags(ifp) & IFF_UP) ? IFF_DRV_RUNNING : 0,
		    (if_getflags(ifp) & IFF_UP) ? 0 : IFF_DRV_RUNNING);
		return (0);
	default:
		return (ether_ioctl(ifp, command, data));
	}
}

static int
net_ioctl(struct ifnet *ifp, u_long command, caddr_t data)
{
	struct net_vnet *net = if_getsoftc(ifp);
	int error;

	mtx_lock(&net->lock);
	if (net->detaching) {
		mtx_unlock(&net->lock);
		return (ENXIO);
	}
	net->ioctls++;
	mtx_unlock(&net->lock);
	error = net_ioctl_body(ifp, command, data);
	mtx_lock(&net->lock);
	if (--net->ioctls == 0)
		cv_broadcast(&net->drained);
	mtx_unlock(&net->lock);
	return (error);
}

/* Called with the caller's VNET selected. Allocation is serialized, and the
 * published ifnet lives until VNET teardown. No host namespace lookup. */
static int
net_ensure(struct thread *td)
{
	struct ifnet *ifp;
	struct ether_addr mac;

	if (!jailed(td->td_ucred) || IS_DEFAULT_VNET(curvnet) ||
	    td->td_ucred->cr_prison->pr_vnet != curvnet)
		return (EPERM);
	sx_xlock(&V_sce_net.create);
	if (V_sce_net.ether == NULL) {
		ifp = ifunit_ref("eth0");
		if (ifp != NULL) {
			if_rele(ifp);
			sx_xunlock(&V_sce_net.create);
			return (EEXIST);
		}
		ifp = if_alloc(IFT_ETHER);
		if (ifp == NULL) {
			sx_xunlock(&V_sce_net.create);
			return (ENOMEM);
		}
		if_initname(ifp, "eth", 0);
		if_setsoftc(ifp, &V_sce_net);
		if_setflags(ifp, IFF_BROADCAST | IFF_SIMPLEX | IFF_MULTICAST);
		if_setinitfn(ifp, net_init);
		if_setioctlfn(ifp, net_ioctl);
		if_settransmitfn(ifp, net_transmit);
		if_setqflushfn(ifp, if_qflush);
		ether_gen_addr(ifp, &mac);
		ether_ifattach(ifp, mac.octet);
		if_link_state_change(ifp, LINK_STATE_DOWN);
		/* A console's eth0 exists from boot, so no callback ever sees its
		 * creation. if_link_state_change() delivers the link event from
		 * taskqueue_swi; finish it while eth0 is unpublished, where
		 * net_event() ignores it. Otherwise a callback registered right
		 * after this lazy creation could receive a spurious link change
		 * (MEASURED op-c1b.42: gate 20261116-231328, events 0x4 during
		 * netcheck's empty polls with eth0 still down). */
		taskqueue_drain(taskqueue_swi, &ifp->if_linktask);
		mtx_lock(&V_sce_net.lock);
		V_sce_net.ether = ifp;
		mtx_unlock(&V_sce_net.lock);
	}
	sx_xunlock(&V_sce_net.create);
	return (0);
}

/* One coalesced readiness record, protected by the VNET lock. Native socket
 * knotes/selinfo own wakeup and close, dup and fork lifetime semantics. */
static void
net_ready(struct net_callback *cb)
{
	struct mbuf *m;

	SOCK_RECVBUF_LOCK(cb->so);
	if (cb->pending == 0 && cb->later == 0) {
		sbflush_locked(&cb->so->so_rcv);
		cb->so->so_rerror = 0;
	} else if (cb->so->so_rcv.sb_mb == NULL) {
		m = m_get(M_NOWAIT, MT_DATA);
		if (m != NULL) {
			m->m_len = 1;
			*mtod(m, uint8_t *) = 0;
			sbappendrecord_locked(&cb->so->so_rcv, m);
			cb->so->so_rerror = 0;
		} else
			cb->so->so_rerror = ENOBUFS;
	}
	sorwakeup_locked(cb->so); /* unlocks receive buffer */
}

static void
net_event(struct ifnet *ifp, uint64_t bits)
{
	struct net_callback *cb;

	CURVNET_SET(if_getvnet(ifp));
	mtx_lock(&V_sce_net.lock);
	if (ifp == V_sce_net.ether) {
		TAILQ_FOREACH(cb, &V_sce_net.callbacks, entry) {
			/* READ: S+2dbbfa qualifies configuration results by the
			 * concrete interface. The -1 subscription is a separate global
			 * event namespace, not a wildcard for wired operation results. */
			if (!cb->registered || cb->index != if_getindex(ifp))
				continue;
			/* Preserve arrivals during a callback across its acknowledgement. */
			cb->later |= bits;
			net_ready(cb);
		}
	}
	mtx_unlock(&V_sce_net.lock);
	CURVNET_RESTORE();
}

static void
net_link(void *arg __unused, struct ifnet *ifp, int state __unused)
{
	/* READ: S+2dba02 handles low nibble by querying actual Ethernet mode.
	 * ASSUMED: use bit 4 as the link-change member of that group. */
	net_event(ifp, 4);
}

static void
net_addr(void *arg __unused, struct ifnet *ifp, struct ifaddr *ifa __unused,
    int event)
{
	/* READ: S+2dbbbb/2dbbc7 configuration-result group;
	 * ASSUMED mapping of native IPv4 address changes to that group. */
	if (ifa->ifa_addr->sa_family == AF_INET)
		net_event(ifp, event == IFADDR_EVENT_ADD ? 0x20000000 : 0x40000000);
}

static void
net_flags(void *arg __unused, struct ifnet *ifp, int event)
{
	/* READ: N+12577 requests UP; S+2d85ae..2d85db then waits for
	 * configuration completion, not a carrier change. S+2dbbbb maps
	 * 0x20000000 to success and +2dbbc7 maps 0x40000000 to stopped.
	 * INFERRED producer mapping: native if_up/if_down completion hooks.
	 * Carrier remains independently reported by if_getlinkstate(). */
	if (event == IFNET_EVENT_UP || event == IFNET_EVENT_DOWN)
		net_event(ifp, event == IFNET_EVENT_UP ? 0x20000000 : 0x40000000);
}

static void
net_socket_destroy(struct socket *so)
{
	struct net_callback *cb = so->so_emuldata;

	CURVNET_SET(so->so_vnet);
	mtx_lock(&V_sce_net.lock);
	TAILQ_REMOVE(&V_sce_net.callbacks, cb, entry);
	mtx_unlock(&V_sce_net.lock);
	sx_destroy(&cb->control);
	/* cb stays in socket OSD until sodealloc's native Khelp completion. */
	so->so_emuldata = NULL;
	CURVNET_RESTORE();
}

static int
net_socket_attach(struct socket *so, int protocol, struct thread *td)
{
	struct net_callback *cb;
	int error;

	/* Registration lives in FreeBSD's domain table; admission belongs only
	 * to Orbis. Native FreeBSD processes cannot create the Sony protocol. */
	if (td->td_proc->p_sysent != &orbis_sysvec)
		return (EPROTONOSUPPORT);
	/* pffindproto() treats a requested zero as a wildcard. Preserve the
	 * measured unsupported-type result for (AF_INET, 12, 0). */
	if (protocol != 241)
		return (EPROTOTYPE);
	error = net_ensure(td);
	if (error != 0)
		return (error);
	error = soreserve(so, 1024, 1024); /* ASSUMED resource bound. */
	if (error != 0)
		return (error);
	cb = uma_zalloc(socket_lifetime.h_zone, M_WAITOK | M_ZERO);
	error = osd_set(OSD_KHELP, &so->osd, socket_lifetime.h_id, cb);
	if (error != 0) {
		uma_zfree(socket_lifetime.h_zone, cb);
		return (error);
	}
	refcount_acquire(&socket_lifetime.h_refcount);
	sx_init(&cb->control, "sce net control");
	cb->so = so;
	SOCK_LOCK(so);
	so->so_emuldata = cb;
	sodtor_set(so, net_socket_destroy);
	SOCK_UNLOCK(so);
	mtx_lock(&V_sce_net.lock);
	TAILQ_INSERT_TAIL(&V_sce_net.callbacks, cb, entry);
	mtx_unlock(&V_sce_net.lock);
	return (0);
}

static int
net_send(struct socket *so __unused, struct sockaddr *addr __unused,
    struct uio *uio __unused, struct mbuf *m, struct mbuf *control,
    int flags __unused, struct thread *td __unused)
{
	if (m != NULL)
		m_freem(m);
	if (control != NULL)
		m_freem(control);
	return (EOPNOTSUPP);
}

static int
net_receive(struct socket *so __unused, struct sockaddr **addr __unused,
    struct uio *uio __unused, struct mbuf **m __unused,
    struct mbuf **control __unused, int *flags __unused)
{
	return (EOPNOTSUPP);
}

static struct protosw net_protocol = {
	.pr_type = 12,
	.pr_protocol = 241,
	.pr_flags = PR_ATOMIC,
	.pr_attach = net_socket_attach,
	.pr_sosend = net_send,
	.pr_soreceive = net_receive,
};

int
sce_netif_socket(struct thread *td)
{
	return (kern_socket(td, AF_INET, 12, 241));
}

int
sys_orbis_netgetiflist(struct thread *td, struct orbis_netgetiflist_args *uap)
{
	struct sce_net_ifinfo info;
	struct epoch_tracker et;
	struct ifaddr *ifa;
	struct ifnet *ifp;
	int error;

	if (uap->flags != 0)
		return (EOPNOTSUPP);
	if (uap->count < 0 || (uap->buf == NULL && uap->count != 0))
		return (EINVAL);
	CURVNET_SET(TD_TO_VNET(td));
	error = net_ensure(td);
	if (error == 0 && uap->buf != NULL && uap->count > 0) {
		ifp = V_sce_net.ether;
		bzero(&info, sizeof(info));
		strlcpy(info.name, if_name(ifp), sizeof(info.name));
		info.index = if_getindex(ifp);
		/* Same combined software/driver flags as native SIOCGIFFLAGS. */
		info.flags = if_getflags(ifp) | if_getdrvflags(ifp);
		/* N+f568 indexes the kind table: 1 is printed as Ethernet. */
		info.kind = 1;
		bcopy(if_getlladdr(ifp), info.mac, sizeof(info.mac));
		/* READ width/offset S+2ddd5e; MTU meaning is ASSUMED. */
		info.mtu = if_getmtu(ifp);
		/* N+f66e/f6a7: two 16-byte IPv4 slots, address at +0 and
		 * mask at +12. Empty slots and selection of the first address
		 * are ASSUMED. This cable-less device normally has no address. */
		NET_EPOCH_ENTER(et);
		CK_STAILQ_FOREACH(ifa, &ifp->if_addrhead, ifa_link) {
			if (ifa->ifa_addr->sa_family != AF_INET)
				continue;
			bcopy(&((struct sockaddr_in *)ifa->ifa_addr)->sin_addr,
			    info.inet, 4);
			bcopy(&((struct sockaddr_in *)ifa->ifa_netmask)->sin_addr,
			    info.inet + 12, 4);
			if (ifa->ifa_dstaddr != NULL)
				bcopy(&((struct sockaddr_in *)ifa->ifa_dstaddr)->sin_addr,
				    info.inet + 4, 4);
			break;
		}
		NET_EPOCH_EXIT(et);
		error = copyout(&info, uap->buf, sizeof(info));
	}
	if (error == 0)
		td->td_retval[0] = 1;
	CURVNET_RESTORE();
	return (error);
}

static int
net_callback_control(struct thread *td, int index, unsigned int op,
    void *buf, unsigned int size)
{
	struct sce_net_callback block;
	struct net_callback *cb;
	struct socket *so;
	struct file *fp;
	cap_rights_t rights;
	int error;

	if (size != (op == 0x20000003 ? 8 : 32))
		return (EINVAL);
	bzero(&block, sizeof(block));
	error = copyin(buf, &block, size);
	if (error != 0)
		return (error);
	if (block.registration.update > 1 || block.reserved != 0 ||
	    block.error != 0 || block.reserved2 != 0)
		return (EINVAL);
	error = getsock(td, block.registration.socket,
	    cap_rights_init_one(&rights, CAP_IOCTL), &fp);
	if (error != 0)
		return (error);
	so = fp->f_data;
	if (so->so_dtor != net_socket_destroy || so->so_vnet != curvnet) {
		error = EINVAL;
		goto done;
	}
	cb = so->so_emuldata;
	/* getsock's file reference keeps cb alive while this sleep lock covers
	 * copyout as well as state changes through dup/fork descriptors. */
	sx_xlock(&cb->control);
	mtx_lock(&V_sce_net.lock);
	if (op == 0x20000003) {
		if (index != -1 && index != if_getindex(V_sce_net.ether))
			error = ENXIO;
		else if (cb->registered && cb->index != index)
			error = EINVAL;
		else {
			cb->index = index;
			cb->registered = true;
		}
	} else if (!cb->registered || cb->index != index)
		error = EINVAL;
	else if (op == 0x10000002) {
		/* Repeated nonempty queries share one immutable snapshot.
		 * Failed delivery must never expand what an earlier ack can clear.
		 * Events arriving during copyout stay in later, even the same bit. */
		if (!cb->outstanding) {
			cb->pending |= cb->later;
			cb->later = 0;
		}
		block.events = cb->outstanding ? cb->delivered : cb->pending;
	} else {
		/* Callback return is the unconsumed mask (S+2dbb34); only bits
		 * delivered to this callback can be retained. New arrivals survive. */
		if (!cb->outstanding || (block.events & ~cb->delivered) != 0)
			error = EINVAL;
		else {
			cb->pending = block.events;
			cb->delivered = 0;
			cb->outstanding = false;
			net_ready(cb);
		}
	}
	mtx_unlock(&V_sce_net.lock);
	if (error == 0 && op == 0x10000002) {
		error = copyout(&block, buf, sizeof(block));
		if (error == 0) {
			mtx_lock(&V_sce_net.lock);
			cb->delivered = block.events;
			/* READ N+5620..5627: libSceNet skips acknowledgement
			 * for an empty mask. Such a poll must not pin zero forever
			 * over later events, including arrivals during this copy. */
			cb->outstanding = block.events != 0;
			mtx_unlock(&V_sce_net.lock);
		}
	}
	sx_xunlock(&cb->control);
done:
	fdrop(fp, td);
	return (error);
}

int
sce_netif_control(struct thread *td, int index, unsigned int op,
    void *buf, unsigned int size)
{
	uint8_t bytes[160], expected[160];
	uint32_t selector, words[2];
	uint64_t traffic[8];
	struct sce_net_dns_info dns;
	int error;

	if (op != 2 && op != 0x20000002 && op != 0x20000010 &&
	    op != 0x20000003 && op != 0x10000002 && op != 0x20000005 &&
	    op != 0x20000012 && op != 0x20000025 && op != 0x10000028)
		return (ENOSYS);
	CURVNET_SET(TD_TO_VNET(td));
	error = net_ensure(td);
	if (error != 0)
		goto done;
	if (op == 0x20000010) {
		/* READ: N+23920..2394f explicitly requests a wired link
		 * snapshot with a zero 4-byte input; S+2d8635 waits for it.
		 * Notify the existing subscription, which re-queries the real
		 * driver mode. No carrier transition or IPMI reply is invented. */
		if (index != if_getindex(V_sce_net.ether) || size != 4)
			error = EINVAL;
		else if ((error = copyin(buf, words, 4)) == 0) {
			if (words[0] != 0)
				error = EOPNOTSUPP;
			else if (if_getlinkstate(V_sce_net.ether) != LINK_STATE_DOWN)
				error = EOPNOTSUPP;
			else
				net_event(V_sce_net.ether, 4);
		}
		goto done;
	}
	if (op == 2 || op == 0x20000002) {
		/* READ: sceNetGetDnsInfo, N+4b1a..4b79. Output only: the
		 * caller does not initialize its 40-byte scratch block. No DHCP
		 * or resolver configuration exists on this carrier-less ifnet.
		 * Never substitute interface/host addresses for DNS servers.
		 * ASSUMED: no cache-change indication and zero unused bytes. */
		if (index != -1 || size != sizeof(dns))
			error = EINVAL;
		else if (if_getlinkstate(V_sce_net.ether) != LINK_STATE_DOWN)
			error = EOPNOTSUPP;
		else {
			bzero(&dns, sizeof(dns));
			if (op == 2)
				error = copyout(&dns, buf, sizeof(dns));
			else {
				/* READ: N+4bf5..4c1c setter; S+2ddcc7 clears the
				 * pair during teardown. Admit only that empty config.
				 * The owned no-link device already has no resolvers. */
				error = copyin(buf, bytes, sizeof(dns));
				if (error == 0 && memcmp(bytes, &dns, sizeof(dns)) != 0)
					error = EOPNOTSUPP;
			}
		}
		goto done;
	}
	if (op == 0x20000003 || op == 0x10000002 || op == 0x20000005) {
		error = net_callback_control(td, index, op, buf, size);
		goto done;
	}
	if (index != -1 || size != (op == 0x20000012 ? 160 :
	    op == 0x20000025 ? 32 : 64)) {
		error = EINVAL;
		goto done;
	}
	error = copyin(buf, bytes, size);
	if (error != 0)
		goto done;
	bzero(expected, sizeof(expected));
	if (op == 0x20000012) {
		bcopy(bytes + 8, &selector, sizeof(selector));
		if (selector != 0 && selector != 1 && selector != 16 && selector != 17) {
			error = EOPNOTSUPP;
			goto done;
		}
		words[0] = 0x100;
		words[1] = selector;
		bcopy(words, expected + 4, sizeof(words));
		words[0] = selector == 16 ? 0x10000 : selector == 1 ? 0x40000000 : 0;
		bcopy(words, expected + 36, 4);
		words[0] = selector == 16 ? 0x40000 : words[0];
		bcopy(words, expected + 100, 4);
		if (selector == 17) {
			expected[42] = 30;
			expected[106] = 30;
		}
		/* READ: NPXS21006 11.00 +b993..b9e1 sets policy 1 with
		 * +36 = 0x00c00000, +100 = 0, then exits on any negative
		 * result. Admit that exact additional shape using the existing
		 * per-VNET storage. ASSUMED: success on this cable-less
		 * backend, with no packets to shape; not a retail measurement.
		 * Evidence/limits: t6-library-census.md, NPXS21006 (op-q8o.21). */
		if (selector == 1 && memcmp(bytes, expected, 160) != 0) {
			words[0] = 0x00c00000;
			bcopy(words, expected + 36, 4);
			bzero(expected + 100, 4);
		}
		/* OBSERVED: original NPXS21010 on OpenProspero, captures cn1/co1
		 * (2026-12-07): policy 1, +36 = 0x100000, +100 = 0xf00000,
		 * all other words as above. Not a retail measurement. Admit only
		 * this exact third layout; the same ASSUMED storage-only success
		 * applies. Evidence/limits: s37-cloud-loop.md (op-1y2.48). */
		if (selector == 1 && memcmp(bytes, expected, 160) != 0) {
			words[0] = 0x100000;
			bcopy(words, expected + 36, 4);
			words[0] = 0xf00000;
			bcopy(words, expected + 100, 4);
		}
		if (memcmp(bytes, expected, 160) != 0)
			error = EOPNOTSUPP;
		else {
			mtx_lock(&V_sce_net.lock);
			bcopy(bytes, V_sce_net.policy[selector == 16 ? 2 : selector == 17 ? 3 : selector], 160);
			mtx_unlock(&V_sce_net.lock);
		}
	} else if (op == 0x20000025) {
		words[0] = 16;
		words[1] = 4;
		bcopy(words, expected, sizeof(words));
		if (memcmp(bytes, expected, 32) != 0)
			error = EOPNOTSUPP;
		else {
			mtx_lock(&V_sce_net.lock);
			bcopy(bytes, V_sce_net.defaults, 32);
			mtx_unlock(&V_sce_net.lock);
		}
	} else {
		/* READ: S+2d4df5 presets selector 0xffff00; +2d4e12 consumes
		 * the two 64-bit totals at +16/+24. ASSUMED RX/TX ordering. */
		words[0] = 0xffff00;
		bcopy(words, expected, 4);
		if (memcmp(bytes, expected, 64) != 0)
			error = EOPNOTSUPP;
		else {
			bzero(traffic, sizeof(traffic));
			traffic[0] = words[0];
			traffic[2] = if_getcounter(V_sce_net.ether, IFCOUNTER_IBYTES);
			traffic[3] = if_getcounter(V_sce_net.ether, IFCOUNTER_OBYTES);
			error = copyout(traffic, buf, sizeof(traffic));
		}
	}
done:
	if (error == 0)
		td->td_retval[0] = 0;
	CURVNET_RESTORE();
	return (error);
}

static void
net_vnet_init(const void *arg __unused)
{
	sx_init(&V_sce_net.create, "sce net create");
	mtx_init(&V_sce_net.lock, "sce net callbacks", NULL, MTX_DEF);
	cv_init(&V_sce_net.drained, "sce net ioctls");
	TAILQ_INIT(&V_sce_net.callbacks);
}
VNET_SYSINIT(sce_net, SI_SUB_PSEUDO, SI_ORDER_ANY, net_vnet_init, NULL);

static void
net_vnet_uninit(const void *arg __unused)
{
	KASSERT(TAILQ_EMPTY(&V_sce_net.callbacks), ("live Orbis net callbacks"));
	if (V_sce_net.ether != NULL) {
		mtx_lock(&V_sce_net.lock);
		V_sce_net.detaching = true;
		mtx_unlock(&V_sce_net.lock);
		ether_ifdetach(V_sce_net.ether);
		/* VNET shutdown's abbreviated if_detach skips if_dead. */
		if_dead(V_sce_net.ether);
		if_setinitfn(V_sce_net.ether, NULL);
		NET_EPOCH_WAIT();
		mtx_lock(&V_sce_net.lock);
		while (V_sce_net.ioctls != 0)
			cv_wait(&V_sce_net.drained, &V_sce_net.lock);
		mtx_unlock(&V_sce_net.lock);
		/* if_detach replaces dispatch with kernel ifdead functions and
		 * drains network epochs, but not sleeping ifioctl callers. Their
		 * ifunit_ref reference covers even pre-entry and return tails.
		 * Keep softc/locks alive until those native references are gone. */
		while (refcount_load(&V_sce_net.ether->if_refcount) != 1)
			pause("scenetref", 1);
		if_free(V_sce_net.ether);
		V_sce_net.ether = NULL;
	}
	mtx_destroy(&V_sce_net.lock);
	cv_destroy(&V_sce_net.drained);
	sx_destroy(&V_sce_net.create);
}
VNET_SYSUNINIT(sce_net, SI_SUB_INIT_IF, SI_ORDER_FIRST, net_vnet_uninit, NULL);

static void
net_events_init(void *arg __unused)
{
	int error;

	socket_lifetime.h_zone = uma_zcreate("sce net socket",
	    sizeof(struct net_callback), NULL, NULL, NULL, NULL, UMA_ALIGN_PTR, 0);
	error = khelp_register_helper(&socket_lifetime);
	if (error != 0)
		panic("sce: cannot register socket lifetime helper: %d", error);
	lifetime_registered = true;
	error = protosw_register(&inetdomain, &net_protocol);
	protocol_registered = error == 0;
	if (error != 0)
		printf("sce: cannot register network event protocol: %d\n", error);
	link_tag = EVENTHANDLER_REGISTER(ifnet_link_event, net_link, NULL, EVENTHANDLER_PRI_ANY);
	addr_tag = EVENTHANDLER_REGISTER(ifaddr_event_ext, net_addr, NULL, EVENTHANDLER_PRI_ANY);
	flags_tag = EVENTHANDLER_REGISTER(ifnet_event, net_flags, NULL, EVENTHANDLER_PRI_ANY);
}
SYSINIT(sce_net_events, SI_SUB_PROTO_END, SI_ORDER_ANY, net_events_init, NULL);

static void
net_events_uninit(void *arg __unused)
{
	int error;

	EVENTHANDLER_DEREGISTER(ifnet_link_event, link_tag);
	EVENTHANDLER_DEREGISTER(ifaddr_event_ext, addr_tag);
	EVENTHANDLER_DEREGISTER(ifnet_event, flags_tag);
	if (protocol_registered) {
		(void)protosw_unregister(&net_protocol);
		protocol_registered = false;
		/* pffindproto has no dispatch rundown. Conservatively allow one
		 * second for rejected native attaches fetched before unregister.
		 * This bounded dispatch grace is not an epoch guarantee. */
		pause("scenetproto", hz);
	}
	if (lifetime_registered) {
		/* The helper-list write lock also drains native OSD completion. */
		error = khelp_deregister_helper(&socket_lifetime);
		if (error != 0)
			panic("sce: live socket OSD at unload: %d", error);
		lifetime_registered = false;
		uma_zdestroy(socket_lifetime.h_zone);
	}
}
SYSUNINIT(sce_net_events, SI_SUB_PROTO_END, SI_ORDER_ANY, net_events_uninit, NULL);
