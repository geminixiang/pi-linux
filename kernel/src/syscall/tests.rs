use super::*;

#[test]
fn nofile_preserves_open_descriptors_above_a_lowered_limit() {
    let (mut sys, mut files) = Syscalls::new().unwrap();
    let mut mm = Mm::new((64 * PAGE) as usize).unwrap();
    let (ptr, _) = mm.mmap(0, PAGE, 3, 0x22).unwrap();
    let [read, write] = files.new_pipe(0);
    sys.set(10, read);
    sys.set(11, write);
    let wire = [4u64.to_le_bytes(), 8u64.to_le_bytes()].concat();
    mm.copy_out(ptr, &wire).unwrap();
    sys.limits.update(&mut mm, rlimit::NOFILE as u64, ptr, ptr + 16).unwrap();
    let mut old = [0; 16];
    mm.copy_in(ptr + 16, &mut old).unwrap();
    assert_eq!(old, [1024u64.to_le_bytes(), 524_288u64.to_le_bytes()].concat().as_slice());
    assert!(sys.fd(10).is_ok());
    assert_eq!(sys.dup3(&mut files, 10, 4, 0), Err(EBADF));
    assert_eq!(sys.fcntl(&mut files, 10, 0, 4), Err(EINVAL));
    while sys.dup(&mut files, 10, 0, false).is_ok() {}
    assert_eq!(sys.dup(&mut files, 10, 0, false), Err(EMFILE));
    assert_eq!(sys.fork(&mut files).limits.soft(rlimit::NOFILE), 4);
}

use std::os::unix::fs::symlink;

fn ret(out: Outcome) -> i64 {
    match out { Outcome::Return(v, _) => v, _ => panic!("expected a return value") }
}

#[test]
fn directory_syscalls_resolve_guest_symlinks_and_retry_bad_buffers() {
    let prefix = std::env::temp_dir().join(format!("pilinux-t3-{}", std::process::id()));
    std::fs::create_dir(&prefix).unwrap();
    let result = std::panic::catch_unwind(|| {
        std::fs::create_dir(prefix.join("target")).unwrap();
        std::fs::write(prefix.join("target/file"), b"text").unwrap();
        symlink("/target", prefix.join("link")).unwrap();
        let mut fs = Vfs::open_root(&prefix).unwrap();
        let (mut sys, mut files) = Syscalls::new().unwrap();
        let mut mm = Mm::new(32 * PAGE as usize).unwrap();
        let (a, _) = mm.mmap(0, PAGE, 3, 0x22).unwrap();
        mm.copy_out(a, b"/link\0").unwrap();
        let mut call = |mm: &mut Mm, nr, args| sys.call(&mut files, mm, &mut fs, nr, args);
        let fd = ret(call(&mut mm, OPENAT, [AT_FDCWD as u64, a, O_DIRECTORY.into(), 0, 0, 0]));
        assert!(fd >= 0);
        let fd = fd as u64;
        assert_eq!(ret(call(&mut mm, GETDENTS64, [fd, 0, 1024, 0, 0, 0])), -i64::from(EFAULT));
        let n = ret(call(&mut mm, GETDENTS64, [fd, a+256, 1024, 0, 0, 0]));
        assert!(n > 0);
        let mut dirents = vec![0; n as usize];
        mm.copy_in(a+256, &mut dirents).unwrap();
        assert!(dirents.windows(5).any(|name| name == b"file\0"));
        assert_eq!(ret(call(&mut mm, GETDENTS64, [fd, a+256, 1024, 0, 0, 0])), 0);
        assert_eq!(ret(call(&mut mm, CLOSE, [fd, 0, 0, 0, 0, 0])), 0);
        assert_eq!(ret(call(&mut mm, CLOSE, [fd, 0, 0, 0, 0, 0])), -i64::from(EBADF));
        assert!(matches!(call(&mut mm, u64::MAX, [u64::MAX; 6]), Outcome::Unsupported));
    });
    std::fs::remove_dir_all(&prefix).unwrap();
    if let Err(error) = result { std::panic::resume_unwind(error); }
}

