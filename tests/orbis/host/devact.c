/* MEASURED consumed words, zero unused fields; production handler tests. */
static void *race(void *arg __unused)
{
    for (int i=0;i<100;i++)
        assert(sce_devact_ioctl(&node,0x200053ff,NULL,0,&td)==ENOTTY);
    return NULL;
}
int main(void)
{
    struct handle handle={0};
    current_file=&handle;curthread=&td;
    fail_make=1;
    assert(sce_devact_load()==EEXIST && mutexes==0 && !sce_devact_dev);
    sce_devact_unload();fail_make=0;
    assert(sce_devact_load()==0 && mutexes==1);
    assert(sce_devact_open(&node,0,0,&native_td)==EPERM);
    assert(sce_devact_open(&node,0,0,&prospero_td)==EPERM && !sce_devact_busy());
    fail_priv=1;
    assert(sce_devact_open(&node,0,0,&td)==ENOMEM && !sce_devact_busy());
    fail_priv=0;
    assert(sce_devact_open(&node,2,0,&td)==0 && sce_devact_busy());
    struct { uint32_t before,words[4],after; } arg;
    const uint32_t expected[4]={0x00000001U,0,0,0};
    for (int i=0;i<100;i++) {
        memset(&arg,0xa5,sizeof(arg));
        assert(sce_devact_ioctl(&node,SCE_DEVACT_NOT_EXPIRED,(char *)arg.words,0,&td)==0);
        assert(arg.before==0xa5a5a5a5 && arg.after==0xa5a5a5a5);
        assert(!memcmp(arg.words,expected,sizeof(expected)));
    }
    /* Actual nearby devact operations, altered encodings, generic enables. */
    const u_long unknown[]={0xc0105310,0xc00c530d,0xc00c530b,0xc00c530c,
        0xc0105303,0x80105303,0x400c5303,0x40105304,0x8004667e,0x8004667d};
    for (size_t i=0;i<sizeof(unknown)/sizeof(unknown[0]);i++)
        for (int j=0;j<3;j++)
            assert(sce_devact_ioctl(&node,unknown[i],(char *)arg.words,0,&td)==ENOTTY &&
                !memcmp(arg.words,expected,sizeof(expected)));
    assert(logs==10 && sce_devact_nlogged==10);
    ticks+=hz;
    pthread_t threads[8];
    for (int i=0;i<8;i++) assert(!pthread_create(&threads[i],NULL,race,NULL));
    for (int i=0;i<8;i++) assert(!pthread_join(threads[i],NULL));
    assert(logs==11 && sce_devact_nlogged==11);
    while (sce_unsupported(&td,"other","exhaust shared budget")) {}
    int before=logs;
    assert(sce_devact_ioctl(&node,0x200053fe,NULL,0,&td)==ENOTTY && logs==before);
    ticks+=hz;
    assert(sce_devact_ioctl(&node,0x200053fe,NULL,0,&td)==ENOTTY && logs==before+1);
    for (u_long i=0;i<4;i++)
        assert(sce_devact_ioctl(&node,0x20005000+i,NULL,0,&td)==ENOTTY);
    assert(sce_devact_nlogged==16);
    ticks+=hz;before=logs;
    for (u_long i=0;i<4096;i++)
        assert(sce_devact_ioctl(&node,0x20006000+i,NULL,0,&td)==ENOTTY);
    assert(logs==before+1 && sce_devact_nlogged==16 && sce_devact_saturation_logged);
    assert(strstr(last_log,"devact: further unsupported commands"));
    struct uio uio={&td,4};
    assert(sce_devact_cdevsw.d_read(&node,&uio,0)==ENODEV && uio.uio_resid==4);
    assert(sce_devact_cdevsw.d_write(&node,&uio,0)==ENOTTY && uio.uio_resid==4);
    assert(sce_devact_mmap(&node,NULL,0,NULL,0)==EINVAL);
    assert(sce_devact_ioctl(&node,SCE_DEVACT_NOT_EXPIRED,(char *)arg.words,0,&native_td)==EPERM);
    assert(sce_devact_ioctl(&node,SCE_DEVACT_NOT_EXPIRED,(char *)arg.words,0,&prospero_td)==EPERM);
    assert(!memcmp(arg.words,expected,sizeof(expected)) && sce_devact_busy());
    uio.uio_td=&native_td;curthread=&native_td;
    assert(sce_devact_stream(&node,&uio,0)==EPERM && sce_devact_write(&node,&uio,0)==EPERM);
    assert(sce_devact_mmap(&node,NULL,0,NULL,0)==EPERM);
    sce_exec_sysvec=NULL;
    assert(sce_devact_open(&node,0,0,&td)==EPERM);
    sce_exec_sysvec=&vector;
    handle.dtor(handle.data);assert(!sce_devact_busy());
    sce_devact_unload();assert(!mutexes && destroyed==1);
    assert(sce_devact_load()==0 && !sce_devact_nlogged && !sce_devact_saturation_logged);
    sce_devact_unload();
    puts("devact host: status guards isolation lifetime rollback diagnostics PASS");
    return 0;
}
