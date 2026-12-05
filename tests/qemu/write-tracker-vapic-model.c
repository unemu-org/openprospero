/* GPL-2.0-or-later. Actual v11.1.4 vapic leaf writers and physmem entry
 * points. Address translation and FlatView dispatch alone are mocked.
 * Every visible bulk store harvests before dirty notification, checking that
 * the existing lease covers that window, including a split-page debug write.
 * Kernel vAPIC dirty evidence is tested by write-tracker-kvm-model.c. */
typedef uint64_t vaddr;
typedef uint64_t target_ulong;
typedef int MemTxResult;
typedef int MemTxAttrs;
#define MEMTX_OK 0
#define MEMTXATTRS_UNSPECIFIED 0
#define TARGET_PAGE_BITS 12
#define ROUND_DOWN(n,d) ((n) & ~((d)-1))
#define cpu_to_le32(n) GUINT32_TO_LE(n)
#define QEMU_PACKED __attribute__((packed))
typedef struct AddressSpace { MemoryRegion *mr; } AddressSpace;
typedef struct TranslateForDebugResult {
    hwaddr physaddr;
    MemTxAttrs attrs;
    unsigned lg_page_size;
} TranslateForDebugResult;
typedef struct CPUState { struct { AddressSpace *as; } cpu_ases[1]; } CPUState;
typedef struct X86CPU { CPUState parent; } X86CPU;
#define CPU(cpu) (&(cpu)->parent)
static AddressSpace address_space_memory;
static void cpu_synchronize_state(CPUState *cpu) {}
static bool cpu_translate_for_debug(CPUState *cpu, vaddr addr,
                                    TranslateForDebugResult *tres)
{
    *tres=(TranslateForDebugResult){.physaddr=addr, .lg_page_size=12};
    return addr < 8192;
}
static int cpu_asidx_from_attrs(CPUState *cpu, MemTxAttrs attrs) { return 0; }
static MemTxResult address_space_read_full(const AddressSpace *as, hwaddr addr,
                                           MemTxAttrs attrs, void *buf, hwaddr len)
{ memcpy(buf, as->mr->host+addr, len); return MEMTX_OK; }
/* Mock only the address-space/FlatView lookup; execute the actual RAM store. */
static MemTxResult address_space_write(const AddressSpace *as, hwaddr addr,
                                       MemTxAttrs attrs, const void *buf, hwaddr len)
{
    assert(addr+len<=8192);
    test_bulk_write(as->mr, addr, as->mr->host+addr, buf, &len);
    return MEMTX_OK;
}
@AS_RW@
@DEBUG_RW@
@PHYSICAL_WRITE@
@HANDLERS@
@GUEST_ROM@
typedef struct VAPICROMState {
    uint32_t rom_state_paddr;
    GuestROMState rom_state;
} VAPICROMState;
@WRITE_ROM_STATE@
@PATCH_BYTE@
@PATCH_CALL@
static void test_vapic(void)
{
    uint8_t bytes[8192]={0}; RAMBlock anon={.fd=-1};
    MemoryRegion mr={.ram_block=&anon, .host=bytes};
    MemoryRegionSection section={.mr=&mr, .size=sizeof(bytes)};
    reset_tracker(); protect_clean=NULL; s34_region(&section,true);
    subs[0]=3; harvest(); assert(shared[3]==1 && !result[0]);
    test_ram=bytes; address_space_memory=(AddressSpace){.mr=&mr};
    X86CPU cpu={.parent={.cpu_ases={{&address_space_memory}}}};
    VAPICROMState rom={.rom_state_paddr=4090};
    memset(&rom.rom_state,0x5a,sizeof(rom.rom_state));
    write_guest_rom_state(&rom);
    assert(!memcmp(bytes+4090,&rom.rom_state,sizeof(rom.rom_state)));
    harvest(); assert(result[0]==3 && !dirty[0]);
    harvest(); assert(!result[0]);
    /* A call's rel32 operand crosses the page boundary. The actual debug
     * entry point splits it and each piece retains its own physical lease. */
    store_harvested=0;
    patch_call(&cpu,4093,0x12345678);
    uint32_t offset=GUINT32_TO_LE(0x12345678-4093-5);
    assert(bytes[4093]==0xe8 && !memcmp(bytes+4094,&offset,4));
    /* Injected harvests between pieces may already have consumed page 0;
     * their evidence plus the final harvest must cover both pages. */
    harvest(); assert((store_harvested | result[0])==3 && !dirty[0]);
    harvest(); assert(!result[0]);
    patch_byte(&cpu,4097,0x90);
    harvest(); assert(result[0]==2 && !dirty[0]);
    harvest(); assert(!result[0] && shared[3]==1 && !dma_leases->len);
    puts("kvmvapic actual physical/debug patch writes: split pages and store-before-notify leases passed");
}
