/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * fchmodat2 with AT_SYMLINK_NOFOLLOW and AT_EMPTY_PATH. musl's fchmodat with
 * flags tries it first; its fallback goes through /proc/self/fd, so apk failed
 * to set the mode of every set-uid file ("failed to preserve ... permission",
 * sudo, shadow, chromium) and exited 1. Files in /tmp. */
typedef unsigned long u64;
typedef unsigned int u32;

static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "fchmodat2: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)
#define FDCWD -100
#define NOFOLLOW 0x100
#define EMPTY 0x1000

struct kstat { u64 dev, ino; u32 mode, nlink, uid, gid; u64 rest[12]; };
static u32 mode_of(const char *p, int flags) { struct kstat s; CHECK(SYS(79,FDCWD,p,&s,flags) == 0); return s.mode; }

int guest_main(void) {
    long fd = SYS(56,FDCWD,"/tmp/f2-file",0x241,0644);
    CHECK(fd >= 0);
    SYS(36,"f2-file",FDCWD,"/tmp/f2-link",0);                            // symlinkat (may exist)
    CHECK(SYS(452,FDCWD,"/tmp/f2-file",04755,NOFOLLOW) == 0 && (mode_of("/tmp/f2-file", 0) & 07777) == 04755);
    CHECK(SYS(452,FDCWD,"/tmp/f2-file",0600,0) == 0 && (mode_of("/tmp/f2-file", 0) & 07777) == 0600);
    CHECK(SYS(452,FDCWD,"/tmp/f2-link",0640,0) == 0 && (mode_of("/tmp/f2-file", 0) & 07777) == 0640);  // follows
    CHECK(SYS(452,FDCWD,"/tmp/f2-link",0644,NOFOLLOW) == -95);              // a link's mode: EOPNOTSUPP
    CHECK((mode_of("/tmp/f2-file", 0) & 07777) == 0640);
    CHECK(SYS(452,fd,"",02750,EMPTY) == 0 && (mode_of("/tmp/f2-file", 0) & 07777) == 02750);
    CHECK(SYS(452,FDCWD,"/tmp/f2-file",0644,0x1) == -22);                  // unknown flag
    CHECK(SYS(452,FDCWD,"/tmp/f2-none",0644,0) == -2);
    const char ok[] = "fchmodat2: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
