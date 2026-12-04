/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Plain ELF and the explicit, unencrypted OpenOrbis fake SELF profile.
 * Container offsets and logical ELF offsets are separate address spaces.
 * Signatures, digests and PAID confer no authority. No decryption exists.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/limits.h>
#include <sys/malloc.h>
#include <sys/proc.h>
#include <sys/vnode.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_image.h>
#include <compat/sce/sce_format.h>

struct sce_self_header {
	uint32_t magic;
	uint8_t version, mode, endian, attributes;
	uint32_t key_type;
	uint16_t header_size, meta_size;
	uint64_t file_size;
	uint16_t nentries, flags;
	uint32_t reserved;
};

struct sce_self_entry {
	uint64_t properties, offset, filesz, memsz;
};

CTASSERT(sizeof(struct sce_self_header) == 0x20);
CTASSERT(sizeof(struct sce_self_entry) == 0x20);

/*
 * READ: libkernel_sys 11.00, sceKernelGetCompiledSdkVersion at 0x1b4d3:
 * size >= 0x14, ORBI at +8, nonzero version at +0xc; SDK is at +0x10.
 * Also bound the advertised size by the file-backed PHDR, before use.
 */
struct sce_procparam_header {
	uint64_t size;
	uint32_t magic, version;
};

static bool
sce_procparam_valid(const struct sce_procparam_header *pp, const Elf64_Phdr *ph)
{
	return (ph->p_filesz >= 0x14 && ph->p_filesz <= ph->p_memsz &&
	    pp->size >= 0x14 && pp->size <= ph->p_filesz &&
	    pp->magic == 0x4942524f && pp->version != 0);
}

static bool
sce_range(uint64_t size, uint64_t off, uint64_t len)
{
	return (off <= size && len <= size - off);
}

/*
 * Do not subject unmarked native ELF to Sony's alignment/format checks.
 * Scan the complete, file-bounded PHDR table, including tables too large
 * for our loader: a marked image must fail here rather than run natively.
 * e_phnum bounds this allocation to less than 4 MiB. No VM changes.
 */
int
sce_image_probe_exec(struct thread *td, struct vnode *vp,
    const Elf64_Ehdr *eh, bool sony_jail)
{
	Elf64_Phdr *ph;
	struct sce_procparam_header pp;
	struct vattr va;
	ssize_t resid;
	size_t len;
	int error, i, match;

	/* ET_EXEC is ambiguous outside the explicitly selected Sony jail. */
	if (!sony_jail || eh->e_phentsize != sizeof(*ph) || eh->e_phnum == 0 ||
	    eh->e_phoff < sizeof(*eh))
		return (-1);
	error = VOP_GETATTR(vp, &va, td->td_ucred);
	if (error != 0)
		return (error);
	len = (size_t)eh->e_phnum * sizeof(*ph);
	if (va.va_size < 0 || !sce_range(va.va_size, eh->e_phoff, len) ||
	    eh->e_phoff > OFF_MAX)
		return (-1);
	ph = malloc(len, M_TEMP, M_WAITOK);
	error = vn_rdwr(UIO_READ, vp, ph, len, (off_t)eh->e_phoff,
	    UIO_SYSSPACE, IO_NODELOCKED, td->td_ucred, NOCRED, &resid, td);
	match = -1;
	if (error == 0 && resid == 0) {
		for (i = 0; i < eh->e_phnum; i++) {
			if (ph[i].p_type != PT_SCE_PROCPARAM ||
			    ph[i].p_filesz < 0x14 || ph[i].p_offset > OFF_MAX ||
			    !sce_range(va.va_size, ph[i].p_offset, ph[i].p_filesz))
				continue;
			error = vn_rdwr(UIO_READ, vp, &pp, sizeof(pp),
			    (off_t)ph[i].p_offset, UIO_SYSSPACE, IO_NODELOCKED,
			    td->td_ucred, NOCRED, &resid, td);
			if (error != 0)
				break;
			if (resid == 0 && sce_procparam_valid(&pp, &ph[i])) {
				match = 0;
				break;
			}
		}
	}
	free(ph, M_TEMP);
	return (error != 0 ? error : match);
}

