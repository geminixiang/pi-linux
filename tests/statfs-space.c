/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * statfs reports real space: "/" has blocks in use (it was a fixed 4 GiB with
 * nothing used, whatever the store or the host disk held), /tmp has a size
 * (it was 0, so Python's shutil.disk_usage('/tmp') said 0 free), and writing
 * 1 MiB to /tmp takes about 256 blocks from it. Run from a store. */
typedef unsigned long u64;

static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "statfs space: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

struct sfs { long type, bsize; u64 blocks, bfree, bavail, files, ffree; int fsid[2]; long namelen, frsize, flags, spare[4]; };
static void sane(const struct sfs *s) {
    CHECK(s->bsize > 0 && s->blocks > 0 && s->bfree <= s->blocks && s->bavail <= s->bfree && s->ffree <= s->files);
}

int guest_main(void) {
    struct sfs root, before, after;
    CHECK(SYS(43,"/",&root,0,0) == 0);
    sane(&root);
    CHECK(root.bfree < root.blocks);                                      // something is stored
    CHECK(SYS(43,"/tmp",&before,0,0) == 0);
    sane(&before);
    long fd = SYS(56,-100,"/tmp/statfs-space",0x241,0644);
    CHECK(fd >= 0);
    static char page[4096];
    for (int i = 0; i < 4096; i++) page[i] = (char)i;
    for (int i = 0; i < 256; i++) CHECK(SYS(64,fd,page,sizeof page,0) == 4096);
    SYS(82,fd,0,0,0);                                                     // fsync
    CHECK(SYS(43,"/tmp",&after,0,0) == 0);
    u64 used = (before.bfree - after.bfree) * (u64)before.bsize;
    CHECK(after.bfree < before.bfree && used >= 900 * 1024 && used < 64 * 1024 * 1024);
    CHECK(SYS(35,-100,"/tmp/statfs-space",0,0) == 0);                     // unlinkat
    long dir = SYS(56,-100,"/",0x4000,0);
    struct sfs viafd;
    CHECK(dir >= 0 && SYS(44,dir,&viafd,0,0) == 0 && viafd.blocks == root.blocks);  // fstatfs
    const char ok[] = "statfs space: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
