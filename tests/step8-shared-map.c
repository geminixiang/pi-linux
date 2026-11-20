/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM. */
typedef unsigned long u64;
typedef unsigned int u32;
typedef volatile unsigned char *Mapping;
#define PAGE 4096
#define READ 1
#define WRITE 2
#define EXEC 4
#define OPEN_RDONLY 0
#define OPEN_RDWR 2
#define OPEN_CREATE 0100
#define OPEN_EXCL 0200
#define OPEN_APPEND 02000
#define EACCES 13
#define EINVAL 22

static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f;
    register long x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "shared map: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static long open_file(const char *name, int flags) { return SYS(56,-100,name,flags,0600); }
static void shut(long fd) { CHECK(SYS(57,fd,0,0,0) == 0); }
static long mapping(long fd, u64 len, int prot, u64 off) { return call(222,0,len,prot,1,fd,off); }
static Mapping map(long fd, u64 len, u64 off) {
    long addr = mapping(fd, len, READ, off);
    CHECK(addr > 0);
    return (Mapping)addr;
}
static void trim(long fd, u64 len) { CHECK(SYS(46,fd,len,0,0) == 0); }
static void put(long fd, u64 off, const void *buf, u64 n) { CHECK(SYS(68,fd,buf,n,off) == (long)n); }
static void await_child(long pid) {
    int status = -1;
    CHECK(SYS(260,pid,&status,0,0) == pid && status == 0);
}

static Mapping volatile bus_addr;
static volatile int bus_seen;
static void on_bus(int sig, const unsigned char *info, unsigned char *context) {
    CHECK(sig == 7 && *(const int *)(info + 8) == 2); // BUS_ADRERR
    CHECK(*(Mapping const *)(info + 16) == bus_addr);
    bus_seen = 1;
    *(u64 *)(context + 440) += 4; // arm64 ucontext.uc_mcontext.pc; skip the one-byte load
}
extern void fault_load(Mapping);
extern void sigreturn(void);
__asm__(".text\nfault_load:\n ldrb w0,[x0]\n ret\nsigreturn:\n mov x8,#139\n svc #0\n");
static void expect_bus(Mapping addr) {
    const u64 action[4] = {(u64)on_bus, 0x04000004, (u64)sigreturn, 0};
    CHECK(SYS(134,7,action,0,8) == 0);
    bus_addr = addr;
    bus_seen = 0;
    fault_load(addr);
    CHECK(bus_seen);
}

static void fork_writes(long rw, long ro, Mapping p) {
    int pipe[2];
    CHECK(SYS(59,pipe,0,0,0) == 0);
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        shut(pipe[1]);
        char b;
        CHECK(SYS(63,pipe[0],&b,1,0) == 1);
        CHECK(p[3*PAGE] == 'P');
        Mapping fresh = map(ro, PAGE, 3*PAGE);
        CHECK(fresh[0] == 'P');
        put(rw, 3*PAGE, "C", 1);
        CHECK(fresh[0] == 'C' && p[3*PAGE] == 'C');
        finish(0);
    }
    shut(pipe[0]);
    put(rw, 3*PAGE, "P", 1);
    CHECK(SYS(64,pipe[1],"!",1,0) == 1);
    shut(pipe[1]);
    await_child(pid);
    CHECK(p[3*PAGE] == 'C');
}

static void writable_never(long ro, Mapping p) {
    CHECK(mapping(ro, PAGE, READ | WRITE, 0) == -EACCES);
    CHECK(SYS(226,p,PAGE,READ | WRITE,0) == -EACCES);
    CHECK(SYS(226,p,PAGE,0,0) == 0);
    CHECK(SYS(226,p,PAGE,READ,0) == 0);
}

static void shrink_mapped_tail(long fd, Mapping p) {
    CHECK(p[2*PAGE] == 'D');
    trim(fd, PAGE);
    CHECK(p[2*PAGE] == 0);
    trim(fd, 3*PAGE);
    put(fd, 2*PAGE, "X", 1);
    CHECK(p[2*PAGE] == 'X');
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        CHECK(map(fd, PAGE, 2*PAGE)[0] == 'X');
        finish(0);
    }
    await_child(pid);
}

