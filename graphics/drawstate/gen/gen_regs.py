#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Generate graphics/drawstate/src/regs.rs from Mesa src/amd/registers/gfx7.json, and the
field list the known-answer oracle (oracle/mesa_fields.c) checks against amdgfxregs.h.

    MESA=~/src/orbis-ports/mesa-ps4 MESA_BUILD=build-orbis python3 -I gen/gen_regs.py

gfx7.json and amdgfxregs.h are MIT-licensed AMD/Mesa data; the output holds register
names, addresses, bit positions and enum values (facts), not Mesa code.
"""
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
MESA = os.path.expanduser(os.environ.get("MESA", "~/src/orbis-ports/mesa-ps4"))
MESA_BUILD = os.environ.get("MESA_BUILD", "build-orbis")
JSON = os.path.join(MESA, "src/amd/registers/gfx7.json")
HEADER = os.path.join(MESA, MESA_BUILD, "src/amd/common/amdgfxregs.h")

# Registers the derivation reads, plus the descriptor words it decodes. Families
# (CB_COLORn_*, CB_BLENDn_CONTROL, SPI_PS_INPUT_CNTL_n, user data, viewports) are listed
# by their first member; the catalog below holds every member for naming.
DECODED = """
SPI_SHADER_PGM_LO_PS SPI_SHADER_PGM_HI_PS SPI_SHADER_PGM_RSRC1_PS SPI_SHADER_PGM_RSRC2_PS
SPI_SHADER_USER_DATA_PS_0
SPI_SHADER_PGM_LO_VS SPI_SHADER_PGM_HI_VS SPI_SHADER_PGM_RSRC1_VS SPI_SHADER_PGM_RSRC2_VS
SPI_SHADER_USER_DATA_VS_0
SPI_SHADER_PGM_LO_GS SPI_SHADER_PGM_HI_GS SPI_SHADER_PGM_RSRC1_GS SPI_SHADER_PGM_RSRC2_GS
SPI_SHADER_USER_DATA_GS_0
SPI_SHADER_PGM_LO_ES SPI_SHADER_PGM_HI_ES SPI_SHADER_PGM_RSRC1_ES SPI_SHADER_PGM_RSRC2_ES
SPI_SHADER_USER_DATA_ES_0
SPI_SHADER_PGM_LO_HS SPI_SHADER_PGM_HI_HS SPI_SHADER_PGM_RSRC1_HS SPI_SHADER_PGM_RSRC2_HS
SPI_SHADER_USER_DATA_HS_0
SPI_SHADER_PGM_LO_LS SPI_SHADER_PGM_HI_LS SPI_SHADER_PGM_RSRC1_LS SPI_SHADER_PGM_RSRC2_LS
SPI_SHADER_USER_DATA_LS_0
COMPUTE_PGM_RSRC1 COMPUTE_PGM_RSRC2 COMPUTE_NUM_THREAD_X COMPUTE_NUM_THREAD_Y COMPUTE_NUM_THREAD_Z
VGT_PRIMITIVEID_EN
VGT_SHADER_STAGES_EN VGT_GS_MODE VGT_PRIMITIVE_TYPE VGT_INDX_OFFSET VGT_MULTI_PRIM_IB_RESET_EN
VGT_MULTI_PRIM_IB_RESET_INDX VGT_ESGS_RING_ITEMSIZE VGT_GSVS_RING_ITEMSIZE VGT_GS_MAX_VERT_OUT
VGT_GS_VERT_ITEMSIZE VGT_GS_OUT_PRIM_TYPE VGT_GS_INSTANCE_CNT VGT_LS_HS_CONFIG VGT_TF_PARAM
VGT_DMA_INDEX_TYPE VGT_DRAW_INITIATOR
PA_CL_VPORT_XSCALE PA_CL_VPORT_XOFFSET PA_CL_VPORT_YSCALE PA_CL_VPORT_YOFFSET PA_CL_VPORT_ZSCALE
PA_CL_VPORT_ZOFFSET PA_CL_VTE_CNTL PA_CL_CLIP_CNTL PA_CL_VS_OUT_CNTL PA_SU_SC_MODE_CNTL
PA_SU_POLY_OFFSET_FRONT_SCALE PA_SU_POLY_OFFSET_FRONT_OFFSET PA_SU_POLY_OFFSET_BACK_SCALE
PA_SU_POLY_OFFSET_BACK_OFFSET PA_SU_POLY_OFFSET_DB_FMT_CNTL
PA_SC_MODE_CNTL_0 PA_SC_MODE_CNTL_1 PA_SC_AA_CONFIG PA_SC_SCREEN_SCISSOR_TL PA_SC_SCREEN_SCISSOR_BR
PA_SC_WINDOW_OFFSET PA_SC_WINDOW_SCISSOR_TL PA_SC_WINDOW_SCISSOR_BR PA_SC_GENERIC_SCISSOR_TL
PA_SC_GENERIC_SCISSOR_BR PA_SC_VPORT_SCISSOR_0_TL PA_SC_VPORT_SCISSOR_0_BR PA_SC_VPORT_ZMIN_0
PA_SC_VPORT_ZMAX_0
DB_RENDER_CONTROL DB_DEPTH_CONTROL DB_STENCIL_CONTROL DB_STENCILREFMASK DB_STENCILREFMASK_BF
DB_SHADER_CONTROL DB_Z_INFO DB_STENCIL_INFO DB_Z_READ_BASE DB_Z_WRITE_BASE DB_STENCIL_READ_BASE
DB_STENCIL_WRITE_BASE DB_DEPTH_SIZE DB_DEPTH_SLICE DB_DEPTH_VIEW DB_DEPTH_INFO DB_HTILE_DATA_BASE
DB_HTILE_SURFACE DB_DEPTH_CLEAR DB_STENCIL_CLEAR DB_DEPTH_BOUNDS_MIN DB_DEPTH_BOUNDS_MAX
CB_COLOR_CONTROL CB_TARGET_MASK CB_SHADER_MASK CB_BLEND_RED CB_BLEND_GREEN CB_BLEND_BLUE
CB_BLEND_ALPHA CB_BLEND0_CONTROL CB_COLOR0_BASE CB_COLOR0_PITCH CB_COLOR0_SLICE CB_COLOR0_VIEW
CB_COLOR0_INFO CB_COLOR0_ATTRIB CB_COLOR0_CMASK CB_COLOR0_FMASK CB_COLOR0_CLEAR_WORD0
CB_COLOR0_CLEAR_WORD1
SPI_VS_OUT_CONFIG SPI_PS_INPUT_ENA SPI_PS_INPUT_ADDR SPI_PS_IN_CONTROL SPI_BARYC_CNTL
SPI_SHADER_POS_FORMAT SPI_SHADER_Z_FORMAT SPI_SHADER_COL_FORMAT SPI_PS_INPUT_CNTL_0
SQ_BUF_RSRC_WORD1 SQ_BUF_RSRC_WORD3 SQ_IMG_RSRC_WORD1 SQ_IMG_RSRC_WORD2 SQ_IMG_RSRC_WORD3
SQ_IMG_RSRC_WORD4 SQ_IMG_RSRC_WORD5 SQ_IMG_RSRC_WORD6 SQ_IMG_SAMP_WORD0 SQ_IMG_SAMP_WORD1
SQ_IMG_SAMP_WORD2 SQ_IMG_SAMP_WORD3
""".split()

# Notice of the register database the output is derived from. Mesa's own generator for
# that database (src/amd/registers/makeregheader.py, COPYRIGHT) stamps the same copyright
# and license on every header it derives; MIT asks for the notice and permission text.
MESA_NOTICE = """\
The register data in this file (register names, addresses, field positions and enum
values) is derived from Mesa src/amd/registers/gfx7.json, which carries this notice:

  Copyright 2015-2019 Advanced Micro Devices, Inc.
  SPDX-License-Identifier: MIT

  Permission is hereby granted, free of charge, to any person obtaining a copy of this
  software and associated documentation files (the "Software"), to deal in the Software
  without restriction, including without limitation the rights to use, copy, modify, merge,
  publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons
  to whom the Software is furnished to do so, subject to the following conditions:

  The above copyright notice and this permission notice shall be included in all copies or
  substantial portions of the Software.

  THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
  INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
  PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
  FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
  OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
  DEALINGS IN THE SOFTWARE."""


def notice(prefix):
    return [(prefix + l).rstrip() for l in MESA_NOTICE.split("\n")]


WINDOWS = [(0xB000, 0xC000), (0x28000, 0x30000), (0x30000, 0x40000)]


def snake(n):
    return re.sub(r"_+", "_", re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", n).lower())


def main():
    d = json.load(open(JSON))
    maps = {}
    for r in d["register_mappings"]:
        if r["map"]["to"] == "mm" and "gfx7" in r.get("chips", ["gfx7"]):
            maps.setdefault(r["name"], r)
    types = d["register_types"]
    enums = d["enums"]

    missing = [n for n in DECODED if n not in maps]
    if missing:
        sys.exit("not in gfx7.json: %s" % missing)

    catalog = sorted(
        {(r["map"]["at"] // 4, n) for n, r in maps.items()
         if any(lo <= r["map"]["at"] < hi for lo, hi in WINDOWS)}
    )

    used_types = []
    for n in DECODED:
        t = maps[n].get("type_ref")
        if t and t not in used_types:
            used_types.append(t)
    used_enums = []
    for t in used_types:
        for f in types[t]["fields"]:
            e = f.get("enum_ref")
            if e and e not in used_enums:
                used_enums.append(e)

    commit = subprocess.run(["git", "-C", MESA, "rev-parse", "--short", "HEAD"],
                            capture_output=True, text=True).stdout.strip() or "?"
    out = []
    w = out.append
    w("// Copyright (c) 2026 Mikołaj Mikołajczyk")
    w("// SPDX-License-Identifier: BSD-2-Clause")
    w("//")
    for l in notice("// "):
        w(l)
    w("")
    w("// @generated by graphics/drawstate/gen/gen_regs.py from Mesa src/amd/registers/gfx7.json")
    w("// (Mesa %s). Do not edit; regenerate." % commit)
    w("")
    w("//! GFX7 register catalog and bit fields (Mesa `src/amd/registers/gfx7.json`).")
    w("//!")
    w("//! * [`reg`]: dword index (byte address / 4) of every register the derivation reads.")
    w("//! * [`CATALOG`]: every SH, context and uconfig register gfx7.json names, for naming.")
    w("//! * [`fields`]: one module per register type with its [`Field`]s; registers that share")
    w("//!   a type are re-exported under their own name.")
    w("//! * [`enums`]: the value tables those fields refer to.")
    w("")
    w("#![allow(missing_docs, non_upper_case_globals)]")
    w("")
    w("use crate::field::Field;")
    w("")
    w("/// Dword index of each decoded register.")
    w("pub mod reg {")
    for n in DECODED:
        if n.startswith("SQ_"):
            continue
        w("    pub const %s: u32 = %#x;" % (n, maps[n]["map"]["at"] // 4))
    w("}")
    w("")
    w("/// `(dword index, name)` for every SH, context and uconfig register, sorted by index.")
    w("pub const CATALOG: &[(u32, &str)] = &[")
    for i, n in catalog:
        w("    (%#x, %r)," % (i, n) if False else '    (%#x, "%s"),' % (i, n))
    w("];")
    w("")
    w("/// Value tables of the enums the decoded fields use.")
    w("pub mod enums {")
    for e in used_enums:
        w("    pub mod %s {" % snake(e))
        for ent in enums[e]["entries"]:
            w("        pub const %s: u32 = %d;" % (ent["name"], ent["value"]))
        w("        pub const ALL: &[(&str, u32)] = &[")
        for ent in enums[e]["entries"]:
            w('            ("%s", %d),' % (ent["name"], ent["value"]))
        w("        ];")
        w("    }")
    w("}")
    w("")
    w("/// Bit fields per register type.")
    w("pub mod fields {")
    w("    use super::Field;")
    for t in used_types:
        w("    pub mod %s {" % snake(t))
        w("        use super::Field;")
        names = []
        for f in types[t]["fields"]:
            lo, hi = f["bits"]
            e = f.get("enum_ref")
            vals = "Some(crate::regs::enums::%s::ALL)" % snake(e) if e else "None"
            fname = f["name"]
            if fname[0].isdigit():
                fname = "F_" + fname
            names.append(fname)
            w('        pub const %s: Field = Field::new("%s", %d, %d, %s);' % (fname, f["name"], lo, hi, vals))
        w("        pub const ALL: &[Field] = &[%s];" % ", ".join(names))
        w("    }")
    aliases = []
    for n in DECODED:
        t = maps[n].get("type_ref")
        if t and snake(n) != snake(t) and snake(n) not in [snake(x) for x in used_types]:
            aliases.append((n, t))
    for n, t in aliases:
        w("    pub use %s as %s;" % (snake(t), snake(n)))
    w("}")
    w("")
    w("/// `(dword index, fields)` for every catalog register whose type is decoded here, so")
    w("/// family members (`CB_COLOR3_INFO`, `SPI_PS_INPUT_CNTL_7`, ...) find their fields too.")
    w("pub const FIELDS_BY_INDEX: &[(u32, &[Field])] = &[")
    for i, n in catalog:
        t = maps[n].get("type_ref")
        if t in used_types:
            w("    (%#x, fields::%s::ALL)," % (i, snake(t)))
    w("];")
    w("")
    w("/// `(register, type)` for each decoded register that has fields.")
    w("pub const DECODED_TYPES: &[(&str, &str, u32, &[Field])] = &[")
    for n in DECODED:
        t = maps[n].get("type_ref")
        if t:
            w('    ("%s", "%s", %#x, fields::%s::ALL),' % (n, t, maps[n]["map"]["at"], snake(t)))
    w("];")
    open(os.path.join(CRATE, "src/regs.rs"), "w").write("\n".join(out) + "\n")

    # Oracle input: one line per decoded register address and per field, with the Mesa
    # macro that encodes it. Field macros carry a chip suffix when the field moved between
    # generations, so pick the first one the header defines.
    hdr = open(HEADER).read() if os.path.exists(HEADER) else ""
    defined = set(re.findall(r"#define\s+([SV]_[0-9A-F]{6}_[A-Z0-9_]+)", hdr))
    defined |= set(re.findall(r"#define\s+(R_[0-9A-F]{6}_[A-Z0-9_]+)", hdr))
    lines = []
    unmatched = []
    for n in DECODED:
        at = maps[n]["map"]["at"]
        a = "%06X" % at
        rname = "R_%s_%s" % (a, n)
        lines.append('REG("%s", %#x, %s)' % (n, at, rname if rname in defined else "-1"))
        if rname not in defined:
            unmatched.append(rname)
        t = maps[n].get("type_ref")
        if not t:
            continue
        for f in types[t]["fields"]:
            base = "S_%s_%s" % (a, f["name"])
            cands = [base, base + "_GFX6", base + "_GFX7", base + "_CIK", base + "_SI"]
            m = next((c for c in cands if c in defined), None)
            if m is None:
                unmatched.append(base)
                continue
            lines.append('FIELD("%s", "%s", %s(~0u))' % (n, f["name"], m))
            e = f.get("enum_ref")
            if e:
                for ent in enums[e]["entries"]:
                    v = "V_%s_%s" % (a, ent["name"])
                    if v in defined:
                        lines.append('ENUMV("%s", "%s", "%s", %s)' % (n, f["name"], ent["name"], v))
    open(os.path.join(CRATE, "oracle/fields.inc"), "w").write(
        "/* @generated by gen/gen_regs.py; one line per register, field and enum value.\n *\n"
        + "\n".join(notice(" * ")) + "\n */\n"
        + "\n".join(lines) + "\n")
    print("regs.rs: %d decoded, %d catalog, %d types, %d enums; oracle lines %d; not in header: %d"
          % (len(DECODED), len(catalog), len(used_types), len(used_enums), len(lines), len(unmatched)))
    for u in unmatched:
        print("  not in amdgfxregs.h:", u)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--notice":
        print("\n".join(notice(sys.argv[2])))
    else:
        main()
