/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Deferred function binding. Owner policy N46; retail arrival transition N41.
 * Never rerun completed RELATIVE, DATA or TLS relocations. Only exact
 * unresolved slots are rebound, and all targets are pinned before publishing
 * any pointer into new objects. No failure is possible after publication.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/elf64.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/syslog.h>
#include <sys/signalvar.h>
#include <machine/atomic.h>
#include <machine/frame.h>
#include <machine/trap.h>
#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_page.h>
#include <vm/vm_extern.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_xi.h>

MALLOC_DECLARE(M_SCE_DYNLIB);

#if defined(SCE_HOST_AMD64)
_Static_assert(SCE_TRAP_PROTFLT == T_PROTFLT, "guest protection fault is amd64's");
#endif

struct sce_bind_write {
 vm_offset_t at;
 uint64_t before, after;
 vm_page_t page[2];
};

/* Packed absolute pointers can cross a page boundary. All pages have already
 * been faulted privately and pinned, so these copies cannot fail. Loader
 * operations are serialized by the aspace lock. Unlike aligned slots, an
 * unaligned slot has no atomic publication guarantee against user accesses;
 * callers must synchronize their accesses with load/unload (as with an
 * initial proc_writemem relocation). Preserve a changed value when observed. */
static void
sce_bind_unaligned(struct sce_bind_write *w)
{
 vm_offset_t alias;
 uint64_t current;
 size_t first = MIN(sizeof(current), PAGE_SIZE - (w->at & PAGE_MASK));

 alias = pmap_quick_enter_page(w->page[0]);
 memcpy(&current, (void *)(alias + (w->at & PAGE_MASK)), first);
 pmap_quick_remove_page(alias);
 if (first < sizeof(current)) {
  alias = pmap_quick_enter_page(w->page[1]);
  memcpy((char *)&current + first, (void *)alias, sizeof(current) - first);
  pmap_quick_remove_page(alias);
 }
 if (current != w->before)
  return;
 alias = pmap_quick_enter_page(w->page[0]);
 memcpy((void *)(alias + (w->at & PAGE_MASK)), &w->after, first);
 pmap_quick_remove_page(alias);
 if (first < sizeof(current)) {
  alias = pmap_quick_enter_page(w->page[1]);
  memcpy((void *)alias, (char *)&w->after + first, sizeof(current) - first);
  pmap_quick_remove_page(alias);
 }
}

/* Indices, rather than pointers, survive the metadata copy at fork. */
static const Elf64_Rela *
sce_dynlib_plt_reloc(struct sce_obj *obj, size_t index)
{
 if (index < obj->njmprel)
  return (&obj->jmprel[index]);
 index -= obj->njmprel;
 if (index >= obj->nplt_rela || obj->plt_rela[index] >= obj->nrela)
  return (NULL);
 return (&obj->rela[obj->plt_rela[index]]);
}

static bool
sce_bind_target(struct sce_obj *obj, uint64_t off)
{
 vm_offset_t at;
 int i;
 if (off > VM_MAXUSER_ADDRESS || obj->base > VM_MAXUSER_ADDRESS - off)
  return (false);
 at = obj->base + off;
 for (i = 0; i < obj->nwsegs; i++)
  if (at >= obj->wsegs[i].start && at <= obj->wsegs[i].end &&
      obj->wsegs[i].end - at >= 8)
   return (true);
 return (false);
}

int
sce_dynlib_bind_pending(struct thread *td, struct sce_proc *sp,
    struct sce_obj *unload)
{
 struct sce_bind_write *writes;
 struct sce_obj *obj, *provider;
 const Elf64_Rela *r;
 vm_offset_t value, alias;
 uint64_t before, after;
 size_t i, n, capacity;
 int error;

