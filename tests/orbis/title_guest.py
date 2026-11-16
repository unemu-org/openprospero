"""The T1 title check (op-gf6.31): the host app eboot.bin runs each experiment of EXPERIMENTS in
the jail, one process per experiment; imported by run.py.

The demo of docs/research/s98-17-eboot-blockers.md section 21 ("VM run 16") as a gate check. The
host app (tests/experiments/host, title TMPS10054) and the decrypted 11.00 firmware modules are
Sony or SDK binaries: they never enter the repository (ADR-000). They come from the environment
and are staged into the image through IMAGE_EXTRA:

  OP_PS4_FW      the decrypted firmware root, with system/common/lib and system/priv/lib
                 (e.g. ~/src/orbkit-dev/obj/ps4fw-11.00/11.00)
  OP_TITLE_APP   a built host app's pkg-stage directory (eboot.bin, sce_module/); or else
  ORBIS_KIT_DIR  build the host app from this checkout (tests/experiments/host/README.md)

An input that is not set makes the check a visible SKIP; an input that is set but unusable is an
error. OP_TITLE_REQUIRED=1 turns the SKIP into an error (chapter 12).

In the image the firmware waits under /root/title/system; the test /system of build.py (the
libkernel double and bootdep) has the same paths, so the step swaps the two directories for the
run and swaps them back on every exit path. The title steps are the last of the traversal.

hello601 is the gate's demo and keeps its check names and artifact directory. Every other
experiment (op-gf6.2: a Sony library other than libkernel) is compared with its
tests/experiments/<name>.app.expected; while that console record does not exist, its log check is
a SKIP ("console record missing") and the VM's log is still kept in the run's artifacts.
regmgr_library and s22_ipmi use assertions of the policy and retail facts below.
The six T4 memory probes use their .expected retail records and the strict S8
oracle in t4_memory_guest.py, with every known divergence printed and retained.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tomllib
import t4_memory_guest

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
EXPERIMENT = "hello601"
# Run in this order, each in its own process; hello601 first, as before.
EXPERIMENTS = (EXPERIMENT, "t1_sonylib", "t1_mxcsr", "regmgr_library", "s22_ipmi",
               "t3_auth607_order", "t3_dce_port_owner") + t4_memory_guest.EXPERIMENTS


def expected_path(experiment):
    suffix = ".expected" if experiment in t4_memory_guest.EXPERIMENTS else ".app.expected"
    return os.path.join("tests", "experiments", experiment + suffix)


def run_check(experiment):
    return f"T1 title: eboot.bin runs {experiment} in the jail 'sony' and idles until stopped"


def log_check(experiment):
    if experiment in t4_memory_guest.EXPERIMENTS:
        return f"T4 memory: {experiment} matches retail with named masks and known divergences"
    if experiment == "t3_auth607_order":
        return "T3 auth607: every title path follows namespace then type then refusal"
    if experiment == "t3_dce_port_owner":
        return "T3 DCE: title opens port zero on its own descriptor"
    if experiment == "t2_np_startup":
        return "NP title calibration: complete bounded main-entry/before/after phases"
    if experiment == "regmgr_library":
        return "T3 registry: original libSceRegMgr matches immutable initials and volatile currents"
    if experiment == "s22_ipmi":
        return "T3 IPMI: original libkernel getter returns retail userData 0x22552255"
    return f"T1 title: /data/opexp.log equals {expected_path(experiment)}"


def end_line(experiment):
    return f"<118>run.end {experiment}"


EXPECTED = expected_path(EXPERIMENT)
FIRMWARE_EXPECTED = "tests/experiments/t2_shellcore_libs.expected"
FIRMWARE_CHECK = "T3 firmware: staged module listing matches t2_shellcore_libs"
STAGED = ("app0", "data", "root/title")  # what stage() owns under IMAGE_EXTRA

RUN_CHECK = run_check(EXPERIMENT)
LOG_CHECK = log_check(EXPERIMENT)
MISSING = "console record missing"
DONE = "<118>ps4-abi: host: done; close the title with the PS button"
END = end_line(EXPERIMENT)
# The host's resolver notes (tests/experiments/host/ps4abi_host.c), the only lines allowed
# besides the expected ones. They carry addresses and handles of this run.
DIAGNOSTIC = re.compile(r"^<118>ps4-abi: (?:sceKernelDebugOutText is 0x[0-9a-fA-F]+, linked symbol"
                        r"|\w+ is 0x[0-9a-fA-F]+, handle -?\d+, asked by name)$")
# The stamp's commit field: <ps4abi HEAD>+op<openprospero HEAD>, each with an optional -dirty
# (tests/experiments/host/README.md). Its value depends on the build, not on the kernel.
COMMIT = r"[0-9a-f]{7,40}(?:-dirty)?\+op[0-9a-f]{7,40}(?:-dirty)?"
WAIT_S = 300  # bound for the app to reach the done line (TCG); run 16 needed well under a minute


def _link_tree(src, dst, *, copy_inputs=False):
    """Hard links (copies across file systems): each gate run has its own IMAGE_EXTRA, and the
    firmware is about 530 MB."""
    for root, _, files in os.walk(src):
        target = Path(dst, os.path.relpath(root, src))
        target.mkdir(parents=True, exist_ok=True)
        for name in files:
            if copy_inputs:
                shutil.copy2(os.path.join(root, name), target / name)
                continue
            try:
                os.link(os.path.join(root, name), target / name)
            except OSError:
                shutil.copy2(os.path.join(root, name), target / name)


def build_app(out, env, ps4abi):
    """Build the host app from this checkout as tests/experiments/host/README.md does, in
    <out>/title-host (CMake refuses a build directory in the repository). Returns pkg-stage."""
    obj = Path(out, "title-host")
    env = dict(env, PS4ABI_CONSOLE_RUN=ps4abi)
    env.setdefault("ORBIS_COMPAT_DIR", os.path.expanduser("~/src/orbis-ports/orbis-compat"))
    env.setdefault("OO_PS4_TOOLCHAIN", os.path.expanduser("~/.local/opt/openorbis"))
    calibration = env.get("OP_NP_STARTUP_TITLE") == "1"
    source = "np-startup" if calibration else "host"
    script = ('set -e; . "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh";'
              ' cmake -S "$1" -B "$2" -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN"'
              ' -DPS4ABI_CONSOLE_RUN="$PS4ABI_CONSOLE_RUN"'
              + ('' if calibration else ' -DREGMGR_POLICY_GUEST=ON') + ';'
              ' cmake --build "$2"')
    with open(os.path.join(out, "title-build.log"), "w") as log:
        rc = subprocess.run(["bash", "-c", script, "bash",
                             os.path.join(REPO, "tests", "experiments", source), str(obj)],
                            env=env, stdout=log, stderr=subprocess.STDOUT,
                            stdin=subprocess.DEVNULL).returncode
    if rc != 0:
        raise SystemExit(f"run.py: host app build failed ({rc}); see {out}/title-build.log")
    return obj / "pkg-stage"


def stage(out, env, ps4abi, *, copy_inputs=False):
    """Stage the title's inputs into <out>/extra, or say why not. Returns the record that run.py
    keeps in <out>/title.json, so the run phase (--no-build) plans the same commands.
    copy_inputs isolates writable private staging from the original input files."""
    extra = Path(out, "extra")
    for sub in STAGED:
        shutil.rmtree(extra / sub, ignore_errors=True)
    fw = env.get("OP_PS4_FW")
    if not fw:
        return {"staged": False, "reason": "OP_PS4_FW is not set"}
    system = Path(fw).expanduser() / "system"
    for need in ("common/lib/libkernel.sprx", "priv/lib"):
        if not (system / need).exists():
            raise SystemExit(f"run.py: OP_PS4_FW={fw}: no system/{need}")
    if env.get("OP_TITLE_APP"):
        app, source = Path(env["OP_TITLE_APP"]).expanduser(), "OP_TITLE_APP"
    elif env.get("ORBIS_KIT_DIR"):
        app, source = build_app(out, env, ps4abi), "built with ORBIS_KIT_DIR"
    else:
        return {"staged": False, "reason": "neither OP_TITLE_APP nor ORBIS_KIT_DIR is set"}
    if not (app / "eboot.bin").is_file() or not (app / "sce_module").is_dir():
        raise SystemExit(f"run.py: {app}: no eboot.bin and sce_module/ (a host app pkg-stage)")
    calibration = (app / "np-startup.json").is_file()
    if env.get("OP_NP_STARTUP_TITLE") == "1" and not calibration:
        raise SystemExit("run.py: NP startup title requested but np-startup.json is missing")
    if calibration:
        import np_startup_guest
        try:
            np_startup_guest.validate(app)
        except (OSError, ValueError) as e:
            raise SystemExit(f"run.py: NP startup title manifest/image mismatch: {e}") from e
    # The whole common/lib and priv/lib: which modules a title loads grows with every service
    # that comes up, and a list derived from one run would change the environment silently.
    for sub in ("common/lib", "priv/lib"):
        _link_tree(system / sub, extra / "root/title/system" / sub, copy_inputs=copy_inputs)
    # Preserve a contrary input too: otherwise the absent vsh directory in
    # the retail record would pass simply because staging discarded it.
    if (system / "vsh/sce_module").exists():
        _link_tree(system / "vsh/sce_module", extra / "root/title/system/vsh/sce_module",
                   copy_inputs=copy_inputs)
    (extra / "app0").mkdir(parents=True)
    _link_tree(app / "sce_module", extra / "app0/sce_module", copy_inputs=copy_inputs)
    shutil.copy2(app / "eboot.bin", extra / "app0/eboot.bin")
    (extra / "app0/eboot.bin").chmod(0o755)  # mkimage.sh keeps the x bit; the kit leaves it 0644
    (extra / "data").mkdir(parents=True)
    (extra / "data/opexp.cfg").write_text(("t2_np_startup" if calibration else EXPERIMENT) + "\n")
    result = {"staged": True, "firmware": str(system.parent), "app": str(app), "source": source}
    if calibration:
        shutil.copy2(app / "np-startup.json", extra / "app0/np-startup.json")
        result["calibration"] = "t2_np_startup"
    return result


# One step in a subshell whose EXIT trap stops the app and DTrace and restores the test /system,
# whatever fails. Every wait is bounded. The failure trace (every orbis return with an errno,
# ENOSYS included) and the app's kernel lines are artifacts, not pass conditions.
COMMAND = r'''(
set -u
P= D=
restore() {
    [ -z "$P" ] || { kill -KILL "$P" 2>/dev/null; wait "$P" 2>/dev/null; }
    [ -z "$D" ] || { kill "$D" 2>/dev/null; wait "$D" 2>/dev/null; }
    TITLE_RESTORE
}
trap restore EXIT
TITLE_SETUP
TITLE_LIBS
[ -f /system/common/lib/libkernel.sprx ] || exit 1
rm -f /data/opexp.log /tmp/title-dt.txt /tmp/title-eboot.out
printf '%s\n' 'EXPERIMENT' > /data/opexp.cfg
dtrace -q -o /tmp/title-dt.txt -n 'BEGIN { printf("TITLE-DT-READY\n"); }' \
    -n 'syscall:orbis::return /execname == "eboot.bin" && errno != 0/ { printf("%s = %d errno %d\n", probefunc, (int)arg0, errno); }' \
    2>/tmp/title-dt.err & D=$!
i=0; until grep -q TITLE-DT-READY /tmp/title-dt.txt 2>/dev/null || [ $i -ge 60 ]; do sleep 1; i=$((i+1)); done
echo title-dtrace-waited=$i
cd /app0
JEXEC /app0/eboot.bin > /tmp/title-eboot.out 2>&1 & P=$!
w=0; ok=0
while [ $w -lt WAIT ]; do
    if grep -qxF 'END' /data/opexp.log 2>/dev/null && grep -qxF 'DONE' /data/opexp.log; then
        ok=1; break
    fi
    kill -0 $P 2>/dev/null || break
    sleep 1; w=$((w+1))
done
echo title-waited=$w; echo title-done=$ok
sleep 2
if kill -0 $P 2>/dev/null; then echo title-alive=1; else echo title-alive=0; fi
kill -TERM $P 2>/dev/null; w=0
while kill -0 $P 2>/dev/null && [ $w -lt 50 ]; do sleep 0.1; w=$((w+1)); done
kill -KILL $P 2>/dev/null; wait $P; echo title-status=$?; P=
echo title-left=$(pgrep -x eboot.bin | wc -l | tr -d ' ')
kill $D; wait $D; D=
sed 's/^/title-log: /' /data/opexp.log
grep -v -e TITLE-DT-READY -e '^$' /tmp/title-dt.txt | sed 's/^/title-dt: /'
dmesg | grep -E '\(eboot\.bin\)|^\[[0-9]+ eboot\.bin\]' | sed 's/^/title-klog: /'
sed 's/^/title-out: /' /tmp/title-eboot.out
)'''


def command(jexec, experiment=EXPERIMENT, system_ready=False):
    """The step for one experiment: it writes /data/opexp.cfg itself, so the experiments of one
    traversal share the staged image and differ only in their command."""
    setup = ('echo title-swap-rc=0' if system_ready else
             'mv /system /root/title/test-system && mv /root/title/system /system; echo title-swap-rc=$?')
    restore = ('echo title-restore-rc=0' if system_ready else
               'if [ -d /root/title/test-system ]; then\n'
               '        { [ ! -e /system ] || mv /system /root/title/system; } &&\n'
               '            mv /root/title/test-system /system; echo title-restore-rc=$?\n    fi')
    storage = ('sh /root/orbis/regmgr_guest.sh library && ' if experiment == 'regmgr_library' else '')
    return storage + (COMMAND.replace("TITLE_SETUP", setup).replace("TITLE_RESTORE", restore)
            .replace("TITLE_LIBS", firmware_command() if experiment == EXPERIMENT else ":")
            .replace("JEXEC", jexec.replace('"$PWD"', "/app0"))
            .replace("WAIT", str(WAIT_S)).replace("'EXPERIMENT'", f"'{experiment}'")
            .replace("'END'", f"'{end_line(experiment)}'").replace("'DONE'", f"'{DONE}'"))


def firmware_command():
    """Read names and directory entry counts in the already staged /system.

    The console's getdirentries counts include '.' and '..'. Keep the paths
    in the original record as the oracle; never read module contents.
    """
    expected = Path(REPO, FIRMWARE_EXPECTED).read_text().splitlines()
    commands, dirs = [], set()
    for line in expected:
        if line.startswith("open "):
            dirs.add(line.split()[1])
        elif " entries " in line:
            dirs.add(line.split()[0])
        elif line.endswith(" errno 2"):
            path = line.split()[0]
            commands.append(f"if [ -e '{path}' ] || [ -L '{path}' ]; then "
                            f"echo 'title-libs: {path} exists'; else echo 'title-libs: {line}'; fi")
    for directory in sorted(dirs):
        commands.append(f"if [ -d '{directory}' ]; then\n"
                        f"n=$(find '{directory}' -mindepth 1 -maxdepth 1 | wc -l)\n"
                        f"echo \"title-libs: {directory} entries $((n + 2))\"\n"
                        f"find '{directory}' -mindepth 1 -maxdepth 1 | LC_ALL=C sort | "
                        "while IFS= read -r path; do\n"
                        'case "${path##*/}" in *PlayGo*|*Perf*|*AppChecker*|*Twitch*) '
                        'printf "title-libs: %s\\n" "$path";; esac\ndone\n'
                        f"else echo 'title-libs: open {directory} errno 2'; fi")
    return "\n".join(commands)


def firmware_problems(listing):
    expected = Path(REPO, FIRMWARE_EXPECTED).read_text().splitlines()
    return [] if sorted(listing) == sorted(expected) else [
        f"got {sorted(listing)!r}, want {sorted(expected)!r}"]


def lines(out, tag):
    head = f"title-{tag}: "
    return [x[len(head):] for x in out.splitlines() if x.startswith(head)]


def log_problems(log, expected, experiment=EXPERIMENT):
    """Compare /data/opexp.log with the .app.expected text. Returns (problems, commit).

    The done line must occur once, at the end: the current host writes it just before the file's
    final run.end (host_main.c, ps4abi_host_finish), older builds after it, so it may be the last
    line or the one before a final run.end. The resolver notes (DIAGNOSTIC) may stand anywhere.
    All other lines must be the expected ones, in order, none missing and none extra; {commit}
    matches the stamp's commit field (COMMIT)."""
    problems, commit = [], None
    end = end_line(experiment)
    if log.count(DONE) != 1 or DONE not in log[-2:] or (log[-1] != DONE and log[-1] != end):
        problems.append(f"{DONE!r} is not once at the end (last line, or before a final run.end)")
    body = [x for x in log if x != DONE and not DIAGNOSTIC.match(x)]
    want = expected.splitlines()
    for n, (got, line) in enumerate(zip(body, want), 1):
        if "{commit}" in line:
            pattern = re.escape(line).replace(re.escape("{commit}"), f"({COMMIT})")
            m = re.fullmatch(pattern, got)
            if m:
                commit = m.group(1)
                continue
        elif got == line:
            continue
        problems.append(f"line {n}: got {got!r}, want {line!r}")
    if len(body) < len(want):
        problems.append(f"missing: {want[len(body):]}")
    if len(body) > len(want):
        problems.append(f"unexpected: {body[len(want):]}")
    return problems, commit


