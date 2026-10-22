/* No libc or libkernel: our CRT owns TLS, syscalls use the selected sysvec. */
#include "sce_test.h"

extern unsigned char static_tls_begin[], static_tls_init_end[], static_tls_end[];
extern unsigned char static_procparam[], _start[];
static __thread volatile unsigned long initialized = 0x12345678;
static __thread volatile unsigned long zero;
static _Alignas(64) unsigned char storage[4096];

static int
same(const char *a, const char *b)
{
	while (*a && *a == *b) {
		a++;
		b++;
	}
	return (*a == *b);
}

int
main(long *ap, unsigned long initial_sp)
{
	char **argv = (char **)(ap + 1), **env = argv + ap[0] + 1;
	unsigned long *aux, entry = 0, base = 1, pagesz = 0, phdr = 1;
	unsigned long size, init, offset, tp, old_tp = 1;
	unsigned long state_size = sizeof(int);
	int meta[2] = {0, 3}, oid[12];
	unsigned long oid_size = sizeof(oid);
	int f, state = -1;
#ifndef NATIVE
	unsigned long param = 0, param_size = 0, count = 9;
	int handle = -77;
	i64 result;
#endif

	if (ap[0] != 2 || !same(argv[1], "fixture") || argv[2] != 0 ||
	    (initial_sp & 15) != 8 || (unsigned long)ap < initial_sp ||
	    (unsigned long)ap - initial_sp > 8)
		return (10);
	while (*env && !same(*env, "STATIC_EXEC_TEST=present"))
		env++;
	if (*env == 0)
		return (11);
	while (*env)
		env++;
	aux = (unsigned long *)(env + 1);
	for (int n = 0; aux[0] != 0 && n < 64; n++, aux += 2) {
		switch (aux[0]) {
		case 3: phdr = aux[1]; break;
		case 6: pagesz = aux[1]; break;
		case 7: base = aux[1]; break;
		case 9: entry = aux[1]; break;
		}
	}
	if (aux[0] != 0 || entry != (unsigned long)_start || base != 0 || phdr != 0)
		return (12);

	/* PT_TLS template and local-exec offsets are entirely our toolchain's. */
	size = (unsigned long)static_tls_end - (unsigned long)static_tls_begin;
	init = (unsigned long)static_tls_init_end - (unsigned long)static_tls_begin;
	offset = (size + 15) & ~15UL;
	tp = (unsigned long)(storage + 2048);
	if (offset > 2048 || init > size)
		return (13);
	for (unsigned long i = 0; i < offset; i++)
		((unsigned char *)(tp - offset))[i] = i < init ? static_tls_begin[i] : 0;
	*(unsigned long *)tp = tp;
	sc6(165, 128, (i64)&old_tp, 0, 0, 0, 0, &f);
	if (f || old_tp != 0)
		return (23);
	sc6(165, 129, (i64)&tp, 0, 0, 0, 0, &f);
	if (f || initialized != 0x12345678 || zero != 0)
		return (14);
	zero = 7;
	if (zero != 7)
		return (15);

	/* This sysctl inspects the real current sysvec, not an auxv guess. */
	const char *name = "kern.sce.proc_state";
	sc6(202, (i64)meta, 2, (i64)oid, (i64)&oid_size, (i64)name, slen(name), &f);
	if (f || oid_size == 0 || oid_size > sizeof(oid) || oid_size % sizeof(int) != 0)
		return (16);
	sc6(202, (i64)oid, oid_size / sizeof(int), (i64)&state, (i64)&state_size, 0, 0, &f);
	if (f || state_size != sizeof(state))
		return (16);
#ifdef NATIVE
	if ((state & 1) != 0 || pagesz != 4096)
		return (17);
	out("static-native: FreeBSD sysvec, stack and TLS PASS\n");
#else
	if ((state & 1) == 0 || pagesz != 16384 || phdr != 0)
		return (18);
	result = sc6(610, -1, 0, 0, 0, 0, 0, &f);
	/* Unlisted fixture: title budget/profile. A native sysvec gets SIGSYS. */
	if (f || result != 0)
		return (19);
	result = sc6(594, (i64)"/no-static-runtime.prx", 0, (i64)&handle, 0, 0, 0, &f);
	if (!f || result != 8 || handle != -77)
		return (22);
	sc6(598, (i64)&param, (i64)&param_size, 0, 0, 0, 0, &f);
	if (f || param != (unsigned long)static_procparam || param_size != 0x40 ||
	    *(unsigned long *)static_procparam != 0x40)
		return (20);
	sc6(592, 0, 0, (i64)&count, 0, 0, 0, &f);
	if (f || count != 0)
		return (21);
	out("static-orbis: Orbis sysvec, raw 610, procparam, empty dynlib, stack and TLS PASS\n");
#endif
	return (0);
}
