/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * In-kernel dynamic linking for Sony images (chapter 04, ADR-004).
 *
 * S04 PROTOTYPE. Loads an executable (ET_SCE_EXEC/ET_SCE_EXEC_ASLR) or a
 * module (ET_SCE_DYNAMIC) into the current process, keeps a table of loaded
 * objects in sce_aspace (owned through p_emuldata), resolves symbols by NID
 * ("NID#lib#module", ids in the NID base64 alphabet) and applies relocations.
 * Written from the image format as orbsdk's orbis-elf produces it (doc-18,
 * doc-22) and the facts in
 * docs/architecture/04-loader-dynlib.md; no Sony code.
 *
 * Not done (sized in docs/research/s04-*.md): physical unload/quiescence,
 * DT_SCE_HASH lookups (linear scan here), dynamic TLS for later modules,
 * mapping file pages copy-on-write instead of copying, RELRO re-protection
 * after late binding, every relocation type a real module carries.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/event.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/ptrace.h>
#include <sys/refcount.h>
#include <sys/resourcevar.h>
#include <sys/sx.h>
#include <sys/syscallsubr.h>
#include <sys/syslog.h>
#include <sys/ucred.h>
#include <sys/vnode.h>
#include <sys/elf64.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>

#include <crypto/sha1.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_budget.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_xi.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/sce/sce_scanin.h>
#include <compat/sce/sce_hid.h>
#include <compat/sce/sce_ipmi.h>
#include <compat/sce/sce_evf.h>
#include <compat/sce/sce_sema.h>
#include <compat/sce/sce_image.h>
#include <compat/sce/sce_format.h>

MALLOC_DEFINE(M_SCE_DYNLIB, "sce_dynlib", "Sony dynamic linker");

/* Bound both input reads and escaped output; never split an escape. */
static void
sce_dynlib_log_escape(char *dst, size_t size, const char *src, size_t limit)
{
	static const char hex[] = "0123456789abcdef";
	size_t i, n;
	unsigned char c;

	for (i = n = 0; i < limit && src[i] != '\0'; i++) {
		c = (unsigned char)src[i];
		if (c < 0x20 || c == 0x7f) {
			if (size - n <= 4)
				break;
			dst[n++] = '\\';
			dst[n++] = 'x';
			dst[n++] = hex[c >> 4];
			dst[n++] = hex[c & 0xf];
		} else {
			if (size - n <= 1)
				break;
			dst[n++] = c;
		}
	}
	dst[n] = '\0';
}

void
sce_dynlib_escape(char *dst, size_t size, const char *src, size_t limit)
{
 sce_dynlib_log_escape(dst, size, src, limit);
}

static struct mtx sce_refused_mtx;
MTX_SYSINIT(sce_refused_mtx, &sce_refused_mtx, "sce dynlib refusal rate", MTX_DEF);

/* Why an image was refused, for the log (rate-limited on its own). */
void
sce_dynlib_refused(struct thread *td, const char *path, const char *why)
{
	static struct timeval last;
	static int curpps;
	char comm[4 * MAXCOMLEN + 1], name[128], reason[128];
	bool allowed;

	mtx_lock(&sce_refused_mtx);
	allowed = ppsratecheck(&last, &curpps, 50);
	mtx_unlock(&sce_refused_mtx);
	if (!allowed)
		return;
	sce_dynlib_log_escape(comm, sizeof(comm), td->td_proc->p_comm, MAXCOMLEN);
	sce_dynlib_log_escape(name, sizeof(name), path, sizeof(name) - 1);
	sce_dynlib_log_escape(reason, sizeof(reason), why, sizeof(reason) - 1);
	log(LOG_WARNING, "sce: pid %d (%s): dynlib: refused %s: %s\n",
	    td->td_proc->p_pid, comm, name, reason);
}

/* Per discovery attempt; a rolled-back 594 may log again when retried. */
void
sce_dynlib_missing(struct thread *td, const char *module, const char *file)
{
	char importer[128], name[4 * SCE_DYNLIB_NAME_MAX + 1];

	sce_dynlib_log_escape(importer, sizeof(importer), module,
	    SCE_DYNLIB_NAME_MAX);
	sce_dynlib_log_escape(name, sizeof(name), file, SCE_DYNLIB_NAME_MAX);
	log(LOG_WARNING, "sce: pid %d: dynlib missing-module: %s needs %s\n",
	    td->td_proc->p_pid, importer, name);
}

/* The caller records delivery under the address-space lock. */
void
sce_dynlib_unresolved_provider(struct thread *td, const char *module,
    const char *provider)
{
	char importer[128], name[4 * SCE_DYNLIB_NAME_MAX + 1];

	sce_dynlib_log_escape(importer, sizeof(importer), module,
	    SCE_DYNLIB_NAME_MAX);
	sce_dynlib_log_escape(name, sizeof(name), provider, SCE_DYNLIB_NAME_MAX);
	log(LOG_WARNING, "sce: pid %d: dynlib unresolved-provider: %s needs %s\n",
	    td->td_proc->p_pid, importer, name);
}

/* Load address of a position-independent executable (assumed: the
 * console's ASLR-off base for eboots is not measured here). */
#define	SCE_EXEC_BASE		0x400000UL
/* Where modules are placed (a hint; the map picks free space). */
#define	SCE_MODULE_HINT		0x800000000UL

/* --- process and address-space state ----------------------------------- */

/* One owner for image metadata on preview, rollback, exec and final exit. */
void
sce_dynlib_obj_free(struct sce_obj *obj)
{
	if (obj == NULL)
		return;
	free(obj->plt_rela, M_SCE_DYNLIB);
	free(obj->plt_cont, M_SCE_DYNLIB);
	free(obj->plt_compact, M_SCE_DYNLIB);
	free(obj->lazy_miss_logged, M_SCE_DYNLIB);
	free(obj->dynlib, M_SCE_DYNLIB);
	free(obj, M_SCE_DYNLIB);
}

