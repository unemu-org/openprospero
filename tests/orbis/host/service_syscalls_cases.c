/* Fixed, hand-authored zone-37 records matching the observed intervals.
 * These are ABI observations, not an embedded firmware TZif/calendar table.
 * No transitions between these observed intervals are queried by this test.
 */
static const struct sce_time_info retail_zone[]={
 {-37242000,3600,0},{1698541200,0,0},{1711846800,0,3600}
};
static void install(struct thread *t,const struct sce_time_info *records,uint32_t count)
{
 struct orbis_set_timezone_info_args set={records,count};
 assert(!sys_orbis_set_timezone_info(t,&set) && t->td_retval[0]==0);
}
static void replay_name_memory_records(void)
{
 strcpy(own.p_comm,retail_names[0]);strcpy(td.td_name,retail_names[1]);
 for(unsigned k=0;k<sizeof(retail_name_cases)/sizeof(retail_name_cases[0]);k++) {
  const struct retail_name_case *c=&retail_name_cases[k];
  unsigned char b[128];memset(b,0xa5,sizeof b);
  struct orbis_thr_get_name_args a={c->thread?100001:20,c->mode==3?NULL:(char *)b};
  assert(sys_orbis_thr_get_name(&td,&a)==(c->error?EFAULT:0));
  unsigned nul=128,end=0;
  for(unsigned i=0;i<128;i++) { if(!b[i] && nul==128)nul=i;if(b[i]!=0xa5)end=i+1; }
  assert(nul==(unsigned)c->nul && end==(unsigned)c->end);
  if(!c->error)assert(!strcmp((char *)b,retail_names[c->thread]));
 }
 strcpy(own.p_comm,"own-process");strcpy(td.td_name,"own-thread");
 /* Native backing counts are configured from the successful saved sample.
  * The accounting mapping remains ASSUMED; the writes/order are MEASURED. */
 vm.resident=(unsigned)retail_memory_cases[0].a*4;
 vm.vm_map.size=retail_memory_cases[0].b*SCE_PAGE_SIZE;
 for(unsigned k=0;k<sizeof(retail_memory_cases)/sizeof(retail_memory_cases[0]);k++) {
  const struct retail_memory_case *c=&retail_memory_cases[k];
  struct {uint64_t pre,a,tail,b,post;} out={99,UINT64_C(0xa5a5a5a5a5a5a5a5),99,UINT64_C(0xa5a5a5a5a5a5a5a5),99};
  struct orbis_get_resident_fmem_count_args a={20,(c->mode==1 || c->mode==3)?NULL:&out.a,(c->mode==2 || c->mode==3)?NULL:&out.b};
  assert(sys_orbis_get_resident_fmem_count(&td,&a)==(c->error?EFAULT:0));
  assert(out.a==c->a && out.b==c->b && out.pre==99 && out.tail==99 && out.post==99);
 }
 vm.resident=8;vm.vm_map.size=262144;
}
static void replay_retail(void)
{
 for(unsigned k=0;k<sizeof(retail_cases)/sizeof(retail_cases[0]);k++) {
  const struct retail_case *c=&retail_cases[k];
  struct {uint64_t pre,value,post;} v={99,UINT64_C(0xa5a5a5a5a5a5a5a5),99},o=v;
  struct {uint64_t pre,words[4],post;} info={99,{UINT64_C(0xa5a5a5a5a5a5a5a5),UINT64_C(0xa5a5a5a5a5a5a5a5),UINT64_C(0xa5a5a5a5a5a5a5a5),UINT64_C(0xa5a5a5a5a5a5a5a5)},99};
  int64_t *cp=(c->mode==1 || c->mode==4)?NULL:(int64_t *)&v.value;
  void *ip=(c->mode==2 || c->mode==4)?NULL:info.words;
  int32_t *op=(c->mode==3 || c->mode==4)?NULL:(int32_t *)&o.value;
  int error;
  if(c->nr==638) {
   struct orbis_utc_to_localtime_args a={c->seconds,cp,ip,op};error=sys_orbis_utc_to_localtime(&td,&a);
  } else {
   struct orbis_localtime_to_utc_args a={c->seconds,c->hint,cp,ip,op};error=sys_orbis_localtime_to_utc(&td,&a);
  }
  assert(error==c->error && v.value==c->converted && o.value==c->offset);
  assert(v.pre==99 && v.post==99 && o.pre==99 && o.post==99 && info.pre==99 && info.post==99);
  assert(info.words[2]==UINT64_C(0xa5a5a5a5a5a5a5a5) && info.words[3]==info.words[2]);
  if(c->has_info)assert(info.words[0]==c->info[0] && info.words[1]==c->info[1]);
 }
}
static void *racer(void *arg)
{
 struct thread caller=foreign;
 for(unsigned n=0;n<2000;n++) {
  if((uintptr_t)arg<2) {
   struct sce_time_info r={0,(uintptr_t)arg?200:100,(uintptr_t)arg?20:10};
   install(&caller,&r,1);
  } else {
   int64_t result;int32_t off;struct sce_time_info info;
   struct orbis_utc_to_localtime_args a={0,&result,&info,&off};
   assert(!sys_orbis_utc_to_localtime(&caller,&a));
   assert((result==110 && info.standard==100 && info.daylight==10 && off==110) ||
          (result==220 && info.standard==200 && info.daylight==20 && off==220));
  }
 }
 return NULL;
}
int main(void)
{
 replay_name_memory_records();
 unsigned char b[128];memset(b,0xa5,sizeof b);
 struct orbis_thr_get_name_args n={20,(char *)b};
 assert(!sys_orbis_thr_get_name(&td,&n) && !strcmp((char *)b,"own-process"));
 for(unsigned i=12;i<sizeof b;i++)assert(b[i]==0xa5);
 n.id=100001;assert(!sys_orbis_thr_get_name(&td,&n) && !strcmp((char *)b,"own-thread"));
 n.name=NULL;assert(sys_orbis_thr_get_name(&td,&n)==EFAULT);
 n.name=(char *)b;n.id=0;assert(sys_orbis_thr_get_name(&td,&n)==ESRCH);
 n.id=21;other.denied=1;assert(sys_orbis_thr_get_name(&td,&n)==EPERM);
 n.id=100002;assert(sys_orbis_thr_get_name(&td,&n)==EPERM);
 other.denied=0;other.p_sysent=(void *)2;assert(sys_orbis_thr_get_name(&td,&n)==ESRCH);
 other.p_sysent=(void *)1;other.p_flag=P_WEXIT;assert(sys_orbis_thr_get_name(&td,&n)==ESRCH);
 other.p_flag=0;
 struct {uint64_t pre,a,tail,b,post;} c={99,99,99,99,99};
 struct orbis_get_resident_fmem_count_args f={20,&c.a,&c.b};
 for(unsigned i=0;i<100;i++)assert(!sys_orbis_get_resident_fmem_count(&td,&f));
 assert(c.pre==99 && c.a==2 && c.tail==99 && c.b==16 && c.post==99);
 c.b=99;f.resident=NULL;assert(sys_orbis_get_resident_fmem_count(&td,&f)==EFAULT && c.b==99);
 c.a=99;f.resident=&c.a;f.total=NULL;assert(sys_orbis_get_resident_fmem_count(&td,&f)==EFAULT && c.a==2);
 f.pid=21;other.denied=1;assert(sys_orbis_get_resident_fmem_count(&td,&f)==EPERM);
 other.denied=0;f.pid=0;assert(sys_orbis_get_resident_fmem_count(&td,&f)==ESRCH);
 assert(!vm.refs && !own.held && !other.held && !own.blocked && !other.blocked);


 sce_timezone_init(NULL);
 struct {uint64_t pre;int64_t value;uint64_t tail;} val={99,99,99};
 struct {uint64_t pre;struct sce_time_info info;uint64_t tail[2];} ti={99,{99,99,99},{99,99}};
 struct {uint32_t pre;int32_t value;uint32_t tail;} offset={99,99,99};
 struct orbis_utc_to_localtime_args u={1720051200,&val.value,&ti.info,&offset.value};
 for(int i=0;i<10;i++)assert(sys_orbis_utc_to_localtime(&td,&u)==ENXIO);
 struct orbis_localtime_to_utc_args reverse={0,-1,&val.value,&ti.info,&offset.value};
 for(int i=0;i<10;i++)assert(sys_orbis_localtime_to_utc(&td,&reverse)==ENXIO);
 assert(val.value==99 && ti.info.transition==99 && offset.value==99 && logs==2);
 install(&td,retail_zone,sizeof(retail_zone)/sizeof(retail_zone[0]));
 replay_retail();
 assert(!sys_orbis_utc_to_localtime(&td,&u));
 assert(val.value==1720054800 && ti.info.standard==0 && ti.info.daylight==3600 && offset.value==3600);
 assert(val.pre==99 && val.tail==99 && ti.pre==99 && ti.tail[0]==99 && ti.tail[1]==99 && offset.pre==99 && offset.tail==99);
 /* Copy failures and every malformed update keep the last installed state. */
 struct sce_time_info bad[2]={{100,1,2},{100,3,4}};
 struct orbis_set_timezone_info_args set={bad,2};
 assert(sys_orbis_set_timezone_info(&td,&set)==EINVAL);
 bad[1].transition=99;assert(sys_orbis_set_timezone_info(&td,&set)==EINVAL);
 bad[1].transition=200;bad[1].standard=INT32_MAX;bad[1].daylight=1;
 assert(sys_orbis_set_timezone_info(&td,&set)==EOVERFLOW);
 bad[1]=(struct sce_time_info){INT64_MAX,1,0};
 assert(sys_orbis_set_timezone_info(&td,&set)==EOVERFLOW);
 bad[0]=(struct sce_time_info){INT64_MIN,0,0};bad[1]=(struct sce_time_info){INT64_MIN+1,-2,0};
 assert(sys_orbis_set_timezone_info(&td,&set)==EOVERFLOW);
 bad[0]=(struct sce_time_info){0,INT32_MIN,0};bad[1]=(struct sce_time_info){1,INT32_MAX,0};
 assert(sys_orbis_set_timezone_info(&td,&set)==EOVERFLOW);
 set.count=0;assert(sys_orbis_set_timezone_info(&td,&set)==EINVAL);
 set.count=UINT32_MAX;assert(sys_orbis_set_timezone_info(&td,&set)==EINVAL);
 set.count=SCE_TIMEZONE_MAX_RECORDS+1;assert(sys_orbis_set_timezone_info(&td,&set)==EINVAL);
 set.count=2;set.records=NULL;assert(sys_orbis_set_timezone_info(&td,&set)==EFAULT);
 set.records=(void *)1;assert(sys_orbis_set_timezone_info(&td,&set)==EFAULT);
 set.records=bad;copyin_error=1;assert(sys_orbis_set_timezone_info(&td,&set)==EFAULT);copyin_error=0;
 assert(!sys_orbis_utc_to_localtime(&td,&u) && val.value==1720054800);
 assert(sys_orbis_utc_to_localtime(&foreign,&u)==ENXIO);
 struct sce_time_info fixed={INT64_MIN,-18000,0};install(&foreign,&fixed,1);
 assert(!sys_orbis_utc_to_localtime(&foreign,&u) && val.value==1720033200);
 assert(!sys_orbis_utc_to_localtime(&td,&u) && val.value==1720054800);
 /* Credentials/process/executable lifetime changes within a jail do not
  * select another table. In-kernel lookups never consult process root. */
 struct thread replacement=td;replacement.td_proc=&other;
 struct ucred replaced_cred={&jail1};replacement.td_ucred=&replaced_cred;
 assert(!sys_orbis_utc_to_localtime(&replacement,&u) && val.value==1720054800);
 /* No retained userspace pointer: change source immediately after copyin. */
 fixed=(struct sce_time_info){0,1234,56};copyin_mutate=&fixed;
 install(&foreign,&fixed,1);copyin_mutate=NULL;
 assert(!sys_orbis_utc_to_localtime(&foreign,&u) && val.value==1720052490 && ti.info.standard==1234 && ti.info.daylight==56);
 fixed=(struct sce_time_info){0,3600,0};install(&foreign,&fixed,1);
 u.seconds=INT64_MAX;assert(sys_orbis_utc_to_localtime(&foreign,&u)==EOVERFLOW);
 reverse.seconds=INT64_MIN;assert(sys_orbis_localtime_to_utc(&foreign,&reverse)==EOVERFLOW);
 u.seconds=0;assert(!sys_orbis_utc_to_localtime(&foreign,&u) && val.value==3600);
 reverse.seconds=0;assert(!sys_orbis_localtime_to_utc(&foreign,&reverse) && val.value==-3600);
 reverse.hint=-2;assert(sys_orbis_localtime_to_utc(&foreign,&reverse)==EINVAL);
 /* Partial copy order, outside the jail mutex. */
 u.seconds=1720051200;u.info=(void *)1;val.value=99;
 assert(sys_orbis_utc_to_localtime(&td,&u)==EFAULT && val.value==1720054800);
 u.info=&ti.info;u.offset=(void *)1;ti.info.transition=99;
 assert(sys_orbis_utc_to_localtime(&td,&u)==EFAULT && ti.info.transition==1711846800);
 u.converted=(void *)1;ti.info.transition=99;
 assert(sys_orbis_utc_to_localtime(&td,&u)==EFAULT && ti.info.transition==99);
 /* Max bound, plus 300 as the known caller cap, not the kernel limit. */
 struct sce_time_info many[SCE_TIMEZONE_MAX_RECORDS];
 for(unsigned i=0;i<SCE_TIMEZONE_MAX_RECORDS;i++)many[i]=(struct sce_time_info){i,0,0};
 install(&foreign,many,300);install(&foreign,many,SCE_TIMEZONE_MAX_RECORDS);
 /* Concurrent complete replacements and readers: each reply must come from
  * one whole version, including its record fields and separate word. */
 fixed=(struct sce_time_info){0,100,10};install(&foreign,&fixed,1);
 pthread_t threads[3];
 for(uintptr_t i=0;i<3;i++)assert(!pthread_create(&threads[i],NULL,racer,(void *)i));
 for(unsigned i=0;i<3;i++)assert(!pthread_join(threads[i],NULL));
 sce_timezone_uninit(NULL);
 assert(!allocations && !own.locked && !other.locked && !vm.refs);
 puts("service handlers jail state atomic copies retail replay PASS");return 0;
}
