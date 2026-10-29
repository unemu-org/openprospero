"""Bounded S24 HID/Mbus and IPMI metadata, never retail hardware evidence.

DTrace arguments: hw.ncpu, exact Sony jail id. Raw entry reservations are split
across CPUs; returns keep their reservation even after CPU migration. Counts
are independent of those caps (DTrace loss diagnostics still apply). No fd
cache, arbitrary endpoint names, user IDs or kernel addresses are emitted.
The sole content capture is our authored raw-pad header and output scalars;
it must not be used against retail hardware. Artifacts remain private.
"""
import re
import shlex
import struct
from pathlib import PurePosixPath
from collections import Counter

OPERATIONS = 4096
COPIES = 16
SAMPLE_CALLS = 256
SCOPE = '''curthread->td_ucred->cr_prison->pr_id == $2 &&
 (execname == "SceSysCore.elf" || execname == "SceSysCore" ||
  execname == "SceShellCore" || execname == "SceShellCore.elf" || execname == "eboot.bin")'''
ENDPOINTS = ('SceMbusIpc', 'SceUserService', 'SceShellCoreUtil',
             'SceShellCoreUtilCtrlFocus', 'SceShellCoreUtilAppFocus',
             'SceShellCoreUtilUIStatus')


def endpoint(value):
    """Do not export arbitrary names (which can contain identity data)."""
    return ' : '.join(f'{value} == "{name}" ? "{name}"' for name in ENDPOINTS) + ' : "other"'