 sx_assert(&sp->aspace->lock, SA_XLOCKED);
 capacity = 0;
 TAILQ_FOREACH(obj, &sp->aspace->objs, link) {
  if (obj->unloaded || !obj->relocated || obj == unload)
   continue;
  /* A data/TLS reference cannot be replaced with a callable resolver.
   * Refuse last unload while any live importer retains one. */
  if (unload != NULL)
   for (i = 0; i < obj->nrela + obj->njmprel; i++) {
    r = i < obj->nrela ? &obj->rela[i] : &obj->jmprel[i - obj->nrela];
    if (sce_dynlib_function_reloc(sp, obj, r) ||
        ELF64_R_SYM(r->r_info) == 0 ||
        ELF64_R_TYPE(r->r_info) == R_X86_64_RELATIVE ||
        ELF64_R_TYPE(r->r_info) == R_X86_64_NONE)
     continue;
    error = sce_dynlib_binding(sp, obj, ELF64_R_SYM(r->r_info),
        &provider, &value);
    if (error == 0 && provider == unload)
     return (EBUSY);
   }
  capacity += obj->njmprel + obj->nplt_rela;
 }
 if (capacity == 0)
  return (0);
 writes = mallocarray(capacity, sizeof(*writes), M_SCE_DYNLIB,
     M_WAITOK | M_ZERO);
 n = 0;
 error = 0;
 TAILQ_FOREACH(obj, &sp->aspace->objs, link) {
  if (obj->unloaded || !obj->relocated || obj == unload)
   continue;
  for (i = 0; i < obj->njmprel + obj->nplt_rela; i++) {
   r = sce_dynlib_plt_reloc(obj, i);
   if (r == NULL) { error = ENOEXEC; goto out; }
   if (ELF64_R_TYPE(r->r_info) != R_X86_64_JMP_SLOT &&
       !obj->plt_compact[i])
    continue;
   if (!sce_bind_target(obj, r->r_offset) ||
       (ELF64_R_TYPE(r->r_info) == R_X86_64_JMP_SLOT &&
       ((obj->base + r->r_offset) & 7) != 0)) {
    error = ENOEXEC;
    goto out;
   }
   writes[n].at = obj->base + r->r_offset;
   if (copyin((void *)writes[n].at, &before, sizeof(before)) != 0) {
    error = EFAULT;
    goto out;
   }
   /* Only pending slots need symbol lookup on provider arrival. Besides
    * preserving caller changes, this avoids rescanning large export tables
    * for thousands of imports which are already bound. */
   if (unload == NULL &&
       (obj->plt_cont[i] == 0 || before != obj->plt_cont[i]))
    continue;
   error = sce_dynlib_binding(sp, obj, ELF64_R_SYM(r->r_info),
       &provider, &value);
   if (error == ENOENT) { error = 0; continue; }
   if (error != 0)
    goto out;
   if (unload != NULL && provider != unload)
    continue;
   /* Absolute addresses retain the ELF addend when bound, but pending
    * values point directly at the diagnostic thunk (retail value OPEN). */
   if (ELF64_R_TYPE(r->r_info) == R_X86_64_64)
    value += r->r_addend;
   if (unload != NULL) {
    if (before != value) continue;
    error = sce_dynlib_plt_setup(td, sp, obj);
    if (error != 0) goto out;
    if (obj->plt_cont[i] == 0) { error = ENOEXEC; goto out; }
    after = obj->plt_cont[i];
   } else {
    after = value;
   }
   writes[n].before = before;
   writes[n].after = after;
   /* Retain every private, dirty page before publishing any slot. */
   error = vm_fault(&td->td_proc->p_vmspace->vm_map,
       trunc_page(writes[n].at), VM_PROT_COPY | VM_PROT_READ,
       VM_FAULT_DIRTY, &writes[n].page[0]);
   if (error != KERN_SUCCESS) {
    error = error == KERN_RESOURCE_SHORTAGE ? ENOMEM : EFAULT;
    goto out;
   }
   n++;
   if ((writes[n - 1].at & PAGE_MASK) > PAGE_SIZE - sizeof(uint64_t)) {
    error = vm_fault(&td->td_proc->p_vmspace->vm_map,
        trunc_page(writes[n - 1].at) + PAGE_SIZE,
        VM_PROT_COPY | VM_PROT_READ, VM_FAULT_DIRTY,
        &writes[n - 1].page[1]);
    if (error != KERN_SUCCESS) {
     error = error == KERN_RESOURCE_SHORTAGE ? ENOMEM : EFAULT;
     goto out;
    }
   }
  }
 }
 for (i = 0; i < n; i++) {
  sce_xi_dynlib_range(td, writes[i].at, sizeof(uint64_t), 0);
  if ((writes[i].at & 7) != 0) {
   sce_bind_unaligned(&writes[i]);
   continue;
  }
  alias = pmap_quick_enter_page(writes[i].page[0]);
  (void)atomic_cmpset_rel_64((volatile uint64_t *)(alias +
      (writes[i].at & PAGE_MASK)), writes[i].before, writes[i].after);
  pmap_quick_remove_page(alias);
 }
out:
 for (i = 0; i < n; i++) {
  vm_page_unwire(writes[i].page[0], PQ_ACTIVE);
  if (writes[i].page[1] != 0)
   vm_page_unwire(writes[i].page[1], PQ_ACTIVE);
 }
 free(writes, M_SCE_DYNLIB);
 return (error);
}

/* Private diagnostic reached only through our RX PLT0 stub. This uses
 * stock trapsignal(), matching Orbis's inherited #GP SIGBUS/BUS_OBJERR
 * convention; Sony's exact PRX exception record is not measured. */
