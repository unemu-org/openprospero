static void reset(void) {
    if(remote.p_klist) sce_stop_exit(NULL,&remote);
    if(current.p_klist) sce_stop_exit(NULL,&current);
    assert(SLIST_EMPTY(&remote_notes.kl_list) && SLIST_EMPTY(&current_notes.kl_list));
    self=(struct sce_proc){.ptype=2,.refs=1};
    target=(struct sce_proc){.refs=1}; replacement=(struct sce_proc){.refs=1};
    current=(struct proc){.p_state=1,.p_emuldata=&self,.p_klist=&current_notes};
    remote=(struct proc){.p_state=1,.p_emuldata=&target,.p_numthreads=4,.p_klist=&remote_notes};
    td=(struct thread){.td_proc=&current}; permission=stops=continues=waits=mode=0;
}
static int invoke(int nr,int pid) {
    int rc;
    int held=remote.held, target_refs=target.refs, self_refs=self.refs;
    int replacement_refs=replacement.refs;
    switch(nr) {
    case 561: { struct orbis_suspend_process_args a={pid}; rc=sys_orbis_suspend_process(&td,&a); break; }
    case 562: { struct orbis_resume_process_args a={pid}; rc=sys_orbis_resume_process(&td,&a); break; }
    case 614: { struct orbis_prepare_to_suspend_process_args a={pid}; rc=sys_orbis_prepare_to_suspend_process(&td,&a); break; }
    default: { struct orbis_prepare_to_resume_process_args a={pid}; rc=sys_orbis_prepare_to_resume_process(&td,&a); break; }
    }
    assert(!remote.p_mtx && !current.p_mtx && remote.held==held && target.refs==target_refs && self.refs==self_refs);
    assert(replacement.refs==replacement_refs);
    return rc;
}
int main(void) {
    sce_stop_init(NULL);
    const int nrs[]={614,561,651,562};
    reset();
    for(unsigned i=0;i<4;i++) { assert(invoke(nrs[i],2147483647)==ESRCH); assert(invoke(nrs[i],0)==ESRCH); }
    assert(invoke(562,123)==EBUSY);
    assert(invoke(614,123)==0 && invoke(614,123)==0 && invoke(651,123)==0 && invoke(651,123)==0);
    assert(!stops && !continues && !waits && !target.suspended);
    assert(invoke(561,123)==0 && waits==1 && target.suspended && !target.suspend_busy);
    assert(invoke(561,123)==EBUSY && stops==1);
    assert(invoke(651,123)==0 && invoke(651,123)==0 && !continues);
    assert(invoke(562,123)==0 && !target.suspended && continues==1 && invoke(562,123)==EBUSY);
    assert(td.td_retval[0]==0);
    reset(); self.title=true;
    for(unsigned i=0;i<4;i++) assert(invoke(nrs[i],123)==EPERM);
    reset(); self.ptype=0; assert(invoke(614,123)==EPERM);
    reset(); permission=EPERM; assert(invoke(561,123)==EPERM && !stops);
    reset(); remote.p_emuldata=NULL; assert(invoke(614,123)==ESRCH);
    reset(); remote.p_flag2=P2_WEXIT; assert(invoke(614,123)==ESRCH);
    reset(); assert(invoke(561,1)==EINVAL && invoke(614,1)==0);
    int foreign[]={P_STOPPED_SIG,P_TRACED,P_STOPPED_TRACE,P_STOPPED_SINGLE,P_PPWAIT,P_INEXEC};
    for(unsigned i=0;i<sizeof foreign/sizeof foreign[0];i++) {
        reset(); remote.p_flag=foreign[i];
        assert(invoke(561,123)==EBUSY && invoke(562,123)==EBUSY && !continues && !stops);
    }
    reset(); mode=1; assert(invoke(561,123)==EINTR && continues==1 && !target.suspended && !target.suspend_busy);
    reset(); mode=2; assert(invoke(561,123)==ESRCH && !continues && !target.suspended);
    /* A single-threaded exec already admitted by native code must never
     * acquire our stop. Preparations retain their validation-only result. */
    reset(); remote.p_numthreads=1; remote.p_flag=P_INEXEC;
    assert(invoke(614,123)==0 && invoke(651,123)==0);
    assert(invoke(561,123)==EBUSY && !stops && !waits && !continues);
    assert(!target.suspended && !target.suspend_busy);
    puts("exec admission interlock PASS");
    /* Exec completes during #561's lock drop, replacing Sony state before
     * the waiter wakes. ESRCH must still release the stop on this proc;
     * the replacement has no Sony ownership with which #562 could do it. */
    reset(); remote.p_numthreads=1; mode=3;
    assert(invoke(561,123)==ESRCH && stops==1 && waits==1 && continues==1);
    assert(remote.p_emuldata==&replacement && !(remote.p_flag&P_STOPPED_SIG));
    assert(!target.suspended && !target.suspend_busy && !replacement.suspended);
    assert(remote.p_flag==0); /* replacement image is runnable */
    assert(invoke(562,123)==EBUSY && continues==1);
    puts("exec replacement during suspend remains runnable PASS");
    /* Exec enters after admission, while the waiter drops PROC_LOCK. The
     * native flag must win over an otherwise successful all-thread count. */
    reset(); remote.p_numthreads=1; mode=5;
    assert(invoke(561,123)==EBUSY && waits==1 && continues==1);
    assert(remote.p_flag==P_INEXEC && !target.suspended && !target.suspend_busy);
    puts("exec during suspend unwinds Sony stop PASS");
    /* A concurrent fork/exec single-threader can suspend every thread when
     * combined with our stop. Release only SIGSTOP so its initiating thread
     * can complete the native transition; no #562 is required to rescue it. */
    reset(); mode=6;
    assert(invoke(561,123)==EBUSY && waits==1 && stops==1 && continues==1);
    assert(remote.p_flag==P_STOPPED_SINGLE && !target.suspended && !target.suspend_busy);
    assert(invoke(562,123)==EBUSY && continues==1);
    remote.p_flag&=~P_STOPPED_SINGLE; remote.p_suspcount=0; mode=0;
    assert(invoke(561,123)==0 && invoke(562,123)==0);
    puts("concurrent native single-threading retains its stop and can finish PASS");
    reset(); mode=4; assert(invoke(561,123)==EBUSY && continues==1 && !target.suspended);
    reset(); assert(invoke(561,123)==0); lock(&remote); kern_psignal(&remote,SIGCONT); unlock(&remote);
    assert(invoke(562,123)==EBUSY && continues==1 && !target.suspended);
    /* Native continue, exec, fresh stop, all before the old waiter wakes.
     * A stop bit on the replacement must never authorize an extra CONT. */
    for(int injection=7;injection<=10;injection++) {
        reset(); mode=injection;
        assert(invoke(561,123)==ESRCH);
        assert(remote.p_emuldata==&replacement && (remote.p_flag&P_STOPPED_SIG));
        assert(!target.suspended && !target.suspend_busy);
        lock(&remote);
        struct sce_stop *ss=sce_stop_find(&remote);
        /* Generation 1 was the abandoned stop, 2 revoked it, and a
         * fresh Sony acquisition advances to 3 on this same proc record. */
        assert(ss && ss->generation==(injection==8 || injection==10?3:2));
        assert(ss->owner==(injection==8 || injection==10?&replacement:NULL));
        unlock(&remote);
        int native_cont=injection<9?1:0;
        assert(continues==native_cont);
        if(injection==8 || injection==10) {
            assert(replacement.suspended && !replacement.suspend_busy);
            assert(invoke(562,123)==0 && continues==native_cont+1);
        } else {
            assert(!replacement.suspended);
            assert(invoke(562,123)==EBUSY && continues==native_cont);
            assert(remote.p_flag&P_STOPPED_SIG);
        }
    }
    puts("native continue exec and replacement native or Sony stop retain ownership PASS");
    puts("ptrace takeover continue exec and replacement native or Sony stop retain ownership PASS");
    reset(); mode=11;
    assert(invoke(561,123)==EBUSY && continues==1 && (remote.p_flag&P_STOPPED_SIG));
    assert(invoke(562,123)==EBUSY && continues==1);
    /* Also revoke a completed #561 before a same-image native restop. */
    reset(); assert(invoke(561,123)==0);
    lock(&remote); kern_psignal(&remote,SIGCONT); kern_psignal(&remote,SIGSTOP); unlock(&remote);
    assert(invoke(562,123)==EBUSY && continues==1 && (remote.p_flag&P_STOPPED_SIG));
    puts("same image native continue and restop retain native ownership PASS");
    reset(); assert(invoke(561,123)==0);
    lock(&remote); notify(&remote,NOTE_EXEC); unlock(&remote);
    assert(invoke(562,123)==0); /* exec notification alone cannot revoke */
    reset(); assert(invoke(561,123)==0);
    sce_stop_exit(NULL,&remote);
    assert(SLIST_EMPTY(&remote_notes.kl_list));
    reset(); assert(invoke(561,123)==0);
    remote.p_emuldata=NULL; /* attachment also drains after a native exec */
    sce_stop_fini(NULL); /* includes observers on native replacement images */
    assert(SLIST_EMPTY(&remote_notes.kl_list));
    puts("process lifecycle production: retail sequence, auth, native stops, waits and exit cleanup PASS");
    return 0;
}
