#!/usr/bin/env python3
"""Build the files tests/orbis/run.py puts into the VM image (IMAGE_EXTRA).

Stdlib only. Produces, under <out>/extra/root/orbis/:
  syscalls, crash, spin, …        Sony-typed test executables (e_type 0xFE10 + PT_SCE_PROCPARAM)
  exp-loader-<payload>            exp-loader with that payload embedded byte for byte
and under <out>/payloads/ the payload ELFs with their sha256 (payloads.json).

Payloads are built exactly as ps4-abi-console-run's `ps4-abi run` builds them (abi-core/src/run.rs:
the same CFLAGS, its runtime, its payload.ld, the same lld arguments and the no-relocation /
no-writable checks), so the same file can be sent to the console. The toolchain is ps4-abi's pinned
LLVM (pins.toml, ~/.cache/ps4-abi-llvm/<version>/<host>) when present; LLVM_BIN overrides it.
"""
import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import struct
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
IMAGES = os.path.join(HERE, "images")
EXPERIMENTS = os.path.join(REPO, "tests", "experiments")

ET_SCE_EXEC_ASLR = 0xFE10
PT_LOAD = 1
PT_SCE_PROCPARAM = 0x61000001
SHF_WRITE = 0x1
SHF_ALLOC = 0x2
SHT_NOBITS = 8
SHT_RELA = 4
SHT_REL = 9

# abi-core/src/run.rs CFLAGS, verbatim.
PAYLOAD_CFLAGS = [
    "-target", "x86_64-unknown-freebsd", "-ffreestanding", "-fno-builtin",
    "-fno-stack-protector", "-fno-asynchronous-unwind-tables", "-fno-exceptions", "-fPIC",
    "-fvisibility=hidden", "-Os", "-g0", "-std=c11", "-Wall", "-Wextra", "-Werror",
]
IMAGE_CFLAGS = [
    "-target", "x86_64-unknown-freebsd", "-ffreestanding", "-fno-builtin",
    "-fno-stack-protector", "-fno-asynchronous-unwind-tables", "-fno-pic", "-fno-pie",
    "-mno-red-zone", "-O2", "-g0", "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", IMAGES,
    # Frame pointers, as Sony's code has them: ustack() walks rbp (S20).
    "-fno-omit-frame-pointer", "-I", os.path.join(REPO, "kernel", "sys"),
]


def run(cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, **kw)
    if r.returncode != 0:
        sys.exit(f"build.py: {' '.join(cmd)}\n{r.stdout}{r.stderr}")
    return r.stdout


def llvm_bin():
    if os.environ.get("LLVM_BIN"):
        return os.environ["LLVM_BIN"]
    host = {"Darwin": "macos", "Linux": "linux"}[platform.system()]
    arch = {"arm64": "arm64", "aarch64": "arm64", "x86_64": "x64"}[platform.machine()]
    pinned = os.path.expanduser(f"~/.cache/ps4-abi-llvm/22.1.8/{host}-{arch}/bin")
    if os.path.exists(os.path.join(pinned, "clang")):
        return pinned
    sys.exit(f"build.py: no LLVM at {pinned}; run ps4-abi-console-run scripts/fetch-llvm.sh "
             "or set LLVM_BIN")


def sha256(path):
    return hashlib.sha256(open(path, "rb").read()).hexdigest()


def elf_sections(data):
    shoff, = struct.unpack_from("<Q", data, 0x28)
    shentsize, shnum, shstrndx = struct.unpack_from("<HHH", data, 0x3A)
    strtab_off, = struct.unpack_from("<Q", data, shoff + shstrndx * shentsize + 0x18)
    out = []
    for i in range(shnum):
        h = shoff + i * shentsize
        name_off, typ, flags = struct.unpack_from("<IIQ", data, h)
        size, = struct.unpack_from("<Q", data, h + 0x20)
        name = data[strtab_off + name_off:].split(b"\0", 1)[0].decode()
        out.append((name, typ, flags, size))
    return out


def check_payload(path):
    """ps4-abi's checks: no relocation, no writable byte, entry at offset 0."""
    data = open(path, "rb").read()
    entry, = struct.unpack_from("<Q", data, 0x18)
    if entry != 0:
        sys.exit(f"build.py: {path}: entry {entry:#x}, not 0")
    for name, typ, flags, size in elf_sections(data):
        if typ in (SHT_RELA, SHT_REL) and size:
            sys.exit(f"build.py: {path}: relocation section {name}")
        if flags & SHF_ALLOC and flags & SHF_WRITE and size:
            sys.exit(f"build.py: {path}: writable section {name}")


def build_payload(cc, lld, name, source, runtime, commit, out):
    os.makedirs(out, exist_ok=True)
    units = [("ps4abi", os.path.join(runtime, "ps4abi.c")),
             ("ps4abi_nid", os.path.join(runtime, "ps4abi_nid.c")),
             ("ps4abi_text", os.path.join(runtime, "ps4abi_text.c")),
             (name, source)]
    objs = []
    for stem, src in units:
        obj = os.path.join(out, f"{name}.{stem}.o")
        run([cc, *PAYLOAD_CFLAGS, "-I", runtime, f'-DPS4ABI_EXPERIMENT="{name}"',
             f'-DPS4ABI_COMMIT="{commit}"', "-c", src, "-o", obj])
        objs.append(obj)
    elf = os.path.join(out, f"{name}.elf")
    run([lld, "-o", elf, "-T", os.path.join(runtime, "payload.ld"), "--no-dynamic-linker",
         "--build-id=none", "--gc-sections", *objs])
    check_payload(elf)
    return elf


def make_sce(path):
    """Set e_type to ET_SCE_EXEC_ASLR and require PT_SCE_PROCPARAM and page-aligned PT_LOADs."""
    data = bytearray(open(path, "rb").read())
    if data[:4] != b"\x7fELF" or struct.unpack_from("<H", data, 16)[0] != 2:
        sys.exit(f"build.py: {path}: not a linked ET_EXEC")
    phoff, = struct.unpack_from("<Q", data, 0x20)
    phentsize, phnum = struct.unpack_from("<HH", data, 0x36)
    entry, = struct.unpack_from("<Q", data, 0x18)
    types, entry_in_load = [], False
    for i in range(phnum):
        p_type, _, p_off, p_vaddr = struct.unpack_from("<IIQQ", data, phoff + i * phentsize)
        p_memsz, = struct.unpack_from("<Q", data, phoff + i * phentsize + 0x28)
        types.append(p_type)
        if p_type == PT_LOAD and (p_off | p_vaddr) & 0xFFF:
            sys.exit(f"build.py: {path}: PT_LOAD {i} not page aligned")
        if p_type == PT_LOAD and p_vaddr <= entry < p_vaddr + p_memsz:
            entry_in_load = True
    if not entry_in_load:
        sys.exit(f"build.py: {path}: entry {entry:#x} is in no PT_LOAD")
    if PT_SCE_PROCPARAM not in types:
        sys.exit(f"build.py: {path}: no PT_SCE_PROCPARAM")
    struct.pack_into("<H", data, 16, ET_SCE_EXEC_ASLR)
    open(path, "wb").write(data)
    os.chmod(path, 0o755)


def build_image(cc, lld, name, sources, out, defines=()):
    objs = []
    for src in sources:
        obj = os.path.join(out, f"{name}.{os.path.basename(src)}.o")
        run([cc, *IMAGE_CFLAGS, *defines, "-c", src, "-o", obj])
        objs.append(obj)
    exe = os.path.join(out, name)
    run([lld, "-static", "-nostdlib", "--no-dynamic-linker", "--build-id=none",
         "-z", "max-page-size=0x4000", "-z", "noexecstack", "-T", os.path.join(IMAGES, "sce.ld"),
         *objs, "-o", exe])
    make_sce(exe)
    return exe


ELFOSABI_FREEBSD = 9


def build_ipmi_public(cc, lld, orbsdk, out, name="ipmi_step3"):
    """Real libkernel entry initializes pthread/TLS before the public IPMI API.
    The freestanding raw fixture deliberately has no such runtime dependency.
    """
    sdk = os.path.join(orbsdk, "build", "sysroot", "usr", "lib")
    objs = [os.path.join(sdk, "crt1.o")]
    for source in (name + ".c",):
        obj = os.path.join(out, "public." + source + ".o")
        run([cc, *IMAGE_CFLAGS, "-fPIC", "-DIPMI_PUBLIC_ENTRY", "-c",
             os.path.join(IMAGES, source), "-o", obj])
        objs.append(obj)
    elf = os.path.join(out, name + "_public.elf")
    run([lld, "-pie", "--dynamic-linker=/libexec/ld-elf.so.1", "-nostdlib",
         "-z", "max-page-size=0x4000", "-z", "noexecstack", "--eh-frame-hdr",
         "--no-rosegment", "--script=" + os.path.join(sdk, "ldscripts", "orbis.ld"),
         *objs, os.path.join(sdk, "libSceLibcInternal.so"),
         os.path.join(sdk, "libkernel.so"), "-o", elf])
    exe = os.path.join(out, name + "_public")
    run([sys.executable, os.path.join(orbsdk, "tools", "orbis-elf.py"), "build", elf,
         "--oelf", exe, "--eboot", os.path.join(out, name + "_public.self"),
         "--nids", os.path.join(orbsdk, "nids")], stdin=subprocess.DEVNULL)
    os.chmod(exe, 0o755)
    return exe


def build_static_exec(cc, lld, out):
    """Own Sony/native ET_EXEC fixtures with static TLS and matched layouts."""
    paths = []
    for name, defines in (("static_orbis", []), ("static_native", ["-DNATIVE"]),
                          ("static_native_marked", ["-DNATIVE"])):
        objs = []
        for source in ("static_exec.S", "static_exec.c"):
            obj = os.path.join(out, f"{name}.{source}.o")
            run([cc, *IMAGE_CFLAGS, "-ftls-model=local-exec", *defines,
                 "-c", os.path.join(IMAGES, source), "-o", obj])
            objs.append(obj)
        exe = os.path.join(out, name)
        run([lld, "-static", "-nostdlib", "--no-dynamic-linker", "--build-id=none",
             "-z", "max-page-size=0x4000", "-T", os.path.join(IMAGES, "static_exec.ld"),
             *objs, "-o", exe])
        with open(exe, "rb") as f:
            data = bytearray(f.read())
        if data[7] != 9 or struct.unpack_from("<H", data, 16)[0] != 2:
            sys.exit(f"build.py: {exe}: expected FreeBSD ET_EXEC")
        headers = phdrs(data)
        marker = [off for _, off, h in headers if h[0] == PT_SCE_PROCPARAM]
        if len(marker) != 1 or any(h[0] in (2, 3, 0x61000000) for _, _, h in headers):
            sys.exit(f"build.py: {exe}: invalid static fixture PHDRs")
        if name == "static_native":
            struct.pack_into("<I", data, marker[0], 0)  # PT_NULL: native twin
            with open(exe, "wb") as f:
                f.write(data)
        os.chmod(exe, 0o755)
        paths.append(exe)
    return paths