static void regular(const char *path, int pi, int tmp) {
    long rw = open_file(path, OPEN_RDWR | OPEN_CREATE | OPEN_EXCL);
    long ro = open_file(path, OPEN_RDONLY);
    CHECK(rw >= 0 && ro >= 0);
    trim(rw, 4*PAGE);
    Mapping p = map(ro, 6*PAGE, 0);
    CHECK(p[0] == 0 && p[PAGE] == 0 && p[2*PAGE] == 0);
    const char payload[] = "0123456789abcdef";
    char check[sizeof payload-1];
    put(rw, PAGE-8, payload, sizeof check);
    CHECK(SYS(67,ro,check,sizeof check,PAGE-8) == sizeof check);
    for (unsigned i = 0; i < sizeof check; i++) CHECK(p[PAGE-8+i] == payload[i] && check[i] == payload[i]);
    put(rw, 3*PAGE, "B", 1);
    CHECK(p[3*PAGE] == 'B');
    fork_writes(rw, ro, p);
    writable_never(ro, p);
    if (pi) {
        if (!tmp) CHECK(mapping(rw, PAGE, WRITE, 0) == -EINVAL);
        CHECK(mapping(ro, PAGE, EXEC, 0) == -EINVAL);
        CHECK(SYS(226,p,PAGE,EXEC,0) == -EINVAL);
        put(rw, 2*PAGE, "D", 1);
        shrink_mapped_tail(rw, p);
    }
    CHECK(SYS(215,p,6*PAGE,0,0) == 0);
    trim(rw, PAGE-2);
    p = map(ro, 6*PAGE, 0);
    CHECK(p[PAGE-2] == 0 && p[PAGE-1] == 0);
    expect_bus(p + PAGE + 3);
    long app = open_file(path, OPEN_RDWR | OPEN_APPEND);
    CHECK(app >= 0);
    CHECK(SYS(64,app,"ap",2,0) == 2 && p[PAGE-2] == 'a' && p[PAGE-1] == 'p');
    CHECK(SYS(64,app,"A",1,0) == 1 && p[PAGE] == 'A');
    put(rw, 5*PAGE+11, "S", 1);
    CHECK(p[4*PAGE] == 0 && p[5*PAGE+11] == 'S');
    CHECK(SYS(67,ro,check,1,4*PAGE) == 1 && check[0] == 0);
    put(rw, PAGE+PAGE/2, "T", 1);
    CHECK(p[PAGE+PAGE/2] == 'T');
    trim(rw, PAGE+PAGE/2);
    CHECK(p[PAGE+PAGE/2] == 0 && p[2*PAGE-1] == 0);
    expect_bus(p + 2*PAGE + 9);
    trim(rw, 4*PAGE);
    CHECK(p[2*PAGE] == 0);
    put(rw, 2*PAGE, "U", 1);
    CHECK(p[2*PAGE] == 'U');
    CHECK(SYS(35,-100,path,0,0) == 0);
    put(rw, 0, "G", 1);
    CHECK(p[0] == 'G');
    shut(app); shut(ro); shut(rw);
    CHECK(p[0] == 'G' && p[2*PAGE] == 'U' && p[3*PAGE] == 0);
    CHECK(SYS(215,p,6*PAGE,0,0) == 0);
}

struct Readers { u32 ready[2], done, descriptors_closed; };
static struct Readers *readers;
static Mapping tail;
static u32 tid;

static void spin(void) { __asm__ volatile("yield"); }
void read_tail(unsigned id) {
    CHECK(*tail == 'R');
    __atomic_store_n(&readers->ready[id], 1, __ATOMIC_RELEASE);
    while (!__atomic_load_n(&readers->done, __ATOMIC_ACQUIRE)) {
        unsigned char v = *tail;
        CHECK(v == 0 || v == 'R');
    }
    CHECK(*tail == 'R');
}

extern long start_reader(void *sp, u32 *tid);
__asm__(".text\nstart_reader:\n"
        " mov x2,x1\n mov x4,x1\n mov x1,x0\n mov x3,#0\n"
        " movz x0,#0xf00\n movk x0,#0x31,lsl #16\n mov x8,#220\n svc #0\n"
        " cbz x0,1f\n ret\n1: mov x0,#1\n bl read_tail\n mov x0,#0\n mov x8,#93\n svc #0\n");

static void concurrent(const char *path) {
    long fd = open_file(path, OPEN_RDWR | OPEN_CREATE | OPEN_EXCL);
    CHECK(fd >= 0);
    put(fd, PAGE, "R", 1);
    tail = map(fd, PAGE, PAGE);
    CHECK(*tail == 'R');
    long addr = call(222,0,PAGE,READ | WRITE,0x21,-1,0);
    CHECK(addr > 0);
    readers = (struct Readers *)addr;
    long stack = call(222,0,8*PAGE,READ | WRITE,0x22,-1,0);
    CHECK(stack > 0);
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) { read_tail(0); finish(0); }
    CHECK(start_reader((void *)(stack + 8*PAGE), &tid) > 0);
    for (unsigned i = 0; i < 2; i++) while (!__atomic_load_n(&readers->ready[i], __ATOMIC_ACQUIRE)) spin();
    for (unsigned i = 0; i < 1000; i++) {
        trim(fd, 0);
        trim(fd, 2*PAGE);
        put(fd, PAGE, "R", 1);
    }
    __atomic_store_n(&readers->done, 1, __ATOMIC_RELEASE);
    await_child(pid);
    while (__atomic_load_n(&tid, __ATOMIC_ACQUIRE)) spin();
    CHECK(SYS(35,-100,path,0,0) == 0);
    shut(fd);
}

