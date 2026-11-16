/* SPDX-License-Identifier: BSD-2-Clause
 * Cold engine materialization, followed by an independently created peer.
 * Only the observer's owned compile-section evidence can pass deferral.
 */
#include "xlate_suspend_common.h"
static volatile u64 ready,stop,progress,peer_progress;
extern void sf_compile_target(void);
extern void sf_compile_peer(void);
extern char sf_compile_enter[],sf_compile_cold[],sf_compile_branch[];
__asm__(
".text\n.globl sf_compile_target\nsf_compile_target:\n"
"push %r12\npush %r13\nmov $0x121212,%r12d\nmov $0x131313,%r13d\n"
/* Ready is published in the preceding block. No heartbeat warmup may resolve
 * the cold loop before the authored request. A missed overlap stays unexercised. */
"movq $1,ready(%rip)\n.globl sf_compile_enter\nsf_compile_enter: jmp sf_compile_cold\n"
".globl sf_compile_cold\nsf_compile_cold: cmpq $0,stop(%rip)\n"
".globl sf_compile_branch\nsf_compile_branch: je sf_compile_cold\n"
"incq progress(%rip)\npop %r13\npop %r12\nret\n"
".globl sf_compile_peer\nsf_compile_peer: incq peer_progress(%rip)\nret\n");
static void target(void *unused) { (void)unused; sf_compile_target(); }
static void peer(void *unused) { (void)unused; sf_compile_peer(); }
int sf_compile_context(const struct sce_thread_context *c)
{
    return (c->rip==(u64)sf_compile_enter || c->rip==(u64)sf_compile_cold ||
        c->rip==(u64)sf_compile_branch) &&
        c->r12==0x121212 && c->r13==0x131313;
}
static int run_compile(int argc,char **argv)
{
    (void)argc; (void)argv;
    sf_event("actual-compile-guard","begin");
    sf_require(sf_spawn(target) && sf_await(&ready,1));
    struct sce_thread_context a,b;
    sf_require(!sf_suspend());
    int ok=!sf_get(&a) && sf_compile_context(&a) && !sf_load(&progress);
    sf_tick();
    ok &= !sf_get(&b) && sf_equal(&a,&b,sizeof a) && !sf_load(&progress);
    sf_store(&stop,1);
    /* Always release, including an assertion failure. No request retry. */
    ok &= !sf_resume(); sf_join();
    ok &= sf_load(&progress)==1;
    /* A new guest thread must subsequently materialize its distinct cold
     * entry through the same shared VM/backend and finish normally. */
    sf_require(sf_spawn(peer)); sf_join();
    ok &= sf_load(&peer_progress)==1;
    sf_event("actual-compile-guard","continuation");
    return sf_result("actual-compile-guard",ok);
}
SF_MAIN(run_compile)