/* Shared exec-role classification after sce_image_open validates the view. */
bool
sce_image_exec(const struct sce_image *im)
{
	int i;

	if (im->ehdr.e_type != ET_EXEC && im->ehdr.e_type != ET_SCE_EXEC &&
	    im->ehdr.e_type != ET_SCE_EXEC_ASLR)
		return (false);
	for (i = 0; i < im->ehdr.e_phnum; i++)
		if (im->phdr[i].p_type == PT_SCE_PROCPARAM)
			return (true);
	return (false);
}

/* vp is locked. A short read is a format error, never zero-filled data. */
static int
sce_image_physical(struct thread *td, const struct sce_image *im, uint64_t off,
    void *buf, size_t len, enum uio_seg seg)
{
	ssize_t resid;
	int error;

	if (!sce_range(im->file_size, off, len) || off > OFF_MAX ||
	    len > INT_MAX)
		return (ENOEXEC);
	error = vn_rdwr(UIO_READ, im->vp, buf, len, (off_t)off, seg,
	    IO_NODELOCKED, td->td_ucred, NOCRED, &resid, td);
	return (error == 0 && resid != 0 ? ENOEXEC : error);
}

int
sce_image_read(struct thread *td, const struct sce_image *im, uint64_t off,
    void *buf, size_t len, enum uio_seg seg)
{
	const char *why = "short or invalid image read";
	uint64_t physical;
	int error, i;

	physical = off;
	if (!im->self)
		goto read;
	for (i = 0; i < im->nranges; i++) {
		if (off < im->ranges[i].off ||
		    !sce_range(im->ranges[i].len, off - im->ranges[i].off, len))
			continue;
		physical = im->ranges[i].physical + (off - im->ranges[i].off);
		goto read;
	}
	if (!sce_range(im->header_size, off, len)) {
		why = "uncovered SELF logical read";
		error = ENOEXEC;
		goto out;
	}
	physical = im->header_offset + off;
read:
	error = sce_image_physical(td, im, physical, buf, len, seg);
out:
	if (error == ENOEXEC)
		sce_dynlib_refused(td, im->self ? "SELF" : "ELF", why);
	return (error);
}

static bool
sce_self_data(const Elf64_Phdr *ph)
{
	return (ph->p_type == PT_LOAD || ph->p_type == PT_SCE_RELRO ||
	    ph->p_type == PT_SCE_DYNLIBDATA);
}

static bool
sce_self_provider_ok(const Elf64_Phdr *ph)
{
	return (sce_self_data(ph) || ph->p_type == PT_SCE_COMMENT);
}

/* OpenOrbis can emit the same LOAD twice, with separate SELF payloads. */
static bool
sce_self_same_load(const Elf64_Phdr *a, const Elf64_Phdr *b)
{
	return (a->p_type == PT_LOAD && b->p_type == PT_LOAD &&
	    a->p_flags == b->p_flags && a->p_offset == b->p_offset &&
	    a->p_vaddr == b->p_vaddr && a->p_paddr == b->p_paddr &&
	    a->p_filesz == b->p_filesz && a->p_memsz == b->p_memsz &&
	    a->p_align == b->p_align);
}

/* Compare the whole duplicate, using bounded storage and checked vnode reads. */
static int
sce_self_compare(struct thread *td, const struct sce_image *im, uint64_t a,
    uint64_t b, uint64_t len)
{
	char *buf;
	size_t chunk;
	int error = 0;

	buf = malloc(2 * SCE_PAGE_SIZE, M_TEMP, M_WAITOK);
	while (len != 0) {
		chunk = MIN(len, SCE_PAGE_SIZE);
		error = sce_image_physical(td, im, a, buf, chunk, UIO_SYSSPACE);
		if (error != 0)
			break;
		error = sce_image_physical(td, im, b, buf + SCE_PAGE_SIZE,
		    chunk, UIO_SYSSPACE);
		if (error != 0)
			break;
		if (memcmp(buf, buf + SCE_PAGE_SIZE, chunk) != 0) {
			error = ENOEXEC;
			break;
		}
		a += chunk;
		b += chunk;
		len -= chunk;
	}
	free(buf, M_TEMP);
	return (error);
}

