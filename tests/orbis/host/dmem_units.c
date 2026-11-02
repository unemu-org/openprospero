/* ASSUMED S1 jail token space; capacities here model the later title flip.
 * Production init remains unit 0 only. No firmware or console is needed. */
static void unit_capacity(unsigned unit, uint64_t cap) {
 sx_xlock(&sce_dmem_lock);
 state.aspace->dmem[unit].capacity=cap;
 sx_xunlock(&sce_dmem_lock);
}
static uint64_t unit_allocate(unsigned unit,uint64_t start,uint64_t end,uint64_t len) {
 struct sce_dmem_alloc_args a={start,end,len,0,3,0};
 assert(!dio(unit,SCE_DMEM_ALLOCATE,&a));return a.start;
}
static void unit_queries(unsigned unit,uint64_t token) {
 struct sce_dmem_type_args t={.token=token};
 struct sce_dmem_info info={0};
 struct sce_dmem_query_args q={.container=unit,.token=token,.info=(uintptr_t)&info,.size=sizeof(info)};
 assert(!dio(unit,SCE_DMEM_GET_TYPE,&t) && t.start==token && t.type==3);
 assert(!dio(unit,SCE_DMEM_QUERY,&q) && info.start==token && info.type==3);
 /* READ S3 regression: the guest must put its selected fd unit into Query,
  * including after exec. Mapping grants never change this field. */
 assert(guest_query(unit,unit,token,1));
 assert(!guest_query(unit,(unit+1)%SCE_DMEM_UNITS,token,1));
 q.flags=1;q.token=token-1;
 assert(!dio(unit,SCE_DMEM_QUERY,&q) && info.start==token);
 q.container=(unit+1)%SCE_DMEM_UNITS;
 assert(dio(unit,SCE_DMEM_QUERY,&q)==EINVAL);
}
static struct sce_dmem_allocation *unit_allocation(unsigned unit,uint64_t token) {
 struct sce_dmem_allocation *a;
 TAILQ_FOREACH(a,&state.aspace->dmem[unit].allocations,link)
  if(a->start==token) return a;
 abort();
}
static void cross_unit_grant(unsigned owner_unit,unsigned client_unit) {
 search_begin();process.p_pid=100;process.p_ucred=&host_cred;
 child_process.p_sysent=sce_exec_sysvec;child_process.p_ucred=&host_cred;
 host_target=&child_process;
 unit_capacity(0,owner_unit==0?0x80000:0);
 unit_capacity(1,owner_unit==1?0x80000:0);
 /* Leave a hole for flag-1 Query's next search. */
 uint64_t token=unit_allocate(owner_unit,0x4000,0x80000,0x8000);
 struct sce_dmem_allocation *a=unit_allocation(owner_unit,token);
 /* ASSUMED: an empty fd unit still refuses own memory in another unit. */
 assert(probe(va,0x8000,0x33,1,10+client_unit,token,va,0)==EACCES);
 unit_capacity(client_unit,0x80000);
 /* Any own unit bypasses grants, even through the other fd. */
 assert(!probe(va,0x8000,0x33,1,10+client_unit,token,va,0));
 assert(!a->shared && space.vm_map.header.next->object.vm_object==aspace.dmem[owner_unit].objects[3]);
 assert(!unmap_probe(va,0x8000,0));
 /* The token exceeds the client's capacity: the found owner's bound wins. */
 select_process(1);unit_capacity(0,client_unit==0?0x4000:0);
 unit_capacity(1,client_unit==1?0x4000:0);
 unit_queries(client_unit,token); /* queries do not authorize mapping */
 assert(probe(va,0x8000,0x33,1,10+client_unit,token,va,0)==EACCES);
 select_process(0);state.title=owner_unit==1;
 struct sce_dmem_protect_args grant={token,0x8000,101,0x11};
 assert(!dio(owner_unit,SCE_DMEM_PROTECT,&grant));
 select_process(1);
 /* A grant does not bypass the empty-fd rule. */
 unit_capacity(client_unit,0);
 assert(probe(va,0x8000,0x11,1,10+client_unit,token,va,0)==EACCES);
 unit_capacity(client_unit,0x4000);
 assert(probe(va,0x8000,0x33,1,10+client_unit,token,va,0)==EACCES);
 assert(!probe(va,0x8000,0x11,1,10+client_unit,token,va,0));
 assert(a->shared && space.vm_map.header.next->object.vm_object==aspace.dmem[owner_unit].objects[3]);
 struct prison other_prison={0};struct ucred other_cred={&other_prison};
 td.td_ucred=&other_cred;
 struct sce_dmem_type_args t={.token=token};
 assert(dio(client_unit,SCE_DMEM_GET_TYPE,&t)==ENOENT);
 assert(probe(va+0x10000,0x8000,0x11,1,10+client_unit,token,va+0x10000,0)==EACCES);
 td.td_ucred=&host_cred;
 assert(!unmap_probe(va,0x8000,0));
 select_process(0);grant.prot=0;assert(!dio(owner_unit,SCE_DMEM_PROTECT,&grant));
 select_process(1);
 assert(probe(va,0x8000,0x11,1,10+client_unit,token,va,0)==EACCES);
 search_end();
}
static void profile_grant(unsigned owner_unit, unsigned client_unit) {
 search_begin();process.p_pid=100;process.p_ucred=&host_cred;
 child_process.p_sysent=sce_exec_sysvec;child_process.p_ucred=&host_cred;
 host_target=&child_process;
 sx_xlock(&aspace.lock);sce_dmem_profile(&aspace,owner_unit==1);sx_xunlock(&aspace.lock);
 state.title=owner_unit==1;
 sx_xlock(&child_space.lock);sce_dmem_profile(&child_space,client_unit==1);sx_xunlock(&child_space.lock);
 uint64_t token=unit_allocate(owner_unit,0,0x30000000,0x8000);
 select_process(1);
 assert(guest_query(client_unit,client_unit,token,1));
 assert(!guest_query(client_unit,(client_unit+1)%SCE_DMEM_UNITS,token,1));
 assert(probe(va,0x8000,0x33,1,10+client_unit,token,va,0)==EACCES);
 select_process(0);
 struct sce_dmem_protect_args grant={token,0x8000,101,0x33};
 assert(!dio(owner_unit,SCE_DMEM_PROTECT,&grant));
 select_process(1);
 assert(!probe(va,0x8000,0x33,1,10+client_unit,token,va,0));
 if(client_unit==1) {
  /* A valid grant cannot reopen TITLE's closed dmem0, even with an
   * inherited descriptor; the caller's own profile governs the operation. */
  struct sce_dmem_type_args t={.token=token};
  assert(dio(0,SCE_DMEM_GET_TYPE,&t)==EPERM);
  assert(probe(va+0x10000,0x8000,0x33,1,10,token,va+0x10000,0)==EPERM);
 }
 assert(!unmap_probe(va,0x8000,0));
 /* Sony exec recomputes the selected profile and invalidates image grants.
  * The guest reopens that selected unit before its post-exec query/map. */
 child_state.dmem_identity=sce_dmem_identity();select_process(1);
 assert(guest_query(client_unit,client_unit,token,1));
 assert(probe(va,0x8000,0x33,1,10+client_unit,token,va,0)==EACCES);
 select_process(0);
 struct sce_dmem_release_args release={token,0x8000};
 assert(!dio(owner_unit,SCE_DMEM_RELEASE,&release));
 select_process(1);assert(guest_query(client_unit,client_unit,token,0));
 search_end();
}
static void cross_unit_gaps(void) {
 search_begin();unit_capacity(0,0x40000);unit_capacity(1,0x40000);
 assert(unit_allocate(0,0,0x40000,0x4000)==0);
 assert(unit_allocate(1,0,0x40000,0x4000)==0x4000);
 select_process(1);unit_capacity(0,0x40000);unit_capacity(1,0x20000);
 assert(unit_allocate(1,0,0x20000,0x4000)==0x8000);
 assert(unit_allocate(0,0,0x40000,0x4000)==0xc000);
 select_process(0);
 /* Pooled reservations in another own unit keep EINVAL through either fd. */
 uint64_t pooled;
 sx_xlock(&aspace.lock);
 assert(!sce_dmem_carve(&aspace.dmem[1],0,0x40000,0,0x4000,0,true,&pooled));
 sx_xunlock(&aspace.lock);
 assert(pooled==0x10000);
 assert(probe(va,0x4000,3,1,10,pooled,va,0)==EINVAL);
 /* Quarantine in unit 0 also occupies unit 1's search coordinates. */
 uint64_t retired=unit_allocate(0,0,0x40000,0x4000);
 assert(retired==0x14000);
 assert(!probe(va,0x4000,0x33,1,11,retired,va,0));
 vm_object_t quarantine=aspace.dmem[0].objects[3];
 vm_object_reference(quarantine); /* surviving foreign VM reference */
 unit_allocation(0,retired)->shared=true;
 struct sce_dmem_release_args release={retired,0x4000};
 assert(!dio(0,SCE_DMEM_RELEASE,&release));
 assert(unit_allocation(0,retired)->retired);
 for(unsigned child=0;child<2;child++) {
  select_process(child);
  for(unsigned unit=0;unit<2;unit++) {
   struct sce_dmem_available_args av={0,0x40000,0x8000,0};
   assert(!dio(unit,SCE_DMEM_AVAILABLE,&av));
   uint64_t cap=state.aspace->dmem[unit].capacity;
   assert(av.start==0x18000 && av.size==cap-0x18000);
   struct sce_dmem_alloc_args a={av.start,av.start+av.size,av.size,av.align,3,0};
   assert(!dio(unit,SCE_DMEM_ALLOCATE,&a) && a.start==av.start);
   struct sce_dmem_alloc_args blocked={0,cap,0x4000,0,3,0};
   assert(dio(unit,SCE_DMEM_ALLOCATE,&blocked)==EAGAIN);
   struct sce_dmem_release_args r={a.start,a.len};
   assert(!dio(unit,SCE_DMEM_RELEASE,&r));
  }
 }
 vm_object_deallocate(quarantine);
 search_end();
}
int main(void) {
 cross_unit_grant(0,1);cross_unit_grant(1,0);cross_unit_gaps();
 profile_grant(1,1);profile_grant(0,1);profile_grant(1,0);
 select_process(0);reset();sce_dmem_destroy(&aspace);
 assert(!objects && !domain_holds && !vm_locks_held);
 puts("dmem units host PASS");return 0;
}
