/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Headless Orbis AV nodes. Topology 1/2, state 0, DP ff/1b and EDID's
 * signed Sony error are MEASURED unplugged retail (2026-10-22). The initial
 * disconnected MBUS snapshot and virtual 1080p control state are ASSUMED
 * (docs/research/t2-av-control.md). Unknown controls fail.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/event.h>
#include <sys/fcntl.h>
#include <sys/filio.h>
#include <sys/ioccom.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/poll.h>
#include <sys/proc.h>
#include <sys/selinfo.h>
#include <sys/sysent.h>
#include <sys/sysctl.h>
#include <sys/uio.h>
#include <vm/vm.h>
#include <vm/vm_object.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_av.h>
#include <compat/sce/sce_dynlib.h>

static MALLOC_DEFINE(M_SCEAV, "sce_av", "Orbis AV descriptors");

/* Start of the handlers (host tests compile production code below). */
enum sce_av_kind { SCE_AV_HDMI, SCE_AV_CONTROL, SCE_AV_MBUS, SCE_AV_COUNT };
static const char *const sce_av_names[] = { "hdmi", "av_control", "mbus_av" };
static struct cdev *sce_av_devs[SCE_AV_COUNT];
static u_int sce_av_refs;
static u_int sce_av_logged[SCE_AV_COUNT][65536 / 32];
static u_int sce_av_log_count[SCE_AV_COUNT];

/* ASSUMED virtual device state, never hardware or retained user addresses.
 * The 0x58-byte timing row stays opaque except for the supported geometry. */
struct sce_av_mode {
	uint32_t timing[22];
	uint32_t dispclk, apll, ppll, pll;
	uint32_t colorimetry, selector;
	bool timing_valid, blank, crtc, data_req, dbuff, dcfe, prefetch, pti;
	bool pre_blank, dp_on;
	uint8_t msa_selectors[2], dp_fast_training, ppll_flag;
	uint8_t link[0x9c], msa[0x30];
	struct {
		uint32_t source, encoding, trunc_depth;
		bool dither, clamp;
		uint8_t dither_config[0x1c], clamp_config[0x14];
	} fmt[3];
};

struct sce_av_file {
	struct mtx lock;
	struct selinfo sel;
	enum sce_av_kind kind;
	bool pending;
	bool copying;
	bool locked, cancelled_vga, mpct;
	uint32_t notified_hdmi, underflow_clears;
	uint32_t requested_timing[22], requested_params[12];
	struct sce_av_mode active, staged;
};

static bool
sce_av_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_av_busy(void)
{
	/* Also holds module text for cdevpriv destructors and knotes after a
	 * process execs a native image while retaining its descriptors. */
	return (atomic_load_acq_int(&sce_av_refs) != 0);
}

static void
sce_av_file_free(void *data)
{
	struct sce_av_file *file = data;

	/* Knotes hold their file reference; last close has already detached. */
	knlist_destroy(&file->sel.si_note);
	seldrain(&file->sel);
	mtx_destroy(&file->lock);
	free(file, M_SCEAV);
	atomic_subtract_rel_int(&sce_av_refs, 1);
}

static int
sce_av_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	struct sce_av_file *file;
	int error;

	if (!sce_av_orbis(td))
		return (EPERM);
	file = malloc(sizeof(*file), M_SCEAV, M_WAITOK | M_ZERO);
	file->kind = dev->si_drv0;
	file->pending = file->kind == SCE_AV_MBUS;
	file->active.blank = true;
	mtx_init(&file->lock, "sce av fd", NULL, MTX_DEF);
	knlist_init_mtx(&file->sel.si_note, &file->lock);
	atomic_add_acq_int(&sce_av_refs, 1);
	error = devfs_set_cdevpriv(file, sce_av_file_free);
	if (error != 0)
		sce_av_file_free(file);
	return (error);
}

static int
sce_av_get(struct thread *td, struct sce_av_file **file)
{
	void *data;
	int error;

	if (!sce_av_orbis(td))
		return (EPERM);
	error = devfs_get_cdevpriv(&data);
	if (error == 0)
		*file = data;
	return (error);
}

/* Outer buffers are owned/copied by native ioctl; decode only caller fields. */
static uint32_t
sce_av_word(const void *data, size_t off)
{
	uint32_t value;

	memcpy(&value, (const char *)data + off, sizeof(value));
	return (value);
}

static uint64_t
sce_av_address(const void *data, size_t off)
{
	uint64_t value;

	memcpy(&value, (const char *)data + off, sizeof(value));
	return (value);
}

