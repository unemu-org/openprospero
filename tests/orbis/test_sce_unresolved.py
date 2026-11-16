"""Host checks: compile the production resolver/relocator, never execute Sony code.

M2_FIXTURE_DIR optionally points at build_dynlib's own generated ELF directory.
"""
import ctypes
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest

from dynlib_oracle import Image, nid

ROOT = Path(__file__).resolve().parents[2]
SCE = ROOT / "kernel/sys/compat/sce"

SHIM = r"""
#define _KERNEL
#include <sys/types.h>
#include <sys/queue.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>
#include <stdio.h>
#include <stdarg.h>
#include <errno.h>
#include <stdlib.h>
#define M_SCE_DYNLIB 0
#define M_WAITOK 0
#define M_ZERO 0
#define mallocarray(n,s,t,f) calloc(n,s)
#define MAXPATHLEN 1024
#define VM_MAXUSER_ADDRESS UINT64_C(0x0000800000000000)
#define STB_LOCAL 0
#define STB_GLOBAL 1
#define STB_WEAK 2
#define SHN_UNDEF 0
#define ELF64_ST_BIND(i) ((i) >> 4)
#define ELF64_ST_TYPE(i) ((i) & 15)
#define STT_NOTYPE 0
#define STT_OBJECT 1
#define STT_FUNC 2
#define STT_TLS 6
#define ELF64_R_TYPE(i) ((uint32_t)(i))
#define ELF64_R_SYM(i) ((i) >> 32)
#define R_X86_64_NONE 0
#define R_X86_64_64 1
#define R_X86_64_GLOB_DAT 6
#define R_X86_64_JMP_SLOT 7
#define R_X86_64_RELATIVE 8
#define R_X86_64_DTPMOD64 16
#define R_X86_64_DTPOFF64 17
#define R_X86_64_TPOFF64 18
typedef uintptr_t vm_offset_t;
typedef size_t vm_size_t;
typedef struct { uint32_t st_name; uint8_t st_info, st_other; uint16_t st_shndx;
 uint64_t st_value, st_size; } Elf64_Sym;
typedef struct { uint64_t r_offset, r_info; int64_t r_addend; } Elf64_Rela;
struct sx { int unused; };
struct knlist { int unused; };
struct proc { int unused; };
struct thread { struct proc *td_proc; };
static __attribute__((unused)) void sce_xi_dynlib_range(struct thread *t, uint64_t a, uint64_t n, uint32_t f) { (void)t;(void)a;(void)n;(void)f; }
static int writes, provider_logs;
static char event[64];
static char message[256];
static int proc_writemem(struct thread *td, struct proc *p, vm_offset_t va,
 const void *v, size_t n) { memcpy((void *)va,v,n); writes++; return n; }
static void maybe_yield(void) {}
static void sce_unsupported(struct thread *td, const char *area, const char *fmt, ...) {
 va_list ap;
 snprintf(event,sizeof(event),"%s",area);
 va_start(ap,fmt); vsnprintf(message,sizeof(message),fmt,ap); va_end(ap);
}
void sce_dynlib_unresolved_provider(struct thread *td, const char *module, const char *provider) {
 provider_logs++;
 snprintf(event,sizeof(event),"unresolved-provider");
 snprintf(message,sizeof(message),"%s needs %s",module,provider);
}
static const char sce_nid_alphabet[] =
 "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-";
"""

