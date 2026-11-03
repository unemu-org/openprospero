/* Independent loader fixture; no trophy implementation or Sony bytes. */
#include <stdint.h>

__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct { uint64_t size; uint32_t magic, version; uint64_t sdk; }
module_param = { 0x18, 0x3c13f4bf, 1, 0x11008001 };

#ifndef TROPHY_MARKER
#define TROPHY_MARKER 101
#endif
static int state;
int _init(unsigned long size, const void *args, void *start)
{
	(void)size; (void)args; (void)start;
	state = 1;
	return (TROPHY_MARKER + 1);
}
int _fini(void)
{
	state = 2;
	return (TROPHY_MARKER + 2);
}
int trophy_state(void) { return (state); }
/* Keep a real self PLT/GOT for the SDK module emitter and kernel binder. */
int trophy_marker(void) { return (TROPHY_MARKER + (trophy_state() < 0)); }