fn pipe_fixture() -> (Syscalls, Files, Vfs, Mm, u64) {
    let sys = Syscalls { fds: Vec::new(), cwd: None, pid: 0, exe: Vec::new(), deadline: None, fifo_wait: None, limits: rlimit::Limits::default(), umask: 0o022, creds: Credentials::default() };
    let fs = Vfs::open_root(std::path::Path::new(".")).unwrap();
    let mut mm = Mm::new(32 * PAGE as usize).unwrap();
    let (base, _) = mm.mmap(0, 16 * PAGE, 3, 0x22).unwrap();
    (sys, Files::default(), fs, mm, base)
}

#[cfg(feature = "xlat")]
#[test]
fn deferred_multi_output_leaves_the_first_destination_untouched() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    mm.copy_out(a, &[0xff; 4]).unwrap();
    mm.set_try_copy_out(true);
    let args = [a, a + PAGE, a + 8, 0, 0, 0];
    assert_eq!(ret(sys.call(&mut files, &mut mm, &mut fs, GETRESUID, args)), -i64::from(crate::mm::RETRY_COPY_OUT));
    let mut first = [0; 4];
    mm.copy_in(a, &mut first).unwrap();
    assert_eq!(first, [0xff; 4]);
    mm.set_try_copy_out(false);
    assert_eq!(ret(sys.call(&mut files, &mut mm, &mut fs, GETRESUID, args)), 0);
    mm.copy_in(a, &mut first).unwrap();
    assert_eq!(first, [0; 4]);
}

#[test]
fn epoll_rechecks_an_idle_inet_watch_without_a_guest_notification() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    let mut event = [0; 16];
    event[..4].copy_from_slice(&0x80000001u32.to_le_bytes()); // EPOLLIN | EPOLLET
    mm.copy_out(a, &event).unwrap();
    let ep = {
        let mut call = |nr, args| sys.call(&mut files, &mut mm, &mut fs, nr, args);
        let inet = ret(call(SOCKET, [2, 2, 0, 0, 0, 0])) as u64;
        let ep = ret(call(EPOLL_CREATE1, [0; 6])) as u64;
        assert_eq!(ret(call(EPOLL_CTL, [ep, 1, inet, a, 0, 0])), 0);
        assert!(matches!(call(EPOLL_PWAIT, [ep, a + 16, 1, u64::MAX, 0, 0]), Outcome::Until(_)));
        assert_eq!(ret(call(EPOLL_CTL, [ep, 2, inet, 0, 0, 0])), 0);
        assert_eq!(ret(call(PIPE2, [a + 16, 0, 0, 0, 0, 0])), 0);
        ep
    };
    let mut pipe = [0; 4];
    mm.copy_in(a + 16, &mut pipe).unwrap();
    let read = u32::from_le_bytes(pipe) as u64;
    assert_eq!(ret(sys.call(&mut files, &mut mm, &mut fs, EPOLL_CTL, [ep, 1, read, a, 0, 0])), 0);
    assert!(matches!(sys.call(&mut files, &mut mm, &mut fs, EPOLL_PWAIT, [ep, a + 16, 1, u64::MAX, 0, 0]), Outcome::Block));
}

#[test]
fn pipe_ioctls_update_descriptor_and_open_description_flags() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    mm.copy_out(a+8, &1_i32.to_le_bytes()).unwrap();
    let mut call = |nr, args| ret(sys.call(&mut files, &mut mm, &mut fs, nr, args));
    assert_eq!(call(PIPE2, [a, O_CLOEXEC.into(), 0, 0, 0, 0]), 0);
    assert_eq!(call(IOCTL, [0, FIONCLEX.into(), 0, 0, 0, 0]), 0);
    assert_eq!(call(FCNTL, [0, F_GETFD.into(), 0, 0, 0, 0]), 0);
    assert_eq!(call(IOCTL, [0, FIOCLEX.into(), 0, 0, 0, 0]), 0);
    assert_eq!(call(FCNTL, [0, F_GETFD.into(), 0, 0, 0, 0]), FD_CLOEXEC.into());
    assert_eq!(call(DUP, [0; 6]), 2);
    assert_eq!(call(IOCTL, [0, FIONBIO.into(), 0, 0, 0, 0]), -i64::from(EFAULT));
    assert_eq!(call(IOCTL, [0, FIONBIO.into(), a+8, 0, 0, 0]), 0);
    assert_eq!(call(FCNTL, [2, F_GETFL.into(), 0, 0, 0, 0]), O_NONBLOCK.into());
}