static int
sce_av_input(const void *data, size_t off, void *dst, size_t size)
{
	return (copyin((const void *)(uintptr_t)sce_av_address(data, off),
	    dst, size));
}

static int
sce_av_output(const void *data, size_t off, const void *src, size_t size)
{
	return (copyout(src, (void *)(uintptr_t)sce_av_address(data, off), size));
}

static bool
sce_av_timing_supported(const uint32_t *t)
{
	/* READ mode table 0x49df00, 0x58-byte rows: active extents are
	 * +8 minus +12, +28 minus +32; clock at +0 in 10 kHz units.
	 * ASSUMED minimum: progressive 1080p with a 148.36/148.50 MHz PLL.
	 * Other row fields are opaque, not interpreted as hardware registers. */
	return ((t[0] == 14836 || t[0] == 14850) &&
	    t[1] < 8192 && t[2] <= t[1] && t[2] >= t[3] &&
	    t[2] - t[3] == 1920 && t[5] <= t[3] &&
	    t[6] < 8192 && t[7] <= t[6] && t[7] >= t[8] &&
	    t[7] - t[8] == 1080 && t[10] <= t[8] && t[14] == 0);
}

static int
sce_av_control(struct sce_av_file *file, u_long cmd, const void *data,
    struct thread *td)
{
	static const u_long commands[] = {
		SCE_AV_ENABLE_CRTC, SCE_AV_BLANK, SCE_AV_ENABLE_DATA_REQ,
		SCE_AV_SET_DBUFF, SCE_AV_MASTER_UPDATE_LOCK,
		SCE_AV_ENABLE_DCFE_CLOCK, SCE_AV_SET_TIMING,
		SCE_AV_ENABLE_PREFETCH, SCE_AV_CANCEL_VGA, SCE_AV_PLL_SET_APLL,
		SCE_AV_PLL_SET_PPLL, SCE_AV_PLL_SET_DISPCLK, SCE_AV_DP_ON,
		SCE_AV_DP_OFF, SCE_AV_DP_SET_MSA, SCE_AV_MPCT_SETUP,
		SCE_AV_FMT_PIXEL_ENCODING, SCE_AV_FMT_SPATIAL_DITHER,
		SCE_AV_FMT_CLAMP, SCE_AV_FMT_ENABLE_TRUNC,
		SCE_AV_FMT_DISABLE_TRUNC, SCE_AV_FMT_SET_SRC,
		SCE_AV_BLND_ENABLE_PTI, SCE_AV_UPDATE_VMODE_PARAMS,
		SCE_AV_NOTIFY_HDMI_CONNECT_STATE,
		SCE_AV_UPDATE_HDMI_CONNECT_STATE_BY_SETMODE,
		SCE_AV_BLND_DMIF_CLEAR_UF_INT, SCE_AV_PRE_BLANK,
		SCE_AV_CHECK_READY_FLAG,
	};
	static const unsigned param_offsets[] = {
		8, 12, 24, 28, 32, 48, 72, 76, 88,
	};
	struct sce_av_mode *mode;
	uint32_t timing[22], params[12] = { 0 }, result;
	uint8_t config[0x9c];
	uint32_t a = 0, b = 0, c = 0;
	u_int i;
	int error;
	bool control = false;

