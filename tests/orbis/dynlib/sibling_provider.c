/* Own files share a module identity, but publish independent libraries. */
#include <stdint.h>
__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct { uint64_t size; uint32_t magic, version; uint64_t sdk; }
module_param = { 24, 0x3c13f4bf, 1, 0x01000051 };

int SIBLING_DATA = SIBLING_VALUE;

__attribute__((noinline)) int sibling_cookie(void)
{
 return (SIBLING_VALUE);
}

int SIBLING_FUNCTION(void)
{
 return (sibling_cookie());
}
