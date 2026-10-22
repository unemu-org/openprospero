/* Own native ELF: a fake Sony PHDR must not select another sysvec. */
#include "sce_test.h"

__attribute__((section(".fake_procparam"), used))
static const struct {
	u64 size;
	unsigned int magic, version, sdk;
} fake_param = { 0x14, 0, 1, 0 };

int
main(void)
{
	int f, state = -1, meta[2] = {0, 3}, oid[12];
	u64 oid_size = sizeof(oid), size = sizeof(state);
	const char *name = "kern.sce.proc_state";

	sc6(202, (i64)meta, 2, (i64)oid, (i64)&oid_size, (i64)name, slen(name), &f);
	if (f || oid_size == 0 || oid_size > sizeof(oid))
		return (1);
	sc6(202, (i64)oid, oid_size / sizeof(int), (i64)&state, (i64)&size, 0, 0, &f);
	if (f || size != sizeof(state) || (state & 1) != 0)
		return (2);
	out("native-collision: FreeBSD sysvec PASS\n");
	return (0);
}
