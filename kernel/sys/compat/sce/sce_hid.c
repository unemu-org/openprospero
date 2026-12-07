/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Exact-jail HID control and authored one-pad state. READ transports and
 * ASSUMED policy: docs/research/s27-hid-state.md. No userspace input feed.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/ioccom.h>
#include <sys/fcntl.h>
#include <sys/filio.h>
#include <sys/jail.h>
#include <sys/malloc.h>
#include <sys/osd.h>
#include <sys/poll.h>
#include <sys/ucred.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <vm/vm.h>
#include <vm/vm_object.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_hid.h>
#include <compat/sce/sce_dynlib.h>

static MALLOC_DEFINE(M_SCEHID, "sce_hid", "Sony HID jail state");

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_hid_dev;
static u_int sce_hid_refs;
static struct mtx sce_hid_lock;
struct sce_hid_registration_state {
	uint32_t handle, port, state, selector;
	uint64_t generation, cursor, binding_revision;
	bool reading;
};
struct sce_hid_file {
	struct prison *prison;
	struct sce_proc *owner; /* borrowed; live entries detach before release */
	pid_t pid; /* opening process; owner detach prevents PID reuse aliases */
	uint64_t handle;
	uint8_t privilege[4];
	/* ASSUMED fd-owned registrations; dup shares cdevpriv, exec revokes. */
	struct sce_hid_registration_state registrations[16];
};
static uint64_t sce_hid_next_handle;
static uint32_t sce_hid_next_registration;
/* Full command identity, bounded for the entire module lifetime. */
#define SCE_HID_LOG_COMMANDS 16
static u_long sce_hid_logged[SCE_HID_LOG_COMMANDS];
static u_int sce_hid_nlogged;
/* Saturating count of calls beyond the table, not distinct commands. */
static u_int sce_hid_saturated;
static bool sce_hid_saturation_logged;

/* Console/klog diagnostics have no lifetime cap. Account for every received
 * request, including rejected ones; report rate suppression explicitly. */
static struct timeval sce_hid_focus_last;
static int sce_hid_focus_pps;
static uint64_t sce_hid_focus_requests, sce_hid_focus_suppressed;

static void
sce_hid_focus_log(struct thread *td, const struct sce_hid_focus_request *r,
    const struct sce_hid_focus *f, int error)
{
	struct timeval tv;
	uint64_t sequence, suppressed;
	int32_t ids[4] = {0};
	bool emit;

	getmicrouptime(&tv);
	mtx_lock(&sce_hid_lock);
	sequence = ++sce_hid_focus_requests;
	emit = ppsratecheck(&sce_hid_focus_last, &sce_hid_focus_pps, 16);
	if (!emit) sce_hid_focus_suppressed++;
	suppressed = sce_hid_focus_suppressed;
	mtx_unlock(&sce_hid_lock);
	if (!emit) return;
	if (f != NULL)
		for (int i = 0; i < MIN(MAX(f->count, 0), 4); i++) ids[i] = f->pids[i];
	printf("opgpu: hid-focus time_us=%ju caller_pid=%d jail=%d selector=%u "
	    "application=%u copied=%u count=%d ids=[%d,%d,%d,%d] error=%d "
	    "outer=%u request=%ju suppressed_total=%ju\n",
	    (uintmax_t)((uint64_t)tv.tv_sec * 1000000 + tv.tv_usec),
	    td->td_proc->p_pid, td->td_ucred->cr_prison->pr_id,
	    r != NULL ? r->selector : 0, r != NULL ? r->application : 0,
	    (unsigned)(f != NULL), f != NULL ? f->count : 0,
	    ids[0], ids[1], ids[2], ids[3], error,
	    (unsigned)(r != NULL), (uintmax_t)sequence, (uintmax_t)suppressed);
}

static bool
sce_hid_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_hid_busy(void)
{
	return (atomic_load_acq_int(&sce_hid_refs) != 0);
}

/* OSD lifetime is the exact jail, not its parent or a numeric jail id.
 * No process pointers: lists survive close/exec and are replaced explicitly.
 * All list access uses the domain lock; no user copy under either mutex. */
struct sce_hid_domain {
	struct mtx lock;
	struct sce_hid_focus focus[2][4]; /* process/application, selector */
	struct sce_hid_pad_sample current, history[SCE_HID_PAD_HISTORY];
	/* ASSUMED sole-device route policy. Original SysCore owns user/handle
	 * binding; these are encoded Pad ports, not registration handles. */
	bool pad_ports[SCE_HID_PAD_ROUTES], vibration_disabled;
	struct {
		uint64_t handle, cursor;
		sce_hid_pad_notify_t *notify;
		void *arg;
	} clients[SCE_HID_PAD_CLIENTS];
};
static int sce_hid_slot;

static void
sce_hid_domain_free(void *data)
{
	struct sce_hid_domain *domain = data;

	mtx_destroy(&domain->lock);
	free(domain, M_SCEHID);
}