def script(native_controls=False):
    d = r'''
BEGIN {
 printf("pad-config operations 4096 per-key 16 aggregates uncapped copies-per-operation 16 jail %d cpus %d payload authored-pad-header-24 sample-calls 256\n", $2, $1);
}
/* The syscall boundary includes early errors and successful zero-byte reads.
 * Classify the current fd through CTF, as the GPU observer does. There is no
 * fd history to confuse close/reuse, dup, inheritance or exec. */
syscall:orbis:open:entry /SCOPE/ {
 self->pad_dev = "";
 self->pad_dev = copyinstr(arg0) == "/dev/hid" ? "hid" :
     copyinstr(arg0) == "/dev/mbus" ? "mbus" : "";
}
syscall:orbis:orbis_ioctl:entry, syscall:orbis:read:entry /SCOPE/ {
 self->pad_dev = "";
 this->pad_fd = (int)arg0;
 this->pad_fdt = curthread->td_proc->p_fd->fd_files;
 self->pad_fp = this->pad_fd >= 0 && this->pad_fd < this->pad_fdt->fdt_nfiles ?
     this->pad_fdt->fdt_ofiles[this->pad_fd].fde_file : 0;
}
syscall:orbis:orbis_ioctl:entry, syscall:orbis:read:entry
/SCOPE && self->pad_fp != 0 && self->pad_fp->f_type == 1 &&
 self->pad_fp->f_vnode != 0 && self->pad_fp->f_vnode->v_rl.resv1 == 4 &&
 self->pad_fp->f_vnode->v_rdev != 0/ {
 this->pad_name = stringof(self->pad_fp->f_vnode->v_rdev->si_name);
 self->pad_dev = this->pad_name == "hid" ? "hid" :
     this->pad_name == "mbus" ? "mbus" : "";
}
syscall:orbis:orbis_ioctl:entry, syscall:orbis:read:entry { self->pad_fp = 0; }
syscall:orbis:open:entry, syscall:orbis:orbis_ioctl:entry, syscall:orbis:read:entry
/self->pad_dev == "hid" || self->pad_dev == "mbus"/ {
 pad_seen[cpu]++;
 self->pad_active = 1; self->pad_raw = 0; self->pad_call = timestamp;
 self->pad_command = probefunc == "orbis_ioctl" ? (uint32_t)arg1 : 0;
 self->pad_outer = probefunc == "orbis_ioctl" ? arg2 : 0;
 self->pad_pc = uregs[R_RIP];
 self->pad_copies = 0; self->pad_focus = 0; self->pad_idle = 0;
}
syscall:orbis:open:entry, syscall:orbis:orbis_ioctl:entry, syscall:orbis:read:entry
/(self->pad_dev == "hid" || self->pad_dev == "mbus") && pad_used[cpu] < 4096 / $1 &&
 pad_device_key_used[cpu, self->pad_dev, probefunc, self->pad_command] < 16/ {
 pad_used[cpu]++;
 pad_device_key_used[cpu, self->pad_dev, probefunc, self->pad_command]++;
 self->pad_raw = 1;
 printf("%6d %d %s pad-enter tid %d call %d dev %s op %s command 0x%x size %d pc 0x%x thread \"%s\"\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     self->pad_dev, probefunc == "orbis_ioctl" ? "ioctl" : probefunc, self->pad_command,
     probefunc == "orbis_ioctl" ? (self->pad_command >> 16) & 0x1fff :
     probefunc == "read" ? arg2 : arg1, self->pad_pc, stringof(curthread->td_name));
}
/* copyin/copyout are IFUNC resolvers on this amd64 FreeBSD kernel. Trace the
 * selected implementations, covering SMAP/no-SMAP and std/ERMS, not resolvers
 * or copyinstr/nofault wrappers. Observe copy extents, not sizes guessed
 * from IOC_IN. The general records print no address or content; the separate
 * authored raw-pad capture below is the explicit content exception. A copy
 * failure is recorded too; a successful copy is not a structure-size proof.
 * The first 16 attempts share the syscall reservation; saturation is explicit. */
fbt:kernel:copyin_*smap_*:entry, fbt:kernel:copyout_*smap_*:entry /self->pad_active && self->pad_command/ {
 self->pad_copy_active = 0;
 self->pad_copies++;
}
fbt:kernel:copyin_*smap_*:entry, fbt:kernel:copyout_*smap_*:entry
/self->pad_active && self->pad_command/ {
 self->pad_copy_active = 1;
 self->pad_copy_in = substr(probefunc, 0, 6) == "copyin";
 self->pad_copy_size = arg2;
 self->pad_copy_user = substr(probefunc, 0, 6) == "copyin" ? arg0 : arg1;
 self->pad_copy_kernel = self->pad_copy_in ? arg1 : arg0;
 @pad_copy_attempts[self->pad_dev, self->pad_command,
     self->pad_copy_in ? "copyin" : "copyout", self->pad_copy_user == self->pad_outer,
     self->pad_copy_size] = count();
}
fbt:kernel:copyin_*smap_*:return, fbt:kernel:copyout_*smap_*:return /self->pad_copy_active/ {
 @pad_copy_counts[self->pad_dev, self->pad_command,
     self->pad_copy_in ? "copyin" : "copyout", self->pad_copy_user == self->pad_outer,
     self->pad_copy_size, (int)arg1] = count();
}
fbt:kernel:copyin_*smap_*:return, fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16/ {
 printf("%6d %d %s pad-copy tid %d call %d direction %s outer %d bytes %d error %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call, self->pad_copy_in ? "copyin" : "copyout",
     self->pad_copy_user == self->pad_outer, self->pad_copy_size, (int)arg1);
}
/* Decode only sourced focus, battery, idle and privilege scalars (sce_hid.h,
 * t2_hid_readonly.c and s27-hid-state.md). Never emit nested addresses.
 * Inspect the completed kernel copy, not a second racy user-memory read. */
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16 && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_copy_user == self->pad_outer && self->pad_command == 0x80184808 &&
 self->pad_copy_size == 24/ {
 this->pad_focus_outer = (uint32_t *)self->pad_copy_kernel;
 self->pad_focus = ((uint64_t *)self->pad_copy_kernel)[1];
 printf("%6d %d %s pad-selector tid %d call %d selector %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call, this->pad_focus_outer[0]);
}
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16 && arg1 == 0 && self->pad_focus != 0 &&
 self->pad_copy_user == self->pad_focus && self->pad_copy_size == 20/ {
 printf("%6d %d %s pad-count tid %d call %d count %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     *(int32_t *)self->pad_copy_kernel);
}
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16 && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_copy_user == self->pad_outer && self->pad_command == 0x8010480c &&
 self->pad_copy_size == 16/ {
 printf("%6d %d %s pad-selector tid %d call %d selector %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     ((uint32_t *)self->pad_copy_kernel)[1]);
}
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16 && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_copy_user == self->pad_outer && self->pad_command == 0x8010480f &&
 self->pad_copy_size == 16/ {
 self->pad_idle = ((uint64_t *)self->pad_copy_kernel)[0];
 printf("%6d %d %s pad-selector tid %d call %d selector %u\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     ((uint32_t *)self->pad_copy_kernel)[2]);
}
fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16 && arg1 == 0 &&
 self->pad_idle != 0 && self->pad_copy_user == self->pad_idle && self->pad_copy_size == 8/ {
 printf("%6d %d %s pad-count tid %d call %d count %u\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     *(uint64_t *)self->pad_copy_kernel);
}
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16 && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_copy_user == self->pad_outer && self->pad_command == 0x80084809 &&
 self->pad_copy_size == 8/ {
 printf("%6d %d %s pad-selector tid %d call %d selector %u\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     *(uint32_t *)self->pad_copy_kernel);
 printf("%6d %d %s pad-level tid %d call %d level %u\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     ((uint8_t *)self->pad_copy_kernel)[4]);
}
/* READ SysCore GET_DEVICE_INFO header (s27-mbus.md). Device key is private;
 * expose only the bus/selector needed to identify an unadmitted form. */
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && self->pad_raw && self->pad_copies <= 16 && arg1 == 0 && self->pad_dev == "mbus" &&
 self->pad_copy_user == self->pad_outer && self->pad_command == 0xc0288c01 &&
 self->pad_copy_size == 40/ {
 printf("%6d %d %s pad-selector tid %d call %d selector %u\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     ((uint32_t *)self->pad_copy_kernel)[2]);
 printf("%6d %d %s pad-bus tid %d call %d bus %u\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     ((uint32_t *)self->pad_copy_kernel)[3]);
}
fbt:kernel:copyin_*smap_*:return, fbt:kernel:copyout_*smap_*:return {
 self->pad_copy_active = 0; self->pad_copy_kernel = 0;
 self->pad_copy_user = 0; self->pad_copy_size = 0;
}
syscall:orbis:open:return, syscall:orbis:orbis_ioctl:return, syscall:orbis:read:return
/self->pad_active/ {
 @pad_device_counts[pid, self->pad_dev, probefunc == "orbis_ioctl" ? "ioctl" : probefunc,
     self->pad_command, execname, stringof(curthread->td_name), self->pad_pc,
     probefunc == "open" && errno == 0 ? 0 : (int)arg0, errno] = count();
}
syscall:orbis:open:return, syscall:orbis:orbis_ioctl:return, syscall:orbis:read:return
/self->pad_raw/ {
 printf("%6d %d %s pad-return tid %d call %d dev %s op %s command 0x%x thread \"%s\" pc 0x%x result %d errno %d copies %d undecoded %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     self->pad_dev, probefunc == "orbis_ioctl" ? "ioctl" : probefunc,
     self->pad_command, stringof(curthread->td_name), self->pad_pc,
     probefunc == "open" && errno == 0 ? 0 : (int)arg0, errno,
     self->pad_copies, self->pad_command != 0x80184808 && self->pad_command != 0x8010480c &&
     self->pad_command != 0x8010480f && self->pad_command != 0x80084809);
}
syscall:orbis:open:return, syscall:orbis:orbis_ioctl:return, syscall:orbis:read:return {
 self->pad_active = 0; self->pad_raw = 0; self->pad_pc = 0; self->pad_dev = ""; self->pad_command = 0;
 self->pad_outer = 0; self->pad_focus = 0; self->pad_idle = 0; self->pad_call = 0;
 self->pad_copies = 0; self->pad_copy_active = 0;
}
/* Separate syscall transport/result32 from service method results. Reserve
 * before any copyin so a bad argument still has an enter and return record. */
syscall:orbis:orbis_ipmimgr_call:entry /SCOPE/ {
 pad_ipmi_seen[cpu]++;
 self->pad_ipmi_all = 1; self->pad_ipmi_all_op = arg0;
}
syscall:orbis:orbis_ipmimgr_call:entry /SCOPE && pad_ipmi_used[cpu] < 4096 / $1/ {
 pad_ipmi_used[cpu]++;
 self->pad_ipmi = timestamp; self->pad_ipmi_op = arg0;
 self->pad_ipmi_result = arg2; self->pad_ipmi_endpoint = "unknown";
 self->pad_ipmi_outer = arg3; self->pad_method_result = 0;
 self->pad_result32_valid = 0; self->pad_ipmi_writes = 0;
 printf("%6d %d %s pad-ipmi-enter tid %d call %d op 0x%x pc 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_ipmi, arg0, uregs[R_RIP]);
}
/* A completed outer copy is also visible for rejected/disconnected calls
 * which never enqueue a request. Read only established scalar fields. */
fbt:kernel:copyin_*smap_*:entry /self->pad_ipmi && arg0 == self->pad_ipmi_outer/ {
 self->pad_ipmi_copy = arg1; self->pad_ipmi_copy_size = arg2;
}
fbt:kernel:copyin_*smap_*:return
/self->pad_ipmi_copy != 0 && arg1 == 0 && self->pad_ipmi_copy_size == 48 &&
 (self->pad_ipmi_op == 0x320 || self->pad_ipmi_op == 0x241)/ {
 this->pad_ipmi_words = (uint32_t *)self->pad_ipmi_copy;
 self->pad_method_result = self->pad_ipmi_op == 0x320 ?
     ((uint64_t *)self->pad_ipmi_copy)[4] : 0;
 printf("%6d %d %s pad-ipmi-method tid %d call %d method 0x%x inputs %d outputs %d mode %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_ipmi,
     this->pad_ipmi_words[0],
     self->pad_ipmi_op == 0x320 ? this->pad_ipmi_words[1] : this->pad_ipmi_words[4],
     self->pad_ipmi_op == 0x320 ? this->pad_ipmi_words[2] : 0, this->pad_ipmi_words[10]);
}
fbt:kernel:copyin_*smap_*:return
/self->pad_ipmi_copy != 0 && arg1 == 0 &&
 ((self->pad_ipmi_op == 0x251 && self->pad_ipmi_copy_size == 40) ||
  ((self->pad_ipmi_op == 0x252 || self->pad_ipmi_op == 0x253) && self->pad_ipmi_copy_size == 32) ||
  (self->pad_ipmi_op == 0x254 && self->pad_ipmi_copy_size == 24))/ {
 printf("%6d %d %s pad-ipmi-queue tid %d call %d index %d bytes %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_ipmi,
     *(uint32_t *)self->pad_ipmi_copy,
     ((uint64_t *)self->pad_ipmi_copy)[self->pad_ipmi_op == 0x253 || self->pad_ipmi_op == 0x254 ? 2 : 3]);
}
fbt:kernel:copyin_*smap_*:return { self->pad_ipmi_copy = 0; self->pad_ipmi_copy_size = 0; }
/* Capture result channels from the actual successful copyout. On a failed
 * syscall a stale user word is never presented as a valid method result. */
fbt:kernel:copyout_*smap_*:entry
/self->pad_ipmi && arg2 == 4 &&
 (arg1 == self->pad_ipmi_result || (self->pad_method_result != 0 && arg1 == self->pad_method_result))/ {
 self->pad_ipmi_writes++;
}
fbt:kernel:copyout_*smap_*:entry
/self->pad_ipmi && arg2 == 4 && self->pad_ipmi_writes <= 16 &&
 (arg1 == self->pad_ipmi_result || (self->pad_method_result != 0 && arg1 == self->pad_method_result))/ {
 self->pad_ipmi_write = 1;
 self->pad_ipmi_write_method = arg1 == self->pad_method_result;
 /* Creation's result word is a KID, not a status. Withhold its value. */
 self->pad_ipmi_write_value = self->pad_ipmi_op == 0 || self->pad_ipmi_op == 2 ||
     self->pad_ipmi_op == 4 ? 0 : *(int32_t *)arg0;
}
fbt:kernel:copyout_*smap_*:return /self->pad_ipmi_write/ {
 printf("%6d %d %s pad-ipmi-write tid %d call %d method %d value %d error %d redacted %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_ipmi,
     self->pad_ipmi_write_method, self->pad_ipmi_write_value, (int)arg1,
     self->pad_ipmi_op == 0 || self->pad_ipmi_op == 2 || self->pad_ipmi_op == 4);
 self->pad_result32_valid = !self->pad_ipmi_write_method && arg1 == 0 ? 1 : self->pad_result32_valid;
}
fbt:kernel:copyout_*smap_*:return {
 self->pad_ipmi_write = 0; self->pad_ipmi_write_method = 0; self->pad_ipmi_write_value = 0;
}
syscall:orbis:orbis_ipmimgr_call:return /self->pad_ipmi_all/ {
 @pad_ipmi_syscalls[self->pad_ipmi_all_op, errno] = count();
}
syscall:orbis:orbis_ipmimgr_call:return /self->pad_ipmi/ {
 printf("%6d %d %s pad-ipmi-return tid %d call %d op 0x%x endpoint %s result %d errno %d result32_valid %d writes %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_ipmi,
     self->pad_ipmi_op, self->pad_ipmi_endpoint, (int)arg0, errno,
     self->pad_result32_valid, self->pad_ipmi_writes);
}
syscall:orbis:orbis_ipmimgr_call:return {
 self->pad_ipmi = 0; self->pad_ipmi_op = 0; self->pad_ipmi_all = 0; self->pad_ipmi_all_op = 0;
 self->pad_ipmi_result = 0; self->pad_ipmi_endpoint = "";
 self->pad_ipmi_outer = 0; self->pad_method_result = 0; self->pad_result32_valid = 0;
 self->pad_ipmi_writes = 0;
 self->pad_ipmi_copy = 0; self->pad_ipmi_copy_size = 0;
 self->pad_ipmi_write = 0; self->pad_ipmi_write_method = 0; self->pad_ipmi_write_value = 0;
}
/* Both available FBT entry probes run with the transport domain locked.
 * ipmi_enqueue is non-failing: source at 0ad5057 assigns ++d->sequence before
 * publication. Reserve that same next sequence at entry; the finish probe
 * reports its actual stored value. No return probe or retained pointer is
 * needed (LLVM tail calls leave no ipmi_enqueue:return probe in this module).
 * Sync method lives in the validated wire header, not r->method (async only).
 * Endpoints for calls that never enqueue/finish stay explicitly unknown. */
fbt:orbis:ipmi_enqueue:entry /SCOPE/ {
 pad_request_seen[cpu]++;
 this->pad_request = (struct ipmi_request *)arg0;
 this->pad_endpoint = stringof(this->pad_request->server->name);
 self->pad_ipmi_endpoint = ENDPOINT;
 self->pad_req_seq = this->pad_request->server->owner->domain->sequence + 1;
 self->pad_req_kind = this->pad_request->kind;
 self->pad_req_valid = self->pad_req_kind == 0x8051 || self->pad_req_kind == 0x8041 ||
     self->pad_req_kind == 0x53 || self->pad_req_kind == 0x43;
 self->pad_req_method = self->pad_req_kind == 0x8051 || self->pad_req_kind == 0x8041 ?
     ((uint32_t *)this->pad_request->wire)[3] : this->pad_request->method;
 self->pad_req_bytes = this->pad_request->length;
 @pad_ipmi_requests[self->pad_ipmi_endpoint, self->pad_req_kind,
     self->pad_req_valid, self->pad_req_method] = count();
}
fbt:orbis:ipmi_enqueue:entry
/SCOPE && pad_request_used[cpu] < 4096 / $1 &&
 pad_request_key_used[cpu, self->pad_ipmi_endpoint, self->pad_req_kind, self->pad_req_method] < 16/ {
 pad_request_used[cpu]++;
 pad_request_key_used[cpu, self->pad_ipmi_endpoint, self->pad_req_kind, self->pad_req_method]++;
 pad_request_traced[self->pad_req_seq] = 1;
 printf("%6d %d %s pad-ipmi-request tid %d call %d seq %d endpoint %s kind 0x%x method_valid %d method 0x%x bytes %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_ipmi,
     self->pad_req_seq, self->pad_ipmi_endpoint, self->pad_req_kind,
     self->pad_req_valid, self->pad_req_method, self->pad_req_bytes);
}
fbt:orbis:ipmi_finish:entry /SCOPE/ {
 pad_finish_seen[cpu]++;
 this->pad_request = (struct ipmi_request *)arg0;
 this->pad_endpoint = stringof(this->pad_request->server->name);
 self->pad_ipmi_endpoint = ENDPOINT;
 self->pad_finish_seq = this->pad_request->sequence;
 self->pad_finish_terminal = this->pad_request->state == 3 || this->pad_request->state == 4;
 self->pad_finish_kind = this->pad_request->kind;
 self->pad_finish_valid = self->pad_finish_kind == 0x8051 || self->pad_finish_kind == 0x8041 ||
     self->pad_finish_kind == 0x53 || self->pad_finish_kind == 0x43;
 self->pad_finish_method = self->pad_finish_kind == 0x8051 || self->pad_finish_kind == 0x8041 ?
     ((uint32_t *)this->pad_request->wire)[3] : this->pad_request->method;
}
fbt:orbis:ipmi_finish:entry /SCOPE && !self->pad_finish_terminal/ {
 @pad_ipmi_finishes[self->pad_ipmi_endpoint, self->pad_finish_kind,
     self->pad_finish_valid, self->pad_finish_method, (int)arg1, (int)arg2] = count();
}
/* A traced request reserves its completion record, across CPUs and threads.
 * No independent finish cap can manufacture unmatched completion windows.
 * The map has at most 4096 reservations; terminal completion releases one. */
fbt:orbis:ipmi_finish:entry
/SCOPE && !self->pad_finish_terminal && pad_request_traced[self->pad_finish_seq]/ {
 pad_finish_used[cpu]++;
 pad_request_traced[self->pad_finish_seq] = 0;
 printf("%6d %d %s pad-ipmi-finish tid %d call %d seq %d endpoint %s error %d method_result %d terminal_before %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_ipmi,
     self->pad_finish_seq, self->pad_ipmi_endpoint, (int)arg1, (int)arg2, self->pad_finish_terminal);
}

END {
 printa("pad-device-count pid %d dev %s op %s command 0x%x proc %s thread \"%s\" pc 0x%x result %d errno %d count %@d\n", @pad_device_counts);
 printa("pad-copy-count dev %s command 0x%x direction %s outer %d bytes %d error %d count %@d\n", @pad_copy_counts);
 printa("pad-copy-attempt-count dev %s command 0x%x direction %s outer %d bytes %d count %@d\n", @pad_copy_attempts);
 printa("pad-ipmi-request-count endpoint %s kind 0x%x method_valid %d method 0x%x count %@d\n", @pad_ipmi_requests);
 printa("pad-ipmi-finish-count endpoint %s kind 0x%x method_valid %d method 0x%x error %d method_result %d count %@d\n", @pad_ipmi_finishes);
 printa("pad-ipmi-syscall-count op 0x%x errno %d count %@d\n", @pad_ipmi_syscalls);
 printa("pad-budget-unused %@d\n", @pad_unused);
 printf("pad-observation-end\n");
}
'''
    # Capture authored data before the kernel frees its copyout buffer. These
    # reservations are independent of the busy general syscall/copy budget.
    marker = 'fbt:kernel:copyin_*smap_*:return, fbt:kernel:copyout_*smap_*:return {\n self->pad_copy_active = 0;'
    d = d.replace(marker, sample_copies() + '\n' +
                  (native_privilege_copies() if native_controls else '') + marker)
    marker = 'syscall:orbis:open:return, syscall:orbis:orbis_ioctl:return, syscall:orbis:read:return {\n self->pad_active = 0;'
    d = d.replace(marker, sample_returns() + '\n' +
                  (native_privilege_returns() if native_controls else '') + marker)
    # CPU counters measure raw reservations; count aggregations are uncapped.
    d = d.replace(' printa("pad-budget-unused %@d\\n", @pad_unused);', '''
 printa("pad-budget class %s cpu %d seen %@d\\n", @pad_seen_totals);
 printa("pad-budget class %s cpu %d admitted %@d\\n", @pad_used_totals);''')
    for prefix, label in (('pad', 'device'), ('pad_ipmi', 'syscall'),
                          ('pad_request', 'request'), ('pad_finish', 'finish')):
        d = d.replace(f'{prefix}_seen[cpu]++;',
                      f'{prefix}_seen[cpu]++; @pad_seen_totals["{label}", cpu] = count();')
        d = d.replace(f'{prefix}_used[cpu]++;',
                      f'{prefix}_used[cpu]++; @pad_used_totals["{label}", cpu] = count();')
    return d.replace('SCOPE', SCOPE).replace('ENDPOINT', endpoint('this->pad_endpoint'))


