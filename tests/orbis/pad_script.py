"""Authored S24 input only; these masks are not a raw HID report layout."""
import re
import shlex
from decimal import Decimal, InvalidOperation, ROUND_HALF_UP

BUTTONS = dict(cross=0x4000, circle=0x2000, triangle=0x1000, options=0x8, up=0x10, right=0x20,
               down=0x40, left=0x80, ps=0x80000000)
# READ kernel/sys/compat/sce/sce_hid.h:159 and sce_hid.c:197: other bits fail EINVAL.
SUPPORTED_BUTTONS = 0x800060f0
MAX_DURATION_SECONDS = 600


def supported_buttons():
    return ','.join(name for name, mask in BUTTONS.items() if not mask & ~SUPPORTED_BUTTONS)


LOGIN_ATTEMPTS = 3
LOGIN_RETRY_MS = 5000
LOGIN_GATES = {
    'shellui-ready': ('sceLoginMgrServerNotifyShellUIState():0x00000000', ''),
    'recovery-dialog': ('OnFocusActiveSceneChanged [DbRecoveryScene : Scene]',
                        '-> [Parent_Noname : FrameModalScene]'),
    'watch-start': ('SCE_LOGIN_MGR_EVENT_START_EVENT_WATCH', ''),
    'event-watch': ('SCE_LOGIN_MGR_EVENT_WATCH_THREAD_READY', ''),
    'user-panel': ('[UserListPanel.UserListPanelWithDevice] OnGetUserInfoAction()',
                   'CurrentSceneState=UserSelectWithDevice'),
    'controller-activated': ('Event OnControllerActivated', ''),
    'user-focus': ('D/89671:0x', ''),
    'user-selected': ('D/93790 start', ''),
    'account-confirm': ('SceneQ : Loaded[', ' : SenAccountConfirm : SenAccountConfirmScene'),
    'account-ready': ('SetLoginFlgJob : Finish / Cancelled False / Result True', ''),
    'logged-in': ('[LoginMgrImposePlugin] RequestUnload() - loginUserNum : 1', ''),
    'home-focus': ('OnFocusActiveSceneChanged', '-> [ContentAreaScene : ContentAreaScene]'),
}


def parse(text, wait, *, scale=1, max_seconds=MAX_DURATION_SECONDS):
    """Scale absolute launch offsets to milliseconds, then check both budgets.

    Equal deadlines retain order. The default preserves existing amd64 plans.
    """
    try:
        factor = Decimal(str(scale))
    except InvalidOperation:
        raise ValueError('--pad-script-scale must be finite and positive') from None
    if not factor.is_finite() or factor <= 0:
        raise ValueError('--pad-script-scale must be finite and positive')
    if not isinstance(max_seconds, int) or not 1 <= max_seconds <= 86400:
        raise ValueError('--pad-script-max-seconds must be 1..86400')
    if text is None and (factor != 1 or max_seconds != MAX_DURATION_SECONDS):
        raise ValueError('--pad-script-scale/--pad-script-max-seconds requires --pad-script')
    if text is None:
        return []
    fields = text.split(",")
    if not 1 <= len(fields) <= 1024:
        raise ValueError("--pad-script requires 1..1024 steps")
    steps, attached, buttons, previous, previous_raw = [], False, 0, -1, -1
    for field in fields:
        match = re.fullmatch(r"([0-9]+)(?:\.([0-9]{1,3}))?:(attach|detach|press|release)(?::([a-z]+))?", field)
        if not match:
            raise ValueError("--pad-script expects SECONDS:attach/detach or SECONDS:press/release:BUTTON")
        seconds, fraction, action, button = match.groups()
        ms = int(seconds) * 1000 + int((fraction or "").ljust(3, "0"))
        if ms < previous_raw:
            raise ValueError('--pad-script times must be ordered before scaling')
        previous_raw = ms
        # Bound before converting to int, including enormous finite factors.
        if ms and factor > Decimal(max_seconds * 1000) / ms:
            raise ValueError(f'--pad-script duration must be at most {max_seconds} seconds after scaling')
        scaled = ms * factor if ms else Decimal(0)
        ms = int(scaled.to_integral_value(rounding=ROUND_HALF_UP))
        if not previous <= ms < wait * 1000:
            raise ValueError("--pad-script times must be ordered, nonnegative and less than --wait")
        previous = ms
        if action in ("attach", "detach"):
            if button is not None:
                raise ValueError("--pad-script attach/detach takes no button")
            attached, buttons = action == "attach", 0
        else:
            if button in BUTTONS and BUTTONS[button] & ~SUPPORTED_BUTTONS:
                raise ValueError(f'--pad-script button {button} (0x{BUTTONS[button]:x}) is unsupported '
                                 'by this kernel (EINVAL); supported buttons: ' + supported_buttons())
            if button not in BUTTONS or not attached:
                raise ValueError("--pad-script press/release needs an attached pad and a supported button: " +
                                 supported_buttons())
            if action == "press":
                buttons |= BUTTONS[button]
            else:
                buttons &= ~BUTTONS[button]
        steps.append(dict(index=len(steps), scheduled_ms=ms, action=action,
                          button=button, attached=attached, buttons=buttons))
    if buttons:
        raise ValueError("--pad-script must end neutral: release every held button or detach")
    return steps


