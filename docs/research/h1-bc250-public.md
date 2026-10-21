# AMD BC-250: community knowledge (research 2026-10-21)

Confidence tags: **[multi]** = two or more independent sources agree; **[single]** = one source or one tester;
**[code]** = read directly in upstream source (Linux, FreeBSD); **[none]** = searched, nothing public found.

Primary sources:
- elektricM/amd-bc250-docs (the biggest wiki, now also mirrored under the bc250-collective org): https://github.com/elektricM/amd-bc250-docs , site https://elektricM.github.io/amd-bc250-docs
- mothenjoyer69/bc250-documentation (the original notes): https://github.com/mothenjoyer69/bc250-documentation
- bc250-collective org (SMU RE, ACPI fix, governor, CPU OC): https://github.com/bc250-collective
- Discord (most binaries, P5.00_clv) https://discord.gg/8eZfFWhczz ; a Telegram group also exists
- Upstream Linux amdgpu (torvalds/linux drivers/gpu/drm/amd/amdgpu), Mesa MR 33116

## 1. The board

| Item | Value | Confidence |
|---|---|---|
| Origin | ASRock-made board for 12-board 4U rack miners ("4U12G"); BIOS images are called "Robin" | [multi] |
| APU | Cut-down PS5 APU. Wiki says "Oberon / Cyan Skillfish"; mothenjoyer69 says "Ariel" (Ariel was an earlier PS5 APU codename). amdgpu chip = `CHIP_CYAN_SKILLFISH`, BC-250 PCI ID `1002:13FE`, flagged `AMD_APU_IS_CYAN_SKILLFISH2` (the IP-discovery path; IDs 13DB/13F9-13FC are the older "skillfish1" path) | codename [conflict]; IDs [code] |
| GPU IP | GC 10.1.3 (LLVM target `gfx1013`), grouped with RDNA1/Navi1x in amdgpu and LLVM, but has `image_bvh*_intersect_ray` RT instructions. SDMA 5.0.1, MP0/MP1 (PSP/SMU) 11.0.8, display DCN 2.01 (added in 5.16) | [code] |
| CPU | 6 of 8 Zen 2 cores active (masked via SMU, SMN 0x0115A870 = 0x77; not fused). ~3.5 GHz, PS5 halved FPU datapath. 8-core unlock via SMU mailbox msg 0x98 (Linux, survives warm reset only) or MeiMeiDXE BIOS mod | 6 cores [multi]; unlock [multi, several testers] |
| GPU CUs | 24 CU enabled (PS5: 36). Claimed 40 physical CUs; 40-CU unlock by writing CC_GC_SHADER_ARRAY_CONFIG + SPI_PG_ENABLE_STATIC_WGP_MASK in a patched amdgpu (duggasco/bc250-40cu-unlock, archived 2026-09-17). Not all boards have healthy extra CUs | 24 [multi]; 40 [single author + wiki repeats] |
| GPU clocks | 1500 MHz locked without governor; up to 2000 MHz stock kernel (2230 with patch) | [multi] |
| Memory | 16 GB GDDR6 (14 Gbps, 256-bit, ~448 GB/s) shared CPU/GPU (UMA carve-out) | [multi] |
| Storage | 1x M.2 2280 M-key: NVMe PCIe 2.0 x2 or SATA III (CBTL04083B mux) | [multi] |
| Network | 1x GbE Realtek RTL8111H (PCIe x1) | [multi] |
| USB | 2x USB 3.0 + 2x USB 2.0 | [multi] |
| Display | 1x DisplayPort (wiki says DP 1.4); no HDMI; DP audio buggy on many kernels | [multi] |
| Chipset | External FCH: AMD A68H "Bolton-D2H" (218-0844029) | [single, wiki pinout table] |
| Super I/O | Nuvoton NCT6686D (Linux `nct6683 force=1`; `nct6687d` for PWM), own 512 KiB SPI flash (do NOT flash it) | [multi] |
| BIOS flash | Winbond 25Q128JVSQ 16 MiB SPI, header J4004 | [single, wiki] |
| Other headers | TPMS1 = 18-pin LPC/TPM header (LPC bus, SMBus, SERIRQ), I2C header to Intersil PMICs (PMBus), unpopulated 20-pin AMD HDT+ JTAG footprint (J2), CLRCMOS, AUTO_PWRON jumpers, CPU_FAN + 5-fan rack connector | [multi] for LPC/SPI; JTAG [single] |
| Power | 12 V only (PCIe 8-pin J1000, or Micro-Fit J2000/J2001); no ATX PS_ON; 220 W TDP, idle 65-105 W | [multi] |
| Revisions | No PCB revisions documented; firmware revisions P2.00, P3.00, P4.00, P5.00 are seen. Stock split is 8/8 (P3.00) or 4 GB CPU / 12 GB GPU on some revisions | [multi] |
| VCN | Video encode/decode unusable (firmware not released; attributed to Sony) | [multi] |

