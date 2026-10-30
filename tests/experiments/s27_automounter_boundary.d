/* Read-only VM observer, not a retail measurement or an ABI implementation.
 * Arguments $1/$2: host PID and initial TID, supplied by S24 --observer.
 * Schedule before Ready dismissal. Requires the CTF-bearing orbis module
 * and SMAP copy probes already required by S24. No service call, mutation
 * or arbitrary payload capture.
 * Only this method's requested list size/flags and returned device count are
 * inspected as typed scalars; no device identifiers/list contents are read.
 * Raw records are bounded per CPU; counts at END are uncapped.
 * Print numeric PC/ucaller registers, never ustack()/usym(): libdtrace's
 * consumer tries to open each recorded process for stack symbolization,
 * even after proc:::exit. A dead target must remain drainable. */
#pragma D option quiet
#pragma D option bufsize=4m
#pragma D option dynvarsize=8m
#pragma D option strsize=64

uint64_t admitted[int];
uint64_t observed_connections[uint64_t];
uint64_t observed_wires[uint64_t];

BEGIN {
 origin = timestamp;
 main_function = "(unseen)";
 printf("S27-BOUNDARY pid %d main %d uptime_ms %d\n", $1, $2, timestamp/1000000);
}
syscall:orbis::entry /pid == $1 && tid == $2/ {
 /* Publish last; the tick probe validates a snapshot across CPUs. */
 main_start = 0;
 self->main_start = timestamp; self->main_function = probefunc;
 self->main_seen = 1;
 self->main_op = arg0; self->main_kid = arg1;
 main_function = probefunc;
 main_a0 = arg0; main_a1 = arg1; main_a2 = arg2; main_reported = 0;
 main_start = self->main_start;
 @main_entries[probefunc] = count();
}
syscall:orbis::return /pid == $1 && tid == $2/ {
 main_start = 0;
 @main_returns[probefunc, errno] = count();
}
syscall:orbis:orbis_ipmimgr_call:return
/pid == $1 && tid == $2 && self->main_start != 0/ {
 @main_ipmi[self->main_op, self->main_kid, errno] = count();
 @main_ipmi_max_ns[self->main_op, self->main_kid, errno] =
     max(timestamp-self->main_start);
}
syscall:orbis::return /pid == $1 && tid == $2/ {
 self->main_start = 0;
}
proc:::exit /pid == $1/ {
 printf("%d ui-exit reason %d\n", (timestamp-origin)/1000000, arg0);
 main_start = 0;
 exit(0);
}
profile-11 /pid == $1 && tid == $2 && main_samples < 512 &&
 timestamp-last_main_sample >= 1000000000/ {
 main_samples++; last_main_sample = timestamp;
 printf("%d main-sample pending %d function %s pc 0x%x caller 0x%x\n",
     (timestamp-origin)/1000000, self->main_start != 0,
     self->main_seen ? self->main_function : "(unseen)",
     uregs[R_RIP], ucaller);
}
fbt::trapsignal:entry /pid == $1 && fault_records < 8/ {
 fault_records++;
 this->ksi = (struct ksiginfo *)arg1;
 printf("%d ui-fault tid %d signal %d code %d rip 0x%x rsp 0x%x caller 0x%x\n",
     (timestamp-origin)/1000000, tid, this->ksi->ksi_info.si_signo,
     this->ksi->ksi_info.si_code, uregs[R_RIP], uregs[R_RSP], ucaller);
}
/* Predicates alone cannot protect globals from another CPU clearing them
 * before actions execute. Copy once, validate the publication token, and
 * compute duration only from that captured token (never from main_start). */
tick-1s {
 this->start = main_start; this->function = main_function;
 this->a0 = main_a0; this->a1 = main_a1; this->a2 = main_a2;
 this->valid = this->start != 0 && this->start <= timestamp &&
     this->start == main_start;
}
tick-1s /this->valid && timestamp-this->start >= 1000000000 &&
 !main_reported && pending_records < 16/ {
 pending_records++; main_reported = 1;
 printf("%d main-pending function %s a0 0x%x a1 0x%x a2 0x%x ms %d\n",
     (timestamp-origin)/1000000, this->function, this->a0, this->a1, this->a2,
     (timestamp-this->start)/1000000);
}

