/* VM-only, read-only S24 observer. $1 = pinned host PID, $2 = initial TID.
 * See s27_bootmanager_flag.md. No firmware calls or state writes.
 * Numeric frame-pointer stacks avoid libdtrace opening a dead process to
 * symbolize ustack records. Missing/invalid frame reads are never hidden.
 */
#pragma D option quiet
#pragma D option bufsize=4m
#pragma D option dynvarsize=16m
#pragma D option aggsize=4m
#pragma D option strsize=64
#pragma D option switchrate=10hz

uint64_t admitted[int];
uint64_t completed[int];
uint64_t selected[int];
uint64_t announced[int];
uint64_t names[int];
uint64_t keys[int];
uint64_t seen[int, uint64_t, string, int];
uint64_t boot_handle;
string flag_name[uint64_t];

BEGIN {
 printf("S27-BOOTFLAG pid %d main %d uptime_ms %d selected_call_limit 20000 name_limit 4096 aggregate_key_limit 8192 cpus 8 stack_limit 600 frames 12\n",
     $1, $2, timestamp/1000000);
 printf("B: ms tid call_ns op handle name pattern mode pc caller boot pattern_bit31\n");
 printf("R: ms tid call_ns rc errno handle name phase before after result sv rv boot bit31_requested bit31_before bit31_after\n");
 printf("A: handle name op suppressed_calls (END only); O: syscall errno orphan_returns (END only)\n");
}

/* All nine implemented EVF calls. Raw traffic has no admission cap: only
 * selected full calls and aggregate/name cardinality consume budgets. */
syscall:orbis:orbis_evf_*:entry,
syscall:orbis:orbis_evf_*:return /pid == $1 && cpu >= 8/ {
 fatal = 1; printf("S27-BOOTFLAG-INVALID unsupported-cpu %d\n", cpu); exit(1);
}
syscall:orbis:orbis_evf_*:entry /pid == $1 && cpu < 8 && !fatal/ {
 admitted[cpu]++;
 self->call = timestamp;
 self->pc = uregs[R_RIP]; self->caller = ucaller;
 self->classified = 0; self->full = 0; self->printed = 0;
 self->op = probefunc == "orbis_evf_create" ? 538 :
     probefunc == "orbis_evf_delete" ? 539 :
     probefunc == "orbis_evf_open" ? 540 :
     probefunc == "orbis_evf_close" ? 541 :
     probefunc == "orbis_evf_wait" ? 542 :
     probefunc == "orbis_evf_trywait" ? 543 :
     probefunc == "orbis_evf_set" ? 544 :
     probefunc == "orbis_evf_clear" ? 545 : 546;
 self->handle = self->op == 538 || self->op == 540 ? 0 : arg0;
 self->input_handle = self->handle;
 self->call_name = "";
 self->nameptr = self->op == 538 || self->op == 540 ? arg0 : 0;
 self->pattern = self->op == 538 ? arg2 :
     self->op >= 542 ? arg1 : 0;
 self->mode = self->op == 538 ? arg1 :
     self->op == 542 || self->op == 543 ? arg2 : 0;
 /* Before name discovery retain bit31 operations on any handle. Once
  * BootManager is known, other handles contribute only aggregate counts
  * (lifecycle calls remain full). Keep the selection fixed for each B/R
  * pair, including a wait admitted before BootManager was discovered.
  * Clear tests bit INCLUSION in its raw KEEP mask; R separately describes
  * a request to clear bit31. Resolved BootManager names always select below. */
 self->always = self->op == 538 || self->op == 540 || self->op == 541 ||
     (self->op >= 542 && self->op <= 545 && (self->pattern & 0x80000000) != 0 &&
      (boot_handle == 0 || self->handle == boot_handle));
 self->sv = 0; self->rv = 0; self->before = 0; self->after = 0;
 self->result = 0; self->phase = "-";
}

/* Resolve pre-attachment handles on their first observed operation.
 * SDT supplies locked set/clear/wait/poll names and transition snapshots.
 * Close/delete/cancel do not emit SDT; their FBT hooks read a live object
 * under the EVF domain lock, before removal/cancellation. No list walking,
 * guessed offsets, or dereferencing a handle after it is released. */
sce:::evf-state /pid == $1 && !fatal && cpu < 8/ {
 this->words = (uint64_t *)arg2;
 this->sid = this->words[1]; this->name = stringof(arg1);
}
fbt:orbis:evf_remove_handle:entry
/pid == $1 && !fatal && cpu < 8 && self->call != 0 &&
 (self->op == 539 || self->op == 541)/ {
 this->eh = (struct evf_handle *)arg0;
 this->sid = this->eh->id; this->name = stringof(this->eh->object->name);
}
fbt:orbis:evf_abort:entry
/pid == $1 && !fatal && cpu < 8 && self->call != 0 && self->op == 546/ {
 this->eo = (struct evf_object *)arg0;
 this->sid = self->handle; this->name = stringof(this->eo->name);
}
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry
/pid == $1 && !fatal && cpu < 8 &&
 (probename == "evf-state" || (self->call != 0 &&
  ((probefunc == "evf_remove_handle" && (self->op == 539 || self->op == 541)) ||
   (probefunc == "evf_abort" && self->op == 546)))) && this->name != "" && flag_name[this->sid] == ""/ {
 names[cpu]++;
}
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry
/pid == $1 && !fatal && cpu < 8 &&
 (probename == "evf-state" || (self->call != 0 &&
  ((probefunc == "evf_remove_handle" && (self->op == 539 || self->op == 541)) ||
   (probefunc == "evf_abort" && self->op == 546)))) && this->name != ""/ {
 flag_name[this->sid] = this->name;
}
sce:::evf-state /pid == $1 && !fatal && cpu < 8 && self->call != 0/ {
 self->phase = stringof(arg0);
 self->before = this->words[5]; self->after = this->words[6];
 self->result = this->words[7]; self->sv = this->words[9];
 self->rv = this->words[10];
}
/* Also announce a name discovered after attachment in an already-running
 * call, without inventing a B record or its missing arguments. */