def retail_title_problems(log, experiment):
    """Measured title rows, with fd numbers and namespace content kept local.

    Deliberately no DCE handle assertion: retail returned an opaque 0xa5a5.
    The complete raw guest log is retained as the sandbox visibility report.
    """
    problems = []
    for marker in (f"<118>run.begin {experiment}", end_line(experiment), DONE):
        if log.count(marker) != 1:
            problems.append(f"missing or duplicate {marker}")
    if DONE not in log[-2:]:
        problems.append("incomplete title run")

    def one(pattern):
        matches = [m for line in log if (m := re.fullmatch(pattern, line))]
        if len(matches) != 1:
            problems.append(f"missing or duplicate row: {pattern}")
            return None
        return matches[0]

    if experiment == "t3_auth607_order":
        if sum(line.startswith("<118>sce.auth607 607 ") for line in log) != 6:
            problems.append("expected exactly six 607 rows")
        paths = (("/app0/eboot.bin", 1), ("/app0/sce_sys/param.sfo", None),
                 ("/app0", 22), ("/dev/null", 22),
                 ("/system/common/lib/libkernel.sprx", None), ("/nonexistent", 2))
        for path, fixed in paths:
            p = re.escape(path)
            lookup = one(rf"<118>sce.auth607 lookup {p} open-readonly rc (-?\d+) errno (\d+)")
            if lookup is None:
                continue
            fd, err = map(int, lookup.groups())
            if fd >= 0:
                if err or fixed == 2:
                    problems.append(f"unexpected lookup success: {path}")
                one(rf"<118>sce.auth607 lookup {p} close rc 0 errno 0")
                expected = fixed if fixed is not None else 1
            else:
                if err != 2 or fixed not in (None, 2):
                    problems.append(f"unexpected lookup failure: {path}")
                expected = 2
            one(rf"<118>sce.auth607 607 {p} rc -1 errno {expected} raw {hex(expected)} "
                r"carry 1 output-changed 0 changed-bytes 0 guards-ok 1")
    elif experiment == "t3_dce_port_owner":
        for descriptor in ("first", "second"):
            one(rf"<118>sce.dceowner open {descriptor} rc \d+ errno 0")
        one(r"<118>sce.dceowner step1 port-open rc 0 errno 0 raw 0x0 carry 0 "
            r"output-handle 0x[0-9a-f]+ subcmd 0 pad 0 handle 0x0 a 0x0 b 0x0 c-is-output 1 d 0x0")
        for kind in ("request", "output"):
            one(rf"<118>sce.dceowner {kind} guards before " +
                " ".join(["a5a5a5a5a5a5a5a5"] * 2) + " after " +
                " ".join(["a5a5a5a5a5a5a5a5"] * 2))
        one(r"<118>sce.dceowner close first rc 0 errno 0; close second rc 0 errno 0")
    else:
        raise ValueError(experiment)
    return problems


