/* READ caller row: 1080P_5994, t2-av-control.md / mode table 0x49df00.
 * Test the disconnected virtual policy, never treat these as retail replies. */
static unsigned av_timing[22] = {
    14836,2199,2112,192,0,44,1124,1121,41,0,5,1114620559,
    0,0,0,0,0,0,0,0,1,148500
};
static int av_ready(i64 fd, unsigned wanted)
{
    unsigned guarded[3]={0xa5a5a5a5,~0U,0xa5a5a5a5};
    u64 ptr=(u64)&guarded[1];
    return success(S(54,fd,0xc0089a29,&ptr)) && guarded[1]==wanted &&
           guarded[0]==0xa5a5a5a5 && guarded[2]==0xa5a5a5a5;
}
static int av_bit(i64 fd, u64 cmd, unsigned value)
{
    /* Only byte +4 is defined; +5..7 deliberately contain garbage. */
    unsigned arg[2]={0,0xa5a5a500|value};
    return success(S(54,fd,cmd,arg));
}
static int av_fail_oid[8];
static u64 av_fail_oidlen;
static int av_inject(unsigned cmd)
{
    return success(C(202,av_fail_oid,av_fail_oidlen/4,0,0,&cmd,4));
}
static void av_control_checks(i64 fd)
{
    unsigned output[5][4];
    u64 update[12]={0};
    update[0]=(u64)av_timing;
    update[2]=(u64)&output[0][1];
    update[5]=(u64)&output[1][1];
    update[7]=(u64)&output[2][1];
    update[8]=(u64)&output[3][1];
    update[10]=(u64)&output[4][1];
    unsigned clock_output[3]={0xa5a5a5a5,0,0xa5a5a5a5};
    u64 clock[2]={0xa5a5a5a500011170UL,(u64)&clock_output[1]};
    unsigned ppll[4]={0,0,14836,0xa5a5a501};
    u64 timing[3]={0xa5a5a5a500000000UL,(u64)av_timing,0};
    unsigned scalar=0;
    check(av_ready(fd,0),"AV virtual ready is zero before timing and CRTC");
    check(success(S(54,fd,0x20009a0a,0)) && success(S(54,fd,0x20009a12,0)),
          "AV CANCEL_VGA and MPCT initialize virtual control");
    check(success(S(54,fd,0xc0109a0e,clock)) && clock_output[1]==1 &&
          clock_output[0]==0xa5a5a5a5 && clock_output[2]==0xa5a5a5a5,
          "AV 70000 display clock returns exactly one nonzero u32");
    check(av_bit(fd,0xc0089a06,1) && success(S(54,fd,0xc0049a0c,&scalar)),
          "AV DCFE and APLL accept initialized clock state");
    scalar=1;
    check(success(S(54,fd,0xc0049a0c,&scalar)),"AV APLL accepts selector one");
    scalar=0;
    check(success(S(54,fd,0xc0049a24,&scalar)),"AV notifies disconnected HDMI");
    for (unsigned pass=0;pass<2;pass++) {
        for (unsigned i=0;i<5;i++) for (unsigned j=0;j<4;j++) output[i][j]=0xa5a5a5a5;
        /* Undefined outer padding must neither be validated nor copied away. */
        update[4]=0xa5a5a5a500000000UL;
        update[6]=0xa5a5a5a500000000UL;
        update[11]=0xa5a5a5a500000000UL;
        int ok=success(S(54,fd,0xc0609a23,update));
        ok &= output[0][1]==0 && output[1][1]==1 && output[2][1]==1 &&
              output[2][2]==0 && output[3][1]==2 && output[4][1]==0;
        for (unsigned i=0;i<5;i++) {
            ok &= output[i][0]==0xa5a5a5a5 && output[i][3]==0xa5a5a5a5;
            if (i!=2) ok &= output[i][2]==0xa5a5a5a5;
        }
        ok &= update[4]==0xa5a5a5a500000000UL && update[11]==0xa5a5a5a500000000UL;
        check(ok,"AV first and repeated update write exact disconnected output extents");
        ok=av_bit(fd,0xc0089a28,1) && av_bit(fd,0xc0089a02,1) &&
           av_bit(fd,0xc0089a03,0) && av_bit(fd,0xc0089a01,0) && av_ready(fd,0) &&
           av_bit(fd,0xc0089a04,1) && av_bit(fd,0xc0089a05,1) &&
           success(S(54,fd,0xc0109a0d,ppll)) && av_ready(fd,0) &&
           success(S(54,fd,0xc0189a07,timing)) && av_ready(fd,0) &&
           av_bit(fd,0xc0089a1e,1) && av_bit(fd,0xc0089a01,1) && av_ready(fd,1) &&
           av_bit(fd,0xc0089a08,1) && av_bit(fd,0xc0089a05,0) && av_ready(fd,1);
        check(ok,"AV lock stage timing enable ready before unlock and commit repeat coherently");
        unsigned fmt[2]={0,1};
        unsigned char config[0x9c]={0};
        u64 config_arg[3]={0xa5a5a500, (u64)config, 0};
        ok=success(S(54,fd,0xc0089a1c,fmt)) && success(S(54,fd,0xc0089a1a,fmt)) &&
           success(S(54,fd,0xc0049a1b,fmt)) && success(S(54,fd,0xc0089a13,fmt));
        /* enable byte +0, formatter +4, pointer +8; garbage +1..3 allowed. */
        ok &= success(S(54,fd,0xc0109a16,config_arg)) && success(S(54,fd,0xc0109a19,config_arg));
        config_arg[0]=0xa5a5000000000000UL; /* crtc=0, byte selectors=0 */
        ok &= success(S(54,fd,0xc0109a11,config_arg));
        config_arg[0]=0;config_arg[2]=0xa5a5a5a5a5a5a500UL;
        ok &= success(S(54,fd,0xc0189a10,config_arg)) && success(S(54,fd,0xc0189a0f,config_arg));
        ok &= success(S(54,fd,0x20009a25,0)) && av_bit(fd,0xc0089a03,1) &&
              av_bit(fd,0xc0089a02,0) && success(S(54,fd,0xc0049a27,&scalar));
        check(ok,"AV formatter DP and final unblank controls retain disconnected policy");
    }
    static const u64 cmds[]={
        0x20009a0a,0xc0109a0e,0xc0089a06,0xc0049a0c,0x20009a12,
        0xc0049a24,0xc0609a23,0xc0089a28,0xc0189a10,0xc0089a02,
        0xc0089a03,0xc0089a01,0xc0089a04,0xc0089a05,0xc0109a0d,
        0xc0189a07,0xc0089a1e,0xc0089a29,0xc0089a08,0xc0089a1c,
        0xc0089a1a,0xc0049a1b,0xc0109a16,0xc0109a19,0xc0089a13,
        0xc0109a11,0xc0189a0f,0x20009a25,0xc0049a27
    };
    unsigned char buffer[128]={0};
    int ok=1;
    for (unsigned i=0;i<sizeof(cmds)/sizeof(cmds[0]);i++) {
        /* Native ioctl rejects zero-size IN/OUT before the cdev (ENOTTY).
         * Give a malformed VOID direction a four-byte outer buffer so the
         * device itself can enforce exact identity and return EINVAL. */
        u64 wrong_direction=cmds[i]^((cmds[i]&0x1fff0000)?0x40000000:0xe0040000);
        ok &= error(S(54,fd,wrong_direction,buffer),22);
        ok &= error(S(54,fd,cmds[i]+0x40000,buffer),22);
    }
    check(ok,"AV all 29 commands reject altered directions and outer sizes");
    static const u64 unsupported[]={0xc0089a09,0xc0089a14,0xc0089a15,0xc00c9a17,
        0xc0109a18,0xc0089a1d,0xc0089a21,0xc0189a22,0x20009a26,0xc0089aff};
    ok=1;
    for (unsigned i=0;i<sizeof(unsupported)/sizeof(unsupported[0]);i++)
        ok &= error(S(54,fd,unsupported[i],buffer),25);
    check(ok,"AV CRC extra controls and unknown commands remain ENOTTY");
    u64 saved=clock[1];clock[1]=1;
    ok=error(S(54,fd,0xc0109a0e,clock),14);clock[1]=saved;
    clock[0]=0;ok &= error(S(54,fd,0xc0109a0e,clock),22);clock[0]=70000;
    ok &= error(S(54,fd,0xc0609a23,1),14);
    for (unsigned i=0;i<5;i++) {
        const unsigned offsets[]={2,5,7,8,10};
        saved=update[offsets[i]];update[offsets[i]]=1;
        ok &= error(S(54,fd,0xc0609a23,update),14);update[offsets[i]]=saved;
    }
    saved=update[0];update[0]=1;ok &= error(S(54,fd,0xc0609a23,update),14);update[0]=saved;
    saved=timing[1];timing[1]=1;ok &= error(S(54,fd,0xc0189a07,timing),14);timing[1]=saved;
    unsigned invalid[2]={1,1};ok &= error(S(54,fd,0xc0089a01,invalid),22);
    invalid[0]=0;invalid[1]=2;ok &= error(S(54,fd,0xc0089a01,invalid),22);
    av_timing[2]++;ok &= error(S(54,fd,0xc0609a23,update),22);av_timing[2]--;
    check(ok,"AV invalid outer nested pointers clocks selectors geometry fail EINVAL or EFAULT");

    int mib[2]={0,3};static const char name[]="debug.sce_av_fail";
    av_fail_oidlen=sizeof(av_fail_oid);
    check(success(C(202,mib,2,av_fail_oid,&av_fail_oidlen,name,sizeof(name)-1)),
          "AV resolves caller-only failure injection sysctl");
    i64 q=S(362,0,0,0);struct fb_time zero={0,0};struct kev event;
    struct kev done={0x12d,-11,0x21,0,0,0};
    check(success(C(363,q,&done,1,0,0,0)),"AV failure test registers userspace done event");
    for (unsigned phase=0;phase<3;phase++) {
        unsigned command=phase==0?0xc0609a23U:phase==1?0xc0109a0dU:0xc0189a07U;
        const void *arg=phase==0?(void *)update:phase==1?(void *)ppll:(void *)timing;
        ok=av_bit(fd,0xc0089a01,0) && av_bit(fd,0xc0089a05,1) && av_inject(command);
        ok &= error(S(54,fd,command,arg),5) && av_ready(fd,0);
        /* Model the caller's abort: it must not post USER done on error.
         * Actual SysAvControl's DISPLAY setter still requires S24. */
        ok &= C(363,q,0,0,&event,1,&zero)==0 && !failed;
        ok &= success(S(54,fd,command,arg)); /* one shot */
        ok &= av_bit(fd,0xc0089a05,0);
        check(ok,"AV injected update PPLL timing failure leaves no userspace done and retry succeeds");
    }
    check(error(C(202,av_fail_oid,av_fail_oidlen/4,0,0,&scalar,3),22) &&
          av_inject(0) && !av_inject(0x20009a12),"AV failure hook validates width and supported commands");
    close_fd(q);
}

