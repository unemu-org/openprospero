#!/usr/bin/env python3
"""Write compile_commands.json at the checkout root for clangd (Zed, VS Code, Emacs, ...).

Stdlib only. Usage, from any directory, after a build (tools/check.sh or tools/build/build.sh):

    python3 tools/dev/compile_commands.py [--log BUILD_LOG ...] [--root CHECKOUT] [--print]

The checkout is the one this script lives in (or --root), so it works in worktrees too. Every C/C++ source
in the repository gets the flags of the build that really compiles it:

  kernel/sys/**            buildkernel (LOCAL_MODULES): the newest compile line of each module
                           source in $MAKEOBJDIRPREFIX/check/*/build.log (or --log), rewritten to
                           this checkout and its module obj dir
  tests/orbis/images       tests/orbis/build.py IMAGE_CFLAGS (imported, not copied)
  tests/orbis/dynlib       tests/orbis/build.py build_dynlib() flags (orbsdk toolchain)
  tests/experiments/*.c    tests/orbis/build.py PAYLOAD_CFLAGS + the ps4-abi payload runtime
  tests/experiments/host   the CMake flags.make of a configured exp-host build directory
  tests/orbis/host/*.h     the host harnesses of tests/orbis/test_*.py (host clang)
  tests/cpu, graphics/*/oracle   their run/build scripts

Sources whose build inputs are missing (no build log, no ps4-abi checkout, ...) are skipped and
listed. Rust under graphics/ belongs to rust-analyzer. Assembly (.S) is not listed.
"""
import argparse
import ast
import glob
import importlib.util
import json
import os
import platform
import re
import shlex
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
ROOT = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
OBJ = os.environ.get("MAKEOBJDIRPREFIX", os.path.expanduser("~/src/orbkit-dev/obj"))
HOME = os.path.expanduser("~")
C_EXT = (".c", ".cc", ".cpp", ".cxx")
LLVM21 = "/opt/homebrew/opt/llvm@21/bin/clang" if platform.system() == "Darwin" else "clang-21"


class Db:
    def __init__(self):
        self.entries = {}   # absolute file -> entry
        self.skipped = []   # (path or group, reason)
        self.groups = {}    # group -> count

    def add(self, group, path, args, directory=None):
        path, directory = os.path.abspath(path), directory or ROOT
        if path in self.entries:
            return
        self.entries[path] = {"directory": directory, "file": path,
                              "arguments": [*args, "-c", path]}
        self.groups[group] = self.groups.get(group, 0) + 1

    def skip(self, what, why):
        self.skipped.append((what, why))


def rel(path):
    return os.path.relpath(path, ROOT)


def first_existing(*paths):
    for p in paths:
        if p and os.path.exists(p):
            return p
    return None


def host_cc():
    return os.environ.get("CC") or shutil.which("clang") or "clang"


def host_sysroot():
    """macOS: clangd needs the SDK spelled out, as the Apple driver adds it implicitly."""
    if platform.system() != "Darwin":
        return []
    try:
        sdk = subprocess.run(["xcrun", "--show-sdk-path"], capture_output=True, text=True,
                             check=True).stdout.strip()
        return ["-isysroot", sdk] if sdk else []
    except (OSError, subprocess.CalledProcessError):
        return []


def sources(*parts, ext=C_EXT):
    d = os.path.join(ROOT, *parts)
    return sorted(os.path.join(d, f) for f in os.listdir(d) if f.endswith(ext)) \
        if os.path.isdir(d) else []


# --- kernel modules --------------------------------------------------------------------------

MOD_RE = re.compile(r"/modules(/\S*?)/kernel/sys/modules/(\w+)(?:=|\s|$)")


def kernel_compile_lines(logs):
    """Yield (args, src, log_root, module) for every module compile line, newest log first."""
    for log in logs:
        try:
            f = open(log, errors="replace")
        except OSError:
            continue
        with f:
            for line in f:
                if "-DKLD_MODULE" not in line or " -c " not in line:
                    continue
                m = MOD_RE.search(line)
                if not m:
                    continue
                try:
                    args = shlex.split(line)
                except ValueError:
                    continue
                srcs = source_operands(args)
                if "-c" not in args or len(srcs) != 1:
                    continue
                yield args, os.path.normpath(srcs[0]), m.group(1), m.group(2)


