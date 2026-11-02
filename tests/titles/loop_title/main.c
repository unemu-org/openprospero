/* SPDX-License-Identifier: BSD-2-Clause */
#include "loop.h"
#include "abi.h"
#include <orbis/AudioOut.h>
#include <orbis/Pad.h>
#include <orbis/UserService.h>
#include <stdlib.h>

#define FIELDS(a) (a), (unsigned)(sizeof(a) / sizeof((a)[0]))

static void flexible(unsigned second)
{
    LoopResult result = {0};
    volatile unsigned char *p = malloc(FLEX_BYTES);
    unsigned pages = 0;
    int rc = 0;
    if (!p) rc = LOOP_LOCAL_ERROR; /* malloc has no service result code. */
    else {
        /* 4 KiB stride covers both VM pages and native Orbis 16 KiB pages. */
        for (unsigned i = 0; i < FLEX_BYTES; i += PAGE_BYTES) {
            p[i] = (unsigned char)(i / PAGE_BYTES + second);
            if (p[i] != (unsigned char)(i / PAGE_BYTES + second)) rc = LOOP_LOCAL_ERROR;
            ++pages;
        }
        free((void *)p);
    }
    loop_record(&result, rc, rc != 0);
    LoopField fields[] = {{"bytes", FLEX_BYTES}, {"pages", pages}};
    loop_report(second, "flexible_malloc_free_local", &result, FIELDS(fields));
}

