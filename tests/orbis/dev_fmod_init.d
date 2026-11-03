uint64_t fm_audioout_base[int];
int fm_calls[int];
/* Authored fragment: append to dev_title_launch.d (or an observer defining
 * tracked[pid], candidate[pid], and launch_t0). No title instructions inspected.
 * READ 11.00 userspace locators/layouts: t6-celeste-boot.md, blocker 8.
 * The six methods have NO output descriptors. Their status is invoke.result,
 * distinct from the outer syscall result. Shared state is labelled separately.
 * Follow-up READ: row+0x78 is an output channel count, not a route ID.
 * Celeste13 exercised the original fragment; the field labels below were
 * corrected afterward. That revision still needs FreeBSD runtime validation.
 */

/* Same sce_obj layout as dev_title_launch.d; retain our own return state. */
fbt::sce_dynlib_load:entry
/tracked[pid] || candidate[pid]/
{
    self->fm_objp = arg5;
}

fbt::sce_dynlib_load:return
/(tracked[pid] || candidate[pid]) && self->fm_objp != 0 && arg1 == 0/
{
    this->fm_obj = *(uintptr_t *)self->fm_objp;
    this->fm_path = stringof(((struct sce_obj *)this->fm_obj)->path);
    fm_audioout_base[pid] = basename(this->fm_path) == "libSceAudioOut.sprx" ?
        ((struct sce_obj *)this->fm_obj)->base : fm_audioout_base[pid];
}

fbt::sce_dynlib_load:return
/tracked[pid] || candidate[pid]/
{
    self->fm_objp = 0;
}

