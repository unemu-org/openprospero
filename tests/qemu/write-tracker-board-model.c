/* GPL-2.0-or-later. Board round 3: sanitized BC-250 command-line device census
 * and its observed 8 GiB q35 RAM split (2 GiB below / 6 GiB above 4 GiB).
 * QOM children come from QEMU v11.1.4 pc_q35/pc/lpc_ich9 and device init code.
 * The supplied topology log contains boot transitions, not a final FlatView;
 * this models the reported full low-RAM row before later PAM fragmentation.
 * Uses the actual tracker functions, not a second alias/gate implementation. */
static void add_device(const char *type, const char *id)
{
    assert(object_count < G_N_ELEMENTS(objects));
    objects[object_count++] = (Object){.name=type, .device={.id=id}};
}

static void board_devices(void)
{
    static NetClientInfo user_info={.type=NET_CLIENT_DRIVER_USER};
    static NetClientInfo nic_info={.type=NET_CLIENT_DRIVER_NIC};
    static NetClientState nic={.info=&nic_info, .name="virtio-net-pci.0"};
    static NetClientState user={.info=&user_info, .next=&nic, .name="net0"};
    net_clients=&user;
    object_count=0;
    const char *builtins[] = {
        "q35-pcihost", "mch", "ICH9-LPC", "ICH9-SMB", "ich9-ahci",
        "kvmclock", "kvmvapic", "kvm-pit", "hpet", "mc146818rtc", "isa-pcspk",
        "kvm-ioapic", "kvm-i8259", "kvm-i8259", "i8257", "i8257",
        "i8042", "ps2-kbd", "ps2-mouse", "port92", "vmport", "vmmouse",
        "fw_cfg_io", "VGA", "ide-cd", "isa-parallel",
        /* q35 has no default floppy; USB needs -usb / machine usb=on.
         * Optional controllers/peripherals are tested separately below. */
    };
    for (unsigned i=0; i<G_N_ELEMENTS(builtins); i++) { add_device(builtins[i], NULL); }
    for (unsigned i=0; i<8; i++) {
        add_device("test-cpu", NULL); add_device("kvm-apic", NULL);
        add_device("smbus-eeprom", NULL);
    }
    for (unsigned i=0; i<2; i++) {
        add_device("isa-serial", NULL); add_device("serial", NULL);
    }
    /* Exact explicit CLI set: root + config ISO + retail0..9 = 12 disks,
     * user-net, silent HDA, opgpu and the in-process readonly 9p share. */
    for (unsigned i=0; i<12; i++) {
        add_device("virtio-blk-pci", NULL); add_device("virtio-blk-device", NULL);
    }
    add_device("virtio-net-pci", NULL); add_device("virtio-net-device", NULL);
    add_device("intel-hda", NULL); add_device("hda-output", NULL);
    add_device("vhost-user-test-device-pci", NULL);
    add_device("vhost-user-test-device", "opgpu");
    add_device("virtio-9p-pci", NULL); add_device("virtio-9p-device", NULL);
}