def native_privilege_copies():
    return r'''
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_command == 0x80084809 && self->pad_copy_user == self->pad_outer &&
 self->pad_copy_size == 8/ {
 self->pad_native_privilege = 1;
 self->pad_native_selector = *(uint32_t *)self->pad_copy_kernel;
 self->pad_native_level = ((uint32_t *)self->pad_copy_kernel)[1];
}
'''


def native_privilege_returns():
    return r'''
syscall:orbis:orbis_ioctl:return /self->pad_native_privilege/ {
 @pad_native_privilege_seen[pid] = count();
}
syscall:orbis:orbis_ioctl:return
/self->pad_native_privilege && pad_native_privilege_used[cpu] < (64 / $1 > 0 ? 64 / $1 : 1)/ {
 pad_native_privilege_used[cpu]++;
 @pad_native_privilege_admitted[pid] = count();
 printf("%6d %d %s pad-native-privilege selector %u level %u result %d errno %d\n",
     (timestamp-t0)/1000000, pid, execname, self->pad_native_selector,
     self->pad_native_level, (int)arg0, errno);
}
syscall:orbis:orbis_ioctl:return {
 self->pad_native_privilege = 0; self->pad_native_selector = 0; self->pad_native_level = 0;
}
END {
 printa("pad-native-privilege-budget pid %d seen %@d\n", @pad_native_privilege_seen);
 printa("pad-native-privilege-budget pid %d admitted %@d\n", @pad_native_privilege_admitted);
}
'''


