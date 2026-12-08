// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernels, encodings from LLVM 21 llvm-mc -mcpu=gfx701.
#[allow(dead_code)]
const FILL: &[u32] = &[
    0x8f048604, // s_lshl_b32 s4, s4, 6
    0x4a000004, // v_add_i32_e32 v0, vcc, s4, v0
    0x7e0202ff, 0xdecafbad, // v_mov_b32_e32 v1, 0xdecafbad
    0xe0702000, 0x80000100, // buffer_store_dword v1, v0, s[0:3], 0 idxen
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const COPY: &[u32] = &[
    0x8f088608, // s_lshl_b32 s8, s8, 6
    0x4a000008, // v_add_i32_e32 v0, vcc, s8, v0
    0xe0302000, 0x80000100, // buffer_load_dword v1, v0, s[0:3], 0 idxen
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0x3a0202ff, 0x5a5a5a5a, // v_xor_b32_e32 v1, 0x5a5a5a5a, v1
    0xe0702000, 0x80010100, // buffer_store_dword v1, v0, s[4:7], 0 idxen
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const STRIDED: &[u32] = &[
    0x7e020300, // v_mov_b32_e32 v1, v0
    0x380202ff, 0x00000100, // v_or_b32_e32 v1, 0x100, v1
    0xe0702000, 0x80000100, // buffer_store_dword v1, v0, s[0:3], 0 idxen
    0xe0602005, 0x80000000, // buffer_store_byte v0, v0, s[0:3], 0 idxen offset:5
    0xe0682009, 0x80000100, // buffer_store_short v1, v0, s[0:3], 0 idxen offset:9
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const CLEAR: &[u32] = &[
    0x8f048304, // s_lshl_b32 s4, s4, 3
    0x8f058305, // s_lshl_b32 s5, s5, 3
    0x4a000004, // v_add_i32_e32 v0, vcc, s4, v0
    0x4a020205, // v_add_i32_e32 v1, vcc, s5, v1
    0x160202ff, 0x00000780, // v_mul_u32_u24_e32 v1, 0x780, v1
    0x4a020101, // v_add_i32_e32 v1, vcc, v1, v0
    0x7e0402f2, // v_mov_b32_e32 v2, 1.0
    0xe0702000, 0x80000201, // buffer_store_dword v2, v1, s[0:3], 0 idxen
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const SCALAR_THEN_STORE: &[u32] = &[
    0xc2040500, // s_buffer_load_dword s8, s[4:7], 0x0
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0x4a020008, // v_add_i32_e32 v1, vcc, s8, v0
    0xe0702000, 0x80000100, // buffer_store_dword v1, v0, s[0:3], 0 idxen
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const LOAD_AFTER_STORE: &[u32] = &[
    0x7e020287, // v_mov_b32_e32 v1, 7
    0xe0702000, 0x80000100, // buffer_store_dword v1, v0, s[0:3], 0 idxen
    0xe0302004, 0x80000200, // buffer_load_dword v2, v0, s[0:3], 0 idxen offset:4
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const BARRIER: &[u32] = &[
    0xbf8a0000, // s_barrier
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const IMAGE_STORE: &[u32] = &[
    0xf0201f00, 0x00000002, // image_store v[0:3], v[2:3], s[0:7] dmask:0xf unorm
    0xbf810000, // s_endpgm
];
#[allow(dead_code)]
const ALIAS_STORE: &[u32] = &[
    0xe0702000, 0x80000000, // buffer_store_dword v0, v0, s[0:3], 0 idxen
    0xe0702000, 0x80010000, // buffer_store_dword v0, v0, s[4:7], 0 idxen
    0xbf810000, // s_endpgm
];

#[allow(dead_code)]
const STORE_THEN_LOOP: &[u32] = &[
    0xe0702000, 0x80000000, // buffer_store_dword v0, v0, s[0:3], 0 idxen
    0xbf068004, // L: s_cmp_eq_u32 s4, 0 (launch input, not a static bound)
    0xbf84fffe, // s_cbranch_scc0 L
    0xbf810000, // s_endpgm
];

#[allow(dead_code)]
const RACING_BYTES: &[u32] = &[
    0x4a020081, // v_add_i32_e32 v1, vcc, 1, v0
    0x7e040204, // v_mov_b32_e32 v2, s4 (one record per workgroup)
    0xe0602000, 0x80000102, // buffer_store_byte v1, v2, s[0:3], 0 idxen
    0xbf810000, // s_endpgm
];

#[allow(dead_code)]
const PACKED_BYTES: &[u32] = &[
    0x4a020081, // v_add_i32_e32 v1, vcc, 1, v0
    0xe0602000, 0x80000100, // buffer_store_byte v1, v0, s[0:3], 0 idxen
    0xbf810000, // s_endpgm
];
