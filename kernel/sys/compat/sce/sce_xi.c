/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * XI v5 context blocks, placement, policy and guest syscall completion.
 * See runtime/orbis-xlate/XI.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/elf.h>
#include <sys/exec.h>
#define EXTERR_CATEGORY	EXTERR_CAT_MMAP
#include <sys/exterrvar.h>
#include <sys/fcntl.h>
#include <sys/imgact.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mount.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/mutex.h>
#include <sys/namei.h>
#include <sys/proc.h>
#include <sys/priv.h>
#include <sys/rtprio.h>
#include <sys/rwlock.h>
#include <sys/thr.h>
#include <sys/umtxvar.h>
#include <sys/unistd.h>
#include <sys/resourcevar.h>
#include <sys/sdt.h>
#include <sys/smp.h>
#include <sys/signalvar.h>
#include <sys/sx.h>
#include <sys/syscall.h>
#include <sys/syscallsubr.h>
#include <sys/sysproto.h>
#include <sys/sysctl.h>
#include <sys/sysent.h>
#include <sys/syslog.h>
#include <sys/uio.h>
#include <sys/ucontext.h>
#include <sys/vnode.h>

#include <bsm/audit_kevents.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>
#include <vm/vm_object.h>

#include <machine/frame.h>
#include <machine/atomic.h>
#include <machine/sysarch.h>
#include <compat/sce/sce_xi_md.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_xi_decode.h>
#include <compat/sce/sce_xi_exec.h>
#include <compat/sce/sce_thread_context.h>
#include <compat/orbis/orbis_signal.h>
#define SCE_SIGNAL_XI_ADAPTER 1
#include <compat/sce/sce_signal_context.h>

#define XI_PHNUM_MAX	16
#define XI_FILE_MAX	(128UL * 1024 * 1024)
#define NARGREGS		6

static int xi_child_create(struct thread *, void *);
static int xi_child_poll(struct thread *, void *);
static int xi_child_map(struct thread *, void *);
static int xi_lifecycle_ctl(struct thread *, void *);
static int xi_lifecycle_native_fork(struct thread *, void *);
static int xi_lifecycle_native_thr_new(struct thread *, void *);
static uint64_t xi_lc_image(void);
static int xi_m3t3_report(struct thread *, syscallarg_t *);

