/* Both R_X86_64_64 pointers and ordinary PLT calls must select by library. */
#include <stdint.h>
extern int sibling_a(void), sibling_b(void);
extern int sibling_a_data, sibling_b_data;
static int *volatile sibling_a_data_ptr = &sibling_a_data;
static int *volatile sibling_b_data_ptr = &sibling_b_data;
int (*volatile sibling_a_ptr)(void) = sibling_a;
int (*volatile sibling_b_ptr)(void) = sibling_b;
__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct { uint64_t size; uint32_t magic, version; uint64_t sdk; }
module_param = { 24, 0x3c13f4bf, 1, 0x01000051 };

int sibling_check(void)
{
 return (*sibling_a_data_ptr == 41 && *sibling_b_data_ptr == 73 &&
     sibling_a_ptr() == 41 && sibling_b_ptr() == 73 &&
     sibling_a() == 41 && sibling_b() == 73);
}
