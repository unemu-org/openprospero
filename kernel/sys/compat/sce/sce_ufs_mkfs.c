/*-
 * SPDX-License-Identifier: BSD-3-Clause
 *
 * Copyright (c) 2002 Networks Associates Technology, Inc.
 * All rights reserved.
 *
 * This software was developed for the FreeBSD Project by Marshall
 * Kirk McKusick and Network Associates Laboratories, the Security
 * Research Division of Network Associates, Inc. under DARPA/SPAWAR
 * contract N66001-01-C-8035 ("CBOSS"), as part of the DARPA CHATS
 * research program.
 *
 * Copyright (c) 1980, 1989, 1993
 *	The Regents of the University of California.  All rights reserved.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions
 * are met:
 * 1. Redistributions of source code must retain the above copyright
 *    notice, this list of conditions and the following disclaimer.
 * 2. Redistributions in binary form must reproduce the above copyright
 *    notice, this list of conditions and the following disclaimer in the
 *    documentation and/or other materials provided with the distribution.
 * 3. Neither the name of the University nor the names of its contributors
 *    may be used to endorse or promote products derived from this software
 *    without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE REGENTS AND CONTRIBUTORS ``AS IS'' AND
 * ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED.  IN NO EVENT SHALL THE REGENTS OR CONTRIBUTORS BE LIABLE
 * FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
 * DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
 * OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
 * HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
 * LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
 * OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
 * SUCH DAMAGE.
 */

/*
 * Kernel reduction of FreeBSD sbin/newfs/mkfs.c (pinned stable/15).
 * Geometry, CG maps, summaries and root initialization retain the newfs
 * layout. Fixed UFS2/32K/4K, NFPI=2, maxcontig=1; see s29-mkfs.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/fcntl.h>
#include <sys/malloc.h>
#include <sys/mount.h>
#include <sys/proc.h>
#include <sys/uio.h>
#include <sys/vnode.h>
#include <ufs/ufs/dinode.h>
#include <ufs/ufs/dir.h>
#include <ufs/ffs/fs.h>
#include <compat/sce/sce_ufs_mkfs.h>

/* All image writes, including metadata, use the opened vnode. */
static int
sce_mkfs_write(struct vnode *vp, void *buf, int size, off_t offset,
    struct thread *td)
{
	int error;
	ssize_t resid;

	error = vn_rdwr(UIO_WRITE, vp, buf, size, offset, UIO_SYSSPACE,
	    IO_NODELOCKED, td->td_ucred, NOCRED, &resid, td);
	return (error != 0 ? error : resid != 0 ? EIO : 0);
}

