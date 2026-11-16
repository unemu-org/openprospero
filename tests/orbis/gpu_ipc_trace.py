"""S24 GPU requests/admission and optional bounded GnmCompositor IPC.

Observer only: FBT fills gaps in existing gpu-op SDT coverage, without kernel
changes. The IPC observer accepts native and Sony callers, follows the actual
AF_UNIX peer PCB (including accepted/inherited/duplicated sockets), and uses
socket generations rather than fd numbers or reusable addresses as identity.

DTrace's first script argument must be hw.ncpu. IPC byte/event budgets are split
among CPUs: their sum cannot exceed the configured caps, even with concurrent
callers. A busy CPU can exhaust its share early. Each direction shares the
connection budget. Up to 16 original iovecs are saved before uio advances;
the completion reports any uncaptured suffix. No payload is copied on entry,
on unrelated sockets, or after the budgets run out. Hex dumps follow gnm-data
records; they are byte streams, not protocol/message boundary assertions.
"""
import re


# Opt-in CPU-side observations complement the runtime's MAP reads. The entry
# table is copied before graphics_lock can delay admission; the admitted tail
# follows the production descriptor copy/validation, before pinning or MAP.
# Neither observation supplies bytes to execution. CPU-PROT_NONE may fault the
# observer: retain that diagnostic rather than broadening CPU protections.
# Per-CPU reservations bound concurrent entries before the global lock.
ADMISSION = r'''
BEGIN { admit_entries[0] = 0; admit_tails[0] = 0; admit_entry_tails[0] = 0; }
fbt::graphics_ioctl:entry
/(arg1 == 0xc0108102 || arg1 == 0xc020810c) &&
 stringof(((struct cdev *)arg0)->si_name) == "gc"/ {
 self->admit_seq = timestamp;
 self->admit_entry_table = ((uint64_t *)arg2)[1];
 self->admit_count = ((uint64_t *)arg2)[0] >> 32;
}
fbt::graphics_ioctl:entry
/self->admit_seq && admit_entries[cpu] < 8192 / $1/ {
 admit_entries[cpu]++;
 @admit_entry_counts[cpu] = count();
 this->admit_args = (uint64_t *)arg2;
 this->admit_count = this->admit_args[0] >> 32;
 this->admit_n = (this->admit_count < 256 ? this->admit_count : 256) * 16;
 printf("%6d %d %s gc-descriptors tid %d seq %d request 0x%x queue %d count %d address 0x%x captured %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->admit_seq, arg1,
     (uint32_t)this->admit_args[0], this->admit_count, this->admit_args[1], this->admit_n);
 self->admit_table = this->admit_args[1]; self->admit_n = this->admit_n;
}
fbt::graphics_ioctl:entry /self->admit_n > 0/ {
 tracemem(copyin(self->admit_table, self->admit_n), 4096, self->admit_n);
}
fbt::graphics_ioctl:entry { self->admit_table = 0; self->admit_n = 0; }
sce:::gpu-op
/stringof(arg1) == "ib-admit" && self->admit_seq && admit_tails[cpu] < 32768 / $1/ {
 admit_tails[cpu]++;
 @admit_tail_counts[cpu] = count();
 this->admit_ib = (uint64_t *)arg3;
 this->admit_tail_n = this->admit_ib[3] < 64 ? this->admit_ib[3] : 64;
 self->admit_tail = this->admit_ib[2] + this->admit_ib[3] - this->admit_tail_n;
 self->admit_tail_n = this->admit_tail_n;
 printf("%6d %d %s gc-ib-tail tid %d seq %d index %d header 0x%x address 0x%x size %d offset %d captured %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->admit_seq,
     this->admit_ib[0], this->admit_ib[1], this->admit_ib[2], this->admit_ib[3],
     this->admit_ib[3] - this->admit_tail_n, this->admit_tail_n);
}
sce:::gpu-op /stringof(arg1) == "ib-admit" && self->admit_tail_n > 0/ {
 tracemem(copyin(self->admit_tail, self->admit_tail_n), 64, self->admit_tail_n);
}
sce:::gpu-op /stringof(arg1) == "ib-admit"/ {
 self->admit_tail = 0; self->admit_tail_n = 0;
}
fbt::graphics_ioctl:return {
 self->admit_seq = 0; self->admit_table = 0; self->admit_n = 0;
 self->admit_tail = 0; self->admit_tail_n = 0;
 self->admit_entry_table = 0; self->admit_count = 0;
 self->admit_entry_va = 0; self->admit_entry_n = 0;
}
END {
 printa("gc-descriptor-budget cpu %d records %@d limit-total 8192 per-record 4096\n", @admit_entry_counts);
 printa("gc-tail-budget cpu %d records %@d limit-total 32768 per-record 64\n", @admit_tail_counts);
 printa("gc-entry-tail-budget cpu %d records %@d limit-total 32768 per-record 64\n", @admit_entry_tail_counts);
}
'''