static bool
xi_lifecycle_gate(struct thread *td)
{
	bool gated;

	PROC_LOCK(td->td_proc);
	gated = sce_xi_lifecycle_gated_locked(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	return (gated);
}

SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE1(sce, xi, , register__process, "uint32_t");
SDT_PROBE_DEFINE4(sce, xi, , report, "uint32_t", "uint64_t", "uint64_t",
    "uint64_t");
SDT_PROBE_DEFINE4(sce, xi, , m3__runtime, "uint32_t", "uint64_t",
    "uint64_t", "uint64_t");
SDT_PROBE_DEFINE5(sce, xi, , m3t3__runtime, "uint32_t", "uint64_t",
    "uint64_t", "uint64_t", "uint64_t *");
SDT_PROBE_DEFINE4(sce, xi, , refused, "uint32_t", "uint32_t", "int",
    "uint32_t");

static struct sx xi_lock;
SX_SYSINIT(sce_xi, &xi_lock, "sce xi configuration");
static char xi_translator[MAXPATHLEN];
static char xi_match[NAME_MAX + 1];
static struct vnode *xi_vp;
static int xi_start_flags;
#if defined(SCE_HOST_ARM64)
static int xi_exec_strict = 1;
#else
static int xi_exec_strict; /* native oracle default */
#endif

/* System boot (SysCore and its children) on a host without native x86: every
 * Sony image that no manifest row names is translated. Off by default, so
 * authored test chains keep their explicit per-image decisions. */
static int xi_exec_translate_all;

#define XI_EXEC_MANIFEST_MAX 32
#define XI_EXEC_MANIFEST_SIZE (XI_EXEC_MANIFEST_MAX * (MAXPATHLEN + 18) + 1)
#define XI_EXEC_TRANSLATED 1
#define XI_EXEC_NATIVE_ORACLE 2
struct xi_exec_destination {
	struct vnode *vp;
	uint32_t mode;
};
static struct xi_exec_destination xi_destinations[XI_EXEC_MANIFEST_MAX];
static u_int xi_destination_count;
static char xi_manifest[XI_EXEC_MANIFEST_SIZE];

SYSCTL_NODE(_debug, OID_AUTO, sce_xlate, CTLFLAG_RW | CTLFLAG_MPSAFE, 0,
    "S32 translated exec and explicit Sony destination policy");

static int
xi_sysctl_exec_strict(SYSCTL_HANDLER_ARGS)
{
	int strict, error;

	sx_slock(&xi_lock);
	strict = xi_exec_strict;
	sx_sunlock(&xi_lock);
	error = sysctl_handle_int(oidp, &strict, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
#if defined(SCE_HOST_ARM64)
	if (strict != 1)
		return (EPERM);
#endif
	if (strict != 0 && strict != 1)
		return (EINVAL);
	sx_xlock(&xi_lock);
	xi_exec_strict = strict;
	sx_xunlock(&xi_lock);
	return (0);
}
SYSCTL_PROC(_debug_sce_xlate, OID_AUTO, exec_strict,
    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, NULL, 0,
    xi_sysctl_exec_strict, "I", "Refuse unselected Sony images (0: native on amd64)");

static int
xi_sysctl_exec_translate_all(SYSCTL_HANDLER_ARGS)
{
	int value, error;

	sx_slock(&xi_lock);
	value = xi_exec_translate_all;
	sx_sunlock(&xi_lock);
	error = sysctl_handle_int(oidp, &value, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	if (value != 0 && value != 1)
		return (EINVAL);
	sx_xlock(&xi_lock);
	xi_exec_translate_all = value;
	sx_xunlock(&xi_lock);
	return (0);
}
SYSCTL_PROC(_debug_sce_xlate, OID_AUTO, exec_translate_all,
    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, NULL, 0,
    xi_sysctl_exec_translate_all, "I",
    "Translate every Sony image without a manifest row (system boot)");

/* Never acquire xi_lock while holding a vnode lock. Path resolution and
 * vnode releases finish outside it; selection owns a separate reference. */
static int
xi_sysctl_translator(SYSCTL_HANDLER_ARGS)
{
	struct nameidata nd;
	struct vnode *vp, *old;
	char path[MAXPATHLEN];
	int error;

	sx_slock(&xi_lock);
	strlcpy(path, xi_translator, sizeof(path));
	sx_sunlock(&xi_lock);
	error = sysctl_handle_string(oidp, path, sizeof(path), req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	vp = NULL;
	if (path[0] != '\0') {
		NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF | LOCKSHARED,
		    UIO_SYSSPACE, path);
		error = namei(&nd);
		if (error != 0)
			return (error);
		NDFREE_PNBUF(&nd);
		vp = nd.ni_vp;
		if (vp->v_type != VREG ||
		    (vp->v_mount->mnt_flag & MNT_NOEXEC) != 0)
			error = EACCES;
		if (error == 0)
			vref(vp);
		vput(vp);
		if (error != 0)
			return (error);
	}
	sx_xlock(&xi_lock);
	old = xi_vp;
	xi_vp = vp;
	strlcpy(xi_translator, path, sizeof(xi_translator));
	sx_xunlock(&xi_lock);
	if (old != NULL)
		vrele(old);
	return (0);
}
SYSCTL_PROC(_debug_sce_xlate, OID_AUTO, translator,
    CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_MPSAFE, NULL, 0,
    xi_sysctl_translator, "A", "Path resolved in the writer's namespace");

/* Retained as a readable/writable harness label during migration. Explicit
 * destinations use exec_manifest; this basename never selects a mode. */
static int
xi_sysctl_match(SYSCTL_HANDLER_ARGS)
{
	char match[sizeof(xi_match)];
	int error;

	sx_slock(&xi_lock);
	strlcpy(match, xi_match, sizeof(match));
	sx_sunlock(&xi_lock);
	error = sysctl_handle_string(oidp, match, sizeof(match), req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	sx_xlock(&xi_lock);
	strlcpy(xi_match, match, sizeof(xi_match));
	sx_xunlock(&xi_lock);
	return (0);
}
SYSCTL_PROC(_debug_sce_xlate, OID_AUTO, match,
    CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_MPSAFE, NULL, 0,
    xi_sysctl_match, "A", "Legacy launch label; exec_manifest authorizes destinations");

/* Manifest grammar: one "translated\t/absolute/path\n" or
 * "native-oracle\t/absolute/path\n" row per image. Resolve in the writer's
 * namespace and pin vnodes, so aliases/rename/fd lookup cannot change mode.
 * A replacement file at the same path needs a new manifest publication. */
static int
xi_manifest_row(char **cursor, uint32_t *mode, char **path)
{
	char *row, *end, *tab;

	row = *cursor;
	if (*row == '\0')
		return (ENOENT);
	end = strchr(row, '\n');
	if (end != NULL) {
		*end = '\0';
		*cursor = end + 1;
	} else
		*cursor = row + strlen(row);
	tab = strchr(row, '\t');
	if (tab == NULL)
		return (EINVAL);
	*tab++ = '\0';
	if (strcmp(row, "translated") == 0)
		*mode = XI_EXEC_TRANSLATED;
	else if (strcmp(row, "native-oracle") == 0) {
#if defined(SCE_HOST_ARM64)
		return (ENOEXEC);
#else
		*mode = XI_EXEC_NATIVE_ORACLE;
#endif
	} else
		return (EINVAL);
	if (tab[0] != '/' || strlen(tab) >= MAXPATHLEN ||
	    strchr(tab, '\t') != NULL || strchr(tab, '\r') != NULL)
		return (EINVAL);
	*path = tab;
	return (0);
}

static int
xi_sysctl_exec_manifest(SYSCTL_HANDLER_ARGS)
{
	struct xi_exec_destination rows[XI_EXEC_MANIFEST_MAX],
	    old[XI_EXEC_MANIFEST_MAX];
	struct nameidata nd;
	struct vnode *vp;
	char *text, *parse, *cursor, *path;
	uint32_t mode;
	u_int count, old_count, i;
	int error;

	text = malloc(XI_EXEC_MANIFEST_SIZE, M_TEMP, M_WAITOK);
	sx_slock(&xi_lock);
	strlcpy(text, xi_manifest, XI_EXEC_MANIFEST_SIZE);
	sx_sunlock(&xi_lock);
	error = sysctl_handle_string(oidp, text, XI_EXEC_MANIFEST_SIZE, req);
	if (error != 0 || req->newptr == NULL) {
		free(text, M_TEMP);
		return (error);
	}
	parse = strdup(text, M_TEMP);
	cursor = parse;
	count = 0;
	while (*cursor != '\0') {
		error = xi_manifest_row(&cursor, &mode, &path);
		if (error != 0)
			goto out;
		if (count == XI_EXEC_MANIFEST_MAX) {
			error = E2BIG;
			goto out;
		}
		NDINIT(&nd, LOOKUP, FOLLOW | LOCKLEAF | LOCKSHARED,
		    UIO_SYSSPACE, path);
		error = namei(&nd);
		if (error != 0)
			goto out;
		NDFREE_PNBUF(&nd);
		vp = nd.ni_vp;
		if (vp->v_type != VREG ||
		    (vp->v_mount->mnt_flag & MNT_NOEXEC) != 0)
			error = EACCES;
		if (error == 0)
			vref(vp);
		vput(vp);
		if (error != 0)
			goto out;
		for (i = 0; i < count; i++) {
			if (rows[i].vp == vp) {
				vrele(vp);
				error = EINVAL; /* aliases cannot carry two decisions */
				goto out;
			}
		}
		rows[count++] = (struct xi_exec_destination) { vp, mode };
	}
	/* Readers see either complete configuration. No vnode lock/release under
	 * xi_lock, and no configuration lock held across exec_new_vmspace. */
	sx_xlock(&xi_lock);
	old_count = xi_destination_count;
	memcpy(old, xi_destinations, sizeof(old));
	memcpy(xi_destinations, rows, count * sizeof(rows[0]));
	xi_destination_count = count;
	strlcpy(xi_manifest, text, sizeof(xi_manifest));
	sx_xunlock(&xi_lock);
	for (i = 0; i < old_count; i++)
		vrele(old[i].vp);
	count = 0; /* references transferred */
	error = 0;
out:
	for (i = 0; i < count; i++)
		vrele(rows[i].vp);
	free(parse, M_TEMP);
	free(text, M_TEMP);
	return (error);
}
SYSCTL_PROC(_debug_sce_xlate, OID_AUTO, exec_manifest,
    CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_MPSAFE, NULL, 0,
    xi_sysctl_exec_manifest, "A", "Vnode-pinned per-image exec destinations");

static int
xi_sysctl_start_flags(SYSCTL_HANDLER_ARGS)
{
	int flags, error;

	sx_slock(&xi_lock);
	flags = xi_start_flags;
	sx_sunlock(&xi_lock);
	error = sysctl_handle_int(oidp, &flags, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	if (!xi_start_flags_valid((uint32_t)flags))
		return (EINVAL);
	sx_xlock(&xi_lock);
	xi_start_flags = flags;
	sx_xunlock(&xi_lock);
	return (0);
}
SYSCTL_PROC(_debug_sce_xlate, OID_AUTO, start_flags,
    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, NULL, 0,
    xi_sysctl_start_flags, "I", "XI test start flags (SELFTEST, PUBLISH_FP, C1, M3 witness)");

static void
xi_uninit(void *arg __unused)
{
	struct vnode *vp;
	struct xi_exec_destination old[XI_EXEC_MANIFEST_MAX];
	u_int count, i;

	sx_xlock(&xi_lock);
	vp = xi_vp;
	xi_vp = NULL;
	count = xi_destination_count;
	memcpy(old, xi_destinations, sizeof(old));
	xi_destination_count = 0;
	sx_xunlock(&xi_lock);
	if (vp != NULL)
		vrele(vp);
	for (i = 0; i < count; i++)
		vrele(old[i].vp);
}
SYSUNINIT(sce_xi, SI_SUB_EXEC, SI_ORDER_ANY, xi_uninit, NULL);

int
sce_xi_exec_select_image(struct image_params *imgp,
    struct sce_xi_exec_selection *selection)
{
	uint32_t mode;
	u_int i;
	bool strict;

	memset(selection, 0, sizeof(*selection));
	/* Only recognized Sony images reach this selector. Selected exec chains
	 * stay strict across native-oracle activation. Never-selected amd64
	 * launches retain the native default. Do not inspect another ABI's
	 * emuldata. Native ELF routing remains native. */
	strict = imgp->proc->p_sysent == sce_exec_sysvec &&
	    imgp->proc->p_emuldata != NULL &&
	    (((struct sce_proc *)imgp->proc->p_emuldata)->xi.selected ||
	    sce_xi_translated(imgp->proc));
	mode = 0;
	sx_slock(&xi_lock);
	for (i = 0; i < xi_destination_count; i++) {
		if (xi_destinations[i].vp == imgp->vp) {
			mode = xi_destinations[i].mode;
			break;
		}
	}
	if (mode == 0 && xi_exec_translate_all != 0)
		mode = XI_EXEC_TRANSLATED;
	strict |= xi_exec_strict != 0;
	selection->start_flags = xi_start_flags;
	selection->selected = mode != 0;
	if (mode == XI_EXEC_TRANSLATED && xi_vp != NULL) {
		vref(xi_vp);
		selection->translator = xi_vp;
	}
	sx_sunlock(&xi_lock);
	if ((mode == 0 && strict) ||
	    (mode == XI_EXEC_TRANSLATED && selection->translator == NULL))
		return (ENOEXEC);
	return (0);
}

/* Retained internal API for callers not needing start flags. The image loader
 * uses the complete snapshot so a concurrent knob write cannot change entry. */
int
sce_xi_exec_select(struct image_params *imgp, struct vnode **xvp)
{
	struct sce_xi_exec_selection selection;
	int error;

	error = sce_xi_exec_select_image(imgp, &selection);
	*xvp = selection.translator;
	return (error);
}

static int
xi_read(struct thread *td, struct vnode *vp, void *buf, size_t len,
    off_t off, enum uio_seg seg)
{
	ssize_t resid;
	int error;

	error = vn_rdwr(UIO_READ, vp, buf, len, off, seg, IO_NODELOCKED,
	    td->td_ucred, NOCRED, &resid, td);
	return (error != 0 ? error : resid != 0 ? ENOEXEC : 0);
}

static int
xi_map_rw(struct thread *td, vm_map_t map, vm_offset_t lo, vm_size_t size)
{
	int error, rv;

	error = kern_mmap_racct_check(td, map, size);
	if (error != 0)
		return (error);
	rv = vm_map_fixed(map, NULL, 0, lo, size, VM_PROT_READ | VM_PROT_WRITE,
	    VM_PROT_ALL, MAP_CHECK_EXCL);
	return (rv == KERN_SUCCESS ? 0 : vm_mmap_to_errno(rv));
}

static int
xi_map_guards(vm_map_t map, const vm_offset_t *lo, const vm_offset_t *hi,
    int count)
{
	vm_offset_t cursor, next;
	int i, rv, segment;

	/* READ: XI.md section 6. Cover the complement of PT_LOAD pages and
	 * the host stack, including gaps between out-of-order ELF segments.
	 * MAP_CHECK_EXCL makes an unexpected mapping an exec failure. */
	cursor = XI_HOST_HOLE_LO;
	while (cursor < XI_HOST_HOLE_HI) {
		next = XI_HOST_HOLE_HI;
		segment = -1;
		for (i = 0; i < count; i++) {
			if (hi[i] != 0 && lo[i] >= cursor && lo[i] < next) {
				next = lo[i];
				segment = i;
			}
		}
		if (cursor <= XI_HOST_STACK_TOP - XI_HOST_MAIN_STACK_SIZE &&
		    XI_HOST_STACK_TOP - XI_HOST_MAIN_STACK_SIZE < next) {
			next = XI_HOST_STACK_TOP - XI_HOST_MAIN_STACK_SIZE;
			segment = -2;
		}
		if (next > cursor) {
			rv = vm_map_fixed(map, NULL, 0, cursor, next - cursor,
			    VM_PROT_NONE, VM_PROT_NONE,
			    MAP_CREATE_GUARD | MAP_CHECK_EXCL);
			if (rv != KERN_SUCCESS)
				return (vm_mmap_to_errno(rv));
		}
		cursor = segment >= 0 ? hi[segment] :
		    segment == -2 ? XI_HOST_STACK_TOP : XI_HOST_HOLE_HI;
	}
	return (0);
}

int
sce_xi_exec_map(struct thread *td, struct image_params *imgp,
    struct sce_proc *sp, struct vnode *xvp)
{
	Elf64_Ehdr eh;
	Elf64_Phdr ph[XI_PHNUM_MAX], *p;
	struct vattr va;
	vm_map_t map = &imgp->proc->p_vmspace->vm_map;
	vm_offset_t lo[XI_PHNUM_MAX], hi[XI_PHNUM_MAX];
	vm_prot_t prot;
	uint64_t phaddr, phsize, total;
	const char *why;
	bool entry;
	int error, rv, i, j;

	why = "short or invalid ELF";
	phaddr = total = 0;
	entry = false;
	memset(lo, 0, sizeof(lo));
	memset(hi, 0, sizeof(hi));
	vn_lock(xvp, LK_SHARED | LK_RETRY);
	error = VOP_GETATTR(xvp, &va, td->td_ucred);
	if (error != 0)
		goto out;
	if (va.va_size < (off_t)sizeof(eh) || va.va_size > XI_FILE_MAX) {
		why = "file size outside ELF header to 128 MiB bounds";
		goto bad;
	}
	error = xi_read(td, xvp, &eh, sizeof(eh), 0, UIO_SYSSPACE);
	if (error != 0)
		goto out;
	if (!IS_ELF(eh) || eh.e_ident[EI_CLASS] != ELFCLASS64 ||
	    eh.e_ident[EI_DATA] != ELFDATA2LSB || eh.e_machine != XI_HOST_ELF_MACHINE ||
	    eh.e_type != ET_EXEC || eh.e_phentsize != sizeof(ph[0]) ||
	    eh.e_phnum == 0 || eh.e_phnum > XI_PHNUM_MAX) {
		why = "unsupported ELF header";
		goto bad;
	}
	phsize = eh.e_phnum * sizeof(ph[0]);
	if (eh.e_phoff > (uint64_t)va.va_size ||
	    phsize > (uint64_t)va.va_size - eh.e_phoff) {
		why = "program headers outside the file";
		goto bad;
	}
	error = xi_read(td, xvp, ph, phsize, eh.e_phoff, UIO_SYSSPACE);
	if (error != 0)
		goto out;
	for (i = 0; i < eh.e_phnum; i++) {
		p = &ph[i];
		if (p->p_type == PT_INTERP || p->p_type == PT_DYNAMIC) {
			why = "PT_INTERP or PT_DYNAMIC in a static translator";
			goto bad;
		}
		if (p->p_type != PT_LOAD)
			continue;
		if (p->p_filesz > p->p_memsz ||
		    p->p_offset > (uint64_t)va.va_size ||
		    p->p_filesz > (uint64_t)va.va_size - p->p_offset ||
		    p->p_filesz > XI_FILE_MAX - total ||
		    (p->p_vaddr & PAGE_MASK) != (p->p_offset & PAGE_MASK)) {
			why = "invalid PT_LOAD file range or page congruence";
			goto bad;
		}
		total += p->p_filesz;
		/* Subtraction bounds both addition and page rounding below. */
		if (p->p_vaddr < XI_HOST_HOLE_LO ||
		    p->p_vaddr >= XI_HOST_IMAGE_HI ||
		    p->p_memsz > XI_HOST_IMAGE_HI - p->p_vaddr) {
			why = "PT_LOAD outside the translator image hole";
			goto bad;
		}
		if (p->p_memsz != 0) {
			lo[i] = trunc_page(p->p_vaddr);
			hi[i] = round_page(p->p_vaddr + p->p_memsz);
			for (j = 0; j < i; j++) {
				if (hi[j] != 0 && lo[i] < hi[j] && lo[j] < hi[i]) {
					why = "overlapping PT_LOAD page ranges";
					goto bad;
				}
			}
		}
		if ((p->p_flags & PF_X) != 0 && eh.e_entry >= p->p_vaddr &&
		    eh.e_entry - p->p_vaddr < p->p_memsz)
			entry = true;
		if (eh.e_phoff >= p->p_offset &&
		    eh.e_phoff - p->p_offset <= p->p_filesz &&
		    phsize <= p->p_filesz - (eh.e_phoff - p->p_offset))
			phaddr = p->p_vaddr + (eh.e_phoff - p->p_offset);
	}
	if (!entry || phaddr == 0) {
		why = "entry outside executable PT_LOAD or unmapped program headers";
		goto bad;
	}
	/* Anonymous mappings start zero-filled, including BSS and page tails. */
	for (i = 0; i < eh.e_phnum; i++) {
		if (hi[i] == 0)
			continue;
		error = xi_map_rw(td, map, lo[i], hi[i] - lo[i]);
		if (error != 0)
			goto out;
		if (ph[i].p_filesz != 0) {
			error = xi_read(td, xvp, (void *)ph[i].p_vaddr,
			    ph[i].p_filesz, ph[i].p_offset, UIO_USERSPACE);
			if (error != 0)
				goto out;
		}
	}
	VOP_UNLOCK(xvp);
	error = xi_map_rw(td, map, XI_HOST_STACK_TOP - XI_HOST_MAIN_STACK_SIZE,
	    XI_HOST_MAIN_STACK_SIZE);
	if (error != 0)
		return (error);
	error = xi_map_guards(map, lo, hi, eh.e_phnum);
	if (error != 0)
		return (error);
	/* argc, empty argv/envp, then native auxv. No Sony environment leaks. */
	uint64_t frame[] = {
		0, 0, 0,
		AT_PHDR, phaddr, AT_PHENT, sizeof(ph[0]), AT_PHNUM, eh.e_phnum,
		AT_PAGESZ, PAGE_SIZE, AT_BASE, 0, AT_FLAGS, 0, AT_ENTRY, eh.e_entry,
		AT_OSRELDATE, osreldate, AT_NCPUS, mp_ncpus,
		AT_USRSTACKBASE, XI_HOST_STACK_TOP,
		AT_USRSTACKLIM, XI_HOST_MAIN_STACK_SIZE, AT_NULL, 0
	};
	_Static_assert(sizeof(frame) == 216, "XI native frame");
	_Static_assert(sizeof(frame) <= XI_HOST_FRAME_OFF, "XI frame fits");
	error = copyout(frame, (void *)(XI_HOST_STACK_TOP - XI_HOST_FRAME_OFF),
	    sizeof(frame));
	if (error != 0)
		return (error);
	for (i = 0; i < eh.e_phnum; i++) {
		if (hi[i] == 0)
			continue;
		prot = (ph[i].p_flags & PF_R ? VM_PROT_READ : 0) |
		    (ph[i].p_flags & PF_W ? VM_PROT_WRITE : 0) |
		    (ph[i].p_flags & PF_X ? VM_PROT_EXECUTE : 0);
		rv = vm_map_protect(map, lo[i], hi[i], prot, 0,
		    VM_MAP_PROTECT_SET_PROT);
		if (rv != KERN_SUCCESS)
			return (vm_mmap_to_errno(rv));
	}
#if defined(SCE_HOST_ARM64)
	/* Own x86-64 code: call *(%rsp); lea 16(%rsp),%rdi; push $0;
	 * mov $417,%rax; syscall; hlt; jmp hlt. Frame offsets asserted by S.
	 * This is guest code interpreted/compiled by XI, never ARM code. */
	static const uint8_t sigcode[] = {
		0xff, 0x14, 0x24, 0x48, 0x8d, 0x7c, 0x24, 0x10,
		0x6a, 0x00, 0x48, 0xc7, 0xc0, 0xa1, 0x01, 0x00, 0x00,
		0x0f, 0x05, 0xf4, 0xeb, 0xfd
	};
	vm_offset_t sigbase = XI_GUEST_MAXUSER - SCE_PAGE_SIZE;
	error = xi_map_rw(td, map, sigbase, SCE_PAGE_SIZE);
	if (error != 0)
		return (error);
	error = copyout(sigcode, (void *)(sigbase + XI_X86_SIGCODE_OFFSET),
	    sizeof(sigcode));
	if (error != 0)
		return (error);
	rv = vm_map_protect(map, sigbase, sigbase + SCE_PAGE_SIZE,
	    VM_PROT_READ | VM_PROT_EXECUTE, 0, VM_MAP_PROTECT_SET_PROT);
	if (rv != KERN_SUCCESS)
		return (vm_mmap_to_errno(rv));
	/* exec_map_stack skipped the native ARM shared-page object. Publish
	 * the guest page for PROC_SIGCODE and shared-page consumers. */
	td->td_proc->p_vmspace->vm_shp_base = sigbase;
#endif
	sp->xi.host_entry = eh.e_entry;
	sp->xi.host_ap = XI_HOST_STACK_TOP - XI_HOST_FRAME_OFF;
	sp->xi.translated = true;
	return (0);
bad:
	error = ENOEXEC;
out:
	VOP_UNLOCK(xvp);
	if (error == ENOEXEC)
		log(LOG_WARNING, "imgact_sce: translator: %s\n", why);
	/* exec_new_vmspace has committed: exec's failure path destroys the VM. */
	return (error);
}

bool
sce_xi_translated(struct proc *p)
{
	struct sce_proc *sp = p->p_emuldata;

	return (sp != NULL && sp->xi.translated);
}

void
sce_xi_set_syscall_retval(struct thread *td, int error)
{
	struct syscall_args *sa = &td->td_sa;
	struct xi_ctx image;
	uint64_t start, len, end, dynlib_sequence;
	bool valid, complete;
	int publish_error;

	if (sce_xi_exec_replaced(td, error)) {
		cpu_set_syscall_retval(td, error);
		return;
	}
	/* A REPORT inside a native callback may interrupt an active guest call.
	 * Return only the native control result: never consume its saved entry,
	 * publish a completion, acknowledge attention or run signal-return policy. */
	if (((uint64_t)XI_HOST_NUMBER(td->td_frame) >> XI_TAG_SHIFT) == XI_TAG_CTL &&
	    (uint32_t)XI_HOST_NUMBER(td->td_frame) == XI_CTL_REPORT &&
	    XI_HOST_ARGS(td->td_frame)[0] >= XI_REPORT_M3_RECOVERED &&
	    XI_HOST_ARGS(td->td_frame)[0] <= XI_REPORT_M3T3_LAST) {
		cpu_set_syscall_retval(td, error);
		return;
	}
	/* kern_sigsuspend's early EINTR hook runs with PROC_LOCK held. Its
	 * native scratch retval is needed there, but the guest entry remains
	 * immutable until final syscall completion outside the lock. */
	if (PROC_LOCKED(td->td_proc)) {
		cpu_set_syscall_retval(td, error);
		return;
	}
	if (sce_thread_xi_leave(td, &image, &complete)) {
		dynlib_sequence = sce_thread_xi_dynlib_seal(td);
		if (!complete) {
			/* kern_sigsuspend preserves its early EINTR with EJUSTRETURN
			 * and TDP_NERRNO. MI retains td_errno at final completion;
			 * use it for the guest rather than the host scratch frame.
			 * Other implicit host-frame restores remain unsupported. */
			if (error == EJUSTRETURN)
				error = td->td_errno == EINTR ? EINTR : EINVAL;
			sce_signal_xi_complete(&image, error, td->td_retval[0],
			    td->td_retval[1], ERESTART);
			image.xc_aux[0] = dynlib_sequence;
			publish_error = sce_xi_publish(td, &image, image.xc_ret);
			if (publish_error != 0) {
				log(LOG_WARNING, "sce: xi: XI_COMPLETION_COPYOUT pid %d\n",
				    td->td_proc->p_pid);
				PROC_LOCK(td->td_proc);
				sigexit(td, SIGILL);
			}
		}
		/* Even ERESTART returns once to the host dispatcher. Guest RIP
		 * and original arguments above decide whether it reexecutes. */
		td->td_retval[0] = td->td_retval[1] = 0;
		cpu_set_syscall_retval(td, 0);
		sce_xi_exec_failed(td, error);
		sce_xi_signal_return(td);
		return;
	}

	/* READ: kern_sigsuspend can call this hook with PROC_LOCK held.
	 * The placement undo must never run on that path. */
	if (!PROC_LOCKED(td->td_proc) && error == 0 &&
	    sa->callp == &sysent[SYS_mmap] && (sa->args[3] & MAP_FIXED) == 0) {
		/* READ: FreeBSD vm_mmap.c:422 returns base + file pageoff;
		 * :602 rounds munmap too. Use the actual aligned interval once. */
		start = trunc_page((uint64_t)td->td_retval[0]);
		len = (uint64_t)sa->args[1] +
		    ((uint64_t)td->td_retval[0] & PAGE_MASK);
		end = round_page(len);
		valid = len >= (uint64_t)sa->args[1] && end >= len;
		len = end;
		end = start + len;
		valid = valid && end >= start;
		if (!valid ||
		    start < XI_HOST_BAND_LO || end > XI_HOST_BAND_HI) {
			/* A successful kern_mmap cannot overflow. Fail closed without
			 * deleting an unrelated interval if that invariant changes. */
			if (valid)
				(void)kern_munmap(td, start, len);
			error = sce_xi_refused(td, ENOMEM, XI_REFUSE_BAND_FULL);
			td->td_errno = error;
			/* READ: FreeBSD subr_syscall.c:212 tests its local error,
			 * still zero here, before the usual extended-error copyout. */
			(void)EXTERROR(error, "translator mmap outside band");
			if ((td->td_pflags2 & TDP2_UEXTERR) != 0)
				exterr_copyout(td);
		}
	}
	cpu_set_syscall_retval(td, error);
	/* kern_sigsuspend's locked intermediate invocation is not final. */
	if (!PROC_LOCKED(td->td_proc))
		sce_xi_signal_return(td);
}

uint64_t
sce_xi_guest_rip(struct thread *td)
{
	struct xi_ctx *ctx;
	int64_t rip;

	if (sce_xi_translated(td->td_proc)) {
		ctx = (struct xi_ctx *)sce_thread_xi_ctx(td);
		if (ctx != NULL) {
			if (fueword64(&ctx->xc_rip, &rip) == -1)
				return (UINT64_MAX);
			return ((uint64_t)rip);
		}
	}
#if defined(SCE_HOST_AMD64)
	return (td->td_frame->tf_rip);
#else
	return (UINT64_MAX); /* no native x86 guest exists */
#endif
}

int
sce_xi_guest_va(struct thread *td, uint64_t start, uint64_t end)
{
	if (sce_xi_translated(td->td_proc) && sce_xi_va_conflict(start, end))
		return (sce_xi_refused(td, ENOMEM, XI_REFUSE_GUEST_VA));
	return (0);
}

int
sce_xi_sysarch_fsbase(struct thread *td, int op, void *parms)
{
	struct xi_ctx ctx;
	uint64_t base;
	int error;

	error = sce_thread_xi_peek(td, &ctx);
	if (error != 0)
		return (error);
	switch (op) {
	case SCE_SYSARCH_GET_FSBASE:
		base = ctx.xc_fsbase;
		return (copyout(&base, parms, sizeof(base)));
	case SCE_SYSARCH_SET_FSBASE:
		error = copyin(parms, &base, sizeof(base));
		if (error != 0)
			return (error);
		if (base >= XI_GUEST_LIMIT(td->td_proc->p_sysent))
			return (EINVAL);
		ctx.xc_fsbase = base;
		return (sce_thread_xi_stage(td, &ctx, false));
	default:
		return (EINVAL);
	}
}

int
sce_xi_refused(struct thread *td, int error, uint32_t reason)
{
	SDT_PROBE4(sce, xi, , refused,
	    (uint32_t)(XI_HOST_NUMBER(td->td_frame) >> XI_TAG_SHIFT),
	    (uint32_t)td->td_sa.code, error, reason);
	return (error);
}

void
sce_xi_setregs(struct thread *td, uint32_t mxcsr, uint16_t fpucw)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct trapframe *tf = td->td_frame;
	struct vmspace *vm = td->td_proc->p_vmspace;
	vm_map_t map = &vm->vm_map;
	uint32_t flags;

	/* Loader captured destination/translator/flags before replacement. */
	flags = sp->xi.start.xs_flags;
	sp->xi.start = (struct xi_start) {
		.xs_size = sizeof(struct xi_start), .xs_version = XI_VERSION,
	#if defined(SCE_HOST_AMD64)
		.xs_rip = tf->tf_rip, .xs_rsp = tf->tf_rsp,
		.xs_rdi = XI_HOST_ARGS(tf)[0], .xs_rflags = tf->tf_rflags,
#else
		/* exec_setregs supplied ARM state for the new Sony entry/stack.
		 * Only these loader values seed guest state; no ARM GPR overlay. */
		/* x86-64 entry ABI: RSP % 16 == 8 from the original stack (tf_x[0]),
		 * as the amd64 personality; tf_sp is ARM-aligned to 16. */
		.xs_rip = tf->tf_elr, .xs_rsp = ((tf->tf_x[0] - 8) & ~(uint64_t)15) + 8,
		.xs_rdi = tf->tf_x[0], .xs_rflags = XI_X86_USER,
#endif
		.xs_mxcsr = mxcsr, .xs_fpucw = fpucw,
		.xs_w_lo = vm_map_min(map), .xs_w_hi = vm_map_max(map),
		.xs_hole_lo = XI_HOST_HOLE_LO, .xs_hole_hi = XI_HOST_HOLE_HI,
		.xs_band_lo = XI_HOST_BAND_LO, .xs_band_hi = XI_HOST_BAND_HI,
		.xs_flags = XI_START_RET_IRET | XI_START_PUBLISH_FP |
		    XI_START_SERVICE_WORD | (flags & XI_START_KNOB_MASK),
		.xs_tid = td->td_tid,
		.xs_anon_base = round_page((vm_offset_t)vm->vm_daddr +
		    lim_max(td, RLIMIT_DATA))
	};
#if defined(SCE_HOST_AMD64)
	tf->tf_rip = sp->xi.host_entry;
	tf->tf_rsp = ((sp->xi.host_ap - 8) & ~0xfUL) + 8;
	XI_HOST_ARGS(tf)[0] = sp->xi.host_ap;
	XI_HOST_ARGS(tf)[1] = 0;
#else
	tf->tf_elr = tf->tf_lr = sp->xi.host_entry;
	tf->tf_sp = sp->xi.host_ap & ~15UL;
	tf->tf_x[0] = sp->xi.host_ap;
	tf->tf_x[1] = 0;
#endif
}

static int
xi_register_process(struct thread *td, void *args)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	syscallarg_t *a = args;
	struct sce_xi_sigstate *ss = NULL;
	int error;

	/* Reject every other version, including v4, before reading arg4. */
	if (!sce_xi_translated(td->td_proc) || a[0] != XI_VERSION ||
	    a[2] != sizeof(sp->xi.start) || !sce_thread_has_record(td))
		return (EINVAL);
	sx_xlock(&sp->lock);
	if (sp->xi.registered || xi_lifecycle_gate(td)) {
		error = EBUSY;
		goto out;
	}
	error = sce_xi_signal_reserve(td, a[3], a[1], &ss);
	if (error != 0)
		goto out;
	sp->xi.start.xs_tid = td->td_tid;
	error = copyout(&sp->xi.start, (void *)a[1], sizeof(sp->xi.start));
	PROC_LOCK(td->td_proc);
	if (error == 0)
		error = sce_thread_xi_signal_set_locked(td, ss);
	if (error == 0) {
		ss->dispatcher = true;
		ss->ready = true;
		sp->xi.registered = true;
		sp->xi_image_epoch = xi_lc_image();
	} else
		sce_xi_signal_release_locked(ss);
	PROC_UNLOCK(td->td_proc);
out:
	sx_xunlock(&sp->lock);
	if (error == 0)
		SDT_PROBE1(sce, xi, , register__process, (uint32_t)a[0]);
	return (error);
}

/* Query map presence and current execute protection independently of PTE validity.
 * A nonresident anonymous/file-backed executable page is still executable.
 * retval[1] is the hardware P bit: PROT_NONE removes PTEs on amd64.
 * pmap_mincore tests valid PTEs (including superpages), without the VM-object
 * residency fallback of kern_mincore. Never touch/fault in guest memory. */
static int
xi_query_fetch(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	vm_paddr_t pa;
	uint64_t page = a[0];
	uint32_t verdict, present;

	if ((page & 4095) != 0 || page >= (1ULL << 47) ||
	    sce_xi_va_conflict(page, page + 4096))
		return (EINVAL);
	vm_map_lock_read(map);
	verdict = XI_FETCH_NOT_PRESENT;
	present = 0;
	if (vm_map_lookup_entry(map, page, &entry) &&
	    (entry->eflags & (MAP_ENTRY_IS_SUB_MAP | MAP_ENTRY_GUARD)) == 0 &&
	    entry->end >= page + 4096) {
		verdict = (entry->protection & VM_PROT_EXECUTE) != 0 ?
		    XI_FETCH_ALLOW : XI_FETCH_PROTECTION;
		if (entry->protection != VM_PROT_NONE) {
			pa = 0;
			present = (pmap_mincore(map->pmap, page, &pa) &
			    MINCORE_INCORE) != 0;
		}
	}
	vm_map_unlock_read(map);
	td->td_retval[0] = verdict;
	td->td_retval[1] = present;
	return (0);
}

/* A waiter owns its node until THR_PREPARE returns. sp->lock pins both the
 * stack node and its thread throughout adoption; no detached allocation. */
struct xi_prepared {
	struct xi_prepared *next;
	struct thread *td;
	struct xi_ctx *ctx;
	struct sce_xi_sigstate *signal;
	struct xi_start *user_start;
	bool done;
	int error;
};

static int
xi_thr_prepare(struct thread *td, void *args)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	syscallarg_t *a = args;
	struct xi_prepared waiter = {
		.td = td,
		.user_start = (struct xi_start *)a[1]
	};
	struct xi_prepared **link;
	int error;

	if (!sp->xi.registered || a[2] != sizeof(struct xi_start) ||
	    sce_thread_has_record(td))
		return (EINVAL);
	sx_xlock(&sp->lock);
	if (xi_lifecycle_gate(td)) {
		sx_xunlock(&sp->lock);
		return (EBUSY);
	}
	/* Reserve and publish under the same admission sx as BEGIN. There can
	 * be no invisible PREPARE reservation between membership scan and copy. */
	error = sce_xi_signal_reserve(td, a[0], a[1], &waiter.signal);
	if (error != 0) {
		sx_xunlock(&sp->lock);
		return (error);
	}
	waiter.ctx = (struct xi_ctx *)waiter.signal->reg.xr_ctx;
	waiter.next = sp->xi_prepared;
	sp->xi_prepared = &waiter;
	wakeup(&sp->xi_prepared);
	error = 0;
	while (!waiter.done && error == 0)
		error = sx_sleep(&waiter, &sp->lock, PWAIT | PCATCH,
		    "xiprep", 0);
	/* Completion wins over a concurrent interrupt. Never restart this op:
	 * libthr must reclaim a cancelled host thread's resources. */
	if (waiter.done)
		error = waiter.error;
	else if (error != 0)
		error = ECANCELED;
	for (link = &sp->xi_prepared; *link != &waiter; link = &(*link)->next)
		;
	*link = waiter.next;
	if (waiter.signal != NULL) {
		PROC_LOCK(td->td_proc);
		sce_xi_signal_release_locked(waiter.signal);
		PROC_UNLOCK(td->td_proc);
	}
	wakeup(&sp->xi_prepared);
	sx_xunlock(&sp->lock);
	return (error);
}

/* Called with sp->lock. H may have published its tid before entering PREPARE.
 * A bounded sleep rechecks liveness if it exits without preparing. */
static struct xi_prepared *
xi_thr_find(struct thread *td, struct sce_proc *sp, uint64_t tid, bool catch)
{
	struct xi_prepared *h;
	struct thread *other;
	bool alive;
	int error;

	for (;;) {
		for (h = sp->xi_prepared; h != NULL; h = h->next)
			if (h->td->td_tid == tid && !h->done)
				return (h);
		alive = false;
		PROC_LOCK(td->td_proc);
		FOREACH_THREAD_IN_PROC(td->td_proc, other) {
			if (other != td && other->td_tid == tid &&
			    !sce_thread_has_record_locked(other)) {
				alive = true;
				break;
			}
		}
		PROC_UNLOCK(td->td_proc);
		if (!alive)
			return (NULL);
		error = sx_sleep(&sp->xi_prepared, &sp->lock,
		    PWAIT | (catch ? PCATCH : 0), "xiadopt", MAX(1, hz / 10));
		if (error != 0 && error != EWOULDBLOCK)
			return (NULL);
	}
}

static uint64_t
xi_thr_tid(struct thread *td)
{
	struct xi_ctx *ctx = (struct xi_ctx *)sce_thread_xi_ctx(td);
	int64_t tid;

	if (ctx == NULL || fueword64(&ctx->xc_aux[0], &tid) == -1)
		return (0);
	return ((uint64_t)tid);
}

void
sce_xi_thr_cancel(struct thread *td)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct xi_prepared *h;
	uint64_t tid = xi_thr_tid(td);

	if (tid == 0)
		return;
	sx_xlock(&sp->lock);
	h = xi_thr_find(td, sp, tid, false);
	if (h != NULL) {
		h->error = ECANCELED;
		h->done = true;
		wakeup(h);
	}
	sx_xunlock(&sp->lock);
}

int
sce_xi_thr_adopt(struct thread *td, struct rtprio *rtp, struct thr_param *param,
    void (*install)(struct thread *, void *, uint64_t), void *arg)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct xi_prepared *h;
	struct xi_start start;
	struct rtprio inherited;
	int error;

	sx_xlock(&sp->lock);
	if (xi_lifecycle_gate(td)) {
		sx_xunlock(&sp->lock);
		return (EBUSY);
	}
	h = xi_thr_find(td, sp, xi_thr_tid(td), true);
	if (h == NULL) {
		sx_xunlock(&sp->lock);
		return (EINVAL);
	}
	error = 0;
	if ((param->flags & THR_SUSPENDED) != 0) {
		error = sce_xi_refused(td, EINVAL, XI_REFUSE_ESCAPE);
		goto out;
	}
	/* READ: kern_thr.c:205-224, native privilege-before-range order. */
	if (rtp != NULL) {
		switch (rtp->type) {
		case RTP_PRIO_REALTIME: case RTP_PRIO_FIFO:
			error = priv_check(td, PRIV_SCHED_SETPOLICY);
			if (error == 0 && rtp->prio > RTP_PRIO_MAX)
				error = EINVAL;
			break;
		case RTP_PRIO_NORMAL:
			rtp->prio = 0;
			break;
		default:
			error = EINVAL;
		}
		if (error != 0)
			goto out;
	}
	/* READ: kern_thr.c:85-100: its local LP64 helper uses suword. */
	if ((param->child_tid != NULL &&
	    suword(param->child_tid, h->td->td_tid) != 0) ||
	    (param->parent_tid != NULL &&
	    suword(param->parent_tid, h->td->td_tid) != 0)) {
		error = EFAULT;
		goto out;
	}
	start = sp->xi.start;
	start.xs_rip = (uint64_t)param->start_func;
	start.xs_rsp = (((uint64_t)param->stack_base + param->stack_size) &
	    ~0xfUL) - 8;
	start.xs_rdi = (uint64_t)param->arg;
	start.xs_fsbase = (uint64_t)param->tls_base;
	start.xs_tid = h->td->td_tid;
	start.xs_rflags = start.xs_mxcsr = start.xs_fpucw = 0;
	if (suword((void *)start.xs_rsp, 0) != 0) {
		error = EFAULT;
		goto out;
	}
	/* Guest TLS is virtual: leave libthr's host FS base intact. */
#if defined(SCE_HOST_ARM64)
	if (start.xs_fsbase >= XI_GUEST_LIMIT(td->td_proc->p_sysent)) {
#else
	if (start.xs_fsbase >= VM_MAXUSER_ADDRESS) {
#endif
		error = EINVAL;
		goto out;
	}
	error = copyout(&start, h->user_start, sizeof(start));
	if (error != 0)
		goto out;
	PROC_LOCK(td->td_proc);
	if (rtp == NULL) {
		pri_to_rtp(td, &inherited);
		rtp = &inherited;
	}
	error = rtp_to_pri(rtp, h->td);
	PROC_UNLOCK(td->td_proc);
	if (error != 0)
		goto out;
	install(h->td, arg, (uint64_t)h->ctx);
	PROC_LOCK(td->td_proc);
	/* Publish complete resources before guest eligibility/signotify. */
	error = sce_thread_xi_signal_set_locked(h->td, h->signal);
	KASSERT(error == 0, ("XI adoption has no guest record"));
	h->signal->ready = true;
	h->signal->dispatcher = true; /* PREPARE still returning on host thread */
	h->signal = NULL; /* ownership moved to the installed guest record */
	h->td->td_sigmask = td->td_sigmask;
	signotify(h->td);
	PROC_UNLOCK(td->td_proc);
out:
	h->error = error == 0 ? 0 : ECANCELED;
	h->done = true;
	wakeup(h);
	sx_xunlock(&sp->lock);
	return (error);
}

int
sce_xi_thr_exit(struct thread *td, void *args)
{
	syscallarg_t *a = args;
	struct xi_ctx *ctx;
	bool last;

	if (!sce_xi_translated(td->td_proc))
		return (sys_thr_exit(td, args));

	/* READ: kern_thr.c:331-337; kern_umtx.c:5250 leaves these fields set. */
	umtx_thread_exit(td);
	td->td_rb_list = td->td_rbp_list = td->td_rb_inact = 0;
	ctx = (struct xi_ctx *)sce_thread_xi_ctx(td);
	if (a[0] != 0) {
		(void)suword((void *)a[0], 1);
		(void)kern_umtx_wake(td, (void *)a[0], INT_MAX, 0);
	}
	if (suword32(&ctx->xc_ret, XI_RET_THR_EXIT) != 0)
		return (EFAULT);
	/* Check and drop under one lock: simultaneous exits leave one guest. */
	PROC_LOCK(td->td_proc);
	last = sce_thread_xi_last(td);
	if (!last)
		sce_thread_exit(td);
	PROC_UNLOCK(td->td_proc);
	if (last && suword32(&ctx->xc_ret, 0) != 0)
		return (EFAULT);
	return (0);
}

#include <compat/sce/sce_xi_child_report.c>

/* No operational XI state is modified. The copied image lives only for SDT. */
static int
xi_m3_report(struct thread *td, syscallarg_t *a)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_sigstate *ss;
	struct xi_ctx image;
	uint64_t x = a[1], y = a[2], z = a[3], pointer;
	bool live;

	if (sp == NULL || !sp->xi.registered ||
	    (sp->xi.start.xs_flags & XI_START_M3_WITNESS) == 0 ||
	    sce_thread_xi_ctx(td) == 0)
		return (EINVAL);
	if (a[0] == XI_REPORT_M3_INTERRUPTION) {
		/* Observation only; never consumes a host token or suspend request. */
		if (x > 1 || (y & ~0x1fULL) != 0 || z >= (1ULL << 48) ||
		    (x == 0 ? (y != 0 || z != 0) : (y == 0 || z == 0)))
			return (EINVAL);
	} else if (a[0] == XI_REPORT_M3_COMPILED_UNIT) {
		if (x == 0 || y == 0 || z == 0 || y + z < y)
			return (EINVAL);
	} else if (a[0] == XI_REPORT_M3_INTERRUPTED_SITE ||
	    a[0] == XI_REPORT_M3_INTERRUPTED_PATH ||
	    a[0] == XI_REPORT_M3_INTERRUPTED_BOUNDARY) {
		if ((a[0] == XI_REPORT_M3_INTERRUPTED_PATH && (x & 0xff) > 4) ||
		    (a[0] == XI_REPORT_M3_INTERRUPTED_BOUNDARY && (x > 1 || z != 0)))
			return (EINVAL);
	} else if (a[0] == XI_REPORT_M3_POLICY) {
		if (x > 1 || y != 0 || z != 0)
			return (EINVAL);
	} else if (a[0] == XI_REPORT_M3_PATH || a[0] == XI_REPORT_M3_PATH_SITE) {
		/* Scalars copied from owned engine metadata; no state mutation. */
		if (a[0] == XI_REPORT_M3_PATH && (x & 0xff) > 5)
			return (EINVAL);
	} else if (a[0] == XI_REPORT_M3_EXEC_SITE) {
		if (x == 0 || y == 0 || z == 0)
			return (EINVAL);
		PROC_LOCK(td->td_proc);
		ss = sce_thread_xi_signal_locked(td);
		live = ss != NULL && ss->ready && ss->owner == td &&
		    ss->token == z && ss->host_reason == XI_HOST_ASYNC;
		PROC_UNLOCK(td->td_proc);
		if (!live)
			return (EINVAL);
	} else if (a[0] == XI_REPORT_M3_RECOVERED) {
		if (z > 1)
			return (EINVAL);
	} else {
		pointer = a[0] == XI_REPORT_M3_EXIT ? y : x;
		if (pointer != sce_thread_xi_ctx(td) ||
		    (a[0] == XI_REPORT_M3_EXIT ?
		    (x != sp->xi.start.xs_flags || (z != 0 && z != XI_M3_FAULT_TRAP &&
		    z != XI_M3_FAULT_HOST && z != XI_M3_FETCH_ABSENT &&
		    z != XI_M3_FETCH_PROTECTION)) : y != sizeof(image)) ||
		    (a[0] == XI_REPORT_M3_RESUME && z != 0) ||
		    (a[0] == XI_REPORT_M3T2_BOUNDARY && z > 1))
			return (EINVAL);
		if (copyin((void *)(uintptr_t)pointer, &image, sizeof(image)) != 0)
			return (EFAULT);
		if (image.xc_size != sizeof(image) || image.xc_flags != XI_CTX_FP ||
		    (a[0] == XI_REPORT_M3_EXIT && (z == XI_M3_FAULT_HOST ||
		    z == XI_M3_FETCH_ABSENT || z == XI_M3_FETCH_PROTECTION) &&
		    (image.xc_state_kind != XI_STATE_TRAP || image.xc_trapno != 12)) ||
		    (a[0] == XI_REPORT_M3_EXIT &&
		    (z == XI_M3_FETCH_ABSENT || z == XI_M3_FETCH_PROTECTION) &&
		    (image.xc_err != 20 &&
		    (z != XI_M3_FETCH_PROTECTION || image.xc_err != 21))) ||
		    (a[0] == XI_REPORT_M3_DELIVER && image.xc_event_seq != z) ||
		    (a[0] == XI_REPORT_M3T2_BOUNDARY &&
		    ((z == 0 && (image.xc_state_kind != XI_STATE_ASYNC ||
		    image.xc_ret != 0 || image.xc_aux[0] != 0 || image.xc_aux[1] != 0)) ||
		    (z == 1 && ((image.xc_ret != XI_RET_CONTEXT &&
		    image.xc_ret != (XI_RET_CONTEXT | XI_RET_RESTART)) ||
		    (image.xc_state_kind != XI_STATE_SYSCALL &&
		    image.xc_state_kind != XI_STATE_ASYNC))) ||
		    image.xc_pad0 != 0 || image.xc_reserved != 0 ||
		    (image.xc_mc_flags & ~XI_GUEST_MC_FLAGS_MASK) != 0 ||
		    (image.xc_xstate_bv & ~XI_GUEST_XSTATE_MASK) != 0)))
			return (EINVAL);
		if (a[0] == XI_REPORT_M3_EXIT)
			y = (uintptr_t)&image;
		else
			x = (uintptr_t)&image;
	}
	/* Serialize the gated observer ledger with lifecycle state/exec barriers.
	 * No usercopy or runtime work occurs while holding this lock. */
	PROC_LOCK(td->td_proc);
	SDT_PROBE4(sce, xi, , m3__runtime, (uint32_t)a[0], x, y, z);
	PROC_UNLOCK(td->td_proc);
	return (0);
}

