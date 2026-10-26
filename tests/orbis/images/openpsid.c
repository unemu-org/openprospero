/* Own buffers only. Never print a synthetic or real identifier. */
#include "freebsd_test.h"
int main(void)
{
    const char names[2][32]={"machdep.openpsid_for_sys","machdep.openpsid"};
    unsigned char baseline[16]={0},buf[32];
    const u64 capacities[]={0,1,15,16,17,32};
    int meta[2]={0,3},oid[2],bad[3]={7,1075,0};
    u64 len; int ok=1;
    for(int which=0;which<2;which++) {
        len=sizeof(oid);
        ok &= success(C(202,meta,2,oid,&len,names[which],slen(names[which]))) &&
              len==8 && oid[0]==7 && oid[1]==1075+which;
        len=99;
        ok &= success(C(202,oid,2,0,&len,0,0)) && len==16;
        for(unsigned test=0;test<sizeof(capacities)/sizeof(capacities[0]);test++) {
            for(unsigned i=0;i<32;i++)buf[i]=0xa5;
            len=capacities[test];
            i64 rc=C(202,oid,2,buf,&len,0,0);
            if(capacities[test]<16) {
                ok &= error(rc,12) && len==capacities[test];
                for(unsigned i=0;i<32;i++)ok &= buf[i]==0xa5;
            } else {
                ok &= success(rc) && len==16;
                for(unsigned i=16;i<32;i++)ok &= buf[i]==0xa5;
                if(which==0 && test==3)
                    for(unsigned i=0;i<16;i++)baseline[i]=buf[i];
                else ok &= same(baseline,buf,16); /* ASSUMED same-name policy */
            }
        }
        check(ok,"OpenPSID measured OID, size and atomic short-buffer semantics");
        len=32;
        ok = error(C(202,oid,2,buf,&len,1,16),1) && len==32;
        ok &= error(C(202,oid,2,buf,&len,1,0),1);
        ok &= error(C(202,oid,2,buf,&len,0,16),1);
        ok &= error(C(202,bad,3,buf,&len,0,0),22);
        ok &= error(C(202,bad,3,buf,&len,1,16),1);
        len=16;
        ok &= error(C(202,oid,2,1,&len,0,0),14) && len==16;
        check(ok,"OpenPSID writes and malformed OIDs refuse without native dispatch");
    }
    return failures;
}
