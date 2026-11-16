/* ASSUMED native descriptor contract; gate HDA uses a silent audiodev. */
#include "freebsd_test.h"
int main(void)
{
    (void)same;(void)error;
    i64 fd=S(5,"/dev/aout0",1,0);
    check(success(fd),"Audio native sink open succeeds");
    if (failures) return 1;
    int format=0x10,rate=48000,channels=2;
    check(success(S(54,fd,0xc0045005,&format)) && format==0x10,
        "Audio OSS selects S16 LE PCM");
    check(success(S(54,fd,0xc0045002,&rate)) && rate==48000,
        "Audio OSS selects 48000 Hz");
    check(success(S(54,fd,0xc0045006,&channels)) && channels==2,
        "Audio OSS selects stereo");
    i64 flags=S(92,fd,3,0); /* F_GETFL; O_WRONLY, without O_NONBLOCK. */
    check(success(flags) && (flags&7)==1,"Audio sink descriptor is blocking write only");
    if (failures) { close_fd(fd); return 1; }
    static short pcm[8192]; /* Authored stereo S16 silence, no original audio. */
    i64 written=S(4,fd,pcm,sizeof(pcm));
    check(success(written) && written==sizeof(pcm),"Audio blocking PCM write returns full length");
    i64 dir=S(5,"/dev",0,0);
    i64 second=C(499,dir,"aout0",1,0,0,0);
    check(success(second),"Audio relative openat resolves native sink");
    close_fd(second);close_fd(dir);
    check(success(S(90,fd,30,0)),"Audio dup2 succeeds");
    close_fd(fd);
    int block=0;
    check(success(S(54,30,0x40045004,&block)) && block>0,"Audio OSS ioctl after original close succeeds");
    i64 child=S(2,0,0,0);
    int forked=success(child);
    if (forked && child==0) {
        block=0;
        check(success(S(54,30,0x40045004,&block)) && block>0,"Audio fork inherits native descriptor");
        return failures;
    }
    /* Reap the child before the parent writes: a check line takes three
     * write(2) calls, and the child's line once landed inside the parent's
     * (MEASURED, check 20261116-122443: "Audio fork succeedsok   Audio fork
     * inherits native descriptor"). */
    int status=-1;
    i64 reaped=forked ? C(7,child,&status,0,0,0,0) : -1;
    int reaped_ok=forked && success(reaped) && reaped==child;
    check(forked,"Audio fork succeeds");
    if (failures) return 1;
    check(reaped_ok && status==0,"Audio child closes without releasing parent sink");
    const char *argv[]={"/root/orbis/audio_sink_native",0};
    S(59,argv[0],argv,0);
    out("FAIL Audio native exec returned\n");
    return 1;
}
