#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Synthetic T#/S# field oracle from Mesa gfx7.json (sid.h/amdgfxregs.h).

Usage: python3 oracle/image_fields.py /path/to/mesa/src/amd/registers/gfx7.json
       > tests/data/image_fields.txt
No captured descriptors or external build dependency. All words are fixed-seed
random inputs, zeros or ones. Field locations come solely from Mesa's register DB,
with one Liverpool rule on top: the T# base is 38 bits, so only BASE_ADDRESS_HI[5:0]
are address bits; [7:6] is the L2 memory type (docs/research/s35-tsharp-address.md).
"""
import json
import random
import sys

db = json.load(open(sys.argv[1], encoding="utf-8"))["register_types"]


def field(words, kind, word, name):
    spec = next(f for f in db[f"SQ_IMG_{kind}_WORD{word}"]["fields"] if f["name"] == name)
    lo, hi = spec["bits"]
    return words[word] >> lo & ((1 << (hi - lo + 1)) - 1)


print("# Synthetic oracle, generated from Mesa gfx7.json (MIT), sid.h S/G_008F14..3C fields;")
print("# base keeps BASE_ADDRESS_HI[5:0] only (Liverpool 38-bit T# base).")
print("# Resource: raw[8] then base,min_lod,dfmt,nfmt,width,height,dst[4],base_level,last_level,tile,pow2,type,depth,pitch,base_array,last_array.")
print("# Sampler: raw[4] then clamp[3],aniso,compare,unnorm,cube,lod_min,lod_max,bias,filters[4],border_type,border_ptr.")
rng = random.Random(0x8E_2026)
for i in range(34):
    for kind, count in [("RSRC", 8), ("SAMP", 4)]:
        w = [0 if i == 0 else 0xffffffff if i == 1 else rng.getrandbits(32) for _ in range(count)]
        get = lambda n, name: field(w, kind, n, name)
        if kind == "RSRC":
            vals = [((w[0] | (get(1, "BASE_ADDRESS_HI") & 0x3f) << 32) << 8),
                    get(1, "MIN_LOD"), get(1, "DATA_FORMAT"), get(1, "NUM_FORMAT"),
                    get(2, "WIDTH") + 1, get(2, "HEIGHT") + 1]
            vals += [get(3, f"DST_SEL_{c}") for c in "XYZW"]
            vals += [get(3, f) for f in ["BASE_LEVEL", "LAST_LEVEL", "TILING_INDEX", "POW2_PAD", "TYPE"]]
            vals += [get(4, "DEPTH") + 1, get(4, "PITCH") + 1, get(5, "BASE_ARRAY"), get(5, "LAST_ARRAY")]
        else:
            vals = [get(0, f"CLAMP_{c}") for c in "XYZ"]
            vals += [get(0, f) for f in ["MAX_ANISO_RATIO", "DEPTH_COMPARE_FUNC", "FORCE_UNNORMALIZED", "DISABLE_CUBE_WRAP"]]
            vals += [get(1, "MIN_LOD"), get(1, "MAX_LOD"), get(2, "LOD_BIAS")]
            vals += [get(2, f) for f in ["XY_MAG_FILTER", "XY_MIN_FILTER", "Z_FILTER", "MIP_FILTER"]]
            vals += [get(3, "BORDER_COLOR_TYPE"), get(3, "BORDER_COLOR_PTR")]
        print(kind, *(f"{x:x}" for x in w), ":", *(f"{x:x}" for x in vals))
