/* AArch64 Linux wire ABI, no host libc headers. */
typedef unsigned long u64;
typedef unsigned int u32;
typedef unsigned char u8;
static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f;
    register long x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1),"r"(x2),"r"(x3),"r"(x4),"r"(x5),"r"(x8) : "memory");
    return x0;
}
#define SIX(n,a,b,c,d,e,f) call(n,(long)(a),(long)(b),(long)(c),(long)(d),(long)(e),(long)(f))
#define SYS(n,a,b,c,d) SIX(n,a,b,c,d,0,0)
#define CHECK(p) do { if (!(p)) return __LINE__; } while (0)
struct pollfd { int fd; unsigned short events, got; };
struct iov { void *data; u64 len; };
struct msg { u8 *name; u32 namelen; struct iov *iov; u64 niov; void *control; u64 controllen; int flags; };

static int udp(int family) {
    long rx = SYS(198,family,0x80802,17,0), tx = SYS(198,family,2,0,0);
    CHECK(rx >= 0 && tx >= 0);
    CHECK(SYS(25,rx,1,0,0) == 1 && SYS(25,rx,3,0,0) == 0x802);
    u8 addr[28] = {0}, from[28] = {0};
    u32 len = family == 2 ? 16 : 28;
    addr[0] = family;
    if (family == 2) { addr[4] = 127; addr[7] = 1; }
    else addr[23] = 1;
    CHECK(SYS(200,rx,addr,len,0) == 0);
    u32 cap = sizeof addr;
    CHECK(SYS(204,rx,addr,&cap,0) == 0 && cap == len && (addr[2] || addr[3]));
    CHECK(SIX(207,rx,from,1,0,0,0) == -11);
    CHECK(SIX(206,tx,"hello",5,0x4000,addr,len) == 5);
    long timeout[2] = {1,0};
    struct pollfd p = {rx,1,0};
    CHECK(SIX(73,&p,1,timeout,0,8,0) == 1 && p.got == 1);
    u8 a = 0, b = 0;
    struct iov iov[] = {{&a,1},{&b,1}};
    struct msg msg = {from,sizeof from,iov,2,0,0,0};
    CHECK(SYS(212,rx,&msg,0x22,0) == 5 && msg.flags == 0x20 && msg.namelen == len);
    CHECK(a == 'h' && b == 'e' && from[0] == family);
    cap = 2; // A truncated address still reports the untruncated size.
    CHECK(SIX(207,rx,&a,1,0,from,&cap) == 1 && a == 'h' && cap == len);
    CHECK(SIX(207,rx,from,1,0,0,0) == -11);
    CHECK(SIX(206,tx,0,0,0,addr,len) == 0);
    timeout[0] = 1;
    timeout[1] = 0;
    CHECK(SIX(73,&p,1,timeout,0,8,0) == 1 && p.got == 1);
    CHECK(SIX(207,rx,from,1,0,0,0) == 0);
    CHECK(SYS(57,rx,0,0,0) == 0 && SYS(57,tx,0,0,0) == 0);
    return 0;
}

static volatile int caught;
static void handler(int sig) { caught = sig; }

static int wait_mask(void) {
    const u64 sig = 1u << 9, none = 0;
    const u64 action[] = {(u64)handler, 0x10000000, 0, 0}; // SA_RESTART
    CHECK(SYS(134,10,action,0,8) == 0);
    CHECK(SYS(135,0,&sig,0,8) == 0);
    CHECK(SYS(131,SYS(172,0,0,0,0),SYS(178,0,0,0,0),10,0) == 0 && caught == 0);
    long timeout[2] = {1,0};
    CHECK(SIX(73,0,0,timeout,&none,8,0) == -4 && caught == 10);
    u64 original = 0;
    CHECK(SYS(135,2,0,&original,8) == 0 && original == sig);
    caught = 0;
    CHECK(SYS(131,SYS(172,0,0,0,0),SYS(178,0,0,0,0),10,0) == 0 && caught == 0);
    const u64 selectmask[] = {(u64)&none, 8};
    timeout[0] = 1;
    timeout[1] = 0;
    CHECK(SIX(72,0,0,0,0,timeout,selectmask) == -4 && caught == 10);
    CHECK(SYS(135,2,0,&original,8) == 0 && original == sig);
    return 0;
}

