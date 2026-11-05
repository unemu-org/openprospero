/* Appendable aggregate fragment; $1 is the Sony jail ID.
 * READ kernel/sys/compat/sce/sce_audio.c:58-73: aout0 aliases native dsp.
 * READ FreeBSD sys/dev/sound/pcm/dsp.c:537: dsp_write is the native sink.
 * A deploy can start after audiod opens aout0: learn its fd at dsp_write
 * on the first write too. That fallback identifies native PCM, not its
 * original open pathname; no sample buffers or title memory are read.
 * MEASURED wall time is syscall latency; off-CPU time includes scheduling
 * delay as well as blocking, and is not an exact driver sleep measurement.
 * ASSUMED steady 8-channel S32 48 kHz rate: 1,536,000 bytes/s.
 */
syscall:orbis:open:entry
/curpsinfo->pr_jailid == $1 && execname == "orbis_audiod.elf"/
{
    self->da_open = copyinstr(uregs[R_RDI]) == "/dev/aout0";
}

syscall:orbis:open:return
/self->da_open && errno == 0/
{
    da_fd[pid] = (int)arg0 + 1; /* fd+1 preserves valid descriptor zero */
}

syscall:orbis:open:return
{
    self->da_open = 0;
}

syscall:orbis:write:entry
/curpsinfo->pr_jailid == $1 && execname == "orbis_audiod.elf"/
{
    self->da_write = 1;
    self->da_write_fd = (int)uregs[R_RDI];
    self->da_match = da_fd[pid] == self->da_write_fd + 1;
    self->da_start = timestamp;
    self->da_cpu = vtimestamp;
}

fbt::dsp_write:entry
/self->da_write/
{
    da_fd[pid] = self->da_write_fd + 1;
    self->da_match = 1;
}

syscall:orbis:write:return
/self->da_write && self->da_match/
{
    this->da_wall = timestamp - self->da_start;
    this->da_cpu = vtimestamp - self->da_cpu;
    this->da_offcpu = this->da_wall > this->da_cpu ? this->da_wall - this->da_cpu : 0;
    @da_writes[pid, self->da_write_fd, errno] = count();
    @da_bytes[pid, self->da_write_fd] = sum(errno == 0 && (int64_t)arg0 > 0 ? arg0 : 0);
    @da_wall_total[pid, self->da_write_fd] = sum(this->da_wall);
    @da_wall_max[pid, self->da_write_fd] = max(this->da_wall);
    @da_offcpu_total[pid, self->da_write_fd] = sum(this->da_offcpu);
    @da_offcpu_max[pid, self->da_write_fd] = max(this->da_offcpu);
}

syscall:orbis:write:return
{
    self->da_write = 0;
    self->da_match = 0;
}

syscall:orbis:close:entry
/curpsinfo->pr_jailid == $1 && execname == "orbis_audiod.elf" &&
 da_fd[pid] == (int)uregs[R_RDI] + 1/
{
    /* Forget before close: a concurrent open can immediately reuse the fd. */
    da_fd[pid] = 0;
}

proc:::exit
/curpsinfo->pr_jailid == $1 && execname == "orbis_audiod.elf"/
{
    da_fd[pid] = 0;
}

tick-1s, END
{
    printf("MEASURED audio interval ending uptime_ms %d (1s ticks; END partial)\n", timestamp / 1000000);
    printa("audio writes pid %d fd %d errno %d calls %@d\n", @da_writes);
    printa("audio bytes pid %d fd %d bytes %@d\n", @da_bytes);
    printa("audio wall-total pid %d fd %d ns %@d\n", @da_wall_total);
    printa("audio wall-max pid %d fd %d ns %@d\n", @da_wall_max);
    printa("audio offcpu-total pid %d fd %d ns %@d\n", @da_offcpu_total);
    printa("audio offcpu-max pid %d fd %d ns %@d\n", @da_offcpu_max);
    trunc(@da_writes);
    trunc(@da_bytes);
    trunc(@da_wall_total);
    trunc(@da_wall_max);
    trunc(@da_offcpu_total);
    trunc(@da_offcpu_max);
}
