/* Diagnostics shared by the independent trophy loader fixtures. */
#ifndef TROPHY_DIAG_H
#define TROPHY_DIAG_H
#include "freebsd_test.h"

static void number(i64 value)
{
    char digits[24]; unsigned n=sizeof(digits)-1;
    u64 magnitude=value<0 ? -(u64)value : (u64)value;
    digits[n]=0;
    do { digits[--n]='0'+magnitude%10; magnitude/=10; } while (magnitude);
    if (value<0) digits[--n]='-';
    out(digits+n);
}
static int fail(const char *step,const char *call,i64 rc,int err)
{
    out("FAIL "); out(step); out(": "); out(call);
    out(" rc="); number(rc); out(" errno="); number(err); out("\n");
    failures=1;
    return 1;
}
static int require_ok(const char *step,const char *call,i64 rc)
{
    if (success(rc)) return 1;
    fail(step,call,rc,failed ? (int)rc : 0);
    return 0;
}
#endif