static int tcp(void) {
    long listener = SYS(198,2,1,6,0), client = SYS(198,2,1,0,0);
    CHECK(listener >= 0 && client >= 0);
    u8 addr[16] = {2,0,0,0,127,0,0,1};
    u32 len = sizeof addr, one = 1, option = 0, optlen = 4;
    CHECK(SYS(200,listener,addr,len,0) == 0);
    CHECK(SYS(204,listener,addr,&len,0) == 0);
    CHECK(SYS(201,listener,1,0,0) == 0);
    CHECK(SYS(203,client,addr,len,0) == 0);
    long server = SYS(242,listener,0,0,0x80000);
    CHECK(server >= 0 && SYS(25,server,1,0,0) == 1);
    CHECK(SIX(208,client,6,1,&one,4,0) == 0);
    CHECK(SIX(209,client,6,1,&option,&optlen,0) == 0 && option == 1 && optlen == 4);
    CHECK(SIX(209,client,1,4,&option,&optlen,0) == 0 && option == 0);
    CHECK(SYS(64,client,"xy",2,0) == 2);
    u64 rfds = 1ul << server, wfds = 1ul << server, xfds = 1ul << server;
    long timeout[2] = {1,0};
    long selected = SIX(72,server+1,&rfds,&wfds,&xfds,timeout,0);
    // TCP input may not have arrived by the first (write-ready) return.
    if (selected == 1) {
        CHECK(rfds == 0 && wfds != 0 && xfds == 0);
        rfds = 1ul << server;
        CHECK(SIX(72,server+1,&rfds,0,0,timeout,0) == 1);
    } else CHECK(selected == 2);
    CHECK(rfds == (1ul << server) && wfds == rfds && xfds == 0);
    char a = 0, b = 0;
    struct iov iov[] = {{&a,1},{&b,1}};
    long n = SYS(65,server,iov,2,0);
    if (n == 1) CHECK(SYS(63,server,&b,1,0) == 1);
    CHECK(n > 0 && a == 'x' && b == 'y');
    CHECK(SYS(210,client,1,0,0) == 0 && SYS(63,server,&a,1,0) == 0);
    return 0;
}

static int seqpacket(void) {
    int fds[2], type = 0;
    unsigned len = sizeof type;
    char b[2];
    CHECK(SYS(199,1,0x80005,0,fds) == 0);
    CHECK(SYS(25,fds[0],1,0,0) == 1);
    CHECK(SIX(209,fds[1],1,3,&type,&len,0) == 0 && type == 5);
    CHECK(SYS(64,fds[0],"abc",3,0) == 3 && SYS(64,fds[0],"d",1,0) == 1);
    CHECK(SYS(57,fds[0],0,0,0) == 0);
    CHECK(SYS(63,fds[1],b,2,0) == 2 && b[0] == 'a' && b[1] == 'b');
    CHECK(SYS(63,fds[1],b,2,0) == 1 && b[0] == 'd');
    CHECK(SYS(63,fds[1],b,2,0) == 0);
    CHECK(SIX(206,fds[1],"x",1,0x4000,0,0) == -32);
    CHECK(SYS(57,fds[1],0,0,0) == 0);
    return 0;
}

static int local_pairs(void) {
    int fds[2], duplicate;
    char b[2] = {0};
    CHECK(SYS(199,1,0x80802,0,fds) == 0);
    CHECK(SYS(25,fds[0],1,0,0) == 1 && SYS(25,fds[0],3,0,0) == 0x802);
    CHECK(SIX(207,fds[1],b,sizeof b,0,0,0) == -11);
    CHECK(SIX(206,fds[0],"abc",3,0,0,0) == 3);
    CHECK(SIX(206,fds[0],"d",1,0,0,0) == 1);
    CHECK(SIX(207,fds[1],b,sizeof b,0x22,0,0) == 3 && b[0] == 'a' && b[1] == 'b');
    CHECK(SYS(63,fds[1],b,sizeof b,0) == 2 && b[0] == 'a' && b[1] == 'b');
    CHECK(SYS(63,fds[1],b,sizeof b,0) == 1 && b[0] == 'd');
    CHECK(SYS(57,fds[0],0,0,0) == 0 && SYS(57,fds[1],0,0,0) == 0);
    CHECK(SYS(199,1,1,0,fds) == 0);
    duplicate = SYS(23,fds[1],0,0,0);
    CHECK(duplicate >= 0 && SYS(57,fds[1],0,0,0) == 0);
    long child = SYS(220,17,0,0,0); // fork with the same descriptions
    CHECK(child >= 0);
    if (child == 0) {
        CHECK(SYS(57,duplicate,0,0,0) == 0);
        CHECK(SYS(64,fds[0],"z",1,0) == 1);
        CHECK(SYS(210,fds[0],1,0,0) == 0);
        SYS(94,0,0,0,0);
        __builtin_unreachable();
    }
    CHECK(SYS(57,fds[0],0,0,0) == 0);
    CHECK(SYS(63,duplicate,b,sizeof b,0) == 1 && b[0] == 'z');
    CHECK(SYS(63,duplicate,b,sizeof b,0) == 0);
    int status = -1;
    CHECK(SYS(260,child,&status,0,0) == child && status == 0);
    return 0;
}

int guest_main(void) {
    unsigned char random[32];
    CHECK(SYS(278,random,sizeof random,0,0) == sizeof random);
    CHECK(SYS(278,0,0,0,0) == 0 && SYS(278,0,1,0,0) == -14 && SYS(278,random,1,8,0) == -22);
    int rc = udp(2);
    if (!rc) rc = udp(10);
    if (!rc) rc = tcp();
    if (!rc) rc = wait_mask();
    if (!rc) rc = local_pairs();
    if (!rc) rc = seqpacket();
    if (rc) return rc;
    const char ok[] = "network: INET, UNIX pairs, masked polls and getrandom passed\n";
    return SYS(64,1,ok,sizeof ok - 1,0) == sizeof ok - 1 ? 0 : 1;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8, #94\n svc #0\n");
