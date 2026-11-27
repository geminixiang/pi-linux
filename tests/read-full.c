/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * read() and pread64() of a regular file return every byte up to the end of
 * file in one call, as Linux does. Node's fs.promises.readFile takes a short
 * read of a regular file for its end (pnpm read 64 KiB of a 235 KiB lockfile).
 * Optional argument: a directory to put the file in (default /tmp). */
typedef unsigned long u64;
#define SIZE 300000

static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "read full: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static unsigned char data[SIZE], back[SIZE + 4096];
static char path[256];

int guest_main(int argc, char **argv) {
    const char *dir = argc > 1 ? argv[1] : "/tmp";
    unsigned n = 0;
    for (; dir[n] && n < sizeof path - 16; n++) path[n] = dir[n];
    const char name[] = "/read-full.tmp";
    for (unsigned i = 0; i < sizeof name; i++) path[n + i] = name[i];
    for (u64 i = 0; i < SIZE; i++) data[i] = (unsigned char)(i * 7 + (i >> 9));
    long fd = SYS(56,-100,path,02|0100|01000,0600); // O_RDWR|O_CREAT|O_TRUNC
    CHECK(fd >= 0);
    for (u64 done = 0; done < SIZE;) {
        long w = SYS(64,fd,data + done,SIZE - done,0);
        CHECK(w > 0);
        done += (u64)w;
    }
    CHECK(SYS(62,fd,0,0,0) == 0); // lseek SEEK_SET
    CHECK(SYS(63,fd,back,sizeof back,0) == SIZE);
    for (u64 i = 0; i < SIZE; i++) CHECK(back[i] == data[i]);
    CHECK(SYS(63,fd,back,sizeof back,0) == 0);
    CHECK(SYS(67,fd,back,sizeof back,1000) == SIZE - 1000); // pread64
    for (u64 i = 0; i < SIZE - 1000; i++) CHECK(back[i] == data[i + 1000]);
    CHECK(SYS(57,fd,0,0,0) == 0);
    CHECK(SYS(35,-100,path,0,0) == 0); // unlinkat
    const char ok[] = "read full: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
