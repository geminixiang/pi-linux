/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * /proc/mounts and /proc/self/mounts exist and list "/" and "/proc" (type
 * proc), six fields per line. df ("cannot read table of mounted file
 * systems"), findmnt, psutil and getmntent read it; it did not exist. */
static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "proc mounts: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static char buf[16384];
static long slurp(const char *path) {
    long fd = SYS(56,-100,path,0,0), n = 0, r;
    if (fd < 0) return fd;
    while ((r = SYS(63,fd,buf + n,sizeof buf - 1 - n,0)) > 0) n += r;   // small reads, to the end
    SYS(57,fd,0,0,0);
    buf[n] = 0;
    return n;
}
static int field_is(const char *line, int k, const char *want) {
    while (k--) { while (*line && *line != ' ' && *line != '\n') line++; if (*line != ' ') return 0; line++; }
    while (*want && *line == *want) { line++; want++; }
    return !*want && (*line == ' ' || *line == '\n');
}
static void check_table(void) {
    int root = 0, proc = 0, lines = 0;
    for (char *l = buf; *l; ) {
        int spaces = 0; char *e = l;
        while (*e && *e != '\n') { if (*e == ' ') spaces++; e++; }
        CHECK(*e == '\n' && spaces == 5);                                   // six fields, newline-terminated
        root |= field_is(l, 1, "/");
        proc |= field_is(l, 1, "/proc") && field_is(l, 2, "proc");
        lines++; l = e + 1;
    }
    CHECK(lines >= 2 && root && proc);
}

int guest_main(void) {
    CHECK(slurp("/proc/mounts") > 0);
    check_table();
    CHECK(slurp("/proc/self/mounts") > 0);
    check_table();
    long fd = SYS(56,-100,"/proc/mounts",0,0);
    CHECK(fd >= 0 && SYS(63,fd,buf,7,0) == 7 && SYS(63,fd,buf,1,0) == 1);   // partial reads continue
    SYS(57,fd,0,0,0);
    const char ok[] = "proc mounts: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
