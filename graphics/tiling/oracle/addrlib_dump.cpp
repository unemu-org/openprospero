// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//
// Known-answer generator for graphics/tiling (op-bmr.7): runs AMD AddrLib (Mesa,
// src/amd/addrlib, MIT) as a CIK part programmed with Liverpool's tile tables and prints, per
// surface, the padded size AddrLib computes and an FNV-1a hash of the byte address of every
// (x, y, slice) element, plus a few sample addresses. The output is checked in as
// graphics/tiling/tests/data/addrlib_cik.txt; graphics/tiling/tests/addrlib.rs recomputes it.
//
// Build: graphics/tiling/oracle/build.sh (links the AddrLib sources from a Mesa checkout by path;
// nothing from Mesa is copied into this repository).
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cstdint>
#include <initializer_list>
#include "addrinterface.h"
#include "amdgpu_asic_addr.h"

// The 8-pipe branch of the Linux radeon cik_tiling_mode_table_init(), as register words; the
// same words graphics/tiling/src/table.rs decodes. Row size 2 KiB.
static const uint32_t tile_mode[32] = {
    0x00800310, 0x00800b10, 0x00801310, 0x00801b10, 0x00802b10, 0x00800308, 0x00801318, 0x00802b18,
    0x00000304, 0x00000308, 0x02000310, 0x02000294, 0x02000318, 0x00400308, 0x02400310, 0,
    0x02400294, 0x02400318, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0x00c00308, 0x02c00310, 0x02c00294, 0x02c00318, 0,
};
static const uint32_t macro_mode[16] = {
    0xe8, 0xd4, 0xd0, 0xd0, 0x80, 0x40, 0x00, 0, 0xec, 0xe8, 0xd4, 0xd0, 0x80, 0x40, 0x00, 0,
};

static void *ADDR_API alloc_cb(const ADDR_ALLOCSYSMEM_INPUT *in) { return calloc(1, in->sizeInBytes); }
static ADDR_E_RETURNCODE ADDR_API free_cb(const ADDR_FREESYSMEM_INPUT *in) { free(in->pVirtAddr); return ADDR_OK; }

static ADDR_HANDLE create() {
    ADDR_CREATE_INPUT in = {};
    ADDR_CREATE_OUTPUT out = {};
    in.size = sizeof(in);
    out.size = sizeof(out);
    in.chipEngine = 0x0A; // CIASICIDGFXENGINE_SOUTHERNISLAND, as Mesa ac_surface.c defines it
    in.chipFamily = FAMILY_CI;
    in.chipRevision = 0x14; // Bonaire A0: a plain CI part, no alt tiling
    in.callbacks.allocSysMem = alloc_cb;
    in.callbacks.freeSysMem = free_cb;
    in.createFlags.useTileIndex = 1;
    // GB_ADDR_CONFIG: NUM_PIPES [2:0] = 3 (8), PIPE_INTERLEAVE_SIZE [6:4] = 0 (256 B),
    // ROW_SIZE [29:28] = 1 (2 KiB).
    in.regValue.gbAddrConfig = 3 | (0 << 4) | (1u << 28);
    in.regValue.noOfBanks = 2; // 16
    in.regValue.noOfRanks = 1;
    in.regValue.pTileConfig = tile_mode;
    in.regValue.noOfEntries = 32;
    in.regValue.pMacroTileConfig = macro_mode;
    in.regValue.noOfMacroEntries = 16;
    if (AddrCreate(&in, &out) != ADDR_OK) {
        fprintf(stderr, "AddrCreate failed\n");
        exit(1);
    }
    return out.hLib;
}

