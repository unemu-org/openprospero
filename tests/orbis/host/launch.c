/* Production launch + budget implementations, kernel primitives doubled. */
static struct prison root={.pr_parent=&prison0,.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
static struct sce_proc sp={.lock={PTHREAD_MUTEX_INITIALIZER},.ptype=2,.refs=1};
static struct proc p={.lock={PTHREAD_MUTEX_INITIALIZER},.p_emuldata=&sp,.p_sysent=(void *)1};
static struct ucred cred={.cr_prison=&root};
static struct thread td={.td_proc=&p,.td_ucred=&cred};
static int reserve(uint64_t amount, int mode) {
    struct orbis_reserve_2mb_page_args a={amount,mode};
    return sys_orbis_reserve_2mb_page(&td,&a);
}
static int notify(int state) {
    struct orbis_app_state_change_args a={state};
    return sys_orbis_app_state_change(&td,&a);
}
static void *race(void *arg) {
    int state=1+2*(int)(uintptr_t)arg;
    struct thread local=td;
    for(int i=0;i<1000;i++) {
        struct orbis_app_state_change_args a={state};
        assert(!sys_orbis_app_state_change(&local,&a));
        a.state++;
        assert(!sys_orbis_app_state_change(&local,&a));
        struct orbis_reserve_2mb_page_args r={0,state/2};
        assert(!sys_orbis_reserve_2mb_page(&local,&r));
    }
    return NULL;
}
int main(void) {
    budget_init(NULL); sce_budget_default(&td,&sp);
    assert(!attach_method(&root,&td));
    int before=allocations;
    u_int refs=sp.budget->domain->refs;
    assert(!sp.launch.last_state && !sp.launch.active && !sp.launch.zero_seen);
    for(int mode=0;mode<4;mode++) {
        td.td_retval[0]=-99;
        assert(!reserve(0,mode) && td.td_retval[0]==0);
        assert(sp.launch.zero_seen && sp.launch.zero_mode==(u_int)mode);
    }
    const uint64_t amounts[]={1,0x200000,0x1be00000,0x1be00001,UINT64_MAX};
    for(size_t i=0;i<sizeof(amounts)/sizeof(amounts[0]);i++)
        for(int mode=0;mode<4;mode++) {
            assert(reserve(amounts[i],mode)==EOPNOTSUPP);
            assert(sp.launch.zero_mode==3);
        }
    for(int i=0;i<100;i++) {
        assert(reserve(0,-1)==EINVAL && reserve(0,4)==EINVAL);
        assert(reserve(UINT64_MAX,INT32_MAX)==EINVAL);
        assert(notify(0)==EINVAL && notify(9)==EINVAL && notify(INT32_MIN)==EINVAL);
    }
    assert(diagnostics==3); /* one per unsupported class, not per call */
    for(int state=1;state<=8;state+=2) {
        assert(!notify(state) && !notify(state));
        assert(sp.launch.last_state==(u_int)state && sp.launch.active==(1U<<((state-1)/2)));
        assert(!notify(state+1) && !notify(state+1));
        assert(sp.launch.last_state==(u_int)state+1 && !sp.launch.active);
    }
    assert(!notify(1) && !notify(7) && sp.launch.active==9);
    assert(!notify(2) && sp.launch.active==8); /* pair 7/8 is independent */
    assert(!notify(8) && !sp.launch.active);
    pthread_t threads[4];
    for(uintptr_t i=0;i<4;i++) assert(!pthread_create(&threads[i],NULL,race,(void *)i));
    for(int i=0;i<4;i++) assert(!pthread_join(threads[i],NULL));
    assert(!sp.launch.active && allocations==before && sp.budget->domain->refs==refs);
    /* No title can acquire notification authority by joining a type-2 budget. */
    for(int type=0;type<4;type++) for(int title=0;title<2;title++) {
        if(type==2 && !title) continue;
        sp.ptype=type; sp.title=title;
        struct sce_launch_record saved=sp.launch;
        assert(reserve(0,0)==EPERM && notify(1)==EPERM);
        assert(!memcmp(&saved,&sp.launch,sizeof(saved)));
    }
    sp.ptype=2; sp.title=false;
    /* Distinct process in the same budget starts empty and cannot change ours. */
    struct sce_proc peer={.lock={PTHREAD_MUTEX_INITIALIZER},.ptype=2,.refs=1};
    struct proc pp={.p_emuldata=&peer,.p_sysent=(void *)1};
    struct thread pt={.td_proc=&pp,.td_ucred=&cred};
    sce_budget_default(&pt,&peer);
    assert(peer.budget==sp.budget && !peer.launch.zero_seen && !peer.launch.last_state);
    struct orbis_app_state_change_args n={3};
    assert(!notify(1) && !sys_orbis_app_state_change(&pt,&n));
    assert(sp.launch.last_state==1 && peer.launch.last_state==3);
    /* Created budget deletion/reuse has no reservation object to keep alive. */
    struct sce_budget_entry entry={1,0,0x148000000,0};
    struct orbis_budget_create_args c={"launch",0,&entry,1,NULL};
    assert(!sys_orbis_budget_create(&td,&c));
    int id=(int)td.td_retval[0];
    struct orbis_budget_set_args join={id};
    assert(!sys_orbis_budget_set(&pt,&join) && peer.ptype==0);
    assert(sys_orbis_app_state_change(&pt,&n)==EPERM && peer.launch.last_state==3);
    struct orbis_budget_delete_args del={id};
    assert(!sys_orbis_budget_delete(&td,&del));
    sce_budget_drop(peer.budget); peer.budget=NULL;
    assert(!sys_orbis_budget_create(&td,&c) && td.td_retval[0]==id);
    assert(!sys_orbis_budget_delete(&td,&del));
    assert(!reserve(0,2) && !notify(2));
    sce_budget_drop(sp.budget); sp.budget=NULL;
    domain_destructor(root.osd); root.osd=NULL;
    assert(allocations==0);
    puts("launch host: bounds permissions pairs races isolation budget lifetime PASS");
    return 0;
}
