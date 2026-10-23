/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis 557/558. ABI facts are referenced by contracts/orbis/syscalls.toml;
 * evidence, error policy and fork limitation: docs/research/m3-namedobj.md.
 * An object value may be a mutex pointer or a kqueue fd. Registration owns
 * neither user memory nor a file reference; 558 never closes the fd.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/proc.h>
#include <sys/sx.h>

#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

static MALLOC_DEFINE(M_SCE_NAMEDOBJ, "sce_namedobj", "Sony named objects");

CTASSERT(SCE_NAMEDOBJ_MAX <= SCE_NAMEDOBJ_ID_MAX);

void
sce_namedobj_init(struct sce_namedobj_table *table)
{

	TAILQ_INIT(&table->objects);
	table->count = 0;
	table->pending = 0;
}

/* The last sce_proc reference is gone: no lock or user access is needed. */
void
sce_namedobj_destroy(struct sce_namedobj_table *table)
{
	struct sce_namedobj *obj;

	KASSERT(table->pending == 0, ("namedobj allocation still pending"));
	while ((obj = TAILQ_FIRST(&table->objects)) != NULL) {
		TAILQ_REMOVE(&table->objects, obj, link);
		free(obj, M_SCE_NAMEDOBJ);
	}
	table->count = 0;
}

int
sys_orbis_namedobj_create(struct thread *td,
    struct orbis_namedobj_create_args *uap)
{
	struct sce_namedobj_table *table;
	struct sce_namedobj *obj, *next;
	struct sce_proc *sp;
	char name[SCE_NAMEDOBJ_NAME_MAX];
	int error, id;

	/* A fault or an overlong name must not allocate an ID or consume a slot.
	 * Do not fault user pages while holding sp->lock. */
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	sp = sce_proc_get(td->td_proc);
	table = &sp->namedobjs;
	/* Reserve before allocating: even unpublished entries fit under the cap. */
	sx_xlock(&sp->lock);
	if (table->count + table->pending >= SCE_NAMEDOBJ_MAX) {
		sx_xunlock(&sp->lock);
		return (EAGAIN);
	}
	table->pending++;
	sx_xunlock(&sp->lock);
	/* M_WAITOK must not stall deletes on sp->lock. */
	obj = malloc(sizeof(*obj), M_SCE_NAMEDOBJ, M_WAITOK | M_ZERO);
	strcpy(obj->name, name);
	obj->object = uap->object;
	obj->type = uap->type;
	sx_xlock(&sp->lock);
	table->pending--;
	/* Lowest free positive ID: deterministic reuse, bounded by count + 1.
	 * A dense table can append in O(1), avoiding quadratic initial fill.
	 * The sorted list and live limit keep IDs within the 16-bit ABI. */
	next = TAILQ_LAST(&table->objects, sce_namedobj_head);
	if (next == NULL || next->id == (int)table->count) {
		id = table->count + 1;
		next = NULL;
	} else {
		id = 1;
		TAILQ_FOREACH(next, &table->objects, link) {
			if (next->id != id)
				break;
			id++;
		}
	}
	obj->id = id;
	if (next != NULL)
		TAILQ_INSERT_BEFORE(next, obj, link);
	else
		TAILQ_INSERT_TAIL(&table->objects, obj, link);
	table->count++;
	td->td_retval[0] = obj->id;
	sx_xunlock(&sp->lock);
	return (0);
}

int
sys_orbis_namedobj_delete(struct thread *td,
    struct orbis_namedobj_delete_args *uap)
{
	struct sce_namedobj_table *table;
	struct sce_namedobj *obj;
	struct sce_proc *sp;
	int error;

	sp = sce_proc_get(td->td_proc);
	table = &sp->namedobjs;
	error = ESRCH;
	sx_xlock(&sp->lock);
	TAILQ_FOREACH(obj, &table->objects, link) {
		if (obj->id != uap->id)
			continue;
		if (obj->type != uap->type) {
			error = EINVAL;
			break;
		}
		TAILQ_REMOVE(&table->objects, obj, link);
		table->count--;
		free(obj, M_SCE_NAMEDOBJ);
		error = 0;
		break;
	}
	sx_xunlock(&sp->lock);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
