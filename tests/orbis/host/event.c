static void knote_post(struct knlist *l, long hint) {
    for (unsigned i = 0; i < l->n; i++) sce_filtops.f_event(l->notes[i], hint);
}
static struct knote attach(struct sce_kevent *s) {
    struct kevent k;
    assert(sce_kevent_in(s, &k) == 0);
    assert(k.filter == SCE_EVFILT_HOST && k.ext[1] == s->ident);
    /* kern_event saves these inputs and zeros the returned fields. */
    struct knote kn = { .kn_kevent = k, .kn_sdata = k.data, .kn_sfflags = k.fflags };
    kn.kn_data = kn.kn_fflags = 0;
    return kn;
}
int main(void) {
    struct sce_kevent s = { 1, SCE_EVFILT_19, EV_ADD, 0, 16, (void *)123 };
    struct kevent k, delivered;
    struct knote kn = attach(&s);
    assert(!sce_filtops.f_isfd && !sce_filtops.f_attach(&kn));
    assert(kn.kn_sdata == 16 && kn.kn_sfflags == 0);
    assert(kn.kn_flags & EV_CLEAR);
    for (int i = 0; i < 100; i++) assert(!sce_filtops.f_event(&kn, 0));
    s.filter = SCE_EVFILT_DISPLAY;
    assert(!sce_kevent_in(&s, &k) && k.ident != kn.kn_kevent.ident);
    struct knote other = attach(&s);
    assert(!sce_filtops.f_attach(&other));
    const int64_t payload = (7LL << 49) | (1LL << 48) | 16;
    assert(sce_event_post(curproc, SCE_EVFILT_19, 2, payload) == 0);
    assert(sce_event_post(curproc, SCE_EVFILT_19, 1, payload) == 1);
    assert(sce_filtops.f_event(&kn, 0) && !sce_filtops.f_event(&other, 0));
    k = kn.kn_kevent; k.data = 16;
    sce_filtops.f_touch(&kn, &k, EVENT_REGISTER);
    assert(sce_filtops.f_event(&kn, 0)); /* update must not discard a queued post */
    sce_filtops.f_touch(&kn, &delivered, EVENT_PROCESS);
    assert(delivered.data == payload && delivered.fflags == 0 && delivered.udata == (void *)123);
    assert((short)delivered.ext[0] == SCE_EVFILT_19 && delivered.ext[1] == 1);
    assert(!sce_filtops.f_event(&kn, 0) && kn.kn_data == 0);
    /* Disable/enable/delete are kqueue operations, exercised by the guest. */
    curproc->p_sysent = NULL;
    assert(sce_event_post(curproc, SCE_EVFILT_19, 1, payload) == 0);
    struct knote native = attach(&s);
    assert(sce_filtops.f_attach(&native) == EINVAL);
    curproc->p_sysent = sce_exec_sysvec;
    sce_filtops.f_detach(&kn);
    assert(sce_event_post(curproc, SCE_EVFILT_19, 1, payload) == 0);
    /* Asynchronous DCE uses the retained table, with a saturated count;
     * ordinary sce_event_post retains its byte-for-byte payload contract. */
    for (int i=0; i<20; i++)
        assert(sce_event_post_table(&state,SCE_EVFILT_DISPLAY,1,((uint64_t)-7<<16)|0x1000)==1);
    sce_filtops.f_touch(&other,&delivered,EVENT_PROCESS);
    assert((uint64_t)delivered.data==((uint64_t)-7<<16|0xf000));
    assert(delivered.udata==(void *)123 && !other.kn_hookid);
    assert(sce_event_post_table(&state,SCE_EVFILT_DISPLAY,1,(42LL<<16)|0x1000)==1);
    sce_filtops.f_touch(&other,&delivered,EVENT_PROCESS);
    assert(delivered.data==((42LL<<16)|0x1000));
    sce_filtops.f_detach(&other);
    assert(!state.events.n);
    s.filter = SCE_EVFILT_19; s.ident = 1ULL << 56;
    assert(!sce_kevent_in(&s, &k) && k.filter == SHRT_MIN);
    s.ident = 1; s.filter = -18;
    assert(!sce_kevent_in(&s, &k) && k.filter == SHRT_MIN);
    assert(sce_event_post(curproc, -18, 1, payload) == 0);
    puts("event host: subscription payload isolation clear detach PASS");
}