/* Endpoint identities and method numbers only, no application payload. */
fbt:orbis:ipmi_enqueue:entry /pid == $1 && tid == $2/ {
 this->request = (struct ipmi_request *)arg0;
 this->method = this->request->kind == 0x8041 && this->request->length >= 16 ?
     ((uint32_t *)this->request->wire)[3] : 0;
 @main_requests[stringof(this->request->server->name), this->request->kind,
     this->method] = count();
}
fbt:orbis:ipmi_enqueue:entry
/pid == $1 && tid == $2 && main_request_records[cpu] < 16/ {
 main_request_records[cpu]++;
 printf("%d main-request seq %d server %s server_pid %d kid 0x%x kind 0x%x method 0x%x\n",
     (timestamp-origin)/1000000, this->request->server->owner->domain->sequence+1,
     stringof(this->request->server->name), this->request->server->owner->pid,
     self->main_kid, this->request->kind, this->method);
}

syscall:orbis:orbis_ipmimgr_call:entry /pid == $1 && arg0 == 0x320/ {
 self->outer = arg3; self->kid = arg1; self->transport_result = arg2;
 self->method_result = 0; self->outputs = 0; self->watch = 0;
 self->candidate = 0; self->have_descriptors = 0;
 self->copies = 0; self->call = timestamp;
}
fbt:kernel:copyin_*smap_*:entry
/self->outer != 0 && arg0 == self->outer && arg2 == 48/ {
 self->outer_copy = arg1;
}
fbt:kernel:copyin_*smap_*:return /self->outer_copy != 0 && arg1 == 0/ {
 this->words = (uint32_t *)self->outer_copy;
 self->candidate = this->words[0] == 0x30022 && this->words[1] == 1 && this->words[2] == 2 &&
     this->words[10] == 1;
 self->outputs = ((uint64_t *)self->outer_copy)[3];
 self->method_result = ((uint64_t *)self->outer_copy)[4];
}
fbt:kernel:copyin_*smap_*:return { self->outer_copy = 0; }
fbt:kernel:copyin_*smap_*:entry
/self->candidate && arg0 == self->outputs && arg2 == 48/ {
 self->descriptors = arg1;
}
fbt:kernel:copyin_*smap_*:return /self->descriptors != 0 && arg1 == 0/ {
 this->buffers = (uint64_t *)self->descriptors;
 self->out0 = this->buffers[0]; self->cap0 = this->buffers[1];
 self->out1 = this->buffers[3]; self->cap1 = this->buffers[4];
 self->have_descriptors = 1;
}
fbt:kernel:copyin_*smap_*:return { self->descriptors = 0; }
/* Reserve only this endpoint: method numbers collide across services. */
fbt:orbis:ipmi_enqueue:entry
/self->candidate && stringof(((struct ipmi_request *)arg0)->server->name) == "SceAutoMounterIpc"/ {
 @automounter_enqueued = count();
 self->watch = admitted[cpu] < 16; admitted[cpu] += self->watch;
}
fbt:orbis:ipmi_enqueue:entry /self->watch/ {
 this->request = (struct ipmi_request *)arg0;
 printf("%d enqueue tid %d call %d seq %d server_pid %d kid 0x%x descriptors_valid %d out0 0x%x cap0 %d out1 0x%x cap1 %d\n",
     (timestamp-origin)/1000000, tid, self->call,
     this->request->server->owner->domain->sequence+1,
     this->request->server->owner->pid, self->kid, self->have_descriptors,
     self->out0, self->cap0, self->out1, self->cap1);
 observed_connections[(uint64_t)this->request->connection] =
     this->request->server->owner->domain->sequence+1;
 observed_wires[(uint64_t)this->request->wire] =
     this->request->server->owner->domain->sequence+1;
 printf("enqueue-pc tid %d pc 0x%x caller 0x%x\n", tid, uregs[R_RIP], ucaller);
}
fbt:kernel:copyout_*smap_*:entry
/observed_wires[(uint64_t)arg0] != 0 && wire_records[cpu] < 16/ {
 wire_records[cpu]++;
 self->delivering_seq = observed_wires[(uint64_t)arg0];
 self->delivering_bytes = arg2;
 self->delivery_valid = arg2 == 52 && ((uint32_t *)arg0)[4] == 1 &&
     ((uint32_t *)arg0)[5] == 2 && ((uint32_t *)arg0)[6] == 16;
 self->delivery_input_bytes = arg2 == 52 ? ((uint32_t *)arg0)[6] : 0;
 self->delivering_slots_lo = self->delivery_valid ? ((uint32_t *)arg0)[7] : 0;
 self->delivering_slots_hi = self->delivery_valid ? ((uint32_t *)arg0)[8] : 0;
 self->delivering_flags = self->delivery_valid ? ((uint32_t *)arg0)[9] : 0;
 self->delivery_cap0 = self->delivery_valid ? ((uint32_t *)arg0)[11] : 0;
 self->delivery_cap1 = self->delivery_valid ? ((uint32_t *)arg0)[12] : 0;
}
fbt:kernel:copyout_*smap_*:return /self->delivering_seq != 0/ {
 printf("%d deliver seq %d server_pid %d bytes %d errno %d shape_valid %d input_bytes %d requested_slots_lo %d requested_slots_hi %d flags 0x%x cap0 %d cap1 %d\n",
     (timestamp-origin)/1000000, self->delivering_seq, pid, self->delivering_bytes,
     (int)arg1, self->delivery_valid, self->delivery_input_bytes, self->delivering_slots_lo,
     self->delivering_slots_hi, self->delivering_flags, self->delivery_cap0, self->delivery_cap1);
 self->delivering_seq = 0;
}
fbt:orbis:ipmi_enqueue:entry /self->watch && ((struct ipmi_request *)arg0)->length == 52/ {
 this->wire_words = (uint32_t *)((struct ipmi_request *)arg0)->wire;
 printf("%d wire tid %d call %d bytes 52 inputs %d outputs %d input_bytes %d requested_slots_lo %d requested_slots_hi %d flags 0x%x cap0 %d cap1 %d\n",
     (timestamp-origin)/1000000, tid, self->call, this->wire_words[4], this->wire_words[5],
     this->wire_words[6], this->wire_words[7], this->wire_words[8], this->wire_words[9],
     this->wire_words[11], this->wire_words[12]);
}
/* Read the real server's reply descriptors and the typed count scalar from
 * successful copyins, before ipmi_reply validates/copies them. No list bytes. */
