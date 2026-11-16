/* SPDX-License-Identifier: BSD-2-Clause
 * Authored M3t-3 fixtures; no retail inputs. Markers are assertions only:
 * the external observer owns execution-path, transaction and cleanup proof.
 */
#ifndef XLATE_FORK_COMMON_H
#define XLATE_FORK_COMMON_H
#include "sce_test.h"
#include <compat/sce/sce_thread_context.h>
#include <compat/sce/sce_signal_context.h>
#define FF_PAGE 16384UL
#define FF_RFPROC 0x10
#define FF_RFFDG 4
#define FF_RFCFDG 0x1000
#define FF_RFMEM 0x20
#define FF_REPEAT 12
struct ff_thread {
    void (*entry)(void *); void *arg,*stack; u64 stack_size;
    void *tls; u64 tls_size; volatile i64 *ctid,*ptid;
    int flags; void *rtp,*spare[3];
};
struct ff_slot { volatile i64 tid,done; void (*entry)(void *); void *arg; };
struct ff_action { void (*handler)(int,void *,void *); int flags; unsigned mask[4]; };
struct ff_stack { void *sp; u64 size; int flags; };
_Static_assert(sizeof(struct ff_thread)==104,"guest thr_new layout");
_Static_assert(sizeof(struct ff_action)==32,"guest sigaction layout");
_Static_assert(sizeof(struct ff_stack)==24,"guest sigaltstack layout");
void *memcpy(void *,const void *,u64);
void *memset(void *,int,u64);
int ff_equal(const void *,const void *,u64);
int ff_selected(const char *,const char *);
i64 ff_call(i64,i64,i64,i64);
i64 ff_fork(void);
i64 ff_tid(void);
void ff_event(const char *,const char *);
void ff_require(int);
int ff_result(const char *,int);
void ff_tick(void);
int ff_await(volatile u64 *,u64);
int ff_await_ticks(volatile u64 *,u64,unsigned);
void *ff_map(int);
int ff_pipe(int [2]);
int ff_wait(i64,int);
int ff_nochild(void);
int ff_spawn(unsigned,void (*)(void *),void *);
void ff_join(unsigned);
extern struct ff_slot ff_slots[3];
int ff_avx(void);
static inline u64 ff_load(volatile u64 *p) { return __atomic_load_n(p,__ATOMIC_ACQUIRE); }
static inline void ff_store(volatile u64 *p,u64 n) { __atomic_store_n(p,n,__ATOMIC_RELEASE); }
#ifdef IPMI_PUBLIC_ENTRY
#define FF_MAIN(run) int main(int argc,char **argv) { return run(argc,argv); }
#else
#define FF_MAIN(run) int main(long *ap) { return run((int)*ap,(char **)(ap+1)); }
#endif
#endif
