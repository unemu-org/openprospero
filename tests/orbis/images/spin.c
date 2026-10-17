/* S20: a long-running Sony process with a known call stack, for dtrace -p, ustack() and
 * gdbstub checks. spin_outer -> spin_middle -> spin_inner -> write(1, "", 0) in a loop; never
 * exits (kill it). Built with frame pointers, as Sony's own code is (push rbp; mov rbp, rsp in
 * every libkernel function, S16). */
#include "sce_test.h"

volatile u64 spin_count;

__attribute__((noinline)) static void spin_inner(void)
{
	int f;
	sc6(NR_WRITE, 1, (i64)"", 0, 0, 0, 0, &f);
	for (int i = 0; i < 20000; i++)
		spin_count++;
}

__attribute__((noinline)) static void spin_middle(void)
{
	spin_inner();
	__asm__ volatile("" ::: "memory");
}

__attribute__((noinline)) static void spin_outer(void)
{
	spin_middle();
	__asm__ volatile("" ::: "memory");
}

int main(void)
{
	out("spin: running\n");
	for (;;)
		spin_outer();
	return 0;
}
