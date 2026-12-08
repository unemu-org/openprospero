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
#define ORBIS_GC_SUBMIT_FLIP 0xc020810cUL
#define ORBIS_GC_SUBMIT_DONE 0xc0048116UL
#define ORBIS_GC_CLIENT 0xc0048113UL
#define ORBIS_GC_IS_GAME_CLOSED 0xc0048115UL
#define ORBIS_GC_EXCEPTION 0xc0048118UL
#define ORBIS_GC_TCA_CONFIG 0xc004811fUL
#define ORBIS_GC_RING_SIZES 0xc00c8110UL
#define ORBIS_GC_MIP_STATS 0xc0848119UL
#define ORBIS_GC_SUBMIT_STATUS 0xc008811bUL
#define ORBIS_GC_STATUS_VA 0xfe0100000ULL /* MEASURED t6_gc_title_init.expected */
#define ORBIS_GC_CU_MASK 0xc010810bUL
/* S35 compute queues; layouts READ in docs/research/s35-compute-queues.md. */
#define ORBIS_GC_MAP_QUEUE 0xc030810dUL
#define ORBIS_GC_MAP_QUEUE_PRIORITY 0xc030811aUL
#define ORBIS_GC_UNMAP_QUEUE 0xc00c810eUL
#define ORBIS_GC_DING_DONG 0xc010811cUL
#define ORBIS_GC_QUEUES 56 /* virtual queue ids 1..56: 7 global pipes x 8 */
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
struct orbis_gc_submit_flip {
	uint32_t queue, count;
	uint64_t descriptors, token;
	uint32_t zero, pad;
};
/* READ: libSceGnmDriver 11.00; t6-gnm-title-init.md. All fields inline. */
struct orbis_gc_ring_sizes { uint32_t esgs, gsvs, reserved; };
struct orbis_gc_mip_stats { uint32_t operation, address, limit, control, reserved[29]; };
struct orbis_gc_cu_mask { uint32_t mask[4]; };
/* READ libSceGnmDriver 11.00 +0x5a30/+0x5bc0. Nothing is copied back. */
struct orbis_gc_map_queue {
	uint32_t me, pipe, queue, vqid;
	uint64_t ring, rptr, doorbell; /* doorbell: base VA of the /dev/gc page */
	uint32_t ring_log2; /* log2 of the ring size in dwords */
	uint32_t priority; /* 0xc030811a only; stack garbage for 0xc030810d */
};
/* READ +0x5d50 (unmap) and +0x61a0 (doorbell ioctl, offset in dwords). */
struct orbis_gc_unmap_queue { uint32_t me, pipe, queue; };
struct orbis_gc_ding_dong { uint32_t me, pipe, queue, offset; };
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
_Static_assert(sizeof(struct orbis_gc_submit_flip) == 32, "submit flip");
_Static_assert(sizeof(struct orbis_gc_ring_sizes) == 12, "ring sizes");
_Static_assert(sizeof(struct orbis_gc_mip_stats) == 132, "mip stats");
_Static_assert(sizeof(struct orbis_gc_cu_mask) == 16, "CU mask");
_Static_assert(sizeof(struct orbis_gc_map_queue) == 48, "map queue");
_Static_assert(sizeof(struct orbis_gc_unmap_queue) == 12, "unmap queue");
_Static_assert(sizeof(struct orbis_gc_ding_dong) == 16, "ding dong");
_Static_assert(sizeof(struct orbis_dce_request) == 48, "request");
_Static_assert(sizeof(struct orbis_dce_buffer) == 48, "buffer");
_Static_assert(sizeof(struct orbis_dce_flip) == 72, "flip");
_Static_assert(sizeof(struct orbis_dce_event_page) == 88, "event page");
#ifdef _KERNEL
/* File/queue metadata uses graphics sx; lock order graphics -> aspace -> VM.
 * Admission reserves preparing/queued/running ownership in aspace.gpu_busy,
 * copies descriptors and retains an immutable export plan and image reference.
 * Workers and synchronous controls drop graphics/aspace sx across transport.
 * VM revocation closes admission and drains ownership without these locks;
 * accepted workers must remain runnable through that drain.
 * Nothing below graphics_ioctl() sleeps on the copying-fork gate: graphics
 * code takes aspace sx only through orbis_graphics_aspace_xlock() or
 * sce_aspace_xlock_nowait() and unwinds with ERESTART; graphics_ioctl()
 * awaits the gate owning nothing. Graphics sx, image controls, gpu_busy and
 * DCE nodes are thus never held across a gate wait, and uninterruptible
 * reacquisitions and control waits never wait for a fork in progress. */
