"""Optional, bounded S24 observation at Sony exec's final register setup.

Native structures use the running kernel's CTF. The Sony prefix is generated
from this checkout's header, so no debug-build-dependent offsets are guessed.
Only argv/envp, auxv and process metadata are read; nothing is changed.
"""
from pathlib import Path
import re

SCE = Path(__file__).resolve().parents[2] / "kernel/sys/compat/sce"


def script():
    header = (SCE / "sce_dynlib.h").read_text()
    prefix = header[header.index("struct sce_proc {"):header.index("\tchar sandbox_path[")]
    prefix = prefix.replace("struct sce_proc {", "struct s24_sce_proc {").replace(
        "struct sce_authinfo", "struct s24_authinfo")
    prefix = prefix.replace("SCE_APPINFO_SIZE", "72").replace("SCE_SANDBOX_WORD_LEN", "10")
    prefix = re.sub(r"/\*.*?\*/", "", prefix, flags=re.S).replace("bool", "uint8_t")
    result = [r'''
struct s24_authinfo {
 uint64_t authid, caps[4], attrs[4]; uint8_t unknown[64];
};
''' + prefix + "};\n", r'''
fbt::orbis_exec_setregs:entry {
 self->exec_img = (struct image_params *)arg1;
 self->exec_aux_done = 0;
 self->exec_sp = (struct s24_sce_proc *)self->exec_img->proc->p_emuldata;
 this->pwd = self->exec_img->proc->p_pd->pd_pwd.__ptr;
 printf("%6d %d exec-state path=%s argc=%d envc=%d title=%d authid=0x%x ptype=%d flags=0x%x word=%s cwd=%p root=%p prison-root=%d abi-root=%d\n",
     (timestamp-t0)/1000000, pid, stringof(self->exec_img->execpath),
     self->exec_img->args->argc, self->exec_img->args->envc,
     self->exec_sp->title, self->exec_sp->authinfo.authid, self->exec_sp->ptype,
     self->exec_sp->proc_type_flags, stringof(self->exec_sp->sandbox_word),
     this->pwd->pwd_cdir, this->pwd->pwd_rdir,
     this->pwd->pwd_rdir == curthread->td_ucred->cr_prison->pr_root,
     this->pwd->pwd_adir == this->pwd->pwd_rdir);
 printf("%d exec-state appinfo (72 bytes)\n",pid);
 tracemem(self->exec_sp->appinfo,72);
 printf("%d exec-state authinfo (136 bytes)\n",pid);
 tracemem(&self->exec_sp->authinfo,136);
}
''']
    for name, count, limit in (("argv", "argc", 8), ("envv", "envc", 32)):
        for i in range(limit):
            result.append(f'''
fbt::orbis_exec_setregs:entry /self->exec_img->args->{count} > {i}/ {{
 this->str = *(uintptr_t *)copyin((uintptr_t)self->exec_img->{name} + {i}*8,8);
 printf("%d exec-state {name}[{i}]=%s\\n",pid,copyinstr(this->str));
}}
''')
    for i in range(32):
        result.append(f'''
fbt::orbis_exec_setregs:entry /!self->exec_aux_done/ {{
 this->aux = (uintptr_t *)copyin((uintptr_t)self->exec_img->envv +
     8*(self->exec_img->args->envc+1) + {i}*16,16);
 printf("%d exec-state auxv[{i}]=0x%x:0x%x\\n",pid,this->aux[0],this->aux[1]);
 self->exec_aux_done = this->aux[0] == 0;
}}
''')
    for i in range(12):
        result.append(f'''
fbt::orbis_exec_setregs:entry
/self->exec_img->proc->p_fd->fd_files->fdt_nfiles > {i} &&
 self->exec_img->proc->p_fd->fd_files->fdt_ofiles[{i}].fde_file != NULL/ {{
 this->fp = self->exec_img->proc->p_fd->fd_files->fdt_ofiles[{i}].fde_file;
 printf("%d exec-state fd={i} type=%d flags=0x%x data=%p\\n",pid,
     this->fp->f_type,this->fp->f_flag,this->fp->f_data);
}}
''')
    result.append(r'''
fbt::orbis_exec_setregs:return { self->exec_img=0; self->exec_sp=0; self->exec_aux_done=0; }
syscall:orbis:dynlib_get_proc_param:return /errno == 0/ {
 this->param = *(uintptr_t *)copyin(self->a0,8);
 this->size = *(uintptr_t *)copyin(self->a1,8);
 printf("%d exec-state procparam=0x%x size=%d\n",pid,this->param,this->size);
}

syscall:orbis:dynlib_get_proc_param:return
/errno == 0 && !param_seen[pid] && *(uintptr_t *)copyin(self->a1,8) == 96/ {
 param_seen[pid] = 1;
 this->param = *(uintptr_t *)copyin(self->a0,8);
 printf("%d exec-state procparam-bytes (96 bytes)\n",pid);
 tracemem(copyin(this->param,96),96);
}
''')
    return "\n".join(result)