struct sce_aspace *
sce_aspace_alloc(void)
{
	struct sce_aspace *sa;

	sa = malloc(sizeof(*sa), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	sx_init(&sa->lock, "sce_aspace");
	refcount_init(&sa->refs, 1);
	TAILQ_INIT(&sa->objs);
	TAILQ_INIT(&sa->mmap_attrs);
	sce_dmem_init(sa);
	sa->next_handle = 1;
	sa->next_tls_index = 1;
	sa->static_tls_align = 16;
	return (sa);
}

void
sce_aspace_hold(struct sce_aspace *sa)
{
	refcount_acquire(&sa->refs);
}

void
sce_aspace_release(struct sce_aspace *sa)
{
	struct sce_obj *obj;
	struct sce_mmap_attr *attr;

	if (!refcount_release(&sa->refs))
		return;
	sce_dmem_destroy(sa);
	/* No VM unmapping here: the vmspace has its own lifetime. */
	sce_dynlib_obj_free(sa->static_exec);
	while ((obj = TAILQ_FIRST(&sa->objs)) != NULL) {
		TAILQ_REMOVE(&sa->objs, obj, link);
		sce_dynlib_obj_free(obj);
	}
	while ((attr = TAILQ_FIRST(&sa->mmap_attrs)) != NULL) {
		TAILQ_REMOVE(&sa->mmap_attrs, attr, link);
		free(attr, M_SCE_DYNLIB);
	}
	sx_destroy(&sa->lock);
	free(sa, M_SCE_DYNLIB);
}

struct sce_proc *
sce_proc_alloc(struct sce_aspace *sa)
{
	struct sce_proc *sp;

	sp = malloc(sizeof(*sp), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	sx_init(&sp->lock, "sce_dynlib");
	sp->aspace = sa;
	sp->dmem_identity = sce_dmem_identity();
	if (sa != NULL)
		sce_dmem_attach(sp);
	sp->title = true; /* No broker authority before trusted exec policy. */
	knlist_init_mtx(&sp->events, NULL);
	sce_namedobj_init(&sp->namedobjs);
	refcount_init(&sp->refs, 1);
	return (sp);
}

/*
 * The state of a process running the Sony sysvec (see the ownership rule in
 * sce_dynlib.h). Only Sony syscalls and paths that checked the sysvec of the
 * current process reach this; for them a NULL pointer is ours to fill.
 */
struct sce_proc *
sce_proc_get(struct proc *p)
{
	struct sce_proc *sp, *old;

	KASSERT(sce_is_sony_sysvec(p->p_sysent),
	    ("sce_proc_get: process %p does not run the Sony sysvec", p));
	sp = p->p_emuldata;
	if (sp != NULL)
		return (sp);
	/* Lazy state starts empty. imgact_sce transfers launch appinfo across
	 * Sony exec separately; it also sets the new image's authinfo. */
	sp = sce_proc_alloc(sce_aspace_alloc());
	PROC_LOCK(p);
	old = p->p_emuldata;
	if (old == NULL)
		p->p_emuldata = sp;
	PROC_UNLOCK(p);
	if (old != NULL) {
		sce_proc_release(sp);
		return (old);
	}
	return (sp);
}

/*
 * Install fresh state for the Sony image being activated (imgact_sce, after
 * exec_new_vmspace, while p_sysent is still the previous image's sysvec).
 * Ownership is decided by that previous sysvec, never by a NULL test:
 *  - Sony: the pointer is ours. sv_onexec_old (orbis_onexec_old) has already
 *    detached it; sce_proc_free() is a no-op then and keeps this path free
 *    of leaks even if it had not.
 *  - Any other FreeBSD-ABI sysvec: the pointer is not state of any ABI; it
 *    holds whatever the proc_zone item last held (proc_init and fork1 leave
 *    p_emuldata alone). Overwrite it; never read, free or adopt it.
 * imgact_sce refuses other ABIs (Linux) before this point: their state lives
 * in p_emuldata across the exec and their own code frees it afterwards.
 * Single-threaded (exec), so no Sony syscall of this process runs meanwhile;
 * other readers use sce_proc_hold(), which sees the old sysvec and returns
 * NULL until imgact_sce switches p_sysent.
 */
struct sce_proc *
sce_proc_exec(struct proc *p)
{
	struct sce_proc *sp;

	if (sce_is_sony_sysvec(p->p_sysent))
		sce_proc_free(p);
	sp = sce_proc_alloc(sce_aspace_alloc());
	PROC_LOCK(p);
	p->p_emuldata = sp;
	PROC_UNLOCK(p);
	return (sp);
}

/* Explicit launch identity, captured before the old sysvec's exec hook.
 * sce_proc_hold checks ownership before touching p_emuldata (ADR-013).
 * Native exec has no transfer path and therefore drops the word. */
void
sce_sandbox_exec_word(struct proc *p, char *word)
{
	struct sce_proc *sp;

	memset(word, 0, SCE_SANDBOX_WORD_LEN + 1);
	PROC_LOCK(p);
	sp = sce_proc_hold(p);
	PROC_UNLOCK(p);
	if (sp != NULL) {
		sx_slock(&sp->lock);
		memcpy(word, sp->sandbox_word, sizeof(sp->sandbox_word));
		sx_sunlock(&sp->lock);
		sce_proc_release(sp);
	}
}

/* SysCore sets the child's record before releasing it to exec (11.00
 * +0x17234). Capture before sv_onexec_old detaches the old image. Native
 * or foreign p_emuldata is never inspected; a native launch starts empty. */
void
sce_appinfo_exec_copy(struct proc *p, uint8_t *info)
{
	struct sce_proc *sp;

	memset(info, 0, SCE_APPINFO_SIZE);
	PROC_LOCK(p);
	sp = sce_proc_hold(p);
	PROC_UNLOCK(p);
	if (sp != NULL) {
		sx_slock(&sp->lock);
		memcpy(info, sp->appinfo, SCE_APPINFO_SIZE);
		sx_sunlock(&sp->lock);
		sce_proc_release(sp);
	}
}

/*
 * Readers outside the process (kern.sce.dynlib_maps) take a reference under
 * the proc lock, so that exec or exit cannot free the detached sce_proc or
 * its owned sce_aspace under them. A process that does not run the Sony
 * sysvec has no Sony state, whatever its p_emuldata holds.
 */
struct sce_proc *
sce_proc_hold(struct proc *p)
{
	struct sce_proc *sp;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (!sce_is_sony_sysvec(p->p_sysent))
		return (NULL);
	sp = p->p_emuldata;
	if (sp != NULL)
		refcount_acquire(&sp->refs);
	return (sp);
}

void
sce_proc_release(struct sce_proc *sp)
{
	if (!refcount_release(&sp->refs))
		return;
	sce_budget_drop(sp->budget);
	/* Also covers unpublished state discarded by lazy initialization. */
	sce_dmem_detach(sp);
	sce_aspace_release(sp->aspace);
	sce_namedobj_destroy(&sp->namedobjs);
	knlist_destroy(&sp->events);
	sx_destroy(&sp->lock);
	free(sp, M_SCE_DYNLIB);
}

/*
 * Detach process state (exec of a new image, exit); drop its owning ref.
 * Only where the pointer is known to be ours: the Sony sysvec's exit and
 * exec hooks, and imgact_sce's error path after sce_proc_exec().
 */
void
sce_proc_free(struct proc *p)
{
	struct sce_proc *sp;
	struct sce_ipmi_owner *ipmi;
	struct sce_evf_owner *evf;
	struct sce_sema_owner *sema;

	PROC_LOCK(p);
	sp = p->p_emuldata;
	if (sp != NULL)
		sce_mdbg_detach(p, sp);
	p->p_emuldata = NULL;
	PROC_UNLOCK(p);
	if (sp == NULL)
		return;
	/* Retire GPU admission and drain retained workers/callbacks before VM
	 * and event authority can be dismantled or reused by a new image. */
	orbis_gc_detach(sp);
	sce_dmem_detach(sp);
	sx_xlock(&sp->lock);
	evf = sp->evf;
	sp->evf = NULL;
	sema = sp->sema;
	sp->sema = NULL;
	ipmi = sp->ipmi;
	sp->ipmi = NULL;
	sx_xunlock(&sp->lock);
	sce_evf_detach(evf);
	sce_sema_detach(sema);
	sce_ipmi_detach(ipmi);
	sce_scanin_detach(sp);
	sce_hid_detach(sp);
	/* Knotes still on a kqueue are detached and go away with it. */
	knlist_clear(&sp->events, 0);
	sce_proc_release(sp);
}

struct sce_obj *
sce_dynlib_find_handle(struct sce_proc *sp, int handle)
{
	struct sce_obj *obj;

	TAILQ_FOREACH(obj, &sp->aspace->objs, link)
		if (obj->handle == handle && !obj->unloaded)
			return (obj);
	return (NULL);
}

/* --- NID ---------------------------------------------------------------- */

static const char sce_nid_alphabet[] =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-";
static const uint8_t sce_nid_suffix[16] = {
	0x51, 0x8d, 0x64, 0xa6, 0x35, 0xde, 0xd8, 0xc1,
	0xe6, 0xb0, 0x39, 0xb1, 0xc3, 0xe5, 0x52, 0x30,
};

/* First 8 bytes of SHA-1(name || suffix), little-endian, 11 characters
 * (chapter 04; orbsdk tools/nids/nid.py). */
void
sce_nid(const char *name, char out[12])
{
	SHA1_CTX ctx;
	uint8_t digest[SHA1_RESULTLEN];
	uint64_t v;
	int i;

	SHA1Init(&ctx);
	SHA1Update(&ctx, name, strlen(name));
	SHA1Update(&ctx, sce_nid_suffix, sizeof(sce_nid_suffix));
	SHA1Final(digest, &ctx);
	v = 0;
	for (i = 7; i >= 0; i--)
		v = (v << 8) | digest[i];
	for (i = 0; i < 10; i++)
		out[i] = sce_nid_alphabet[(v >> (58 - 6 * i)) & 0x3f];
	out[10] = sce_nid_alphabet[(v & 0xf) << 2];
	out[11] = '\0';
}

/* Decode a library or module id written in the NID alphabet. */
static int
sce_decode_id(const char *s, size_t len, int *idp)
{
	const char *c;
	size_t i;
	int v;

	if (len == 0 || len > 3)
		return (EINVAL);
	v = 0;
	for (i = 0; i < len; i++) {
		c = strchr(sce_nid_alphabet, s[i]);
		if (c == NULL || s[i] == '\0')
			return (EINVAL);
		v = v * 64 + (int)(c - sce_nid_alphabet);
	}
	*idp = v;
	return (0);
}

/* "NID#lib#module" -> nid (11 chars), lib id, module id. */
static int
sce_parse_symname(const char *name, char nid[12], int *libid, int *modid)
{
	const char *h1, *h2;

	h1 = strchr(name, '#');
	if (h1 == NULL || h1 - name != 11)
		return (EINVAL);
	h2 = strchr(h1 + 1, '#');
	if (h2 == NULL)
		return (EINVAL);
	memcpy(nid, name, 11);
	nid[11] = '\0';
	if (sce_decode_id(h1 + 1, h2 - h1 - 1, libid) != 0 ||
	    sce_decode_id(h2 + 1, strlen(h2 + 1), modid) != 0)
		return (EINVAL);
	return (0);
}

/* --- reading the image ---------------------------------------------------- */

static const char *
sce_str(struct sce_obj *obj, uint64_t off)
{
	if (obj->strtab == NULL || off >= obj->strsz)
		return (NULL);
	if (memchr(obj->strtab + off, '\0', obj->strsz - off) == NULL)
		return (NULL);
	return (obj->strtab + off);
}

/* A pointer to [off, off+len) of the dynlib copy, or NULL. */
static const void *
sce_dyn_at(struct sce_obj *obj, uint64_t off, uint64_t len)
{
	if (off > obj->dynlib_size || len > obj->dynlib_size - off)
		return (NULL);
	return (obj->dynlib + off);
}

static void
sce_libref(struct sce_obj *obj, uint64_t val, struct sce_libref *ref)
{
	ref->name = sce_str(obj, val & 0xffffffff);
	ref->id = (val >> 48) & 0xffff;
	ref->version = (val >> 32) & 0xffff;
}

/* File-only tables for either format; the caller owns both allocations. */
static int
sce_read_dynamic(struct thread *td, const struct sce_image *image,
    struct sce_obj *obj, Elf64_Dyn **dynp, size_t *ndynp,
    const char **whyp)
{
	const Elf64_Phdr *ph;
	int error, i;

	obj->prospero = image->prospero;
	for (i = 0; i < image->ehdr.e_phnum; i++) {
		ph = &image->phdr[i];
		if (ph->p_type == PT_DYNAMIC) {
			if (*dynp != NULL || ph->p_filesz > SCE_DYNLIB_MAX_DYNAMIC) {
				*whyp = "a second PT_DYNAMIC, or one above 16 KiB";
				return (ENOEXEC);
			}
			*ndynp = ph->p_filesz / sizeof(**dynp);
			*dynp = malloc(ph->p_filesz, M_SCE_DYNLIB, M_WAITOK);
			error = sce_image_read(td, image, ph->p_offset, *dynp,
			    ph->p_filesz, UIO_SYSSPACE);
		} else if ((!image->prospero && ph->p_type == PT_SCE_DYNLIBDATA) ||
		    (image->prospero && ph->p_type == PT_LOAD &&
		    (ph->p_flags & (PF_R | PF_W | PF_X)) == 0)) {
			if (obj->dynlib != NULL ||
			    ph->p_filesz > SCE_DYNLIB_MAX_DYNDATA) {
				*whyp = "a second PT_SCE_DYNLIBDATA, or one above 16 MiB";
				return (ENOEXEC);
			}
			obj->dynlib_size = ph->p_filesz;
			obj->dynlib_vaddr = image->prospero ? ph->p_vaddr : 0;
			obj->dynlib = malloc(ph->p_filesz, M_SCE_DYNLIB, M_WAITOK);
			error = sce_image_read(td, image, ph->p_offset, obj->dynlib,
			    ph->p_filesz, UIO_SYSSPACE);
		} else {
			continue;
		}
		if (error != 0)
			return (error);
	}
	return (0);
}

/* NULL when the tables are usable, otherwise why they are not. */
static const char *
sce_parse_dynamic(struct sce_obj *obj, const Elf64_Dyn *dyn, size_t ndyn)
{
	uint64_t strtab = 0, strsz = 0, symtab = 0, symsz = 0, rela = 0;
	uint64_t relasz = 0, jmprel = 0, jmprelsz = 0;
	bool have_init = false, have_fini = false;
	uint64_t init = 0, fini = 0;
	size_t i;

	/* Tables first: names need the strtab. */
	for (i = 0; i < ndyn && dyn[i].d_tag != DT_NULL; i++) {
		switch (sce_format_tag(obj->prospero, dyn[i].d_tag)) {
		case DT_SCE_STRTAB: strtab = dyn[i].d_un.d_val; break;
		case DT_SCE_STRSZ: strsz = dyn[i].d_un.d_val; break;
		case DT_SCE_SYMTAB: symtab = dyn[i].d_un.d_val; break;
		case DT_SCE_SYMTABSZ: symsz = dyn[i].d_un.d_val; break;
		case DT_SCE_RELA: rela = dyn[i].d_un.d_val; break;
		case DT_SCE_RELASZ: relasz = dyn[i].d_un.d_val; break;
		case DT_SCE_JMPREL: jmprel = dyn[i].d_un.d_val; break;
		case DT_SCE_PLTRELSZ: jmprelsz = dyn[i].d_un.d_val; break;
		case DT_SCE_PLTGOT:
			if (dyn[i].d_un.d_val > VM_MAXUSER_ADDRESS - obj->base)
				return ("PLTGOT address overflow");
			obj->pltgot = obj->base + dyn[i].d_un.d_val;
			break;
		case DT_INIT: have_init = true; init = dyn[i].d_un.d_ptr; break;
		case DT_FINI: have_fini = true; fini = dyn[i].d_un.d_ptr; break;
		case DT_SCE_SYMENT:
			if (dyn[i].d_un.d_val != sizeof(Elf64_Sym))
				return ("DT_SCE_SYMENT is not sizeof(Elf64_Sym)");
			break;
		case DT_SCE_RELAENT:
			if (dyn[i].d_un.d_val != sizeof(Elf64_Rela))
				return ("DT_SCE_RELAENT is not sizeof(Elf64_Rela)");
			break;
		}
	}
	if (obj->prospero) {
		if (i == ndyn)
			return ("unterminated Prospero dynamic table");
		if (strsz == 0 || strtab < obj->dynlib_vaddr ||
		    (symsz != 0 && symtab < obj->dynlib_vaddr) ||
		    (relasz != 0 && rela < obj->dynlib_vaddr) ||
		    (jmprelsz != 0 && jmprel < obj->dynlib_vaddr) ||
		    symsz % sizeof(Elf64_Sym) != 0 ||
		    relasz % sizeof(Elf64_Rela) != 0 ||
		    jmprelsz % sizeof(Elf64_Rela) != 0)
			return ("invalid Prospero table address or size");
		strtab -= obj->dynlib_vaddr;
		symtab = symsz != 0 ? symtab - obj->dynlib_vaddr : 0;
		rela = relasz != 0 ? rela - obj->dynlib_vaddr : 0;
		jmprel = jmprelsz != 0 ? jmprel - obj->dynlib_vaddr : 0;
		/* Kernel allocations are aligned; VA deltas must preserve that. */
		if ((symsz != 0 && symtab % _Alignof(Elf64_Sym) != 0) ||
		    (relasz != 0 && rela % _Alignof(Elf64_Rela) != 0) ||
		    (jmprelsz != 0 && jmprel % _Alignof(Elf64_Rela) != 0))
			return ("unaligned Prospero table");
	}
	obj->strtab = sce_dyn_at(obj, strtab, strsz);
	obj->strsz = strsz;
	obj->symtab = sce_dyn_at(obj, symtab, symsz);
	obj->nsyms = symsz / sizeof(Elf64_Sym);
	obj->rela = sce_dyn_at(obj, rela, relasz);
	obj->nrela = relasz / sizeof(Elf64_Rela);
	obj->jmprel = sce_dyn_at(obj, jmprel, jmprelsz);
	obj->njmprel = jmprelsz / sizeof(Elf64_Rela);
	if (obj->strtab == NULL || (symsz != 0 && obj->symtab == NULL) ||
	    (relasz != 0 && obj->rela == NULL) ||
	    (jmprelsz != 0 && obj->jmprel == NULL))
		return ("a table outside PT_SCE_DYNLIBDATA");
	/*
	 * Symbol lookup is a linear scan per relocation (DT_SCE_HASH is M2),
	 * run under the table's exclusive lock: bound both factors by what
	 * the console's modules carry, with headroom.
	 */
	if (obj->nsyms > SCE_DYNLIB_MAX_SYMS || obj->nrela > SCE_DYNLIB_MAX_RELA ||
	    obj->njmprel > SCE_DYNLIB_MAX_JMPREL)
		return ("more symbols or relocations than the limits");
	obj->init = have_init ? obj->base + init : 0;
	obj->fini = have_fini ? obj->base + fini : 0;

	for (i = 0; i < ndyn && dyn[i].d_tag != DT_NULL; i++) {
		struct sce_libref *ref = NULL;
		const void *fingerprint;

		switch (sce_format_tag(obj->prospero, dyn[i].d_tag)) {
		case DT_NEEDED:
			if (obj->nneeded_files == SCE_DYNLIB_MAX_LIBS)
				return ("too many DT_NEEDED filenames");
			obj->needed_files[obj->nneeded_files] =
			    sce_str(obj, dyn[i].d_un.d_val);
			if (obj->needed_files[obj->nneeded_files] == NULL)
				return ("a DT_NEEDED filename outside the string table");
			obj->nneeded_files++;
			break;
		case DT_SCE_FINGERPRINT:
			/*
			 * ASSUMED mapping to 593; m2-module-info.md. Bound the
			 * whole array, including when the tag's offset is 0.
			 */
			fingerprint = sce_dyn_at(obj, dyn[i].d_un.d_val,
			    sizeof(obj->fingerprint));
			if (fingerprint == NULL)
				return ("fingerprint outside PT_SCE_DYNLIBDATA");
			memcpy(obj->fingerprint, fingerprint,
			    sizeof(obj->fingerprint));
			break;
		case DT_SCE_MODULE_INFO:
			ref = &obj->module;
			break;
		case DT_SCE_NEEDED_MODULE:
			if (obj->nneeded == SCE_DYNLIB_MAX_LIBS)
				return ("too many needed module names");
			ref = &obj->needed[obj->nneeded++];
			break;
		case DT_SCE_EXPORT_LIB:
			if (obj->nexports == SCE_DYNLIB_MAX_LIBS)
				return ("too many export library names");
			ref = &obj->exports[obj->nexports++];
			break;
		case DT_SCE_IMPORT_LIB:
			if (obj->nimports == SCE_DYNLIB_MAX_LIBS)
				return ("too many import library names");
			ref = &obj->imports[obj->nimports++];
			break;
		}
		if (ref == NULL)
			continue;
		sce_libref(obj, dyn[i].d_un.d_val, ref);
		if (ref->name == NULL)
			return ("a library or module name outside the string table");
	}
	if (obj->module.name == NULL)
		return ("no DT_SCE_MODULE_INFO");
	return (NULL);
}

static vm_prot_t
sce_prot(uint32_t flags)
{
	vm_prot_t prot = 0;

	if (flags & PF_R)
		prot |= VM_PROT_READ;
	if (flags & PF_W)
		prot |= VM_PROT_WRITE;
	if (flags & PF_X)
		prot |= VM_PROT_EXECUTE;
	return (prot);
}

static bool
sce_is_mapped(bool prospero, const Elf64_Phdr *ph)
{
	return (sce_format_mapped(prospero, ph));
}

/* Whether [vaddr, vaddr + len) lies inside [lo, hi), without overflow. */
static bool
sce_in_span(vm_offset_t lo, vm_offset_t hi, uint64_t vaddr, uint64_t len)
{
	return (vaddr >= lo && vaddr <= hi && len <= hi - vaddr);
}

/* Metadata-only identity check for DATA-provider aliases. Reuse the same
 * bounded image view and dynamic parser as mapping; no guest VM reservation,
 * module-list publication or initializer is performed by this preview. The
 * caller retains the vnode lock/text reference through the eventual load. */
int
sce_dynlib_vnode_matches(struct thread *td, struct vnode *vp, const char *name)
{
 struct sce_image *image;
 struct sce_obj *obj;
 Elf64_Dyn *dyn = NULL;
 size_t ndyn = 0;
 const char *why = NULL;
 int error;
 image = malloc(sizeof(*image), M_TEMP, M_WAITOK);
 obj = malloc(sizeof(*obj), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
 error = sce_image_open(td, vp, image);
 if (error != 0) goto out;
 if (image->ehdr.e_type != ET_SCE_DYNAMIC) { error = ENOEXEC; goto out; }
 error = sce_read_dynamic(td, image, obj, &dyn, &ndyn, &why);
 if (error != 0) goto out;
 if (dyn == NULL || obj->dynlib == NULL || sce_parse_dynamic(obj, dyn, ndyn) != NULL)
  error = ENOEXEC;
 else
  error = strcmp(obj->module.name, name) == 0 ? 0 : ENOENT;
out:
 free(dyn, M_SCE_DYNLIB);
 sce_dynlib_obj_free(obj);
 free(image, M_TEMP);
 return (error);
}

/* READ 11.00 userspace: version 1, DW_EH_PE_pcrel | sdata4 header.
 * Decode from our file snapshot, never from a mutable userspace pointer.
 * Unsupported/malformed headers retain the previous unknown (zero) answer. */
static vm_offset_t
sce_dynlib_eh_frame(const struct sce_obj *obj, const uint8_t header[8])
{
	int32_t displacement;
	int64_t address;
	int i;

	if (obj->eh_frame_hdr_size < 8 || header[0] != 1 || header[1] != 0x1b)
		return (0);
	memcpy(&displacement, header + 4, sizeof(displacement));
	address = (int64_t)obj->eh_frame_hdr + 4 + displacement;
	if (address < 0)
		return (0);
	for (i = 0; i < obj->nsegs; i++) {
		if ((uint64_t)address >= obj->segs[i].addr &&
		    (uint64_t)address - obj->segs[i].addr < obj->segs[i].size)
			return ((vm_offset_t)address);
	}
	return (0);
}

/*
 * Load one image into the current process. vp is locked by the caller.
 * Every offset and size in the image is checked against the file and the
 * segments before it is used: a Sony image is untrusted input.
 * Pages are anonymous and filled from the file (the prototype does not
 * share file pages); final protections are set before return, and
 * relocation writes go through proc_writemem() so they work on read-only
 * pages, including late binding of an already running image.
 */
int
sce_dynlib_load(struct thread *td, struct sce_proc *sp, struct vnode *vp,
    const char *path, enum sce_exec_role role, struct sce_obj **objp)
{
	struct proc *p = td->td_proc;
	vm_map_t map = &p->p_vmspace->vm_map;
	Elf64_Ehdr ehdr;
	Elf64_Phdr *phdr;
	const Elf64_Phdr *text;
	struct sce_image *image;
	Elf64_Dyn *dyn = NULL;
	struct sce_obj *obj = NULL, *existing;
	vm_offset_t lo, hi, addr, s, e;
	size_t ndyn = 0;
	const char *why = NULL;
	int error, i, j, rv, nobjs;
	bool have_tls;
	bool is_exec = role == SCE_ROLE_EXEC;
	uint8_t eh_frame_header[8] = {0};

	image = malloc(sizeof(*image), M_TEMP, M_WAITOK);
	error = sce_image_open(td, vp, image);
	if (error != 0)
		goto out;
	ehdr = image->ehdr;
	phdr = image->phdr;
	text = sce_image_text(image);
	if (is_exec ? !sce_image_exec(image) : ehdr.e_type != ET_SCE_DYNAMIC) {
		why = is_exec ? "not a Sony executable" : "not a Sony module";
		error = ENOEXEC;
		goto out;
	}
	/* Static startup has no runtime loader. Do not turn a later 594 into
	 * an implicit dynamic exec or destroy its separate mapping on rollback. */
	if (sp->aspace->static_exec != NULL) {
		why = "static executable has no dynamic loader";
		error = ENOEXEC;
		goto out;
	}
	if (role != SCE_ROLE_MODULE && sce_dynlib_find_handle(sp,
	    is_exec ? SCE_DYNLIB_HANDLE_EXEC : SCE_DYNLIB_HANDLE_LIBKERNEL) != NULL) {
		why = "duplicate exec role";
		error = ENOEXEC;
		goto out;
	}

	nobjs = 0;
	TAILQ_FOREACH(obj, &sp->aspace->objs, link)
		nobjs++;
	obj = NULL;
	if (nobjs >= SCE_DYNLIB_MAX_OBJS ||
	    (!is_exec && role != SCE_ROLE_LIBKERNEL &&
	    sp->aspace->next_handle == INT_MAX)) {
		error = ENOMEM;
		goto out;
	}

	/* The span every mapped segment fits in. */
	lo = ~(vm_offset_t)0;
	hi = 0;
	for (i = 0; i < ehdr.e_phnum; i++) {
		if (!sce_is_mapped(image->prospero, &phdr[i]))
			continue;
		/* Before the empty-segment skip: the fill below reads p_filesz. */
		if (phdr[i].p_filesz > phdr[i].p_memsz) {
			why = "a segment with p_filesz above p_memsz";
			error = ENOEXEC;
			goto out;
		}
		if (phdr[i].p_memsz == 0)
			continue;
		/*
		 * Whole Sony pages (16 KiB, S07): every PT_LOAD and
		 * PT_SCE_RELRO of the console's modules starts on one in
		 * memory and in the file, and none shares one with another
		 * (READ, 413 modules); the console refuses others (ASSUMED
		 * from its loader's "not page aligned" message). A later
		 * munmap or mprotect of the image then works on the same
		 * granule as the console's.
		 */
		if ((phdr[i].p_vaddr & SCE_PAGE_MASK) != 0 ||
		    (phdr[i].p_offset & SCE_PAGE_MASK) != 0) {
			why = "a segment not on a 16 KiB page";
			error = ENOEXEC;
			goto out;
		}
		if (phdr[i].p_vaddr > VM_MAXUSER_ADDRESS ||
		    phdr[i].p_memsz > VM_MAXUSER_ADDRESS - phdr[i].p_vaddr) {
			why = "a segment beyond the user address space";
			error = ENOEXEC;
			goto out;
		}
		s = phdr[i].p_vaddr;
		e = roundup2(phdr[i].p_vaddr + phdr[i].p_memsz, SCE_PAGE_SIZE);
		for (j = 0; j < i; j++) {
			if (!sce_is_mapped(image->prospero, &phdr[j]) ||
			    phdr[j].p_memsz == 0)
				continue;
			if (s < roundup2(phdr[j].p_vaddr + phdr[j].p_memsz,
			    SCE_PAGE_SIZE) && phdr[j].p_vaddr < e) {
				why = "overlapping segments";
				error = ENOEXEC;
				goto out;
			}
		}
		lo = MIN(lo, s);
		hi = MAX(hi, e);
	}
	if (hi <= lo || hi - lo > 1024 * 1024 * 1024) {
		why = "no mapped segment, or a span above 1 GiB";
		error = ENOEXEC;
		goto out;
	}

	obj = malloc(sizeof(*obj), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	strlcpy(obj->path, path, sizeof(obj->path));
	obj->is_exec = is_exec;
	obj->prospero = image->prospero;
	obj->compiled_sdk_version = image->compiled_sdk_version;
	obj->is_libkernel = role == SCE_ROLE_LIBKERNEL;
	obj->refs = 1;

	/*
	 * The reservation is anonymous memory like a private mmap: swap
	 * reserve is charged by vm_map_insert(), RLIMIT_VMEM (and racct) is
	 * checked here as kern_mmap does (vm_mmap_object()).
	 */
	error = kern_mmap_racct_check(td, map, hi - lo);
	if (error != 0)
		goto out_free;

	/* Reserve the span: the executable at a fixed base, modules anywhere. */
	if (is_exec) {
		obj->base = ehdr.e_type != ET_EXEC && lo == 0 ? SCE_EXEC_BASE : 0;
		addr = obj->base + lo;
		rv = vm_map_fixed(map, NULL, 0, addr, hi - lo,
		    VM_PROT_READ | VM_PROT_WRITE, VM_PROT_ALL, MAP_CHECK_EXCL);
	} else {
		if (lo != 0) {
			why = "a module whose first segment is not at vaddr 0";
			error = ENOEXEC;
			goto out_free;
		}
		addr = SCE_MODULE_HINT;
		rv = vm_map_find(map, NULL, 0, &addr, hi - lo, 0,
		    VMFS_ALIGNED_SPACE(SCE_PAGE_SHIFT),
		    VM_PROT_READ | VM_PROT_WRITE,
		    VM_PROT_ALL, 0);
		obj->base = addr;
	}
	if (rv != KERN_SUCCESS) {
		error = vm_mmap_to_errno(rv);
		goto out_free;
	}
	sce_xi_dynlib_range(td, addr, hi - lo, XI_DYNLIB_FRESH);
	if (hi > VM_MAXUSER_ADDRESS - obj->base) {
		sce_xi_dynlib_range(td, addr, hi - lo, 0);
		(void)vm_map_remove(map, addr, addr + hi - lo);
		why = "image address overflow";
		error = ENOEXEC;
		goto out_free;
	}
	obj->size = hi - lo;
	obj->map_start = obj->base + lo;
	obj->map_end = obj->base + hi;
	have_tls = false;

	/* Fill the segments from the file. */
	for (i = 0; i < ehdr.e_phnum; i++) {
		if (!sce_is_mapped(image->prospero, &phdr[i]) ||
		    phdr[i].p_filesz == 0)
			continue;
		/* Only into the reservation, whatever the checks above missed. */
		if (!sce_in_span(lo, hi, phdr[i].p_vaddr, phdr[i].p_filesz)) {
			why = "a segment read outside the image";
			error = ENOEXEC;
			goto out_unmap;
		}
		error = sce_image_read(td, image, phdr[i].p_offset,
		    (void *)(obj->base + phdr[i].p_vaddr), phdr[i].p_filesz,
		    UIO_USERSPACE);
		if (error != 0)
			goto out_unmap;
	}

	error = sce_read_dynamic(td, image, obj, &dyn, &ndyn, &why);
	if (error != 0)
		goto out_unmap;
	for (i = 0; i < ehdr.e_phnum; i++) {
		switch (phdr[i].p_type) {
		case PT_TLS:
			/* Validated by sce_image_open, before exec replaces VM. */
			have_tls = true;
			obj->tls_init = obj->base + phdr[i].p_vaddr;
			obj->tls_init_size = phdr[i].p_filesz;
			obj->tls_size = phdr[i].p_memsz;
			obj->tls_align = MAX(phdr[i].p_align, 1);
			/*
			 * Only the executable has static TLS; libkernel computes
			 * the same offset, round_up(tls_size, tls_align), for
			 * handle 0 and places the block at tp - offset (READ,
			 * libkernel 11.00 0x29b4d). Modules' TLS is dynamic
			 * (__tls_get_addr in libkernel).
			 */
			if (is_exec)
				obj->tls_offset = roundup2(obj->tls_size,
				    obj->tls_align);
			break;
		case PT_SCE_PROCPARAM:
		case PT_SCE_MODULEPARAM:
			/* libkernel reads it (598, 649): inside the image. */
			if (!sce_in_span(lo, hi, phdr[i].p_vaddr,
			    phdr[i].p_filesz)) {
				why = "process or module parameters outside the image";
				error = ENOEXEC;
				goto out_unmap;
			}
			obj->procparam = obj->base + phdr[i].p_vaddr;
			obj->procparam_size = phdr[i].p_filesz;
			break;
		case PT_GNU_EH_FRAME:
			if (!sce_in_span(lo, hi, phdr[i].p_vaddr,
			    phdr[i].p_memsz)) {
				why = "PT_GNU_EH_FRAME outside the image";
				error = ENOEXEC;
				goto out_unmap;
			}
			obj->eh_frame_hdr = obj->base + phdr[i].p_vaddr;
			obj->eh_frame_hdr_size = phdr[i].p_memsz;
			if (phdr[i].p_filesz >= sizeof(eh_frame_header))
				error = sce_image_read(td, image, phdr[i].p_offset,
				    eh_frame_header, sizeof(eh_frame_header), UIO_SYSSPACE);
			break;
		case PT_SCE_RELRO:
		case PT_LOAD:
			if (!sce_is_mapped(image->prospero, &phdr[i]))
				break;
			/*
			 * What relocations may write: writable segments and
			 * RELRO (made read-only below, written through
			 * proc_writemem()).
			 */
			if (phdr[i].p_memsz != 0 &&
			    (phdr[i].p_type == PT_SCE_RELRO ||
			    (phdr[i].p_flags & PF_W) != 0)) {
				if (obj->nwsegs == SCE_DYNLIB_MAX_WSEGS) {
					why = "too many writable segments";
					error = ENOEXEC;
					goto out_unmap;
				}
				obj->wsegs[obj->nwsegs].start =
				    obj->base + phdr[i].p_vaddr;
				obj->wsegs[obj->nwsegs].end =
				    obj->base + phdr[i].p_vaddr + phdr[i].p_memsz;
				obj->nwsegs++;
			}
			if (phdr[i].p_type != PT_LOAD)
				break;
			if (obj->nsegs < 4 && phdr[i].p_memsz != 0) {
				obj->segs[obj->nsegs].addr =
				    obj->base + phdr[i].p_vaddr;
				obj->segs[obj->nsegs].size = phdr[i].p_memsz;
				obj->segs[obj->nsegs].prot =
				    sce_prot(phdr[i].p_flags);
				obj->nsegs++;
			}
			if (&phdr[i] == text) {
				obj->text_start = obj->base + phdr[i].p_vaddr;
				obj->text_end = obj->text_start + phdr[i].p_memsz;
			} else if ((phdr[i].p_flags & PF_W) &&
			    obj->data_end == 0) {
				obj->data_start = obj->base + phdr[i].p_vaddr;
				obj->data_end = obj->data_start + phdr[i].p_memsz;
			}
			break;
		}
		if (error != 0)
			goto out_unmap;
	}
	obj->eh_frame = sce_dynlib_eh_frame(obj, eh_frame_header);
	if (dyn == NULL && obj->dynlib == NULL && is_exec) {
		/* A static executable (no dynamic linking at all). */
		obj->module.name = "";
		obj->relocated = true;
	} else if (dyn == NULL || obj->dynlib == NULL) {
		why = "PT_DYNAMIC or PT_SCE_DYNLIBDATA missing";
		error = ENOEXEC;
		goto out_unmap;
	} else {
		why = sce_parse_dynamic(obj, dyn, ndyn);
		if (why != NULL) {
			error = ENOEXEC;
			goto out_unmap;
		}
	}
	if (obj->is_libkernel && strcmp(obj->module.name, "libkernel") != 0) {
		why = "exec libkernel has the wrong module identity";
		error = ENOEXEC;
		goto out_unmap;
	}
	/* Only this exact module identity aliases the pinned exec runtime. */
	if (role == SCE_ROLE_MODULE && strcmp(obj->module.name, "libkernel") == 0) {
		existing = sce_dynlib_find_handle(sp, SCE_DYNLIB_HANDLE_LIBKERNEL);
		if (existing != NULL && existing->is_libkernel) {
			if (!existing->relocated) {
				error = ENOEXEC;
				goto out_unmap;
			}
			existing->refs++;
			*objp = existing;
			error = 0;
			goto out_unmap;
		}
	}
	if (ehdr.e_entry > VM_MAXUSER_ADDRESS - obj->base ||
	    hi > VM_MAXUSER_ADDRESS - obj->base) {
		why = "image address overflow";
		error = ENOEXEC;
		goto out_unmap;
	}
	obj->entry = obj->base + ehdr.e_entry;

	/* Final protections; relocations write through proc_writemem(). */
	for (i = 0; i < ehdr.e_phnum; i++) {
		if (!sce_is_mapped(image->prospero, &phdr[i]) ||
		    phdr[i].p_memsz == 0)
			continue;
		s = obj->base + rounddown2(phdr[i].p_vaddr, SCE_PAGE_SIZE);
		e = obj->base + roundup2(phdr[i].p_vaddr + phdr[i].p_memsz,
		    SCE_PAGE_SIZE);
		sce_xi_dynlib_range(td, s, e - s, XI_DYNLIB_FRESH);
		rv = vm_map_protect(map, s, e,
		    phdr[i].p_type == PT_SCE_RELRO ? VM_PROT_READ :
		    sce_prot(phdr[i].p_flags), 0, VM_MAP_PROTECT_SET_PROT);
		if (rv != KERN_SUCCESS) {
			error = vm_mmap_to_errno(rv);
			goto out_unmap;
		}
	}

	if (image->prospero) {
		for (i = 0; i < ehdr.e_phnum; i++) {
			if (phdr[i].p_type != PT_GNU_RELRO || phdr[i].p_memsz == 0)
				continue;
			s = obj->base + phdr[i].p_vaddr;
			e = s + phdr[i].p_memsz;
			rv = vm_map_protect(map, s, e, VM_PROT_READ, 0,
			    VM_MAP_PROTECT_SET_PROT);
			if (rv != KERN_SUCCESS) {
				error = vm_mmap_to_errno(rv);
				goto out_unmap;
			}
		}
	}

	/* Numbers are taken only by an image that loaded. */
	if (have_tls)
		obj->tls_index = sp->aspace->next_tls_index++;
	if (role == SCE_ROLE_EXEC)
		obj->handle = SCE_DYNLIB_HANDLE_EXEC;
	else if (role == SCE_ROLE_LIBKERNEL)
		obj->handle = SCE_DYNLIB_HANDLE_LIBKERNEL;
	else {
		if (sp->aspace->next_handle == SCE_DYNLIB_HANDLE_LIBKERNEL)
			sp->aspace->next_handle++;
		obj->handle = sp->aspace->next_handle++;
	}
	/* Relocated by the call that loaded it (sce_dynlib_relocate_pending). */
	obj->pending = !obj->relocated;
	/* Only plain static ET_EXEC uses the separate, runtime-loader-free
	 * descriptor. Existing Sony-typed static executables retain handle 0
	 * in the module list and may load PRXs through 594. */
	if (is_exec && ehdr.e_type == ET_EXEC && obj->dynlib == NULL)
		sp->aspace->static_exec = obj;
	else
		TAILQ_INSERT_TAIL(&sp->aspace->objs, obj, link);
	sce_dbg_mapped(td->td_proc, obj);
	*objp = obj;
	obj = NULL;
	error = 0;
	goto out;

out_unmap:
	sce_xi_dynlib_range(td, obj->map_start,
	    obj->map_end - obj->map_start, 0);
	(void)vm_map_remove(map, obj->map_start, obj->map_end);
out_free:
	sce_dynlib_obj_free(obj);
out:
	if (error == ENOEXEC && why != NULL)
		sce_dynlib_refused(td, path, why);
	free(dyn, M_SCE_DYNLIB);
	free(image, M_TEMP);
	return (error);
}

/* --- symbols ------------------------------------------------------------ */

static const char *
sce_sym_name(struct sce_obj *obj, const Elf64_Sym *sym)
{
	return (sce_str(obj, sym->st_name));
}

/* The export library of `obj` with this id. */
static const char *
sce_export_lib(struct sce_obj *obj, int id)
{
	int i;

	for (i = 0; i < obj->nexports; i++)
		if (obj->exports[i].id == id)
			return (obj->exports[i].name);
	return (NULL);
}

/* A defined, exported symbol of `obj` with this NID in library `lib`
 * (NULL: any library). */
static const Elf64_Sym *
sce_find_export(struct sce_obj *obj, const char *nid, const char *lib)
{
	const Elf64_Sym *sym;
	const char *name, *elib;
	char snid[12];
	int libid, modid;
	size_t i;

	for (i = 0; i < obj->nsyms; i++) {
		sym = &obj->symtab[i];
		if (sym->st_shndx == SHN_UNDEF ||
		    (ELF64_ST_BIND(sym->st_info) != STB_GLOBAL &&
		    ELF64_ST_BIND(sym->st_info) != STB_WEAK))
			continue;
		name = sce_sym_name(obj, sym);
		if (name == NULL ||
		    sce_parse_symname(name, snid, &libid, &modid) != 0)
			continue;
		if (strcmp(snid, nid) != 0)
			continue;
		elib = sce_export_lib(obj, libid);
		if (lib == NULL || (elib != NULL && strcmp(elib, lib) == 0))
			return (sym);
	}
	return (NULL);
}

/*
 * Resolve symbol `symidx` of `obj` to the object defining it and the
 * symbol there. A defined symbol resolves to itself (a module's own
 * exports bind locally, as -Bsymbolic links them); an undefined one is
 * looked up by NID in the import library its name names, in the loaded
 * objects whose module the name's module id names. Several files may share
 * that identity while exporting different libraries.
 * Success with *defsym == NULL means a valid import with a loaded provider
 * but no export, or a declared provider which has not arrived yet.
 * ENOENT excludes failed startup providers; ENOEXEC means bad metadata.
 */
static int
sce_resolve(struct sce_proc *sp, struct sce_obj *obj, uint32_t symidx,
    struct sce_obj **defobj, const Elf64_Sym **defsym, int *skipped)
{
	const Elf64_Sym *sym;
	const char *name, *lib, *mod;
	struct sce_obj *o;
	char nid[12];
	int libid, modid, i, j, needidx = -1;
	bool provider_found = false, provider_failed = false;

	*skipped = -1;
	if (symidx >= obj->nsyms)
		return (ENOEXEC);
	sym = &obj->symtab[symidx];
	/* A defined symbol, or a local one (orbis-elf emits RELATIVE with a
	 * nameless STT_SECTION symbol whose st_shndx is 0), is the object's. */
	if (sym->st_shndx != SHN_UNDEF ||
	    ELF64_ST_BIND(sym->st_info) == STB_LOCAL) {
		*defobj = obj;
		*defsym = sym;
		return (0);
	}
	name = sce_sym_name(obj, sym);
	if (name == NULL || sce_parse_symname(name, nid, &libid, &modid) != 0)
		return (ENOEXEC);
	/* Module id 0 is the object itself (its DT_SCE_MODULE_INFO id): an
	 * undefined reference to one of its own exports. */
	if (modid == obj->module.id) {
		lib = sce_export_lib(obj, libid);
		if (lib == NULL)
			return (ENOEXEC);
		*defsym = sce_find_export(obj, nid, lib);
		*defobj = obj;
		return (0);
	}
	lib = mod = NULL;
	for (i = 0; i < obj->nimports; i++)
		if (obj->imports[i].id == libid)
			lib = obj->imports[i].name;
	for (i = 0; i < obj->nneeded; i++)
		if (obj->needed[i].id == modid) {
			mod = obj->needed[i].name;
			needidx = i;
		}
	if (lib == NULL || mod == NULL)
		return (ENOEXEC);
	TAILQ_FOREACH(o, &sp->aspace->objs, link) {
		/*
		 * Not a retired object, and not one a failed call left
		 * unrelocated: binding into it would run code whose own
		 * imports were never bound. Objects of the running call are
		 * still pending and relocated by it.
		 */
		if (o == obj || o->unloaded ||
		    strcmp(o->module.name, mod) != 0)
			continue;
		/* A module identity alone does not supply every import library.
		 * Leave discovery open for a not-yet-loaded sibling filename.
		 * A missing NID in an exported library does not trigger discovery. */
		for (j = 0; j < o->nexports; j++)
			if (strcmp(o->exports[j].name, lib) == 0)
				break;
		if (j == o->nexports)
			continue;
		if (!o->relocated && !o->pending) {
			provider_failed = true;
			continue;
		}
		*defsym = sce_find_export(o, nid, lib);
		*defobj = o;
		provider_found = true;
		if (*defsym != NULL)
			return (0);
	}
	if (provider_found)
		return (0);
	if (!provider_failed && needidx >= 0) {
		*defsym = NULL;
		*skipped = needidx;
		return (0);
	}
	return (ENOENT);
}

int
sce_dynlib_import_name(struct sce_obj *obj, const char *encoded,
    char nid[12], int *libid, int *modid)
{
 if (encoded < obj->strtab || encoded >= obj->strtab + obj->strsz ||
     memchr(encoded, '\0', obj->strsz - (encoded - obj->strtab)) == NULL)
  return (ENOEXEC);
 return (sce_parse_symname(encoded, nid, libid, modid));
}

/* Shared with late binding; caller holds the address-space lock. */
int
sce_dynlib_binding(struct sce_proc *sp, struct sce_obj *obj, uint32_t index,
    struct sce_obj **provider, vm_offset_t *value)
{
 const Elf64_Sym *sym = NULL;
 int skipped, error;
 *provider = NULL;
 error = sce_resolve(sp, obj, index, provider, &sym, &skipped);
 if (error != 0)
  return (error);
 if (sym == NULL)
  return (ENOENT);
 *value = (*provider)->base + sym->st_value;
 return (0);
}

/* S25: relocation form alone does not say whether the target is callable.
 * Trust an explicit import type; only NOTYPE falls back to a matching NID's
 * export in an already loaded provider. Never discover a file to classify it.
 * Local/defined symbols and TLS relocations do not enter this lifecycle. */
bool
sce_dynlib_function_reloc(struct sce_proc *sp, struct sce_obj *obj,
    const Elf64_Rela *r)
{
 const Elf64_Sym *sym, *def = NULL;
 struct sce_obj *provider;
 uint32_t index = ELF64_R_SYM(r->r_info), type = ELF64_R_TYPE(r->r_info);
 int skipped;

 if (type == R_X86_64_JMP_SLOT)
  return (true);
 if ((type != R_X86_64_64 && type != R_X86_64_GLOB_DAT) ||
     index == 0 || index >= obj->nsyms)
  return (false);
 sym = &obj->symtab[index];
 if (sym->st_shndx != SHN_UNDEF || ELF64_ST_BIND(sym->st_info) == STB_LOCAL)
  return (false);
 if (ELF64_ST_TYPE(sym->st_info) != STT_NOTYPE)
  return (ELF64_ST_TYPE(sym->st_info) == STT_FUNC);
 return (sce_resolve(sp, obj, index, &provider, &def, &skipped) == 0 &&
     def != NULL && ELF64_ST_TYPE(def->st_info) == STT_FUNC);
}

/* Find the first non-callable import requiring a provider. No metadata
 * order association: return the validated needed-module identity. The
 * syscall layer maps it and repeats until every DATA/TLS provider exists. */
int
sce_dynlib_data_need(struct sce_proc *sp, struct sce_obj *obj, const char **name)
{
 const Elf64_Rela *r;
 const Elf64_Sym *sym;
 struct sce_obj *provider;
 size_t i;
 int error, skipped;
 uint32_t type, index;
 for (i = 0; i < obj->nrela + obj->njmprel; i++) {
  r = i < obj->nrela ? &obj->rela[i] : &obj->jmprel[i - obj->nrela];
  type = ELF64_R_TYPE(r->r_info);
  index = ELF64_R_SYM(r->r_info);
  if (index == 0 || sce_dynlib_function_reloc(sp, obj, r) ||
      type == R_X86_64_RELATIVE || type == R_X86_64_NONE)
   continue;
  sym = NULL;
  error = sce_resolve(sp, obj, index, &provider, &sym, &skipped);
  if (error != 0)
   return (error);
  if (sym == NULL && skipped >= 0) {
   *name = obj->needed[skipped].name;
   return (0);
  }
 }
 return (ENOENT);
}

int
sce_dynlib_dlsym(struct sce_obj *obj, const char *name, vm_offset_t *addrp)
{
	const Elf64_Sym *sym;
	char nid[12];

	/* Console 11.00 hashes names; NID text is not a lookup fallback. */
	sce_nid(name, nid);
	sym = sce_find_export(obj, nid, NULL);
	if (sym == NULL)
		return (ESRCH);
	*addrp = obj->base + sym->st_value;
	return (0);
}

/* --- relocation --------------------------------------------------------- */

static int
sce_write64(struct thread *td, vm_offset_t va, uint64_t val)
{
	if (proc_writemem(td, td->td_proc, va, &val, sizeof(val)) !=
	    sizeof(val))
		return (EFAULT);
	return (0);
}

static bool
sce_reloc_target_ok(struct sce_obj *obj, uint64_t r_offset)
{
	vm_offset_t where;
	int i;

	if (r_offset > VM_MAXUSER_ADDRESS)
		return (false);
	where = obj->base + r_offset;
	for (i = 0; i < obj->nwsegs; i++)
		if (where >= obj->wsegs[i].start &&
		    where <= obj->wsegs[i].end &&
		    obj->wsegs[i].end - where >= sizeof(uint64_t))
			return (true);
	return (false);
}

static int
sce_apply(struct thread *td, struct sce_proc *sp, struct sce_obj *obj,
    const Elf64_Rela *r, size_t pltidx)
{
	struct sce_obj *dobj = obj;
	const Elf64_Sym *dsym = NULL;
	uint32_t type = ELF64_R_TYPE(r->r_info);
	uint32_t symidx = ELF64_R_SYM(r->r_info);
	vm_offset_t where = obj->base + r->r_offset;
	uint64_t val;
	int error, skipped;

	/*
	 * The 8 bytes written lie in one writable segment or RELRO of this
	 * object. r_offset is a vaddr of the image, so an executable that is
	 * not at vaddr 0 is covered too, and proc_writemem() cannot be aimed
	 * at text or at memory outside the image.
	 */
	if (!sce_reloc_target_ok(obj, r->r_offset)) {
		sce_unsupported(td, "dynlib", "%s: relocation at %#jx outside "
		    "its writable segments", obj->module.name,
		    (uintmax_t)r->r_offset);
		return (ENOEXEC);
	}
	if (type == R_X86_64_JMP_SLOT && (where & 7) != 0)
		return (ENOEXEC);
	if (type == R_X86_64_JMP_SLOT && pltidx != SIZE_MAX)
		sce_dynlib_plt_record(td, obj, r, pltidx);
	if (symidx != 0 && type != R_X86_64_RELATIVE) {
		error = sce_resolve(sp, obj, symidx, &dobj, &dsym, &skipped);
		if (error != 0) {
			const char *n = symidx < obj->nsyms ?
			    sce_sym_name(obj, &obj->symtab[symidx]) : NULL;
			sce_unsupported(td, "dynlib", "%s: cannot bind %s (error %d)",
			    obj->module.name, n != NULL ? n : "?", error);
			return (error);
		}
		if (dsym == NULL) {
			const char *n = sce_sym_name(obj, &obj->symtab[symidx]);

			/* Only strong imports may wait; keep weak-import refusal. */
			if (ELF64_ST_BIND(obj->symtab[symidx].st_info) != STB_GLOBAL) {
				sce_unsupported(td, "dynlib", "%s: cannot bind %s "
				    "(unresolved binding %u)", obj->module.name, n,
				    ELF64_ST_BIND(obj->symtab[symidx].st_info));
				return (ENOENT);
			}
			if (pltidx == SIZE_MAX) {
				char module[64], symbol[64];

				sce_dynlib_log_escape(module, sizeof(module),
				    obj->module.name, sizeof(module) - 1);
				sce_dynlib_log_escape(symbol, sizeof(symbol), n,
				    sizeof(symbol) - 1);
				sce_unsupported(td, "unresolved-data", "%s: %s "
				    "relocation type %u", module, symbol, type);
				return (ENOENT);
			}
			/* Absolute slots may be packed; sce_write64 handles bytes. */
			/* ASSUMED for absolute FUNC (S25 pending value OPEN): an
			 * owned RX thunk diagnoses early calls through OPLT/lazy-miss.
			 * Do not add R64's addend until a real provider arrives. */
			if (obj->plt_cont[pltidx] != 0 || obj->plt_compact[pltidx]) {
				error = sce_dynlib_plt_setup(td, sp, obj);
				if (error != 0)
					return (error);
				return (sce_write64(td, where, obj->plt_cont[pltidx]));
			}
			/* Nonstandard PLT cannot safely identify an import on call. */
			return (ENOEXEC);
		}
	}
	switch (type) {
	case R_X86_64_NONE:
		return (0);
	case R_X86_64_RELATIVE:
		val = obj->base + r->r_addend;
		break;
	case R_X86_64_64:
		val = (dsym != NULL ? dobj->base + dsym->st_value : 0) +
		    r->r_addend;
		break;
	case R_X86_64_GLOB_DAT:
	case R_X86_64_JMP_SLOT:
		if (dsym == NULL)
			return (ENOEXEC);
		val = dobj->base + dsym->st_value;
		break;
	case R_X86_64_DTPMOD64:
		val = dobj->tls_index;
		break;
	case R_X86_64_DTPOFF64:
		val = (dsym != NULL ? dsym->st_value : 0) + r->r_addend;
		break;
	case R_X86_64_TPOFF64:
		if (dobj->tls_offset == 0)
			return (ENOEXEC);	/* not in static TLS */
		val = (dsym != NULL ? dsym->st_value : 0) + r->r_addend -
		    dobj->tls_offset;
		break;
	default:
		sce_unsupported(td, "relocation", "type %u in %s", type,
		    obj->module.name);
		return (ENOEXEC);
	}
	return (sce_write64(td, where, val));
}

/* Relocate once; missing strong function imports retain PLT continuations.
 * DATA providers have been discovered before this pass; missing DATA exports and
 * unresolved weak imports remain errors. */
int
sce_dynlib_relocate(struct thread *td, struct sce_proc *sp, struct sce_obj *obj)
{
	size_t i, extra, slots;
	int error;

	if (obj->relocated)
		return (0);
	/* RELA function slots need the same unload/arrival lifecycle as JMPREL.
	 * Their original word need not describe a native PLT; use owned thunks
	 * with private ordinals instead of trusting a native push immediate. */
	/* Count before allocating or touching slot metadata. Reject the combined
	 * JMPREL + RELA function-slot budget, including a hostile RELA-only image. */
	slots = obj->njmprel;
	if (slots > SCE_DYNLIB_MAX_JMPREL)
		return (ENOEXEC);
	for (i = 0; i < obj->nrela; i++) {
		if (sce_dynlib_function_reloc(sp, obj, &obj->rela[i]) &&
		    ++slots > SCE_DYNLIB_MAX_JMPREL)
			return (ENOEXEC);
	}
	if (slots != 0 && obj->nplt_slots == 0) {
		obj->plt_rela = mallocarray(slots, sizeof(*obj->plt_rela),
		    M_SCE_DYNLIB, M_WAITOK | M_ZERO);
		obj->plt_cont = mallocarray(slots, sizeof(*obj->plt_cont),
		    M_SCE_DYNLIB, M_WAITOK | M_ZERO);
		obj->plt_compact = mallocarray(slots, sizeof(*obj->plt_compact),
		    M_SCE_DYNLIB, M_WAITOK | M_ZERO);
		obj->lazy_miss_logged = mallocarray((slots + 63) / 64,
		    sizeof(*obj->lazy_miss_logged), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
		obj->nplt_slots = slots;
	}
	obj->nplt_rela = 0;
	for (i = 0; i < obj->nrela; i++) {
		if (!sce_dynlib_function_reloc(sp, obj, &obj->rela[i]))
			continue;
		if (obj->njmprel + obj->nplt_rela == SCE_DYNLIB_MAX_JMPREL ||
		    !sce_reloc_target_ok(obj, obj->rela[i].r_offset) ||
		    (ELF64_R_TYPE(obj->rela[i].r_info) == R_X86_64_JMP_SLOT &&
		    ((obj->base + obj->rela[i].r_offset) & 7) != 0))
			return (ENOEXEC);
		obj->plt_compact[obj->njmprel + obj->nplt_rela] = true;
		obj->plt_rela[obj->nplt_rela++] = i;
	}
	/* Record all layouts before any resolver setup creates compact thunks. */
	for (i = 0; i < obj->njmprel; i++) {
		if (!sce_dynlib_function_reloc(sp, obj, &obj->jmprel[i]))
			continue;
		if (!sce_reloc_target_ok(obj, obj->jmprel[i].r_offset) ||
		    (ELF64_R_TYPE(obj->jmprel[i].r_info) == R_X86_64_JMP_SLOT &&
		    ((obj->base + obj->jmprel[i].r_offset) & 7) != 0))
			return (ENOEXEC);
		if (ELF64_R_TYPE(obj->jmprel[i].r_info) == R_X86_64_JMP_SLOT)
			sce_dynlib_plt_record(td, obj, &obj->jmprel[i], i);
		else
			obj->plt_compact[i] = true;
	}
	extra = obj->njmprel;
	for (i = 0; i < obj->nrela; i++) {
		if ((error = sce_apply(td, sp, obj, &obj->rela[i],
		    extra < obj->njmprel + obj->nplt_rela &&
		    obj->plt_rela[extra - obj->njmprel] == i ?
		    extra++ : SIZE_MAX)) != 0)
			return (error);
		if ((i & 1023) == 1023)
			maybe_yield();
	}
	for (i = 0; i < obj->njmprel; i++) {
		if ((error = sce_apply(td, sp, obj, &obj->jmprel[i],
		    sce_dynlib_function_reloc(sp, obj, &obj->jmprel[i]) ?
		    i : SIZE_MAX)) != 0)
			return (error);
		if ((i & 1023) == 1023)
			maybe_yield();
	}
	/*
	 * Base relocations complete; unresolved PLT sites remain eligible for
	 * late binding by sce_dynlib_bind_pending (retail Random, N41).
	 */
	obj->relocated = true;
	return (0);
}

/*
 * Take out every object loaded after `last` (NULL: all of them): a 594 that
 * failed part-way (a dependency unreadable, a relocation refused) leaves
 * nothing behind, so the next 594 neither finds a half-bound object by its
 * path nor fails again on it in sce_dynlib_relocate_pending(). Only objects
 * of that one call are after `last`, and nothing else is bound to them yet.
 */
void
sce_dynlib_unload_after(struct thread *td, struct sce_proc *sp,
    struct sce_obj *last)
{
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	struct sce_obj *obj;

	sx_assert(&sp->aspace->lock, SA_XLOCKED);
	if (last == NULL && (obj = sp->aspace->static_exec) != NULL) {
		sp->aspace->static_exec = NULL;
		sce_xi_dynlib_range(td, obj->map_start,
		    obj->map_end - obj->map_start, 0);
		(void)vm_map_remove(map, obj->map_start, obj->map_end);
		sce_dynlib_obj_free(obj);
	}
	while ((obj = TAILQ_LAST(&sp->aspace->objs, sce_obj_list)) != NULL &&
	    obj != last) {
		TAILQ_REMOVE(&sp->aspace->objs, obj, link);
		if (obj->plt_thunks != 0) {
			sce_xi_dynlib_range(td, obj->plt_thunks,
			    obj->plt_thunks_end - obj->plt_thunks, 0);
			(void)vm_map_remove(map, obj->plt_thunks, obj->plt_thunks_end);
		}
		sce_xi_dynlib_range(td, obj->map_start,
		    obj->map_end - obj->map_start, 0);
		(void)vm_map_remove(map, obj->map_start, obj->map_end);
		sce_dynlib_obj_free(obj);
	}
}

int
sce_dynlib_relocate_pending(struct thread *td, struct sce_proc *sp)
{
	struct sce_obj *obj;
	int error;

	/*
	 * Only the objects the running call loaded: an older object a failed
	 * 599 left unrelocated is never relocated later, so it can never bind
	 * into objects a failing call then takes out again, and a retired
	 * object never fails a later call.
	 */
	TAILQ_FOREACH(obj, &sp->aspace->objs, link) {
		if (obj->unloaded || !obj->pending)
			continue;
		error = sce_dynlib_relocate(td, sp, obj);
		if (error != 0)
			return (error);
	}
	return (0);
}

/* The call is over: what it loaded is relocated, or (failed 599) left as is. */
void
sce_dynlib_settle(struct sce_proc *sp)
{
	struct sce_obj *obj;

	TAILQ_FOREACH(obj, &sp->aspace->objs, link)
		obj->pending = false;
}
