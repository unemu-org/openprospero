/* Inspect allocation maps and metadata independently of the writer. */
static void readat(void *p,size_t n,off_t off) { assert(pread(backing.fd,p,n,off)==(ssize_t)n); }
static void inspect(uint64_t length,int ncg,int fpg,int ipg)
{
 char boot[0x5a0];readat(boot,sizeof(boot),0);
 assert(*(uint32_t *)(boot+0x20)==32768 && *(uint64_t *)(boot+0x38)==length/32768);
 for(unsigned i=0;i<sizeof(boot);i++)if(!(i>=0x20&&i<0x24)&&!(i>=0x38&&i<0x40))assert(!boot[i]);
 struct fs fs;readat(&fs,sizeof(fs),65536);
 assert(__builtin_offsetof(struct fs,fs_clean)==209); /* prison0 guest patch */
 assert(!fs.fs_pendingblocks && !fs.fs_pendinginodes);
 assert(sizeof(fs)==1376 && sizeof(struct ufs2_dinode)==256);
 assert(fs.fs_magic==0x19540119 && fs.fs_bsize==32768 && fs.fs_fsize==4096 && fs.fs_frag==8);
 assert(fs.fs_size==(int64_t)length/4096 && fs.fs_providersize==fs.fs_size);
 assert(fs.fs_ncg==(unsigned)ncg && fs.fs_fpg==fpg && fs.fs_ipg==(unsigned)ipg);
 assert(fs.fs_clean==1 && fs.fs_flags==FS_DOSOFTDEP && fs.fs_metackhash==0 && fs.fs_contigsumsize==0);
 assert(fs.fs_sblockloc==65536 && fs.fs_sblockactualloc==65536 && !fs.fs_si);
 assert(fs.fs_sblkno==24 && fs.fs_cblkno==32 && fs.fs_iblkno==40);
 assert(fs.fs_cgsize<=fs.fs_bsize && fs.fs_csaddr==fs.fs_dblkno);
 struct csum_total totals={0};int64_t data=0;
 for(unsigned c=0;c<fs.fs_ncg;c++) {
  char buf[32768];readat(buf,fs.fs_cgsize,cgtod(&fs,c)*4096);
  struct cg *cg=(struct cg *)buf;
  assert(cg->cg_magic==CG_MAGIC && cg->cg_cgx==c && cg->cg_niblk==fs.fs_ipg);
  unsigned nd=(unsigned)MIN(fs.fs_fpg,fs.fs_size-cgbase(&fs,c));
  assert(cg->cg_ndblk==nd && cg->cg_initediblk==fs.fs_ipg);
  assert(cg->cg_nextfreeoff<=(unsigned)fs.fs_cgsize);
  struct csum cs;readat(&cs,sizeof(cs),fs.fs_csaddr*4096+c*sizeof(cs));
  assert(!memcmp(&cs,&cg->cg_cs,sizeof(cs)));
  unsigned nb=0,nf=0,ni=0;int frsum[8]={0};
  for(unsigned b=0;b<(unsigned)fs.fs_fpg;b+=8) {
   unsigned freecount=0,run=0;
   for(unsigned j=0;j<8;j++) {
    unsigned f=b+j;
    bool expected=f<nd && ((c && f<24) || f>=(unsigned)fs.fs_dblkno+(c?0:fs.fs_cssize/4096+1));
    bool actual=!!isset(cg_blksfree(cg),f);assert(actual==expected);
    if(actual){freecount++;run++;}else if(run){frsum[run]++;run=0;}
   }
   if(freecount==8)nb++;else{nf+=freecount;if(run)frsum[run]++;}
  }
  for(unsigned i=0;i<fs.fs_ipg;i++) {
   bool used=!!isset(cg_inosused(cg),i);assert(used==(!c&&i<=2));ni+=!used;
  }
  for(unsigned i=1;i<8;i++)assert(frsum[i]==cg->cg_frsum[i]);
  assert(cs.cs_nbfree==(int)nb && cs.cs_nffree==(int)nf && cs.cs_nifree==(int)ni && cs.cs_ndir==!c);
  totals.cs_nbfree+=nb;totals.cs_nffree+=nf;totals.cs_nifree+=ni;totals.cs_ndir+=!c;
  data+=nd-(fs.fs_dblkno-24)-(c?0:24+fs.fs_cssize/4096);
  struct fs backup;readat(&backup,sizeof(backup),cgsblock(&fs,c)*4096);
  assert(backup.fs_magic==fs.fs_magic && backup.fs_sblockactualloc==cgsblock(&fs,c)*4096);
  backup.fs_sblockactualloc=fs.fs_sblockactualloc;assert(!memcmp(&backup,&fs,sizeof(fs)));
 }
 assert(!memcmp(&totals,&fs.fs_cstotal,sizeof(totals)) && data==fs.fs_dsize);
 assert(totals.cs_nbfree*8+totals.cs_nffree+1==fs.fs_dsize);
 struct ufs2_dinode inode;readat(&inode,sizeof(inode),fs.fs_iblkno*4096+2*256);
 assert(inode.di_mode==(IFDIR|0755) && !inode.di_uid && !inode.di_gid && inode.di_nlink==2);
 assert(inode.di_size==512 && inode.di_blocks==8 && inode.di_db[0]==fs.fs_csaddr+fs.fs_cssize/4096);
 char block[4096];readat(block,sizeof(block),inode.di_db[0]*4096);
 struct direct *dot=(struct direct *)block,*dotdot=(struct direct *)(block+dot->d_reclen);
 assert(dot->d_ino==2 && dot->d_type==DT_DIR && dot->d_namlen==1 && !strcmp(dot->d_name,"."));
 assert(dotdot->d_ino==2 && dotdot->d_type==DT_DIR && dotdot->d_namlen==2 && !strcmp(dotdot->d_name,".."));
 assert(dot->d_reclen+dotdot->d_reclen==512);
 printf("length=%llu ncg=%u fpg=%d ipg=%u cgsize=%d dblkno=%d PASS\n",
  (unsigned long long)length,fs.fs_ncg,fs.fs_fpg,fs.fs_ipg,fs.fs_cgsize,fs.fs_dblkno);
}
static struct sce_pfs_format request(uint64_t length)
{
 struct sce_pfs_format a={.length=length,.field400=0x400,.blocksize=0x8000,
  .one3c=1,.three40=3,.one44=1,.options={1,0,1,1,1,0,0,0},.path=(uintptr_t)"/jailed/image"};
 memset(a.key,0xa5,32);return a;
}
int main(int argc,char **argv)
{
 assert(argc==2);char path[]="/tmp/s29-mkfs-XXXXXX";
 backing.fd=mkstemp(path);assert(backing.fd>=0);assert(!unlink(path));backing.v_type=VREG;
 uint64_t length=strtoull(argv[1],NULL,0);
 io_limit=length?length:36700160;assert(!ftruncate(backing.fd,io_limit));
 if(length) {
  backing.locked=1;assert(!sce_ufs_mkfs(&backing,length,&td));
  int ncg=0,fpg=0,ipg=0;
  if(length==262144){ncg=1;fpg=64;ipg=128;}
  if(length==36700160){ncg=4;fpg=2248;ipg=1152;}
  if(length==1073741824){ncg=4;fpg=65544;ipg=32896;}
  if(length==36732928){ncg=4;fpg=2248;ipg=1152;}
  assert(ncg);inspect(length,ncg,fpg,ipg);assert(flushes==1);
 } else {
  struct sce_pfs_format a=request(io_limit), good=a;
  assert(!sce_pfsctl_shape(&a));
  for(unsigned i=0;i<sizeof(a);i++) {
   if((i>=8&&i<16)||(i>=0x48&&i<0x68)||i>=0x70)continue;
   a=good;((unsigned char *)&a)[i]^=0x80;
   assert(sce_pfsctl_ioctl(&node,SCE_PFS_FORMAT,(char *)&a,0,&td)==EINVAL);
  }
  a=good;a.length=0;assert(sce_pfsctl_shape(&a)==EINVAL);
  a.length=32769;assert(sce_pfsctl_shape(&a)==EINVAL);
  a.length=UINT64_MAX;assert(sce_pfsctl_shape(&a)==EINVAL);
  assert(!calls && !opens && !copied);
  for(unsigned size=0;size<=8191;size++) {
   u_long cmd=(SCE_PFS_FORMAT&~0x1fff0000UL)|((u_long)size<<16);
   if(cmd!=SCE_PFS_FORMAT)assert(sce_pfsctl_ioctl(&node,cmd,NULL,0,&td)==ENOTTY);
  }
  for(unsigned dir=0;dir<8;dir++) {
   u_long cmd=(SCE_PFS_FORMAT&~0xe0000000UL)|((u_long)dir<<29);
   if(cmd!=SCE_PFS_FORMAT)assert(sce_pfsctl_ioctl(&node,cmd,NULL,0,&td)==ENOTTY);
  }
  assert(sce_pfsctl_ioctl(&node,0,NULL,0,&td)==ENOTTY);
  assert(!strcmp(diagnostic,"ioctl 0 size 0: unsupported, ENOTTY") && logs>8191);
  assert(sce_pfsctl_open(&node,FREAD,0,&native_td)==EPERM);
  assert(sce_pfsctl_open(&node,FREAD,0,&prospero_td)==EPERM);
  assert(sce_pfsctl_ioctl(&node,SCE_PFS_FORMAT,NULL,0,&native_td)==EPERM);
  assert(sce_pfsctl_ioctl(&node,0,NULL,0,&prospero_td)==EPERM);
  assert(sce_pfsctl_open(&node,FWRITE,0,&td)==EINVAL);
  assert(sce_pfsctl_open(&node,FREAD|FWRITE,0,&td)==EINVAL);
  fail_make=1;assert(sce_pfsctl_load()==EEXIST);sce_pfsctl_unload();fail_make=0;
  assert(!sce_pfsctl_load());fail_priv=1;
  assert(sce_pfsctl_open(&node,FREAD,0,&td)==ENOMEM && !sce_pfsctl_busy());fail_priv=0;
  assert(!sce_pfsctl_cdevsw.d_open(&node,FREAD,0,&td) && sce_pfsctl_busy());
  a=good;a.path=0;assert(sce_pfsctl_ioctl(&node,SCE_PFS_FORMAT,(char *)&a,0,&td)==EFAULT);
  fail_open=EACCES;a=good;
  assert(sce_pfsctl_ioctl(&node,SCE_PFS_FORMAT,(char *)&a,0,&td)==EACCES);fail_open=0;
  fail_start=1;assert(sce_pfsctl_format(&td,&a)==EINTR);fail_start=0;
  backing.v_type=VDIR;assert(sce_pfsctl_format(&td,&a)==EINVAL);backing.v_type=VREG;
  backing.v_vflag=VV_MD;assert(sce_pfsctl_format(&td,&a)==EBUSY);backing.v_vflag=0;
  attr_error=EIO;assert(sce_pfsctl_format(&td,&a)==EIO);attr_error=0;
  a.length-=32768;assert(sce_pfsctl_format(&td,&a)==EINVAL);a=good;
  assert(!calls && !holds && !backing.locked);
  assert(!sce_pfsctl_format(&td,&a) && flushes==1);int total=calls;
  inspect(io_limit,4,2248,1152);
  /* Different request keys leave every disk byte identical apart from
   * fs_id. The shim fixes timestamps; no request/key fields reach disk. */
  unsigned char *before=kmalloc(io_limit,0,0),*after=kmalloc(io_limit,0,0);
  readat(before,io_limit,0);memset(a.key,0x5a,sizeof(a.key));
  assert(!sce_pfsctl_format(&td,&a));readat(after,io_limit,0);
  struct fs layout;memcpy(&layout,before+65536,sizeof(layout));
  memset(before+65536+__builtin_offsetof(struct fs,fs_id),0,sizeof(layout.fs_id));
  memset(after+65536+__builtin_offsetof(struct fs,fs_id),0,sizeof(layout.fs_id));
  for(unsigned c=0;c<layout.fs_ncg;c++) {
   off_t offset=cgsblock(&layout,c)*4096+__builtin_offsetof(struct fs,fs_id);
   memset(before+offset,0,sizeof(layout.fs_id));memset(after+offset,0,sizeof(layout.fs_id));
  }
  assert(!memcmp(before,after,io_limit));kfree(before,0);kfree(after,0);
  /* Every write can fail or be short; no success or fsync on that path. */
  for(int n=1;n<=total;n++) {
   calls=0;fail_at=n;flushes=0;assert(sce_pfsctl_format(&td,&a)==EIO);
   assert(calls==n && !holds && !backing.locked && !flushes);fail_at=0;
   calls=0;short_at=n;assert(sce_pfsctl_format(&td,&a)==EIO);
   assert(calls==n && !holds && !backing.locked && !flushes);short_at=0;
  }
  calls=0;fail_flush=1;assert(sce_pfsctl_format(&td,&a)==EIO);fail_flush=0;
  fail_close=EIO;assert(sce_pfsctl_format(&td,&a)==EIO);fail_close=0;
  /* Geometry failures are non-destructive, including the largest input. */
  struct fs fs={0};assert(sce_mkfs_geometry(&fs,229376)==EINVAL);
  memset(&fs,0,sizeof(fs));assert(sce_mkfs_geometry(&fs,((uint64_t)1<<63)-32768)==EFBIG);
  struct uio u={&td,4};assert(sce_pfsctl_read(&node,&u,0)==ENODEV && u.uio_resid==4);
  assert(sce_pfsctl_write(&node,&u,0)==ENOTTY);u.uio_td=&native_td;
  assert(sce_pfsctl_read(&node,&u,0)==EPERM && sce_pfsctl_write(&node,&u,0)==EPERM);
  sony.p_sysent=NULL;assert(sce_pfsctl_ioctl(&node,SCE_PFS_FORMAT,NULL,0,&td)==EPERM);
  assert(sce_pfsctl_busy());file_dtor(file_data);file_dtor=NULL;assert(!sce_pfsctl_busy());
  sce_pfsctl_unload();assert(destroyed==1);
  assert(closes==opens-1 && !holds && !backing.locked);
  puts("request validation, ENOTTY, lifetime and I/O failures PASS");
 }
 close(backing.fd);return 0;
}
