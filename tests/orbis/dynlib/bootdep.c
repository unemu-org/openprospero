/* Own dependency needed only by the exec libkernel double. */
#include <stdint.h>

#ifndef M2_BOOTDEP_VALUE
#define M2_BOOTDEP_VALUE 0x53454c46
#endif

__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct {
	uint64_t size;
	uint32_t magic, version;
	uint64_t sdk;
} module_param = { 24, 0x3c13f4bf, 1, 0x01000051 };

__attribute__((noinline)) int
bootdep_value(void)
{
	return (M2_BOOTDEP_VALUE);
}

int
bootdep_cookie(void)
{
	return (bootdep_value());
}
