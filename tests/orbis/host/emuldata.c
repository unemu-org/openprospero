/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Appended to test_namedobj's production lifetime harness (test_emuldata.py)
 * and run under ASan/UBSan: who owns p_emuldata across a Sony exec.
 * All objects and bytes here are synthetic host fixtures.
 */
#include <signal.h>
#include <stdio.h>
#include <sys/wait.h>
#include <unistd.h>

static char native_sysvec;			/* any FreeBSD-ABI sysvec but ours */
#define NATIVE ((void *)&native_sysvec)
#define SONY sce_exec_sysvec

/* Another owner's object in p_emuldata (a stale or foreign pointer). */
struct foreign { unsigned char bytes[64]; };

static struct proc proc = { PTHREAD_MUTEX_INITIALIZER, NULL, NULL };

static struct sce_proc *
hold(void)
{
	struct sce_proc *sp;

	PROC_LOCK(&proc);
	sp = sce_proc_hold(&proc);
	PROC_UNLOCK(&proc);
	return (sp);
}

static int
fresh(struct sce_proc *sp)
{
	struct sce_aspace *sa = sp->aspace;

	return (sa->mem->unit == 0 && sa->dmem[0].capacity == SCE_DMEM_CAPACITY &&
	    !sa->mem->flex_charge && sp->refs == 1 && sa->refs == 1 && TAILQ_EMPTY(&sa->objs) &&
	    TAILQ_EMPTY(&sa->mmap_attrs) && sa->next_handle == 1 &&
	    !sa->startup_done && TAILQ_EMPTY(&sp->namedobjs.objects) &&
	    sp->title && sp->dmem_identity != 0 && !sp->ptype && !sp->appinfo[0] &&
	    !sp->sandbox_word[0] && !sp->sandbox_path[0] &&
	    !sp->launch.last_state && !sp->launch.active &&
	    !sp->launch.zero_seen && !sp->launch_logged);
}

