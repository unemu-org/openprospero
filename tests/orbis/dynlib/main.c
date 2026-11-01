/* S04 test executable (ET_SCE_EXEC_ASLR after orbis-elf). It imports testmod_add and
 * testmod_name_ok from testmod by NID, keeps two thread-locals in static TLS, and checks the dynlib
 * syscalls.
 *
 * Freestanding: s04_rtld() below is the smallest stand-in for what libkernel's user-space rtld does
 * on the console at process start (READ from libkernel 11.00, docs/research/s04-dynlib.md):
 *   599 (kernel loads needed modules and relocates everything), 596 (copy relocations),
 *   static TLS for handle 0 from 608's tls_* fields with the TCB and DTV set up in user space,
 *   then for every listed handle except 0: init(0, 0, dlsym(h, "module_start")), in list order.
 * So the kernel prototype is exercised through the same split as the console's.
 *
 * Every line goes through mdbg_service (601); "dynlib: " lines are for people, "<118>sce.dynlib "
 * lines are the evidence tests/orbis/run.py and the differential check read.
 */
#include <stdint.h>

typedef unsigned long u64;

struct process_param {
	uint64_t size;
	uint32_t magic;
	uint32_t entry_count;
	uint64_t sdk_version;
	const void *unknown_18[4];
	const void *libc_param;
	const void *mem_param;
	const void *fs_param;
};
/* PT_SCE_PROCPARAM after orbis-elf; layout as orbsdk's crt1 (doc-22). */
__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct process_param process_param = {
	.size = sizeof process_param, .magic = 0x4942524f, .entry_count = 3, .sdk_version = 0x01000051,
};

/* dynlib_get_info_ex (608), as in kernel/sys/compat/sce/sce_dynlib.h. */
struct info_ex {
	uint64_t size;
	char name[256];
	uint32_t handle;
	uint32_t tls_index;
	uint64_t tls_init_addr;
	uint32_t tls_init_size, tls_size, tls_offset, tls_align;
	uint64_t init_proc, fini_proc;
	uint64_t reserved[2];
	uint64_t eh_frame_hdr_addr, eh_frame_addr;
	uint32_t eh_frame_hdr_size, eh_frame_size;
	struct { uint64_t addr; uint32_t size, prot; } segments[4];
	uint32_t segment_count, ref_count;
};
_Static_assert(sizeof(struct info_ex) == 0x1a8, "info_ex");

/* 593: console extent plus public layout; m2-module-info.md distinguishes assumptions. */
struct module_info {
	uint64_t size;
	char name[256];
	struct { uint64_t addr; uint32_t size, prot; } segments[4];
	uint32_t segment_count;
	uint8_t fingerprint[20];
};
_Static_assert(sizeof(struct module_info) == 0x160, "module_info");
_Static_assert(__builtin_offsetof(struct module_info, segments) == 0x108, "module_info.segments");
_Static_assert(__builtin_offsetof(struct module_info, fingerprint) == 0x14c, "module_info.fingerprint");

extern int testmod_add(int, int);
extern int testmod_name_ok(void);
extern int testkernel_cookie(void);
extern int testkernel_load_system_module(void);
__attribute__((visibility("hidden"))) u64 entry_cookie;
__attribute__((visibility("hidden"))) long *entry_ap;
__attribute__((visibility("hidden"))) extern void _start(void);

__thread int tls_value = 0x1234;
__thread int tls_zero;

/* The compiler may turn loops into calls to these. */
__attribute__((visibility("hidden"))) void *memset(void *d, int c, unsigned long n)
{
	volatile unsigned char *p = d;
	while (n--)
		*p++ = (unsigned char)c;
	return d;
}
__attribute__((visibility("hidden"))) void *memcpy(void *d, const void *s, unsigned long n)
{
	volatile unsigned char *p = d;
	const unsigned char *q = s;
	while (n--)
		*p++ = *q++;
	return d;
}

static long sc(long nr, long a, long b, long c, long d, long e, long f, int *failed)
{
	register long r10 __asm__("r10") = d;
	register long r8 __asm__("r8") = e;
	register long r9 __asm__("r9") = f;
	unsigned char carry;
	__asm__ volatile("syscall\n\tsetc %1"
			 : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
			 : "D"(a), "S"(b), "d"(c)
			 : "rcx", "r11", "memory", "cc");
	*failed = carry != 0;
	return nr;
}

