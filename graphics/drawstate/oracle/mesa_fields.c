/*
 * Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Known-answer generator for graphics/drawstate. Compiled against Mesa's generated
 * amdgfxregs.h (oracle/build.sh); nothing from Mesa is copied.
 *
 *  - fields.inc (written by gen/gen_regs.py from gfx7.json) lists every decoded register,
 *    field and enum value with the Mesa macro that encodes it. Printing the macros gives
 *    the address, the field mask and the enum values as Mesa's header has them.
 *  - The CASE lines build register and descriptor words the way radeonsi/radv do, with
 *    S_xxx_ field macros and V_xxx_ values, and print the inputs next to the word.
 *
 * Output (all numbers hex):
 *   REG <name> <address> <R_ macro value>
 *   FIELD <reg> <field> <mask>
 *   ENUM <reg> <field> <entry> <value>
 *   CASE <name> <reg> <word> <field>=<value> ...
 */
#include <stdio.h>
#include <stdint.h>
#include "amdgfxregs.h"

#define REG(n, at, r) printf("REG %s %x %x\n", n, (unsigned)(at), (unsigned)(r));
#define FIELD(r, f, m) printf("FIELD %s %s %x\n", r, f, (unsigned)(m));
#define ENUMV(r, f, e, v) printf("ENUM %s %s %s %x\n", r, f, e, (unsigned)(v));

static void case_line(const char *name, const char *reg, uint32_t word, const char *fields)
{
   printf("CASE %s %s %x %s\n", name, reg, word, fields);
}

