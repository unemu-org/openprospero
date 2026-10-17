/*
 * Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S19 (op-5ry.24): guest-side checks of SSE4a and of the CPU features TCG leaves out, against the
 * semantics in the AMD64 Architecture Programmer's Manual (Vol. 4, EXTRQ/INSERTQ/MOVNTSS/MOVNTSD;
 * Vol. 1 for misaligned SSE mode, MXCSR.MM bit 17, CPUID Fn8000_0001 ECX bit 7).
 *
 * Plain FreeBSD amd64 program (static, stock libc). Same binary for TCG on the Mac and KVM on
 * Legion: run both and diff the output. Every line is one of:
 *   PASS <name> ...            defined by the manual and matches
 *   FAIL <name> ... want=...   defined by the manual and does not match
 *   INFO <name> ...            undefined by the manual or implementation-specific; compare TCG/KVM
 *
 * Manual semantics used (AMD APM Vol. 4, EXTRQ and INSERTQ):
 *   - field length is bits 5:0, bit index is bits 5:0 of the second immediate (imm forms) or
 *     bits 13:8 of the source (EXTRQ xmm) / bits 77:72 of the source (INSERTQ xmm, length 69:64);
 *   - a length of 0 means 64;
 *   - if index + length > 64 the result is undefined;
 *   - EXTRQ zero-extends the field into the low quadword; INSERTQ keeps the other low bits;
 *   - the upper quadword of the destination is undefined after both.
 */
#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <cpuid.h>

typedef long long v2di __attribute__((vector_size(16)));

static int fails, passes;

static uint64_t mask(unsigned len) { return len >= 64 ? ~0ULL : (1ULL << len) - 1; }

/* Reference model. Returns 0 when the manual leaves the result undefined. */
static int ref_extrq(uint64_t x, unsigned len, unsigned idx, uint64_t *out)
{
	len &= 63; idx &= 63;
	if (len == 0) len = 64;
	if (idx + len > 64) return 0;
	*out = (x >> idx) & mask(len);
	return 1;
}

static int ref_insertq(uint64_t d, uint64_t s, unsigned len, unsigned idx, uint64_t *out)
{
	len &= 63; idx &= 63;
	if (len == 0) len = 64;
	if (idx + len > 64) return 0;
	*out = (d & ~(mask(len) << idx)) | ((s & mask(len)) << idx);
	return 1;
}

static uint64_t lo(v2di v) { return (uint64_t)v[0]; }
static uint64_t hi(v2di v) { return (uint64_t)v[1]; }

/* FNV-1a over undefined-case results, so TCG and KVM can be compared with one line each. */
static uint64_t fnv = 1469598103934665603ULL;
static void fold(uint64_t v) { for (int i = 0; i < 8; i++) { fnv ^= (v >> (8 * i)) & 0xff; fnv *= 1099511628211ULL; } }

static const uint64_t D = 0x0123456789abcdefULL, DH = 0xfedcba9876543210ULL;
static const uint64_t S = 0xa5a55a5ac3c33c3cULL, SH = 0x1122334455667788ULL;

static void check(const char *name, int defined, uint64_t got, uint64_t want, uint64_t gothi)
{
	if (!defined)
		printf("INFO %s lo=%#018llx hi=%#018llx (undefined)\n", name, (unsigned long long)got,
		    (unsigned long long)gothi);
	else if (got == want) {
		passes++;
		printf("PASS %s lo=%#018llx hi=%#018llx\n", name, (unsigned long long)got,
		    (unsigned long long)gothi);
	} else {
		fails++;
		printf("FAIL %s lo=%#018llx want=%#018llx hi=%#018llx\n", name, (unsigned long long)got,
		    (unsigned long long)want, (unsigned long long)gothi);
	}
}

