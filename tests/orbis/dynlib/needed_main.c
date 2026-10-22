/* Own images only: missing start-up need, renamed provider, and EACCES. */
#include "../images/sce_test.h"
#include "unresolved_expected.h"

extern u64 unresolved_value(int);

__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct {
	u64 size;
	unsigned int magic, entries;
	u64 sdk, rest[7];
} process_param = { 0x50, 0x4942524f, 1, 0x01000051, {0} };

static int
same(const char *a, const char *b)
{
	while (*a != 0 && *a == *b) {
		a++;
		b++;
	}
	return (*a == *b);
}

static int
list(int *handles, u64 *count)
{
	int f;
	i64 r;

	r = sc6(592, (i64)handles, 16, (i64)count, 0, 0, 0, &f);
	return (!f && r == 0 && *count <= 16);
}

int
main(void)
{
	u64 (*value)(int) = 0;
	u64 count, before, addr = 0;
	u64 info[0x160 / 8];
	int handles[16], h = -1, provider = -1, f;
	i64 r;

	/* Reaching main proves that the libkernel double's first 599 succeeded. */
	if (unresolved_value(0) != M2_EXPECTED_FIRST ||
	    unresolved_value(1) != M2_EXPECTED_SECOND)
		return (1);
	r = sc6(599, 0, 0, 0, 0, 0, 0, &f);
	if (f || r != 0 || unresolved_value(0) != M2_EXPECTED_FIRST ||
	    unresolved_value(1) != M2_EXPECTED_SECOND)
		return (2);
	out("needed: missing startup module skipped, exact sentinels stable\n");

	r = sc6(594, (i64)"/root/orbis/dynlib/alias-parent.prx", 0, (i64)&h, 0, 0, 0, &f);
	if (f || r != 0 || h < 0 || !list(handles, &count))
		return (3);
	for (u64 i = 0; i < count; i++) {
		info[0] = sizeof(info);
		r = sc6(593, handles[i], (i64)info, 0, 0, 0, 0, &f);
		if (f || r != 0 || same((const char *)&info[1], "testmod.prx"))
			return (4);
		if (same((const char *)&info[1], "testmod2.prx"))
			provider = handles[i];
	}
	if (provider < 0)
		return (5);
	r = sc6(591, provider, (i64)"testmod_add", (i64)&addr, 0, 0, 0, &f);
	if (f || r != 0 || addr == 0 || addr >= 0x800000000000UL)
		return (6);
	r = sc6(591, h, (i64)"unresolved_value", (i64)&value, 0, 0, 0, &f);
	if (f || r != 0 || value == 0 || value(0) != addr)
		return (7);
	out("needed: DT_NEEDED testmod2.prx selected and bound module testmod\n");

	/* Root can read mode 000. Drop all uid privilege before the negative load. */
	before = count;
	r = sc6(23, 65534, 0, 0, 0, 0, 0, &f);
	if (f || r != 0)
		return (8);
	h = -1;
	r = sc6(594, (i64)"/tmp/needed-denied/parent.prx", 0, (i64)&h, 0, 0, 0, &f);
	if (!f || r != 13 || h != -1 || !list(handles, &count) || count != before)
		return (9);
	out("needed: unreadable dependency fails EACCES and rolls back\n");
	return (0);
}