VALUE_OPTS = ("-o", "-MF", "-MT", "-MQ", "-include", "-imacros", "-x", "-target", "-isystem",
              "-I", "-D", "-U", "-arch", "-Xclang")


def source_operands(args, ext=C_EXT):
    """Indexes are not trusted (bsd.kmod.mk's genoffset.c line puts -c first): every
    positional argument with a C/C++ extension that is not an option's value."""
    return [a for i, a in enumerate(args[1:], 1)
            if a.endswith(ext) and not a.startswith("-") and args[i - 1] not in VALUE_OPTS]


def kernel_args(args, log_root, module):
    """The log's compile line, for this checkout, without dependency/output options."""
    out, skip, srcs = [], False, set(source_operands(args))
    for a in args:
        if skip:
            skip = False
            continue
        if a in ("-o", "-MF", "-MT", "-MQ"):
            skip = True
            continue
        if a in ("-c", "-MD", "-MMD", "-MP") or a in srcs or a.startswith(("-MF", "-MT")):
            continue
        out.append(a.replace(log_root, ROOT))
    objk = next((a[len("-include "):] if a.startswith("-include ") else a
                 for a in out if a.endswith("/opt_global.h")), None)
    objk = os.path.dirname(objk) if objk else None
    moddir = None
    if objk:
        mine = f"{objk}/modules{ROOT}/kernel/sys/modules/{module}"
        theirs = f"{objk}/modules{log_root}/kernel/sys/modules/{module}"
        # A checkout that was never built borrows a sibling's generated headers (same tree).
        moddir = first_existing(mine, theirs)
    if moddir:
        out = ["-I" + moddir if a == "-I." else a for a in out]
    return out, moddir or ROOT


def module_srcs():
    """module -> the .c files in SRCS of kernel/sys/modules/<module>/Makefile."""
    res = {}
    for mk in glob.glob(os.path.join(ROOT, "kernel/sys/modules/*/Makefile")):
        text = re.sub(r"\\\n", " ", open(mk).read())
        res[os.path.basename(os.path.dirname(mk))] = {
            w for m in re.finditer(r"^SRCS\+?=(.*)$", text, re.M) for w in m.group(1).split()
            if w.endswith(".c")}
    return res


def module_dirs():
    """kernel source dir -> module, from the .PATH lines of kernel/sys/modules/*/Makefile."""
    res = {}
    for mk in sorted(glob.glob(os.path.join(ROOT, "kernel/sys/modules/*/Makefile"))):
        mod, here = os.path.basename(os.path.dirname(mk)), os.path.dirname(mk)
        for line in open(mk):
            if line.startswith(".PATH:"):
                for p in line.split()[1:]:
                    res[os.path.normpath(p.replace("${.CURDIR}", here))] = mod
    return res


# Sources that are #included by another translation unit, not compiled: the module that
# includes them and the context it provides before the #include.
INCLUDED = {
    # sys/cddl/dev/systrace/systrace.c via SYSTRACE_ABI_HEADER (orbis_systrace.h).
    "kernel/sys/compat/orbis/orbis_systrace_args.c": (
        "systrace_orbis", [x for h in ("sys/param.h", "sys/systm.h", "sys/proc.h",
                                       "sys/sysent.h", "sys/sysproto.h",
                                       "compat/orbis/orbis_proto.h") for x in ("-include", h)]),
}


def kernel(db, logs):
    if not logs:
        logs = sorted(glob.glob(os.path.join(OBJ, "check", "*", "build.log")),
                      key=os.path.getmtime, reverse=True)[:40]
    wanted = [os.path.join(dp, f) for dp, _, fs in os.walk(os.path.join(ROOT, "kernel"))
              for f in fs if f.endswith(C_EXT)]
    # Newest line per file; this checkout's own lines win over another worktree's (same flags,
    # but its own obj dir).
    own, other, t_own, t_other, used = {}, {}, {}, {}, set()
    mod_srcs = module_srcs()
    for log in logs:
        for args, src, log_root, mod in kernel_compile_lines([log]):
            found_, tmpl = (own, t_own) if log_root == ROOT else (other, t_other)
            # Templates only from the module's own SRCS (not genoffset.c and the like).
            if os.path.basename(src) in mod_srcs.get(mod, ()):
                tmpl.setdefault(mod, (args, log_root, log))
            if src.startswith(log_root + "/"):
                found_.setdefault(ROOT + src[len(log_root):], (args, log_root, mod, log))
        if all(f in own for f in wanted):
            break
    found, template = {**other, **own}, {**t_other, **t_own}
    if not template:
        for f in wanted:
            db.skip(rel(f), "no module compile line in any build log (run tools/check.sh or "
                            "pass --log)")
        return
    dirs = module_dirs()
    for f in sorted(wanted):
        extra = []
        if f in found:
            args, log_root, mod, log = found[f]
        else:
            mod = dirs.get(os.path.dirname(f), "orbis")
            if rel(f) in INCLUDED:
                mod, extra = INCLUDED[rel(f)]
            if mod not in template:
                db.skip(rel(f), f"module {mod} has no compile line in the build logs")
                continue
            args, log_root, log = template[mod]
        a, d = kernel_args(args, log_root, mod)
        db.add(f"kernel ({mod})", f, [*a, *extra], d)
        used.add(log)
    for log in sorted(used):
        print(f"kernel flags from {log}")


