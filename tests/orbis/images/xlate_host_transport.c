/* SPDX-License-Identifier: BSD-2-Clause
 * Own negative CTL calls. Link into R's native test runner only. Guest417 is
 * never used as a host return, and no host context is fabricated from XI.
 */
#include "xlate_host_transport.h"
static int registration(const struct m3_host_driver *d, uint64_t version,
    uint64_t size)
{
    const uint64_t args[]={version,(uint64_t)d->start,size,(uint64_t)d->scratch};
    return d->ctl(XI_CTL_REGISTER_PROCESS,args);
}
int m3_host_registration_cases(const struct m3_host_driver *d,
    const struct xi_registration *valid)
{
    struct xi_registration original=*valid;
    int fails=0,ok;
#define CHECK(name, expr) do { ok=(expr); d->result(name,ok); fails+=!ok; } while(0)
    *d->scratch=original;
    CHECK("registration-version",registration(d,XI_VERSION-1,sizeof(*d->start))==22);
    CHECK("registration-version-wide",registration(d,(1ULL<<32)|XI_VERSION,sizeof(*d->start))==22);
    CHECK("registration-start-size",registration(d,XI_VERSION,sizeof(*d->start)-1)==22);
    d->scratch->xr_version=XI_VERSION-1;
    CHECK("registration-descriptor-version",registration(d,XI_VERSION,sizeof(*d->start))==22);
    *d->scratch=original; d->scratch->xr_size--;
    CHECK("registration-size",registration(d,XI_VERSION,sizeof(*d->start))==22);
    *d->scratch=original; d->scratch->xr_ctx++;
    CHECK("registration-alignment",registration(d,XI_VERSION,sizeof(*d->start))==22);
    *d->scratch=original; d->scratch->xr_slot=original.xr_ctx;
    CHECK("registration-overlap",registration(d,XI_VERSION,sizeof(*d->start))==22);
    *d->scratch=original; d->scratch->xr_reserved[7]=1;
    CHECK("registration-reserved",registration(d,XI_VERSION,sizeof(*d->start))==22);
    *d->scratch=original; d->scratch->xr_host_stack_size--;
    CHECK("registration-stack-size",registration(d,XI_VERSION,sizeof(*d->start))==22);
    *d->scratch=original; d->scratch->xr_slot_size--;
    CHECK("registration-slot-size",registration(d,XI_VERSION,sizeof(*d->start))==22);
    *d->scratch=original;
    CHECK("registration-positive",registration(d,XI_VERSION,sizeof(*d->start))==0);
    return fails;
}
int m3_host_active_token_cases(const struct m3_host_driver *d,
    const struct xi_host_event *event)
{
    int fails=0,ok;
    if(!event->xh_token || event->xh_size!=sizeof(*event) || event->xh_version!=XI_VERSION) {
        d->result("token-precondition",0); return 1;
    }
    uint64_t args[]={0,event->xh_host_context,0,0};
    CHECK("token-zero",d->ctl(XI_CTL_HOST_SIGRETURN,args)==22);
    args[0]=event->xh_token^1; /* Different, possibly zero, always invalid. */
    CHECK("token-wrong",d->ctl(XI_CTL_HOST_SIGRETURN,args)==22);
    args[0]=event->xh_token; args[1]=event->xh_host_context+8;
    CHECK("context-not-current",d->ctl(XI_CTL_HOST_SIGRETURN,args)==22);
    args[1]=0;
    CHECK("context-outside-stack",d->ctl(XI_CTL_HOST_SIGRETURN,args)==22);
    return fails;
}
int m3_host_replayed_token_case(const struct m3_host_driver *d,
    uint64_t token, uint64_t context)
{
    const uint64_t args[]={token,context,0,0};
    int ok=token && context && d->ctl(XI_CTL_HOST_SIGRETURN,args)==22;
    d->result("token-replayed",ok); return !ok;
}
#undef CHECK