static struct sce_hid_domain *
sce_hid_domain(struct prison *pr)
{
	struct sce_hid_domain *domain, *fresh;
	void **reserved;

	mtx_lock(&pr->pr_mtx);
	domain = osd_jail_get(pr, sce_hid_slot);
	mtx_unlock(&pr->pr_mtx);
	if (domain != NULL)
		return (domain);
	fresh = malloc(sizeof(*fresh), M_SCEHID, M_WAITOK | M_ZERO);
	mtx_init(&fresh->lock, "sce hid jail", NULL, MTX_DEF);
	reserved = osd_reserve(sce_hid_slot);
	mtx_lock(&pr->pr_mtx);
	domain = osd_jail_get(pr, sce_hid_slot);
	if (domain == NULL) {
		domain = fresh;
		fresh = NULL;
		(void)osd_jail_set_reserved(pr, sce_hid_slot, reserved, domain);
		reserved = NULL;
	}
	mtx_unlock(&pr->pr_mtx);
	if (reserved != NULL)
		osd_free_reserved(reserved);
	if (fresh != NULL)
		sce_hid_domain_free(fresh);
	/* The caller holds this exact prison alive. */
	return (domain);
}

/* READ SysCore uses application selector 3 with primary PIDs. The caller
 * holds this exact jail alive. This snapshot confers no input privileges. */
void
sce_hid_app_focus(struct prison *pr, struct sce_hid_focus *focus)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	mtx_lock(&domain->lock);
	*focus = domain->focus[1][3];
	mtx_unlock(&domain->lock);
}

static uint64_t
sce_hid_time_us(void)
{
	struct timeval tv;

	getmicrouptime(&tv);
	return ((uint64_t)tv.tv_sec * 1000000 + tv.tv_usec);
}

int
sce_hid_pad_set(struct prison *pr, bool attached, uint32_t buttons)
{
	struct sce_hid_domain *domain;
	struct sce_hid_pad_sample *sample;
	bool topology;
	u_int i;

	if ((buttons & ~SCE_HID_PAD_BUTTONS) != 0 || (!attached && buttons != 0))
		return (EINVAL);
	domain = sce_hid_domain(pr);
	mtx_lock(&domain->lock);
	sample = &domain->current;
	if (sample->attached == attached && sample->buttons == buttons) {
		mtx_unlock(&domain->lock);
		return (0);
	}
	if (sample->sequence == UINT64_MAX ||
	    (attached && !sample->attached && sample->generation == UINT64_MAX)) {
		mtx_unlock(&domain->lock);
		return (EOVERFLOW);
	}
	if (attached && !sample->attached)
		sample->generation++;
	topology = sample->attached != attached;
	sample->sequence++;
	sample->time_us = sce_hid_time_us();
	sample->attached = attached;
	sample->buttons = buttons; /* detach always releases every button */
	if (!attached) {
		memset(domain->pad_ports, 0, sizeof(domain->pad_ports));
		domain->vibration_disabled = false;
	}
	domain->history[sample->sequence % SCE_HID_PAD_HISTORY] = *sample;
	if (topology) {
		for (i = 0; i < SCE_HID_PAD_CLIENTS; i++)
			if (domain->clients[i].notify != NULL)
				domain->clients[i].notify(domain->clients[i].arg,
				    sample);
	}
	mtx_unlock(&domain->lock);
	return (0);
}

int
sce_hid_pad_client_open(struct prison *pr, uint64_t *handle)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	u_int i;
	int error = EMFILE;

	/* Global -> domain is the only nested lock order. Never copy userspace
	 * memory under either lock. No handle reuse across close or jail death. */
	mtx_lock(&sce_hid_lock);
	mtx_lock(&domain->lock);
	for (i = 0; i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != 0)
			continue;
		if (sce_hid_next_handle == UINT64_MAX) {
			error = EOVERFLOW;
			break;
		}
		*handle = domain->clients[i].handle = ++sce_hid_next_handle;
		/* A late client can observe the current state without draining
		 * another client. This is internal history, not scePadRead ABI. */
		domain->clients[i].cursor = domain->current.sequence == 0 ? 0 :
		    domain->current.sequence - 1;
		atomic_add_acq_int(&sce_hid_refs, 1);
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	mtx_unlock(&sce_hid_lock);
	return (error);
}

int
sce_hid_pad_subscribe(struct prison *pr, uint64_t handle,
    sce_hid_pad_notify_t *notify, void *arg)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	u_int i;
	int error = EBADF;

	if (notify == NULL)
		return (EINVAL);
	mtx_lock(&domain->lock);
	for (i = 0; handle != 0 && i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != handle)
			continue;
		if (domain->clients[i].notify != NULL) {
			error = EBUSY;
			break;
		}
		domain->clients[i].notify = notify;
		domain->clients[i].arg = arg;
		/* Snapshot and subscription have no lost-transition window. */
		notify(arg, &domain->current);
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	return (error);
}

int
sce_hid_pad_client_close(struct prison *pr, uint64_t handle)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	u_int i;
	int error = EBADF;

	mtx_lock(&domain->lock);
	for (i = 0; handle != 0 && i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != handle)
			continue;
		memset(&domain->clients[i], 0, sizeof(domain->clients[i]));
		atomic_subtract_rel_int(&sce_hid_refs, 1);
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	return (error);
}

