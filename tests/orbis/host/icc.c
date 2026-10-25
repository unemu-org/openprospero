static void *race(void *arg __unused)
{
    for (int i=0;i<100;i++)
        assert(sce_icc_ioctl(&nodes[0],0x200099ff,NULL,0,&td)==ENOTTY);
    return NULL;
}
static void query(unsigned kind,u_long cmd,unsigned width,uint8_t selector,const uint8_t *expected)
{
    uint8_t b[258];memset(b,0xa5,sizeof(b));b[1]=selector;
    assert(sce_icc_ioctl(&nodes[kind],cmd,(char *)b+1,0,&td)==0);
    assert(b[0]==0xa5 && b[width+1]==0xa5);
    for (unsigned i=0;i<width;i++) assert(b[i+1]==expected[i]);
}
int main(void)
{
    const uint8_t cause[9]={0,0,2,0,0,0,1,0,0};
    const uint8_t boot[256]={[1]=1}, zero=0, usb=1;
    uint8_t history[16]={0};
    struct handle handle={0};current_file=&handle;curthread=&td;
    for (int i=1;i<=5;i++) {
        int old=destroyed;fail_make=i;
        assert(sce_icc_load()==EEXIST && mutexes==0 && destroyed==old+i-1);
        for (unsigned j=0;j<5;j++) assert(!sce_icc_devs[j]);
    }
    fail_make=0;assert(!sce_icc_load() && mutexes==1);
    for (unsigned kind=0;kind<4;kind++) {
        assert(sce_icc_open(&nodes[kind],0,0,&native_td)==EPERM);
        assert(sce_icc_open(&nodes[kind],0,0,&prospero_td)==EPERM);
    }
    fail_priv=1;
    assert(sce_icc_open(&nodes[0],0,0,&td)==ENOMEM && !sce_icc_busy());
    fail_priv=0;assert(!sce_icc_open(&nodes[0],0,0,&td) && sce_icc_busy());
    for (unsigned repeat=0;repeat<10;repeat++) {
        query(0,SCE_ICC_POWER_CAUSE,9,0,cause);
        query(0,SCE_ICC_POWER_BOOT_MESSAGE,256,0,boot);
        query(0,SCE_ICC_POWER_SHUTDOWN_CAUSE,1,0,&zero);
        query(2,SCE_ICC_DEVICE_USB_STATE,1,0,&usb);
        for (unsigned selector=0;selector<3;selector++) {
            history[0]=selector;
            query(0,SCE_ICC_POWER_BOOT_COUNTS,12,selector,history);
            query(0,SCE_ICC_POWER_OPERATING_TIME,16,selector,history);
        }
        for (unsigned selector=0;selector<2;selector++) {
            uint8_t b[]={0x12,0xa5,selector,0x34};
            assert(!sce_icc_ioctl(&nodes[1],SCE_ICC_CONFIGURATION_CPU_INFO,(char *)b+1,0,&td));
            assert(b[0]==0x12 && b[1]==(selector==0 ? 1 : 0) && b[2]==selector && b[3]==0x34);
        }
    }
    uint8_t nvs = 0xa5;
    struct uio nu = {.uio_td=&td,.uio_resid=1,.uio_offset=0x22,.buffer=&nvs};
    assert(!sce_icc_stream(&nodes[ICC_NVS4],&nu,0) && nvs==0 && nu.uio_resid==0);
    nu.uio_resid=1; assert(!sce_icc_stream(&nodes[ICC_NVS4],&nu,0) && nu.uio_resid==1);
    nu.uio_offset=0; assert(sce_icc_stream(&nodes[ICC_NVS4],&nu,0)==ENXIO);
    nu.uio_offset=0x22; nu.uio_td=&native_td;
    assert(sce_icc_stream(&nodes[ICC_NVS4],&nu,0)==EPERM);
    assert(logs==0);
    const u_long commands[]={0xc0019901,0x80029204,0x80019c03,0x80019c07,
        0x80019501,0x20009506,0x20009507,0x20009508,0x20009509,0x2000950a,
        0x20009908,0x80019909,0x2000990a,0x40099902,0xc0089902};
    uint8_t bytes[256],saved[256];memset(bytes,0xa5,sizeof(bytes));memcpy(saved,bytes,sizeof(saved));
    /* Full device identity, no passthrough to another ICC node. */
    assert(sce_icc_ioctl(&nodes[1],SCE_ICC_POWER_CAUSE,(char *)bytes,0,&td)==ENOTTY);
    ticks+=hz;
    assert(sce_icc_ioctl(&nodes[2],SCE_ICC_CONFIGURATION_CPU_INFO,(char *)bytes,0,&td)==ENOTTY);
    ticks+=hz;
    assert(sce_icc_ioctl(&nodes[3],SCE_ICC_DEVICE_USB_STATE,(char *)bytes,0,&td)==ENOTTY);
    for (unsigned i=0;i<sizeof(commands)/sizeof(commands[0]);i++) {
        ticks+=hz;
        assert(sce_icc_ioctl(&nodes[0],commands[i],(char *)bytes,0,&td)==ENOTTY);
        assert(sce_icc_ioctl(&nodes[0],commands[i],(char *)bytes,0,&td)==ENOTTY);
        assert(!memcmp(bytes,saved,sizeof(bytes)));
    }
    assert(sce_icc_logged[0].count==15 && logs==18);
    ticks+=hz;
    pthread_t threads[8];
    for (int i=0;i<8;i++) assert(!pthread_create(&threads[i],NULL,race,NULL));
    for (int i=0;i<8;i++) assert(!pthread_join(threads[i],NULL));
    assert(sce_icc_logged[0].count==16 && logs==19);
    while (sce_unsupported(&td,"other","exhaust shared limiter")) {}
    int before=logs;
    for (unsigned i=0;i<4096;i++) assert(sce_icc_ioctl(&nodes[0],0x20005000+i,NULL,0,&td)==ENOTTY);
    assert(logs==before && !sce_icc_logged[0].saturated);
    ticks+=hz;
    assert(sce_icc_ioctl(&nodes[0],0x20006000,NULL,0,&td)==ENOTTY);
    assert(logs==before+1 && sce_icc_logged[0].saturated);
    assert(strstr(last_log,"further refusals"));
    for (unsigned i=0;i<4096;i++) assert(sce_icc_ioctl(&nodes[0],0x20007000+i,NULL,0,&td)==ENOTTY);
    assert(logs==before+1 && sce_icc_logged[0].count==16);
    /* A rate-limited first occurrence on another node remains retryable. */
    while (sce_unsupported(&td,"other","exhaust shared limiter")) {}
    before=logs;
    assert(sce_icc_ioctl(&nodes[1],0xc0029204,(char *)bytes,0,&td)==ENOTTY && logs==before);
    ticks+=hz;
    assert(sce_icc_ioctl(&nodes[1],0xc0029204,(char *)bytes,0,&td)==ENOTTY && logs==before+1);
    assert(strstr(last_log,"0xc0029204") && strstr(last_log,"size 2") && strstr(last_log,"ENOTTY"));
    assert(!memcmp(bytes,saved,sizeof(bytes)));
    struct uio uio={.uio_td=&td,.uio_resid=4};
    for (unsigned kind=0;kind<4;kind++) {
        assert(sce_icc_stream(&nodes[kind],&uio,0)==ENODEV && uio.uio_resid==4);
        assert(sce_icc_write(&nodes[kind],&uio,0)==ENOTTY);
        assert(sce_icc_mmap(&nodes[kind],NULL,0,NULL,0)==EINVAL);
        assert(sce_icc_ioctl(&nodes[kind],SCE_ICC_POWER_CAUSE,(char *)bytes,0,&native_td)==EPERM);
        assert(sce_icc_ioctl(&nodes[kind],0x200099ff,(char *)bytes,0,&prospero_td)==EPERM);
    }
    for (unsigned selector=2;selector<256;selector++) {
        uint8_t b[]={0x12,0xa5,selector,0x34};
        assert(sce_icc_ioctl(&nodes[1],SCE_ICC_CONFIGURATION_CPU_INFO,(char *)b+1,0,&td)==ENOTTY);
        assert(b[0]==0x12 && b[1]==0xa5 && b[2]==selector && b[3]==0x34);
    }
    /* Native exec or descriptor transfer must not bypass operations or release the hold. */
    before=logs;uio.uio_td=&native_td;curthread=&native_td;
    assert(sce_icc_stream(&nodes[0],&uio,0)==EPERM);
    assert(sce_icc_write(&nodes[0],&uio,0)==EPERM);
    assert(sce_icc_mmap(&nodes[0],NULL,0,NULL,0)==EPERM);
    assert(logs==before && !memcmp(bytes,saved,sizeof(bytes)) && sce_icc_busy());
    sce_exec_sysvec=NULL;assert(sce_icc_open(&nodes[0],0,0,&td)==EPERM);sce_exec_sysvec=&vector;
    handle.dtor(handle.data);assert(!sce_icc_busy());
    sce_icc_unload();assert(!mutexes);
    assert(!sce_icc_load());
    for (unsigned i=0;i<4;i++) assert(!sce_icc_logged[i].count && !sce_icc_logged[i].saturated);
    sce_icc_unload();
    puts("icc host: queries controls isolation lifetime rollback diagnostics PASS");return 0;
}
