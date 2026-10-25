/* A real STT_OBJECT import, in contrast to the callable address slots. */
#include "../images/sce_test.h"
extern int absfunc_data;
extern int absfunc_target(int,int);
static int *volatile absfunc_data_ptr = &absfunc_data;
__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct { u64 size; unsigned magic, version; u64 sdk; }
module_param = { 24, 0x3c13f4bf, 1, 0x01000051 };
int absfunc_data_read(void) { return (absfunc_target(*absfunc_data_ptr,0)); }
