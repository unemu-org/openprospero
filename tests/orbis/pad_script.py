"""Authored S24 input only; these masks are not a raw HID report layout."""
import re

BUTTONS = dict(cross=0x4000, circle=0x2000, triangle=0x1000, options=0x8, up=0x10, right=0x20,
               down=0x40, left=0x80, ps=0x80000000)


def parse(text, wait):
    """Return bounded, ordered absolute states. Equal deadlines retain order."""
    if text is None:
        return []
    fields = text.split(",")
    if not 1 <= len(fields) <= 1024:
        raise ValueError("--pad-script requires 1..1024 steps")
    steps, attached, buttons, previous = [], False, 0, -1
    for field in fields:
        match = re.fullmatch(r"([0-9]+)(?:\.([0-9]{1,3}))?:(attach|detach|press|release)(?::([a-z]+))?", field)
        if not match:
            raise ValueError("--pad-script expects SECONDS:attach/detach or SECONDS:press/release:BUTTON")
        seconds, fraction, action, button = match.groups()
        ms = int(seconds) * 1000 + int((fraction or "").ljust(3, "0"))
        if not previous <= ms < wait * 1000:
            raise ValueError("--pad-script times must be ordered, nonnegative and less than --wait")
        previous = ms
        if action in ("attach", "detach"):
            if button is not None:
                raise ValueError("--pad-script attach/detach takes no button")
            attached, buttons = action == "attach", 0
        else:
            if button not in BUTTONS or not attached:
                raise ValueError("--pad-script press/release needs an attached pad and a measured button: " +
                                 ", ".join(BUTTONS))
            if action == "press":
                buttons |= BUTTONS[button]
            else:
                buttons &= ~BUTTONS[button]
        steps.append(dict(index=len(steps), scheduled_ms=ms, action=action,
                          button=button, attached=attached, buttons=buttons))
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
             '        [ "$pad_clock" -lt "$((PAD_START + pad_scheduled))" ] || break',
             '        sleep 0.05', '    done',
             '    pad_actual=$((pad_clock - PAD_START))',
             '    pad_rc=0',
             '    sysctl -n "debug.s24_pad.control=$JID:$pad_attached:$pad_buttons" > /dev/null || pad_rc=$?',
             '    echo "pad-step $pad_index scheduled_ms $pad_scheduled actual_ms $pad_actual uptime_ms $pad_clock attached $pad_attached buttons $pad_buttons rc $pad_rc"',
             '    [ "$pad_rc" -eq 0 ] || exit 1', '}',
             'echo "pad-start uptime_ms $PAD_START"']
    for step in steps:
        lines.append(f'pad_step {step["index"]} {step["scheduled_ms"]} '
                     f'{int(step["attached"])} {step["buttons"]:08x}')
    lines.append('echo pad-script-complete')
    return "\n".join(lines) + "\n"


def trace_script():
    """Observe only test sysctl producers in the exact Sony prison.

    DTrace timestamp and the KLD's sbinuptime clock need not share an epoch.
    Record the producer's entry on the same t0 clock as the other observers.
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
                  trace_origin_ms=int(origin[1]) if origin else None,
                  session_origin_ms=int(start[1]) if start else None,
                  complete=("pad-script-complete" in output and
                            "pad-script-worker-rc=0" in output), steps=[])
    pattern = (r"^pad-step ([0-9]+) scheduled_ms ([0-9]+) actual_ms ([0-9]+) "
               r"uptime_ms ([0-9]+) attached ([01]) buttons ([0-9a-f]{8}) rc ([0-9]+)$")
    observed = {int(m[1]): m for m in re.finditer(pattern, output, re.M)}
    producer_pattern = (r"^pad-script-set index ([0-9]+) trace_ms ([0-9]+) "
                        r"attached ([01]) buttons ([0-9a-f]{8}) error ([0-9]+)$")
    producers = {int(m[1]): m for m in re.finditer(producer_pattern, trace, re.M)}
    for step in steps:
        entry = dict(step, status="unobserved")
        m = observed.get(step["index"])
        if m:
            entry.update(actual_ms=int(m[3]), uptime_ms=int(m[4]), rc=int(m[7]),
                         status="applied" if m[7] == "0" else "failed",
                         trace_ms=None, trace_correlation="unavailable")
            producer = producers.get(step['index'])
            if producer and (int(producer[3]), int(producer[4], 16)) == (
                    int(step['attached']), step['buttons']):
                entry.update(trace_ms=int(producer[2]), producer_error=int(producer[5]),
                             trace_correlation="producer probe")
                if int(producer[5]) != 0:
                    entry['status'] = 'failed'
        result["steps"].append(entry)
    return result
