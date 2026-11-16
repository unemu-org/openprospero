/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Conventional x86-64 PLT0 context for deferred providers. All instruction
 * bytes emitted here are our own implementation, not firmware code.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/elf64.h>
#include <sys/proc.h>
#include <sys/ptrace.h>
#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_extern.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_xi.h>

static bool
plt_writable(struct sce_obj *obj, vm_offset_t at, size_t size)
{
 int i;
 if ((at & 7) != 0)
  return (false);
 for (i = 0; i < obj->nwsegs; i++)
  if (at >= obj->wsegs[i].start && at <= obj->wsegs[i].end &&
      size <= obj->wsegs[i].end - at)
   return (true);
 return (false);
}

/* Validate both possible representations by their actual jump target.
 * A large executable's image-relative PLT VA can overlap its relocated
 * text span; numerical range alone cannot distinguish the two. */
static bool
sce_plt_candidate(struct sce_obj *obj, const Elf64_Rela *r, size_t index,
    vm_offset_t cont)
{
 vm_offset_t start, zero;
 unsigned char entry[16], header[12];
 int32_t disp, jump, push, indirect;
 uint32_t ordinal;
 /* READ 11.00 SysCore/Ipmi: the initial GOT value points at a
  * jump-only PLT entry, with no continuation. Supply owned RX context
  * thunks without changing a single Sony text byte. */
 if (cont >= obj->text_start && cont <= obj->text_end &&
     obj->text_end - cont >= 6 && copyin((void *)cont, entry, 6) == 0 &&
     entry[0] == 0xff && entry[1] == 0x25) {
  memcpy(&disp, entry + 2, 4);
  if (cont + 6 + (int64_t)disp == obj->base + r->r_offset) {
   obj->plt_compact[index] = true;
   return (true);
  }
 }
 if (cont < obj->text_start + 6 || cont > obj->text_end ||
     obj->text_end - cont < 10)
  return (false);
 start = cont - 6;
 if (copyin((void *)start, entry, sizeof(entry)) != 0 ||
     entry[0] != 0xff || entry[1] != 0x25 ||
     entry[6] != 0x68 || entry[11] != 0xe9)
  return (false);
 memcpy(&disp, entry + 2, 4);
 memcpy(&ordinal, entry + 7, 4);
 memcpy(&jump, entry + 12, 4);
 if (start + 6 + (int64_t)disp != obj->base + r->r_offset || ordinal != index)
  return (false);
 zero = start + 16 + (int64_t)jump;
 if (zero < obj->text_start || zero > obj->text_end ||
     obj->text_end - zero < sizeof(header) ||
     copyin((void *)zero, header, sizeof(header)) != 0 ||
     header[0] != 0xff || header[1] != 0x35 ||
     header[6] != 0xff || header[7] != 0x25)
  return (false);
 memcpy(&push, header + 2, 4);
 memcpy(&indirect, header + 8, 4);
 if (zero + 6 + (int64_t)push != obj->pltgot + 8 ||
     zero + 12 + (int64_t)indirect != obj->pltgot + 16)
  return (false);
 obj->plt_cont[index] = cont;
 return (true);
}

void
sce_dynlib_plt_record(struct thread *td __unused, struct sce_obj *obj,
    const Elf64_Rela *r, size_t index)
{
 uint64_t raw;
 if (index >= obj->njmprel || obj->plt_cont[index] != 0 || obj->pltgot == 0 ||
     !plt_writable(obj, obj->pltgot, 24) ||
     copyin((void *)(obj->base + r->r_offset), &raw, sizeof(raw)) != 0)
  return;
 if (raw <= VM_MAXUSER_ADDRESS - obj->base &&
     sce_plt_candidate(obj, r, index, obj->base + raw))
  return;
 if (raw <= VM_MAXUSER_ADDRESS)
  (void)sce_plt_candidate(obj, r, index, raw);
}