int
sce_hid_pad_read(struct prison *pr, uint64_t handle, bool history,
    struct sce_hid_pad_sample *out)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	uint64_t sequence, *cursor;
	u_int i;
	int error = EBADF;

	mtx_lock(&domain->lock);
	for (i = 0; handle != 0 && i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != handle)
			continue;
		if (!history) {
			*out = domain->current;
			error = 0;
			break;
		}
		cursor = &domain->clients[i].cursor;
		sequence = domain->current.sequence;
		if (*cursor == sequence) {
			error = EAGAIN;
			break;
		}
		if (sequence - *cursor > SCE_HID_PAD_HISTORY) {
			*cursor = sequence - 1;
			error = EOVERFLOW;
			break;
		}
		*out = domain->history[(++*cursor) % SCE_HID_PAD_HISTORY];
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	return (error);
}

/* Called under sce_hid_lock. Keep the slot revision across revocation;
 * the monotonically allocated handle also guards unregister/slot reuse. */
static void
sce_hid_registration_clear(struct sce_hid_registration_state *registration)
{
	uint64_t revision = registration->binding_revision + 1;

	memset(registration, 0, sizeof(*registration));
	registration->binding_revision = revision;
}

/* Iteration takes sce_hid_lock -> cdevpriv_mtx -> prison/domain locks.
 * Callbacks never allocate or copy userspace memory: every file's domain
 * already exists. Devfs unlinks and drops cdevpriv_mtx before its destructor
 * takes sce_hid_lock; a closing file needs no further owner access. */
static int
sce_hid_file_detach(void *data, void *arg)
{
	struct sce_hid_file *file = data;
	u_int i;

	if (file->owner == arg) {
		/* A live handle implies the domain exists: no allocation here. */
		if (file->handle != 0)
			(void)sce_hid_pad_client_close(file->prison, file->handle);
		file->handle = 0;
		file->owner = NULL;
		memset(file->privilege, 0, sizeof(file->privilege));
		for (i = 0; i < 16; i++)
			sce_hid_registration_clear(&file->registrations[i]);
	}
	return (0);
}

void
sce_hid_detach(struct sce_proc *owner)
{
	if (sce_hid_dev == NULL)
		return;
	mtx_lock(&sce_hid_lock);
	(void)devfs_foreach_cdevpriv(sce_hid_dev, sce_hid_file_detach, owner);
	mtx_unlock(&sce_hid_lock);
}

static void
sce_hid_file_free(void *data)
{
	struct sce_hid_file *file = data;
	u_int i;

	mtx_lock(&sce_hid_lock);
	/* Devfs keeps cdevpriv alive until in-flight ioctls finish. */
	for (i = 0; i < 16; i++)
		sce_hid_registration_clear(&file->registrations[i]);
	if (file->handle != 0)
		(void)sce_hid_pad_client_close(file->prison, file->handle);
	mtx_unlock(&sce_hid_lock);
	prison_free(file->prison);
	free(file, M_SCEHID);
	atomic_subtract_rel_int(&sce_hid_refs, 1);
}

static int
sce_hid_file_inherit(void *data, void *arg)
{
	struct sce_hid_file *other = data, *file = arg;

	if (other != file && other->owner == file->owner &&
	    other->prison == file->prison) {
		memcpy(file->privilege, other->privilege, sizeof(file->privilege));
		return (1);
	}
	return (0);
}

static int
sce_hid_open(struct cdev *dev __unused, int flags __unused, int fmt __unused,
    struct thread *td)
{
	struct prison *pr = td->td_ucred->cr_prison;
	struct sce_hid_file *file;
	struct sce_proc *owner;
	int error;

	if (!sce_hid_orbis(td))
		return (EPERM);
	file = malloc(sizeof(*file), M_SCEHID, M_WAITOK | M_ZERO);
	error = sce_hid_pad_client_open(pr, &file->handle);
	if (error != 0) {
		free(file, M_SCEHID);
		return (error);
	}
	file->prison = pr;
	owner = sce_proc_get(td->td_proc);
	prison_hold(pr);
	atomic_add_acq_int(&sce_hid_refs, 1);
	error = devfs_set_cdevpriv(file, sce_hid_file_free);
	if (error != 0) {
		sce_hid_file_free(file);
		return (error);
	}
	/* Registration can sleep. A NULL owner hides this file from sibling
	 * inheritance/updates until owner and privileges are ready together.
	 * Exec/exit serialize against the image's in-flight open syscall. */
	mtx_lock(&sce_hid_lock);
	file->owner = owner;
	file->pid = td->td_proc->p_pid;
	(void)devfs_foreach_cdevpriv(sce_hid_dev, sce_hid_file_inherit, file);
	mtx_unlock(&sce_hid_lock);
	return (0);
}

static int
sce_hid_file_share(void *data, void *arg)
{
	struct sce_hid_file *other = data, *file = arg;

	if (other != file && other->owner == file->owner &&
	    other->prison == file->prison)
		memcpy(other->privilege, file->privilege, sizeof(file->privilege));
	return (0);
}

static int
sce_hid_access(struct thread *td)
{
	struct sce_hid_file *file;
	struct sce_proc *owner;
	int error;

	if (!sce_hid_orbis(td))
		return (EPERM);
	error = devfs_get_cdevpriv((void **)&file);
	if (error != 0)
		return (error);
	/* A passed descriptor must not carry state across a jail attach. */
	if (file->prison != td->td_ucred->cr_prison)
		return (EXDEV);
	owner = sce_proc_get(td->td_proc);
	mtx_lock(&sce_hid_lock);
	error = file->owner == owner ? 0 : EBADF;
	mtx_unlock(&sce_hid_lock);
	return (error);
}