	/* A recognized operation with a malformed size/direction is EINVAL.
	 * Uninventoried operations (including CRC) remain ENOTTY. */
	for (i = 0; i < nitems(commands); i++) {
		if ((cmd & 0xffff) == (commands[i] & 0xffff))
			break;
	}
	if (i == nitems(commands))
		return (ENOTTY);
	if (cmd != commands[i])
		return (EINVAL);
	if (IOCPARM_LEN(cmd) != 0) {
		a = sce_av_word(data, 0);
		if (IOCPARM_LEN(cmd) >= 8)
			b = sce_av_word(data, 4);
	}
	/* All nested transfers precede the state mutex. Padding is ignored. */
	switch (cmd) {
	case SCE_AV_ENABLE_CRTC:
	case SCE_AV_BLANK:
	case SCE_AV_ENABLE_DATA_REQ:
	case SCE_AV_SET_DBUFF:
	case SCE_AV_MASTER_UPDATE_LOCK:
	case SCE_AV_ENABLE_DCFE_CLOCK:
	case SCE_AV_ENABLE_PREFETCH:
	case SCE_AV_BLND_ENABLE_PTI:
	case SCE_AV_PRE_BLANK:
		b = ((const uint8_t *)data)[4];
		if (a != 0 || b > 1)
			return (EINVAL);
		control = true;
		break;
	case SCE_AV_PLL_SET_APLL:
	case SCE_AV_NOTIFY_HDMI_CONNECT_STATE:
		if (a > 1)
			return (EINVAL);
		break;
	case SCE_AV_BLND_DMIF_CLEAR_UF_INT:
		if (a != 0)
			return (EINVAL);
		break;
	case SCE_AV_PLL_SET_DISPCLK:
		if (a != 70000)
			return (EINVAL);
		result = 1; /* ASSUMED virtual clock accepted, no hardware wait. */
		error = sce_av_output(data, 8, &result, sizeof(result));
		if (error != 0)
			return (error);
		break;
	case SCE_AV_PLL_SET_PPLL:
		c = sce_av_word(data, 8);
		if (a != 0 || b >= 3 || (c != 14836 && c != 14850) ||
		    ((const uint8_t *)data)[12] > 1)
			return (EINVAL);
		break;
	case SCE_AV_SET_TIMING:
		b = sce_av_word(data, 16);
		c = sce_av_word(data, 20);
		if (a != 0 || b >= 13 || c >= 2)
			return (EINVAL);
		/* FALLTHROUGH */
	case SCE_AV_UPDATE_VMODE_PARAMS:
		error = sce_av_input(data, cmd == SCE_AV_SET_TIMING ? 8 : 0,
		    timing, sizeof(timing));
		if (error != 0)
			return (error);
		if (!sce_av_timing_supported(timing))
			return (EINVAL);
		if (cmd == SCE_AV_UPDATE_VMODE_PARAMS) {
			for (i = 0; i < nitems(param_offsets); i++)
				params[i] = sce_av_word(data, param_offsets[i]);
			/* READ selector ranges; other by-value settings stay opaque. */
			if (params[0] >= 13 || params[1] > 255 ||
			    params[2] > 255)
				return (EINVAL);
		}
		break;
	case SCE_AV_FMT_SET_SRC:
	case SCE_AV_FMT_PIXEL_ENCODING:
		if (a >= 3 || b >= 2)
			return (EINVAL);
		break;
	case SCE_AV_FMT_ENABLE_TRUNC:
		if (a >= 3 || b < 1 || b > 3)
			return (EINVAL);
		break;
	case SCE_AV_FMT_DISABLE_TRUNC:
		if (a >= 3)
			return (EINVAL);
		break;
	case SCE_AV_FMT_SPATIAL_DITHER:
	case SCE_AV_FMT_CLAMP:
		a = ((const uint8_t *)data)[0];
		if (a > 1 || b >= 3)
			return (EINVAL);
		error = sce_av_input(data, 8, config,
		    cmd == SCE_AV_FMT_CLAMP ? 0x14 : 0x1c);
		if (error != 0)
			return (error);
		break;
	case SCE_AV_DP_ON:
	case SCE_AV_DP_OFF:
		if (sce_av_address(data, 0) != 0 ||
		    ((const uint8_t *)data)[16] > 1)
			return (EINVAL);
		error = sce_av_input(data, 8, config, 0x9c);
		if (error != 0)
			return (error);
		break;
	case SCE_AV_DP_SET_MSA:
		if (a != 0)
			return (EINVAL);
		error = sce_av_input(data, 8, config, 0x30);
		if (error != 0)
			return (error);
		break;
	}
	/* Self-only, one-shot test failure; never consume it on another command. */
	if (atomic_cmpset_int(&sce_proc_get(td->td_proc)->av_fail_cmd,
	    (u_int)cmd, 0))
		return (EIO);
	if (cmd == SCE_AV_UPDATE_VMODE_PARAMS) {
		/* ASSUMED disconnected policy, NOT retail replies. No link training,
		 * HDMI misc/VR/CSC/HDR updates and no synthesized CRC/completion. */
		static const uint32_t values[] = { 0, 1, 1, 0, 2, 0 };
		static const unsigned offsets[] = { 0x10, 0x28, 0x38, 0x40, 0x50 };
		static const unsigned indices[] = { 0, 1, 2, 4, 5 };

		for (i = 0; i < nitems(offsets); i++) {
			error = sce_av_output(data, offsets[i], &values[indices[i]],
			    i == 2 ? 8 : 4);
			if (error != 0)
				return (error);
		}
	}
	mtx_lock(&file->lock);
	mode = file->locked ? &file->staged : &file->active;
	if (control) {
		switch (cmd) {
		case SCE_AV_ENABLE_CRTC: mode->crtc = b; break;
		case SCE_AV_BLANK: mode->blank = b; break;
		case SCE_AV_ENABLE_DATA_REQ: mode->data_req = b; break;
		case SCE_AV_SET_DBUFF: mode->dbuff = b; break;
		case SCE_AV_ENABLE_DCFE_CLOCK: mode->dcfe = b; break;
		case SCE_AV_ENABLE_PREFETCH: mode->prefetch = b; break;
		case SCE_AV_BLND_ENABLE_PTI: mode->pti = b; break;
		case SCE_AV_PRE_BLANK: mode->pre_blank = b; break;
		case SCE_AV_MASTER_UPDATE_LOCK:
			if (b && !file->locked)
				file->staged = file->active;
			else if (!b && file->locked)
				file->active = file->staged;
			file->locked = b;
			break;
		}
	} else {
		switch (cmd) {
		case SCE_AV_CANCEL_VGA: file->cancelled_vga = true; break;
		case SCE_AV_MPCT_SETUP: file->mpct = true; break;
		case SCE_AV_PLL_SET_APLL: mode->apll = a; break;
		case SCE_AV_PLL_SET_DISPCLK: mode->dispclk = a; break;
		case SCE_AV_NOTIFY_HDMI_CONNECT_STATE:
			file->notified_hdmi = a; /* no physical HPD change */
			break;
		case SCE_AV_UPDATE_HDMI_CONNECT_STATE_BY_SETMODE:
			file->notified_hdmi = 0;
			break;
		case SCE_AV_BLND_DMIF_CLEAR_UF_INT:
			if (file->underflow_clears != ~0U)
				file->underflow_clears++;
			break;
		case SCE_AV_PLL_SET_PPLL:
			mode->pll = b;
			mode->ppll = c;
			mode->ppll_flag = ((const uint8_t *)data)[12];
			mode->timing_valid = false;
			break;
		case SCE_AV_SET_TIMING:
			if (!file->locked || mode->ppll != timing[0]) {
				mtx_unlock(&file->lock);
				return (EINVAL);
			}
			memcpy(mode->timing, timing, sizeof(timing));
			mode->colorimetry = b;
			mode->selector = c;
			mode->timing_valid = true;
			break;
		case SCE_AV_UPDATE_VMODE_PARAMS:
			memcpy(file->requested_timing, timing, sizeof(timing));
			memcpy(file->requested_params, params, sizeof(params));
			break;
		case SCE_AV_CHECK_READY_FLAG:
			/* ASSUMED ready before unlock, as the actual queue requires. */
			result = mode->timing_valid && mode->crtc && mode->dcfe &&
			    mode->dispclk != 0 && mode->ppll == mode->timing[0];
			mtx_unlock(&file->lock);
			return (sce_av_output(data, 0, &result, sizeof(result)));
		case SCE_AV_FMT_SET_SRC: mode->fmt[a].source = b; break;
		case SCE_AV_FMT_PIXEL_ENCODING: mode->fmt[a].encoding = b; break;
		case SCE_AV_FMT_ENABLE_TRUNC: mode->fmt[a].trunc_depth = b; break;
		case SCE_AV_FMT_DISABLE_TRUNC: mode->fmt[a].trunc_depth = 0; break;
		case SCE_AV_FMT_SPATIAL_DITHER:
			mode->fmt[b].dither = a;
			memcpy(mode->fmt[b].dither_config, config, 0x1c);
			break;
		case SCE_AV_FMT_CLAMP:
			mode->fmt[b].clamp = a;
			memcpy(mode->fmt[b].clamp_config, config, 0x14);
			break;
		case SCE_AV_DP_ON:
		case SCE_AV_DP_OFF:
			mode->dp_on = cmd == SCE_AV_DP_ON;
			mode->dp_fast_training = ((const uint8_t *)data)[16];
			memcpy(mode->link, config, sizeof(mode->link));
			break;
		case SCE_AV_DP_SET_MSA:
			memcpy(mode->msa, config, sizeof(mode->msa));
			memcpy(mode->msa_selectors, (const char *)data + 4, 2);
			break;
		}
	}
	mtx_unlock(&file->lock);
	return (0);
}

