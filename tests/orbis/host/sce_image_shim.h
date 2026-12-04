/* Host VFS adapter for the production image parser; no VM operations. */

#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <limits.h>
#include <string.h>
#include <errno.h>
#include <sys/stat.h>
#include <sys/queue.h>
#include <sys/types.h>
#define OFF_MAX INT64_MAX
#define M_TEMP 0
#define M_SCE_DYNLIB 0
#define M_WAITOK 0
#define VREG 1
#define IO_NODELOCKED 0
#define NOCRED NULL
#define UIO_READ 0
#define VM_MAXUSER_ADDRESS (1ULL<<47)
#define PT_NULL 0
#define PT_LOAD 1
#define PT_DYNAMIC 2
#define ELFCLASS64 2
#define ELFDATA2LSB 1
#define EI_CLASS 4
#define EI_DATA 5
#define EI_VERSION 6
#define EV_CURRENT 1
#define EM_X86_64 62
#define PF_X 1
#define PF_R 4
#define PF_W 2
#define PT_GNU_RELRO 0x6474e552
#define ET_EXEC 2
#define IS_ELF(e) (memcmp((e).e_ident,"\177ELF",4)==0)
#define CTASSERT(e) _Static_assert(e, #e)
#define powerof2(x) ((((x)-1)&(x))==0)
#define roundup2(x,y) (((x)+((y)-1))&~((y)-1))
#define howmany(x,y) (((x)+((y)-1))/(y))
#define MIN(a,b) ((a)<(b)?(a):(b))
#define MAX(a,b) ((a)>(b)?(a):(b))
#define bzero(p,n) memset(p,0,n)
typedef struct { unsigned char e_ident[16]; uint16_t e_type,e_machine; uint32_t e_version; uint64_t e_entry,e_phoff,e_shoff; uint32_t e_flags; uint16_t e_ehsize,e_phentsize,e_phnum,e_shentsize,e_shnum,e_shstrndx; } Elf64_Ehdr;
typedef struct { uint32_t p_type,p_flags; uint64_t p_offset,p_vaddr,p_paddr,p_filesz,p_memsz,p_align; } Elf64_Phdr;
typedef struct { int64_t d_tag; union { uint64_t d_val, d_ptr; } d_un; } Elf64_Dyn;
typedef struct { uint32_t st_name; uint8_t st_info, st_other; uint16_t st_shndx; uint64_t st_value, st_size; } Elf64_Sym;
typedef struct { uint64_t r_offset, r_info; int64_t r_addend; } Elf64_Rela;
#define DT_NEEDED 1
#define DT_NULL 0
#define DT_INIT 12
#define DT_FINI 13
#define PT_INTERP 3
#define PT_TLS 7
#define PT_GNU_EH_FRAME 0x6474e550
enum uio_seg { UIO_SYSSPACE, UIO_USERSPACE };
struct thread { void *td_ucred; };
struct vnode { int v_type; FILE *fp; };
struct vattr { int64_t va_size; };
static const char *last_reason, *last_kind;
static int refused_count, fault_errno, fault_short;
static int64_t fault_off = -1;
static int getattr(struct vnode *vp, struct vattr *va) {
 struct stat st; if (fstat(fileno(vp->fp), &st)) return errno;
 va->va_size=st.st_size; return 0;
}
#define VOP_GETATTR(v,a,c) getattr(v,a)
static int vn_rdwr(int rw,struct vnode *vp,void *buf,size_t len,off_t off,enum uio_seg seg,int flags,void *cred,void *nc,ssize_t *resid,struct thread *td) {
 if (off == fault_off) {
  if (fault_errno) return fault_errno;
  if (fault_short) { *resid = 1; return 0; }
 }
 if(fseeko(vp->fp,off,SEEK_SET)) return errno;
 *resid=len-fread(buf,1,len,vp->fp); return ferror(vp->fp)?EIO:0;
}
static void sce_dynlib_refused(struct thread *td,const char *path,const char *why) { last_reason=why; last_kind=path; refused_count++; }
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) free(p)

#define DT_PLTRELSZ 2
#define DT_PLTGOT 3
#define DT_HASH 4
#define DT_STRTAB 5
#define DT_SYMTAB 6
#define DT_RELA 7
#define DT_RELASZ 8
#define DT_RELAENT 9
#define DT_STRSZ 10
#define DT_SYMENT 11
#define DT_PLTREL 20
#define DT_JMPREL 23
