/* Same freestanding Linux arm64 ELF natively and under pi-linux, but a probe, not a test:
 * memory, file and wait calls with arguments at the edges (lengths near 2^64, offsets at
 * the largest off_t, ranges that wrap, flags nobody defined). It asserts nothing and prints
 * "probe=result" for each; scripts/check-boundary.sh runs it on both sides and compares.
 * An errno prints as a negative number, an address or a large count as "big". The probes
 * that differ today are listed in tests/boundary-args.known. Leave out what the two sides
 * differ on by design (the size of the address space, privilege). */
typedef unsigned long u64;
typedef long i64;
static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
static void out(const char *name, long v) {
    char buf[96]; int n = 0;
    while (*name) buf[n++] = *name++;
    buf[n++] = '=';
    if (v < 0 && v > -4096) { buf[n++] = '-'; v = -v; }
    else if (v > 0x100000 || v < 0) { const char *t = "big"; while (*t) buf[n++] = *t++; v = -1; }
    if (v >= 0) { char d[24]; int k = 0; do { d[k++] = (char)('0' + v % 10); v /= 10; } while (v); while (k) buf[n++] = d[--k]; }
    buf[n++] = '\n';
    call(64, 1, (long)buf, n, 0, 0, 0);
}
#define T(name, ...) out(name, call(__VA_ARGS__))
#define MAXI 0x7fffffffffffffffL
#define REWIND(fd) call(62, fd, 0, 0, 0, 0, 0)
static char page[8192];
int guest_main(void) {
    const long HUGE = (long)0xfffffffffffff000UL, NEG = -4096;
    long anon = call(222, 0, 4*4096, 3, 0x22, -1, 0);
    out("anon_ok", anon > 0);
    T("mmap_len_huge", 222, 0, HUGE, 3, 0x22, -1, 0);
    T("mmap_len_minus1", 222, 0, -1, 3, 0x22, -1, 0);
    T("mmap_len_0", 222, 0, 0, 3, 0x22, -1, 0);
    T("mmap_len_2p63", 222, 0, (long)0x8000000000000000UL, 3, 0x22, -1, 0);
    T("mmap_fixed_top", 222, HUGE, 8192, 3, 0x32, -1, 0);
    T("mmap_off_huge", 222, 0, 4096, 3, 0x22, -1, HUGE);
    T("munmap_len_huge", 215, 0x10000, HUGE, 0, 0, 0, 0);
    T("munmap_wrap", 215, NEG, 8192, 0, 0, 0, 0);
    T("munmap_len_0", 215, anon, 0, 0, 0, 0, 0);
    T("munmap_unaligned", 215, anon + 1, 4096, 0, 0, 0, 0);
    T("mprotect_len_huge", 226, anon, HUGE, 1, 0, 0, 0);
    T("mprotect_wrap", 226, NEG, 8192, 1, 0, 0, 0);
    T("mprotect_len_minus1", 226, anon, -1, 1, 0, 0, 0);
    T("mprotect_prot_bad", 226, anon, 4096, 0x100, 0, 0, 0);
    T("madvise_len_huge", 233, anon, HUGE, 4, 0, 0, 0);
    T("madvise_wrap", 233, NEG, 8192, 4, 0, 0, 0);
    T("madvise_len_minus1", 233, anon, -1, 4, 0, 0, 0);
    T("madvise_bad_advice", 233, anon, 4096, 9999, 0, 0, 0);
    T("msync_len_huge", 227, anon, HUGE, 4, 0, 0, 0);
    T("msync_len_minus1", 227, anon, -1, 4, 0, 0, 0);
    T("mremap_new_huge", 216, anon, 4096, HUGE, 1, 0, 0);
    T("mremap_new_minus1", 216, anon, 4096, -1, 1, 0, 0);
    T("mremap_old_huge", 216, anon, HUGE, 4096, 1, 0, 0);
    T("mremap_new_0", 216, anon, 4096, 0, 1, 0, 0);
    T("mremap_fixed_wrap", 216, anon, 4096, 8192, 3, NEG, 0);
    // Ranges judged against the 48-bit user address space, not by what is mapped.
    T("munmap_below_floor", 215, 0x1000, 4096, 0, 0, 0, 0);
    T("munmap_unmapped_2e40", 215, 1L << 40, 4096, 0, 0, 0, 0);
    T("munmap_at_2e48", 215, 1L << 48, 4096, 0, 0, 0, 0);
    T("msync_below_floor", 227, 0x1000, 4096, 4, 0, 0, 0);
    T("madvise_below_floor", 233, 0x1000, 4096, 0, 0, 0, 0);
    T("madvise_2e48", 233, 1L << 48, 4096, 0, 0, 0, 0);
    T("mprotect_below_floor", 226, 0x1000, 4096, 1, 0, 0, 0);
    T("mremap_unmapped_2e40", 216, 1L << 40, 4096, 8192, 1, 0, 0);
    T("mremap_fixed_below_floor", 216, anon, 4096, 8192, 3, 0x1000, 0);
    T("mremap_fixed_2e48", 216, anon, 4096, 8192, 3, 1L << 48, 0);
    T("mremap_new_rounds_big", 216, anon, 4096, -4097, 1, 0, 0);
    long brk0 = call(214, 0, 0, 0, 0, 0, 0);
    out("brk_minus1_same", call(214, -1, 0, 0, 0, 0, 0) == brk0);
    out("brk_huge_same", call(214, HUGE, 0, 0, 0, 0, 0) == brk0);
    out("brk_low_same", call(214, 4096, 0, 0, 0, 0, 0) == brk0);
    long fd = call(56, -100, (long)"/tmp/extreme-f", 0x242, 0644, 0, 0);
    out("open_ok", fd >= 0);
    T("write16", 64, fd, (long)page, 16, 0, 0, 0);
    REWIND(fd);
    T("pread_off_minus1", 67, fd, (long)page, 16, -1, 0, 0);
    T("pread_off_max", 67, fd, (long)page, 16, MAXI, 0, 0);
    T("pread_count_huge", 67, fd, (long)page, HUGE, 0, 0, 0);
    T("pread_count_minus1", 67, fd, (long)page, -1, 0, 0, 0);
    T("pwrite_off_minus1", 68, fd, (long)page, 16, -1, 0, 0);
    T("pwrite_off_max", 68, fd, (long)page, 16, MAXI, 0, 0);
    T("pwrite_off_max_m8", 68, fd, (long)page, 16, MAXI - 8, 0, 0);
    REWIND(fd);
    T("read_count_minus1", 63, fd, (long)page, -1, 0, 0, 0);
    T("lseek_set_max", 62, fd, MAXI, 0, 0, 0, 0);
    T("lseek_cur_1", 62, fd, 1, 1, 0, 0, 0);
    T("write_at_max", 64, fd, (long)page, 16, 0, 0, 0);
    T("lseek_set_neg", 62, fd, -1, 0, 0, 0, 0);
    T("lseek_end_min", 62, fd, (long)0x8000000000000000UL, 2, 0, 0, 0);
    T("lseek_whence_bad", 62, fd, 0, 99, 0, 0, 0);
    T("lseek_set_0", 62, fd, 0, 0, 0, 0, 0);
    T("ftruncate_neg", 46, fd, -1, 0, 0, 0, 0);
    T("ftruncate_max", 46, fd, MAXI, 0, 0, 0, 0);
    T("ftruncate_16", 46, fd, 16, 0, 0, 0, 0);
    T("fallocate_end_overflow", 47, fd, 0, MAXI - 10, 100, 0, 0);
    T("fallocate_len_0", 47, fd, 0, 0, 0, 0, 0);
    T("fallocate_neg_off", 47, fd, 0, -1, 10, 0, 0);
    T("fallocate_len_neg", 47, fd, 0, 0, -1, 0, 0);
    u64 iov[4] = {(u64)page, (u64)MAXI, (u64)page, (u64)MAXI};
    REWIND(fd);
    T("readv_len_overflow", 65, fd, (long)iov, 2, 0, 0, 0);
    REWIND(fd);
    T("writev_len_overflow", 66, fd, (long)iov, 2, 0, 0, 0);
    REWIND(fd);
    T("readv_cnt_2000", 65, fd, (long)iov, 2000, 0, 0, 0);
    T("readv_cnt_neg", 65, fd, (long)iov, -1, 0, 0, 0);
    u64 iov2[2] = {(u64)HUGE, 16};
    REWIND(fd);
    T("readv_bad_base", 65, fd, (long)iov2, 1, 0, 0, 0);
    T("getdents_count_neg", 61, fd, (long)page, -1, 0, 0, 0);
    long dir = call(56, -100, (long)"/tmp", 0x4000, 0, 0, 0);
    T("getdents_small", 61, dir, (long)page, 8, 0, 0, 0);
    long in = call(56, -100, (long)"/tmp/extreme-f", 0, 0, 0, 0);
    i64 off = MAXI;
    REWIND(fd);
    T("copy_range_off_max", 285, in, (long)&off, fd, 0, 16, 0);
    off = -1;
    T("copy_range_off_neg", 285, in, (long)&off, fd, 0, 16, 0);
    T("copy_range_len_huge", 285, in, 0, fd, 0, HUGE, 0);
    off = MAXI;
    REWIND(fd);
    T("sendfile_off_max", 71, fd, in, (long)&off, 16, 0, 0);
    off = -1;
    T("sendfile_off_neg", 71, fd, in, (long)&off, 16, 0, 0);
    T("sendfile_count_huge", 71, fd, in, 0, HUGE, 0, 0);
    i64 ts[2] = {0, 2000000000};
    T("nanosleep_nsec_big", 101, (long)ts, 0, 0, 0, 0, 0);
    ts[0] = -1; ts[1] = 0;
    T("nanosleep_sec_neg", 101, (long)ts, 0, 0, 0, 0, 0);
    T("clock_gettime_bad", 113, 9999, (long)ts, 0, 0, 0, 0);
    T("clock_gettime_fault", 113, 0, HUGE, 0, 0, 0, 0);
    static int word;
    ts[0] = 0; ts[1] = -5;
    T("futex_wait_bad_ts", 98, (long)&word, 0, 0, (long)ts, 0, 0);
    T("futex_wake_neg", 98, (long)&word, 1, -1, 0, 0, 0);
    T("futex_bad_op", 98, (long)&word, 77, 0, 0, 0, 0);
    T("futex_unaligned", 98, (long)&word + 1, 1, 1, 0, 0, 0);
    /* A futex word in a shared file mapping, on a page wholly beyond the end of the file. */
    long shm = call(56, -100, (long)"/tmp/boundary-shm", 0x242, 0644, 0, 0);
    out("shm_ok", shm >= 0 && call(46, shm, 4096, 0, 0, 0, 0) == 0);
    long beyond = call(222, 0, 8192, 3, 1, shm, 0) + 4096;
    ts[0] = 0; ts[1] = 1000000;
    T("futex_wait_beyond_eof", 98, beyond, 0, 0, (long)ts, 0, 0);
    T("futex_wait_private_beyond_eof", 98, beyond, 128, 0, (long)ts, 0, 0);
    T("futex_wake_beyond_eof", 98, beyond, 1, 1, 0, 0, 0);
    T("ppoll_nfds_huge", 73, (long)page, HUGE, 0, 0, 0, 0);
    T("ppoll_nfds_neg1", 73, (long)page, -1, 0, 0, 0, 0);
    T("pipe2_bad_flags", 59, (long)page, 0x7fffffff, 0, 0, 0, 0);
    T("dup3_same", 24, fd, fd, 0, 0, 0, 0);
    T("dup3_huge", 24, fd, 0x7fffffff, 0, 0, 0, 0);
    T("dup3_neg", 24, fd, -1, 0, 0, 0, 0);
    T("fcntl_dupfd_huge", 25, fd, 0, 0x7fffffff, 0, 0, 0);
    T("fcntl_dupfd_neg", 25, fd, 0, -1, 0, 0, 0);
    T("fcntl_bad_cmd", 25, fd, 9999, 0, 0, 0, 0);
    T("close_neg", 57, -1, 0, 0, 0, 0, 0);
    T("close_huge", 57, 0x100000000L + fd + 100, 0, 0, 0, 0, 0);
    REWIND(in);
    T("read_fd_high32", 63, 0x100000000L | (u64)in, (long)page, 4, 0, 0, 0);
    T("openat_null", 56, -100, 0, 0, 0, 0, 0);
    T("openat_bad_ptr", 56, -100, HUGE, 0, 0, 0, 0);
    T("openat_flags_all", 56, -100, (long)"/tmp/extreme-g", -1, 0644, 0, 0);
    T("getrandom_flags_bad", 278, (long)page, 16, 0x100, 0, 0, 0);
    T("getrandom_len_0", 278, (long)page, 0, 0, 0, 0, 0);
    T("getrandom_fault", 278, HUGE, 16, 0, 0, 0, 0);
    T("prlimit_bad_res", 261, 0, 9999, 0, (long)page, 0, 0);
    T("kill_sig_65", 129, call(172,0,0,0,0,0,0), 65, 0, 0, 0, 0);
    T("kill_sig_neg", 129, call(172,0,0,0,0,0,0), -1, 0, 0, 0, 0);
    T("tgkill_bad", 131, -1, -1, 0, 0, 0, 0);
    T("wait4_bad_opts", 260, -1, 0, 0x7fffffff, 0, 0, 0);
    T("waitid_bad_type", 95, 99, 0, (long)page, 4, 0, 0);
    T("setitimer_bad_which", 103, 99, (long)page, 0, 0, 0, 0);
    T("epoll_create_bad", 20, 0x7fffffff, 0, 0, 0, 0, 0);
    long ep = call(20, 0, 0, 0, 0, 0, 0);
    T("epoll_wait_max_neg", 22, ep, (long)page, -1, 0, 0, 0);
    T("epoll_wait_max_huge", 22, ep, (long)page, 0x7fffffff, 0, 0, 0);
    T("epoll_ctl_bad_op", 21, ep, 99, fd, (long)page, 0, 0);
    T("eventfd_bad_flags", 19, 0, 0x7fffffff, 0, 0, 0, 0);
    T("timerfd_bad_clock", 85, 99, 0, 0, 0, 0, 0);
    T("socket_bad_family", 198, 9999, 1, 0, 0, 0, 0);
    T("socket_bad_type", 198, 2, 9999, 0, 0, 0, 0);
    T("memfd_bad_flags", 279, (long)"x", 0x7fffffff, 0, 0, 0, 0);
    T("statx_bad_flags", 291, -100, (long)"/tmp", 0x7fffffff, 0x7ff, (long)page, 0);
    T("newfstatat_bad_flags", 79, -100, (long)"/tmp", (long)page, 0x7fffffff, 0, 0);
    T("unlinkat_bad_flags", 35, -100, (long)"/tmp/extreme-f", 0x7fffffff, 0, 0, 0);
    T("renameat2_bad_flags", 276, -100, (long)"/tmp/extreme-f", -100, (long)"/tmp/extreme-h", 0x7fffffff, 0);
    T("mkdirat_long", 34, -100, (long)page, 0755, 0, 0, 0);
    T("sigaction_sig_65", 134, 65, 0, (long)page, 8, 0, 0);
    T("sigaction_size_bad", 134, 10, 0, (long)page, 4, 0, 0);
    T("sigprocmask_how_bad", 135, 99, (long)page, 0, 8, 0, 0);
    T("sigprocmask_size_bad", 135, 0, (long)page, 0, 16, 0, 0);
    // The edges behind the rows fixed on 2026-11-29, on a file of their own.
    long k = call(56, -100, (long)"/tmp/extreme-k", 0x242, 0644, 0, 0);
    T("k_write16", 64, k, (long)page, 16, 0, 0, 0);
    T("pread_1_at_max", 67, k, (long)page, 1, MAXI, 0, 0);
    T("pread_0_at_max", 67, k, (long)page, 0, MAXI, 0, 0);
    T("pread_16_to_max", 67, k, (long)page, 16, MAXI - 16, 0, 0);
    T("pwrite_16_to_max", 68, k, (long)page, 16, MAXI - 16, 0, 0);
    T("lseek_end_past_max", 62, k, MAXI, 2, 0, 0, 0);
    T("ftruncate_k_16", 46, k, 16, 0, 0, 0, 0);
    u64 lens[4] = {(u64)page, 1UL << 62, (u64)page, 1UL << 63};
    REWIND(k);
    T("readv_len_before_range", 65, k, (long)lens, 2, 0, 0, 0);
    long k2 = call(56, -100, (long)"/tmp/extreme-k2", 0x242, 0644, 0, 0);
    off = MAXI - 15;
    T("copy_range_out_capped", 285, k, 0, k2, (long)&off, 16, 0);
    off = MAXI;
    REWIND(k);
    T("copy_range_out_at_max", 285, k, 0, k2, (long)&off, 16, 0);
    off = -16;
    T("copy_range_off_wraps", 285, k, (long)&off, k2, 0, 16, 0);
    off = -17;
    T("copy_range_off_neg17", 285, k, (long)&off, k2, 0, 16, 0);
    REWIND(k);
    T("sendfile_count_2e63", 71, k2, k, 0, (long)(1UL << 63), 0, 0);
    call(62, k2, MAXI - 8, 0, 0, 0, 0);
    REWIND(k);
    T("sendfile_out_end_past_max", 71, k2, k, 0, 16, 0, 0);
    T("epoll_wait_buf_fault", 22, ep, (long)HUGE, 1, 0, 0, 0);
    T("epoll_wait_max_limit", 22, ep, (long)page, 0x7fffffff / 16, 0, 0, 0);
    T("epoll_wait_max_over", 22, ep, (long)page, 0x7fffffff / 16 + 1, 0, 0, 0);
    T("socket_flag_bit", 198, 2, 0x11, 0, 0, 0, 0);
    T("socket_bad_family_type", 198, 9999, 15, 0, 0, 0, 0);
    T("socketpair_bad_type", 199, 1, 9999, 0, (long)page, 0, 0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
