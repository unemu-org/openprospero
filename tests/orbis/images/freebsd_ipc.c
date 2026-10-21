/* op-gf6.21: real lifecycles through the sem/mqueuefs module-backed entries.
 * Notification remains unavailable pending a restricted Orbis adapter. */
#include "freebsd_test.h"
struct attr9 { i64 flags, maxmsg, msgsize, curmsgs, reserved[4]; };
struct event9 { int notify, signo; u64 value; i64 spare[8]; };
_Static_assert(sizeof(struct attr9)==64,"mq_attr");
_Static_assert(sizeof(struct event9)==80,"sigevent");
int main(long *ap)
{
    (void)ap;
    i64 id=-1, named=-1; int value=-1, ok;
    struct fb_time past={0};
    check(success(S(404,&id,1,0)) && id>=3 && error(S(404,1,1,0),14),
          "404 ksem_init creates an unnamed semaphore and rejects a bad output pointer");
    if (id<3) return 1;
    check(success(S(407,id,&value,0)) && value==1 && error(S(407,id,1,0),14),
          "407 ksem_getvalue reads the initial count");
    check(success(S(402,id,0,0)) && success(S(407,id,&value,0)) && value==0
          && error(S(402,-1,0,0),22), "402 ksem_wait consumes an available token");
    check(error(S(403,id,0,0),35) && error(S(403,-1,0,0),22),
          "403 ksem_trywait returns EAGAIN for an empty semaphore");
    check(success(S(401,id,0,0)) && success(S(407,id,&value,0)) && value==1
          && error(S(401,-1,0,0),22), "401 ksem_post increments the semaphore count");
    ok=success(S(441,id,&past,0)); /* Available tokens ignore the past deadline. */
    check(ok && error(S(441,id,&past,0),60) && error(S(441,-1,&past,0),22),
          "441 ksem_timedwait consumes a token then times out at an old absolute deadline");
    check(success(S(408,id,0,0)) && error(S(408,id,0,0),22), "408 ksem_destroy removes the unnamed semaphore");
    check(success(C(405,&named,"/op-gf6.21-sem",0xa00,0600,1,0)) && named>=3
          && error(C(405,1,"/op-gf6.21-sem",0,0600,1,0),14),
          "405 ksem_open uses the old id pointer first argument order");
    if (named>=3) {
        check(success(S(406,"/op-gf6.21-sem",0,0)) && error(S(406,"/op-gf6.21-sem",0,0),2),
              "406 ksem_unlink removes the named semaphore");
        check(success(S(400,named,0,0)) && error(S(400,named,0,0),22), "400 ksem_close closes a named semaphore descriptor");
    }
    struct attr9 attr={.maxmsg=2,.msgsize=16}, observed={0}, change={.flags=4};
    i64 mq=C(457,"/op-gf6.21-mq",0xa02,0600,&attr,0,0);
    check(success(mq) && mq>=3 && error(C(457,1,2,0600,&attr,0,0),14),
          "457 kmq_open creates a queue with old mq_attr limits");
    if (mq<3) return 1;
    ok=success(S(458,mq,&change,0)) && success(S(458,mq,0,&observed));
    check(ok && (observed.flags&4) && observed.maxmsg==2 && observed.msgsize==16 && observed.curmsgs==0
          && error(S(458,-1,0,&observed),9), "458 kmq_setattr round trips old nonblocking attributes");
    struct event9 event={0}; /* SIGEV_NONE */
    check(error(S(461,mq,&event,0),78) && error(S(461,mq,0,0),78),
          "461 kmq_notify stays unavailable for all notification modes");
    check(success(C(460,mq,"queue",5,7,&past,0)) && error(C(460,-1,"q",1,0,&past,0),9),
          "460 kmq_timedsend enqueues bytes with the old priority and deadline");
    char buf[16]={0}; unsigned int priority=0;
    check(C(459,mq,buf,sizeof(buf),&priority,&past,0)==5 && !failed && same(buf,"queue",5) && priority==7
          && error(C(459,mq,buf,sizeof(buf),&priority,&past,0),35),
          "459 kmq_timedreceive returns bytes and priority then EAGAIN in nonblocking mode");
    check(success(S(462,"/op-gf6.21-mq",0,0)) && error(S(462,"/op-gf6.21-mq",0,0),2),
          "462 kmq_unlink removes the queue name");
    close_fd(mq);
    return failures;
}
