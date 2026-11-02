#include <time.h>
static struct sce_aspace child_space;
static struct sce_proc child_state={.aspace=&child_space};
static struct proc child_process={.sp=&child_state,.p_pid=101,.p_pptr=&process};
static const uintptr_t va=0x880000000UL;
static void select_process(int child) {
 state.aspace=child?&child_space:&aspace;
 active_space=&spaces[child];process.p_vmspace=active_space;
 process.p_pid=child?101:100;
 state.dmem_identity=child?child_state.dmem_identity:1;
}
static int protect_range(uint64_t token,uint64_t len,int pid,unsigned prot) {
 struct sce_dmem_protect_args p={token,len,pid,prot};
 return dio(0,SCE_DMEM_PROTECT,&p);
}
static int map_batch(uint64_t token,int prot,int *done) {
 struct sce_dmem_batch_entry e={va,token,0x8000,prot,{9,8,7},0};
 struct orbis_batch_map_args a={10,0x10,&e,1,done};
 placed=va;return sys_orbis_batch_map(&td,&a);
}
static struct sce_vm_query query_va(uint64_t token) {
 struct sce_vm_query q={0};
 struct orbis_virtual_query_args a={(void *)va,0,&q,sizeof(q)};
 /* Native map double does not synthesize CPU protections. */
 space.vm_map.header.next->protection=3;
 assert(!sys_orbis_virtual_query(&td,&a));
 assert(space.vm_map.header.next->offset==token);
 assert(q.offset==token && q.mtype==3 && q.prot==0x33 && q.flags==0x12);
 return q;
}
static void token_queries(uint64_t token,int exists) {
 struct sce_dmem_type_args t={.token=token};
 struct sce_dmem_info i={0};
 struct sce_dmem_query_args q={.token=token,.info=(uintptr_t)&i,.size=sizeof(i)};
 assert(dio(0,SCE_DMEM_GET_TYPE,&t)==(exists?0:ENOENT));
 assert(dio(0,SCE_DMEM_QUERY,&q)==(exists?0:EACCES));
 if(exists) {
  q.flags=1;q.token=token+0x4000;
  assert(!dio(0,SCE_DMEM_QUERY,&q) && i.start==token);
  /* The preceding byte belongs to the peer: containing wins over next. */
  q.token=token-1;assert(!dio(0,SCE_DMEM_QUERY,&q) && i.end==token && i.type==0);
  q.token=token;assert(!dio(0,SCE_DMEM_QUERY,&q) && i.start==token);
 }
 if(exists) assert(t.start==token && t.end==token+0x10000 && t.type==3 &&
  i.start==t.start && i.end==t.end && i.type==3 && !i.pad && !t.pad);
}
static void search_begin(void) {
 select_process(0);dreset();
 memset(&child_space,0,sizeof(child_space));
 sce_dmem_init(&child_space);TAILQ_INIT(&child_space.mmap_attrs);
 child_state.dmem_identity=sce_dmem_identity();child_state.dmem_live=false;
 sce_dmem_attach(&child_state);
 spaces[1].vm_map=(struct vm_map){0};
 spaces[1].vm_map.header.next=&spaces[1].vm_map.header;
}
static void search_end(void) {
 select_process(1);reset();sce_dmem_destroy(&child_space);child_state.dmem_live=false;
 select_process(0);dreset();
}
static uint64_t search_allocate(uint64_t start,uint64_t end,uint64_t len) {
 struct sce_dmem_alloc_args a={start,end,len,0,0,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&a));return a.start;
}
static void search_release(uint64_t token,uint64_t len) {
 struct sce_dmem_release_args r={token,len};
 assert(!dio(0,SCE_DMEM_RELEASE,&r));
}
static struct sce_dmem_available_args search_check(uint64_t start,uint64_t end,uint64_t align) {
 struct sce_dmem_available_args av={start,end,align,0};
 struct sce_dmem_available_args before=av;
 int error=dio(0,SCE_DMEM_AVAILABLE,&av);
 assert(error==0 || error==ENOMEM);
 if(error==ENOMEM) { assert(!memcmp(&av,&before,sizeof(av)));av.size=0; }
 struct sce_dmem_alloc_args a={start,end,av.size,align,0,0};
 if(av.size) {
  assert(!dio(0,SCE_DMEM_ALLOCATE,&a) && a.start==av.start);
  search_release(a.start,a.len);
  a=(struct sce_dmem_alloc_args){av.start,av.start+av.size,av.size,align,0,0};
  assert(!dio(0,SCE_DMEM_ALLOCATE,&a) && a.start==av.start);
  search_release(a.start,a.len);
 }
 a=(struct sce_dmem_alloc_args){start,end,av.size+align,align,0,0};
 assert(dio(0,SCE_DMEM_ALLOCATE,&a)==EAGAIN);
 if(align!=SCE_PAGE_SIZE) {
  a=(struct sce_dmem_alloc_args){start,end,av.size+SCE_PAGE_SIZE,align,0,0};
  assert(dio(0,SCE_DMEM_ALLOCATE,&a)==EAGAIN);
 }
 return av;
}
static void available_a_released_peer_prefix(void) {
 search_begin();select_process(1);
 uint64_t q=search_allocate(0,0x20000,0x10000);
 select_process(0);assert(search_allocate(0,0x20000,0x10000)==0x10000);
 select_process(1);search_release(q,0x10000);select_process(0);
 struct sce_dmem_available_args av=search_check(0,0x20000,0x4000);
 assert(av.start==0 && av.size==0x10000);
 search_end();
}
static void available_b_displaced_title(void) {
 search_begin();select_process(1);
 uint64_t p=search_allocate(0,768ULL<<20,512ULL<<20);
 select_process(0);assert(search_allocate(0,768ULL<<20,128ULL<<20)==512ULL<<20);
 select_process(1);search_release(p,512ULL<<20);select_process(0);
 struct sce_dmem_available_args av=search_check(0,768ULL<<20,0x4000);
 assert(av.start==0 && av.size==512ULL<<20);
 search_end();
}
static void available_c_private_gap_smaller_than_token_gap(void) {
 search_begin();select_process(1);
 uint64_t q=search_allocate(0,0x30000000,0x20000);
 select_process(0);search_allocate(0,0x30000000,0x4000);
 search_allocate(0x10000,0x30000000,0x4000);
 select_process(1);search_release(q,0x20000);select_process(0);
 struct sce_dmem_available_args av=search_check(0,0x20000,0x4000);
 assert(av.start==0 && av.size==0x20000);
 search_end();
}
static void available_d_released_peer_bounded_token(void) {
 search_begin();select_process(1);
 assert(search_allocate(0,0x30000000,0x8000)==0);
 uint64_t peer=search_allocate(0,0x30000000,0x8000);
 assert(peer==0x8000);
 select_process(0);assert(search_allocate(0x8000,0x30000000,0x4000)==0x10000);
 select_process(1);search_release(peer,0x8000);select_process(0);
 struct sce_dmem_available_args av=search_check(0,0x10000,0x4000);
 assert(av.start==0x8000 && av.size==0x8000);
 assert(search_allocate(0x8000,0x10000,0x8000)==av.start);
 search_end();
}
static void available_fragmented_timing(void) {
 search_begin();select_process(1);
 for(unsigned i=0;i<8192;i++) {
  uint64_t start=2*i*SCE_PAGE_SIZE;
  assert(search_allocate(start,start+SCE_PAGE_SIZE,SCE_PAGE_SIZE)==start);
 }
 select_process(0);
 struct sce_dmem_available_args av={0,16384*SCE_PAGE_SIZE,SCE_PAGE_SIZE,0};
 struct timespec before,after;
 assert(!clock_gettime(CLOCK_MONOTONIC,&before));
 assert(!dio(0,SCE_DMEM_AVAILABLE,&av));
 assert(!clock_gettime(CLOCK_MONOTONIC,&after));
 double ms=(after.tv_sec-before.tv_sec)*1000.0+(after.tv_nsec-before.tv_nsec)/1000000.0;
 printf("Available 8192 fragmented peer allocations: %.3f ms (limit 25 ms)\n",ms);
 assert(av.start==SCE_PAGE_SIZE && av.size==SCE_PAGE_SIZE && ms<25.0);
 search_end();
}
static uint32_t search_random(uint32_t *seed) {
 *seed=*seed*1664525U+1013904223U;return *seed;
}
static void available_seeded_property(void) {
 struct { uint64_t token,len; } held[2][32]={0};
 uint32_t seed=0x6f670701U;
 unsigned allocated=0,released=0;
 search_begin();
 for(unsigned step=0;step<640;step++) {
  unsigned owner=(search_random(&seed)>>16)%2,slot=(search_random(&seed)>>16)%32;
  select_process(owner);
  if(held[owner][slot].len) {
   search_release(held[owner][slot].token,held[owner][slot].len);
   held[owner][slot].len=0;released++;
  } else {
   uint64_t start=((search_random(&seed)>>16)%64)*0x4000ULL;
   uint64_t len=(1+(search_random(&seed)>>16)%16)*0x4000ULL;
   uint64_t align=0x4000ULL<<((search_random(&seed)>>16)%4);
   struct sce_dmem_alloc_args a={start,0x200000,len,align,0,0};
   int error=dio(0,SCE_DMEM_ALLOCATE,&a);
   assert(error==0 || error==EAGAIN);
   if(!error) { held[owner][slot].token=a.start;held[owner][slot].len=len;allocated++; }
  }
  for(unsigned owner=0;owner<2;owner++) {
   select_process(owner);
   uint64_t start=((search_random(&seed)>>16)%96)*0x4000ULL;
   uint64_t end=start+(1+(search_random(&seed)>>16)%32)*0x4000ULL;
   uint64_t align=0x4000ULL<<((search_random(&seed)>>16)%4);
   search_check(start,end,align);
   search_check(0,0x200000,align);
   search_check(0,0x30000000,0x200000);
  }
 }
 assert(allocated>=100 && released>=100);
 for(unsigned owner=0;owner<2;owner++) {
  select_process(owner);
  for(unsigned slot=0;slot<32;slot++)
   if(held[owner][slot].len) search_release(held[owner][slot].token,held[owner][slot].len);
 }
 search_end();
}
static void put_le(unsigned char *p,uint64_t value,unsigned size) {
 for(unsigned i=0;i<size;i++) p[i]=(unsigned char)(value>>(8*i));
}
static void virtual_query_bytes(void) {
 struct { unsigned char pre[8],wire[72],post[8]; } buf;
 unsigned char expected[72]={0};
 const uintptr_t direct=va+0x40000,reserved=va+0x20000;
 struct sce_dmem_alloc_args a={0,0x30000000,0x8000,0,3,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&a));
 assert(!probe(direct,0x8000,0x33,1,10,a.start,direct,0));
 assert(!name_probe(direct,0x8000,"direct query bytes"));
 space.vm_map.header.next->protection=3;
 struct orbis_virtual_query_args q={(void *)(direct+1),0,buf.wire,72};
 memset(&buf,0xa5,sizeof(buf));
 assert(!sys_orbis_virtual_query(&td,&q));
 /* MEASURED s02_dmem D3: every field byte, name at 33 and zero tail. */
 put_le(expected,direct,8);put_le(expected+8,direct+0x8000,8);
 put_le(expected+16,a.start,8);expected[24]=0x33;expected[28]=3;expected[32]=0x12;
 memcpy(expected+33,"direct query bytes",18);
 assert(!memcmp(buf.wire,expected,72));
 for(unsigned i=0;i<8;i++) assert(buf.pre[i]==0xa5 && buf.post[i]==0xa5);
 q.flags=1;assert(!sys_orbis_virtual_query(&td,&q) && !memcmp(buf.wire,expected,72));q.flags=0;
 assert(!probe(reserved,0x8000,0,0x100,-1,0,reserved,0));
 /* Native kern_mmap marks guard entries; the host VM double needs the flag. */
 space.vm_map.header.next->eflags=MAP_ENTRY_GUARD;
 assert(!name_probe(reserved,0x8000,"reservation name ignored"));
 q.addr=(void *)(reserved+0x4000);memset(&buf,0xa5,sizeof(buf));
 assert(!sys_orbis_virtual_query(&td,&q));
 /* MEASURED pregrant line 96 fields; ASSUMED 588 name readback as for direct. */
 memset(expected,0,72);put_le(expected,reserved,8);put_le(expected+8,reserved+0x8000,8);
 expected[32]=1;memcpy(expected+33,"reservation name ignored",24);
 assert(!memcmp(buf.wire,expected,72));
 for(unsigned i=0;i<8;i++) assert(buf.pre[i]==0xa5 && buf.post[i]==0xa5);
 assert(!probe(va+0x10000,0x4000,3,0x1002,-1,0,va+0x10000,0));
 q.addr=(void *)va;q.flags=1;
 assert(sys_orbis_virtual_query(&td,&q)==EOPNOTSUPP);
 q.addr=(void *)(va+0x10000);
 assert(sys_orbis_virtual_query(&td,&q)==EOPNOTSUPP);
 assert(!probe(va+0x30000,0x4000,3,0x400,-1,0,va+0x30000,0));
 q.addr=(void *)(va+0x30000);assert(sys_orbis_virtual_query(&td,&q)==EOPNOTSUPP);
 /* Flag one must report this flexible mapping before the later direct entry. */
 assert(!probe(va+0x38000,0x4000,3,0x1002,-1,0,va+0x38000,0));
 q.addr=(void *)(va+0x34000);memset(&buf,0xa5,sizeof(buf));
 assert(sys_orbis_virtual_query(&td,&q)==EOPNOTSUPP);
 for(unsigned i=0;i<sizeof(buf);i++) assert(((unsigned char *)&buf)[i]==0xa5);
 pool_record(va+0x50000,0x4000,1);
 q.addr=(void *)(va+0x50000);assert(sys_orbis_virtual_query(&td,&q)==EOPNOTSUPP);
 q.addr=(void *)(va+0x54000);
 assert(sys_orbis_virtual_query(&td,&q)==EACCES);
 q.addr=(void *)direct;q.flags=0;
 struct sce_dmem_release_args rel={a.start,a.len};
 assert(!dio(0,SCE_DMEM_RELEASE,&rel));
 memset(&buf,0xa5,sizeof(buf));int copied=copyouts;
 assert(sys_orbis_virtual_query(&td,&q)==EACCES && copyouts==copied);
 for(unsigned i=0;i<sizeof(buf);i++) assert(((unsigned char *)&buf)[i]==0xa5);
 struct orbis_enable_dmem_aliasing_args mode;
 for(int i=0;i<=4;i++) {
  mode.mode=i;td.td_retval[0]=99;
  assert(!sys_orbis_enable_dmem_aliasing(&td,&mode) && td.td_retval[0]==0);
 }
 mode.mode=-1;assert(sys_orbis_enable_dmem_aliasing(&td,&mode)==EINVAL);
 mode.mode=5;assert(sys_orbis_enable_dmem_aliasing(&td,&mode)==EINVAL);
 mode.mode=1;native(1);assert(sys_orbis_enable_dmem_aliasing(&td,&mode)==EPERM);native(0);
}
static void reservation_half_named(int upper) {
 dreset();
 assert(!probe(va,0x8000,0,0x100,-1,0,va,0));
 space.vm_map.header.next->eflags=MAP_ENTRY_GUARD;
 assert(!name_probe(va+(upper?0x4000:0),0x4000,"named half"));
 struct { unsigned char pre[8],wire[72],post[8]; } buf;
 struct orbis_virtual_query_args q={(void *)va,0,buf.wire,72};
 uintptr_t cursor=va;
 for(unsigned half=0;half<2;half++) {
  unsigned char expected[72]={0};
  memset(&buf,0xa5,sizeof(buf));q.addr=(void *)cursor;
  assert(!sys_orbis_virtual_query(&td,&q));
  put_le(expected,va+half*0x4000,8);put_le(expected+8,va+(half+1)*0x4000,8);
  expected[32]=1;if(half==(unsigned)upper) memcpy(expected+33,"named half",10);
  assert(!memcmp(buf.wire,expected,72));
  for(unsigned i=0;i<8;i++) assert(buf.pre[i]==0xa5 && buf.post[i]==0xa5);
  uint64_t start,end;memcpy(&start,buf.wire,8);memcpy(&end,buf.wire+8,8);
  assert(start==cursor && end>cursor);cursor=end;
 }
 assert(cursor==va+0x8000);
 dreset();
}
int main(int argc,char **argv) {
 if(argc==2 && !strcmp(argv[1],"timing")) { available_fragmented_timing();return 0; }
 available_a_released_peer_prefix();available_b_displaced_title();
 available_c_private_gap_smaller_than_token_gap();available_d_released_peer_bounded_token();
 available_seeded_property();
 reservation_half_named(0);reservation_half_named(1);
 dreset();virtual_query_bytes();dreset();process.p_pid=100;process.p_ucred=&host_cred;
 child_process.p_sysent=sce_exec_sysvec;child_process.p_ucred=&host_cred;
 host_target=&child_process;
 sce_dmem_init(&child_space);child_state.dmem_identity=sce_dmem_identity();sce_dmem_attach(&child_state);TAILQ_INIT(&child_space.mmap_attrs);
 spaces[1].vm_map.header.next=&spaces[1].vm_map.header;
 select_process(1);
 struct sce_dmem_alloc_args peer={0,0x30000000,0x10000,0,0,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&peer));
 select_process(0);
 /* ASSUMED: Available must agree with Allocate's jail/unit token namespace. */
 struct sce_dmem_available_args av={0,peer.len,0,0};
 struct sce_dmem_alloc_args blocked={0,peer.len,peer.len,0,0,0};
 assert(dio(0,SCE_DMEM_AVAILABLE,&av)==ENOMEM && av.start==0 && av.size==0);
 int blocked_error=dio(0,SCE_DMEM_ALLOCATE,&blocked);
 fprintf(stderr,"peer-held tokens: Available size=%#llx, Allocate error=%d\n",
  (unsigned long long)av.size,blocked_error);
 assert(blocked_error==EAGAIN && av.size==0);
 av=(struct sce_dmem_available_args){0,0x30000000,0,0};
 assert(!dio(0,SCE_DMEM_AVAILABLE,&av) && av.start==peer.start+peer.len &&
  av.size==0x30000000-peer.len);
 struct sce_dmem_alloc_args advertised={av.start,av.start+av.size,av.size,0,0,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&advertised));
 struct sce_dmem_release_args advertised_rel={advertised.start,advertised.len};
 assert(!dio(0,SCE_DMEM_RELEASE,&advertised_rel));
 struct sce_dmem_alloc_args a={0,0x30000000,0x10000,0,3,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&a));uint64_t token=a.start;
 assert(token==peer.start+peer.len && token+a.len<=a.end);
 assert(!probe(va,0x8000,0x33,1,10,token,va,0));
 query_va(token);
 struct sce_dmem_transfer_args tr={token,0x10000,2,0};
 assert(!dio(0,SCE_DMEM_TRANSFER,&tr) && !dio(0,SCE_DMEM_TRANSFER,&tr));
 tr.selector=1;assert(dio(0,SCE_DMEM_TRANSFER,&tr)==EOPNOTSUPP);
 tr.selector=2;tr.token+=0x10000;assert(dio(0,SCE_DMEM_TRANSFER,&tr)!=0);
 assert(!protect_range(token,0x10000,0,0));query_va(token);
 assert(protect_range(token,0x10000,-1,0x33)==EINVAL);
 assert(protect_range(token,0x10000,999,0x33)==ESRCH);
 child_process.p_pptr=NULL;
 assert(protect_range(token,0x10000,101,0x33)==EPERM);
 state.title=false;
 assert(!protect_range(token,0x10000,101,0)); /* trusted profile may name non-child */
 state.title=true;child_process.p_pptr=&process;
 child_process.p_ucred=NULL; /* avoid touching it: invisible/non-Sony first */
 child_process.p_sysent=NULL;
 assert(protect_range(token,0x10000,101,0x33)==ESRCH);
 child_process.p_sysent=sce_exec_sysvec;child_process.p_ucred=&host_cred;
 struct prison other_prison;
 struct ucred other_cred={&other_prison};child_process.p_ucred=&other_cred;
 assert(protect_range(token,0x10000,101,0x33)==ESRCH);
 child_process.p_ucred=&host_cred;
 select_process(1);
 token_queries(token,1); /* queries do not authorize mapping */
 td.td_ucred=&other_cred;token_queries(token,0);td.td_ucred=&host_cred;
 native(1);
 struct sce_dmem_batch_entry isolated={va,token,0x8000,0x33,{0},0};
 int isolated_done=-1;
 struct orbis_batch_map_args isolated_batch={10,0x10,&isolated,1,&isolated_done};
 assert(sys_orbis_batch_map(&td,&isolated_batch)==EPERM);native(0);
 int done=-1;
 assert(map_batch(token,0x33,&done)==EACCES && done==0 && !mapped(va));
 struct sce_dmem_release_args rel={token,0x10000};
 assert(!dio(0,SCE_DMEM_RELEASE,&rel)); /* own hole: no foreign authority */
 select_process(0);token_queries(token,1);query_va(token);select_process(1);
 assert(protect_range(token,0x10000,0,0x33)!=0);
 select_process(0);assert(!protect_range(token,0x10000,101,0x33));
 select_process(1);
 assert(!map_batch(token,0x33,&done) && done==1 && (uintptr_t)td.td_retval[0]==va);
 query_va(token);
 /* MEASURED modes have no effect: live views, token lookup and map-time
  * grants survive every mode. Remapping still consults the original grant. */
 for(int mode=0;mode<=4;mode++) {
  struct orbis_enable_dmem_aliasing_args enable={mode};
  assert(!sys_orbis_enable_dmem_aliasing(&td,&enable));
  query_va(token);token_queries(token,1);
  assert(!map_batch(token,0x33,&done) && done==1);
 }

 select_process(0);assert(!protect_range(token,0x10000,101,0x11));query_va(token);
 select_process(1);query_va(token);
 assert(!protect_probe(va,0x8000,0x33,0)); /* 74 never consults grant table */
 assert(map_batch(token,0x33,&done)==EACCES && done==0);query_va(token);
 select_process(0);assert(!protect_range(token,0x10000,101,0));
 select_process(1);assert(map_batch(token,0x33,&done)==EACCES && done==0);query_va(token);
 assert(!unmap_probe(va,0x8000,0));
 select_process(0);assert(!protect_range(token,0x10000,101,0x33));
 /* New process image with same PID AND shared aspace cannot reuse a grant.
  * This covers RFMEM-member PID reuse without destroying the shared domain. */
 select_process(1);child_state.dmem_identity=sce_dmem_identity();select_process(1);
 assert(map_batch(token,0x33,&done)==EACCES);
 select_process(0);assert(!protect_range(token,0x10000,101,0x33));
 /* Explicit image teardown also releases grant-table slots. */
 sce_dmem_forget(child_state.dmem_identity);
 select_process(1);assert(map_batch(token,0x33,&done)==EACCES);
 select_process(0);assert(!protect_range(token,0x10000,101,0x33));
 /* New child image with the same PID cannot reuse the old grant. */
 select_process(1);sce_dmem_destroy(&child_space);
 memset(child_space.dmem,0,sizeof(child_space.dmem));sce_dmem_init(&child_space);child_state.dmem_identity=sce_dmem_identity();child_state.dmem_live=false;sce_dmem_attach(&child_state);TAILQ_INIT(&child_space.mmap_attrs);
 select_process(1);
 assert(map_batch(token,0x33,&done)==EACCES);
 select_process(0);
 assert(!protect_range(token,0x4000,101,0x11));
 assert(!protect_range(token+0x4000,0x4000,101,0x33));
 select_process(1);assert(map_batch(token,0x33,&done)==EACCES && done==0);
 select_process(0);assert(!protect_range(token,0x10000,101,0x33));
 select_process(1);assert(!map_batch(token,0x33,&done));query_va(token);
 /* Prefix progress and all defined input validation, opaque bytes ignored. */
 struct sce_dmem_batch_entry entries[2]={{va,token,0x8000,0x33,{1,2,3},0},
  {va+0x8000,token,0x8000,0x33,{0},4}};
 struct orbis_batch_map_args batch={10,0x10,entries,2,&done};
 assert(sys_orbis_batch_map(&td,&batch)==EOPNOTSUPP && done==1);
 entries[0].operation=4;assert(sys_orbis_batch_map(&td,&batch)==EOPNOTSUPP && done==0);
 entries[0].operation=0;entries[0].prot=4;assert(sys_orbis_batch_map(&td,&batch)==EINVAL && done==0);
 entries[0].prot=0x33;entries[0].len=1;assert(sys_orbis_batch_map(&td,&batch)==EINVAL && done==0);
 entries[0].len=0x8000;batch.flags=0;assert(sys_orbis_batch_map(&td,&batch)==EINVAL);
 batch.flags=0x10;batch.count=-1;assert(sys_orbis_batch_map(&td,&batch)==EINVAL);
 batch.count=1025;assert(sys_orbis_batch_map(&td,&batch)==EINVAL);
 batch.count=1;batch.done=NULL;assert(sys_orbis_batch_map(&td,&batch)==EFAULT);query_va(token);
 batch.done=&done;batch.fd=13;
 assert(sys_orbis_batch_map(&td,&batch)==EINVAL && done==0);query_va(token);
 batch.fd=10;batch.entries=NULL;assert(sys_orbis_batch_map(&td,&batch)==EFAULT && done==0);
 /* Owner release cannot erase or recycle a mapped foreign slice. */
 select_process(0);assert(!dio(0,SCE_DMEM_RELEASE,&rel));token_queries(token,0);
 struct sce_dmem_alloc_args fresh={0,0x30000000,0x10000,0,3,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&fresh) && fresh.start!=token);
 struct sce_dmem_allocation *retired;
 TAILQ_FOREACH(retired,&aspace.dmem[0].allocations,link)
  if(retired->start==token) break;
 assert(retired && retired->retired);
 struct sce_dmem_allocation saved_retired;
 memcpy(&saved_retired,retired,sizeof(saved_retired));
 int saved_refs=aspace.dmem[0].objects[3]->refs;
 assert(!dio(0,SCE_DMEM_RELEASE,&rel)); /* MEASURED repeated Release no-op */
 assert(!memcmp(retired,&saved_retired,sizeof(*retired)) &&
  aspace.dmem[0].objects[3]->refs==saved_refs);
 select_process(1);token_queries(token,0);query_va(token);
 assert(map_batch(token,0x33,&done)==EACCES);query_va(token);
 /* Owner exit removes all token/grant authority; child's VM ref survives. */
 select_process(0);reset();sce_dmem_destroy(&aspace);
 select_process(1);query_va(token);token_queries(token,0);
 assert(!unmap_probe(va,0x8000,0));reset();sce_dmem_destroy(&child_space);
 assert(!objects && !domain_holds && !vm_locks_held);
 puts("dmem share host PASS");return 0;
}