def build_native_collisions(cc, lld, out):
    """Link native static and rtld ET_EXECs with fake process-parameter PHDRs."""
    objs = []
    for source in ("native_crt.S", "native_collision.c"):
        obj = os.path.join(out, f"collision.{source}.o")
        run([cc, *IMAGE_CFLAGS, "-c", os.path.join(IMAGES, source), "-o", obj])
        objs.append(obj)
    paths = []
    for dynamic in (False, True):
        name = "collision_dynamic" if dynamic else "collision_static"
        script = os.path.join(out, name + ".ld")
        text = run([cc, "-E", "-P", "-x", "c", *(["-DDYNAMIC"] if dynamic else []),
                    os.path.join(IMAGES, "native_collision.ld")])
        with open(script, "w") as f:
            f.write(text)
        exe = os.path.join(out, name)
        flags = (["--export-dynamic", "--dynamic-linker", "/libexec/ld-elf.so.1"]
                 if dynamic else ["-static", "--no-dynamic-linker"])
        run([lld, "-nostdlib", "--build-id=none", "-z", "max-page-size=0x1000",
             *flags, "-T", script, *objs, "-o", exe])
        os.chmod(exe, 0o755)
        paths.append(exe)
    return paths


def build_static_tls_bad(original, out):
    """Mutate only our TLS PHDR; procparam evidence remains valid."""
    with open(original, "rb") as f:
        plain = f.read()
    tls = next(i for i, _, ph in phdrs(plain) if ph[0] == 7)
    paths = []
    for name, field, value in (("tlsalign", "align", 3),
                               ("tlssize", "memsz", 0),
                               ("tls2", "type", 7)):
        data = bytearray(plain)
        set_ph(data, 0 if name == "tls2" else tls, field, value)
        path = os.path.join(out, "static_bad_" + name)
        with open(path, "wb") as f:
            f.write(data)
        os.chmod(path, 0o755)
        paths.append(path)
    return paths


def build_native(cc, lld, name, sources, out):
    """A FreeBSD executable in the images' freestanding style (op-5xv.4): the same clang flags
    and lld, no libc, lld's default static layout, entry _start (images/native_crt.S). Nothing
    Sony about it: e_type stays ET_EXEC and imgact_elf brands it by EI_OSABI, which must be
    FreeBSD (checked here, not assumed from the target triple)."""
    objs = []
    for src in sources:
        obj = os.path.join(out, f"{name}.{os.path.basename(src)}.o")
        run([cc, *IMAGE_CFLAGS, "-c", src, "-o", obj])
        objs.append(obj)
    exe = os.path.join(out, name)
    run([lld, "-static", "-nostdlib", "--no-dynamic-linker", "--build-id=none",
         "-z", "noexecstack", "-e", "_start", *objs, "-o", exe])
    data = open(exe, "rb").read(18)
    # ELF magic; EI_CLASS 64-bit and EI_DATA little-endian; EI_OSABI FreeBSD; e_type ET_EXEC.
    if data[:4] != b"\x7fELF" or data[4:6] != b"\x02\x01" or data[7] != ELFOSABI_FREEBSD \
            or data[16:18] != b"\x02\x00":
        sys.exit(f"build.py: {exe}: not a 64-bit little-endian ET_EXEC with EI_OSABI FreeBSD")
    return exe


def build_sandbox_dynamic(orbsdk, dest, objdir):
    """Own dynamic executable/runtime: bootstrap and 594 inside a word-only view."""
    sdk = Path(orbsdk) / "build"
    cc = str(sdk / "bin/llvm/bin/clang")
    elf_py = str(Path(orbsdk) / "tools/orbis-elf.py")
    work = Path(objdir) / "sandbox-dynamic"
    libs = Path(dest) / "dynlib/sandbox-lib"
    work.mkdir(parents=True, exist_ok=True)
    libs.mkdir(parents=True, exist_ok=True)
    common = [cc, "--target=x86_64-unknown-freebsd11", "-O2", "-ffreestanding",
              "-fno-stack-protector", "-fsemantic-interposition", "-Wall", "-Werror", "-fuse-ld=lld", "-nostdlib",
              "-Wl,-m,elf_x86_64", "-Wl,--script=" + str(sdk / "sysroot/usr/lib/ldscripts/orbis.ld"),
              "-Wl,-z,max-page-size=0x4000", "-Wl,--eh-frame-hdr", "-Wl,--no-rosegment"]
    src = Path(HERE) / "dynlib"
    module = work / "module.elf"
    run([*common, "-fPIC", "-shared", str(src / "bootdep.c"), "-o", str(module)])
    for name in ("bootdep", "libSceLibcInternal", "libSceSysmodule"):
        run([sys.executable, elf_py, "build", str(module), "--oelf", str(libs / (name + ".sprx")),
             "--prx", str(work / (name + ".self")), "--module-name", name,
             "--export", "bootdep_value"])
    runtime = work / "runtime.elf"
    run([*common, "-fPIC", "-shared", str(src / "sandbox_kernel.S"), str(src / "bootdep.c"),
         "-o", str(runtime)])
    run([sys.executable, elf_py, "build", str(runtime), "--oelf", str(libs / "libkernel.sprx"),
         "--prx", str(work / "runtime.self"), "--module-name", "libkernel",
         "--export", "bootdep_value", "--emit-import-db", str(work / "db")])
    # Same module/export identity, distinct value proves which exec runtime was mapped.
    system_runtime = work / "runtime-system.elf"
    run([*common, "-fPIC", "-shared", "-DM2_BOOTDEP_VALUE=0x53595354",
         str(src / "sandbox_kernel.S"), str(src / "bootdep.c"), "-o", str(system_runtime)])
    run([sys.executable, elf_py, "build", str(system_runtime), "--oelf",
         str(libs / "libkernel_sys.sprx"), "--prx", str(work / "runtime-system.self"),
         "--module-name", "libkernel", "--export", "bootdep_value"])
    run([sys.executable, str(Path(orbsdk) / "tools/orbis-nids.py"), "stubs",
         "--db", str(work / "db"), "--out", str(work / "stubs"),
         "--llvm-bin", str(sdk / "bin/llvm/bin")])
    executable = work / "exec.elf"
    run([*common, "-fPIE", "-pie", "-DAPP_SANDBOX_DYNAMIC",
         str(Path(IMAGES) / "sce_crt.S"), str(Path(IMAGES) / "app_sandbox.c"),
         str(work / "stubs/libkernel.so"), "-o", str(executable)])
    run([sys.executable, elf_py, "build", str(executable), "--oelf",
         str(Path(dest) / "app_sandbox_exec"), "--eboot", str(work / "eboot.bin"),
         "--nids", str(work / "db")])
    os.chmod(Path(dest) / "app_sandbox_exec", 0o755)

    # ADR-017 gate: synthetic originals/replacement only, independent of the
    # VM trophy implementation. Stage the trusted replacement before mountroot.
    extra = Path(dest).parents[1]
    for name, marker, module_name, target in (
            ("original", 101, "libSceNpTrophy", extra / "system/common/lib/libSceNpTrophy.sprx"),
            ("replacement", 202, "libSceNpTrophy", extra / "usr/lib/orbis/libSceNpTrophy.prx"),
            ("negative", 303, "trophyOther", Path(dest) / "dynlib/trophy-negative.sprx")):
        target.parent.mkdir(parents=True, exist_ok=True)
        obj = work / ("trophy-" + name + ".elf")
        run([*common, "-fPIC", "-shared", "-Wl,--no-undefined", "-DTROPHY_MARKER=" + str(marker),
             str(src / "trophy_double.c"), "-o", str(obj)])
        run([sys.executable, elf_py, "build", str(obj), "--oelf", str(target),
             "--prx", str(work / ("trophy-" + name + ".self")), "--module-name", module_name,
             "--export", "trophy_marker", "--export", "trophy_state",
             "--export", "_init", "--export", "_fini"])
    executable = work / "trophy-probe.elf"
    run([*common, "-fPIE", "-pie", "-Wl,--no-undefined",
         str(Path(IMAGES) / "sce_crt.S"), str(src / "trophy_substitute.c"),
         str(work / "stubs/libkernel.so"), "-o", str(executable)])
    probe = Path(dest) / "dynlib/trophy_substitute"
    run([sys.executable, elf_py, "build", str(executable), "--oelf", str(probe),
         "--eboot", str(work / "trophy-probe.self"), "--nids", str(work / "db")])
    os.chmod(probe, 0o755)