static int
xi_report(struct thread *td, void *args)
{
	static struct timeval last;
	static int curpps;
	syscallarg_t *a = args;
	struct proc *p = td->td_proc;

	/* Normal scalar observation, independent of witness flags. No state change
	 * or per-field kernel logging; the existing SDT observer owns collection. */
	if (a[0] == XI_REPORT_MEM || a[0] == XI_REPORT_TIME) {
		SDT_PROBE4(sce, xi, , report, (uint32_t)a[0], a[1], a[2], a[3]);
		return (0);
	}
	if (a[0] == XI_REPORT_CHILD_FAILURE) {
		const char *reason;
		if (a[1] == 0x100 && a[3] != 0) {
			int error = xi_child_fault_report(td, a[2], a[3]);
			SDT_PROBE4(sce, xi, , report, (uint32_t)a[0], a[1], a[2], 0);
			return (error);
		}
		switch (a[1]) {
		case 1: reason = "x87"; break;
		case 2: reason = "fxstate"; break;
		case 3: reason = "gather"; break;
		case 4: reason = "helper"; break;
		case 5: reason = "mmio"; break;
		case 6: reason = "code-store"; break;
		case 7: reason = "arena-full"; break;
		case 8: reason = "unsupported-instruction"; break;
		case 10: reason = "atomic-alignment"; break;
		case 11: reason = "atomic-unavailable"; break;
		case 0x100: reason = "guest-fault"; break;
		case 0x101: reason = "signal-or-suspend-service"; break;
		case 0x102: reason = "unsupported-child-syscall"; break;
		case 0x103: reason = "child-protocol"; break;
		case 0x104: reason = "host-recovery"; break;
		case 0x110: reason = "prepare-flags"; break;
		case 0x111: reason = "prepare-map-query"; break;
		case 0x112: reason = "prepare-map-layout"; break;
		case 0x113: reason = "prepare-metadata"; break;
		case 0x114: reason = "prepare-stack"; break;
		case 0x115: reason = "prepare-upcall"; break;
		case 0x116: reason = "prepare-create"; break;
		case 0x117: reason = "prepare-poll"; break;
		default: reason = "unknown-child-refusal"; break;
		}
		log(LOG_WARNING, "sce: xi: pid %d: XI_CHILD_FAILURE reason=%s code=%ju guest_rip=0x%jx detail=%ju\n",
		    p->p_pid, reason, (uintmax_t)a[1], (uintmax_t)a[2], (uintmax_t)a[3]);
		SDT_PROBE4(sce, xi, , report, (uint32_t)a[0], a[1], a[2], a[3]);
		return (0);
	}
#if !defined(SCE_HOST_AMD64)
	if (a[0] >= XI_REPORT_A1_HOST_FAULT_BASE &&
	    a[0] <= XI_REPORT_A1_HOST_FAULT_LAST) {
		static const char * const reasons[] = {
			"unsupported-signal", "unbound-handle", "outside-codemap",
			"compiled-no-exact-site", "compiled-no-recovery-metadata",
			"engine-rejected-recovery-site"
		};
		uint64_t pc = a[1];

		/* Fatal-only, bounded scalars. Never rate-limit away the reason,
		 * write a guest fd, or depend on test-profile witness enablement. */
		log(LOG_WARNING, "sce: xi: pid %d: XI_HOST_NOT_RECOVERABLE "
		    "stage=runtime reason=%s esr=0x%jx far=0x%jx pc=0x%jx "
		    "pc_region=%s\n", p->p_pid,
		    reasons[a[0] - XI_REPORT_A1_HOST_FAULT_BASE],
		    (uintmax_t)a[2], (uintmax_t)a[3], (uintmax_t)pc,
		    pc >= XI_HOST_HOLE_LO && pc < XI_HOST_IMAGE_HI ? "runtime-image" :
		    pc >= XI_HOST_BAND_LO && pc < XI_HOST_BAND_HI ? "host-band" :
		    pc < XI_GUEST_MAXUSER ? "guest-window" : "other-host");
		return (0);
	}
#endif

	if (a[0] > XI_REPORT_M3T3_BASE && a[0] <= XI_REPORT_M3T3_LAST)
		return (xi_m3t3_report(td, a));
	if (a[0] >= XI_REPORT_M3_RECOVERED && a[0] <= XI_REPORT_M3_COMPILED_UNIT)
		return (xi_m3_report(td, a));

	/* C1 diagnostics are transported only in the explicit test mode. Kind 8
	 * is followed from a versioned phase header; no XiCtx layout changes. */
	if (a[0] >= XI_REPORT_JIT && a[0] <= XI_REPORT_C1_LOCK &&
	    (p->p_emuldata == NULL ||
	    (((struct sce_proc *)p->p_emuldata)->xi.start.xs_flags &
	    (XI_START_C1 | XI_START_C1_DIAGNOSTIC)) !=
	    (XI_START_C1 | XI_START_C1_DIAGNOSTIC)))
		return (EINVAL);
	SDT_PROBE4(sce, xi, , report, (uint32_t)a[0], a[1], a[2], a[3]);
	if (ppsratecheck(&last, &curpps, 1))
		log(LOG_WARNING, "sce: xi: pid %d (%s): report %u a 0x%jx "
		    "b 0x%jx c 0x%jx\n", p->p_pid, p->p_comm, (uint32_t)a[0],
		    (uintmax_t)a[1], (uintmax_t)a[2], (uintmax_t)a[3]);
	return (0);
}

