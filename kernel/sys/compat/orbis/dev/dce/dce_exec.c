/*- SPDX-License-Identifier: BSD-2-Clause */
/* Synthetic display completion. Runtime owns flip completion. This timer only
 * posts independent vblank events; neither path fetches PM4 or stores labels.
 * Graphics sx serializes ioctl/GC work. display_mtx protects the image registry,
 * timer and completion matching; transport callbacks never acquire graphics sx. */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/callout.h>
#include <sys/kernel.h>
#include <sys/jail.h>
#include <sys/sx.h>
#include <sys/ucred.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/queue.h>
#include <sys/time.h>
#include <vm/vm.h>
#include <dev/virtio/opgpu/opgpu.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_event.h>
#include <compat/sce/sce_hid.h>
#include <compat/orbis/dev/gc/graphics.h>

static MALLOC_DEFINE(M_DCE_EXEC, "dce exec", "virtual display ports");
static struct mtx display_mtx;
MTX_SYSINIT(orbis_display, &display_mtx, "orbis display", MTX_DEF);
#define DCE_PERIOD ((SBT_1S * 1001) / 60000)
#define DCE_PENDING_MAX 64
#define DCE_GLOBAL_PENDING_MAX 256
static unsigned dce_pending_count; /* graphics sx; includes unclaimed EOP tokens */
struct dce_pending {
	TAILQ_ENTRY(dce_pending) link;
	uint64_t token, argument, label_base, scanout_va, scanout_size, generation;
	uint32_t index, mode;
	bool claimed, sent, done, labels, ordinary;
};
struct dce_policy {
	uint32_t ctx, port, title, selected, selected_port;
};
struct orbis_dce_live {
	TAILQ_ENTRY(orbis_dce_live) link;
	struct prison *prison; /* owning reference, exact-jail policy */
	pid_t pid;
	uint32_t registered;
	uint64_t scanout_va[16], scanout_size[16];
	struct sce_proc *image; /* owning ref; never use curproc in a callback */
	struct orbis_graphics_port *port;
	struct callout timer;
	sbintime_t next;
	uint64_t count, completed_us, completed_tsc, argument, submitted_tsc;
	uint64_t vblank_count, vblank_us, vblank_tsc;
	uint32_t ctx, number, current;
	uint64_t epoch, generation;
	bool active;
	bool context_retired; /* image detach owns UNMAP/CTX_DESTROY */
	struct dce_policy policy;
	uint64_t policy_generation;
	struct timeval policy_last;
	int policy_pps;
	uint64_t policy_requests, policy_suppressed;
	TAILQ_HEAD(, dce_pending) pending;
};
static TAILQ_HEAD(, orbis_dce_live) displays = TAILQ_HEAD_INITIALIZER(displays);
static uint64_t next_token;
/* Graphics sx. Selection is shared by all host ports. Zeroed live caches
 * never match the initial generation. Old transport epochs cannot be reused. */
static uint64_t policy_generation = 1;
static uint32_t policy_selected, policy_selected_port;
/* No cache is trusted while a host policy write can still land. This also
 * covers UNREGISTER, which can clear the host's shared selection. */
static unsigned policy_pending;

static void
dce_vblank(void *arg)
{
	struct orbis_dce_live *live = arg;
	struct timeval tv;
	uint64_t us;
	mtx_lock(&display_mtx);
	if (live->active) {
		microuptime(&tv); us = (uint64_t)tv.tv_sec * 1000000 + tv.tv_usec;
		if (live->vblank_count != UINT64_MAX) live->vblank_count++;
		live->vblank_us = us; live->vblank_tsc = cpu_ticks();
		/* Provisional S03 payload: time above bit 15, one occurrence below.
		 * This is a distinct event, never a side effect of FLIP_DONE. */
		(void)sce_event_post_table(live->image, -13,
		    (7ULL << 48) | ((uint64_t)live->number << 40), (us << 16) | 0x1000);
		live->next += MAX(1, (sbinuptime() - live->next) / DCE_PERIOD + 1) * DCE_PERIOD;
		callout_reset_sbt(&live->timer, live->next, 0, dce_vblank, live, C_ABSOLUTE);
	}
	mtx_unlock(&display_mtx);
}