def build_dynlib(orbsdk, out, dest, objdir, *, vmlib_only=False):
    """S04: an own module (testmod.prx) and an own executable importing from it by NID, both
    through orbsdk's toolchain and post-link step (tools/orbis-elf.py), freestanding (no libc).
    Also build our own exec libkernel double and its private bootdep dependency.
    The double is installed only in the test image, under
    /system/common/lib; never use this staging tree for part B."""
    sdk = os.path.join(orbsdk, "build")
    cc = os.path.join(sdk, "bin", "llvm", "bin", "clang")
    llvm_bin = os.path.join(sdk, "bin", "llvm", "bin")
    elf_py = os.path.join(orbsdk, "tools", "orbis-elf.py")
    nids_py = os.path.join(orbsdk, "tools", "orbis-nids.py")
    src = os.path.join(HERE, "dynlib")
    work = os.path.join(objdir, "dynlib")
    db = os.path.join(work, "db")
    stubs = os.path.join(work, "stubs")
    os.makedirs(work, exist_ok=True)
    link = ["-fuse-ld=lld", "-nostdlib", "-Wl,-m,elf_x86_64",
            "-Wl,--script=" + os.path.join(sdk, "sysroot", "usr", "lib", "ldscripts", "orbis.ld"),
            "-Wl,-z,max-page-size=0x4000", "-Wl,--eh-frame-hdr", "-Wl,--no-rosegment"]
    common = ["--target=x86_64-unknown-freebsd11", "-O2", "-ffreestanding",
              "-fno-stack-protector", "-Wall", "-Werror"]
    # ADR-017 uses this same compile/link/post-link recipe and IMAGE_EXTRA tree.
    # The narrow switch builds no executable, kernel double or VM image.
    sys.path.insert(0, os.path.join(REPO, "tools", "contracts"))
    import contracts as contracts_tool
    sdk_pin = contracts_tool.read_lock(REPO, "orbsdk")
    if run(["git", "-C", orbsdk, "rev-parse", "HEAD"]).strip() != sdk_pin or run(
            ["git", "-C", orbsdk, "status", "--porcelain", "--untracked-files=no"]).strip():
        sys.exit("build.py: trophy library requires the clean pinned orbsdk checkout")
    exports = contracts_tool.load_toml(os.path.join(REPO, "contracts/orbis/libraries.toml"), "export")
    contracts_tool.check_library_records(exports, REPO)
    exports = [r for r in exports if r["module"] == "libSceNpTrophy"]
    if not exports:
        sys.exit("build.py: no trophy export contracts")
    trophy_elf = os.path.join(work, "libSceNpTrophy.elf")
    run([cc, *common, "-std=c11", "-fno-builtin", "-fvisibility=hidden", "-fPIC",
         "-fsemantic-interposition", "-shared", "-Wl,--no-undefined",
         "-Wl,-init,trophy_init", "-Wl,-fini,trophy_fini", *link,
         os.path.join(REPO, "runtime/vmlib/libSceNpTrophy/trophy.c"), "-o", trophy_elf])
    target = os.path.join(out, "extra/usr/lib/orbis/libSceNpTrophy.prx")
    os.makedirs(os.path.dirname(target), exist_ok=True)
    publish = [arg for r in exports for arg in ("--export", r["name"])]
    run([sys.executable, elf_py, "build", trophy_elf, "--oelf", target,
         "--prx", os.path.join(work, "libSceNpTrophy.self"),
         "--module-name", "libSceNpTrophy", "--lib-name", "libSceNpTrophy",
         "--brand", "", *publish], stdin=subprocess.DEVNULL)
    os.chmod(target, 0o755)
    orb_lock = contracts_tool.read_lock(REPO)
    reader = contracts_tool.GitReader(os.environ.get("ORBDATA", os.path.expanduser(
        "~/src/orbkit-dev/orbdata")), orb_lock, "orbdata")
    try:
        contracts_tool.check_library_image(exports, reader, orb_lock, target)
    finally:
        reader.close()
    if vmlib_only:
        return {"libSceNpTrophy": target}
    for d in (work, os.path.join(dest, "dynlib")):
        os.makedirs(d, exist_ok=True)
    for d in (db, stubs):
        if os.path.isdir(d):
            for f in os.listdir(d):
                os.remove(os.path.join(d, f))
    mod_elf = os.path.join(work, "testmod.elf")
    run([cc, *common, "-fPIC", "-fsemantic-interposition", "-shared", "-Wl,--no-undefined",
         *link, os.path.join(src, "testmod.c"), "-o", mod_elf])
    run([sys.executable, elf_py, "build", mod_elf, "--oelf", os.path.join(work, "testmod.oelf"),
         "--prx", os.path.join(work, "testmod.sprx.self"), "--module-name", "testmod",
         "--brand", "module-info-testmod",
         "--export", "testmod_add", "--export", "testmod_name_ok", "--emit-import-db", db],
        stdin=subprocess.DEVNULL)
    boot_elf = os.path.join(work, "bootdep.elf")
    run([cc, *common, "-fPIC", "-fsemantic-interposition", "-shared", "-Wl,--no-undefined",
         *link, os.path.join(src, "bootdep.c"), "-o", boot_elf])
    run([sys.executable, elf_py, "build", boot_elf, "--oelf", os.path.join(work, "bootdep.oelf"),
         "--prx", os.path.join(work, "bootdep.self"), "--module-name", "bootdep",
         "--export", "bootdep_cookie", "--export", "bootdep_value", "--emit-import-db", db],
        stdin=subprocess.DEVNULL)
    run([sys.executable, nids_py, "stubs", "--db", db, "--out", stubs, "--llvm-bin", llvm_bin],
        stdin=subprocess.DEVNULL)
    kernel_elf = os.path.join(work, "libkernel.elf")
    run([cc, *common, "-fPIC", "-shared", "-Wl,--no-undefined", *link,
         os.path.join(src, "libkernel.S"), os.path.join(src, "sandbox_path.c"),
         os.path.join(stubs, "bootdep.so"), "-o", kernel_elf])
    run([sys.executable, elf_py, "build", kernel_elf, "--oelf", os.path.join(work, "libkernel.oelf"),
         "--prx", os.path.join(work, "libkernel.self"), "--module-name", "libkernel",
         "--brand", "module-info-kernel",
         "--export", "testkernel_cookie", "--export", "testkernel_load_system_module",
         "--nids", db, "--emit-import-db", db],
        stdin=subprocess.DEVNULL)
    kernel_data = open(os.path.join(work, "libkernel.oelf"), "rb").read()
    if struct.unpack_from("<Q", kernel_data, 0x18)[0] != 0:
        sys.exit("build.py: libkernel double must start at vaddr 0 for its AT_BASE check")
    system_lib = os.path.join(out, "extra", "system", "common", "lib")
    os.makedirs(system_lib, exist_ok=True)
    for name in ("libkernel", "bootdep"):
        shutil.copy2(os.path.join(work, name + ".oelf"), os.path.join(system_lib, name + ".sprx"))
    # Own inert implementations of the policy BOOT entries. Never Sony bytes.
    for bootstrap in ("libSceLibcInternal", "libSceSysmodule"):
        run([sys.executable, elf_py, "build", boot_elf, "--oelf",
             os.path.join(system_lib, bootstrap + ".sprx"), "--prx",
             os.path.join(work, bootstrap + ".self"), "--module-name", bootstrap,
             "--export", "bootdep_cookie", "--export", "bootdep_value"],
            stdin=subprocess.DEVNULL)
    # Same module/library identity, different cookie: exec must select by
    # profile before DT_NEEDED/599 reuses the pinned libkernel (op-mol.6).
    system_kernel_elf = os.path.join(work, "libkernel_sys.elf")
    run([cc, *common, "-DM2_SYSTEM_LIBKERNEL", "-fPIC", "-shared", "-Wl,--no-undefined", *link,
         os.path.join(src, "libkernel.S"), os.path.join(src, "sandbox_path.c"),
         os.path.join(stubs, "bootdep.so"), "-o", system_kernel_elf])
    run([sys.executable, elf_py, "build", system_kernel_elf, "--oelf",
         os.path.join(system_lib, "libkernel_sys.sprx"), "--prx",
         os.path.join(work, "libkernel_sys.self"), "--module-name", "libkernel",
         "--export", "testkernel_cookie", "--export", "testkernel_load_system_module",
         "--nids", db], stdin=subprocess.DEVNULL)
    # Same identity/exports, different cookie: common must shadow this priv copy.
    # run.py also moves the good common copy into priv to test a priv-only need
    # from our common/lib libkernel double, without changing the module graph.
    shadow_elf = os.path.join(work, "bootdep-shadow.elf")
    run([cc, *common, "-DM2_BOOTDEP_VALUE=0x50524956", "-fPIC",
         "-fsemantic-interposition", "-shared", "-Wl,--no-undefined", *link,
         os.path.join(src, "bootdep.c"), "-o", shadow_elf])
    private_lib = os.path.join(out, "extra", "system", "priv", "lib")
    os.makedirs(private_lib, exist_ok=True)
    run([sys.executable, elf_py, "build", shadow_elf, "--oelf",
         os.path.join(private_lib, "bootdep.sprx"), "--prx",
         os.path.join(work, "bootdep-shadow.self"), "--module-name", "bootdep",
         "--export", "bootdep_cookie", "--export", "bootdep_value"],
        stdin=subprocess.DEVNULL)
    # A different spelling of the same identity exercises 594 reuse of the pinned runtime.
    shutil.copy2(os.path.join(work, "libkernel.oelf"), os.path.join(dest, "dynlib", "libkernel.prx"))
    run([sys.executable, nids_py, "stubs", "--db", db, "--out", stubs, "--llvm-bin", llvm_bin],
        stdin=subprocess.DEVNULL)
    private_elf = os.path.join(work, "priv-needed.elf")
    run([cc, *common, "-fPIE", "-pie", "-Wl,--dynamic-linker=/libexec/ld-elf.so.1", *link,
         os.path.join(src, "unresolved_start.S"), os.path.join(src, "priv_needed.c"),
         os.path.join(stubs, "libkernel.so"), "-o", private_elf])
    private_exe = os.path.join(dest, "dynlib", "priv_needed_test")
    run([sys.executable, elf_py, "build", private_elf, "--oelf", private_exe,
         "--eboot", os.path.join(work, "priv-needed-eboot.bin"), "--nids", db],
        stdin=subprocess.DEVNULL)
    os.chmod(private_exe, 0o755)
    profile_elf = os.path.join(work, "kernel-profile.elf")
    run([cc, *common, "-fPIE", "-pie", "-Wl,--dynamic-linker=/libexec/ld-elf.so.1", *link,
         os.path.join(src, "unresolved_start.S"), os.path.join(src, "kernel_profile.c"),
         os.path.join(stubs, "libkernel.so"), "-o", profile_elf])
    profile_exe = os.path.join(dest, "dynlib", "kernel_profile_test")
    run([sys.executable, elf_py, "build", profile_elf, "--oelf", profile_exe,
         "--eboot", os.path.join(work, "kernel-profile-eboot.bin"), "--nids", db],
        stdin=subprocess.DEVNULL)
    os.chmod(profile_exe, 0o755)
    exe_elf = os.path.join(work, "main.elf")
    run([cc, *common, "-fPIE", "-pie", "-Wl,--dynamic-linker=/libexec/ld-elf.so.1", *link,
         os.path.join(src, "start.S"), os.path.join(src, "main.c"),
         os.path.join(stubs, "testmod.so"), os.path.join(stubs, "libkernel.so"), "-o", exe_elf])
    run([sys.executable, elf_py, "build", exe_elf, "--oelf", os.path.join(work, "main.oelf"),
         "--eboot", os.path.join(work, "eboot.bin"), "--brand", "module-info-exec",
         "--nids", db], stdin=subprocess.DEVNULL)
    for name, target in (("testmod.oelf", "testmod.prx"), ("main.oelf", "dynlib_test")):
        data = open(os.path.join(work, name), "rb").read()
        path = os.path.join(dest, "dynlib", target)
        open(path, "wb").write(data)
        os.chmod(path, 0o755)
    # Failure fixtures use only our main and runtime double. Keep both early
    # structural checks and dynamic-table bounds valid until the named stage.
    main = bytearray(open(os.path.join(work, "main.oelf"), "rb").read())
    d = bytearray(main)
    struct.pack_into("<Q", d, dyn_entry(d, DT_SCE_STRTAB), 0xFFFFFFFF)
    with open(os.path.join(dest, "dynlib", "fail-after-exec"), "wb") as f:
        f.write(d)
    os.chmod(os.path.join(dest, "dynlib", "fail-after-exec"), 0o755)
    dynlib = next(h for _, _, h in phdrs(main) if h[0] == PT_SCE_DYNLIBDATA)
    rela = dynlib[2] + struct.unpack_from("<Q", main, dyn_entry(main, DT_SCE_RELA))[0]
    relasz = struct.unpack_from("<Q", main, dyn_entry(main, 0x61000031))[0]
    if relasz < 48:
        sys.exit("build.py: partial-relocation fixture needs two RELA entries")
    writable = next(h for _, _, h in phdrs(main) if h[0] == PT_LOAD and h[1] & 2 and h[6] >= 16)
    slot = (writable[3] + writable[6] - 16) & ~7
    # These writable BSS slots are unused by the PIC failure runtime.
    struct.pack_into("<QQqQQq", main, rela, slot, 8, 0x1234, slot + 8, 0xFFFF, 0)
    with open(os.path.join(dest, "dynlib", "fail-partial-reloc"), "wb") as f:
        f.write(main)
    os.chmod(os.path.join(dest, "dynlib", "fail-partial-reloc"), 0o755)
    entry = struct.unpack_from("<Q", main, 0x18)[0]
    for variant, defines in (("root-probe", ["-DM2_ROOT_PROBE"]),
                             ("failure-probe", ["-DM2_FAILURE_TEST",
                                                f"-DM2_EXEC_ENTRY={entry}",
                                                f"-DM2_RELOC_SLOT={slot}"])):
        obj = os.path.join(work, variant + ".elf")
        run([cc, *common, *defines, "-fPIC", "-shared", "-Wl,--no-undefined", *link,
             os.path.join(src, "libkernel.S"), os.path.join(src, "sandbox_path.c"),
             os.path.join(stubs, "bootdep.so"), "-o", obj])
        target = os.path.join(dest, "dynlib", variant + ".sprx")
        run([sys.executable, elf_py, "build", obj, "--oelf", target,
             "--prx", os.path.join(work, variant + ".self"), "--module-name", "libkernel",
             "--export", "testkernel_cookie", "--export", "testkernel_load_system_module",
             "--nids", db], stdin=subprocess.DEVNULL)
    # op-s98.6: missing imports in our own module, with a real loaded provider.
    unresolved_elf = os.path.join(work, "unresolved.elf")
    run([cc, *common, "-fPIC", "-shared", "-Wl,--no-undefined", *link,
         os.path.join(src, "unresolved.c"), os.path.join(stubs, "testmod.so"),
         "-o", unresolved_elf])
    unresolved_oelf = os.path.join(dest, "dynlib", "unresolved.prx")
    run([sys.executable, elf_py, "build", unresolved_elf, "--oelf", unresolved_oelf,
         "--prx", os.path.join(work, "unresolved.self"), "--module-name", "unresolved",
         "--export", "unresolved_value", "--export", "unresolved_call",
         "--nids", db, "--emit-import-db", db], stdin=subprocess.DEVNULL)
    prepare_unresolved(unresolved_oelf, work)
    # A later 594 can supply both missing NIDs in the same module/library.
    # Do not publish this variant to the build-time import database.
    provider_elf = os.path.join(work, "unresolved-provider.elf")
    run([cc, *common, "-Dtestmod_add=m2_missing_first",
         "-Dtestmod_name_ok=m2_missing_second", "-fPIC", "-fsemantic-interposition",
         "-shared", "-Wl,--no-undefined", *link, os.path.join(src, "testmod.c"),
         "-o", provider_elf])
    run([sys.executable, elf_py, "build", provider_elf, "--oelf",
         os.path.join(dest, "dynlib", "unresolved-provider.prx"), "--prx",
         os.path.join(work, "unresolved-provider.self"), "--module-name", "testmod",
         "--export", "m2_missing_first", "--export", "m2_missing_second"],
        stdin=subprocess.DEVNULL)
    run([sys.executable, nids_py, "stubs", "--db", db, "--out", stubs, "--llvm-bin", llvm_bin],
        stdin=subprocess.DEVNULL)
    unresolved_exe = os.path.join(work, "unresolved-main.elf")
    run([cc, *common, "-I", work, "-fPIE", "-pie",
         "-Wl,--dynamic-linker=/libexec/ld-elf.so.1", *link,
         os.path.join(src, "unresolved_start.S"), os.path.join(src, "unresolved_main.c"),
         os.path.join(stubs, "unresolved.so"), "-o", unresolved_exe])
    run([sys.executable, elf_py, "build", unresolved_exe, "--oelf",
         os.path.join(dest, "dynlib", "unresolved_test"), "--eboot",
         os.path.join(work, "unresolved-eboot.bin"), "--nids", db], stdin=subprocess.DEVNULL)
    os.chmod(os.path.join(dest, "dynlib", "unresolved_test"), 0o755)
    rewrite_needed(os.path.join(dest, "dynlib", "unresolved-data.prx"),
                   os.path.join(dest, "dynlib", "lazy-data.prx"),
                   {"testmod.prx": "op-absent.prx"}, {"testmod": "op-absent"})
    data_auto = os.path.join(out, "extra", "tmp", "data-auto")
    os.makedirs(data_auto, exist_ok=True)
    shutil.copy2(os.path.join(dest, "dynlib", "unresolved-provider.prx"),
                 os.path.join(data_auto, "provider-alias.prx"))
    rewrite_needed(os.path.join(dest, "dynlib", "unresolved-data.prx"),
                   os.path.join(data_auto, "unresolved-data.prx"),
                   {"testmod.prx": "provider-alias.prx"})
    prepend_needed(os.path.join(data_auto, "unresolved-data.prx"),
                   ["unreadable.prx", "malformed.prx"])
    shutil.copy2(os.path.join(dest, "dynlib", "testmod.prx"),
                 os.path.join(data_auto, "unreadable.prx"))
    with open(os.path.join(data_auto, "malformed.prx"), "wb") as f:
        f.write(b"own malformed alias candidate\n")
    # op-mol.18: all fixtures derive exclusively from our own images.
    dyn_dest = os.path.join(dest, "dynlib")
    rewrite_needed(unresolved_oelf, os.path.join(dyn_dest, "missing-parent.prx"),
                   {"testmod.prx": "op-absent.prx"}, {"testmod": "op-absent"})
    # Keep the original imports here, so successful binding proves that the
    # DT_NEEDED filename (not the module identity "testmod") selected the file.
    alias = os.path.join(dyn_dest, "alias-parent.prx")
    run([sys.executable, elf_py, "build", unresolved_elf, "--oelf", alias,
         "--prx", os.path.join(work, "alias-parent.self"), "--module-name", "unresolved",
         "--export", "unresolved_value", "--export", "unresolved_call", "--nids", db],
        stdin=subprocess.DEVNULL)
    rewrite_needed(alias, alias, {"testmod.prx": "testmod2.prx"})
    rela_jump_variant(alias, os.path.join(dyn_dest, "rela-parent.prx"))
    shutil.copy2(os.path.join(dyn_dest, "testmod.prx"), os.path.join(dyn_dest, "testmod2.prx"))
    # A real 594 must accept more than the historical 64 DT_NEEDED tags.
    # These unique absent filenames stay lazy; no Sony fixture is involved.
    many = os.path.join(dyn_dest, "many-needed.prx")
    shutil.copy2(os.path.join(dyn_dest, "testmod.prx"), many)
    prepend_needed(many, [f"op-lazy-{i:03}.prx" for i in range(89)])
    denied = os.path.join(out, "extra", "tmp", "needed-denied")
    os.makedirs(denied, mode=0o755, exist_ok=True)
    rewrite_needed(alias, os.path.join(denied, "parent.prx"),
                   {"testmod2.prx": "op-unreadable.prx"})
    shutil.copy2(os.path.join(dyn_dest, "testmod.prx"), os.path.join(denied, "op-unreadable.prx"))
    # mkimage normalises data files to 0644; run.py sets mode 000 in the guest.
    # A readable fallback must not hide EACCES in the first search location.
    shutil.copy2(os.path.join(dyn_dest, "testmod.prx"),
                 os.path.join(system_lib, "op-unreadable.sprx"))
    needed_elf = os.path.join(work, "needed-main.elf")
    run([cc, *common, "-I", work, "-fPIE", "-pie",
         "-Wl,--dynamic-linker=/libexec/ld-elf.so.1", *link,
         os.path.join(src, "unresolved_start.S"), os.path.join(src, "needed_main.c"),
         os.path.join(stubs, "unresolved.so"), "-o", needed_elf])
    needed_exe = os.path.join(dyn_dest, "needed_test")
    run([sys.executable, elf_py, "build", needed_elf, "--oelf", needed_exe,
         "--eboot", os.path.join(work, "needed-eboot.bin"), "--nids", db],
        stdin=subprocess.DEVNULL)
    rewrite_needed(needed_exe, needed_exe, {"unresolved.prx": "missing-parent.prx"})
    os.chmod(needed_exe, 0o755)
    # S25: executable and already-loaded module with callable absolute slots.
    obj = os.path.join(work, "abs-provider.elf")
    run([cc, *common, "-fPIC", "-fsemantic-interposition", "-shared", *link,
         os.path.join(src, "absfunc_provider.c"), "-o", obj])
    run([sys.executable, elf_py, "build", obj, "--oelf",
         os.path.join(dyn_dest, "abs-provider.prx"), "--prx",
         os.path.join(work, "abs-provider.self"), "--module-name", "abs-provider",
         "--export", "absfunc_target", "--export", "absfunc_data", "--emit-import-db", db],
        stdin=subprocess.DEVNULL)
    run([sys.executable, nids_py, "stubs", "--db", db, "--out", stubs,
         "--llvm-bin", llvm_bin], stdin=subprocess.DEVNULL)
    for name, sources, flags, exports in (
            ("absfunc_test", ["unresolved_start.S", "absfunc_main.c", "absfunc_slots.c"],
             ["-fPIE", "-pie", "-Wl,--dynamic-linker=/libexec/ld-elf.so.1"], []),
            ("absfunc-import.prx", ["absfunc_slots.c"],
             ["-fPIC", "-shared", "-DABSFUNC_MODULE"], ["--export", "absfunc_slot"]),
            ("absfunc-data.prx", ["absfunc_data.c"],
             ["-fPIC", "-shared"], ["--export", "absfunc_data_read"])):
        obj = os.path.join(work, name+".elf")
        run([cc, *common, *flags, *link, *[os.path.join(src, n) for n in sources],
             os.path.join(stubs, "abs-provider.so"), "-o", obj])
        target = os.path.join(dyn_dest, name)
        run([sys.executable, elf_py, "build", obj, "--oelf", target,
             "--prx" if name.endswith(".prx") else "--eboot",
             os.path.join(work, name+".self"), "--module-name", name.split(".")[0],
             *exports, "--nids", db], stdin=subprocess.DEVNULL)
        if name != "absfunc-data.prx":
            absolute_glob_variant(target)
        os.chmod(target, 0o755)
    # Two physical files, one module identity, distinct export libraries.
    sibling_libraries = []
    for suffix, value in (("a", 41), ("b", 73)):
        obj = os.path.join(work, f"sibling-{suffix}.elf")
        run([cc, *common, "-fPIC", "-fsemantic-interposition", "-shared", "-Wl,--no-undefined", *link,
             f"-DSIBLING_FUNCTION=sibling_{suffix}", f"-DSIBLING_DATA=sibling_{suffix}_data", f"-DSIBLING_VALUE={value}",
             os.path.join(src, "sibling_provider.c"), "-o", obj])
        run([sys.executable, elf_py, "build", obj, "--oelf",
             os.path.join(dyn_dest, f"sibling-{suffix}.prx"), "--prx",
             os.path.join(work, f"sibling-{suffix}.self"), "--module-name", "sibling",
             "--lib-name", f"sibling-{suffix}", "--export", f"sibling_{suffix}",
             "--export", "sibling_cookie", "--export", f"sibling_{suffix}_data", "--emit-import-db", db], stdin=subprocess.DEVNULL)
        # The emitter writes one file per module. Preserve both generated
        # library blocks in that module's import database for this link.
        sibling_db = Path(db, "sibling.yaml")
        prefix, libraries = sibling_db.read_text().split("libraries:\n", 1)
        sibling_libraries.append(libraries)
    sibling_db.write_text(prefix + "libraries:\n" + "".join(sibling_libraries))
    run([sys.executable, nids_py, "stubs", "--db", db, "--out", stubs,
         "--llvm-bin", llvm_bin], stdin=subprocess.DEVNULL)
    obj = os.path.join(work, "sibling-import.elf")
    run([cc, *common, "-fPIC", "-shared", "-Wl,--no-undefined", *link,
         os.path.join(src, "sibling_import.c"), os.path.join(stubs, "sibling-a.so"),
         os.path.join(stubs, "sibling-b.so"), "-o", obj])
    importer = os.path.join(dyn_dest, "sibling-import.prx")
    run([sys.executable, elf_py, "build", obj, "--oelf", importer, "--prx",
         os.path.join(work, "sibling-import.self"), "--module-name", "sibling-import",
         "--export", "sibling_check", "--export", "sibling_a_ptr",
         "--export", "sibling_b_ptr", "--nids", db], stdin=subprocess.DEVNULL)
    rewrite_needed(importer, importer, {"sibling.prx": "sibling-a.prx"})
    prepend_needed(importer, ["sibling-b.prx"])
    rewrite_needed(importer, os.path.join(dyn_dest, "sibling-missing.prx"), {},
                   libraries={"sibling-b": "sibling-absent"})
    return {n: sha256(os.path.join(dest, "dynlib", n)) for n in
            ("testmod.prx", "dynlib_test", "priv_needed_test", "unresolved.prx", "unresolved_test",
             "unresolved-data.prx", "unresolved-r64.prx", "unresolved-weak.prx",
             "unresolved-provider.prx", "lazy-data.prx", "needed_test", "missing-parent.prx",
             "alias-parent.prx", "rela-parent.prx", "testmod2.prx", "many-needed.prx",
             "sibling-a.prx", "sibling-b.prx", "sibling-import.prx", "sibling-missing.prx",
             "abs-provider.prx", "absfunc_test", "absfunc-import.prx", "absfunc-data.prx")}