static int
sce_av_ioctl(struct cdev *dev, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	const struct sce_av_pair *pair;
	const struct sce_av_pointer *ptr;
	struct sce_av_file *file;
	uint8_t value;
	u_int kind, slot, count;
	int error;

	if (!sce_av_orbis(td))
		return (EPERM);
	if (cmd == FIONBIO || cmd == FIOASYNC)
		return (0);
	kind = dev->si_drv0;
	if (kind == SCE_AV_HDMI) {
		switch (cmd) {
		case SCE_HDMI_GET_CONFIG:
			pair = (const void *)data;
			value = 1; /* MEASURED device output; independent of HPD. */
			error = copyout(&value,
			    (void *)(uintptr_t)pair->first, sizeof(value));
			if (error != 0)
				return (error);
			value = 2; /* MEASURED transmitter type. */
			return (copyout(&value,
			    (void *)(uintptr_t)pair->second, sizeof(value)));
		case SCE_HDMI_GET_STATE:
			ptr = (const void *)data;
			value = 0; /* MEASURED cable unplugged. */
			return (copyout(&value,
			    (void *)(uintptr_t)ptr->address, sizeof(value)));
		case SCE_HDMI_GET_DP_STATE:
			pair = (const void *)data;
			value = 0xff; /* MEASURED connected and unplugged. */
			error = copyout(&value,
			    (void *)(uintptr_t)pair->first, sizeof(value));
			if (error != 0)
				return (error);
			value = 0x1b;
			return (copyout(&value,
			    (void *)(uintptr_t)pair->second, sizeof(value)));
		case SCE_HDMI_GET_EDID:
			/* Native sys_ioctl skips OUT copyout on any nonzero int error.
			 * Native amd64 retval sign-extends it into RAX and sets carry;
			 * Orbis inherits that hook. Leave outer and nested output alone. */
			return (SCE_HDMI_NO_SINK);
		}
	}
	if (kind == SCE_AV_CONTROL) {
		error = sce_av_get(td, &file);
		if (error != 0)
			return (error);
		error = sce_av_control(file, cmd, data, td);
		if (error != ENOTTY)
			return (error);
	}
	slot = cmd & 0xffff;
	if (!atomic_testandset_int(&sce_av_logged[kind][slot / 32], slot % 32)) {
		/* At most sixteen identities and one saturation line per node/load.
		 * The bitmap bounds the counter as well as repeated-call logging. */
		count = atomic_fetchadd_int(&sce_av_log_count[kind], 1);
		if (count < 16)
			sce_unsupported(td, sce_av_names[kind], "ioctl %#lx size %lu: "
			    "not implemented, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd));
		else if (count == 16)
			sce_unsupported(td, sce_av_names[kind],
			    "further unsupported commands not individually logged");
	}
	return (ENOTTY);
}

static int
sce_av_read(struct cdev *dev __unused, struct uio *uio, int flags)
{
	struct sce_av_event event = { .system = 9, .event = 0 };
	struct sce_av_file *file;
	int error;

	error = sce_av_get(uio->uio_td, &file);
	if (error != 0)
		return (error);
	if (file->kind != SCE_AV_MBUS)
		return (ENODEV);
	if (uio->uio_resid == 0)
		return (0);
	if (uio->uio_resid < sizeof(event))
		return (EINVAL);
	mtx_lock(&file->lock);
	while (!file->pending || file->copying) {
		if ((flags & O_NONBLOCK) != 0) {
			mtx_unlock(&file->lock);
			return (EAGAIN);
		}
		error = msleep(file, &file->lock, PWAIT | PCATCH, "sce_av", 0);
		if (error != 0) {
			mtx_unlock(&file->lock);
			return (error);
		}
	}
	/* Serialize readers sharing an open file without holding a mutex
	 * over uiomove. A fault preserves the snapshot for a later retry. */
	file->copying = true;
	mtx_unlock(&file->lock);
	error = uiomove(&event, sizeof(event), uio);
	mtx_lock(&file->lock);
	if (error == 0)
		file->pending = false;
	file->copying = false;
	wakeup(file);
	selwakeup(&file->sel);
	KNOTE_LOCKED(&file->sel.si_note, 0);
	mtx_unlock(&file->lock);
	return (error);
}

static int
sce_av_write(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	return (sce_av_orbis(uio->uio_td) ? ENODEV : EPERM);
}

static int
sce_av_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	return (sce_av_orbis(curthread) ? EINVAL : EPERM);
}

