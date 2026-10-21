/* Native exec tests. Refusals are repeated in this process, never in a
 * shell child; snapshots inspect this process's VM and personality data.
 * The fatal mode uses a child to distinguish post-vmspace SIGABRT from
 * an errno return or an accidental successful application entry. */
#define NATIVE 1
#define main boundaries_unused_main
#include "boundaries.c"
#undef main

static unsigned char *malloc_buf;
static u64 malloc_len;

static int
byname(const char *name, void *value, u64 *len)
{
	int f;

	sc6(570, (i64)name, slen(name), (i64)value, (i64)len, 0, 0, &f);
	return (f);
}

static int
equal(const char *a, const char *b)
{
	while (*a && *a == *b) {
		a++;
		b++;
	}
	return (*a == *b);
}

/* kern.malloc_stats v1: sys/sys/malloc.h, as consumed by libmemstat.
 * Sum allocations minus frees across every CPU, like vmstat -m's InUse. */
static i64
inuse(void)
{
	u64 len, off = 16, stride, allocs = 0, frees = 0;
	i64 addr;
	int f;
	unsigned int cpus, count, i, j;

	if (malloc_buf == 0) {
		if (byname("kern.malloc_stats", 0, &malloc_len) ||
		    malloc_len < 16 || malloc_len > 256 * 1024 * 1024)
			return (-1);
		/* Leave room for types registered during the run; allocate once,
		 * before the baseline VM snapshot, with native anonymous mmap. */
		malloc_len += 1024 * 1024;
		addr = sc6(NR_MMAP, 0, malloc_len, PROT_READ | PROT_WRITE,
		    MAP_PRIVATE | MAP_ANON, -1, 0, &f);
		if (f)
			return (-1);
		malloc_buf = (unsigned char *)addr;
	}
	len = malloc_len;
	if (byname("kern.malloc_stats", malloc_buf, &len) || len < 16 ||
	    *(unsigned int *)malloc_buf != 1)
		return (-1);
	cpus = *(unsigned int *)(malloc_buf + 4);
	count = *(unsigned int *)(malloc_buf + 8);
	stride = 32 + (u64)cpus * 64;
	if (cpus == 0 || count > (len - 16) / stride)
		return (-1);
	for (i = 0; i < count; i++, off += stride) {
		if (!equal((char *)malloc_buf + off, "sce_dynlib"))
			continue;
		for (j = 0; j < cpus; j++) {
			allocs += *(u64 *)(malloc_buf + off + 32 + j * 64 + 16);
			frees += *(u64 *)(malloc_buf + off + 32 + j * 64 + 24);
		}
		return ((i64)(allocs - frees));
	}
	return (-1);
}

static int
native(void)
{
	int state = -1;
	u64 len = sizeof(state);

	/* Bit 0 only: on a native process p_emuldata is not Sony state and may
	 * hold a stale value from a reused proc_zone item (op-c1b.6), so bit 1
	 * says nothing here; leaks are checked through the malloc counters. */
	return (!byname("kern.sce.proc_state", &state, &len) &&
	    len == sizeof(state) && (state & 1) == 0);
}

static void
numeric_result(const char *name, u64 v)
{
	char s[64];
	int i, n = sizeof(s) - 1;

	s[n] = 0;
	s[--n] = '\n';
	do {
		s[--n] = '0' + v % 10;
		v /= 10;
	} while (v != 0);
	for (i = slen(name); i > 0; )
		s[--n] = name[--i];
	/* One write keeps a kernel message from splitting a result line. */
	out(s + n);
}

