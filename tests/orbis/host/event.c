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
/* kern_event reports registration failures with flags=EV_ERROR, data=errno,
 * preserving the input fflags. Exercise the production translation, attach
 * validation and copyout around that native-kqueue boundary. The guest tests
 * the actual syscall, including -12 while a user event is pending. */
static void retail_error(uint64_t ident, short filter, void *udata, int error) {
    struct sce_kevent s = { ident, filter, EV_ADD, 0, 0, udata }, out;
    struct kevent k;
    struct sce_kevent_args a = { &s, &out };
    assert(!sce_kevent_copyin(&a, &k, 1));
    if (filter == -30) {
        assert(k.filter == SHRT_MIN && error == EINVAL);
    } else {
        assert(k.filter == SCE_EVFILT_HOST);
        struct knote kn = { .kn_kevent = k };
        unsigned refs = state.refs, notes = state.events.n;
        assert(sce_filtops.f_attach(&kn) == error);
        assert(state.refs == refs && state.events.n == notes);
    }
    k.flags = EV_ERROR; k.data = error;
    assert(!sce_kevent_copyout(&a, &k, 1));
    assert(out.ident == ident && out.filter == filter && out.flags == EV_ERROR);
    assert(out.fflags == 0 && out.data == error && out.udata == udata);
}
static void retail(void) {
    /* s03_equeue_user.expected:29,33; s03_equeue_gpu.app.expected:7,9,11. */
    retail_error(3, -30, NULL, EINVAL);
    retail_error(0, SCE_EVFILT_DISPLAY, NULL, EBADF);
    retail_error(6ULL << 48, SCE_EVFILT_DISPLAY, (void *)0x16, EINVAL);
    retail_error(7ULL << 48, SCE_EVFILT_DISPLAY, (void *)0x17, EINVAL);
    retail_error(0x7fff000000000000ULL, SCE_EVFILT_DISPLAY, (void *)0x1f, EBADF);

    /* U4 -12 is distinct from translated filters, with no invented source. */
    struct sce_kevent s = { 3, -12, EV_ADD, 0, 0, NULL };
    struct knote idle = attach(&s);
    assert(!sce_filtops.f_attach(&idle));
    assert(!sce_filtops.f_event(&idle, 0));
    assert(sce_event_post(curproc, -12, 3, 1) == 0);
    assert(!sce_filtops.f_event(&idle, 0));
    s.ident = 1ULL << 56;
    struct kevent k;
    assert(!sce_kevent_in(&s, &k) && k.filter == SHRT_MIN);
    s.ident = 3;
    s.filter = SCE_EVFILT_GRAPHICS;
    assert(!sce_kevent_in(&s, &k) && k.ident != idle.kn_kevent.ident);
    sce_filtops.f_detach(&idle);

    /* .app G2 and G5: accepted and idle until a real/test producer posts. */
    const struct sce_kevent accepted[] = {
        { 0x40, SCE_EVFILT_GRAPHICS, EV_ADD, 0, 0x40, (void *)0x14 },
        { 0, SCE_EVFILT_GPU_EXCEPTION, EV_ADD, 0, 0, (void *)0x20 },
        { 0, SCE_EVFILT_CPUMODE, EV_ADD, 0, 0, (void *)0x23 },
    };
    for (unsigned i = 0; i < sizeof(accepted) / sizeof(accepted[0]); i++) {
        s = accepted[i];
        struct knote kn = attach(&s);
        assert(!sce_filtops.f_attach(&kn));
        assert(!sce_filtops.f_event(&kn, 0));
        sce_filtops.f_detach(&kn);
    }
    assert(!state.events.n && !state.refs);
    puts("event host: S03 retail U4 U5 G2 G3 G4 G5 PASS");
}

static void user_timers(void) {
    /* U2 passthrough and U3 timer namespace/units, through both copy paths.
     * Native kqueue firing/clearing and field values are guest assertions. */
    struct bintime bt = { 0, 0x4189374BC6A7EFULL };
    const struct sce_kevent changes[] = {
        { 7, EVFILT_USER, EV_ADD, 0, 0, NULL },
        { 8, EVFILT_USER, EV_ADD | EV_CLEAR, 0, 0, NULL },
        { 1, EVFILT_TIMER, EV_ADD, 0, 1, (void *)0x71 },
        { 1, SCE_EVFILT_HRTIMER, EV_ADD | 0x10, 0, (intptr_t)&bt, (void *)0x72 },
    };
    uint64_t timer_ident = 0;
    for (unsigned i = 0; i < sizeof(changes) / sizeof(changes[0]); i++) {
        const struct sce_kevent *s = &changes[i];
        struct sce_kevent out;
        struct sce_kevent_args a = { s, &out };
        struct kevent k;
        assert(!sce_kevent_copyin(&a, &k, 1));
        assert(k.flags == s->flags && k.udata == s->udata);
        if (s->filter == SCE_EVFILT_HRTIMER) {
            assert(k.filter == EVFILT_TIMER && k.ident != timer_ident);
            assert(k.fflags == NOTE_NSECONDS && k.data == 999999);
            k.fflags = 0; k.data = 1; /* native timer delivery */
        } else {
            assert(k.ident == s->ident && k.filter == s->filter);
            assert(k.fflags == s->fflags && k.data == s->data);
            if (s->filter == EVFILT_TIMER) timer_ident = k.ident;
        }
        assert(!sce_kevent_copyout(&a, &k, 1));
        assert(out.ident == s->ident && out.filter == s->filter);
        assert(out.flags == s->flags && out.fflags == 0 && out.udata == s->udata);
        assert(out.data == (s->filter == EVFILT_USER ? 0 : 1));
    }
    puts("event host: S03 user timer translation PASS");
}
int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "retail")) { retail(); return 0; }
    if (argc == 2 && !strcmp(argv[1], "user-timers")) { user_timers(); return 0; }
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
