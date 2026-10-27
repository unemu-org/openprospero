/*- SPDX-License-Identifier: BSD-2-Clause */
/* Synthetic pixel-less display. Runtime owns flip completion. This timer only
 * posts independent vblank events; neither path fetches PM4 or stores labels.
 * Graphics sx serializes ioctl/GC work. display_mtx protects the image registry,
 * timer and completion matching; transport callbacks never acquire graphics sx. */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/callout.h>
#include <sys/kernel.h>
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
#include <compat/orbis/dev/gc/graphics.h>

static MALLOC_DEFINE(M_DCE_EXEC, "dce exec", "virtual display ports");
static struct mtx display_mtx;
MTX_SYSINIT(orbis_display, &display_mtx, "orbis display", MTX_DEF);
#define DCE_PERIOD ((SBT_1S * 1001) / 60000)
#define DCE_PENDING_MAX 64
struct dce_pending {
	TAILQ_ENTRY(dce_pending) link;
	uint64_t token, argument;
	uint32_t index, mode;
	bool claimed, sent, done;
};
struct orbis_dce_live {
	TAILQ_ENTRY(orbis_dce_live) link;
	struct sce_proc *image; /* owning ref; never use curproc in a callback */
	struct orbis_graphics_port *port;
	struct callout timer;
	sbintime_t next;
	uint64_t count, completed_us, completed_tsc, argument, submitted_tsc;
	uint64_t vblank_count, vblank_us, vblank_tsc;
	uint32_t ctx, number, current;
	uint64_t epoch;
	bool active;
	TAILQ_HEAD(, dce_pending) pending;
};
static TAILQ_HEAD(, orbis_dce_live) displays = TAILQ_HEAD_INITIALIZER(displays);
static uint64_t next_token;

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
	printf("opgpu: DCE port %u ctx %u synthetic 60000/1001 Hz, no pixels; independent vblank; provisional event data\n", number, live->ctx);
	return (0);
}

void
orbis_dce_detach(struct sce_proc *sp)
{
	struct orbis_dce_live *live;
	/* Excludes timer delivery before exec/exit can reuse process authority.
	 * Old-image knlists remain referenced until the corresponding fd closes. */
	mtx_lock(&display_mtx);
	TAILQ_FOREACH(live, &displays, link)
		if (live->image == sp) live->active = false;
	mtx_unlock(&display_mtx);
}

