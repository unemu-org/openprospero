/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * op-1y2.48: NPXS21010 startup, on OpenProspero ONLY, never a retail kernel.
 * $1 is the Sony jail ID (dev deploy observer interface).
 * Preflight in the guest: dtrace -e -s dev_cloud_startup.d JAILID
 * Capture with dev deploy --observer, or directly in prison0 before a restart.
 * Required FBT/CTF: sce_authinfo_policy entry/return and sce_authinfo_policy.
 * Do not enable with -Z: a missing selector probe must fail visibly.
 *
 * Select by the resolved exec policy path, not authid (Party shares it),
 * basename (every title is eboot.bin), or a guessed endpoint name. The census
 * argument distinguishes exec from 607's file-profile queries. Selection is
 * independent of the inner sandbox's jail ID; the path is relative to the
 * verified Sony backing root. Run only one Sony session in this guest.
 *
 * First four new cloud images, first 3 s/4096 syscalls each; additionally
 * 6000 peer create/connect/disconnect calls in the Sony jail or its children.
 * Peer records identify the untagged CloudClientIpmiClient warning's caller.
 * Existing images
 * are deliberately not adopted halfway through startup. A missing SELECT is
 * no observation. BUDGET, ERROR, drops or missing END invalidate a capture.
 * ns= is monotonic; sort records by ns across CPUs before interpreting order.
 * Only names, scalar arguments/statuses and IPMI envelopes are read. No code,
 * stacks, credentials, registry contents or service payloads are copied.
 */
#pragma D option quiet
#pragma D option strsize=256
#pragma D option bufsize=16m
#pragma D option dynvarsize=16m

int selected;
int peers;

BEGIN { printf("CLOUD BEGIN ns=%d jail=%d\n", timestamp, $1); }

fbt:orbis:sce_authinfo_policy:entry
{
    self->cloud_exec = arg2 != 0;
}

fbt:orbis:sce_authinfo_policy:return
/self->cloud_exec && arg1 != 0/
{
    this->pol = (struct sce_authinfo_policy *)arg1;
    this->match = this->pol->path != 0 &&
        stringof(this->pol->path) == "/system/vsh/app/NPXS21010/eboot.bin";
    cloud[pid] = this->match && selected < 4;
    born[pid] = cloud[pid] ? timestamp : 0;
    calls[pid] = 0;
}

fbt:orbis:sce_authinfo_policy:return
/self->cloud_exec && cloud[pid]/
{
    selected++;
    printf("CLOUD SELECT ns=%d pid=%d attempt=%d\n", timestamp, pid, selected);
}

fbt:orbis:sce_authinfo_policy:return
{ self->cloud_exec = 0; }

syscall:orbis::entry
/cloud[pid] && timestamp - born[pid] < 3000000000/
{ calls[pid]++; }

syscall:orbis::entry
/cloud[pid] && timestamp - born[pid] < 3000000000 && calls[pid] >= 4097/
{ printf("CLOUD BUDGET ns=%d pid=%d\n", timestamp, pid); }

syscall:orbis::entry
/cloud[pid] && timestamp - born[pid] < 3000000000 && calls[pid] <= 4096/
{
    self->cloud_call = 1; self->cloud_start = timestamp;
    self->c0 = arg0; self->c1 = arg1; self->c2 = arg2;
    self->c3 = arg3; self->c4 = arg4; self->c5 = arg5;
    printf("CLOUD ENTER ns=%d pid=%d tid=%d fn=%s a=%x,%x,%x,%x,%x,%x\n",
        timestamp, pid, tid, probefunc, arg0, arg1, arg2, arg3, arg4, arg5);
}

/* Creation returns the KID through arg2: join NAME to STATUS by pid/tid. */
syscall:orbis:orbis_ipmimgr_call:entry
/self->cloud_call && (arg0 == 0 || arg0 == 2) && arg3 != 0 && arg4 >= 24/
{
    this->a = (uint64_t *)copyin(arg3, 24);
    printf("CLOUD NAME ns=%d pid=%d tid=%d op=%x name=%s\n",
        timestamp, pid, tid, arg0, copyinstr(this->a[1], 256));
}

