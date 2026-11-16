/* SPDX-License-Identifier: BSD-2-Clause
 * Own C1 fixture protocol v1; shared by assembly and timing-only C images.
 * Full field/interval definitions: ../c1-fixtures.md.
 */
#ifndef XLATE_C1_PROTOCOL_H
#define XLATE_C1_PROTOCOL_H
#define C1_MAGIC 0x31463143
#define C1_VERSION 1
#define C1_INTEGER 1
#define C1_MEMORY 2
#define C1_SSE2 3
#define C1_CHAIN_TINY 4
#define C1_CHAIN_LARGE 5
#define C1_EMPTY 6
#define C1_CONTENTION 9
#define C1_INIT_EMPTY 7
#define C1_INIT_THREAD 8
#define C1_INTEGER_SEED 0x12345678
#define C1_ARRAY_WORDS 256
#define C1_TINY_BLOCKS 16
#define C1_LARGE_BLOCKS 1024

#ifndef __ASSEMBLER__
static inline void xlate_c1_marker(unsigned long sequence, unsigned long workload)
{
    unsigned long result = 39;
    register unsigned long a3 __asm__("r10") = 0;
    register unsigned long a4 __asm__("r8") = 0;
    register unsigned long a5 __asm__("r9") = C1_VERSION;
    /* FreeBSD returns a secondary value in rdx; XI may clear r10/r8/r9.
     * Model all four as outputs so consecutive markers reload their tags. */
    __asm__ volatile("syscall" : "+a"(result), "+d"(workload),
          "+r"(a3), "+r"(a4), "+r"(a5)
        : "D"((unsigned long)C1_MAGIC), "S"(sequence)
        : "rcx", "r11", "cc", "memory");
}
#endif
#endif
