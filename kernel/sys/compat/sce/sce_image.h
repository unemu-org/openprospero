/*-
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef _COMPAT_SCE_SCE_IMAGE_H_
#define	_COMPAT_SCE_SCE_IMAGE_H_

#include <sys/elf64.h>
#include <sys/uio.h>

#define	SCE_SELF_MAGIC		0x1d3d154f
#define	SCE_MAX_PHDRS		64
#define	SCE_SELF_MAX_ENTRIES	(SCE_MAX_PHDRS * 2)
#define	SCE_IMAGE_MAX_OFFSET	(1024 * 1024 * 1024ULL)

struct thread;
struct vnode;

/*
 * Bounded view of a vnode; never a reconstructed ELF buffer. The caller
 * holds a vnode lock and a text reference throughout open and all reads.
 */
struct sce_image {
	struct vnode	*vp;
	uint64_t	file_size;
	uint64_t	header_offset, header_size;
	bool		self;
	bool		prospero; /* format of this image, independent of personality */
	uint32_t	compiled_sdk_version; /* validated ProcParam SDK word; absent: 0 (ASSUMED) */
	Elf64_Ehdr	ehdr;
	/* Validated loader view: redundant SELF LOADs become PT_NULL. */
	Elf64_Phdr	phdr[SCE_MAX_PHDRS];
	struct {
		uint64_t off, len, physical;
	} ranges[SCE_MAX_PHDRS];
	int		nranges;
};

int	sce_image_open(struct thread *, struct vnode *, struct sce_image *);
/* ET_EXEC: valid procparam in the Sony jail only; otherwise native ELF. */
int	sce_image_probe_exec(struct thread *, struct vnode *, const Elf64_Ehdr *,
    bool);
bool	sce_image_exec(const struct sce_image *);
const Elf64_Phdr *sce_image_text(const struct sce_image *);
int	sce_image_read(struct thread *, const struct sce_image *, uint64_t,
    void *, size_t, enum uio_seg);

#endif /* !_COMPAT_SCE_SCE_IMAGE_H_ */
