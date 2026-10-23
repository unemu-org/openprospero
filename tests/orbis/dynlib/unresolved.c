/* Own module only. build.py replaces these two import NIDs with NIDs of
 * m2_missing_first / m2_missing_second; testmod remains the declared provider
 * and exports neither. The PLT is ordinary lld output, with no custom trap. */
#include <stdint.h>

extern int testmod_add(int, int);
extern int testmod_name_ok(void);

__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct {
	uint64_t size;
	uint32_t magic, version;
	uint64_t sdk;
} module_param = { 24, 0x3c13f4bf, 1, 0x01000051 };

uint64_t unresolved_value(int second)
{
	const unsigned char *plt;

	if (second & 1)
		__asm__("leaq testmod_name_ok@PLT(%%rip), %0" : "=r"(plt));
	else
		__asm__("leaq testmod_add@PLT(%%rip), %0" : "=r"(plt));
	if (second & 2)
		return ((uint64_t)(plt + 6));
	/* x86-64 PLT: jmp *disp32(%rip). Check before interpreting it. */
	if (plt[0] != 0xff || plt[1] != 0x25)
		return (0);
	return (*(const volatile uint64_t *)(plt + 6 + *(const int32_t *)(plt + 2)));
}

int unresolved_call(int second)
{
	return (second ? testmod_name_ok() : testmod_add(1, 2));
}
