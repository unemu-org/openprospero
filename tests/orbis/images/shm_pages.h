/* Own regression for audiod's channel-7 read in the last Sony shm page.
 * ASSUMED rounded extent is visible through fstat; no name-specific policy. */
struct shm_stat { unsigned char before[72]; i64 size; unsigned char after[40]; u64 guard; };
static void shm_pages(void) {
    struct shm_stat st={.guard=0xa5};
    i64 fd=S(482,1,2,0600);
    check(success(fd) && success(S(480,fd,0xf28,0)) && success(S(189,fd,&st,0)) &&
          st.size==0x4000 && st.guard==0xa5,"ajm_boot audio control shm has one complete Sony page");
    if(failures) {close_fd(fd);return;}
    i64 first=C(477,0,0xf28,3,1,fd,0),second=C(477,0,0xf28,3,1,fd,0);
    check(success(first) && success(second),"ajm_boot audio control shm maps twice");
    if(failures) {close_fd(fd);return;}
    volatile unsigned char *a=(void *)first,*b=(void *)second;
    check(a[0x108c]==0 && a[0x3fff]==0,"ajm_boot audiod channel seven and tail read zero without SIGBUS");
    a[0x108c]=0x31;a[0x3fff]=0x72;
    check(b[0x108c]==0x31 && b[0x3fff]==0x72,"ajm_boot audio shm tail is shared backing");
    check(error(S(480,fd,-1,0),22) && error(S(480,fd,0x7fffffffffffffffUL,0),27),
          "ajm_boot shm negative and overflowing length refused");
    check(success(S(480,fd,0x4001,0)) && success(S(189,fd,&st,0)) && st.size==0x8000,
          "ajm_boot shm growth rounds to next Sony page");
    check(success(S(480,fd,0,0)) && success(S(480,fd,1,0)) && a[0x108c]==0 && a[0x3fff]==0,
          "ajm_boot shm truncate zero releases old pages before regrowth");
    close_fd(fd);a[0x3fff]=0x19;
    check(b[0x3fff]==0x19,"ajm_boot shm tail survives last fd close");
    S(73,first,0x4000,0);S(73,second,0x4000,0);
    fd=S(5,"/tmp/ajm-byte-file",0x602,0600);
    check(success(fd) && success(S(480,fd,0xf28,0)) && success(S(189,fd,&st,0)) && st.size==0xf28,
          "ajm_boot regular ftruncate retains exact byte size");close_fd(fd);S(10,"/tmp/ajm-byte-file",0,0);
}
