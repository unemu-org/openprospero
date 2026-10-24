/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_HID_H_
#define _COMPAT_SCE_HID_H_
/* READ 11.00 HidControl +0x3b0/+0x420. Padding is uninitialized. */
#define SCE_HID_FOCUS 0x80184808UL
#define SCE_HID_DEVICE_INFO 0x80104801UL
#define SCE_HID_BATTERY 0x8010480cUL
#define SCE_HID_SPARK 0x8010481cUL
#define SCE_HID_NAME 0x8010484bUL
struct sce_hid_focus_request {
	uint32_t selector, padding;
	uint64_t address;
	uint8_t application, reserved[7];
};
struct sce_hid_focus {
	int32_t count;
	int32_t pids[4];
};
_Static_assert(sizeof(struct sce_hid_focus_request) == 24, "HID transport");
_Static_assert(__builtin_offsetof(struct sce_hid_focus_request, address) == 8,
    "HID pointer");
_Static_assert(__builtin_offsetof(struct sce_hid_focus_request, application) == 16,
    "HID application");
_Static_assert(sizeof(struct sce_hid_focus) == 20, "HID focus list");
#ifdef _KERNEL
int sce_hid_load(void);
void sce_hid_unload(void);
bool sce_hid_busy(void);
#endif
#endif
