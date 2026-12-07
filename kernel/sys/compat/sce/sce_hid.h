/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef _COMPAT_SCE_HID_H_
#define _COMPAT_SCE_HID_H_
/* READ 11.00 HidControl +0x3b0/+0x420. Padding is uninitialized. */
#define SCE_HID_FOCUS 0x80184808UL
#define SCE_HID_DEVICE_INFO 0x80104801UL
#define SCE_HID_REGISTER 0x800c4802UL
#define SCE_HID_UNREGISTER 0x80084803UL
#define SCE_HID_CONNECT_PORT 0x80084805UL
#define SCE_HID_DISCONNECT_PORT 0x80084806UL
#define SCE_HID_CONNECT_HANDLE 0x800c480aUL
#define SCE_HID_DISCONNECT_HANDLE 0x800c480bUL
#define SCE_HID_SET_HANDLE_STATE 0x800c480dUL
#define SCE_HID_READ_PAD 0x8030482eUL
#define SCE_HID_READ_KEYBOARD 0x80204814UL
/* READ libSceKeyboard 11.00 +0xa30: count bit31 selects state reads.
 * There are no raw reports when the logical keyboard is disconnected. */
struct sce_hid_keyboard_read_request {
	uint32_t handle, padding4;
	uint64_t samples;
	uint32_t count, padding20;
	uint64_t device_key;
};
_Static_assert(sizeof(struct sce_hid_keyboard_read_request) == 32,
    "HID keyboard read outer");
_Static_assert(__builtin_offsetof(struct sce_hid_keyboard_read_request, device_key) == 24,
    "HID keyboard device key pointer");
/* READ libScePsm +0x29cd3: PS input, distinct from Intercepted bit31. */
#define SCE_HID_RAW_PAD_PS 0x00010000U
/* READ Pad +0xf96..+0xfdd. Padding is not an input field. */
struct sce_hid_read_request {
	uint32_t handle, padding4;
	uint64_t samples;
	uint32_t count, padding20;
	uint64_t device_key, conversion;
	uint32_t flags, padding44;
};
/* READ stride/timestamp/buttons/axes; ASSUMED virtual neutral payload and
 * conversion selector. Retail round3 corrected-registration capture pending. */
struct sce_hid_raw_sample {
	uint64_t timestamp;
	uint32_t opaque8, buttons;
	uint8_t sticks[4], triggers[2], opaque22[146];
};
_Static_assert(sizeof(struct sce_hid_read_request) == 48, "HID read outer");
_Static_assert(__builtin_offsetof(struct sce_hid_read_request, samples) == 8,
    "HID read samples");
_Static_assert(__builtin_offsetof(struct sce_hid_read_request, device_key) == 24,
    "HID read key output");
_Static_assert(__builtin_offsetof(struct sce_hid_read_request, flags) == 40,
    "HID read flags");
_Static_assert(sizeof(struct sce_hid_raw_sample) == 168, "HID internal stride");
_Static_assert(__builtin_offsetof(struct sce_hid_raw_sample, buttons) == 12,
    "HID internal buttons");
/* READ HidControl +0x210/+0x270/+0x790; SysCore supplies target PID,
 * registration handle, then encoded port / -1 / state (0 or 1). */
struct sce_hid_handle_request {
	int32_t pid;
	uint32_t handle, value;
};
_Static_assert(sizeof(struct sce_hid_handle_request) == 12,
    "HID handle transport");
#define SCE_HID_DISABLE_VIBRATION 0x80084827UL
/* READ SysCore standard/dedicated Pad allocations, not classes or handles. */
#define SCE_HID_PAD_PORT_BASE 0x10020000U
#define SCE_HID_DS4_PORT_BASE 0x10000000U
#define SCE_HID_PAD_PORTS 24U
#define SCE_HID_PAD_ROUTES (2 * SCE_HID_PAD_PORTS)
struct sce_hid_port_request {
	uint32_t device_id, port;
};
struct sce_hid_vibration_request {
	uint32_t device_id, disabled;
};
_Static_assert(sizeof(struct sce_hid_port_request) == 8, "HID port transport");
_Static_assert(sizeof(struct sce_hid_vibration_request) == 8,
    "HID vibration transport");
#define SCE_HID_CONTROLLER_INFO 0x8010480eUL
#define SCE_HID_CALIBRATION 0x80104823UL
#define SCE_HID_CALIBRATION_RATIOS 0x80104831UL
/* READ Pad +0x8d10/+0x7cb0 consume five u16 words. ASSUMED reply extent
 * is this consumer minimum; nominal virtual values, not factory data. */
struct sce_hid_calibration_ratios {
	uint16_t opaque0, gyro_numerator, gyro_denominator;
	uint16_t accel_numerator, accel_denominator;
};
_Static_assert(sizeof(struct sce_hid_calibration_ratios) == 10,
    "HID assumed calibration ratio extent");
/* ASSUMED virtual identities, never copied from a physical controller. */
#define SCE_HID_PAD_KEY 2U
#define SCE_HID_PAD_PAIR 0x1234U
struct sce_hid_registration {
	uint32_t device_id, selector, index;
};
struct sce_hid_unregistration {
	uint32_t selector, handle;
};
/* MEASURED extents/offsets; field interpretations READ or OPEN: s27-setup.md.
 * Key and identity are distinct from an ioctl registration handle. */
struct sce_hid_pad_info {
	uint8_t type, reserved1[3];
	uint32_t device_id;
	uint64_t identity;
	uint16_t vendor, product, detail20;
	uint8_t pair22, pair23, reserved24[12];
	uint32_t flags, detail40;
	uint8_t reserved44[8];
	uint32_t touch_density;
	uint16_t touch_width, touch_height;
	uint8_t deadzone_left, deadzone_right, reserved62[2];
};
struct sce_hid_pad_calibration {
	int16_t gyro_bias[3], gyro_plus[3], gyro_minus[3];
	int16_t speed_plus, speed_minus;
	int16_t accel_plus[3], accel_minus[3], detail34, detail36[3];
};
_Static_assert(sizeof(struct sce_hid_registration) == 12, "HID registration");
_Static_assert(sizeof(struct sce_hid_pad_info) == 64, "HID measured info");
_Static_assert(__builtin_offsetof(struct sce_hid_pad_info, identity) == 8,
    "HID identity");
_Static_assert(__builtin_offsetof(struct sce_hid_pad_info, pair22) == 22,
    "HID pairing");
_Static_assert(__builtin_offsetof(struct sce_hid_pad_info, flags) == 36,
    "HID flags");
_Static_assert(sizeof(struct sce_hid_pad_calibration) == 42,
    "HID measured calibration");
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
void sce_hid_app_focus(struct prison *, struct sce_hid_focus *);
/* Internal authored state, NOT a Sony report/USB format. Only the measured
 * button subset is admitted. No userspace feed or test ioctl is exposed. */
#define SCE_HID_PAD_BUTTONS 0x800060f0U
#define SCE_HID_PAD_PS 0x80000000U
/* PAD_PS is the authored action marker retained from the title observation,
 * not the raw report's PS bit. The serializer translates that namespace. */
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
