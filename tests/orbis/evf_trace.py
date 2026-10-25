"""S24 EVF SDT formatting, shared by the explorer and the guest oracle.

The kernel supplies locked snapshots; reconstructing state from syscall counts
or user result pointers would lose consumption by other waiters. The default
name allowlist and change-only set/clear output avoid ShellCore's repeated
no-op sets. Waits always have entry/return records, including failed polls.
No rate cap silently discards transitions. --evf-name '*' --evf-all-ops opts
into every event. Existing S24 syscall count aggregates remain exhaustive.
"""
import re

DEFAULT_NAMES = ('SceBootStatusFlags', 'SceAvSettingEvf')


def name_arg(value):
    # Names enter both shell configuration and a D string literal.
    if value != '*' and not re.fullmatch(r'[A-Za-z0-9_./-]{1,31}', value):
        raise ValueError('EVF name must be 1..31 letters/digits/_.-/ or *')
    return value


def script(names=DEFAULT_NAMES, all_ops=False):
    names = tuple(name_arg(n) for n in names)
    selected = '1' if '*' in names else ' || '.join(
        f'stringof(arg1) == "{n}"' for n in names) or '0'
    # arg2 points to eleven uint64 words: op, handle, pattern, mode, timeout
    # presence, before, after, result, errno, state_valid, result_valid.
    changed = '1' if all_ops else '(((uint64_t *)arg2)[0] < 544 || ((uint64_t *)arg2)[5] != ((uint64_t *)arg2)[6])'
    return f'''sce:::evf-state
/({selected}) && {changed}/ {{
    this->v = (uint64_t *)arg2;
    printf("%6d %d %s evf %s %d tid %d id %d name \\"%s\\" pattern 0x%x mode 0x%x timeout %d before 0x%x after 0x%x result 0x%x errno %d state_valid %d result_valid %d\\n",
        (timestamp-t0)/1000000, pid, execname, stringof(arg0),
        (int)this->v[0], tid, (int)this->v[1], stringof(arg1), this->v[2],
        this->v[3], (int)this->v[4], this->v[5], this->v[6], this->v[7],
        (int)this->v[8], (int)this->v[9], (int)this->v[10]);
}}
'''


LINE = re.compile(
    r'^\s*\d+ (?P<pid>\d+) \S+ evf (?P<phase>change|enter|return) '
    r'(?P<op>\d+) tid (?P<tid>\d+) id (?P<id>\d+) name "(?P<name>[^"]*)" '
    r'pattern 0x(?P<pattern>[0-9a-f]+) mode 0x(?P<mode>[0-9a-f]+) '
    r'timeout (?P<timeout>[01]) before 0x(?P<before>[0-9a-f]+) '
    r'after 0x(?P<after>[0-9a-f]+) result 0x(?P<result>[0-9a-f]+) '
    r'errno (?P<errno>\d+) state_valid (?P<state_valid>[01]) '
    r'result_valid (?P<result_valid>[01])$', re.M)


def records(text):
    hex_fields = {'pattern', 'mode', 'before', 'after', 'result'}
    return [{k: v if k in ('phase', 'name') else int(v, 16 if k in hex_fields else 10)
             for k, v in match.groupdict().items()} for match in LINE.finditer(text)]
