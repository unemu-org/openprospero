/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_MBUS_H_
#define _COMPAT_SCE_MBUS_H_
/* READ SysCore 11.00; provenance and ASSUMED values: s27-mbus.md. */
#define SCE_MBUS_INFO 0xc0288c01UL
#define SCE_MBUS_SUSPEND 0xc0108c02UL
#define SCE_MBUS_PROPERTY 0xc1108c03UL
#define SCE_MBUS_USB_POWER 0xc0188c04UL
struct sce_mbus_event {
	uint32_t bus, status;
	uint64_t device;
	uint32_t selector, usage;
	uint8_t reserved[24];
};
struct sce_mbus_info {
	uint64_t device;
	uint32_t selector, bus;
	uint8_t reserved[12];
	uint16_t detail28, detail30, detail32, vendor, product, detail38;
};
_Static_assert(sizeof(struct sce_mbus_event) == 48, "Mbus event size");
_Static_assert(__builtin_offsetof(struct sce_mbus_event, device) == 8,
    "Mbus event local key");
_Static_assert(__builtin_offsetof(struct sce_mbus_event, selector) == 16,
    "Mbus event selector");
_Static_assert(__builtin_offsetof(struct sce_mbus_event, usage) == 20,
    "Mbus event usage selector");
_Static_assert(sizeof(struct sce_mbus_info) == 40, "Mbus info size");
_Static_assert(__builtin_offsetof(struct sce_mbus_info, vendor) == 34,
    "Mbus vendor offset");
_Static_assert(__builtin_offsetof(struct sce_mbus_info, product) == 36,
    "Mbus product offset");
#ifdef _KERNEL
int sce_mbus_load(void);
void sce_mbus_unload(void);
bool sce_mbus_busy(void);
#endif
#endif
