/* SPDX-License-Identifier: BSD-2-Clause
 * Production generic selection/dequeue, with authored native service doubles.
 * No scheduler, ptrace, real pending queues or live delivery is emulated.
 */
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdio.h>
#define MA_OWNED 1
#define SIG_DFL ((sig_t)0)
#define SIG_IGN ((sig_t)1)
#define _SIG_IDX(s) ((s)-1)
#define SIGISMEMBER(set,s) (((set) & (1ULL<<(s)))!=0)
#define SIGSETOR(a,b) ((a)|=(b))
#define SIGSETNAND(a,b) ((a)&=~(b))
#define SIGISEMPTY(a) (!(a))
#define SIGEMPTYSET(a) ((a)=0)
#define SIGADDSET(a,b) ((a)|=1ULL<<(b))
#define SIG_STOPSIGMASK(a) ((a)&=~(1ULL<<17))
#define SIG_FOREACH(s,a) for ((s)=1;(s)<32;(s)++) if(SIGISMEMBER(*(a),s))
#define P_PPWAIT 1
#define P_TRACED 2
#define P_PPTRACE 4
#define P2_PTRACE_FSTP 1
#define TDB_FSTP 1
#define TDF_SBDRY 1
#define TDF_SERESTART 2
#define TDF_SEINTR 4
#define TDF_SIGWAIT 8
#define TDP_SIGFASTBLOCK 1
#define TDP_SIGFASTPENDING 2
#define TDP_OLDMASK 4
#define SIGSTOP 17
#define SI_TIMER 5
#define KASSERT(c,m) assert(c)
typedef uint64_t sigset_t;
typedef void (*sig_t)(int);
typedef struct {int ksi_signo,ksi_code,ksi_timerid; struct {int unused;} ksi_info;} ksiginfo_t;
struct sigqueue {sigset_t sq_signals;};
struct sigacts {int ps_mtx;sig_t ps_sigact[32];};
struct thread;
struct sysentvec {
 bool (*sv_sigadmit)(struct thread *,int);
 void (*sv_sendsig)(sig_t,ksiginfo_t *,sigset_t *);
 void (*sv_sigpost)(struct thread *);
};
struct proc {
 struct sysentvec *p_sysent;struct sigacts *p_sigacts;
 struct sigqueue p_sigqueue;
 unsigned p_flag,p_flag2;int p_sig;
};
struct thread {
 struct proc *td_proc;struct sigqueue td_sigqueue;
 sigset_t td_sigmask,td_oldsigmask;
 unsigned td_flags,td_pflags,td_dbgflags;uint64_t td_sigblock_val;
};
static int pt_attach_transparent;
static sigset_t fastblock_mask;
static unsigned processed[32],admits,deleted,accepted,timers,delivered,posts;
static bool gate, proc_locked=true, acts_locked=true;
static unsigned last_fatal;
static struct thread *curthread;
#define PROC_LOCK_ASSERT(p,v) do {(void)(p);assert(proc_locked && (v)==1);}while(0)
static void mtx_assert(int *m,int v) {(void)m;assert(acts_locked && v==1);}
static void mtx_unlock(int *m) {(void)m;assert(acts_locked);acts_locked=false;}
static bool admit(struct thread *td,int sig) {
 (void)td;(void)sig;assert(proc_locked && acts_locked);admits++;return !gate;
}
enum sigstatus {SIGSTATUS_HANDLE,SIGSTATUS_HANDLED,SIGSTATUS_IGNORE,SIGSTATUS_SBDRY_STOP};
static enum sigstatus sigprocess(struct thread *td,int sig) {
 processed[sig]++;
 sig_t action=td->td_proc->p_sigacts->ps_sigact[_SIG_IDX(sig)];
 if(sig==SIGSTOP && action==SIG_DFL) {
  td->td_sigqueue.sq_signals&=~(1ULL<<sig);
  td->td_proc->p_sigqueue.sq_signals&=~(1ULL<<sig);
  return SIGSTATUS_HANDLED;
 }
 return action==SIG_IGN && !(td->td_flags&TDF_SIGWAIT)?SIGSTATUS_IGNORE:SIGSTATUS_HANDLE;
}
static void sigqueue_delete(struct sigqueue *q,int sig) {q->sq_signals&=~(1ULL<<sig);deleted++;}
static void ksiginfo_init(ksiginfo_t *k) {*k=(ksiginfo_t){0};}
static int sigqueue_get(struct sigqueue *q,int sig,ksiginfo_t *k) {
 if(!SIGISMEMBER(q->sq_signals,sig))return 0;
 q->sq_signals&=~(1ULL<<sig);k->ksi_code=SI_TIMER;k->ksi_timerid=1;accepted++;return 1;
}
static void itimer_accept(struct proc *p,int id,ksiginfo_t *k) {(void)p;(void)id;(void)k;timers++;}
static void send_guest(sig_t a,ksiginfo_t *k,sigset_t *m) {(void)a;(void)k;(void)m;delivered++;}
static void postsig_done(int sig,struct thread *td,struct sigacts *ps) {
 (void)sig;(void)td;(void)ps;posts++;
}
static void proc_td_siginfo_capture(struct thread *td,void *si) {(void)td;(void)si;}
static void sigexit(struct thread *td,int sig) {(void)td;last_fatal=sig;}
/* PRODUCTION */
static void handler(int s) {(void)s;}
int main(void) {
 struct sysentvec sv={.sv_sigadmit=admit,.sv_sendsig=send_guest};
 struct sigacts acts={0};struct proc p={.p_sigacts=&acts,.p_sysent=&sv};
 struct thread td={.td_proc=&p};curthread=&td;
 acts.ps_sigact[_SIG_IDX(2)]=handler;
 acts.ps_sigact[_SIG_IDX(3)]=SIG_IGN;
 gate=true;td.td_sigqueue.sq_signals=(1ULL<<2)|(1ULL<<9)|(1ULL<<17);
 assert(issignal(&td)==9 && processed[2]==1 && !accepted && !deleted);
 assert(td.td_sigqueue.sq_signals&(1ULL<<2));
 td.td_sigqueue.sq_signals&=~(1ULL<<9);
 assert(!issignal(&td) && processed[17]==1 && !accepted && !deleted);
 for(unsigned i=0;i<1000;i++)assert(!issignal(&td));
 assert(td.td_sigqueue.sq_signals==(1ULL<<2));
 p.p_sigqueue.sq_signals=1ULL<<3;assert(!issignal(&td) && deleted==2);
 assert(!postsig(2) && !accepted && !timers && !posts && !delivered);
 /* Selector/dequeue race: selection allowed, gate closes before postsig. */
 gate=false;assert(issignal(&td)==2);gate=true;assert(!postsig(2) && !accepted);
 gate=false;assert(issignal(&td)==2);assert(postsig(2)==1);
 assert(accepted==1 && timers==1 && posts==1 && delivered==1);
 /* A NULL policy is the native path. Default fatal and explicit sigwait
  * never consult caught policy; production sigprocess owns ptrace/defaults. */
 unsigned calls=admits;
 gate=true;td.td_flags=TDF_SIGWAIT;td.td_sigqueue.sq_signals=1ULL<<2;
 assert(issignal(&td)==2 && admits==calls);
 td.td_flags=0;sv.sv_sigadmit=NULL;assert(issignal(&td)==2);
 sv.sv_sigadmit=admit;td.td_sigqueue.sq_signals=1ULL<<9;
 assert(postsig(9)==1 && last_fatal==9 && admits==calls && !acts_locked);
 puts("native pending selection dequeue gate PASS");
}
