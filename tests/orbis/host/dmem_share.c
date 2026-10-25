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
 assert(q.offset==token && q.mtype==3 && q.prot==0x33 && q.flags==2);
 return q;
}
static void token_queries(uint64_t token,int exists) {
 struct sce_dmem_type_args t={.token=token};
 struct sce_dmem_info i={0};
 struct sce_dmem_query_args q={.token=token,.info=(uintptr_t)&i,.size=sizeof(i)};
 assert(dio(0,SCE_DMEM_GET_TYPE,&t)==(exists?0:ENOENT));
 assert(dio(0,SCE_DMEM_QUERY,&q)==(exists?0:EACCES));
 if(exists) assert(t.start==token && t.end==token+0x10000 && t.type==3 &&
  i.start==t.start && i.end==t.end && i.type==3 && !i.pad && !t.pad);
}
int main(void) {
 dreset();process.p_pid=100;process.p_ucred=&host_cred;
 child_process.p_sysent=sce_exec_sysvec;child_process.p_ucred=&host_cred;
 host_target=&child_process;
 sce_dmem_init(&child_space);child_state.dmem_identity=sce_dmem_identity();sce_dmem_attach(&child_state);TAILQ_INIT(&child_space.mmap_attrs);
 spaces[1].vm_map.header.next=&spaces[1].vm_map.header;
 select_process(1);
 struct sce_dmem_alloc_args peer={0,0x30000000,0x10000,0,0,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&peer));
 select_process(0);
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
 assert(dio(0,SCE_DMEM_RELEASE,&rel)!=0); /* grantee cannot release/transfer/grant */
 assert(protect_range(token,0x10000,0,0x33)!=0);
 select_process(0);assert(!protect_range(token,0x10000,101,0x33));
 select_process(1);
 assert(!map_batch(token,0x33,&done) && done==1 && (uintptr_t)td.td_retval[0]==va);
 query_va(token);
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
 assert(TAILQ_FIRST(&aspace.dmem[0].allocations)->retired);
 select_process(1);token_queries(token,0);query_va(token);
 assert(map_batch(token,0x33,&done)==EACCES);query_va(token);
 /* Owner exit removes all token/grant authority; child's VM ref survives. */
 select_process(0);reset();sce_dmem_destroy(&aspace);
 select_process(1);query_va(token);token_queries(token,0);
 assert(!unmap_probe(va,0x8000,0));reset();sce_dmem_destroy(&child_space);
 assert(!objects && !domain_holds && !vm_locks_held);
 puts("dmem share host PASS");return 0;
}
