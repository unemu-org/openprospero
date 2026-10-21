/* op-mol.6: the same dynamic image at title and listed system paths.
 * The two independently written libkernel doubles export different cookies.
 * Binding this import after 599 must reuse the variant mapped by exec.
 */
#include "../images/sce_test.h"

extern int testkernel_cookie(void);

__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct {
	u64 size;
	unsigned int magic, entries;
	u64 sdk, rest[7];
} process_param = { 0x50, 0x4942524f, 1, 0x01000051, {0} };

int main(void)
{
	int f, handles[4];
	u64 count = 0;
	i64 type;

	type = sc6(610, -1, 0, 0, 0, 0, 0, &f);
	if (f || (type != 0 && type != 2))
		return (1);
	if (testkernel_cookie() != (type == 0 ? 0x53454c46 : 0x5359534b))
		return (2);
	/* Only one libkernel, still pinned at 8193, plus its bootdep. */
	if (sc6(592, (i64)handles, 4, (i64)&count, 0, 0, 0, &f) != 0 ||
	    f || count != 3 || handles[0] != 0 || handles[1] != 8193)
		return (3);
	out(type == 0 ? "kernel-profile: title libkernel\n" :
	    "kernel-profile: system libkernel_sys\n");
	return (0);
}