int
orbis_dce_live_open(struct orbis_graphics_file *file, struct thread *td, unsigned number)
{
	struct opgpu_transfer probe = {0};
	struct orbis_dce_live *live;
	struct sce_proc *sp;
	int error = opgpu_transfer(&probe);
	if (!probe.present) return (0); /* Exact inert boot path. */
	if (error != 0) return (error);
	error = orbis_gpu_context(td);
	if (error != 0) return (error);
	PROC_LOCK(td->td_proc); sp = sce_proc_hold(td->td_proc); PROC_UNLOCK(td->td_proc);
	if (sp == NULL) return (ESRCH);
	live = malloc(sizeof(*live), M_DCE_EXEC, M_WAITOK | M_ZERO);
	live->prison = td->td_ucred->cr_prison; prison_hold(live->prison);
	live->pid = td->td_proc->p_pid;
	live->image = sp; live->ctx = sp->gpu_context; live->epoch = sp->gpu_epoch;
	live->number = number; live->current = UINT32_MAX;
	live->port = &file->port[number]; live->active = true;
	TAILQ_INIT(&live->pending);
	callout_init(&live->timer, 1);
	mtx_lock(&display_mtx);
	TAILQ_INSERT_TAIL(&displays, live, link);
	live->port->live = live;
	live->next = sbinuptime() + DCE_PERIOD;
	callout_reset_sbt(&live->timer, live->next, 0, dce_vblank, live, C_ABSOLUTE);
	mtx_unlock(&display_mtx);
	printf("opgpu: DCE port %u ctx %u synthetic 60000/1001 Hz, mapped scanout; independent vblank; provisional event data\n", number, live->ctx);
	return (0);
}

/* Called with graphics sx and display_mtx. */
static void
dce_cancel_unclaimed(struct orbis_dce_live *live)
{
	struct sce_proc *sp = live->image;
	struct dce_pending *p, *next;
	TAILQ_FOREACH_SAFE(p, &live->pending, link, next) {
		if (p->claimed) continue;
		KASSERT(live->port->pending != 0 && sp->gpu_flips != 0 &&
		    dce_pending_count != 0, ("DCE cancel pending underflow"));
		live->port->pending--; sp->gpu_flips--; dce_pending_count--;
		TAILQ_REMOVE(&live->pending, p, link); free(p, M_DCE_EXEC);
	}
}

void
orbis_dce_cancel_unclaimed(struct sce_proc *sp)
{
	struct orbis_dce_live *live;
	/* Graphics sx excludes token creation/claim. Claimed nodes belong to
	 * accepted FIFO work and must survive until their workers retire them. */
	mtx_lock(&display_mtx);
	TAILQ_FOREACH(live, &displays, link)
		if (live->image == sp) dce_cancel_unclaimed(live);
	mtx_unlock(&display_mtx);
}

void
orbis_dce_detach(struct sce_proc *sp)
{
	struct orbis_dce_live *live;
	if (sp->gpu_context != 0) policy_generation++;
	/* Excludes timer delivery before exec/exit can reuse process authority.
	 * Old-image knlists remain referenced until the corresponding fd closes. */
	mtx_lock(&display_mtx);
	TAILQ_FOREACH(live, &displays, link)
		if (live->image == sp) {
			live->active = false;
			live->context_retired = true;
			/* No future GC can claim an old image's token, even if
			 * inherited fds outlive it. Claimed nodes drain with workers. */
			dce_cancel_unclaimed(live);
		}
	mtx_unlock(&display_mtx);
}