static void av_event_checks(i64 control, i64 bus)
{
    i64 mainq=S(362,0,0,0), setting=S(362,0,0,0);
    struct kev changes[5]={
        {1,-19,1,0,16,123}, {1,-11,0x21,0,77,88},
        {(u64)control,-1,1,0,0,0}, {(u64)mainq,-1,1,0,0,0}, {(u64)bus,-1,1,0,0,0}
    }, events[5];
    struct fb_time zero={0,0};
    /* READ: corrected Sony layout; op-mol.74 admits -19 without an initial
     * notification. Later control/kqueue/mbus registrations must all install. */
    check(success(C(363,setting,changes,5,0,0,0)),
          "AV AvSetting five-entry batch including filter -19 succeeds");
    struct kev untouched={~0UL,0x1234,0xa55a,0x5a5a5a5a,-1,~0UL};
    events[0]=untouched;
    check(C(363,setting,changes,1,events,1,&zero)==0 && !failed &&
          same(&events[0],&untouched,sizeof(untouched)),
          "AV admitted filter -19 stays idle without writing an event");
    check(success(C(363,setting,changes+1,4,0,0,0)),
          "AV supported USER control kqueue and mbus subscriptions register independently");
    int ok=1;
    for (unsigned i=0;i<8;i++) ok &= C(363,setting,0,0,events,5,&zero)==0 && !failed;
    check(ok,"AV filter -19 control and drained mbus subscriptions stay idle without wake storm");
    struct kev users[2]={{0xc9,-11,0x21,0,0,0},{0x12d,-11,0x21,0,0,0}};
    ok=success(C(363,setting,users,2,0,0,0));
    users[0].flags=users[1].flags=0;users[0].fflags=users[1].fflags=0x01000000;
    ok &= success(C(363,setting,users,2,0,0,0));
    ok &= C(363,setting,0,0,events,5,&zero)==2 && !failed;
    ok &= events[0].filter==-11 && events[1].filter==-11 &&
          events[0].ident+events[1].ident==0xc9+0x12d;
    ok &= C(363,setting,0,0,events,5,&zero)==0 && !failed;
    check(ok,"AV queued USER c9 and 12d survive before wait and clear independently");
    ok=1;
    for (unsigned i=0;i<8;i++) {
        ok &= success(C(363,setting,users,1,0,0,0));
        ok &= C(363,setting,0,0,events,5,&zero)==1 && !failed && events[0].ident==0xc9;
    }
    check(ok,"AV USER c9 retriggers after every clear without losing task scheduling");
    close_fd(setting);close_fd(mainq);
}

