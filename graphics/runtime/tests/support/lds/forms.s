// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: every DS form compute admits, once, in one thread.
// s[0:3] output V# (stride 0, 8 KiB); 2 KiB LDS. out bytes 0..2047: the final LDS image (ds_read_b128
// + buffer_store_dwordx4); 2048..: values returned by the *_rtn forms, in order;
// 3072..: the read forms, in order. Generated layout: see tests/compute_lds.rs.
s_mov_b32 m0, -1
v_mov_b32_e32 v1, 0
v_mov_b32_e32 v2, 0x11223344
v_mov_b32_e32 v3, 0x55667788
v_mov_b32_e32 v4, 0x99aabbcc
v_mov_b32_e32 v5, 0xddeeff00
ds_write_b8 v1, v4
ds_write_b16 v1, v4 offset:2
ds_write_b32 v1, v4 offset:4
ds_write_b64 v1, v[2:3] offset:8
ds_write_b96 v1, v[2:4] offset:16
ds_write_b128 v1, v[2:5] offset:32
ds_write2_b32 v1, v4, v5 offset0:12 offset1:13
ds_write2_b64 v1, v[2:3], v[4:5] offset0:7 offset1:8
ds_write2st64_b32 v1, v2, v3 offset0:1 offset1:2
ds_write2st64_b64 v1, v[4:5], v[2:3] offset0:2 offset1:3
// Atomics: dwords at 768..895, 1104 and 1360 start as 0x80000010.
v_mov_b32_e32 v12, 0x80000010
v_mov_b32_e32 v13, 0x80000010
v_mov_b32_e32 v14, 0x80000010
v_mov_b32_e32 v15, 0x80000010
v_mov_b32_e32 v6, 0x300
ds_write_b128 v6, v[12:15]
ds_write_b128 v6, v[12:15] offset:16
ds_write_b128 v6, v[12:15] offset:32
ds_write_b128 v6, v[12:15] offset:48
ds_write_b128 v6, v[12:15] offset:64
ds_write_b128 v6, v[12:15] offset:80
ds_write_b128 v6, v[12:15] offset:96
ds_write_b128 v6, v[12:15] offset:112
ds_write_b32 v1, v12 offset:1104
ds_write_b32 v1, v12 offset:1360
v_mov_b32_e32 v7, 0x20
v_mov_b32_e32 v8, 0xff0f
ds_add_u32 v6, v7 offset:0
ds_add_rtn_u32 v9, v6, v7 offset:4
buffer_store_dword v9, off, s[0:3], 0 offset:2048
ds_sub_u32 v6, v7 offset:8
ds_sub_rtn_u32 v9, v6, v7 offset:12
buffer_store_dword v9, off, s[0:3], 0 offset:2052
ds_rsub_u32 v6, v7 offset:16
ds_rsub_rtn_u32 v9, v6, v7 offset:20
buffer_store_dword v9, off, s[0:3], 0 offset:2056
ds_inc_u32 v6, v7 offset:24
ds_inc_rtn_u32 v9, v6, v7 offset:28
buffer_store_dword v9, off, s[0:3], 0 offset:2060
ds_dec_u32 v6, v7 offset:32
ds_dec_rtn_u32 v9, v6, v7 offset:36
buffer_store_dword v9, off, s[0:3], 0 offset:2064
ds_min_i32 v6, v7 offset:40
ds_min_rtn_i32 v9, v6, v7 offset:44
buffer_store_dword v9, off, s[0:3], 0 offset:2068
ds_max_i32 v6, v7 offset:48
ds_max_rtn_i32 v9, v6, v7 offset:52
buffer_store_dword v9, off, s[0:3], 0 offset:2072
ds_min_u32 v6, v7 offset:56
ds_min_rtn_u32 v9, v6, v7 offset:60
buffer_store_dword v9, off, s[0:3], 0 offset:2076
ds_max_u32 v6, v7 offset:64
ds_max_rtn_u32 v9, v6, v7 offset:68
buffer_store_dword v9, off, s[0:3], 0 offset:2080
ds_and_b32 v6, v7 offset:72
ds_and_rtn_b32 v9, v6, v7 offset:76
buffer_store_dword v9, off, s[0:3], 0 offset:2084
ds_or_b32 v6, v7 offset:80
ds_or_rtn_b32 v9, v6, v7 offset:84
buffer_store_dword v9, off, s[0:3], 0 offset:2088
ds_xor_b32 v6, v7 offset:88
ds_xor_rtn_b32 v9, v6, v7 offset:92
buffer_store_dword v9, off, s[0:3], 0 offset:2092
ds_mskor_b32 v6, v7, v8 offset:96
ds_mskor_rtn_b32 v9, v6, v7, v8 offset:100
buffer_store_dword v9, off, s[0:3], 0 offset:2096
ds_cmpst_b32 v6, v7, v8 offset:104
ds_cmpst_rtn_b32 v9, v6, v12, v8 offset:108
buffer_store_dword v9, off, s[0:3], 0 offset:2100
ds_wrxchg_rtn_b32 v9, v6, v7 offset:112
buffer_store_dword v9, off, s[0:3], 0 offset:2104
ds_wrap_rtn_b32 v9, v6, v7, v8 offset:116
buffer_store_dword v9, off, s[0:3], 0 offset:2108
v_mov_b32_e32 v11, 0x378
ds_wrxchg2_rtn_b32 v[9:10], v11, v7, v8 offset1:1
buffer_store_dword v9, off, s[0:3], 0 offset:2112
buffer_store_dword v10, off, s[0:3], 0 offset:2116
v_mov_b32_e32 v11, 0x450
ds_wrxchg2st64_rtn_b32 v[9:10], v11, v7, v8 offset1:1
buffer_store_dword v9, off, s[0:3], 0 offset:2120
buffer_store_dword v10, off, s[0:3], 0 offset:2124
ds_nop
// Read forms.
ds_read_u8 v9, v1
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3072
ds_read_i8 v9, v1
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3076
ds_read_u16 v9, v1 offset:2
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3080
ds_read_i16 v9, v1 offset:2
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3084
ds_read_b32 v9, v1 offset:4
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3088
ds_read_b64 v[9:10], v1 offset:8
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3092
buffer_store_dword v10, off, s[0:3], 0 offset:3096
ds_read_b96 v[9:11], v1 offset:16
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3100
buffer_store_dword v10, off, s[0:3], 0 offset:3104
buffer_store_dword v11, off, s[0:3], 0 offset:3108
ds_read_b128 v[9:12], v1 offset:32
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3112
buffer_store_dword v10, off, s[0:3], 0 offset:3116
buffer_store_dword v11, off, s[0:3], 0 offset:3120
buffer_store_dword v12, off, s[0:3], 0 offset:3124
ds_read2_b32 v[9:10], v1 offset0:12 offset1:13
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3128
buffer_store_dword v10, off, s[0:3], 0 offset:3132
ds_read2_b64 v[9:12], v1 offset0:7 offset1:8
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3136
buffer_store_dword v10, off, s[0:3], 0 offset:3140
buffer_store_dword v11, off, s[0:3], 0 offset:3144
buffer_store_dword v12, off, s[0:3], 0 offset:3148
ds_read2st64_b32 v[9:10], v1 offset0:1 offset1:2
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3152
buffer_store_dword v10, off, s[0:3], 0 offset:3156
ds_read2st64_b64 v[9:12], v1 offset0:2 offset1:3
s_waitcnt lgkmcnt(0)
buffer_store_dword v9, off, s[0:3], 0 offset:3160
buffer_store_dword v10, off, s[0:3], 0 offset:3164
buffer_store_dword v11, off, s[0:3], 0 offset:3168
buffer_store_dword v12, off, s[0:3], 0 offset:3172
// Dump the whole allocation: 128 x 16 bytes.
v_mov_b32_e32 v6, 0
s_movk_i32 s4, 0x80
dump:
ds_read_b128 v[12:15], v6
s_waitcnt lgkmcnt(0)
buffer_store_dwordx4 v[12:15], v6, s[0:3], 0 offen
v_add_i32_e32 v6, vcc, 16, v6
s_sub_u32 s4, s4, 1
s_cmp_lg_u32 s4, 0
s_cbranch_scc1 dump
s_endpgm
