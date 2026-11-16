/* SPDX-License-Identifier: BSD-2-Clause
 * Guest policy observations; the approved hook route keeps real dispositions.
 * Fatal variants are separate processes, never false returning-handler passes.
 */
#include "xlate_signal_common.h"
#ifndef M3_FATAL_CASE
#define M3_FATAL_CASE 0
#endif
static volatile unsigned seen,errors,depth;
static i64 tid;
static unsigned expected_mask;
static const char *cell;
static void caught(int sig, void *info, void *context)
{
    unsigned mask[4]={0}; (void)info; (void)context;
    seen++;
    if(m3_call(340,1,0,(i64)mask) || mask[0]!=expected_mask)errors++;
    m3_event("shadow",cell,"handler");
    if(sig==30 && !depth && expected_mask==0) {
        depth=1;
        if(m3_call(433,tid,30,0))errors++;
        depth=0;
    }
    m3_event("shadow",cell,"return417");
}
static void genuine_fault(void)
{ __asm__ volatile("xor %%eax,%%eax\nmov (%%rax),%%eax" ::: "rax","memory"); }
static int run_shadow(void)
{
    struct m3_action a={caught,M3_SIGINFO,{0}},got;
    struct m3_action ignore={(void (*)(int,void *,void *))1,0,{0}};
    struct m3_action dfl={0,0,{0}};
    unsigned zero[4]={0};
    tid=m3_tid();
    m3_require(m3_call(340,3,(i64)zero,0)==0);
    if(M3_FATAL_CASE) {
        const char *names[]={"unused","trap-dfl","trap-ign","trap-masked","reset-dfl"};
        cell=names[M3_FATAL_CASE]; m3_event("shadow",cell,"begin");
        if(M3_FATAL_CASE==1)m3_require(!m3_install(11,&dfl,0));
        if(M3_FATAL_CASE==2)m3_require(!m3_install(11,&ignore,0));
        if(M3_FATAL_CASE==3) {
            unsigned mask[4]={1U<<10,0,0,0};
            m3_require(!m3_install(11,&a,0) && m3_call(340,1,(i64)mask,0)==0);
        }
        if(M3_FATAL_CASE==4) {
            a.flags|=M3_RESETHAND; expected_mask=1U<<29;
            m3_require(!m3_install(30,&a,0));
            m3_require(m3_call(433,tid,30,0)==0);
            m3_event("shadow",cell,"continuation");
            m3_require(m3_call(433,tid,30,0)==0);
        } else genuine_fault();
        m3_event("shadow",cell,"fail"); return 1;
    }
    int fails=0;
    cell="query"; m3_event("shadow",cell,"begin");
    a.flags|=M3_RESTART; a.mask[0]=1U<<28;
    m3_require(!m3_install(11,&a,0) && !m3_install(11,0,&got));
    fails+=m3_result("shadow",cell,got.handler==a.handler && got.flags==a.flags &&
        m3_equal(got.mask,a.mask,sizeof(got.mask)));
    cell="ignored-blocked"; m3_event("shadow",cell,"begin");
    unsigned mask[4]={1U<<10,0,0,0},pending[4]={0};
    m3_require(!m3_install(11,&ignore,0) && m3_call(340,1,(i64)mask,0)==0);
    m3_require(m3_call(433,tid,11,0)==0 && m3_call(343,(i64)pending,0,0)==0);
    fails+=m3_result("shadow",cell,!seen && !(pending[0]&(1U<<10)));
    m3_require(m3_call(340,3,(i64)zero,0)==0);
    cell="nodefer"; m3_event("shadow",cell,"begin");
    a.flags=M3_SIGINFO|M3_NODEFER; a.mask[0]=0; expected_mask=0;
    m3_require(!m3_install(30,&a,0)); m3_require(m3_call(433,tid,30,0)==0);
    m3_event("shadow",cell,"continuation"); fails+=m3_result("shadow",cell,seen==2 && !errors);
    cell="action-mask"; m3_event("shadow",cell,"begin");
    seen=errors=0; a.mask[0]=1U<<29; expected_mask=1U<<29;
    m3_require(!m3_install(30,&a,0)); m3_require(m3_call(433,tid,30,0)==0);
    m3_event("shadow",cell,"continuation"); fails+=m3_result("shadow",cell,seen==1 && !errors);
    return fails;
}
M3_MAIN(run_shadow)
