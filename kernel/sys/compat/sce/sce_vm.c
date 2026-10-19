/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * 16 KiB pages for Sony processes (chapter 05, S07), entirely in the
 * personality: the kernel's PAGE_SIZE stays 4 KiB, and the syscalls that
 * expose page granularity apply FreeBSD's own rules with a 16 KiB page.
 *
 *  - mmap: the file offset's in-page part is kept as FreeBSD does (the
 *    result carries it), lengths round up to 16 KiB, a MAP_FIXED address
 *    whose in-page offset differs from the file offset's fails EINVAL, and
 *    a placement chosen by the kernel is 16 KiB aligned (MAP_ALIGNED(14),
 *    which kern_mmap already supports; no vm change), MAP_ALIGNED_SUPER
 *    included (below).
 *  - munmap, mprotect: the range is widened to whole 16 KiB pages, as
 *    FreeBSD widens it to whole 4 KiB pages (round the address down, the
 *    end up); no error for a misaligned address. A widened range that
 *    wraps fails EINVAL (op-s98.14). Widening is safe because no two
 *    mappings of a Sony process share a 16 KiB page: images and modules
 *    are laid out in 16 KiB pages (sce_dynlib.c), mmap places on them and
 *    maps MAP_STACK as one plain mapping (below), and the stack and shared
 *    page sit on their own (orbis_sysvec.c, imgact_sce.c).
 *  - hw.pagesize reads 16384 (sysctl adapter); AT_PAGESZ and AT_PAGESIZES
 *    come from imgact_sce / the personality's auxv writer.
 *
 * ASSUMED, not measured: that the console behaves like FreeBSD at 16 KiB
 * (its kernel descends from FreeBSD 9); tests/experiments/pages16k.c is
 * the console check.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/sysctl.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>

#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

/*
 * FreeBSD's mmap(2) protection and flag bits that mean the same on the
 * console, the only ones passed on. Not here, on purpose (READ, libkernel
 * 11.00 wrappers, S07): 0x2000 is Sony's "MAP_SYSTEM" (MapNamedSystem-
 * FlexibleMemory), not FreeBSD's MAP_GUARD; 0x80, 0x100, 0x200000 and
 * 0x400000 and prot 0x10/0x20 (GPU) are Sony's too. They are logged and
 * fail until S02 implements them. MAP_EXCL (0x4000) is FreeBSD's; whether
 * the console has it is not known (FreeBSD 9 did not).
 */
#define	SCE_PROT_KNOWN		(PROT_READ | PROT_WRITE | PROT_EXEC)
#define	SCE_MAP_KNOWN		(MAP_SHARED | MAP_PRIVATE | MAP_FIXED |	\
	MAP_HASSEMAPHORE | MAP_STACK | MAP_NOSYNC | MAP_ANON |		\
	MAP_EXCL | MAP_NOCORE | MAP_PREFAULT_READ | MAP_32BIT |		\
	MAP_ALIGNMENT_MASK)

/*
 * 477 mmap. The number and arity are FreeBSD's (orbdata: export mmap,
 * BPE9s9vQQXo, reaches 477 with six arguments). Sony's own prot and flag
 * bits are not implemented: they are logged and fail EINVAL (chapter 03).
 */
int
sys_orbis_mmap(struct thread *td, struct orbis_mmap_args *uap)
{
	struct mmap_req mr;
	vm_offset_t addr = (uintptr_t)uap->addr;
	off_t pos = uap->pos;
	size_t size, pageoff;
	int flags = uap->flags, align, error;

	if ((uap->prot & ~SCE_PROT_KNOWN) != 0 ||
	    (flags & ~SCE_MAP_KNOWN) != 0) {
		sce_unsupported(td, "mmap", "prot %#x flags %#x",
		    uap->prot, flags);
		return (EINVAL);
	}
	if (uap->len == 0)
		return (EINVAL);
	/* libkernel's flexible-memory wrappers send MAP_ANON with neither
	 * MAP_SHARED nor MAP_PRIVATE (READ 0x17340); FreeBSD 15 rejects that,
	 * FreeBSD before 11 treated it as private. */
	if ((flags & (MAP_SHARED | MAP_PRIVATE)) == 0)
		flags |= MAP_PRIVATE;
	/*
	 * MAP_STACK: libkernel maps a thread stack with flags 0x400 alone and
	 * fd -1, then places its own named "stack guard" with a second,
	 * MAP_FIXED mmap (orbdata, libkernel 11.00, function 0xd550). FreeBSD
	 * 15 would make a grow-down region with a 4 KiB kernel guard at its
	 * bottom and 124 KiB of stack above it in one 16 KiB page, so a widened
	 * munmap or mprotect of the stack would reach the guard (op-s98.14).
	 * Map it as one plain anonymous mapping instead, after FreeBSD's own
	 * checks for MAP_STACK (kern_mmap). Native processes do not come here.
	 */
	/*
	 * FreeBSD's order (kern_mmap): an explicit MAP_ANON needs fd -1 and
	 * offset 0 before MAP_STACK is looked at, so the offset MAP_STACK
	 * clears below cannot hide a bad one.
	 */
	if ((flags & MAP_ANON) != 0 && (uap->fd != -1 || pos != 0))
		return (EINVAL);
	if ((flags & MAP_STACK) != 0) {
		if (uap->fd != -1 ||
		    (uap->prot & (PROT_READ | PROT_WRITE)) !=
		    (PROT_READ | PROT_WRITE))
			return (EINVAL);
		flags = (flags & ~MAP_STACK) | MAP_ANON;
		pos = 0;
	}

	pageoff = pos & SCE_PAGE_MASK;
	pos -= pageoff;
	size = roundup2(uap->len + pageoff, SCE_PAGE_SIZE);
	if (size < uap->len)
		return (ENOMEM);

	if ((flags & MAP_FIXED) != 0) {
		addr -= pageoff;
		if ((addr & SCE_PAGE_MASK) != 0)
			return (EINVAL);
	} else {
		/*
		 * A placement the kernel chooses lands on a 16 KiB page, by an
		 * explicit alignment: vm_map_find applies it after every
		 * search, including kern_mmap's and vm_map_find_min's hints
		 * past RLIMIT_DATA, which are rounded to 4 KiB only.
		 * MAP_ALIGNED_SUPER carries no alignment of its own
		 * (pmap_align_superpage does nothing below 2 MiB, and above it
		 * follows the object's offset and colour), so it becomes 2 MiB
		 * from 2 MiB up and 16 KiB below (op-s98.14).
		 */
		align = flags & MAP_ALIGNMENT_MASK;
		if (align == MAP_ALIGNED_SUPER)
			align = size >= NBPDR ? MAP_ALIGNED(PDRSHIFT) :
			    MAP_ALIGNED(SCE_PAGE_SHIFT);
		else if ((align >> MAP_ALIGNMENT_SHIFT) < SCE_PAGE_SHIFT)
			align = MAP_ALIGNED(SCE_PAGE_SHIFT);
		flags = (flags & ~MAP_ALIGNMENT_MASK) | align;
		addr = roundup2(addr, SCE_PAGE_SIZE);
	}

	mr = (struct mmap_req){
		.mr_hint = addr,
		.mr_len = size,
		.mr_prot = uap->prot,
		.mr_flags = flags,
		.mr_fd = uap->fd,
		.mr_pos = pos,
	};
	error = kern_mmap(td, &mr);
	if (error == 0)
		td->td_retval[0] += pageoff;
	return (error);
}