static bool
sce_hid_system(struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	bool system;

	sx_slock(&sp->lock);
	system = !sp->title;
	sx_sunlock(&sp->lock);
	return (system);
}

static void
sce_hid_log(struct thread *td, u_long cmd)
{
	u_int i;
	const char *operation = cmd == 0 ? "write" : cmd == ~0UL ? "read" :
	    cmd == ~1UL ? "mmap" : "ioctl";
	int error = cmd == ~0UL ? ENODEV : cmd == ~1UL ? EINVAL : ENOTTY;

	/* Serialize lookup, emission and insertion so concurrent retries log once. */
	mtx_lock(&sce_hid_lock);
	for (i = 0; i < sce_hid_nlogged; i++) {
		if (sce_hid_logged[i] == cmd)
			goto out;
	}
	if (sce_hid_nlogged == SCE_HID_LOG_COMMANDS) {
		if (sce_hid_saturated != ~0U)
			sce_hid_saturated++;
		if (!sce_hid_saturation_logged)
			sce_hid_saturation_logged = sce_unsupported(td, "hid",
			    "further unsupported commands not individually logged");
		goto out;
	}
	/* A rate-limited refusal must remain eligible for a later retry. */
	if (sce_unsupported(td, "hid", "%s request %#lx size %lu: "
	    "unsupported, errno %d", operation, cmd, (u_long)IOCPARM_LEN(cmd), error))
		sce_hid_logged[sce_hid_nlogged++] = cmd;
out:
	mtx_unlock(&sce_hid_lock);
}

/* READ SysCore +0x6b803/+0x6b8c4: both use the bounded24-slot
 * allocator. Keep standard DS4 and dedicated routes independent. */
static int
sce_hid_port_index(uint32_t port)
{
	if (port >= SCE_HID_DS4_PORT_BASE &&
	    port - SCE_HID_DS4_PORT_BASE < SCE_HID_PAD_PORTS)
		return (port - SCE_HID_DS4_PORT_BASE);
	if (port >= SCE_HID_PAD_PORT_BASE &&
	    port - SCE_HID_PAD_PORT_BASE < SCE_HID_PAD_PORTS)
		return (SCE_HID_PAD_PORTS + port - SCE_HID_PAD_PORT_BASE);
	return (-1);
}

struct sce_hid_handle_control {
	struct prison *prison;
	struct sce_hid_domain *domain;
	const struct sce_hid_handle_request *request;
	u_long cmd;
	int error;
};

/* Called under sce_hid_lock and devfs's cdevpriv traversal lock. No process
 * lookup, allocation or user access. Exec/exit/final close revoke targets
 * under the same HID lock; registrations are never reused. */
static int
sce_hid_handle_control(void *data, void *arg)
{
	struct sce_hid_file *target = data;
	struct sce_hid_handle_control *control = arg;
	const struct sce_hid_handle_request *request = control->request;
	struct sce_hid_domain *domain = control->domain;
	u_int i;

	if (target->owner == NULL || target->prison != control->prison ||
	    target->pid != request->pid)
		return (0);
	for (i = 0; i < 16; i++)
		if (target->registrations[i].handle == request->handle)
			break;
	if (i == 16)
		return (0);
	/* The authored physical device is a Pad. A logical keyboard must never
	 * receive its reports through an accidentally reused numeric handle. */
	if (control->cmd == SCE_HID_CONNECT_HANDLE &&
	    target->registrations[i].selector != 3) {
		control->error = ENODEV;
		return (1);
	}
	control->error = 0;
	mtx_lock(&domain->lock);
	if (control->cmd == SCE_HID_CONNECT_HANDLE) {
		/* ASSUMED routing policy: bind only an attached, routed device.
		 * Generation tracks physical attachment; revision tracks each
		 * logical reset, including a reconnect to the same attachment. */
		if (!domain->current.attached ||
		    !domain->pad_ports[sce_hid_port_index(request->value)]) {
			control->error = ENODEV;
		} else {
			if (target->registrations[i].port != request->value ||
			    target->registrations[i].generation != domain->current.generation) {
				target->registrations[i].binding_revision++;
				target->registrations[i].cursor = domain->current.sequence - 1;
			}
			target->registrations[i].port = request->value;
			target->registrations[i].generation =
			    domain->current.generation;
		}
	} else if (control->cmd == SCE_HID_DISCONNECT_HANDLE) {
		/* Cleanup remains valid after physical detach, preserving the
		 * registration for a later explicit connection. */
		target->registrations[i].binding_revision++;
		target->registrations[i].port = 0;
		target->registrations[i].generation = 0;
	} else {
		/* READ opaque states 0/1. Retain them; no raw report format,
		 * enabled/disabled meaning or sample delivery is asserted. */
		target->registrations[i].state = request->value;
	}
	mtx_unlock(&domain->lock);
	return (1);
}

/* Own-fd registration, independent of the kernel topology client's cursor.
 * Copy a bounded snapshot without user access under mutexes; reserve the
 * cursor across copyout so faults can retry without losing button edges. */
