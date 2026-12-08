// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//
// Mip-chain known answers for graphics/surface (op-bmr.7): runs AMD AddrLib (Mesa,
// src/amd/addrlib, MIT) as a CIK part with Liverpool's tile tables (the same setup as
// graphics/tiling/oracle/addrlib_dump.cpp) and walks whole mip chains the way Mesa's
// ac_surface.c gfx6_compute_level does: per level, mipLevel = l, width/height = u_minify,
// basePitch = level 0's pitch in pixels, numSlices = array size / 6 for a cube / u_minify(depth)
// for a volume, flags.pow2Pad = levels > 1 (ac_surface.c), and the level offset =
// align(running size, level baseAlign).
//
// Output: one header line per chain, then one line per level:
//   C <tile slot> <bpp> <fmt 0|bc1|bc3> <width px> <height px> <array|cube|volume> <slices|depth> <levels>
//   L <level> <out slot> <AddrTileMode> <pitch elements> <height rows> <padded slices> <baseAlign>
//     <surfSize> <offset>
// A level AddrLib rejects prints "E <level>" and ends its chain.
// After each chain header, the T# Mesa would build for it (ac_build_texture_descriptor /
// ac_set_mutable_tex_desc_fields, GFX6-8 path, base at (chain number) << 30):
//   T <word0> ... <word7>                                                  (hex)
// Then colour and depth targets, AddrLib level 0 of a single-level surface, with the
// registers Mesa's ac_init_cb_surface / ac_init_ds_surface (GFX7 path) would program:
//   CB <tile> <bpp> <w> <h> <slices> | <BASE> <PITCH> <SLICE> <VIEW> <INFO> <ATTRIB> |
//      <pitch> <height> <baseAlign> <surfSize>                             (registers hex)
//   DB <tile> <bpp> <w> <h> | <Z_INFO> <DEPTH_INFO> <Z_WRITE_BASE> <DEPTH_SIZE> <DEPTH_SLICE>
//      <DEPTH_VIEW> | <pitch> <height> <baseAlign> <surfSize>
// DB_Z_INFO also carries TILE_MODE_INDEX, which Mesa leaves zero on GFX7 and GNM programs.
// Then one line per data format, from AddrLib's element library:
//   F <img|cb> <hardware enum value> <ADDR_FMT name> <element bits> <pixels per element in x>
//
// Build: graphics/surface/oracle/build.sh (AddrLib compiled from a Mesa checkout by path).
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cstdint>
#include <initializer_list>
#include "addrinterface.h"
#include "amdgpu_asic_addr.h"
extern "C" {
#include "amdgfxregs.h"
}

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
    in.chipEngine = 0x0A;
    in.chipFamily = FAMILY_CI;
    in.chipRevision = 0x14;
    in.callbacks.allocSysMem = alloc_cb;
    in.callbacks.freeSysMem = free_cb;
    in.createFlags.useTileIndex = 1;
    in.regValue.gbAddrConfig = 3 | (0 << 4) | (1u << 28);
    in.regValue.noOfBanks = 2;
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

static unsigned minify(unsigned v, unsigned l) { unsigned r = v >> l; return r ? r : 1; }

enum Shape { ARRAY, CUBE, VOLUME };
static const char *shape_name[] = {"array", "cube", "volume"};