void
orbis_dce_live_close(struct orbis_graphics_port *port)
{
	struct orbis_dce_live *live = port->live;
	struct dce_pending *p;
	if (live == NULL) return;
	mtx_lock(&display_mtx);
	live->active = false; TAILQ_REMOVE(&displays, live, link); port->live = NULL;
	mtx_unlock(&display_mtx);
	callout_drain(&live->timer);
	while ((p = TAILQ_FIRST(&live->pending)) != NULL) {
		TAILQ_REMOVE(&live->pending, p, link); free(p, M_DCE_EXEC);
	}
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
	return (port->live == NULL ? 0 : dce_owner(port->live, td));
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
orbis_dce_register(struct orbis_graphics_port *port, struct thread *td,
    const struct orbis_dce_buffer *buffer)
{
	struct orbis_dce_live *live = port->live;
	struct { uint32_t ctx, port, index; uint64_t va; uint32_t width, height,
	    pitch, format, tiling; } __packed r;
	const uint8_t *a = (const uint8_t *)port->attribute_data[buffer->attribute];
	int error;
	if (live == NULL) return (0);
	if ((error = dce_owner(live, td)) != 0) return (error);
	r.ctx = live->ctx; r.port = live->number; r.index = buffer->index; r.va = buffer->address;
	/* READ 11.00 libSceVideoOut ioctl construction at 0x6a4b..0x6a7a:
	 * format +12, translated tiling +16, pitch +20, width +24, height +28.
	 * Keep the original 48 bytes too; no inferred surface size is accessed. */
	memcpy(&r.format, a + 12, 4); memcpy(&r.tiling, a + 16, 4);
	memcpy(&r.pitch, a + 20, 4); memcpy(&r.width, a + 24, 4); memcpy(&r.height, a + 28, 4);
	return (orbis_gpu_send(live->epoch, live->ctx, 0x40, &r, sizeof(r), 0, NULL, NULL));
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
		KASSERT(live->port->pending != 0, ("DCE pending underflow"));
		live->port->pending--;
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
	struct { uint32_t ctx, port, index, mode; uint64_t argument, submit; } f;
	int error;
	/* v1 has no token field on FLIP: association is its completed submit ID.
	 * Tokens are consumed in port FIFO order, avoiding early presentation. */
	f.ctx = live->ctx; f.port = live->number; f.index = p->index; f.mode = p->mode;
	f.argument = p->argument; f.submit = submit;
	p->sent = true; live->submitted_tsc = cpu_ticks();
	error = orbis_gpu_send(live->epoch, live->ctx, 0x31, &f, sizeof(f), 0, dce_event, live);
	if (error == 0 && !p->done) error = EIO;
	if (error == ENXIO || error == ETIMEDOUT) {
		mtx_lock(&display_mtx);
		live->active = false;
		(void)sce_event_post_table(live->image, -20, 0, 0);
		mtx_unlock(&display_mtx);
	}
	return (error);
}

int
orbis_dce_flip(struct orbis_graphics_port *port, struct thread *td,
    const struct orbis_dce_flip *flip)
{
	struct orbis_dce_live *live = port->live;
	struct dce_pending *p;
	uint64_t accepted[2] = {0x58, 0};
	int error;
	if ((error = dce_owner(live, td)) != 0) return (error);
	if (port->pending != 0 && flip->eop == 0) return (EBUSY);
	if (port->pending >= DCE_PENDING_MAX) return (EAGAIN);
	if (flip->eop > 1) return (EINVAL);
	p = malloc(sizeof(*p), M_DCE_EXEC, M_WAITOK | M_ZERO);
	p->index = flip->index; p->mode = flip->mode; p->argument = flip->argument;
	if (flip->eop != 0) {
		if (next_token == UINT64_MAX) { free(p, M_DCE_EXEC); return (EOVERFLOW); }
		p->token = ++next_token;
		error = copyout(&p->token, (void *)(uintptr_t)flip->token_out, sizeof(p->token));
		if (error != 0) { free(p, M_DCE_EXEC); return (error); }
	}
	error = copyout(accepted, (void *)(uintptr_t)flip->status_out, sizeof(accepted));
	if (error != 0) { free(p, M_DCE_EXEC); return (error); }
	TAILQ_INSERT_TAIL(&live->pending, p, link); port->pending++;
	if (flip->eop != 0) return (0);
	error = dce_send_flip(live, p, 0); /* ordinary flip has no GC dependency */
	if (!p->done) port->pending--;
	TAILQ_REMOVE(&live->pending, p, link); free(p, M_DCE_EXEC);
	return (error);
}

int
orbis_dce_take(struct thread *td, uint64_t token)
{
	struct orbis_dce_live *live;
	struct dce_pending *p;
	int error = EINVAL;
	mtx_lock(&display_mtx);
	TAILQ_FOREACH(live, &displays, link) {
		p = TAILQ_FIRST(&live->pending);
		if (live->active && live->image == sce_proc_get(td->td_proc) && p != NULL &&
		    p->token == token && !p->claimed) { p->claimed = true; error = 0; break; }
	}
	mtx_unlock(&display_mtx);
	return (error);
}

int
orbis_dce_finish(struct thread *td, uint64_t token, uint64_t submit, bool success)
{
	struct orbis_dce_live *live;
	struct dce_pending *p;
	bool active;
	int error = EINVAL;
	/* Caller owns graphics sx for this entire token lifetime. Timer/detach
	 * only access active/image, never the pending queue. */
	TAILQ_FOREACH(live, &displays, link) {
		p = TAILQ_FIRST(&live->pending);
		if (live->image != sce_proc_get(td->td_proc) || p == NULL ||
		    p->token != token || !p->claimed) continue;
		mtx_lock(&display_mtx);
		active = live->active;
		mtx_unlock(&display_mtx);
		/* Canceling a failed submit's token is successful cleanup, never a
		 * successful flip. Preserve the caller's execution fault and mappings.
		 * A requested presentation on an inactive output still fails. */
		error = success ? (active ? dce_send_flip(live, p, submit) : EIO) : 0;
		if (!p->done) live->port->pending--;
		TAILQ_REMOVE(&live->pending, p, link); free(p, M_DCE_EXEC); break;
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