## 2. BIOS / UEFI

- **Vendor/type:** AMI Aptio-style UEFI. Evidence: flashed with AMI's `AfuEfix64.efi` (AMI Firmware Update Utility) from the EFI shell; setup layout (Chipset / AMD CBS / NBIO) is AMI+AGESA. [multi, indirect; no page names "Aptio" explicitly]
- **Stock settings exposed:** limited; fan control present; VRAM split not exposed in stock setup. CSM option exists (community recommends disabled, pure UEFI). Secure Boot option exists (recommended off). IOMMU option under Advanced -> AMD CBS -> NBIO (or CPU Configuration on the mod). [multi]
- **Community mods** (all modify AMI setup visibility / add DXE drivers, none recompiles AGESA):
  - `BC250_3.00_CHIPSETMENU.ROM` (by Segfault / TuxThePenguin0): P3.00 with the hidden Chipset menu unlocked: GFX Configuration (Integrated Graphics Controller = Forced, UMA Mode = UMA_SPECIFIED, UMA Frame Buffer Size 256 MB ... 12 GB). SHA256 48fbe5d3...40b5, same hash in 6 repos. https://gitlab.com/TuxThePenguin0/bc250-bios/ [multi]
  - `P3.00 MeiMeiDXE-T-v2`: chipset menu + `Bc250CoreUnlockDxe` (8 cores every boot) + ACPI fixes + boot logos; rewrites the boot block (highest risk). https://github.com/Forbidden-Darkness/AMD-BC-250-UEFI-v2.2-Firmware-Menu-Script [single source repo + wiki]
  - `P5.00_clv`: P5.00 with "everything" unlocked, including ReBAR and debug/CBS options; Discord-only, no public hash; easy to brick. [single, wiki]
  - Stock images: P2.00 (kenavru/BC-250), P3.00 (TuxThePenguin0), P5.00 "Robin5.00" (in kenavru `4U12G BIOS Update.zip`, forgenam, MrrZed0...). Hashes in the wiki flashing page.
- **No flash needed for VRAM any more:** `fanoush/bc250_memcfg` writes UMA_SIZE (and memory timings like tREF) into extended CMOS (ports 0x72/0x73, block 0x90-0xAB with checksum); works on stock P3.00/P5.00; lost on CMOS clear. https://github.com/fanoush/bc250_memcfg [multi]. "2 GB split won't boot Linux" [single].
- **What the mods do NOT do (found nothing):** memory clock changes, power limits, SR-IOV. CPU/GPU clocks are changed at runtime via the SMU (bc250-collective/bc250_smu_oc, cyan-skillfish-governor-smu, oberon-governor), not via BIOS. ReBAR only in P5.00_clv [single]. Smokeless_UMAF is explicitly warned against ("may cause permanent damage") [multi].
- **Flashing:** (a) EFI shell + AfuEfix64 + `Flash.nsh` from USB (community standard), (b) external SPI programmer (CH341A/CH347/Pico) on header J4004 or clip, needed to unbrick, (c) `flashrom -p internal` from Linux (verified by one tester; only rewrites changed blocks). Always clear CMOS after flashing (P4.00G boards stuck on old split otherwise). [multi]
- **Risks:** bricks recoverable only with programmer; wrong chip (SIO flash) bricks Super I/O; MeiMeiDXE touches boot block; reversed 12 V on the 8-pin kills the board. [multi]

## 3. GPU support (Linux, FreeBSD)

