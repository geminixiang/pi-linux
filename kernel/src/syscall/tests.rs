use super::*;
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
    let sys = Syscalls { fds: Vec::new(), cwd: None, umask: 0o022, clear_child_tid: 0 };
    let fs = Vfs::open_root(std::path::Path::new(".")).unwrap();
    let mut mm = Mm::new(32 * PAGE as usize).unwrap();
    let (base, _) = mm.mmap(0, 16 * PAGE, 3, 0x22).unwrap();
    (sys, Files::default(), fs, mm, base)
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
fn full_pipe_short_writes_nonblock_and_sigpipe() {
    let (mut sys, mut files, mut fs, mut mm, a) = pipe_fixture();
    let mut call = |nr, args| sys.call(&mut files, &mut mm, &mut fs, nr, args);
    assert_eq!(ret(call(PIPE2, [a, O_NONBLOCK.into(), 0, 0, 0, 0])), 0);
    assert_eq!(ret(call(SENDFILE, [1, 0, 0, 4096, 0, 0])), -i64::from(EINVAL));
    assert_eq!(ret(call(SYS_READ, [0, a, 1, 0, 0, 0])), -i64::from(EAGAIN));
    assert_eq!(ret(call(SYS_WRITE, [1, a, 16*PAGE+1, 0, 0, 0])), 16*PAGE as i64);
    assert_eq!(ret(call(SYS_READ, [0, a, 1, 0, 0, 0])), 1);
    assert_eq!(ret(call(SYS_WRITE, [1, a, 2, 0, 0, 0])), -i64::from(EAGAIN));
    assert_eq!(ret(call(SYS_WRITE, [1, a, 1, 0, 0, 0])), 1);
    assert_eq!(ret(call(CLOSE, [0, 0, 0, 0, 0, 0])), 0);
    assert!(matches!(call(SYS_WRITE, [1, a, 1, 0, 0, 0]), Outcome::Sigpipe));
}
