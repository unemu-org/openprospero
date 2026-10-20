/* Native parent only: fork is deliberately unavailable in the Orbis ABI. */
#include "sce_test.h"
static int fails;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
static int pipes[2][2][2];
static void closefd(int fd) { int f; sc6(6, fd, 0, 0, 0, 0, 0, &f); }
static int byte(int fd, int write)
{
    int f; char b='G';
    i64 r = sc6(write ? 4 : 3, fd, (i64)&b, 1, 0, 0, 0, &f);
    return !f && r==1;
}
int main(long *ap)
{
    int f, status, ok=1;
    i64 pid[2], r;
    (void)ap;
    for (int i=0; i<2; i++)
        for (int j=0; j<2; j++) {
            sc6(542, (i64)pipes[i][j], 0, 0, 0, 0, 0, &f);
            if (f) return 1;
        }
    for (int i=0; i<2; i++) {
        pid[i]=sc6(2, 0, 0, 0, 0, 0, 0, &f);
        if (f) return 1;
        if (pid[i]==0) {
            sc6(90, pipes[i][0][0], 0, 0, 0, 0, 0, &f);
            if (f) sys_exit(1);
            sc6(90, pipes[i][1][1], 1, 0, 0, 0, 0, &f);
            if (f) sys_exit(1);
            for (int a=0; a<2; a++) for(int b=0; b<2; b++)
                for (int c=0; c<2; c++) closefd(pipes[a][b][c]);
            char mode[] = "iA"; mode[1]+=i;
            char *args[] = {"./dmem", mode, 0}, *env[] = {0};
            sc6(59, (i64)args[0], (i64)args, (i64)env, 0, 0, 0, &f);
            sys_exit(1);
        }
    }
    for (int i=0; i<2; i++) { closefd(pipes[i][0][0]); closefd(pipes[i][1][1]); }
    for (int round=0; round<2; round++) {
        for (int i=0; i<2; i++) ok = byte(pipes[i][1][0], 0) && ok;
        for (int i=0; i<2; i++) ok = byte(pipes[i][0][1], 1) && ok;
    }
    for (int i=0; i<2; i++) {
        r=sc6(7, pid[i], (i64)&status, 0, 0, 0, 0, &f);
        ok = ok && !f && r==pid[i] && status==0;
    }
    check(ok, "two Orbis processes have isolated direct pools and live bytes");
    return fails;
}
