/* Read-only VM observer for op-hdt.38, not a retail measurement or an ABI
 * implementation. Arguments $1/$2: target PID and initial TID, supplied by
 * S24 --observer; they are printed only.
 *
 * Records the scalar fields of the save-image requests ShellCore issues
 * after a title's CREATE mount: the /dev/lvdctl attach and detach envelopes
 * (40 bytes) with the one 56-byte descriptor they point to, and the
 * /dev/pfsctldev format request (120 bytes) without its key bytes. Only
 * integers and the image path are printed; no buffer is copied whole.
 * Print numeric registers, never ustack()/usym() (see
 * s27_automounter_boundary.d). */
#pragma D option quiet
#pragma D option bufsize=4m
#pragma D option strsize=256

BEGIN {
 printf("S29-LVD pid %d main %d uptime_ms %d\n", $1, $2, timestamp/1000000);
}

syscall:orbis:orbis_ioctl:entry
/(arg1 & 0xffffffff) == 0xc0286d00 || (arg1 & 0xffffffff) == 0xc0286d01/ {
 this->e = (uint32_t *)copyin(arg2, 40);
 this->q = (uint64_t *)copyin(arg2, 40);
 this->h = (uint16_t *)copyin(arg2 + 0x10, 4);
 printf("%d lvd-envelope pid %d %s req 0x%x w00 0x%x w04 0x%x w08 0x%x w0c 0x%x h10 0x%x h12 0x%x w14 0x%x q18 0x%x q20 0x%x\n",
     timestamp/1000000, pid, execname, arg1 & 0xffffffff,
     this->e[0], this->e[1], this->e[2], this->e[3], this->h[0], this->h[1],
     this->e[5], this->q[3], this->q[4]);
 self->desc = (arg1 & 0xffffffff) == 0xc0286d00 ? this->q[4] : 0;
}
syscall:orbis:orbis_ioctl:entry /self->desc != 0/ {
 this->d = (uint64_t *)copyin(self->desc, 56);
 this->b = (uint8_t *)copyin(self->desc, 8);
 printf("lvd-descriptor h00 0x%x b02 0x%x b03 0x%x b04 0x%x q08path %s q10 0x%x q18 0x%x q20 0x%x q28 0x%x q30 0x%x\n",
     *(uint16_t *)copyin(self->desc, 2), this->b[2], this->b[3], this->b[4],
     copyinstr(this->d[1]), this->d[2], this->d[3], this->d[4], this->d[5],
     this->d[6]);
 self->desc = 0;
}
syscall:orbis:orbis_ioctl:entry /(arg1 & 0xffffffff) == 0x8078910f/ {
 this->f = (uint64_t *)copyin(arg2, 0x30);
 this->w = (uint32_t *)copyin(arg2 + 0x30, 0x18);
 this->c = (uint8_t *)copyin(arg2 + 0x68, 8);
 printf("%d pfs-format pid %d q00 0x%x q08 0x%x q10 0x%x q18 0x%x q20 0x%x q28 0x%x w30 0x%x w34 0x%x w38 0x%x w3c 0x%x w40 0x%x w44 0x%x b68 %d %d %d %d %d %d %d %d path %s\n",
     timestamp/1000000, pid, this->f[0], this->f[1], this->f[2], this->f[3],
     this->f[4], this->f[5], this->w[0], this->w[1], this->w[2], this->w[3],
     this->w[4], this->w[5], this->c[0], this->c[1], this->c[2], this->c[3],
     this->c[4], this->c[5], this->c[6], this->c[7],
     copyinstr(*(uint64_t *)copyin(arg2 + 0x70, 8)));
}