# Bounded unrolling is required by the guest's DTrace. Observe a documented
# prefix, rather than adding kernel command reads or retaining scratch pointers
# across probe clauses. Each entry tail uses a fresh descriptor read and carries
# its own address/size: these observations are not an atomic RAM snapshot.
ENTRY_TAIL_MAX = 16
_entry_tails = ''
for _index in range(ENTRY_TAIL_MAX):
    _entry_tails += f'''
fbt::graphics_ioctl:entry
/self->admit_seq && self->admit_count > {_index} && admit_entry_tails[cpu] < 32768 / $1/ {{
 admit_entry_tails[cpu]++;
 @admit_entry_tail_counts[cpu] = count();
 this->admit_entry_ib = (uint32_t *)copyin(self->admit_entry_table + {_index * 16}, 16);
 this->admit_entry_size = (uint64_t)(this->admit_entry_ib[3] & 0xfffff) * 4;
 this->admit_entry_va = (uint64_t)this->admit_entry_ib[1] |
     ((uint64_t)(this->admit_entry_ib[2] & 0xff) << 32);
 self->admit_entry_n = this->admit_entry_size < 64 ? this->admit_entry_size : 64;
 self->admit_entry_va = this->admit_entry_va + this->admit_entry_size - self->admit_entry_n;
 printf("%6d %d %s gc-entry-tail tid %d seq %d index {_index} header 0x%x address 0x%x size %d offset %d captured %d\\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->admit_seq,
     this->admit_entry_ib[0], this->admit_entry_va, this->admit_entry_size,
     this->admit_entry_size - self->admit_entry_n, self->admit_entry_n);
}}
fbt::graphics_ioctl:entry /self->admit_entry_n > 0/ {{
 tracemem(copyin(self->admit_entry_va, self->admit_entry_n), 64, self->admit_entry_n);
}}
fbt::graphics_ioctl:entry {{ self->admit_entry_va = 0; self->admit_entry_n = 0; }}
'''
ADMISSION = ADMISSION.replace(
    'fbt::graphics_ioctl:entry { self->admit_table = 0; self->admit_n = 0; }',
    _entry_tails + '''fbt::graphics_ioctl:entry {
 self->admit_table = 0; self->admit_n = 0;
 self->admit_entry_table = 0; self->admit_count = 0;
}''')