fbt:orbis:ipmi_reply:entry
/server_reply_records[cpu] < 16 && ((struct ipmi_object *)arg1)->connection != 0 &&
 observed_connections[(uint64_t)((struct ipmi_object *)arg1)->connection] != 0/ {
 server_reply_records[cpu]++;
 self->reply_outer = arg2;
 self->reply_seq = observed_connections[(uint64_t)((struct ipmi_object *)arg1)->connection];
 self->reply_buffers = 0; self->count_source = 0;
}
fbt:kernel:copyin_*smap_*:entry
/self->reply_outer != 0 && arg0 == self->reply_outer && arg2 == 24/ {
 self->reply_header_copy = arg1;
}
fbt:kernel:copyin_*smap_*:return /self->reply_header_copy != 0 && arg1 == 0/ {
 this->reply_header = (uint32_t *)self->reply_header_copy;
 self->reply_buffers = this->reply_header[1] == 2 && this->reply_header[4] == 1 ?
     ((uint64_t *)self->reply_header_copy)[1] : 0;
 printf("%d server-header seq %d result %d outputs %d mode %d\n",
     (timestamp-origin)/1000000, self->reply_seq, (int)this->reply_header[0],
     this->reply_header[1], this->reply_header[4]);
}
fbt:kernel:copyin_*smap_*:return { self->reply_header_copy = 0; }
fbt:kernel:copyin_*smap_*:entry
/self->reply_buffers != 0 && arg0 == self->reply_buffers && arg2 == 48/ {
 self->reply_descriptor_copy = arg1;
}
fbt:kernel:copyin_*smap_*:return /self->reply_descriptor_copy != 0 && arg1 == 0/ {
 this->reply_descriptors = (uint64_t *)self->reply_descriptor_copy;
 self->count_source = this->reply_descriptors[5] == 4 ? this->reply_descriptors[3] : 0;
 printf("%d server-buffers seq %d cap0 %d actual0 %d cap1 %d actual1 %d\n",
     (timestamp-origin)/1000000, self->reply_seq, this->reply_descriptors[1],
     this->reply_descriptors[2], this->reply_descriptors[4], this->reply_descriptors[5]);
}
fbt:kernel:copyin_*smap_*:return { self->reply_descriptor_copy = 0; }
fbt:kernel:copyin_*smap_*:entry
/self->count_source != 0 && arg0 == self->count_source && arg2 == 4/ {
 self->count_copy = arg1;
}
fbt:kernel:copyin_*smap_*:return /self->count_copy != 0 && arg1 == 0/ {
 printf("%d server-count seq %d devices %d\n", (timestamp-origin)/1000000,
     self->reply_seq, *(int32_t *)self->count_copy);
}
fbt:kernel:copyin_*smap_*:return { self->count_copy = 0; }
fbt:orbis:ipmi_finish:entry
/reply_records[cpu] < 16 && ((struct ipmi_request *)arg0)->connection != 0 &&
 ((struct ipmi_request *)arg0)->connection->client->owner->pid == $1 &&
 ((struct ipmi_request *)arg0)->kind == 0x8041 &&
 stringof(((struct ipmi_request *)arg0)->server->name) == "SceAutoMounterIpc" &&
 ((uint32_t *)((struct ipmi_request *)arg0)->wire)[3] == 0x30022/ {
 reply_records[cpu]++;
 this->request = (struct ipmi_request *)arg0;
 printf("%d reply seq %d errno %d method_result %d actual0 %d actual1 %d\n",
     (timestamp-origin)/1000000, this->request->sequence, (int)arg1, (int)arg2,
     this->request->actual[0], this->request->actual[1]);
}
fbt:orbis:ipmi_finish:entry
/((struct ipmi_request *)arg0)->connection != 0 &&
 observed_connections[(uint64_t)((struct ipmi_request *)arg0)->connection] != 0/ {
 observed_connections[(uint64_t)((struct ipmi_request *)arg0)->connection] = 0;
 observed_wires[(uint64_t)((struct ipmi_request *)arg0)->wire] = 0;
}
fbt:kernel:copyout_*smap_*:entry /self->watch && self->copies < 16/ {
 self->copies++; self->copy_active = 1;
 self->destination = arg1; self->bytes = arg2;
 self->is_status = arg2 == 4 &&
     (arg1 == self->method_result || arg1 == self->transport_result);
 self->status = self->is_status ? *(int32_t *)arg0 : 0;
}
fbt:kernel:copyout_*smap_*:return /self->copy_active/ {
 printf("%d copyout tid %d call %d destination 0x%x bytes %d errno %d is_status %d status %d\n",
     (timestamp-origin)/1000000, tid, self->call, self->destination,
     self->bytes, (int)arg1, self->is_status, self->status);
 self->copy_active = 0;
}
syscall:orbis:orbis_ipmimgr_call:return /self->outer != 0/ {
 @invokes[self->watch, errno] = count();
}
syscall:orbis:orbis_ipmimgr_call:return /self->watch/ {
 printf("%d invoke-return tid %d call %d errno %d copies %d\n",
     (timestamp-origin)/1000000, tid, self->call, errno, self->copies);
}
syscall:orbis:orbis_ipmimgr_call:return /self->outer != 0/ {
 self->candidate = 0;
 self->outer = 0; self->watch = 0; self->outputs = 0;
 self->method_result = 0; self->transport_result = 0;
}
syscall:orbis:orbis_ipmimgr_call:return /self->reply_outer != 0/ {
 self->reply_outer = 0; self->reply_buffers = 0; self->count_source = 0;
}