void
orbis_dce_live_close(struct orbis_graphics_port *port)
{
	struct orbis_dce_live *live = port->live;
	struct dce_pending *p;
	if (live == NULL) return;
	port->retiring = true;
	orbis_gpu_control_begin(live->image);
	mtx_lock(&display_mtx);
	live->active = false; TAILQ_REMOVE(&displays, live, link); port->live = NULL;
	mtx_unlock(&display_mtx);
	orbis_graphics_leave();
	callout_drain(&live->timer);
	orbis_graphics_enter();
	/* Retire runtime registrations before UNMAP drains outstanding reads. */
	for (unsigned i = 0; i < 16; i++) {
		struct { uint32_t ctx, port, index; } u = {live->ctx, live->number, i};
		/* Exec/exit already retired this image's exports and runtime
		 * context, even if an inherited fd outlives the image. */
		if (live->context_retired) break;
		if (!(live->registered & (1U << i))) continue;
		policy_generation++;
		policy_pending++;
		orbis_graphics_leave();
		(void)orbis_gpu_send(live->epoch, live->ctx, 0x41, &u, sizeof(u), 0, NULL, NULL);
		orbis_graphics_enter();
		policy_pending--;
		policy_generation++;
		if (live->scanout_size[i] != 0)
			(void)orbis_gpu_scanout_revoke(live->image, live->scanout_va[i], live->scanout_size[i]);
	}
	port->retiring = false;
	while ((p = TAILQ_FIRST(&live->pending)) != NULL) {
		KASSERT(!p->claimed && port->pending != 0, ("DCE close before queue drain"));
		port->pending--; live->image->gpu_flips--; dce_pending_count--;
		TAILQ_REMOVE(&live->pending, p, link); free(p, M_DCE_EXEC);
	}
	orbis_gpu_control_end(live->image);
	prison_free(live->prison);
	sce_proc_release(live->image); free(live, M_DCE_EXEC);
}

void
orbis_dce_destroy(struct orbis_graphics_file *file)
{
	unsigned i;
	for (i = 0; i < 4; i++) orbis_dce_live_close(&file->port[i]);
}

static int
dce_owner(struct orbis_dce_live *live, struct thread *td)
{
	int error;
	if (live == NULL) return (ENXIO);
	mtx_lock(&display_mtx);
	error = live->image != sce_proc_get(td->td_proc) ? EPERM : live->active ? 0 : ENXIO;
	mtx_unlock(&display_mtx);
	return (error);
}

int
orbis_dce_access(struct orbis_graphics_port *port, struct thread *td)
{
	return (port->retiring ? EBUSY : port->live == NULL ? 0 : dce_owner(port->live, td));
}

uint32_t
orbis_dce_label_map(struct sce_proc *sp, uint64_t va, uint64_t size)
{
	struct orbis_dce_live *live;
	uint64_t page;
	uint32_t kind = 0;
	mtx_lock(&display_mtx);
	TAILQ_FOREACH(live, &displays, link) {
		if (!live->active || live->image != sp || !live->port->labels) continue;
		page = live->port->label_base & ~((uint64_t)ORBIS_GPU_PAGE - 1);
		if (page >= va && page - va < size) { kind = 0x1000; break; }
	}
	mtx_unlock(&display_mtx);
	return (kind);
}

int
orbis_dce_bind(struct orbis_graphics_port *port, struct thread *td, uint64_t base)
{
	struct orbis_dce_live *live = port->live;
	int error;
	if (port->pending != 0 || port->retiring) return (EBUSY);
	if (live != NULL) {
		port->retiring = true;
		orbis_gpu_control_begin(live->image);
	}
	error = orbis_graphics_range(td, base, 16 * 8, 0x30, false);
	if (error == 0) {
		mtx_lock(&display_mtx);
		port->labels = true; port->label_base = base;
		if (live != NULL) live->generation++;
		mtx_unlock(&display_mtx);
	}
	if (live != NULL) {
		orbis_gpu_control_end(live->image);
		port->retiring = false;
	}
	return (error);
}

/* 32bpp DCE allocation rules READ in t5-scanout: linear rows,
 * mode 1 height padded to 64, mode 2 to 128. Unsupported pixel formats
 * retain the old diagnostic-only registration path. Never infer their bpp. */
static int
dce_extent(uint64_t va, uint32_t width, uint32_t height, uint32_t pitch,
    uint32_t format, uint32_t tiling, uint64_t *size)
{
	uint32_t rows, align, base;
	*size = 0;
	if (format != 0x80000000 && format != 0x80002200) return (0);
	if (tiling > 2) return (0);
	align = tiling == 0 ? 1 : tiling == 1 ? 64 : 128;
	base = tiling == 0 ? 256 : tiling == 1 ? 32768 : 65536;
	if (width == 0 || height == 0 || width > pitch || width > 8192 || height > 8192 ||
	    pitch % (tiling == 0 ? 64 : 128) != 0 || va % base != 0) return (EINVAL);
	rows = (height + align - 1) & ~(align - 1);
	*size = (uint64_t)pitch * rows * 4;
	if (*size > 128ULL * 1024 * 1024 || va >= (1ULL << 40) ||
	    *size > (1ULL << 40) - va) return (E2BIG);
	return (0);
}

