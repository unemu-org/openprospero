static struct cdev *lookup(const char *name)
{
    struct cdev *dev = NULL;
    char buffer[64];
    assert(strlen(name) < sizeof(buffer));
    strcpy(buffer, name);
    sce_audio_clone(NULL, thread.td_ucred, buffer, (int)strlen(buffer), &dev);
    return dev;
}

int main(void)
{
    fail_register = true;
    assert(sce_audio_load() == ENOMEM);
    sce_audio_unload();
    assert(deregistered == 0);
    fail_register = false;
    assert(sce_audio_load() == 0 && registered == 2);
    const char *unmapped[] = {"aout", "aout1", "aout2", "aout3", "aout255",
        "aout00", "aout0x", "aout0/", "nested/aout0", "dsp", "dmem0", "ajm", "av_control"};
    for (unsigned i = 0; i < sizeof(unmapped)/sizeof(unmapped[0]); i++)
        assert(lookup(unmapped[i]) == NULL);
    assert(invokes == 0 && logs == 0);
    /* No sound: stable error at devfs lookup and a single diagnostic per image. */
    assert(lookup("aout0") == NULL && logs == 1);
    assert(lookup("aout0") == NULL && logs == 1);
    present = true;
    assert(lookup("aout0") == &dsp && dsp.refs == 1);
    dsp.refs--; /* devfs_lookupx consumes the reference, no personality private state. */
    struct cdev *existing = &dsp;
    char name[] = "aout0";
    sce_audio_clone(NULL, &sony_cred, name, 5, &existing);
    assert(existing == &dsp && dsp.refs == 0);
    sce_audio_clone(NULL, &other_cred, name, 5, &existing);
    assert(existing == &dsp);
    unsigned before = invokes;
    /* Native exec cannot reuse a cached global aout alias: none is published. */
    sony.p_sysent = &native_vector;
    assert(lookup("aout0") == NULL);
    sony.p_sysent = &vector;
    thread.td_ucred = &other_cred;
    assert(lookup("aout0") == NULL);
    thread.td_ucred = &host_cred;
    assert(lookup("aout0") == NULL);
    thread.td_ucred = &sony_cred;
    existing = NULL;
    sce_audio_clone(NULL, &other_cred, name, 5, &existing);
    assert(existing == NULL && invokes == before);
    sce_exec_sysvec = NULL;
    assert(lookup("aout0") == NULL && invokes == before);
    sce_exec_sysvec = &vector;
    /* Native validation errors and all standard/altered OSS identities stay quiet. */
    const uint32_t standard[] = {0xc004500a,0x40045004,0xc0045005,0xc0045002,
        0xc0045006,0xc048501c,0x8004501d,0x20005000,0x4010500c,0xc008505c,0x80045062};
    for (unsigned i = 0; i < sizeof(standard)/sizeof(standard[0]); i++)
        sce_audio_ioctl_result(&thread, standard[i], EINVAL);
    const int errors[] = {0,EBADF,EFAULT,EPERM};
    for (unsigned i = 0; i < sizeof(errors)/sizeof(errors[0]); i++)
        sce_audio_ioctl_result(&thread, SCE_AUDIO_SETCONTROL, errors[i]);
    assert(logs == 1);
    for (unsigned i = 0; i < 1000; i++) {
        sce_audio_ioctl_result(&thread, SCE_AUDIO_UPDATE_TICK_PARAMS, EINVAL);
        sce_audio_ioctl_result(&thread, SCE_AUDIO_SETCONTROL, ENOTTY);
    }
    assert(logs == 3);
    struct proc child = sony;
    child.sp.audio_logged = 0; /* sce_proc_alloc is fresh on fork and exec. */
    thread.td_proc = &child;
    sce_audio_ioctl_result(&thread, SCE_AUDIO_SETCONTROL, EINVAL);
    assert(logs == 4);
    thread.td_proc = &sony;
    sce_audio_unload();
    sce_audio_unload();
    assert(deregistered == 1);
    puts("audio paths, isolation, missing sink, ioctl diagnostics and lifetime PASS");
    return 0;
}
