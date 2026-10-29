/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_HID_H_
#define _COMPAT_SCE_HID_H_
/* READ 11.00 HidControl +0x3b0/+0x420. Padding is uninitialized. */
#define SCE_HID_FOCUS 0x80184808UL
#define SCE_HID_DEVICE_INFO 0x80104801UL
#define SCE_HID_BATTERY 0x8010480cUL
#define SCE_HID_SPARK 0x8010481cUL
#define SCE_HID_NAME 0x8010484bUL
#define SCE_HID_IDLE 0x8010480fUL
#define SCE_HID_PRIVILEGE 0x80084809UL
/* READ libScePad 11.00 +0x6070/+0x5f40. Not device-id queries. */
struct sce_hid_idle_request {
	uint64_t address;
	uint32_t selector, padding;
};
struct sce_hid_privilege_request {
	uint32_t selector, level;
};
struct sce_hid_device_request {
	uint32_t device_id, subtype;
	uint64_t address;
};
_Static_assert(sizeof(struct sce_hid_idle_request) == 16, "HID idle transport");
_Static_assert(__builtin_offsetof(struct sce_hid_idle_request, selector) == 8,
    "HID idle selector");
_Static_assert(sizeof(struct sce_hid_privilege_request) == 8, "HID privilege");
_Static_assert(sizeof(struct sce_hid_device_request) == 16, "HID device query");
_Static_assert(__builtin_offsetof(struct sce_hid_device_request, address) == 8,
    "HID device pointer");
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
struct prison;
struct sce_proc;
/* Internal authored state, NOT a Sony report/USB format. Only the measured
 * button subset is admitted. No userspace feed or test ioctl is exposed. */
#define SCE_HID_PAD_BUTTONS 0x800060f0U
#define SCE_HID_PAD_PS 0x80000000U
#define SCE_HID_PAD_CLIENTS 64
#define SCE_HID_PAD_HISTORY 64
struct sce_hid_pad_sample {
	uint64_t sequence, generation, time_us;
	uint32_t buttons;
	bool attached;
};
/* Caller holds pr alive for the entire client lifetime and authorizes/binds
 * its session before calling. Caller must hold a module dependency/reference.
 * Handles are kernel-only, globally unique for this module lifetime. APIs
 * sleep; do not call from interrupt context. Every output is kernel memory.
 * read(history=true): EAGAIN if empty; EOVERFLOW resynchronizes the cursor
 * so the next read returns the latest state. Errors leave output untouched. */
int sce_hid_pad_set(struct prison *, bool, uint32_t);
int sce_hid_pad_client_open(struct prison *, uint64_t *);
int sce_hid_pad_client_close(struct prison *, uint64_t);
int sce_hid_pad_read(struct prison *, uint64_t, bool,
    struct sce_hid_pad_sample *);
/* Install once on a live client. Under the domain mutex, first deliver the
 * current snapshot, then only attachment changes. Callback must not sleep,
 * allocate, copy userspace memory or reenter HID. Client close synchronizes
 * with callbacks; caller keeps arg alive until close returns. */
typedef void sce_hid_pad_notify_t(void *, const struct sce_hid_pad_sample *);
int sce_hid_pad_subscribe(struct prison *, uint64_t, sce_hid_pad_notify_t *,
    void *);
void sce_hid_detach(struct sce_proc *);
int sce_hid_load(void);
void sce_hid_unload(void);
bool sce_hid_busy(void);
#endif
#endif
