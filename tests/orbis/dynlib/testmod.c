/* S04 test module (ET_SCE_DYNAMIC after orbis-elf): one exported function, a DT_INIT that marks
 * that it ran, and a pointer that needs a relocation (R_X86_64_RELATIVE) to read back right.
 * Freestanding: no libc, no libkernel import. */
#include <stdint.h>

struct module_param {
	uint64_t size;
	uint32_t magic;
	uint32_t version;
	uint64_t sdk_version;
};
/* PT_SCE_MODULEPARAM after orbis-elf; layout as orbsdk's crtlib (doc-22 section 6). */
__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct module_param module_param = {
	.size = sizeof module_param, .magic = 0x3c13f4bf, .version = 1, .sdk_version = 0x01000051,
};

static int init_ran;
static const char greeting[] = "testmod";
/* Needs R_X86_64_RELATIVE: an absolute address of module data, stored in module data. */
const char *const testmod_name = greeting;

/* DT_INIT (lld's default -init symbol). */
void _init(void)
{
	init_ran++;
}

/* Exported: 1000 is added when DT_INIT ran exactly once before the call. */
__attribute__((noinline)) int testmod_add(int a, int b)
{
	return a + b + (init_ran == 1 ? 1000 : 0);
}

/* Exported: the relocated pointer must point at the module's own string, and a call to the
 * module's own preemptible export goes through its PLT (R_X86_64_JUMP_SLOT to a symbol this module
 * defines), which the loader must bind like any import. */
int testmod_name_ok(void)
{
	return testmod_name == greeting && testmod_name[0] == 't' && testmod_add(0, 0) == 1000;
}
