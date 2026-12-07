/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Sony IPMI transport, steps 1–8 (evidence: t2-ipmi-step7.md/step57.md).
 * No service methods live here.
 * One mutex per jail-tree domain; copyin/out and M_WAITOK outside it.
 * Registry/publication, syscall waiter and copy reservations own references.
 * Connections own endpoints; endpoint backlinks do not own connections.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/condvar.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/refcount.h>
#include <sys/sdt.h>
#include <sys/signalvar.h>
#include <sys/sx.h>
#include <sys/ucred.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_ipmi.h>
#include <compat/orbis/orbis_proto.h>

static MALLOC_DEFINE(M_IPMI, "sce_ipmi", "Sony IPMI transport");
#define IPMI_DESCS 64
#define IPMI_FLAGS 1024
#define IPMI_QUEUES 32
#define IPMI_PAYLOAD (1024 * 1024)
#define IPMI_OWNER_BYTES (16 * 1024 * 1024)
#define IPMI_DOMAIN_BYTES (64 * 1024 * 1024)
#define IPMI_OWNER_OBJECTS 4096
#define IPMI_DOMAIN_OBJECTS 65536
/* ASSUMED abandonment grace, not a method execution timeout (op-hdt.24). */
#define IPMI_RETAIN_GRACE SBT_1S

/* Opt-in transport diagnostics; endpoint memory is pinned for the probe.
 * No kernel log on the retry path. Enable sce:::ipmi-connect-failed. */
SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE4(sce, , , ipmi__connect__failed, "pid_t", "uint32_t",
    "char *", "int");

enum ipmi_type { IPMI_SERVER, IPMI_CLIENT, IPMI_SESSION };
enum ipmi_state { IPMI_QUEUED, IPMI_DELIVERING, IPMI_DELIVERED,
    IPMI_DONE, IPMI_CANCELLED };
struct ipmi_object;
struct ipmi_connection;
struct ipmi_request;
TAILQ_HEAD(ipmi_objects, ipmi_object);
TAILQ_HEAD(ipmi_connections, ipmi_connection);
TAILQ_HEAD(ipmi_requests, ipmi_request);
struct sce_ipmi_domain {
	struct mtx lock;
	struct cv changed;
	u_int refs;
	uint32_t next_kid, next_context, objects;
	size_t bytes;
	uint64_t sequence;
	struct ipmi_objects ids, garbage_objects;
	struct ipmi_connections connections, garbage_connections;
	struct ipmi_requests requests, garbage_requests;
};
struct sce_ipmi_owner {
	struct sce_ipmi_domain *domain;
	u_int refs;
	bool dead;
	pid_t pid;
	uint32_t proc_type; /* 464: immutable image classification; see below */
	uint32_t objects;
	size_t bytes;
};
struct ipmi_object {
	TAILQ_ENTRY(ipmi_object) link;
	struct sce_ipmi_owner *owner;
	struct ipmi_connection *connection; /* weak */
	u_int refs;
	uint32_t kid, lost_context_limit;
	enum ipmi_type type;
	bool live, wake_pending, wake_busy, connecting, peer_lost;
	uint64_t wake_sequence;
	uint64_t object, user_data;
	char name[256];
	union {
		struct sce_ipmi_server_config server;
		struct sce_ipmi_client_config client;
	} config;
};
/* Queue accounting is a bounded DESIGN policy, not measured retail packing.
 * Unknown full admission and zero-length rules return explicit ENOSYS. */
struct ipmi_message {
	STAILQ_ENTRY(ipmi_message) link;
	size_t length;
	unsigned char data[];
};
STAILQ_HEAD(ipmi_messages, ipmi_message);
struct ipmi_queue {
	struct ipmi_messages messages;
	size_t bytes;
	bool busy;
};
struct ipmi_connection {
	TAILQ_ENTRY(ipmi_connection) link;
	struct ipmi_object *server, *client, *session;
	struct sce_ipmi_owner *payer;
	u_int refs;
	bool live, established, terminated, disconnecting;
	bool client_dead, death_pending, busy_disconnect;
	uint32_t async_slots, sync_slots;
	uint64_t flags[IPMI_FLAGS];
	struct ipmi_queue queues[IPMI_QUEUES];
};
struct ipmi_request {
	TAILQ_ENTRY(ipmi_request) link;
	struct ipmi_connection *connection;
	struct ipmi_object *server;
	struct sce_ipmi_owner *payer;
	u_int refs;
	bool registered, reply_busy, invoke_busy, resumable, interrupted;
	bool async_slot, sync_slot, callback_done, callback_busy, consumed;
	/* method identifies the request/444; response_method is valid at DONE. */
	uint32_t context, method, response_method, event_index;
	uint64_t event_bits;
	enum ipmi_state state;
	uint32_t kind;
	lwpid_t receiver, caller;
	struct ipmi_caller *caller_lifetime;
	bool caller_revoked;
	sbintime_t retained_until;
	int error, result;
	uint64_t sequence;
	size_t charge, length, reply_capacity;
	uint32_t outputs;
	uint64_t capacity[IPMI_DESCS], actual[IPMI_DESCS];
	/* Sync reply storage holds client output prefill until delivery; only
	 * a reply to DELIVERED may replace it with the completed response. */
	unsigned char *wire, *reply, *scratch;
};
/* OSD owns one reference for this thread lifetime; retained requests pin the
 * identity past thread destruction, so neither a TID nor a thread address can
 * reuse it. This object contains no thread or userspace pointers. */
struct ipmi_caller {
	u_int refs;
};
static int ipmi_slot, ipmi_caller_slot;

static void
ipmi_caller_drop(void *arg)
{
	struct ipmi_caller *caller = arg;

	if (caller != NULL && refcount_release(&caller->refs))
		free(caller, M_IPMI);
}

static struct ipmi_caller *
ipmi_caller(struct thread *td)
{
	struct ipmi_caller *caller;
	void **rsv;

	caller = osd_thread_get(td, ipmi_caller_slot);
	if (caller == NULL) {
		caller = malloc(sizeof(*caller), M_IPMI, M_WAITOK);
		refcount_init(&caller->refs, 1);
		rsv = osd_reserve(ipmi_caller_slot);
		(void)osd_thread_set_reserved(td, ipmi_caller_slot, rsv, caller);
	}
	return (caller);
}
#define IPMI_FATAL_ACK (-444)
#define IPMI_FATAL_RECEIVE (-201)

/* C7/C7d owner decision: an internal service exception kills its caller,
 * never the kernel. FreeBSD has no Sony exception namespace; retain the
 * measured exception/option in the diagnostic and use its fatal SIGABRT
 * process path, after all syscall references and locks have been released. */
static void
ipmi_fatal(struct thread *td, uint32_t option)
{
	printf("_ipmimgrRaiseException(), signo=0xa0020320, opt32=0x%08x\n",
	    option);
	PROC_LOCK(td->td_proc);
	sigexit(td, SIGABRT);
}

static void
ipmi_domain_drop(void *arg)
{
	struct sce_ipmi_domain *d = arg;
	if (!refcount_release(&d->refs))
		return;
	KASSERT(TAILQ_EMPTY(&d->ids) && TAILQ_EMPTY(&d->requests) &&
	    TAILQ_EMPTY(&d->connections) && d->bytes == 0, ("IPMI domain leak"));
	cv_destroy(&d->changed);
	mtx_destroy(&d->lock);
	free(d, M_IPMI);
}

static struct prison *
ipmi_root(struct prison *pr)
{
	while (pr != &prison0 && pr->pr_parent != &prison0)
		pr = pr->pr_parent;
	return (pr);
}

/* The caller's credential pins the whole ancestor chain. Reserve OSD storage
 * before pr_mtx; a losing allocation never replaces a published domain. */
static struct sce_ipmi_domain *
ipmi_domain(struct thread *td)
{
	struct prison *pr = ipmi_root(td->td_ucred->cr_prison);
	struct sce_ipmi_domain *d, *fresh;
	void **rsv;
	fresh = malloc(sizeof(*fresh), M_IPMI, M_WAITOK | M_ZERO);
	mtx_init(&fresh->lock, "sce_ipmi", NULL, MTX_DEF);
	cv_init(&fresh->changed, "ipmi");
	refcount_init(&fresh->refs, 1); /* OSD */
	fresh->next_kid = 1;
	fresh->next_context = 1;
	TAILQ_INIT(&fresh->ids);
	TAILQ_INIT(&fresh->garbage_objects);
	TAILQ_INIT(&fresh->garbage_connections);
	TAILQ_INIT(&fresh->garbage_requests);
	TAILQ_INIT(&fresh->connections);
	TAILQ_INIT(&fresh->requests);
	rsv = osd_reserve(ipmi_slot);
	mtx_lock(&pr->pr_mtx);
	d = osd_jail_get(pr, ipmi_slot);
	if (d == NULL) {
		d = fresh;
		fresh = NULL;
		(void)osd_jail_set_reserved(pr, ipmi_slot, rsv, d);
		rsv = NULL;
	}
	refcount_acquire(&d->refs);
	mtx_unlock(&pr->pr_mtx);
	if (rsv != NULL)
		osd_free_reserved(rsv);
	if (fresh != NULL)
		ipmi_domain_drop(fresh);
	return (d);
}

static void
ipmi_owner_drop(struct sce_ipmi_owner *o)
{
	if (refcount_release(&o->refs)) {
		ipmi_domain_drop(o->domain);
		free(o, M_IPMI);
	}
}

static struct sce_ipmi_owner *
ipmi_owner(struct thread *td, struct sce_proc *sp)
{
	struct sce_ipmi_owner *o, *fresh;
	sx_slock(&sp->lock);
	o = sp->ipmi;
	if (o != NULL)
		refcount_acquire(&o->refs);
	sx_sunlock(&sp->lock);
	if (o != NULL)
		return (o);
	fresh = malloc(sizeof(*fresh), M_IPMI, M_WAITOK | M_ZERO);
	fresh->domain = ipmi_domain(td);
	fresh->pid = td->td_proc->p_pid;
	refcount_init(&fresh->refs, 1);
	sx_xlock(&sp->lock);
	o = sp->ipmi;
	if (o == NULL) {
		/* ASSUMED 464 policy: the loader's listed system profiles are
		 * privileged (1), the default/title profile is not (0). These
		 * synthetic values are not budget ptype or syscall 612 flags.
		 * Snapshot under the image lock; never look up a reusable PID or
		 * trust client-supplied configuration. s27-after-eula.md. */
		fresh->proc_type = sp->title ? 0 : 1;
		o = sp->ipmi = fresh;
		fresh = NULL;
	}
	refcount_acquire(&o->refs); /* syscall */
	sx_xunlock(&sp->lock);
	if (fresh != NULL)
		ipmi_owner_drop(fresh);
	return (o);
}