static int av_fd_number(const char *text)
{
    int fd=0;
    if (!*text) return -1;
    for (;*text;text++) {
        if (*text<'0' || *text>'9' || fd>(0x7fffffff-(*text-'0'))/10) return -1;
        fd=fd*10+*text-'0';
    }
    return fd;
}
static void av_lifetime_checks(i64 fd)
{
    /* Retain this control fd across both Sony and native exec. */
    int ok=success(S(92,fd,2,0));
    for (unsigned native=0;native<2;native++) {
        i64 child=S(2,0,0,0);
        if (child==0 && !failed) {
            char digits[24],text[24];unsigned n=0,k=0;u64 value=fd;
            do { digits[n++]='0'+value%10;value/=10; } while(value);
            while(n) text[k++]=digits[--n];text[k]=0;
            char *argv[]={native?"av_devices_native":"av_devices","av-inherit",text,"exec",0};
            char *env[]={0};
            S(59,native?"/root/orbis/av_devices_native":"/root/orbis/av_devices",argv,env);
            sys_exit(90);
        }
        int status=-1;
        ok &= child>0 && !failed;
        if (child>0) ok &= S(7,child,&status,0)==child && !failed && status==0;
        ok &= av_ready(fd,0);
    }
    check(ok,"AV inherited cdevpriv survives Sony and native exec close without losing parent state");
}