int
main(long *ap)
{
	char **argv = (char **)&ap[1], **envp = argv + ap[0] + 1;
	i64 error, base;
	int f, n, m, i, round, status, want;

	if (ap[0] < 2)
		return (2);
	pid = sc6(20, 0, 0, 0, 0, 0, 0, &f);
	if (f)
		return (2);
	numeric_result("self-refused-pid=", pid);
	if (equal(argv[1], "unresolved")) {
		const char *modes[] = { "observe", "call1", "call2" };

		if (ap[0] != 3 || !native())
			return (2);
		base = inuse();
		if (base < 0)
			return (2);
		for (round = 0; round < 3; round++) {
			error = sc6(2, 0, 0, 0, 0, 0, 0, &f);
			if (f)
				return (2);
			if (error == 0) {
				u64 limit[2] = {0, 0};
				const char *args[] = { argv[2], modes[round], 0 };

				sc6(195, 4, (i64)limit, 0, 0, 0, 0, &f);
				if (f)
					sys_exit(90);
				sc6(59, (i64)argv[2], (i64)args, (i64)envp, 0, 0, 0, &f);
				sys_exit(93);
			}
			sc6(7, error, (i64)&status, 0, 0, 0, 0, &f);
			/* amd64 T_PROTFLT -> SIGBUS (10), BUS_OBJERR. */
			if (f || (round == 0 ? status != 0 : (status & 0x7f) != 10) || !native()) {
				out("unresolved: FAIL child status or native personality\n");
				return (1);
			}
		}
		if (inuse() != base)
			return (1);
		out("unresolved-result=observe exit 0, two SIGBUS, native parent alive, no sce_dynlib leak\n");
		return (0);
	}
	if (equal(argv[1], "fatal")) {
		if (ap[0] != 3 && ap[0] != 4)
			return (2);
		/* Run chroot inside the child: the parent remains a native observer. */
		base = inuse();
		if (base < 0)
			return (2);
		for (round = 0; round < 16; round++) {
			error = sc6(2, 0, 0, 0, 0, 0, 0, &f);
			if (f)
				return (2);
			if (error == 0) {
				/* Disable core dumps; SIGABRT is checked by wait4. */
				u64 limit[2] = {0, 0};
				sc6(195, 4, (i64)limit, 0, 0, 0, 0, &f);
				if (f)
					sys_exit(90);
				if (ap[0] == 4) {
					sc6(61, (i64)argv[3], 0, 0, 0, 0, 0, &f);
					if (f)
						sys_exit(91);
					sc6(12, (i64)"/", 0, 0, 0, 0, 0, &f);
					if (f)
						sys_exit(92);
				}
				sc6(59, (i64)argv[2], (i64)&argv[2], (i64)envp, 0, 0, 0, &f);
				sys_exit(93);
			}
			numeric_result("self-fatal-child=", error);
			sc6(7, error, (i64)&status, 0, 0, 0, 0, &f);
			if (f || (status & 0x7f) != 6 || !native()) {
				out("self-fatal: FAIL signal, allocation count or parent state\n");
				return (1);
			}
		}
		if (inuse() != base)
			return (1);
		out("self-fatal=16 SIGABRT, no sce_dynlib leak, native parent alive\n");
		return (0);
	}
	/* "prison0 <image>" (op-gf6.24): run in prison0, a Sony image is refused EPERM
	 * before anything changes; otherwise argv[1] is a malformed image (ENOEXEC). */
	want = 8;
	if (equal(argv[1], "prison0")) {
		if (ap[0] != 3)
			return (2);
		want = 1;
		argv++;
	}
	base = inuse();
	n = vmmap(before);
	if (base < 0 || n < 1 || !native())
		return (2);
	for (round = 0; round < 32; round++) {
		error = sc6(59, (i64)argv[1], (i64)&argv[1], (i64)envp, 0, 0, 0, &f);
		if (!f || error != want) {
			out(want == 8 ? "self-refused: FAIL expected ENOEXEC\n" :
			    "self-refused: FAIL expected EPERM\n");
			return (1);
		}
		m = vmmap(after);
		if (m != n || !native())
			return (1);
		for (i = 0; i < n; i++)
			if (before[i].start != after[i].start || before[i].end != after[i].end ||
			    before[i].prot != after[i].prot || before[i].flags != after[i].flags ||
			    before[i].type != after[i].type)
				return (1);
	}
	if (inuse() != base)
		return (1);
	out(want == 8 ?
	    "self-refused=32 ENOEXEC, own vmmap unchanged, no Sony data, in-use unchanged\n" :
	    "self-refused=32 EPERM, own vmmap unchanged, no Sony data, in-use unchanged\n");
	return (0);
}
