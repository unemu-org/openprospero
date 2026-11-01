int main(void)
{
    fail_make=1;
    assert(sce_rng_load()==EEXIST && !sce_rng_dev);
    sce_rng_unload();fail_make=0;
    assert(sce_rng_load()==0);
    assert(sce_rng_open(&node,0,0,&native_td)==EPERM);
    assert(sce_rng_open(&node,0,0,&prospero_td)==EPERM && !sce_rng_busy());
    fail_priv=1;
    assert(sce_rng_open(&node,0,0,&td)==ENOMEM && !sce_rng_busy());
    fail_priv=0;
    assert(sce_rng_cdevsw.d_open(&node,0,0,&td)==0 && sce_rng_busy());
    struct { uint32_t before; struct sce_rng_reply reply; uint32_t after; } b;
    memset(&b,0xa5,sizeof(b));
    assert(sce_rng_cdevsw.d_ioctl(&node,0x40445302,(char *)&b.reply,0,&td)==0);
    assert(sizeof(b.reply)==68 && b.reply.status==0 && draws==1);
    assert(b.before==0xa5a5a5a5 && b.after==0xa5a5a5a5);
    unsigned different=0;
    for (unsigned i=1;i<64;i++) different |= b.reply.bytes[i]!=b.reply.bytes[0];
    assert(different);
    struct sce_rng_reply first=b.reply;
    memset(&b.reply,0x5a,sizeof(b.reply));
    assert(sce_rng_ioctl(&node,0x40445302,(char *)&b.reply,0,&td)==0);
    assert(!b.reply.status && memcmp(first.bytes,b.reply.bytes,64) && draws==2);
    /* Wrong encoded sizes (including zero), directions and identities must
     * not write even a four-byte destination, nor consume random bytes. */
    const u_long bad[]={0x40005302,0x40015302,0x40045302,0x40405302,
        0x40435302,0x40455302,0xc0445302,0x80445302,0x40445303,0};
    uint32_t small=0x12345678;
    for(unsigned i=0;i<sizeof(bad)/sizeof(bad[0]);i++) {
        assert(sce_rng_ioctl(&node,bad[i],(char *)&small,0,&td)==ENOTTY);
        assert(sce_rng_ioctl(&node,bad[i],NULL,0,&td)==ENOTTY);
        assert(small==0x12345678 && draws==2);
    }
    struct sce_rng_reply saved=b.reply;
    assert(sce_rng_ioctl(&node,0x40445302,(char *)&b.reply,0,&native_td)==EPERM);
    assert(sce_rng_ioctl(&node,0x40445302,(char *)&b.reply,0,&prospero_td)==EPERM);
    assert(!memcmp(&saved,&b.reply,68) && draws==2);
    struct uio uio={&td,16};
    assert(sce_rng_cdevsw.d_read(&node,&uio,0)==ENODEV && uio.uio_resid==16);
    assert(sce_rng_cdevsw.d_write(&node,&uio,0)==ENOTTY && uio.uio_resid==16);
    uio.uio_td=&native_td;
    assert(sce_rng_read(&node,&uio,0)==EPERM && sce_rng_write(&node,&uio,0)==EPERM);
    /* A retained descriptor remains busy after its owner changes sysvec. */
    sony.p_sysent=NULL;
    assert(sce_rng_ioctl(&node,0x40445302,(char *)&b.reply,0,&td)==EPERM && sce_rng_busy());
    sony.p_sysent=&vector;sce_exec_sysvec=NULL;
    assert(sce_rng_open(&node,0,0,&td)==EPERM);
    sce_exec_sysvec=&vector;
    file_dtor(file_data);file_dtor=NULL;assert(!sce_rng_busy());
    sce_rng_unload();assert(destroyed==1);
    assert(sce_rng_load()==0);sce_rng_unload();assert(destroyed==2);
    assert(logs>0);
    puts("rng host: layout randomness sizes isolation lifetime rollback PASS");
    return 0;
}
