/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * statx against newfstatat for a file, a directory, a symlink and an fd, and
 * newfstatat with AT_NO_AUTOMOUNT. GNU coreutils' ls calls statx and, when it
 * is missing, musl retries fstatat with AT_NO_AUTOMOUNT: both must work. */
typedef unsigned long u64;
typedef unsigned int u32;
typedef unsigned short u16;
#define AT_FDCWD -100
#define AT_SYMLINK_NOFOLLOW 0x100
#define AT_NO_AUTOMOUNT 0x800
#define AT_EMPTY_PATH 0x1000
#define STATX_BASIC_STATS 0x7ff

static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
#define SYS5(n,a,b,c,d,e) call(n,(long)(a),(long)(b),(long)(c),(long)(d),(long)(e))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "statx: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

struct kstat { u64 dev, ino; u32 mode, nlink, uid, gid; u64 rdev, pad; long size; int blksize, pad2; long blocks; long t[6]; u32 unused[2]; };
struct ts { long sec; u32 nsec; int pad; };
struct sx { u32 mask, blksize; u64 attributes; u32 nlink, uid, gid; u16 mode, pad; u64 ino, size, blocks, attributes_mask;
    struct ts atime, btime, ctime, mtime; u32 rdev_major, rdev_minor, dev_major, dev_minor; u64 rest[14]; };

static void same(const struct sx *x, const struct kstat *s) {
    CHECK((x->mask & STATX_BASIC_STATS) == STATX_BASIC_STATS);
    CHECK(x->mode == (u16)s->mode && x->nlink == s->nlink && x->uid == s->uid && x->gid == s->gid);
    CHECK(x->ino == s->ino && (long)x->size == s->size && (long)x->blocks == s->blocks && (int)x->blksize == s->blksize);
    CHECK(x->atime.sec == s->t[0] && x->atime.nsec == s->t[1] && x->mtime.sec == s->t[2] && x->mtime.nsec == s->t[3]);
    CHECK(x->ctime.sec == s->t[4] && x->ctime.nsec == s->t[5]);
    u64 dev = ((u64)(x->dev_major & 0xfff) << 8) | ((u64)(x->dev_major & ~0xfffu) << 32) | (x->dev_minor & 0xff) | ((u64)(x->dev_minor & ~0xffu) << 12);
    CHECK(dev == s->dev);
}

int guest_main(void) {
    struct kstat s; struct sx x;
    SYS(34,AT_FDCWD,"/tmp/statx-d",0755,0);                           // mkdirat
    long fd = SYS(56,AT_FDCWD,"/tmp/statx-d/f",0x241,0640);           // O_WRONLY|O_CREAT|O_TRUNC
    CHECK(fd >= 0 && SYS(64,fd,"0123456789",10,0) == 10);
    SYS(36,"f",AT_FDCWD,"/tmp/statx-d/l",0);                          // symlinkat (may exist)

    CHECK(SYS(79,AT_FDCWD,"/tmp/statx-d/f",&s,0) == 0 && s.size == 10 && (s.mode & 0777) == 0640);
    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d/f",0,STATX_BASIC_STATS,&x) == 0);
    same(&x, &s);
    CHECK((x.mode & 0170000) == 0100000 && x.size == 10);
    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d/f",AT_NO_AUTOMOUNT,0x800 /* STATX_BTIME only */,&x) == 0);
    CHECK((x.mask & 0x7ff) != 0 || x.size == 10);                     // the kernel may return more than asked

    CHECK(SYS(79,AT_FDCWD,"/tmp/statx-d",&s,AT_NO_AUTOMOUNT) == 0 && (s.mode & 0170000) == 0040000);
    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d",AT_NO_AUTOMOUNT,STATX_BASIC_STATS,&x) == 0);
    same(&x, &s);

    CHECK(SYS(79,AT_FDCWD,"/tmp/statx-d/l",&s,AT_SYMLINK_NOFOLLOW | AT_NO_AUTOMOUNT) == 0 && (s.mode & 0170000) == 0120000);
    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d/l",AT_SYMLINK_NOFOLLOW,STATX_BASIC_STATS,&x) == 0);
    same(&x, &s);
    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d/l",0,STATX_BASIC_STATS,&x) == 0 && (x.mode & 0170000) == 0100000);

    CHECK(SYS(80,fd,&s,0,0) == 0);                                     // fstat
    CHECK(SYS5(291,fd,"",AT_EMPTY_PATH,STATX_BASIC_STATS,&x) == 0);
    same(&x, &s);
    long dir = SYS(56,AT_FDCWD,"/tmp/statx-d",0x4000,0);               // O_DIRECTORY
    CHECK(dir >= 0 && SYS5(291,dir,"f",0,STATX_BASIC_STATS,&x) == 0 && x.size == 10);

    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d/none",0,STATX_BASIC_STATS,&x) == -2);  // ENOENT
    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d/f",0x1,STATX_BASIC_STATS,&x) == -22);  // unknown flag
    CHECK(SYS5(291,AT_FDCWD,"/tmp/statx-d/f",0,STATX_BASIC_STATS,0) == -14);    // EFAULT
    const char ok[] = "statx: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