static void host_snapshot(const char *path) {
    long fd = open_file(path, OPEN_RDONLY);
    CHECK(fd >= 0);
    long addr = mapping(fd, PAGE, 0, 0);
    CHECK(addr > 0);
    Mapping p = (Mapping)addr;
    CHECK(SYS(226,p,PAGE,READ,0) == 0 && p[0] == 127); // ELF
    writable_never(fd, p);
    CHECK(SYS(226,p,PAGE,EXEC,0) == -EINVAL);
    CHECK(mapping(fd, PAGE, EXEC, 0) == -EINVAL);
    expect_bus(map(fd, PAGE, 1<<20));
    shut(fd);
    CHECK(p[0] == 127);
}

static void memfd(void) {
    long fd = SYS(279,"live",1,0,0);
    CHECK(fd >= 0);
    trim(fd, 2*PAGE);
    Mapping p = map(fd, PAGE, PAGE);
    CHECK(*p == 0);
    put(fd, PAGE, "M", 1);
    CHECK(*p == 'M');
    shut(fd);
    CHECK(*p == 'M');
    CHECK(SYS(215,p,PAGE,0,0) == 0);
}

// Kill-driver control: one durable orphan pinned only by the child's VMA,
// while the parent keeps mutating another file mapped in that same child.
static void kill_workload(const char *path) {
    long fd = open_file(path, OPEN_RDWR | OPEN_CREATE | OPEN_EXCL);
    const char *churn = "/live-churn";
    long rw = open_file(churn, OPEN_RDWR | OPEN_CREATE | OPEN_EXCL);
    long app = open_file(churn, OPEN_RDWR | OPEN_APPEND);
    CHECK(fd >= 0 && rw >= 0 && app >= 0);
    put(fd, PAGE, "K", 1);
    put(rw, PAGE, "R", 1);
    Mapping pin = map(fd, 2*PAGE, 0);
    tail = map(rw, PAGE, PAGE);
    u64 stat[16];
    CHECK(SYS(80,fd,stat,0,0) == 0);
    long state = call(222,0,PAGE,READ | WRITE,0x21,-1,0);
    CHECK(state > 0);
    readers = (struct Readers *)state;
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        shut(fd); shut(rw); shut(app);
        __atomic_store_n(&readers->descriptors_closed, 1, __ATOMIC_RELEASE);
        while (!__atomic_load_n(&readers->ready[1], __ATOMIC_ACQUIRE)) spin();
        CHECK(pin[PAGE] == 'K'); // first fault, after the last descriptor closed and sync
        read_tail(0);
        CHECK(pin[PAGE] == 'K');
        finish(0);
    }
    CHECK(SYS(35,-100,path,0,0) == 0);
    shut(fd);
    CHECK(SYS(215,pin,2*PAGE,0,0) == 0);
    while (!__atomic_load_n(&readers->descriptors_closed, __ATOMIC_ACQUIRE)) spin();
    CHECK(SYS(81,0,0,0,0) == 0);
    __atomic_store_n(&readers->ready[1], 1, __ATOMIC_RELEASE);
    while (!__atomic_load_n(&readers->ready[0], __ATOMIC_ACQUIRE)) spin();
    char marker[] = "live-orphan 0000000000000000\n";
    for (unsigned i = 0; i < 16; i++) marker[27-i] = "0123456789abcdef"[(stat[1] >> (4*i)) & 15];
    CHECK(SYS(64,1,marker,sizeof marker-1,0) == sizeof marker-1);
    for (unsigned i = 0; i < 1000; i++) {
        if (i == 5) CHECK(SYS(35,-100,churn,0,0) == 0);
        trim(rw, 0);
        trim(rw, PAGE);
        CHECK(SYS(64,app,"R",1,0) == 1);
        put(rw, PAGE, "R", 1);
    }
    __atomic_store_n(&readers->done, 1, __ATOMIC_RELEASE);
    await_child(pid);
    shut(rw); shut(app);
    CHECK(SYS(215,tail,PAGE,0,0) == 0);
    CHECK(SYS(81,0,0,0,0) == 0);
}