def summarize(text):
    """Summarize emitted records only; retain diagnostics instead of implying
    that a dropped/faulted trace proves an absence of GPU/IPC activity.

    Hex dump rows and DTrace END aggregates are deliberately excluded, so
    embedded payload text and aggregate counts cannot count as operations.
    """
    text = text.replace('\r', '')
    prefix = r'^\s*\d+ (?P<pid>\d+) .+? '
    result = dict(requests={}, submit_queues={}, ib_sizes={}, flips={},
                  ipc=dict(enabled=bool(re.search(r'^gnm-config ', text, re.M)),
                           operations=0, captured_bytes=0, connections={},
                           pending_operations=0), diagnostics=[])

    def matches(pattern):
        return re.finditer(prefix + pattern + r'$', text, re.M)

    for m in matches(r'gpu-ioctl dev (?P<dev>gc|gbase|dce|uvd|vce) request '
                     r'(?P<request>0x[0-9a-fA-F]+) size \d+ result (?P<result>\d+) tid \d+'):
        key = f"{m['dev']} {m['request'].lower()} result {m['result']}"
        result['requests'][key] = result['requests'].get(key, 0) + 1
    for m in matches(r'gpu-submit dev gc queue (?P<queue>\d+) count (?P<count>\d+) '
                     r'submits \d+ ibs \d+ bytes \d+ tid \d+'):
        queue = result['submit_queues'].setdefault(m['queue'], dict(submits=0, ibs=0))
        queue['submits'] += 1
        queue['ibs'] += int(m['count'])
    for m in matches(r'gpu-ib index \d+ header 0x[0-9a-fA-F]+ address 0x[0-9a-fA-F]+ '
                     r'bytes (?P<bytes>\d+) submit \d+ tid \d+'):
        result['ib_sizes'][m['bytes']] = result['ib_sizes'].get(m['bytes'], 0) + 1
    for m in matches(r'gpu-flip port \d+ index -?\d+ mode \d+ result (?P<result>\d+) tid \d+'):
        result['flips'][m['result']] = result['flips'].get(m['result'], 0) + 1
    pending = set()
    identity = r'conn (?P<conn>\d+) tid (?P<tid>\d+) seq (?P<seq>\d+) op (?P<op>read|write) '
    for m in matches(r'gnm-enter ' + identity + r'requested \d+ iovcnt \d+'):
        pending.add((m['pid'], m['conn'], m['tid'], m['seq']))
    for m in matches(r'gnm-io ' + identity + r'requested \d+ transferred (?P<done>\d+) '
                     r'captured (?P<captured>\d+) result \d+ iovcnt \d+'):
        captured = int(m['captured'])
        # A damaged record must not inflate the summary's byte count.
        if captured > int(m['done']):
            result['diagnostics'].append('invalid IPC byte counts: ' + m.group(0).strip())
            continue
        ipc = result['ipc']
        conn = ipc['connections'].setdefault(m['conn'], dict(operations=0, captured_bytes=0))
        conn['operations'] += 1
        conn['captured_bytes'] += captured
        ipc['operations'] += 1
        ipc['captured_bytes'] += captured
        pending.discard((m['pid'], m['conn'], m['tid'], m['seq']))
    result['ipc']['pending_operations'] = len(pending)
    result['diagnostics'].extend(line for line in text.splitlines() if re.search(
        r'dtrace:.*(error|drop|fault|failed|invalid)', line, re.I))
    return result