int main() {
    ADDR_HANDLE lib = create();
    struct F { unsigned bpp; AddrFormat fmt; const char *name; unsigned blk; };
    const F fmts[] = {
        {8, ADDR_FMT_INVALID, "0", 1},   {16, ADDR_FMT_INVALID, "0", 1}, {32, ADDR_FMT_INVALID, "0", 1},
        {64, ADDR_FMT_INVALID, "0", 1},  {128, ADDR_FMT_INVALID, "0", 1},
        {64, ADDR_FMT_BC1, "bc1", 4},    {128, ADDR_FMT_BC3, "bc3", 4},
    };
    const unsigned sizes[][2] = {{1920, 1080}, {1024, 1024}, {512, 256}, {300, 200}, {17, 9}, {1, 1}, {4096, 4}};
    struct Sh { Shape shape; unsigned n; };
    const Sh shapes[] = {{ARRAY, 1}, {ARRAY, 3}, {CUBE, 6}, {VOLUME, 4}};
    struct T { int tile; bool depth; };
    const T tiles[] = {{8, false}, {9, false}, {10, false}, {13, false}, {14, false}, {27, false}, {28, false},
                       {1, true}, {2, true}};
    int chain = 0;
    (void)chain;
    for (const T &t : tiles)
        for (const F &f : fmts) {
            if (t.depth && (f.blk != 1 || (f.bpp != 16 && f.bpp != 32)))
                continue;
            for (auto &sz : sizes)
                for (const Sh &sh : shapes) {
                    if (t.depth && sh.shape == VOLUME)
                        continue;
                    if (sh.shape == CUBE && sz[0] != sz[1])
                        continue;
                    unsigned levels = 1;
                    while ((sz[0] >> levels) || (sz[1] >> levels)) levels++;
                    uint64_t surf_size = 0;
                    unsigned base_pitch = 0;
                    uint64_t va = (uint64_t)(chain + 1) << 30;
                    chain++;
                    printf("C %d %u %s %u %u %s %u %u\n", t.tile, f.bpp, f.name, sz[0], sz[1],
                           shape_name[sh.shape], sh.n, levels);
                    {
                        unsigned dfmt;
                        switch (f.bpp) {
                        case 8: dfmt = V_008F14_IMG_DATA_FORMAT_8; break;
                        case 16: dfmt = V_008F14_IMG_DATA_FORMAT_16; break;
                        case 32: dfmt = V_008F14_IMG_DATA_FORMAT_8_8_8_8; break;
                        case 64: dfmt = f.blk == 4 ? V_008F14_IMG_DATA_FORMAT_BC1 : V_008F14_IMG_DATA_FORMAT_16_16_16_16; break;
                        default: dfmt = f.blk == 4 ? V_008F14_IMG_DATA_FORMAT_BC3 : V_008F14_IMG_DATA_FORMAT_32_32_32_32; break;
                        }
                        // Level 0 pitch first (ac_surface computes it before the descriptor).
                        ADDR_TILEINFO ti = {};
                        ADDR_COMPUTE_SURFACE_INFO_INPUT si = {};
                        ADDR_COMPUTE_SURFACE_INFO_OUTPUT so = {};
                        si.size = sizeof(si);
                        so.size = sizeof(so);
                        si.tileIndex = t.tile;
                        si.bpp = f.bpp;
                        si.format = f.fmt;
                        si.numSamples = 1;
                        si.numFrags = 1;
                        si.numMipLevels = levels;
                        si.width = sz[0];
                        si.height = sz[1];
                        si.numSlices = sh.n;
                        si.flags.color = !t.depth;
                        si.flags.depth = t.depth;
                        si.flags.noStencil = 1;
                        si.flags.texture = 1;
                        si.flags.cube = sh.shape == CUBE;
                        si.flags.volume = sh.shape == VOLUME;
                        si.flags.pow2Pad = levels > 1;
                        si.pTileInfo = &ti;
                        so.pTileInfo = &ti;
                        unsigned pitch0 = 0;
                        if (AddrComputeSurfaceInfo(lib, &si, &so) == ADDR_OK)
                            pitch0 = so.pitch * f.blk;
                        unsigned type = sh.shape == CUBE ? V_008F1C_SQ_RSRC_IMG_CUBE
                                        : sh.shape == VOLUME ? V_008F1C_SQ_RSRC_IMG_3D
                                        : sh.n > 1 ? V_008F1C_SQ_RSRC_IMG_2D_ARRAY : V_008F1C_SQ_RSRC_IMG_2D;
                        unsigned last_layer = sh.shape == VOLUME ? 0 : sh.n - 1;
                        // GFX6-8 DEPTH: depth - 1 for a volume, array_size / 6 - 1 for a
                        // cube (radeonsi si_make_texture_descriptor, radv
                        // gfx6_make_texture_descriptor), the last layer otherwise.
                        unsigned depth_field = sh.shape == VOLUME ? sh.n - 1
                                               : sh.shape == CUBE ? sh.n / 6 - 1
                                                                  : last_layer;
                        uint32_t d[8] = {};
                        d[0] = va >> 8;
                        d[1] = S_008F14_BASE_ADDRESS_HI(va >> 40) | S_008F14_DATA_FORMAT(dfmt) |
                               S_008F14_NUM_FORMAT(V_008F14_IMG_NUM_FORMAT_UNORM);
                        d[2] = S_008F18_WIDTH(sz[0] - 1) | S_008F18_HEIGHT(sz[1] - 1);
                        d[3] = S_008F1C_DST_SEL_X(V_008F1C_SQ_SEL_X) | S_008F1C_DST_SEL_Y(V_008F1C_SQ_SEL_Y) |
                               S_008F1C_DST_SEL_Z(V_008F1C_SQ_SEL_Z) | S_008F1C_DST_SEL_W(V_008F1C_SQ_SEL_W) |
                               S_008F1C_BASE_LEVEL(0) | S_008F1C_LAST_LEVEL(levels - 1) |
                               S_008F1C_TILING_INDEX(t.tile) | S_008F1C_POW2_PAD(levels > 1) | S_008F1C_TYPE(type);
                        d[4] = S_008F20_DEPTH(depth_field) | S_008F20_PITCH(pitch0 - 1);
                        d[5] = S_008F24_BASE_ARRAY(0) | S_008F24_LAST_ARRAY(last_layer);
                        printf("T");
                        for (int k = 0; k < 8; k++) printf(" %x", d[k]);
                        printf("\n");
                    }
                    for (unsigned l = 0; l < levels; l++) {
                        ADDR_TILEINFO ti = {};
                        ADDR_COMPUTE_SURFACE_INFO_INPUT si = {};
                        ADDR_COMPUTE_SURFACE_INFO_OUTPUT so = {};
                        si.size = sizeof(si);
                        so.size = sizeof(so);
                        si.tileIndex = t.tile;
                        si.bpp = f.bpp;
                        si.format = f.fmt;
                        si.numSamples = 1;
                        si.numFrags = 1;
                        si.mipLevel = l;
                        si.numMipLevels = levels;
                        si.width = minify(sz[0], l);
                        si.height = minify(sz[1], l);
                        si.numSlices = sh.shape == VOLUME ? minify(sh.n, l) : sh.n;
                        si.flags.color = !t.depth;
                        si.flags.depth = t.depth;
                        si.flags.noStencil = 1;
                        si.flags.texture = 1;
                        si.flags.cube = sh.shape == CUBE;
                        si.flags.volume = sh.shape == VOLUME;
                        si.flags.pow2Pad = levels > 1; // as ac_surface.c sets it
                        if (l > 0)
                            si.basePitch = base_pitch;
                        si.pTileInfo = &ti;
                        so.pTileInfo = &ti;
                        if (AddrComputeSurfaceInfo(lib, &si, &so) != ADDR_OK) {
                            printf("E %u\n", l);
                            break;
                        }
                        if (l == 0)
                            base_pitch = so.pitch * f.blk;
                        uint64_t offset = (surf_size + so.baseAlign - 1) / so.baseAlign * so.baseAlign;
                        surf_size = offset + so.surfSize;
                        printf("L %u %d %d %u %u %u %u %llu %llu\n", l, so.tileIndex, (int)so.tileMode, so.pitch,
                               so.height, so.depth, so.baseAlign, (unsigned long long)so.surfSize,
                               (unsigned long long)offset);
                    }
                }
        }
    // Colour targets (single level, as a render target is bound).
    int target = 0;
    for (int tile : {8, 10, 13, 14})
        for (unsigned bpp : {8u, 16u, 32u, 64u, 128u})
            for (auto &sz : sizes)
                for (unsigned slices : {1u, 3u}) {
                    ADDR_TILEINFO ti = {};
                    ADDR_COMPUTE_SURFACE_INFO_INPUT si = {};
                    ADDR_COMPUTE_SURFACE_INFO_OUTPUT so = {};
                    si.size = sizeof(si);
                    so.size = sizeof(so);
                    si.tileIndex = tile;
                    si.bpp = bpp;
                    si.numSamples = 1;
                    si.numFrags = 1;
                    si.width = sz[0];
                    si.height = sz[1];
                    si.numSlices = slices;
                    si.numMipLevels = 1;
                    si.flags.color = 1;
                    si.pTileInfo = &ti;
                    so.pTileInfo = &ti;
                    if (AddrComputeSurfaceInfo(lib, &si, &so) != ADDR_OK || (so.pitch % 8) || (so.height % 8))
                        continue;
                    unsigned fmt = bpp == 8 ? V_028C70_COLOR_8 : bpp == 16 ? V_028C70_COLOR_16
                                   : bpp == 32 ? V_028C70_COLOR_8_8_8_8 : bpp == 64 ? V_028C70_COLOR_16_16_16_16
                                   : V_028C70_COLOR_32_32_32_32;
                    uint64_t va = (uint64_t)(++target) << 30;
                    printf("CB %d %u %u %u %u | %x %x %x %x %x %x | %u %u %u %llu\n", tile, bpp, sz[0], sz[1], slices,
                           (unsigned)(va >> 8), S_028C64_TILE_MAX(so.pitch / 8 - 1),
                           S_028C68_TILE_MAX(so.pitch * so.height / 64 - 1),
                           S_028C6C_SLICE_START(0) | S_028C6C_SLICE_MAX_GFX6(slices - 1),
                           S_028C70_FORMAT_GFX6(fmt) | S_028C70_NUMBER_TYPE(V_028C70_NUMBER_UNORM),
                           S_028C74_TILE_MODE_INDEX(tile), so.pitch, so.height, so.baseAlign,
                           (unsigned long long)so.surfSize);
                }
    // Depth targets: ac_init_ds_surface's GFX7 branch builds DB_DEPTH_INFO and TILE_SPLIT from
    // the slot word and the macro row AddrLib picked.
    for (int tile : {0, 1, 2, 3, 4, 5})
        for (unsigned bpp : {16u, 32u})
            for (auto &sz : sizes) {
                ADDR_TILEINFO ti = {};
                ADDR_COMPUTE_SURFACE_INFO_INPUT si = {};
                ADDR_COMPUTE_SURFACE_INFO_OUTPUT so = {};
                si.size = sizeof(si);
                so.size = sizeof(so);
                si.tileIndex = tile;
                si.bpp = bpp;
                si.numSamples = 1;
                si.numFrags = 1;
                si.width = sz[0];
                si.height = sz[1];
                si.numSlices = 1;
                si.numMipLevels = 1;
                si.flags.depth = 1;
                si.flags.noStencil = 1;
                si.pTileInfo = &ti;
                so.pTileInfo = &ti;
                if (AddrComputeSurfaceInfo(lib, &si, &so) != ADDR_OK || so.tileIndex != tile)
                    continue;
                uint32_t tm = tile_mode[so.tileIndex];
                uint32_t mm = so.macroModeIndex >= 0 ? macro_mode[so.macroModeIndex] : 0;
                uint32_t depth_info = S_02803C_ARRAY_MODE(G_009910_ARRAY_MODE(tm)) | S_02803C_PIPE_CONFIG(G_009910_PIPE_CONFIG(tm)) |
                                      S_02803C_BANK_WIDTH(G_009990_BANK_WIDTH(mm)) | S_02803C_BANK_HEIGHT(G_009990_BANK_HEIGHT(mm)) |
                                      S_02803C_MACRO_TILE_ASPECT(G_009990_MACRO_TILE_ASPECT(mm)) |
                                      S_02803C_NUM_BANKS(G_009990_NUM_BANKS(mm));
                uint32_t z_info = S_028040_FORMAT(bpp == 16 ? V_028040_Z_16 : V_028040_Z_32_FLOAT) |
                                  S_028040_TILE_SPLIT(G_009910_TILE_SPLIT(tm)) | S_028040_TILE_MODE_INDEX(tile);
                uint64_t va = (uint64_t)(++target) << 30;
                printf("DB %d %u %u %u | %x %x %x %x %x %x | %u %u %u %llu\n", tile, bpp, sz[0], sz[1], z_info, depth_info,
                       (unsigned)(va >> 8),
                       S_028058_PITCH_TILE_MAX(so.pitch / 8 - 1) | S_028058_HEIGHT_TILE_MAX(so.height / 8 - 1),
                       S_02805C_SLICE_TILE_MAX(so.pitch * so.height / 64 - 1), S_028008_SLICE_MAX(0), so.pitch,
                       so.height, so.baseAlign, (unsigned long long)so.surfSize);
            }
    // Element size of each SQ_IMG_RSRC_WORD1.DATA_FORMAT (IMG_DATA_FORMAT) and
    // CB_COLOR0_INFO.FORMAT (ColorFormat) value that has an AddrLib counterpart.
    struct Fmt { const char *kind; unsigned value; AddrFormat fmt; const char *name; };
    const Fmt list[] = {
        {"img", 1, ADDR_FMT_8, "8"}, {"img", 2, ADDR_FMT_16, "16"}, {"img", 3, ADDR_FMT_8_8, "8_8"},
        {"img", 4, ADDR_FMT_32, "32"}, {"img", 5, ADDR_FMT_16_16, "16_16"},
        {"img", 6, ADDR_FMT_10_11_11, "10_11_11"}, {"img", 7, ADDR_FMT_11_11_10, "11_11_10"},
        {"img", 8, ADDR_FMT_10_10_10_2, "10_10_10_2"}, {"img", 9, ADDR_FMT_2_10_10_10, "2_10_10_10"},
        {"img", 10, ADDR_FMT_8_8_8_8, "8_8_8_8"}, {"img", 11, ADDR_FMT_32_32, "32_32"},
        {"img", 12, ADDR_FMT_16_16_16_16, "16_16_16_16"}, {"img", 13, ADDR_FMT_32_32_32, "32_32_32"},
        {"img", 14, ADDR_FMT_32_32_32_32, "32_32_32_32"}, {"img", 16, ADDR_FMT_5_6_5, "5_6_5"},
        {"img", 17, ADDR_FMT_1_5_5_5, "1_5_5_5"}, {"img", 18, ADDR_FMT_5_5_5_1, "5_5_5_1"},
        {"img", 19, ADDR_FMT_4_4_4_4, "4_4_4_4"}, {"img", 20, ADDR_FMT_8_24, "8_24"},
        {"img", 21, ADDR_FMT_24_8, "24_8"}, {"img", 22, ADDR_FMT_X24_8_32_FLOAT, "X24_8_32_FLOAT"},
        {"img", 32, ADDR_FMT_GB_GR, "GB_GR"}, {"img", 33, ADDR_FMT_BG_RG, "BG_RG"},
        {"img", 34, ADDR_FMT_5_9_9_9_SHAREDEXP, "5_9_9_9_SHAREDEXP"},
        {"img", 35, ADDR_FMT_BC1, "BC1"}, {"img", 36, ADDR_FMT_BC2, "BC2"}, {"img", 37, ADDR_FMT_BC3, "BC3"},
        {"img", 38, ADDR_FMT_BC4, "BC4"}, {"img", 39, ADDR_FMT_BC5, "BC5"}, {"img", 40, ADDR_FMT_BC6, "BC6"},
        {"img", 41, ADDR_FMT_BC7, "BC7"}, {"img", 57, ADDR_FMT_4_4, "4_4"}, {"img", 58, ADDR_FMT_6_5_5, "6_5_5"},
        {"img", 59, ADDR_FMT_1, "1"}, {"img", 60, ADDR_FMT_1_REVERSED, "1_REVERSED"},
        {"img", 61, ADDR_FMT_32_AS_8, "32_AS_8"}, {"img", 62, ADDR_FMT_32_AS_8_8, "32_AS_8_8"},
        {"img", 63, ADDR_FMT_32_AS_32_32_32_32, "32_AS_32_32_32_32"},
        {"cb", 1, ADDR_FMT_8, "8"}, {"cb", 2, ADDR_FMT_16, "16"}, {"cb", 3, ADDR_FMT_8_8, "8_8"},
        {"cb", 4, ADDR_FMT_32, "32"}, {"cb", 5, ADDR_FMT_16_16, "16_16"}, {"cb", 6, ADDR_FMT_10_11_11, "10_11_11"},
        {"cb", 7, ADDR_FMT_11_11_10, "11_11_10"}, {"cb", 8, ADDR_FMT_10_10_10_2, "10_10_10_2"},
        {"cb", 9, ADDR_FMT_2_10_10_10, "2_10_10_10"}, {"cb", 10, ADDR_FMT_8_8_8_8, "8_8_8_8"},
        {"cb", 11, ADDR_FMT_32_32, "32_32"}, {"cb", 12, ADDR_FMT_16_16_16_16, "16_16_16_16"},
        {"cb", 14, ADDR_FMT_32_32_32_32, "32_32_32_32"}, {"cb", 16, ADDR_FMT_5_6_5, "5_6_5"},
        {"cb", 17, ADDR_FMT_1_5_5_5, "1_5_5_5"}, {"cb", 18, ADDR_FMT_5_5_5_1, "5_5_5_1"},
        {"cb", 19, ADDR_FMT_4_4_4_4, "4_4_4_4"}, {"cb", 20, ADDR_FMT_8_24, "8_24"}, {"cb", 21, ADDR_FMT_24_8, "24_8"},
        {"cb", 22, ADDR_FMT_X24_8_32_FLOAT, "X24_8_32_FLOAT"},
    };
    for (const Fmt &f : list) {
        ADDR_COMPUTE_SURFACE_INFO_INPUT si = {};
        ADDR_COMPUTE_SURFACE_INFO_OUTPUT so = {};
        ADDR_TILEINFO ti = {};
        si.size = sizeof(si);
        so.size = sizeof(so);
        si.tileIndex = 8;
        si.format = f.fmt;
        si.numSamples = 1;
        si.width = 64;
        si.height = 64;
        si.numSlices = 1;
        si.flags.texture = 1;
        si.pTileInfo = &ti;
        so.pTileInfo = &ti;
        if (AddrComputeSurfaceInfo(lib, &si, &so) != ADDR_OK) {
            printf("F %s %u ADDR_FMT_%s error\n", f.kind, f.value, f.name);
            continue;
        }
        printf("F %s %u ADDR_FMT_%s %u %u\n", f.kind, f.value, f.name, so.bpp, so.pixelPitch / so.pitch);
    }
    return 0;
}
