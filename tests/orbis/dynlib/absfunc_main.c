/* Entered after 599 by our runtime double; no firmware service calls. */
#include "../images/sce_test.h"
extern u64 absfunc_slot(unsigned);
extern int (*volatile absfunc_r64)(int, int);
__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct { u64 size; unsigned magic, entries; u64 sdk, rest[7]; }
process_param = { 0x50, 0x4942524f, 1, 0x01000051, {0} };
static int list(int *handles, u64 *count)
{
 int f;
 return (sc6(592,(i64)handles,32,(i64)count,0,0,0,&f)==0 && !f && *count<=32);
}
static int load(const char *path)
{
 int f, h=-1;
 return (sc6(594,(i64)path,0,(i64)&h,0,0,0,&f)==0 && !f ? h : -1);
}
static int unload(int h)
{
 int f;
 i64 r=sc6(595,h,0,0,0,0,0,&f);
 return (f ? (int)r : 0);
}
static u64 symbol(int h, const char *name)
{
 int f;u64 value=0;
 return (sc6(591,h,(i64)name,(i64)&value,0,0,0,&f)==0 && !f ? value : 0);
}
int main(long *ap)
{
 int handles[32], module, provider;
 u64 count=0, before=0, initial[4], other[4], addr=0;
 const char *mode=ap[0]==2 ? (const char *)ap[2] : "";
 if(!list(handles,&before)) return (1);
 for(u64 i=0;i<before;i++) if(symbol(handles[i],"absfunc_target")) return (2);
 for(unsigned i=0;i<4;i++) { initial[i]=absfunc_slot(i);if(!initial[i]) return (3); }
 if(initial[0]==initial[1] || initial[1]==initial[2]) return (4);
 out("absfunc: main reached, provider absent, R64/GLOB_DAT/addend slots pending\n");
 if(mode[0]=='c') {
  if(mode[4]=='1') return (absfunc_r64(1,2));
  return (((int (*)(int,int))absfunc_slot(1))(1,2));
 }
 module=load("/root/orbis/dynlib/absfunc-import.prx");
 if(module<0 || !list(handles,&count) || count!=before+1) return (5);
 u64 (*slot)(unsigned)=(void *)symbol(module,"absfunc_slot");
 if(!slot) return (6);
 for(unsigned i=0;i<4;i++) { other[i]=slot(i);if(!other[i]) return (7); }
 /* Copy the pending words and private RELA ordinals, then fault COW pages
  * in the child through arrival and unload. The parent must stay pending. */
 int f, status=-1, sync[2];
 char token=0;
 if(sc6(135,1,1,0,(i64)sync,0,0,&f) || f) return (31);
 i64 child=sc6(2,0,0,0,0,0,0,&f);
 if(f) return (19);
 if(child==0) {
  sc6(6,sync[0],0,0,0,0,0,&f);
  for(unsigned i=0;i<4;i++)
   if(absfunc_slot(i)!=initial[i] || slot(i)!=other[i]) sys_exit(20);
  int h=load("/root/orbis/dynlib/abs-provider.prx");
  u64 target=symbol(h,"absfunc_target");
  if(h<0 || !target) sys_exit(21);
  for(unsigned i=0;i<4;i++)
   if(absfunc_slot(i)!=target+(i==2?19:0) || slot(i)!=target+(i==2?19:0)) sys_exit(22);
  if(((int (*)(int,int))absfunc_slot(3))(1,2)!=3) sys_exit(23);
  token='B';
  if(sc6(4,sync[1],(i64)&token,1,0,0,0,&f)!=1 || f) sys_exit(32);
  if(sc6(3,sync[1],(i64)&token,1,0,0,0,&f)!=1 || f || token!='P') sys_exit(33);
  if(unload(h)) sys_exit(23);
  for(unsigned i=0;i<4;i++)
   if(absfunc_slot(i)!=initial[i] || slot(i)!=other[i]) sys_exit(24);
  sys_exit(0);
 }
 sc6(6,sync[1],0,0,0,0,0,&f);
 if(sc6(3,sync[0],(i64)&token,1,0,0,0,&f)!=1 || f || token!='B') return (34);
 /* The child is blocked with its provider still loaded: checking after
  * its reset alone could hide an accidental write into shared pages. */
 for(unsigned i=0;i<4;i++)
  if(absfunc_slot(i)!=initial[i] || slot(i)!=other[i]) return (35);
 if(!list(handles,&count) || count!=before+1) return (36);
 token='P';
 if(sc6(4,sync[0],(i64)&token,1,0,0,0,&f)!=1 || f) return (37);
 sc6(6,sync[0],0,0,0,0,0,&f);
 if(sc6(7,child,(i64)&status,0,0,0,0,&f)!=child || f || status) return (25);
 if(!list(handles,&count) || count!=before+1) return (26);
 for(unsigned i=0;i<4;i++)
  if(absfunc_slot(i)!=initial[i] || slot(i)!=other[i]) return (27);
 out("absfunc: copying fork inherits pending slots; child arrival/reset leaves parent pending\n");
 provider=load("/root/orbis/dynlib/abs-provider.prx");
 addr=symbol(provider,"absfunc_target");
 if(provider<0 || !addr || !list(handles,&count) || count!=before+2) return (8);
 for(unsigned i=0;i<4;i++)
  if(absfunc_slot(i)!=addr+(i==2?19:0) || slot(i)!=addr+(i==2?19:0)) return (9);
 if(absfunc_r64(1,2)!=3 || ((int (*)(int,int))absfunc_slot(3))(1,2)!=3) return (10);
 out("absfunc: explicit provider arrival binds executable and already-loaded module\n");
 if(unload(provider)) return (11);
 for(unsigned i=0;i<4;i++) if(absfunc_slot(i)!=initial[i] || slot(i)!=other[i]) return (12);
 out("absfunc: unload resets all function address slots to diagnostic thunks\n");
 provider=load("/root/orbis/dynlib/abs-provider.prx");
 u64 replacement=symbol(provider,"absfunc_target");
 if(provider<0 || !replacement || replacement==addr) return (13);
 for(unsigned i=0;i<4;i++)
  if(absfunc_slot(i)!=replacement+(i==2?19:0) || slot(i)!=replacement+(i==2?19:0)) return (14);
 if(unload(module)) return (15);
 module=load("/root/orbis/dynlib/absfunc-import.prx");
 slot=(void *)symbol(module,"absfunc_slot");
 if(module<0 || !slot) return (28);
 for(unsigned i=0;i<4;i++) if(slot(i)!=replacement+(i==2?19:0)) return (29);
 if(((int (*)(int,int))slot(3))(1,2)!=3) return (30);
 out("absfunc: packed unaligned R64 binds with provider present and on arrival\n");
 if(unload(module) || unload(provider)) return (15);
 out("absfunc: reload rebinds R64 with addend and GLOB_DAT without addend\n");
 module=load("/root/orbis/dynlib/absfunc-data.prx");
 if(module<0 || !list(handles,&count) || count!=before+2) return (16);
 provider=-1;
 for(u64 i=0;i<count;i++) if(symbol(handles[i],"absfunc_target")) provider=handles[i];
 int (*read_data)(void)=(void *)symbol(module,"absfunc_data_read");
 if(provider<0 || !read_data || read_data()!=73 || unload(provider)!=16) return (17);
 if(unload(module) || unload(provider) || !list(handles,&count) || count!=before) return (18);
 out("absfunc: STT_OBJECT eagerly discovers provider and prevents live-data unload\n");
 return (0);
}