/* The first LOAD X defines text, even when empty; never fall through to another. */
const Elf64_Phdr *
sce_image_text(const struct sce_image *im)
{
	int i;

	for (i = 0; i < im->ehdr.e_phnum; i++) {
		if (im->phdr[i].p_type == PT_LOAD &&
		    (im->phdr[i].p_flags & PF_X) != 0)
			return (&im->phdr[i]);
	}
	return (NULL);
}

/* Structural mapping checks shared by ELF and SELF, before exec changes VM. */
static const char *
sce_image_structure(const struct sce_image *im)
{
	const Elf64_Phdr *ph, *other, *text;
	uint64_t lo = UINT64_MAX, hi = 0, end;
	int dynamic = 0, dynlibdata = 0, procparam = 0, tls = 0, i, j;

	for (i = 0; i < im->ehdr.e_phnum; i++) {
		ph = &im->phdr[i];
		if (ph->p_type == PT_TLS &&
		    (++tls != 1 || ph->p_filesz > ph->p_memsz ||
		    ph->p_memsz > SCE_DYNLIB_MAX_TLS ||
		    ph->p_align > SCE_DYNLIB_MAX_TLS_ALIGN ||
		    !powerof2(MAX(ph->p_align, 1))))
			return ("a second or malformed PT_TLS");
		if (im->ehdr.e_type == ET_EXEC &&
		    (ph->p_type == PT_INTERP || ph->p_type == PT_DYNAMIC ||
		    ph->p_type == PT_SCE_DYNLIBDATA))
			return ("static ET_EXEC has an interpreter or dynamic tables");
		if (ph->p_type == PT_SCE_PROCPARAM) {
			if (++procparam != 1 || ph->p_filesz == 0 ||
			    ph->p_filesz > ph->p_memsz)
				return ("duplicate, empty or malformed process parameters");
			for (j = 0; j < im->ehdr.e_phnum; j++) {
				other = &im->phdr[j];
				if (other->p_type == PT_LOAD &&
				    (other->p_flags & PF_R) != 0 &&
				    ph->p_vaddr >= other->p_vaddr &&
				    sce_range(other->p_filesz,
				    ph->p_vaddr - other->p_vaddr, ph->p_filesz) &&
				    ph->p_offset >= other->p_offset &&
				    ph->p_offset - other->p_offset ==
				    ph->p_vaddr - other->p_vaddr)
					break;
			}
			if (j == im->ehdr.e_phnum)
				return ("process parameters outside a file-backed LOAD");
		}
		if (ph->p_type == PT_DYNAMIC) {
			if (++dynamic != 1 || ph->p_filesz == 0 ||
			    ph->p_filesz % sizeof(Elf64_Dyn) != 0)
				return ("duplicate, empty or partial PT_DYNAMIC");
		}
		if (ph->p_type == PT_SCE_DYNLIBDATA &&
		    (++dynlibdata != 1 || ph->p_filesz == 0))
			return ("duplicate or empty PT_SCE_DYNLIBDATA");
		if (!sce_format_mapped(im->prospero, ph))
			continue;
		if (ph->p_filesz > ph->p_memsz)
			return ("a segment with p_filesz above p_memsz");
		if (ph->p_memsz == 0)
			continue;
		if ((ph->p_vaddr & SCE_PAGE_MASK) != 0 ||
		    (ph->p_offset & SCE_PAGE_MASK) != 0)
			return ("a segment not on a 16 KiB page");
		if (ph->p_vaddr > VM_MAXUSER_ADDRESS ||
		    ph->p_memsz > VM_MAXUSER_ADDRESS - ph->p_vaddr)
			return ("a segment beyond the user address space");
		end = roundup2(ph->p_vaddr + ph->p_memsz, SCE_PAGE_SIZE);
		for (j = 0; j < i; j++) {
			other = &im->phdr[j];
			if (sce_format_mapped(im->prospero, other) &&
			    other->p_memsz != 0 && ph->p_vaddr <
			    roundup2(other->p_vaddr + other->p_memsz, SCE_PAGE_SIZE) &&
			    other->p_vaddr < end)
				return ("overlapping segments");
		}
		lo = MIN(lo, ph->p_vaddr);
		hi = MAX(hi, end);
	}
	if (!im->prospero && (dynamic == 0) != (dynlibdata == 0))
		return ("PT_DYNAMIC or PT_SCE_DYNLIBDATA missing");
	if (im->prospero) {
		const Elf64_Phdr *metadata = NULL;

		for (i = 0; i < im->ehdr.e_phnum; i++) {
			ph = &im->phdr[i];
			if (ph->p_type != PT_LOAD ||
			    (ph->p_flags & (PF_R | PF_W | PF_X)) != 0)
				continue;
			if (metadata != NULL || ph->p_filesz == 0 ||
			    ph->p_filesz > ph->p_memsz ||
			    ph->p_filesz > SCE_DYNLIB_MAX_DYNDATA ||
			    ph->p_vaddr > VM_MAXUSER_ADDRESS ||
			    ph->p_memsz > VM_MAXUSER_ADDRESS - ph->p_vaddr)
				return ("invalid Prospero metadata LOAD");
			metadata = ph;
		}
		if (metadata == NULL)
			return ("PT_DYNAMIC or PT_SCE_DYNLIBDATA missing");
		for (i = 0; i < im->ehdr.e_phnum; i++) {
			ph = &im->phdr[i];
			if (ph->p_type == PT_DYNAMIC &&
			    (ph->p_vaddr < metadata->p_vaddr ||
			    !sce_range(metadata->p_filesz,
			    ph->p_vaddr - metadata->p_vaddr, ph->p_filesz) ||
			    ph->p_offset < metadata->p_offset ||
			    ph->p_offset - metadata->p_offset !=
			    ph->p_vaddr - metadata->p_vaddr))
				return ("PT_DYNAMIC outside Prospero metadata LOAD");
			if (ph->p_type != PT_GNU_RELRO)
				continue;
			if (ph->p_filesz > ph->p_memsz ||
			    (ph->p_vaddr & SCE_PAGE_MASK) != 0 ||
			    (ph->p_memsz & SCE_PAGE_MASK) != 0)
				return ("invalid Prospero RELRO");
			for (j = 0; j < im->ehdr.e_phnum; j++) {
				other = &im->phdr[j];
				if (other->p_type == PT_LOAD &&
				    (other->p_flags & PF_W) != 0 &&
				    ph->p_vaddr >= other->p_vaddr &&
				    sce_range(roundup2(other->p_memsz, SCE_PAGE_SIZE),
				    ph->p_vaddr - other->p_vaddr, ph->p_memsz) &&
				    sce_range(other->p_filesz,
				    ph->p_vaddr - other->p_vaddr, ph->p_filesz) &&
				    ph->p_offset >= other->p_offset &&
				    ph->p_offset - other->p_offset ==
				    ph->p_vaddr - other->p_vaddr)
					break;
			}
			if (j == im->ehdr.e_phnum)
				return ("Prospero RELRO outside writable LOAD");
		}
	}
	if (hi <= lo || hi - lo > SCE_IMAGE_MAX_OFFSET)
		return ("no mapped segment, or a span above 1 GiB");
	for (i = 0; i < im->ehdr.e_phnum; i++) {
		ph = &im->phdr[i];
		if (ph->p_type == PT_TLS && (ph->p_vaddr < lo ||
		    ph->p_vaddr > hi || ph->p_filesz > hi - ph->p_vaddr))
			return ("a second or malformed PT_TLS");
	}
	text = sce_image_text(im);
	if ((im->ehdr.e_type == ET_EXEC || im->ehdr.e_type == ET_SCE_EXEC ||
	    im->ehdr.e_type == ET_SCE_EXEC_ASLR) &&
	    (text == NULL || im->ehdr.e_entry < text->p_vaddr ||
	    im->ehdr.e_entry - text->p_vaddr >= text->p_memsz))
		return ("entry is outside the text segment");
	return (NULL);
}

