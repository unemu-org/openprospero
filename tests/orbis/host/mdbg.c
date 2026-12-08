/* Drive production syscall and thread-state helpers, never a wait model. */
static int invoke(int t,int op,void *buffer,uintptr_t size) {
    threads[t].td_retval[0]=123;
    return sce_mdbg_service(&threads[t],op,buffer,(const void *)size);
}
static uint32_t reply[10];
static void reset(void) {
    assert(!allocations); memset(states,0,sizeof(states));
    memset(processes,0,sizeof(processes)); memset(threads,0,sizeof(threads));
    for(int i=0;i<2;i++) {
        states[i].refs=1; processes[i].sp=&states[i];
        processes[i].p_pid=100+i; processes[i].p_comm="mdbg-host";
        threads[i].td_proc=&processes[i]; processes[i].first=&threads[i];
    }
    threads[0].next=&threads[2]; threads[2].next=&threads[3];
    threads[2].td_proc=threads[3].td_proc=&processes[0];
    sleeps=wakes=messages=faults=copies=fail_copy=0;
    log_hook=NULL; copyout_hook=NULL; sleep_hook=NULL;
    memset(reply,0xa5,sizeof(reply));
}
static void check_reply(const uint32_t *buffer) {
    assert(buffer[1]==1);
    for(int i=0;i<10;i++) if(i!=1) assert(buffer[i]==0);
}
static void cancellation_reply(void) {
    check_reply(reply); assert(threads[0].td_retval[0]==0);
    assert(states[0].refs==1 && !states[0].mdbg_waiter);
    assert(threads[0].state.mdbg_cancelled);
}
static int cancel_self(const void *channel) {
    (void)channel; assert(!invoke(0,9,NULL,0)); return 0;
}
static int spurious_and_other_process(const void *channel) {
    if(sleeps==1) { assert(!invoke(1,9,NULL,0));return 0; }
    assert(sleeps==2); return cancel_self(channel);
}
static int interrupted(const void *channel) { (void)channel;return EINTR; }
static int restart(const void *channel) { (void)channel;return ERESTART; }
static int cancel_and_interrupt(const void *channel) {
    assert(!cancel_self(channel)); return EINTR;
}
static int cancel_and_restart(const void *channel) {
    assert(!cancel_self(channel)); return ERESTART;
}
static void test_waits(void) {
    reset(); sleep_hook=spurious_and_other_process;
    assert(!invoke(0,8,reply,40)); assert(sleeps==2); cancellation_reply();
    assert(states[1].mdbg_cancel_pending && !threads[1].state.mdbg_cancelled);
    /* Pending unregister binds once, to this handler at its first op 8. */
    reset(); assert(!invoke(0,12,NULL,0)); assert(!invoke(0,9,NULL,0));
    assert(states[0].mdbg_cancel_pending);
    for(int i=0;i<3;i++) {
        assert(!invoke(0,8,reply,40)); assert(!sleeps); cancellation_reply();
        assert(!states[0].mdbg_cancel_pending);
    }
    int (*interrupts[])(const void *)={interrupted,restart};
    for(int i=0;i<2;i++) {
        reset(); sleep_hook=interrupts[i];
        assert(invoke(0,8,reply,40)==EINTR && sleeps==1 && states[0].refs==1);
        assert(!states[0].mdbg_waiter && !threads[0].state.mdbg_cancelled);
        /* The registered handler remains known between EINTR and retry. */
        assert(!invoke(0,9,NULL,0));
        assert(!invoke(0,8,reply,40)); assert(sleeps==1); cancellation_reply();
        reset(); sleep_hook=interrupts[i];
        assert(invoke(0,8,reply,40)==EINTR);
        sleep_hook=cancel_self; assert(!invoke(0,8,reply,40));
        assert(sleeps==2); cancellation_reply();
    }
    int (*hooks[])(const void *)={cancel_and_interrupt,cancel_and_restart};
    for(int i=0;i<2;i++) {
        reset(); sleep_hook=hooks[i];
        assert(!invoke(0,8,reply,40)); assert(sleeps==1); cancellation_reply();
    }
    reset(); assert(invoke(0,8,reply,39)==EINVAL && !sleeps && !copies);
    assert(!states[0].mdbg_waiter && states[0].refs==1);
    assert(invoke(0,8,NULL,40)==EFAULT && !sleeps);
    assert(!states[0].mdbg_waiter && states[0].refs==1);
    assert(!invoke(0,9,NULL,0)); fail_copy=copies+2;
    assert(invoke(0,8,reply,40)==EFAULT && threads[0].state.mdbg_cancelled);
    fail_copy=0; assert(!invoke(0,8,reply,40)); cancellation_reply();
    assert(!sleeps);
    assert(invoke(0,SCE_MDBG_LAZY_MISS,NULL,0)==EINVAL);
    assert(!invoke(0,7,"mdbg text\n",0)); assert(!allocations);
}
static void register_during_copyout(void) {
    assert(!states[0].mdbg_waiter && threads[0].state.mdbg_cancelled);
    assert(!invoke(0,12,NULL,0));
    assert(threads[0].state.mdbg_cancelled);
}
static int cancel_and_register_during_copyout(const void *channel) {
    assert(!cancel_self(channel)); copyout_hook=register_during_copyout; return 0;
}
static void test_registration(void) {
    reset(); assert(!invoke(0,9,NULL,0));
    assert(!invoke(0,8,reply,40)); cancellation_reply();
    assert(invoke(0,11,NULL,0)==ENOSYS);
    assert(invoke(0,13,(void *)1,0)==ENOSYS);
    assert(!invoke(0,12,NULL,0) && threads[0].state.mdbg_cancelled);
    assert(!invoke(0,8,reply,40)); assert(!sleeps); cancellation_reply();
    for(int fail=0;fail<2;fail++) {
        reset(); sleep_hook=cancel_and_register_during_copyout;
        fail_copy=fail ? 2 : 0;
        assert(invoke(0,8,reply,40)==(fail ? EFAULT : 0));
        assert(threads[0].state.mdbg_cancelled && !states[0].mdbg_waiter);
        fail_copy=0; assert(!invoke(0,8,reply,40));
        assert(sleeps==1); cancellation_reply();
    }
    assert(!invoke(1,12,NULL,0) && threads[0].state.mdbg_cancelled);
}
static void reject_second_waiter(void) {
    uint32_t buffer[10]; memset(buffer,0xa5,sizeof(buffer));
    int old_copies=copies, old_sleeps=sleeps, old_refs=states[0].refs;
    assert(states[0].mdbg_waiter && old_refs>=2);
    int t=states[0].mdbg_waiter==&threads[2] ? 3 : 2;
    assert(invoke(t,8,buffer,sizeof(buffer))==EBUSY);
    assert(threads[t].td_retval[0]==123 && copies==old_copies && sleeps==old_sleeps);
    for(int i=0;i<10;i++) assert(buffer[i]==0xa5a5a5a5U);
    assert(invoke(t,8,NULL,0)==EBUSY);
    assert(states[0].mdbg_waiter && states[0].refs==old_refs);
}
static int reject_and_cancel(const void *channel) {
    reject_second_waiter(); assert(messages==1);
    assert(!cancel_self(channel)); assert(!states[0].mdbg_waiter); return 0;
}
static void test_single_waiter(void) {
    reset(); sleep_hook=reject_and_cancel; log_hook=reject_second_waiter;
    copyout_hook=reject_second_waiter;
    assert(!invoke(0,8,reply,40)); assert(sleeps==1); cancellation_reply();
    assert(messages==1);
    assert(!invoke(0,12,NULL,0));
    assert(!invoke(2,8,reply,40)); assert(sleeps==2);
    check_reply(reply); assert(threads[2].state.mdbg_cancelled && messages==1);
}
/* Review 3: new entry before op 12 must not inherit the old exit mark.
 * These handlers deliberately use the old-SDK entry: no op 20 at all. */