/* Unregister a buffer index. Other aliases may lose a shared export; their
 * next flip re-establishes it. retiring excludes reuse while VM revoke waits. */
static int
dce_unregister(struct orbis_graphics_port *port, unsigned index)
{
	struct orbis_dce_live *live = port->live;
	struct { uint32_t ctx, port, index; } u;
	uint64_t va, size;
	int error;
	if (live == NULL) return (0);
	u.ctx = live->ctx; u.port = live->number; u.index = index;
	/* Last-buffer UNREGISTER clears host role/selection, even if the same
	 * tuple is registered again. Invalidate across the unlocked send too. */
	policy_generation++;
	policy_pending++;
	orbis_graphics_leave();
	error = orbis_gpu_send(live->epoch, live->ctx, 0x41, &u, sizeof(u), 0, NULL, NULL);
	orbis_graphics_enter();
	policy_pending--;
	policy_generation++;
	if (error != 0) return (error);
	va = live->scanout_va[index]; size = live->scanout_size[index];
	live->generation++;
	live->scanout_size[index] = 0; live->registered &= ~(1U << index);
	port->buffers &= ~(1U << index);
	error = size == 0 ? 0 : orbis_gpu_scanout_revoke(live->image, va, size);
	return (error);
}

int
orbis_dce_unregister(struct orbis_graphics_port *port, unsigned index)
{
	struct orbis_dce_live *live = port->live;
	int error;
	if (live == NULL) return (0);
	if (port->pending != 0 || port->retiring) return (EBUSY);
	port->retiring = true;
	orbis_gpu_control_begin(live->image);
	error = dce_unregister(port, index);
	orbis_gpu_control_end(live->image);
	port->retiring = false;
	return (error);
}

/* ASSUMED scanout arbitration: first focused application with a live title
 * port wins (lowest port/context breaks ties). No focused title => existing
 * system/ShellUI/compositor path. Never grant focus merely for registering.
 * The list is READ SysCore's HID application selector 3, not a retail display
 * arbitration claim. Image detach removes old ports before PID reuse. */
