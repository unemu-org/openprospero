/* Optional focused original-library client, built with build_ipmi_public.
 * Requires only original audiod + its UMD socket peer, not SysCore or S24.
 * No encoded sounds, PCM samples or fabricated service replies are submitted. */
#include "freebsd_test.h"
extern int sceKernelLoadStartModule(const char *,u64,const void *,unsigned,void *,int *);
static void hex(unsigned n) {
    char b[9];for(unsigned i=0;i<8;i++)b[i]="0123456789abcdef"[(n>>(28-4*i))&15];b[8]=0;out(b);
}
static void *symbol(int handle,const char *name) {
    void *p=0;i64 rc=S(591,handle,name,&p);
    if(!success(rc) || !p) {out("FAIL ajm_audio missing export ");out(name);out("\n");S(1,91,0,0);}
    return p;
}
static int load(const char *path) {
    int result=-1;int handle=sceKernelLoadStartModule(path,0,0,0,0,&result);
    out("ajm_audio load ");out(path);out(" handle=");hex(handle);out(" result=");hex(result);out("\n");
    if(handle<0) S(1,92,0,0);
    return handle;
}
int main(int argc,char **argv) {
    (void)argc;(void)argv;(void)same;(void)error;
    int sysmodule=load("/system/common/lib/libSceSysmodule.sprx");
    int (*internal)(unsigned)=symbol(sysmodule,"sceSysmoduleLoadModuleInternal");
    check(internal(0x80000001)>=0,"ajm_audio original AudioOut module loaded");
    int audio=load("/system/common/lib/libSceAudioOut.sprx");
    int decoder=load("/system/common/lib/libSceAudiodec.sprx");
    int (*decoder_init)(unsigned)=symbol(decoder,"sceAudiodecInitLibrary");
    int (*decoder_term)(unsigned)=symbol(decoder,"sceAudiodecTermLibrary");
    int (*audio_init)(void)=symbol(audio,"sceAudioOutInit");
    int (*open_port)(int,int,int,unsigned,unsigned,unsigned)=symbol(audio,"sceAudioOutOpen");
    int (*close_port)(int)=symbol(audio,"sceAudioOutClose");
    int rc;
    if(argc==1) {
    check(decoder_init(1)==0 && decoder_init(2)==0,"ajm_audio PSM original decoder registrations succeed");
    rc=audio_init();out("ajm_audio AudioOutInit=");hex(rc);out("\n");
    check(rc==0,"ajm_audio PSM original AudioOutInit succeeds");
    if(failures) return failures;
    int ports[2];
    ports[0]=open_port(255,0,0,256,48000,0x10004);
    out("ajm_audio normal port=");hex(ports[0]);out("\n");
    check(ports[0]>=0,"ajm_audio PSM restricted stereo port opens without crashing audiod");
    if(ports[0]>=0) {
        ports[1]=open_port(255,1,0,256,48000,0x10005);
        out("ajm_audio secondary port=");hex(ports[1]);out("\n");
        check(ports[1]>=0,"ajm_audio PSM secondary eight-channel port opens");
        if(ports[1]>=0) check(close_port(ports[1])==0,"ajm_audio original secondary close");
        check(close_port(ports[0])==0,"ajm_audio original normal close");
    }
    check(decoder_term(2)==0 && decoder_term(1)==0,"ajm_audio original decoder registrations released");
    }
    /* Optional 11.00 userspace-only function probe. Resolve a real exported
     * function to obtain the ASLR base; never patch Sony code or its state. */
    if(argc>1) {
        int psm=load("/system/common/lib/libScePsm.sprx");
        u64 base=(u64)symbol(psm,"_ZN3sce3pss5orbis9framework12PsmFramework20RegisterInternalCallEPKNS2_12PsmCallEntryE")-0xc2250;
        int (*restricted)(int,int)=(void *)(base+0x1bc10);
        int (*sound_init)(void)=(void *)(base+0x24fe0);
        check(restricted(1,1)==0,"ajm_audio original PSM restricted option set");
        rc=sound_init();out("ajm_audio scePssSoundPlayerInitialize=");hex(rc);out("\n");
        check(rc==0,"ajm_audio original PSM sound initializer succeeds");
        /* Exit without a drain: original AudioOut's null-output flush waits
         * for unavailable hardware timing. Port close is exercised above. */
    }
    int mbus=load("/system/common/lib/libSceMbus.sprx");
    int (*mbus_term)(void)=symbol(mbus,"sceMbusTerm");
    check(mbus_term()==0,"ajm_audio original MbusTerm succeeds");
    return failures;
}
