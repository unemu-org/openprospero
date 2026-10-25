/* Own lazy provider, eager DATA alias, unload reset and explicit-file permissions. */
#include "../images/sce_test.h"
extern u64 unresolved_value(int);
__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct { u64 size; unsigned magic, entries; u64 sdk, rest[7]; }
process_param = { 0x50, 0x4942524f, 1, 0x01000051, {0} };
static u64 slot(void)
{
 const unsigned char *p;
 __asm__("lea unresolved_value@PLT(%%rip), %0" : "=r"(p));
 return (*(const volatile u64 *)(p+6+*(const int *)(p+2)));
}
static int list(int *h, u64 *n)
{
 int f;
 return (sc6(592, (i64)h, 16, (i64)n, 0, 0, 0, &f) == 0 && !f && *n <= 16);
}
static int siblings(void)
{
 int handles[16], a=-1, b=-1, importer=-1, f;
 u64 before=0, count=0, addr=0;
 i64 r;
 if(!list(handles,&before)) return (30);
 r=sc6(594,(i64)"/root/orbis/dynlib/sibling-a.prx",0,(i64)&a,0,0,0,&f);
 if(f || r || a<0 || !list(handles,&count) || count!=before+1) return (31);
 /* A matching module is loaded, but no file exports this library. Any
  * sibling temporarily discovered during the failed call must roll back. */
 r=sc6(594,(i64)"/root/orbis/dynlib/sibling-missing.prx",0,(i64)&importer,0,0,0,&f);
 if(!f || r!=2 || importer!=-1 || !list(handles,&count) || count!=before+1) return (32);
 out("needed: absent sibling library logs unresolved-data and rolls back\n");
 r=sc6(594,(i64)"/root/orbis/dynlib/sibling-import.prx",0,(i64)&importer,0,0,0,&f);
 if(f || r || importer<0 || !list(handles,&count) || count!=before+3) return (33);
 r=sc6(591,importer,(i64)"sibling_check",(i64)&addr,0,0,0,&f);
 if(f || r || !addr || !((int (*)(void))addr)()) return (34);
 for(u64 i=0;i<count;i++) {
  addr=0;r=sc6(591,handles[i],(i64)"sibling_b",(i64)&addr,0,0,0,&f);
  if(!f && !r && addr) b=handles[i];
 }
 if(b<0 || b==a || b==importer || a==importer) return (35);
 r=sc6(595,a,0,0,0,0,0,&f);if(!f || r!=16) return (36);
 r=sc6(595,b,0,0,0,0,0,&f);if(!f || r!=16) return (37);
 out("needed: same-module sibling libraries resolve R64 and JUMP_SLOT; DATA pins both\n");
 r=sc6(595,importer,0,0,0,0,0,&f);if(f || r) return (38);
 r=sc6(595,b,0,0,0,0,0,&f);if(f || r) return (39);
 r=sc6(595,a,0,0,0,0,0,&f);if(f || r) return (40);
 if(!list(handles,&count) || count!=before) return (41);
 return (0);
}
int main(void)
{
 u64 initial=slot(), count=0, before=0, addr=0;
 int handles[16], h=-1, f;
 i64 r;
 const unsigned char *plt;
 __asm__("lea unresolved_value@PLT(%%rip), %0" : "=r"(plt));
 if (initial != (u64)(plt+6) || !list(handles,&before)) return (1);
 out("needed: provider absent at main, import unresolved\n");
 r=sc6(594,(i64)"/root/orbis/dynlib/many-needed.prx",0,(i64)&h,0,0,0,&f);
 if(f || r || h<0 || !list(handles,&count) || count!=before+1) return (25);
 r=sc6(595,h,0,0,0,0,0,&f);
 if(f || r || !list(handles,&count) || count!=before) return (26);
 h=-1;
 out("needed: module with 89 DT_NEEDED filenames loads and unloads\n");
 r=sc6(594,(i64)"/root/orbis/dynlib/lazy-data.prx",0,(i64)&h,0,0,0,&f);
 if (!f || r!=2 || h!=-1 || !list(handles,&count) || count!=before) return (2);
 out("needed: absent DATA provider refused and rolled back\n");
 r=sc6(594,(i64)"/root/orbis/dynlib/alias-parent.prx",0,(i64)&h,0,0,0,&f);
 if (f || r!=0 || h<0) return (3);
 r=sc6(591,h,(i64)"unresolved_value",(i64)&addr,0,0,0,&f);
 if (f || r!=0 || addr==0 || slot()!=addr || unresolved_value(0)==0) return (4);
 out("needed: explicit provider load binds existing executable PLT\n");
 r=sc6(595,h,0,0,0,0,0,&f);
 if(f || r!=0 || slot()!=initial || !list(handles,&before)) return (5);
 out("needed: unload resets executable PLT to resolver\n");
 /* Remove the old own testmod, then let a DATA import discover its
  * replacement from the requesting object's directory. */
 int old=-1, provider=-1;
 for (u64 i=0;i<before;i++) {
  addr=0; r=sc6(591,handles[i],(i64)"testmod_add",(i64)&addr,0,0,0,&f);
  if(!f && r==0 && addr) old=handles[i];
 }
 if(old<0) return (8);
 r=sc6(595,old,0,0,0,0,0,&f); if(f || r) return (9);
 /* The provider is present before RELA relocation, then retired and replaced. */
 int rela=-1;
 r=sc6(594,(i64)"/root/orbis/dynlib/testmod2.prx",0,(i64)&provider,0,0,0,&f);
 if(f || r || provider<0) return (15);
 r=sc6(594,(i64)"/root/orbis/dynlib/rela-parent.prx",0,(i64)&rela,0,0,0,&f);
 if(f || r || rela<0) return (16);
 addr=0;r=sc6(591,rela,(i64)"unresolved_value",(i64)&addr,0,0,0,&f);
 if(f || r || !addr) return (17);
 u64 (*rela_slot)(int)=(void *)addr;
 addr=0;r=sc6(591,provider,(i64)"testmod_add",(i64)&addr,0,0,0,&f);
 if(f || r || !addr || rela_slot(0)!=addr) return (18);
 u64 retired=addr;
 r=sc6(595,provider,0,0,0,0,0,&f);
 if(f || r || rela_slot(0)==retired || !rela_slot(0)) return (19);
 r=sc6(594,(i64)"/root/orbis/dynlib/testmod2.prx",0,(i64)&provider,0,0,0,&f);
 if(f || r || provider<0) return (20);
 addr=0;r=sc6(591,provider,(i64)"testmod_add",(i64)&addr,0,0,0,&f);
 if(f || r || !addr || addr==retired || rela_slot(0)!=addr) return (21);
 addr=0;r=sc6(591,rela,(i64)"unresolved_call",(i64)&addr,0,0,0,&f);
 if(f || r || !addr || ((int (*)(int))addr)(0)!=3) return (22);
 r=sc6(595,rela,0,0,0,0,0,&f);if(f || r) return (23);
 r=sc6(595,provider,0,0,0,0,0,&f);if(f || r) return (24);
 provider=-1;
 out("needed: initially resolved RELA JMP_SLOT resets and rebinds replacement provider\n");
 int sibling_error=siblings();
 if(sibling_error) return (sibling_error);
 /* Alias preview must encounter a real EACCES as an unprivileged process. */
 r=sc6(23,65534,0,0,0,0,0,&f);if(f || r) return (6);
 if(!list(handles,&before)) return (10);
 h=-1;r=sc6(594,(i64)"/tmp/data-auto/unresolved-data.prx",0,(i64)&h,0,0,0,&f);
 if(f || r || h<0 || !list(handles,&count) || count!=before+2) return (11);
 for(u64 i=0;i<count;i++) {
  addr=0;r=sc6(591,handles[i],(i64)"m2_missing_first",(i64)&addr,0,0,0,&f);
  if(!f && !r && addr) provider=handles[i];
 }
 if(provider<0) return (12);
 r=sc6(595,provider,0,0,0,0,0,&f);if(!f || r!=16) return (13);
 out("needed: DATA provider eagerly loaded; live DATA prevents unload\n");
 out("needed: DATA alias found after unreadable and malformed unrelated candidates\n");
 if(!list(handles,&before)) return (14);
 h=-1;
 r=sc6(594,(i64)"/tmp/needed-denied/op-unreadable.prx",0,(i64)&h,0,0,0,&f);
 if(!f || r!=13 || h!=-1 || !list(handles,&count) || count!=before) return (7);
 out("needed: explicit unreadable provider fails EACCES\n");
 return (0);
}