/* --- output --------------------------------------------------------------------------------- */

static void klog(const char *s)
{
	int f;
	sc(601, 7, (long)s, 0, 0, 0, 0, &f);
}

struct line { char b[256]; unsigned n; };
static void put(struct line *l, const char *s)
{
	while (*s && l->n < sizeof l->b - 2)
		l->b[l->n++] = *s++;
}
static void hex(struct line *l, u64 v)
{
	int shift, started = 0;
	put(l, "0x");
	for (shift = 60; shift >= 0; shift -= 4) {
		unsigned d = (v >> shift) & 0xf;
		if (d || started || shift == 0) {
			char c[2] = { (char)(d < 10 ? '0' + d : 'a' + d - 10), 0 };
			put(l, c);
			started = 1;
		}
	}
}
static void end(struct line *l)
{
	l->b[l->n++] = '\n';
	l->b[l->n] = 0;
	klog(l->b);
	l->n = 0;
}

static int fails;
static void check(int bit, int ok, const char *what)
{
	struct line l = { .n = 0 };
	put(&l, ok ? "dynlib: ok   " : "dynlib: FAIL ");
	put(&l, what);
	end(&l);
	if (!ok)
		fails |= 1 << bit;
}

/* --- the libkernel stand-in --------------------------------------------------------------- */

#define AMD64_SET_FSBASE 129
/* Own relative relocations retained to exercise partial-relocation failure
 * without creating any provider DATA import. */
__attribute__((used)) static const void *const relative_controls[] = {
 &relative_controls[0], &relative_controls[1]
};
/* Observe the PLT's current binding without introducing DATA imports. */
static u64 testmod_export(int second)
{
 const unsigned char *p;
 if (second) __asm__("lea testmod_name_ok@PLT(%%rip), %0" : "=r"(p));
 else __asm__("lea testmod_add@PLT(%%rip), %0" : "=r"(p));
 return (*(const u64 *)(p + 6 + *(const int32_t *)(p + 2)));
}
static int handles[16];
static u64 nhandles;
static int testmod_handle = -1;
static u64 testmod_base;
static int init_calls;
static int h_bad;

static int info(int h, struct info_ex *ie)
{
	int f;
	ie->size = sizeof *ie;
	sc(608, h, 1, (long)ie, 0, 0, 0, &f);
	return f ? -1 : 0;
}

/* Title record t3_dynlib_649_660.expected: check our own objects by
 * metadata/relation, never the retail build's ASLR addresses or sizes. */
static int in_module(const struct info_ex *ie, u64 address)
{
	for (unsigned i = 0; i < ie->segment_count && i < 4; i++)
		if (address >= ie->segments[i].addr &&
		    address - ie->segments[i].addr < ie->segments[i].size)
			return 1;
	return 0;
}

static void title_members(void)
{
	const u64 sentinel = 0xa5a5a5a5a5a5a5a5UL;
	check(13, nhandles >= 3, "649 title samples three loaded objects\n");
	for (unsigned m = 0; m < nhandles && m < 3; m++) {
		struct info_ex ie;
		int known = info(handles[m], &ie) == 0, f;
		if (known && handles[m] == testmod_handle)
			known = ie.segments[0].addr == testmod_base;
		check(13, known, "649 sampled title object has 608 metadata\n");
		if (!known) continue;
		for (int index = 0; index < 10; index++) {
			struct { u64 before, value, after; } b = {sentinel, sentinel, sentinel};
			long r = sc(649, handles[m], index, (long)&b.value, 0, 0, 0, &f);
			int ok = b.before == sentinel && b.after == sentinel;
			if (index == 0 || index == 5 || index == 6 || index == 9)
				ok &= f && r == 22 && b.value == sentinel;
			else {
				ok &= !f && r == 0;
				if (index == 1 || index == 2) {
					u64 expected = index == 1 ? ie.init_proc : ie.fini_proc;
					ok &= b.value == expected && (!expected || in_module(&ie, expected));
				} else if (index == 3 || index == 4) {
					u64 expected = index == 3 ? ie.eh_frame_hdr_addr : ie.eh_frame_addr;
					ok &= b.value == expected && (!expected || in_module(&ie, expected));
					if (index == 4 && ie.eh_frame_hdr_size >= 8) {
						const unsigned char *h = (const void *)ie.eh_frame_hdr_addr;
						if (h[0] == 1 && h[1] == 0x1b)
							ok &= b.value == (u64)(h + 4) + *(const int32_t *)(h + 4);
					}
				} else if (index == 7)
					ok &= b.value == ie.tls_init_addr;
				else if (handles[m] == 0)
					ok &= b.value == 0; /* Module params exclude process params. */
				else
					ok &= b.value && in_module(&ie, b.value);
			}
			struct line l = {.n = 0}; put(&l, "649 title selector "); hex(&l, index);
			end(&l);
			check(13, ok, "649 title selector result kind relation and exact output extent\n");
		}
		for (unsigned pass = 0; pass < 2; pass++) {
			struct { u64 before, out[0x400 / 8], after; } b;
			memset(&b, 0xa5, sizeof b);
			if (pass) b.out[0] = 0x1a8;
			long r = sc(660, handles[m], (long)b.out, 0, 0, 0, 0, &f);
			int ok = f && r == 22 && b.before == sentinel && b.after == sentinel;
			for (unsigned i = 0; i < sizeof b.out / sizeof b.out[0]; i++)
				ok &= b.out[i] == (pass && i == 0 ? 0x1a8 : sentinel);
			check(13, ok, "660 measured title passes reject both seeds without writes\n");
		}
	}
}

