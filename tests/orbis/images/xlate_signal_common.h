/* SPDX-License-Identifier: BSD-2-Clause
 * Authored M3t-1 guest fixtures. No native host signal/TLS operations here.
 * Output is symbolic; raw contexts belong in the supervisor's private store.
 */
#ifndef XLATE_SIGNAL_COMMON_H
#define XLATE_SIGNAL_COMMON_H
#include "sce_test.h"
#include <compat/sce/sce_signal_context.h>

#define M3_SIGINFO 0x40
#define M3_ONSTACK 0x1
#define M3_RESTART 0x2
#define M3_RESETHAND 0x4
#define M3_NODEFER 0x10
#define M3_PAGE 16384UL
#define M3_FLAGS_MASK 0xcd5UL /* CF/PF/AF/ZF/SF/DF/OF; all defined by POPFQ. */
struct m3_action {
    void (*handler)(int, void *, void *);
    int flags;
    unsigned mask[4];
};
struct m3_stack { void *sp; u64 size; int flags; };
struct m3_thread {
    void (*entry)(void *); void *arg, *stack; u64 stack_size;
    void *tls; u64 tls_size; volatile i64 *ctid, *ptid;
    int flags; void *rtp, *spare[3];
};
void *memcpy(void *, const void *, u64);
void *memset(void *, int, u64);
int m3_equal(const void *, const void *, u64);
i64 m3_call(i64, i64, i64, i64);
int m3_install(int, struct m3_action *, struct m3_action *);
unsigned m3_avx(void);
void m3_event(const char *, const char *, const char *);
void m3_diagnostic(const char *, const char *, const char *);
int m3_result(const char *, const char *, int);
void m3_require(int);
void m3_tick(void);
int m3_wait(volatile unsigned *, unsigned);
int m3_spawn(void (*)(void *));
void m3_join(void);
void m3_thread_exit(void) __attribute__((noreturn));
i64 m3_tid(void);
void *m3_map(u64, u64, int);
static inline unsigned m3_load(volatile unsigned *p)
{ return __atomic_load_n(p, __ATOMIC_ACQUIRE); }
static inline void m3_store(volatile unsigned *p, unsigned n)
{ __atomic_store_n(p, n, __ATOMIC_RELEASE); }

#ifdef IPMI_PUBLIC_ENTRY
#define M3_MAIN(run) int main(int argc, char **argv) \
    { (void)argc; (void)argv; return run(); }
#else
#define M3_MAIN(run) int main(long *ap) { (void)ap; return run(); }
#endif
#endif