static void test_board(void)
{
    /* The two actual round-3 QOM identities, independently, with exact paths.
     * This fails if either concrete type is absent even without other devices. */
    const char *round3[] = {"kvmvapic", "i8042"};
    const char *paths[] = {"/machine/unattached/device[1]",
                           "/machine/unattached/device[19]"};
    for (unsigned i=0; i<G_N_ELEMENTS(round3); i++) {
        reset_tracker(); object_count=0; add_device(round3[i], NULL);
        objects[0].path=paths[i];
        assert(writers_ok() && shared[3]==2);
    }
    FILE *file=tmpfile(); assert(file);
    RAMBlock block={.fd=fileno(file)};
    MemoryRegion ram={.ram_block=&block, .host=(void *)(uintptr_t)0x7f3c17fff000,
                      .name="opgpu_ram"};
    MemoryRegionSection low={.mr=&ram, .size=0x80000000};
    MemoryRegionSection high={.mr=&ram, .offset_within_address_space=UINT64_C(0x100000000),
        .offset_within_region=0x80000000, .size=UINT64_C(0x180000000)};
    MemoryRegionSection smram={.mr=&ram, .offset_within_address_space=0xfeda0000,
        .offset_within_region=0xa0000, .size=0x20000};
    const uint64_t smram_page=0xfeda0000/4096, normal=0x100000/4096;
    for (unsigned reverse=0; reverse<2; reverse++) {
        reset_tracker(); protect_clean=NULL; board_devices();
        assert(writers_ok());
        /* Same GPA/host/file bytes in either registration order: not a single
         * granule of the duplicated 2 GiB row may be excluded. */
        for (unsigned i=0; i<2; i++) {
            unsigned as=i ^ reverse;
            s34_region_as(&low,true,as); s34_region_as(&high,true,as);
        }
        for (unsigned w=0; w<S34_WORDS; w++) { assert(!unknown[w]); }
        /* Identity file mapping at a distinct host pointer is equally safe. */
        MemoryRegion other=ram; other.host=(void *)(uintptr_t)0x7f4017fff000;
        MemoryRegionSection identity=low; identity.mr=&other;
        s34_region_as(&identity,true,1);
        for (unsigned w=0; w<S34_WORDS; w++) { assert(!unknown[w]); }
        s34_region_as(&identity,false,1);
        /* The two high SMRAM views are identities of each other, but remap
         * precisely the 0xa0000..0xc0000 bytes of both low-RAM views. */
        s34_region_as(&smram,true,reverse);
        s34_region_as(&smram,true,reverse ^ 1);
        for (uint64_t p=0; p<S34_PAGES; p++) {
            bool expected=(p>=0xa0000/4096 && p<0xc0000/4096) ||
                          (p>=smram_page && p<smram_page+0x20000/4096);
            assert(!!(unknown[p/64] & (UINT64_C(1)<<(p%64))) == expected);
        }
        subs[normal/64] |= UINT64_C(1)<<(normal%64);
        subs[(0xa0000/4096)/64] |= UINT64_C(1)<<((0xa0000/4096)%64);
        subs[smram_page/64] |= UINT64_C(1)<<(smram_page%64);
        shared[10]=smram_page/64+1;
        harvest(); assert(shared[3]==1 && shared[16]==3);
        assert(!dirty[normal/64]);
        assert(dirty[smram_page/64] & (UINT64_C(1)<<(smram_page%64)));
        assert(dirty[(0xa0000/4096)/64] & (UINT64_C(1)<<((0xa0000/4096)%64)));
        unsigned long cpu_write=1;
        s34_cpu_bitmap(0x100000,&cpu_write,1);
        harvest(); assert(result[normal/64] & (UINT64_C(1)<<(normal%64)));
        harvest(); assert(!result[normal/64] && shared[3]==1);
        assert(dirty[smram_page/64] & (UINT64_C(1)<<(smram_page%64)));
        /* Model a 9p reply/readv pointer retained across a coroutine yield.
         * Its mapped in_sg range stays live until virtqueue_push unmaps it. */
        dma_map(0x100000,4096,true);
        harvest(); assert(dirty[normal/64] & (UINT64_C(1)<<(normal%64)));
        harvest(); assert(dirty[normal/64] & (UINT64_C(1)<<(normal%64)));
        dma_map(0x100000,4096,false);
        harvest(); assert(!dirty[normal/64]);
        harvest(); assert(!result[normal/64] && shared[3]==1);
    }
    reset_tracker(); board_devices();
    const char *optional[] = {"isa-fdc", "floppy", "ich9-usb-ehci1",
        "ich9-usb-uhci1", "ich9-usb-uhci2", "ich9-usb-uhci3"};
    for (unsigned i=0; i<G_N_ELEMENTS(optional); i++) { add_device(optional[i], NULL); }
    assert(writers_ok());
    /* Standard ARM virt/HVF machine and its non-device objects. ARM GIC
     * software ITS/LPI writes use the same address_space scalar/bulk hooks. */
    reset_tracker(); object_count=0;
    const char *arm[] = {"test-cpu", "pl011", "pl031", "pl061", "gpio-key", "gpio-pwr",
        "gpex-pcihost", "gpex-root", "cfi.pflash01", "cfi.pflash01",
        "platform-bus-device", "acpi-ged", "arm_gic", "arm-gicv2m", "arm-gicv3", "arm-gicv3-its",
        "hvf-arm-gicv3", "virtio-blk-pci", "virtio-blk-device",
        "virtio-net-pci", "virtio-net-device", "fw_cfg_mem"};
    for (unsigned i=0; i<G_N_ELEMENTS(arm); i++) { add_device(arm[i], NULL); }
    for (unsigned i=0; i<32; i++) { add_device("virtio-mmio", NULL); }
    assert(writers_ok());
    const char *external[] = {"vfio-pci", "ivshmem-plain", "vhost-user-fs-device",
        "vhost-user-blk", "virtio-crypto-device", "virtio-9p-pci-unaccounted",
        "kvmvapic-unaccounted", "i8042-unaccounted", "isa-i8042"};
    for (unsigned i=0; i<G_N_ELEMENTS(external); i++) {
        reset_tracker(); board_devices();
        unsigned index=object_count;
        add_device(external[i], "board-vfio");
        objects[index].path="/machine/peripheral/board-vfio";
        assert(!writers_ok() && shared[3]==0);
    }
    reset_tracker(); board_devices();
    add_device("vhost-user-test-device", "second-opgpu");
    assert(!writers_ok() && shared[3]==0);
    for (unsigned i=0; i<2; i++) {
        reset_tracker(); board_devices();
        NetClientInfo external_info={.type=i ? NET_CLIENT_DRIVER_VHOST_USER : NET_CLIENT_DRIVER_VHOST_VDPA};
        NetClientState external_netdev={.info=&external_info, .name="external-net0"};
        net_clients=&external_netdev;
        assert(!writers_ok() && shared[3]==0);
    }
    net_clients=NULL;
    object_count=1; objects[0]=(Object){.name="vhost-user-test-device"};
    fclose(file);
    puts("BC-250 command-line/q35 children and ARM virt census passed; duplicated 2GiB identities exclude zero pages, SMRAM excludes exactly 64 granules; 9p-style pointer lease passed");
}
