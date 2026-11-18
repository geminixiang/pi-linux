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
        let fs = HostFs::open_root(&prefix).unwrap();
        let mut sys = Syscalls::new().unwrap();
        let mut mm = Mm::new(32 * PAGE as usize).unwrap();
        let (a, _) = mm.mmap(0, PAGE, 3, 0x22).unwrap();
        mm.copy_out(a, b"/link\0").unwrap();
        let fd = ret(sys.call(&mut mm, &fs, OPENAT, [AT_FDCWD as u64, a, O_DIRECTORY.into(), 0, 0, 0]));
        assert!(fd >= 0);
        let fd = fd as u64;
        assert_eq!(ret(sys.call(&mut mm, &fs, GETDENTS64, [fd, 0, 1024, 0, 0, 0])), -i64::from(EFAULT));
        let n = ret(sys.call(&mut mm, &fs, GETDENTS64, [fd, a+256, 1024, 0, 0, 0]));
        assert!(n > 0);
        let mut dirents = vec![0; n as usize];
        mm.copy_in(a+256, &mut dirents).unwrap();
        assert!(dirents.windows(5).any(|name| name == b"file\0"));
        assert_eq!(ret(sys.call(&mut mm, &fs, GETDENTS64, [fd, a+256, 1024, 0, 0, 0])), 0);
        assert_eq!(ret(sys.call(&mut mm, &fs, CLOSE, [fd, 0, 0, 0, 0, 0])), 0);
        assert_eq!(ret(sys.call(&mut mm, &fs, CLOSE, [fd, 0, 0, 0, 0, 0])), -i64::from(EBADF));
        assert!(matches!(sys.call(&mut mm, &fs, u64::MAX, [u64::MAX; 6]), Outcome::Unsupported));
    });
    std::fs::remove_dir_all(&prefix).unwrap();
    if let Err(error) = result { std::panic::resume_unwind(error); }
}
