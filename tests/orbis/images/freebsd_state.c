/* op-gf6.21: credentials, scheduling, clocks and signal waits.
 * Exact Sony ucontext state is covered separately by signal_frame.c. */
#include "freebsd_test.h"
struct action9 { void (*handler)(int, void *, void *); int flags; struct fb_sigset mask; };
struct stack9 { void *base; u64 size; int flags; };
struct itimer9 { struct fb_time interval, value; };
struct usage9 { struct fb_time user, sys; i64 counters[14]; };
struct info9 {
    int signo, err, code, pid; unsigned int uid; int status;
    void *addr; u64 value; char reason[40];
};
_Static_assert(sizeof(struct info9)==80,"siginfo stride");
_Static_assert(sizeof(struct usage9)==144,"rusage stride");
_Static_assert(sizeof(struct stack9)==24,"sigaltstack stride");
static unsigned char alt[32768] __attribute__((aligned(16384)));
static i64 decimal(const char *p) { i64 n=0; for (;*p>='0' && *p<='9';p++) n=n*10+*p-'0'; return n; }
/* The blocked signal is synchronously pending before each wait. The live
 * 433 adapter delegates self-directed nonzero signals unchanged to thr_kill;
 * neither a prison0 sender nor the missing 456 producer is involved. The 37
 * kill check drains the signal it queues before the waits start. */
static i64 tid;
static int queue_signal(void) { return success(S(433,tid,30,0)); }
static volatile unsigned suspend_seen, suspend_errors;
static void suspend_handler(int sig, void *info, void *context)
{
    struct fb_sigset zero={{0}};
    int f;
    (void)info; (void)context;
    suspend_seen++;
    if (sig!=30) suspend_errors++;
    /* Clear the handler mask: sigreturn must still restore the saved mask. */
    sc6(340,3,(i64)&zero,0,0,0,0,&f);
    if (f) suspend_errors++;
}
/* The native driver supplies a fully SIGSTOPped target. ULE clock touches
 * running threads; add/wakeup recompute only when a thread becomes runnable.
 * No retry: any error or mismatch fails this invocation on the first pair. */
