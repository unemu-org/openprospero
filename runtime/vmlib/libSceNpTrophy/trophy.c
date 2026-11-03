/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * In-process title trophy replacement (ADR-017, op-q8o.17).
 * Argument order / constants: docs/research/t6-vm-trophy-library.md.
 * No service, storage, allocation, libc or libkernel dependency.
 */
#include "trophy.h"

#define E(n) SCE_NP_TROPHY_ERROR_ ## n
#define INITIALIZED() do { if (!__atomic_load_n(&ready, __ATOMIC_ACQUIRE)) \
	return (E(NOT_INITIALIZED)); } while (0)
#define IDS(c, h) do { if ((c) == -1) return (E(INVALID_CONTEXT)); \
	if ((h) == -1) return (E(INVALID_HANDLE)); } while (0)

static struct {
	int32_t id, user;
	uint32_t label;
	int registered;
} contexts[8];
static int32_t handles[4];
static uint32_t last_id;
static unsigned char state_lock, ready;
_Static_assert(__atomic_always_lock_free(1, 0), "atomics must not import libatomic");
_Static_assert(sizeof(size_t) == 8, "Orbis size_t width");

/* Mach-O spelling is only for native host tests; Orbis uses the ELF section. */
#ifdef __APPLE__
__attribute__((section("__DATA,__trophy_param"), aligned(8), used))
#else
__attribute__((section(".data.sce_module_param"), aligned(8), used))
#endif
static struct trophy_module_param module_param = {
	.size = sizeof(module_param), .magic = 0x3c13f4bf, .version = 2,
	.sdk_version = 0x11008001,
};

static void
lock(void)
{
	while (__atomic_test_and_set(&state_lock, __ATOMIC_ACQUIRE))
		;
}

static int
finish(int result)
{
	__atomic_clear(&state_lock, __ATOMIC_RELEASE);
	return (result);
}

/* The second ready check serializes a call racing DT_FINI. */
static int
enter(void)
{
	lock();
	if (!__atomic_load_n(&ready, __ATOMIC_RELAXED))
		return (finish(E(NOT_INITIALIZED)));
	return (0);
}

static void
zero(void *ptr, size_t len)
{
	unsigned char *p = ptr;

	while (len-- != 0)
		*p++ = 0;
}

static int
context_index(int32_t id)
{
	for (unsigned i = 0; i < sizeof(contexts) / sizeof(contexts[0]); i++)
		if (contexts[i].id != 0 && contexts[i].id == id)
			return ((int)i);
	return (-1);
}

static int
handle_index(int32_t id)
{
	for (unsigned i = 0; i < sizeof(handles) / sizeof(handles[0]); i++)
		if (handles[i] != 0 && handles[i] == id)
			return ((int)i);
	return (-1);
}

/* Called with the lock held. Handle lookup precedes context lookup (HC). */
static int
pair(int32_t context, int32_t handle, int registered)
{
	int index;

	if (handle_index(handle) < 0)
		return (E(INVALID_HANDLE));
	index = context_index(context);
	if (index < 0)
		return (E(INVALID_CONTEXT));
	if (registered && !contexts[index].registered)
		return (E(NOT_REGISTERED));
	return (0);
}

static int
new_id(void)
{
	/* A single namespace prevents context/handle collisions; never wrap. */
	if (last_id == INT32_MAX)
		return (E(EXCEEDS_MAX));
	return ((int)++last_id);
}

static int
group_valid(int32_t group)
{
	return (group == -1 || (uint32_t)group < 32);
}

int
trophy_init(size_t size, const void *args, void *callback)
{
	(void)size;
	(void)args;
	(void)callback;
	lock();
	/* Zero-initialized on mapping; repeated init must not destroy live IDs. */
	__atomic_store_n(&ready, 1, __ATOMIC_RELEASE);
	return (finish(0));
}

int
trophy_fini(size_t size, const void *args, void *callback)
{
	(void)size;
	(void)args;
	(void)callback;
	lock();
	__atomic_store_n(&ready, 0, __ATOMIC_RELEASE);
	zero(contexts, sizeof(contexts));
	zero(handles, sizeof(handles));
	/* Retain the high-water mark if this mapping is initialized again. */
	return (finish(0));
}

