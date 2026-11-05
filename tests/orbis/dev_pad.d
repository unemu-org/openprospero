/* Appendable aggregate fragment; $1 is the Sony jail ID.
 * READ kernel/sys/compat/sce/sce_hid.h:15-40: requests and raw sample layout;
 * sce_hid.c:619-714: raw samples are copied out before the ioctl returns.
 * Count a read once if ANY returned sample has buttons. Read only our kernel
 * copyout source, never title buffers. The kernel bounds each batch to 64.
 * D has no loops: the guarded expression below checks all 64 sample slots.
 */
fbt::sce_hid_ioctl:entry
/curpsinfo->pr_jailid == $1/
{
    self->dp_cmd = arg1;
    self->dp_active = arg1 == 0x8030482e || arg1 == 0x800c4802 || arg1 == 0x800c480a;
    self->dp_samples = 0;
    self->dp_non_neutral = 0;
}

fbt::sce_hid_ioctl:entry
/self->dp_active && self->dp_cmd == 0x8030482e/
{
    self->dp_samples = ((struct sce_hid_read_request *)arg2)->samples;
}

/* READ pad_trace.py:82: trace amd64 implementations, not the IFUNC resolver. */
fbt:kernel:copyout_*smap_*:entry
/self->dp_active && self->dp_samples != 0 && arg1 == self->dp_samples &&
 arg2 >= 168 && arg2 <= 64 * 168 && arg2 % 168 == 0/
{
    self->dp_non_neutral =
        (arg2 >= 168 && *(uint32_t *)(arg0 + 12) != 0) ||
        (arg2 >= 336 && *(uint32_t *)(arg0 + 180) != 0) ||
        (arg2 >= 504 && *(uint32_t *)(arg0 + 348) != 0) ||
        (arg2 >= 672 && *(uint32_t *)(arg0 + 516) != 0) ||
        (arg2 >= 840 && *(uint32_t *)(arg0 + 684) != 0) ||
        (arg2 >= 1008 && *(uint32_t *)(arg0 + 852) != 0) ||
        (arg2 >= 1176 && *(uint32_t *)(arg0 + 1020) != 0) ||
        (arg2 >= 1344 && *(uint32_t *)(arg0 + 1188) != 0) ||
        (arg2 >= 1512 && *(uint32_t *)(arg0 + 1356) != 0) ||
        (arg2 >= 1680 && *(uint32_t *)(arg0 + 1524) != 0) ||
        (arg2 >= 1848 && *(uint32_t *)(arg0 + 1692) != 0) ||
        (arg2 >= 2016 && *(uint32_t *)(arg0 + 1860) != 0) ||
        (arg2 >= 2184 && *(uint32_t *)(arg0 + 2028) != 0) ||
        (arg2 >= 2352 && *(uint32_t *)(arg0 + 2196) != 0) ||
        (arg2 >= 2520 && *(uint32_t *)(arg0 + 2364) != 0) ||
        (arg2 >= 2688 && *(uint32_t *)(arg0 + 2532) != 0) ||
        (arg2 >= 2856 && *(uint32_t *)(arg0 + 2700) != 0) ||
        (arg2 >= 3024 && *(uint32_t *)(arg0 + 2868) != 0) ||
        (arg2 >= 3192 && *(uint32_t *)(arg0 + 3036) != 0) ||
        (arg2 >= 3360 && *(uint32_t *)(arg0 + 3204) != 0) ||
        (arg2 >= 3528 && *(uint32_t *)(arg0 + 3372) != 0) ||
        (arg2 >= 3696 && *(uint32_t *)(arg0 + 3540) != 0) ||
        (arg2 >= 3864 && *(uint32_t *)(arg0 + 3708) != 0) ||
        (arg2 >= 4032 && *(uint32_t *)(arg0 + 3876) != 0) ||
        (arg2 >= 4200 && *(uint32_t *)(arg0 + 4044) != 0) ||
        (arg2 >= 4368 && *(uint32_t *)(arg0 + 4212) != 0) ||
        (arg2 >= 4536 && *(uint32_t *)(arg0 + 4380) != 0) ||
        (arg2 >= 4704 && *(uint32_t *)(arg0 + 4548) != 0) ||
        (arg2 >= 4872 && *(uint32_t *)(arg0 + 4716) != 0) ||
        (arg2 >= 5040 && *(uint32_t *)(arg0 + 4884) != 0) ||
        (arg2 >= 5208 && *(uint32_t *)(arg0 + 5052) != 0) ||
        (arg2 >= 5376 && *(uint32_t *)(arg0 + 5220) != 0) ||
        (arg2 >= 5544 && *(uint32_t *)(arg0 + 5388) != 0) ||
        (arg2 >= 5712 && *(uint32_t *)(arg0 + 5556) != 0) ||
        (arg2 >= 5880 && *(uint32_t *)(arg0 + 5724) != 0) ||
        (arg2 >= 6048 && *(uint32_t *)(arg0 + 5892) != 0) ||
        (arg2 >= 6216 && *(uint32_t *)(arg0 + 6060) != 0) ||
        (arg2 >= 6384 && *(uint32_t *)(arg0 + 6228) != 0) ||
        (arg2 >= 6552 && *(uint32_t *)(arg0 + 6396) != 0) ||
        (arg2 >= 6720 && *(uint32_t *)(arg0 + 6564) != 0) ||
        (arg2 >= 6888 && *(uint32_t *)(arg0 + 6732) != 0) ||
        (arg2 >= 7056 && *(uint32_t *)(arg0 + 6900) != 0) ||
        (arg2 >= 7224 && *(uint32_t *)(arg0 + 7068) != 0) ||
        (arg2 >= 7392 && *(uint32_t *)(arg0 + 7236) != 0) ||
        (arg2 >= 7560 && *(uint32_t *)(arg0 + 7404) != 0) ||
        (arg2 >= 7728 && *(uint32_t *)(arg0 + 7572) != 0) ||
        (arg2 >= 7896 && *(uint32_t *)(arg0 + 7740) != 0) ||
        (arg2 >= 8064 && *(uint32_t *)(arg0 + 7908) != 0) ||
        (arg2 >= 8232 && *(uint32_t *)(arg0 + 8076) != 0) ||
        (arg2 >= 8400 && *(uint32_t *)(arg0 + 8244) != 0) ||
        (arg2 >= 8568 && *(uint32_t *)(arg0 + 8412) != 0) ||
        (arg2 >= 8736 && *(uint32_t *)(arg0 + 8580) != 0) ||
        (arg2 >= 8904 && *(uint32_t *)(arg0 + 8748) != 0) ||
        (arg2 >= 9072 && *(uint32_t *)(arg0 + 8916) != 0) ||
        (arg2 >= 9240 && *(uint32_t *)(arg0 + 9084) != 0) ||
        (arg2 >= 9408 && *(uint32_t *)(arg0 + 9252) != 0) ||
        (arg2 >= 9576 && *(uint32_t *)(arg0 + 9420) != 0) ||
        (arg2 >= 9744 && *(uint32_t *)(arg0 + 9588) != 0) ||
        (arg2 >= 9912 && *(uint32_t *)(arg0 + 9756) != 0) ||
        (arg2 >= 10080 && *(uint32_t *)(arg0 + 9924) != 0) ||
        (arg2 >= 10248 && *(uint32_t *)(arg0 + 10092) != 0) ||
        (arg2 >= 10416 && *(uint32_t *)(arg0 + 10260) != 0) ||
        (arg2 >= 10584 && *(uint32_t *)(arg0 + 10428) != 0) ||
        (arg2 >= 10752 && *(uint32_t *)(arg0 + 10596) != 0);
}

fbt::sce_hid_ioctl:return
/self->dp_active/
{
    @dp_ioctls[pid, execname, self->dp_cmd, (int)arg1,
        self->dp_cmd == 0x8030482e && arg1 == 0 ? (int64_t)curthread->td_uretoff.tdu_retval[0] : 0] = count();
}

fbt::sce_hid_ioctl:return
/self->dp_active && self->dp_cmd == 0x8030482e && arg1 == 0/
{
    @dp_button_reads[pid, execname] = sum(self->dp_non_neutral != 0);
}

fbt::sce_hid_ioctl:return
{
    self->dp_active = 0;
    self->dp_samples = 0;
    self->dp_non_neutral = 0;
}

tick-10s, END
{
    printf("MEASURED pad interval ending uptime_ms %d (10s ticks; END partial)\n", timestamp / 1000000);
    printa("pad ioctl pid %d comm %s request 0x%x kernel_errno %d read_count %d calls %@d\n", @dp_ioctls);
    printa("pad non-neutral reads pid %d comm %s calls %@d\n", @dp_button_reads);
    trunc(@dp_ioctls);
    trunc(@dp_button_reads);
}
