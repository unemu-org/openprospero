/* Our common/lib libkernel double needs bootdep; this executable does not.
 * Its entry has already checked bootdep's cookie before entering main.
 * Unlike dynlib_test, this probe requires no explicit common/bootdep load.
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
	int handles[8], f;
	u64 count = 0;
	int (*cookie)(void) = 0;
	i64 r;

	r = sc6(592, (i64)handles, 8, (i64)&count, 0, 0, 0, &f);
	if (f || r != 0 || count != 6 || handles[0] != 0 || handles[1] != 8193)
		return (1);
	r = sc6(591, handles[4], (i64)"bootdep_cookie", (i64)&cookie, 0, 0, 0, &f);
	if (f || r != 0 || cookie == 0 || cookie() != 0x53454c46 ||
	    testkernel_cookie() != 0x53454c46)
		return (2);
	out("priv-needed: common libkernel resolved private bootdep\n");
	return (0);
}