GPU = r'''
/* sys_ioctl brackets inline copyin/copyout as well as the device handler.
 * Classify the entry fd for requests that fail before reaching the cdev.
 * Once the handler runs, its held cdev supplies the authoritative name. */
fbt::sys_ioctl:entry {
 self->gpu_sys = 1;
 self->gpu_request = (uint32_t)((struct ioctl_args *)arg1)->com;
 this->fd = ((struct ioctl_args *)arg1)->fd;
 this->fdt = curthread->td_proc->p_fd->fd_files;
 self->gpu_fp = this->fd >= 0 && this->fd < this->fdt->fdt_nfiles ?
     this->fdt->fdt_ofiles[this->fd].fde_file : 0;
}
/* Pinned FreeBSD vnode.h maps v_type to v_rl.resv1; VCHR is 4.
 * Use CTF's real member, since DTrace does not expand that C macro. */
fbt::sys_ioctl:entry
/self->gpu_fp != 0 && self->gpu_fp->f_type == 1 &&
 self->gpu_fp->f_vnode != 0 && self->gpu_fp->f_vnode->v_rl.resv1 == 4 &&
 self->gpu_fp->f_vnode->v_rdev != 0/ {
 self->gpu_name = stringof(self->gpu_fp->f_vnode->v_rdev->si_name);
}
fbt::sys_ioctl:entry
/self->gpu_name == "gc" || self->gpu_name == "gbase" || self->gpu_name == "dce" ||
 self->gpu_name == "uvd" || self->gpu_name == "vce"/ {
 self->gpu_dev = self->gpu_name; self->gpu_active = 1;
}
fbt::sys_ioctl:entry { self->gpu_fp = 0; self->gpu_name = 0; }
fbt::graphics_ioctl:entry, fbt::codec_ioctl:entry {
 self->gpu_dev = stringof(((struct cdev *)arg0)->si_name);
 self->gpu_request = arg1;
 self->gpu_active = 1;
}
fbt::sys_ioctl:return,
fbt::graphics_ioctl:return, fbt::codec_ioctl:return
/self->gpu_active && (probefunc == "sys_ioctl" || !self->gpu_sys)/ {
 printf("%6d %d %s gpu-ioctl dev %s request 0x%x size %d result %d tid %d\n",
     (timestamp-t0)/1000000, pid, execname, self->gpu_dev,
     self->gpu_request, (self->gpu_request >> 16) & 0x1fff, (int)arg1, tid);
 @gpu_requests[self->gpu_dev, self->gpu_request, (int)arg1] = count();
 self->gpu_active = 0; self->gpu_dev = 0; self->gpu_request = 0;
}
fbt::sys_ioctl:return { self->gpu_sys = 0; self->gpu_request = 0; }
/* Locked, sanitized admission snapshots; retain queue on the submitting thread. */
sce:::gpu-op /stringof(arg1) == "submit"/ {
 this->g = (uint64_t *)arg3;
 self->ib_queue = this->g[0];
 printf("%6d %d %s gpu-submit dev %s queue %d count %d submits %d ibs %d bytes %d tid %d\n",
     (timestamp-t0)/1000000, pid, execname, stringof(arg0),
     this->g[0], this->g[1], this->g[3], this->g[4], this->g[5], tid);
 @gpu_submits[pid, this->g[0]] = count();
 @gpu_ibs[pid, this->g[0]] = sum(this->g[1]);
}
sce:::gpu-op /stringof(arg1) == "ib"/ {
 this->g = (uint64_t *)arg3;
 printf("%6d %d %s gpu-ib index %d header 0x%x address 0x%x bytes %d submit %d tid %d\n",
     (timestamp-t0)/1000000, pid, execname, this->g[0], this->g[1],
     this->g[2], this->g[3], this->g[4], tid);
}
/* DCE has no flip SDT yet. Save the fixed kernel request before return. */
fbt::orbis_dce_ioctl:entry /arg1 == 0xc0488204/ {
 self->gpu_flip = 1;
 self->gpu_port = ((uint64_t *)arg2)[0];
 self->gpu_index = ((uint64_t *)arg2)[1];
 self->gpu_mode = ((uint32_t *)arg2)[4];
}
fbt::orbis_dce_ioctl:return /self->gpu_flip/ {
 printf("%6d %d %s gpu-flip port %d index %d mode %d result %d tid %d\n",
     (timestamp-t0)/1000000, pid, execname, self->gpu_port,
     self->gpu_index, self->gpu_mode, (int)arg1, tid);
 @gpu_flips[pid, self->gpu_port, (int)arg1] = count();
 self->gpu_flip = 0; self->gpu_port = 0; self->gpu_index = 0; self->gpu_mode = 0;
}
END {
 printa("gpu-request-count dev %s request 0x%x result %d count %@d\n", @gpu_requests);
 printa("gpu-submit-count pid %d queue %d count %@d\n", @gpu_submits);
 printa("gpu-ib-count pid %d queue %d count %@d\n", @gpu_ibs);
 printa("gpu-flip-count pid %d port %d result %d count %@d\n", @gpu_flips);
}
'''

GPU += r'''
/* Kernel timings are microseconds: export=pin snapshot, transport=MAP delta,
 * execute=SUBMIT through completion round trip, complete=display/retirement.
 * The backend records its own CPU execute time separately. */
sce:::gpu-phase {
 printf("%6d %d %s gpu-phase phase %s submit %d us %d tid %d\n",
     (timestamp-t0)/1000000, pid, execname, stringof(arg0), arg1, arg2, tid);
 @gpu_phase_count[pid, stringof(arg0)] = count();
 @gpu_phase_us[pid, stringof(arg0)] = sum(arg2);
 @gpu_phase_max_us[pid, stringof(arg0)] = max(arg2);
}
sce:::kevent-deliver /arg1 == -14 && arg2 == 0x41/ {
 printf("%6d %d %s kevent-deliver tid %d filter %d ident 0x%x\n",
     (timestamp-t0)/1000000, arg0, execname, tid, (int)arg1, arg2);
 @gpu_eop_delivery[arg0, (int)arg1, arg2] = count();
}
END {
 printa("gpu-phase-count pid %d phase %s count %@d\n", @gpu_phase_count);
 printa("gpu-phase-us pid %d phase %s us %@d\n", @gpu_phase_us);
 printa("gpu-phase-max-us pid %d phase %s us %@d\n", @gpu_phase_max_us);
 printa("kevent-delivery-count pid %d filter %d ident 0x%x count %@d\n", @gpu_eop_delivery);
}
'''