/* Immediate forms need compile-time immediates; encode the bytes so imm8 bits 7:6 can be set. */
#define EXTRQ_I(L, I) do {                                                              \
	register v2di v __asm__("xmm0") = { (long long)D, (long long)DH }; uint64_t w = 0;\
	__asm__ volatile(".byte 0x66,0x0f,0x78,0xc0," #L "," #I : "+x"(v));               \
	int def = ref_extrq(D, L, I, &w);                                                   \
	check("extrq_imm len=" #L " idx=" #I, def, lo(v), w, hi(v));                       \
	printf("INFO extrq_imm_hi_kept len=" #L " idx=" #I " %d\n", hi(v) == DH);          \
} while (0)

#define INSERTQ_I(L, I) do {                                                            \
	v2di v = { (long long)D, (long long)DH }, s = { (long long)S, (long long)SH };    \
	uint64_t w = 0;                                                                     \
	register v2di x0 __asm__("xmm0") = v; register v2di x1 __asm__("xmm1") = s;      \
	__asm__ volatile(".byte 0xf2,0x0f,0x78,0xc1," #L "," #I : "+x"(x0) : "x"(x1));   \
	int def = ref_insertq(D, S, L, I, &w);                                              \
	check("insertq_imm len=" #L " idx=" #I, def, lo(x0), w, hi(x0));                   \
	printf("INFO insertq_imm_hi_kept len=" #L " idx=" #I " %d\n", hi(x0) == DH);       \
} while (0)

static v2di extrq_r(v2di d, v2di c) { __asm__("extrq %1, %0" : "+x"(d) : "x"(c)); return d; }
static v2di insertq_r(v2di d, v2di s) { __asm__("insertq %1, %0" : "+x"(d) : "x"(s)); return d; }

static void test_reg_forms(void)
{
	int bad_e = 0, bad_i = 0, ok_e = 0, ok_i = 0, hi_e = 0, hi_i = 0;
	uint64_t fe = 0, fi = 0;
	for (unsigned junk = 0; junk < 2; junk++)
	for (unsigned len = 0; len < 64; len++)
		for (unsigned idx = 0; idx < 64; idx++) {
			/* junk: set the ignored bits (7:6 of each control byte, and the rest of the qword). */
			uint64_t jl = junk ? 0xc0 : 0, jrest = junk ? 0xdead0000beef0000ULL : 0;
			uint64_t ctl = jrest | ((idx | jl) << 8) | (len | jl);
			v2di d = { (long long)D, (long long)DH };
			v2di c = { (long long)ctl, (long long)SH };
			v2di r = extrq_r(d, c);
			uint64_t w;
			if (ref_extrq(D, len, idx, &w)) {
				if (lo(r) == w) ok_e++;
				else if (bad_e++ < 8)
					printf("FAIL extrq_reg len=%u idx=%u junk=%u lo=%#llx want=%#llx\n", len, idx,
					    junk, (unsigned long long)lo(r), (unsigned long long)w);
			} else { fold(lo(r)); fold(hi(r)); }
			hi_e += hi(r) == DH;
			fe ^= lo(r);

			v2di s = { (long long)S, (long long)(ctl & 0xffffffffffff0000ULL) |
			    (long long)(((idx | jl) << 8) | (len | jl)) };
			r = insertq_r(d, s);
			if (ref_insertq(D, S, len, idx, &w)) {
				if (lo(r) == w) ok_i++;
				else if (bad_i++ < 8)
					printf("FAIL insertq_reg len=%u idx=%u junk=%u lo=%#llx want=%#llx\n", len, idx,
					    junk, (unsigned long long)lo(r), (unsigned long long)w);
			} else { fold(lo(r)); fold(hi(r)); }
			hi_i += hi(r) == DH;
			fi ^= lo(r);
		}
	printf("%s extrq_reg defined cases ok=%d bad=%d (of 2x64x64, junk bits 0 and set)\n",
	    bad_e ? "FAIL" : "PASS", ok_e, bad_e);
	printf("%s insertq_reg defined cases ok=%d bad=%d\n", bad_i ? "FAIL" : "PASS", ok_i, bad_i);
	fails += bad_e + bad_i; passes += !bad_e + !bad_i;
	printf("INFO reg_forms upper_qword_kept extrq=%d insertq=%d of 8192\n", hi_e, hi_i);
	printf("INFO reg_forms undefined_cases_hash=%#018llx\n", (unsigned long long)fnv);
	(void)fe; (void)fi;
}

static void test_imm_forms(void)
{
	EXTRQ_I(0, 0);    /* length 0 = 64 */
	EXTRQ_I(1, 0);
	EXTRQ_I(1, 63);
	EXTRQ_I(8, 4);
	EXTRQ_I(16, 48);  /* idx + len = 64 */
	EXTRQ_I(63, 1);
	EXTRQ_I(32, 32);
	EXTRQ_I(0xc8, 0xc4); /* ignored bits 7:6 set: len 8, idx 4 */
	EXTRQ_I(0, 8);    /* 64 + 8 > 64: undefined */
	EXTRQ_I(40, 40);  /* undefined */
	EXTRQ_I(8, 60);   /* undefined */
	INSERTQ_I(0, 0);
	INSERTQ_I(1, 0);
	INSERTQ_I(1, 63);
	INSERTQ_I(8, 4);
	INSERTQ_I(16, 48);
	INSERTQ_I(63, 1);
	INSERTQ_I(32, 32);
	INSERTQ_I(0xc8, 0xc4);
	INSERTQ_I(0, 8);
	INSERTQ_I(40, 40);
	INSERTQ_I(8, 60);
}

static void test_movnt(void)
{
	int bad = 0;
	for (int off = 0; off < 16; off++) {
		unsigned char buf[48];
		memset(buf, 0x11, sizeof buf);
		v2di v = { (long long)0x8877665544332211ULL, (long long)0xffeeddccbbaa9988ULL };
		__asm__ volatile("movntss %1, %0; sfence" : "=m"(*(uint32_t *)(buf + 8 + off)) : "x"(v));
		for (int i = 0; i < 48; i++) {
			unsigned char want = (i >= 8 + off && i < 12 + off) ? (0x11 * (i - 8 - off + 1)) : 0x11;
			if (buf[i] != want) bad++;
		}
		memset(buf, 0x11, sizeof buf);
		__asm__ volatile("movntsd %1, %0; sfence" : "=m"(*(uint64_t *)(buf + 8 + off)) : "x"(v));
		for (int i = 0; i < 48; i++) {
			unsigned char want = (i >= 8 + off && i < 16 + off) ? (0x11 * (i - 8 - off + 1)) : 0x11;
			if (buf[i] != want) bad++;
		}
	}
	printf("%s movntss_movntsd 16 offsets (unaligned allowed), wrong bytes=%d\n", bad ? "FAIL" : "PASS", bad);
	if (bad) fails++; else passes++;
}

/* Faulting probes: the handler jumps back with the signal number. */
static sigjmp_buf jb;
static void on_sig(int sig) { siglongjmp(jb, sig); }

static int probe(void (*fn)(void *), void *arg)
{
	int sig = sigsetjmp(jb, 1);
	if (sig == 0) { fn(arg); return 0; }
	return sig;
}

static const char *sname(int s)
{
	return s == 0 ? "none" : s == SIGILL ? "SIGILL" : s == SIGBUS ? "SIGBUS" : s == SIGSEGV ? "SIGSEGV" :
	    s == SIGFPE ? "SIGFPE" : "other";
}

static void p_movaps(void *p) { v2di v; __asm__ volatile("movaps (%1), %0" : "=x"(v) : "r"(p) : "memory"); }
static void p_addps(void *p) { v2di v = {0, 0}; __asm__ volatile("addps (%1), %0" : "+x"(v) : "r"(p) : "memory"); }
static void p_vmovaps(void *p) { v2di v; __asm__ volatile("vmovaps (%1), %0" : "=x"(v) : "r"(p) : "memory"); }
static void p_vaddps(void *p) { v2di v = {0, 0}; __asm__ volatile("vaddps (%1), %0, %0" : "+x"(v) : "r"(p) : "memory"); }
static void p_ldmxcsr(void *p) { __asm__ volatile("ldmxcsr (%0)" : : "r"(p) : "memory"); }
static void p_xsavec(void *p) { __asm__ volatile("xsavec (%0)" : : "r"(p), "a"(7), "d"(0) : "memory"); }
static void p_xsaveopt(void *p) { __asm__ volatile("xsaveopt (%0)" : : "r"(p), "a"(7), "d"(0) : "memory"); }
static void p_clzero(void *p) { __asm__ volatile(".byte 0x0f,0x01,0xfc" : : "a"(p) : "memory"); }
static void p_extrq(void *p) { (void)p; v2di v = {1, 2}; __asm__ volatile("extrq $8, $0, %0" : "+x"(v)); }

static void test_features(void)
{
	unsigned a, b, c, d;
	__cpuid(0x80000001, a, b, c, d);
	printf("INFO cpuid sse4a=%u misalignsse=%u\n", (c >> 6) & 1, (c >> 7) & 1);
	__cpuid_count(0xd, 1, a, b, c, d);
	printf("INFO cpuid xsaveopt=%u xsavec=%u xgetbv1=%u xsaves=%u\n", a & 1, (a >> 1) & 1, (a >> 2) & 1, (a >> 3) & 1);
	__cpuid(0x80000008, a, b, c, d);
	printf("INFO cpuid clzero=%u\n", b & 1);

	static unsigned char fx[512] __attribute__((aligned(64)));
	__asm__ volatile("fxsave %0" : "=m"(fx));
	uint32_t mxcsr, mxmask;
	memcpy(&mxcsr, fx + 24, 4); memcpy(&mxmask, fx + 28, 4);
	printf("INFO mxcsr=%#x mxcsr_mask=%#x mm_bit_supported=%u\n", mxcsr, mxmask, (mxmask >> 17) & 1);

	struct sigaction sa;
	memset(&sa, 0, sizeof sa);
	sa.sa_handler = on_sig;
	sigaction(SIGILL, &sa, NULL); sigaction(SIGBUS, &sa, NULL); sigaction(SIGSEGV, &sa, NULL);

	static unsigned char buf[64] __attribute__((aligned(64)));
	static unsigned char xs[4096] __attribute__((aligned(64)));
	printf("INFO fault movaps_unaligned=%s\n", sname(probe(p_movaps, buf + 8)));
	printf("INFO fault addps_m128_unaligned=%s\n", sname(probe(p_addps, buf + 8)));
	printf("INFO fault vaddps_m128_unaligned=%s\n", sname(probe(p_vaddps, buf + 8)));
	printf("INFO fault vmovaps_unaligned=%s\n", sname(probe(p_vmovaps, buf + 8)));
	printf("INFO fault movaps_aligned=%s\n", sname(probe(p_movaps, buf)));

	/* Misaligned SSE mode: set MXCSR.MM (bit 17) and retry the legacy ops. */
	uint32_t mm = mxcsr | (1u << 17);
	int s = probe(p_ldmxcsr, &mm);
	uint32_t now;
	__asm__ volatile("stmxcsr %0" : "=m"(now));
	printf("INFO ldmxcsr_with_MM=%s mxcsr_after=%#x\n", sname(s), now);
	if (s == 0) {
		printf("INFO fault_MM movaps_unaligned=%s\n", sname(probe(p_movaps, buf + 8)));
		printf("INFO fault_MM addps_m128_unaligned=%s\n", sname(probe(p_addps, buf + 8)));
		__asm__ volatile("ldmxcsr %0" : : "m"(mxcsr));
	}

	printf("INFO exec xsavec=%s\n", sname(probe(p_xsavec, xs)));
	printf("INFO exec xsaveopt=%s\n", sname(probe(p_xsaveopt, xs)));
	printf("INFO exec clzero=%s\n", sname(probe(p_clzero, xs + 64)));
	printf("INFO exec extrq=%s\n", sname(probe(p_extrq, NULL)));
}

int main(void)
{
	setvbuf(stdout, NULL, _IOLBF, 0);
	test_features();
	test_imm_forms();
	test_reg_forms();
	test_movnt();
	printf("SUMMARY pass=%d fail=%d\n", passes, fails);
	return fails != 0;
}
