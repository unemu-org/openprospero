/* Execute the production domain, lifetime, lookup, permission and syscall code. */
static struct prison root={.pr_parent=&prison0,.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
static struct prison descendant={.pr_parent=&root,.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
static struct prison other={.pr_parent=&prison0,.pr_mtx={PTHREAD_MUTEX_INITIALIZER}};
static struct sce_proc sp={.lock={PTHREAD_MUTEX_INITIALIZER},.title=false,.ptype=2,.refs=1};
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
                sp.budget->domain->budgets[id==0?2:id==1?0:id==2?1:3].entries;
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

}

static int create(struct thread *t, int type, struct sce_budget_entry *req, int n, void *granted) {
    struct orbis_budget_create_args a={"authored",type,req,n,granted};
    int err=sys_orbis_budget_create(t,&a);
    return err ? -err : (int)t->td_retval[0];
}
static int delete_id(struct thread *t,int id) {
    struct orbis_budget_delete_args a={id}; return sys_orbis_budget_delete(t,&a);
}
static int type_id(struct thread *t,int id) {
    struct orbis_budget_get_ptype_of_budget_args a={id};
    int err=sys_orbis_budget_get_ptype_of_budget(t,&a);
    return err ? -err : (int)t->td_retval[0];
}
static int join(struct thread *t,int id) {
    struct orbis_budget_set_args a={id}; return sys_orbis_budget_set(t,&a);
}
struct caller { struct sce_proc sp; struct proc p; struct thread td; };
static void caller_init(struct caller *c) {
    memset(c,0,sizeof(*c));
    assert(!pthread_mutex_init(&c->sp.lock.mutex,NULL));
    assert(!pthread_mutex_init(&c->p.lock.mutex,NULL));
    c->sp.title=false; c->sp.ptype=2; c->sp.refs=1; c->p.p_sysent=(void *)1; c->p.p_emuldata=&c->sp;
    c->td.td_proc=&c->p; c->td.td_ucred=&cred;
    sce_budget_default(&c->td,&c->sp);
}
static void caller_fini(struct caller *c) {
    sce_budget_drop(c->sp.budget);
    assert(!pthread_mutex_destroy(&c->sp.lock.mutex));
    assert(!pthread_mutex_destroy(&c->p.lock.mutex));
}
static void title_getid(struct thread *t) {
    struct sce_proc *s=sce_proc_get(t->td_proc);
    struct sce_budget *membership=s->budget;
    int logged=diagnostics, type=s->ptype;
    bool assigned=s->budget_set;
    s->title=true; t->td_retval[0]=-1;
    assert(sys_orbis_budget_getid(t,NULL)==ENOSYS && t->td_retval[0]==-1);
    assert(s->budget==membership && s->ptype==type && s->budget_set==assigned);
    assert(!spinlocks && !sxlocks && diagnostics==logged);
    s->title=false;
}
static void getid_profiles(void) {
    for(int type=0;type<4;type++) {
        struct caller c; caller_init(&c);
        sce_budget_drop(c.sp.budget); c.sp.budget=NULL;
        c.sp.ptype=type; sce_budget_default(&c.td,&c.sp);
        int id=c.sp.budget->id;
        assert(!sys_orbis_budget_getid(&c.td,NULL) && c.td.td_retval[0]==id);
        /* ASSUMED: the title predicate is independent of ptype/membership. */
        title_getid(&c.td);
        assert(!sys_orbis_budget_getid(&c.td,NULL) && c.td.td_retval[0]==id);
        sce_budget_drop(c.sp.budget); c.sp.budget=NULL;
        title_getid(&c.td);
        assert(sys_orbis_budget_getid(&c.td,NULL)==ESRCH);
        caller_fini(&c);
    }
    puts("budget host: title getid refusal independent of ptype and membership PASS");
}
static void *created_race(void *unused) {
    (void)unused;
    struct caller c; caller_init(&c);
    struct sce_budget_entry req[11]; memcpy(req,sce_budget_limits[0],sizeof(req));
    for(int i=0;i<200;i++) {
        int id=create(&c.td,0,req,11,NULL);
        if(id==-ENOMEM) continue;
        assert(id>=4);
        struct sce_budget *b=budget_lookup(c.sp.budget->domain,id);
        assert(b && b->live);
        assert(!delete_id(&c.td,id));
        assert(!budget_lookup(c.sp.budget->domain,id));
        sce_budget_drop(b);
    }
    caller_fini(&c); return NULL;
}
static void *query_race(void *unused) {
    (void)unused;
    struct caller c; caller_init(&c);
    struct sce_budget_entry entries[11];
    for(int i=0;i<200;i++) for(int id=4;id<20;id++) {
        int n=11;
        struct orbis_budget_get_args a={id,entries,&n};
        int err=sys_orbis_budget_get(&c.td,&a);
        assert((err==0 && n==11) || (err==ESRCH && n==11));
        int type=type_id(&c.td,id); assert(type==0 || type==-ESRCH);
    }
    caller_fini(&c); return NULL;
}
struct join_race_args { struct thread *td; int id; };
static int delete_before_join_id;
static void delete_before_join(void) { assert(!delete_id(&td,delete_before_join_id)); }
static void arm_delete_before_join(void) { before_sx_lock=delete_before_join; }
static void *join_race(void *arg) {
    struct join_race_args *a=arg;
    int err=join(a->td,a->id); assert(!err || err==ESRCH); return NULL;
}
static void created_tests(void) {
    struct budget_domain *d=sp.budget->domain;
    struct sce_budget_entry req[10], buf[12];
    const int kinds[]={1,2,3,4,10,5,6,11,7};
    memset(req,0xa5,sizeof(req));
    for(int i=0;i<9;i++) req[i]=(struct sce_budget_entry){kinds[i],0,sce_budget_limits[0][kinds[i]-1].limit,0};
    struct sce_budget_entry sentinel=req[9];
    int id=create(&td,0,req,9,req);
    assert(id==4 && !memcmp(&req[9],&sentinel,sizeof(sentinel)));
    for(int i=0;i<9;i++) assert(req[i].kind==(u_int)kinds[i] && req[i].flags==(kinds[i]==4?6U:1U) && !req[i].used);
    int n=11;
    struct orbis_budget_get_args get={id,buf,&n};
    assert(!sys_orbis_budget_get(&td,&get) && n==9 && type_id(&td,id)==0);
    for(int i=0,j=0;i<11;i++) if(i!=7 && i!=8) {
        assert(!memcmp(&buf[j++],&sce_budget_limits[0][i],sizeof(buf[0])));
    }
    n=1; assert(!sys_orbis_budget_get(&td,&get) && n==1);
    struct sce_budget_entry sysreq[11]; memcpy(sysreq,sce_budget_limits[2],sizeof(sysreq));
    int system=create(&td,2,sysreq,11,NULL);
    assert(system==5); n=11; get.id=system;
    assert(!sys_orbis_budget_get(&td,&get) && n==11 && !memcmp(buf,sce_budget_limits[2],sizeof(sysreq)));
    int mdbg_kinds[]={1,2,4,10,5,6,7};
    for(int i=0;i<7;i++) req[i]=sce_budget_limits[1][mdbg_kinds[i]-1];
    int mdbg=create(&td,1,req,7,NULL); assert(mdbg==6 && type_id(&td,mdbg)==1);
    assert(!delete_id(&td,mdbg) && !delete_id(&td,system));

    struct orbis_budget_create_args a={"valid",0,req,7,NULL};
    for(int type=-1;type<=4;type+=5) { a.ptype=type; assert(sys_orbis_budget_create(&td,&a)==EINVAL); }
    a.ptype=0;
    int badcounts[]={-1,0,12};
    for(int i=0;i<3;i++) { a.count=badcounts[i]; assert(sys_orbis_budget_create(&td,&a)==EINVAL); }
    a.count=7;
    a.name=(void *)1; assert(sys_orbis_budget_create(&td,&a)==EFAULT);
    char longname[32]; memset(longname,'x',sizeof(longname));
    a.name=longname; assert(sys_orbis_budget_create(&td,&a)==ENAMETOOLONG); a.name="valid";
    a.entries=(void *)1; assert(sys_orbis_budget_create(&td,&a)==EFAULT); a.entries=req;
    a.granted=(void *)1; assert(sys_orbis_budget_create(&td,&a)==EFAULT); a.granted=NULL;
    u_int savedkind=req[0].kind;
    int badkinds[]={0,12,2};
    for(int i=0;i<3;i++) { req[0].kind=badkinds[i]; assert(sys_orbis_budget_create(&td,&a)==EINVAL); }
    req[0].kind=savedkind;
    assert(create(&td,1,req,7,NULL)==5); assert(!delete_id(&td,5)); /* no leaked slots */
    for(int i=0;i<4;i++) assert(delete_id(&td,i)==EPERM);
    int missing[]={-1,-2,99,(-2147483647-1)};
    for(int i=0;i<4;i++) assert(delete_id(&td,missing[i])==ESRCH);
    sp.title=true; assert(create(&td,0,req,7,NULL)==-EACCES && delete_id(&td,id)==EPERM);
    assert(join(&td,id)==EPERM); sp.title=false;
    sp.ptype=0; assert(create(&td,0,req,7,NULL)==-EACCES && delete_id(&td,id)==EPERM); sp.ptype=2;
    struct caller c; caller_init(&c);
    assert(!join(&c.td,id) && c.sp.ptype==0 && c.sp.budget_set);
    assert(!sys_orbis_budget_getid(&c.td,NULL) && c.td.td_retval[0]==id);
    title_getid(&c.td);
    assert(join(&c.td,0)==EPERM);
    struct sce_budget *saved=sce_budget_exec_hold(&c.p);
    assert(saved==c.sp.budget); sce_budget_hold(saved); /* fork membership */
    assert(!delete_id(&td,id));
    get.id=id; n=11;
    assert(sys_orbis_budget_get(&td,&get)==ESRCH && type_id(&td,id)==-ESRCH && join(&td,id)==ESRCH);
    assert(delete_id(&td,id)==ESRCH && join(&c.td,id)==ESRCH);
    assert(!sys_orbis_budget_getid(&c.td,NULL) && c.td.td_retval[0]==id);
    title_getid(&c.td);
    int next=create(&td,1,req,7,NULL); assert(next==5); assert(!delete_id(&td,next));
    caller_fini(&c); sce_budget_drop(saved); sce_budget_drop(saved);
    assert(create(&td,1,req,7,NULL)==4); assert(!delete_id(&td,4));
    int ids[16];
    for(int i=0;i<16;i++) { ids[i]=create(&td,1,req,7,NULL); assert(ids[i]==4+i); }
    assert(create(&td,1,req,7,NULL)==-ENOMEM);
    assert(!delete_id(&td,7) && create(&td,1,req,7,NULL)==7);
    for(int i=0;i<16;i++) assert(!delete_id(&td,ids[i]));
    /* Hold target across delete, then attempt the join: deterministically
     * exercises the LIVE recheck, without depending on thread scheduling. */
    caller_init(&c); id=create(&td,0,req,7,NULL); assert(id==4);
    struct sce_budget *target=budget_lookup(d,id);
    delete_before_join_id=id;
    before_sx_lock=arm_delete_before_join;
    /* budget_self takes the first sx; delete before the second sx, after
     * production budget_lookup has obtained its target reference. */
    assert(join(&c.td,id)==ESRCH && !c.sp.budget_set && c.sp.ptype==2);
    sce_budget_drop(target); caller_fini(&c);
    pthread_t reader; assert(!pthread_create(&reader,NULL,query_race,NULL));
    pthread_t threads[8];
    for(int i=0;i<8;i++) assert(!pthread_create(&threads[i],NULL,created_race,NULL));
    for(int i=0;i<8;i++) assert(!pthread_join(threads[i],NULL));
    assert(!pthread_join(reader,NULL));
    for(int i=0;i<100;i++) {
        caller_init(&c); id=create(&td,0,req,7,NULL); assert(id==4);
        struct join_race_args ja={&c.td,id}; pthread_t thread;
        assert(!pthread_create(&thread,NULL,join_race,&ja));
        assert(!delete_id(&td,id)); assert(!pthread_join(thread,NULL));
        assert(type_id(&td,id)==-ESRCH); caller_fini(&c);
    }
    assert(allocations==1 && d->refs==2);
    /* Creator exit does not destroy an unjoined table-owned budget. */
    caller_init(&c); id=create(&c.td,2,req,7,NULL); caller_fini(&c);
    assert(type_id(&td,id)==2); assert(!delete_id(&td,id));
    /* OSD removal unlinks live objects; member/exec holds own the domain. */
    caller_init(&c); id=create(&td,0,req,7,NULL); assert(!join(&c.td,id));
    saved=sce_budget_exec_hold(&c.p);
    create(&td,2,req,7,NULL); /* no member: freed by OSD destructor */
    domain_destructor(root.osd); root.osd=NULL;
    assert(type_id(&td,id)==-ESRCH && sce_budget_ptype(saved)==0);
    caller_fini(&c); sce_budget_drop(saved);
    assert(allocations==1);
    /* Give the remaining default-domain fixture a fresh OSD for main. */
    sce_budget_drop(sp.budget); sp.budget=NULL; assert(!allocations);
    sce_budget_default(&td,&sp);
    puts("budget host: created validation aliasing capacity races teardown PASS");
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
    getid_profiles();
    created_tests();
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
