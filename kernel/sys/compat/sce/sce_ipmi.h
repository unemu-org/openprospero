/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Sony 11.00 IPMI 622. Wire facts: S22; simple mode: t2-ipmi-step3.md.
 * Pointers here are integer ABI values, never kernel or peer VM pointers.
 */
#ifndef _COMPAT_SCE_IPMI_H_
#define _COMPAT_SCE_IPMI_H_

struct sce_ipmi_create { uint64_t object, name, config; };
struct sce_ipmi_session { uint64_t object, config; };
struct sce_ipmi_connect { uint64_t data, size, result, timeout; };
struct sce_ipmi_receive { uint64_t data, capacity, control, optional; };
struct sce_ipmi_invoke {
	uint32_t method, inputs, outputs, reserved;
	uint64_t in, out, result;
	uint32_t mode, pad; /* 0: one simple input/output; 1: descriptor arrays */
};
struct sce_ipmi_reply {
	int32_t result;
	uint32_t count;
	uint64_t buffers;
	uint32_t mode, pad;
};
/* READ 11.00 wrappers I+4850/4920/4a60; no retail C5 capture.
 * The first two reply/get words are method, context (not vice versa);
 * legacy simple mode uses zero for method (I+3bb0). */
struct sce_ipmi_async {
	uint32_t method, event_index;
	uint64_t event_bits;
	uint32_t inputs, reserved;
	uint64_t in, context;
	uint32_t mode, pad;
};
struct sce_ipmi_async_reply {
	uint32_t method, context;
	int32_t result;
	uint32_t count;
	uint64_t data;
	uint32_t mode, pad;
};
struct sce_ipmi_async_get {
	uint32_t method, context;
	uint64_t result;
	uint32_t count, reserved;
	uint64_t buffers;
	uint32_t mode, pad;
};
_Static_assert(sizeof(struct sce_ipmi_async) == 48 &&
    __offsetof(struct sce_ipmi_async, context) == 32 &&
    __offsetof(struct sce_ipmi_async, mode) == 40, "async submit READ layout");
_Static_assert(sizeof(struct sce_ipmi_async_reply) == 32 &&
    __offsetof(struct sce_ipmi_async_reply, data) == 16 &&
    __offsetof(struct sce_ipmi_async_reply, mode) == 24, "async reply READ layout");
_Static_assert(sizeof(struct sce_ipmi_async_get) == 40 &&
    __offsetof(struct sce_ipmi_async_get, buffers) == 24 &&
    __offsetof(struct sce_ipmi_async_get, mode) == 32, "async get READ layout");
struct sce_ipmi_data { uint64_t data, size; };
struct sce_ipmi_buffer { uint64_t data, capacity, actual; };
struct sce_ipmi_control { uint64_t size; uint32_t kind, kid; uint64_t object; };
struct sce_ipmi_server_config {
	uint64_t size, input_size, output_size;
	uint32_t flags[3], pad;
	uint64_t user_data, handler;
};
struct sce_ipmi_client_config {
	uint64_t size;
	uint32_t sync_count, pad0;
	uint64_t sync_input, sync_output;
	uint32_t async_count, pad1;
	uint64_t async_input, async_output;
	uint32_t queues, pad2;
	uint64_t queue_size[32];
	uint32_t parameter, flags;
	uint64_t user_data;
};
struct sce_ipmi_session_config { uint64_t size, user_data; };

#include <compat/sce/sce_ipmi_layout.h>
#ifdef _KERNEL
struct sce_ipmi_owner;
struct proc;
struct thread;
struct orbis_ipmimgr_call_args;
void sce_ipmi_detach(struct sce_ipmi_owner *);
int sys_orbis_ipmimgr_call(struct thread *, struct orbis_ipmimgr_call_args *);
#endif
#endif