def login_plan(wait, heartbeat_lost_ms=16000):
    """Finite home-menu3 login; gates are observed 11.00 terminal messages.

    Pulse/release durations describe input sampling, never boot deadlines.
    See tests/orbis/README.md for capture evidence and acceptance limits.
    """
    if wait < 1:
        raise ValueError('--wait must be positive for pad login')
    bootstrap = '0:press:cross,0:release:cross,' * LOGIN_ATTEMPTS
    select = '0:press:cross,0:release:cross,' * LOGIN_ATTEMPTS
    steps = parse('0:attach,' + bootstrap + select +
                  '0:press:left,0:release:left,0:press:cross,0:release:cross', wait)
    steps[0].update(mode='login', budget_ms=wait * 1000, heartbeat_lost_ms=heartbeat_lost_ms)
    for role, start in (('recovery', 1), ('select', 1 + 2 * LOGIN_ATTEMPTS)):
        for index, step in enumerate(steps[start:start + 2 * LOGIN_ATTEMPTS]):
            step.update(role=role, optional=True, attempt=index // 2 + 1)
    for step in steps[1:]:
        step['delay_ms'] = 1000 if (step['action'] == 'release' or step is steps[-2] or
                                  step.get('role') == 'select') else 0
    steps[-4]['gates'] = ['account-confirm', 'account-ready']
    steps[-1]['final_gates'] = ['logged-in', 'home-focus']
    return steps


def guest_script(steps):
    """Executed as a background child with inherited PAD_START/JID/R."""
    lines = ['#!/bin/sh', 'set -u',
             'pad_now() {',
             '    pad_value=$(sysctl -n debug.s24_pad.control) || return 1',
             '    echo "${pad_value##*:}"', '}',
             'pad_step() {',
             '    pad_index=$1; pad_scheduled=$2; pad_attached=$3; pad_buttons=$4',
             '    while :; do',
             '        pad_clock=$(pad_now) || exit 1',
             '        if [ -n "${PAD_DEADLINE:-}" ] && [ "$pad_clock" -ge "$PAD_DEADLINE" ]; then',
             '            echo "pad-login failed: deadline during input $pad_index"; exit 1',
             '        fi',
             '        [ "$pad_clock" -lt "$((PAD_START + pad_scheduled))" ] || break',
             '        sleep 0.05', '    done',
             '    if [ "${pad_selecting:-0}" = 1 ] && [ "$pad_buttons" = 00004000 ]; then',
             '        if ! pad_select_check; then',
             '            echo "pad-step-skipped $pad_index attempt $pad_attempt"; return 0',
             '        fi',
             '    fi',
             '    pad_actual=$((pad_clock - PAD_START))',
             '    pad_rc=0',
             '    sysctl -n "debug.s24_pad.control=$JID:$pad_attached:$pad_buttons" > /dev/null || pad_rc=$?',
             '    echo "pad-step $pad_index scheduled_ms $pad_scheduled actual_ms $pad_actual uptime_ms $pad_clock attached $pad_attached buttons $pad_buttons rc $pad_rc${pad_attempt:+ attempt $pad_attempt}"',
             '    [ "$pad_rc" -eq 0 ] || exit 1', '}',
             'echo "pad-start uptime_ms $PAD_START"']
    login = steps and steps[0].get('mode') == 'login'
    if login:
        return login_guest_script(steps, lines)
    for step in steps:
        lines.append(f'pad_step {step["index"]} {step["scheduled_ms"]} '
                     f'{int(step["attached"])} {step["buttons"]:08x}')
    lines.append('echo pad-script-complete')
    return "\n".join(lines) + "\n"


def login_guest_script(steps, lines):
    """Only the login path: readiness, scoped recovery and user selection."""
    lines += [f'PAD_DEADLINE=$((PAD_START + {steps[0]["budget_ms"]}))',
              f'PAD_HEARTBEAT_LOST_MS={int(steps[0].get("heartbeat_lost_ms", 16000))}',
              'PAD_TERMINAL=${PAD_TERMINAL:-/var/log/orbis-sony-console.log}',
              'pad_line=0; pad_attached=0', 'pad_find() {', '    case $1 in']
    for name, (first, second) in LOGIN_GATES.items():
        lines.append(f'    {name}) pad_first={shlex.quote(first)}; pad_second={shlex.quote(second)} ;;')
    lines += ['    esac', r'''    pad_found=
    if [ -f "$PAD_TERMINAL" ]; then
        pad_found=$(awk -v after="${2:-$pad_line}" -v first="$pad_first" -v second="$pad_second" 'NR > after && index($0, first) && index($0, second) { print NR; exit }' "$PAD_TERMINAL") || { echo 'pad-login failed: cannot read terminal'; exit 1; }
    fi
}
pad_check_budget() {
    pad_clock=$(pad_now) || exit 1
    if [ -n "${pad_ready_line:-}" ] && [ "${pad_watch_started:-0}" = 0 ]; then
        pad_check_heartbeat
    fi
    if [ "$pad_clock" -ge "$PAD_DEADLINE" ]; then
        echo "pad-login failed: deadline waiting for $1 after terminal line $pad_line"
        exit 1
    fi
}
pad_observed() {
    pad_line=$pad_found
    echo "pad-login observed $1 terminal line $pad_line uptime_ms $pad_clock"
}
pad_try_gate() {
    pad_check_budget "$1"
    pad_until=$((pad_clock + $2))
    while :; do
        pad_check_budget "$1"
        if [ "$1" = user-focus ]; then pad_select_check || :; fi
        pad_find "$1"
        if [ -n "$pad_found" ]; then pad_observed "$1"; return 0; fi
        [ "$pad_clock" -lt "$pad_until" ] || return 1
        sleep 0.1
    done
}
pad_gate() {
    echo "pad-login waiting $1 after terminal line $pad_line"
    pad_try_gate "$1" "$((PAD_DEADLINE - PAD_START))" || exit 1
}
pad_recovery_current() {
    # Only this exact recovery-modal transition permits an acknowledgement.
    # A later focus transition revokes permission for another cross pulse.
    awk -v after="$pad_ready_line" 'NR > after && index($0, "OnFocusActiveSceneChanged") { modal = index($0, "[DbRecoveryScene : Scene] -> [Parent_Noname : FrameModalScene]") } END {exit !modal}' "$PAD_TERMINAL"
}
pad_check_heartbeat() {
    # Stop at watch-start even if both messages arrived in one terminal read.
    if awk -v after="$pad_ready_line" -v limit="$PAD_HEARTBEAT_LOST_MS" 'NR > after {
        if (index($0, "SCE_LOGIN_MGR_EVENT_START_EVENT_WATCH")) exit
        marker="No heart beat of Shell UI has been observed for "
        at=index($0, marker)
        if (at) {
            text=substr($0, at+length(marker))
            if (text ~ /^[0-9]+ msec/ && text+0 >= limit) lost=1
        }
    } END {exit !lost}' "$PAD_TERMINAL"; then
        echo 'pad-login ShellUI heartbeat lost: capturing kernel stacks'
        # Resolve only the ShellUI title and ShellCore in this Sony jail.
        pad_pids=$(timeout -k 2 10 ps -axww -o jid= -o pid= -o comm= |
            awk -v j="$JID" '$1==j && $2~/^[0-9]+$/ &&
                ($3=="eboot.bin" || $3=="SceShellCore" || $3=="SceShellCore.elf") {print $2, $3}' |
            head -32 | while read -r pad_pid pad_comm; do
                if [ "$pad_comm" = eboot.bin ]; then
                    timeout -k 2 2 procstat -b "$pad_pid" 2>/dev/null |
                        awk -v p="$pad_pid" '$1==p && $NF ~ /\/NPXS20001\/eboot[.]bin$/ {print p}'
                else
                    echo "$pad_pid"
                fi
            done)
        if [ -n "$pad_pids" ]; then
            (ulimit -f 2048; timeout -k 2 10 procstat -kk $pad_pids) 2>&1
            echo "pad-login heartbeat procstat-rc=$?"
        else
            echo 'pad-login heartbeat: ShellUI/SceShellCore pids unavailable'
        fi
        echo 'pad-login failed: ShellUI heartbeat lost before watch-start'
        exit 1
    fi
}
pad_user_panel() {
    # Activation may precede event-watch; it must belong to this ready epoch.
    pad_controller_line=
    while :; do
        pad_clock=$(pad_now) || exit 1
        if [ -z "$pad_controller_line" ]; then
            pad_find controller-activated "$pad_ready_line"
            pad_controller_line=$pad_found
            if [ -n "$pad_controller_line" ]; then
                echo "pad-login controller activated terminal line $pad_controller_line uptime_ms $pad_clock"
            fi
        fi
        if [ "$pad_clock" -ge "$PAD_DEADLINE" ]; then
            if [ -z "$pad_controller_line" ]; then
                echo 'pad-login failed: controller not activated'
            else
                echo "pad-login failed: deadline waiting for user-panel after terminal line $pad_line"
            fi
            exit 1
        fi
        pad_find user-panel
        if [ -n "$pad_found" ] && [ -n "$pad_controller_line" ]; then
            pad_observed user-panel; return 0
        fi
        sleep 0.1
    done
}
pad_select_check() {
    # Selection acceptance revokes retries, even before account-confirm loads.
    pad_find user-selected "$pad_user_line"
    [ -z "$pad_found" ] || return 1
    pad_scene=$(awk -v after="$pad_ready_line" '
        NR > after && index($0, "OnFocusActiveSceneChanged") {
            scene=$0; sub(/^.* -> /, "", scene)
        } END {print scene}' "$PAD_TERMINAL")
    if [ "$pad_scene" != '[UserSelectScene : UserSelectScene]' ]; then
        echo "pad-login failed: user select focus moved to ${pad_scene:-unknown scene}"
        exit 1
    fi
    return 0
}
pad_wait_selected() {
    pad_check_budget user-selected
    pad_until=$((pad_clock + $1))
    while :; do
        pad_check_budget user-selected
        if ! pad_select_check; then pad_observed user-selected; return 0; fi
        [ "$pad_clock" -lt "$pad_until" ] || return 1
        sleep 0.1
    done
}
pad_bootstrap() {
    while [ "$pad_watch_started" = 0 ]; do
        pad_check_budget watch-start
        pad_find watch-start
        if [ -n "$pad_found" ]; then
            pad_observed watch-start; pad_watch_started=1; break
        fi
        pad_find recovery-dialog
        if [ -n "$pad_found" ]; then pad_observed recovery-dialog; pad_recovery_seen=1; fi
        if [ "$pad_recovery_seen" = 1 ] && pad_recovery_current; then return 0; fi
        sleep 0.1
    done
    return 1
}
trap 'sysctl -n "debug.s24_pad.control=$JID:$pad_attached:00000000" > /dev/null' EXIT
trap 'exit 1' HUP INT TERM
pad_gate shellui-ready
pad_ready_line=$pad_line
pad_watch_started=0; pad_recovery_seen=0''']

    def emit(step):
        lines.extend([f'pad_attempt={step.get("attempt", "")}', 'pad_check_budget input',
                      f'pad_step {step["index"]} "$((pad_clock - PAD_START + {step.get("delay_ms", 0)}))" '
                      f'{int(step["attached"])} {step["buttons"]:08x}'])

    def skip(pair):
        for step in pair:
            lines.append(f'echo pad-step-skipped {step["index"]} attempt {step["attempt"]}')

    emit(steps[0])
    for attempt in range(LOGIN_ATTEMPTS):
        pair = steps[1 + 2 * attempt:3 + 2 * attempt]
        lines.append('if pad_bootstrap; then')
        emit(pair[0]); emit(pair[1])
        lines += [f'    if pad_try_gate watch-start {LOGIN_RETRY_MS}; then pad_watch_started=1; fi']
        if attempt == LOGIN_ATTEMPTS - 1:
            lines += ['    if [ "$pad_watch_started" = 0 ] && pad_recovery_current; then',
                      '        echo "pad-login failed: recovery acknowledgement retries exhausted"; exit 1', '    fi']
        lines.append('else')
        skip(pair)
        lines.append('fi')
    lines += ['[ "$pad_watch_started" = 1 ] || pad_gate watch-start', 'pad_gate event-watch',
              'pad_user_panel', 'pad_user_line=$pad_line', 'pad_gate user-focus',
              'pad_selected=0; pad_selecting=1']
    for attempt in range(LOGIN_ATTEMPTS):
        start = 1 + 2 * LOGIN_ATTEMPTS + 2 * attempt
        pair = steps[start:start + 2]
        lines += ['if [ "$pad_selected" = 0 ] && pad_wait_selected 0; then pad_selected=1; fi',
                  'if [ "$pad_selected" = 0 ]; then']
        emit(pair[0]); emit(pair[1])
        lines += [f'    if pad_wait_selected {LOGIN_RETRY_MS}; then pad_selected=1; fi', 'else']
        skip(pair)
        lines.append('fi')
    lines += ['pad_selecting=0',
              '[ "$pad_selected" = 1 ] || { echo "pad-login failed: user select retries exhausted"; exit 1; }']
    for step in steps[-4:]:
        for gate in step.get('gates', []):
            lines.append('pad_gate ' + gate)
        emit(step)
        for gate in step.get('final_gates', []):
            lines.append('pad_gate ' + gate)
    lines.append('echo pad-script-complete')
    return '\n'.join(lines) + '\n'


def trace_script():
    """Observe only test sysctl producers in the exact Sony prison.

    DTrace timestamp and the KLD's sbinuptime clock need not share an epoch.
    Record the producer's entry on the same t0 clock as the other observers.
    Native kernel FBT args work on amd64 and arm64: entry arg0/1/2 are
    prison/attached/buttons; return arg1 is the result on both hosts.
    """
    return r'''
fbt:orbis:sce_hid_pad_set:entry
/execname == "sysctl" && ((struct prison *)arg0)->pr_id == $2 && s24_pad_seen < 1024/ {
 self->s24_pad_active = 1;
 self->s24_pad_index = s24_pad_seen++;
 self->s24_pad_ms = (timestamp-t0)/1000000;
 self->s24_pad_attached = arg1;
 self->s24_pad_buttons = (uint32_t)arg2;
}
fbt:orbis:sce_hid_pad_set:return /self->s24_pad_active/ {
 printf("pad-script-set index %d trace_ms %d attached %d buttons %08x error %d\n",
     self->s24_pad_index, self->s24_pad_ms, self->s24_pad_attached,
     self->s24_pad_buttons, (int)arg1);
 self->s24_pad_active = 0;
}
'''


def summarize(steps, output, trace):
    """Keep pending/failed steps visible; never infer that a command succeeded."""
    origin = re.search(r"S24-PAD-CLOCK uptime_ms ([0-9]+)", trace)
    start = re.search(r"pad-start uptime_ms ([0-9]+)", output)
    result = dict(clock="KLD sbinuptime milliseconds; DTrace clock correlated only by producer probes",
                  mode='login' if steps and steps[0].get('mode') == 'login' else 'timed',
                  trace_origin_ms=int(origin[1]) if origin else None,
                  session_origin_ms=int(start[1]) if start else None,
                  complete=("pad-script-complete" in output and
                            "pad-script-worker-rc=0" in output), steps=[])
    pattern = (r"^pad-step ([0-9]+) scheduled_ms ([0-9]+) actual_ms ([0-9]+) "
               r"uptime_ms ([0-9]+) attached ([01]) buttons ([0-9a-f]{8}) rc ([0-9]+)(?: attempt [0-9]+)?$")
    journal = list(re.finditer(pattern, output, re.M))
    observed = {int(m[1]): (ordinal, m) for ordinal, m in enumerate(journal)}
    skipped = {int(m[1]) for m in re.finditer(r'^pad-step-skipped ([0-9]+)(?: attempt [0-9]+)?$', output, re.M)}
    producer_pattern = (r"^pad-script-set index ([0-9]+) trace_ms ([0-9]+) "
                        r"attached ([01]) buttons ([0-9a-f]{8}) error ([0-9]+)$")
    producers = {int(m[1]): m for m in re.finditer(producer_pattern, trace, re.M)}
    for step in steps:
        entry = dict(step, status="unobserved")
        record = observed.get(step["index"])
        if record:
            ordinal, m = record
            entry.update(scheduled_ms=int(m[2]), actual_ms=int(m[3]), uptime_ms=int(m[4]), rc=int(m[7]),
                         status="applied" if m[7] == "0" else "failed",
                         trace_ms=None, trace_correlation="unavailable")
            # Login can skip planned slots; timed scripts retain their fixed
            # producer indices, including when a journal line is unavailable.
            producer = producers.get(ordinal if result['mode'] == 'login' else step['index'])
            if producer and (int(producer[3]), int(producer[4], 16)) == (
                    int(step['attached']), step['buttons']):
                entry.update(trace_ms=int(producer[2]), producer_error=int(producer[5]),
                             trace_correlation="producer probe")
                if int(producer[5]) != 0:
                    entry['status'] = 'failed'
        elif step.get('optional') and step['index'] in skipped:
            entry['status'] = 'skipped'
        result["steps"].append(entry)
    return result
