/* Own strong FUNC and OBJECT exports; neither has an initializer. */
#include "../images/sce_test.h"
__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct { u64 size; unsigned magic, version; u64 sdk; }
module_param = { 24, 0x3c13f4bf, 1, 0x01000051 };
int absfunc_data = 73;
__attribute__((noinline)) int absfunc_target(int a, int b) { return (a + b); }
int absfunc_provider_probe(void) { return (absfunc_target(1,2)); }