/* Static refusal entries keep the reason per call without process state. */
#define XI_REFUSAL(name, error, reason) \
static int \
xi_##name(struct thread *td, void *args __unused) \
{ \
	return (sce_xi_refused(td, (error), (reason))); \
}
XI_REFUSAL(unregistered, EPROTO, XI_REFUSE_UNREGISTERED)
XI_REFUSAL(no_ctx, EPROTO, XI_REFUSE_NO_CTX)
XI_REFUSAL(indirect, ENOSYS, XI_REFUSE_INDIRECT)
XI_REFUSAL(escape, ENOSYS, XI_REFUSE_ESCAPE)
XI_REFUSAL(narg, ENOSYS, XI_REFUSE_NARG)
XI_REFUSAL(ctl, td->td_sa.code == XI_CTL_THR_PREPARE ? ENOSYS : EINVAL,
    XI_REFUSE_CTL)
XI_REFUSAL(tag, ENOSYS, XI_REFUSE_TAG)
XI_REFUSAL(guest_va, ENOMEM, XI_REFUSE_GUEST_VA)
XI_REFUSAL(native_va, ENOMEM, XI_REFUSE_NATIVE_VA)
XI_REFUSAL(native_fd, EPERM, XI_REFUSE_NATIVE_FD)
XI_REFUSAL(native_proc, ENOSYS, XI_REFUSE_NATIVE_PROC)
XI_REFUSAL(native_sig, ENOSYS, XI_REFUSE_NATIVE_SIG)
#undef XI_REFUSAL

