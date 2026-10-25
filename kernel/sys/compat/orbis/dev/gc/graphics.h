/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * S26 boot devices. Caller layouts: docs/research/t2-gc-dce-boot.md.
 */
#ifndef _ORBIS_GRAPHICS_H_
#define _ORBIS_GRAPHICS_H_
#define ORBIS_GPU_PAGE 0x4000
#define ORBIS_GPU_IB_MAX 256
#define ORBIS_GC_PREPARE 0xc0088101UL
#define ORBIS_GC_SUBMIT 0xc0108102UL
#define ORBIS_GC_CLIENT 0xc0048113UL
#define ORBIS_GC_EXCEPTION 0xc0048118UL
#define ORBIS_GBASE_CLOCK 0xc0304510UL
#define ORBIS_GBASE_GET_PSTATE 0x40084516UL
#define ORBIS_GBASE_SET_PSTATE 0xc0044511UL
#define ORBIS_DCE_REQUEST 0xc0308203UL
#define ORBIS_DCE_ATTRIBUTE 0xc0308207UL
#define ORBIS_DCE_BUFFER 0xc0308206UL
#define ORBIS_DCE_FLIP 0xc0488204UL
#define ORBIS_DCE_EVENT_PAGE 0xc0588212UL
struct orbis_gc_ib { uint32_t header, low, high, words; };
struct orbis_gc_submit { uint32_t queue, count; uint64_t descriptors; };
struct orbis_dce_request { uint32_t op, pad; uint64_t handle, a, b, c, d; };
struct orbis_dce_buffer {
	uint64_t handle;
	uint32_t index, attribute;
	uint64_t address, right, stereo, reserved;
};
struct orbis_dce_flip {
	uint64_t handle, index;
	uint32_t mode, pad;
	uint64_t argument, reserved0;
	uint32_t eop, pad1;
	uint64_t token_out, reserved1, status_out;
};
struct orbis_dce_event_page {
	uint32_t op, port;
	uint64_t offset, size, reserved[8];
};
_Static_assert(sizeof(struct orbis_gc_ib) == 16, "IB");
_Static_assert(sizeof(struct orbis_gc_submit) == 16, "submit");
_Static_assert(sizeof(struct orbis_dce_request) == 48, "request");
_Static_assert(sizeof(struct orbis_dce_buffer) == 48, "buffer");
_Static_assert(sizeof(struct orbis_dce_flip) == 72, "flip");
_Static_assert(sizeof(struct orbis_dce_event_page) == 88, "event page");
#ifdef _KERNEL
/* All mutable file/platform state is protected by graphics sx. Lock order:
 * graphics sx -> aspace sx -> VM map. Both sx acquisitions must be
 * interruptible for fork1's SINGLE_BOUNDARY. mmap reads immutable fields. */
enum orbis_graphics_kind { ORBIS_GC, ORBIS_GBASE, ORBIS_DCE };
struct file;
struct orbis_graphics_port {
	bool open, labels, blank;
	unsigned attributes, buffers, pipe;
	int rate;
	uint32_t pending;
};
struct orbis_graphics_file {
	struct sce_aspace *owner;
	vm_object_t ram;
	enum orbis_graphics_kind kind;
	struct orbis_graphics_port port[4];
	unsigned event_pages;
	uint64_t submits, ibs, bytes;
	unsigned last_count;
	struct orbis_gc_ib last[ORBIS_GPU_IB_MAX];
};
int orbis_graphics_load(void);
void orbis_graphics_unload(void);
bool orbis_graphics_busy(void);
bool orbis_graphics_device(struct file *);
int orbis_graphics_range(struct thread *, uint64_t, uint64_t, int, bool);
void orbis_graphics_trace(enum orbis_graphics_kind, const char *, uint64_t, uint64_t *);
int orbis_gc_ioctl(struct orbis_graphics_file *, u_long, void *, struct thread *);
int orbis_gbase_ioctl(u_long, void *);
void orbis_gbase_reset(void);
int orbis_dce_ioctl(struct orbis_graphics_file *, u_long, void *, struct thread *);
#endif
#endif