def sample_copies():
    """Only the 48-byte raw-read outer identifies these nested copyouts.

    Print completed headers while their kernel source is live; the parser
    publishes them only after a matching successful syscall return. Unroll
    the ABI's maximum 64 samples because this DTrace has no bounded loops.
    Never dereference a retained kernel buffer at syscall return.
    """
    d = r'''
self uint32_t pad_sample_last_key;
self uint32_t pad_sample_last_conversion;
self int pad_sample_last_seen;
fbt:kernel:copyin_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_command == 0x8030482e && self->pad_copy_user == self->pad_outer &&
 self->pad_copy_size == 48/ {
 self->pad_sample_ptr = ((uint64_t *)self->pad_copy_kernel)[1];
 self->pad_key_ptr = ((uint64_t *)self->pad_copy_kernel)[3];
 self->pad_conversion_ptr = ((uint64_t *)self->pad_copy_kernel)[4];
 self->pad_sample_requested = ((uint32_t *)self->pad_copy_kernel)[4];
 self->pad_sample_flags = ((uint32_t *)self->pad_copy_kernel)[10];
}
fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_command == 0x8030482e && self->pad_sample_ptr != 0 &&
 self->pad_copy_user == self->pad_sample_ptr && self->pad_copy_size >= 168 &&
 self->pad_copy_size <= 10752 && self->pad_copy_size % 168 == 0/ {
 self->pad_sample_copied = self->pad_copy_size / 168;
}
fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_command == 0x8030482e && self->pad_sample_ptr != 0 &&
 self->pad_copy_user == self->pad_sample_ptr && self->pad_sample_copied > 0 &&
 self->pad_copy_size == self->pad_sample_copied * 168/ {
 @pad_sample_seen["positive-copy", cpu] = count();
}
fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_command == 0x8030482e && self->pad_sample_ptr != 0 &&
 self->pad_copy_user == self->pad_sample_ptr && self->pad_sample_copied > 0 &&
 self->pad_copy_size == self->pad_sample_copied * 168 &&
 pad_sample_used[cpu] < (256 / $1 > 0 ? 256 / $1 : 1)/ {
 pad_sample_used[cpu]++;
 @pad_sample_admitted["positive-copy", cpu] = count();
 self->pad_sample_reserved = 1;
}
'''
    for index in range(64):
        d += r'''
fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_sample_reserved &&
 self->pad_copy_user == self->pad_sample_ptr && self->pad_sample_copied > INDEX &&
 self->pad_copy_size == self->pad_sample_copied * 168/ {
 this->pad_header = (uint32_t *)(self->pad_copy_kernel + OFFSET);
 printf("%6d %d %s pad-sample-copy tid %d call %d index INDEX w0 %08x w1 %08x w2 %08x w3 %08x w4 %08x w5 %08x\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call,
     this->pad_header[0], this->pad_header[1], this->pad_header[2],
     this->pad_header[3], this->pad_header[4], this->pad_header[5]);
}
'''.replace('INDEX', str(index)).replace('OFFSET', str(index * 168))
    return d + r'''
fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_command == 0x8030482e && self->pad_key_ptr != 0 &&
 self->pad_copy_user == self->pad_key_ptr && self->pad_copy_size == 4/ {
 self->pad_sample_key = *(uint32_t *)self->pad_copy_kernel;
 self->pad_sample_key_valid = 1;
}
fbt:kernel:copyout_*smap_*:return
/self->pad_copy_active && arg1 == 0 && self->pad_dev == "hid" &&
 self->pad_command == 0x8030482e && self->pad_conversion_ptr != 0 &&
 self->pad_copy_user == self->pad_conversion_ptr && self->pad_copy_size == 4/ {
 self->pad_sample_conversion = *(uint32_t *)self->pad_copy_kernel;
 self->pad_sample_conversion_valid = 1;
}
'''