int
sceNpTrophyCreateContext(int32_t *out, int32_t user, uint32_t label,
    uint64_t options)
{
	int slot = -1, id, error;

	INITIALIZED();
	if (out == NULL)
		return (E(INVALID_ARGUMENT));
	if (options != 0)
		return (E(INVALID_ARGUMENT));
	if (user == -1)
		return (E(INVALID_USER_ID));
	if (label > 99)
		return (E(INVALID_NP_SERVICE_LABEL));
	*out = -1;
	if ((error = enter()) != 0)
		return (error);
	for (unsigned i = 0; i < 8; i++)
		if (contexts[i].id == 0)
			slot = (int)i;
	if (slot < 0)
		return (finish(E(CONTEXT_EXCEEDS_MAX)));
	for (unsigned i = 0; i < 8; i++)
		if (contexts[i].id != 0 && contexts[i].user == user &&
		    contexts[i].label == label)
			return (finish(E(CONTEXT_ALREADY_EXISTS)));
	if ((id = new_id()) < 0)
		return (finish(id));
	contexts[slot].id = id;
	contexts[slot].user = user;
	contexts[slot].label = label;
	contexts[slot].registered = 0;
	*out = id;
	return (finish(0));
}

int
sceNpTrophyDestroyContext(int32_t context)
{
	int index, error;

	INITIALIZED();
	if (context == -1)
		return (E(INVALID_CONTEXT));
	if ((error = enter()) != 0)
		return (error);
	index = context_index(context);
	if (index < 0)
		return (finish(E(INVALID_CONTEXT)));
	zero(&contexts[index], sizeof(contexts[index]));
	return (finish(0));
}

int
sceNpTrophyCreateHandle(int32_t *out)
{
	int slot = -1, id, error;

	INITIALIZED();
	if (out == NULL)
		return (E(INVALID_ARGUMENT));
	*out = -1;
	if ((error = enter()) != 0)
		return (error);
	for (unsigned i = 0; i < 4; i++)
		if (handles[i] == 0)
			slot = (int)i;
	if (slot < 0)
		return (finish(E(HANDLE_EXCEEDS_MAX)));
	if ((id = new_id()) < 0)
		return (finish(id));
	handles[slot] = id;
	*out = id;
	return (finish(0));
}

/* Abort is an inert ADR-017 operation after the retail handle checks. */
static int
handle_operation(int32_t handle, int destroy)
{
	int index, error;

	INITIALIZED();
	if (handle == -1)
		return (E(INVALID_HANDLE));
	if ((error = enter()) != 0)
		return (error);
	index = handle_index(handle);
	if (index < 0)
		return (finish(E(INVALID_HANDLE)));
	if (destroy)
		handles[index] = 0;
	return (finish(0));
}

int
sceNpTrophyDestroyHandle(int32_t handle)
{
	return (handle_operation(handle, 1));
}

int
sceNpTrophyAbortHandle(int32_t handle)
{
	return (handle_operation(handle, 0));
}

static int
icon(int32_t context, int32_t handle, void *buffer, size_t *size)
{
	int error;

	if (size == NULL || (buffer != NULL && *size == 0))
		return (E(INVALID_ARGUMENT));
	if ((error = enter()) != 0)
		return (error);
	error = pair(context, handle, 0);
	return (finish(error != 0 ? error : E(ICON_FILE_NOT_FOUND)));
}

int
sceNpTrophyGetGameIcon(int32_t context, int32_t handle, void *buffer, size_t *size)
{
	INITIALIZED();
	IDS(context, handle);
	/* Self binding uses the same dynlib recipe/PLT as other own modules. */
	return (sceNpTrophyGetGroupIcon(context, handle, -1, buffer, size));
}

int
sceNpTrophyGetGroupIcon(int32_t context, int32_t handle, int32_t group,
    void *buffer, size_t *size)
{
	INITIALIZED();
	IDS(context, handle);
	if (!group_valid(group))
		return (E(INVALID_GROUP_ID));
	return (icon(context, handle, buffer, size));
}

int
sceNpTrophyGetTrophyIcon(int32_t context, int32_t handle, int32_t trophy,
    void *buffer, size_t *size)
{
	INITIALIZED();
	IDS(context, handle);
	if ((uint32_t)trophy > 127)
		return (E(INVALID_TROPHY_ID));
	return (icon(context, handle, buffer, size));
}

/* Size fields were checked by the caller and must be kept on success. */
static void
clear_payload(void *record, size_t size)
{
	if (record != NULL)
		zero((unsigned char *)record + 8, size - 8);
}

int
sceNpTrophyGetGameInfo(int32_t context, int32_t handle,
    struct trophy_game_details *details, struct trophy_game_data *data)
{
	int error;

	INITIALIZED();
	IDS(context, handle);
	if (details == NULL && data == NULL)
		return (E(INVALID_ARGUMENT));
	if (details != NULL && details->size != sizeof(*details))
		return (E(INVALID_ARGUMENT));
	if (data != NULL && data->size != sizeof(*data))
		return (E(INVALID_ARGUMENT));
	if ((error = enter()) != 0)
		return (error);
	if ((error = pair(context, handle, 1)) == 0) {
		clear_payload(details, sizeof(*details));
		clear_payload(data, sizeof(*data));
	}
	return (finish(error));
}