sce:::evf-state /pid == $1 && !fatal && cpu < 8 && self->call == 0 &&
 this->name == "SceShellUIBootManager"/ {
 boot_handle = this->sid;
}
sce:::evf-state /pid == $1 && !fatal && cpu < 8 && self->call == 0 &&
 this->name == "SceShellUIBootManager" && !announced[cpu]/ {
 announced[cpu] = 1;
 printf("H %d %d %x SceShellUIBootManager bit 80000000\n",
     timestamp/1000000, tid, this->sid);
}

/* Attachment can catch a return without an entry. Aggregate it separately;
 * no arguments or handle/name can be reconstructed from a return alone. */
syscall:orbis:orbis_evf_*:return /pid == $1 && !fatal && self->call == 0/ {
 @orphan[probefunc, errno] = count();
}
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && self->call != 0 &&
 (errno == 0 || errno == 1 || errno == 3 || errno == 28) &&
 (self->op == 538 || self->op == 540)/ {
 /* Kernel validation precedes these results; never read known-bad pointers
  * on EFAULT/EINVAL/ENAMETOOLONG. Concurrent unmap faults invalidate capture. */
 self->call_name = copyinstr(self->nameptr, 32);
}
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && self->call != 0 && errno == 0 &&
 (self->op == 538 || self->op == 540)/ {
 self->handle = arg0;
 names[cpu] += flag_name[self->handle] == "" && self->call_name != "";
 flag_name[self->handle] = self->call_name;
}

/* Common classification runs AFTER name discovery and BEFORE return output.
 * Delay unknown-name calls until the locked name probe (before a wait can
 * block) or return. Once classified, each call contributes exactly once.
 * Cached-name/lifecycle/bit31 calls can print B immediately at entry.
 * A delayed B retains the original entry uptime, PC, caller and call ID. */
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8 && self->call != 0/ {
 self->record_name = self->call_name != "" ? self->call_name : flag_name[self->handle];
}
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8 && self->call != 0 &&
 !self->classified && (self->always || self->record_name != "" || probename == "return")/ {
 self->full = self->always || self->record_name == "SceShellUIBootManager";
 self->classified = 1;
 selected[cpu] += self->full;
}
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8 && self->call != 0 && self->classified &&
 !self->full && !self->printed/ {
 this->aname = self->record_name == "" ? "?" : self->record_name;
 keys[cpu] += !seen[cpu, self->handle, this->aname, self->op];
 seen[cpu, self->handle, this->aname, self->op] = 1;
 @other[self->handle, this->aname, self->op] = count();
 self->printed = 1;
}
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8/ {
 this->full_total = selected[0]+selected[1]+selected[2]+selected[3]+
     selected[4]+selected[5]+selected[6]+selected[7];
 this->name_total = names[0]+names[1]+names[2]+names[3]+
     names[4]+names[5]+names[6]+names[7];
 this->key_total = keys[0]+keys[1]+keys[2]+keys[3]+keys[4]+keys[5]+keys[6]+keys[7];
}
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8 &&
 (this->full_total > 20000 || this->name_total > 4096 || this->key_total > 8192)/ {
 fatal = 1;
 printf("S27-BOOTFLAG-INVALID filtered-limit uptime_ms %d selected %d names %d aggregate_keys %d\n",
     timestamp/1000000, this->full_total, this->name_total, this->key_total); exit(1);
}
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8 && self->call != 0 &&
 self->record_name == "SceShellUIBootManager"/ {
 boot_handle = self->handle;
}
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8 && self->call != 0 &&
 self->record_name == "SceShellUIBootManager" && !announced[cpu]/ {
 announced[cpu] = 1;
 printf("H %d %d %x SceShellUIBootManager bit 80000000\n",
     timestamp/1000000, tid, self->handle);
}
syscall:orbis:orbis_evf_*:entry,
sce:::evf-state,
fbt:orbis:evf_remove_handle:entry,
fbt:orbis:evf_abort:entry,
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && cpu < 8 && self->call != 0 &&
 self->classified && self->full && !self->printed/ {
 self->printed = 1;
 printf("B %d %d %d %d %x %s %x %x %x %x %d %d\n", self->call/1000000, tid,
     self->call, self->op, self->input_handle,
     self->record_name == "" ? "?" : self->record_name, self->pattern, self->mode,
     self->pc, self->caller, self->record_name == "SceShellUIBootManager",
     (self->pattern & 0x80000000) != 0);
}
syscall:orbis:orbis_evf_*:return
/pid == $1 && !fatal && self->call != 0 && self->full/ {
 this->boot = self->record_name == "SceShellUIBootManager";
 this->bit = self->op == 545 ? (self->pattern & 0x80000000) == 0 :
     (self->pattern & 0x80000000) != 0;
 printf("R %d %d %d %d %d %x %s %s %x %x %x %d %d %d %d %d %d\n",
     timestamp/1000000, tid, self->call, (int64_t)arg0, errno, self->handle,
     self->record_name == "" ? "?" : self->record_name,
     self->phase, self->before, self->after, self->result, self->sv, self->rv,
     this->boot, this->bit, (int)(self->sv ? (self->before & 0x80000000) != 0 : -1),
     (int)(self->sv ? (self->after & 0x80000000) != 0 : -1));
}
syscall:orbis:orbis_evf_*:return /pid == $1 && !fatal && self->call != 0/ {
 completed[cpu]++;
 self->call = 0; self->nameptr = 0;
 self->call_name = ""; self->record_name = "";
}