static int
sce_av_poll(struct cdev *dev __unused, int events, struct thread *td)
{
	struct sce_av_file *file;
	int ready;

	if (sce_av_get(td, &file) != 0)
		return (POLLERR);
	mtx_lock(&file->lock);
	ready = 0;
	if (file->kind == SCE_AV_MBUS) {
		if (file->pending && !file->copying)
			ready = events & (POLLIN | POLLRDNORM);
		else if ((events & (POLLIN | POLLRDNORM)) != 0)
			selrecord(td, &file->sel);
	}
	mtx_unlock(&file->lock);
	return (ready);
}

static void
sce_av_detach(struct knote *kn)
{
	struct sce_av_file *file = kn->kn_hook;

	knlist_remove(&file->sel.si_note, kn, 0);
}

static int
sce_av_ready(struct knote *kn, long hint __unused)
{
	struct sce_av_file *file = kn->kn_hook;

	mtx_assert(&file->lock, MA_OWNED);
	/* A kqueue descriptor itself can survive exec or be transferred. */
	if (!sce_av_orbis(curthread)) {
		kn->kn_flags |= EV_ERROR;
		kn->kn_data = EPERM;
		return (1);
	}
	kn->kn_flags &= ~EV_ERROR;
	kn->kn_data = file->pending && !file->copying ?
	    sizeof(struct sce_av_event) : 0;
	return (kn->kn_data != 0);
}