int
sceNpTrophyGetGroupInfo(int32_t context, int32_t handle, int32_t group,
    struct trophy_group_details *details, struct trophy_group_data *data)
{
	int error;

	INITIALIZED();
	IDS(context, handle);
	if (!group_valid(group))
		return (E(INVALID_GROUP_ID));
	if (details == NULL && data == NULL)
		return (E(INVALID_ARGUMENT));
	if (details != NULL && details->size != sizeof(*details))
		return (E(INVALID_ARGUMENT));
	if (data != NULL && data->size != sizeof(*data))
		return (E(INVALID_ARGUMENT));
	if ((error = enter()) != 0)
		return (error);
	if ((error = pair(context, handle, 1)) == 0) {
		clear_payload(details, sizeof(*details));
		clear_payload(data, sizeof(*data));
		if (details != NULL)
			details->group_id = group;
		if (data != NULL)
			data->group_id = group;
	}
	return (finish(error));
}

int
sceNpTrophyGetTrophyInfo(int32_t context, int32_t handle, int32_t trophy,
    struct trophy_details *details, struct trophy_data *data)
{
	int error;

	INITIALIZED();
	IDS(context, handle);
	if ((uint32_t)trophy > 127)
		return (E(INVALID_TROPHY_ID));
	if (details == NULL && data == NULL)
		return (E(INVALID_ARGUMENT));
	if (details != NULL && details->size != sizeof(*details))
		return (E(INVALID_ARGUMENT));
	if (data != NULL && data->size != sizeof(*data))
		return (E(INVALID_ARGUMENT));
	if ((error = enter()) != 0)
		return (error);
	if ((error = pair(context, handle, 1)) == 0) {
		clear_payload(details, sizeof(*details));
		clear_payload(data, sizeof(*data));
		if (details != NULL)
			details->trophy_id = trophy;
		if (data != NULL)
			data->trophy_id = trophy;
	}
	return (finish(error));
}

int
sceNpTrophyRegisterContext(int32_t context, int32_t handle, uint64_t options)
{
	int error, index;

	INITIALIZED();
	IDS(context, handle);
	if (options != 0)
		return (E(INVALID_ARGUMENT));
	if ((error = enter()) != 0)
		return (error);
	if ((error = pair(context, handle, 0)) != 0)
		return (finish(error));
	index = context_index(context);
	if (contexts[index].registered)
		return (finish(E(ALREADY_REGISTERED)));
	contexts[index].registered = 1;
	return (finish(0));
}

int
sceNpTrophyCaptureScreenshot(int32_t handle,
    const struct trophy_screenshot_target *targets, uint32_t count)
{
	int error;

	INITIALIZED();
	if (handle == -1)
		return (E(INVALID_HANDLE));
	if (count > 4)
		return (E(INVALID_ARGUMENT));
	if (count != 0 && targets == NULL)
		return (E(INVALID_ARGUMENT));
	for (uint32_t i = 0; i < count; i++) {
		if (targets[i].context == -1)
			return (E(INVALID_CONTEXT));
		if ((uint32_t)targets[i].trophy_id > 127)
			return (E(INVALID_TROPHY_ID));
	}
	if ((error = enter()) != 0)
		return (error);
	if (handle_index(handle) < 0)
		return (finish(E(INVALID_HANDLE)));
	for (uint32_t i = 0; i < count; i++)
		if (context_index(targets[i].context) < 0)
			return (finish(E(INVALID_CONTEXT)));
	return (finish(0));
}

int
sceNpTrophyShowTrophyList(int32_t context, int32_t handle)
{
	int error;

	INITIALIZED();
	IDS(context, handle);
	if ((error = enter()) != 0)
		return (error);
	return (finish(pair(context, handle, 0)));
}

int
sceNpTrophyUnlockTrophy(int32_t context, int32_t handle, int32_t trophy,
    int32_t *platinum)
{
	int error;

	INITIALIZED();
	IDS(context, handle);
	if ((uint32_t)trophy > 127)
		return (E(INVALID_TROPHY_ID));
	if (platinum == NULL)
		return (E(INVALID_ARGUMENT));
	*platinum = -1;
	if ((error = enter()) != 0)
		return (error);
	return (finish(pair(context, handle, 1)));
}

int
sceNpTrophyGetTrophyUnlockState(int32_t context, int32_t handle,
    struct trophy_unlock_flags *flags, uint32_t *count)
{
	int error;

	INITIALIZED();
	IDS(context, handle);
	if (flags == NULL && count == NULL)
		return (E(INVALID_ARGUMENT));
	if ((error = enter()) != 0)
		return (error);
	if ((error = pair(context, handle, 1)) == 0) {
		if (flags != NULL)
			zero(flags, sizeof(*flags));
		if (count != NULL)
			*count = 0;
	}
	return (finish(error));
}
