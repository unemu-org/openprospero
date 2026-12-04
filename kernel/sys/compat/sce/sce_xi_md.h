/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_XI_MD_H_
#define _COMPAT_SCE_XI_MD_H_
#include <compat/sce/sce.h>
#include <machine/frame.h>
#if defined(SCE_HOST_AMD64)
#define XI_HOST_NUMBER(tf) ((tf)->tf_rax)
#define XI_HOST_ARGS(tf) (&(tf)->tf_rdi)
#define XI_HOST_SECOND(tf) ((tf)->tf_rdx)
#define XI_HOST_PC(tf) ((tf)->tf_rip)
#define XI_HOST_SP(tf) ((tf)->tf_rsp)
#elif defined(SCE_HOST_ARM64)
#define XI_HOST_NUMBER(tf) ((tf)->tf_x[8])
#define XI_HOST_ARGS(tf) ((tf)->tf_x)
#define XI_HOST_SECOND(tf) ((tf)->tf_x[1])
#define XI_HOST_PC(tf) ((tf)->tf_elr)
#define XI_HOST_SP(tf) ((tf)->tf_sp)
#else
#error "unsupported XI host"
#endif
/* Fixed guest x86 values, never ARM status/selector/FPU values. */
/* Match x86jit's guest MXCSR mask on every host. Native AMD can expose
 * bit 17 (0x2ffff); it must not enter XI snapshots or committed 417 images. */
#define XI_X86_MXCSR_MASK 0xffffU
#if defined(SCE_HOST_AMD64)
#include <machine/psl.h>
#include <machine/segments.h>
#include <machine/fpu.h>
#define XI_X86_USER PSL_USER
#define XI_X86_USERCHANGE PSL_USERCHANGE
#define XI_X86_CS _ucodesel
#define XI_X86_SS _udatasel
#define XI_X86_FS _ufssel
#define XI_X86_GS _ugssel
#else
#define XI_X86_USER 0x202UL
#define XI_X86_USERCHANGE 0x254dd5UL
#define XI_X86_CS 0x43
#define XI_X86_SS 0x3b
#define XI_X86_FS 0x13
#define XI_X86_GS 0x1b
#endif
#define XI_X86_TRACE 0x100UL
#define XI_X86_DIRECTION 0x400UL
#define XI_X86_HASSEGS 1U
#endif