def absolute_glob_variant(path):
    """Own R64 address slots: exercise GLOB_DAT and its ignored addend too."""
    from dynlib_oracle import Image, nid
    image = Image(path)
    data = bytearray(image.d)
    tags = dict(image.tags)
    dl = next(h for _, _, h in phdrs(data) if h[0] == PT_SCE_DYNLIBDATA)[2]
    target = image.elf_symbol("absfunc_glob")
    for off in range(dl+tags[DT_SCE_RELA], dl+tags[DT_SCE_RELA]+tags[0x61000031], 24):
        at, info, addend = struct.unpack_from("<QQq", data, off)
        if at != target:
            continue
        assert info & 0xffffffff == 1 and addend == 0
        assert image.syms[info >> 32][0].startswith(nid("absfunc_target")+"#")
        assert image.dynlib[tags[0x61000039]+24*(info >> 32)+4] == 0x12
        struct.pack_into("<Qq", data, off+8, (info & ~0xffffffff)|6, 87)
        Path(path).write_bytes(data)
        return
    raise AssertionError("own absolute function slot missing")


def rela_jump_variant(source, target):
    """Move testmod_add's own JMP_SLOT to RELA, preserving native PLT ordinals."""
    from dynlib_oracle import Image, nid
    image = Image(source)
    data = bytearray(image.d)
    _, dl_offset, dl = next(p for p in phdrs(data) if p[2][0] == PT_SCE_DYNLIBDATA)
    tags = dict(image.tags)
    start, size = tags[DT_SCE_RELA], tags[0x61000031]
    relas = data[dl[2] + start:dl[2] + start + size]
    for off in range(dl[2] + tags[0x61000029],
                     dl[2] + tags[0x61000029] + tags[0x6100002d], 24):
        _, info, _ = struct.unpack_from("<QQq", data, off)
        if image.syms[info >> 32][0].startswith(nid("testmod_add") + "#"):
            assert info & 0xffffffff == 7
            relas.extend(data[off:off + 24])
            # NONE still needs an in-range target in our relocation validator.
            struct.pack_into("<Q", data, off + 8, 0)
            break
    else:
        raise AssertionError("own testmod_add JMP_SLOT missing")
    struct.pack_into("<Q", data, dyn_entry(data, DT_SCE_RELA), len(data) - dl[2])
    struct.pack_into("<Q", data, dyn_entry(data, 0x61000031), len(relas))
    data.extend(relas)
    struct.pack_into("<QQ", data, dl_offset + 32, len(data) - dl[2], len(data) - dl[2])
    with open(target, "wb") as f:
        f.write(data)