# The ioctl/admission/flip/phase records above read kernel metadata only. Drop
# the IB record (guest address/header details); no CAPTURE/ADMISSION or IPC byte
# observers belong in the first translated arm64 GPU rung.
GPU_ARM64 = (GPU[:GPU.index('sce:::gpu-op /stringof(arg1) == "ib"/')] +
             GPU[GPU.index('/* DCE has no flip SDT yet.'):]) + r'''
/* The wire probe runs in the caller, so PID/context attribution survives
 * interrupt-driven transport completion. A returned orbis_gpu_send reports errno;
 * success for SUBMIT/FLIP means the transport matched its completion event. */
sce:::gpu-wire {
 printf("%6d %d %s gpu-wire ctx %u type %u submit %d tid %d\n",
     (timestamp-t0)/1000000, pid, execname, arg0, arg1, arg2, tid);
}
fbt::orbis_gpu_send:entry {
 self->meta_ctx = arg1; self->meta_type = arg2; self->meta_submit = arg5;
 self->meta_send = 1;
}
fbt::orbis_gpu_send:return /self->meta_send/ {
 printf("%6d %d %s gpu-completion ctx %u type %u submit %d result %d tid %d\n",
     (timestamp-t0)/1000000, pid, execname, self->meta_ctx,
     self->meta_type, self->meta_submit, (int)arg1, tid);
 self->meta_ctx = 0; self->meta_type = 0; self->meta_submit = 0; self->meta_send = 0;
}
'''

IOV_MAX = 16


