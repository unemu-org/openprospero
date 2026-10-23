static void *race(void *arg __unused)
{
    for (int i=0;i<100;i++)
        assert(sce_npdrm_ioctl(&node,0x20004eff,NULL,0,&td)==ENOTTY);
    return NULL;
}

int main(void)
{
    struct handle handle={0};
    current_file=&handle;curthread=&td;
    fail_make=1;
    assert(sce_npdrm_load()==EEXIST && mutexes==0 && !sce_npdrm_dev);
    sce_npdrm_unload();
    fail_make=0;
    assert(sce_npdrm_load()==0 && mutexes==1);
    assert(sce_npdrm_open(&node,0,0,&native_td)==EPERM);
    assert(sce_npdrm_open(&node,0,0,&prospero_td)==EPERM && !sce_npdrm_busy());
    fail_priv=1;
    assert(sce_npdrm_open(&node,0,0,&td)==ENOMEM && !sce_npdrm_busy());
    fail_priv=0;
    assert(sce_npdrm_open(&node,0,0,&td)==0 && sce_npdrm_busy());
    struct { uint32_t before,result,after; } arg={0x1234,~0U,0xabcd};
    assert(sce_npdrm_ioctl(&node,SCE_NPDRM_EMPTY_QUERY,(char *)&arg.result,0,&td)==0);
    assert(arg.before==0x1234 && !arg.result && arg.after==0xabcd);
    for (int i=0;i<100;i++) {
        arg.result=(uint32_t)i;
        assert(sce_npdrm_ioctl(&node,SCE_NPDRM_EMPTY_QUERY,(char *)&arg.result,0,&td)==0 && !arg.result);
    }
    const u_long unknown[]={0xc0044e06,0xc00c4e0f,0xc0144e10,0x40044e05,
                           0x80044e05,0xc0084e05,0x8004667e,0x8004667d};
    arg.result=0xfedcba98;
    for (size_t i=0;i<sizeof(unknown)/sizeof(unknown[0]);i++)
        for (int j=0;j<3;j++)
            assert(sce_npdrm_ioctl(&node,unknown[i],(char *)&arg.result,0,&td)==ENOTTY && arg.result==0xfedcba98);
    assert(logs==8 && sce_npdrm_nlogged==8);
    assert(strstr(last_log,"size 4:") && strstr(last_log,"ENOTTY"));
    pthread_t threads[8];
    for (int i=0;i<8;i++) assert(!pthread_create(&threads[i],NULL,race,NULL));
    for (int i=0;i<8;i++) assert(!pthread_join(threads[i],NULL));
    assert(logs==9 && sce_npdrm_nlogged==9);
    /* Another subsystem spends the final shared allowance in this window. */
    assert(sce_unsupported(&td,"other","uses shared budget"));
    for (int i=0;i<20;i++)
        assert(sce_npdrm_ioctl(&node,0x20004efe,NULL,0,&td)==ENOTTY);
    assert(logs==10 && sce_npdrm_nlogged==9);
    ticks += hz;
    assert(sce_npdrm_ioctl(&node,0x20004efe,NULL,0,&td)==ENOTTY);
    assert(logs==11 && sce_npdrm_nlogged==10 && strstr(last_log,"0x20004efe"));
    assert(sce_npdrm_ioctl(&node,0x20004efe,NULL,0,&td)==ENOTTY && logs==11);
    /* Fill all slots, retaining full direction/size identity. */
    for (u_long i=0;i<6;i++)
        assert(sce_npdrm_ioctl(&node,0x20005000+i,NULL,0,&td)==ENOTTY);
    assert(sce_npdrm_nlogged==16 && logs==17);
    while (sce_unsupported(&td,"other","exhaust shared budget")) {}
    int before_saturation = logs;
    for (u_long i=0;i<4096;i++)
        assert(sce_npdrm_ioctl(&node,0x20006000+i,NULL,0,&td)==ENOTTY);
    assert(logs==before_saturation && sce_npdrm_nlogged==16 &&
           sce_npdrm_saturated==4096 && !sce_npdrm_saturation_logged);
    ticks += hz;
    assert(sce_npdrm_ioctl(&node,0x20007000,NULL,0,&td)==ENOTTY);
    assert(logs==before_saturation+1 && sce_npdrm_saturation_logged &&
           strstr(last_log,"npdrm: further unsupported commands not individually logged"));
    for (u_long i=0;i<4096;i++)
        assert(sce_npdrm_ioctl(&node,0x20008000+i,NULL,0,&td)==ENOTTY);
    assert(logs==before_saturation+1 && sce_npdrm_nlogged==16 &&
           sce_npdrm_saturated==8193);
    sce_npdrm_saturated=~0U;
    assert(sce_npdrm_ioctl(&node,0x20009000,NULL,0,&td)==ENOTTY);
    assert(sce_npdrm_saturated==~0U);
    int final_logs=logs;
    struct uio uio={&td,4};
    assert(sce_npdrm_cdevsw.d_read(&node,&uio,0)==ENODEV && uio.uio_resid==4);
    assert(sce_npdrm_cdevsw.d_write(&node,&uio,0)==ENODEV);
    assert(sce_npdrm_mmap(&node,NULL,0,NULL,0)==EINVAL);
    /* Passed fd or native exec changes the caller's vector, never the hold. */
    assert(sce_npdrm_ioctl(&node,SCE_NPDRM_EMPTY_QUERY,(char *)&arg.result,0,&native_td)==EPERM);
    assert(arg.result==0xfedcba98 && logs==final_logs && sce_npdrm_busy());
    uio.uio_td=&native_td;curthread=&native_td;
    assert(sce_npdrm_stream(&node,&uio,0)==EPERM && sce_npdrm_mmap(&node,NULL,0,NULL,0)==EPERM);
    sce_exec_sysvec=NULL;
    assert(sce_npdrm_open(&node,0,0,&td)==EPERM);
    sce_exec_sysvec=&vector;
    handle.dtor(handle.data);
    assert(!sce_npdrm_busy());
    sce_npdrm_unload();
    assert(!mutexes && destroyed==1);
    assert(sce_npdrm_load()==0 && !sce_npdrm_nlogged && !sce_npdrm_saturated && !sce_npdrm_saturation_logged);
    sce_npdrm_unload();
    puts("npdrm host: status guards isolation lifetime rollback diagnostics PASS");
    return 0;
}