static void allocation(const char *path, int pi) {
    long fd = open_file(path, OPEN_RDWR | OPEN_CREATE | OPEN_EXCL);
    long ro = open_file(path, OPEN_RDONLY);
    CHECK(fd >= 0 && ro >= 0);
    put(fd, 0, "preserved", 9);
    Mapping p = map(ro, 3*PAGE, 0);
    CHECK(p[0] == 'p');
    CHECK(SYS(47,fd,0,PAGE+17,PAGE+17) == 0);
    CHECK(p[0] == 'p' && p[PAGE-1] == 0 && p[2*PAGE+33] == 0);
    CHECK(SYS(47,fd,0,0,9) == 0);
    CHECK(SYS(47,ro,0,0,PAGE) == -9);
    CHECK(SYS(47,fd,0,0,0) == -EINVAL && SYS(47,fd,0,-1,1) == -EINVAL);
    if (pi) CHECK(SYS(47,fd,1,3*PAGE,PAGE) == -95); // KEEP_SIZE is not needed by our Go
    char c = 1;
    CHECK(SYS(67,fd,&c,1,2*PAGE+33) == 1 && c == 0);
    CHECK(SYS(67,fd,&c,1,2*PAGE+34) == 0);
    CHECK(SYS(67,fd,&c,1,0) == 1 && c == 'p');
    CHECK(SYS(215,p,3*PAGE,0,0) == 0);
    shut(ro); shut(fd);
    CHECK(SYS(35,-100,path,0,0) == 0);
}

static void writable_shared(long fd, int pi) {
    put(fd, PAGE, "E", 1);
    long snap = call(222,0,PAGE,READ,2,fd,PAGE);
    CHECK(snap > 0);
    Mapping old = (Mapping)snap;
    CHECK(*old == 'E');
    Mapping p = map(fd, 2*PAGE, PAGE);
    CHECK(*p == 'E');
    CHECK(SYS(226,p,PAGE,READ | WRITE,0) == 0);
    *p = 'P';
    char c;
    CHECK(SYS(67,fd,&c,1,PAGE) == 1 && c == 'P');
    if (pi) {
        CHECK(*old == 'E');
        CHECK(SYS(226,p,PAGE,READ | EXEC,0) == -EINVAL);
        CHECK(mapping(fd,PAGE,READ | WRITE | EXEC,0) == -EINVAL);
    }
    long fresh = call(222,0,PAGE,READ,2,fd,PAGE);
    CHECK(fresh > 0 && *(Mapping)fresh == 'P');
    Mapping alias = (Mapping)mapping(fd, PAGE, READ | WRITE, PAGE);
    CHECK((long)alias > 0);
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        CHECK(*p == 'P');
        *p = 'C';
        CHECK(*alias == 'C');
        finish(0);
    }
    await_child(pid);
    CHECK(*p == 'C' && *alias == 'C');
    CHECK(SYS(67,fd,&c,1,PAGE) == 1 && c == 'C');
    if (pi) {
        trim(fd, PAGE);
        CHECK(*p == 0 && *alias == 0);
        expect_bus(map(fd,PAGE,PAGE)); // fresh PTE must still get BUS_ADRERR
        *p = 'x'; // an out-of-range store through a retained PTE cannot promote file bytes
        CHECK(SYS(67,fd,&c,1,PAGE) == 0);
        trim(fd, PAGE+1);
        CHECK(*p == 0 && *alias == 0);
        p[1] = 'y';
        put(fd, PAGE+2, "Z", 1); // clear the gap when a descriptor write extends EOF
        CHECK(p[1] == 0 && p[2] == 'Z');
        p[3] = 'w';
        CHECK(SYS(47,fd,0,PAGE+3,1) == 0 && p[3] == 0);
    }
    shut(fd);
    *alias = 'Q';
    CHECK(*p == 'Q');
    CHECK(SYS(215,p,2*PAGE,0,0) == 0 && SYS(215,alias,PAGE,0,0) == 0);
    CHECK(SYS(215,snap,PAGE,0,0) == 0 && SYS(215,fresh,PAGE,0,0) == 0);
}

int guest_main(u64 argc, const char **argv) {
    CHECK(argc >= 2);
    const char *mode = argc == 3 ? argv[2] : "";
    if (*mode == 'k') kill_workload(argv[1]);
    else if (*mode == 'h') host_snapshot(argv[1]);
    else if (*mode == 'a') allocation(argv[1], mode[1] == 'p');
    else if (*mode == 'w') {
        long fd = open_file(argv[1], OPEN_RDWR | OPEN_CREATE | OPEN_EXCL);
        CHECK(fd >= 0);
        writable_shared(fd, mode[1] == 'p');
        CHECK(SYS(35,-100,argv[1],0,0) == 0);
        fd = SYS(279,"writable",1,0,0);
        CHECK(fd >= 0);
        writable_shared(fd, mode[1] == 'p');
    } else {
        regular(argv[1], *mode == 'p', *mode == 'p' && mode[1] == 't');
        if (*mode == 'p') { concurrent(argv[1]); memfd(); }
    }
    static const char ok[] = "shared map: passed\n";
    CHECK(SYS(64,1,ok,sizeof ok-1,0) == sizeof ok-1);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