static bool old_handler_active;
static int new_wait_preserving_old_slot(const void *channel) {
    (void)channel; assert(states[0].mdbg_waiter==&threads[2]);
    assert(!threads[2].state.mdbg_cancelled);
    if(!old_handler_active && threads[0].state.mdbg_cancelled) {
        int old_sleeps=sleeps;
        uint32_t old_reply[10];
        assert(!invoke(0,8,old_reply,40)); check_reply(old_reply);
        assert(sleeps==old_sleeps && states[0].mdbg_waiter==&threads[2]);
    }
    assert(!invoke(0,12,NULL,0));
    assert(!threads[2].state.mdbg_cancelled);
    assert(!invoke(0,9,NULL,0)); return 0;
}
static void new_handler_before_register(void) {
    sleep_hook=new_wait_preserving_old_slot;
    uint32_t new_reply[10];
    assert(!invoke(2,8,new_reply,40)); check_reply(new_reply);
    assert(!messages);
}
static int cancel_register_and_start_new(const void *channel) {
    assert(!cancel_self(channel)); assert(!states[0].mdbg_waiter);
    /* New op 12 runs BEFORE the woken old handler resumes. */
    assert(!invoke(0,12,NULL,0));
    old_handler_active=true; new_handler_before_register(); old_handler_active=false;
    return 0;
}
static void register_and_start_new_during_copyout(void) {
    assert(!invoke(0,12,NULL,0));
    old_handler_active=true; new_handler_before_register(); old_handler_active=false;
}
static int cancel_and_start_new_during_copyout(const void *channel) {
    assert(!cancel_self(channel));
    copyout_hook=register_and_start_new_during_copyout; return 0;
}
static void test_reregistration_races(void) {
    /* Old handler has returned; new thread reaches op 8 BEFORE op 12. */
    for(int exited=0;exited<2;exited++) {
        reset(); sleep_hook=cancel_self;
        assert(!invoke(0,8,reply,40)); cancellation_reply();
        if(exited) {
            /* Model OSD reclamation and removal of the completed thread. */
            processes[0].first=&threads[2];
            memset(&threads[0].state,0,sizeof(threads[0].state));
        }
        new_handler_before_register(); assert(sleeps==2 && !messages);
    }
    /* Old handler is still suspended inside msleep, slot already released. */
    reset(); sleep_hook=cancel_register_and_start_new;
    assert(!invoke(0,8,reply,40)); cancellation_reply();
    assert(sleeps==2 && !messages && threads[2].state.mdbg_cancelled);
    /* Same overlap while old final copyout is pending, including failure. */
    for(int fail=0;fail<2;fail++) {
        reset(); sleep_hook=cancel_and_start_new_during_copyout;
        fail_copy=fail ? 2 : 0;
        assert(invoke(0,8,reply,40)==(fail ? EFAULT : 0));
        assert(threads[0].state.mdbg_cancelled && !states[0].mdbg_waiter);
        assert(threads[2].state.mdbg_cancelled && sleeps==2 && !messages);
    }
    /* New registration, unregister before its first old-SDK op 8. */
    reset(); sleep_hook=cancel_self;
    assert(!invoke(0,8,reply,40)); cancellation_reply();
    assert(!invoke(0,12,NULL,0)); assert(!invoke(0,9,NULL,0));
    assert(states[0].mdbg_cancel_pending);
    assert(!invoke(0,8,reply,40)); cancellation_reply();
    assert(states[0].mdbg_cancel_pending);
    assert(!invoke(2,8,reply,40)); check_reply(reply);
    assert(threads[2].state.mdbg_cancelled && sleeps==1);
}
static int detach_waiter(const void *channel) {
    (void)channel; PROC_LOCK(&processes[0]);
    sce_mdbg_detach(&processes[0],&states[0]);
    PROC_UNLOCK(&processes[0]); return 0;
}
static int exit_waiter(const void *channel) {
    (void)channel; processes[0].p_flag=P_SINGLE_EXIT; return EINTR;
}
static int exec_waiter(const void *channel) {
    (void)channel; processes[0].p_flag=P_INEXEC; return ERESTART;
}
static void test_lifecycle(void) {
    int (*hooks[])(const void *)={detach_waiter,exit_waiter,exec_waiter};
    for(int i=0;i<3;i++) {
        reset(); sleep_hook=hooks[i]; assert(!invoke(0,8,reply,40));
        assert(sleeps==1); cancellation_reply();
        if(i==0) assert(wakes==1 && states[0].mdbg_dead);
        assert(!invoke(0,12,NULL,0) && threads[0].state.mdbg_cancelled);
        processes[0].p_flag=0;
        assert(!invoke(0,8,reply,40)); assert(sleeps==1); cancellation_reply();
    }
    reset(); processes[0].p_flag2=P2_WEXIT;
    assert(!invoke(0,8,reply,40)); assert(!sleeps); cancellation_reply();
}
static void concurrent_same_op(void) { assert(invoke(0,14,NULL,0)==ENOSYS); }
static void test_logging(void) {
    reset(); log_hook=concurrent_same_op;
    assert(invoke(0,14,NULL,0)==ENOSYS && messages==1 && !allocations);
    for(int i=0;i<7259;i++) assert(invoke(0,14,NULL,0)==ENOSYS);
    assert(messages==1 && !allocations);
    /* One slot covers every other signed value; in-range ops and the
     * other process still get independent diagnostics after that flood. */
    int ops[]={INT_MIN,INT_MAX,-1,21,22,256};
    for(size_t i=0;i<sizeof(ops)/sizeof(ops[0]);i++) {
        assert(invoke(1,ops[i],NULL,0)==ENOSYS && messages==2);
    }
    int expected=2;
    for(int op=0;op<=20;op++) {
        if(op==7 || op==8 || op==9 || op==12) continue;
        assert(invoke(1,op,NULL,0)==ENOSYS); expected++;
        assert(invoke(1,op,NULL,0)==ENOSYS && messages==expected);
    }
    for(int op=-5000;op<5000;op++) {
        if(op>=0 && op<=20) continue;
        assert(invoke(1,op,NULL,0)==ENOSYS);
    }
    assert(messages==19 && !allocations);
    assert(invoke(0,20,NULL,0)==ENOSYS && messages==20);
    assert(invoke(0,-1,NULL,0)==ENOSYS && messages==21);
    /* Fresh exec/fork state with the same PID has no inherited suppression. */
    memset(&states[0],0,sizeof(states[0])); states[0].refs=1;
    assert(invoke(0,14,NULL,0)==ENOSYS && messages==22 && !allocations);
}
int main(void) {
    test_waits(); test_registration(); test_single_waiter(); test_reregistration_races(); test_lifecycle(); test_logging();
    puts("mdbg production wait/cancel/logging PASS"); return 0;
}