static int
sce_hid_read_pad(struct sce_hid_file *file,
    const struct sce_hid_read_request *request, struct thread *td)
{
	struct sce_hid_raw_sample *raw;
	struct sce_hid_registration_state *registration;
	struct sce_hid_registration_state saved;
	struct sce_hid_pad_sample sample;
	struct sce_hid_domain *domain;
	uint64_t cursor, sequence;
	uint32_t key = 0, conversion = 1;
	u_int i, count = 0;
	int error;

	/* READ ordinary flags0/2/4, count1..64. The large private diagnostic
	 * flags3 form is a separate contract and remains unadmitted. */
	if (request->count == 0 || request->count > SCE_HID_PAD_HISTORY ||
	    (request->flags != 0 && request->flags != 2 && request->flags != 4))
		return (EINVAL);
	raw = malloc(request->count * sizeof(*raw), M_SCEHID, M_WAITOK | M_ZERO);
	domain = sce_hid_domain(file->prison);
	mtx_lock(&sce_hid_lock);
	for (i = 0; i < 16; i++)
		if (request->handle != 0 &&
		    file->registrations[i].handle == request->handle)
			break;
	error = EBADF;
	if (i == 16 || file->registrations[i].selector != 3)
		goto unlock;
	registration = &file->registrations[i];
	if (registration->reading) {
		error = EBUSY;
		goto unlock;
	}
	saved = *registration;
	cursor = saved.cursor;
	mtx_lock(&domain->lock);
	sequence = domain->current.sequence;
	if (sce_hid_port_index(saved.port) >= 0 &&
	    domain->pad_ports[sce_hid_port_index(saved.port)] &&
	    domain->current.attached && saved.generation == domain->current.generation) {
		key = SCE_HID_PAD_KEY;
		if (sequence - cursor > SCE_HID_PAD_HISTORY) {
			/* ASSUMED explicit loss/resync policy, matching the internal
			 * API: next call gets current state, no silent edge loss. */
			registration->cursor = sequence - 1;
			mtx_unlock(&domain->lock);
			error = EOVERFLOW;
			goto unlock;
		}
		while (cursor < sequence && count < request->count) {
			sample = domain->history[(++cursor) % SCE_HID_PAD_HISTORY];
			if (!sample.attached || sample.generation != saved.generation)
				continue;
			raw[count].timestamp = sample.time_us;
			/* READ system consumer: bit16 drives PS, bit31 is a separate
			 * Intercepted event. The title measurement supplied an action
			 * marker, not a privileged raw PS report. Keep internal history
			 * unchanged and translate only at this wire boundary. */
			raw[count].buttons = sample.buttons & ~SCE_HID_PAD_PS;
			if ((sample.buttons & SCE_HID_PAD_PS) != 0)
				raw[count].buttons |= SCE_HID_RAW_PAD_PS;
			/* ASSUMED neutral u8 sticks, released triggers, no touch,
			 * motion or extension payload; zero allocation above. */
			memset(raw[count].sticks, 128, sizeof(raw[count].sticks));
			count++;
		}
	}
	mtx_unlock(&domain->lock);
	registration->reading = true;
	mtx_unlock(&sce_hid_lock);
	error = 0;
	if (count != 0)
		error = copyout(raw, (void *)(uintptr_t)request->samples,
		    count * sizeof(*raw));
	if (error == 0)
		error = copyout(&key, (void *)(uintptr_t)request->device_key, sizeof(key));
	if (error == 0)
		error = copyout(&conversion, (void *)(uintptr_t)request->conversion,
		    sizeof(conversion));
	mtx_lock(&sce_hid_lock);
	/* ASSUMED completion policy: successful copies return the saved snapshot
	 * and count even if controls revoked/reset the binding during copyout.
	 * Copy faults still return their error. A stale completion never changes
	 * the cursor, even after reconnect to the same port and generation. */
	if (registration->handle == saved.handle) {
		registration->reading = false;
		if (error == 0 && registration->port == saved.port &&
		    registration->generation == saved.generation &&
		    registration->binding_revision == saved.binding_revision)
			registration->cursor = cursor;
	}
	if (error == 0)
		td->td_retval[0] = count;
unlock:
	mtx_unlock(&sce_hid_lock);
	free(raw, M_SCEHID);
	return (error);
}