API = r"""
#define CHECK(c) do { if (!(c)) { result=__LINE__; goto out; } } while (0)
int run_sibling_case(int which) {
 struct sce_obj obj={0}, a={0}, b={0}, *provider=NULL;
 struct sce_aspace aspace={0}; struct sce_proc sp={.aspace=&aspace};
 const Elf64_Sym *found=NULL;
 const char *need=NULL;
 char names[]="\0AAAAAAAAAAA#A#B\0AAAAAAAAAAA#A#A\0";
 Elf64_Sym sym[2]={{0},{.st_name=1,.st_info=0x12}};
 Elf64_Sym exp={.st_name=17,.st_info=0x12,.st_shndx=1,.st_value=0x40};
 Elf64_Rela rela={0,(UINT64_C(1)<<32)|1,0};
 int skipped, result=0;
 obj.module=(struct sce_libref){.id=0,.name="importer"};
 obj.imports[0]=(struct sce_libref){.id=0,.name="wanted"};obj.nimports=1;
 obj.needed[0]=(struct sce_libref){.id=1,.name="shared"};obj.nneeded=1;
 obj.needed_files[0]="a.prx";obj.needed_files[1]="b.prx";obj.nneeded_files=2;
 obj.strtab=names;obj.strsz=sizeof(names);obj.symtab=sym;obj.nsyms=2;
 obj.rela=&rela;obj.nrela=1;
 a.module.name=b.module.name="shared";a.relocated=b.relocated=true;
 a.exports[0]=(struct sce_libref){.id=0,.name="other"};a.nexports=1;
 b.exports[0]=(struct sce_libref){.id=0,.name="wanted"};b.nexports=1;
 a.strtab=b.strtab=names;a.strsz=b.strsz=sizeof(names);
 a.symtab=b.symtab=&exp;a.nsyms=b.nsyms=1;
 TAILQ_INIT(&aspace.objs);TAILQ_INSERT_TAIL(&aspace.objs,&obj,link);
 TAILQ_INSERT_TAIL(&aspace.objs,&a,link);
 if(which==1) a.relocated=false; /* failed unrelated library cannot hide sibling */
 if(which==2) a.exports[0].name="wanted"; /* library present, NID absent */
 if(which==3) { a.exports[0].name="wanted";a.relocated=false; }
 if(which==4) { /* Valid sibling after an earlier matching library lacks NID. */
  a.exports[0].name="wanted";a.nsyms=0;
  TAILQ_INSERT_TAIL(&aspace.objs,&b,link);
 }
 if(which==2 || which==3) a.nsyms=0;
 int error=sce_resolve(&sp,&obj,1,&provider,&found,&skipped);
 if(which==3) { CHECK(error==ENOENT); goto out; }
 CHECK(error==0);
 if(which==2) { CHECK(found==NULL && skipped==-1); goto out; }
 if(which!=4) {
  CHECK(found==NULL && skipped==0);
  CHECK(sce_dynlib_data_need(&sp,&obj,&need)==ENOENT); /* FUNC never discovers */
  sym[1].st_info=0x10;
  CHECK(sce_dynlib_data_need(&sp,&obj,&need)==0); /* NOTYPE without provider stays eager */
  sym[1].st_info=0x11; /* explicit object retains eager discovery */
  CHECK(sce_dynlib_data_need(&sp,&obj,&need)==0 && !strcmp(need,"shared"));
  rela.r_info=(UINT64_C(1)<<32)|7;
  CHECK(sce_dynlib_data_need(&sp,&obj,&need)==ENOENT); /* calls stay lazy */
  TAILQ_INSERT_TAIL(&aspace.objs,&b,link);
 }
 CHECK(sce_resolve(&sp,&obj,1,&provider,&found,&skipped)==0);
 CHECK(found==&exp && provider==&b && skipped==-1);
 rela.r_info=(UINT64_C(1)<<32)|1;
 sym[1].st_info=0x10;
 CHECK(sce_dynlib_function_reloc(&sp,&obj,&rela)); /* loaded export fallback */
 sym[1].st_info=0x11;
 CHECK(!sce_dynlib_function_reloc(&sp,&obj,&rela)); /* OBJECT beats export FUNC */
 sym[1].st_info=0x16;
 CHECK(!sce_dynlib_function_reloc(&sp,&obj,&rela));
 sym[1].st_info=0x12;rela.r_info=(UINT64_C(1)<<32)|16;
 CHECK(!sce_dynlib_function_reloc(&sp,&obj,&rela)); /* TLS relocation stays eager */
out:
 return result;
}
int run_case(int which) {
 struct sce_obj obj={0}, provider={0};
 struct sce_aspace aspace={0}; struct sce_proc sp={.aspace=&aspace};
 struct thread td={0};
 char names[]="\0AAAAAAAAAAA#A#B\0BBBBBBBBBBB#A#B\0CCCCCCCCCCC#A#B\0";
 char long_module[256];
 Elf64_Sym syms[4]={{0},{.st_name=1,.st_info=0x12},
  {.st_name=17,.st_info=0x12},{.st_name=33,.st_info=0x12}};
 Elf64_Sym exp={.st_name=17,.st_info=0x12,.st_shndx=1,.st_value=0x1234};
 Elf64_Rela jumps[3]={{0,(UINT64_C(3)<<32)|7,0},
  {8,(UINT64_C(2)<<32)|7,0},{16,(UINT64_C(1)<<32)|7,0}};
 Elf64_Rela rela={24,8,0x4321}; uint64_t slots[4]={0}; int error, result=0;
 writes=0; provider_logs=0; event[0]=0;
 obj.base=(uintptr_t)slots; obj.nwsegs=1;
 obj.wsegs[0].start=obj.base; obj.wsegs[0].end=obj.base+sizeof(slots);
 obj.module=(struct sce_libref){.id=0,.name="importer"};
 obj.imports[0]=(struct sce_libref){.id=0,.name="library"}; obj.nimports=1;
 obj.needed_files[0]="provider.prx"; obj.nneeded_files=1;
 strcpy(provider.path,"/app0/provider.prx");
 obj.needed[0]=(struct sce_libref){.id=1,.name="provider"}; obj.nneeded=1;
 obj.strtab=names; obj.strsz=sizeof(names); obj.symtab=syms; obj.nsyms=4;
 obj.jmprel=jumps; obj.njmprel=3; obj.rela=&rela; obj.nrela=1;
 provider.module.name="provider"; provider.relocated=true; provider.base=0x10000;
 provider.exports[0]=(struct sce_libref){.id=0,.name="library"}; provider.nexports=1;
 provider.strtab=names; provider.strsz=sizeof(names); provider.symtab=&exp; provider.nsyms=1;
 TAILQ_INIT(&sp.aspace->objs); TAILQ_INSERT_TAIL(&sp.aspace->objs,&obj,link);
 TAILQ_INSERT_TAIL(&sp.aspace->objs,&provider,link);
 if (which==1) syms[3].st_info=0x22;             /* weak missing */
 if (which==2) { jumps[0].r_info=(UINT64_C(3)<<32)|6; syms[3].st_info=0x11; }
 if (which==3) { jumps[0].r_info=(UINT64_C(3)<<32)|1; syms[3].st_info=0x11; }
 if (which==4) provider.module.name="other";     /* missing provider */
 if (which==5) syms[3].st_name=sizeof(names);    /* invalid string */
 if (which==6) jumps[0].r_info=(UINT64_C(99)<<32)|7;
 if (which==7) jumps[0].r_offset=sizeof(slots);  /* outside writable range */
 if (which==8) { obj.rela=&jumps[0]; obj.njmprel=0; } /* no JMPREL index */
 if (which==9) { syms[2].st_info=0x22; }        /* weak resolved */
 if (which==10) { provider.base=0; exp.st_value=0; } /* real address zero */
 if (which==11) provider.exports[0].name="wrong-library";
 if (which==12) jumps[0].r_info=(UINT64_C(3)<<32)|16; /* missing TLS */
 if (which==13) { /* Later 594 sees the path left by failed startup. */
  provider.relocated=false; provider.pending=false;
  CHECK(sce_find_path(&sp,"/app0/provider.prx")==&provider);
 }
 if (which==14) { provider.relocated=false; provider.pending=true; }
 if (which==15) { jumps[1].r_info=(UINT64_C(2)<<32)|1; jumps[1].r_addend=19; }
 if (which>=16 && which<=28) syms[3].st_info=((which-13)<<4)|2; /* bindings 3..15 */
 if (which==29 || which==30) {
  syms[3].st_info=0x11;
  jumps[0].r_info=(UINT64_C(3)<<32)|6;
  if (which==29) { obj.module.name="imp\n\033\177"; names[33]='\n'; }
  else { memset(long_module,'Q',sizeof(long_module)); obj.module.name=long_module; }
 }
 if (which>=31 && which<=34) {
  provider.module.name="other"; obj.needed_skipped[0]=true;
  if (which==31) syms[3].st_info=0x22;
  else { syms[3].st_info=0x11; jumps[0].r_info=(UINT64_C(3)<<32)|(which==32 ? 6 : which==33 ? 1 : 16); }
 }
 if (which==35) { /* module metadata alone, with no DT_NEEDED file */
  provider.module.name="other"; obj.nneeded_files=0;
 }
 if (which==36 || which==37 || which==39) {
  obj.needed_skipped[0]=true; provider.module.name="other";
  if (which==37) { provider.module.name="provider"; provider.relocated=false; }
  if (which==39) { obj.needed[1]=obj.needed[0]; obj.needed[1].id=2; obj.nneeded=2; }
 }
 if (which==38) { provider.module.name="other"; obj.needed_skipped[1]=true; }
 if (which==40) { obj.rela=&jumps[0]; obj.njmprel=SCE_DYNLIB_MAX_JMPREL; }
 if (which>=41 && which<=44) {
  jumps[0].r_info=(UINT64_C(3)<<32)|(which==42 ? 6 : 1);
  jumps[0].r_addend=19;
  if (which==43) syms[3].st_info=0x10; /* untyped absent import stays eager */
  if (which==44) { syms[3].st_info=0x16; } /* TLS symbol in absolute form */
  const char *need=NULL;
  CHECK(sce_dynlib_data_need(&sp,&obj,&need)==ENOENT); /* loaded library lacks NID */
 }
 if(which>=45 && which<=48) {
  obj.nrela=0;obj.njmprel=1;jumps[0].r_offset=1;
  jumps[0].r_info=(UINT64_C(3)<<32)|(which>=47 ? 6 : 1);
  jumps[0].r_addend=19;
  if(which==46 || which==48) exp.st_name=33;
 }
 error=sce_dynlib_relocate(&td,&sp,&obj);
 if(which>=45 && which<=48) {
  uint64_t value;memcpy(&value,(char *)slots+1,sizeof(value));
  CHECK(error==0 && obj.relocated);
  CHECK(value==(which==46 ? 0x11234+19 : which==48 ? 0x11234 : 0x20000));
  CHECK(((unsigned char *)slots)[0]==0 && ((unsigned char *)slots)[9]==0);
 } else if (which==43 || which==44 || which==1 || which==2 || which==3 || which==12 || which==13 ||
     (which>=16 && which<=34) || which==37) {
  CHECK(error==ENOENT && slots[0]==0 && !obj.relocated);
  CHECK(provider_logs==0);
  if (which==2 || which==3 || which==12) CHECK(!strcmp(event,"unresolved-data"));
  if (which>=16 && which<=28) CHECK(writes==1); /* only the preceding RELATIVE */
  if (which==29) CHECK(!strcmp(message,
   "imp\\x0a\\x1b\\x7f: \\x0aCCCCCCCCCC#A#B relocation type 6"));
  if (which==30) {
   CHECK(strlen(message)==63+strlen(": CCCCCCCCCCC#A#B relocation type 6"));
   CHECK(!strncmp(message,long_module,63));
   CHECK(!strcmp(message+63,": CCCCCCCCCCC#A#B relocation type 6"));
  }
 } else if ((which>=5 && which<=7) || which==40) {
  CHECK(error==ENOEXEC && slots[0]==0 && !obj.relocated);
 } else if (which==8) {
  CHECK(error==0 && obj.relocated && obj.nplt_rela==1);
  CHECK(obj.plt_rela[0]==0 && obj.plt_compact[0] && slots[0]==0x20000);
 } else {
  CHECK(error==0 && obj.relocated);
  CHECK(slots[0]==UINT64_C(0x20000));
  CHECK(slots[2]==UINT64_C(0x20020));
  CHECK(slots[3]==obj.base+0x4321);
  CHECK(slots[1]==(which==10 ? 0 : which==11 || which==4 || which==35 || which==36 || which==38 || which==39 ? UINT64_C(0x20010) :
   which==15 ? 0x11234+19 : 0x11234));
  CHECK(writes==4);
  CHECK(provider_logs==0);
  CHECK(sce_dynlib_relocate(&td,&sp,&obj)==0 && writes==4);
  CHECK(provider_logs==0);
  if (which==0) {
   exp.st_name=33; /* provider now has the export for slot 0 */
   CHECK(sce_dynlib_relocate(&td,&sp,&obj)==0 && writes==4);
   CHECK(slots[0]==UINT64_C(0x20000));
  }
 }
out:
 free(obj.plt_rela); free(obj.plt_cont); free(obj.plt_compact); free(obj.lazy_miss_logged);
 return result;
}
"""


