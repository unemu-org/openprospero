int main(void)
{
    fail_make=1;
    assert(sce_sbl_srv_load()==EEXIST && !sce_sbl_srv_dev);
    sce_sbl_srv_unload();fail_make=0;
    assert(sce_sbl_srv_load()==0);
    assert(sce_sbl_srv_open(&node,2,0,&native_td)==EPERM);
    assert(sce_sbl_srv_open(&node,2,0,&prospero_td)==EPERM && !sce_sbl_srv_busy());
    fail_priv=1;
    assert(sce_sbl_srv_open(&node,2,0,&td)==ENOMEM && !sce_sbl_srv_busy());
    fail_priv=0;
    assert(sce_sbl_srv_cdevsw.d_open(&node,2,0,&td)==0 && sce_sbl_srv_busy());
    assert(sce_sbl_srv_open(&node,2,0,&td)==0);
    struct { uint32_t before; struct sce_sbl_save_request save; uint32_t after; } b;
    memset(&b,0xa5,sizeof(b));
    assert(sce_sbl_srv_cdevsw.d_ioctl(&node,0x40845303,(char *)&b.save,0,&td)==0);
    assert(sizeof(b.save)==132 && b.save.status==0 && draws==1);
    assert(b.before==0xa5a5a5a5 && b.after==0xa5a5a5a5);
    assert(!memcmp(&b.save,"OPSBLSK1",8));
    for (unsigned i=0x28;i<132;i++) assert(((uint8_t *)&b.save)[i]==0);
    struct sce_sbl_save_record record=b.save.record;
    /* Output starts dirty; both conversions must preserve all 96 input bytes. */
    for (unsigned n=0;n<2;n++) {
        memset(b.save.key,0x5a,sizeof(b.save.key));b.save.status=-1;
        assert(sce_sbl_srv_ioctl(&node,0xc0845302,(char *)&b.save,0,&td)==0);
        assert(!memcmp(&b.save.record,&record,96) && !b.save.status);
        assert(!memcmp(b.save.key,record.key,32) && draws==1);
    }
    assert(sce_sbl_srv_ioctl(&node,0x40845303,(char *)&b.save,0,&td)==0);
    assert(memcmp(record.key,b.save.record.key,32) && draws==2);
    assert(b.before==0xa5a5a5a5 && b.after==0xa5a5a5a5);
    struct sce_sbl_save_request good=b.save;
    /* Every tag byte and every reserved byte is checked before any mutation. */
    for (unsigned i=0;i<96;i++) {
        if (i>=8 && i<0x28) continue;
        b.save=good;((uint8_t *)&b.save)[i]^=1;
        memset(b.save.key,0x5a,32);b.save.status=0x12345678;
        struct sce_sbl_save_request saved=b.save;
        assert(sce_sbl_srv_ioctl(&node,0xc0845302,(char *)&b.save,0,&td)==EINVAL);
        assert(!memcmp(&b.save,&saved,132) && draws==2);
    }
    /* Any key is accepted in a valid VM record, including an all-zero key. */
    b.save=good;memset(b.save.record.key,0,32);
    assert(sce_sbl_srv_ioctl(&node,0xc0845302,(char *)&b.save,0,&td)==0);
    assert(!memcmp(b.save.key,b.save.record.key,32) && !b.save.status);
    struct { uint32_t before; struct sce_sbl_keystone_request k; uint32_t after; } k;
    const u_long verify[]={0xc0a84b01,0xc0a84b02};
    for (unsigned n=0;n<2;n++) for (unsigned fill=0;fill<256;fill++) {
        memset(&k,fill,sizeof(k));
        struct sce_sbl_keystone_request saved=k.k;
        assert(sce_sbl_srv_ioctl(&node,verify[n],(char *)&k.k,0,&td)==0);
        assert(!k.k.status && !memcmp(&k.k,&saved,0xa4));
        assert(k.before==fill*0x01010101U && k.after==fill*0x01010101U);
    }
    const u_long supported[]={0x40845303,0xc0845302,0xc0a84b01,0xc0a84b02};
    const u_long bad[]={0x40845301,0xc0845304,0xc0845305,0xc0207a77,0};
    uint32_t small=0x12345678;
    for (unsigned i=0;i<sizeof(bad)/sizeof(bad[0]);i++) {
        int prior=logs;
        assert(sce_sbl_srv_ioctl(&node,bad[i],(char *)&small,0,&td)==ENOTTY);
        char expected[128];
        snprintf(expected,sizeof(expected),"ioctl %#lx size %lu: unsupported, ENOTTY",
            bad[i],(u_long)IOCPARM_LEN(bad[i]));
        assert(logs==prior+1 && !strcmp(diagnostic,expected));
        assert(sce_sbl_srv_ioctl(&node,bad[i],NULL,0,&td)==ENOTTY);
        assert(small==0x12345678 && draws==2);
    }
    /* For each supported identity, refuse every other size and direction.
     * A tiny/NULL buffer catches writes before the full request check. */
    for (unsigned i=0;i<4;i++) {
        for (u_long size=0;size<=0x1fff;size++) {
            u_long cmd=(supported[i]&~0x1fff0000UL)|(size<<16);
            if (cmd==supported[i]) continue;
            assert(sce_sbl_srv_ioctl(&node,cmd,(char *)&small,0,&td)==ENOTTY);
            assert(small==0x12345678 && draws==2);
        }
        for (u_long dir=0;dir<8;dir++) {
            u_long cmd=(supported[i]&~0xe0000000UL)|(dir<<29);
            if (cmd==supported[i]) continue;
            assert(sce_sbl_srv_ioctl(&node,cmd,NULL,0,&td)==ENOTTY);
        }
        assert(sce_sbl_srv_ioctl(&node,supported[i],NULL,0,&native_td)==EPERM);
        assert(sce_sbl_srv_ioctl(&node,supported[i],NULL,0,&prospero_td)==EPERM);
    }
    assert(sce_sbl_srv_ioctl(&node,bad[0],NULL,0,&native_td)==EPERM);
    struct uio uio={&td,16};
    assert(sce_sbl_srv_cdevsw.d_read(&node,&uio,0)==ENODEV && uio.uio_resid==16);
    assert(sce_sbl_srv_cdevsw.d_write(&node,&uio,0)==ENOTTY && uio.uio_resid==16);
    uio.uio_td=&native_td;
    assert(sce_sbl_srv_read(&node,&uio,0)==EPERM && sce_sbl_srv_write(&node,&uio,0)==EPERM);
    uio.uio_td=&prospero_td;
    assert(sce_sbl_srv_read(&node,&uio,0)==EPERM && sce_sbl_srv_write(&node,&uio,0)==EPERM);
    /* Execute the production sce_inuse check: no Sony processes remain,
     * but retained descriptors still prevent module text from unloading. */
    sony.p_sysent=NULL;
    assert(sce_sbl_srv_ioctl(&node,0x40845303,NULL,0,&td)==EPERM);
    assert(sce_inuse());
    sce_exec_sysvec=NULL;
    assert(sce_sbl_srv_open(&node,2,0,&td)==EPERM && sce_inuse());
    file_dtor[0](file_data[0]);file_dtor[0]=NULL;
    assert(sce_sbl_srv_busy() && sce_inuse());
    file_dtor[1](file_data[1]);file_dtor[1]=NULL;
    assert(!sce_sbl_srv_busy() && !sce_inuse());
    sce_sbl_srv_unload();assert(destroyed==1 && !sce_sbl_srv_dev);
    sce_sbl_srv_unload();assert(destroyed==1);
    sce_exec_sysvec=&vector;sony.p_sysent=&vector;
    assert(sce_sbl_srv_load()==0);
    /* Conversion after unload/reload needs only the original record. */
    b.save.record=record;
    assert(sce_sbl_srv_ioctl(&node,0xc0845302,(char *)&b.save,0,&td)==0);
    assert(!memcmp(b.save.key,record.key,32) && draws==2);
    sce_sbl_srv_unload();assert(destroyed==2);
    puts("sbl_srv host: layouts records status refusals isolation lifetime rollback PASS");
    return 0;
}