int main(void)
{
    /* DebugOutText is the menu_title log channel; it needs no separate init.
     * Treat its first write as initialization. This alone can abort the title. */
    if (sceKernelDebugOutText(0, "loop: start hz=60 seconds=90\n") < 0) return 1;
    OrbisUserServiceInitializeParams params = { ORBIS_KERNEL_PRIO_FIFO_NORMAL };
    int rc = sceUserServiceInitialize(&params);
    loop_call("sceUserServiceInitialize", rc);
    int32_t user = ORBIS_USER_SERVICE_USER_ID_INVALID;
    rc = sceUserServiceGetInitialUser(&user);
    loop_call("sceUserServiceGetInitialUser", rc);
    if (rc) user = ORBIS_USER_SERVICE_USER_ID_INVALID;
    int pad_rc = scePadInit(), pad = -1;
    loop_call("scePadInit", pad_rc);
    if (!pad_rc && user != ORBIS_USER_SERVICE_USER_ID_INVALID) {
        pad = scePadOpen(user, ORBIS_PAD_PORT_TYPE_STANDARD, 0, 0);
        pad_rc = pad < 0 ? pad : 0;
        loop_call("scePadOpen", pad);
    } else if (!pad_rc) pad_rc = LOOP_LOCAL_ERROR;

    int audio_rc = sceAudioOutInit(), audio = -1;
    loop_call("sceAudioOutInit", audio_rc);
    if (!audio_rc) {
        /* The main audio port takes the system user, unlike pad. */
        audio = sceAudioOutOpen(0xff, ORBIS_AUDIO_OUT_PORT_TYPE_MAIN, 0,
            AUDIO_FRAMES, 48000, ORBIS_AUDIO_OUT_PARAM_FORMAT_S16_STEREO);
        audio_rc = audio < 0 ? audio : 0;
        loop_call("sceAudioOutOpen", audio);
    }
    OrbisKernelEqueue queue = 0;
    int queue_rc = sceKernelCreateEqueue(&queue, "loop_title");
    int queue_created = queue_rc == 0;
    loop_call("sceKernelCreateEqueue", queue_rc);
    if (queue_created) {
        queue_rc = sceKernelAddTimerEvent(queue, 1, 1000000, 0);
        loop_call("sceKernelAddTimerEvent", queue_rc);
    }
    uint64_t old = 0, next = 0;
    int save_rc = loop_save(user, &old, &next);

    off_t limit = sceKernelGetDirectMemorySize(), available_at = 0, physical = 0;
    size_t available = 0, configured = 0, flexible_available = 0;
    LoopResult memory_result = {0};
    rc = sceKernelAvailableDirectMemorySize(0, limit, DIRECT_BYTES, &available_at, &available);
    loop_record(&memory_result, rc, rc != 0);
    LoopField available_fields[] = {{"phys", rc ? 0 : (uint64_t)available_at},
                                  {"bytes", rc ? 0 : available}};
    loop_report(0, "sceKernelAvailableDirectMemorySize", &memory_result, FIELDS(available_fields));
    void *address = 0;
    rc = sceKernelDlsym(0x2001, "sceKernelConfiguredFlexibleMemorySize", &address);
    loop_call("resolve_sceKernelConfiguredFlexibleMemorySize", rc);
    if (!rc) rc = address ? ((LoopConfiguredFlexible)address)(&configured) : LOOP_LOCAL_ERROR;
    memory_result = (LoopResult){0}; loop_record(&memory_result, rc, rc != 0);
    LoopField configured_fields[] = {{"bytes", rc ? 0 : configured}};
    loop_report(0, "sceKernelConfiguredFlexibleMemorySize", &memory_result, FIELDS(configured_fields));
    rc = sceKernelAvailableFlexibleMemorySize(&flexible_available);
    memory_result = (LoopResult){0}; loop_record(&memory_result, rc, rc != 0);
    LoopField flexible_fields[] = {{"bytes", rc ? 0 : flexible_available}};
    loop_report(0, "sceKernelAvailableFlexibleMemorySize", &memory_result, FIELDS(flexible_fields));

    int direct_rc = sceKernelAllocateDirectMemory(0, limit, DIRECT_BYTES, DIRECT_BYTES, 3, &physical);
    int allocated = direct_rc == 0, mapped = 0;
    loop_call("sceKernelAllocateDirectMemory", direct_rc);
    void *mapping = 0;
    if (allocated) {
        direct_rc = sceKernelMapDirectMemory(&mapping, DIRECT_BYTES,
            ORBIS_KERNEL_PROT_CPU_READ | ORBIS_KERNEL_PROT_CPU_WRITE, 0, physical, DIRECT_BYTES);
        mapped = direct_rc == 0;
        loop_call("sceKernelMapDirectMemory", direct_rc);
        if (mapped) {
            volatile uint32_t *words = mapping;
            for (unsigned i = 0; i < DIRECT_BYTES / sizeof(*words); ++i) words[i] = 0x5aa50000u ^ i;
            for (unsigned i = 0; i < DIRECT_BYTES / sizeof(*words); ++i)
                if (words[i] != (0x5aa50000u ^ i)) direct_rc = LOOP_LOCAL_ERROR;
        }
    }
    LoopResult direct_result = {0}, save_result = {0};
    loop_record(&direct_result, direct_rc, direct_rc != 0);
    loop_record(&save_result, save_rc, save_rc != 0);
    LoopField direct_fields[] = {{"phys", allocated ? (uint64_t)physical : 0},
                                {"va", mapped ? (uintptr_t)mapping : 0}};
    LoopField save_fields[] = {{"old", old}, {"new", next}};
    loop_report(0, "direct_pattern_local", &direct_result, FIELDS(direct_fields));
    loop_report(0, "save_counter", &save_result, FIELDS(save_fields));

    LoopResult pad_result = { .last = pad_rc, .error = pad_rc, .failures = pad < 0 ? 1u : 0u },
        audio_result = { .last = audio_rc, .error = audio_rc, .failures = audio < 0 ? 1u : 0u },
        timer_result = { .last = queue_rc, .error = queue_rc, .failures = queue_rc ? 1u : 0u },
        sleep_result = {0};
    unsigned phase = 0, connected = 0, have_pad = 0, changes = 0, second = 0;
    uint32_t buttons = 0;
    uint64_t timers = 0, jitter = 0, skipped = 0, frame = 0;
    uint64_t start = sceKernelGetProcessTime(), now = start;
    while (second < LOOP_SECONDS) {
        if (now - start < LOOP_SECONDS * SECOND_US) {
            if (pad >= 0) {
                OrbisPadData data = {0};
                rc = scePadReadState(pad, &data);
                loop_record(&pad_result, rc, rc < 0);
                if (rc >= 0) {
                    unsigned c = data.connected != 0;
                    uint32_t b = c ? data.buttons : 0;
                    if (have_pad && (c != connected || b != buttons)) ++changes;
                    connected = c; buttons = b; have_pad = 1;
                }
            }
            if (audio >= 0) {
                _Alignas(16) int16_t samples[AUDIO_FRAMES * 2];
                loop_sine(samples, AUDIO_FRAMES, &phase);
                rc = sceAudioOutOutput(audio, samples);
                loop_record(&audio_result, rc, rc < 0);
            }
            if (!queue_rc) {
                OrbisKernelEvent event = {0};
                OrbisKernelUseconds timeout = 0; /* A NULL pointer would block. */
                int count = 0;
                rc = sceKernelWaitEqueue(queue, &event, 1, &count, &timeout);
                loop_record(&timer_result, rc, rc != 0 && rc != LOOP_POLL_TIMEOUT);
                if (!rc && count == 1 && event.ident == 1 && event.filter == -7) {
                    if (event.flags & 0x4000) {
                        ++timer_result.failures;
                        timer_result.error = (int)event.fflags;
                    } else if (event.data > 0) timers += (uint64_t)event.data;
                }
            }
            uint64_t deadline = start + loop_deadline(++frame);
            if (deadline > start + LOOP_SECONDS * SECOND_US) deadline = start + LOOP_SECONDS * SECOND_US;
            now = sceKernelGetProcessTime();
            while (now < deadline) {
                rc = sceKernelUsleep((unsigned)(deadline - now));
                loop_record(&sleep_result, rc, rc != 0);
                now = sceKernelGetProcessTime();
            }
            if (now > deadline && now - deadline > jitter) jitter = now - deadline;
            /* Skip elapsed slots after a stall rather than run a burst of frames. */
            uint64_t elapsed_frame = (now - start) * LOOP_HZ / SECOND_US;
            if (elapsed_frame > frame) { skipped += elapsed_frame - frame; frame = elapsed_frame; }
        }
        while (second < LOOP_SECONDS && now - start >= (second + 1) * SECOND_US) {
            ++second;
            LoopField pad_fields[] = {{"connected", connected}, {"buttons", buttons},
                                      {"changes", changes}, {"valid", have_pad}};
            LoopField timer_fields[] = {{"events", timers}, {"max_overrun_us", jitter}, {"skipped", skipped}};
            loop_report(second, "pad", &pad_result, FIELDS(pad_fields));
            loop_report(second, "audio", &audio_result, 0, 0);
            loop_report(second, "timers", &timer_result, FIELDS(timer_fields));
            loop_report(second, "pacing", &sleep_result, 0, 0);
            loop_report(second, "save_counter", &save_result, FIELDS(save_fields));
            loop_report(second, "direct_pattern_local", &direct_result, FIELDS(direct_fields));
            flexible(second);
            /* Preserve setup failures/last return when no calls were possible. */
            pad_result = (LoopResult){ .last = pad >= 0 ? pad_result.last : pad_rc,
                .error = pad < 0 ? pad_rc : 0, .failures = pad < 0 ? 1u : 0u };
            audio_result = (LoopResult){ .last = audio >= 0 ? audio_result.last : audio_rc,
                .error = audio < 0 ? audio_rc : 0, .failures = audio < 0 ? 1u : 0u };
            timer_result = (LoopResult){ .last = queue_rc ? queue_rc : timer_result.last,
                .error = queue_rc, .failures = queue_rc ? 1u : 0u };
            sleep_result = (LoopResult){0};
            timers = jitter = skipped = changes = 0;
        }
        now = sceKernelGetProcessTime();
    }
    if (pad >= 0) loop_call("scePadClose", scePadClose(pad));
    if (audio >= 0) loop_call("sceAudioOutClose", sceAudioOutClose(audio));
    if (queue_created) loop_call("sceKernelDeleteEqueue", sceKernelDeleteEqueue(queue));
    if (mapped) loop_call("sceKernelMunmap", sceKernelMunmap(mapping, DIRECT_BYTES));
    if (allocated) loop_call("sceKernelReleaseDirectMemory", sceKernelReleaseDirectMemory(physical, DIRECT_BYTES));
    loop_call("exit", 0);
    return 0;
}