class ProductionRelocations(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="sce-unresolved-")
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc:
            raise RuntimeError("host clang required")
        source = (SCE / "sce_dynlib.c").read_text()
        header = (SCE / "sce_dynlib.h").read_text()
        structures = header[header.index("struct sce_module_segment {"):
                            header.index("/* The layout asserts")]
        structures += header[header.index("struct sce_libref {"):
                             header.index("struct sce_proc\t*sce_proc_get")]
        defines = "\n".join(l for l in header.splitlines() if l.startswith("#define\tSCE_"))
        helpers = source[source.index("/* Decode a library or module id"):
                         source.index("/* A pointer to [off, off+len)")]
        symbols = source[source.index("static const char *\nsce_sym_name"):
                         source.index("int\nsce_dynlib_dlsym")]
        relocate = source[source.index("static int\nsce_write64"):
                          source.index("/*\n * Take out every object loaded after")]
        escape = source[source.index("/* Bound both input reads"):
                        source.index("static struct mtx sce_refused_mtx")]
        c = Path(cls.tmp.name) / "reloc.c"
        sys_source = (SCE / "sce_dynlib_sys.c").read_text()
        find_path = sys_source[sys_source.index("static struct sce_obj *\nsce_find_path"):
                               sys_source.index("static struct sce_obj *\nsce_find_module")]
        plt = """
static void sce_dynlib_plt_record(struct thread *t,struct sce_obj *o,const Elf64_Rela *r,size_t i) { o->plt_cont[i]=0x20000+i*16; }
static int sce_dynlib_plt_setup(struct thread *t,struct sce_proc *s,struct sce_obj *o) { for(size_t i=0;i<o->nplt_slots;i++) if(o->plt_compact[i]) o->plt_cont[i]=0x20000+i*16; return 0; }
"""
        c.write_text(SHIM + defines + "\n" + structures + plt + helpers + symbols + escape + relocate + find_path + API)
        lib = c.with_suffix(".so")
        subprocess.run([cc, "-shared", "-fPIC", "-O2", "-Wall", "-Werror",
                        "-I", str(ROOT / "kernel/sys"), str(c),
                        "-o", str(lib)], check=True)
        cls.lib = ctypes.CDLL(str(lib))

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_production_resolution_and_relocation(self):
        cases = ["JMPREL index not symbol or unresolved ordinal", "weak unresolved refusal",
                 "strong GLOB_DAT refusal", "strong R64 refusal", "absent provider",
                 "invalid string", "invalid symbol index", "invalid writable target",
                 "JMP_SLOT in RELA gets private ordinal", "resolved weak", "resolved address zero",
                 "wrong export library", "missing TLS", "failed provider excluded",
                 "pending provider included", "resolved R64 addend",
                 *[f"unresolved binding {b} refused" for b in range(3, 16)],
                 "unresolved DATA diagnostic escapes controls",
                 "unresolved DATA diagnostic bounds module text",
                 "absent provider weak refusal", "absent provider DATA refusal",
                 "absent provider R64 refusal", "absent provider TLS refusal",
                 "module with no DT_NEEDED fails", "recorded skipped provider succeeds once",
                 "failed provider overrides skipped marker", "unrelated skip cannot authorise import",
                 "duplicate module names log only once", "combined PLT ordinal limit",
                 "pending absolute FUNC", "pending GLOB_DAT FUNC",
                 "untyped missing export refusal", "absolute TLS symbol refusal",
                 "packed R64 pending", "packed R64 resolved",
                 "packed GLOB_DAT pending", "packed GLOB_DAT resolved"]
        for i, name in enumerate(cases):
            with self.subTest(name=name):
                self.assertEqual(self.lib.run_case(i), 0, "C harness failure line")

    def test_declared_absent_provider_defers(self):
        self.assertEqual(self.lib.run_case(4), 0)

    def test_sibling_library_discovery_and_missing_export_distinction(self):
        for case in range(5):
            with self.subTest(case=case):
                self.assertEqual(self.lib.run_sibling_case(case), 0, "C harness failure line")

    def test_import_metadata_defers_without_filename(self):
        self.assertEqual(self.lib.run_case(35), 0)

    def test_failed_startup_provider_reused_by_path_fails(self):
        self.assertEqual(self.lib.run_case(13), 0)