static int bytes_equal(const void *a, const void *b, u64 n)
{
	const unsigned char *p = a, *q = b;
	while (n--)
		if (*p++ != *q++)
			return 0;
	return 1;
}

static void module_info_tests(const char *exec_path)
{
	/* build.py gives each own image a distinct DT_SCE_FINGERPRINT fixture. */
	static const unsigned char fingerprints[3][20] = {
		"module-info-exec", "module-info-kernel", "module-info-testmod"
	};
	/* Console basename evidence: dynlib_list / m2_unresolved expected records.
	 * The runner executes both dynlib_test and dynlib_test.self. */
	char filenames[3][256] = {
		"", "libkernel.sprx", "testmod.prx"
	};
	static const u64 bad_sizes[] = { 0, 8, 0x158, 0x168, 0x1a8, ~(u64)0 };
	int hs[3] = { 0, 8193, testmod_handle };
	struct module_info want;
	struct info_ex ie, ie2;
	u64 raw[0x200 / 8], before[0x200 / 8];
	int f, i, ok = 1, names_ok = 1;
	long r, area;
	const char *basename = exec_path, *p;
	u64 len;

	for (p = exec_path; *p != 0; p++)
		if (*p == '/')
			basename = p + 1;
	for (len = 0; basename[len] != 0; len++)
		;
	if (len == 0 || len >= sizeof(filenames[0]))
		names_ok = 0;
	else
		memcpy(filenames[0], basename, len);

	for (i = 0; i < 3; i++) {
		memset(raw, 0xa5, sizeof(raw));
		raw[0] = sizeof(want);
		memcpy(before, raw, sizeof(raw));
		r = sc(593, hs[i], (long)raw, 0, 0, 0, 0, &f);
		ok &= !f && r == 0;
		names_ok &= !f && r == 0 &&
		    bytes_equal((char *)raw + 8, filenames[i], sizeof(filenames[i]));
		memset(&want, 0, sizeof(want));
		if (info(hs[i], &ie) != 0) {
			ok = 0;
			names_ok = 0;
			continue;
		}
		memcpy(want.name, ie.name, sizeof(want.name));
		names_ok &= bytes_equal(ie.name, filenames[i], sizeof(filenames[i]));
		ie2.size = sizeof(ie2);
		r = sc(608, hs[i], 2, (long)&ie2, 0, 0, 0, &f);
		names_ok &= !f && r == 0 &&
		    bytes_equal(ie2.name, filenames[i], sizeof(filenames[i]));
		memcpy(want.segments, ie.segments, sizeof(want.segments));
		want.segment_count = ie.segment_count;
		memcpy(want.fingerprint, fingerprints[i], sizeof(want.fingerprint));
		ok &= bytes_equal(raw, &want, sizeof(want));
		ok &= bytes_equal((char *)raw + sizeof(want), (char *)before + sizeof(want),
		    sizeof(raw) - sizeof(want));
	}
	check(30, ok,
	    "593 exec, libkernel and testmod bytes match 608 and fingerprint fixtures; tail untouched\n");
	check(30, names_ok, "593 and 608 flags 1/2 return file basenames with extensions\n");

	ok = 1;
	for (i = 0; i < (int)(sizeof(bad_sizes) / sizeof(bad_sizes[0])); i++) {
		memset(raw, 0xa5, sizeof(raw));
		raw[0] = bad_sizes[i];
		memcpy(before, raw, sizeof(raw));
		r = sc(593, 0, (long)raw, 0, 0, 0, 0, &f);
		ok &= f && r == 22 && bytes_equal(raw, before, sizeof(raw));
	}
	check(30, ok, "593 bad sizes return EINVAL without changing any bytes (ASSUMED)\n");
	ok = 1;
	for (i = 0; i < 2; i++) {
		memset(raw, 0xa5, sizeof(raw));
		raw[0] = sizeof(want);
		memcpy(before, raw, sizeof(raw));
		r = sc(593, i ? 0x7fffffff : -1, (long)raw, 0, 0, 0, 0, &f);
		ok &= f && r == 3 && bytes_equal(raw, before, sizeof(raw));
	}
	check(30, ok, "593 bad handles return ESRCH without changing any bytes (ASSUMED)\n");
	r = sc(593, 0, 0, 0, 0, 0, 0, &f);
	ok = f && r == 14;
	r = sc(593, 0, -1, 0, 0, 0, 0, &f);
	ok &= f && r == 14;
	/* A readable size word with a read-only result tests copyout separately. */
	area = sc(477, 0, 0x8000, 3, 0x1002, -1, 0, &f);
	if (f) {
		ok = 0;
	} else {
		u64 *edge = (u64 *)(area + 0x4000 - 8);
		*edge = sizeof(want);
		sc(74, area + 0x4000, 0x4000, 0, 0, 0, 0, &f);
		ok &= !f;
		/* copyin crosses into the inaccessible page. */
		r = sc(593, 0, (long)edge + 4, 0, 0, 0, 0, &f);
		ok &= f && r == 14;
		sc(74, area, 0x4000, 1, 0, 0, 0, &f);
		ok &= !f;
		r = sc(593, 0, (long)edge, 0, 0, 0, 0, &f);
		ok &= f && r == 14;
		ok &= *edge == sizeof(want);
		sc(73, area, 0x8000, 0, 0, 0, 0, &f);
		ok &= !f;
	}
	check(30, ok, "593 unreadable size and unwritable output return EFAULT (ASSUMED)\n");
}

