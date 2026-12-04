/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Per-image decisions, not process ABI. S12, PS5 firmware 7.00:
 * docs/research/s12-format-prospero.md sections 2, 3 and 5.
 * Include after ELF, sce.h and sce_dynlib.h constants (also host tested).
 */
#ifndef _COMPAT_SCE_SCE_FORMAT_H_
#define _COMPAT_SCE_SCE_FORMAT_H_

static inline bool
sce_format_prospero(const Elf64_Phdr *ph, size_t count)
{
	bool dynamic = false;
	size_t i;

	for (i = 0; i < count; i++) {
		if (ph[i].p_type == PT_SCE_DYNLIBDATA)
			return (false);
		if (ph[i].p_type == PT_DYNAMIC)
			dynamic = true;
	}
	return (dynamic);
}

static inline bool
sce_format_mapped(bool prospero, const Elf64_Phdr *ph)
{
	/* GNU RELRO describes a subset of a LOAD, never another mapping.
	 * The permissionless LOAD shares the last BSS page: file reads only. */
	if (prospero)
		return (ph->p_type == PT_LOAD &&
		    (ph->p_flags & (PF_R | PF_W | PF_X)) != 0);
	return (ph->p_type == PT_LOAD || ph->p_type == PT_SCE_RELRO);
}

/* Normalize only PS5's tags; keep the Orbis switch and values unchanged. */
static inline int64_t
sce_format_tag(bool prospero, int64_t tag)
{
	if (!prospero)
		return (tag);
	switch (tag) {
	case DT_STRTAB: return (DT_SCE_STRTAB);
	case DT_STRSZ: return (DT_SCE_STRSZ);
	case DT_SYMTAB: return (DT_SCE_SYMTAB);
	case DT_SYMENT: return (DT_SCE_SYMENT);
	case DT_RELA: return (DT_SCE_RELA);
	case DT_RELASZ: return (DT_SCE_RELASZ);
	case DT_RELAENT: return (DT_SCE_RELAENT);
	case DT_JMPREL: return (DT_SCE_JMPREL);
	case DT_PLTRELSZ: return (DT_SCE_PLTRELSZ);
	case DT_PLTREL: return (DT_SCE_PLTREL);
	case DT_PLTGOT: return (DT_SCE_PLTGOT);
	case DT_HASH: return (DT_SCE_HASH);
	case 0x61000041: return (DT_SCE_ORIGINAL_FILENAME);
	case 0x61000043: return (DT_SCE_MODULE_INFO);
	case 0x61000045: return (DT_SCE_NEEDED_MODULE);
	case 0x61000047: return (DT_SCE_EXPORT_LIB);
	case 0x61000049: return (DT_SCE_IMPORT_LIB);
	default: return (tag);
	}
}
#endif
