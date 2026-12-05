/* GPL-2.0-or-later. FlatView model of q35 with 8 GiB shared RAM, PAM, VGA
 * hole and both SMRAM windows. No guest firmware or hardware is emulated. */
static void test_q35(void)
{
    FILE *ram_file=tmpfile(); assert(ram_file);
    RAMBlock ram_block={.fd=fileno(ram_file)};
    MemoryRegion ram={.ram_block=&ram_block,.host=(void *)(uintptr_t)0x1000000000,
                      .name="pc.ram"};
    MemoryRegion pam=ram; pam.name="pam-identity";
    MemoryRegion smram=ram; smram.name="smram-high";
    MemoryRegionSection low={.mr=&ram,.size=0xa0000};
    MemoryRegionSection middle={.mr=&ram,.offset_within_address_space=0x100000,
        .offset_within_region=0x100000,.size=0xbff00000};
    MemoryRegionSection high={.mr=&ram,.offset_within_address_space=UINT64_C(0x100000000),
        .offset_within_region=0xc0000000,.size=UINT64_C(0x140000000)};
    MemoryRegionSection high_smram={.mr=&smram,.offset_within_address_space=0xfeda0000,
        .offset_within_region=0xa0000,.size=0x20000};
    for (unsigned reverse=0; reverse<2; reverse++) {
        reset_tracker(); protect_clean=NULL;
        if (reverse) { s34_region(&high_smram,true); }
        s34_region(&low,true); s34_region(&middle,true); s34_region(&high,true);
        MemoryRegion vga={.name="vga-mmio",.non_ram=true};
        MemoryRegionSection vga_window={.mr=&vga,.offset_within_address_space=0xa0000,.size=0x20000};
        unsigned before=slots->len;
        s34_region(&vga_window,true); assert(slots->len==before);
        for (uint64_t at=0xc0000; at<0x100000; at+=0x10000) {
            MemoryRegionSection p={.mr=&pam,.offset_within_address_space=at,
                .offset_within_region=at,.size=0x10000};
            s34_region(&p,true);
            s34_region_as(&p,true,1); // same GPA/file bytes, not a remap
        }
        if (!reverse) { s34_region(&high_smram,true); }
        s34_region_as(&low,true,1); s34_region_as(&middle,true,1); s34_region_as(&high,true,1);
        MemoryRegion smm=ram; smm.name="smram-low";
        MemoryRegionSection low_smram={.mr=&smm,.offset_within_address_space=0xa0000,
            .offset_within_region=0xa0000,.size=0x20000};
        s34_region_as(&low_smram,true,1);
        assert(shared[3]==2);
        assert((unknown[(0xa0000/4096)/64] & (1ull<<((0xa0000/4096)%64))));
        uint64_t page=0xfeda0000/4096, word=page/64, bit=1ull<<(page%64);
        assert(unknown[word]&bit && dirty[word]&bit);
        assert(!unknown[0] && !unknown[256/64] && !unknown[(0xc0000/4096)/64]);
        assert(!s34_needs_protection(0xfeda0000));
        subs[0]=1; subs[256/64]=1; subs[word]|=bit; shared[10]=word+1;
        harvest(); assert(shared[3]==1 && dirty[word]&bit && !dirty[0]);
        assert(shared[16]==8); // only system AS rows exported
        unsigned long written=1;
        s34_cpu_bitmap(0x100000,&written,1); // normal CPU write
        assert(dirty[256/64]&1);
        harvest(); assert(result[256/64]&1 && dirty[word]&bit);
        harvest(); assert(!result[256/64] && dirty[word]&bit && shared[3]==1);
        // Identity PAM remains tracked, a readonly slice stays unknown locally.
        MemoryRegionSection ro=low; ro.size=4096; ro.offset_within_address_space=0x20000;
        ro.offset_within_region=0x20000; ro.readonly=true;
        reset_tracker(); s34_region(&low,true); s34_region_as(&ro,true,1);
        assert(shared[3]==2 && unknown[0]==(1ull<<32));
        // Conflicting GPA/file bytes still fail closed and print both rows.
        MemoryRegion conflict=ram; conflict.host=(void *)(uintptr_t)0x1000200000; conflict.name="conflict";
        RAMBlock distinct=ram_block; distinct.fd_offset=0x200000;
        conflict.ram_block=&distinct;
        MemoryRegionSection bad=low; bad.mr=&conflict;
        s34_region(&bad,true); assert(shared[3]==0);
    }
    fclose(ram_file);
    puts("q35 8GiB FlatViews: identity PAM/SMM, remapped SMRAM poison in both views, normal RAM reuse, diagnostics passed");
}