/*
 * The whole 16 KiB pages [addr, addr + len) touches. A length that wraps
 * once widened, or an end that wraps, fails EINVAL (op-s98.14). The rest is
 * FreeBSD's: kern_munmap refuses a range outside the map, and kern_mprotect
 * clamps it to the map (vm_map_protect), which is safe because no two
 * mappings of a Sony process share a 16 KiB page.
 */
static int
sce_page_range(uintptr_t addr0, size_t len, uintptr_t *addrp, size_t *sizep)
{
	uintptr_t addr = rounddown2(addr0, SCE_PAGE_SIZE);
	size_t size = roundup2(len + (addr0 - addr), SCE_PAGE_SIZE);

	if (size < len || addr + size < addr)
		return (EINVAL);
	*addrp = addr;
	*sizep = size;
	return (0);
}

/* 73 munmap: FreeBSD's rules at 16 KiB (orbdata: munmap, UqDGjXA5yUM). */
int
sys_orbis_munmap(struct thread *td, struct orbis_munmap_args *uap)
{
	uintptr_t addr;
	size_t size;
	int error;

	if (uap->len == 0)
		return (EINVAL);
	error = sce_page_range((uintptr_t)uap->addr, uap->len, &addr, &size);
	if (error != 0)
		return (error);
	return (kern_munmap(td, addr, size));
}

/* 74 mprotect: FreeBSD's rules at 16 KiB (orbdata: mprotect, YQOfxL4QfeU). */
int
sys_orbis_mprotect(struct thread *td, struct orbis_mprotect_args *uap)
{
	uintptr_t addr;
	size_t size;
	int error;

	error = sce_page_range((uintptr_t)uap->addr, uap->len, &addr, &size);
	if (error != 0)
		return (error);
	return (kern_mprotect(td, addr, size, uap->prot, 0));
}

/*
 * 202 __sysctl: FreeBSD's, except hw.pagesize (CTL_HW, HW_PAGESIZE), which
 * reads 16384 for a Sony process. Whether Sony code reads it at all is in
 * docs/research/s07-*.md.
 */
_Static_assert(sizeof(struct orbis_sysctl_args) == sizeof(struct __sysctl_args),
    "orbis_sysctl_args is __sysctl_args");

int
sys_orbis_sysctl(struct thread *td, struct orbis_sysctl_args *uap)
{
	int name[2], val = SCE_PAGE_SIZE, error;
	size_t len;

	if (uap->namelen == 2 && uap->newlen == 0 &&
	    copyin(uap->name, name, sizeof(name)) == 0 &&
	    name[0] == CTL_HW && name[1] == HW_PAGESIZE) {
		/* As userland_sysctl(): no length means a 0-byte buffer. */
		if (uap->oldlenp == NULL)
			return (uap->old != NULL ? ENOMEM : 0);
		if (uap->old != NULL) {
			error = copyin(uap->oldlenp, &len, sizeof(len));
			if (error != 0)
				return (error);
			if (len < sizeof(val))
				return (ENOMEM);
			error = copyout(&val, uap->old, sizeof(val));
			if (error != 0)
				return (error);
		}
		len = sizeof(val);
		return (copyout(&len, uap->oldlenp, sizeof(len)));
	}
	return (sys___sysctl(td, (struct __sysctl_args *)uap));
}