static int
sce_hid_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	const struct sce_hid_focus_request *request;
	struct sce_hid_domain *domain;
	struct sce_hid_focus focus;
	struct sce_hid_file *file;
	struct sce_hid_pad_sample sample;
	const struct sce_hid_idle_request *idle;
	const struct sce_hid_privilege_request *privilege;
	const struct sce_hid_device_request *query;
	const struct sce_hid_registration *registration;
	const struct sce_hid_unregistration *unregistration;
	const struct sce_hid_port_request *port;
	const struct sce_hid_vibration_request *vibration;
	const struct sce_hid_handle_request *handle_request;
	struct sce_hid_handle_control control;
	struct sce_hid_pad_info info;
	/* ASSUMED nominal virtual calibration, not this owner's factory data.
	 * Nonzero speeds and axis spans satisfy the READ Pad divisors. */
	static const struct sce_hid_pad_calibration calibration = {
		.gyro_plus = { 8192, 8192, 8192 },
		.gyro_minus = { -8192, -8192, -8192 },
		.speed_plus = 540, .speed_minus = 540,
		.accel_plus = { 8192, 8192, 8192 },
		.accel_minus = { -8192, -8192, -8192 },
	};
	/* READ five-word consumer minimum; ASSUMED nominal finite ratios,
	 * no full retail reply extent or word0 meaning established. */
	static const struct sce_hid_calibration_ratios ratios = {
		.gyro_numerator = 540, .gyro_denominator = 8192,
		.accel_numerator = 1, .accel_denominator = 8192,
	};
	uint64_t elapsed, now;
	int error, i;
	bool focus_copied = false;

	error = sce_hid_access(td);
	if (error != 0) {
		if (cmd == SCE_HID_FOCUS)
			sce_hid_focus_log(td, NULL, NULL, error);
		return (error);
	}
	if (cmd == FIONBIO || cmd == FIOASYNC)
		return (0);
	(void)devfs_get_cdevpriv((void **)&file); /* access checked above */
	if (cmd == SCE_HID_READ_PAD)
		return (sce_hid_read_pad(file, (const void *)data, td));
	if (cmd == SCE_HID_CONNECT_HANDLE || cmd == SCE_HID_DISCONNECT_HANDLE ||
	    cmd == SCE_HID_SET_HANDLE_STATE) {
		/* ASSUMED system-only, exact-jail authority; the target may own
		 * a different fd and image, as the original SysCore caller does. */
		if (!sce_hid_system(td))
			return (EPERM);
		handle_request = (const void *)data;
		if (handle_request->pid <= 0 || handle_request->handle == 0 ||
		    handle_request->handle > INT32_MAX)
			return (EINVAL);
		if ((cmd == SCE_HID_CONNECT_HANDLE &&
		    sce_hid_port_index(handle_request->value) < 0) ||
		    (cmd == SCE_HID_DISCONNECT_HANDLE && handle_request->value != UINT32_MAX) ||
		    (cmd == SCE_HID_SET_HANDLE_STATE && handle_request->value > 1))
			return (EINVAL);
		control = (struct sce_hid_handle_control) {
			.prison = file->prison, .domain = sce_hid_domain(file->prison),
			.request = handle_request, .cmd = cmd, .error = EBADF,
		};
		mtx_lock(&sce_hid_lock);
		(void)devfs_foreach_cdevpriv(sce_hid_dev, sce_hid_handle_control,
		    &control);
		mtx_unlock(&sce_hid_lock);
		return (control.error);
	}
	if (cmd == SCE_HID_CONNECT_PORT || cmd == SCE_HID_DISCONNECT_PORT ||
	    cmd == SCE_HID_DISABLE_VIBRATION) {
		/* READ input fields; ASSUMED only system profiles control the
		 * shared physical slot. No title-to-system authority is granted. */
		if (!sce_hid_system(td))
			return (EPERM);
		port = (const void *)data;
		vibration = (const void *)data;
		if (port->device_id != SCE_HID_PAD_KEY)
			return (ENODEV);
		if (cmd == SCE_HID_DISABLE_VIBRATION) {
			/* READ wrapper zero-extends a byte; only the observed boolean
			 * form is admitted. No rumble/output report is implemented. */
			if (vibration->disabled > 1)
				return (EINVAL);
		} else if (sce_hid_port_index(port->port) < 0) {
			/* Other port families need their own sourced device path. */
			return (EINVAL);
		}
		domain = sce_hid_domain(file->prison);
		mtx_lock(&domain->lock);
		error = 0;
		if (cmd == SCE_HID_DISCONNECT_PORT) {
			/* ASSUMED idempotent cleanup, including after physical detach.
			 * Never detach the authored device or synthesize topology. */
			domain->pad_ports[sce_hid_port_index(port->port)] = false;
		} else if (!domain->current.attached) {
			error = ENODEV;
		} else if (cmd == SCE_HID_CONNECT_PORT) {
			domain->pad_ports[sce_hid_port_index(port->port)] = true;
		} else {
			domain->vibration_disabled = vibration->disabled != 0;
		}
		mtx_unlock(&domain->lock);
		return (error);
	}
	if (cmd == SCE_HID_READ_KEYBOARD) {
		const struct sce_hid_keyboard_read_request *read = (const void *)data;
		uint32_t count = read->count & 0x7fffffffU, device_key = 0;

		/* READ libSceKeyboard +0xa30: count 1..16, optional bit31.
		 * ASSUMED headless policy: logical opens succeed without hardware,
		 * reads report no samples and no physical device key.
		 * The original library constructs its neutral state from this. */
		if (count == 0 || count > 16)
			return (EINVAL);
		mtx_lock(&sce_hid_lock);
		for (i = 0; i < 16; i++)
			if (file->registrations[i].handle != 0 &&
			    file->registrations[i].handle == read->handle &&
			    file->registrations[i].selector == 1)
				break;
		mtx_unlock(&sce_hid_lock);
		if (i == 16)
			return (EBADF);
		error = copyout(&device_key, (void *)(uintptr_t)read->device_key,
		    sizeof(device_key));
		if (error == 0)
			td->td_retval[0] = 0;
		return (error);
	}
	if (cmd == SCE_HID_REGISTER) {
		registration = (const void *)data;
		/* READ Pad +0x836/+0x83c: {-1,3,0}, NOT {3,-1,0}.
		 * Keyboard +0x451..0x47e uses {-1,1,0}, independently of its
		 * user/port/index arguments to Mbus. Retail public opens return
		 * handles (orbdata hardware libSceKeyboard); admit while absent.
		 * Lifetime, capacity and errno policy are ASSUMED; raw Pad reads
		 * have a separate provisional layout. */
		if (registration->device_id != UINT32_MAX ||
		    (registration->selector != 3 && registration->selector != 1) ||
		    registration->index != 0)
			return (EINVAL);
		mtx_lock(&sce_hid_lock);
		for (i = 0; i < 16 && file->registrations[i].handle != 0; i++)
			;
		error = EMFILE;
		if (i < 16 && sce_hid_next_registration < INT32_MAX) {
			file->registrations[i].handle = ++sce_hid_next_registration;
			file->registrations[i].selector = registration->selector;
			td->td_retval[0] = file->registrations[i].handle;
			error = 0;
		}
		mtx_unlock(&sce_hid_lock);
		return (error);
	}
	if (cmd == SCE_HID_UNREGISTER || cmd == SCE_HID_CONTROLLER_INFO) {
		bool keyboard_query;

		unregistration = (const void *)data;
		query = (const void *)data;
		if (cmd == SCE_HID_UNREGISTER && unregistration->selector != 3 &&
		    unregistration->selector != 1)
			return (EINVAL);
		mtx_lock(&sce_hid_lock);
		for (i = 0; i < 16; i++)
			if (file->registrations[i].handle != 0 &&
			    file->registrations[i].handle == (cmd == SCE_HID_UNREGISTER ?
			    unregistration->handle : query->device_id) &&
			    (cmd != SCE_HID_UNREGISTER ||
			    file->registrations[i].selector == unregistration->selector))
				break;
		keyboard_query = i < 16 && cmd == SCE_HID_CONTROLLER_INFO &&
		    file->registrations[i].selector == 1;
		if (i < 16 && cmd == SCE_HID_UNREGISTER)
			sce_hid_registration_clear(&file->registrations[i]);
		mtx_unlock(&sce_hid_lock);
		if (i == 16)
			return (EBADF);
		if (cmd == SCE_HID_UNREGISTER)
			return (0);
		if (keyboard_query) {
			/* READ libSceKeyboard +0x10bf shares this query; its wrapper
			 * recognizes 0x803b0003 as disconnected. ASSUMED headless
			 * policy: CF0 subsystem status, no nested metadata copy,
			 * independent of Pad presence in the same jail. */
			td->td_retval[0] = 0x803b0003U;
			return (0);
		}
	}
	if (cmd == SCE_HID_DEVICE_INFO || cmd == SCE_HID_CALIBRATION ||
	    cmd == SCE_HID_CALIBRATION_RATIOS || cmd == SCE_HID_CONTROLLER_INFO) {
		query = (const void *)data;
		if (cmd != SCE_HID_CONTROLLER_INFO &&
		    query->device_id != SCE_HID_PAD_KEY)
			return (ENODEV);
		error = sce_hid_pad_read(file->prison, file->handle, false, &sample);
		if (error != 0)
			return (error);
		if (!sample.attached)
			return (ENODEV);
		if (cmd == SCE_HID_CALIBRATION)
			return (copyout(&calibration, (void *)(uintptr_t)query->address,
			    sizeof(calibration)));
		if (cmd == SCE_HID_CALIBRATION_RATIOS)
			return (copyout(&ratios, (void *)(uintptr_t)query->address,
			    sizeof(ratios)));
		memset(&info, 0, sizeof(info));
		info.type = 1; /* MEASURED R2 DS4; HardwareType is mapped by Mbus. */
		info.device_id = SCE_HID_PAD_KEY;
		info.identity = 0x020000000001ULL; /* synthetic local identity */
		info.vendor = 0x054c;
		info.product = 0x05c4;
		info.detail20 = 0x0100;
		/* READ SysCore swaps HID +22/+23 into Mbus +29/+28. */
		info.pair22 = SCE_HID_PAD_PAIR >> 8;
		info.pair23 = SCE_HID_PAD_PAIR & 0xff;
		info.flags = 0x1b7;
		info.detail40 = 0x81000000;
		info.touch_density = 4486;
		info.touch_width = 1920;
		info.touch_height = 942;
		info.deadzone_left = info.deadzone_right = 13;
		return (copyout(&info, (void *)(uintptr_t)query->address, sizeof(info)));
	}
	if (cmd == SCE_HID_IDLE) {
		idle = (const void *)data;
		/* Only Pad selector 3 is sourced for this command. The trailing
		 * word is uninitialized wrapper padding. Units are ASSUMED us. */
		if (idle->selector != 3)
			return (EINVAL);
		error = sce_hid_pad_read(file->prison, file->handle, false, &sample);
		if (error != 0)
			return (error);
		if (!sample.attached)
			return (ENODEV);
		now = sce_hid_time_us();
		elapsed = now >= sample.time_us ? now - sample.time_us : 0;
		return (copyout(&elapsed, (void *)(uintptr_t)idle->address,
		    sizeof(elapsed)));
	}
	if (cmd == SCE_HID_PRIVILEGE) {
		privilege = (const void *)data;
		/* READ Pad=3, Keyboard=1. Other selectors/levels are unadmitted.
		 * ASSUMED boolean interception policy, system profiles only.
		 * This never changes credentials or grants system authority. */
		if ((privilege->selector != 1 && privilege->selector != 3) ||
		    privilege->level > 1)
			return (EINVAL);
		if (!sce_hid_system(td))
			return (EPERM);
		mtx_lock(&sce_hid_lock);
		file->privilege[privilege->selector] = privilege->level;
		(void)devfs_foreach_cdevpriv(sce_hid_dev, sce_hid_file_share, file);
		mtx_unlock(&sce_hid_lock);
		return (0);
	}
	if (cmd == SCE_HID_FOCUS) {
		request = (const void *)data;
		/* READ selectors 0, 1, 3; selector 2 is not established. The
		 * byte at +16 distinguishes process (0) and application (1).
		 * Do not inspect transport padding, including trailing bytes. */
		if ((request->selector != 0 && request->selector != 1 &&
		    request->selector != 3) || request->application > 1) {
			error = EINVAL; goto focus_done;
		}
		error = copyin((const void *)(uintptr_t)request->address,
		    &focus, sizeof(focus));
		if (error != 0)
			goto focus_done;
		focus_copied = true;
		/* READ count + up to four pids. ASSUMED validation and
		 * replacement semantics; no claim of retail authorization. */
		if (focus.count < 0 || focus.count > 4) {
			error = EINVAL; goto focus_done;
		}
		for (i = 0; i < focus.count; i++)
			if (focus.pids[i] <= 0) {
				error = EINVAL; goto focus_done;
			}
		for (; i < 4; i++)
			focus.pids[i] = 0;
		/* ASSUMED: focus routing belongs to the existing system profiles,
		 * not to a title that can open the device. */
		if (!sce_hid_system(td)) {
			error = EPERM; goto focus_done;
		}
		domain = sce_hid_domain(file->prison);
		mtx_lock(&domain->lock);
		domain->focus[request->application][request->selector] = focus;
		mtx_unlock(&domain->lock);
focus_done:
		sce_hid_focus_log(td, request, focus_copied ? &focus : NULL, error);
		return (error);
	}
	/* MEASURED installed title, key 0/subtype 1: EPERM. This establishes
	 * only that query's refusal; valid device keys/layouts remain OPEN. */
	if (cmd == SCE_HID_BATTERY) {
		query = (const void *)data;
		if (query->device_id == 0 && query->subtype == 1 &&
		    !sce_hid_system(td))
			return (EPERM);
	}
	/* Unsourced getters remain errors without touching nested output. */
	if (cmd == SCE_HID_BATTERY ||
	    cmd == SCE_HID_SPARK || cmd == SCE_HID_NAME)
		return (ENODEV);
	sce_hid_log(td, cmd);
	return (ENOTTY);
}

