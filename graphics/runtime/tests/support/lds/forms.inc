// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of forms.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x7e020280, // v_mov_b32_e32 v1, 0
    0x7e0402ff, 0x11223344, // v_mov_b32_e32 v2, 0x11223344
    0x7e0602ff, 0x55667788, // v_mov_b32_e32 v3, 0x55667788
    0x7e0802ff, 0x99aabbcc, // v_mov_b32_e32 v4, 0x99aabbcc
    0x7e0a02ff, 0xddeeff00, // v_mov_b32_e32 v5, 0xddeeff00
    0xd8780000, 0x00000401, // ds_write_b8 v1, v4
    0xd87c0002, 0x00000401, // ds_write_b16 v1, v4 offset:2
    0xd8340004, 0x00000401, // ds_write_b32 v1, v4 offset:4
    0xd9340008, 0x00000201, // ds_write_b64 v1, v[2:3] offset:8
    0xdb780010, 0x00000201, // ds_write_b96 v1, v[2:4] offset:16
    0xdb7c0020, 0x00000201, // ds_write_b128 v1, v[2:5] offset:32
    0xd8380d0c, 0x00050401, // ds_write2_b32 v1, v4, v5 offset0:12 offset1:13
    0xd9380807, 0x00040201, // ds_write2_b64 v1, v[2:3], v[4:5] offset0:7 offset1:8
    0xd83c0201, 0x00030201, // ds_write2st64_b32 v1, v2, v3 offset0:1 offset1:2
    0xd93c0302, 0x00020401, // ds_write2st64_b64 v1, v[4:5], v[2:3] offset0:2 offset1:3
    0x7e1802ff, 0x80000010, // v_mov_b32_e32 v12, 0x80000010
    0x7e1a02ff, 0x80000010, // v_mov_b32_e32 v13, 0x80000010
    0x7e1c02ff, 0x80000010, // v_mov_b32_e32 v14, 0x80000010
    0x7e1e02ff, 0x80000010, // v_mov_b32_e32 v15, 0x80000010
    0x7e0c02ff, 0x00000300, // v_mov_b32_e32 v6, 0x300
    0xdb7c0000, 0x00000c06, // ds_write_b128 v6, v[12:15]
    0xdb7c0010, 0x00000c06, // ds_write_b128 v6, v[12:15] offset:16
    0xdb7c0020, 0x00000c06, // ds_write_b128 v6, v[12:15] offset:32
    0xdb7c0030, 0x00000c06, // ds_write_b128 v6, v[12:15] offset:48
    0xdb7c0040, 0x00000c06, // ds_write_b128 v6, v[12:15] offset:64
    0xdb7c0050, 0x00000c06, // ds_write_b128 v6, v[12:15] offset:80
    0xdb7c0060, 0x00000c06, // ds_write_b128 v6, v[12:15] offset:96
    0xdb7c0070, 0x00000c06, // ds_write_b128 v6, v[12:15] offset:112
    0xd8340450, 0x00000c01, // ds_write_b32 v1, v12 offset:1104
    0xd8340550, 0x00000c01, // ds_write_b32 v1, v12 offset:1360
    0x7e0e02a0, // v_mov_b32_e32 v7, 32
    0x7e1002ff, 0x0000ff0f, // v_mov_b32_e32 v8, 0xff0f
    0xd8000000, 0x00000706, // ds_add_u32 v6, v7
    0xd8800004, 0x09000706, // ds_add_rtn_u32 v9, v6, v7 offset:4
    0xe0700800, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2048
    0xd8040008, 0x00000706, // ds_sub_u32 v6, v7 offset:8
    0xd884000c, 0x09000706, // ds_sub_rtn_u32 v9, v6, v7 offset:12
    0xe0700804, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2052
    0xd8080010, 0x00000706, // ds_rsub_u32 v6, v7 offset:16
    0xd8880014, 0x09000706, // ds_rsub_rtn_u32 v9, v6, v7 offset:20
    0xe0700808, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2056
    0xd80c0018, 0x00000706, // ds_inc_u32 v6, v7 offset:24
    0xd88c001c, 0x09000706, // ds_inc_rtn_u32 v9, v6, v7 offset:28
    0xe070080c, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2060
    0xd8100020, 0x00000706, // ds_dec_u32 v6, v7 offset:32
    0xd8900024, 0x09000706, // ds_dec_rtn_u32 v9, v6, v7 offset:36
    0xe0700810, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2064
    0xd8140028, 0x00000706, // ds_min_i32 v6, v7 offset:40
    0xd894002c, 0x09000706, // ds_min_rtn_i32 v9, v6, v7 offset:44
    0xe0700814, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2068
    0xd8180030, 0x00000706, // ds_max_i32 v6, v7 offset:48
    0xd8980034, 0x09000706, // ds_max_rtn_i32 v9, v6, v7 offset:52
    0xe0700818, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2072
    0xd81c0038, 0x00000706, // ds_min_u32 v6, v7 offset:56
    0xd89c003c, 0x09000706, // ds_min_rtn_u32 v9, v6, v7 offset:60
    0xe070081c, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2076
    0xd8200040, 0x00000706, // ds_max_u32 v6, v7 offset:64
    0xd8a00044, 0x09000706, // ds_max_rtn_u32 v9, v6, v7 offset:68
    0xe0700820, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2080
    0xd8240048, 0x00000706, // ds_and_b32 v6, v7 offset:72
    0xd8a4004c, 0x09000706, // ds_and_rtn_b32 v9, v6, v7 offset:76
    0xe0700824, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2084
    0xd8280050, 0x00000706, // ds_or_b32 v6, v7 offset:80
    0xd8a80054, 0x09000706, // ds_or_rtn_b32 v9, v6, v7 offset:84
    0xe0700828, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2088
    0xd82c0058, 0x00000706, // ds_xor_b32 v6, v7 offset:88
    0xd8ac005c, 0x09000706, // ds_xor_rtn_b32 v9, v6, v7 offset:92
    0xe070082c, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2092
    0xd8300060, 0x00080706, // ds_mskor_b32 v6, v7, v8 offset:96
    0xd8b00064, 0x09080706, // ds_mskor_rtn_b32 v9, v6, v7, v8 offset:100
    0xe0700830, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2096
    0xd8400068, 0x00080706, // ds_cmpst_b32 v6, v7, v8 offset:104
    0xd8c0006c, 0x09080c06, // ds_cmpst_rtn_b32 v9, v6, v12, v8 offset:108
    0xe0700834, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2100
    0xd8b40070, 0x09000706, // ds_wrxchg_rtn_b32 v9, v6, v7 offset:112
    0xe0700838, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2104
    0xd8d00074, 0x09080706, // ds_wrap_rtn_b32 v9, v6, v7, v8 offset:116
    0xe070083c, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2108
    0x7e1602ff, 0x00000378, // v_mov_b32_e32 v11, 0x378
    0xd8b80100, 0x0908070b, // ds_wrxchg2_rtn_b32 v[9:10], v11, v7, v8 offset1:1
    0xe0700840, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2112
    0xe0700844, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:2116
    0x7e1602ff, 0x00000450, // v_mov_b32_e32 v11, 0x450
    0xd8bc0100, 0x0908070b, // ds_wrxchg2st64_rtn_b32 v[9:10], v11, v7, v8 offset1:1
    0xe0700848, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:2120
    0xe070084c, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:2124
    0xd8500000, 0x00000000, // ds_nop
    0xd8e80000, 0x09000001, // ds_read_u8 v9, v1
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c00, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3072
    0xd8e40000, 0x09000001, // ds_read_i8 v9, v1
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c04, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3076
    0xd8f00002, 0x09000001, // ds_read_u16 v9, v1 offset:2
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c08, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3080
    0xd8ec0002, 0x09000001, // ds_read_i16 v9, v1 offset:2
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c0c, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3084
    0xd8d80004, 0x09000001, // ds_read_b32 v9, v1 offset:4
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c10, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3088
    0xd9d80008, 0x09000001, // ds_read_b64 v[9:10], v1 offset:8
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c14, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3092
    0xe0700c18, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:3096
    0xdbf80010, 0x09000001, // ds_read_b96 v[9:11], v1 offset:16
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c1c, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3100
    0xe0700c20, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:3104
    0xe0700c24, 0x80000b00, // buffer_store_dword v11, off, s[0:3], 0 offset:3108
    0xdbfc0020, 0x09000001, // ds_read_b128 v[9:12], v1 offset:32
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c28, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3112
    0xe0700c2c, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:3116
    0xe0700c30, 0x80000b00, // buffer_store_dword v11, off, s[0:3], 0 offset:3120
    0xe0700c34, 0x80000c00, // buffer_store_dword v12, off, s[0:3], 0 offset:3124
    0xd8dc0d0c, 0x09000001, // ds_read2_b32 v[9:10], v1 offset0:12 offset1:13
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c38, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3128
    0xe0700c3c, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:3132
    0xd9dc0807, 0x09000001, // ds_read2_b64 v[9:12], v1 offset0:7 offset1:8
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c40, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3136
    0xe0700c44, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:3140
    0xe0700c48, 0x80000b00, // buffer_store_dword v11, off, s[0:3], 0 offset:3144
    0xe0700c4c, 0x80000c00, // buffer_store_dword v12, off, s[0:3], 0 offset:3148
    0xd8e00201, 0x09000001, // ds_read2st64_b32 v[9:10], v1 offset0:1 offset1:2
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c50, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3152
    0xe0700c54, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:3156
    0xd9e00302, 0x09000001, // ds_read2st64_b64 v[9:12], v1 offset0:2 offset1:3
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0700c58, 0x80000900, // buffer_store_dword v9, off, s[0:3], 0 offset:3160
    0xe0700c5c, 0x80000a00, // buffer_store_dword v10, off, s[0:3], 0 offset:3164
    0xe0700c60, 0x80000b00, // buffer_store_dword v11, off, s[0:3], 0 offset:3168
    0xe0700c64, 0x80000c00, // buffer_store_dword v12, off, s[0:3], 0 offset:3172
    0x7e0c0280, // v_mov_b32_e32 v6, 0
    0xb0040080, // s_movk_i32 s4, 0x80
    0xdbfc0000, 0x0c000006, // ds_read_b128 v[12:15], v6
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0781000, 0x80000c06, // buffer_store_dwordx4 v[12:15], v6, s[0:3], 0 offen
    0x4a0c0c90, // v_add_i32_e32 v6, vcc, 16, v6
    0x80848104, // s_sub_u32 s4, s4, 1
    0xbf078004, // s_cmp_lg_u32 s4, 0
    0xbf85fff7, // s_cbranch_scc1 dump
    0xbf810000, // s_endpgm
]