def payload_script(record_bytes=64, connection_bytes=16384, total_bytes=65536,
                   events=2048):
    """Generate bounded IPC probes; limits are validated before D interpolation."""
    for name, value, maximum in (("record bytes", record_bytes, 256),
                                 ("connection bytes", connection_bytes, 1048576),
                                 ("total bytes", total_bytes, 16777216),
                                 ("events", events, 65536)):
        if type(value) is not int or not 1 <= value <= maximum:
            raise ValueError(f"{name} must be 1..{maximum}")
    # Current FreeBSD read/write/sendmsg use soreceive/sousrsend; sosend
    # remains for other callers. sousrsend dispatches directly to pr_sosend.
    entry = 'fbt::sosend:entry, fbt::sousrsend:entry, fbt::soreceive:entry'
    ret = 'fbt::sosend:return, fbt::sousrsend:return, fbt::soreceive:return'
    result = [f'''
BEGIN {{
 gnm_events[0] = 0; gnm_bytes[0] = 0; gnm_conn_bytes[0, 0] = 0;
 printf("gnm-config record-bytes {record_bytes} connection-bytes {connection_bytes} total-bytes {total_bytes} events {events} iov-max {IOV_MAX} cpus %d\\n", $1);
}}
{entry}
/gnm_events[cpu] < ({events} / $1) && gnm_bytes[cpu] < ({total_bytes} / $1) &&
 arg2 != 0 && ((struct socket *)arg0)->so_type == 1 &&
 ((struct socket *)arg0)->so_proto->pr_domain->dom_family == 1/ {{
 self->gnm_unp = (struct unpcb *)((struct socket *)arg0)->so_pcb;
}}
{entry}
/self->gnm_unp != 0 && self->gnm_unp->unp_conn != 0/ {{
 self->gnm_peer = self->gnm_unp->unp_conn;
}}
{entry}
/self->gnm_peer != 0 &&
 ((self->gnm_unp->unp_addr != 0 &&
   stringof(self->gnm_unp->unp_addr->sun_path) == "/system_tmp/GnmCompositor") ||
  (self->gnm_peer->unp_addr != 0 &&
   stringof(self->gnm_peer->unp_addr->sun_path) == "/system_tmp/GnmCompositor")) &&
 ((struct uio *)arg2)->uio_segflg == 0/ {{
 self->gnm_uio = (struct uio *)arg2;
 self->gnm_resid = self->gnm_uio->uio_resid;
 self->gnm_iovcnt = self->gnm_uio->uio_iovcnt;
 self->gnm_conn = ((struct socket *)arg0)->so_gencnt < self->gnm_peer->unp_socket->so_gencnt ?
     ((struct socket *)arg0)->so_gencnt : self->gnm_peer->unp_socket->so_gencnt;
 self->gnm_seq = timestamp;
 self->gnm_op = probefunc == "soreceive" ? "read" : "write";
 gnm_events[cpu]++;
 @gnm_started[cpu] = count();
 printf("%6d %d %s gnm-enter conn %d tid %d seq %d op %s requested %d iovcnt %d\\n",
     (timestamp-t0)/1000000, pid, execname, self->gnm_conn, tid,
     self->gnm_seq, self->gnm_op, self->gnm_resid, self->gnm_iovcnt);
}}
''']
    for i in range(IOV_MAX):
        result.append(f'''{entry} /self->gnm_uio != 0 && self->gnm_iovcnt > {i}/ {{
 self->gnm_base{i} = (uintptr_t)self->gnm_uio->uio_iov[{i}].iov_base;
 self->gnm_len{i} = self->gnm_uio->uio_iov[{i}].iov_len;
}}
''')
    result.append(f'''{entry} {{ self->gnm_unp = 0; self->gnm_peer = 0; }}
{ret} /self->gnm_uio != 0/ {{
 self->gnm_done = self->gnm_resid - self->gnm_uio->uio_resid;
 this->conn_left = ({connection_bytes} / $1) - gnm_conn_bytes[self->gnm_conn, cpu];
 this->total_left = ({total_bytes} / $1) - gnm_bytes[cpu];
 self->gnm_left = self->gnm_done < {record_bytes} ? self->gnm_done : {record_bytes};
 self->gnm_left = self->gnm_left < this->conn_left ? self->gnm_left : this->conn_left;
 self->gnm_left = self->gnm_left < this->total_left ? self->gnm_left : this->total_left;
 self->gnm_captured = 0;
}}
''')
    for i in range(IOV_MAX):
        result.append(f'''{ret}
/self->gnm_uio != 0 && self->gnm_left > 0 && self->gnm_len{i} > 0/ {{
 this->n = self->gnm_left < self->gnm_len{i} ? self->gnm_left : self->gnm_len{i};
 this->data = alloca({record_bytes});
 bcopy(copyin(self->gnm_base{i}, this->n), this->data, this->n);
 printf("%6d %d %s gnm-data conn %d tid %d seq %d op %s iov {i} bytes %d hex\\n",
     (timestamp-t0)/1000000, pid, execname, self->gnm_conn, tid,
     self->gnm_seq, self->gnm_op, this->n);
 tracemem(this->data, {record_bytes}, this->n);
 gnm_bytes[cpu] += this->n;
 gnm_conn_bytes[self->gnm_conn, cpu] += this->n;
 self->gnm_captured += this->n;
 self->gnm_left -= this->n;
}}
''')
    result.append(f'''{ret}
/self->gnm_uio != 0/ {{
 printf("%6d %d %s gnm-io conn %d tid %d seq %d op %s requested %d transferred %d captured %d result %d iovcnt %d\\n",
     (timestamp-t0)/1000000, pid, execname, self->gnm_conn, tid,
     self->gnm_seq, self->gnm_op, self->gnm_resid, self->gnm_done,
     self->gnm_captured, (int)arg1, self->gnm_iovcnt);
}}
{ret} /self->gnm_uio != 0/ {{
 @gnm_captured[cpu] = sum(self->gnm_captured);
 self->gnm_uio = 0; self->gnm_resid = 0; self->gnm_iovcnt = 0;
 self->gnm_conn = 0; self->gnm_seq = 0; self->gnm_op = 0;
 self->gnm_done = 0; self->gnm_left = 0; self->gnm_captured = 0;
''')
    for i in range(IOV_MAX):
        result.append(f' self->gnm_base{i} = 0; self->gnm_len{i} = 0;\n')
    result.append('}\nEND {\n')
    result.append(' printa("gnm-started-cpu %d operations %@d\\n", @gnm_started);\n')
    result.append(' printa("gnm-captured-cpu %d bytes %@d\\n", @gnm_captured);\n}\n')
    return ''.join(result)