#define XI_SYSENT(n, fn) { .sy_narg = (n), .sy_call = (fn), \
	.sy_auevent = AUE_NULL, .sy_thrcnt = SY_THR_STATIC }
static struct sysent xi_refusal_sysent[] = {
	[XI_REFUSE_UNREGISTERED] = XI_SYSENT(0, xi_unregistered),
	[XI_REFUSE_NO_CTX] = XI_SYSENT(0, xi_no_ctx),
	[XI_REFUSE_INDIRECT] = XI_SYSENT(0, xi_indirect),
	[XI_REFUSE_ESCAPE] = XI_SYSENT(0, xi_escape),
	[XI_REFUSE_NARG] = XI_SYSENT(0, xi_narg),
	[XI_REFUSE_CTL] = XI_SYSENT(0, xi_ctl),
	[XI_REFUSE_TAG] = XI_SYSENT(0, xi_tag),
	[XI_REFUSE_GUEST_VA] = XI_SYSENT(0, xi_guest_va),
	[XI_REFUSE_NATIVE_VA] = XI_SYSENT(0, xi_native_va),
	[XI_REFUSE_NATIVE_FD] = XI_SYSENT(0, xi_native_fd),
	[XI_REFUSE_NATIVE_PROC] = XI_SYSENT(0, xi_native_proc),
	[XI_REFUSE_NATIVE_SIG] = XI_SYSENT(0, xi_native_sig)
};
static struct sysent xi_exec_sysent = {
	.sy_narg = 3, .sy_call = sce_xi_execve,
	.sy_auevent = AUE_EXECVE, .sy_thrcnt = SY_THR_STATIC
};
/* Copy only after dropping PROC_LOCK. A failed copy consumes the record too;
 * the dispatcher falls back and cannot accidentally reuse partial delivery. */