# --- tests/orbis (build.py) ------------------------------------------------------------------

def load_build_py():
    spec = importlib.util.spec_from_file_location("op_orbis_build",
                                                  os.path.join(ROOT, "tests/orbis/build.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def guest(db):
    b = load_build_py()
    try:
        cc = os.path.join(b.llvm_bin(), "clang")
    except SystemExit:
        cc = first_existing(LLVM21) or "clang"
    for f in sources("tests/orbis/images"):
        db.add("guest images (build.py IMAGE_CFLAGS)", f, [cc, *b.IMAGE_CFLAGS])

    # build_dynlib(): orbsdk's clang with `common`; unresolved_main.c reads a generated header.
    orbsdk = os.environ.get("ORBSDK", os.path.join(HOME, "src/orbis-ports/orbsdk"))
    dcc = first_existing(os.path.join(orbsdk, "build/bin/llvm/bin/clang")) or cc
    common = ["--target=x86_64-unknown-freebsd11", "-O2", "-ffreestanding",
              "-fno-stack-protector", "-Wall", "-Werror"]
    # Its generated header lives in the newest build.py output (run.py --out, tools/check.sh).
    made = sorted(glob.glob(os.path.join(OBJ, "tests-orbis", "obj", "dynlib",
                                         "unresolved_expected.h")) +
                  glob.glob(os.path.join(OBJ, "check", "*", "orbis", "obj", "dynlib",
                                         "unresolved_expected.h")),
                  key=os.path.getmtime, reverse=True)
    work = os.path.dirname(made[0]) if made else os.path.join(OBJ, "tests-orbis/obj/dynlib")
    for f in sources("tests/orbis/dynlib"):
        extra = ["-I", work] if os.path.basename(f) == "unresolved_main.c" else []
        db.add("dynlib (build.py build_dynlib)", f, [dcc, *common, *extra])

    # Experiments as `ps4-abi run` payloads (build_payload()).
    ps4abi = os.environ.get("PS4ABI_CONSOLE_RUN",
                            os.path.join(HOME, "src/orbis-ports/ps4-abi-console-run"))
    runtime = os.path.join(ps4abi, "abi-core", "runtime")
    exps = sources("tests/experiments")
    if os.path.isfile(os.path.join(runtime, "ps4abi.h")):
        for f in exps:
            name = os.path.splitext(os.path.basename(f))[0]
            db.add("experiments (build.py PAYLOAD_CFLAGS)", f,
                   [cc, *b.PAYLOAD_CFLAGS, "-I", runtime, f'-DPS4ABI_EXPERIMENT="{name}"',
                    '-DPS4ABI_COMMIT="dev"'])
    else:
        db.skip("tests/experiments/*.c", f"no ps4-abi runtime at {runtime} (PS4ABI_CONSOLE_RUN)")


def exp_host(db):
    """tests/experiments/host: flags of a configured CMake build (see its README)."""
    files = sources("tests/experiments/host")
    flags = sorted(glob.glob(os.path.join(OBJ, "exp-host*", "CMakeFiles", "exp_host.dir",
                                          "flags.make")), key=os.path.getmtime, reverse=True)
    if not flags:
        db.skip("tests/experiments/host/*.c", "no configured exp-host build in "
                f"{OBJ}/exp-host* (cmake per tests/experiments/host/README.md)")
        return
    text = open(flags[0]).read()
    cc = re.search(r"^# compile C with (\S+)", text, re.M)
    var = {k: v for k, v in re.findall(r"^(C_DEFINES|C_INCLUDES|C_FLAGS) = (.*)$", text, re.M)}
    args = [cc.group(1) if cc else "clang"]
    for k in ("C_DEFINES", "C_INCLUDES", "C_FLAGS"):
        args += shlex.split(var.get(k, ""))
    other = next((a[2:-len("/tests/experiments/host")] for a in args
                  if a.startswith("-I") and a.endswith("/tests/experiments/host")), None)
    if other:
        args = [a.replace(other, ROOT) for a in args]
    builddir = os.path.dirname(os.path.dirname(os.path.dirname(flags[0])))
    print(f"experiment host flags from {flags[0]}")
    for f in files:
        db.add("experiment host (CMake flags.make)", f, args, builddir)


def host_harness(db):
    """tests/orbis/test_*.py paste a shim, a kernel source without its #include lines and an
    API fragment into one test.c for the host clang. The shims stand alone; for a fragment the
    same shim + source prefix is written to .cache/clangd/op-host/ and force-included."""
    cc, sysroot = host_cc(), host_sysroot()
    host, ksys = os.path.join(ROOT, "tests/orbis/host"), os.path.join(ROOT, "kernel/sys")
    base = [cc, "-x", "c", "-std=c11", "-pthread", "-Wall", "-Wextra", *sysroot, "-I", ksys]
    cache = os.path.join(ROOT, ".cache", "clangd", "op-host")

    def evf_edits():
        """test_evf.py's edits of the shim text (shim.replace / shim += / args = ...)."""
        shim, args = open(os.path.join(host, "ipmi_shim.h")).read(), ""
        tree = ast.parse(open(os.path.join(ROOT, "tests/orbis/test_evf.py")).read())
        for n in ast.walk(tree):
            if isinstance(n, ast.Assign) and len(n.targets) == 1 and \
                    isinstance(n.targets[0], ast.Name):
                v, name = n.value, n.targets[0].id
                if name == "args" and isinstance(v, ast.Constant):
                    args = v.value
                elif name == "shim" and isinstance(v, ast.Call) and \
                        getattr(v.func, "attr", "") == "replace" and \
                        all(isinstance(x, ast.Constant) for x in v.args):
                    shim = shim.replace(*[x.value for x in v.args])
            elif isinstance(n, ast.AugAssign) and getattr(n.target, "id", "") == "shim" and \
                    isinstance(n.value, ast.Constant):
                shim += n.value.value
        return shim + args

    def prefix(name, source, head="", defines=(), shim=None):
        os.makedirs(cache, exist_ok=True)
        text = ((shim or open(os.path.join(host, "ipmi_shim.h")).read()) + head +
                re.sub(r"^#include .*\n", "", open(os.path.join(ksys, source)).read(),
                       flags=re.M))
        path = os.path.join(cache, name)
        with open(path, "w") as f:
            f.write(text)
        return [*defines, "-include", path]

    table = {
        "ipmi_shim.h": lambda: [],
        "sce_image_shim.h": lambda: ["-Wno-macro-redefined"],
        # test_ipmi.py
        "ipmi_api.h": lambda: prefix("ipmi_prefix.h", "compat/sce/sce_ipmi.c",
                                     "\n#include <compat/sce/sce_ipmi.h>\n"),
        # test_evf.py, with its edits of the shim read from the test itself.
        "evf_api.h": lambda: prefix("evf_prefix.h", "compat/sce/sce_evf.c",
                                    defines=["-DHOST_EVF_CLOCK"], shim=evf_edits()),
    }
    for f in sources("tests/orbis/host", ext=(".h", ".c")):
        extra = table.get(os.path.basename(f))
        if extra is None:
            db.skip(rel(f), "unknown host harness fragment")
            continue
        db.add("host harness (tests/orbis/test_*.py)", f, [*base, *extra()])


def misc(db):
    # tests/cpu/run_s19.py: against the staged world.
    stage = os.path.join(OBJ, "image", "stage")
    for f in sources("tests/cpu"):
        if os.path.isdir(stage):
            db.add("tests/cpu (run_s19.py)", f,
                   [first_existing(LLVM21) or "clang", "--target=x86_64-unknown-freebsd15",
                    f"--sysroot={stage}"])
        else:
            db.skip(rel(f), f"no staged world at {stage}")

    # graphics/*/oracle/build.sh: host programs against a Mesa checkout.
    mesa = os.environ.get("MESA", os.path.join(HOME, "src/orbis-ports/mesa-ps4"))
    mb = os.path.join(mesa, os.environ.get("MESA_BUILD", "build-orbis"))
    a = os.path.join(mesa, "src/amd/addrlib")
    addr = ["-DHAVE_TSERVER", "-DADDR_FASTCALL=", "-DLITTLEENDIAN_CPU", "-DDEBUG=0",
            "-DADDR_ALLOW_SIMD=0", f"-I{mb}/src/amd/common", f"-I{a}/inc", f"-I{a}/src",
            f"-I{a}/src/core", *[f"-I{a}/src/chip/{c}" for c in
                                 ("r800", "gfx9", "gfx10", "gfx11", "gfx12")],
            f"-I{mesa}/src/amd/common", f"-I{mesa}/include", f"-I{mesa}/src"]
    cc, cxx, sysroot = host_cc(), os.environ.get("CXX") or shutil.which("clang++") or "clang++", \
        host_sysroot()
    oracles = {
        "graphics/drawstate/oracle/mesa_fields.c":
            [cc, "-std=c11", "-Wall", *sysroot, "-I" + os.path.join(ROOT, "graphics/drawstate/oracle"),
             f"-I{mb}/src/amd/common"],
        "graphics/pm4/oracle/mesa_pm4.c":
            [cc, "-std=c11", "-Wall", "-Wno-unused-function", "-Wno-unused-variable", *sysroot,
             f"-I{mesa}/src/amd/common", f"-I{mb}/src/amd/common", f"-I{mesa}/src",
             f"-I{mb}/src", f"-I{mesa}/include"],
        "graphics/tiling/oracle/addrlib_dump.cpp": [cxx, "-std=c++17", "-w", *sysroot, *addr],
        "graphics/surface/oracle/mip_dump.cpp": [cxx, "-std=c++17", "-w", *sysroot, *addr],
    }
    for path, args in oracles.items():
        f = os.path.join(ROOT, path)
        if not os.path.exists(f):
            continue
        if os.path.isdir(mesa):
            db.add("graphics oracles (oracle/build.sh)", f, args)
        else:
            db.skip(path, f"no Mesa checkout at {mesa} (MESA)")


def unclaimed(db):
    skipped = {s for s, _ in db.skipped}
    for dp, dns, fs in os.walk(ROOT):
        dns[:] = [d for d in dns if d not in (".git", "target", ".cache", "node_modules")]
        for f in fs:
            p = os.path.join(dp, f)
            if f.endswith(C_EXT) and p not in db.entries and rel(p) not in skipped \
                    and not (rel(p).startswith("tests/experiments/") and
                             any(s.startswith("tests/experiments") for s in skipped)):
                db.skip(rel(p), "no known build for this file")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--log", action="append", default=[],
                    help="build log(s) with the kernel module compile lines, newest first "
                         "(default: $MAKEOBJDIRPREFIX/check/*/build.log)")
    ap.add_argument("--root", help="checkout to index (default: the one holding this script)")
    ap.add_argument("--print", action="store_true",
                    help="print the JSON instead of writing it (the host harness prefixes in "
                         ".cache/clangd/op-host/ are still written: the JSON refers to them)")
    a = ap.parse_args()
    if a.root:
        global ROOT
        ROOT = os.path.realpath(a.root)

    db = Db()
    kernel(db, a.log)
    guest(db)
    exp_host(db)
    host_harness(db)
    misc(db)
    unclaimed(db)

    data = [db.entries[k] for k in sorted(db.entries)]
    for e in data:  # exactly one input, the entry's own file
        srcs = source_operands(e["arguments"], C_EXT + (".h",))
        assert srcs == [e["file"]], f"{e['file']}: inputs {srcs}"
    if a.print:
        json.dump(data, sys.stdout, indent=1)
        return
    out = os.path.join(ROOT, "compile_commands.json")
    with open(out + ".tmp", "w") as f:
        json.dump(data, f, indent=1)
        f.write("\n")
    os.replace(out + ".tmp", out)
    for g, n in sorted(db.groups.items()):
        print(f"{n:4}  {g}")
    for what, why in db.skipped:
        print(f"skip  {what}: {why}")
    print(f"wrote {out} ({len(data)} entries)")


if __name__ == "__main__":
    main()
