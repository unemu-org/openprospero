/* SPDX-License-Identifier: BSD-2-Clause
 * FreeBSD arm64 exec starts x0 at argc; keep the kernel's aligned stack.
 * Used only by the independent prison0 M3t-3 reaper.
 */
.text
.globl _start
.type _start,%function
_start:
    bl main
    mov x8, #1
    svc #0
    brk #0
.size _start, .-_start
.section .note.GNU-stack,"",%progbits
