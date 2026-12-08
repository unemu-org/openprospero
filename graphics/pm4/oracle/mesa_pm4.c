/*
 * Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Known-answer generator for graphics/pm4: builds PM4 packets with Mesa's own emitters
 * and prints them with the parameters that went in. The Rust test
 * (tests/mesa.rs) decodes each buffer and checks the fields against the parameters.
 *
 * Two kinds of case:
 *  - "ac": calls a function from Mesa src/amd/common/ac_cmdbuf_cp.c (compiled from the
 *    Mesa checkout by build.sh, not copied), or a set-register macro from ac_cmdbuf.h.
 *  - "rs": repeats the radeon_emit() sequence of a radeonsi/radv emitter that has no
 *    ac_* helper (draws, dispatches, DMA_DATA, CONTEXT_CONTROL), with the same sid.h and
 *    amdgfxregs.h macros. The source line is named next to each case.
 *
 * Output, one case per line:  name|key=value ...|dword dword ...  (all numbers in hex)
 */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

#include "ac_cmdbuf.h"
#include "ac_cmdbuf_cp.h"
#include "sid.h"

/* ac_cmdbuf_cp.c logs through mesa_log on paths these cases do not take. */
void mesa_log(int level, const char *tag, const char *format, ...)
{
   (void)level;
   (void)tag;
   (void)format;
}

static uint32_t buf[256];
static struct ac_cmdbuf cs;

static void reset(void)
{
   memset(buf, 0, sizeof(buf));
   memset(&cs, 0, sizeof(cs));
   cs.buf = buf;
   cs.max_dw = 256;
}

static void out(const char *name, const char *fmt, ...)
{
   va_list ap;
   printf("%s|", name);
   va_start(ap, fmt);
   vprintf(fmt, ap);
   va_end(ap);
   printf("|");
   for (unsigned i = 0; i < cs.cdw; i++)
      printf(i ? " %08x" : "%08x", buf[i]);
   printf("\n");
}

/* Each begin/end pair is its own block: ac_cmdbuf_begin declares locals. */
#define EMIT_BEGIN() { ac_cmdbuf_begin(&cs)
#define EMIT(x) ac_cmdbuf_emit(x)
#define EMIT_END() ac_cmdbuf_end(); }