static int
dce_policy(struct orbis_dce_live *live)
{
	struct sce_hid_focus focus;
	struct orbis_dce_live *candidate;
	struct dce_policy policy = {
	    .ctx = live->ctx, .port = live->number };
	bool active, title, log;
	struct timeval tv;
	uint64_t generation, request, suppressed;
	int rank = 4, error;
	unsigned title_ports = 0;
	uint32_t system_ctx = 0, system_port = 0;
	pid_t selected_pid = 0, system_pid = 0;

	sce_hid_app_focus(live->prison, &focus);
	sx_slock(&live->image->lock); policy.title = live->image->title;
	sx_sunlock(&live->image->lock);
	TAILQ_FOREACH(candidate, &displays, link) {
		mtx_lock(&display_mtx); active = candidate->active;
		mtx_unlock(&display_mtx);
		if (!active || candidate->prison != live->prison || candidate->port->buffers == 0) continue;
		sx_slock(&candidate->image->lock); title = candidate->image->title;
		sx_sunlock(&candidate->image->lock);
		if (!title) {
			/* ASSUMED system composition port: observed GnmCompositor
			 * output 1 outranks auxiliary SysAvControl output 0. Keep
			 * the existing ShellUI composition path when no title wins. */
			if (system_ctx == 0 || (candidate->number == 1 && system_port != 1) ||
			    (system_port != 1 && candidate->number < system_port) ||
			    (candidate->number == system_port && candidate->ctx < system_ctx)) {
				system_ctx = candidate->ctx; system_port = candidate->number;
				system_pid = candidate->pid;
			}
			continue;
		}
		title_ports++;
		for (int i = 0; i < focus.count; i++) {
			if (focus.pids[i] != candidate->pid || i > rank) continue;
			if (i == rank && (candidate->number > policy.selected_port ||
			    (candidate->number == policy.selected_port && candidate->ctx >= policy.selected))) continue;
			rank = i; policy.selected = candidate->ctx; policy.selected_port = candidate->number;
			selected_pid = candidate->pid;
		}
	}
	if (policy.selected == 0) {
		policy.selected = system_ctx; policy.selected_port = system_port;
		selected_pid = system_pid;
	}
	/* Selection describes a completed, uncontended send, not a snapshot.
	 * An older unlocked write must not land after a cache hit. */
	if (policy_pending == 0 && policy_selected == policy.selected &&
	    policy_selected_port == policy.selected_port &&
	    live->policy_generation == policy_generation &&
	    memcmp(&live->policy, &policy, sizeof(policy)) == 0) return (0);
	generation = policy_generation;
	policy_pending++;
	/* Snapshot diagnostics under sx; emit only attempted policy updates,
	 * outside sx. Accepted FIFO ownership retains live through this gap. */
	request = ++live->policy_requests;
	suppressed = live->policy_suppressed;
	log = ppsratecheck(&live->policy_last, &live->policy_pps, 4);
	if (!log) live->policy_suppressed++;
	orbis_graphics_leave();
	error = orbis_gpu_send_owned(live->image, live->epoch, live->ctx, 0x42, &policy, sizeof(policy), 0, NULL, NULL);
	if (log) {
		getmicrouptime(&tv);
		printf("opgpu: videoout-policy time_us=%ju caller_pid=%d jail=%d "
		    "ctx=%u port=%u title=%u selector=3 application=1 count=%d "
		    "ids=[%d,%d,%d,%d] title_ports=%u selected=(%u,%u) error=%d "
		    "owner_pid=%d selected_pid=%d source=%s "
		    "request=%ju suppressed_total=%ju\n",
		    (uintmax_t)((uint64_t)tv.tv_sec * 1000000 + tv.tv_usec),
		    live->pid, live->prison->pr_id, policy.ctx, policy.port,
		    policy.title, focus.count, focus.pids[0], focus.pids[1],
		    focus.pids[2], focus.pids[3], title_ports,
		    policy.selected, policy.selected_port, error,
		    live->pid, selected_pid, rank < 4 ? "focused-title" : "system-fallback",
		    (uintmax_t)request, (uintmax_t)suppressed);
	}
	orbis_graphics_enter();
	policy_pending--;
	if (error == 0 && policy_pending == 0 && generation == policy_generation) {
		/* Publish only after the send. Any overlapping completion invalidates
		 * this generation, regardless of transport or logging return order. */
		if (policy_selected != policy.selected ||
		    policy_selected_port != policy.selected_port) policy_generation++;
		policy_selected = policy.selected;
		policy_selected_port = policy.selected_port;
		live->policy = policy;
		live->policy_generation = policy_generation;
	} else {
		/* An overlapping update/revocation or an unconfirmed reply can have
		 * replaced host state. No caller may rely on a cached tuple then. */
		policy_generation++;
	}
	return (error);
}

static int
dce_register(struct orbis_graphics_port *port, struct thread *td,
    const struct orbis_dce_buffer *buffer)
{
	struct orbis_dce_live *live = port->live;
	struct { uint32_t ctx, port, index; uint64_t va; uint32_t width, height,
	    pitch, format, tiling; } __packed r;
	const uint8_t *a = (const uint8_t *)port->attribute_data[buffer->attribute];
	uint64_t size;
	int error;
	if (live == NULL) return (0);
	if ((error = dce_owner(live, td)) != 0) return (error);
	if (port->pending != 0) return (EBUSY);
	r.ctx = live->ctx; r.port = live->number; r.index = buffer->index; r.va = buffer->address;
	/* READ 11.00 libSceVideoOut ioctl construction at 0x6a4b..0x6a7a:
	 * format +12, translated tiling +16, pitch +20, width +24, height +28.
	 * Keep the original 48 bytes; dce_extent bounds the supported surface layouts. */
	memcpy(&r.format, a + 12, 4); memcpy(&r.tiling, a + 16, 4);
	memcpy(&r.pitch, a + 20, 4); memcpy(&r.width, a + 24, 4); memcpy(&r.height, a + 28, 4);
	error = dce_extent(r.va, r.width, r.height, r.pitch, r.format, r.tiling, &size);
	if (error != 0) return (error);
	if (port->buffers & (1U << buffer->index)) {
		error = dce_unregister(port, buffer->index);
		if (error != 0) return (error);
	}
	if (size != 0 && (error = orbis_gpu_scanout(td, r.va, size)) != 0) return (error);
	/* Track even a lost REGISTER reply so close/exit still revoke its MAPs. */
	live->generation++;
	live->registered |= 1U << buffer->index;
	live->scanout_va[buffer->index] = r.va;
	live->scanout_size[buffer->index] = size;
	orbis_graphics_leave();
	error = orbis_gpu_send(live->epoch, live->ctx, 0x40, &r, sizeof(r), 0, NULL, NULL);
	orbis_graphics_enter();
	return (error);
}