int
sce_dynlib_lazy_miss(struct thread *td, uint64_t handle, uint64_t index)
{
 struct sce_proc *sp = sce_proc_get(td->td_proc);
 struct sce_obj *obj, *candidate;
 const Elf64_Rela *r;
 const char *encoded, *module = NULL, *library = NULL;
 char nid[12], nid_log[45], mod[256], lib[256], comm[4 * MAXCOMLEN + 1];
 char importer[256];
 const char *provider_state;
 uint64_t rip;
 ksiginfo_t ksi;
 size_t k;
 int libid, modid, j, error = EINVAL;

 rip = sce_xi_guest_rip(td);
 sx_xlock(&sp->aspace->lock);
 if (sp->aspace->resolver_stub == 0 ||
     rip != sp->aspace->resolver_stub + 21 ||
     handle > INT_MAX || index >= SCE_DYNLIB_MAX_JMPREL)
  goto out;
 obj = sce_dynlib_find_handle(sp, (int)handle);
 if (obj == NULL || !obj->relocated || !obj->plt_ready ||
     index >= obj->njmprel + obj->nplt_rela || obj->plt_cont[index] == 0)
  goto out;
 r = sce_dynlib_plt_reloc(obj, index);
 if (r == NULL)
  goto out;
 k = ELF64_R_SYM(r->r_info);
 if ((ELF64_R_TYPE(r->r_info) != R_X86_64_JMP_SLOT &&
     !obj->plt_compact[index]) || k >= obj->nsyms ||
     obj->symtab[k].st_name >= obj->strsz)
  goto out;
 encoded = obj->strtab + obj->symtab[k].st_name;
 if (sce_dynlib_import_name(obj, encoded, nid, &libid, &modid) != 0)
  goto out;
 module = modid == obj->module.id ? obj->module.name : NULL;
 for (j = 0; j < obj->nneeded; j++)
  if (obj->needed[j].id == modid) module = obj->needed[j].name;
 for (j = 0; j < obj->nimports; j++)
  if (obj->imports[j].id == libid) library = obj->imports[j].name;
 if (library == NULL && modid == obj->module.id)
  for (j = 0; j < obj->nexports; j++)
   if (obj->exports[j].id == libid) library = obj->exports[j].name;
 if (module == NULL || library == NULL)
  goto out;
 if ((obj->lazy_miss_logged[index / 64] & (UINT64_C(1) << (index % 64))) == 0) {
  sce_dynlib_escape(nid_log, sizeof(nid_log), nid, 11);
  sce_dynlib_escape(mod, sizeof(mod), module, SCE_DYNLIB_NAME_MAX);
  sce_dynlib_escape(lib, sizeof(lib), library, SCE_DYNLIB_NAME_MAX);
  sce_dynlib_escape(comm, sizeof(comm), td->td_proc->p_comm, MAXCOMLEN);
  sce_dynlib_escape(importer, sizeof(importer), obj->module.name,
      SCE_DYNLIB_NAME_MAX);
  /* The shared trap RIP alone cannot distinguish a missing prerequisite
   * from a callback after unload, or a cached pending function address. */
  provider_state = "absent";
  TAILQ_FOREACH(candidate, &sp->aspace->objs, link) {
   if (strcmp(candidate->module.name, module) != 0)
    continue;
   for (j = 0; j < candidate->nexports; j++)
    if (strcmp(candidate->exports[j].name, library) == 0) break;
   if (j == candidate->nexports) continue;
   if (candidate->unloaded) {
    provider_state = "retired";
   } else if (candidate->relocated) {
    provider_state = "active";
    break;
   } else if (strcmp(provider_state, "absent") == 0) {
    provider_state = "unrelocated";
   }
  }
  obj->lazy_miss_logged[index / 64] |= UINT64_C(1) << (index % 64);
  log(LOG_WARNING, "dynlib lazy-miss %s %s %s pid %d comm %s\n"
      "dynlib lazy-context importer %s handle %d ordinal %#jx "
      "provider-state %s pid %d\n", mod, lib, nid_log,
      td->td_proc->p_pid, comm, importer, obj->handle, (uintmax_t)index,
      provider_state, td->td_proc->p_pid);
 }
 error = 0;
out:
 sx_xunlock(&sp->aspace->lock);
 if (error != 0)
  return (error);
 ksiginfo_init_trap(&ksi);
 ksi.ksi_signo = SIGBUS;
 ksi.ksi_code = BUS_OBJERR;
 ksi.ksi_trapno = SCE_TRAP_PROTFLT;
 ksi.ksi_addr = (void *)(sp->aspace->resolver_stub + 19);
#if defined(SCE_HOST_AMD64)
 sce_xi_guest_trapsignal(td, &ksi, 0, 0);
#else
 trapsignal(td, &ksi);
#endif
 return (0);
}
