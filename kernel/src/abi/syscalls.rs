//! The system calls the kernel names: one row each, with the number, the Linux name and the
//! facts that code outside the call's own handler acts on. The constants, `syscall_name` and
//! `has_fact` all come from this table, so a call is added in one place; the dispatchers
//! (`Syscalls::call` and the task loop's `Instance::syscall`) stay `match`es on the constants.

/// Facts about a call. Each is read where its comment says, through `has_fact`.
pub(crate) mod fact {
    /// Served by the task loop (`Instance::syscall` in task/process.rs): it needs the
    /// process table, signals or the task itself, and `Syscalls::call` does not know it.
    pub(crate) const TASK: u16 = 1 << 0;
    /// An audited handler: it validates every output before it commits guest bytes or
    /// consumes a result it cannot give back, so the task loop lets it copy out beside
    /// running siblings and repeats it under a stop if a page was not ready (task.rs).
    pub(crate) const COPY_OUT: u16 = 1 << 1;
    /// A wait under a temporary signal mask (task.rs): Linux never restarts it after a
    /// handler, so a signal ends it with EINTR.
    pub(crate) const MASKED_WAIT: u16 = 1 << 2;
    /// Parks on the task's own condition variable (task.rs, docs/kernel-lock.md §1): only a
    /// child, a signal, the deadline or a futex wake that names the task ends the wait.
    pub(crate) const NARROW_WAIT: u16 = 1 << 3;
    /// Parks on the one pipe it blocks on, when the attempt named one (task.rs).
    pub(crate) const PIPE_WAIT: u16 = 1 << 4;
    /// I/O on a descriptor that epoll's edge bookkeeping counts (`Files::touch`, in
    /// `Syscalls::call`).
    pub(crate) const EPOLL_TOUCH: u16 = 1 << 5;
    /// Can change what a poller waits for: after it succeeds the task loop refreshes epoll
    /// readiness and wakes the shared waiters (task/process.rs).
    pub(crate) const EPOLL_REFRESH: u16 = 1 << 6;
    /// Changes the credentials /proc shows (task/process.rs).
    pub(crate) const CREDENTIALS: u16 = 1 << 7;
}

/// One past the largest call number the table can hold.
const LIMIT: usize = 512;

macro_rules! syscalls {
    ($($nr:literal $NAME:ident $name:literal $([$($fact:ident)|+])?;)*) => {
        $(pub(crate) const $NAME: u64 = $nr;)*

        /// The Linux name of a call in the table, for `--strace` and the profile rows.
        pub(crate) fn syscall_name(nr: u64) -> &'static str {
            match nr {
                $($NAME => $name,)*
                _ => "unknown",
            }
        }

        const FACTS: [u16; LIMIT] = {
            let mut facts = [0; LIMIT];
            $(facts[$nr] = 0 $($(| fact::$fact)+)?;)*
            facts
        };

        /// Every row, in the order written, for the tests.
        #[cfg(test)]
        const ROWS: &[(u64, &str, &str)] = &[$(($nr, stringify!($NAME), $name),)*];
    };
}

/// Whether the table gives call `nr` the fact. One bounds check and one load: this runs on
/// every system call.
#[inline]
pub(crate) fn has_fact(nr: u64, fact: u16) -> bool {
    FACTS.get(nr as usize).is_some_and(|facts| facts & fact != 0)
}