def sample_returns():
    return r'''
/* Empty polls cannot exhaust the positive sample budget. Retain the first
 * successful empty poll per thread and changes of the two output scalars. */
syscall:orbis:orbis_ioctl:return
/self->pad_active && self->pad_dev == "hid" && self->pad_command == 0x8030482e &&
 errno == 0 && (int)arg0 == 0 && self->pad_sample_key_valid && self->pad_sample_conversion_valid &&
 (!self->pad_sample_last_seen || self->pad_sample_last_key != self->pad_sample_key ||
  self->pad_sample_last_conversion != self->pad_sample_conversion)/ {
 @pad_sample_seen["empty-change", cpu] = count();
 self->pad_sample_empty = 1;
}
syscall:orbis:orbis_ioctl:return
/self->pad_sample_empty && pad_sample_empty_used[cpu] < (64 / $1 > 0 ? 64 / $1 : 1)/ {
 pad_sample_empty_used[cpu]++;
 @pad_sample_admitted["empty-change", cpu] = count();
 self->pad_sample_reserved = 1;
}
syscall:orbis:orbis_ioctl:return
/self->pad_active && self->pad_dev == "hid" && self->pad_command == 0x8030482e &&
 errno == 0 && (int)arg0 == 0 && self->pad_sample_key_valid && self->pad_sample_conversion_valid/ {
 self->pad_sample_last_seen = 1;
 self->pad_sample_last_key = self->pad_sample_key;
 self->pad_sample_last_conversion = self->pad_sample_conversion;
}
syscall:orbis:orbis_ioctl:return /self->pad_sample_reserved/ {
 printf("%6d %d %s pad-sample-return tid %d call %d result %d errno %d copied %d requested %d flags %u key_valid %d key %u conversion_valid %d conversion %u pc 0x%x thread \"%s\"\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->pad_call, (int)arg0, errno,
     self->pad_sample_copied, self->pad_sample_requested, self->pad_sample_flags,
     self->pad_sample_key_valid, self->pad_sample_key,
     self->pad_sample_conversion_valid, self->pad_sample_conversion,
     self->pad_pc, stringof(curthread->td_name));
}
syscall:orbis:orbis_ioctl:return {
 self->pad_sample_ptr = 0; self->pad_key_ptr = 0; self->pad_conversion_ptr = 0;
 self->pad_sample_requested = 0; self->pad_sample_flags = 0;
 self->pad_sample_copied = 0; self->pad_sample_reserved = 0; self->pad_sample_empty = 0;
 self->pad_sample_key = 0; self->pad_sample_key_valid = 0;
 self->pad_sample_conversion = 0; self->pad_sample_conversion_valid = 0;
}
END {
 printa("pad-sample-budget class %s cpu %d seen %@d\n", @pad_sample_seen);
 printa("pad-sample-budget class %s cpu %d admitted %@d\n", @pad_sample_admitted);
}
'''