/* Only registry result words; never setting values or current records. */
syscall:orbis:orbis_regmgr_call:entry /execname == "SceSysAvControl.elf"/ {
 self->registry = arg2; self->regop = arg0; self->regid = arg1;
 self->regvalid = 0; self->regstatus = 0;
}
fbt:kernel:copyout_*smap_*:entry
/self->registry != 0 && arg1 == self->registry && arg2 == 4/ {
 self->regcopy = 1; self->regstatus = *(uint32_t *)arg0;
}
fbt:kernel:copyout_*smap_*:return /self->regcopy/ {
 self->regvalid = arg1 == 0; self->regcopy = 0;
}
syscall:orbis:orbis_regmgr_call:return /self->registry != 0/ {
 @registry[self->regop, self->regid, errno, self->regvalid, self->regstatus] = count();
 self->registry = 0;
}
END {
 printa("main-entry %s count %@d\n", @main_entries);
 printa("main-return %s errno %d count %@d\n", @main_returns);
 printa("main-ipmi op 0x%x kid 0x%x errno %d count %@d\n", @main_ipmi);
 printa("main-ipmi-max-ns op 0x%x kid 0x%x errno %d ns %@d\n", @main_ipmi_max_ns);
 printa("main-requests server %s kind 0x%x method 0x%x count %@d\n", @main_requests);
 printa("invoke admitted %d errno %d count %@d\n", @invokes);
 printa("automounter-enqueued count %@d\n", @automounter_enqueued);
 printa("registry op 0x%x id 0x%x errno %d status_valid %d status 0x%x count %@d\n", @registry);
 printf("S27-BOUNDARY-END\n");
}