def prepend_needed(path, names):
    """Add unrelated lazy candidates before the valid DATA alias (own images only)."""
    data = bytearray(open(path, "rb").read())
    _, dl_offset, dl = next(p for p in phdrs(data) if p[2][0] == PT_SCE_DYNLIBDATA)
    _, dyn_offset, dynamic = next(p for p in phdrs(data) if p[2][0] == PT_DYNAMIC)
    strings = dl[2] + struct.unpack_from("<Q", data, dyn_entry(data, DT_SCE_STRTAB))[0]
    strsz = struct.unpack_from("<Q", data, dyn_entry(data, 0x61000037))[0]
    table = bytearray(data[strings:strings + strsz])
    tags = bytearray()
    for name in names:
        tags.extend(struct.pack("<qQ", 1, len(table)))
        table.extend(name.encode() + b"\0")
    struct.pack_into("<Q", data, dyn_entry(data, DT_SCE_STRTAB), len(data) - dl[2])
    struct.pack_into("<Q", data, dyn_entry(data, 0x61000037), len(table))
    tags.extend(data[dynamic[2]:dynamic[2] + dynamic[5]])
    data.extend(table)
    struct.pack_into("<Q", data, dyn_offset + 8, len(data))
    struct.pack_into("<QQ", data, dyn_offset + 32, len(tags), len(tags))
    data.extend(tags)
    struct.pack_into("<QQ", data, dl_offset + 32, len(data) - dl[2], len(data) - dl[2])
    with open(path, "wb") as f:
        f.write(data)


def rewrite_needed(source, target, replacements, modules=None, libraries=None):
    """Change DT_NEEDED filenames in our own ELF; leave module ids untouched.

    Append a copy of STRTAB with the new names to DYNLIBDATA, preserving every
    old offset. An optional module-name map changes only names, preserving ids
    and versions; libraries optionally renames import libraries. No mapped
    bytes, symbol names or Sony inputs are involved.
    """
    data = bytearray(open(source, "rb").read())
    _, dl_offset, dl = next(p for p in phdrs(data) if p[2][0] == PT_SCE_DYNLIBDATA)
    strings = struct.unpack_from("<Q", data, dyn_entry(data, DT_SCE_STRTAB))[0] + dl[2]
    strsz = struct.unpack_from("<Q", data, dyn_entry(data, 0x61000037))[0]
    table = bytearray(data[strings:strings + strsz])
    dynamic = next(h for _, _, h in phdrs(data) if h[0] == PT_DYNAMIC)
    found = set()
    modules = modules or {}
    libraries = libraries or {}
    found_modules = set()
    found_libraries = set()
    for off in range(dynamic[2], dynamic[2] + dynamic[5], 16):
        tag, value = struct.unpack_from("<qQ", data, off)
        if tag == 0:
            break
        if tag not in (1, 0x6100000f, 0x61000015):
            continue
        names = replacements if tag == 1 else modules if tag == 0x6100000f else libraries
        nameoff = value if tag == 1 else value & 0xffffffff
        name = table[nameoff:].split(b"\0", 1)[0].decode()
        if name in names:
            (found if tag == 1 else found_modules if tag == 0x6100000f else found_libraries).add(name)
            high = 0 if tag == 1 else value & 0xffffffff00000000
            struct.pack_into("<Q", data, off + 8, high | len(table))
            table.extend(names[name].encode() + b"\0")
    assert found == set(replacements), (source, found, replacements)
    assert found_modules == set(modules), (source, found_modules, modules)
    assert found_libraries == set(libraries), (source, found_libraries, libraries)
    struct.pack_into("<Q", data, dyn_entry(data, DT_SCE_STRTAB), len(data) - dl[2])
    struct.pack_into("<Q", data, dyn_entry(data, 0x61000037), len(table))
    data.extend(table)
    struct.pack_into("<QQ", data, dl_offset + 32, len(data) - dl[2], len(data) - dl[2])
    with open(target, "wb") as f:
        f.write(data)