int main(void)
{
   uint64_t va;

   /* ac_emit_cp_indirect_buffer */
   reset();
   va = 0x00AB12345670ull;
   ac_emit_cp_indirect_buffer(&cs, va, 0x1234, AC_CP_INDIRECT_BUFFER_VALID, false);
   out("ib_call", "target=%llx size=%x chain=0 valid=1 pred=0", (unsigned long long)va, 0x1234);

   reset();
   va = 0x0000FFFF0000ull;
   ac_emit_cp_indirect_buffer(&cs, va, 0xFFFFF,
                              AC_CP_INDIRECT_BUFFER_CHAIN | AC_CP_INDIRECT_BUFFER_VALID, true);
   out("ib_chain", "target=%llx size=%x chain=1 valid=1 pred=1", (unsigned long long)va, 0xFFFFF);

   /* ac_emit_cp_write_data */
   reset();
   {
      const uint32_t data[3] = {0x11111111, 0x22222222, 0x33333333};
      va = 0x0012345678ull;
      ac_emit_cp_write_data(&cs, V_371_PREFETCH_PARSER, V_371_MEMORY, va, 3, data, true);
      out("write_data", "engine=1 dst_sel=5 addr=%llx confirm=1 data=11111111,22222222,33333333 pred=1",
          (unsigned long long)va);
   }
   reset();
   va = 0x0000C0DE00ull;
   ac_emit_cp_write_data_imm(&cs, V_371_MICRO_ENGINE, va, 0xFEEDF00D);
   out("write_data_imm", "engine=0 dst_sel=5 addr=%llx confirm=1 data=feedf00d pred=0",
       (unsigned long long)va);

   /* ac_emit_cp_wait_mem */
   reset();
   va = 0x00F0000040ull;
   ac_emit_cp_wait_mem(&cs, va, 0x1, 0xFFFFFFFF, WAIT_REG_MEM_EQUAL | WAIT_REG_MEM_PFP);
   out("wait_mem_eq_pfp", "addr=%llx ref=1 mask=ffffffff function=3 mem_space=1 pfp=1 poll=4",
       (unsigned long long)va);
   reset();
   ac_emit_cp_wait_mem(&cs, va, 0x80, 0xF0, WAIT_REG_MEM_NOT_EQUAL);
   out("wait_mem_ne", "addr=%llx ref=80 mask=f0 function=4 mem_space=1 pfp=0 poll=4",
       (unsigned long long)va);
   reset();
   ac_emit_cp_wait_mem(&cs, va, 0x7, 0xFF, WAIT_REG_MEM_GREATER_OR_EQUAL);
   out("wait_mem_ge", "addr=%llx ref=7 mask=ff function=5 mem_space=1 pfp=0 poll=4",
       (unsigned long long)va);

   /* ac_emit_cp_release_mem: GFX7 graphics emits two EVENT_WRITE_EOPs. */
   reset();
   va = 0x00DEAD0000ull;
   ac_emit_cp_release_mem(&cs, GFX7, AMD_IP_GFX, V_028A90_BOTTOM_OF_PIPE_TS,
                          EVENT_TC_ACTION_ENA | EVENT_TC_WB_ACTION_ENA, EOP_DST_SEL_MEM,
                          EOP_INT_SEL_SEND_DATA_AFTER_WR_CONFIRM, EOP_DATA_SEL_VALUE_32BIT, va,
                          0x12345678, 0x00BEEF0000ull);
   out("eop_gfx7", "event=%x index=5 actions=%x dst_sel=0 int_sel=3 data_sel=1 addr=%llx data=12345678 bug_addr=%llx",
       V_028A90_BOTTOM_OF_PIPE_TS, EVENT_TC_ACTION_ENA | EVENT_TC_WB_ACTION_ENA,
       (unsigned long long)va, 0x00BEEF0000ull);

   /* GFX7 compute: RELEASE_MEM. */
   reset();
   ac_emit_cp_release_mem(&cs, GFX7, AMD_IP_COMPUTE, V_028A90_BOTTOM_OF_PIPE_TS, 0,
                          EOP_DST_SEL_TC_L2, EOP_INT_SEL_NONE, EOP_DATA_SEL_VALUE_64BIT, va, 7, 0);
   out("release_mem_gfx7_compute", "event=%x index=5 actions=0 dst_sel=1 int_sel=0 data_sel=2 addr=%llx data=7",
       V_028A90_BOTTOM_OF_PIPE_TS, (unsigned long long)va);

   /* GFX8 graphics, PS_DONE: EVENT_WRITE_EOS (same layout on GFX6-8; GFX7 rewrites PS_DONE
    * to BOTTOM_OF_PIPE_TS, so GFX8 is the level that reaches this path). */
   reset();
   ac_emit_cp_release_mem(&cs, GFX8, AMD_IP_GFX, V_028A90_PS_DONE, 0, EOP_DST_SEL_MEM,
                          EOP_INT_SEL_NONE, EOP_DATA_SEL_VALUE_32BIT, va, 0xABCD, 0);
   out("eos_gfx8", "event=%x index=6 data_sel=2 addr=%llx data=abcd", V_028A90_PS_DONE,
       (unsigned long long)va);

   reset();
   ac_emit_cp_release_mem(&cs, GFX6, AMD_IP_GFX, V_028A90_CS_DONE, 0, EOP_DST_SEL_MEM,
                          EOP_INT_SEL_NONE, EOP_DATA_SEL_VALUE_32BIT, va, 0xFEED, 0);
   out("eos_cs_gfx6", "event=%x index=6 data_sel=2 addr=%llx data=feed", V_028A90_CS_DONE,
       (unsigned long long)va);

   /* rs: same EOS packet layout, using sid.h's GDS selector and data packing.
    * This must decode distinctly from an immediate fence; execution requires GDS. */
   reset();
   EMIT_BEGIN();
   EMIT(PKT3(PKT3_EVENT_WRITE_EOS, 3, 0));
   EMIT(EVENT_TYPE(V_028A90_CS_DONE) | EVENT_INDEX(6));
   EMIT((uint32_t)va);
   EMIT(((va >> 32) & 0xffff) | EOS_DATA_SEL(EOS_DATA_SEL_GDS));
   EMIT(EOP_DATA_GDS(3, 2));
   EMIT_END();
   out("eos_gds", "event=%x index=6 data_sel=1 addr=%llx data=20003", V_028A90_CS_DONE,
       (unsigned long long)va);

   /* ac_cmdbuf_event_write is the helper used by radeonsi si_barrier.c. */
   const unsigned events[] = {V_028A90_CS_PARTIAL_FLUSH, V_028A90_VS_PARTIAL_FLUSH,
                              V_028A90_PS_PARTIAL_FLUSH, V_028A90_CACHE_FLUSH_AND_INV_EVENT};
   for (unsigned i = 0; i < 4; i++) {
      reset();
      EMIT_BEGIN();
      ac_cmdbuf_event_write(events[i]);
      EMIT_END();
      char name[32];
      snprintf(name, sizeof(name), "event_flush_%u", i);
      out(name, "event=%x index=%x control=0", events[i], i < 3 ? 4 : 0);
   }

   /* ac_emit_cp_acquire_mem: GFX7 compute is ACQUIRE_MEM with the compute shader-type bit,
    * GFX7 graphics is SURFACE_SYNC. */
   {
      const uint32_t cntl = S_0301F0_TC_ACTION_ENA(1) | S_0301F0_SH_KCACHE_ACTION_ENA(1);
      reset();
      ac_emit_cp_acquire_mem(&cs, GFX7, AMD_IP_COMPUTE, V_581A_MICRO_ENGINE, cntl);
      out("acquire_mem_gfx7_compute", "coher_cntl=%x size=ffffffffff base=0 poll=a compute=1", cntl);
      reset();
      ac_emit_cp_acquire_mem(&cs, GFX7, AMD_IP_GFX, V_581A_MICRO_ENGINE, cntl);
      out("surface_sync_gfx7", "coher_cntl=%x size=ffffffff base=0 poll=a", cntl);
   }

   reset();
   ac_emit_cp_pfp_sync_me(&cs, true);
   out("pfp_sync_me", "pred=1");

   reset();
   ac_emit_cp_nop(&cs, 0x68750777);
   out("nop", "value=68750777");

   /* ac_cmdbuf.h set-register macros. */
   reset();
   EMIT_BEGIN();
   ac_cmdbuf_set_ctx_reg(R_028000_DB_RENDER_CONTROL, 0xCAFE0001);
   EMIT_END();
   out("set_ctx_reg", "reg=%x index=0 values=cafe0001", R_028000_DB_RENDER_CONTROL);

   reset();
   EMIT_BEGIN();
   ac_cmdbuf_set_ctx_reg_idx(R_028A94_VGT_MULTI_PRIM_IB_RESET_EN, 2, 1);
   EMIT_END();
   out("set_ctx_reg_idx", "reg=%x index=2 values=1", R_028A94_VGT_MULTI_PRIM_IB_RESET_EN);

   reset();
   EMIT_BEGIN();
   ac_cmdbuf_set_sh_reg_seq(R_00B130_SPI_SHADER_USER_DATA_VS_0, 4);
   EMIT(0xA0);
   EMIT(0xA1);
   EMIT(0xA2);
   EMIT(0xA3);
   EMIT_END();
   out("set_sh_reg_seq", "reg=%x index=0 values=a0,a1,a2,a3", R_00B130_SPI_SHADER_USER_DATA_VS_0);

   reset();
   EMIT_BEGIN();
   ac_cmdbuf_set_ucfg_reg(R_030908_VGT_PRIMITIVE_TYPE, 4);
   EMIT_END();
   out("set_ucfg_reg", "reg=%x index=0 values=4", R_030908_VGT_PRIMITIVE_TYPE);

   /* A GFX6 config register; it only exercises the config window arithmetic. */
   reset();
   EMIT_BEGIN();
   ac_cmdbuf_set_cfg_reg(R_008A60_PA_SU_LINE_STIPPLE_VALUE, 0x55);
   EMIT_END();
   out("set_cfg_reg", "reg=%x index=0 values=55", R_008A60_PA_SU_LINE_STIPPLE_VALUE);

   /* rs: radeonsi si_cp_dma.c si_emit_cp_dma, GFX7 branch, clear with CP_DMA_SYNC and
    * cp_dma_use_L2. */
   reset();
   {
      uint32_t header = S_501_CP_SYNC(1) | S_501_DST_SEL(V_501_DST_ADDR_TC_L2) |
                        S_501_SRC_SEL(V_501_DATA);
      uint32_t command = S_415_BYTE_COUNT(0x1000) | S_415_RAW_WAIT(1);
      uint64_t dst = 0x0045670000ull;
      EMIT_BEGIN();
      EMIT(PKT3(PKT3_DMA_DATA, 5, 0));
      EMIT(header);
      EMIT(0xDEADBEEF);
      EMIT(0);
      EMIT(dst);
      EMIT(dst >> 32);
      EMIT(command);
      EMIT_END();
      out("dma_clear", "src_sel=2 dst_sel=3 cp_sync=1 fill=deadbeef dst=%llx bytes=1000 raw_wait=1 das=0 daic=0",
          (unsigned long long)dst);
   }
   /* rs: same emitter, copy through L2 to a register destination with no increment. */
   reset();
   {
      uint32_t header = S_501_DST_SEL(V_501_DST_ADDR_TC_L2) | S_501_SRC_SEL(V_501_SRC_ADDR_TC_L2) |
                        S_501_ENGINE(V_501_PFP);
      uint32_t command = S_415_BYTE_COUNT(4) | S_415_DAS(1) | S_415_DAIC(1);
      uint64_t src = 0x00AA000000ull, dst = 0xA0B4;
      EMIT_BEGIN();
      EMIT(PKT3(PKT3_DMA_DATA, 5, 0));
      EMIT(header);
      EMIT(src);
      EMIT(src >> 32);
      EMIT(dst);
      EMIT(dst >> 32);
      EMIT(command);
      EMIT_END();
      out("dma_copy_to_reg", "src_sel=3 dst_sel=3 cp_sync=0 pfp=1 src=%llx dst=%llx bytes=4 raw_wait=0 das=1 daic=1",
          (unsigned long long)src, (unsigned long long)dst);
   }

   /* rs: radeonsi si_state_draw.cpp (si_emit_draw_packets) and radv_dgc.c. */
   reset();
   {
      uint64_t ib = 0x0010000100ull;
      EMIT_BEGIN();
      EMIT(PKT3(PKT3_INDEX_TYPE, 0, 0));
      EMIT(S_028A7C_INDEX_TYPE(1));
      EMIT(PKT3(PKT3_NUM_INSTANCES, 0, 0));
      EMIT(3);
      EMIT(PKT3(PKT3_INDEX_BASE, 1, 0));
      EMIT(ib);
      EMIT(ib >> 32);
      EMIT(PKT3(PKT3_INDEX_BUFFER_SIZE, 0, 0));
      EMIT(600);
      EMIT(PKT3(PKT3_DRAW_INDEX_2, 4, 1));
      EMIT(600);
      EMIT(ib + 12);
      EMIT((ib + 12) >> 32);
      EMIT(36);
      EMIT(V_0287F0_DI_SRC_SEL_DMA);
      EMIT(PKT3(PKT3_DRAW_INDEX_OFFSET_2, 3, 0));
      EMIT(600);
      EMIT(6);
      EMIT(12);
      EMIT(V_0287F0_DI_SRC_SEL_DMA);
      EMIT(PKT3(PKT3_DRAW_INDEX_AUTO, 1, 0));
      EMIT(4);
      EMIT(V_0287F0_DI_SRC_SEL_AUTO_INDEX);
      EMIT_END();
      out("draws", "index_type=1 instances=3 index_base=%llx index_size=258 d2_addr=%llx d2_count=24 d2_pred=1 o2_offset=6 o2_count=c auto_count=4 auto_init=%x",
          (unsigned long long)ib, (unsigned long long)(ib + 12), V_0287F0_DI_SRC_SEL_AUTO_INDEX);
   }
   reset();
   {
      uint64_t args = 0x0077000000ull;
      unsigned base_vtx = (R_00B130_SPI_SHADER_USER_DATA_VS_0 + 4 * 4 - SI_SH_REG_OFFSET) >> 2;
      unsigned start_inst = (R_00B130_SPI_SHADER_USER_DATA_VS_0 + 5 * 4 - SI_SH_REG_OFFSET) >> 2;
      EMIT_BEGIN();
      EMIT(PKT3(PKT3_SET_BASE, 2, 0));
      EMIT(1);
      EMIT(args);
      EMIT(args >> 32);
      EMIT(PKT3(PKT3_DRAW_INDEX_INDIRECT, 3, 0));
      EMIT(0x20);
      EMIT(base_vtx);
      EMIT(start_inst);
      EMIT(V_0287F0_DI_SRC_SEL_DMA);
      EMIT_END();
      out("draw_indirect", "base_index=1 base=%llx indexed=1 offset=20 base_vtx=%x start_inst=%x",
          (unsigned long long)args, base_vtx, start_inst);
   }
   /* rs: radv_cmd_buffer.c radv_emit_dispatch_packets. */
   reset();
   {
      uint32_t init = S_00B800_COMPUTE_SHADER_EN(1);
      uint64_t args = 0x0088000040ull;
      EMIT_BEGIN();
      EMIT(PKT3(PKT3_DISPATCH_DIRECT, 3, 0) | PKT3_SHADER_TYPE_S(1));
      EMIT(8);
      EMIT(4);
      EMIT(2);
      EMIT(init);
      EMIT(PKT3(PKT3_DISPATCH_INDIRECT, 1, 0) | PKT3_SHADER_TYPE_S(1));
      EMIT(0x10);
      EMIT(init);
      EMIT(PKT3(PKT3_DISPATCH_INDIRECT, 2, 0) | PKT3_SHADER_TYPE_S(1));
      EMIT(args);
      EMIT(args >> 32);
      EMIT(init);
      EMIT_END();
      out("dispatch", "x=8 y=4 z=2 init=%x offset=10 addr=%llx", init, (unsigned long long)args);
   }
   /* rs: radeonsi si_state.c (gfx preamble) and radeon_event_write. */
   reset();
   {
      uint32_t load = S_281_UPDATE_LOAD_ENABLES(1) | S_281_LOAD_PER_CONTEXT_STATE(1);
      uint32_t shadow = S_282_UPDATE_SHADOW_ENABLES(1);
      uint64_t zpass = 0x0099000010ull;
      EMIT_BEGIN();
      EMIT(PKT3(PKT3_CONTEXT_CONTROL, 1, 0));
      EMIT(load);
      EMIT(shadow);
      EMIT(PKT3(PKT3_CLEAR_STATE, 0, 0));
      EMIT(0);
      EMIT(PKT3(PKT3_EVENT_WRITE, 0, 0));
      EMIT(EVENT_TYPE(V_028A90_PS_PARTIAL_FLUSH) | EVENT_INDEX(4));
      EMIT(PKT3(PKT3_EVENT_WRITE, 2, 0));
      EMIT(EVENT_TYPE(V_028A90_ZPASS_DONE) | EVENT_INDEX(1));
      EMIT(zpass);
      EMIT(zpass >> 32);
      EMIT(PKT3_NOP_PAD);
      EMIT(PKT2_NOP_PAD);
      EMIT_END();
      out("preamble", "load=%x shadow=%x flush_event=%x zpass_event=%x zpass_addr=%llx", load, shadow,
          V_028A90_PS_PARTIAL_FLUSH, V_028A90_ZPASS_DONE, (unsigned long long)zpass);
   }
   return 0;
}