#[test]
fn credentials_are_inherited_on_fork_without_changing_the_parent() {
    let (mut parent, mut files, mut fs, mut mm, a) = pipe_fixture();
    let call = |p: &mut Syscalls, f: &mut Files, m: &mut Mm, v: &mut Vfs, nr, args| ret(p.call(f, m, v, nr, args));
    let mut child = parent.fork(&mut files);
    let (f, m, v) = (&mut files, &mut mm, &mut fs);
    m.copy_out(a, &123u32.to_le_bytes()).unwrap();
    assert_eq!(call(&mut child, f, m, v, SETGROUPS, [1, a, 0, 0, 0, 0]), 0);
    assert_eq!(call(&mut child, f, m, v, SETUID, [42, 0, 0, 0, 0, 0]), 0);
    assert_eq!(call(&mut child, f, m, v, SETUID, [0; 6]), -i64::from(EPERM));
    assert_eq!(call(&mut child, f, m, v, GETRESUID, [a+4, a+8, a+12, 0, 0, 0]), 0);
    let (mut vuid, mut group) = ([0u8; 4], [0u8; 4]);
    m.copy_in(a+12, &mut vuid).unwrap();
    assert_eq!(u32::from_le_bytes(vuid), 42);
    let mut grandchild = child.fork(f);
    assert_eq!(call(&mut grandchild, f, m, v, GETGROUPS, [1, a+16, 0, 0, 0, 0]), 1);
    m.copy_in(a+16, &mut group).unwrap();
    assert_eq!(u32::from_le_bytes(group), 123);
    assert_eq!(call(&mut parent, f, m, v, GETUID, [0; 6]), 0);
    assert_eq!(call(&mut parent, f, m, v, GETGROUPS, [0; 6]), 0);
}

#[test]
fn clock_getres_accepts_null_and_validates_the_clock() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    let mut call = |args| ret(sys.call(&mut files, &mut mm, &mut fs, CLOCK_GETRES, args));
    assert_eq!(call([1, 0, 0, 0, 0, 0]), 0);
    assert_eq!(call([u64::MAX, 0, 0, 0, 0, 0]), -i64::from(EINVAL));
    assert_eq!(call([1, a, 0, 0, 0, 0]), 0);
    let mut res = [0; 16];
    mm.copy_in(a, &mut res).unwrap();
    assert_ne!(res, [0; 16]);
}

#[test]
fn pipe_retries_share_open_descriptions_and_preserve_unread_bytes() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    let mut call = |s: &mut Syscalls, files: &mut Files, nr, args| s.call(files, &mut mm, &mut fs, nr, args);
    assert_eq!(ret(call(&mut sys, &mut files, PIPE2, [0; 6])), -i64::from(EFAULT));
    assert_eq!(ret(call(&mut sys, &mut files, PIPE2, [a, O_CLOEXEC.into(), 0, 0, 0, 0])), 0);
    let mut child = sys.fork(&mut files);
    assert_eq!(ret(call(&mut child, &mut files, DUP3, [1, 5, 0, 0, 0, 0])), 5);
    assert_eq!(ret(call(&mut child, &mut files, FCNTL, [5, F_GETFD.into(), 0, 0, 0, 0])), 0);
    child.close_on_exec(&mut files);
    assert_eq!(ret(call(&mut child, &mut files, CLOSE, [1, 0, 0, 0, 0, 0])), -i64::from(EBADF));
    assert_eq!(ret(call(&mut sys, &mut files, CLOSE, [1, 0, 0, 0, 0, 0])), 0);
    assert!(matches!(call(&mut sys, &mut files, SYS_READ, [0, a+8, 8, 0, 0, 0]), Outcome::Block));
    assert_eq!(ret(call(&mut child, &mut files, SYS_WRITE, [5, a, 8, 0, 0, 0])), 8);
    assert_eq!(ret(call(&mut sys, &mut files, SYS_READ, [0, 0, 8, 0, 0, 0])), -i64::from(EFAULT));
    assert_eq!(ret(call(&mut sys, &mut files, SYS_READ, [0, a+8, 8, 0, 0, 0])), 8);
    child.close_all(&mut files);
    assert_eq!(ret(call(&mut sys, &mut files, SYS_READ, [0, a+8, 8, 0, 0, 0])), 0);
    let mut returned = [0; 8];
    mm.copy_in(a+8, &mut returned).unwrap();
    assert_eq!(returned, [0, 0, 0, 0, 1, 0, 0, 0]);
}