int
sce_dynlib_plt_setup(struct thread *td, struct sce_proc *sp, struct sce_obj *obj)
{
 /* PLT0 pushes handle, the entry pushes JMPREL ordinal. Syscall 601's
  * private OPLT operation logs and delivers SIGBUS. If a signal handler
  * returns here, repeat the same synchronous fault, without another log.
  * mov (%rsp),%rsi; mov 8(%rsp),%rdx; mov $OPLT,%edi;
  * mov $601,%eax; syscall; jmp start. These bytes are our own code. */
 static const unsigned char stub[] = {
  0x48, 0x8b, 0x34, 0x24, 0x48, 0x8b, 0x54, 0x24, 0x08,
  0xbf, 0x54, 0x4c, 0x50, 0x4f, 0xb8, 0x59, 0x02, 0x00, 0x00,
  0x0f, 0x05, 0xeb, 0xe9
 };
 vm_map_t map = &td->td_proc->p_vmspace->vm_map;
 vm_offset_t at;
 size_t i, size, count = obj->njmprel + obj->nplt_rela;
 unsigned char thunk[32];
 uint64_t words[2];
 bool native = false;
 int error;

 if (obj->plt_ready)
  return (0);
 /* Owned thunks (including RELA slots) carry their own context and do
  * not require reserved GOT words. Native PLT0 continuations do. */
 for (i = 0; i < count; i++)
  if (obj->plt_cont[i] != 0 && !obj->plt_compact[i]) native = true;
 if (native && !plt_writable(obj, obj->pltgot, 24))
  return (ENOEXEC);
 if (sp->aspace->resolver_stub == 0) {
  at = 0x100000000UL;
  error = vm_map_find(map, NULL, 0, &at, SCE_PAGE_SIZE, 0,
      VMFS_ALIGNED_SPACE(SCE_PAGE_SHIFT), VM_PROT_READ | VM_PROT_WRITE,
      VM_PROT_ALL, 0);
  if (error != KERN_SUCCESS)
   return (ENOMEM);
  /* Covers all fills, RX publication and failure removals below. */
  sce_xi_dynlib_range(td, at, SCE_PAGE_SIZE, XI_DYNLIB_FRESH);
  error = copyout(stub, (void *)at, sizeof(stub));
  if (error == 0 && vm_map_protect(map, at, at + SCE_PAGE_SIZE,
      VM_PROT_READ | VM_PROT_EXECUTE, VM_PROT_READ | VM_PROT_EXECUTE,
      VM_MAP_PROTECT_SET_PROT | VM_MAP_PROTECT_SET_MAXPROT) != KERN_SUCCESS)
   error = EACCES;
  if (error != 0) {
   (void)vm_map_remove(map, at, at + SCE_PAGE_SIZE);
   return (error);
  }
  sp->aspace->resolver_stub = at;
 }
 if (obj->plt_thunks == 0) {
  for (i = 0; i < count && !obj->plt_compact[i]; i++)
   ;
  if (i != count) {
   size = roundup2(count * sizeof(thunk), SCE_PAGE_SIZE);
   at = 0x100000000UL;
   error = vm_map_find(map, NULL, 0, &at, size, 0,
       VMFS_ALIGNED_SPACE(SCE_PAGE_SHIFT), VM_PROT_READ | VM_PROT_WRITE,
       VM_PROT_ALL, 0);
   if (error != KERN_SUCCESS) return (ENOMEM);
   /* Record the whole reservation before any potentially partial fill. */
   sce_xi_dynlib_range(td, at, size, XI_DYNLIB_FRESH);
   for (i = 0; i < count; i++) {
    if (!obj->plt_compact[i]) continue;
    /* push ordinal; push handle; movabs dispatcher,%rax; jmp *%rax */
    uint32_t ordinal = i, handle = obj->handle;
    memset(thunk, 0xcc, sizeof(thunk));
    thunk[0] = 0x68; memcpy(thunk + 1, &ordinal, 4);
    thunk[5] = 0x68; memcpy(thunk + 6, &handle, 4);
    thunk[10] = 0x48; thunk[11] = 0xb8;
    memcpy(thunk + 12, &sp->aspace->resolver_stub, 8);
    thunk[20] = 0xff; thunk[21] = 0xe0;
    if (copyout(thunk, (void *)(at + i * sizeof(thunk)), sizeof(thunk)) != 0) {
     (void)vm_map_remove(map, at, at + size);
     return (EFAULT);
    }
   }
   if (vm_map_protect(map, at, at + size,
       VM_PROT_READ | VM_PROT_EXECUTE, VM_PROT_READ | VM_PROT_EXECUTE,
       VM_MAP_PROTECT_SET_PROT | VM_MAP_PROTECT_SET_MAXPROT) != KERN_SUCCESS) {
    (void)vm_map_remove(map, at, at + size);
    return (EACCES);
   }
   obj->plt_thunks = at;
   obj->plt_thunks_end = at + size;
   for (i = 0; i < count; i++)
    if (obj->plt_compact[i]) obj->plt_cont[i] = at + i * sizeof(thunk);
  }
 }
 words[0] = (uint32_t)obj->handle;
 words[1] = sp->aspace->resolver_stub;
 /* No context-bearing continuation is published until setup succeeds.
  * These reserved GOT words never point into a load's transient provider. */
 if (native) {
  sce_xi_dynlib_range(td, obj->pltgot + 8, sizeof(words), 0);
  if (proc_writemem(td, td->td_proc, obj->pltgot + 8, words,
      sizeof(words)) != sizeof(words))
   return (EFAULT);
 }
 obj->plt_ready = true;
 return (0);
}