@unittest.skipUnless(os.environ.get("M2_FIXTURE_DIR"), "set M2_FIXTURE_DIR after build_dynlib")
class OwnFixture(unittest.TestCase):
    def test_absolute_function_and_real_object_fixture_types(self):
        root = Path(os.environ["M2_FIXTURE_DIR"])
        for name in ("absfunc_test", "absfunc-import.prx", "absfunc-data.prx"):
            image = Image(root/name)
            tags = dict(image.tags)
            imports = []
            packed = []
            packed_at = None if name == "absfunc-data.prx" else image.elf_symbol("absfunc_packed")+1
            for off in range(tags[0x6100002f], tags[0x6100002f]+tags[0x61000031], 24):
                at, info, addend = struct.unpack_from("<QQq", image.dynlib, off)
                index = info >> 32
                if index and not image.syms[index][1]:
                    imports.append((info & 0xffffffff, addend,
                                    image.dynlib[tags[0x61000039]+24*index+4]))
                    if at == packed_at:
                        packed.append((at & 7, info & 0xffffffff, addend,
                                       image.dynlib[tags[0x61000039]+24*index+4]))
            with self.subTest(image=name):
                self.assertEqual(sorted(imports), [(1,0,0x11)] if name=="absfunc-data.prx" else
                                 [(1,0,0x12),(1,0,0x12),(1,19,0x12),(6,87,0x12)])
                if name != "absfunc-data.prx":
                    self.assertEqual(packed, [(1, 1, 0, 0x12)])

    def test_rela_jump_fixture_preserves_target_and_native_ordinals(self):
        root = Path(os.environ["M2_FIXTURE_DIR"])
        module = Image(root / "rela-parent.prx")
        tags = dict(module.tags)
        relas = [struct.unpack_from("<QQq", module.dynlib, off) for off in
                 range(tags[0x6100002f], tags[0x6100002f] + tags[0x61000031], 24)]
        jumps = [struct.unpack_from("<QQq", module.dynlib, off) for off in
                 range(tags[0x61000029], tags[0x61000029] + tags[0x6100002d], 24)]
        moved, = [r for r in relas if r[1] & 0xffffffff == 7]
        self.assertTrue(module.syms[moved[1] >> 32][0].startswith(nid("testmod_add") + "#"))
        self.assertIn((moved[0], 0, moved[2]), jumps)
        self.assertNotEqual(moved[0], 0)

    def test_late_provider_matches_import_identity_and_exports(self):
        root = Path(os.environ["M2_FIXTURE_DIR"])
        module = Image(root / "unresolved.prx")
        provider = Image(root / "unresolved-provider.prx")
        self.assertEqual(provider.name, "testmod")
        self.assertIn(provider.name, [module.cstr(v & 0xffffffff)
                                     for t, v in module.tags if t == 0x6100000f])
        libraries = {module.cstr(v & 0xffffffff)
                     for t, v in module.tags if t == 0x61000015}
        self.assertEqual(libraries, {provider.cstr(v & 0xffffffff)
                                     for t, v in provider.tags if t == 0x61000013})
        for name in ("m2_missing_first", "m2_missing_second"):
            self.assertTrue(any(s.startswith(nid(name) + "#A#A") and sh
                                for s, sh, _ in provider.syms))

    def test_finished_fixture_has_two_missing_strong_jumps(self):
        root = Path(os.environ["M2_FIXTURE_DIR"])
        module = Image(root / "unresolved.prx")
        system = root.parents[2] / "system/common/lib"
        loaded = [Image(root / "testmod.prx"), Image(root / "unresolved_test"),
                  Image(system / "libkernel.sprx"), Image(system / "bootdep.sprx")]
        tags = dict(module.tags)
        rows = [struct.unpack_from("<QQq", module.dynlib, o) for o in
                range(tags[0x61000029], tags[0x61000029] + tags[0x6100002d], 24)]
        expected = {nid("m2_missing_first"), nid("m2_missing_second")}
        found = set()
        for index, (_, info, addend) in enumerate(rows):
            symidx = info >> 32
            name, section, _ = module.syms[symidx]
            if name[:11] not in expected:
                continue
            found.add(name[:11])
            self.assertEqual((info & 0xffffffff, addend, section), (7, 0, 0))
            binding = module.dynlib[tags[0x61000039] + symidx * 24 + 4]
            self.assertEqual(binding, 0x12)
            self.assertFalse(any(s.startswith(name[:11] + "#") and sh
                                 for image in [module, *loaded] for s, sh, _ in image.syms))
            self.assertNotEqual(symidx, index)
        self.assertEqual(found, expected)


if __name__ == "__main__":
    unittest.main()