static int
ipmi_charge(struct sce_ipmi_owner *o, size_t bytes)
{
	struct sce_ipmi_domain *d = o->domain;
	mtx_assert(&d->lock, MA_OWNED);
	if (bytes > IPMI_OWNER_BYTES - o->bytes ||
	    bytes > IPMI_DOMAIN_BYTES - d->bytes)
		return (ENOSPC);
	o->bytes += bytes;
	d->bytes += bytes;
	return (0);
}
static void
ipmi_uncharge(struct sce_ipmi_owner *o, size_t bytes)
{
	KASSERT(o->bytes >= bytes && o->domain->bytes >= bytes,
	    ("IPMI credit underflow"));
	o->bytes -= bytes;
	o->domain->bytes -= bytes;
	cv_broadcast(&o->domain->changed);
}
static void
ipmi_object_drop(struct ipmi_object *v)
{
	if (--v->refs != 0)
		return;
	TAILQ_INSERT_TAIL(&v->owner->domain->garbage_objects, v, link);
}
static struct ipmi_object *
ipmi_find(struct sce_ipmi_domain *d, uint32_t kid)
{
	struct ipmi_object *v;
	TAILQ_FOREACH(v, &d->ids, link)
		if (v->kid == kid)
			return (v);
	return (NULL);
}
static struct ipmi_object *
ipmi_name(struct sce_ipmi_domain *d, const char *name)
{
	struct ipmi_object *v;
	TAILQ_FOREACH(v, &d->ids, link)
		if (v->type == IPMI_SERVER && strcmp(v->name, name) == 0)
			return (v);
	return (NULL);
}
static void
ipmi_connection_drop(struct ipmi_connection *c)
{
	if (--c->refs != 0)
		return;
	ipmi_object_drop(c->server);
	if (c->session != NULL)
		ipmi_object_drop(c->session);
	ipmi_object_drop(c->client);
	TAILQ_INSERT_TAIL(&c->server->owner->domain->garbage_connections, c, link);
}
static void
ipmi_request_drop(struct ipmi_request *r)
{
	if (--r->refs != 0)
		return;
	if (r->async_slot)
		r->connection->async_slots--;
	if (r->sync_slot) {
		r->connection->sync_slots--;
		cv_broadcast(&r->payer->domain->changed);
	}
	if (r->connection != NULL)
		ipmi_connection_drop(r->connection);
	ipmi_object_drop(r->server);
	TAILQ_INSERT_TAIL(&r->payer->domain->garbage_requests, r, link);
}
static void
ipmi_unpublish_request(struct ipmi_request *r)
{
	if (!r->registered)
		return;
	TAILQ_REMOVE(&r->server->owner->domain->requests, r, link);
	r->registered = false;
	cv_broadcast(&r->server->owner->domain->changed);
	ipmi_request_drop(r);
}
static void
ipmi_finish(struct ipmi_request *r, int error, int result)
{
	mtx_assert(&r->server->owner->domain->lock, MA_OWNED);
	/* Terminal results are immutable. In particular, a completed reply
	 * belongs to the client even while teardown removes its publication. */
	if (r->state == IPMI_DONE || r->state == IPMI_CANCELLED)
		return;
	r->state = error == 0 ? IPMI_DONE : IPMI_CANCELLED;
	r->error = error;
	r->result = result;
	cv_broadcast(&r->server->owner->domain->changed);
}
static void
ipmi_close(struct ipmi_connection *c, int error)
{
	struct sce_ipmi_domain *d = c->server->owner->domain;
	struct ipmi_request *r, *next;
	if (!c->live)
		return;
	c->live = false;
	c->client->connection = NULL;
	if (c->server->owner->dead) {
		c->client->peer_lost = true;
		c->client->lost_context_limit = d->next_context;
	}
	if (c->session != NULL)
		c->session->connection = NULL;
	/* Session KIDs belong to this connection generation. Peer death and
	 * abandoned callbacks must not leave published server-owned objects. */
	if (c->session != NULL && c->session->live) {
		c->session->live = false;
		TAILQ_REMOVE(&d->ids, c->session, link);
		ipmi_object_drop(c->session);
	}
	TAILQ_FOREACH_SAFE(r, &d->requests, link, next) {
		if (r->connection == c) {
			ipmi_finish(r, c->server->owner->dead ?
			    (r->kind == 1 ? EALREADY : ESRCH) : error, 0);
			ipmi_unpublish_request(r);
		}
	}
	TAILQ_REMOVE(&d->connections, c, link);
	cv_broadcast(&d->changed);
	ipmi_connection_drop(c);
}
static void
ipmi_remove(struct ipmi_object *v)
{
	struct sce_ipmi_domain *d = v->owner->domain;
	struct ipmi_connection *c, *next;
	struct ipmi_request *r, *rn;
	if (!v->live)
		return;
	v->live = false;
	TAILQ_REMOVE(&d->ids, v, link);
	TAILQ_FOREACH_SAFE(c, &d->connections, link, next) {
		if (c->server != v && c->client != v && c->session != v)
			continue;
		/* READ/DESIGN: the original disconnect callback deletes its session
		 * before 222. Unpublish now, retain the connection through that reply.
		 * Client/server death still closes it immediately. */
		if (c->session == v) {
			TAILQ_FOREACH(r, &d->requests, link)
				if (r->connection == c && r->kind == 3 &&
				    r->state == IPMI_DELIVERED)
					break;
			if (r != NULL)
				continue;
		}
		/* C7: client exit leaves a server-owned session for A0 and
		 * survivor operations. Only delivered async callbacks survive;
		 * no dead client VM address is retained anywhere. */
		if (c->client == v && v->owner->dead && c->established) {
			c->client_dead = c->death_pending = true;
			c->client->connection = NULL;
			TAILQ_FOREACH_SAFE(r, &d->requests, link, rn) {
				if (r->connection != c)
					continue;
				if ((r->kind == 0x43 || r->kind == 0x53) &&
				    r->state == IPMI_DELIVERED)
					continue;
				ipmi_finish(r, ECONNRESET, 0);
				ipmi_unpublish_request(r);
			}
			continue;
		}
		ipmi_close(c, ECONNRESET);
	}
	TAILQ_FOREACH_SAFE(r, &d->requests, link, rn)
		if (r->server == v) {
			ipmi_finish(r, ECONNRESET, 0);
			ipmi_unpublish_request(r);
		}
	cv_broadcast(&d->changed);
	ipmi_object_drop(v);
}

/* Final destructors run outside domain.mtx. The caller owns a domain ref
 * through its image owner while detached garbage is drained. */
static void
ipmi_gc(struct sce_ipmi_domain *d)
{
	struct ipmi_objects objects;
	struct ipmi_connections connections;
	struct ipmi_requests requests;
	struct ipmi_object *v;
	struct ipmi_connection *c;
	struct ipmi_request *r;
	struct ipmi_message *m;
	struct sce_ipmi_owner *o;
	size_t charge;
	u_int i;
	TAILQ_INIT(&objects);
	TAILQ_INIT(&connections);
	TAILQ_INIT(&requests);
	mtx_lock(&d->lock);
	TAILQ_CONCAT(&objects, &d->garbage_objects, link);
	TAILQ_CONCAT(&connections, &d->garbage_connections, link);
	TAILQ_CONCAT(&requests, &d->garbage_requests, link);
	mtx_unlock(&d->lock);
	while ((r = TAILQ_FIRST(&requests)) != NULL) {
		TAILQ_REMOVE(&requests, r, link);
		free(r->wire, M_IPMI);
		free(r->reply, M_IPMI);
		free(r->scratch, M_IPMI);
		ipmi_caller_drop(r->caller_lifetime);
		o = r->payer;
		charge = r->charge;
		free(r, M_IPMI);
		mtx_lock(&d->lock);
		ipmi_uncharge(o, charge);
		mtx_unlock(&d->lock);
		ipmi_owner_drop(o);
	}
	while ((c = TAILQ_FIRST(&connections)) != NULL) {
		TAILQ_REMOVE(&connections, c, link);
		o = c->payer;
		charge = sizeof(*c);
		for (i = 0; i < IPMI_QUEUES; i++) {
			while ((m = STAILQ_FIRST(&c->queues[i].messages)) != NULL) {
				STAILQ_REMOVE_HEAD(&c->queues[i].messages, link);
				charge += sizeof(*m) + m->length;
				free(m, M_IPMI);
			}
		}
		free(c, M_IPMI);
		mtx_lock(&d->lock);
		ipmi_uncharge(o, charge);
		mtx_unlock(&d->lock);
		ipmi_owner_drop(o);
	}
	while ((v = TAILQ_FIRST(&objects)) != NULL) {
		TAILQ_REMOVE(&objects, v, link);
		o = v->owner;
		free(v, M_IPMI);
		mtx_lock(&d->lock);
		o->objects--;
		d->objects--;
		ipmi_uncharge(o, sizeof(*v));
		mtx_unlock(&d->lock);
		ipmi_owner_drop(o);
	}
}

/* Called on detach, BEFORE sce_proc's final release. No VM/proc references. */
void
sce_ipmi_detach(struct sce_ipmi_owner *o)
{
	struct ipmi_object *v;
	struct sce_ipmi_domain *d;
	if (o == NULL)
		return;
	d = o->domain;
	mtx_lock(&d->lock);
	o->dead = true;
	/* Closing one object can also unpublish its peer-owned session. */
	for (;;) {
		TAILQ_FOREACH(v, &d->ids, link)
			if (v->owner == o)
				break;
		if (v == NULL)
			break;
		ipmi_remove(v);
	}
	cv_broadcast(&d->changed);
	mtx_unlock(&d->lock);
	ipmi_gc(d);
	ipmi_owner_drop(o);
}