static int set_read_param(i64 target, int value)
{
    int got=-1;
    if (!success(S(327,target,&value,0))) return 0;
    if (!success(S(328,target,&got,0))) return 0;
    return got==value;
}
int main(long *ap)
{
    if (ap[0]!=4) return 1;
    i64 uid=decimal((const char *)ap[2]), gid=decimal((const char *)ap[3]);
    i64 target=decimal((const char *)ap[4]);
    if (target<=0) return 1;
    int ok; i64 pid=S(20,0,0,0);
    /* READ mini-syscore +0x1705 uses MCL_CURRENT|MCL_FUTURE. Test native
     * validation with no flags instead: EINVAL proves dispatch past the
     * privilege check without wiring this entire process. munlockall runs
     * before any range lock and cannot wire pages. */
    check(error(S(324,0,0,0),22), "324 mlockall rejects zero flags without wiring the process");
    check(success(S(325,0,0,0)), "325 munlockall succeeds with no wired ranges");
    /* READ NPXS21007 +0xac0: a 32 KiB flexible allocation is locked before
     * mspace creation; failure releases it with 75/advice 5, then munmap.
     * allow.mlock admits real native wiring under RLIMIT_MEMLOCK and
     * vm.max_user_wired. Exercise both explicit unlock and wired unmap. */
    i64 heap=C(477,0,32768,3,0x1002,-1,0);
    int mapped=success(heap);
    if (mapped) ((volatile unsigned char *)heap)[0]=0x5a;
    check(mapped && success(S(203,heap,32768,0)),
          "203 mlock wires the 32 KiB Music Core range in jail");
    check(mapped && success(S(204,heap,32768,0)),
          "204 munlock releases the 32 KiB wired range");
    check(mapped && success(S(75,heap,32768,5)) && error(S(75,heap,32768,-1),22),
          "75 madvise frees flexible memory and rejects invalid advice");
    int relocked=mapped && success(S(203,heap,32768,0));
    /* Attempt cleanup even if relocking fails; munmap releases native wires. */
    int unmapped=mapped && success(S(73,heap,32768,0));
    check(relocked && unmapped, "munmap releases the relocked 32 KiB allocation");
    check(S(24,0,0,0)==uid && !failed, "24 getuid matches the native shell uid");
    check(S(25,0,0,0)==uid && !failed, "25 geteuid matches the native shell uid");
    check(S(47,0,0,0)==gid && !failed, "47 getgid matches the native shell gid");
    check(S(43,0,0,0)==gid && !failed, "43 getegid matches the native shell gid");
    /* Keep effective root while changing the real uid, then restore it.
     * The irreversible setuid test runs last, after privileged operations. */
    ok=success(S(126,uid+1234,-1,0)) && S(24,0,0,0)==uid+1234 && !failed
        && S(25,0,0,0)==uid && !failed;
    ok &= success(S(126,uid,-1,0)) && S(24,0,0,0)==uid && !failed;
    check(ok, "126 setreuid changes real uid and preserves effective uid then restores it");
    ok=success(S(127,gid+1234,gid+2345,0)) && S(47,0,0,0)==gid+1234 && !failed
        && S(43,0,0,0)==gid+2345 && !failed;
    ok &= success(S(127,gid,gid,0)) && S(47,0,0,0)==gid && !failed && S(43,0,0,0)==gid && !failed;
    check(ok, "127 setregid changes and reads back distinct real and effective gids then restores them");
    ok=success(S(182,gid+3456,0,0)) && S(43,0,0,0)==gid+3456 && !failed && S(47,0,0,0)==gid && !failed;
    check(ok, "182 setegid changes effective gid while preserving real gid");
    static unsigned int groups[1024];
    i64 ng=S(79,1024,groups,0);
    ok=success(ng) && ng>=1 && ng<=1024 && groups[0]==(unsigned int)(gid+3456)
        && S(43,0,0,0)==groups[0] && !failed;
    check(ok && error(S(79,-1,groups,0),22), "79 COMPAT14 getgroups puts the changed egid first");
    check(success(S(182,gid,0,0)) && S(43,0,0,0)==gid && !failed, "setegid restores the original gid");
    ok=success(S(183,uid+2345,0,0)) && S(25,0,0,0)==uid+2345 && !failed && S(24,0,0,0)==uid && !failed;
    ok &= success(S(183,uid,0,0)) && S(25,0,0,0)==uid && !failed;
    check(ok, "183 seteuid changes effective uid while preserving real uid then restores it");
    check(error(S(80,0,0,0),78), "80 setgroups stays unavailable pending an atomic credential adapter");
    check(S(39,0,0,0)>0 && !failed, "39 getppid returns a live parent pid");
    char login[256]={0};
    check(success(S(49,login,sizeof(login),0)) && slen(login)<sizeof(login)
          && error(S(49,1,sizeof(login),0),14), "49 getlogin copies the bounded session login name");
    /* The native driver forks this observer inside its own process group, so
     * the first setsid creates a session and the second must be refused. */
    i64 sid=S(147,0,0,0);
    check(!failed && sid==pid && error(S(147,0,0,0),1),
          "147 setsid creates a session then refuses an existing session leader");
    check(S(310,0,0,0)==pid && !failed && error(S(310,999999,0,0),3), "310 getsid reads the newly created session");
    struct { struct fb_time tv; u64 guard; } wall={.guard=0xfedcba9876543210UL};
    struct fb_time before, now;
    ok=success(S(232,0,&before,0));
    ok &= success(S(116,&wall.tv,0,0)) && wall.tv.frac>=0 && wall.tv.frac<1000000;
    ok &= success(S(232,0,&now,0)) && wall.tv.sec>=before.sec && wall.tv.sec<=now.sec;
    check(ok && wall.guard==0xfedcba9876543210UL && error(S(116,1,0,0),14),
          "116 gettimeofday returns old timeval microseconds and agrees with realtime");
    struct { struct usage9 usage; u64 guard; } usage={.guard=0xfedcba9876543210UL};
    check(success(S(117,0,&usage.usage,0)) && usage.usage.user.sec>=0 && usage.usage.sys.sec>=0
          && usage.guard==0xfedcba9876543210UL && error(S(117,999,&usage.usage,0),22),
          "117 getrusage writes the 144 byte old ABI without touching the canary");
    struct itimer9 timer;
    check(success(S(86,0,&timer,0)) && timer.value.sec==0 && timer.value.frac==0
          && error(S(86,999,&timer,0),22), "86 getitimer observes the disarmed old timer");
    int param=0, policy=(int)S(330,target,0,0);
    if (failed) return 1;
    check(policy==2 && error(S(330,999999,0,0),3), "330 sched_getscheduler reads SCHED_OTHER");
    if (!success(S(328,target,&param,0))) return 1;
    /* 327/328 still use native timeshare priorities; Orbis 332's advertised
     * OTHER bound belongs to libkernel's separate priority domain. */
    const int maxparam=167;
    check(param>=111 && param<=maxparam && error(S(328,999999,&param,0),3),
          "328 sched_getparam reads the old single int priority");
    /* Only 111..167 round-trip through pinned ksched's timeshare clamp. */
    int changed=param==maxparam ? maxparam-1 : maxparam, readparam=-1;
    ok=set_read_param(target,changed);
    if (!ok) { out("FAIL stopped scheduler set/read\n"); return 1; }
    ok=set_read_param(target,param);
    if (!ok) { out("FAIL stopped scheduler restore/read\n"); return 1; }
    check(error(S(327,999999,&changed,0),3),
          "327 sched_setparam changes and reads back normal priority then restores it");
    /* Policy denial must leave the same stopped target untouched. Check all
     * three rejected calls before reading policy/priority; errors are fatal. */
    ok=error(S(329,target,1,&changed),1);
    ok &= error(S(329,target,999,&param),1);
    ok &= error(S(329,target,policy,1),14);
    if (!ok) { out("FAIL stopped scheduler policy denial\n"); return 1; }
    int afterpolicy=(int)S(330,target,0,0);
    if (failed) return 1;
    if (!success(S(328,target,&readparam,0))) return 1;
    check(afterpolicy==policy && readparam==param,
          "329 sched_setscheduler denies policy changes in jail and preserves policy and priority");
    /* MEASURED PS4 11.00 title: tests/experiments/t6_sched_priority.expected. */
    int upper_ok=1, lower_ok=1;
    for (int sched_policy=1; sched_policy<=3; sched_policy+=2) {
        upper_ok &= S(332,sched_policy,0,0)==767 && !failed;
        lower_ok &= S(333,sched_policy,0,0)==256 && !failed;
    }
    const int invalid_policies[]={0,2,4,999};
    for (unsigned i=0; i<sizeof invalid_policies/sizeof invalid_policies[0]; ++i) {
        upper_ok &= error(S(332,invalid_policies[i],0,0),22);
        lower_ok &= error(S(333,invalid_policies[i],0,0),22);
    }
    check(upper_ok, "332 sched_get_priority_max returns Orbis bounds and rejects invalid policies");
    check(lower_ok, "333 sched_get_priority_min returns Orbis bounds and rejects invalid policies");
    struct fb_time interval={-1,-1};
    check(success(S(334,0,&interval,0)) && interval.sec>=0 && interval.frac>=0 && interval.frac<1000000000
          && error(S(334,0,1,0),14), "334 sched_rr_get_interval returns an old timespec");
    i64 priority=S(100,0,0,0);
    check(!failed && priority>=-20 && priority<=20 && error(S(100,999,0,0),22),
          "100 getpriority reads normal process niceness");
    check(priority<20 && success(S(96,0,0,priority+1)) && S(100,0,0,0)==priority+1 && !failed
          && error(S(96,0,0,priority),13) && S(100,0,0,0)==priority+1 && !failed
          && error(S(96,999,0,0),22), "96 setpriority increases niceness and denies lowering it in jail with EACCES");
    unsigned char uuids[32]={0};
    check(success(S(392,uuids,2,0)) && !same(uuids,uuids+16,16)
          && (uuids[8]&0xc0)==0x80 && (uuids[24]&0xc0)==0x80 && error(S(392,uuids,0,0),22),
          "392 uuidgen writes two distinct 16 byte UUIDs");
    struct stack9 install={alt,sizeof(alt),0}, saved={0}, observed={0}, disable={0,0,4};
    ok=success(S(53,&install,&saved,0)) && success(S(53,0,&observed,0));
    ok &= observed.base==alt && observed.size==sizeof(alt) && observed.flags==0;
    ok &= success(S(53,&disable,0,0));
    check(ok && error(S(53,1,0,0),14), "53 sigaltstack round trips the old stack layout and disables it");
    /* Block SIGUSR1 before self-signalling: no handler or sigreturn is used. */
    struct fb_sigset mask={{1U<<29,0,0,0}}, old={{0}}, pending={{0}};
    ok=success(S(432,&tid,0,0)) && tid>0 && success(S(340,1,&mask,&old));
    if (!ok) return 1;
    /* b28ae4c3 made 37 native kill(2) (contracts/orbis/syscalls.toml nr 37;
     * docs/research/s32-m3t4-child.md: native pid, signal-zero, permission and
     * jail checks, no XI injection); 456 sigqueue stays UNIMPL. A self-directed
     * kill of the blocked SIGUSR1 is pending at once; sigwait drains it so the
     * waits below start with an empty set. */
    struct fb_sigset killed={{0}};
    int ksig=0;
    ok=success(S(37,pid,0,0)) && error(S(37,pid,999,0),22) && success(S(37,pid,30,0))
       && success(S(343,&killed,0,0)) && (killed.bits[0]&(1U<<29))
       && S(429,&mask,&ksig,0)==0 && !failed && ksig==30;
    killed.bits[0]=~0U;
    ok &= success(S(343,&killed,0,0)) && !(killed.bits[0]&(1U<<29));
    check(ok && error(S(456,pid,30,0),78),
          "37 kill checks signal zero and queues a blocked signal to the own process; 456 sigqueue stays unavailable");
    if (!queue_signal()) return 1;
    check(success(S(343,&pending,0,0)) && (pending.bits[0]&(1U<<29)) && error(S(343,1,0,0),14),
          "343 sigpending returns the old blocked signal bitmap");
    int signo=0;
    ok=S(429,&mask,&signo,0)==0 && !failed && signo==30;
    /* sigwait uniquely returns the error number with carry CLEAR. Check
     * both copyin and copyout errors; consume the latter's signal as well. */
    signo=123;
    ok &= S(429,1,&signo,0)==14 && !failed && signo==123;
    if (!queue_signal()) return 1;
    ok &= S(429,&mask,1,0)==14 && !failed;
    pending.bits[0]=~0U;
    ok &= success(S(343,&pending,0,0)) && !(pending.bits[0]&(1U<<29));
    check(ok, "429 sigwait consumes a pending blocked signal without a handler");
    struct info9 info={0}; struct fb_time zero={0};
    if (!queue_signal()) return 1;
    check(S(345,&mask,&info,&zero)==30 && !failed && info.signo==30 && info.pid==pid
          && error(C(345,&mask,&info,&zero,0,0,0),35),
          "345 sigtimedwait consumes a signal and returns EAGAIN on an empty zero timeout");
    info.signo=-1; info.pid=-1; info.uid=~0U; info.code=-1; info.value=~0UL;
    if (!queue_signal()) return 1;
    check(S(346,&mask,&info,0)==30 && !failed && info.signo==30 && info.pid==pid
          && info.uid==(unsigned int)uid && info.code==0x10007 && info.value==0 && error(S(346,1,&info,0),14),
          "346 sigwaitinfo returns self thr_kill siginfo signo pid uid code and zero value");
    /* Queue SIGUSR1 while blocked, so sigsuspend atomically unblocks a
     * signal already pending: no sender timing or sleep is needed. Keep
     * SIGUSR2 blocked to distinguish the temporary mask from the handler's
     * empty mask as well as the pre-suspend mask. */
    struct action9 action={suspend_handler,0x40,{{0}}}, oldaction;
    struct fb_sigset blocked=old, temporary, after={{0}};
    blocked.bits[0]|=(1U<<29) | (1U<<30);
    temporary=blocked;
    temporary.bits[0]&=~(1U<<29);
    int installed=success(S(416,30,&action,&oldaction));
    ok=installed && success(S(340,3,&blocked,0)) && queue_signal();
    if (ok)
        ok=success(S(343,&pending,0,0)) && (pending.bits[0]&(1U<<29));
    if (ok)
        ok=error(S(341,&temporary,0,0),4) && suspend_seen==1 && !suspend_errors; /* EINTR */
    ok=success(S(340,1,0,&after)) && same(&after,&blocked,sizeof(blocked)) && ok;
    if (installed) ok=success(S(416,30,&oldaction,0)) && ok;
    check(ok, "341 sigsuspend returns EINTR after a handled signal and restores the mask");
    S(340,3,&old,0);
    check(error(S(442,&zero,0,0),60) && error(S(442,1,0,0),14),
          "442 thr_suspend zero timeout returns ETIMEDOUT without blocking");
    check(success(S(443,tid,0,0)) && success(S(442,&zero,0,0)) && error(S(443,999999,0,0),3),
          "443 thr_wake grants self a consumable wake permit");
    u64 affinity[16]={0}, subset[16]={0}, observed_affinity[16]={0}; int setid=-1;
    check(success(C(486,2,1,-1,&setid,0,0)) && setid>=0 && error(C(486,2,1,-1,1,0,0),14),
          "486 cpuset_getid writes the current thread cpuset id");
    ok=success(C(487,3,1,-1,sizeof(affinity),affinity,0));
    int cpu=-1;
    for (int i=0;i<1024;i++) if (affinity[i/64]&(1UL<<(i%64))) { cpu=i; break; }
    if (cpu>=0) subset[cpu/64]=1UL<<(cpu%64);
    ok=ok && cpu>=0 && success(C(488,3,1,-1,sizeof(subset),subset,0))
        && success(C(487,3,1,-1,sizeof(observed_affinity),observed_affinity,0))
        && same(subset,observed_affinity,sizeof(subset));
    ok &= success(C(488,3,1,-1,sizeof(affinity),affinity,0))
        && success(C(487,3,1,-1,sizeof(observed_affinity),observed_affinity,0))
        && same(affinity,observed_affinity,sizeof(affinity));
    check(ok && error(C(488,3,1,-1,sizeof(affinity),1,0),14),
          "488 cpuset_setaffinity reads back a one CPU subset then restores the old ABI mask");
    check(success(S(23,uid+4567,0,0)) && S(24,0,0,0)==uid+4567 && !failed
          && S(25,0,0,0)==uid+4567 && !failed && error(S(23,uid,0,0),1),
          "23 setuid changes real and effective uid and cannot regain root");
    return failures;
}