/* 400: capture explicit zero versus NULL versus finite discovery budget. */
syscall:orbis:orbis_ipmimgr_call:entry
/self->cloud_call && arg0 == 0x400 && arg3 != 0 && arg4 >= 32/
{
    this->a = (uint64_t *)copyin(arg3, 32);
    self->cloud_handshake = this->a[2]; self->cloud_timeout = this->a[3];
    printf("CLOUD CONNECT ns=%d pid=%d tid=%d kid=%x timeout_null=%d timeout_us=%d\n",
        timestamp, pid, tid, arg1, this->a[3] == 0,
        this->a[3] ? (int64_t)*(uint32_t *)copyin(this->a[3], 4) : -1);
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->cloud_call && arg0 == 0x320 && arg3 != 0 && arg4 >= 48/
{
    this->a = (uint64_t *)copyin(arg3, 48);
    self->cloud_method_result = this->a[4];
    printf("CLOUD INVOKE ns=%d pid=%d tid=%d kid=%x method=%x inputs=%d outputs=%d mode=%d\n",
        timestamp, pid, tid, arg1, (uint32_t)this->a[0],
        (uint32_t)(this->a[0] >> 32), (uint32_t)this->a[1], (uint32_t)this->a[5]);
}

/* Transport success does not imply operation/service success. */
syscall:orbis:orbis_ipmimgr_call:return,
syscall:orbis:orbis_regmgr_call:return
/self->cloud_call && errno == 0 && self->c2 != 0/
{
    printf("CLOUD STATUS ns=%d pid=%d tid=%d fn=%s op=%x kid_or_id=%x status=%x\n",
        timestamp, pid, tid, probefunc, self->c0, self->c1,
        *(uint32_t *)copyin(self->c2, 4));
}

syscall:orbis:orbis_ipmimgr_call:return
/self->cloud_call && self->c0 == 0x400 && errno == 0 && self->cloud_handshake != 0/
{
    printf("CLOUD HANDSHAKE ns=%d pid=%d tid=%d kid=%x answer=%x\n",
        timestamp, pid, tid, self->c1, *(uint32_t *)copyin(self->cloud_handshake, 4));
}

syscall:orbis:orbis_ipmimgr_call:return
/self->cloud_call && self->c0 == 0x400 && self->cloud_timeout != 0/
{
    printf("CLOUD TIMEOUT ns=%d pid=%d tid=%d kid=%x errno=%d remaining_us=%d\n",
        timestamp, pid, tid, self->c1, errno,
        *(uint32_t *)copyin(self->cloud_timeout, 4));
}

syscall:orbis:orbis_ipmimgr_call:return
/self->cloud_call && self->c0 == 0x320 && errno == 0 && self->cloud_method_result != 0/
{
    printf("CLOUD METHOD ns=%d pid=%d tid=%d kid=%x answer=%x\n",
        timestamp, pid, tid, self->c1, *(uint32_t *)copyin(self->cloud_method_result, 4));
}

/* Input words only: exact bandwidth policy request on our kernel. */
syscall:orbis:orbis_netcontrol:entry
/self->cloud_call && arg1 == 0x20000012 && arg2 != 0 && arg3 == 160/
{
    this->w = (uint32_t *)copyin(arg2, 160);
    printf("CLOUD NETPOLICY ns=%d pid=%d tid=%d first=0 w=%x,%x,%x,%x,%x,%x,%x,%x,%x,%x\n", timestamp, pid, tid, this->w[0], this->w[1], this->w[2], this->w[3], this->w[4], this->w[5], this->w[6], this->w[7], this->w[8], this->w[9]);
    printf("CLOUD NETPOLICY ns=%d pid=%d tid=%d first=10 w=%x,%x,%x,%x,%x,%x,%x,%x,%x,%x\n", timestamp, pid, tid, this->w[10], this->w[11], this->w[12], this->w[13], this->w[14], this->w[15], this->w[16], this->w[17], this->w[18], this->w[19]);
    printf("CLOUD NETPOLICY ns=%d pid=%d tid=%d first=20 w=%x,%x,%x,%x,%x,%x,%x,%x,%x,%x\n", timestamp, pid, tid, this->w[20], this->w[21], this->w[22], this->w[23], this->w[24], this->w[25], this->w[26], this->w[27], this->w[28], this->w[29]);
    printf("CLOUD NETPOLICY ns=%d pid=%d tid=%d first=30 w=%x,%x,%x,%x,%x,%x,%x,%x,%x,%x\n", timestamp, pid, tid, this->w[30], this->w[31], this->w[32], this->w[33], this->w[34], this->w[35], this->w[36], this->w[37], this->w[38], this->w[39]);
}

/* File errors need their path to distinguish required input from probing. */
syscall:orbis:open:entry, syscall:orbis:access:entry,
syscall:orbis:dynlib_load_prx:entry
/self->cloud_call && arg0 != 0/
{
    printf("CLOUD PATH ns=%d pid=%d tid=%d fn=%s path=%s\n",
        timestamp, pid, tid, probefunc, copyinstr(arg0, 256));
}

syscall:orbis::return
/self->cloud_call/
{
    printf("CLOUD RETURN ns=%d pid=%d tid=%d fn=%s errno=%d retval_valid=%d retval64=%x us=%d\n",
        timestamp, pid, tid, probefunc, errno, errno == 0,
        errno == 0 ? curthread->td_uretoff.tdu_retval[0] : 0,
        (timestamp - self->cloud_start) / 1000);
    self->cloud_call = 0; self->cloud_handshake = 0;
    self->cloud_timeout = 0; self->cloud_method_result = 0;
}

/* The terminal warning has no PID and may be ShellCore's client. Observe
 * peer transport lifecycle too, without tracing their unrelated hot paths.
 * Already-created peer KIDs may have no NAME record: never guess the name. */
syscall:orbis:orbis_ipmimgr_call:entry
/!cloud[pid] && (curpsinfo->pr_jailid == $1 ||
 (curthread->td_ucred->cr_prison->pr_parent != 0 &&
  curthread->td_ucred->cr_prison->pr_parent->pr_id == $1)) &&
 (arg0 == 0 || arg0 == 2 || arg0 == 0x400 || arg0 == 0x310)/
{
    peers++;
    self->cloud_peer = peers <= 6000;
    self->peer_op = arg0; self->peer_kid = arg1;
    self->peer_result = arg2; self->peer_start = timestamp;
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->cloud_peer/
{
    printf("CLOUD PEER_ENTER ns=%d pid=%d tid=%d comm=%s op=%x kid=%x\n",
        timestamp, pid, tid, execname, arg0, arg1);
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->cloud_peer && (arg0 == 0 || arg0 == 2) && arg3 != 0 && arg4 >= 24/
{
    this->a = (uint64_t *)copyin(arg3, 24);
    printf("CLOUD PEER_NAME ns=%d pid=%d tid=%d op=%x name=%s\n",
        timestamp, pid, tid, arg0, copyinstr(this->a[1], 256));
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->cloud_peer && arg0 == 0x400 && arg3 != 0 && arg4 >= 32/
{
    this->a = (uint64_t *)copyin(arg3, 32);
    self->peer_handshake = this->a[2];
    printf("CLOUD PEER_CONNECT ns=%d pid=%d tid=%d kid=%x timeout_null=%d timeout_us=%d\n",
        timestamp, pid, tid, arg1, this->a[3] == 0,
        this->a[3] ? (int64_t)*(uint32_t *)copyin(this->a[3], 4) : -1);
}

syscall:orbis:orbis_ipmimgr_call:return
/self->cloud_peer/
{
    printf("CLOUD PEER_RETURN ns=%d pid=%d tid=%d op=%x kid=%x errno=%d status_valid=%d status=%x handshake_valid=%d handshake=%x us=%d\n",
        timestamp, pid, tid, self->peer_op, self->peer_kid, errno,
        errno == 0 && self->peer_result != 0,
        errno == 0 && self->peer_result ? *(uint32_t *)copyin(self->peer_result, 4) : 0,
        errno == 0 && self->peer_handshake != 0,
        errno == 0 && self->peer_handshake ? *(uint32_t *)copyin(self->peer_handshake, 4) : 0,
        (timestamp - self->peer_start) / 1000);
    self->cloud_peer = 0; self->peer_handshake = 0;
}

syscall:orbis:orbis_ipmimgr_call:entry
/peers >= 6001 && !cloud[pid] &&
 (arg0 == 0 || arg0 == 2 || arg0 == 0x400 || arg0 == 0x310) &&
 (curpsinfo->pr_jailid == $1 ||
 (curthread->td_ucred->cr_prison->pr_parent != 0 &&
  curthread->td_ucred->cr_prison->pr_parent->pr_id == $1))/
{ printf("CLOUD BUDGET ns=%d pid=%d peers=6001\n", timestamp, pid); }

/* Keep lifecycle after the 3 s detail window, without per-frame output. */
fbt::exit1:entry
/cloud[pid]/
{
    printf("CLOUD EXIT1 ns=%d pid=%d status=%d signal=%d age_us=%d\n",
        timestamp, pid, (int)arg1, (int)arg2, (timestamp - born[pid]) / 1000);
}

proc:::signal-send
/cloud[args[1]->p_pid]/
{
    printf("CLOUD SIGNAL ns=%d sender=%d target=%d signal=%d\n",
        timestamp, pid, args[1]->p_pid, (int)arg2);
}

proc:::exit
/cloud[pid]/
{
    printf("CLOUD EXIT ns=%d pid=%d reason=%d\n", timestamp, pid, args[0]);
    cloud[pid] = 0; born[pid] = 0; calls[pid] = 0;
}

dtrace:::ERROR
{
    printf("CLOUD ERROR ns=%d pid=%d tid=%d epid=%d action=%d offset=%d fault=%d address=%x\n",
        timestamp, pid, tid, arg1, arg2, arg3, arg4, arg5);
}

END { printf("CLOUD END ns=%d selected=%d peers=%d\n", timestamp, selected, peers); }