def summarize(text):
    """Prefer uncapped D counts; join bounded details by call/request identity.

    Only module basenames and relative offsets leave the private trace. Raw PCs,
    PIDs/TIDs, handles and arbitrary endpoint names are withheld. Authored
    raw-pad headers/scalars are the explicit content exception (VM only).
    """
    text = text.replace('\r', '')
    maps = {}
    for match in re.finditer(
            r'^\s*\d+ (\d+) \S+ map handle \d+ (\S+) base (0x[\da-fA-F]+) '
            r'text (0x[\da-fA-F]+)-(0x[\da-fA-F]+)$', text, re.M):
        pid, path, base, low, high = match.groups()
        name = PurePosixPath(path).name
        if re.fullmatch(r'[A-Za-z0-9_.-]{1,128}', name):
            maps.setdefault(pid, set()).add((int(low, 16), int(high, 16), int(base, 16), name))

    def caller(pid, pc):
        if pc is None:
            return 'unavailable'
        address = int(pc, 16)
        candidates = {(name, address-base) for low, high, base, name in maps.get(pid, ())
                      if low <= address < high and address >= base}
        if len(candidates) != 1:
            return 'unavailable' if not candidates else 'ambiguous'
        name, offset = candidates.pop()
        return f'{name}+{hex(offset)}'

    def ep(value):
        return value if value in ENDPOINTS else 'other'

    def method(f):
        return hex(int(f['method'], 16)) if int(f['method_valid']) else 'unavailable'

    def operation(f, entry, pid, proc):
        dev, op = f['dev'], f['op']
        if dev not in ('hid', 'mbus') or op not in ('open', 'ioctl', 'read'):
            raise ValueError('unrecognized operation')
        command = f.get('command', entry.get('command'))
        command = hex(int(command, 16)) if command is not None else 'unavailable'
        thread = f.get('thread', entry.get('thread', 'unavailable'))
        # Names belong to the selected VM services, not hardware/user records.
        if not re.fullmatch(r'[A-Za-z0-9_. /:-]{1,64}', thread):
            thread = 'unavailable'
        if not re.fullmatch(r'[A-Za-z0-9_.-]{1,32}', proc):
            proc = 'unavailable'
        cmd = f' cmd {command}' if op == 'ioctl' else ''
        return (f'{dev} {op}{cmd} proc {proc} thread {thread} '
                f'caller {caller(pid, f.get("pc", entry.get("pc")))} '
                f'result {int(f["result"])} errno {int(f["errno"])}')

    def copy_key(f, entry, *, completed):
        dev = f.get('dev', entry.get('dev', 'unavailable'))
        command = f.get('command', entry.get('command'))
        command = hex(int(command, 16)) if command is not None else 'unavailable'
        direction, outer, size = f['direction'], int(f['outer']), int(f['bytes'])
        if (dev not in ('hid', 'mbus', 'unavailable') or
                direction not in ('copyin', 'copyout') or outer not in (0, 1) or size < 0):
            raise ValueError('unrecognized copy')
        error = int(f['error']) if completed else 'unavailable'
        return (f'{dev} cmd {command} direction {direction} '
                f'class {"outer" if outer else "nested"} bytes {size} error {error}')

    control_fields = {'0x80184808': ('selector', 'count'),
                      '0x8010480c': ('selector',),
                      '0x8010480f': ('selector', 'count'),
                      '0x80084809': ('selector', 'level')}
    calls, requests, budgets = {}, {}, {}
    sample_copies, sample_returns_seen, sample_budgets = {}, {}, {}
    operations, methods, outcomes, queues = Counter(), Counter(), Counter(), Counter()
    controls, mbus_controls = Counter(), Counter()
    all_operations, all_methods, all_syscalls = Counter(), Counter(), Counter()
    copies, all_copies, attempted_copies = Counter(), Counter(), Counter()
    copy_counts, all_copy_counts, copy_attempt_counts = Counter(), Counter(), Counter()
    copy_attempt_count = copy_return_count = 0
    issues = Counter()
    configured = ended = aggregate_mode = False
    aggregate_seen = set()
    for line in text.splitlines():
        if line.startswith('pad-config '):
            configured = True
            aggregate_mode = 'aggregates uncapped' in line
        if line == 'pad-observation-end':
            ended = True
        if re.search(r'dtrace:.*(error|drop|fault|failed|invalid|abort)', line, re.I):
            issues['dtrace_diagnostics'] += 1
        budget = re.fullmatch(r'pad-budget class (device|syscall|request|finish) cpu (\d+) '
                              r'(seen|admitted) (\d+)', line)
        if budget:
            label, cpu, kind, count = budget.groups()
            budgets.setdefault((label, cpu), {})[kind] = int(count)
        budget = re.fullmatch(r'pad-sample-budget class (positive-copy|empty-change) cpu (\d+) '
                              r'(seen|admitted) (\d+)', line)
        if budget:
            label, cpu, kind, count = budget.groups()
            sample_budgets.setdefault((label, cpu), {})[kind] = int(count)
        aggregate = re.fullmatch(r'(pad-(?:device|copy|copy-attempt|ipmi-request|ipmi-finish|ipmi-syscall)-count) (.*)', line)
        record = re.fullmatch(r'\s*\d+ (\d+) (\S+) (pad-[a-z0-9-]+) (.*)', line)
        if not aggregate and not record:
            continue
        pid, proc, event, fields = ('', '', *aggregate.groups()) if aggregate else record.groups()
        try:
            words = shlex.split(fields)
            f = dict(zip(words[::2], words[1::2]))
            if len(words) % 2 or len(f)*2 != len(words):
                raise ValueError('malformed fields')
            if aggregate:
                n = int(f['count'])
                if n < 0:
                    raise ValueError('negative count')
                aggregate_seen.add(event)
                if event == 'pad-device-count':
                    all_operations[operation(f, {}, f['pid'], f['proc'])] += n
                elif event in ('pad-copy-count', 'pad-copy-attempt-count'):
                    detail = copy_key(f, {}, completed=event == 'pad-copy-count')
                    if event == 'pad-copy-attempt-count':
                        copy_attempt_counts[detail] += n
                        attempted_copies[f['direction'] + '_attempted_bytes'] += int(f['bytes'])*n
                        copy_attempt_count += n
                    else:
                        all_copy_counts[detail] += n
                        all_copies[f['direction'] + '_attempted_bytes'] += int(f['bytes'])*n
                        copy_return_count += n
                        if int(f['error']):
                            all_copies['failed_attempts'] += n
                elif event == 'pad-ipmi-request-count':
                    all_methods[f'{ep(f["endpoint"])} kind {hex(int(f["kind"], 16))} method {method(f)}'] += n
                elif event == 'pad-ipmi-finish-count':
                    all_methods[f'{ep(f["endpoint"])} method {method(f)} error {int(f["error"])} result {int(f["method_result"])}'] += n
                else:
                    all_syscalls[f'op {hex(int(f["op"], 16))} errno {int(f["errno"])}'] += n
                continue
            key = (pid, int(f['tid']), int(f['call']))
            if event == 'pad-sample-copy':
                index = int(f['index'])
                if not 0 <= index < 64 or any(not re.fullmatch(r'[0-9a-fA-F]{8}', f[f'w{i}'])
                                             for i in range(6)):
                    raise ValueError('invalid authored header')
                header = struct.pack('<6I', *(int(f[f'w{i}'], 16) for i in range(6)))
                headers = sample_copies.setdefault(key, {})
                if index in headers:
                    issues['duplicate_sample_headers'] += 1
                headers[index] = header
            elif event == 'pad-sample-return':
                result, error = int(f['result']), int(f['errno'])
                copied, requested, flags = (int(f[n]) for n in ('copied', 'requested', 'flags'))
                if (not -1 <= result <= 64 or not 0 <= copied <= 64 or
                        not 1 <= requested <= 64 or not 0 <= flags <= 0xffffffff or
                        any(int(f[n]) not in (0, 1) for n in ('key_valid', 'conversion_valid')) or
                        any(not 0 <= int(f[n]) <= 0xffffffff for n in ('key', 'conversion'))):
                    raise ValueError('invalid authored sample return')
                thread = f['thread']
                if not re.fullmatch(r'[A-Za-z0-9_. /:-]{1,64}', thread):
                    thread = 'unavailable'
                if key in sample_returns_seen:
                    issues['duplicate_sample_returns'] += 1
                sample_returns_seen[key] = dict(
                    trace_ms=int(line.split()[0]), proc=proc if re.fullmatch(r'[A-Za-z0-9_.-]{1,32}', proc) else 'unavailable',
                    thread=thread, caller=caller(pid, f.get('pc')), result=result, errno=error,
                    copied=copied, requested=requested, flags=flags,
                    device_key=int(f['key']) if int(f['key_valid']) else None,
                    conversion=int(f['conversion']) if int(f['conversion_valid']) else None)
            elif event in ('pad-enter', 'pad-ipmi-enter'):
                if key in calls:
                    issues['duplicate_entries'] += 1
                calls[key] = f
            elif event in ('pad-return', 'pad-ipmi-return'):
                entry = calls.pop(key, None)
                if entry is None:
                    issues['orphan_returns'] += 1
                if event == 'pad-return':
                    operations[operation(f, entry or {}, pid, proc)] += 1
                    entry = entry or {}
                    command = f.get('command', entry.get('command'))
                    command = hex(int(command, 16)) if command is not None else 'unavailable'
                    if f['dev'] == 'hid' and f['op'] == 'ioctl' and command in control_fields:
                        scalars = ' '.join(f'{name} {entry.get(name, "unavailable")}'
                                           for name in control_fields[command])
                        controls[f'hid cmd {command} {scalars} '
                                 f'result {int(f["result"])} errno {int(f["errno"])}'] += 1
                    if f['dev'] == 'mbus' and f['op'] == 'ioctl' and command == '0xc0288c01':
                        scalars = ' '.join(f'{name} {entry.get(name, "unavailable")}'
                                           for name in ('bus', 'selector'))
                        mbus_controls[f'mbus cmd {command} {scalars} '
                                      f'result {int(f["result"])} errno {int(f["errno"])}'] += 1
                    if int(f['copies']) > COPIES:
                        issues['copy_limit_operations'] += 1
                else:
                    if int(f.get('writes', 0)) > COPIES:
                        issues['ipmi_write_limit_operations'] += 1
                    entry = entry or {}
                    endpoint_name = ep(entry.get('endpoint', f['endpoint']))
                    # These operations carry/reply to methods. Poll, connect,
                    # metadata and queue operations do not themselves have one.
                    needs_method = int(f['op'], 16) in (0x320, 0x241, 0x232, 0x242, 0x243, 0x444)
                    m = entry.get('method', 'unavailable' if needs_method else 'not-applicable')
                    outcomes[f'{endpoint_name} op {hex(int(f["op"], 16))} method {m} '
                             f'errno {int(f["errno"])} result32 {entry.get("result32", "unavailable")} '
                             f'method_result {entry.get("method_result", "unavailable")}'] += 1
            elif event in ('pad-selector', 'pad-count', 'pad-level', 'pad-bus'):
                name = event.removeprefix('pad-')
                value = int(f[name])
                if key in calls:
                    calls[key][name] = value
                else:
                    issues['orphan_controls'] += 1
            elif event == 'pad-ipmi-method':
                if key in calls:
                    calls[key]['method'] = hex(int(f['method'], 16))
            elif event == 'pad-ipmi-write':
                if key in calls and int(f['error']) == 0:
                    channel = 'method_result' if int(f['method']) else 'result32'
                    calls[key][channel] = 'redacted' if int(f.get('redacted', 0)) else int(f['value'])
            elif event == 'pad-ipmi-queue':
                queues[f'index {int(f["index"])} bytes {int(f["bytes"])}'] += 1
            elif event == 'pad-copy':
                detail = copy_key(f, calls.get(key, {}), completed=True)
                copy_counts[detail] += 1
                copies[f['direction'] + '_attempted_bytes'] += int(f['bytes'])
                if int(f['error']):
                    copies['failed_attempts'] += 1
            elif event == 'pad-ipmi-request':
                seq, endpoint_name, m = int(f['seq']), ep(f['endpoint']), method(f)
                if seq in requests:
                    issues['duplicate_requests'] += 1
                requests[seq] = (endpoint_name, m, key)
                methods[f'{endpoint_name} kind {hex(int(f["kind"], 16))} method {m}'] += 1
                if key in calls:
                    calls[key]['endpoint'] = endpoint_name
                    if int(f['method_valid']):
                        calls[key]['method'] = m
            elif event == 'pad-ipmi-finish' and not int(f['terminal_before']):
                request = requests.pop(int(f['seq']), None)
                if request is None:
                    issues['orphan_finishes'] += 1
                else:
                    endpoint_name, m, origin = request
                    methods[f'{endpoint_name} method {m} error {int(f["error"])} result {int(f["method_result"])}'] += 1
                    for related in (origin, key):
                        entry = calls.get(related)
                        if entry is not None and int(entry.get('op', '0'), 16) in (0x320, 0x241, 0x232, 0x242, 0x243, 0x444):
                            entry['endpoint'] = endpoint_name
                            if m != 'unavailable':
                                entry['method'] = m
                            # This is the transport's terminal method result,
                            # distinct from an observed result32 copyout.
                            if int(f['error']) == 0:
                                entry['method_result'] = int(f['method_result'])
        except (KeyError, ValueError):
            issues['malformed_records'] += 1
    authored_samples = []
    for key, record in sample_returns_seen.items():
        headers = sample_copies.pop(key, {})
        if record['errno'] or record['result'] < 0:
            issues['sample_failed_returns'] += 1
            continue
        count = record['result']
        if (record['copied'] != count or count > record['requested'] or
                set(headers) != set(range(count)) or record['device_key'] is None or
                record['conversion'] is None):
            issues['incomplete_sample_returns'] += 1
        record['headers'] = [dict(index=index, bytes_0_23=header.hex(),
                                  timestamp_us=int.from_bytes(header[:8], 'little'),
                                  word_8=hex(int.from_bytes(header[8:12], 'little')),
                                  buttons=hex(int.from_bytes(header[12:16], 'little')))
                             for index, header in sorted(headers.items()) if index < count]
        authored_samples.append(record)
    if sample_copies:
        issues['sample_copies_without_return'] += len(sample_copies)
    sample_totals = {}
    for (label, _), counts in sample_budgets.items():
        total = sample_totals.setdefault(label, dict(seen=0, admitted=0))
        for kind, count in counts.items():
            total[kind] += count
        if counts.get('seen', 0) < counts.get('admitted', 0):
            issues['invalid_sample_budgets'] += 1
    totals = {}
    for (label, _), counts in budgets.items():
        total = totals.setdefault(label, dict(seen=0, admitted=0))
        for kind, count in counts.items():
            total[kind] += count
        if counts.get('seen', 0) < counts.get('admitted', 0):
            issues['invalid_budgets'] += 1
    if not configured:
        issues['missing_config'] += 1
    if not ended:
        issues['missing_end'] += 1
    have_counts = aggregate_mode and ended or bool(aggregate_seen)
    if 'pad-copy-attempt-count' in aggregate_seen:
        # Assembly faults can leave via a shared epilogue outside the selected
        # function's return probes. Count entry attempts independently, expose
        # missing returns, and never equate that gap with a successful copy.
        for key, value in attempted_copies.items():
            all_copies[key] = value
    known_attempts = aggregate_mode and ended or 'pad-copy-attempt-count' in aggregate_seen
    known_returns = aggregate_mode and ended or 'pad-copy-count' in aggregate_seen
    suppressed = sum(max(0, x['seen'] - x['admitted']) for x in totals.values())
    return dict(evidence='OpenProspero VM metadata; not console hardware evidence',
                operations=dict(sorted((all_operations if have_counts else operations).items())),
                operations_source='dtrace-aggregations' if have_counts else 'bounded-raw-records',
                aggregation_tail_complete=bool(have_counts and ended and not issues['dtrace_diagnostics']
                                               and not issues['malformed_records']),
                ipmi=dict(sorted((all_methods if have_counts else methods).items())),
                ipmi_syscalls=dict(sorted(all_syscalls.items())),
                ipmi_calls=dict(sorted(outcomes.items())), ipmi_queues=dict(sorted(queues.items())),
                ipmi_calls_source='bounded calls; method/result correlation where observed',
                hid_controls=dict(sorted(controls.items())),
                hid_controls_source='bounded calls; unavailable marks unobserved scalars',
                mbus_controls=dict(sorted(mbus_controls.items())),
                mbus_controls_source='bounded calls; keys and property payloads omitted',
                authored_samples=sorted(authored_samples, key=lambda r: r['trace_ms']),
                authored_samples_source='OpenProspero copyout headers 0..23 and scalar outputs; successful ioctl returns only',
                authored_sample_budgets=sample_totals,
                copies=dict(all_copies if have_counts else copies),
                copy_counts=dict(sorted((all_copy_counts if have_counts else copy_counts).items())),
                copy_attempt_counts=dict(sorted(copy_attempt_counts.items())),
                copies_source='dtrace-aggregations' if have_counts else 'bounded-raw-records',
                copy_completions=dict(attempts=copy_attempt_count if known_attempts else None,
                                      returns=copy_return_count if known_returns else None,
                                      uncompleted=max(0, copy_attempt_count-copy_return_count)
                                      if known_attempts and known_returns else None),
                budgets=totals, suppressed=suppressed, pending_calls=len(calls),
                pending_requests=len(requests), diagnostics=dict(issues),
                absence_claims_supported=False)