static int
ipmi_attach(void *obj, void *data)
{
	struct thread *td = data;
	struct sce_proc *sp;
	struct sce_ipmi_owner *o;
	struct sce_ipmi_domain *d;
	int error = 0;
	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (0);
	PROC_LOCK(td->td_proc);
	sp = sce_proc_hold(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	if (sp == NULL)
		return (0);
	sx_slock(&sp->lock);
	o = sp->ipmi;
	if (o != NULL)
		refcount_acquire(&o->refs);
	sx_sunlock(&sp->lock);
	if (o != NULL) {
		d = o->domain;
		mtx_lock(&d->lock);
		/* Once a domain is selected, keep the image in that tree, even
		 * with zero KIDs: sleepers and reserved credits can still exist. */
		if (ipmi_root(obj) != ipmi_root(td->td_ucred->cr_prison))
			error = EBUSY;
		mtx_unlock(&d->lock);
		ipmi_owner_drop(o);
	}
	sce_proc_release(sp);
	return (error);
}
static void
ipmi_init(void *arg __unused)
{
	osd_method_t methods[PR_MAXMETHOD] = {
		[PR_METHOD_ATTACH] = ipmi_attach
	};
	ipmi_slot = osd_jail_register(ipmi_domain_drop, methods);
	ipmi_caller_slot = osd_thread_register(ipmi_caller_drop);
}
SYSINIT(sce_ipmi, SI_SUB_EXEC, SI_ORDER_FIRST, ipmi_init, NULL);
static void
ipmi_uninit(void *arg __unused)
{
	osd_jail_deregister(ipmi_slot);
	osd_thread_deregister(ipmi_caller_slot);
}
SYSUNINIT(sce_ipmi, SI_SUB_EXEC, SI_ORDER_FIRST, ipmi_uninit, NULL);

/* ABI endian is amd64 little endian; memcpy also permits unaligned packing. */
static void ipmi_put32(void *p, uint32_t v) { memcpy(p, &v, 4); }
static void ipmi_put64(void *p, uint64_t v) { memcpy(p, &v, 8); }
static int ipmi_in(uint64_t p, void *v, size_t n) {
	return (n == 0 ? 0 : copyin((const void *)(uintptr_t)p, v, n));
}
static int ipmi_out(const void *v, uint64_t p, size_t n) {
	return (n == 0 ? 0 : copyout(v, (void *)(uintptr_t)p, n));
}

/* Timeout policy (DESIGN): uint32 microseconds, NULL infinite, zero poll.
 * A single absolute monotonic deadline survives every spurious wake. */
static int
ipmi_deadline(uint64_t ptr, sbintime_t *deadline)
{
	uint32_t us;
	int error;
	*deadline = 0;
	if (ptr == 0)
		return (0);
	if ((error = ipmi_in(ptr, &us, sizeof(us))) != 0)
		return (error);
	*deadline = sbinuptime() + (sbintime_t)us * SBT_1US;
	return (0);
}
static int
ipmi_wait(struct sce_ipmi_domain *d, sbintime_t deadline)
{
	int error;
	if (deadline != 0) {
		/* Keep expiry before signal precedence; moving this read outside
		 * the mutex needs revalidation of the caller's wait predicate. */
		if (sbinuptime() >= deadline)
			return (EAGAIN);
		error = cv_timedwait_sig_sbt(&d->changed, &d->lock, deadline,
		    0, C_ABSOLUTE);
	} else
		error = cv_wait_sig(&d->changed, &d->lock);
	if (error == EWOULDBLOCK)
		return (EAGAIN);
	/* Never let the syscall layer replay a delivered method. */
	return (error == ERESTART ? EINTR : error);
}
static int
ipmi_remaining(uint64_t ptr, sbintime_t deadline)
{
	sbintime_t left;
	uint32_t us;
	if (ptr == 0)
		return (0);
	left = deadline - sbinuptime();
	us = left > 0 ? left / SBT_1US : 0;
	return (ipmi_out(&us, ptr, sizeof(us)));
}

/* Reserve credit before allocation, then revalidate endpoints before enqueue. */
static struct ipmi_request *
ipmi_request_alloc(struct sce_ipmi_owner *payer, struct ipmi_object *server,
    struct ipmi_connection *c, size_t length, size_t reply, uint32_t kind)
{
	struct sce_ipmi_domain *d = payer->domain;
	struct ipmi_request *r;
	size_t charge = sizeof(*r) + MAX(length, 1) + 2 * MAX(reply, 1);
	int error;
	mtx_lock(&d->lock);
	error = ipmi_charge(payer, charge);
	if (error == 0) {
		refcount_acquire(&payer->refs);
		server->refs++;
		if (c != NULL)
			c->refs++;
	}
	mtx_unlock(&d->lock);
	if (error != 0)
		return (NULL);
	r = malloc(sizeof(*r), M_IPMI, M_WAITOK | M_ZERO);
	r->wire = malloc(MAX(length, 1), M_IPMI, M_WAITOK | M_ZERO);
	r->reply = malloc(MAX(reply, 1), M_IPMI, M_WAITOK | M_ZERO);
	r->scratch = malloc(MAX(reply, 1), M_IPMI, M_WAITOK | M_ZERO);
	r->payer = payer;
	r->server = server;
	r->connection = c;
	r->refs = 1; /* allocating syscall */
	r->charge = charge;
	r->length = length;
	r->reply_capacity = reply;
	r->kind = kind;
	r->state = IPMI_QUEUED;
	return (r);
}
static void
ipmi_enqueue(struct ipmi_request *r)
{
	struct sce_ipmi_domain *d = r->server->owner->domain;
	r->refs++;
	r->sequence = ++d->sequence;
	r->registered = true;
	TAILQ_INSERT_TAIL(&d->requests, r, link);
	cv_broadcast(&d->changed);
}
static bool
ipmi_busy(struct ipmi_connection *c)
{
	struct ipmi_request *r;
	if (c->sync_slots != 0)
		return (true);
	TAILQ_FOREACH(r, &c->server->owner->domain->requests, link)
		if (r->connection == c && !r->async_slot)
			return (true);
	return (false);
}

static bool
ipmi_destroy_busy(struct ipmi_connection *c)
{
	struct ipmi_request *r;
	TAILQ_FOREACH(r, &c->server->owner->domain->requests, link)
		if (r->connection == c && r->interrupted && !r->invoke_busy)
			return (true);
	return (false);
}

static int
ipmi_create(struct thread *td, struct sce_ipmi_owner *o, uint32_t op,
    uint64_t arg, uint64_t result)
{
	struct sce_ipmi_create a;
	struct sce_ipmi_session sa;
	struct sce_ipmi_session_config sc = {0};
	struct sce_ipmi_domain *d = o->domain;
	struct ipmi_object *v;
	struct ipmi_request *r, *binding = NULL;
	int error;
	memset(&a, 0, sizeof(a));
	if (op == 4) {
		if ((error = ipmi_in(arg, &sa, sizeof(sa))) != 0)
			return (error);
		a.object = sa.object;
		a.config = sa.config;
	} else if ((error = ipmi_in(arg, &a, sizeof(a))) != 0)
		return (error);
	mtx_lock(&d->lock);
	error = o->objects >= IPMI_OWNER_OBJECTS || d->objects >= IPMI_DOMAIN_OBJECTS ?
	    ENOSPC : ipmi_charge(o, sizeof(*v));
	if (error == 0) {
		o->objects++;
		d->objects++;
	}
	mtx_unlock(&d->lock);
	if (error != 0)
		return (error);
	v = malloc(sizeof(*v), M_IPMI, M_WAITOK | M_ZERO);
	v->owner = o;
	refcount_acquire(&o->refs);
	v->refs = 1;
	v->object = a.object;
	v->type = op == 0 ? IPMI_SERVER : op == 2 ? IPMI_CLIENT : IPMI_SESSION;
	error = 0;
	if (op != 4)
		error = copyinstr((const void *)(uintptr_t)a.name, v->name,
		    sizeof(v->name), NULL);
	if (error == 0 && op == 0) {
		error = ipmi_in(a.config, &v->config.server, 0x38);
		v->user_data = v->config.server.user_data;
		if (error == 0 && (v->config.server.size != 0x38 ||
		    v->config.server.input_size > IPMI_PAYLOAD ||
		    v->config.server.output_size > IPMI_PAYLOAD))
			error = EINVAL;
	} else if (error == 0 && op == 2) {
		error = ipmi_in(a.config, &v->config.client, 0x150);
		v->user_data = v->config.client.user_data;
		if (error == 0 && (v->config.client.size != 0x150 ||
		    v->config.client.sync_count > 1024 ||
		    v->config.client.sync_input > IPMI_PAYLOAD ||
		    v->config.client.sync_output > IPMI_PAYLOAD ||
		    v->config.client.async_count > 1024 ||
		    v->config.client.async_input > IPMI_PAYLOAD ||
		    v->config.client.async_output > IPMI_PAYLOAD ||
		    v->config.client.queues > IPMI_QUEUES ||
		    v->config.client.parameter > IPMI_FLAGS))
			error = EINVAL;
	} else if (error == 0) {
		error = ipmi_in(a.config, &sc, sizeof(sc));
		v->user_data = sc.user_data;
		if (error == 0 && sc.size != 0x10)
			error = EINVAL;
	}
	mtx_lock(&d->lock);
	if (error != 0)
		goto out;
	if (o->dead) {
		error = ECONNRESET;
		goto out;
	}
	if (d->next_kid > INT32_MAX) {
		error = ENOSPC;
		goto out;
	}
	if (op == 0 && ipmi_name(d, v->name) != NULL) {
		error = EEXIST;
		goto out;
	}
	if (op == 4) {
		/* 4 has no explicit connect token. Restrict the initial slice to
		 * the measured, same-dispatcher, unambiguous 201 -> 4 -> 212 flow.
		 * Never choose an arbitrary last pending connect. */
		TAILQ_FOREACH(r, &d->requests, link) {
			if (r->kind != 1 || r->state != IPMI_DELIVERED ||
			    r->server->owner != o || r->receiver != td->td_tid ||
			    r->connection->session != NULL)
				continue;
			if (binding != NULL) {
				error = EBUSY;
				goto out;
			}
			binding = r;
		}
		if (binding == NULL) {
			error = ENOENT;
			goto out;
		}
		binding->connection->session = v;
		v->connection = binding->connection;
		v->refs++; /* connection */
	}
	v->kid = d->next_kid++;
	v->live = true;
	v->refs++; /* publication */
	TAILQ_INSERT_TAIL(&d->ids, v, link);
	cv_broadcast(&d->changed);
	mtx_unlock(&d->lock);
	error = ipmi_out(&v->kid, result, 4);
	mtx_lock(&d->lock);
	if (error != 0)
		ipmi_remove(v);
out:
	ipmi_object_drop(v);
	mtx_unlock(&d->lock);
	return (error);
}

static bool
ipmi_sync_kind(uint32_t kind)
{
	return (kind == 0x8041 || kind == 0x8051);
}

static bool
ipmi_async_kind(uint32_t kind)
{
	return (kind == 0x43 || kind == 0x53);
}

static int
ipmi_await(struct ipmi_request *r, sbintime_t deadline)
{
	struct sce_ipmi_domain *d = r->payer->domain;
	int error = 0;
	while (r->state != IPMI_DONE && r->state != IPMI_CANCELLED) {
		error = ipmi_wait(d, deadline);
		if (error != 0) {
			if (r->state == IPMI_DONE || r->state == IPMI_CANCELLED)
				break;
			/* Once delivery starts, retain the immutable call and any late
			 * reply for an explicit matching retry. Never save client VM
			 * addresses, cancel execution, or enqueue a second copy. */
			if (ipmi_sync_kind(r->kind) &&
			    (r->state != IPMI_QUEUED || r->resumable)) {
				r->resumable = true;
				r->interrupted |= error == EINTR;
				return (error);
			}
			ipmi_finish(r, error, 0);
			ipmi_unpublish_request(r);
			break;
		}
	}
	return (r->error);
}

/* DESIGN: S22 READ gives the library scratch allocation as max of the
 * two server capacities + 0x100. Kernel admission/error semantics are not yet
 * measured. Include both packed framing and reserved output in that envelope. */
static size_t
ipmi_receive_size(struct ipmi_request *r)
{
	return (r->length + (ipmi_sync_kind(r->kind) ? r->reply_capacity : 0));
}
static bool
ipmi_fits(struct ipmi_object *server, size_t length, size_t output)
{
	return (length + output <= MAX(server->config.server.input_size,
	    server->config.server.output_size) + 0x100);
}

static int
ipmi_connect(struct sce_ipmi_owner *o, struct ipmi_object *client,
    uint64_t arg, uint64_t result)
{
	struct sce_ipmi_connect a;
	struct sce_ipmi_domain *d = o->domain;
	struct ipmi_object *server;
	struct ipmi_connection *c;
	struct ipmi_request *r;
	sbintime_t deadline;
	uint32_t budget = 0;
	int error, hs, zero = 0, minus_one = -1;
	bool reserved = false;
	if ((error = ipmi_in(arg, &a, sizeof(a))) != 0)
		return (error);
	if (a.timeout != 0 &&
	    (error = ipmi_in(a.timeout, &budget, sizeof(budget))) != 0)
		return (error);
	/* MEASURED: zero fails absent discovery with ESRCH; NULL waits.
	 * ASSUMED: after discovery zero waits for the real 212, as required
	 * by the default library overload. Finite budgets span both stages. */
	deadline = budget == 0 ? 0 : sbinuptime() + (sbintime_t)budget * SBT_1US;
	if (a.size > IPMI_PAYLOAD - 0x154)
		return (EINVAL);
	mtx_lock(&d->lock);
	if (client->connecting || client->connection != NULL) {
		error = EBUSY; goto fail;
	}
	client->connecting = true; /* includes discovery and unlocked copying */
	reserved = true;
	for (;;) {
		if (!client->live || o->dead) { error = ECONNRESET; goto fail; }
		if (client->connection != NULL) { error = EBUSY; goto fail; }
		server = ipmi_name(d, client->name);
		if (server != NULL)
			break;
		if (a.timeout != 0 && budget == 0) {
			error = ESRCH; goto fail;
		}
		if ((error = ipmi_wait(d, deadline)) != 0)
			goto fail;
	}
	if (!ipmi_fits(server, 0x154 + a.size, 0)) {
		error = EMSGSIZE; goto fail;
	}
	if ((error = ipmi_charge(o, sizeof(*c))) != 0)
		goto fail;
	server->refs++;
	client->refs++;
	refcount_acquire(&o->refs);
	mtx_unlock(&d->lock);
	c = malloc(sizeof(*c), M_IPMI, M_WAITOK | M_ZERO);
	c->refs = 1; /* this syscall */
	c->payer = o;
	c->server = server;
	c->client = client;
	for (u_int i = 0; i < IPMI_QUEUES; i++)
		STAILQ_INIT(&c->queues[i].messages);
	r = ipmi_request_alloc(o, server, c, 0x154 + a.size, 0, 1);
	if (r == NULL) {
		error = ENOSPC;
		mtx_lock(&d->lock);
		goto drop_connection;
	}
	/* S22 MEASURED zero-config framing, with READ dispatcher constraints.
	 * ASSUMED nonzero parameter/flags placement: the unused 0x38/0x3c
	 * words preserve both values without corrupting session-config size
	 * at 0x148 (must enter the dispatcher as u64 zero). See T2 plan §10.
	 * Size/userData are absent; no client address crosses the ABI. */
	ipmi_put32(r->wire, o->pid);
	memcpy(r->wire + 8, (char *)&client->config.client + 8, 0x30);
	ipmi_put32(r->wire + 0x40, client->config.client.queues);
	memcpy(r->wire + 0x48, client->config.client.queue_size, 0x100);
	ipmi_put32(r->wire + 0x38, client->config.client.parameter);
	ipmi_put32(r->wire + 0x3c, client->config.client.flags);
	ipmi_put32(r->wire + 0x150, a.size);
	error = ipmi_in(a.data, r->wire + 0x154, a.size);
	mtx_lock(&d->lock);
	if (error == 0 && (!server->live || !client->live || o->dead))
		error = ECONNRESET;
	if (error == 0 && client->connection != NULL)
		error = EBUSY;
	if (error == 0) {
		c->live = true;
		c->refs++; /* domain connection list */
		client->connection = c;
		TAILQ_INSERT_TAIL(&d->connections, c, link);
		ipmi_enqueue(r);
		error = ipmi_await(r, deadline);
	}
	hs = r->result;
	/* READ SceSysAvControl@11.00 +0x110c0..0x11315 returns a client
	 * index 0..15 from onNewClient. libSceAvSetting +0x936..0x942
	 * accepts a nonnegative handshake and keeps that index. It is a
	 * service result, not a zero-only transport status. */
	if (error != 0 || hs < 0)
		ipmi_close(c, error != 0 ? error : ECONNRESET);
	mtx_unlock(&d->lock);
	if (error == 0)
		error = ipmi_out(&hs, a.result, 4);
	if (error == 0)
		error = ipmi_remaining(a.timeout, deadline);
	if (error == 0)
		error = ipmi_out(&zero, result, 4);
	mtx_lock(&d->lock);
	if (error != 0)
		ipmi_close(c, ECONNRESET);
	ipmi_request_drop(r);
drop_connection:
	ipmi_connection_drop(c);
fail:
	mtx_unlock(&d->lock);
	/* Missing-name deadline still updates the explicit timeout. */
	if (error == EAGAIN || error == EALREADY) {
		int copy_error = ipmi_remaining(a.timeout, deadline);
		if (copy_error != 0)
			error = copy_error;
	}
	/* C1 raw zero/finite failures write -1, leaving handshake untouched.
	 * Other unmeasured errors keep the step-1 result channel policy. */
	if (error == ESRCH || error == EAGAIN) {
		int copy_error = ipmi_out(&minus_one, result, 4);
		if (copy_error != 0)
			error = copy_error;
	}
	mtx_lock(&d->lock);
	if (reserved) {
		client->connecting = false;
		cv_broadcast(&d->changed);
	}
	mtx_unlock(&d->lock);
	return (error);
}

static int
ipmi_receive(struct thread *td, struct ipmi_object *server, uint64_t arg,
    uint64_t result)
{
	struct sce_ipmi_receive a;
	struct sce_ipmi_control control;
	struct sce_ipmi_domain *d = server->owner->domain;
	struct ipmi_request *r;
	struct ipmi_connection *c;
	uint64_t death_object;
	uint32_t poll_word;
	int error, zero = 0;
	bool too_small;
	if ((error = ipmi_in(arg, &a, sizeof(a))) != 0)
		return (error);
	if (a.optional != 0) {
		/* READ I+1d90/1dd3/41b0: dispatch mode 2 supplies a zero
		 * u32 and drains until EAGAIN (1df0); mode 1 supplies NULL.
		 * Admit that reached poll shape only. Nonzero values and
		 * additional writeback semantics remain unmeasured. */
		if ((error = ipmi_in(a.optional, &poll_word, sizeof(poll_word))) != 0)
			return (error);
		if (poll_word != 0) {
			sce_unsupported(td, "ipmi receive", "nonzero optional word");
			return (ENOSYS);
		}
	}
	mtx_lock(&d->lock);
	for (;;) {
		if (!server->live) { error = ECONNRESET; goto out; }
		/* C7d: only the server receive following busy disconnect of a
		 * delivered, still-running sync is caller-fatal. A resumable
		 * interrupted invoke (C7c) does not arm this condition. */
		TAILQ_FOREACH(r, &d->requests, link)
			if (r->server == server && r->kind == 0x8041 &&
			    r->state == IPMI_DELIVERED && r->invoke_busy &&
			    !r->resumable && r->connection->busy_disconnect &&
			    !r->connection->client_dead && server->wake_pending) {
				error = IPMI_FATAL_RECEIVE;
				goto out;
			}
		TAILQ_FOREACH(c, &d->connections, link)
			if (c->server == server && c->death_pending &&
			    !server->wake_busy)
				break;
		if (c != NULL) {
			if (a.capacity < 8) { error = EMSGSIZE; goto out; }
			c->refs++;
			server->wake_busy = true;
			death_object = c->session->object;
			control = (struct sce_ipmi_control){ .size = 8,
			    .kind = 0xa0, .kid = c->session->kid,
			    .object = server->config.server.handler };
			mtx_unlock(&d->lock);
			error = ipmi_out(&death_object, a.data, 8);
			if (error == 0)
				error = ipmi_out(&control, a.control, sizeof(control));
			if (error == 0)
				error = ipmi_out(&zero, result, 4);
			mtx_lock(&d->lock);
			server->wake_busy = false;
			if (error == 0)
				c->death_pending = false;
			ipmi_connection_drop(c);
			cv_broadcast(&d->changed);
			goto out;
		}
		too_small = false;
		TAILQ_FOREACH(r, &d->requests, link) {
			if (r->server != server || r->state != IPMI_QUEUED)
				continue;
			if (a.capacity >= ipmi_receive_size(r))
				break;
			/* Keep this request for a capable dispatcher, but do not
			 * let its local capacity block other eligible work. */
			too_small = true;
		}
		if (server->wake_pending && !server->wake_busy &&
		    (r == NULL || server->wake_sequence < r->sequence)) {
			control = (struct sce_ipmi_control){ .kind = 0xb0, .kid = UINT32_MAX };
			server->wake_pending = false;
			server->wake_busy = true;
			mtx_unlock(&d->lock);
			error = ipmi_out(&control, a.control, sizeof(control));
			if (error == 0)
				error = ipmi_out(&zero, result, 4);
			mtx_lock(&d->lock);
			server->wake_busy = false;
			if (error != 0 && server->live && !server->wake_pending)
				server->wake_pending = true;
			cv_broadcast(&d->changed);
			goto out;
		}
		if (r != NULL)
			break;
		if (too_small) { error = EMSGSIZE; goto out; }
		if (a.optional != 0) { error = EAGAIN; goto out; }
		if ((error = ipmi_wait(d, 0)) != 0)
			goto out;
	}
	/* READ I+2be2/32b0: async dispatch forwards control.kid to 444,
	 * which addresses the server. The payload still names the session. */
	control = (struct sce_ipmi_control){ .size = ipmi_receive_size(r), .kind = r->kind,
	    .kid = r->connection == NULL ? UINT32_MAX : r->kind == 1 ||
	    r->kind == 3 ? r->connection->client->kid : ipmi_async_kind(r->kind) ?
	    server->kid : r->connection->session->kid,
	    .object = server->config.server.handler };
	if (a.capacity < control.size) { error = EMSGSIZE; goto out; }
	r->refs++;
	r->state = IPMI_DELIVERING;
	mtx_unlock(&d->lock);
	error = ipmi_out(r->wire, a.data, r->length);
	/* MEASURED s27_ipmi_output_extent, seq 9/10: the reserved output
	 * area follows the packed message and contains the submit snapshot.
	 * DELIVERING excludes replies, including across a copyout rollback. */
	if (error == 0 && ipmi_sync_kind(r->kind))
		error = ipmi_out(r->reply, a.data + r->length, r->reply_capacity);
	if (error == 0)
		error = ipmi_out(&control, a.control, sizeof(control));
	if (error == 0)
		error = ipmi_out(&zero, result, 4);
	mtx_lock(&d->lock);
	if (r->state == IPMI_DELIVERING) {
		if (error != 0)
			r->state = IPMI_QUEUED; /* retry entire copyout */
		else {
			r->state = IPMI_DELIVERED;
			r->receiver = td->td_tid;
			if (r->kind == 0xb0 || r->kind == 0xa0) {
				ipmi_finish(r, 0, 0);
				ipmi_unpublish_request(r);
			}
		}
	} else if (error == 0)
		error = ECONNRESET;
	cv_broadcast(&d->changed); /* delivery commit or copyout rollback */
	ipmi_request_drop(r);
out:
	mtx_unlock(&d->lock);
	return (error);
}

static int
ipmi_handshake(struct sce_ipmi_owner *o, struct ipmi_object *client,
    uint32_t op, uint64_t arg, uint64_t result)
{
	struct sce_ipmi_domain *d = o->domain;
	struct ipmi_connection *c;
	struct ipmi_request *r;
	int answer, error, zero = 0;
	if ((error = ipmi_in(arg, &answer, 4)) != 0)
		return (error);
	mtx_lock(&d->lock);
	c = client->connection;
	if (c == NULL || c->server->owner != o) { error = ENOENT; goto out; }
	TAILQ_FOREACH(r, &d->requests, link)
		if (r->connection == c && r->kind == (op == 0x212 ? 1U : 3U)
		    && r->state == IPMI_DELIVERED)
			break;
	if (r == NULL) { error = ENOENT; goto out; }
	if (op == 0x212 && answer >= 0 && c->session == NULL) {
		error = EINVAL;
		goto out;
	}
	r->refs++;
	mtx_unlock(&d->lock);
	error = ipmi_out(&zero, result, 4);
	mtx_lock(&d->lock);
	if (error == 0 && r->state == IPMI_DELIVERED) {
		if (op == 0x212)
			c->established = answer >= 0;
		if (op == 0x212 && answer >= 0)
			client->peer_lost = false;
		ipmi_finish(r, 0, answer);
		ipmi_unpublish_request(r);
		if (op == 0x222)
			ipmi_close(c, ECONNRESET);
	} else if (error == 0)
		error = ENOENT;
	ipmi_request_drop(r);
out:
	mtx_unlock(&d->lock);
	return (error);
}

static int
ipmi_invoke(struct thread *td, struct sce_ipmi_owner *o,
    struct ipmi_object *client, uint64_t arg, uint64_t result)
{
	struct sce_ipmi_invoke a;
	struct sce_ipmi_data in[IPMI_DESCS];
	struct sce_ipmi_buffer out[IPMI_DESCS];
	struct sce_ipmi_domain *d = o->domain;
	struct ipmi_connection *c;
	struct ipmi_request *r, *pending, *next, *resume = NULL;
	struct ipmi_caller *caller;
	sbintime_t deadline, retained_until;
	size_t input = 0, output = 0, pos;
	bool claimed = false, slot = false;
	uint32_t i, kind;
	int error, method_result, zero = 0;
	if ((error = ipmi_in(arg, &a, sizeof(a))) != 0)
		return (error);
	if (a.mode > 1) {
		sce_unsupported(td, "ipmi invoke", "mode %u", a.mode);
		return (ENOSYS);
	}
	if (a.inputs > IPMI_DESCS || a.outputs > IPMI_DESCS)
		return (EINVAL);
	/* READ I+0x8d0/0x2de0: simple overload always supplies one of each,
	 * including empty input/output. Its parser requires both counts == 1.
	 * The framing is the measured descriptor framing, without alignment. */
	if (a.mode == 0 && (a.inputs != 1 || a.outputs != 1))
		return (EINVAL);
	kind = a.mode == 0 ? 0x8051 : 0x8041;
	if ((error = ipmi_in(a.in, in, a.inputs * sizeof(*in))) != 0 ||
	    (error = ipmi_in(a.out, out, a.outputs * sizeof(*out))) != 0)
		return (error);
	for (i = 0; i < a.inputs; i++) {
		if (in[i].size > IPMI_PAYLOAD - input)
			return (EINVAL);
		input += in[i].size;
	}
	for (i = 0; i < a.outputs; i++) {
		if (out[i].capacity > IPMI_PAYLOAD - output)
			return (EINVAL);
		output += out[i].capacity;
	}
	if (input > client->config.client.sync_input ||
	    output > client->config.client.sync_output ||
	    client->config.client.sync_count == 0)
		return (EMSGSIZE);
	caller = ipmi_caller(td);
	mtx_lock(&d->lock);
	c = client->connection;
	if (c == NULL || !c->established || c->terminated || c->disconnecting) {
		error = ENOTCONN; goto fail;
	}
	if (!ipmi_fits(c->server,
	    24 + 4 * (a.inputs + a.outputs) + input, output)) {
		error = EMSGSIZE; goto fail;
	}
	c->refs++; /* pins this generation across admission and allocation */
	for (;;) {
		if (!c->live || !client->live || o->dead || c->client_dead ||
		    c->server->owner->dead || c->terminated || c->disconnecting) {
			error = ECONNRESET; goto drop_c;
		}
		deadline = 0;
		TAILQ_FOREACH_SAFE(pending, &d->requests, link, next) {
			if (pending->connection != c || !pending->sync_slot)
				continue;
			if (pending->caller == td->td_tid) {
				if (pending->caller_lifetime != caller) {
					/* TID reuse proves the previous lifetime exited.
					 * Drain its session-only reply before admission. */
					pending->caller_revoked = true;
					if (pending->state == IPMI_DONE ||
					    pending->state == IPMI_CANCELLED) {
						ipmi_unpublish_request(pending);
						continue;
					}
				} else {
					if (pending->kind != kind || !pending->resumable ||
					    pending->invoke_busy) {
						error = EBUSY; goto drop_c;
					}
					resume = pending;
					resume->refs++;
					resume->invoke_busy = true;
					break;
				}
			}
			if (pending->resumable && !pending->invoke_busy)
				deadline = pending->retained_until;
		}
		if (resume != NULL)
			break;
		/* Model (a): one active sync method, even if sync_count > 1.
		 * No measured token can correlate concurrent replies on a session.
		 * Reserve before unlocked allocation, closing the old late-EBUSY race. */
		if (c->sync_slots == 0) {
			c->sync_slots++;
			slot = true;
			break;
		}
		/* sync_count bounds requests, not threads waiting for admission.
		 * Sleepers pin this connection but allocate no request or buffers;
		 * ordinary contention must not become ENOSPC on a shared client. */
		error = ipmi_wait(d, deadline);
		if (error != 0) {
			/* Retained calls may belong to an exited/abandoning thread.
			 * Fail the waiter rather than recycle a delivered call: a late
			 * session-only reply must never complete a different method. */
			if (error == EAGAIN)
				error = ECONNRESET;
			goto drop_c;
		}
	}
	mtx_unlock(&d->lock);
	/* A retry needs only a comparison snapshot, not a second reply budget. */
	r = ipmi_request_alloc(o, c->server, c,
	    24 + 4 * (a.inputs + a.outputs) + input,
	    resume == NULL ? output : 0, kind);
	if (r == NULL) { error = ENOSPC; mtx_lock(&d->lock); goto drop_c; }
	r->sync_slot = slot;
	slot = false; /* allocation now owns the reservation */
	r->caller = td->td_tid;
	r->caller_lifetime = caller;
	refcount_acquire(&caller->refs);
	r->outputs = a.outputs;
	ipmi_put64(r->wire, c->session->object);
	ipmi_put32(r->wire + 8, o->pid);
	ipmi_put32(r->wire + 12, a.method);
	ipmi_put32(r->wire + 16, a.inputs);
	ipmi_put32(r->wire + 20, a.outputs);
	pos = 24;
	for (i = 0; i < a.inputs; i++) {
		ipmi_put32(r->wire + pos, in[i].size);
		pos += 4;
		error = ipmi_in(in[i].data, r->wire + pos, in[i].size);
		if (error != 0)
			goto cleanup;
		pos += in[i].size;
	}
	for (i = 0; i < a.outputs; i++) {
		ipmi_put32(r->wire + pos, out[i].capacity);
		pos += 4;
		r->capacity[i] = out[i].capacity;
	}
	/* Reuse the already charged, bounded reply allocation. A matching
	 * retry retains the original request/reply, so needs only its wire
	 * comparison snapshot, never a fresh output prefill or reply budget. */
	if (resume == NULL) {
		pos = 0;
		for (i = 0; i < a.outputs; i++) {
			error = ipmi_in(out[i].data, r->reply + pos, out[i].capacity);
			if (error != 0)
				goto cleanup;
			pos += out[i].capacity;
		}
	}
	mtx_lock(&d->lock);
	if (!c->live || !client->live || o->dead || c->client_dead ||
	    c->terminated || c->disconnecting)
		error = ECONNRESET;
	else {
		if (resume != NULL) {
			/* Logical identity excludes user pointers, actual lengths,
			 * padding and cookie. Packed wire includes method, descriptor
			 * boundaries, input bytes and every output capacity. */
			if (resume->length != r->length ||
			    memcmp(resume->wire, r->wire, r->length) != 0)
				error = EBUSY;
			else {
				ipmi_request_drop(r);
				r = resume;
				resume = NULL; /* reservation becomes active syscall */
			}
		} else
			ipmi_enqueue(r);
		if (error == 0) {
			r->invoke_busy = true;
			claimed = true;
			error = ipmi_await(r, 0); /* 320 has NO timeout field */
		}
	}
	if (error == 0) {
		/* Snapshot metadata under the mutex. The active syscall's request
		 * reference pins the immutable DONE reply across unlocked copyout,
		 * even if close/remove unpublishes it and drops the registry ref. */
		method_result = r->result;
		for (i = 0; i < a.outputs; i++)
			out[i].actual = r->actual[i];
	}
	mtx_unlock(&d->lock);
	if (error == 0) {
		pos = 0;
		for (i = 0; i < a.outputs && error == 0; i++) {
			error = ipmi_out(r->reply + pos, out[i].data, out[i].actual);
			pos += out[i].actual;
			if (error == 0)
				error = ipmi_out(&out[i].actual, a.out + i * sizeof(*out) +
				    offsetof(struct sce_ipmi_buffer, actual), 8);
		}
		if (error == 0)
			error = ipmi_out(&method_result, a.result, 4);
		if (error == 0)
			error = ipmi_out(&zero, result, 4);
	}
cleanup:
	/* Start the internal abandonment grace at cleanup entry. Sampling before
	 * locking avoids a timecounter access in the domain critical section. */
	retained_until = claimed && error != 0 ?
	    sbinuptime() + IPMI_RETAIN_GRACE : 0;
	mtx_lock(&d->lock);
	if (claimed) {
		r->invoke_busy = false;
		if (error == 0)
			ipmi_unpublish_request(r);
		else if (r->registered) {
			r->resumable = true; /* also retain reply on client copy fault */
			r->retained_until = retained_until;
		}
		cv_broadcast(&d->changed);
	}
	ipmi_request_drop(r);
drop_c:
	if (slot) {
		c->sync_slots--;
		cv_broadcast(&d->changed);
	}
	if (resume != NULL) {
		resume->invoke_busy = false;
		cv_broadcast(&d->changed);
		ipmi_request_drop(resume);
	}
	ipmi_connection_drop(c);
fail:
	mtx_unlock(&d->lock);
	return (error);
}

static int
ipmi_reply(struct thread *td, struct ipmi_object *session, uint64_t arg,
    uint64_t result)
{
	struct sce_ipmi_reply a;
	struct sce_ipmi_buffer bufs[IPMI_DESCS];
	uint64_t actual[IPMI_DESCS];
	struct sce_ipmi_domain *d = session->owner->domain;
	struct ipmi_request *r;
	size_t pos = 0;
	uint32_t i;
	int error, zero = 0;
	if ((error = ipmi_in(arg, &a, sizeof(a))) != 0)
		return (error);
	if (a.mode > 1) {
		sce_unsupported(td, "ipmi reply", "mode %u", a.mode);
		return (ENOSYS);
	}
	if (a.count > IPMI_DESCS)
		return (EINVAL);
	if (a.mode == 0 && a.count != 1)
		return (EINVAL);
	if ((error = ipmi_in(a.buffers, bufs, a.count * sizeof(*bufs))) != 0)
		return (error);
	mtx_lock(&d->lock);
	TAILQ_FOREACH(r, &d->requests, link)
		if (r->connection != NULL && r->connection == session->connection &&
		    ipmi_sync_kind(r->kind) && (r->state == IPMI_DELIVERED ||
		    r->state == IPMI_CANCELLED))
			break;
	if (r == NULL) { error = ENOENT; goto out; }
	if (r->state == IPMI_CANCELLED) {
		ipmi_unpublish_request(r);
		error = ENOENT; goto out;
	}
	if (r->reply_busy) { error = EBUSY; goto out; }
	if (r->kind != (a.mode == 0 ? 0x8051 : 0x8041)) {
		error = EINVAL; goto out;
	}
	if (a.count != r->outputs) { error = EINVAL; goto out; }
	for (i = 0; i < a.count; i++) {
		if (bufs[i].actual > bufs[i].capacity || bufs[i].actual > r->capacity[i]) {
			error = EMSGSIZE; goto out;
		}
		actual[i] = bufs[i].actual;
	}
	r->refs++;
	r->reply_busy = true;
	mtx_unlock(&d->lock);
	for (i = 0; i < a.count; i++) {
		error = ipmi_in(bufs[i].data, r->scratch + pos, actual[i]);
		if (error != 0)
			break;
		pos += actual[i];
	}
	if (error == 0)
		error = ipmi_out(&zero, result, 4);
	mtx_lock(&d->lock);
	r->reply_busy = false;
	cv_broadcast(&d->changed);
	if (error == 0 && r->state == IPMI_DELIVERED) {
		memcpy(r->reply, r->scratch, pos);
		memcpy(r->actual, actual, a.count * sizeof(*actual));
		ipmi_finish(r, 0, a.result);
		r->connection->busy_disconnect = false;
		/* Keep the immutable reply for its original lifetime's retry.
		 * Revoked ownership only drains late session-only correlation. */
		if (r->caller_revoked)
			ipmi_unpublish_request(r);
	} else if (error == 0) {
		error = ENOENT;
		ipmi_unpublish_request(r);
	}
	ipmi_request_drop(r);
out:
	mtx_unlock(&d->lock);
	return (error);
}

/* Step 5 READ framing, ASSUMED correlation/lifetime/error policy (step57).
 * Contexts are domain-unique, connection-scoped and never contain VM pointers.
 * 242 commits the result/notification; 444 only releases callback ownership.
 * Both callback return and successful retrieval are required for reclamation.
 * READ ShellUI+5ad5cf/5ad616: response method can differ from the request;
 * 444 still carries the request method. See s27-home.md. */
static int
ipmi_async_submit(struct thread *td, struct sce_ipmi_owner *o,
    struct ipmi_object *client, uint64_t arg, uint64_t result)
{
	struct sce_ipmi_async a;
	struct sce_ipmi_data in[IPMI_DESCS];
	struct sce_ipmi_domain *d = o->domain;
	struct ipmi_connection *c;
	struct ipmi_request *r;
	size_t input = 0, pos;
	uint32_t i, context;
	int error, zero = 0;
	if ((error = ipmi_in(arg, &a, sizeof(a))) != 0)
		return (error);
	if (a.mode > 1) {
		sce_unsupported(td, "ipmi async", "mode %u", a.mode);
		return (ENOSYS);
	}
	/* READ: original descriptor dispatcher has ten DataInfo slots. */
	if (a.inputs > 10 || (a.mode == 0 && a.inputs != 1))
		return (EINVAL);
	if ((error = ipmi_in(a.in, in, a.inputs * sizeof(*in))) != 0)
		return (error);
	for (i = 0; i < a.inputs; i++) {
		if (in[i].size > IPMI_PAYLOAD - input)
			return (EINVAL);
		input += in[i].size;
	}
	if (input > client->config.client.async_input)
		return (EMSGSIZE);
	mtx_lock(&d->lock);
	c = client->connection;
	if (c == NULL || !c->established || c->terminated || c->disconnecting) {
		error = ENOTCONN; goto out;
	}
	if (a.event_index != UINT32_MAX &&
	    (a.event_index >= client->config.client.parameter || a.event_bits == 0)) {
		error = EINVAL; goto out;
	}
	if (c->async_slots >= client->config.client.async_count ||
	    d->next_context == UINT32_MAX) { error = ENOSPC; goto out; }
	if (!ipmi_fits(c->server, 20 + 4 * a.inputs + input, 0)) {
		error = EMSGSIZE; goto out;
	}
	context = d->next_context++;
	c->async_slots++; /* includes unlocked allocation/copy reservations */
	c->refs++;
	mtx_unlock(&d->lock);
	r = ipmi_request_alloc(o, c->server, c, 20 + 4 * a.inputs + input,
	    client->config.client.async_output, a.mode == 0 ? 0x53 : 0x43);
	if (r == NULL) {
		mtx_lock(&d->lock);
		c->async_slots--;
		error = ENOSPC; goto drop_c;
	}
	r->async_slot = true;
	r->context = context;
	r->method = a.method;
	r->event_index = a.event_index;
	r->event_bits = a.event_bits;
	ipmi_put64(r->wire, c->session->object);
	ipmi_put32(r->wire + 8, a.method);
	ipmi_put32(r->wire + 12, context);
	ipmi_put32(r->wire + 16, a.inputs);
	pos = 20;
	error = 0;
	for (i = 0; i < a.inputs; i++) {
		ipmi_put32(r->wire + pos, in[i].size);
		pos += 4;
		error = ipmi_in(in[i].data, r->wire + pos, in[i].size);
		if (error != 0)
			break;
		pos += in[i].size;
	}
	if (error == 0)
		error = ipmi_out(&context, a.context, 4);
	if (error == 0)
		error = ipmi_out(&zero, result, 4);
	mtx_lock(&d->lock);
	if (error == 0 && (!c->live || c->terminated || c->disconnecting))
		error = ECONNRESET;
	if (error == 0)
		ipmi_enqueue(r);
	ipmi_request_drop(r);
drop_c:
	ipmi_connection_drop(c);
out:
	mtx_unlock(&d->lock);
	return (error);
}

static int
ipmi_async_result(struct thread *td, struct ipmi_object *v, uint32_t op,
    uint64_t arg, uint64_t result, uint64_t cookie)
{
	struct sce_ipmi_async_reply a = {0};
	struct sce_ipmi_async_get g = {0};
	struct sce_ipmi_data data[IPMI_DESCS];
	struct sce_ipmi_buffer buffers[IPMI_DESCS];
	struct sce_ipmi_domain *d = v->owner->domain;
	struct ipmi_request *r;
	uint32_t context, method, mode, i;
	size_t length = 0, pos;
	int error, zero = 0;
	if (op == 0x444) {
		if ((error = ipmi_in(arg, &context, 4)) != 0)
			return (error);
		method = (uint32_t)cookie;
		mode = 0;
	} else if (op == 0x242) {
		if ((error = ipmi_in(arg, &a, sizeof(a))) != 0)
			return (error);
		context = a.context; method = a.method; mode = a.mode;
		if (mode > 1)
			goto unsupported;
		if (a.count > IPMI_DESCS || (mode == 0 && a.count != 1))
			return (EINVAL);
		if ((error = ipmi_in(a.data, data, a.count * sizeof(*data))) != 0)
			return (error);
		for (i = 0; i < a.count; i++) {
			if (data[i].size > IPMI_PAYLOAD - length)
				return (EINVAL);
			length += data[i].size;
		}
	} else {
		if ((error = ipmi_in(arg, &g, sizeof(g))) != 0)
			return (error);
		context = g.context; method = g.method; mode = g.mode;
		if (mode > 1)
			goto unsupported;
		if (g.count > IPMI_DESCS || (mode == 0 && g.count != 1))
			return (EINVAL);
		if ((error = ipmi_in(g.buffers, buffers, g.count * sizeof(*buffers))) != 0)
			return (error);
	}
	mtx_lock(&d->lock);
	TAILQ_FOREACH(r, &d->requests, link) {
		if (!ipmi_async_kind(r->kind) || r->context != context)
			continue;
		/* 242 correlates by owned connection and context, not method.
		 * READ I+3bb0: legacy simple reply/get supplies method zero.
		 * 444 retains the original callback's request method. */
		if (op == 0x444 ? r->method != method : mode == 0 && method != 0)
			continue;
		if (op == 0x444 ? r->server == v : r->connection == v->connection)
			break;
	}
	if (r == NULL) {
		error = op == 0x243 ? (v->peer_lost ? ESRCH :
		    context < v->lost_context_limit ? EINVAL : ENOENT) : ENOENT;
		goto out;
	}
	if (op == 0x444 && r->kind == 0x43 && r->connection->client_dead &&
	    r->state == IPMI_DONE && !r->callback_done) {
		error = IPMI_FATAL_ACK;
		goto out;
	}
	if (op == 0x444) {
		if (r->callback_done || r->state == IPMI_QUEUED ||
		    r->state == IPMI_DELIVERING) { error = ENOENT; goto out; }
	} else {
		if (r->kind != (mode == 0 ? 0x53U : 0x43U)) { error = EINVAL; goto out; }
		if (op == 0x242) {
			if (r->state != IPMI_DELIVERED) { error = ENOENT; goto out; }
			if (length > r->reply_capacity) { error = EMSGSIZE; goto out; }
		} else {
			if (r->consumed) { error = ENOENT; goto out; }
			if (r->state != IPMI_DONE) { error = EWOULDBLOCK; goto out; }
			if (r->response_method != method) { error = ENOENT; goto out; }
			if (g.count != r->outputs) { error = EINVAL; goto out; }
			for (i = 0; i < g.count; i++)
				if (buffers[i].capacity < r->actual[i]) {
					error = EBADMSG; goto out;
				}
		}
	}
	/* Callback return may race a worker's response copy. It has separate
	 * ownership so the dispatcher's one 444 cannot be lost to copy EBUSY. */
	if (op == 0x444) {
		if (r->callback_busy) { error = EBUSY; goto out; }
		r->callback_busy = true;
	} else {
		if (r->reply_busy) { error = EBUSY; goto out; }
		r->reply_busy = true;
	}
	r->refs++;
	mtx_unlock(&d->lock);
	error = 0;
	pos = 0;
	if (op == 0x242) {
		for (i = 0; i < a.count && error == 0; i++) {
			error = ipmi_in(data[i].data, r->scratch + pos, data[i].size);
			pos += data[i].size;
		}
	} else if (op == 0x243) {
		for (i = 0; i < g.count && error == 0; i++) {
			error = ipmi_out(r->reply + pos, buffers[i].data, r->actual[i]);
			pos += r->actual[i];
			if (error == 0)
				error = ipmi_out(&r->actual[i], g.buffers + i * sizeof(*buffers) +
				    offsetof(struct sce_ipmi_buffer, actual), 8);
		}
		if (error == 0)
			error = ipmi_out(&r->result, g.result, 4);
	}
	if (error == 0)
		error = ipmi_out(&zero, result, 4);
	mtx_lock(&d->lock);
	if (op == 0x444)
		r->callback_busy = false;
	else
		r->reply_busy = false;
	if (error == 0 && op != 0x243 && !r->connection->live)
		error = ECONNRESET;
	if (error == 0) {
		if (op == 0x444)
			r->callback_done = true;
		else if (op == 0x242) {
			memcpy(r->reply, r->scratch, length);
			r->response_method = a.method;
			r->outputs = a.count;
			for (i = 0; i < a.count; i++)
				r->actual[i] = data[i].size;
			ipmi_finish(r, 0, a.result);
			if (r->event_index != UINT32_MAX)
				r->connection->flags[r->event_index] |= r->event_bits;
		} else
			r->consumed = true;
		if (r->callback_done && r->consumed)
			ipmi_unpublish_request(r);
	}
	cv_broadcast(&d->changed);
	ipmi_request_drop(r);
out:
	mtx_unlock(&d->lock);
	return (error);
unsupported:
	sce_unsupported(td, "ipmi async result", "mode %u", mode);
	return (ENOSYS);
}

static int
ipmi_disconnect(struct sce_ipmi_owner *o, struct ipmi_object *client,
    uint64_t arg, uint64_t result)
{
	struct sce_ipmi_domain *d = o->domain;
	struct ipmi_connection *c;
	struct ipmi_request *r;
	uint64_t status;
	int error, zero = 0;
	bool started = false;
	/* READ I+7c0..7f4/4560: Client::disconnect passes an uninitialized
	 * u32 output, then requires zero after a successful 310/222. It is
	 * not an input deadline. Never read the caller's stack as a budget. */
	if ((error = ipmi_in(arg, &status, sizeof(status))) != 0)
		return (error);
	mtx_lock(&d->lock);
	c = client->connection;
	if (c == NULL || !c->established) { error = ENOTCONN; goto fail; }
	if (ipmi_busy(c)) {
		TAILQ_FOREACH(r, &d->requests, link)
			if (r->connection == c && ipmi_sync_kind(r->kind) &&
			    r->state == IPMI_DELIVERED && r->invoke_busy &&
			    !r->resumable)
				c->busy_disconnect = true;
		error = EBUSY; goto fail;
	}
	c->refs++;
	mtx_unlock(&d->lock);
	r = ipmi_request_alloc(o, c->server, c, 8, 0, 3);
	if (r == NULL) { error = ENOSPC; mtx_lock(&d->lock); goto drop_c; }
	ipmi_put64(r->wire, c->session->object);
	mtx_lock(&d->lock);
	if (!c->live || !client->live)
		error = ECONNRESET;
	else if (ipmi_busy(c))
		error = EBUSY;
	else {
		c->disconnecting = true;
		ipmi_enqueue(r);
		started = true;
		error = ipmi_await(r, 0);
	}
	/* On interrupted disconnect close locally; late 222 is ENOENT. */
	if (error != 0 && started)
		ipmi_close(c, ECONNRESET);
	ipmi_request_drop(r);
	mtx_unlock(&d->lock);
	/* Console fixture writes zero after a completed disconnect. */
	if (error == 0 && status != 0)
		error = ipmi_out(&zero, status, sizeof(zero));
	if (error == 0)
		error = ipmi_out(&zero, result, sizeof(zero));
	mtx_lock(&d->lock);
drop_c:
	ipmi_connection_drop(c);
fail:
	mtx_unlock(&d->lock);
	return (error);
}

/* 202 is queued even before 201. Bound/coalesce wake records separately from
 * data admission so exhausting client payload credit cannot block shutdown. */
static int
ipmi_control(struct ipmi_object *v, uint32_t kind, uint64_t result)
{
	struct sce_ipmi_domain *d = v->owner->domain;
	struct ipmi_request *r, *p, *next;
	struct ipmi_connection *c = NULL;
	int error, zero = 0;
	if (kind == 0xb0) {
		error = ipmi_out(&zero, result, 4);
		if (error != 0)
			return (error);
		mtx_lock(&d->lock);
		if (!v->live)
			error = ENOENT;
		else if (!v->wake_pending) {
			v->wake_pending = true;
			v->wake_sequence = ++d->sequence;
			cv_broadcast(&d->changed);
		}
		mtx_unlock(&d->lock);
		return (error);
	}
	mtx_lock(&d->lock);
	if (kind == 0xa0) {
		c = v->connection;
		if (c == NULL || !c->established) { error = ENOTCONN; goto fail; }
		c->refs++;
	}
	mtx_unlock(&d->lock);
	r = ipmi_request_alloc(v->owner, c != NULL ? c->server : v, c,
	    kind == 0xa0 ? 8 : 0, 0, kind);
	if (r == NULL) { error = ENOSPC; mtx_lock(&d->lock); goto drop_c; }
	if (c != NULL)
		ipmi_put64(r->wire, c->session->object);
	mtx_lock(&d->lock);
	if (!v->live || (c != NULL && !c->live))
		error = ECONNRESET;
	else {
		TAILQ_FOREACH_SAFE(p, &d->requests, link, next) {
			if (p->connection == c && ipmi_sync_kind(p->kind)) {
				ipmi_finish(p, ECONNRESET, 0);
				ipmi_unpublish_request(p);
			}
		}
		TAILQ_FOREACH(p, &d->requests, link)
			if (p->server == r->server && p->kind == kind && p->connection == c)
				break;
		if (p == NULL)
			ipmi_enqueue(r);
		if (c != NULL)
			c->terminated = true; /* A0 does not complete disconnect. */
		error = 0;
	}
	ipmi_request_drop(r);
drop_c:
	if (c != NULL)
		ipmi_connection_drop(c);
fail:
	mtx_unlock(&d->lock);
	return (error != 0 ? error : ipmi_out(&zero, result, 4));
}

/* C46 seq 12–62: 1/21 AND, 2/22 OR; 0x20 consumes requested
 * bits only on satisfaction. Both success and failure expose the whole word.
 * Copy failure rollback and disconnect ECONNRESET are DESIGN, not retail facts.
 * ASSUMED: 0x10 clears the whole word, matching ordinary userspace EVF
 * conventions; NULL is an interruptible infinite wait. See step57. */
static int
ipmi_flags(struct thread *td, struct ipmi_object *v, uint32_t op,
    uint64_t arg, uint64_t result)
{
	uint64_t a[5] = {0}, bits = 0, consumed = 0;
	struct sce_ipmi_domain *d = v->owner->domain;
	struct ipmi_connection *c;
	sbintime_t deadline = 0;
	bool ready = false;
	int error, copy_error, zero = 0;

	if ((error = ipmi_in(arg, a, op == 0x242 ? 32 : op == 0x493 ? 16 :
	    op == 0x491 ? 32 : 40)) != 0)
		return (error);
	/* Index/mode are u32 followed by ABI padding (S22 READ). */
	a[0] = (uint32_t)a[0];
	a[2] = (uint32_t)a[2];
	if (a[1] == 0) {
		sce_unsupported(td, "ipmi flags", "unmeasured zero mask");
		return (ENOSYS);
	}
	if (op != 0x493 && a[2] != 1 && a[2] != 2 &&
	    a[2] != 0x11 && a[2] != 0x12 && a[2] != 0x21 && a[2] != 0x22) {
		sce_unsupported(td, "ipmi flags", "mode %#jx", (uintmax_t)a[2]);
		return (ENOSYS);
	}
	if (op == 0x490) {
		if ((error = ipmi_deadline(a[4], &deadline)) != 0)
			return (error);
	}
	mtx_lock(&d->lock);
	c = v->connection;
	if (c == NULL || !c->established) { error = ENOTCONN; goto out; }
	if (a[0] >= c->client->config.client.parameter) {
		error = EINVAL; goto out;
	}
	c->refs++;
	if (op == 0x493) {
		c->flags[a[0]] |= a[1];
		cv_broadcast(&d->changed);
		error = 0;
	} else {
		for (;;) {
			if (!c->live || c->client_dead) {
				error = c->server->owner->dead ? ESRCH : ECONNRESET;
				break;
			}
			bits = c->flags[a[0]];
			ready = (a[2] & 0xf) == 1 ?
			    (bits & a[1]) == a[1] : (bits & a[1]) != 0;
			if (ready) {
				if ((a[2] & 0x10) != 0) {
					consumed = bits;
					c->flags[a[0]] = 0;
				} else if ((a[2] & 0x20) != 0) {
					consumed = bits & a[1];
					c->flags[a[0]] &= ~consumed;
				}
				error = 0;
				break;
			}
			if (op == 0x491) { error = EBUSY; break; }
			error = ipmi_wait(d, deadline);
			if (error != 0) {
				bits = c->flags[a[0]];
				break;
			}
		}
	}
	mtx_unlock(&d->lock);
	copy_error = 0;
	if (op != 0x493) {
		/* READ libSceSystemService@11.00#0x92c2/0x94ac: startup async
		 * workers wait with no flag output. NULL omits the snapshot;
		 * a non-NULL bad pointer must still fault and restore consumed bits. */
		if (a[3] != 0)
			copy_error = ipmi_out(&bits, a[3], sizeof(bits));
		if (op == 0x490 && copy_error == 0)
			copy_error = ipmi_remaining(a[4], deadline);
	}
	if (error == 0 && copy_error == 0)
		copy_error = ipmi_out(&zero, result, 4);
	mtx_lock(&d->lock);
	if (copy_error != 0) {
		if (c->live && consumed != 0) {
			c->flags[a[0]] |= consumed;
			cv_broadcast(&d->changed);
		}
		error = copy_error;
	}
	ipmi_connection_drop(c);
out:
	mtx_unlock(&d->lock);
	return (error);
}

static bool
ipmi_pending_session_send(struct ipmi_object *v, struct ipmi_connection *c)
{
	struct ipmi_request *r;
	struct sce_ipmi_domain *d = v->owner->domain;

	mtx_assert(&d->lock, MA_OWNED);
	if (!c->live || !v->live || v->type != IPMI_SESSION || c->session != v)
		return (false);
	TAILQ_FOREACH(r, &d->requests, link)
		if (r->connection == c && r->kind == 1 &&
		    r->state == IPMI_DELIVERED)
			return (true);
	return (false);
}

/* C46 seq 63–87: session 253/254 -> client 252, FIFO byte records.
 * Empty EAGAIN and short-buffer EBADMSG leave result/actual untouched;
 * short-buffer preserves the head. 253's immediate success leaves timeout
 * unchanged. No captured 251, full-queue, zero-length or EFAULT policy exists.
 * ASSUMED 251: interruptible wait, absolute deadline, remaining microseconds;
 * retain the measured 252 FIFO/short-buffer behavior. */
static int
ipmi_message(struct thread *td, struct ipmi_object *v, uint32_t op,
    uint64_t arg, uint64_t result)
{
	struct sce_ipmi_domain *d = v->owner->domain;
	struct ipmi_connection *c;
	struct ipmi_queue *q;
	struct ipmi_message *m = NULL;
	uint64_t a[5] = {0}, length;
	sbintime_t deadline = 0;
	size_t charge = 0;
	bool send = op == 0x253 || op == 0x254, reserved = false;
	int error, copy_error, zero = 0;

	if ((error = ipmi_in(arg, a, op == 0x251 ? 40 : op == 0x254 ? 24 : 32)) != 0)
		return (error);
	a[0] = (uint32_t)a[0]; /* u32 index; ignore ABI padding */
	length = send ? a[2] : a[3];
	if (length == 0) {
		sce_unsupported(td, "ipmi queue", "unmeasured zero length");
		return (ENOSYS);
	}
	if (length > IPMI_PAYLOAD)
		return (EINVAL);
	if (op == 0x251 && (error = ipmi_deadline(a[4], &deadline)) != 0)
		return (error);
	mtx_lock(&d->lock);
	c = v->connection;
	/* READ: SceUserService's onNewClient sends queue-0 login notifications
	 * with Session::trySendMsg (254) before the dispatcher answers 212.
	 * Its client drains queue 0 after connect returns. ASSUMED: retain
	 * notifications on this delivered connect's bound session, with the
	 * usual limits/lifetime, but expose them only after establishment.
	 * Applying the same admission to blocking send (253) is ASSUMED. */
	if (c == NULL || (!c->established &&
	    !(send && ipmi_pending_session_send(v, c)))) {
		error = ENOTCONN;
		goto out;
	}
	if (a[0] >= c->client->config.client.queues) { error = EINVAL; goto out; }
	if (send && c->client_dead) { error = EINVAL; goto out; }
	q = &c->queues[a[0]];
	c->refs++;
	if (send) {
		charge = sizeof(*m) + length;
		if (charge > c->client->config.client.queue_size[a[0]] ||
		    q->bytes > c->client->config.client.queue_size[a[0]] - charge) {
			/* Safety cap, NOT a measured full-queue error/admission rule. */
			sce_unsupported(td, "ipmi queue", "unmeasured full admission");
			error = ENOSYS; goto drop;
		}
		if ((error = ipmi_charge(c->payer, charge)) != 0)
			goto drop;
		q->bytes += charge; /* includes copies not yet published */
		reserved = true;
		mtx_unlock(&d->lock);
		m = malloc(charge, M_IPMI, M_WAITOK | M_ZERO);
		m->length = length;
		error = ipmi_in(a[1], m->data, length);
		if (error == 0)
			error = ipmi_out(&zero, result, 4);
		mtx_lock(&d->lock);
		/* A rejected answer may have removed the request while copying,
		 * even before the connect waiter closes the connection. */
		if (error == 0 && (!c->live || (!c->established &&
		    !ipmi_pending_session_send(v, c))))
			error = ECONNRESET;
		if (error == 0) {
			STAILQ_INSERT_TAIL(&q->messages, m, link);
			m = NULL;
			reserved = false;
			cv_broadcast(&d->changed);
		}
	} else {
		for (;;) {
			if (!c->live || c->client_dead) {
				error = c->server->owner->dead ? ESRCH : ECONNRESET;
				goto receive_error;
			}
			if (!STAILQ_EMPTY(&q->messages) && !q->busy)
				break;
			if (op == 0x252) {
				error = q->busy ? EBUSY : EAGAIN;
				goto drop;
			}
			error = ipmi_wait(d, deadline);
			if (error != 0)
				goto receive_error;
		}
		m = STAILQ_FIRST(&q->messages);
		if (m == NULL) { error = EAGAIN; goto drop; }
		if (length < m->length) { error = EBADMSG; m = NULL; goto drop; }
		/* A competing copy never skips the reserved FIFO head. */
		if (q->busy) { error = EBUSY; m = NULL; goto drop; }
		q->busy = true;
		length = m->length;
		mtx_unlock(&d->lock);
		error = ipmi_out(m->data, a[1], length);
		if (error == 0)
			error = ipmi_out(&length, a[2], sizeof(length));
		if (error == 0 && op == 0x251)
			error = ipmi_remaining(a[4], deadline);
		if (error == 0)
			error = ipmi_out(&zero, result, 4);
		mtx_lock(&d->lock);
		q->busy = false;
		if (error == 0) {
			STAILQ_REMOVE_HEAD(&q->messages, link);
			charge = sizeof(*m) + length;
			reserved = true;
		} else
			m = NULL; /* DESIGN: failed copies retain the head */
		cv_broadcast(&d->changed);
	}
	goto release_message;
receive_error:
	mtx_unlock(&d->lock);
	copy_error = ipmi_remaining(a[4], deadline);
	mtx_lock(&d->lock);
	if (copy_error != 0)
		error = copy_error;
release_message:
	/* Free outside the mutex while our connection ref pins the payer. */
	mtx_unlock(&d->lock);
	free(m, M_IPMI);
	mtx_lock(&d->lock);
	if (reserved) {
		q->bytes -= charge;
		ipmi_uncharge(c->payer, charge);
	}
drop:
	ipmi_connection_drop(c);
out:
	mtx_unlock(&d->lock);
	return (error);
}

/* 0x10: diagnostic event. S22 READ: the event identifier travels in `kid`
 * (not an object KID) with an optional 64-byte record; SysCore's dispatcher
 * threads send kid 0x1f00 with a 64-byte block (VM trace, op-mol.10). The
 * record has no decoded meaning, so it is traced through SDT, never modelled:
 * no object lookup, no owner/domain, no state. arg5 points at a kernel copy
 * that is valid only for the probe's duration. */
SDT_PROBE_DEFINE6(sce, , , ipmi__diag, "pid_t", "uint32_t", "size_t", "uint64_t",
    "uint64_t", "uint64_t *");
static int
ipmi_diag(struct thread *td, uint32_t kid, uint64_t arg, size_t size,
    uint64_t result)
{
	uint64_t record[8];
	int error, zero = 0;
	if (size != 0 && size != sizeof(record))
		return (EINVAL);
	memset(record, 0, sizeof(record));
	if ((error = ipmi_in(arg, record, size)) != 0 ||
	    (error = ipmi_out(&zero, result, 4)) != 0)
		return (error);
	SDT_PROBE6(sce, , , ipmi__diag, td->td_proc->p_pid, kid, size, record[0],
	    record[1], record);
	return (0);
}

int
sys_orbis_ipmimgr_call(struct thread *td, struct orbis_ipmimgr_call_args *uap)
{
	struct sce_proc *sp;
	struct sce_ipmi_owner *o;
	struct sce_ipmi_domain *d;
	struct ipmi_object *v;
	struct ipmi_connection *c;
	uint64_t arg = (uintptr_t)uap->args, result = (uintptr_t)uap->result;
	uint64_t value, wake[3];
	uint32_t op = uap->op;
	int error = 0, zero = 0;
	/* Defense in depth; only the Orbis sysent has this entry. */
	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if (op == 0x10) {
		error = ipmi_diag(td, uap->kid, arg, uap->args_size, result);
		if (error == 0)
			td->td_retval[0] = 0;
		return (error);
	}
	switch (op) {
	case 0: case 1: case 2: case 3: case 4: case 5:
	case 0x201: case 0x202: case 0x212: case 0x222:
	case 0x400: case 0x310: case 0x320: case 0x232: case 0x520:
	case 0x241: case 0x242: case 0x243: case 0x444:
	case 0x490: case 0x491: case 0x493:
	case 0x251: case 0x252: case 0x253: case 0x254:
	case 0x302: case 0x464: case 0x465: case 0x466: case 0x467: case 0x468:
		break;
	default:
		sce_unsupported(td, "ipmimgr_call", "op %#x", op);
		return (ENOSYS);
	}
	/* The measured create with size 23 still reads the complete 24-byte
	 * pointer block. Other short blocks are rejected, never overread. */
	size_t needed = op == 0 || op == 2 || op == 0x202 || op == 0x232 ? 24 :
	    op == 4 ? 16 : op == 0x201 || op == 0x400 ? 32 :
	    op == 0x490 || op == 0x251 || op == 0x243 ? 40 : op == 0x491 || op == 0x252 || op == 0x253 ? 32 :
	    op == 0x242 ? 32 : op == 0x493 ? 16 : op == 0x254 ? 24 : op == 0x320 || op == 0x241 ? 48 :
	    op == 0x212 || op == 0x222 || op == 0x444 ? 4 :
	    op == 0x310 || op == 0x302 || (op >= 0x464 && op <= 0x468) ? 8 : 0;
	if (uap->args_size < needed && !((op == 0 || op == 2) && uap->args_size == 23))
		return (EINVAL);
	sp = sce_proc_get(td->td_proc);
	/* A syscall's own image remains attached until all its threads leave.
	 * Cross-process operations retain owner/object refs, never sp or proc. */
	o = ipmi_owner(td, sp);
	d = o->domain;
	if (op == 0 || op == 2 || op == 4) {
		error = ipmi_create(td, o, op, arg, result);
		goto release_owner;
	}
	mtx_lock(&d->lock);
	v = ipmi_find(d, uap->kid);
	if (v == NULL) { error = ENOENT; goto unlock; }
	if (v->owner != o && op != 0x212 && op != 0x222) {
		error = EPERM; goto unlock;
	}
	/* Reply-to-connect uses a CLIENT KID belonging to the peer; the
	 * handshake path separately verifies the owning server relationship. */
	enum ipmi_type type = op == 1 || op == 0x201 || op == 0x202 || op == 0x466 || op == 0x444 ?
	    IPMI_SERVER : op == 5 || op == 0x232 || op == 0x302 || op == 0x464 || op == 0x465 ||
	    op == 0x468 || op == 0x242 || op == 0x493 || op == 0x253 || op == 0x254 ?
	    IPMI_SESSION : IPMI_CLIENT;
	if (v->type != type) { error = EINVAL; goto unlock; }
	v->refs++;
	mtx_unlock(&d->lock);
	switch (op) {
	case 1: case 3: case 5:
		mtx_lock(&d->lock);
		if (op == 1) {
			TAILQ_FOREACH(c, &d->connections, link)
				if (c->server == v)
					break;
			if (c != NULL)
				error = EBUSY;
		}
		if (op == 3 && (v->connecting ||
		    (v->connection != NULL && ipmi_destroy_busy(v->connection))))
			error = EBUSY;
		mtx_unlock(&d->lock);
		if (error == 0)
			error = ipmi_out(&zero, result, 4);
		mtx_lock(&d->lock);
		/* Recheck atomically against a concurrent connect. */
		if (error == 0 && op == 1) {
			TAILQ_FOREACH(c, &d->connections, link)
				if (c->server == v)
					break;
			if (c != NULL)
				error = EBUSY;
		}
		if (error == 0 && op == 3 && (v->connecting ||
		    (v->connection != NULL && ipmi_destroy_busy(v->connection))))
			error = EBUSY;
		if (error == 0)
			ipmi_remove(v);
		bool pending_client = op == 3 && error == EBUSY && v->connecting;
		mtx_unlock(&d->lock);
		if (pending_client) {
			int minus_one = -1;
			int copy_error = ipmi_out(&minus_one, result, 4);
			if (copy_error != 0)
				error = copy_error;
		}
		break;
	case 0x400:
		error = ipmi_connect(o, v, arg, result);
		if (error != 0)
			SDT_PROBE4(sce, , , ipmi__connect__failed,
			    td->td_proc->p_pid, v->kid, v->name, error);
		break;
	case 0x201: error = ipmi_receive(td, v, arg, result); break;
	case 0x212: case 0x222:
		error = ipmi_handshake(o, v, op, arg, result); break;
	case 0x320: error = ipmi_invoke(td, o, v, arg, result); break;
	case 0x232: error = ipmi_reply(td, v, arg, result); break;
	case 0x241: error = ipmi_async_submit(td, o, v, arg, result); break;
	case 0x242: case 0x243: case 0x444:
		error = ipmi_async_result(td, v, op, arg, result, uap->cookie); break;
	case 0x310: error = ipmi_disconnect(o, v, arg, result); break;
	case 0x202:
		error = ipmi_in(arg, wake, sizeof(wake));
		if (error == 0 && (wake[0] != 1 || wake[1] != 0 || wake[2] != 0)) {
			sce_unsupported(td, "ipmi wake", "unmeasured mode");
			error = ENOSYS;
		}
		if (error == 0)
			error = ipmi_control(v, 0xb0, result);
		break;
	case 0x490: case 0x491: case 0x493:
		error = ipmi_flags(td, v, op, arg, result); break;
	case 0x251: case 0x252: case 0x253: case 0x254:
		error = ipmi_message(td, v, op, arg, result); break;
	case 0x520: error = ipmi_control(v, 0xa0, result); break;
	case 0x464:
		/* READ libSceIpmi@11.00#0x5170, #0x3e50: one destination
		 * pointer, FOUR output bytes; SessionImpl::isPeerPrivileged
		 * tests nonzero. The queried identity is the session's CLIENT,
		 * not the server issuing this syscall. Errors/lifetime policy
		 * follow the existing owner-local session metadata getters. */
		error = ipmi_in(arg, &value, 8);
		if (error == 0) {
			uint32_t proc_type = 0;
			mtx_lock(&d->lock);
			c = v->connection;
			if (c == NULL || c->client->owner->dead)
				error = ENOENT;
			else
				proc_type = c->client->owner->proc_type;
			mtx_unlock(&d->lock);
			if (error == 0)
				error = ipmi_out(&proc_type, value, sizeof(proc_type));
			if (error == 0)
				error = ipmi_out(&zero, result, 4);
		}
		break;
	default: /* Small metadata getters needed by the dispatcher. */
		error = ipmi_in(arg, &value, 8); /* local destination ptr */
		if (error == 0) {
			uint64_t data = v->user_data;
			mtx_lock(&d->lock);
			c = v->connection;
			if (op == 0x302 || op == 0x465) {
				if (c == NULL)
					error = ENOENT;
				else
					data = op == 0x302 ? (uint64_t)c->client->owner->pid :
					    c->server->object;
			}
			mtx_unlock(&d->lock);
			if (error == 0)
				error = ipmi_out(&data, value, op == 0x302 ? 4 : 8);
			if (error == 0)
				error = ipmi_out(&zero, result, 4);
		}
		break;
	}
	mtx_lock(&d->lock);
	ipmi_object_drop(v);
unlock:
	mtx_unlock(&d->lock);
release_owner:
	ipmi_gc(d);
	ipmi_owner_drop(o);
	if (error == IPMI_FATAL_ACK || error == IPMI_FATAL_RECEIVE)
		ipmi_fatal(td, error == IPMI_FATAL_ACK ? 0x04440000 : 0x02010006);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
