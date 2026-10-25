/* Own address imports: build.py changes only absfunc_glob's R64 to GLOB_DAT. */
#include "../images/sce_test.h"
extern int absfunc_target(int, int);
__attribute__((visibility("hidden"))) int (*volatile absfunc_r64)(int, int) = absfunc_target;
__attribute__((visibility("hidden"))) int (*volatile absfunc_glob)(int, int) = absfunc_target;
__attribute__((visibility("hidden"))) char *volatile absfunc_offset = (char *)absfunc_target + 19;
/* Force the R64 target to offset 1 modulo 8, as in a packed wire record. */
__attribute__((visibility("hidden"), aligned(8)))
volatile struct __attribute__((packed)) {
 char tag;
 int (*cb)(int, int);
 char tail;
} absfunc_packed = { 0x35, absfunc_target, 0x57 };
u64 absfunc_slot(unsigned index)
{
 return (index == 0 ? (u64)absfunc_r64 : index == 1 ? (u64)absfunc_glob :
     index == 2 ? (u64)absfunc_offset :
     absfunc_packed.tag == 0x35 && absfunc_packed.tail == 0x57 ?
     (u64)absfunc_packed.cb : 0);
}
#ifdef ABSFUNC_MODULE
__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct { u64 size; unsigned magic, version; u64 sdk; }
module_param = { 24, 0x3c13f4bf, 1, 0x01000051 };
#endif
int absfunc_probe(void) { return (absfunc_target(1,2)); }