static void tls_setup(void)
{
	struct info_ex ie;
	u64 off, area, tp, *tcb, *dtv;
	int f;

	if (info(0, &ie) != 0 || ie.tls_size == 0)
		return;
	/* libkernel: offset = round_up(tls_size, tls_align); block at tp - offset. */
	off = (ie.tls_size + ie.tls_align - 1) & ~(u64)(ie.tls_align - 1);
	check(20, off == ie.tls_offset, "608 tls_offset == round_up(tls_size, tls_align)\n");
	area = (u64)sc(477, 0, 0x4000, 3, 0x1002, -1, 0, &f);	/* mmap anon RW */
	if (f)
		return;
	tp = area + ((off + 0x1f) & ~(u64)0x1f);
	memcpy((void *)(tp - off), (const void *)ie.tls_init_addr, ie.tls_init_size);
	tcb = (u64 *)tp;
	dtv = (u64 *)(area + 0x2000);
	dtv[0] = 1;			/* generation */
	dtv[1] = ie.tls_index;		/* highest index */
	dtv[ie.tls_index + 1] = tp - off;
	tcb[0] = tp;			/* %fs:0 self */
	tcb[1] = (u64)dtv;		/* %fs:8 DTV */
	sc(165, AMD64_SET_FSBASE, (long)&tp, 0, 0, 0, 0, &f);
	check(21, !f, "sysarch(AMD64_SET_FSBASE)\n");
}