- **Kernel:** amdgpu support since Linux 5.15 (GC), display (DCN 2.01) in 5.16. Practical BC-250 use: 6.10+ (before 6.10 needs `amdgpu.sg_display=0`); broken ranges 6.15.0-6.15.6 (GPU init fails) and 6.17.8-6.17.10; 6.18 LTS recommended. Scatter-gather display is off on Cyan Skillfish since 6.13 so scanout must fit in the UMA carve-out (512 MB split causes "Failed to pin framebuffer" under load). [multi for versions; carve-out detail single tester]
- **Firmware files** [code]: `amdgpu/cyan_skillfish2_{ce,pfp,me,mec,mec2,rlc,sdma,sdma1}.bin` (+ `cyan_skillfish_gpu_info.bin` for the old path). Code reading suggests PSP front-door firmware loading by default on SKILLFISH2 (`amdgpu_ucode_get_load_type`), PSP 11.0.8 [code, my reading].
- **Mesa/RADV:** gfx1013 support in Mesa 25.1 (MR 33116); Vulkan 1.4 reported with 25.3+; patched Mesa in Fedora COPR / AUR (`vulkan-radeon-amd-bc250`). Ray tracing works. Graphics and compute both work (not compute-only). OpenGL via radeonsi works. [multi]
- **Power management:** no GPU DPM governor by default (stuck at 1500 MHz) -> userspace governors; no CPU cpufreq/C-states without injecting fixed ACPI SSDTs (bc250-collective/bc250-acpi-fix: SSDT-CST, SSDT-PST; 8-core version mendesrr/bc250-acpi-fix-updated-8c). So stock ACPI tables are incomplete. [multi]
- **Sensors:** NCT6686D; memory temperature via separate RE tool. [multi]
- **FreeBSD drm-kmod:** no BC-250 report found [none]. drm-kmod (6.6-lts / 6.12-lts branches) inherits the Cyan Skillfish code from Linux, and `gpu-firmware-amd-kmod` already ships the `cyan_skillfish2_*` firmware [code]. Linux BC-250 fixes after 6.12 (sg_display handling, 6.15/6.17 regressions) may or may not be in the FreeBSD branch: untested.

## 4. PS4 / PS4 Pro legacy modes

- Public: Cerny, "Road to PS5" (March 2020): PS4/PS4 Pro "logic" was built into the PS5 custom chip rather than shipping old chips; three modes (native, PS4 Pro, PS4). Pre-launch leak (Gonzalo/Oberon tests via Digital Foundry): "Gen1" PS4 Pro mode 911 MHz, 36 CU, 218 GB/s, 64 ROPs; "Gen0" PS4 mode 800 MHz, 18 CU, 176 GB/s, 32 ROPs. https://www.thefpsreview.com/2019/12/31/playstation-5-gonzalo-apu-features-ps4-and-ps4-pro-modes-for-backwards-compatibility/ , https://www.tweaktown.com/news/69540/playstation-5-gpu-emulates-ps4-pro-special-modes/index.html [multi for the claim; secondhand]
- **On the BC-250: nothing public.** No one has reported finding, enabling or using a GCN/legacy mode on the BC-250 [none]. Upstream amdgpu treats it as a plain GC 10.1.3 RDNA part; LLVM gfx1013 is a GFX10 (wave32/wave64) target, not GCN. Whether the legacy-mode hardware survives on the salvaged die, and how it is switched (register, PSP/SMU message, firmware), is unknown publicly.

## 5. Other OSes, virtualisation, serial console

- **Windows:** boots and runs CPU workloads; no GPU driver exists (and no modded one found). One TechPowerUp user ran Windows with SVM enabled. An NVMe with old Windows partitions can stop the board from POSTing at all (UEFI hang) [single, wiki]. [multi for no driver]
- **macOS / Hackintosh:** not supported. **FreeBSD / OpenBSD / NetBSD / Haiku:** no public reports found [none].
- **Virtualisation:** IOMMU (AMD-Vi) reported broken: enabling it causes black screens/crashes; GPU passthrough not possible; community says always disable it. SVM (AMD-V) is available. [multi within one community, all from the wiki and its sources]
- **Serial console:** no RS-232/UART header documented anywhere [none]. Possible routes (my inference, unverified): NCT6686D Super I/O may have UART logic but no pins are broken out; the TPMS1 LPC header exposes LAD0-3/FRAME/PCICLK/SERIRQ, so an LPC-attached UART/POST-code card could be attached (LPC header is documented as used "for boot-time monitoring"). Practical alternatives: USB serial adapter (needs USB stack), GbE netconsole/network channel, or DP framebuffer.