/* Give the running image state that a later exec must drop exactly once. */
static void
populate(void)
{
	struct thread td = { .td_proc = &proc };
	struct orbis_namedobj_create_args named = { "image-handle", 7, 1 };
	struct sce_proc *sp = sce_proc_get(&proc);
	struct sce_mmap_attr *a;
	struct sce_obj *obj;

	strcpy(sp->sandbox_word, "yqDfRmVrtg");
	strcpy(sp->sandbox_path, "/source");
	sp->title = true;
	sp->ptype = 3;
	sp->launch.last_state = 7;
	sp->launch.active = 9;
	sp->launch.zero_seen = true;
	sp->launch.zero_mode = 3;
	sp->launch_logged = 31;
	for (size_t i = 0; i < sizeof(sp->appinfo); i++)
		sp->appinfo[i] = 0x5a + i;
	assert(!sys_orbis_namedobj_create(&td, &named));
	obj = malloc(sizeof(*obj), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	obj->dynlib = malloc(32, M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	a = malloc(sizeof(*a), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	strcpy(a->name, "old heap");
	sx_xlock(&sp->aspace->lock);
	TAILQ_INSERT_TAIL(&sp->aspace->objs, obj, link);
	TAILQ_INSERT_TAIL(&sp->aspace->mmap_attrs, a, link);
	sp->aspace->next_handle = 9;
	sx_xunlock(&sp->aspace->lock);
}

/* imgact_sce: exec_new_vmspace ran the old sysvec's sv_onexec_old, then
 * sce_proc_exec() while p_sysent is still the old one, then p_sysent. */
static struct sce_proc *
exec_sony(int onexec_old)
{
	struct sce_proc *sp;
	struct sce_budget *budget = sce_budget_exec_hold(&proc);
	char word[SCE_SANDBOX_WORD_LEN + 1];
	uint8_t appinfo[SCE_APPINFO_SIZE];
	sce_sandbox_exec_word(&proc, word);
	sce_appinfo_exec_copy(&proc, appinfo);

	if (proc.p_sysent == SONY && onexec_old)
		sce_proc_free(&proc);		/* orbis_onexec_old */
	sp = sce_proc_exec(&proc);
	assert(proc.p_emuldata == sp && fresh(sp));
	memcpy(sp->sandbox_word, word, sizeof(word));
	memcpy(sp->appinfo, appinfo, sizeof(appinfo));
	sp->budget = budget;
	sp->budget_set = budget != NULL;
	proc.p_sysent = SONY;
	return (sp);
}

static void
native_with_foreign_state(void)
{
	struct foreign *f = calloc(1, sizeof(*f));
	struct sce_proc *sp;

	assert(f);
	memset(f->bytes, 0xc3, sizeof(f->bytes));
	proc.p_sysent = NATIVE;
	proc.p_emuldata = f;
	/* Not ours on a native sysvec: readers must not see it as Sony state. */
	assert(hold() == NULL);
	sp = exec_sony(1);
	assert((void *)sp != (void *)f && allocations(2) == 2);
	for (size_t i = 0; i < sizeof(f->bytes); i++)
		assert(f->bytes[i] == 0xc3);	/* never written */
	/* The owner frees its object; ASan reports it if exec had freed it. */
	(free)(f);
	assert(hold() == sp);
	sce_proc_release(sp);
	sce_proc_free(&proc);			/* orbis_onexit */
	assert(!proc.p_emuldata && !allocations(2));
}

static void
native_with_garbage_pointer(void)
{
	struct sce_proc *sp;

	/* A reused proc_zone item: a pointer nobody owns, never dereferenced. */
	proc.p_sysent = NATIVE;
	proc.p_emuldata = (void *)(uintptr_t)0xdeadbeef0;
	assert(hold() == NULL);
	sp = exec_sony(1);
	assert(sp != (void *)(uintptr_t)0xdeadbeef0);
	sce_proc_free(&proc);
	assert(!allocations(2));
}

static void
native_exec_fails(void)
{
	/* imgact_sce's error path frees the state it installed; the process
	 * keeps (and exits with) its native sysvec. */
	proc.p_sysent = NATIVE;
	proc.p_emuldata = (void *)(uintptr_t)0xdeadbeef0;
	(void)sce_proc_exec(&proc);
	sce_proc_free(&proc);
	assert(!proc.p_emuldata && !allocations(2) && proc.p_sysent == NATIVE);
}

static void
sony_to_sony(int onexec_old)
{
	struct sce_proc *old, *reader, *sp;
	struct sce_aspace *old_sa;

	proc.p_sysent = SONY;
	proc.p_emuldata = NULL;
	populate();
	old = sce_proc_get(&proc);
	old_sa = old->aspace;
	reader = hold();			/* kern.sce.dynlib_maps */
	assert(reader == old && old->refs == 2);
	sp = exec_sony(onexec_old);
	/* The old image's state is detached exactly once: only the reader's
	 * reference keeps it, with its aspace, alive. */
	assert(sp != old && sp->aspace != old_sa && old->refs == 1);
	for (size_t i = 0; i < sizeof(sp->appinfo); i++)
		assert(sp->appinfo[i] == (uint8_t)(0x5a + i));
	sp->appinfo[0] = 0xab;
	assert(old->appinfo[0] == 0x5a);
	assert(!strcmp(sp->sandbox_word, "yqDfRmVrtg"));
	sp->sandbox_word[0] = 'Z';
	assert(old->sandbox_word[0] == 'y');
	assert(!strcmp(TAILQ_FIRST(&old_sa->mmap_attrs)->name, "old heap"));
	assert(allocations(1) == 1);		/* old table, reader-pinned */
	sce_proc_release(reader);
	/* Last reference: old table and aspace freed, new state remains. */
	assert(allocations(1) == 0 && allocations(2) == 2);
	sce_proc_free(&proc);
	assert(!proc.p_emuldata && !allocations(0) && !allocations(1) &&
	    !allocations(2));
	/* Native exec discards the Sony word. A later Sony activation must not
	 * resurrect it from stale/foreign p_emuldata on the native sysvec. */
	proc.p_sysent = NATIVE;
	proc.p_emuldata = (void *)(uintptr_t)0xdeadbeef0;
	sp = exec_sony(1);
	assert(sp->sandbox_word[0] == 0);
	sce_proc_free(&proc);
	assert(!allocations(2));
}

/* The production capture runs before the old sysvec frees state. Both
 * the old reader and new image can outlive one another independently. */
static void
explicit_budget_exec(void)
{
	struct sce_proc *old, *reader, *sp;
	struct sce_budget *b;

	proc.p_sysent = SONY;
	proc.p_emuldata = NULL;
	populate();
	old = sce_proc_get(&proc);
	b = malloc(sizeof(*b), 0, M_WAITOK | M_ZERO);
	b->refs = 1;
	old->budget = b;
	assert(sce_budget_exec_hold(&proc) == NULL); /* unassigned */
	old->budget_set = true;
	reader = hold();
	sp = exec_sony(1);
	assert(sp != old && sp->budget == b && sp->budget_set && b->refs == 2);
	sce_proc_release(reader);
	assert(b->refs == 1);
	sce_proc_free(&proc);
	assert(!allocations(0) && !allocations(1) && !allocations(2));
}

static void
sony_without_state(void)
{
	/* A Sony process gets its state lazily, as before. */
	proc.p_sysent = SONY;
	proc.p_emuldata = NULL;
	assert(hold() == NULL);
	assert(fresh(sce_proc_get(&proc)) && sce_proc_get(&proc) ==
	    proc.p_emuldata);
	sce_proc_free(&proc);
	assert(!allocations(2));
}

/* Both Sony sysvecs own state; an exec between them drops the old image. */
static void
prospero_to_orbis(void)
{
	struct sce_proc *old, *reader, *sp;

	proc.p_sysent = sce_prospero_sysvec;
	proc.p_emuldata = NULL;
	old = sce_proc_get(&proc);
	assert(fresh(old));
	old->prospero_nosys[9] = UINT64_C(1) << 23;
	strcpy(old->sandbox_word, "prospero");
	reader = hold();
	assert(reader == old);
	sp = exec_sony(0);
	assert(sp != old && sp->prospero_nosys[9] == 0);
	assert(strcmp(sp->sandbox_word, "prospero") == 0);
	sce_proc_release(reader);
	sce_proc_free(&proc);
	assert(!allocations(0) && !allocations(1) && !allocations(2));
}

static int
get_on_native_aborts(void)
{
	pid_t pid;
	int status;

	fflush(NULL);
	pid = fork();
	assert(pid >= 0);
	if (pid == 0) {
		proc.p_sysent = NATIVE;
		proc.p_emuldata = (void *)(uintptr_t)0xdeadbeef0;
		(void)sce_proc_get(&proc);	/* KASSERT: not a Sony process */
		_exit(0);
	}
	assert(waitpid(pid, &status, 0) == pid);
	return (WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT);
}

int
main(void)
{
	for (int i = 0; i < 100; i++) {
		native_with_foreign_state();
		native_with_garbage_pointer();
		native_exec_fails();
		sony_to_sony(1);
		sony_to_sony(0);	/* sce_proc_exec frees if onexec_old did not */
		sony_without_state();
		explicit_budget_exec();
		prospero_to_orbis();
	}
	assert(get_on_native_aborts());
	assert(!evf_detaches && !sema_detaches && !ipmi_detaches);
	puts("emuldata host: native foreign garbage failure sony-to-sony lazy assert PASS");
	return (0);
}