def prepare_unresolved(path, work):
    """Rename only our fixture's two import NIDs; preserve provider identities.

    Compute the expected values from the finished JMPREL, not symbol order.
    Negative variants change one relocation/binding, leaving valid metadata.
    """
    from dynlib_oracle import nid
    data = bytearray(open(path, "rb").read())
    dl = next(h for _, _, h in phdrs(data) if h[0] == PT_SCE_DYNLIBDATA)[2]
    def tag(t):
        return struct.unpack_from("<Q", data, dyn_entry(data, t))[0]
    strings, symbols = dl + tag(DT_SCE_STRTAB), dl + tag(0x61000039)
    entries = list(range(dl + tag(0x61000029),
                         dl + tag(0x61000029) + tag(0x6100002d), 24))
    found = {}
    for index, off in enumerate(entries):
        _, info, addend = struct.unpack_from("<QQq", data, off)
        sym = symbols + (info >> 32) * 24
        nameoff, binding, _, section = struct.unpack_from("<IBBH", data, sym)
        name = strings + nameoff
        for old, new, key in (("testmod_add", "m2_missing_first", "FIRST"),
                              ("testmod_name_ok", "m2_missing_second", "SECOND")):
            if data[name:name + 11] != nid(old).encode():
                continue
            assert binding == 0x12 and section == 0 and info & 0xffffffff == 7 and addend == 0
            assert key not in found
            data[name:name + 11] = nid(new).encode()
            found[key] = (index, off, sym)
    assert set(found) == {"FIRST", "SECOND"}
    open(path, "wb").write(data)
    with open(os.path.join(work, "unresolved_expected.h"), "w") as f:
        for key, (index, _, _) in found.items():
            f.write(f"#define M2_EXPECTED_{key} 0x{0xeffffffe00000000 | index:016x}UL\n")
    for suffix, kind in (("data", 6), ("r64", 1), ("weak", None)):
        variant = bytearray(data)
        _, off, sym = found["FIRST"]
        if kind is None:
            variant[sym + 4] = 0x22       # STB_WEAK, STT_FUNC
        else:
            struct.pack_into("<I", variant, off + 8, kind)
            variant[sym + 4] = 0x11       # STB_GLOBAL, STT_OBJECT
        open(os.path.join(os.path.dirname(path), f"unresolved-{suffix}.prx"), "wb").write(variant)


PT_TLS = 7
PT_DYNAMIC = 2
PT_INTERP = 3
PT_SCE_DYNLIBDATA = 0x61000000
DT_SCE_RELA = 0x6100002F
DT_SCE_STRTAB = 0x61000035
PT_SCE_RELRO = 0x61000010
PT_SCE_COMMENT = 0x6FFFFF00
PT_SCE_LIBVERSION = 0x6FFFFF01