void s04_rtld(void)
{
	struct info_ex ie;
	struct line l = { .n = 0 };
	void (*init)(u64, u64, void *);
	void *ms;
	int f;
	u64 i;
	long r;

	r = sc(599, 0, 0, 0, 0, 0, 0, &f);
	check(16, !f && r == 0, "599 process_needed_and_relocate\n");
	check(16, entry_cookie == 0x53454c46 && testkernel_cookie() == 0x53454c46,
	    "exec entered libkernel, relocated its private dependency and reached AT_ENTRY\n");
	/* Keep the no-argument invocation used by the S20 diagnostics. */
	check(16, entry_ap != 0 && (entry_ap[0] == 1 || (entry_ap[0] == 3 &&
	    ((char *)entry_ap[2])[0] == 'm' && ((char *)entry_ap[3])[0] == 's')) &&
	    entry_ap[entry_ap[0] + 1] == 0,
	    "libkernel preserves argc, argv and their terminator\n");
	{
		const char **env = (const char **)(entry_ap + entry_ap[0] + 2);
		const char *want = "M2_ENTRY=ok";
		const u64 *aux;
		u64 app = 0, base = 0, pagesz = 0;
		int env_ok = entry_ap[0] == 1, j;

		for (; *env != 0; env++) {
			for (j = 0; want[j] != 0 && (*env)[j] == want[j]; j++)
				;
			env_ok |= want[j] == 0 && (*env)[j] == 0;
		}
		aux = (const u64 *)(env + 1);
		for (; aux[0] != 0; aux += 2) {
			if (aux[0] == 9)
				app = aux[1];
			if (aux[0] == 7)
				base = aux[1];
			if (aux[0] == 6)
				pagesz = aux[1];
		}
		check(16, env_ok && app == (u64)_start && pagesz == 16384 &&
		    info(8193, &ie) == 0 && base == ie.segments[0].addr,
		    "libkernel preserves envp, AT_ENTRY, AT_BASE and 16 KiB auxv\n");
	}
	r = sc(596, 0, 0, 0, 0, 0, 0, &f);
	check(17, !f && r == 0, "596 do_copy_relocations\n");
	tls_setup();

	r = sc(592, (long)handles, 16, (long)&nhandles, 0, 0, 0, &f);
	check(18, !f && nhandles == 6 && handles[0] == 0 && handles[1] == 8193 &&
	    handles[2] == 1 && handles[3] == 2 && handles[4] == 3 && handles[5] == 4,
	    "592 get_list: exec, libkernel, two bootstrap objects and two explicit loads\n");
	/* A third 599 cannot change list order, references or relocated values. */
	{
		int again[16];
		u64 count = 0;
		int same = 1;
		sc(599, 0, 0, 0, 0, 0, 0, &f);
		same = !f;
		sc(592, (long)again, 16, (long)&count, 0, 0, 0, &f);
		same &= !f && count == nhandles;
		for (i = 0; same && i < count; i++)
			same &= again[i] == handles[i] && info(again[i], &ie) == 0 &&
			    ie.ref_count == 1;
		check(18, same && testkernel_cookie() == 0x53454c46,
		    "repeated 599 preserves objects, refs and relocated imports\n");
	}
	for (i = 0; i < nhandles; i++) {
		if (info(handles[i], &ie) != 0)
			continue;
		put(&l, "<118>sce.dynlib object handle ");
		hex(&l, (u64)handles[i]);
		put(&l, " name ");
		put(&l, ie.name);
		put(&l, " tls_index ");
		hex(&l, ie.tls_index);
		put(&l, " tls_offset ");
		hex(&l, ie.tls_offset);
		put(&l, " init ");
		hex(&l, ie.init_proc ? ie.init_proc - ie.segments[0].addr : 0);
		put(&l, " segments ");
		hex(&l, ie.segment_count);
		end(&l);
		if (handles[i] == 0)
			continue;	/* libkernel skips the executable */
		if (bytes_equal(ie.name, "testmod.prx", sizeof("testmod.prx"))) {
			testmod_handle = handles[i];
			testmod_base = ie.segments[0].addr;
		}
		ms = 0;
		if (sc(591, handles[i], (long)"module_start", (long)&ms, 0, 0, 0, &f) != 0 || f)
			ms = 0;
		init = (void (*)(u64, u64, void *))ie.init_proc;
		if (init) {
			init(0, 0, ms);
			init_calls++;
		}
	}
	check(19, init_calls == 1, "DT_INIT of testmod called once, by user space\n");
}