int
orbis_dce_register(struct orbis_graphics_port *port, struct thread *td,
    const struct orbis_dce_buffer *buffer)
{
	struct orbis_dce_live *live = port->live;
	int error;
	if (live == NULL) return (0);
	if (port->pending != 0 || port->retiring) return (EBUSY);
	port->retiring = true;
	orbis_gpu_control_begin(live->image);
	error = dce_register(port, td, buffer);
	orbis_gpu_control_end(live->image);
	port->retiring = false;
	return (error);
}

static void
dce_event(void *arg, const void *frame, size_t size)
{
	struct orbis_dce_live *live = arg;
	struct dce_pending *p;
	struct timeval tv;
	uint32_t ctx, number, index;
	uint64_t argument;
	if (size != 36) return;
	memcpy(&ctx, (const char *)frame + 16, 4);
	memcpy(&number, (const char *)frame + 20, 4);
	memcpy(&index, (const char *)frame + 24, 4);
	memcpy(&argument, (const char *)frame + 28, 8);
	mtx_lock(&display_mtx);
	p = TAILQ_FIRST(&live->pending);
	if (live->active && ctx == live->ctx && number == live->number && p != NULL &&
	    p->sent && !p->done && p->index == index && p->argument == argument) {
		p->done = true;
		live->current = index; live->argument = argument;
		if (live->count != UINT64_MAX) live->count++;
		microuptime(&tv); live->completed_us = (uint64_t)tv.tv_sec * 1000000 + tv.tv_usec;
		live->completed_tsc = cpu_ticks();
		(void)sce_event_post_table(live->image, -13,
		    (6ULL << 48) | ((uint64_t)live->number << 40), (argument << 16) | 0x1000);
	}
	mtx_unlock(&display_mtx);
}

static int
dce_send_flip(struct orbis_dce_live *live, struct dce_pending *p, uint64_t submit)
{
	struct {
		uint32_t ctx, port, index, mode;
		uint64_t argument, submit, label_base;
		uint32_t label_slots, reserved;
	} f = {0};
	_Static_assert(sizeof(f) == 48, "FLIP with optional label binding");
	int error;
	/* v1 has no token field on FLIP: association is its completed submit ID.
	 * Tokens are consumed in port FIFO order, avoiding early presentation. */
	error = dce_policy(live);
	if (error != 0) return (error);
	f.ctx = live->ctx; f.port = live->number; f.index = p->index; f.mode = p->mode;
	f.argument = p->argument; f.submit = submit;
	/* READ libSceVideoOut +0xbbd4: 16 eight-byte buffer labels. The
	 * runtime alone stores them, using this image/port's checked MAPs. */
	if (p->labels) {
		f.label_base = p->label_base; f.label_slots = 16;
	}
	mtx_lock(&display_mtx);
	p->sent = true; live->submitted_tsc = cpu_ticks();
	mtx_unlock(&display_mtx);
	orbis_graphics_leave();
	error = orbis_gpu_send_owned(live->image, live->epoch, live->ctx, 0x31, &f,
	    p->labels ? sizeof(f) : 32, 0, dce_event, live);
	orbis_graphics_enter();
	if (error == 0 && !p->done) error = EIO;
	if (error == ENXIO || error == ETIMEDOUT) {
		mtx_lock(&display_mtx);
		live->active = false;
		mtx_unlock(&display_mtx);
	}
	return (error);
}

/* Failed ordinary admission, called with graphics sx. Admission and its
 * failure retirement can drop graphics sx. Once the node is gone (retired with
 * its failed claim, or canceled unclaimed by poisoning), explicit close can
 * free the display and reopen can replace it. Never reuse the caller's cached
 * live/port/node pointers: find the globally unique token in the registry.
 * Only a failure before the claim leaves the node behind, still unclaimed. */
