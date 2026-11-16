/* SPDX-License-Identifier: BSD-2-Clause
 * Authored M3t-2 fixtures. No kernel/retail image input or address output.
 */
#ifndef XLATE_SUSPEND_COMMON_H
#define XLATE_SUSPEND_COMMON_H
#include "sce_test.h"
#include <compat/sce/sce_thread_context.h>
#include <compat/sce/sce_signal_context.h>

struct sf_thread {
    void (*entry)(void *); void *arg, *stack; u64 stack_size;
    void *tls; u64 tls_size; volatile i64 *ctid, *ptid;
    int flags; void *rtp, *spare[3];
};
struct sf_action { void (*handler)(int,void *,void *); int flags; unsigned mask[4]; };
struct sf_altstack { void *sp; u64 size; int flags; };
void *memcpy(void *,const void *,u64);
void *memset(void *,int,u64);
int sf_equal(const void *,const void *,u64);
i64 sf_call(i64,i64,i64,i64);
i64 sf_tid(void);
void sf_require(int);
void sf_tick(void);
void sf_event(const char *,const char *);
int sf_result(const char *,int);
int sf_await(volatile u64 *,u64);
int sf_spawn(void (*)(void *));
void sf_join(void);
void sf_exit(void) __attribute__((noreturn));
int sf_suspend(void);
int sf_resume(void);
int sf_get(struct sce_thread_context *);
extern volatile i64 sf_target_tid;
int sf_avx(void);
static inline u64 sf_load(volatile u64 *p)
{ return __atomic_load_n(p,__ATOMIC_ACQUIRE); }
static inline void sf_store(volatile u64 *p,u64 n)
{ __atomic_store_n(p,n,__ATOMIC_RELEASE); }
#ifdef IPMI_PUBLIC_ENTRY
#define SF_MAIN(run) int main(int argc,char **argv) { return run(argc,argv); }
#else
#define SF_MAIN(run) int main(long *ap) { return run((int)*ap,(char **)(ap+1)); }
#endif
#endif