static int
xi_dynlib_record(struct thread *td, void *v)
{
	const register_t *a = v;
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct xi_dynlib_record record;
	int error;

	if (a[0] != XI_DYNLIB_VERSION || a[2] != sizeof(record))
		return (EINVAL);
	if (sp == NULL || !sp->xi.registered || sce_thread_xi_ctx(td) == 0)
		return (EPROTO);
	error = sce_thread_xi_dynlib_take(td, sp->xi_image_epoch, a[3], &record);
	if (error != 0)
		return (error);
	error = copyout(&record, (void *)(uintptr_t)a[1], sizeof(record));
	if (error == 0)
		td->td_retval[1] = record.generation;
	return (error);
}

static struct sysent xi_ctl_sysent[XI_CTL_COUNT] = {
	[XI_CTL_REGISTER_PROCESS] = XI_SYSENT(4, xi_register_process),
	[XI_CTL_REPORT] = XI_SYSENT(4, xi_report),
	[XI_CTL_RAISE_TRAP] = XI_SYSENT(3, sce_xi_raise_trap),
	[XI_CTL_THR_PREPARE] = XI_SYSENT(3, xi_thr_prepare),
	[XI_CTL_HOST_SIGRETURN] = XI_SYSENT(2, sce_xi_host_sigreturn),
	[XI_CTL_SIG_DELIVER] = XI_SYSENT(1, sce_xi_sig_deliver),
	[XI_CTL_QUERY_FETCH] = XI_SYSENT(1, xi_query_fetch),
	[XI_CTL_CHECKPOINT] = XI_SYSENT(0, sce_thread_context_checkpoint),
	[XI_CTL_LIFECYCLE_BEGIN] = XI_SYSENT(3, xi_lifecycle_ctl),
	[XI_CTL_LIFECYCLE_QUIESCE] = XI_SYSENT(3, xi_lifecycle_ctl),
	[XI_CTL_LIFECYCLE_ARM] = XI_SYSENT(3, xi_lifecycle_ctl),
	[XI_CTL_LIFECYCLE_FINISH] = XI_SYSENT(3, xi_lifecycle_ctl),
	[XI_CTL_LIFECYCLE_ABORT] = XI_SYSENT(3, xi_lifecycle_ctl),
	[XI_CTL_CHILD_CREATE] = XI_SYSENT(3, xi_child_create),
	[XI_CTL_CHILD_POLL] = XI_SYSENT(1, xi_child_poll),
	[XI_CTL_CHILD_MAP] = XI_SYSENT(2, xi_child_map),
	[XI_CTL_DYNLIB_RECORD] = XI_SYSENT(4, xi_dynlib_record)
};
static struct sysent xi_lifecycle_fork_sysent = XI_SYSENT(0, xi_lifecycle_native_fork);
static struct sysent xi_lifecycle_thr_sysent = XI_SYSENT(2, xi_lifecycle_native_thr_new);
#undef XI_SYSENT