static void
dce_cancel_ordinary(struct sce_proc *sp, uint64_t token)
{
	struct orbis_dce_live *live;
	struct dce_pending *p = NULL;

	TAILQ_FOREACH(live, &displays, link) {
		if (live->image != sp) continue;
		TAILQ_FOREACH(p, &live->pending, link) if (p->token == token) break;
		if (p != NULL) break;
	}
	if (p == NULL) return;
	KASSERT(p->ordinary && !p->claimed && live->port->pending != 0 &&
	    sp->gpu_flips != 0 && dce_pending_count != 0, ("DCE ordinary cancel"));
	mtx_lock(&display_mtx);
	live->port->pending--; sp->gpu_flips--; dce_pending_count--;
	TAILQ_REMOVE(&live->pending, p, link);
	mtx_unlock(&display_mtx);
	free(p, M_DCE_EXEC);
}

int
orbis_dce_flip(struct orbis_graphics_port *port, struct thread *td,
    const struct orbis_dce_flip *flip)
{
	struct orbis_dce_live *live = port->live;
	struct dce_pending *p;
	struct sce_proc *sp;
	uint64_t accepted[2] = {0x58, 0}, token;
	int error;
	if ((error = dce_owner(live, td)) != 0) return (error);
	if (port->retiring || live->image->gpu_controls != 0) return (EBUSY);
	if (live->image->gpu_faulted) return (EIO);
	/* An unclaimed EOP token has no context FIFO position yet. */
	if (flip->eop == 0) {
		TAILQ_FOREACH(p, &live->pending, link)
			if (!p->claimed) return (EBUSY);
	}
	if (port->pending >= DCE_PENDING_MAX || live->image->gpu_flips >= DCE_PENDING_MAX ||
	    dce_pending_count >= DCE_GLOBAL_PENDING_MAX) return (EAGAIN);
	if (flip->eop > 1) return (EINVAL);
	p = malloc(sizeof(*p), M_DCE_EXEC, M_WAITOK | M_ZERO);
	p->ordinary = flip->eop == 0;
	p->index = flip->index; p->mode = flip->mode; p->argument = flip->argument;
	p->labels = port->labels; p->label_base = port->label_base;
	p->generation = live->generation;
	if (p->index < 16) {
		p->scanout_va = live->scanout_va[p->index];
		p->scanout_size = live->scanout_size[p->index];
	}
	if (next_token == UINT64_MAX) { free(p, M_DCE_EXEC); return (EOVERFLOW); }
	p->token = ++next_token;
	if (flip->eop != 0) {
		error = copyout(&p->token, (void *)(uintptr_t)flip->token_out, sizeof(p->token));
		if (error != 0) { free(p, M_DCE_EXEC); return (error); }
	}
	error = copyout(accepted, (void *)(uintptr_t)flip->status_out, sizeof(accepted));
	if (error != 0) { free(p, M_DCE_EXEC); return (error); }
	mtx_lock(&display_mtx);
	TAILQ_INSERT_TAIL(&live->pending, p, link); port->pending++;
	live->image->gpu_flips++; dce_pending_count++;
	mtx_unlock(&display_mtx);
	if (flip->eop != 0) return (0);
	/* The queue owns the node after acceptance, and admission can drop
	 * graphics sx: p, live and port must not be touched after this call.
	 * The process retains its own image (dce_owner) for the whole ioctl. */
	sp = live->image; token = p->token;
	error = orbis_gpu_flip(td, token);
	if (error != 0) dce_cancel_ordinary(sp, token);
	return (error);
}

static int
dce_take(struct thread *td, uint64_t token, bool ordinary)
{
	struct orbis_dce_live *live;
	struct dce_pending *p;
	int error = EINVAL;
	mtx_lock(&display_mtx);
	TAILQ_FOREACH(live, &displays, link) {
		p = TAILQ_FIRST(&live->pending);
		while (p != NULL && p->claimed) p = TAILQ_NEXT(p, link);
		if (live->active && !live->port->retiring && live->image == sce_proc_get(td->td_proc) && p != NULL &&
		    p->token == token && !p->claimed && p->ordinary == ordinary) { p->claimed = true; error = 0; break; }
	}
	mtx_unlock(&display_mtx);
	return (error);
}