## 6. Things that limit an unusual OS

- **Secure Boot:** setting exists; off is recommended and works (custom kernels boot). Wiki also claims "Secure Boot: not supported" in the specs page (inconsistent wording). [multi that it can be disabled]
- **TPM / fTPM:** wiki says no TPM present; a TPM header exists (TPMS1). fTPM: no info [none].
- **PSP:** no reports of PSP blocking anything; PSP (MP0 11.0.8) is used by amdgpu for firmware loading. Nothing about PSP/AGESA lockdown or signed-OS enforcement found [none].
- **Locked settings:** most AGESA/CBS settings hidden in stock BIOS (VRAM split, chipset menu); fixed by mods/memcfg. 2 CPU cores and 16 CUs disabled by firmware/SMU masks.
- **ACPI:** incomplete stock tables (no P-states, poor C-states) -> an OS must live without cpufreq or inject SSDTs.
- **IOMMU must stay off** -> no DMA remapping for the kernel to rely on.
- **VCN disabled** (no video firmware).
- **Boot:** UEFI only in practice (CSM off recommended); boots from USB EFI shell fine.

## Links (main)
- https://github.com/elektricM/amd-bc250-docs (docs/hardware/specifications.md, pinouts.md, bios/flashing.md, bios/vram.md, linux/kernel.md, system/40cu-unlock.md, system/8core-unlock.md, troubleshooting/boot.md)
- https://github.com/mothenjoyer69/bc250-documentation
- https://gitlab.com/TuxThePenguin0/bc250-bios/
- https://github.com/kenavru/BC-250 (stock P2.00, 4U12G flash kit)
- https://github.com/Forbidden-Darkness/AMD-BC-250-UEFI-v2.2-Firmware-Menu-Script
- https://github.com/fanoush/bc250_memcfg
- https://github.com/bc250-collective (bc250-acpi-fix, amd_smu_reverse_engineering, bc250_smu_oc, cyan-skillfish-governor)
- https://github.com/GabriWar/bc250-core-cu-unlock , https://github.com/duggasco/bc250-40cu-unlock
- https://gitlab.com/mothenjoyer69/oberon-governor
- https://www.phoronix.com/news/Mesa-25.1-RADV-AMD-BC-250 , https://gitlab.freedesktop.org/mesa/mesa/-/merge_requests/33116
- https://www.phoronix.com/news/Cyan-Skillfish-Linux-AMDGPU-5.15 , https://www.phoronix.com/news/AMD-Cyan-Skillfish-DCN-2.01
- https://github.com/freebsd/drm-kmod-firmware (cyan_skillfish2_* present)
- https://www.computerbase.de/forum/threads/projektvorstellung-spielen-auf-einer-umfunktionierten-ps5-mining-apu-bc-250.2228917/
- https://tildes.net/~comp/1u6u/my_week_with_a_bc_250_or_how_i_made_a_gaming_htpc_with_a_chopped_ps5

## Debug and service headers (owner pointer, 2026-10-21)

Source: <https://elektricm.github.io/amd-bc250-docs/hardware/pinouts/>.

- **J2, JTAG:** unpopulated 20-pin 1.27 mm footprint on the bottom side, described as an AMD HDT+
  debug connector (VDDIO on pins 1 and 19, TCK, TMS, TDI, TDO, TRST_L, PWROK_BUF, DBRDY0-3,
  DBREQ_L, RESET_L, TEST18/19). Full HDT debugging needs AMD's tools and a debug unlock; whether
  this board allows it is unknown. A generic adapter can at least try to read the chain.
- **J4004, SPI:** BIOS flash header for the 16 MB BIOS_A1 chip; never flash SIO1_R (Super I/O).
- **TPMS1, LPC (18-pin, 2.0 mm):** LPC bus signals; candidate for a POST-code card or an LPC UART
  as a serial console, since no UART header is documented.
- **I2C_HEADER1:** PMBus to the Intersil power controllers.
