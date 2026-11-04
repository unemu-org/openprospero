#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""ASan/UBSan fault injection of the real requester and exit adapter, without Sony code."""
from pathlib import Path
import os
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
MOCK = r'''
#include <stddef.h>
#include <stdint.h>
#define ORBIS_KERNEL_PRIO_FIFO_NORMAL 700
typedef struct { int priority; } OrbisUserServiceInitializeParams;
int sceKernelDebugOutText(int, const char *);
size_t sceKernelWrite(int, const void *, size_t);
int sceKernelOpen(const char *, int, unsigned);
size_t sceKernelRead(int, void *, size_t);
int sceKernelClose(int);
int sceSysmoduleLoadModuleInternal(uint32_t);
int sceSysmoduleGetModuleHandleInternal(uint32_t, int *);
int sceKernelDlsym(int, const char *, void **);
int sceKernelUsleep(unsigned);
int32_t sceKernelGetAppInfo(int64_t, void *);
int sceUserServiceInitialize(void *);
int sceUserServiceGetForegroundUser(int32_t *);
int sceUserServiceGetInitialUser(int32_t *);
'''
HARNESS = r'''
#include <assert.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define main kick_main
#include "main.c"
#define _exit kick_exit
#define _init kick_init
#define _fini kick_fini
#define __libc_start_main kick_start
#include "startup.c"
#undef main
#undef _exit

static int scenario, launched, initial, no_foreground, logs, wrote, closed, read_at;
static int system_loaded, user_loaded, got_handle, resolved;
static int action_at, queried, killed, stop_complete, sleeps, kill_succeeded;
static int pids_at, probe_complete, absent_complete, target_pids;
static jmp_buf finished;
static int status;
static char last[160];
static const char *cfg;
int sceKernelDebugOutText(int ch, const char *s) {
    assert(ch == 0 && strncmp(s,"LNCKICK ",8) == 0);
    assert(strlen(s)<sizeof(last)); strcpy(last,s); ++logs;
    if(strstr(s,"dev stop complete"))++stop_complete;
    if(strstr(s,"dev probe complete"))++probe_complete;
    if(strstr(s,"dev fallback target pid"))++target_pids;
    if(strstr(s,"dev wait-absent complete"))++absent_complete;
    if(strstr(s,"no foreground user"))++no_foreground;
    return 0;
}
size_t sceKernelWrite(int fd,const void *p,size_t n) {
    assert(fd==1 && n==strlen(last) && memcmp(p,last,n)==0); ++wrote; return n;
}
int sceKernelOpen(const char *p,int flags,unsigned mode) {
    assert(!flags && !mode);
    if(strcmp(p,"/lnc_kick/pids")==0)return scenario==58?(int)0x8002000d:5;
    if(strcmp(p,"/lnc_kick/action")==0) {
        if(scenario<24)return (int)0x80020002;
        if(scenario==33)return (int)0x8002000d;
        return 4;
    }
    assert(strcmp(p,"/lnc_kick/title_id")==0 && !flags && !mode);
    if (scenario==1) return (int)0x80020002;
    if (scenario==2) return (int)0x8002000d;
    return 3;
}
size_t sceKernelRead(int fd,void *p,size_t n) {
    if(fd==5) {
        assert(n==1);
        if(scenario==59)return (size_t)0x80020005;
        const char *list=scenario==51?"202X\n":scenario==52?"202":
            scenario==53?"2147483648\n":scenario==54?"0\n":"101\n202\n";
        if(!list[pids_at])return 0;
        *(char *)p=list[pids_at++];return 1;
    }
    if(fd==4) {
        if(scenario==34)return (size_t)0x80020005;
        const char *a=scenario==31?"bad\n":scenario==32?"launch\n":
            scenario==36?"stop\nXxxxx":scenario==37?"stop":
            scenario>=62?"absent\n":scenario>=46?"probe\n":"stop\n";
        size_t left=strlen(a)-(size_t)action_at;
        if(n>left)n=left;
        if(n>2)n=2;
        memcpy(p,a+action_at,n);action_at+=(int)n;return n;
    }
    assert(fd==3);
    if(scenario==4) return (size_t)0x80020005;
    size_t left=strlen(cfg)-(size_t)read_at;
    if(n>left)n=left;
    /* Force short reads, including the trailing newline. */
    if(n>2)n=2;
    memcpy(p,cfg+read_at,n);read_at+=(int)n;return n;
}
int sceKernelClose(int fd) {
    if(fd==5)return scenario==60?-1:0;
    if(fd==4)return scenario==35?-1:0;
    assert(fd==3);++closed;return scenario==17?-1:0;
}
int sceSysmoduleLoadModuleInternal(uint32_t id) {
    if(id==0x80000010U) {
        assert(!system_loaded && !got_handle && !resolved && !user_loaded);
        if(scenario==5)return (int)0x80020002;
        if(scenario==22)return 1;
        system_loaded=1;return 0;
    }
    assert(id==0x80000011U && system_loaded && got_handle && resolved && !user_loaded);
    if(scenario==20)return (int)0x805a1001;
    if(scenario==23)return 1;
    user_loaded=1;return 0;
}
int sceSysmoduleGetModuleHandleInternal(uint32_t id,int *p) {
    assert(id==0x80000010U && system_loaded && !got_handle && !resolved && *p==-1);
    if(scenario==18)return (int)0x805a1001;
    if(scenario==21)return 0; /* success without output must still fail closed */
    *p=scenario==19?-1:17;got_handle=1;return 0;
}
static int32_t launch(const char *t,const char *const *a,const struct launch_param *p) {
    assert(strcmp(t,scenario==1?"TMPS10070":"TMPS10071")==0 && !a);
    assert(p->size==24 && p->user_id==71);
    assert(p->app_attr==0 && p->enable_crash_report==1 && p->check_flag==0);
    ++launched; return scenario==10?(int32_t)0x8094000f:0x4001;
}
static int32_t get_id(const char *title) {
    assert(strcmp(title,"TMPS10071")==0 && system_loaded && !user_loaded);
    ++queried;
    if(scenario==56 || scenario==62 || (scenario==63 && queried==3) ||
       (scenario==68 && queried==31))return -1;
    if(scenario==57 || scenario==65)return (int32_t)0x80940001;
    if((scenario==55 || scenario==66) && queried>1)return 0x4002;
    if(scenario==26 || (scenario==41 && killed))return (int32_t)0x80940001;
    if(scenario==24 || (kill_succeeded && scenario!=28) || (scenario==40 && killed))return -1;
    if(scenario==43 && killed)return 0x4002;
    return 0x4001;
}
static int32_t kill_app(int32_t app) {
    assert(app==((scenario==43 && killed)?0x4002:0x4001));
    assert(queried==killed+1 && killed<5);++killed;
    if(scenario==39)return (int32_t)0x8094000f;
    if(scenario==45)return 1;
    if(scenario==27 || (scenario==38 && killed<3) ||
       (scenario==44 && killed<5) || (scenario>=40 && scenario<=43 && killed==1))
        return (int32_t)0x80aa0003;
    kill_succeeded=1;return 0;
}
int sceKernelUsleep(unsigned us) {
    if(scenario>=62) { assert(us==1000000 && sleeps<30); ++sleeps; return scenario==67?-1:0; }
    assert(us==1000000 && !kill_succeeded && killed==sleeps+1);++sleeps;
    return scenario==42?-1:0;
}
int32_t sceKernelGetAppInfo(int64_t pid,void *out) {
    assert(scenario>=46 && scenario<=61 && (pid==101 || pid==202));
    if(scenario==49 && pid==202)return (int32_t)0x80020003;
    if(scenario==50)return (int32_t)0x80020001;
    if(scenario==61 && pid==101)return (int32_t)0x80020016;
    memset(out,0,72);
    *(uint32_t *)out=scenario==47?0x4002:scenario==48 || pid==202?0x4001:0x4002;
    return 0;
}
static int32_t get_status(void *out) {
    uint32_t *words=out;
    words[0]=0x4001;words[1]=0;words[2]=5;
    return scenario==27?(int32_t)0x80940004:0;
}
int sceKernelDlsym(int handle,const char *name,void **p) {
    if((scenario>=24 && scenario<=30) || scenario>=38) {
        assert(system_loaded && got_handle && !user_loaded && handle==17);
        ++resolved;
        if(strcmp(name,"sceLncUtilGetAppStatus")==0) { *p=(void *)get_status;return 0; }
        if(strcmp(name,"sceLncUtilGetAppId")==0) {
            if(scenario==29)return -1;
            *p=(void *)get_id;return 0;
        }
        assert(strcmp(name,"sceLncUtilForceKillApp")==0);
        if(scenario==30)return -1;
        *p=(void *)kill_app;return 0;
    }
    assert(system_loaded && got_handle && !resolved && !user_loaded);
    assert(handle==17 && strcmp(name,"sceLncUtilLaunchApp")==0);
    if(scenario==6)return -1;
    *p=scenario==11?NULL:(void *)launch;resolved=1;return 0;
}
int sceUserServiceInitialize(void *p) {
    assert(user_loaded);
    assert(((OrbisUserServiceInitializeParams *)p)->priority==700);
    return scenario==7?-1:0;
}
int sceUserServiceGetForegroundUser(int32_t *u) {
    *u=(scenario==8||scenario==14||scenario==15||scenario==16)?-1:71;
    return scenario==8||scenario==15||scenario==16?-1:0;
}
int sceUserServiceGetInitialUser(int32_t *u) {
    ++initial;*u=scenario==16?-1:72;return scenario==15?-1:0;
}
_Noreturn void kick_exit(int code) {status=code;longjmp(finished,1);}
int main(int argc,char **argv) {
    assert(argc==2);scenario=atoi(argv[1]);cfg="TMPS10071\n";
    if(scenario==3)cfg="BAD!10071\n";
    if(scenario==9)cfg="TMPS10071\nX";
    if(scenario==12)cfg="TMPS10071";
    if(scenario==13)cfg="TMPS10";
    if(!setjmp(finished))kick_start(NULL,0,NULL,NULL,NULL,NULL);
    int expected=0;
    if(scenario==2||scenario==3||scenario==4||scenario==9||scenario==13||scenario==17)expected=2;
    if(scenario==5||scenario==6||scenario==11||scenario==18||scenario==19||scenario==21||scenario==22)expected=3;
    if(scenario==7||scenario==8||scenario==14||scenario==15||scenario==16||scenario==20||scenario==23)expected=4;
    if(scenario==10)expected=5;
    if(scenario>=26 && scenario<=30)expected=6;
    if(scenario==31 || (scenario>=33 && scenario<=37))expected=2;
    if(scenario==39 || scenario==41 || scenario==42 || scenario==45)expected=6;
    if(scenario>=46 && !(scenario==46 || scenario==56 || scenario==61 ||
       scenario==62 || scenario==63 || scenario==68))expected=6;
    assert(status==expected);
    assert(launched==((expected==0 && !(scenario>=24 && scenario<=30) && scenario<38)||scenario==10));
    if(scenario==24)assert(queried==1 && killed==0);
    if(scenario==25)assert(queried==2 && killed==1);
    if(scenario==27)assert(queried==5 && killed==5 && sleeps==4);
    if(scenario==28)assert(queried==2 && killed==1);
    if(scenario==38)assert(queried==4 && killed==3 && sleeps==2);
    if(scenario==39 || scenario==45)assert(queried==1 && killed==1 && sleeps==0);
    if(scenario==40)assert(queried==3 && killed==1 && sleeps==1);
    if(scenario==41)assert(queried==2 && killed==1 && sleeps==1);
    if(scenario==42)assert(queried==1 && killed==1 && sleeps==1);
    if(scenario==43)assert(queried==3 && killed==2 && sleeps==1);
    if(scenario==44)assert(queried==6 && killed==5 && sleeps==4);
    assert(stop_complete==(scenario==24||scenario==25||scenario==38||scenario==40||scenario==43||scenario==44));
    assert(probe_complete==(scenario==46 || scenario==61));
    assert(target_pids==probe_complete);
    assert(absent_complete==(scenario==62 || scenario==63 || scenario==68));
    if(scenario>=46)assert(!killed && !launched && !user_loaded);
    if(scenario==64 || scenario==68)assert(sleeps==30 && queried==31);
    assert(initial==0);
    assert(no_foreground==(scenario==8||scenario==14||scenario==15||scenario==16));
    assert(logs==wrote && logs>0);
    assert(strstr(last,"exit status")!=NULL);
    if(scenario!=1&&scenario!=2)assert(closed==1);
    puts("LNCKICK host scenario passed");return 0;
}
'''


def main():
    with tempfile.TemporaryDirectory(prefix='lnc-kick-test-') as tmp:
        root = Path(tmp)
        (root / 'orbis').mkdir()
        for name in ('UserService.h', 'libkernel.h'):
            (root / 'orbis' / name).write_text('/* host double */\n')
        (root / 'mock.h').write_text(MOCK)
        (root / 'harness.c').write_text(HARNESS)
        subprocess.run([os.environ.get('CC', 'clang'), '-std=c11', '-O1', '-g',
                        '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                        '-include', str(root / 'mock.h'), '-I', str(root), '-I', str(HERE),
                        str(root / 'harness.c'), '-o', str(root / 'test')], check=True)
        for scenario in range(69):
            subprocess.run([str(root / 'test'), str(scenario)], check=True)


if __name__ == '__main__':
    main()