int
orbis_dce_take(struct thread *td, uint64_t token)
{
	return (dce_take(td, token, false));
}

int
orbis_dce_take_flip(struct thread *td, uint64_t token)
{
	return (dce_take(td, token, true));
}

/* Called with graphics sx before preparation and again after token claim.
 * Re-pin only this surface alongside the IB mappings: another registration
 * sharing its last page may have revoked it since registration. */
int
orbis_dce_surface(struct thread *td, uint64_t token, uint64_t *va, uint64_t *size,
    uint64_t *label, uint64_t *label_size)
{
	struct orbis_dce_live *live;
	struct dce_pending *p;
	*va = *size = *label = *label_size = 0;
	TAILQ_FOREACH(live, &displays, link) {
		TAILQ_FOREACH(p, &live->pending, link) if (p->token == token) break;
		if (live->image != sce_proc_get(td->td_proc) || p == NULL ||
		    p->token != token) continue;
		if (p->labels) { *label = p->label_base; *label_size = 16 * 8; }
		if (p->index < 16) {
			*va = p->scanout_va;
			*size = p->scanout_size;
		}
		return (0);
	}
	return (EINVAL);
}

int
orbis_dce_finish_image(struct sce_proc *sp, uint64_t token, uint64_t submit, bool success)
{
	struct orbis_dce_live *live;
	struct dce_pending *p;
	bool active;
	int error = EINVAL;
	/* Queue ownership retains live/port/p across dropped graphics sx. Close
	 * marks retirement and drains the queue before freeing that storage. */
	TAILQ_FOREACH(live, &displays, link) {
		TAILQ_FOREACH(p, &live->pending, link) if (p->token == token) break;
		if (live->image != sp || p == NULL ||
		    p->token != token || !p->claimed) continue;
		mtx_lock(&display_mtx);
		active = live->active;
		mtx_unlock(&display_mtx);
		/* Canceling a failed submit's token is successful cleanup, never a
		 * successful flip. Preserve the caller's execution fault and mappings.
		 * A requested presentation on an inactive output still fails. */
		KASSERT(!success || p == TAILQ_FIRST(&live->pending), ("DCE FIFO continuation"));
		error = success ? (active ? dce_send_flip(live, p, submit) : EIO) : 0;
		mtx_lock(&display_mtx);
		KASSERT(live->port->pending != 0, ("DCE pending underflow"));
		live->port->pending--; live->image->gpu_flips--; dce_pending_count--;
		TAILQ_REMOVE(&live->pending, p, link);
		mtx_unlock(&display_mtx);
		free(p, M_DCE_EXEC); break;
	}
	return (error);
}

void
orbis_dce_vblank_status(struct orbis_graphics_port *port, uint8_t *status)
{
	struct orbis_dce_live *live = port->live;
	if (live == NULL) return;
	mtx_lock(&display_mtx);
	/* READ VideoOut +18e6..18ff / +9437..9463: three u64 words and
	 * flags byte +24. ASSUMED reserved/flags zero, count only actual timer
	 * callbacks; querying neither advances time nor posts an event. */
	memcpy(status, &live->vblank_count, 8);
	memcpy(status + 8, &live->vblank_us, 8);
	memcpy(status + 16, &live->vblank_tsc, 8);
	mtx_unlock(&display_mtx);
}

void
orbis_dce_status(struct orbis_graphics_port *port, uint8_t *status)
{
	struct orbis_dce_live *live = port->live;
	if (live == NULL) return;
	mtx_lock(&display_mtx);
	/* READ libSceVideoOut GetFlipStatus 0x15eb..0x1625: internal
	 * argument +0, count +16, process time +24, TSC +32, buffer +40. */
	memcpy(status, &live->argument, 8); memcpy(status + 16, &live->count, 8);
	memcpy(status + 24, &live->completed_us, 8); memcpy(status + 32, &live->completed_tsc, 8);
	memcpy(status + 40, &live->current, 4); memcpy(status + 44, &port->pending, 4);
	memcpy(status + 56, &live->submitted_tsc, 8);
	mtx_unlock(&display_mtx);
}