# Graphics admission holds graphics_lock across these probes, including DCE.
# Charge before copyin: faults consume the reservation too. No per-CPU rounding
# reduces the IB cap and no concurrent submit can overspend the run budget.
CAPTURE = r'''
BEGIN {
 ib_bytes = 0; ib_records = 0; dce_records = 0; runtime_capture = 0;
 flip_seq[0] = (uint64_t)0; flip_out[0] = (uint64_t)0;
 flip_known[0] = 0; flip_token[0] = (uint64_t)0;
 kevent_records[0] = 0;
}
sce:::gpu-op /stringof(arg1) == "ib-admit" && !runtime_capture && ib_records < 4096/ {
 this->g = (uint64_t *)arg3;
 this->n = this->g[3] < 65536 ? this->g[3] : 65536;
 this->n = this->n < 524288 - ib_bytes ? this->n : 524288 - ib_bytes;
 ib_records++;
 ib_bytes += this->n;
 printf("%6d %d %s ib-capture tid %d seq %d queue %d index %d address 0x%x size %d captured %d flip-seq %d flip-token-out 0x%x flip-token-known %d flip-token 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, tid, timestamp,
     this->g[5], this->g[0], this->g[2], this->g[3], this->n,
     flip_seq[pid], flip_out[pid], flip_known[pid], flip_token[pid]);
 self->ib_n = this->n; self->ib_address = this->g[2];
}
sce:::gpu-op /stringof(arg1) == "ib-admit" && self->ib_n > 0/ {
 tracemem(copyin(self->ib_address, self->ib_n), 65536, self->ib_n);
}
sce:::gpu-op /stringof(arg1) == "ib-admit"/ { self->ib_n = 0; self->ib_address = 0; }
fbt::orbis_dce_ioctl:entry /dce_records < 4096/ {
 this->n = (arg1 >> 16) & 0x1fff;
 this->n = this->n < 64 ? this->n : 64;
 dce_records++;
 printf("%6d %d %s dce-payload tid %d seq %d request 0x%x pc 0x%x captured %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, timestamp, arg1, uregs[R_RIP], this->n);
 tracemem(arg2, 64, this->n);
}
/* token_out is a userspace output pointer, never itself a token. Until the
 * driver implements EOP flips it remains unavailable. Only read it following
 * a successful EOP flip; ordinary flips do not initialize that output. */
fbt::orbis_dce_ioctl:entry /arg1 == 0xc0488204/ {
 flip_seq[pid] = timestamp;
 flip_out[pid] = ((uint64_t *)arg2)[6];
 flip_known[pid] = 0; flip_token[pid] = 0;
 self->capture_eop = ((uint32_t *)arg2)[10];
 self->capture_out = ((uint64_t *)arg2)[6];
 printf("%6d %d %s flip-context tid %d seq %d token-out 0x%x eop %d argument 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, tid, flip_seq[pid],
     self->capture_out, self->capture_eop, ((uint64_t *)arg2)[3]);
}
fbt::orbis_dce_ioctl:return /arg1 == 0 && self->capture_eop && self->capture_out/ {
 flip_token[pid] = *(uint64_t *)copyin(self->capture_out, 8);
 flip_known[pid] = 1;
}
fbt::orbis_dce_ioctl:return { self->capture_eop = 0; self->capture_out = 0; }
proc:::exit { flip_seq[pid] = 0; flip_out[pid] = 0; flip_known[pid] = 0; flip_token[pid] = 0; }
END {
 printf("ib-budget reserved %d records %d limit 524288 per-ib 65536 record-limit 4096\n", ib_bytes, ib_records);
 printf("dce-budget records %d record-limit 4096 per-record 64\n", dce_records);
}
'''

# Read Sony's original 32-byte changelist before sce_event.c folds filters.
# No native struct kevent/CTF dependency, and no scratch variable shared with
# the IPMI fragment (DTrace types this-> variables across the entire script).
# These are bounded registration attempts, not proof that EV_ADD succeeded.
KEVENT_MAX = 16
for _index in range(KEVENT_MAX):
    CAPTURE += f'''
syscall:orbis:orbis_kevent:entry
/arg1 != 0 && (int)arg2 > {_index} &&
 kevent_records[cpu] < 4096 / $1/ {{
 kevent_records[cpu]++;
 this->capture_kev = (uint64_t *)copyin((uintptr_t)arg1 + {_index * 32}, 32);
 printf("%6d %d %s kevent-register tid %d queue 0x%x filter %d ident 0x%x flags 0x%x udata 0x%x\\n",
     (timestamp-t0)/1000000, pid, execname, tid, arg0,
     (int16_t)this->capture_kev[1], this->capture_kev[0],
     (uint16_t)(this->capture_kev[1] >> 16), this->capture_kev[3]);
}}
'''
CAPTURE += f'''
syscall:orbis:orbis_kevent:entry
/arg1 != 0 && (int)arg2 > {KEVENT_MAX}/ {{
 printf("%6d %d %s kevent-truncated tid %d changes %d per-call-limit {KEVENT_MAX}\\n",
     (timestamp-t0)/1000000, pid, execname, tid, (int)arg2);
}}
'''