static void
sce_xi_native_policy(struct thread *td)
{
	struct syscall_args *sa = &td->td_sa;
	struct sce_xi_native_decoded d;
	uint64_t args[NARGREGS];

	/* Native indirection was normalized by fetch. Only SYS_fork reaches this
	 * adapter; it consumes and revalidates the ticket under PROC_LOCK. */
	if (sa->code == SYS_fork) {
		sa->callp = &xi_lifecycle_fork_sysent;
		return;
	}
	if (sa->code == SYS_thr_new) {
		sa->callp = &xi_lifecycle_thr_sysent;
		return;
	}
	memcpy(args, sa->args, sizeof(args));
	d = sce_xi_native_decode(sa->code, args);
	switch (d.class) {
	case SCE_XI_PLACE:
		sa->args[0] = d.start;
		break;
	case SCE_XI_SIGNAL:
		sa->callp = sce_xi_native_signal(td, sa->code);
		/* The S2 signal skeleton returns NULL until W4 is integrated. */
		if (sa->callp == NULL)
			sa->callp = &xi_refusal_sysent[XI_REFUSE_NATIVE_SIG];
		break;
	case SCE_XI_NATIVE_REFUSED:
		sa->callp = &xi_refusal_sysent[d.reason];
		break;
	case SCE_XI_CHECK_VA:
	case SCE_XI_ALLOW:
		break;
	}
}