int main(void)
{
#include "fields.inc"
   char buf[512];

   /* radeonsi si_initialize_color_surface: an sRGB BGRA8 target, linear tiling slot 8. */
   snprintf(buf, sizeof buf, "FORMAT=%x NUMBER_TYPE=%x COMP_SWAP=%x", V_028C70_COLOR_8_8_8_8,
            V_028C70_NUMBER_SRGB, V_028C70_SWAP_ALT);
   case_line("cb_info_bgra8_srgb", "CB_COLOR0_INFO",
             S_028C70_FORMAT_GFX6(V_028C70_COLOR_8_8_8_8) |
                S_028C70_NUMBER_TYPE(V_028C70_NUMBER_SRGB) | S_028C70_COMP_SWAP(V_028C70_SWAP_ALT),
             buf);
   case_line("cb_attrib", "CB_COLOR0_ATTRIB", S_028C74_TILE_MODE_INDEX(8), "TILE_MODE_INDEX=8");
   /* 1920 wide: TILE_MAX = 1920/8 - 1; 1920x1080 padded to 1088 rows: SLICE TILE_MAX = px/64 - 1 */
   case_line("cb_pitch_1920", "CB_COLOR0_PITCH", S_028C64_TILE_MAX(1920 / 8 - 1), "TILE_MAX=ef");
   case_line("cb_slice_1920x1088", "CB_COLOR0_SLICE", S_028C68_TILE_MAX(1920 * 1088 / 64 - 1),
             "TILE_MAX=7f7f");
   case_line("cb_view_6", "CB_COLOR0_VIEW", S_028C6C_SLICE_START(0) | S_028C6C_SLICE_MAX_GFX6(5),
             "SLICE_START=0 SLICE_MAX=5");
   /* si_create_blend_state: premultiplied alpha */
   snprintf(buf, sizeof buf, "COLOR_SRCBLEND=%x COLOR_DESTBLEND=%x COLOR_COMB_FCN=%x ENABLE=1",
            V_028780_BLEND_SRC_ALPHA, V_028780_BLEND_ONE_MINUS_SRC_ALPHA, V_028780_COMB_DST_PLUS_SRC);
   case_line("blend_alpha", "CB_BLEND0_CONTROL",
             S_028780_COLOR_SRCBLEND(V_028780_BLEND_SRC_ALPHA) |
                S_028780_COLOR_DESTBLEND(V_028780_BLEND_ONE_MINUS_SRC_ALPHA) |
                S_028780_COLOR_COMB_FCN(V_028780_COMB_DST_PLUS_SRC) | S_028780_ENABLE(1),
             buf);
   snprintf(buf, sizeof buf, "MODE=%x", V_028808_CB_NORMAL);
   case_line("cb_color_control", "CB_COLOR_CONTROL", S_028808_MODE(V_028808_CB_NORMAL), buf);
   /* si_create_dsa_state */
   snprintf(buf, sizeof buf, "Z_ENABLE=1 Z_WRITE_ENABLE=1 ZFUNC=%x STENCIL_ENABLE=0", V_028800_FRAG_GEQUAL);
   case_line("dsa", "DB_DEPTH_CONTROL",
             S_028800_Z_ENABLE(1) | S_028800_Z_WRITE_ENABLE(1) | S_028800_ZFUNC(V_028800_FRAG_GEQUAL),
             buf);
   snprintf(buf, sizeof buf, "FORMAT=%x TILE_MODE_INDEX=2 TILE_SURFACE_ENABLE=1", V_028040_Z_32_FLOAT);
   case_line("z_info", "DB_Z_INFO",
             S_028040_FORMAT(V_028040_Z_32_FLOAT) | S_028040_TILE_MODE_INDEX(2) |
                S_028040_TILE_SURFACE_ENABLE(1),
             buf);
   case_line("depth_size", "DB_DEPTH_SIZE",
             S_028058_PITCH_TILE_MAX(2048 / 8 - 1) | S_028058_HEIGHT_TILE_MAX(1152 / 8 - 1),
             "PITCH_TILE_MAX=ff HEIGHT_TILE_MAX=8f");
   /* si_shader: VS with 24 VGPRs, 16 SGPRs, 4 user SGPRs */
   case_line("vs_rsrc1", "SPI_SHADER_PGM_RSRC1_VS",
             S_00B128_VGPRS((24 - 1) / 4) | S_00B128_SGPRS((16 - 1) / 8), "VGPRS=5 SGPRS=1");
   case_line("vs_rsrc2", "SPI_SHADER_PGM_RSRC2_VS", S_00B12C_USER_SGPR(4), "USER_SGPR=4");
   case_line("ps_rsrc2", "SPI_SHADER_PGM_RSRC2_PS", S_00B02C_USER_SGPR(12) | S_00B02C_EXTRA_LDS_SIZE(3),
             "USER_SGPR=c EXTRA_LDS_SIZE=3");
   /* si_shader_gs: GS on, ES real, VS copy shader */
   snprintf(buf, sizeof buf, "ES_EN=%x GS_EN=1 VS_EN=%x", V_028B54_ES_STAGE_REAL,
            V_028B54_VS_STAGE_COPY_SHADER);
   case_line("stages_gs", "VGT_SHADER_STAGES_EN",
             S_028B54_ES_EN(V_028B54_ES_STAGE_REAL) | S_028B54_GS_EN(1) |
                S_028B54_VS_EN(V_028B54_VS_STAGE_COPY_SHADER),
             buf);
   case_line("cull", "PA_SU_SC_MODE_CNTL", S_028814_CULL_BACK(1) | S_028814_FACE(1),
             "CULL_BACK=1 FACE=1 CULL_FRONT=0");
   case_line("vte", "PA_CL_VTE_CNTL",
             S_028818_VPORT_X_SCALE_ENA(1) | S_028818_VPORT_X_OFFSET_ENA(1) |
                S_028818_VPORT_Y_SCALE_ENA(1) | S_028818_VPORT_Y_OFFSET_ENA(1) |
                S_028818_VPORT_Z_SCALE_ENA(1) | S_028818_VPORT_Z_OFFSET_ENA(1),
             "VPORT_X_SCALE_ENA=1 VPORT_Z_OFFSET_ENA=1 VTX_XY_FMT=0");
   case_line("clip", "PA_CL_CLIP_CNTL", S_028810_DX_CLIP_SPACE_DEF(1), "DX_CLIP_SPACE_DEF=1");
   case_line("ps_in", "SPI_PS_IN_CONTROL", S_0286D8_NUM_INTERP(5), "NUM_INTERP=5");
   case_line("ps_input_cntl", "SPI_PS_INPUT_CNTL_0", S_028644_OFFSET(3) | S_028644_FLAT_SHADE(1),
             "OFFSET=3 FLAT_SHADE=1");
   case_line("screen_scissor_br", "PA_SC_SCREEN_SCISSOR_BR",
             S_028034_BR_X(1920) | S_028034_BR_Y(1080), "BR_X=780 BR_Y=438");
   /* ac_build_buffer_descriptor: a float3 vertex buffer */
   snprintf(buf, sizeof buf, "BASE_ADDRESS_HI=12 STRIDE=c");
   case_line("vsharp_w1", "SQ_BUF_RSRC_WORD1", S_008F04_BASE_ADDRESS_HI(0x12) | S_008F04_STRIDE(12), buf);
   snprintf(buf, sizeof buf, "DST_SEL_X=%x DST_SEL_W=%x DATA_FORMAT=%x NUM_FORMAT=%x",
            V_008F0C_SQ_SEL_X, V_008F0C_SQ_SEL_1, V_008F0C_BUF_DATA_FORMAT_32_32_32,
            V_008F0C_BUF_NUM_FORMAT_FLOAT);
   case_line("vsharp_w3", "SQ_BUF_RSRC_WORD3",
             S_008F0C_DST_SEL_X(V_008F0C_SQ_SEL_X) | S_008F0C_DST_SEL_W(V_008F0C_SQ_SEL_1) |
                S_008F0C_DATA_FORMAT(V_008F0C_BUF_DATA_FORMAT_32_32_32) |
                S_008F0C_NUM_FORMAT(V_008F0C_BUF_NUM_FORMAT_FLOAT),
             buf);
   /* si_make_texture_descriptor: sRGB RGBA8 2D, 1920x1080, tiling slot 14, pitch 1920 */
   snprintf(buf, sizeof buf, "DATA_FORMAT=%x NUM_FORMAT=%x BASE_ADDRESS_HI=2", V_008F14_IMG_DATA_FORMAT_8_8_8_8,
            V_008F14_IMG_NUM_FORMAT_SRGB);
   case_line("tsharp_w1", "SQ_IMG_RSRC_WORD1",
             S_008F14_BASE_ADDRESS_HI(2) | S_008F14_DATA_FORMAT(V_008F14_IMG_DATA_FORMAT_8_8_8_8) |
                S_008F14_NUM_FORMAT(V_008F14_IMG_NUM_FORMAT_SRGB),
             buf);
   case_line("tsharp_w2", "SQ_IMG_RSRC_WORD2", S_008F18_WIDTH(1920 - 1) | S_008F18_HEIGHT(1080 - 1),
             "WIDTH=77f HEIGHT=437");
   snprintf(buf, sizeof buf, "TILING_INDEX=e TYPE=%x LAST_LEVEL=9", V_008F1C_SQ_RSRC_IMG_2D);
   case_line("tsharp_w3", "SQ_IMG_RSRC_WORD3",
             S_008F1C_TILING_INDEX(14) | S_008F1C_TYPE(V_008F1C_SQ_RSRC_IMG_2D) | S_008F1C_LAST_LEVEL(9),
             buf);
   case_line("tsharp_w4", "SQ_IMG_RSRC_WORD4", S_008F20_PITCH(1920 - 1) | S_008F20_DEPTH(0),
             "PITCH=77f DEPTH=0");
   /* si_create_sampler_state */
   snprintf(buf, sizeof buf, "CLAMP_X=%x CLAMP_Y=%x", V_008F30_SQ_TEX_WRAP, V_008F30_SQ_TEX_CLAMP_LAST_TEXEL);
   case_line("ssharp_w0", "SQ_IMG_SAMP_WORD0",
             S_008F30_CLAMP_X(V_008F30_SQ_TEX_WRAP) | S_008F30_CLAMP_Y(V_008F30_SQ_TEX_CLAMP_LAST_TEXEL), buf);
   snprintf(buf, sizeof buf, "XY_MAG_FILTER=%x XY_MIN_FILTER=%x MIP_FILTER=%x", V_008F38_SQ_TEX_XY_FILTER_BILINEAR,
            V_008F38_SQ_TEX_XY_FILTER_BILINEAR, V_008F38_SQ_TEX_MIP_FILTER_LINEAR);
   case_line("ssharp_w2", "SQ_IMG_SAMP_WORD2",
             S_008F38_XY_MAG_FILTER(V_008F38_SQ_TEX_XY_FILTER_BILINEAR) |
                S_008F38_XY_MIN_FILTER(V_008F38_SQ_TEX_XY_FILTER_BILINEAR) |
                S_008F38_MIP_FILTER(V_008F38_SQ_TEX_MIP_FILTER_LINEAR),
             buf);
   /* si_compute.c / radv_shader.c: a compute program, 12 user SGPRs, workgroup id x and z,
    * TG_SIZE, scratch, thread ids x/y, 2 KiB of LDS (GFX7 encodes LDS in 512-byte units). */
   case_line("cs_rsrc1", "COMPUTE_PGM_RSRC1",
             S_00B848_VGPRS((32 - 1) / 4) | S_00B848_SGPRS((24 - 1) / 8) | S_00B848_DX10_CLAMP(1) |
                S_00B848_IEEE_MODE(1) | S_00B848_FLOAT_MODE(0xc0),
             "VGPRS=7 SGPRS=2 DX10_CLAMP=1 IEEE_MODE=1 FLOAT_MODE=c0");
   case_line("cs_rsrc2", "COMPUTE_PGM_RSRC2",
             S_00B84C_USER_SGPR(12) | S_00B84C_SCRATCH_EN(1) | S_00B84C_TGID_X_EN(1) |
                S_00B84C_TGID_Y_EN(0) | S_00B84C_TGID_Z_EN(1) | S_00B84C_TG_SIZE_EN(1) |
                S_00B84C_TIDIG_COMP_CNT(1) | S_00B84C_LDS_SIZE(2048 / 512),
             "USER_SGPR=c SCRATCH_EN=1 TGID_X_EN=1 TGID_Y_EN=0 TGID_Z_EN=1 TG_SIZE_EN=1 "
             "TIDIG_COMP_CNT=1 LDS_SIZE=4");
   case_line("cs_num_thread_x", "COMPUTE_NUM_THREAD_X", S_00B81C_NUM_THREAD_FULL_GFX6(8),
             "NUM_THREAD_FULL=8 NUM_THREAD_PARTIAL=0");
   /* radv_shader.c: a VS that reads the primitive id (VGPR_COMP_CNT 2) and streams out
    * buffers 0 and 2. */
   case_line("vs_rsrc1_prim_id", "SPI_SHADER_PGM_RSRC1_VS",
             S_00B128_VGPRS((8 - 1) / 4) | S_00B128_VGPR_COMP_CNT(2), "VGPRS=1 VGPR_COMP_CNT=2");
   case_line("vs_rsrc2_so", "SPI_SHADER_PGM_RSRC2_VS",
             S_00B12C_USER_SGPR(6) | S_00B12C_SO_EN(1) | S_00B12C_SO_BASE0_EN(1) |
                S_00B12C_SO_BASE2_EN(1) | S_00B12C_SCRATCH_EN(1),
             "USER_SGPR=6 SO_EN=1 SO_BASE0_EN=1 SO_BASE1_EN=0 SO_BASE2_EN=1 SCRATCH_EN=1");
   case_line("primitiveid_en", "VGT_PRIMITIVEID_EN", S_028A84_PRIMITIVEID_EN(1), "PRIMITIVEID_EN=1");
   /* A PS reading linear_center, pos.y and the ancillary word (LLVM sets this ADDR for it). */
   case_line("ps_input_addr", "SPI_PS_INPUT_ADDR",
             S_0286D0_LINEAR_CENTER_ENA(1) | S_0286D0_POS_Y_FLOAT_ENA(1) | S_0286D0_ANCILLARY_ENA(1),
             "LINEAR_CENTER_ENA=1 POS_Y_FLOAT_ENA=1 ANCILLARY_ENA=1 PERSP_CENTER_ENA=0");
   return 0;
}