static int
sce_hid_read(struct cdev *dev __unused, struct uio *uio, int flags)
{
	int error;

	error = sce_hid_access(uio->uio_td);
	if (error != 0 || uio->uio_resid == 0)
		return (error);
	if ((flags & O_NONBLOCK) != 0)
		return (EAGAIN);
	mtx_lock(&sce_hid_lock);
	/* Empty forever; signals interrupt the wait, spurious wakes retry. */
	do {
		error = msleep(&sce_hid_dev, &sce_hid_lock,
		    PWAIT | PCATCH, "sce_hid", 0);
	} while (error == 0);
	mtx_unlock(&sce_hid_lock);
	return (error);
}

static int
sce_hid_poll(struct cdev *dev __unused, int events __unused, struct thread *td)
{
	return (sce_hid_access(td) == 0 ? 0 : POLLERR);
}

static int
sce_hid_write(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	int error = sce_hid_access(uio->uio_td);

	if (error != 0)
		return (error);
	sce_hid_log(uio->uio_td, 0); /* Zero identifies stream writes. */
	return (ENOTTY);
}

static int
sce_hid_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	int error = sce_hid_access(curthread);

	if (error != 0)
		return (error);

	sce_hid_log(curthread, ~1UL); /* Mapping. */
	return (EINVAL);
}