int
sce_xi_fetch_syscall_args(struct thread *td, struct sysent *table, u_int size,
    struct sysent *nosys)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct trapframe *tf = td->td_frame;
	struct syscall_args *sa = &td->td_sa;
	struct sce_xi_decoded d;
	struct xi_ctx image;
	uint64_t tag, end;
	bool has_ctx, witness_report;
	int reg, regcnt, error;

	/* Never write tf_rax: native host ERESTART repeats the tagged
	 * instruction. Dispatcher phase lives in kernel state, independently
	 * of this frame and td_sa, and is cleared before final user-return AST. */
	tag = (uint64_t)XI_HOST_NUMBER(tf) >> XI_TAG_SHIFT;
	has_ctx = false;
	if (tag == XI_TAG_GUEST ||
	    (tag == XI_TAG_CTL && ((uint32_t)XI_HOST_NUMBER(tf) == XI_CTL_RAISE_TRAP ||
	    (uint32_t)XI_HOST_NUMBER(tf) == XI_CTL_SIG_DELIVER ||
	    (uint32_t)XI_HOST_NUMBER(tf) == XI_CTL_QUERY_FETCH ||
	    (uint32_t)XI_HOST_NUMBER(tf) == XI_CTL_CHECKPOINT ||
	    (uint32_t)XI_HOST_NUMBER(tf) == XI_CTL_DYNLIB_RECORD)))
		has_ctx = sce_thread_xi_ctx(td) != 0;
	d = sce_xi_decode(XI_HOST_NUMBER(tf), sp->xi.registered, has_ctx, size);
	/* Packet A deliberately reserves but refuses these in its pure decoder.
	 * K supplies the registered/bootstrap policy; BEGIN still fails closed
	 * until notification admission is integrated. */
	if (tag == XI_TAG_CTL && (uint32_t)XI_HOST_NUMBER(tf) >= XI_CTL_LIFECYCLE_BEGIN &&
	    (uint32_t)XI_HOST_NUMBER(tf) <= XI_CTL_CHILD_MAP) {
		d.class = SCE_XI_CTL;
		d.reason = d.error = 0;
	}
	/* Observation (including fatal A1 diagnostics) inside a host callback is
	 * not a dispatcher boundary: it
	 * must not acknowledge pending admissions or suppress their exit hint. */
	witness_report = tag == XI_TAG_CTL &&
	    (uint32_t)XI_HOST_NUMBER(tf) == XI_CTL_REPORT &&
	    XI_HOST_ARGS(tf)[0] >= XI_REPORT_M3_RECOVERED &&
	    XI_HOST_ARGS(tf)[0] <= XI_REPORT_CHILD_FAILURE;
	if (!witness_report)
		sce_xi_signal_enter(td, tag == XI_TAG_GUEST ||
		    (tag == XI_TAG_CTL && (uint32_t)XI_HOST_NUMBER(tf) != XI_CTL_HOST_SIGRETURN &&
		    (uint32_t)XI_HOST_NUMBER(tf) != XI_CTL_QUERY_FETCH));
	sa->code = sa->original_code = d.code;
	/* MI tracing reads callp/args even when fetch returns an error. */
	sa->callp = nosys;
	bzero(sa->args, sizeof(sa->args));
	td->td_retval[0] = 0;
	td->td_retval[1] = XI_HOST_SECOND(tf);
	if (tag == XI_TAG_GUEST && sp->xi.registered && has_ctx) {
		error = sce_xi_snapshot(td, &image, XI_STATE_SYSCALL);
		if (error != 0)
			return (error);
		if (image.xc_rip < 2 || image.xc_gpr[0] != d.code ||
		    image.xc_gpr[1] != image.xc_gpr[10] ||
		    image.xc_gpr[11] != image.xc_rflags)
			return (EINVAL);
		error = sce_thread_xi_enter(td, &image);
		if (error != 0)
			return (error);
		sce_thread_xi_dynlib_begin(td, sp->xi_image_epoch, d.code);
	}
	reg = 0;
#if defined(SCE_HOST_ARM64)
	regcnt = 8; /* native ARM libc uses x0..x7, no stack arguments */
#else
	regcnt = NARGREGS;
#endif
	switch (d.class) {
	case SCE_XI_GUEST:
		sa->callp = table[d.code].sy_narg > NARGREGS ?
		    &xi_refusal_sysent[XI_REFUSE_NARG] : &table[d.code];
		if (sa->callp == &table[d.code] && d.code == 59)
			sa->callp = &xi_exec_sysent;
		if (sa->callp == &table[d.code] && d.code == 75) {
			end = (uint64_t)XI_HOST_ARGS(tf)[0] + (uint64_t)XI_HOST_ARGS(tf)[1];
			if (end < (uint64_t)XI_HOST_ARGS(tf)[0] || round_page(end) < end ||
			    sce_xi_va_conflict(trunc_page((uint64_t)XI_HOST_ARGS(tf)[0]),
			    round_page(end)))
				sa->callp = &xi_refusal_sysent[XI_REFUSE_GUEST_VA];
		}
		break;
	case SCE_XI_NOSYS:
		sa->callp = nosys;
		break;
	case SCE_XI_CTL:
		sa->callp = &xi_ctl_sysent[d.code];
		break;
	case SCE_XI_NATIVE_INDIRECT:
		sa->code = (u_int)XI_HOST_ARGS(tf)[0];
		reg = 1;
		regcnt--;
		/* FALLTHROUGH */
	case SCE_XI_NATIVE:
		sa->callp = sa->code < SYS_MAXSYSCALL ?
		    &sysent[sa->code] : &nosys_sysent;
		break;
	case SCE_XI_REFUSED:
		sa->callp = &xi_refusal_sysent[d.reason];
		break;
	}
	KASSERT(sa->callp->sy_narg <= nitems(sa->args),
	    ("Too many XI syscall arguments"));
	bzero(sa->args, sizeof(sa->args));
	memcpy(sa->args, XI_HOST_ARGS(tf) + reg, regcnt * sizeof(sa->args[0]));
	if (d.class == SCE_XI_NATIVE || d.class == SCE_XI_NATIVE_INDIRECT) {
		if (sa->callp->sy_narg > regcnt) {
#if defined(SCE_HOST_ARM64)
			return (sce_xi_refused(td, ENOSYS, XI_REFUSE_NARG));
#else
			error = copyin((void *)(tf->tf_rsp + sizeof(register_t)),
			    &sa->args[regcnt],
			    (sa->callp->sy_narg - regcnt) * sizeof(sa->args[0]));
			if (error != 0)
				return (error);
#endif
		}
		sce_xi_native_policy(td);
	}
	td->td_retval[0] = 0;
	td->td_retval[1] = tag == XI_TAG_GUEST && sp->xi.registered && has_ctx ?
	    image.xc_gpr[2] : (tag == XI_TAG_CTL ? 0 : XI_HOST_SECOND(tf));
	return (0);
}

/* Focused kernel adapter shares the publication helpers above. */
#include <compat/sce/sce_xi_lifecycle.c>

#include <compat/sce/sce_xi_shared.c>
