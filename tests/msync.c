/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * msync on anonymous, private file and shared tmpfs mappings with MS_SYNC,
 * MS_ASYNC and MS_INVALIDATE, and its errors. Python's mmap.flush() calls it
 * (and so does anything that flushes a mapped file); it was ENOSYS. */
typedef unsigned long u64;

static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "msync: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)
#define MS_ASYNC 1
#define MS_INVALIDATE 2
#define MS_SYNC 4

int guest_main(void) {
    long anon = call(222,0,8192,3,0x22,-1,0);                              // PROT_RW, MAP_PRIVATE|MAP_ANONYMOUS
    CHECK(anon > 0);
    CHECK(SYS(227,anon,8192,MS_SYNC,0) == 0 && SYS(227,anon,4096,MS_ASYNC,0) == 0);
    CHECK(SYS(227,anon,8192,MS_INVALIDATE,0) == 0);
    CHECK(SYS(227,anon,100,MS_SYNC,0) == 0);                               // length rounds up
    CHECK(SYS(227,anon + 1,4096,MS_SYNC,0) == -22);                         // unaligned address
    CHECK(SYS(227,anon,4096,MS_SYNC | MS_ASYNC,0) == -22);                  // both
    CHECK(SYS(227,anon,4096,8,0) == -22);                                   // unknown flag
    CHECK(SYS(215,anon,8192,0,0) == 0);                                     // munmap
    CHECK(SYS(227,anon,4096,MS_SYNC,0) == -12);                             // unmapped: ENOMEM
    CHECK(SYS(227,anon,0,MS_SYNC,0) == 0);                                  // empty range

    long fd = SYS(56,-100,"/tmp/msync-f",0x242,0644);
    CHECK(fd >= 0 && SYS(46,fd,4096,0,0) == 0);                             // ftruncate
    long shared = call(222,0,4096,3,1,fd,0);                                // MAP_SHARED on tmpfs
    CHECK(shared > 0);
    ((volatile char *)shared)[0] = 'z';
    CHECK(SYS(227,shared,4096,MS_SYNC,0) == 0);
    char c = 0; CHECK(call(67,fd,(long)&c,1,0,0,0) == 1 && c == 'z');       // pread sees it
    long priv = call(222,0,4096,1,2,fd,0);                                  // MAP_PRIVATE, read
    CHECK(priv > 0 && SYS(227,priv,4096,MS_ASYNC | MS_INVALIDATE,0) == 0);
    const char ok[] = "msync: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