syscall:orbis:orbis_ipmimgr_call:entry
/tracked[pid]/
{
    self->fm_method = 0;
    self->fm_row = (uint64_t)0;
    self->fm_outer = uregs[R_RDX];
    self->fm_packet = uregs[R_R10];
    self->fm_invoke = uregs[R_RDI] == 0x320 && uregs[R_R8] == 48 &&
        self->fm_packet != 0 && fm_calls[pid] < 128;
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_invoke/
{
    this->fm_p = (uint32_t *)copyin(self->fm_packet, 48);
    self->fm_method = this->fm_p[0];
    self->fm_inputs = this->fm_p[1];
    self->fm_outputs = this->fm_p[2];
    self->fm_mode = this->fm_p[10];
    self->fm_result = ((uint64_t *)this->fm_p)[4];
    self->fm_indesc = ((uint64_t *)this->fm_p)[2];
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_invoke/
{
    self->fm_invoke = self->fm_mode == 1 && self->fm_inputs == 1 &&
        (self->fm_method == 0x12340001 || self->fm_method == 0x12340002 ||
         self->fm_method == 0x12340003 || self->fm_method == 0x12340006 ||
         self->fm_method == 0xce110007 || self->fm_method == 0xce11000a);
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_invoke && self->fm_indesc != 0/
{
    fm_calls[pid]++;
    this->fm_d = (uint64_t *)copyin(self->fm_indesc, 16);
    self->fm_input = this->fm_d[0];
    self->fm_size = this->fm_d[1];
    self->fm_port = 0xffffffff;
    printf("%d pid %d tid %d audio-ipmi-enter method 0x%x inputs %d outputs %d bytes %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, self->fm_method,
        self->fm_inputs, self->fm_outputs, self->fm_size);
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_invoke && self->fm_input != 0 && self->fm_size == 8 &&
 self->fm_method >= 0x12340001 && self->fm_method <= 0x12340006/
{
    this->fm_i = (uint32_t *)copyin(self->fm_input, 8);
    self->fm_port = this->fm_i[0];
    printf("%d pid %d tid %d audio-ipmi-input method 0x%x port %d client-pid %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, self->fm_method,
        self->fm_port, this->fm_i[1]);
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_invoke && self->fm_input != 0 && self->fm_method == 0xce110007 &&
 self->fm_size == 28/
{
    this->fm_i = (uint32_t *)copyin(self->fm_input, 28);
    printf("%d pid %d tid %d audio-mbus-add bus %d handle 0x%x user 0x%x type 0x%x index %d module %d client-pid %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid,
        this->fm_i[0], this->fm_i[1], this->fm_i[2], this->fm_i[3],
        this->fm_i[4], this->fm_i[5], this->fm_i[6]);
}

/* Sample again BEFORE Mbus removal and audiod teardown. The open-return
 * snapshot below precedes the client's final shared-row publication. */
syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_invoke && self->fm_input != 0 && self->fm_method == 0xce11000a &&
 self->fm_size == 12 && fm_audioout_base[pid] != 0/
{
    this->fm_i = (uint32_t *)copyin(self->fm_input, 12);
    self->fm_port = this->fm_i[1] & 0xff;
    printf("%d pid %d tid %d audio-mbus-remove bus %d handle 0x%x client-pid %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid,
        this->fm_i[0], this->fm_i[1], this->fm_i[2]);
    this->fm_control = *(uint64_t *)copyin(fm_audioout_base[pid] + 0x1c330, 8);
    self->fm_row = this->fm_control != 0 && self->fm_port <= 25 ?
        this->fm_control + self->fm_port * 0x250 : 0;
}

syscall:orbis:orbis_ipmimgr_call:entry
/self->fm_row/
{
    this->fm_state = (uint32_t *)copyin(self->fm_row + 0x74, 24);
    printf("%d pid %d tid %d audio-shared-before-remove port %d flags 0x%x channels %d field7c 0x%x field80 0x%x generation 0x%x\n",
        (timestamp - launch_t0) / 1000000, pid, tid, self->fm_port,
        this->fm_state[0], this->fm_state[1] & 0xff, this->fm_state[2],
        this->fm_state[3], this->fm_state[5]);
    self->fm_row = 0;
}

syscall:orbis:orbis_ipmimgr_call:return
/self->fm_invoke && errno == 0 && (int64_t)arg0 == 0 &&
 self->fm_outer != 0 && self->fm_result != 0/
{
    this->fm_transport = *(uint32_t *)copyin(self->fm_outer, 4);
    this->fm_status = *(uint32_t *)copyin(self->fm_result, 4);
    printf("%d pid %d tid %d audio-ipmi-return method 0x%x transport 0x%x method-result 0x%x outputs %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid, self->fm_method,
        this->fm_transport, this->fm_status, self->fm_outputs);
    self->fm_row = self->fm_method == 0x12340002 && this->fm_transport == 0 &&
        this->fm_status == 0 && self->fm_port <= 25 && fm_audioout_base[pid] != 0;
}

/* This is audiod's shared control row, NOT an IPMI reply buffer. A+1c330
 * already points 0x20 bytes beyond the mapping; stride is 0x250. */
syscall:orbis:orbis_ipmimgr_call:return
/self->fm_row/
{
    this->fm_control = *(uint64_t *)copyin(fm_audioout_base[pid] + 0x1c330, 8);
    self->fm_row = this->fm_control != 0 ?
        this->fm_control + self->fm_port * 0x250 : 0;
}

syscall:orbis:orbis_ipmimgr_call:return
/self->fm_row/
{
    this->fm_state = (uint32_t *)copyin(self->fm_row + 0x74, 24);
    printf("%d pid %d tid %d audio-shared port %d flags 0x%x channels %d field7c 0x%x field80 0x%x generation 0x%x\n",
        (timestamp - launch_t0) / 1000000, pid, tid, self->fm_port,
        this->fm_state[0], this->fm_state[1] & 0xff, this->fm_state[2],
        this->fm_state[3], this->fm_state[5]);
}

syscall:orbis:orbis_ipmimgr_call:return
/self->fm_invoke && (errno != 0 || (int64_t)arg0 != 0)/
{
    printf("%d pid %d tid %d audio-ipmi-syscall-fail method 0x%x rval %d errno %d\n",
        (timestamp - launch_t0) / 1000000, pid, tid,
        self->fm_method, (int64_t)arg0, errno);
}

syscall:orbis:orbis_ipmimgr_call:return
{
    self->fm_invoke = 0;
    self->fm_method = 0;
    self->fm_row = 0;
    self->fm_input = 0;
    self->fm_size = 0;
}
