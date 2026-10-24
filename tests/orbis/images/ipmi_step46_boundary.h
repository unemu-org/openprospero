/* Uncaptured operations retain ENOSYS after the C46 seq 1–87 replay. */
static void step46_boundary(int kid,void *object,int handle,int session)
{
    static const unsigned client_ops[]={0x492,0x251};
    static const unsigned session_ops[]={0x255,0x456,0x457};
    const unsigned *ops=session ? session_ops : client_ops;
    unsigned count=session ? sizeof(session_ops)/sizeof(*ops) : sizeof(client_ops)/sizeof(*ops);
    unsigned char data[64],before[64];
    u64 actual=0xabcdef0123456789UL,bits=actual;
    unsigned timeout=200000;
    fill(data,0xa5,sizeof(data));fill(before,0xa5,sizeof(before));
    for(unsigned n=0;n<count;n++) {
        unsigned op=ops[n];int result=SENTINEL;
        u64 args[5]={0,PTR(data),PTR(&actual),8,PTR(&timeout)};
        u64 size=32;
        if(op==0x490 || op==0x491) {
            args[1]=3;args[2]=0x22;args[3]=PTR(&bits);
            if(op==0x490)size=40;
        } else if(op==0x492) {
            args[1]=3;args[2]=PTR(&bits);size=24;
        } else if(op==0x493) { args[1]=3;size=16;
        } else if(op==0x253 || op==0x254) {
            args[2]=8;args[3]=PTR(&timeout);size=op==0x253 ? 32 : 24;
        } else if(op==0x255) { size=4;
        } else if(op==0x251 || op==0x456)size=40;
        check(call(op,kid,args,size,&result)==ENOSYS && result==SENTINEL &&
            actual==0xabcdef0123456789UL && bits==actual && timeout==200000 &&
            equal(data,before,sizeof(data)),"ipmi step46 raw unresolved preserves outputs");
    }
    (void)object;(void)handle;
}
