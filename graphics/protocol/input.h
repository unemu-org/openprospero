/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef OPGPU_INPUT_H
#define OPGPU_INPUT_H
/* Device-specific virtio feature bit 0 selects input revision 1 on queue 1.
 * These are authored opgpu wire constants, not a Sony HID report. */
#define OPGPU_PAD_FEATURE 1
#define OPGPU_PAD_POLL 96
#define OPGPU_PAD_STATE 97
#define OPGPU_PAD_REVISION 1
#define OPGPU_PAD_BUTTONS 2147508464
#define OPGPU_PAD_SIZE 40
struct opgpu_pad_frame {
	uint32_t magic;
	uint16_t version, type;
	uint32_t length, seq;
	uint64_t epoch, sample;
	uint32_t buttons;
	uint8_t attached, slot;
	uint16_t revision;
} __attribute__((packed));
_Static_assert(sizeof(struct opgpu_pad_frame) == OPGPU_PAD_SIZE, "opgpu pad wire size");
#endif