int main() {
    ADDR_HANDLE lib = create();
    struct S { int tile; unsigned bpp; unsigned w, h, slices; bool depth; };
    const unsigned colour_bpps[] = {8, 16, 32, 64, 128};
    const unsigned sizes[][2] = {{17, 9}, {64, 64}, {129, 67}, {300, 200}};
    const int colour_tiles[] = {8, 9, 10, 13, 14};
    const int depth_tiles[] = {0, 1, 2, 3, 4, 5};
    S list[600];
    int n = 0;
    for (int t : colour_tiles)
        for (unsigned bpp : colour_bpps)
            for (auto &sz : sizes) list[n++] = {t, bpp, sz[0], sz[1], 2, false};
    for (int t : depth_tiles)
        for (unsigned bpp : {16u, 32u})
            for (auto &sz : sizes) list[n++] = {t, bpp, sz[0], sz[1], 2, true};
    for (int t : {27, 28})
        for (unsigned bpp : {8u, 16u, 32u, 64u})
            for (auto &sz : sizes) list[n++] = {t, bpp, sz[0], sz[1], 2, false};
    list[n++] = {14, 32, 1920, 1080, 1, false};
    list[n++] = {2, 32, 1920, 1080, 1, true};

    for (int i = 0; i < n; i++) {
        const S &s = list[i];
        ADDR_TILEINFO ti = {};
        ADDR_COMPUTE_SURFACE_INFO_INPUT si = {};
        ADDR_COMPUTE_SURFACE_INFO_OUTPUT so = {};
        si.size = sizeof(si);
        so.size = sizeof(so);
        si.tileIndex = s.tile;
        si.bpp = s.bpp;
        si.numSamples = 1;
        si.numFrags = 1;
        si.width = s.w;
        si.height = s.h;
        si.numSlices = s.slices;
        si.numMipLevels = 1;
        si.flags.color = !s.depth;
        si.flags.depth = s.depth;
        si.flags.noStencil = 1;
        si.pTileInfo = &ti;
        so.pTileInfo = &ti;
        if (AddrComputeSurfaceInfo(lib, &si, &so) != ADDR_OK) {
            printf("surface tile=%d bpp=%u w=%u h=%u slices=%u error\n", s.tile, s.bpp, s.w, s.h, s.slices);
            continue;
        }
        printf("surface tile=%d bpp=%u w=%u h=%u slices=%u out_tile=%d mode=%d pitch=%u height=%u "
               "base_align=%u slice_size=%llu banks=%u bw=%u bh=%u aspect=%u split=%u macro=%d type=%d",
               s.tile, s.bpp, s.w, s.h, s.slices, so.tileIndex, (int)so.tileMode, so.pitch, so.height,
               so.baseAlign, (unsigned long long)so.sliceSize, ti.banks, ti.bankWidth, ti.bankHeight,
               ti.macroAspectRatio, ti.tileSplitBytes, so.macroModeIndex, (int)so.tileType);
        if (so.tileIndex != s.tile) {
            printf(" downgraded\n");
            continue;
        }
        uint64_t h = 1469598103934665603ULL;
        uint64_t samples[4] = {};
        int k = 0;
        for (unsigned z = 0; z < s.slices; z++)
            for (unsigned y = 0; y < s.h; y++)
                for (unsigned x = 0; x < s.w; x++) {
                    ADDR_COMPUTE_SURFACE_ADDRFROMCOORD_INPUT ai = {};
                    ADDR_COMPUTE_SURFACE_ADDRFROMCOORD_OUTPUT ao = {};
                    ai.size = sizeof(ai);
                    ao.size = sizeof(ao);
                    ai.x = x;
                    ai.y = y;
                    ai.slice = z;
                    ai.bpp = s.bpp;
                    ai.pitch = so.pitch;
                    ai.height = so.height;
                    ai.numSlices = s.slices;
                    ai.numSamples = 1;
                    ai.numFrags = 1;
                    ai.tileMode = so.tileMode;
                    ai.isDepth = s.depth;
                    ai.tileType = so.tileType;
                    ai.pTileInfo = &ti;
                    ai.tileIndex = s.tile;
                    if (AddrComputeSurfaceAddrFromCoord(lib, &ai, &ao) != ADDR_OK) {
                        printf(" addr_error\n");
                        exit(1);
                    }
                    uint64_t a = ao.addr;
                    for (int b = 0; b < 8; b++) {
                        h ^= (a >> (8 * b)) & 0xff;
                        h *= 1099511628211ULL;
                    }
                    if ((x == s.w - 1 && y == s.h - 1) || (x == s.w / 2 && y == s.h / 2))
                        if (k < 4) samples[k++] = a;
                }
        printf(" hash=%016llx sample_mid0=%llu sample_end0=%llu\n", (unsigned long long)h,
               (unsigned long long)samples[0], (unsigned long long)samples[1]);
    }
    AddrDestroy(lib);
    return 0;
}