#[test]
fn splice_does_not_consume_input_on_eagain() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    mm.copy_out(a+8, b"abc").unwrap();
    let mut call = |nr, args| ret(sys.call(&mut files, &mut mm, &mut fs, nr, args));
    assert_eq!(call(PIPE2, [a, 0, 0, 0, 0, 0]), 0);
    assert_eq!(call(PIPE2, [a, 0, 0, 0, 0, 0]), 0);
    assert_eq!(call(FCNTL, [2, F_SETPIPE_SZ.into(), 1, 0, 0, 0]), PAGE as i64);
    assert_eq!(call(SYS_WRITE, [3, a, PAGE, 0, 0, 0]), PAGE as i64);
    assert_eq!(call(SYS_WRITE, [1, a+8, 3, 0, 0, 0]), 3);
    assert_eq!(call(SPLICE, [0, 0, 3, 0, 3, 2]), -i64::from(EAGAIN));
    assert_eq!(call(SPLICE, [0, a, 3, 0, 3, 0]), -i64::from(ESPIPE));
    assert_eq!(call(SYS_READ, [2, a+PAGE, PAGE, 0, 0, 0]), PAGE as i64);
    assert_eq!(call(SPLICE, [0, 0, 3, 0, 3, 0]), 3);
    assert_eq!(call(SYS_READ, [2, a+16, 3, 0, 0, 0]), 3);
    let mut bytes = [0u8; 3];
    mm.copy_in(a+16, &mut bytes).unwrap();
    assert_eq!(&bytes, b"abc");
}