def fake_self(elf, omit=()):
    """Wrap only our built ELFs in the explicit OpenOrbis fake profile.

    Copy ELF/PHDR headers separately; payload offsets are unrelated to ELF offsets.
    Metadata and signatures are inert padding, not authentication or encryption.
    """
    providers = [(i, h) for i, _, h in phdrs(elf)
                 if h[0] in (PT_LOAD, PT_SCE_RELRO, PT_SCE_DYNLIBDATA, PT_SCE_COMMENT)
                 and h[5] and i not in omit]
    nentries = 2 * len(providers)
    elf_at = 0x20 + nentries * 0x20
    phoff, = struct.unpack_from("<Q", elf, 0x20)
    header_end = phoff + 56 * len(phdrs(elf))
    exinfo = (elf_at + header_end + 15) & ~15
    header_size = exinfo + 0x70
    meta_size = nentries * 0x50 + 0x150
    data = bytearray(header_size + meta_size)
    data[elf_at:elf_at + header_end] = elf[:header_end]
    struct.pack_into("<QQQQ32s", data, exinfo, 0x3800000000000011, 1, 0, 0,
                     hashlib.sha256(elf).digest())
    struct.pack_into("<H", data, exinfo + 0x40, 3)  # inert NPDRM control block
    struct.pack_into("<I", data, header_size + nentries * 0x50 + 0x30, 0x10000)
    for pair, (i, ph) in enumerate(providers):
        meta_index = pair * 2
        block_bytes = ((ph[5] + 0x3FFF) // 0x4000) * 0x20
        meta_off = len(data)
        data.extend(bytes(block_bytes))
        data_off = len(data)
        payload = elf[ph[2]:ph[2] + ph[5]]
        if len(payload) != ph[5]:
            sys.exit("build.py: own ELF has a truncated segment")
        data.extend(payload)
        data.extend(bytes((-len(data)) % 16))
        struct.pack_into("<QQQQ", data, 0x20 + meta_index * 0x20,
                         0x10004 | ((meta_index + 1) << 20), meta_off, block_bytes, block_bytes)
        struct.pack_into("<QQQQ", data, 0x20 + (meta_index + 1) * 0x20,
                         0x2804 | (i << 20), data_off, ph[5], ph[5])
    struct.pack_into("<IBBBBIHHQHHI", data, 0, 0x1D3D154F, 0, 1, 1, 0x12,
                     0x101, header_size, meta_size, len(data), nentries, 0x22, 0)
    return data


def build_self_fixtures(dest):
    """Generate valid and hostile SELF files at build time, using only our test ELFs."""
    def save(name, data):
        path = os.path.join(dest, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)
        os.chmod(path, 0o755)

    for plain, wrapped in (("syscalls", "syscalls.self"),
                           ("dynlib/dynlib_test", "dynlib/dynlib_test.self"),
                           ("dynlib/testmod.prx", "dynlib/testmod.self.prx")):
        save(wrapped, fake_self(open(os.path.join(dest, plain), "rb").read()))
    valid = fake_self(open(os.path.join(dest, "dynlib/dynlib_test"), "rb").read())
    nentries, = struct.unpack_from("<H", valid, 0x18)
    elf_at = 0x20 + nentries * 0x20
    phoff, = struct.unpack_from("<Q", valid, elf_at + 0x20)
    phnum, = struct.unpack_from("<H", valid, elf_at + 0x38)
    exinfo = (elf_at + phoff + phnum * 56 + 15) & ~15
    bad, reasons = {}, {}

    def add(name, data, reason):
        bad[name], reasons["self-bad/" + name] = data, reason

    def patch(name, at, fmt, value, reason):
        data = bytearray(valid)
        struct.pack_into(fmt, data, at, value)
        add(name, data, reason)

    # Unrecognized magic is the one case with no SCE parser diagnostic.
    patch("magic", 0, "<I", 0x1D3D154E, None)
    patch("elf-magic", elf_at, "<I", 0, "invalid ELF header")
    first_data_off, = struct.unpack_from("<Q", valid, 0x48)
    patch("overlap", 0x88, "<Q", first_data_off, "overlapping SELF physical ranges")
    patch("past-eof", 0x48, "<Q", len(valid) + 16, "SELF payload outside file")
    patch("offset-wrap", 0x48, "<Q", (1 << 64) - 16, "SELF payload outside file")
    patch("count-overflow", 0x18, "<H", 0xFFFF, "invalid SELF entry count")
    patch("count-zero", 0x18, "<H", 0, "invalid SELF entry count")
    props, = struct.unpack_from("<Q", valid, 0x40)
    patch("encrypted", 0x40, "<Q", props | 2, "encrypted SELF is unsupported")
    patch("compressed", 0x40, "<Q", props | 8, "unsupported SELF data properties")
    patch("retail-profile", exinfo + 8, "<Q", 4, "unsupported SELF profile")
    patch("size", 0x10, "<Q", len(valid) + 1, "SELF file size exceeds file")
    patch("phnum-overflow", elf_at + 0x38, "<H", 65, "invalid ELF header")
    patch("header-size", 0x0C, "<H", 0x20, "invalid SELF header envelope")
    patch("metadata-link", 0x20, "<Q", 0x10004 | (3 << 20), "invalid SELF metadata link")
    # Keep filesz == memsz: this must fail PHDR-size matching, not entry consistency.
    patch("segment-size", 0x50, "<Q", 1, "SELF provider does not match PHDR size/type")
    struct.pack_into("<Q", bad["segment-size"], 0x58, 1)
    patch("reserved", 0x1C, "<I", 1, "unsupported SELF profile")
    patch("physical-misalignment", 0x48, "<Q", first_data_off + 1,
          "misaligned SELF physical offset")
    patch("provider-out-of-range", 0x40, "<Q", 0x2804 | (phnum << 20),
          "SELF provider index out of range")
    patch("provider-duplicate", 0x80, "<Q", props, "duplicate SELF provider")
    own = bytearray(open(os.path.join(dest, "dynlib/dynlib_test"), "rb").read())
    headers = phdrs(own)
    providers = [i for i, _, h in headers
                 if h[0] in (PT_LOAD, PT_SCE_RELRO, PT_SCE_DYNLIBDATA) and h[5]]
    add("provider-missing", fake_self(own, omit=(providers[0],)), "missing SELF provider")

    def phcase(name, index, field, value, reason):
        d = bytearray(own)
        set_ph(d, index, field, value)
        add(name, fake_self(d), reason)

    # Logical overlap has distinct physical payloads and unchanged provider sizes.
    # Wrap first, then change only the logical offset (the source ELF must remain readable).
    d = bytearray(valid)
    struct.pack_into("<Q", d, elf_at + headers[providers[1]][1] + 8,
                     headers[providers[0]][2][2])
    add("logical-overlap", d, "overlapping SELF logical ranges")
    interp = next(i for i, _, h in headers if h[0] == PT_INTERP)
    phcase("uncovered-phdr", interp, "offset", 0x3FFFF000, "uncovered SELF PHDR")
    dynamic = next(i for i, _, h in headers if h[0] == PT_DYNAMIC)
    phcase("dynamic-outside-dynlibdata", dynamic, "offset", headers[providers[0]][2][2],
           "SELF DYNAMIC outside DYNLIBDATA")
    loads = [i for i, _, h in headers if h[0] == PT_LOAD and h[6]]
    phcase("filesz-above-memsz", loads[0], "memsz", headers[loads[0]][2][5] - 1,
           "a segment with p_filesz above p_memsz")
    phcase("virtual-overlap", loads[1], "vaddr", headers[loads[0]][2][3], "overlapping segments")
    d = bytearray(own)
    struct.pack_into("<Q", d, 0x18, 1 << 40)
    add("invalid-entry", fake_self(d), "entry is outside the text segment")
    # Put an empty LOAD X before the real text without moving any payload.
    # The first text header must be selected even when it cannot contain entry.
    d = bytearray(own)
    phoff, = struct.unpack_from("<Q", d, 0x20)
    table = bytes(d[phoff:phoff + len(headers) * 56])
    if phoff + len(table) + 56 > min(h[2] for _, _, h in headers if h[5]):
        sys.exit("build.py: empty-text fixture needs room for one more PHDR")
    d[phoff + 56:phoff + 56 + len(table)] = table
    struct.pack_into("<IIQQQQQQ", d, phoff, PT_LOAD, 5, 0, 0, 0, 0, 0, 0x4000)
    struct.pack_into("<H", d, 0x38, len(headers) + 1)
    save("bad/empty-text-first", d)
    add("empty-text-first", fake_self(d), "entry is outside the text segment")
    for name, size, reason in (("truncated-header", 0x10, "truncated image header"),
                               ("truncated-table", elf_at - 1, "truncated SELF entry table"),
                               ("truncated-payload", len(valid) - 32, "SELF payload outside file")):
        d = bytearray(valid[:size])
        if size >= 0x20:
            # Preserve the actual/declared file-size invariant before the target check.
            struct.pack_into("<Q", d, 0x10, len(d))
        add(name, d, reason)
    for name, data in bad.items():
        save("self-bad/" + name, data)
    return {"valid": ["syscalls.self", "dynlib/dynlib_test.self", "dynlib/testmod.self.prx"],
            "refused": reasons}


def phdrs(data):
    """(index, header offset, (type, flags, offset, vaddr, paddr, filesz, memsz, align))."""
    phoff, = struct.unpack_from("<Q", data, 0x20)
    phnum, = struct.unpack_from("<H", data, 0x38)
    return [(i, phoff + 56 * i, struct.unpack_from("<IIQQQQQQ", data, phoff + 56 * i))
            for i in range(phnum)]


def set_ph(data, i, field, value):
    """Patch one program header field (by name) in place."""
    fields = {"type": (0, "<I"), "offset": (8, "<Q"), "vaddr": (16, "<Q"),
              "filesz": (32, "<Q"), "memsz": (40, "<Q"), "align": (48, "<Q")}
    at, fmt = fields[field]
    struct.pack_into(fmt, data, phdrs(data)[i][1] + at, value)


def dyn_entry(data, tag):
    """File offset of the d_val of the first PT_DYNAMIC entry with `tag`."""
    ph = next(h for _, _, h in phdrs(data) if h[0] == PT_DYNAMIC)
    for o in range(ph[2], ph[2] + ph[5], 16):
        if struct.unpack_from("<q", data, o)[0] == tag:
            return o + 8
    sys.exit(f"build.py: no dynamic tag {tag:#x}")


def build_hostile(dest):
    """Hardening (op-s98.7): malformed images made from our own built ones by patching headers.
    Each must be refused (ENOEXEC) without side effects. Exec variants go to <dest>/bad/,
    module variants (loaded by dynlib_test through 594) to <dest>/dynlib/bad/."""
    def load(name):
        return bytearray(open(os.path.join(dest, name), "rb").read())

    def save(data, name):
        path = os.path.join(dest, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        open(path, "wb").write(data)
        os.chmod(path, 0o755)

    loads = lambda d: [i for i, _, h in phdrs(d) if h[0] == PT_LOAD]  # noqa: E731
    # syscalls: a static executable, text at 0x400000 and .bss at 0x404000.
    d = load("syscalls")
    set_ph(d, loads(d)[1], "vaddr", 0x405000)
    save(d, "bad/misaligned")          # a PT_LOAD at a 4 KiB, not 16 KiB, boundary
    d = load("syscalls")
    set_ph(d, loads(d)[1], "vaddr", 0x400000)
    save(d, "bad/overlap")             # two PT_LOADs on one 16 KiB page
    d = load("syscalls")
    set_ph(d, loads(d)[0], "offset", (1 << 64) - 0x4000)
    save(d, "bad/offwrap")             # p_offset + p_filesz wraps around 2^64
    # dynlib_test: the PIE with static TLS.
    d = load("dynlib/dynlib_test")
    tls = next(i for i, _, h in phdrs(d) if h[0] == PT_TLS)
    set_ph(d, tls, "align", 0x18)
    save(d, "bad/tlsalign")            # PT_TLS alignment not a power of 2
    d = load("dynlib/dynlib_test")
    set_ph(d, next(i for i, _, h in phdrs(d) if h[0] == PT_INTERP), "type", PT_TLS)
    save(d, "bad/tls2")                # two PT_TLS
    # testmod.prx variants.
    d = load("dynlib/testmod.prx")
    dynlib = next(h for _, _, h in phdrs(d) if h[0] == PT_SCE_DYNLIBDATA)
    rela = dynlib[2] + struct.unpack_from("<Q", d, dyn_entry(d, DT_SCE_RELA))[0]
    struct.pack_into("<Q", d, rela, 0x100)
    save(d, "dynlib/bad/textreloc.prx")  # first RELA entry writes into text
    d = load("dynlib/testmod.prx")
    set_ph(d, loads(d)[1], "vaddr", phdrs(d)[loads(d)[1]][2][3] + 0x1000)
    save(d, "dynlib/bad/misaligned.prx")
    d = load("dynlib/testmod.prx")
    struct.pack_into("<Q", d, dyn_entry(d, DT_SCE_STRTAB), 0xFFFFFFFF)
    save(d, "dynlib/bad/strtab.prx")


def build_hid_state_module(cc, lld, out, name="hid_state_test"):
    """Test-only KLD for the kernel-only pad API; no production input feed.

    Uses real FreeBSD headers without running build.sh or modifying that tree.
    Keep the ABI flags consistent with bsd.kmod.mk on amd64.
    """
    freebsd = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
    if name not in ("hid_state_test", "mbus_state_test", "s24_pad_test"):
        raise ValueError("unknown pad test module")
    obj = Path(out, name + ".o")
    module = Path(out, name + ".ko")
    with tempfile.TemporaryDirectory(prefix="hid-kmod-") as tmp:
        Path(tmp, "machine").symlink_to(freebsd / "sys/amd64/include")
        Path(tmp, "x86").symlink_to(freebsd / "sys/x86/include")
        run([cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding", "-nostdinc",
             "-O2", "-fno-common", "-fno-pic", "-fno-stack-protector", "-mno-red-zone",
             "-mno-mmx", "-mno-sse", "-msoft-float", "-mcmodel=kernel",
             "-Wall", "-Wextra", "-Werror", "-std=gnu17", "-D_KERNEL", "-DKLD_MODULE",
             "-I", tmp, "-I", str(freebsd / "sys"), "-I", str(freebsd / "include"),
             "-I", os.path.join(REPO, "kernel/sys"), "-c",
             os.path.join(HERE, "kmod", name + ".c"), "-o", str(obj)])
    run([lld, "-r", "-d", "--build-id=sha1", str(obj), "-o", str(module)])
    return str(module)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(
        os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj")),
        "tests-orbis"))
    ap.add_argument("--ps4abi", default=os.environ.get(
        "PS4ABI_CONSOLE_RUN", os.path.expanduser("~/src/orbis-ports/ps4-abi-console-run")),
        help="ps4-abi-console-run checkout (payload runtime and experiments)")
    ap.add_argument("--orbsdk", default=os.environ.get(
        "ORBSDK", os.path.expanduser("~/src/orbis-ports/orbsdk")),
        help="orbsdk checkout with build/ (toolchain, orbis-elf.py) for the S04 dynlib test")
    ap.add_argument("--vmlib-only", action="store_true",
                    help="only build/stage the ADR-017 trophy module through build_dynlib")
    a = ap.parse_args()
    if a.vmlib_only:
        print(json.dumps(build_dynlib(a.orbsdk, a.out,
              os.path.join(a.out, "extra/root/orbis"),
              os.path.join(a.out, "obj"), vmlib_only=True), indent=2))
        return

    binp = llvm_bin()
    cc, lld = os.path.join(binp, "clang"), os.path.join(binp, "ld.lld")
    runtime = os.path.join(a.ps4abi, "abi-core", "runtime")
    head = run(["git", "-C", a.ps4abi, "rev-parse", "--short", "HEAD"]).strip()

    def commit_for(source):
        """abi-core/src/run.rs commit(): HEAD, -dirty when the runtime or the experiment differ."""
        r = subprocess.run(["git", "-C", a.ps4abi, "status", "--porcelain", "--",
                            "abi-core/runtime", source], capture_output=True, text=True)
        return f"{head}-dirty" if r.returncode == 0 and r.stdout.strip() else head
    objdir = os.path.join(a.out, "obj")
    dest = os.path.join(a.out, "extra", "root", "orbis")
    paydir = os.path.join(a.out, "payloads")
    for d in (objdir, dest, paydir):
        os.makedirs(d, exist_ok=True)

    payloads = {
        # Ours: deterministic, needs only 601.
        "hello601": os.path.join(EXPERIMENTS, "hello601.c"),
        # ps4-abi-console-run's own first experiment, the one with a console record
        # (hardware/2026-09-25-hello-9): runs here, but its dlsym lines need M2/M3.
        "hello": os.path.join(a.ps4abi, "hardware", "experiments", "hello.c"),
        # S07: the page-granularity probes, the same payload the console runs.
        "pages16k": os.path.join(EXPERIMENTS, "pages16k.c"),
        "pages16k_unmap": os.path.join(EXPERIMENTS, "pages16k_unmap.c"),
        "m2_s07_mincore": os.path.join(EXPERIMENTS, "m2_s07_mincore.c"),
        "m2_s07_file_offset": os.path.join(EXPERIMENTS, "m2_s07_file_offset.c"),
    }
    manifest = {"toolchain": binp, "ps4abi_head": head, "payloads": {}}
    for name, src in payloads.items():
        commit = commit_for(src)
        elf = build_payload(cc, lld, name, src, runtime, commit, paydir)
        manifest["payloads"][name] = {"source": src, "elf": elf, "sha256": sha256(elf),
                                      "commit": commit}
        exe = build_image(cc, lld, f"exp-loader-{name}",
                          [os.path.join(IMAGES, "sce_crt.S"),
                           os.path.join(IMAGES, "exp_loader.c"),
                           os.path.join(IMAGES, "exp_payload.S")],
                          objdir, [f'-DPAYLOAD_PATH="{elf}"'])
        os.replace(exe, os.path.join(dest, os.path.basename(exe)))

    for name in ("syscalls", "crash", "pages", "pages_mprotect", "spin", "events",
                 "parallel_orbis", "signal_frame", "process_suspend", "thread_suspend", "privileged", "clocks", "service_syscalls", "boundaries", "start_syscalls", "thr_prio",
                 "sysctl_sony", "openpsid", "namedobj", "mmap_bits", "mname", "dmem", "dmem_gpu", "sandbox_path",
                 "fs_sandbox_type", "authinfo", "authinfo_idps", "ipmi_server", "ipmi_client", "ipmi_step3", "ipmi_step46", "ipmi_step57", "ipmi_step78", "ipmi_step8", "jail_priv",
                 "freebsd_files", "freebsd_sockets", "freebsd_state", "freebsd_ipc", "file_allocate",
                 "freebsd_cleanup_guest", "evf", "sema", "net_init", "netcheck", "regmgr", "start_stubs", "dipsw", "rng", "audio_missing", "audio_sink", "sbl_srv", "lvd", "mkfs", "metadbg", "av_devices", "npdrm", "sshot", "hmd", "icc", "devact", "hid", "hid_pad", "mbus", "devctl", "nmount", "app_sandbox", "trophy_substitute", "mempool", "fpu", "cpusets", "vnet"):
        exe = build_image(cc, lld, name, [os.path.join(IMAGES, "sce_crt.S"),
                                          os.path.join(IMAGES, f"{name}.c")], objdir,
                          ["-DTEST_COMPILED_SDK=0x07508001"] if name == "spin" else
                          ["-DTEST_COMPILED_SDK=0x01000051"] if name == "sysctl_sony" else [])
        os.replace(exe, os.path.join(dest, name))

    for name in ("ipmi_step3", "ipmi_step46", "ipmi_step57", "signal_frame"):
        public = build_ipmi_public(cc, lld, a.orbsdk, objdir, name)
        os.replace(public, os.path.join(dest, name + "_public"))

    for name in ("dmem_share", "ajm_boot", "codec_boot", "gc_boot", "scanin", "fork_orbis", "appinfo_write", "umtx", "budget", "launch", "rdup"):
        exe = build_image(cc, lld, name, [os.path.join(IMAGES, "sce_crt.S"),
                          os.path.join(IMAGES, "fork_child.S"),
                          os.path.join(IMAGES, name + ".c")], objdir)
        os.replace(exe, os.path.join(dest, name))
    for name in ("fork_native", "fork_driver", "thr_prio_native", "rdup_native", "evf_native"):
        exe = build_native(cc, lld, name, [os.path.join(IMAGES, "native_crt.S"),
                           os.path.join(IMAGES, name + ".c")], objdir)
        os.replace(exe, os.path.join(dest, name))

    # op-5xv.4: the FreeBSD half of the parallel-ABI test and its driver.
    exe = build_native(cc, lld, "parallel_native", [os.path.join(IMAGES, "native_crt.S"),
                                                    os.path.join(IMAGES, "parallel_native.c")],
                       objdir)
    os.replace(exe, os.path.join(dest, "parallel_native"))
    exe = build_native(cc, lld, "umtx_native",
                       [os.path.join(IMAGES, x) for x in
                        ("native_crt.S", "fork_child.S", "umtx_native.c")], objdir)
    os.replace(exe, os.path.join(dest, "umtx_native"))
    exe = build_native(cc, lld, "start_syscalls_native",
                       [os.path.join(IMAGES, "native_crt.S"),
                        os.path.join(IMAGES, "start_syscalls_native.c")], objdir)
    os.replace(exe, os.path.join(dest, "start_syscalls_native"))
    exe = build_native(cc, lld, "sysctl_sony_native",
                       [os.path.join(IMAGES, "native_crt.S"),
                        os.path.join(IMAGES, "sysctl_sony_native.c")], objdir)
    os.replace(exe, os.path.join(dest, "sysctl_sony_native"))
    exe = build_native(cc, lld, "mmap_bits_native",
                       [os.path.join(IMAGES, "native_crt.S"),
                        os.path.join(IMAGES, "mmap_bits_native.c")], objdir)
    os.replace(exe, os.path.join(dest, "mmap_bits_native"))
    exe = build_native(cc, lld, "mname_native",
                       [os.path.join(IMAGES, "native_crt.S"),
                        os.path.join(IMAGES, "mname_native.c")], objdir)
    os.replace(exe, os.path.join(dest, "mname_native"))
    exe = build_native(cc, lld, "authinfo_native",
                       [os.path.join(IMAGES, "native_crt.S"),
                        os.path.join(IMAGES, "authinfo_native.c")], objdir)
    os.replace(exe, os.path.join(dest, "authinfo_native"))
    for name in ("dmem_native", "dmem_driver", "ipmi_native", "jail_priv_native", "file_allocate_native",
                 "freebsd_cleanup", "freebsd_signal", "freebsd_state_driver", "process_signal_native", "thread_suspend_debug_native", "fpu_native",
                 "ajm_boot_native", "codec_boot_native", "gc_boot_native", "console_native", "metadbg_native", "av_devices_native", "npdrm_native", "sshot_native", "hmd_native", "icc_native", "devact_native", "rng_native", "audio_native", "audio_sink_native", "sbl_srv_native", "lvd_native", "mkfs_native", "hid_native", "mbus_native", "devctl_native", "cpusets_native", "budget_native", "launch_native", "vnet_native", "netcheck_native", "netcheck_lifetime_native"):
        exe = build_native(cc, lld, name, [os.path.join(IMAGES, "native_crt.S"),
                                         os.path.join(IMAGES, name + ".c")], objdir)
        os.replace(exe, os.path.join(dest, name))
    # op-s98.14: the native side of the 16 KiB boundaries check.
    exe = build_native(cc, lld, "boundaries_native", [os.path.join(IMAGES, "native_crt.S"),
                                                      os.path.join(IMAGES, "boundaries_native.c")],
                       objdir)
    os.replace(exe, os.path.join(dest, "boundaries_native"))
    exe = build_native(cc, lld, "rlimit_native", [os.path.join(IMAGES, "native_crt.S"),
                                                  os.path.join(IMAGES, "rlimit_native.c")],
                       objdir)
    os.replace(exe, os.path.join(dest, "rlimit_native"))
    exe = build_native(cc, lld, "exec_errno_native", [os.path.join(IMAGES, "native_crt.S"),
                                                     os.path.join(IMAGES, "exec_errno_native.c")],
                       objdir)
    os.replace(exe, os.path.join(dest, "exec_errno_native"))
    static_execs = build_static_exec(cc, lld, objdir)
    fixtures = (static_execs + build_static_tls_bad(static_execs[0], objdir)
                + build_native_collisions(cc, lld, objdir))
    for exe in fixtures:
        os.replace(exe, os.path.join(dest, os.path.basename(exe)))
    shutil.copy2(os.path.join(HERE, "parallel.sh"), os.path.join(dest, "parallel.sh"))
    shutil.copy2(os.path.join(HERE, "regmgr_guest.sh"), os.path.join(dest, "regmgr_guest.sh"))
    shutil.copy2(os.path.join(HERE, "devctl_guest.sh"), os.path.join(dest, "devctl_guest.sh"))
    shutil.copy2(os.path.join(HERE, "metadbg_guest.sh"), os.path.join(dest, "metadbg_guest.sh"))
    shutil.copy2(os.path.join(HERE, "hid_guest.sh"), os.path.join(dest, "hid_guest.sh"))
    shutil.copy2(os.path.join(HERE, "hid_state_guest.sh"), os.path.join(dest, "hid_state_guest.sh"))
    shutil.copy2(build_hid_state_module(cc, lld, objdir), os.path.join(dest, "hid_state_test.ko"))
    shutil.copy2(os.path.join(HERE, "mbus_guest.sh"), os.path.join(dest, "mbus_guest.sh"))
    shutil.copy2(build_hid_state_module(cc, lld, objdir, name="mbus_state_test"),
                 os.path.join(dest, "mbus_state_test.ko"))
    shutil.copy2(os.path.join(HERE, "av_devices_guest.sh"), os.path.join(dest, "av_devices_guest.sh"))
    shutil.copy2(os.path.join(HERE, "vnet_guest.sh"), os.path.join(dest, "vnet_guest.sh"))
    shutil.copy2(os.path.join(HERE, "lvd_guest.sh"), os.path.join(dest, "lvd_guest.sh"))
    shutil.copy2(os.path.join(HERE, "mkfs_guest.sh"), os.path.join(dest, "mkfs_guest.sh"))
    shutil.copy2(os.path.join(HERE, "nmount_guest.sh"), os.path.join(dest, "nmount_guest.sh"))
    shutil.copy2(os.path.join(HERE, "app_sandbox_guest.sh"), os.path.join(dest, "app_sandbox_guest.sh"))
    shutil.copy2(os.path.join(HERE, "trophy_substitute_guest.sh"), os.path.join(dest, "trophy_substitute_guest.sh"))
    shutil.copy2(os.path.join(HERE, "nmount_views.csv"), os.path.join(dest, "nmount_views.csv"))
    shutil.copy2(os.path.join(HERE, "jail_tree_guest.sh"), os.path.join(dest, "jail_tree_guest.sh"))

    # Hardening: invalid entry is now refused in structural preflight, before changing VM.
    data = bytearray(open(os.path.join(dest, "syscalls"), "rb").read())
    struct.pack_into("<Q", data, 0x18, 0)
    open(os.path.join(dest, "badentry"), "wb").write(data)
    os.chmod(os.path.join(dest, "badentry"), 0o755)

    manifest["dynlib"] = build_dynlib(a.orbsdk, a.out, dest, objdir)
    # The gate boots with a synthetic trophy replacement, overriding the real
    # module staged above. Keep this last: mountroot caches this exact vnode.
    # Dev images use --vmlib-only and retain the real module instead.
    build_sandbox_dynamic(a.orbsdk, dest, objdir)
    build_hostile(dest)
    manifest["self"] = build_self_fixtures(dest)

    # The ustack() symboliser (S20) goes along, next to the images it is for.
    shutil.copy2(os.path.join(REPO, "tools", "diagnostics", "sce-ustack"), os.path.join(dest, "sce-ustack"))

    with open(os.path.join(a.out, "payloads.json"), "w") as f:
        json.dump(manifest, f, indent=2, sort_keys=True)
    print(json.dumps(manifest, indent=2, sort_keys=True))
    print(f"extra: {os.path.join(a.out, 'extra')}")


if __name__ == "__main__":
    main()