syscalls! {
      5 SETXATTR "setxattr";
     16 FREMOVEXATTR "fremovexattr";
     17 GETCWD "getcwd" [COPY_OUT];
     19 EVENTFD2 "eventfd2";
     20 EPOLL_CREATE1 "epoll_create1";
     21 EPOLL_CTL "epoll_ctl" [EPOLL_REFRESH];
     22 EPOLL_PWAIT "epoll_pwait" [COPY_OUT];
     23 DUP "dup";
     24 DUP3 "dup3" [EPOLL_REFRESH];
     25 FCNTL "fcntl" [COPY_OUT | EPOLL_REFRESH];
     29 IOCTL "ioctl";
     32 FLOCK "flock";
     33 MKNODAT "mknodat";
     34 MKDIRAT "mkdirat";
     35 UNLINKAT "unlinkat";
     36 SYMLINKAT "symlinkat";
     37 LINKAT "linkat";
     38 RENAMEAT "renameat";
     43 STATFS "statfs" [COPY_OUT];
     44 FSTATFS "fstatfs" [COPY_OUT];
     45 TRUNCATE "truncate";
     46 FTRUNCATE "ftruncate";
     47 FALLOCATE "fallocate";
     48 FACCESSAT "faccessat";
     49 CHDIR "chdir";
     50 FCHDIR "fchdir";
     52 FCHMOD "fchmod";
     53 FCHMODAT "fchmodat";
     54 FCHOWNAT "fchownat";
     55 FCHOWN "fchown";
     56 OPENAT "openat";
     57 CLOSE "close" [EPOLL_REFRESH];
     59 PIPE2 "pipe2" [COPY_OUT];
     61 GETDENTS64 "getdents64" [COPY_OUT];
     62 LSEEK "lseek";
     63 SYS_READ "read" [COPY_OUT | PIPE_WAIT | EPOLL_TOUCH | EPOLL_REFRESH];
     64 SYS_WRITE "write" [PIPE_WAIT | EPOLL_TOUCH | EPOLL_REFRESH];
     65 READV "readv" [COPY_OUT | PIPE_WAIT | EPOLL_TOUCH | EPOLL_REFRESH];
     66 WRITEV "writev" [PIPE_WAIT | EPOLL_TOUCH | EPOLL_REFRESH];
     67 PREAD64 "pread64" [COPY_OUT | EPOLL_TOUCH];
     68 PWRITE64 "pwrite64" [EPOLL_TOUCH];
     71 SENDFILE "sendfile" [COPY_OUT | EPOLL_REFRESH];
     72 PSELECT6 "pselect6" [COPY_OUT | MASKED_WAIT];
     73 PPOLL "ppoll" [COPY_OUT | MASKED_WAIT];
     76 SPLICE "splice" [COPY_OUT | EPOLL_REFRESH];
     78 READLINKAT "readlinkat" [COPY_OUT];
     79 NEWFSTATAT "newfstatat" [COPY_OUT];
     80 FSTAT "fstat" [COPY_OUT];
     81 SYNC "sync";
     82 FSYNC "fsync";
     83 FDATASYNC "fdatasync";
     85 TIMERFD_CREATE "timerfd_create";
     86 TIMERFD_SETTIME "timerfd_settime" [COPY_OUT | EPOLL_REFRESH];
     87 TIMERFD_GETTIME "timerfd_gettime" [COPY_OUT];
     88 UTIMENSAT "utimensat";
     93 EXIT "exit" [TASK];
     94 EXIT_GROUP "exit_group";
     95 WAITID "waitid" [TASK | COPY_OUT];
     96 SET_TID_ADDRESS "set_tid_address" [TASK];
     98 FUTEX "futex" [TASK | NARROW_WAIT];
    101 NANOSLEEP "nanosleep" [NARROW_WAIT];
    102 GETITIMER "getitimer" [TASK | COPY_OUT];
    103 SETITIMER "setitimer" [TASK | COPY_OUT];
    112 CLOCK_SETTIME "clock_settime" [TASK];
    113 CLOCK_GETTIME "clock_gettime" [COPY_OUT];
    114 CLOCK_GETRES "clock_getres" [COPY_OUT];
    115 CLOCK_NANOSLEEP "clock_nanosleep" [NARROW_WAIT];
    120 SCHED_GETSCHEDULER "sched_getscheduler" [TASK];
    121 SCHED_GETPARAM "sched_getparam" [TASK | COPY_OUT];
    122 SCHED_SETAFFINITY "sched_setaffinity" [TASK];
    123 SCHED_GETAFFINITY "sched_getaffinity" [TASK | COPY_OUT];
    124 SCHED_YIELD "sched_yield";
    129 KILL "kill" [TASK];
    130 TKILL "tkill" [TASK];
    131 TGKILL "tgkill" [TASK];
    132 SIGALTSTACK "sigaltstack" [TASK | COPY_OUT];
    133 RT_SIGSUSPEND "rt_sigsuspend" [MASKED_WAIT];
    134 RT_SIGACTION "rt_sigaction" [TASK | COPY_OUT];
    135 RT_SIGPROCMASK "rt_sigprocmask" [TASK | COPY_OUT];
    137 RT_SIGTIMEDWAIT "rt_sigtimedwait" [TASK | MASKED_WAIT];
    139 RT_SIGRETURN "rt_sigreturn" [TASK];
    140 SETPRIORITY "setpriority" [TASK];
    141 GETPRIORITY "getpriority" [TASK];
    143 SETREGID "setregid" [CREDENTIALS];
    144 SETGID "setgid" [CREDENTIALS];
    145 SETREUID "setreuid" [CREDENTIALS];
    146 SETUID "setuid" [CREDENTIALS];
    147 SETRESUID "setresuid" [CREDENTIALS];
    148 GETRESUID "getresuid" [COPY_OUT];
    149 SETRESGID "setresgid" [CREDENTIALS];
    150 GETRESGID "getresgid" [COPY_OUT];
    153 TIMES "times" [TASK];
    154 SETPGID "setpgid" [TASK];
    155 GETPGID "getpgid" [TASK];
    156 GETSID "getsid" [TASK];
    157 SETSID "setsid" [TASK];
    158 GETGROUPS "getgroups" [COPY_OUT];
    159 SETGROUPS "setgroups" [CREDENTIALS];
    160 UNAME "uname" [COPY_OUT];
    163 GETRLIMIT "getrlimit" [TASK | COPY_OUT];
    164 SETRLIMIT "setrlimit" [TASK];
    165 GETRUSAGE "getrusage" [TASK];
    166 UMASK "umask";
    167 PRCTL "prctl" [TASK | COPY_OUT];
    169 GETTIMEOFDAY "gettimeofday" [COPY_OUT];
    172 GETPID "getpid" [TASK];
    173 GETPPID "getppid" [TASK];
    174 GETUID "getuid";
    175 GETEUID "geteuid";
    176 GETGID "getgid";
    177 GETEGID "getegid";
    178 GETTID "gettid" [TASK];
    179 SYSINFO "sysinfo" [TASK | COPY_OUT];
    198 SOCKET "socket";
    199 SOCKETPAIR "socketpair" [COPY_OUT];
    200 BIND "bind";
    201 LISTEN "listen";
    202 ACCEPT "accept" [COPY_OUT | EPOLL_TOUCH | EPOLL_REFRESH];
    203 CONNECT "connect" [EPOLL_REFRESH];
    204 GETSOCKNAME "getsockname" [COPY_OUT];
    205 GETPEERNAME "getpeername" [COPY_OUT];
    206 SENDTO "sendto" [EPOLL_TOUCH | EPOLL_REFRESH];
    207 RECVFROM "recvfrom" [COPY_OUT | EPOLL_TOUCH | EPOLL_REFRESH];
    208 SETSOCKOPT "setsockopt";
    209 GETSOCKOPT "getsockopt" [COPY_OUT];
    210 SHUTDOWN "shutdown" [EPOLL_REFRESH];
    211 SENDMSG "sendmsg" [EPOLL_TOUCH | EPOLL_REFRESH];
    212 RECVMSG "recvmsg" [COPY_OUT | EPOLL_TOUCH | EPOLL_REFRESH];
    214 BRK "brk";
    215 MUNMAP "munmap";
    216 MREMAP "mremap";
    220 CLONE "clone" [TASK];
    221 EXECVE "execve" [TASK];
    222 MMAP "mmap";
    226 MPROTECT "mprotect";
    227 MSYNC "msync";
    233 MADVISE "madvise";
    242 ACCEPT4 "accept4" [COPY_OUT | EPOLL_TOUCH | EPOLL_REFRESH];
    260 WAIT4 "wait4" [TASK | COPY_OUT | NARROW_WAIT];
    261 PRLIMIT64 "prlimit64" [TASK | COPY_OUT];
    276 RENAMEAT2 "renameat2";
    278 GETRANDOM "getrandom" [COPY_OUT];
    279 MEMFD_CREATE "memfd_create";
    283 MEMBARRIER "membarrier" [TASK];
    285 COPY_FILE_RANGE "copy_file_range" [COPY_OUT | EPOLL_REFRESH];
    291 STATX "statx" [COPY_OUT];
    434 PIDFD_OPEN "pidfd_open" [TASK];
    439 FACCESSAT2 "faccessat2";
    441 EPOLL_PWAIT2 "epoll_pwait2" [COPY_OUT];
    452 FCHMODAT2 "fchmodat2";
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syscall::{Files, Outcome, Syscalls};

    #[test]
    fn rows_ascend_and_names_follow_the_constants() {
        for pair in ROWS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{} is out of order", pair[1].1);
        }
        for &(nr, constant, name) in ROWS {
            assert_eq!(constant.to_lowercase().trim_start_matches("sys_"), name);
            assert_eq!(syscall_name(nr), name);
        }
        assert_eq!(syscall_name(0), "unknown");
        assert!(!has_fact(LIMIT as u64, u16::MAX) && !has_fact(u64::MAX, u16::MAX));
    }

    /// Every row reaches a handler in exactly one of the two dispatchers. A row marked TASK
    /// is unknown to `Syscalls::call`; every other row is served there, down to its
    /// second-level handler: a number the outer `match` names and the inner one does not
    /// would panic here, with all-zero arguments, and not in a guest.
    #[test]
    fn each_row_has_one_dispatcher() {
        for &(nr, constant, _) in ROWS {
            let unsupported = std::panic::catch_unwind(|| {
                let mut files = Files::default();
                let mut sys = Syscalls::with_stdio(&mut files, [-1; 3], true).unwrap();
                let mut mm = crate::mm::Mm::new(64 * crate::mm::PAGE as usize).unwrap();
                let mut fs = crate::fs::Vfs::open_root(std::path::Path::new(".")).unwrap();
                matches!(sys.call(&mut files, &mut mm, &mut fs, nr, [0; 6]), Outcome::Unsupported)
            });
            let unsupported = unsupported.unwrap_or_else(|_| panic!("{constant}: its handler panicked"));
            assert_eq!(unsupported, has_fact(nr, fact::TASK), "{constant}: TASK in the table and Syscalls::call disagree");
        }
    }
}