static struct cdevsw sce_hid_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_hid",
	.d_open = sce_hid_open,
	.d_read = sce_hid_read,
	.d_poll = sce_hid_poll,
	.d_write = sce_hid_write,
	.d_ioctl = sce_hid_ioctl,
	.d_mmap_single = sce_hid_mmap,
};

int
sce_hid_load(void)
{
	struct make_dev_args args;
	int error;

	sce_hid_nlogged = 0;
	sce_hid_saturated = 0;
	sce_hid_saturation_logged = false;
	sce_hid_next_handle = 0;
	/* Separate namespace from the logical key and kernel client handles. */
	sce_hid_next_registration = 0x10000;
	mtx_init(&sce_hid_lock, "sce hid diagnostics", NULL, MTX_DEF);
	sce_hid_slot = osd_jail_register(sce_hid_domain_free, NULL);
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_hid_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &sce_hid_dev, "hid");
	if (error != 0) {
		osd_jail_deregister(sce_hid_slot);
		mtx_destroy(&sce_hid_lock);
	}
	return (error);
}

void
sce_hid_unload(void)
{
	KASSERT(!sce_hid_busy(), ("hid unload with live descriptors"));
	if (sce_hid_dev == NULL)
		return;
	destroy_dev(sce_hid_dev);
	sce_hid_dev = NULL;
	osd_jail_deregister(sce_hid_slot);
	mtx_destroy(&sce_hid_lock);
}
/* End of the handlers. */