static struct filterops sce_av_read_filter = {
	.f_isfd = 1,
	.f_detach = sce_av_detach,
	.f_event = sce_av_ready,
};

static int
sce_av_kqfilter(struct cdev *dev __unused, struct knote *kn)
{
	struct sce_av_file *file;
	int error;

	error = sce_av_get(curthread, &file);
	if (error != 0)
		return (error);
	if ((file->kind != SCE_AV_MBUS && file->kind != SCE_AV_CONTROL) ||
	    kn->kn_filter != EVFILT_READ)
		return (ENODEV);
	kn->kn_hook = file;
	kn->kn_fop = &sce_av_read_filter;
	knlist_add(&file->sel.si_note, kn, 0);
	return (0);
}

static struct cdevsw sce_av_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_av",
	.d_open = sce_av_open,
	.d_read = sce_av_read,
	.d_write = sce_av_write,
	.d_ioctl = sce_av_ioctl,
	.d_poll = sce_av_poll,
	.d_kqfilter = sce_av_kqfilter,
	.d_mmap_single = sce_av_mmap,
};

void
sce_av_unload(void)
{
	u_int i;

	/* sce_inuse() includes cdevpriv references, including native execs. */
	KASSERT(!sce_av_busy(), ("sce_av unload with live descriptors"));
	for (i = 0; i < SCE_AV_COUNT; i++) {
		if (sce_av_devs[i] != NULL) {
			destroy_dev(sce_av_devs[i]);
			sce_av_devs[i] = NULL;
		}
	}
}

int
sce_av_load(void)
{
	struct make_dev_args args;
	u_int i;
	int error;

	bzero(sce_av_logged, sizeof(sce_av_logged));
	bzero(sce_av_log_count, sizeof(sce_av_log_count));
	for (i = 0; i < SCE_AV_COUNT; i++) {
		make_dev_args_init(&args);
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		args.mda_devsw = &sce_av_cdevsw;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = 0600;
		args.mda_unit = i;
		error = make_dev_s(&args, &sce_av_devs[i], "%s", sce_av_names[i]);
		if (error != 0) {
			sce_av_unload();
			return (error);
		}
	}
	return (0);
}
/* End of the handlers. */

/* Test-only, image-local failure injection, like debug.sce_event_post.
 * No cross-process or global device controls. Zero cancels the injection. */
static int
sysctl_sce_av_fail(SYSCTL_HANDLER_ARGS)
{
	struct sce_proc *sp;
	u_int cmd;
	int error;

	if (!sce_av_orbis(req->td))
		return (EPERM);
	sp = sce_proc_get(req->td->td_proc);
	cmd = atomic_load_acq_int(&sp->av_fail_cmd);
	error = sysctl_handle_int(oidp, &cmd, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	if (cmd != 0 && cmd != SCE_AV_UPDATE_VMODE_PARAMS &&
	    cmd != SCE_AV_PLL_SET_PPLL && cmd != SCE_AV_SET_TIMING)
		return (EINVAL);
	atomic_store_rel_int(&sp->av_fail_cmd, cmd);
	return (0);
}
SYSCTL_PROC(_debug, OID_AUTO, sce_av_fail,
    CTLTYPE_UINT | CTLFLAG_RW | CTLFLAG_PRISON | CTLFLAG_MPSAFE, NULL, 0,
    sysctl_sce_av_fail, "IU", "Fail next matching AV update/PPLL/timing on self (test only)");