static int
sce_mkfs_geometry(struct fs *fs, uint64_t length)
{
	int64_t sizepb;
	int minfpg, lastminfpg, intlevel;

	if (length < 8 * 32768 || length > OFF_MAX || length % 32768 != 0)
		return (EINVAL);
	fs->fs_bsize = 32768;
	fs->fs_fsize = 4096;
	fs->fs_frag = 8;
	fs->fs_bshift = 15;
	fs->fs_fshift = 12;
	fs->fs_fragshift = 3;
	fs->fs_fsbtodb = 3;
	fs->fs_bmask = ~(fs->fs_bsize - 1);
	fs->fs_fmask = ~(fs->fs_fsize - 1);
	fs->fs_qbmask = ~fs->fs_bmask;
	fs->fs_qfmask = ~fs->fs_fmask;
	fs->fs_nindir = fs->fs_bsize / sizeof(ufs2_daddr_t);
	fs->fs_inopb = fs->fs_bsize / sizeof(struct ufs2_dinode);
	fs->fs_size = length / fs->fs_fsize;
	fs->fs_providersize = fs->fs_size;
	fs->fs_sblockloc = SBLOCK_UFS2;
	fs->fs_sblockactualloc = SBLOCK_UFS2;
	fs->fs_sblkno = roundup(howmany(SBLOCK_UFS2 + SBLOCKSIZE,
	    fs->fs_fsize), fs->fs_frag);
	fs->fs_cblkno = fs->fs_sblkno + fs->fs_frag;
	fs->fs_iblkno = fs->fs_cblkno + fs->fs_frag;
	/* newfs density NFPI=2, then pack until four CGs or map limit.
	 * A fixed density cannot represent more than 2^32 inode numbers. */
	if (fs->fs_size / 2 > UINT32_MAX - fs->fs_inopb)
		return (EFBIG);
	minfpg = MIN(2 * fs->fs_inopb, fs->fs_size);
	fs->fs_fpg = minfpg;
	for (;;) {
		fs->fs_ipg = roundup(howmany(fs->fs_fpg, 2), fs->fs_inopb);
		if (CGSIZE(fs) >= (unsigned)fs->fs_bsize - 8) {
			fs->fs_fpg -= fs->fs_frag;
			fs->fs_ipg = roundup(howmany(fs->fs_fpg, 2), fs->fs_inopb);
			break;
		}
		if (fs->fs_size / fs->fs_fpg < MINCYLGRPS)
			break;
		fs->fs_fpg += fs->fs_frag;
	}
	for (;;) {
		fs->fs_ncg = howmany(fs->fs_size, fs->fs_fpg);
		lastminfpg = roundup(fs->fs_iblkno +
		    fs->fs_ipg / INOPF(fs), fs->fs_frag);
		if (fs->fs_size < lastminfpg || fs->fs_fpg <= lastminfpg)
			return (EINVAL);
		if (fs->fs_size % fs->fs_fpg == 0 ||
		    fs->fs_size % fs->fs_fpg >= lastminfpg)
			break;
		fs->fs_fpg -= fs->fs_frag;
		fs->fs_ipg = roundup(howmany(fs->fs_fpg, 2), fs->fs_inopb);
	}
	if ((uint64_t)fs->fs_ncg * fs->fs_ipg >
	    (UINT64_C(1) << 32) - fs->fs_inopb)
		return (EFBIG);
	fs->fs_dblkno = fs->fs_iblkno + fs->fs_ipg / INOPF(fs);
	fs->fs_cgsize = fragroundup(fs, CGSIZE(fs));
	fs->fs_csaddr = cgdmin(fs, 0);
	fs->fs_cssize = fragroundup(fs, fs->fs_ncg * sizeof(struct csum));
	/* Summary and root each occupy fragments in CG zero. */
	if (fs->fs_dblkno + fs->fs_cssize / fs->fs_fsize + 1 >
	    MIN(fs->fs_fpg, fs->fs_size))
		return (EINVAL);
	fs->fs_sbsize = fragroundup(fs, sizeof(*fs));
	fs->fs_maxbsize = fs->fs_bsize;
	fs->fs_maxcontig = 1; /* no cluster summary map */
	fs->fs_maxbpg = fs->fs_nindir;
	fs->fs_minfree = 8;
	fs->fs_metaspace = blknum(fs, fs->fs_fpg * fs->fs_minfree / 200);
	fs->fs_avgfilesize = 16384;
	fs->fs_avgfpdir = 64;
	fs->fs_maxsymlinklen = (UFS_NDADDR + UFS_NIADDR) * sizeof(ufs2_daddr_t);
	fs->fs_maxfilesize = (uint64_t)fs->fs_bsize * UFS_NDADDR - 1;
	for (sizepb = fs->fs_bsize, intlevel = 0; intlevel < UFS_NIADDR;
	    intlevel++) {
		sizepb *= fs->fs_nindir;
		fs->fs_maxfilesize += sizepb;
	}
	fs->fs_old_flags = FS_FLAGS_UPDATED;
	/* newfs -U: soft updates, without a journal or extra format metadata. */
	fs->fs_flags |= FS_DOSOFTDEP;
	fs->fs_clean = 1;
	fs->fs_magic = FS_BAD_MAGIC;
	return (0);
}

