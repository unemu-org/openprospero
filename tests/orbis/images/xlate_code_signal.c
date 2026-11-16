/* SPDX-License-Identifier: BSD-2-Clause
 * The same own high VA returns A=17, then B=29 after a handler changes it.
 * Guest syscalls perform all executable mapping changes. No host cache API.
 */
#include "xlate_signal_common.h"
static unsigned char *code;
static unsigned mode;
static volatile unsigned seen,errors;
static i64 tid;
static const char *cell;
static void write_code(unsigned result)
{
    /* Authored x86: mov imm32,%eax; ret. */
    code[0]=0xb8; memcpy(code+1,&result,4); code[5]=0xc3;
}
static void caught(int sig, void *info, void *context)
{
    (void)info; (void)context; seen++;
    if(sig!=30)errors++;
    m3_event("coherence",cell,"handler");
    if(mode==1) {
        if(m3_call(73,(i64)code,M3_PAGE,0))errors++;
        int f; i64 p=sc6(477,(i64)code,M3_PAGE,3,MAP_PRIVATE|MAP_ANON|0x10,-1,0,&f);
        if(f || p!=(i64)code) { errors++; sys_exit(1); }
    } else {
        if(mode==2 && m3_call(74,(i64)code,M3_PAGE,0))errors++;
        if(m3_call(74,(i64)code,M3_PAGE,mode==0 ? 7 : 3))errors++;
    }
    write_code(29);
    if(m3_call(74,(i64)code,M3_PAGE,5))errors++;
    m3_event("coherence",cell,"return417");
}
static int run_code(void)
{
    const char *names[]={"rewrite","remap","reprotect"};
    struct m3_action a={caught,M3_SIGINFO,{0}};
    m3_require(!m3_install(30,&a,0)); tid=m3_tid();
    code=m3_map(0x150000000UL,M3_PAGE,3);
    int fails=0;
    for(mode=0;mode<3;mode++) {
        cell=names[mode]; seen=errors=0;
        m3_event("coherence",cell,"begin");
        m3_require(m3_call(74,(i64)code,M3_PAGE,3)==0); write_code(17);
        m3_require(m3_call(74,(i64)code,M3_PAGE,5)==0);
        int (*execute)(void)=(int (*)(void))code;
        int ok=1;
        if(execute()!=17)ok=0;
        m3_require(m3_call(433,tid,30,0)==0);
        ok &= execute()==29 && seen==1 && !errors;
        m3_event("coherence",cell,"continuation"); fails+=m3_result("coherence",cell,ok);
    }
    return fails;
}
M3_MAIN(run_code)