#[test]
fn zero_device_fills_a_megabyte_guest_read() {
    let dir = std::env::temp_dir().join(format!("pl-zero-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let (mut root, _) = Vfs::open_store(&dir).unwrap();
    let mut mm = Mm::new(4 << 20).unwrap();
    root.attach_system(&mm, 4 << 20).unwrap();
    let len = 1 << 20;
    let (a, _) = mm.mmap(0, len + PAGE, 3, 0x22).unwrap();
    mm.copy_out(a, b"/dev/zero\0").unwrap();
    mm.copy_out(a + PAGE + len - 1, b"x").unwrap();
    let (mut sys, mut files) = Syscalls::new().unwrap();
    let fd = ret(sys.call(&mut files, &mut mm, &mut root, OPENAT, [AT_FDCWD as u64, a, 0, 0, 0, 0]));
    assert!(fd >= 0);
    let n = ret(sys.call(&mut files, &mut mm, &mut root, SYS_READ, [fd as u64, a + PAGE, len, 0, 0, 0]));
    let mut last = [0xff];
    mm.copy_in(a + PAGE + len - 1, &mut last).unwrap();
    drop(root);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!((n, last), (len as i64, [0]));
}

#[test]
fn locks_follow_open_descriptions_and_per_process_inode_ownership() {
    let path = std::env::temp_dir().join(format!("pl-locks-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let (mut parent, mut files, _, mut mm, a) = pipe_fixture();
    let (mut fs, _) = Vfs::open_store(&path).unwrap();
    parent.pid = 1;
    let mut child = parent.fork(&mut files);
    child.pid = 2;
    mm.copy_out(a, b"/test\0").unwrap();
    let run = |p: &mut Syscalls, m: &mut Mm, files: &mut Files, fs: &mut Vfs, nr, args| ret(p.call(files, m, fs, nr, args));
    let open = [AT_FDCWD as u64, a, u64::from(O_CREAT | 2), 0o600, 0, 0];
    let p = run(&mut parent, &mut mm, &mut files, &mut fs, OPENAT, open) as u64;
    let c = run(&mut child, &mut mm, &mut files, &mut fs, OPENAT, open) as u64;
    let dup = run(&mut parent, &mut mm, &mut files, &mut fs, DUP, [p,0,0,0,0,0]) as u64;
    assert_eq!(run(&mut parent, &mut mm, &mut files, &mut fs, FLOCK, [p,2,0,0,0,0]), 0);
    assert_eq!(run(&mut parent, &mut mm, &mut files, &mut fs, CLOSE, [p,0,0,0,0,0]), 0);
    assert_eq!(run(&mut child, &mut mm, &mut files, &mut fs, FLOCK, [c,5,0,0,0,0]), -i64::from(EAGAIN));
    assert!(matches!(child.call(&mut files, &mut mm, &mut fs, FLOCK, [c,1,0,0,0,0]), Outcome::Block));
    let at = a + 128;
    let mut lock = [0; 32];
    lock[..2].copy_from_slice(&1i16.to_le_bytes());
    mm.copy_out(at, &lock).unwrap();
    assert_eq!(run(&mut parent, &mut mm, &mut files, &mut fs, FCNTL, [dup,6,at,0,0,0]), 0);
    assert_eq!(run(&mut child, &mut mm, &mut files, &mut fs, FCNTL, [c,5,at,0,0,0]), 0);
    mm.copy_in(at, &mut lock).unwrap();
    assert_eq!(&lock[24..28], &1u32.to_le_bytes());
    let spare = run(&mut parent, &mut mm, &mut files, &mut fs, OPENAT, open) as u64;
    assert_eq!(run(&mut parent, &mut mm, &mut files, &mut fs, CLOSE, [spare,0,0,0,0,0]), 0);
    assert_eq!(run(&mut child, &mut mm, &mut files, &mut fs, FCNTL, [c,6,at,0,0,0]), 0);
    assert_eq!(run(&mut child, &mut mm, &mut files, &mut fs, FLOCK, [c,5,0,0,0,0]), -i64::from(EAGAIN));
    parent.close_all(&mut files);
    assert_eq!(run(&mut child, &mut mm, &mut files, &mut fs, FLOCK, [c,5,0,0,0,0]), 0);
    drop(fs);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn full_pipe_short_writes_nonblock_and_sigpipe() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    let mut call = |nr, args| sys.call(&mut files, &mut mm, &mut fs, nr, args);
    assert_eq!(ret(call(PIPE2, [a, O_NONBLOCK.into(), 0, 0, 0, 0])), 0);
    assert_eq!(ret(call(SENDFILE, [1, 0, 0, 4096, 0, 0])), -i64::from(EINVAL));
    assert_eq!(ret(call(SYS_READ, [0, a, 1, 0, 0, 0])), -i64::from(EAGAIN));
    assert_eq!(ret(call(SYS_WRITE, [1, a, 16*PAGE+1, 0, 0, 0])), 16*PAGE as i64);
    assert_eq!(ret(call(FCNTL, [0, F_SETPIPE_SZ.into(), PAGE, 0, 0, 0])), -i64::from(EBUSY));
    assert_eq!(ret(call(FCNTL, [1, F_GETPIPE_SZ.into(), 0, 0, 0, 0])), 16*PAGE as i64);
    assert_eq!(ret(call(SYS_READ, [0, a, 1, 0, 0, 0])), 1);
    assert_eq!(ret(call(SYS_WRITE, [1, a, 2, 0, 0, 0])), -i64::from(EAGAIN));
    assert_eq!(ret(call(SYS_WRITE, [1, a, 1, 0, 0, 0])), 1);
    assert_eq!(ret(call(CLOSE, [0, 0, 0, 0, 0, 0])), 0);
    assert!(matches!(call(SYS_WRITE, [1, a, 1, 0, 0, 0]), Outcome::Sigpipe));
}