int
sce_ufs_mkfs(struct vnode *vp, uint64_t length, struct thread *td)
{
	struct fs *fs;
	struct cg *cg;
	struct csum *summaries;
	struct vattr va;
	struct ufs2_dinode *inode;
	struct direct *dir;
	char *block, *super;
	ufs2_daddr_t base, rootfrag;
	uint32_t upper, lower, end, run, freefrags;
	int error;

	ASSERT_VOP_ELOCKED(vp, "sce_ufs_mkfs");
	if (vp->v_type != VREG)
		return (EINVAL);
	error = VOP_GETATTR(vp, &va, td->td_ucred);
	if (error != 0)
		return (error);
	if (va.va_size < 0 || length != (uint64_t)va.va_size)
		return (EINVAL);
	super = malloc(SBLOCKSIZE, M_TEMP, M_WAITOK | M_ZERO);
	fs = (struct fs *)super;
	error = sce_mkfs_geometry(fs, length);
	if (error != 0) {
		free(super, M_TEMP);
		return (error);
	}
	fs->fs_time = time_second;
	fs->fs_id[0] = fs->fs_time;
	fs->fs_id[1] = arc4random();
	cg = malloc(fs->fs_cgsize, M_TEMP, M_WAITOK | M_ZERO);
	block = malloc(fs->fs_bsize, M_TEMP, M_WAITOK | M_ZERO);
	summaries = malloc(fs->fs_cssize, M_TEMP, M_WAITOK | M_ZERO);
	rootfrag = fs->fs_csaddr + fs->fs_cssize / fs->fs_fsize;
#define WRITE(buf, size, off) do { \
	error = sce_mkfs_write(vp, (buf), (size), (off), td); \
	if (error != 0) goto out; \
} while (0)
	/* Invalidate the old primary before changing allocation metadata. */
	WRITE(super, SBLOCKSIZE, SBLOCK_UFS2);
	/* Clear the boot/header area, including stale UFS1 superblocks. */
	WRITE(block, fs->fs_bsize, 0);
	WRITE(block, fs->fs_bsize, fs->fs_bsize);
	for (uint32_t c = 0; c < fs->fs_ncg; c++) {
		bzero(cg, fs->fs_cgsize);
		base = cgbase(fs, c);
		end = MIN(fs->fs_fpg, fs->fs_size - base);
		lower = fs->fs_sblkno;
		upper = fs->fs_dblkno;
		if (c == 0)
			upper = rootfrag + 1;
		cg->cg_magic = CG_MAGIC;
		cg->cg_time = fs->fs_time;
		cg->cg_cgx = c;
		cg->cg_ndblk = end;
		cg->cg_niblk = fs->fs_ipg;
		cg->cg_initediblk = fs->fs_ipg;
		cg->cg_iusedoff = sizeof(*cg);
		cg->cg_freeoff = cg->cg_iusedoff + howmany(fs->fs_ipg, NBBY);
		cg->cg_nextfreeoff = cg->cg_freeoff + howmany(fs->fs_fpg, NBBY);
		cg->cg_cs.cs_nifree = fs->fs_ipg;
		if (c == 0) {
			for (unsigned i = 0; i <= UFS_ROOTINO; i++)
				setbit(cg_inosused(cg), i);
			cg->cg_cs.cs_nifree -= UFS_ROOTINO + 1;
			cg->cg_cs.cs_ndir = 1;
		}
		/* newfs initcg: reserve metadata; nonzero CGs reclaim the area
		 * before their backup superblock. Root consumes one fragment. */
		for (uint32_t f = 0; f < end; f++) {
			if ((c != 0 && f < lower) || f >= upper)
				setbit(cg_blksfree(cg), f);
		}
		for (uint32_t b = 0; b < end; b += fs->fs_frag) {
			freefrags = run = 0;
			for (unsigned j = 0; j < (unsigned)fs->fs_frag; j++) {
				if (b + j < end && isset(cg_blksfree(cg), b + j)) {
					freefrags++;
					run++;
				} else if (run != 0) {
					cg->cg_frsum[run]++;
					run = 0;
				}
			}
			if (freefrags == (unsigned)fs->fs_frag)
				cg->cg_cs.cs_nbfree++;
			else {
				cg->cg_cs.cs_nffree += freefrags;
				if (run != 0)
					cg->cg_frsum[run]++;
			}
		}
		summaries[c] = cg->cg_cs;
		fs->fs_cstotal.cs_ndir += cg->cg_cs.cs_ndir;
		fs->fs_cstotal.cs_nifree += cg->cg_cs.cs_nifree;
		fs->fs_cstotal.cs_nbfree += cg->cg_cs.cs_nbfree;
		fs->fs_cstotal.cs_nffree += cg->cg_cs.cs_nffree;
		fs->fs_dsize += (c == 0 ? end - fs->fs_dblkno -
		    fs->fs_cssize / fs->fs_fsize : end - (upper - lower));
		WRITE(cg, fs->fs_cgsize, (off_t)cgtod(fs, c) * fs->fs_fsize);
		/* Initialize every inode, with deterministic generation zero.
		 * No old inode contents survive reformatting a reused image. */
		for (uint32_t f = 0; f < fs->fs_ipg / INOPF(fs); f += fs->fs_frag)
			WRITE(block, fs->fs_bsize,
			    (off_t)(cgimin(fs, c) + f) * fs->fs_fsize);
	}
	/* fsinit/makedir/iput reduced to the sole root directory. */
	inode = (struct ufs2_dinode *)block + UFS_ROOTINO;
	inode->di_mode = IFDIR | 0755;
	inode->di_nlink = 2;
	inode->di_size = DIRBLKSIZ;
	inode->di_blocks = fs->fs_fsize / DEV_BSIZE;
	inode->di_atime = inode->di_mtime = inode->di_ctime =
	    inode->di_birthtime = fs->fs_time;
	inode->di_db[0] = rootfrag;
	WRITE(block, fs->fs_bsize, (off_t)cgimin(fs, 0) * fs->fs_fsize);
	bzero(block, fs->fs_bsize);
	dir = (struct direct *)block;
	dir->d_ino = UFS_ROOTINO;
	dir->d_type = DT_DIR;
	dir->d_namlen = 1;
	dir->d_name[0] = '.';
	dir->d_reclen = DIRSIZ(0, dir);
	dir = (struct direct *)(block + dir->d_reclen);
	dir->d_ino = UFS_ROOTINO;
	dir->d_type = DT_DIR;
	dir->d_namlen = 2;
	dir->d_name[0] = dir->d_name[1] = '.';
	dir->d_reclen = DIRBLKSIZ - ((char *)dir - block);
	WRITE(block, fs->fs_fsize, (off_t)rootfrag * fs->fs_fsize);
	WRITE(summaries, fs->fs_cssize, (off_t)fs->fs_csaddr * fs->fs_fsize);
	/* Only the two READ header fields; never persist keys or options. */
	bzero(block, fs->fs_bsize);
	*(uint32_t *)(block + 0x20) = fs->fs_bsize;
	*(uint64_t *)(block + 0x38) = length / fs->fs_bsize;
	WRITE(block, 0x5a0, 0);
	fs->fs_magic = FS_UFS2_MAGIC;
	for (uint32_t c = 0; c < fs->fs_ncg; c++) {
		fs->fs_sblockactualloc = (off_t)cgsblock(fs, c) * fs->fs_fsize;
		WRITE(super, SBLOCKSIZE, fs->fs_sblockactualloc);
	}
	fs->fs_sblockactualloc = SBLOCK_UFS2;
	WRITE(super, SBLOCKSIZE, SBLOCK_UFS2);
	error = VOP_FSYNC(vp, MNT_WAIT, td);
out:
	free(summaries, M_TEMP);
	free(block, M_TEMP);
	free(cg, M_TEMP);
	free(super, M_TEMP);
	return (error);
#undef WRITE
}
