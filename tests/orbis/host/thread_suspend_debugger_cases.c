static void reset(void)
{ count=at=interrupt_forever=0;clock_ms=0; }
static void stopped(int sig,int flags,int delivered)
{
    add(7,42,(sig<<8)|127,0);add(26,0,flags,0);add(26,0,0,delivered);
}
int main(void)
{
    char buf[8];struct debugger d;
#define RESET() do {reset();d=(struct debugger){.pid=42,.status=4479,.traced=1};} while(0)
#define DONE() assert(at==count)
    RESET();
    /* Attach may be followed by another stop before the S handshake. */
    stopped(17,0,0);add(209,-4,0,0);
    stopped(17,0,0);add(209,1,1,0);add(3,-4,0,0);
    add(7,0,0,0);add(209,1,1,0);add(3,3,'S',0);
    add(7,-4,0,0);add(209,1,1,0);add(3,5,'S',0);
    assert(receive(&d,9,buf,8,3000));
    assert(!memcmp(buf,"SSSSSSSS",8) && !d.reaped);DONE();
    RESET();stopped(5,0x10,0);add(7,42,0,0);
    assert(event(&d)==1 && event(&d)==2 && d.reaped && !d.status);DONE();
    /* Real SIGTRAP and ordinary signals are delivered, never swallowed. */
    RESET();stopped(5,0,5);stopped(30,0,30);add(7,42,5,0);
    assert(event(&d)==1 && event(&d)==1 && event(&d)==2 && d.status==5);DONE();
    RESET();stopped(9,0,9);add(7,42,9,0);
    assert(event(&d)==1 && event(&d)==2 && d.status==9);DONE();
    RESET();add(7,42,95<<8,0);
    assert(!receive(&d,9,buf,1,3000) && d.reaped && d.status==(95<<8));DONE();
    RESET();add(7,0,0,0);add(209,1,0x10,0); /* HUP without IN */
    assert(!receive(&d,9,buf,1,3000));DONE();
    RESET();add(7,0,0,0);add(209,1,0x11,0);add(3,0,0,0);
    assert(!receive(&d,9,buf,1,3000));DONE();
    RESET();add(7,0,0,0);add(209,-9,0,0);
    assert(!receive(&d,9,buf,1,3000));DONE();
    RESET();add(7,0,0,0);add(209,1,1,0);add(3,-9,0,0);
    assert(!receive(&d,9,buf,1,3000));DONE();
    RESET();add(7,-10,0,0);
    assert(!receive(&d,9,buf,1,3000));DONE();
    RESET();add(7,42,4479,0);add(26,-3,0,0);
    assert(!receive(&d,9,buf,1,3000));DONE();
    RESET();add(7,42,4479,0);add(26,0,0,0);add(26,-3,0,0);
    assert(!receive(&d,9,buf,1,3000));DONE();
    RESET();add(7,0,0,0);add(209,1,1,0); /* F before action */
    assert(!receive(&d,9,0,0,50));DONE();
    RESET();interrupt_forever=1;
    assert(!receive(&d,9,buf,1,30) && clock_ms<=32);
    RESET();interrupt_forever=1;
    assert(!receive(&d,9,0,0,50) && clock_ms<=52);
    RESET();interrupt_forever=2;
    assert(receive(&d,9,0,0,50) && clock_ms<=52);
    RESET();add(7,-4,0,0);add(209,0,0,0);add(7,42,4479,0);
    assert(initial_stop(&d) && !d.reaped);DONE();
    RESET();add(7,42,95<<8,0);
    assert(!initial_stop(&d) && d.reaped);DONE();
    RESET();add(4,-4,'G',0);add(4,1,'G',0);
    assert(send_byte(8,'G'));DONE();
    RESET();add(4,-9,'X',0);assert(!send_byte(8,'X'));DONE();
    RESET();last_nr=3;last_rc=-4;diagnostic("exit","handshake",&d);
    puts("debugger interrupted I/O, short reads, stops, signals, EOF and deadlines PASS");
    return 0;
}
