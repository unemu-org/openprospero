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

static int scenario, launched, initial, logs, wrote, closed, read_at;
static int system_loaded, user_loaded, got_handle, resolved;
static jmp_buf finished;
static int status;
static char last[160];
static const char *cfg;
int sceKernelDebugOutText(int ch, const char *s) {
    assert(ch == 0 && strncmp(s,"LNCKICK ",8) == 0);
    assert(strlen(s)<sizeof(last)); strcpy(last,s); ++logs; return 0;
}
size_t sceKernelWrite(int fd,const void *p,size_t n) {
    assert(fd==1 && n==strlen(last) && memcmp(p,last,n)==0); ++wrote; return n;
}
int sceKernelOpen(const char *p,int flags,unsigned mode) {
    assert(strcmp(p,"/lnc_kick/title_id")==0 && !flags && !mode);
    if (scenario==1) return (int)0x80020002;
    if (scenario==2) return (int)0x8002000d;
    return 3;
}
size_t sceKernelRead(int fd,void *p,size_t n) {
    assert(fd==3);
    if(scenario==4) return (size_t)0x80020005;
    size_t left=strlen(cfg)-(size_t)read_at;
    if(n>left)n=left;
    /* Force short reads, including the trailing newline. */
    if(n>2)n=2;
    memcpy(p,cfg+read_at,n);read_at+=(int)n;return n;
}
int sceKernelClose(int fd) {assert(fd==3);++closed;return scenario==17?-1:0;}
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
    assert(p->size==24 && p->user_id==((scenario==8||scenario==14)?72:71));
    assert(p->app_attr==0 && p->enable_crash_report==1 && p->check_flag==0);
    ++launched; return scenario==10?(int32_t)0x8094000f:0x4001;
}
int sceKernelDlsym(int handle,const char *name,void **p) {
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
    if(scenario==7||scenario==15||scenario==16||scenario==20||scenario==23)expected=4;
    if(scenario==10)expected=5;
    assert(status==expected);
    assert(launched==(expected==0||scenario==10));
    assert(initial==(scenario==8||scenario==14||scenario==15||scenario==16));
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
        for scenario in range(24):
            subprocess.run([str(root / 'test'), str(scenario)], check=True)


if __name__ == '__main__':
    main()