/* Sample only on the selected main thread's user-mode profile ticks.
 * Bounded RBP walking reads return addresses, never symbolizes or dumps
 * arbitrary stack payload. Mono/native frames can terminate early.
 * At least one second between samples; timer ticks report missing samples. */
profile-101 /pid == $1 && tid == $2 && arg1 != 0 && !fatal &&
 timestamp-last_sample >= 1000000000 && samples < 600/ {
 samples++; last_sample = timestamp;
 this->stack_ms = timestamp/1000000;
 this->sp = (uint64_t)uregs[R_RSP];
 this->fp = (uint64_t)uregs[R_RBP];
 this->walk = 1;
 this->depth = 0;
 printf("S %d %d pc %x caller %x sp %x fp %x\n", this->stack_ms,
     tid, uregs[R_RIP], ucaller, this->sp, this->fp);

 /* Frame 0: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 0 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 1: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 1 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 2: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 2 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 3: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 3 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 4: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 4 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 5: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 5 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 6: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 6 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 7: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 7 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 8: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 8 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 9: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 9 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 10: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 10 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;

 /* Frame 11: monotonically increasing, aligned, canonical userspace RBP,
  * within one MiB above this sampled RSP. Bounds precede copyin. */
 this->valid = this->walk && this->fp >= this->sp &&
     this->fp-this->sp <= 1048576 && (this->fp & 7) == 0 &&
     this->fp >= 4096 && this->fp <= 0x7fffffffffef;
 this->frame = this->valid ? (uint64_t *)copyin(this->fp, 16) : (uint64_t *)0;
 this->next = this->valid ? this->frame[0] : 0;
 this->retpc = this->valid ? this->frame[1] : 0;
 this->depth += this->valid;
 printf("F %d 11 %d %x %x\n", this->stack_ms, this->valid,
     this->valid ? this->fp : 0, this->retpc);
 this->walk = this->valid && this->next > this->fp;
 this->fp = this->next;
}
tick-1s /!fatal/ {
 ticks++;
 printf("T %d samples %d age_ms %d\n", timestamp/1000000, samples,
     last_sample == 0 ? -1 : (timestamp-last_sample)/1000000);
}
tick-1s /!fatal && ticks > 600/ {
 fatal = 1; printf("S27-BOOTFLAG-INVALID duration-limit\n"); exit(1);
}
proc:::exit /pid == $1/ {
 target_exited = 1;
 printf("X %d pid %d reason %d\n", timestamp/1000000, pid, arg0);
 exit(fatal ? 1 : 0);
}
dtrace:::ERROR {
 fatal = 1;
 printf("S27-BOOTFLAG-INVALID dtrace-error epid %d probe %d action %d fault %d offset %d\n",
     arg0, arg1, arg2, arg4, arg3);
 exit(1);
}
END {
 printa("A %x %s %d %@d\n", @other);
 printa("O %s %d %@d\n", @orphan);
 printf("C admissions %d matched_returns %d selected_calls %d name_slots %d aggregate_slots %d samples %d ticks %d\n",
     admitted[0]+admitted[1]+admitted[2]+admitted[3]+
     admitted[4]+admitted[5]+admitted[6]+admitted[7],
     completed[0]+completed[1]+completed[2]+completed[3]+
     completed[4]+completed[5]+completed[6]+completed[7],
     selected[0]+selected[1]+selected[2]+selected[3]+
     selected[4]+selected[5]+selected[6]+selected[7],
     names[0]+names[1]+names[2]+names[3]+names[4]+names[5]+names[6]+names[7],
     keys[0]+keys[1]+keys[2]+keys[3]+keys[4]+keys[5]+keys[6]+keys[7], samples, ticks);
 printf("S27-BOOTFLAG-END invalid %d target_exited %d last_boot_handle %x\n",
     fatal, target_exited, boot_handle);
}
