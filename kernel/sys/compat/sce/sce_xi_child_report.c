/* SPDX-License-Identifier: BSD-2-Clause
 * Included by sce_xi.c. Private numeric child fault evidence; no guest reads
 * beyond the fixed runtime-owned descriptor, and no guest FD or witness gate.
 */
static int
xi_child_fault_report(struct thread *td, uint64_t rip, uint64_t pointer)
{
	struct xi_child_fault d;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t e;
	uint64_t mapped = 2, lo = 0, hi = 0, prot = 0, flags = 0;
	int error;

	error = copyin((const void *)(uintptr_t)pointer, &d, sizeof(d));
	if (error == 0 && (d.size != sizeof(d) ||
	    d.version != XI_CHILD_FAULT_VERSION ||
	    (d.known & d.not_applicable) != 0 ||
	    ((d.known | d.not_applicable) & ~0xffULL) != 0))
		error = EINVAL;
	if (error != 0) {
		log(LOG_WARNING, "sce: xi: pid %d: XI_CHILD_FAILURE reason=guest-fault "
		    "code=256 guest_rip=0x%jx detail=0 fault_report_error=%d\n",
		    td->td_proc->p_pid, (uintmax_t)rip, error);
		return (error);
	}
	/* Shared VM is still attached. Guest mapping mutations are excluded from
	 * snapshot through detach; inspect current native metadata under its lock.
	 * Guards count as mapped, with their protection/flags printed separately. */
	if ((d.known & (1ULL << 2)) != 0 && d.space == 1) {
		mapped = 0;
		vm_map_lock_read(map);
		if (vm_map_lookup_entry(map, d.address, &e)) {
			mapped = 1;
			lo = e->start;
			hi = e->end;
			prot = e->protection;
			flags = e->eflags;
		}
		vm_map_unlock_read(map);
	}
	log(LOG_WARNING, "sce: xi: pid %d: XI_CHILD_FAILURE reason=guest-fault "
	    "code=256 guest_rip=0x%jx detail=0 fault_version=%u "
	    "syscall_count=%ju last_syscall=%ju entry_fs_base=%ju "
	    "fs_change_index=%ju fs_change_syscall=%ju fs_change_value=%ju "
	    "fs_change_arg0=%ju fs_change_arg1=%ju fs_change_rax=%ju fs_change_rflags=%ju "
	    "set_parm_value=%ju last_rax=%ju last_rflags=%ju "
	    "address=%ju access=%ju fs_base=%ju gs_base=%ju rsp=%ju "
	    "parent_mapping=%ju map_lo=%ju map_hi=%ju map_prot=%ju map_flags=%ju "
	    "known=%ju not_applicable=%ju path=%ju "
	    "path_host=%ju path_entry=%ju site_rip=%ju "
	    "site_width=%ju origin=%ju cause=%ju "
	    "class=%ju vector=%ju error_kind=%ju "
	    "error=%ju error_mask=%ju instruction_rip=%ju "
	    "instruction_len=%ju precision=%ju space=%ju "
	    "operand_base=%ju operand_size=%ju transfer_access=%ju "
	    "transfer_size=%ju transfer_unit=%ju projection=%ju "
	    "projection_kind=%ju projection_error=%ju projection_mask=%ju "
	    "projection_fetch=%ju raw=%ju raw_platform=%ju "
	    "raw_known=%ju raw_trap=%ju raw_error=%ju "
	    "raw_address=%ju raw_esr=%ju raw_signal=%ju "
	    "raw_signal_code=%ju raw_signal_address=%ju registers=%ju "
	    "ram=%ju rep=%ju rep_source=%ju "
	    "rep_destination=%ju rep_remaining=%ju rep_address_bits=%ju "
	    "rep_element_size=%ju rep_df=%ju rep_flags=%ju "
	    "rep_op=%ju\n",
	    td->td_proc->p_pid, (uintmax_t)rip, d.version,
	    (uintmax_t)d.syscall_count, (uintmax_t)d.last_syscall,
	    (uintmax_t)d.entry_fs_base, (uintmax_t)d.fs_change_index,
	    (uintmax_t)d.fs_change_syscall, (uintmax_t)d.fs_change_value,
	    (uintmax_t)d.fs_change_arg0, (uintmax_t)d.fs_change_arg1,
	    (uintmax_t)d.fs_change_rax, (uintmax_t)d.fs_change_rflags,
	    (uintmax_t)d.set_parm_value, (uintmax_t)d.last_rax,
	    (uintmax_t)d.last_rflags,
	    (uintmax_t)d.address, (uintmax_t)d.access,
	    (uintmax_t)d.fs_base, (uintmax_t)d.gs_base, (uintmax_t)d.rsp,
	    (uintmax_t)mapped, (uintmax_t)lo, (uintmax_t)hi,
	    (uintmax_t)prot, (uintmax_t)flags,
	    (uintmax_t)d.known, (uintmax_t)d.not_applicable, (uintmax_t)d.path,
	    (uintmax_t)d.path_host, (uintmax_t)d.path_entry, (uintmax_t)d.site_rip,
	    (uintmax_t)d.site_width, (uintmax_t)d.origin, (uintmax_t)d.cause,
	    (uintmax_t)d.class, (uintmax_t)d.vector, (uintmax_t)d.error_kind,
	    (uintmax_t)d.error, (uintmax_t)d.error_mask, (uintmax_t)d.instruction_rip,
	    (uintmax_t)d.instruction_len, (uintmax_t)d.precision, (uintmax_t)d.space,
	    (uintmax_t)d.operand_base, (uintmax_t)d.operand_size, (uintmax_t)d.transfer_access,
	    (uintmax_t)d.transfer_size, (uintmax_t)d.transfer_unit, (uintmax_t)d.projection,
	    (uintmax_t)d.projection_kind, (uintmax_t)d.projection_error, (uintmax_t)d.projection_mask,
	    (uintmax_t)d.projection_fetch, (uintmax_t)d.raw, (uintmax_t)d.raw_platform,
	    (uintmax_t)d.raw_known, (uintmax_t)d.raw_trap, (uintmax_t)d.raw_error,
	    (uintmax_t)d.raw_address, (uintmax_t)d.raw_esr, (uintmax_t)d.raw_signal,
	    (uintmax_t)d.raw_signal_code, (uintmax_t)d.raw_signal_address, (uintmax_t)d.registers,
	    (uintmax_t)d.ram, (uintmax_t)d.rep, (uintmax_t)d.rep_source,
	    (uintmax_t)d.rep_destination, (uintmax_t)d.rep_remaining, (uintmax_t)d.rep_address_bits,
	    (uintmax_t)d.rep_element_size, (uintmax_t)d.rep_df, (uintmax_t)d.rep_flags,
	    (uintmax_t)d.rep_op);
	return (0);
}