/* --- the program ------------------------------------------------------------------------------ */

int main(void)
{
	struct line l = { .n = 0 };
	void *sym = 0;
	int f;
	long r;

	{
		struct info_ex ie;
		int h = testkernel_load_system_module();
		int ok = h == 3 && info(h, &ie) == 0 && ie.ref_count == 2;
		if (h >= 0) {
			r = sc(595, h, 0, 0, 0, 0, 0, &f);
			ok &= !f && r == 0 && info(h, &ie) == 0 && ie.ref_count == 1;
		}
		check(18, ok,
		    "585 selects /system/common/lib through the libkernel test double and 594\n");
	}

	{
		struct info_ex ie;
		void *param = 0;
		int h = -1;
		r = sc(595, 8193, 0, 0, 0, 0, 0, &f);
		check(18, f && r == 16 && info(8193, &ie) == 0 && ie.ref_count == 1,
		    "595 refuses the last exec libkernel reference with EBUSY\n");
		r = sc(594, (long)"libkernel.prx", 0, (long)&h, 0, 0, 0, &f);
		check(18, !f && r == 0 && h == 8193 && info(h, &ie) == 0 && ie.ref_count == 2 &&
		    bytes_equal(ie.name, "libkernel.sprx", sizeof("libkernel.sprx")),
		    "594 of a libkernel alias reuses handle 8193\n");
		sc(595, h, 0, 0, 0, 0, 0, &f);
		check(18, !f && info(8193, &ie) == 0 && ie.ref_count == 1,
		    "595 drops an extra libkernel reference without retiring the exec role\n");
		sc(649, 8193, 8, (long)&param, 0, 0, 0, &f);
		check(18, !f && param != 0 && *(u64 *)param == 24,
		    "649 of libkernel returns its own module parameters\n");
	}

	title_members();
	check(0, testmod_add(2, 3) == 1005, "testmod_add(2, 3) == 1005 (import by NID; DT_INIT ran once before)\n");
	check(1, testmod_name_ok(), "module relocations: RELATIVE pointer and a JUMP_SLOT to its own export\n");
	check(2, tls_value == 0x1234, "static TLS initialised from .tdata\n");
	check(3, tls_zero == 0, "static TLS .tbss is zero\n");
	tls_value++;
	check(4, tls_value == 0x1235, "static TLS writable\n");
	module_info_tests((const char *)entry_ap[1]);

	r = sc(591, testmod_handle, (long)"testmod_add", (long)&sym, 0, 0, 0, &f);
	check(5, !f && r == 0 && sym != 0 && sym == (void *)testmod_export(0) &&
	      ((int (*)(int, int))sym)(2, 3) == 1005, "591 dlsym by name returns the bound import\n");
	sym = 0;
	r = sc(591, testmod_handle, (long)"ZZeejhEpSsc", (long)&sym, 0, 0, 0, &f);
	check(6, f && r == 3 && sym == 0, "591 dlsym by NID text fails ESRCH\n");
	r = sc(591, testmod_handle, (long)"ZZeejhEpSsc#A#A", (long)&sym, 0, 0, 0, &f);
	check(6, f && r == 3 && sym == 0, "591 dlsym by NID with suffix fails ESRCH\n");
	r = sc(591, testmod_handle, (long)"module_start", (long)&sym, 0, 0, 0, &f);
	check(7, f && r == 3 && sym == 0, "591 dlsym of module_start fails ESRCH\n");
	r = sc(591, testmod_handle, (long)"no_such_symbol", (long)&sym, 0, 0, 0, &f);
	check(7, f && r == 3, "591 dlsym of an unknown name fails ESRCH\n");
	r = sc(591, 0, (long)"testmod_add", (long)&sym, 0, 0, 0, &f);
	check(8, f && r == 3, "591 dlsym on handle 0 for a module's name fails ESRCH (console: ESRCH)\n");

	/* Layout (op-5xv.3): 608 into a 0x200-byte buffer filled with 0xA5 writes the 0x1a8-byte
	 * result and nothing from 0x1a8 on, so the last byte that differs from the pattern is
	 * 0x1a7. That byte is the top byte of ref_count (u32 at 0x1a4), which is 0x00 for any count
	 * below 2^24, including a count of 0: copyout writes it whatever its value, and 0x00 is
	 * not 0xA5. Console 11.00 also overwrites the input size with zero (op-s98.10,
	 * tests/experiments/m1_info_ex_size.expected). */
	{
		u64 raw[0x200 / 8];
		unsigned char *b = (unsigned char *)raw;
		int j, last;

		for (j = 0; j < (int)sizeof(raw); j++)
			b[j] = 0xa5;
		raw[0] = 0x1a8;
		r = sc(608, 0, 1, (long)raw, 0, 0, 0, &f);
		for (last = (int)sizeof(raw) - 1; last >= 0 && b[last] == 0xa5; last--)
			;
		check(30, !f && r == 0 && raw[0] == 0 && last == 0x1a7,
		      "608 writes its 0x1a8-byte result and nothing from 0x1a8 on\n");
	}
	{
		static const u64 sizes[] = { 0x1b0, 0x1a0, 0x160, 0x130, 0 };
		u64 raw[0x200 / 8];
		unsigned char *b = (unsigned char *)raw;
		int i, j, ok = 1;

		for (i = 0; i < (int)(sizeof(sizes) / sizeof(sizes[0])); i++) {
			memset(raw, 0xa5, sizeof(raw));
			raw[0] = sizes[i];
			r = sc(608, 0, 1, (long)raw, 0, 0, 0, &f);
			ok &= f && r == 22 && raw[0] == sizes[i];
			for (j = (int)sizeof(raw[0]); j < (int)sizeof(raw); j++)
				ok &= b[j] == 0xa5;
		}
		check(30, ok, "608 rejects other sizes with EINVAL and leaves the buffer unchanged\n");
	}

	{
		struct info_ex ie;
		const struct process_param *pp = 0;
		u64 ppsize = 0, n2 = 0;
		void *v = 0;
		int h = -1, list2[16];

		r = sc(594, (long)"/root/orbis/dynlib/testmod.prx", 0, (long)&h, 0, 0, 0, &f);
		check(9, !f && h == testmod_handle, "594 load_prx of a loaded module returns its handle\n");
		check(10, info(testmod_handle, &ie) == 0 && ie.ref_count == 2, "608 ref_count 2 after a second 594\n");
		r = sc(595, testmod_handle, 0, 0, 0, 0, 0, &f);
		check(11, !f && info(testmod_handle, &ie) == 0 && ie.ref_count == 1, "595 unload_prx drops ref_count to 1\n");
		r = sc(598, (long)&pp, (long)&ppsize, 0, 0, 0, 0, &f);
		check(12, !f && pp == &process_param && ppsize == 0x50 && pp->magic == 0x4942524f,
		      "598 get_proc_param: the executable's PT_SCE_PROCPARAM\n");
		r = sc(649, testmod_handle, 1, (long)&v, 0, 0, 0, &f);
		check(13, !f && info(testmod_handle, &ie) == 0 && (u64)v == ie.init_proc, "649 index 1 == 608 init_proc\n");
		r = sc(659, (long)list2, 16, (long)&n2, 0, 0, 0, &f);
		{
			int ok = !f && n2 == nhandles;
			for (int i = 0; ok && i < n2; i++)
				ok &= list2[i] == handles[i] && info(list2[i], &ie) == 0;
			check(14, ok, "659 get_list2 lists the same objects\n");
		}
	}

	/* Hardening (op-s98.7): hostile modules, made by tests/orbis/build.py from testmod.prx. */
	{
		u64 n = 0;
		long e;

		e = sc(594, (long)"/root/orbis/dynlib/bad/textreloc.prx", 0, (long)&h_bad, 0, 0, 0, &f);
		check(22, f && e == 8, "594 of a module relocating its text fails ENOEXEC\n");
		sc(592, (long)handles, 16, (long)&n, 0, 0, 0, &f);
		check(23, n == nhandles, "the failed 594 left nothing behind (592 count unchanged)\n");
		e = sc(594, (long)"/root/orbis/dynlib/bad/misaligned.prx", 0, (long)&h_bad, 0, 0, 0, &f);
		check(24, f && e == 8, "594 of a module with a PT_LOAD not on a 16 KiB page fails ENOEXEC\n");
		e = sc(594, (long)"/root/orbis/dynlib/bad/strtab.prx", 0, (long)&h_bad, 0, 0, 0, &f);
		check(25, f && e == 8, "594 of a module whose strtab is outside DYNLIBDATA fails ENOEXEC\n");
		e = sc(594, (long)"/tmp/fifo.prx", 0, (long)&h_bad, 0, 0, 0, &f);
		check(26, f, "594 of a FIFO fails at once\n");
		e = sc(594, (long)"/dev/zero", 0, (long)&h_bad, 0, 0, 0, &f);
		check(15, f && e == 13, "594 of a device fails EACCES\n");
		e = sc(594, (long)"/tmp/nx/testmod.prx", 0, (long)&h_bad, 0, 0, 0, &f);
		check(27, f && e == 13, "594 from a noexec mount fails EACCES\n");
		e = sc(594, (long)"/root/orbis/dynlib", 0, (long)&h_bad, 0, 0, 0, &f);
		check(28, f && e == 13, "594 of a directory fails EACCES\n");
	}
	{
		struct info_ex ie;
		u64 n = 0;
		int h = -1, old = testmod_handle;
		void *sym2 = 0;
		long e1, e2;

		/* testmod has one reference left (check 11): the last 595 retires the handle. */
		sc(595, old, 0, 0, 0, 0, 0, &f);
		ie.size = sizeof ie;
		e1 = sc(608, old, 1, (long)&ie, 0, 0, 0, &f) == 3 && f;
		e2 = sc(595, old, 0, 0, 0, 0, 0, &f) == 3 && f;
		sc(592, (long)handles, 16, (long)&n, 0, 0, 0, &f);
		check(29, e1 && e2 && n == 5, "the last 595 retires the handle (608 and 595 ESRCH, 592 lists 5)\n");
		{
			struct module_info mi;
			mi.size = sizeof(mi);
			r = sc(593, old, (long)&mi, 0, 0, 0, 0, &f);
			check(30, f && r == 3,
			    "593 rejects the retired testmod handle with ESRCH (ASSUMED)\n");
		}
		sc(594, (long)"/root/orbis/dynlib/testmod.prx", 0, (long)&h, 0, 0, 0, &f);
		check(30, !f && h > old && info(h, &ie) == 0 && ie.ref_count == 1 &&
		      sc(591, h, (long)"testmod_add", (long)&sym2, 0, 0, 0, &f) == 0 && !f &&
		      sym2 == (void *)testmod_export(0) && testmod_add(2, 3) == 5,
		      "594 again loads a fresh copy with a new handle; PLT binds to the new uninitialized copy\n");
		testmod_handle = h;
	}
	{
		struct info_ex ie;
		int h = -1;
		int (*name_ok)(void) = 0;

		r = sc(594, (long)"testmod.self.prx", 0, (long)&h, 0, 0, 0, &f);
		check(18, !f && r == 0 && info(h, &ie) == 0 &&
		    bytes_equal(ie.name, "testmod.self.prx", sizeof("testmod.self.prx")),
		    "594 maps a generated fake SELF module through the shared reader\n");
		if (!f && h >= 0 && info(h, &ie) == 0) {
			if (ie.init_proc != 0)
				((void (*)(u64, u64, void *))ie.init_proc)(0, 0, 0);
			r = sc(591, h, (long)"testmod_name_ok", (long)&name_ok,
			    0, 0, 0, &f);
			check(18, !f && r == 0 && name_ok != 0 && name_ok() == 1,
			    "fake SELF module has working RELATIVE and JUMP_SLOT relocations\n");
			sc(595, h, 0, 0, 0, 0, 0, &f);
		}
	}

	/* Differential evidence: addresses relative to each object's base. */
	struct info_ex final_info;
	info(testmod_handle, &final_info);
	put(&l, "<118>sce.dynlib bind testmod_add testmod+");
	hex(&l, testmod_export(0) - final_info.segments[0].addr);
	put(&l, " testmod_name_ok testmod+");
	hex(&l, testmod_export(1) - final_info.segments[0].addr);
	end(&l);
	put(&l, "<118>sce.dynlib tls tls_value tp-");
	{
		u64 tp, a = (u64)&tls_value, z = (u64)&tls_zero;
		__asm__("mov %%fs:0, %0" : "=r"(tp));
		hex(&l, tp - a);
		put(&l, " tls_zero tp-");
		hex(&l, tp - z);
	}
	end(&l);
	return fails;
}
