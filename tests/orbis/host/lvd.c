static int registry_locked(void) { return sce_lvd_lock.held; }
static int transport_error, other_device;
static int kern_ioctl(struct thread *t,int fd,u_long cmd,caddr_t data)
{
    unlocked();assert(t==&td && cmd==SCE_LVD_ATTACH);
    if(fd!=3)return EBADF;
    if(transport_error)return transport_error;
    if(other_device)return 0;
    return sce_lvd_ioctl(&control,cmd,data,FREAD|FWRITE,t);
}
static struct sce_lvd_descriptor descriptor;
static struct sce_lvd_request valid(void)
{
    descriptor=(struct sce_lvd_descriptor){.type=1,.count=1,
        .path=(uintptr_t)"/image",.length=65536};
    return (struct sce_lvd_request){.blocksize=512,.blocksize2=512,
        .flags=0x14,.type=5,.count=1,.length=65536,.descriptor=(uintptr_t)&descriptor};
}
static int attach(struct sce_lvd_request *a)
{ return sce_lvd_user_ioctl(&td,3,a); }
static int detach(unsigned unit)
{
    struct sce_lvd_request a={.unit=unit};
    return sce_lvd_ioctl(&control,SCE_LVD_DETACH,(caddr_t)&a,3,&td);
}
static void empty(void)
{
    assert(!sce_lvd_busy() && !sce_inuse() && !prison.refs && !foreign.refs && !image.refs &&
        !other.refs && !view.refs && !dirs.refs && !mdrefs && !topology);
    for(unsigned i=0;i<128;i++)assert(!attached[i] && !geoms[i]);
}
static void init(void)
{
    td.td_ucred=&hostcred;
    assert(!sce_lvd_load() && root_handler && !nodes && !ctl.refs);
    root_handler(NULL);
    assert(nodes==1 && ctl.refs==1);
    td.td_ucred=&cred;
}
static void remove_before_claim(void)
{
    before_claim=NULL;prison.dying=true;allprison_locked=1;
    assert(!remove_method(&prison,NULL));allprison_locked=0;
}
static void remove_during_attach(void)
{
    assert(sce_lvd_units[0].state==LVD_ATTACHING);
    prison.dying=true;allprison_locked=1;
    assert(!remove_method(&prison,NULL));allprison_locked=0;
    run_timeout(&sce_lvd_prison_task);
    assert(sce_lvd_prison_task.queued && sce_lvd_task_retries==1);
    assert(sce_lvd_units[0].state==LVD_ATTACHING);
}
int main(int argc,char **argv)
{
    assert(argc==2);
    if(!strcmp(argv[1],"lifecycle")) {
        class_error=EEXIST;
        assert(sce_lvd_load()==EEXIST && !class_live && !root_handler &&
            !queue.created && !remove_method && !nodes && !ctl.refs);
        class_error=0;
        assert(sce_lvd_init()==EPERM && !ctl.refs);
        td.td_ucred=&hostcred;
        fail_at=FAIL_CTL;assert(sce_lvd_init()==ENOENT && !ctl.refs && !nodes);
        fail_at=FAIL_MAKE;assert(sce_lvd_init()==EEXIST && !ctl.refs && !nodes);
        fail_at=0;td.td_ucred=&cred;
    }
    init();
    struct sce_lvd_request a=valid();
    if(!strcmp(argv[1],"validation")) {
        assert(!sce_lvd_shape(&a,&descriptor));
        for(unsigned i=0;i<14;i++) {
            a=valid();
            switch(i) {
            case 0:a.zero=1;break;case 1:a.unit=1;break;case 2:a.type=4;break;
            case 3:a.count=2;break;case 4:a.flags=0x15;break;case 5:a.blocksize2=1024;break;
            case 6:a.blocksize=a.blocksize2=256;break;
            case 7:a.blocksize=a.blocksize2=65536;break;
            case 8:a.blocksize=a.blocksize2=768;break;
            case 9:a.length=descriptor.length=0;break;
            case 10:a.length=descriptor.length=UINT64_MAX;break;
            case 11:a.length=descriptor.length=65535;break;
            case 12:descriptor.type=2;break;case 13:descriptor.count=2;break;
            }
            assert(attach(&a)==EINVAL && !attaches);empty();
        }
        for(unsigned i=0;i<11;i++) {
            a=valid();
            if(i<5)descriptor.zero[i]=1;
            if(i==5)descriptor.offset=512;
            if(i==6)descriptor.length=512;
            if(i==7)descriptor.secondary=1;
            if(i==8)descriptor.reserved1=1;
            if(i==9)descriptor.reserved2=1;
            if(i==10)a.length=descriptor.length=131072;
            assert(attach(&a)==EINVAL && !attaches);empty();
        }
        for(unsigned bs=512;bs<=32768;bs*=2) {
            a=valid();a.blocksize=a.blocksize2=bs;
            assert(!attach(&a));assert(!detach(a.unit));empty();
        }
    } else if(!strcmp(argv[1],"copies")) {
        assert(sce_lvd_user_ioctl(&td,3,(void *)1)==EFAULT);
        a.descriptor=1;assert(attach(&a)==EFAULT);
        a=valid();descriptor.path=1;assert(attach(&a)==EFAULT);
        char longpath[MAXPATHLEN];memset(longpath,'x',sizeof(longpath));
        descriptor.path=(uintptr_t)longpath;assert(attach(&a)==ENAMETOOLONG);
        descriptor.path=(uintptr_t)"relative";assert(attach(&a)==EINVAL);
        descriptor.path=(uintptr_t)"/missing";assert(attach(&a)==ENOENT);
        descriptor.path=(uintptr_t)"/image";image.v_type=VDIR;
        assert(attach(&a)==EINVAL);image.v_type=VREG;
        assert(sce_lvd_user_ioctl(&td,-1,&a)==EBADF);
        transport_error=EPERM;assert(attach(&a)==EPERM);transport_error=0;
        other_device=1;assert(!attach(&a));other_device=0;
        assert(!attaches);empty();
    } else if(!strcmp(argv[1],"mount")) {
        assert(sce_lvd_mount_acquire(&td,7)==ENOENT && !registry_locked());
        assert(!attach(&a));
        int refs=prison.refs;
        assert(!sce_lvd_mount_acquire(&td,a.unit) && !registry_locked());
        assert(sce_lvd_units[0].state==LVD_LIVE && prison.refs==refs);
        assert(sce_lvd_units[0].mounting==1 && detach(a.unit)==EBUSY);
        assert(!sce_lvd_mount_acquire(&td,a.unit) && sce_lvd_units[0].mounting==2);
        sce_lvd_mount_release(a.unit);
        assert(sce_lvd_units[0].mounting==1 && detach(a.unit)==EBUSY);
        sce_lvd_mount_release(a.unit); assert(!registry_locked() && !sce_lvd_units[0].mounting);
        cred.cr_prison=&foreign;
        assert(sce_lvd_mount_acquire(&td,a.unit)==EPERM && !registry_locked());
        cred.cr_prison=&prison;
        sce_lvd_units[0].orphaned=true;
        assert(sce_lvd_mount_acquire(&td,a.unit)==EPERM && !registry_locked());
        sce_lvd_units[0].orphaned=false;
        const enum sce_lvd_state states[]={LVD_ATTACHING,LVD_DETACHING,LVD_CLEANUP};
        for(unsigned i=0;i<3;i++) {
            sce_lvd_units[0].state=states[i];
            assert(sce_lvd_mount_acquire(&td,a.unit)==EBUSY && !registry_locked());
        }
        sce_lvd_units[0].state=LVD_LIVE;
        assert(!detach(a.unit));
        assert(sce_lvd_mount_acquire(&td,a.unit)==ENOENT && !registry_locked());empty();
    } else if(!strcmp(argv[1],"mount-remove")) {
        assert(!attach(&a) && !sce_lvd_mount_acquire(&td,a.unit));
        /* Pending native mount, before g_access, with an extra directory
         * use reference: mountcheckdirs must be able to take allprison_lock. */
        dirs.refs++;
        assert(!registry_locked() && !geoms[a.unit]->exported.acr);
        prison.dying=true;allprison_locked=1;
        assert(!remove_method(&prison,NULL) && !registry_locked());
        assert(sce_lvd_units[0].orphaned && sce_lvd_units[0].mounting==1 && !detaches);
        allprison_locked=0;
        run_timeout(&sce_lvd_prison_task);
        assert(sce_lvd_prison_task.queued && sce_lvd_task_retries==1 && !detaches);
        assert(sce_lvd_units[0].state==LVD_LIVE && sce_lvd_units[0].mounting==1);
        td.td_ucred=&hostcred;
        assert(sce_lvd_release_orphans(&td)==EBUSY && !detaches);
        td.td_ucred=&cred;
        /* The entry and its native md unit remain reserved until completion. */
        assert(attached[a.unit] && sce_lvd_units[0].unit==a.unit);
        sce_lvd_mount_release(a.unit);dirs.refs--;
        run_timeout(&sce_lvd_prison_task);
        assert(!sce_lvd_task_pending && detaches==1);prison.dying=false;empty();
        /* A failed mount also releases the reservation for ordinary detach. */
        a=valid();assert(!attach(&a) && !sce_lvd_mount_acquire(&td,a.unit));
        sce_lvd_mount_release(a.unit);assert(!detach(a.unit));empty();
    } else if(!strcmp(argv[1],"registry")) {
        assert(!attach(&a) && a.unit==7 && sce_lvd_busy() && image.refs==1 && prison.refs==1);
        process.p_sysent=NULL;sce_exec_sysvec=NULL;
        assert(sce_inuse()); /* No Orbis process or fd is needed to pin a live unit. */
        process.p_sysent=&vector;sce_exec_sysvec=&vector;
        struct sce_lvd_request b=valid();descriptor.path=(uintptr_t)"/alias";
        assert(attach(&b)==EBUSY && attaches==1);
        b=valid();descriptor.path=(uintptr_t)"/view";
        assert(attach(&b)==EBUSY && attaches==1 && !view.refs);
        b=valid();b.flags=0x1c;assert(attach(&b)==EBUSY && attaches==1);
        assert(detach(100)==ENOENT);
        cred.cr_prison=&foreign;assert(detach(a.unit)==EPERM);cred.cr_prison=&prison;
        sce_lvd_units[0].state=LVD_ATTACHING;assert(detach(a.unit)==EBUSY);
        sce_lvd_units[0].state=LVD_LIVE;
        geoms[a.unit]->exported.acr=1;assert(detach(a.unit)==EBUSY && !detaches);
        geoms[a.unit]->exported.acr=0;geoms[a.unit]->exported.acw=1;
        assert(detach(a.unit)==EBUSY && !detaches);
        geoms[a.unit]->exported.acw=0;geoms[a.unit]->exported.ace=1;
        assert(detach(a.unit)==EBUSY && !detaches);
        geoms[a.unit]->exported.ace=0;
        assert(!detach(a.unit));empty();
        a=valid();a.flags=0x1c;assert(!attach(&a) && readonly[a.unit]);
        b=valid();assert(attach(&b)==EBUSY && attaches==2);
        b=valid();b.flags=0x1c;assert(!attach(&b) && readonly[b.unit]);
        assert(!detach(a.unit) && !detach(b.unit));empty();
        assert(detach(a.unit)==ENOENT);
    } else if(!strcmp(argv[1],"nullstat")) {
        assert(!attach(&a) && parents[a.unit].stat==NULL);
        delayed_geom=true;
        assert(!detach(a.unit) && detaches==1);empty();
    } else if(!strcmp(argv[1],"reservations")) {
        const enum sce_lvd_state states[]={LVD_ATTACHING,LVD_DETACHING,LVD_CLEANUP};
        for(unsigned ro=0;ro<2;ro++) {
            a=valid();if(ro)a.flags=0x1c;assert(!attach(&a));
            for(unsigned i=0;i<3;i++) {
                sce_lvd_units[0].state=states[i];
                struct sce_lvd_request b=valid();assert(attach(&b)==EBUSY);
                b=valid();b.flags=0x1c;
                if(!ro)assert(attach(&b)==EBUSY);
                else { assert(!attach(&b));assert(!detach(b.unit)); }
            }
            sce_lvd_units[0].state=LVD_LIVE;assert(!detach(a.unit));empty();
        }
        fail_at=FAIL_COPYOUT;detach_failure=1;
        a=valid();assert(attach(&a)==EFAULT && sce_lvd_units[0].state==LVD_CLEANUP);
        fail_at=0;
        struct sce_lvd_request b=valid();assert(attach(&b)==EBUSY);
        b=valid();b.flags=0x1c;assert(attach(&b)==EBUSY);
        detach_failure=0;assert(!detach((unsigned)nextunit-1));empty();
    } else if(!strcmp(argv[1],"rollback")) {
        const int faults[]={FAIL_MD,FAIL_SLICE,FAIL_IDENT,FAIL_CONFIG,FAIL_NODE,FAIL_COPYOUT,FAIL_REVOKED,FAIL_ORPHAN_IDENT,FAIL_SPOIL_IDENT,
            FAIL_ORPHAN_BEFORE_IDENT,FAIL_SPOIL_BEFORE_IDENT,
            FAIL_ORPHAN_AFTER_IDENT,FAIL_SPOIL_AFTER_IDENT};
        for(unsigned i=0;i<sizeof(faults)/sizeof(*faults);i++) {
            a=valid();fail_at=faults[i];int prior=nextunit;
            int old_configs=configs, old_drops=read_drops;
            assert(attach(&a)!=0);
            if(faults[i]==FAIL_ORPHAN_IDENT || faults[i]==FAIL_SPOIL_IDENT ||
                faults[i]>=FAIL_ORPHAN_BEFORE_IDENT)
                assert(configs==old_configs && read_drops==old_drops+1);
            fail_at=0;empty();
            assert(nextunit==prior+(faults[i]!=FAIL_MD && faults[i]!=FAIL_REVOKED));
        }
    } else if(!strcmp(argv[1],"retry")) {
        fail_at=FAIL_COPYOUT;detach_failure=1;
        assert(attach(&a)==EFAULT && logs==1 && sce_lvd_busy());
        assert(sce_lvd_units[0].state==LVD_CLEANUP && image.refs==1 && prison.refs==1);
        fail_at=0;detach_failure=0;
        assert(!detach((unsigned)nextunit-1));empty();
        a=valid();
        assert(!attach(&a));fail_at=FAIL_DETACH;
        assert(detach(a.unit)==EBUSY && sce_lvd_busy() && !geoms[a.unit] && attached[a.unit]);
        assert(sce_lvd_units[0].state==LVD_CLEANUP);
        fail_at=0;assert(!detach(a.unit));empty();
        a=valid();assert(!attach(&a));fail_at=FAIL_DRAIN;
        assert(detach(a.unit)==EBUSY && sce_lvd_busy());
        fail_at=0;assert(!detach(a.unit));empty();
    } else if(!strcmp(argv[1],"orphan")) {
        for(int spoil=0;spoil<2;spoil++)for(int opened=0;opened<2;opened++) {
            a=valid();assert(!attach(&a));
            struct g_geom *g=geoms[a.unit];struct g_consumer *cp=&g->parent;
            int drops=read_drops;
            g_topology_lock();
            if(opened) { cp->acr++;g->exported.acr=1;cp->nstart++; }
            if(spoil)g->spoiled(cp);else g->orphan(cp);
            assert(!cp->index && cp->acr==opened && read_drops==drops+1);
            if(spoil)assert(cp->flags&G_CF_ORPHAN);
            /* Repeated notification must never drop the provider's read. */
            if(spoil)g->spoiled(cp);else g->orphan(cp);
            assert(cp->acr==opened && read_drops==drops+1);
            if(opened) { cp->acr--;g->exported.acr=0;cp->nend++; }
            g_topology_unlock();
            assert(!detach(a.unit) && read_drops==drops+1);empty();
        }
        /* Forced md detach and reuse must never dispatch MDIOCDETACH to
         * another provider, including a new provider under the same name. */
        for(int reused=0;reused<3;reused++) {
            a=valid();assert(!attach(&a));
            g_topology_lock();geoms[a.unit]->orphan(&geoms[a.unit]->parent);g_topology_unlock();
            attached[a.unit]=reused!=0;
            native[a.unit]=reused==2?&parents[a.unit]:(reused?&replacements[a.unit]:NULL);
            if(reused==2)strcpy(parents[a.unit].ident,"MD-DEV9-INO43");
            int prior=detaches;
            assert(!detach(a.unit) && detaches==prior);
            assert(attached[a.unit]==(reused!=0));
            attached[a.unit]=false;native[a.unit]=NULL;empty();
        }
        /* A new LVD slice can itself reuse mdN after a host force detach.
         * Cleanup of the old entry must leave the new slice untouched. */
        a=valid();a.flags=0x1c;assert(!attach(&a));
        g_topology_lock();geoms[a.unit]->orphan(&geoms[a.unit]->parent);g_topology_unlock();
        g_waitidle(&td);assert(!geoms[a.unit]);
        attached[a.unit]=false;native[a.unit]=NULL;
        nextunit=(int)a.unit;
        struct sce_lvd_request b=valid();b.flags=0x1c;assert(!attach(&b) && b.unit==a.unit);
        int prior=detaches;
        assert(!detach(a.unit) && geoms[b.unit] && detaches==prior);
        assert(!detach(b.unit));empty();
        a=valid();assert(!attach(&a));fail_at=FAIL_MD_GONE;
        assert(!detach(a.unit));fail_at=0;empty();
        a=valid();assert(!attach(&a));fail_at=FAIL_MD_ENOENT;
        assert(detach(a.unit)==ENOENT && sce_lvd_units[0].state==LVD_CLEANUP);
        fail_at=0;assert(!detach(a.unit));empty();
    } else if(!strcmp(argv[1],"busy")) {
        a=valid();assert(!attach(&a));
        transient_unit=a.unit;transient_busy=3;geoms[a.unit]->exported.acr=1;
        int prior=busy_pauses;
        assert(!detach(a.unit) && busy_pauses==prior+3);empty();
        a=valid();assert(!attach(&a));geoms[a.unit]->exported.acr=1;
        prior=busy_pauses;int drops=read_drops;
        assert(detach(a.unit)==EBUSY && busy_pauses==prior+SCE_LVD_BUSY_TRIES-1);
        assert(sce_lvd_units[0].state==LVD_LIVE && read_drops==drops && !geoms[a.unit]->flags);
        geoms[a.unit]->exported.acr=0;assert(!detach(a.unit));empty();
        /* Failure after withdrawal must keep CLEANUP rather than LIVE. */
        a=valid();assert(!attach(&a));fail_at=FAIL_DRAIN;
        prior=drain_pauses;
        assert(detach(a.unit)==EBUSY && sce_lvd_units[0].state==LVD_CLEANUP);
        assert(drain_pauses==prior+5*hz);
        fail_at=0;assert(!detach(a.unit));empty();
        /* Retaste access is cleared only by event drains, never pauses.
         * Two drains are needed, so removal of any per-check drain fails. */
        a=valid();assert(!attach(&a));transient_unit=a.unit;
        pending_retaste=1;geoms[a.unit]->exported.acr=1;prior=busy_pauses;
        assert(!detach(a.unit) && busy_pauses==prior && retaste_waits==1);empty();
        a=valid();assert(!attach(&a));transient_unit=a.unit;
        pending_retaste=2;geoms[a.unit]->exported.acr=1;prior=busy_pauses;
        assert(!detach(a.unit) && busy_pauses==prior+1 && retaste_waits==3);empty();
        /* A withering busy slice cannot return to LIVE. */
        a=valid();assert(!attach(&a));geoms[a.unit]->exported.acr=1;
        g_topology_lock();geoms[a.unit]->parent.acr++;
        geoms[a.unit]->spoiled(&geoms[a.unit]->parent);g_topology_unlock();
        assert(detach(a.unit)==EBUSY && sce_lvd_units[0].state==LVD_CLEANUP);
        geoms[a.unit]->parent.acr--;geoms[a.unit]->exported.acr=0;assert(!detach(a.unit));empty();
        /* Busy on the first check, spoiled and gone on the next; md busy. */
        a=valid();assert(!attach(&a));transient_unit=a.unit;
        geoms[a.unit]->exported.acr=1;vanish_on_pause=true;fail_at=FAIL_DETACH;
        assert(detach(a.unit)==EBUSY && !geoms[a.unit] && sce_lvd_units[0].state==LVD_CLEANUP);
        fail_at=0;assert(!detach(a.unit));empty();
    } else if(!strcmp(argv[1],"prison")) {
        assert(sce_lvd_release_orphans(&td)==EPERM);
        before_claim=remove_before_claim;
        int old_attaches=attaches;
        assert(attach(&a)==ENXIO && attaches==old_attaches && !sce_lvd_task_pending);empty();
        prison.dying=false;
        a=valid();assert(!attach(&a));geoms[a.unit]->exported.acr=1;
        td.td_ucred=&hostcred;assert(!sce_lvd_release_orphans(&td));td.td_ucred=&cred;
        assert(sce_lvd_units[0].state==LVD_LIVE && !sce_lvd_units[0].orphaned);
        prison.dying=true;allprison_locked=1;int prior=detaches;
        assert(!remove_method(&prison,NULL) && detaches==prior);
        allprison_locked=0;
        assert(sce_lvd_units[0].orphaned && sce_lvd_prison_task.queued && sce_lvd_busy());
        assert(detach(a.unit)==EPERM);
        /* Orphans no longer reserve writers for a new prison. */
        cred.cr_prison=&foreign;
        struct sce_lvd_request b=valid();assert(!attach(&b));assert(!detach(b.unit));
        cred.cr_prison=&prison;
        run_timeout(&sce_lvd_prison_task);
        assert(sce_lvd_prison_task.queued && sce_lvd_task_retries==1 && sce_lvd_units[0].state==LVD_CLEANUP);
        geoms[a.unit]->exported.acr=0;
        run_timeout(&sce_lvd_prison_task);
        assert(!sce_lvd_prison_task.queued && !sce_lvd_task_pending);empty();
        prison.dying=false;
        a=valid();assert(!attach(&a));geoms[a.unit]->exported.acr=1;
        prison.dying=true;assert(!remove_method(&prison,NULL));
        for(unsigned i=0;i<SCE_LVD_PRISON_TRIES;i++)run_timeout(&sce_lvd_prison_task);
        assert(!sce_lvd_task_pending && !sce_lvd_prison_task.queued && sce_lvd_busy());
        geoms[a.unit]->exported.acr=0;
        td.td_ucred=&hostcred;assert(!sce_lvd_release_orphans(&td));td.td_ucred=&cred;
        empty();prison.dying=false;
        /* Host release detects death even without delivery of the hook. */
        a=valid();assert(!attach(&a));prison.dying=true;
        td.td_ucred=&hostcred;assert(!sce_lvd_release_orphans(&td));td.td_ucred=&cred;
        prison.dying=false;empty();
        /* A queued task alone pins unload even if host release got there first. */
        a=valid();assert(!attach(&a));prison.dying=true;assert(!remove_method(&prison,NULL));
        td.td_ucred=&hostcred;assert(!sce_lvd_release_orphans(&td));td.td_ucred=&cred;
        assert(sce_lvd_busy() && !prison.refs && !image.refs);
        run_timeout(&sce_lvd_prison_task);prison.dying=false;empty();
        after_md_attach=remove_during_attach;
        a=valid();assert(!attach(&a));after_md_attach=NULL;
        assert(sce_lvd_units[0].orphaned && sce_lvd_units[0].state==LVD_LIVE);
        run_timeout(&sce_lvd_prison_task);prison.dying=false;empty();
    } else if(!strcmp(argv[1],"capacity")) {
        unsigned units[SCE_LVD_UNITS];
        for(unsigned i=0;i<SCE_LVD_UNITS;i++) {
            a=valid();a.flags=0x1c;assert(!attach(&a));units[i]=a.unit;
        }
        a=valid();a.flags=0x1c;
        assert(attach(&a)==ENOSPC && attaches==SCE_LVD_UNITS);
        for(unsigned i=0;i<SCE_LVD_UNITS;i++)assert(!detach(units[i]));
        empty();
    } else if(!strcmp(argv[1],"admission")) {
        process.p_sysent=NULL;assert(sce_lvd_open(&control,3,0,&td)==EPERM);
        assert(attach(&a)==EPERM);
        struct uio u={&td};
        assert(sce_lvd_read(&control,&u,0)==EPERM && sce_lvd_write(&control,&u,0)==EPERM);
        process.p_sysent=&vector;
        process.sce.title=true;assert(attach(&a)==EPERM);process.sce.title=false;
        cred.cr_uid=1;assert(attach(&a)==EPERM);cred.cr_uid=0;
        td.td_ucred=&hostcred;assert(attach(&a)==EPERM);td.td_ucred=&cred;
        dirs.pwd_adir=&other;assert(attach(&a)==EPERM);dirs.pwd_adir=&root;
        dirs.pwd_jdir=&other;assert(attach(&a)==EPERM);dirs.pwd_jdir=&root;
        dirs.pwd_rdir=&other;assert(attach(&a)==EPERM);dirs.pwd_rdir=&root;
        root.v_vflag=0;assert(attach(&a)==EPERM);root.v_vflag=VV_ROOT;
        assert(sce_lvd_open(&control,1,0,&td)==EINVAL);
        private_error=ENOMEM;assert(sce_lvd_open(&control,3,0,&td)==ENOMEM && !sce_lvd_busy());
        private_error=0;assert(!sce_lvd_open(&control,3,0,&td) && sce_lvd_busy());
        process.p_sysent=NULL;assert(sce_lvd_busy() && sce_inuse());process.p_sysent=&vector;
        destructor(&control);empty();
        const u_long bad[]={0xc0276d00,0x40286d00,0xc0286d02,0};
        for(unsigned i=0;i<4;i++)assert(sce_lvd_ioctl(&control,bad[i],(char *)&a,3,&td)==ENOTTY);
        assert(sce_lvd_read(&control,&u,0)==ENODEV && sce_lvd_write(&control,&u,0)==ENOTTY && logs==6);
    }
    empty();sce_lvd_unload();assert(!class_live && !nodes && !ctl.refs && !root_handler && !queue.created && sce_lvd_prison_task.drained);
    puts("lvd host PASS");return 0;
}