def check_title(r, title, rc_of, jexec, experiments=EXPERIMENTS):
    if title and title.get("calibration") == "t2_np_startup":
        experiments = ("t2_np_startup",)
    for experiment in experiments:
        check_experiment(r, title, rc_of, jexec, experiment)


def check_experiment(r, title, rc_of, jexec, experiment):
    if not title or not title.get("staged"):
        r.skip(run_check(experiment), (title or {}).get("reason", "inputs not staged"))
        r.skip(log_check(experiment), (title or {}).get("reason", "inputs not staged"))
        if experiment == EXPERIMENT:
            r.skip(FIRMWARE_CHECK, (title or {}).get("reason", "inputs not staged"))
        return
    o = r.sh(command(jexec, experiment), WAIT_S + 300)
    v = rc_of(o)
    r.check(run_check(experiment), v.get("title-swap-rc") == 0 and v.get("title-done") == 1
            and v.get("title-alive") == 1 and v.get("title-left") == 0
            and v.get("title-restore-rc") == 0, o)
    log = lines(o, "log")
    expected = Path(REPO, expected_path(experiment))
    commit = None
    memory = None
    if experiment == "t2_np_startup":
        import np_startup_guest
        try:
            summary = np_startup_guest.extract_summary(log)
            valid = np_startup_guest.completed(log)
        except ValueError:
            summary, valid = [], False
        r.check(log_check(experiment), valid, "\n".join(summary))
    elif experiment == "regmgr_library":
        # This is a test of OpenProspero's policy, not a console-output fixture.
        with open(os.path.join(REPO, "runtime/policies/regmgr.toml"), "rb") as policy_file:
            calls = 2 * sum(key.get("slots", 1) for key in tomllib.load(policy_file)["key"])
        summary = f"<118>sce.regpolicy_summary completed {calls} edges 8 overlay 7 users 2 failures 0 ok 1"
        r.check(log_check(experiment), log.count(summary) == 1 and
                log.count("<118>run.begin regmgr_library") == 1 and
                log.count(end_line(experiment)) == 1 and log.count(DONE) == 1 and DONE in log[-2:] and
                not any("regpolicy_failure" in line for line in log), "\n".join(log))
    elif experiment == "s22_ipmi":
        # S22 has variable addresses, timings and KIDs. Assert the measured stub
        # result, not a literal comparison with its normalized console log.
        required = ("<118>run.begin s22_ipmi",
                    "<118>run.call ipmi.getter.00000003 ipmimgr_call",
                    "<118>sce.s22 raw getter userData 0x22552255",
                    "<118>sce.s22 stub getter rc 0 errno 0 result 0x0 userData 0x22552255",
                    "<118>sce.s22 subcase.end s22_ipmi complete 1; worker joined",
                    end_line(experiment), DONE)
        r.check(log_check(experiment), all(log.count(line) == 1 for line in required)
                and DONE in log[-2:] and not any("INCOMPLETE" in line or "guards 0" in line
                                                for line in log), "\n".join(log))
    elif experiment in ("t3_auth607_order", "t3_dce_port_owner"):
        problems = retail_title_problems(log, experiment)
        r.check(log_check(experiment), not problems, "; ".join(problems))
    elif experiment in t4_memory_guest.EXPERIMENTS:
        memory = t4_memory_guest.compare(log, expected.read_text(), experiment)
        commit = memory.commit
        r.check(log_check(experiment), not memory.problems, "; ".join(memory.problems))
        print(f"INFO  T4 {experiment}: masks {', '.join(sorted(memory.masks)) or 'none'}")
        for divergence in memory.divergences:
            print(f"INFO  T4 {experiment}: {divergence}")
    elif expected.is_file():
        problems, commit = log_problems(log, expected.read_text(), experiment)
        r.check(log_check(experiment), not problems, "; ".join(problems))
    else:
        # The plan is the same either way: only the verdict waits for the console's record.
        r.skip(log_check(experiment), MISSING)
    if experiment == EXPERIMENT:
        problems = firmware_problems(lines(o, "libs"))
        r.check(FIRMWARE_CHECK, not problems, "; ".join(problems))
    out = getattr(r, "out", None)
    if out:
        d = Path(out, "runs", "title" if experiment == EXPERIMENT else f"title-{experiment}")
        d.mkdir(parents=True, exist_ok=True)
        (d / "opexp.log").write_text("".join(x + "\n" for x in log))
        (d / "failures.txt").write_text("".join(x + "\n" for x in lines(o, "dt")))
        (d / "klog.txt").write_text("".join(x + "\n" for x in lines(o, "klog")))
        (d / "step.txt").write_text(o)
        if memory is not None:
            (d / "retail-oracle.txt").write_text(
                "masks: " + ", ".join(sorted(memory.masks)) + "\n" +
                "\n".join(memory.divergences + memory.problems) + "\n")
        if experiment == "t2_np_startup":
            (d / "summary.txt").write_text("\n".join(summary) + "\n")
        print(f"INFO  title {experiment}: stamp commit {commit}, {v.get('title-waited')} s to the done line,"
              f" {len(lines(o, 'dt'))} failed orbis calls traced ({d})")