enum orbis_graphics_kind { ORBIS_GC, ORBIS_GBASE, ORBIS_DCE };
struct file;
struct thread;
struct sce_proc;
struct sce_aspace;
struct orbis_dce_live;
struct orbis_graphics_port {
	bool open, labels, blank, retiring;
	unsigned attributes, buffers, pipe;
	int rate;
	uint32_t pending;
	uint64_t attribute_data[4][6];
	struct orbis_dce_buffer buffer_data[16];
	uint64_t label_base;
	struct orbis_dce_live *live;
};
/* One mapped compute queue of a /dev/gc file; graphics sx. */
enum orbis_gc_queue_state { ORBIS_GC_QUEUE_FREE, ORBIS_GC_QUEUE_BUSY, ORBIS_GC_QUEUE_MAPPED };
struct orbis_gc_queue {
	struct sce_proc *image; /* retained owner, including inherited last close */
	enum orbis_gc_queue_state state;
	uint32_t dwords; /* ring size */
	uint32_t ctx; /* runtime context it was announced to; 0: none */
	uint64_t epoch, doorbell; /* doorbell: this queue's word */
};
struct orbis_graphics_file {
	struct sce_aspace *owner;
	vm_object_t ram;
	enum orbis_graphics_kind kind;
	struct orbis_graphics_port port[4];
	unsigned event_pages;
	uint64_t submits, ibs, bytes;
	/* ASSUMED admission record, in 256-byte units; no hardware allocation. */
	struct orbis_gc_ring_sizes ring_sizes;
	unsigned last_count;
	struct orbis_gc_ib last[ORBIS_GPU_IB_MAX];
	struct orbis_gc_queue queue[ORBIS_GC_QUEUES];
};
void orbis_graphics_enter(void);
void orbis_graphics_leave(void);
int orbis_graphics_load(void);
void orbis_graphics_unload(void);
bool orbis_graphics_busy(void);
bool orbis_graphics_device(struct file *);
int orbis_graphics_range(struct thread *, uint64_t, uint64_t, int, bool);
/* ERESTART, without waiting, on a closed gate while graphics sx is held. */
int orbis_graphics_aspace_xlock(struct sce_aspace *);
void orbis_graphics_trace(enum orbis_graphics_kind, const char *, uint64_t, uint64_t *);
int orbis_gc_ioctl(struct orbis_graphics_file *, u_long, void *, struct thread *);
/* Graphics sx held; dropped across the runtime message (gc_queue.c). */
int orbis_gc_queue_ioctl(struct orbis_graphics_file *, u_long, void *, struct thread *);
void orbis_gc_queue_destroy(struct orbis_graphics_file *);
void orbis_gc_queue_watch(struct sce_proc *, unsigned, uint64_t);
int orbis_gc_kick(struct thread *, unsigned, uint32_t, uint64_t);
int orbis_gc_forward(struct thread *, const struct orbis_gc_ib *, unsigned, unsigned);
int orbis_gc_forward_flip(struct thread *, const struct orbis_gc_ib *, unsigned, unsigned, uint64_t);
bool orbis_gpu_attached(void);
int orbis_gpu_context(struct thread *);
int orbis_gpu_scanout(struct thread *, uint64_t, uint64_t);
int orbis_gpu_scanout_revoke(struct sce_proc *, uint64_t, uint64_t);
int orbis_gpu_send(uint64_t, uint32_t, uint16_t, const void *, size_t, uint64_t,
    void (*)(void *, const void *, size_t), void *);
/* Accepted FIFO work retries unpublished C0 capacity refusals through detach. */
int orbis_gpu_send_owned(struct sce_proc *, uint64_t, uint32_t, uint16_t,
    const void *, size_t, uint64_t, void (*)(void *, const void *, size_t), void *);
int orbis_dce_live_open(struct orbis_graphics_file *, struct thread *, unsigned);
void orbis_dce_live_close(struct orbis_graphics_port *);
void orbis_dce_destroy(struct orbis_graphics_file *);
void orbis_dce_detach(struct sce_proc *);
/* Graphics sx held; release unclaimed tokens without retiring live ports. */
void orbis_dce_cancel_unclaimed(struct sce_proc *);
int orbis_dce_bind(struct orbis_graphics_port *, struct thread *, uint64_t);
int orbis_dce_access(struct orbis_graphics_port *, struct thread *);
uint32_t orbis_dce_label_map(struct sce_proc *, uint64_t, uint64_t);
int orbis_dce_unregister(struct orbis_graphics_port *, unsigned);
int orbis_dce_register(struct orbis_graphics_port *, struct thread *, const struct orbis_dce_buffer *);
int orbis_dce_flip(struct orbis_graphics_port *, struct thread *, const struct orbis_dce_flip *);
int orbis_dce_take(struct thread *, uint64_t);
int orbis_dce_surface(struct thread *, uint64_t, uint64_t *, uint64_t *,
    uint64_t *, uint64_t *);
int orbis_dce_take_flip(struct thread *, uint64_t);
void orbis_dce_status(struct orbis_graphics_port *, uint8_t *);
void orbis_dce_vblank_status(struct orbis_graphics_port *, uint8_t *);
/* Called with graphics sx; controls close admission and drain outside it. */
void orbis_gpu_control_begin(struct sce_proc *);
void orbis_gpu_control_end(struct sce_proc *);
void orbis_graphics_wait(void *);
int orbis_gpu_flip(struct thread *, uint64_t);
int orbis_gc_service_load(void);
void orbis_gc_service_unload(void);
int orbis_dce_finish_image(struct sce_proc *, uint64_t, uint64_t, bool);
void orbis_gc_detach(struct sce_proc *);
bool orbis_gc_pinned(void);
int orbis_gbase_ioctl(u_long, void *);
void orbis_gbase_reset(void);
int orbis_dce_ioctl(struct orbis_graphics_file *, u_long, void *, struct thread *);
#endif
#endif
