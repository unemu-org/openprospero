/* Shared production API cases: host ASan/UBSan and guest test-only KLD.
 * These are internal state tests, never Sony wire-layout evidence. */
static int
hid_state_cases(struct prison *a, struct prison *b)
{
    uint64_t handles[SCE_HID_PAD_CLIENTS] = {0}, second = 0, late = 0, stale;
    struct sce_hid_pad_sample s, sentinel;
    int failures = 0;
    unsigned i;
#define HID_CHECK(c) do { if (!(c)) { \
    printf("HID state case failed at line %d\n", __LINE__); failures++; \
} } while (0)
    if (sce_hid_pad_client_open(a, &handles[0]) != 0)
        return (EIO);
    HID_CHECK(sce_hid_pad_read(a, handles[0], false, &s) == 0 &&
        !s.attached && !s.buttons && !s.generation && !s.sequence);
    memset(&s, 0xa5, sizeof(s)); sentinel = s;
    HID_CHECK(sce_hid_pad_read(a, handles[0], true, &s) == EAGAIN &&
        memcmp(&s, &sentinel, sizeof(s)) == 0);
    if (sce_hid_pad_client_open(a, &second) != 0)
        goto fail;
    HID_CHECK(sce_hid_pad_set(a, true, 0) == 0);
    HID_CHECK(sce_hid_pad_set(a, true, SCE_HID_PAD_PS) == 0);
    HID_CHECK(sce_hid_pad_set(a, true, 0) == 0);
    HID_CHECK(sce_hid_pad_read(a, handles[0], false, &s) == 0 &&
        s.attached && !s.buttons && s.generation == 1 && s.sequence == 3);
    for (i = 0; i < 3; i++) {
        HID_CHECK(sce_hid_pad_read(a, handles[0], true, &s) == 0 &&
            s.sequence == i + 1 && s.buttons == (i == 1 ? SCE_HID_PAD_PS : 0));
        HID_CHECK(sce_hid_pad_read(a, second, true, &s) == 0 &&
            s.sequence == i + 1 && s.buttons == (i == 1 ? SCE_HID_PAD_PS : 0));
    }
    if (sce_hid_pad_client_open(a, &late) != 0)
        goto fail;
    HID_CHECK(sce_hid_pad_read(a, late, true, &s) == 0 && s.sequence == 3);
    HID_CHECK(sce_hid_pad_read(b, late, false, &s) == EBADF);
    HID_CHECK(sce_hid_pad_set(a, false, SCE_HID_PAD_PS) == EINVAL);
    HID_CHECK(sce_hid_pad_set(a, true, 1) == EINVAL);
    HID_CHECK(sce_hid_pad_set(a, false, 0) == 0);
    HID_CHECK(sce_hid_pad_read(a, late, false, &s) == 0 && !s.attached && !s.buttons);
    HID_CHECK(sce_hid_pad_set(a, true, 0) == 0);
    HID_CHECK(sce_hid_pad_read(a, late, false, &s) == 0 && s.generation == 2);
    /* Unknown buttons, duplicate neutral and failed detach did not append. */
    HID_CHECK(s.sequence == 5);
    HID_CHECK(sce_hid_pad_client_close(a, late) == 0); late = 0;
    HID_CHECK(sce_hid_pad_client_open(a, &late) == 0);
    HID_CHECK(sce_hid_pad_read(a, late, true, &s) == 0 && s.sequence == 5);
    for (i = 0; i < SCE_HID_PAD_HISTORY; i++)
        HID_CHECK(sce_hid_pad_set(a, true, i % 2 ? 0 : SCE_HID_PAD_PS) == 0);
    /* Exactly the capacity is retained, in order, with both PS edges. */
    for (i = 0; i < SCE_HID_PAD_HISTORY; i++)
        HID_CHECK(sce_hid_pad_read(a, late, true, &s) == 0 &&
            s.sequence == i + 6 && s.buttons == (i % 2 ? 0 : SCE_HID_PAD_PS));
    HID_CHECK(sce_hid_pad_read(a, late, true, &s) == EAGAIN);
    HID_CHECK(sce_hid_pad_set(a, true, SCE_HID_PAD_PS) == 0);
    HID_CHECK(sce_hid_pad_set(a, true, 0) == 0);
    memset(&s, 0xa5, sizeof(s)); sentinel = s;
    HID_CHECK(sce_hid_pad_read(a, second, true, &s) == EOVERFLOW &&
        memcmp(&s, &sentinel, sizeof(s)) == 0);
    HID_CHECK(sce_hid_pad_read(a, second, true, &s) == 0 && !s.buttons);
    HID_CHECK(sce_hid_pad_read(a, second, true, &s) == EAGAIN);
    HID_CHECK(sce_hid_pad_client_close(a, late) == 0); stale = late; late = 0;
    HID_CHECK(sce_hid_pad_client_open(a, &late) == 0 && late != stale);
    HID_CHECK(sce_hid_pad_read(a, stale, false, &s) == EBADF);
    HID_CHECK(sce_hid_pad_client_close(a, stale) == EBADF);
    HID_CHECK(sce_hid_pad_client_close(b, late) == EBADF);
    /* Fixed global history plus fixed per-domain cursors, no growing queue. */
    HID_CHECK(sce_hid_pad_client_close(a, second) == 0); second = 0;
    HID_CHECK(sce_hid_pad_client_close(a, late) == 0); late = 0;
    for (i = 1; i < SCE_HID_PAD_CLIENTS; i++)
        HID_CHECK(sce_hid_pad_client_open(a, &handles[i]) == 0);
    HID_CHECK(sce_hid_pad_client_open(a, &second) == EMFILE && second == 0);
    if (sce_hid_pad_client_open(b, &second) != 0)
        goto fail;
    HID_CHECK(sce_hid_pad_read(b, second, false, &s) == 0 &&
        !s.attached && !s.buttons && !s.generation);
    HID_CHECK(sce_hid_pad_client_close(b, second) == 0); second = 0;
    goto cleanup;
fail:
    failures++;
cleanup:
    for (i = 0; i < SCE_HID_PAD_CLIENTS; i++)
        if (handles[i] != 0)
            HID_CHECK(sce_hid_pad_client_close(a, handles[i]) == 0);
    if (second != 0) (void)sce_hid_pad_client_close(a, second);
    if (late != 0) (void)sce_hid_pad_client_close(a, late);
    HID_CHECK(sce_hid_pad_set(a, false, 0) == 0);
#undef HID_CHECK
    return (failures == 0 ? 0 : EIO);
}
