/* Execute the production domain, lifetime, lookup, permission and syscall code. */
static struct prison root={.pr_parent=&prison0,.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
static struct prison descendant={.pr_parent=&root,.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
static struct prison other={.pr_parent=&prison0,.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
static struct sce_proc sp={.lock={PTHREAD_MUTEX_INITIALIZER},.ptype=2,.refs=1};
static struct proc p={.lock={PTHREAD_MUTEX_INITIALIZER},.p_emuldata=&sp,.p_sysent=(void *)1};
static struct ucred cred={.cr_prison=&root};
static struct thread td={.td_proc=&p,.td_ucred=&cred};

static void *race(void *unused) {
    (void)unused;
    for(int i=0;i<100;i++) {
        struct budget_domain *d=budget_domain(&td);
        assert(d==root.osd); budget_domain_drop(d);
    }
    return NULL;
}
static void queries(void) {
    struct orbis_budget_get_args a;
    struct sce_budget_entry buf[12];
    int n;
    for(int id=-5;id<=3;id++) {
        a.id=id; a.entries=buf; a.count=&n;
        for(int want=0;want<14;want++) {
            memset(buf,0xa5,sizeof(buf)); n=want;
            int err=sys_orbis_budget_get(&td,&a);
            if(id==-1) { assert(err==ESRCH && n==want); continue; }
            assert(!err && n==MIN(want,11));
            const struct sce_budget_entry *expected=id<0?sce_budget_limits[-2-id]:
                budget_find(sp.budget->domain,id)->entries;
            assert(!memcmp(buf,expected,n*sizeof(buf[0])));
            for(size_t i=n*sizeof(buf[0]);i<sizeof(buf);i++) assert(((unsigned char *)buf)[i]==0xa5);
        }
    }
    a.id=0; a.entries=buf; a.count=&n; n=-1;
    assert(sys_orbis_budget_get(&td,&a)==EINVAL && n==-1);
    a.count=(int *)1; assert(sys_orbis_budget_get(&td,&a)==EFAULT);
    a.count=&n; a.entries=(void *)1; n=1;
    assert(sys_orbis_budget_get(&td,&a)==EFAULT && n==1);
    a.id=99; assert(sys_orbis_budget_get(&td,&a)==ESRCH);
    assert(!sys_orbis_budget_getid(&td,NULL) && td.td_retval[0]==0);
    struct orbis_budget_get_ptype_of_budget_args t={0};
    assert(!sys_orbis_budget_get_ptype_of_budget(&td,&t) && td.td_retval[0]==2);
    t.id=-2; assert(sys_orbis_budget_get_ptype_of_budget(&td,&t)==ESRCH);
    struct orbis_budget_set_args set={1};
    assert(sys_orbis_budget_set(&td,&set)==EPERM && !sp.budget_set);
    set.id=-1; assert(sys_orbis_budget_set(&td,&set)==ESRCH && !sp.budget_set);
    set.id=99; assert(sys_orbis_budget_set(&td,&set)==ESRCH);
    assert(diagnostics==1);
    assert(!sce_budget_exec_hold(&p)); /* never assigned: policy recomputation */
    set.id=0; assert(!sys_orbis_budget_set(&td,&set) && sp.budget_set);
    struct sce_budget *saved=sce_budget_exec_hold(&p);
    assert(saved==sp.budget && saved->domain->refs==3);
    sce_budget_drop(saved);
    p.p_sysent=NULL; p.p_emuldata=(void *)1;
    assert(!sce_budget_exec_hold(&p)); /* never inspect native garbage */
    p.p_sysent=(void *)1; p.p_emuldata=&sp;
    for(int i=0;i<20;i++) {
        assert(sys_orbis_budget_create(&td,NULL)==EOPNOTSUPP);
        assert(sys_orbis_budget_delete(&td,NULL)==EOPNOTSUPP);
    }
    assert(diagnostics==3);
}
int main(void) {
    budget_init(NULL);
    pthread_t workers[8];
    for(int i=0;i<8;i++) assert(!pthread_create(&workers[i],NULL,race,NULL));
    for(int i=0;i<8;i++) assert(!pthread_join(workers[i],NULL));
    assert(allocations==1);
    sce_budget_default(&td,&sp);
    assert(sp.budget->id==0 && sp.budget->domain==root.osd && sce_budget_ptype(sp.budget)==2);
    queries();
    cred.cr_prison=&descendant;
    struct budget_domain *d=budget_domain(&td);
    assert(d==root.osd); budget_domain_drop(d);
    assert(!attach_method(&descendant,&td));
    assert(attach_method(&other,&td)==EBUSY);
    cred.cr_prison=&other;
    d=budget_domain(&td);
    assert(d!=root.osd && allocations==2);
    assert(d->budgets[2].id==sp.budget->id && &d->budgets[2]!=sp.budget);
    for(int i=0;i<4;i++) assert(d->budgets[i].ptype==i);
    budget_domain_drop(d); domain_destructor(other.osd); other.osd=NULL;
    assert(allocations==1);
    /* OSD goes first: live membership and an exec hold keep the table valid. */
    struct sce_budget *saved=sce_budget_exec_hold(&p);
    domain_destructor(root.osd); root.osd=NULL;
    assert(allocations==1);
    sce_budget_drop(sp.budget); sp.budget=NULL;
    assert(allocations==1 && sce_budget_ptype(saved)==2);
    sce_budget_drop(saved);
    assert(!allocations);
    budget_uninit(NULL);
    puts("budget host: tables permissions publication isolation exec holds lifetime PASS");
    return 0;
}
