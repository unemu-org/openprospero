/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Native execution of the actual freestanding implementation (ADR-017).
 */
#include <assert.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "trophy.c"

#define EXPECT(call, expected) do { int got_ = (call), want_ = (expected); \
	if (got_ != want_) { fprintf(stderr, "line %d: %s: %x != %x\n", \
	__LINE__, #call, (unsigned)got_, (unsigned)want_); abort(); } } while (0)

static void
fresh(void)
{
	EXPECT(trophy_fini(0, NULL, NULL), 0);
	EXPECT(trophy_init(0, NULL, NULL), 0);
}

static int32_t
context(int32_t user)
{
	int32_t id = -1;
	EXPECT(sceNpTrophyCreateContext(&id, user, 0, 0), 0);
	assert(id > 0);
	return (id);
}

static int32_t
handle(void)
{
	int32_t id = -1;
	EXPECT(sceNpTrophyCreateHandle(&id), 0);
	assert(id > 0);
	return (id);
}

static void
initialization(void)
{
	int32_t out = 77;
	EXPECT(sceNpTrophyCreateContext(&out, -1, 100, 1), E(NOT_INITIALIZED));
	assert(out == 77);
	EXPECT(sceNpTrophyCreateHandle(&out), E(NOT_INITIALIZED));
	assert(out == 77);
	EXPECT(sceNpTrophyDestroyContext(-1), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyDestroyHandle(-1), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyAbortHandle(-1), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyGetGameIcon(-1, -1, NULL, NULL), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyGetGroupIcon(-1, -1, 32, NULL, NULL), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyGetTrophyIcon(-1, -1, -1, NULL, NULL), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyGetGameInfo(-1, -1, NULL, NULL), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyGetGroupInfo(-1, -1, 32, NULL, NULL), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyGetTrophyInfo(-1, -1, -1, NULL, NULL), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyRegisterContext(-1, -1, 1), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyCaptureScreenshot(-1, NULL, 5), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyShowTrophyList(-1, -1), E(NOT_INITIALIZED));
	EXPECT(sceNpTrophyUnlockTrophy(-1, -1, -1, &out), E(NOT_INITIALIZED));
	assert(out == 77);
	EXPECT(sceNpTrophyGetTrophyUnlockState(-1, -1, NULL, NULL), E(NOT_INITIALIZED));
	EXPECT(trophy_init(0, NULL, NULL), 0);
}

/* All context+handle calls: sentinel order, lookup order, unknown/cross-kind IDs. */
static int
invoke(unsigned op, int32_t c, int32_t h)
{
	size_t size = 0;
	int32_t platinum = 77;
	uint32_t count;
	struct trophy_game_data gd = { .size = sizeof(gd) };
	struct trophy_group_data gr = { .size = sizeof(gr) };
	struct trophy_data td = { .size = sizeof(td) };

	switch (op) {
	case 0: return (sceNpTrophyGetGameIcon(c, h, NULL, &size));
	case 1: return (sceNpTrophyGetGroupIcon(c, h, -1, NULL, &size));
	case 2: return (sceNpTrophyGetTrophyIcon(c, h, 127, NULL, &size));
	case 3: return (sceNpTrophyGetGameInfo(c, h, NULL, &gd));
	case 4: return (sceNpTrophyGetGroupInfo(c, h, -1, NULL, &gr));
	case 5: return (sceNpTrophyGetTrophyInfo(c, h, 127, NULL, &td));
	case 6: return (sceNpTrophyRegisterContext(c, h, 0));
	case 7: return (sceNpTrophyShowTrophyList(c, h));
	case 8: return (sceNpTrophyUnlockTrophy(c, h, 127, &platinum));
	default: return (sceNpTrophyGetTrophyUnlockState(c, h, NULL, &count));
	}
}

static void
ids_and_capacity(void)
{
	fresh();
	int32_t c = context(1), h = handle(), out = 77;
	assert(c != h);
	EXPECT(sceNpTrophyCreateContext(NULL, -1, 100, 1), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyCreateContext(&out, -1, 100, 1), E(INVALID_ARGUMENT));
	assert(out == 77);
	EXPECT(sceNpTrophyCreateContext(&out, -1, 100, 0), E(INVALID_USER_ID));
	assert(out == 77);
	EXPECT(sceNpTrophyCreateContext(&out, 0, 100, 0), E(INVALID_NP_SERVICE_LABEL));
	EXPECT(sceNpTrophyCreateContext(&out, 0, UINT32_MAX, 0), E(INVALID_NP_SERVICE_LABEL));
	assert(out == 77);
	EXPECT(sceNpTrophyCreateContext(&out, 1, 0, 0), E(CONTEXT_ALREADY_EXISTS));
	assert(out == -1);
	EXPECT(sceNpTrophyCreateHandle(NULL), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyCreateContext(&out, 0, 99, 0), 0);
	EXPECT(sceNpTrophyDestroyContext(out), 0);
	/* -2 is not rejected by the userId sentinel check. */
	EXPECT(sceNpTrophyCreateContext(&out, -2, 99, 0), 0);
	EXPECT(sceNpTrophyDestroyContext(out), 0);
	for (unsigned op = 0; op < 10; op++) {
		EXPECT(invoke(op, -1, -1), E(INVALID_CONTEXT));
		EXPECT(invoke(op, 0, -1), E(INVALID_HANDLE));
		EXPECT(invoke(op, 0, 0), E(INVALID_HANDLE));
		EXPECT(invoke(op, -2, h), E(INVALID_CONTEXT));
		EXPECT(invoke(op, c, -2), E(INVALID_HANDLE));
		EXPECT(invoke(op, h, h), E(INVALID_CONTEXT));
		EXPECT(invoke(op, c, c), E(INVALID_HANDLE));
	}
	for (int32_t bad = -2; bad <= 0; bad++) {
		EXPECT(sceNpTrophyDestroyContext(bad), E(INVALID_CONTEXT));
		EXPECT(sceNpTrophyDestroyHandle(bad), E(INVALID_HANDLE));
		EXPECT(sceNpTrophyAbortHandle(bad), E(INVALID_HANDLE));
	}
	EXPECT(sceNpTrophyAbortHandle(h), 0);
	EXPECT(sceNpTrophyShowTrophyList(c, h), 0);
	EXPECT(sceNpTrophyDestroyHandle(h), 0);
	EXPECT(sceNpTrophyDestroyHandle(h), E(INVALID_HANDLE));
	EXPECT(sceNpTrophyAbortHandle(h), E(INVALID_HANDLE));
	int32_t newer = handle();
	assert(newer > h);
	EXPECT(sceNpTrophyDestroyContext(c), 0);
	EXPECT(sceNpTrophyDestroyContext(c), E(INVALID_CONTEXT));
	assert(context(1) > newer);
	fresh();
	for (int i = 0; i < 8; i++) context(i);
	out = 77;
	EXPECT(sceNpTrophyCreateContext(&out, 20, 0, 0), E(CONTEXT_EXCEEDS_MAX));
	assert(out == -1);
	/* Capacity check precedes duplicate comparison. */
	EXPECT(sceNpTrophyCreateContext(&out, 0, 0, 0), E(CONTEXT_EXCEEDS_MAX));
	for (int i = 0; i < 4; i++) handle();
	out = 77;
	EXPECT(sceNpTrophyCreateHandle(&out), E(HANDLE_EXCEEDS_MAX));
	assert(out == -1);
}

static void
icons(void)
{
	fresh();
	int32_t c = context(1), h = handle();
	unsigned char buffer[4] = {1, 2, 3, 4};
	size_t n = 0;
	EXPECT(sceNpTrophyGetGameIcon(c, h, NULL, NULL), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyGetGameIcon(c, h, buffer, &n), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyGetGameIcon(c, h, NULL, &n), E(ICON_FILE_NOT_FOUND));
	assert(n == 0);
	n = sizeof(buffer);
	EXPECT(sceNpTrophyGetGameIcon(c, h, buffer, &n), E(ICON_FILE_NOT_FOUND));
	for (int32_t g = -2; g <= 32; g++) {
		int expected = (g >= -1 && g <= 31) ? E(ICON_FILE_NOT_FOUND) : E(INVALID_GROUP_ID);
		EXPECT(sceNpTrophyGetGroupIcon(c, h, g, buffer, &n), expected);
	}
	EXPECT(sceNpTrophyGetGroupIcon(c, h, 32, NULL, NULL), E(INVALID_GROUP_ID));
	EXPECT(sceNpTrophyGetGroupIcon(c, h, 0, NULL, NULL), E(INVALID_ARGUMENT));
	n = 0;
	EXPECT(sceNpTrophyGetGroupIcon(c, h, 0, buffer, &n), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyGetGroupIcon(c, h, 0, NULL, &n), E(ICON_FILE_NOT_FOUND));
	EXPECT(sceNpTrophyGetTrophyIcon(c, h, -1, NULL, NULL), E(INVALID_TROPHY_ID));
	EXPECT(sceNpTrophyGetTrophyIcon(c, h, 128, NULL, NULL), E(INVALID_TROPHY_ID));
	EXPECT(sceNpTrophyGetTrophyIcon(c, h, 0, NULL, NULL), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyGetTrophyIcon(c, h, 0, buffer, &n), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyGetTrophyIcon(c, h, 127, NULL, &n), E(ICON_FILE_NOT_FOUND));
	n = sizeof(buffer);
	EXPECT(sceNpTrophyGetTrophyIcon(c, h, 0, buffer, &n), E(ICON_FILE_NOT_FOUND));
	assert(n == sizeof(buffer) && buffer[0] == 1 && buffer[3] == 4);
	/* Syntactic checks precede lookup, which checks handle before context. */
	EXPECT(sceNpTrophyGetGameIcon(0, 0, NULL, NULL), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyGetGroupIcon(-1, -1, 32, NULL, NULL), E(INVALID_CONTEXT));
	EXPECT(sceNpTrophyGetTrophyIcon(c, -1, 128, NULL, NULL), E(INVALID_HANDLE));
}

static void
payload(const void *p, size_t n, int id)
{
	const unsigned char *b = p;
	uint64_t size;
	memcpy(&size, b, 8);
	assert(size == n);
	if (id >= -1) {
		int32_t got;
		memcpy(&got, b + 8, 4);
		assert(got == id);
	}
	for (size_t i = id >= -1 ? 12 : 8; i < n; i++) assert(b[i] == 0);
}

static void
registration_info_unlock(void)
{
	fresh();
	int32_t c = context(1), h = handle(), plat = 77;
	uint32_t count = 77;
	struct trophy_unlock_flags flags;
	memset(&flags, 0x5a, sizeof(flags));
	EXPECT(sceNpTrophyUnlockTrophy(c, h, 0, &plat), E(NOT_REGISTERED));
	assert(plat == -1);
	EXPECT(sceNpTrophyGetTrophyUnlockState(c, h, &flags, &count), E(NOT_REGISTERED));
	assert(flags.words[0] == 0x5a5a5a5a && count == 77);
	EXPECT(sceNpTrophyGetTrophyUnlockState(c, h, NULL, NULL), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyRegisterContext(c, h, 1), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyRegisterContext(0, 0, UINT64_MAX), E(INVALID_ARGUMENT));

#define INFO_TEST(details_type, data_type, call, id) do { \
	struct details_type d; struct data_type a; \
	memset(&d, 0x5a, sizeof(d)); memset(&a, 0x5a, sizeof(a)); \
	d.size = sizeof(d); a.size = sizeof(a); \
	EXPECT(call(c, h, NULL, NULL), E(INVALID_ARGUMENT)); \
	EXPECT(call(c, h, &d, &a), E(NOT_REGISTERED)); \
	assert(((unsigned char *)&d)[8] == 0x5a && ((unsigned char *)&a)[8] == 0x5a); \
	for (unsigned i = 0; i < 4; i++) { \
		d.size = i == 0 ? 0 : i == 1 ? sizeof(d)-1 : i == 2 ? sizeof(d)+1 : UINT64_C(0x100000000)+sizeof(d); \
		EXPECT(call(0, 0, &d, &a), E(INVALID_ARGUMENT)); \
		d.size = sizeof(d); \
		a.size = i == 0 ? 0 : i == 1 ? sizeof(a)-1 : i == 2 ? sizeof(a)+1 : UINT64_C(0x100000000)+sizeof(a); \
		EXPECT(call(0, 0, &d, &a), E(INVALID_ARGUMENT)); \
		a.size = sizeof(a); \
	} \
	EXPECT(sceNpTrophyRegisterContext(c, h, 0), 0); \
	EXPECT(call(c, h, &d, &a), 0); payload(&d, sizeof(d), id); payload(&a, sizeof(a), id); \
	EXPECT(call(c, h, &d, NULL), 0); EXPECT(call(c, h, NULL, &a), 0); \
	EXPECT(sceNpTrophyRegisterContext(c, h, 0), E(ALREADY_REGISTERED)); \
	EXPECT(sceNpTrophyDestroyContext(c), 0); c = context(1); \
} while (0)
#define GAME(c,h,d,a) sceNpTrophyGetGameInfo(c,h,d,a)
#define GROUP(c,h,d,a) sceNpTrophyGetGroupInfo(c,h,-1,d,a)
#define TROPHY(c,h,d,a) sceNpTrophyGetTrophyInfo(c,h,127,d,a)
	INFO_TEST(trophy_game_details, trophy_game_data, GAME, -2);
	INFO_TEST(trophy_group_details, trophy_group_data, GROUP, -1);
	INFO_TEST(trophy_details, trophy_data, TROPHY, 127);
	EXPECT(sceNpTrophyGetGroupInfo(c, h, 32, NULL, NULL), E(INVALID_GROUP_ID));
	EXPECT(sceNpTrophyGetGroupInfo(c, h, -2, NULL, NULL), E(INVALID_GROUP_ID));
	EXPECT(sceNpTrophyGetTrophyInfo(c, h, 128, NULL, NULL), E(INVALID_TROPHY_ID));
	EXPECT(sceNpTrophyGetTrophyInfo(c, h, -1, NULL, NULL), E(INVALID_TROPHY_ID));
	plat = 77;
	EXPECT(sceNpTrophyUnlockTrophy(-1, h, 0, &plat), E(INVALID_CONTEXT));
	assert(plat == 77);
	EXPECT(sceNpTrophyUnlockTrophy(c, -1, 0, &plat), E(INVALID_HANDLE));
	assert(plat == 77);
	EXPECT(sceNpTrophyUnlockTrophy(c, h, -1, &plat), E(INVALID_TROPHY_ID));
	EXPECT(sceNpTrophyUnlockTrophy(c, h, 128, &plat), E(INVALID_TROPHY_ID));
	assert(plat == 77);
	EXPECT(sceNpTrophyUnlockTrophy(c, h, 0, NULL), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyUnlockTrophy(0, 0, 0, &plat), E(INVALID_HANDLE));
	assert(plat == -1);
	EXPECT(sceNpTrophyRegisterContext(c, h, 0), 0);
	struct trophy_group_data gr = { .size = sizeof(gr) };
	struct trophy_data td = { .size = sizeof(td) };
	EXPECT(sceNpTrophyGetGroupInfo(c, h, 31, NULL, &gr), 0);
	payload(&gr, sizeof(gr), 31);
	EXPECT(sceNpTrophyGetTrophyInfo(c, h, 0, NULL, &td), 0);
	payload(&td, sizeof(td), 0);
	for (int i = 0; i < 2; i++) {
		EXPECT(sceNpTrophyUnlockTrophy(c, h, 127, &plat), 0);
		assert(plat == -1);
		EXPECT(sceNpTrophyGetTrophyUnlockState(c, h, &flags, &count), 0);
		for (unsigned j = 0; j < 4; j++) assert(flags.words[j] == 0);
		assert(count == 0);
	}
	EXPECT(sceNpTrophyGetTrophyUnlockState(c, h, NULL, &count), 0);
	EXPECT(sceNpTrophyGetTrophyUnlockState(c, h, &flags, NULL), 0);
	int32_t h2 = handle();
	EXPECT(sceNpTrophyRegisterContext(c, h2, 0), E(ALREADY_REGISTERED));
	EXPECT(sceNpTrophyUnlockTrophy(c, h2, 0, &plat), 0);
	EXPECT(trophy_init(0, NULL, NULL), 0);
	EXPECT(sceNpTrophyUnlockTrophy(c, h2, 0, &plat), 0);
	fresh();
	EXPECT(sceNpTrophyShowTrophyList(c, h), E(INVALID_HANDLE));
	int32_t next = context(1);
	assert(next > h2);
}

static void
screenshots(void)
{
	fresh();
	int32_t c = context(1), h = handle();
	struct trophy_screenshot_target t[4] = {{c, 0}, {c, 127}, {c, 1}, {c, 2}};
	EXPECT(sceNpTrophyCaptureScreenshot(-1, NULL, 5), E(INVALID_HANDLE));
	EXPECT(sceNpTrophyCaptureScreenshot(h, NULL, 5), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyCaptureScreenshot(h, NULL, UINT32_MAX), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyCaptureScreenshot(0, NULL, 1), E(INVALID_ARGUMENT));
	EXPECT(sceNpTrophyCaptureScreenshot(h, NULL, 0), 0);
	EXPECT(sceNpTrophyCaptureScreenshot(h, t, 0), 0);
	EXPECT(sceNpTrophyCaptureScreenshot(h, t, 4), 0);
	t[0].context = -1; t[0].trophy_id = -1;
	EXPECT(sceNpTrophyCaptureScreenshot(0, t, 1), E(INVALID_CONTEXT));
	t[0].context = c;
	EXPECT(sceNpTrophyCaptureScreenshot(0, t, 1), E(INVALID_TROPHY_ID));
	t[0].trophy_id = 128;
	EXPECT(sceNpTrophyCaptureScreenshot(h, t, 1), E(INVALID_TROPHY_ID));
	t[0].trophy_id = 0; t[1].context = -1;
	EXPECT(sceNpTrophyCaptureScreenshot(0, t, 2), E(INVALID_CONTEXT));
	t[1].context = c;
	EXPECT(sceNpTrophyCaptureScreenshot(0, t, 2), E(INVALID_HANDLE));
	t[1].context = 0;
	EXPECT(sceNpTrophyCaptureScreenshot(h, t, 2), E(INVALID_CONTEXT));
	for (int i = 1; i < 4; i++) t[i].context = context(i + 1);
	struct trophy_screenshot_target copy[4]; memcpy(copy, t, sizeof(t));
	EXPECT(sceNpTrophyCaptureScreenshot(h, t, 4), 0);
	assert(memcmp(copy, t, sizeof(t)) == 0);
	EXPECT(sceNpTrophyShowTrophyList(c, h), 0); /* no registration requirement */
}

#define THREADS 4
#define ROUNDS 200
static int32_t issued[THREADS * ROUNDS * 2];
static unsigned waiting, go;
static void *
creator(void *arg)
{
	unsigned n = (unsigned)(uintptr_t)arg;
	__atomic_add_fetch(&waiting, 1, __ATOMIC_RELEASE);
	while (!__atomic_load_n(&go, __ATOMIC_ACQUIRE)) ;
	for (unsigned i = 0; i < ROUNDS; i++) {
		int32_t c = context(100 + (int)n), h = handle();
		issued[(n * ROUNDS + i) * 2] = c; issued[(n * ROUNDS + i) * 2 + 1] = h;
		EXPECT(sceNpTrophyRegisterContext(c, h, 0), 0);
		EXPECT(sceNpTrophyDestroyContext(c), 0);
		EXPECT(sceNpTrophyDestroyHandle(h), 0);
	}
	return (NULL);
}
static int
compare_id(const void *a, const void *b)
{
	int32_t x = *(const int32_t *)a, y = *(const int32_t *)b;
	return ((x > y) - (x < y));
}
static void
concurrency_and_id_exhaustion(void)
{
	pthread_t threads[THREADS];
	fresh();
	for (unsigned i = 0; i < THREADS; i++) assert(pthread_create(&threads[i], NULL, creator, (void *)(uintptr_t)i) == 0);
	while (__atomic_load_n(&waiting, __ATOMIC_ACQUIRE) != THREADS) ;
	__atomic_store_n(&go, 1, __ATOMIC_RELEASE);
	for (unsigned i = 0; i < THREADS; i++) assert(pthread_join(threads[i], NULL) == 0);
	qsort(issued, THREADS * ROUNDS * 2, sizeof(int32_t), compare_id);
	int32_t *flat = issued;
	for (unsigned i = 1; i < THREADS * ROUNDS * 2; i++) assert(flat[i] > flat[i-1]);
	fresh();
	/* Internal test access avoids an exported test hook or billions of calls. */
	last_id = INT32_MAX - 1;
	int32_t c = context(1), out = 77;
	assert(c == INT32_MAX);
	EXPECT(sceNpTrophyCreateHandle(&out), E(EXCEEDS_MAX)); assert(out == -1);
	EXPECT(sceNpTrophyDestroyContext(c), 0);
	EXPECT(sceNpTrophyCreateContext(&out, 1, 0, 0), E(EXCEEDS_MAX)); assert(out == -1);
	fresh();
	EXPECT(sceNpTrophyCreateHandle(&out), E(EXCEEDS_MAX));
}

int
main(void)
{
	initialization();
	ids_and_capacity();
	icons();
	registration_info_unlock();
	screenshots();
	concurrency_and_id_exhaustion();
	EXPECT(trophy_fini(0, NULL, NULL), 0);
	puts("trophy: all native contract checks passed");
	return (0);
}