/* Container and structural checks precede exec_new_vmspace(). */
int
sce_image_open(struct thread *td, struct vnode *vp, struct sce_image *im)
{
	struct sce_self_header sh;
	struct sce_self_entry *se = NULL;
	struct sce_procparam_header pp;
	struct vattr va;
	Elf64_Ehdr *eh = &im->ehdr;
	Elf64_Phdr *ph, *other;
	uint64_t elf, end, exinfo, ptype, props, index, len, off;
	const char *why = "image attributes unavailable";
	const char *kind = "image";
	bool supplied[SCE_MAX_PHDRS] = { false };
	bool duplicate[SCE_MAX_PHDRS] = { false };
	int provider[SCE_MAX_PHDRS];
	int error, i, j, n;

	bzero(im, sizeof(*im));
	im->vp = vp;
	error = VOP_GETATTR(vp, &va, td->td_ucred);
	if (error != 0)
		goto out;
	why = "not a regular image file";
	if (vp->v_type != VREG || va.va_size < 0)
		goto bad;
	im->file_size = va.va_size;
	why = "truncated image header";
	error = sce_image_physical(td, im, 0, &sh, sizeof(sh), UIO_SYSSPACE);
	if (error != 0)
		goto out;
	im->self = sh.magic == SCE_SELF_MAGIC;
	kind = im->self ? "SELF" : "ELF";
	elf = 0;
	if (im->self) {
		why = "unsupported SELF profile";
		if (sh.version != 0 || sh.mode != 1 || sh.endian != 1 ||
		    sh.attributes != 0x12 || sh.key_type != 0x101 ||
		    sh.flags != 0x22 || sh.reserved != 0)
			goto bad;
		why = "SELF file size exceeds file";
		if (sh.file_size > im->file_size)
			goto bad;
		/* MEASURED (three files): trailer is PT_SCE_LIBVERSION data
		 * without a SELF entry; do not read or validate it.
		 * docs/research/t6-celeste-boot.md, Blocker 3. */
		im->file_size = sh.file_size;
		why = "invalid SELF entry count";
		if (sh.nentries == 0 ||
		    sh.nentries > SCE_SELF_MAX_ENTRIES || (sh.nentries & 1) != 0)
			goto bad;
		elf = sizeof(sh) + sh.nentries * sizeof(*se);
		why = "truncated SELF entry table";
		if (!sce_range(im->file_size, sizeof(sh),
		    sh.nentries * sizeof(*se)))
			goto bad;
		se = malloc(sh.nentries * sizeof(*se), M_TEMP, M_WAITOK);
		error = sce_image_physical(td, im, sizeof(sh), se,
		    sh.nentries * sizeof(*se), UIO_SYSSPACE);
		if (error != 0)
			goto out;
		why = "invalid SELF header envelope";
		if (sh.meta_size != sh.nentries * 0x50 + 0x150 ||
		    !sce_range(im->file_size, sh.header_size, sh.meta_size) ||
		    !sce_range(sh.header_size, elf, sizeof(*eh)))
			goto bad;
	}
	why = "invalid ELF header";
	error = sce_image_physical(td, im, elf, eh, sizeof(*eh), UIO_SYSSPACE);
	if (error != 0)
		goto out;
	if (!IS_ELF(*eh) || eh->e_ident[EI_CLASS] != ELFCLASS64 ||
	    eh->e_ident[EI_DATA] != ELFDATA2LSB ||
	    eh->e_ident[EI_VERSION] != EV_CURRENT || eh->e_version != EV_CURRENT ||
	    eh->e_machine != EM_X86_64 || eh->e_ehsize != sizeof(*eh) ||
	    eh->e_phentsize != sizeof(*ph) || eh->e_phnum == 0 ||
	    eh->e_phnum > SCE_MAX_PHDRS)
		goto bad;
	why = "invalid program header table";
	len = eh->e_phnum * sizeof(*ph);
	if (!sce_range(im->self ? sh.header_size - elf : im->file_size,
	    eh->e_phoff, len) || eh->e_phoff < sizeof(*eh))
		goto bad;
	end = eh->e_phoff + len;
	im->header_offset = elf;
	im->header_size = end;
	error = sce_image_physical(td, im, elf + eh->e_phoff, im->phdr, len,
	    UIO_SYSSPACE);
	if (error != 0)
		goto out;
	if (!im->self) {
		why = "ELF segment outside file";
		for (i = 0; i < eh->e_phnum; i++)
			if (!sce_range(im->file_size, im->phdr[i].p_offset,
			    im->phdr[i].p_filesz))
				goto bad;
		goto structure;
	}
	/* Bounded end makes this alignment and the following sums safe. */
	exinfo = roundup2(elf + end, 16);
	why = "invalid SELF extended header";
	if (sh.header_size != exinfo + 0x70)
		goto bad;
	error = sce_image_physical(td, im, exinfo + 8, &ptype, sizeof(ptype),
	    UIO_SYSSPACE);
	if (error != 0)
		goto out;
	why = "unsupported SELF profile";
	if (ptype != 1)
		goto bad;
	for (i = 0; i < sh.nentries; i++) {
		if ((se[i].properties & 2) != 0) {
			why = "encrypted SELF is unsupported";
			goto bad;
		}
		off = se[i].offset;
		len = se[i].filesz;
		why = "misaligned SELF physical offset";
		if ((off & 15) != 0)
			goto bad;
		why = "SELF payload outside file";
		if (off < sh.header_size + sh.meta_size ||
		    !sce_range(im->file_size, off, len))
			goto bad;
		why = "SELF filesz differs from memsz";
		if (len != se[i].memsz)
			goto bad;
		why = "overlapping SELF physical ranges";
		for (j = 0; j < i; j++)
			if (len != 0 && se[j].filesz != 0 &&
			    off < se[j].offset + se[j].filesz && se[j].offset < off + len)
				goto bad;
		props = se[i].properties;
		index = (props >> 20) & 0xffff;
		if ((i & 1) == 0) {
			why = "invalid SELF metadata link";
			/* Metadata names its paired SELF data entry, not a PHDR. */
			if (props != (0x10004ULL | ((uint64_t)(i + 1) << 20)))
				goto bad;
			continue;
		}
		why = "unsupported SELF data properties";
		if (props != (0x2804ULL | (index << 20)))
			goto bad;
		why = "SELF provider index out of range";
		if (index >= eh->e_phnum)
			goto bad;
		why = "duplicate SELF provider";
		if (supplied[index])
			goto bad;
		ph = &im->phdr[index];
		why = "SELF provider does not match PHDR size/type";
		if (!sce_self_provider_ok(ph) || len != ph->p_filesz)
			goto bad;
		why = "SELF logical range outside limit";
		if (!sce_range(SCE_IMAGE_MAX_OFFSET, ph->p_offset, len))
			goto bad;
		why = "invalid SELF metadata size";
		if (se[i - 1].filesz != howmany(len, 0x4000) * 0x20)
			goto bad;
		supplied[index] = true;
		why = "overlapping SELF logical ranges";
		/* COMMENT is checked like data, but never supplies logical reads. */
		for (j = 0; j < eh->e_phnum; j++) {
			other = &im->phdr[j];
			if (j == index || !supplied[j] ||
			    (ph->p_type != PT_SCE_COMMENT &&
			    other->p_type != PT_SCE_COMMENT))
				continue;
			if (len != 0 && other->p_filesz != 0 &&
			    ph->p_offset < other->p_offset + other->p_filesz &&
			    other->p_offset < ph->p_offset + len)
				goto bad;
		}
		if (ph->p_type == PT_SCE_COMMENT)
			continue;
		/* Only exact LOAD duplicates may share a logical range. */
		for (j = 0; j < im->nranges; j++) {
			if (len != 0 && im->ranges[j].len != 0 &&
			    ph->p_offset < im->ranges[j].off + im->ranges[j].len &&
			    im->ranges[j].off < ph->p_offset + len) {
				if (!sce_self_same_load(ph, &im->phdr[provider[j]]))
					goto bad;
				why = "inconsistent SELF duplicate LOAD";
				error = sce_self_compare(td, im, off,
				    im->ranges[j].physical, len);
				if (error != 0)
					goto out;
				/* PHDR order defines text and other mapping decisions. */
				if (index < provider[j]) {
					duplicate[provider[j]] = true;
					provider[j] = index;
					im->ranges[j].physical = off;
				} else {
					duplicate[index] = true;
				}
				break;
			}
		}
		if (j < im->nranges)
			continue;
		n = im->nranges++;
		provider[n] = index;
		im->ranges[n].off = ph->p_offset;
		im->ranges[n].len = len;
		im->ranges[n].physical = off;
	}
	/* Every nonempty PHDR used by the loader needs logical coverage. */
	for (i = 0; i < eh->e_phnum; i++) {
		ph = &im->phdr[i];
		if (ph->p_type == PT_SCE_COMMENT || ph->p_type == PT_SCE_LIBVERSION)
			continue;
		why = "SELF logical range outside limit";
		if (!sce_range(SCE_IMAGE_MAX_OFFSET, ph->p_offset, ph->p_filesz))
			goto bad;
		why = "missing SELF provider";
		if (sce_self_data(ph) && ph->p_filesz != 0 && !supplied[i])
			goto bad;
		if (ph->p_filesz == 0)
			continue;
		if (ph->p_type == PT_DYNAMIC) {
			why = "SELF DYNAMIC outside DYNLIBDATA";
			n = 0;
			for (j = 0; j < eh->e_phnum; j++)
				if (im->phdr[j].p_type == PT_SCE_DYNLIBDATA &&
				    ph->p_offset >= im->phdr[j].p_offset &&
				    sce_range(im->phdr[j].p_filesz,
				    ph->p_offset - im->phdr[j].p_offset, ph->p_filesz))
					n++;
			if (n != 1)
				goto bad;
		}
		n = 0;
		for (j = 0; j < im->nranges; j++)
			if (ph->p_offset >= im->ranges[j].off &&
			    sce_range(im->ranges[j].len,
			    ph->p_offset - im->ranges[j].off, ph->p_filesz))
				n++;
		/*
		 * A PHDR header view may use the separate ELF header copy.
		 * When LOAD includes headers, its payload is the provider.
		 */
		if (n == 0 && sce_range(end, ph->p_offset, ph->p_filesz))
			n = 1;
		why = "uncovered SELF PHDR";
		if (n != 1)
			goto bad;
	}
	/*
	 * Keep original PHDR indices and on-disk headers, but expose only the
	 * lowest-index copy of each LOAD (text, span, fill, protections and
	 * module info), independent of SELF entry order.
	 * Every duplicate's entry, payload and PHDR coverage was checked above.
	 */
	for (i = 0; i < eh->e_phnum; i++)
		if (duplicate[i])
			im->phdr[i].p_type = PT_NULL;
structure:
	im->prospero = sce_format_prospero(im->phdr, eh->e_phnum);
	why = sce_image_structure(im);
	if (why != NULL)
		goto bad;
	for (i = 0; i < eh->e_phnum; i++) {
		ph = &im->phdr[i];
		if (ph->p_type != PT_SCE_PROCPARAM)
			continue;
		why = "invalid process parameter size, magic or version";
		if (ph->p_filesz < 0x14)
			goto bad;
		error = sce_image_read(td, im, ph->p_offset, &pp, sizeof(pp),
		    UIO_SYSSPACE);
		if (error != 0) {
			/* sce_image_read already records format refusals. */
			why = NULL;
			goto out;
		}
		if (!sce_procparam_valid(&pp, ph) ||
		    (im->prospero && pp.size != 0x60))
			goto bad;
		/* PS4: libkernel's SDK word. PS5: S12's upper word at +0x14;
		 * its SDK interpretation still needs console confirmation (S13).
		 * Snapshot the file, never a target's mutable user mapping. */
		error = sce_image_read(td, im,
		    ph->p_offset + (im->prospero ? 0x14 : 0x10),
		    &im->compiled_sdk_version, sizeof(im->compiled_sdk_version),
		    UIO_SYSSPACE);
		if (error != 0)
			goto out;
	}
	error = 0;
	goto out;
bad:
	error = ENOEXEC;
out:
	/* Includes short physical reads and ENOEXEC propagated by VFS. */
	if (error == ENOEXEC && why != NULL)
		sce_dynlib_refused(td, kind, why);
	free(se, M_TEMP);
	return (error);
}
