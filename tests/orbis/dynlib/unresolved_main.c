/* Entered by our libkernel double only after its first successful 599.
 * The native supervisor execs this three times: observe, then each call. */
#include "../images/sce_test.h"
#include "unresolved_expected.h"

extern u64 unresolved_value(int);
extern int unresolved_call(int);

__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct {
	u64 size;
	unsigned int magic, entries;
	u64 sdk, rest[7];
} process_param = { 0x50, 0x4942524f, 1, 0x01000051, {0} };

static int
bound_export(int h, const char *name, const unsigned char *plt)
{
	u64 addr = 0, slot;
	int f;
	i64 r;

	if (plt[0] != 0xff || plt[1] != 0x25)
		return (0);
	slot = *(const volatile u64 *)(plt + 6 + *(const int *)(plt + 2));
	r = sc6(591, h, (i64)name, (i64)&addr, 0, 0, 0, &f);
	return (!f && r == 0 && addr != 0 && addr < 0x800000000000UL && slot == addr);
}

int main(long *ap)
{
	static const char *bad[] = { "/root/orbis/dynlib/unresolved-data.prx",
	    "/root/orbis/dynlib/unresolved-r64.prx", "/root/orbis/dynlib/unresolved-weak.prx" };
	static const char *missing[] = { "m2_missing_first", "m2_missing_second" };
	const char *mode = ap[0] == 2 ? (const char *)ap[2] : "";
	const unsigned char *value_plt, *call_plt;
	u64 addr;
	int f, h, i, wrapper_h;
	i64 r;

	/* A sentinel on either wrapper must fail, never count as the crash. */
	__asm__("leaq unresolved_value@PLT(%%rip), %0" : "=r"(value_plt));
	__asm__("leaq unresolved_call@PLT(%%rip), %0" : "=r"(call_plt));
	h = -1;
	r = sc6(594, (i64)"/root/orbis/dynlib/unresolved.prx", 0, (i64)&h, 0, 0, 0, &f);
	if (f || r != 0 || h < 0 || !bound_export(h, "unresolved_value", value_plt) ||
	    !bound_export(h, "unresolved_call", call_plt))
		return (5);
	wrapper_h = h;
	out("unresolved: wrapper PLT bindings match real exports\n");
	r = sc6(599, 0, 0, 0, 0, 0, 0, &f);
	if (f || r != 0 || unresolved_value(0) != unresolved_value(2) ||
	    unresolved_value(1) != unresolved_value(3))
		return (1);
	out("unresolved: 599 success, both JMPREL slots at PLT continuation\n");
	/* 594 uses the same relocation policy and rolls back real failures. */
	for (i = 0; i < 3; i++) {
		h = -1;
		r = sc6(594, (i64)bad[i], 0, (i64)&h, 0, 0, 0, &f);
		if (!f || r != 2 || h != -1)
			return (2);
	}
	out("unresolved: strong DATA and weak imports still refused ENOENT\n");
	/* Same module/library identity as testmod, now exporting both NIDs. */
	h = -1;
	r = sc6(594, (i64)"/root/orbis/dynlib/unresolved-provider.prx", 0, (i64)&h,
	    0, 0, 0, &f);
	if (f || r != 0 || h < 0)
		return (6);
	for (i = 0; i < 2; i++) {
		addr = 0;
		r = sc6(591, h, (i64)missing[i], (i64)&addr, 0, 0, 0, &f);
		if (f || r != 0 || addr == 0 || addr >= 0x800000000000UL)
			return (7);
	}
	if (unresolved_value(0) == unresolved_value(2) ||
            unresolved_value(1) == unresolved_value(3))
                return (8);
        r = sc6(595, h, 0, 0, 0, 0, 0, &f);
        if (f || r != 0 || unresolved_value(0) != unresolved_value(2) ||
            unresolved_value(1) != unresolved_value(3))
                return (10);
	r = sc6(599, 0, 0, 0, 0, 0, 0, &f);
	if (f || r != 0 || unresolved_value(0) != unresolved_value(2) ||
	    unresolved_value(1) != unresolved_value(3))
		return (9);
	out("unresolved: later 594 binds old imports; unload restores resolver\n");
	if (mode[0] == 'o')
		return (0);
	if (mode[0] != 'c' || mode[1] != 'a' || mode[2] != 'l' ||
	    mode[3] != 'l' || (mode[4] != '1' && mode[4] != '2') || mode[5] != 0)
		return (3);
	if (!bound_export(wrapper_h, "unresolved_call", call_plt))
		return (5);
	out("unresolved: calling missing function\n");
	(void)unresolved_call(mode[4] == '2');
	return (4);
}
