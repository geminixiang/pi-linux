use super::*;
use crate::{fs::Vfs, mm::{Mm, PAGE, READ}};

fn create(vfs: &mut Vfs, path: &[u8], bytes: &[u8]) -> (crate::fs::OpenNode, u64) {
    let file = vfs.open(None, path, abi::O_CREAT | 2, 0o640).unwrap();
    assert_eq!(file.write_at(vfs, bytes, 0).unwrap().0, bytes.len());
    let ino = file.stat(vfs).unwrap().ino;
    (file, ino)
}

fn object(tmp: &Temp, ino: u64) -> PathBuf { tmp.0.join(format!("obj/{:02x}/{ino:016x}", ino & 255)) }

#[test]
fn unlinked_open_file_reaps_only_after_last_description() {
    let tmp = Temp::new();
    let (mut vfs, _) = Vfs::open_store(&tmp.0).unwrap();
    let (file, ino) = create(&mut vfs, b"/file", b"retained");
    let second = vfs.open(None, b"/file", abi::O_RDONLY, 0).unwrap();
    vfs.remove(None, b"/file", None).unwrap();
    assert!(matches!(vfs.stat(None, b"/file", true), Err(abi::ENOENT)));
    assert!(object(&tmp, ino).exists()); // Unlink alone has not made removal durable.
    vfs.sync().unwrap();
    let mut got = [0; 8];
    assert_eq!(file.stat(&vfs).unwrap().nlink, 0);
    assert_eq!(file.read_at(&vfs, &mut got, 0).unwrap(), got.len());
    assert_eq!(&got, b"retained");
    drop(file);
    vfs.maintain(true).unwrap();
    assert!(object(&tmp, ino).exists());
    drop(second);
    vfs.maintain(true).unwrap();
    assert!(!object(&tmp, ino).exists());
    assert!(crate::fsck(&tmp.0).is_err()); // The active instance was not reopened.
}

#[test]
fn unlinked_mapping_keeps_backing_for_first_fault_and_cow_fork() {
    let tmp = Temp::new();
    let (mut vfs, _) = Vfs::open_store(&tmp.0).unwrap();
    let (file, ino) = create(&mut vfs, b"/file", b"fault me");
    let mut mm = Mm::new(64 * PAGE as usize).unwrap();
    let addr = 0x20_0000;
    mm.mmap_file(addr, PAGE, READ, true, file.map_file(&vfs).unwrap(), 0).unwrap();
    drop(file);
    vfs.remove(None, b"/file", None).unwrap();
    vfs.sync().unwrap();
    assert!(object(&tmp, ino).exists());
    let mut child = mm.fork().unwrap();
    mm.munmap(addr, PAGE).unwrap();
    vfs.maintain(true).unwrap();
    assert!(object(&tmp, ino).exists());
    let mut got = [0; 8];
    child.copy_in(addr, &mut got).unwrap();
    assert_eq!(&got, b"fault me");
    child.munmap(addr, PAGE).unwrap();
    vfs.maintain(true).unwrap();
    assert!(!object(&tmp, ino).exists());
}

#[test]
fn rename_over_reaps_only_the_detached_object_and_truncate_keeps_inode() {
    let tmp = Temp::new();
    let (mut vfs, _) = Vfs::open_store(&tmp.0).unwrap();
    let (old, detached) = create(&mut vfs, b"/dest", b"old");
    let (new, kept) = create(&mut vfs, b"/src", b"new");
    vfs.rename(None, b"/src", None, b"/dest").unwrap();
    vfs.sync().unwrap();
    assert!(object(&tmp, detached).exists());
    drop(old);
    vfs.maintain(true).unwrap();
    assert!(!object(&tmp, detached).exists());
    new.truncate(&mut vfs, 0).unwrap();
    vfs.sync().unwrap();
    assert_eq!(vfs.stat(None, b"/dest", true).unwrap().ino, kept);
    assert_eq!(fs::metadata(object(&tmp, kept)).unwrap().len(), 0);
}

#[test]
fn recovery_retries_deletion_after_crash_before_checkpoint() {
    let tmp = Temp::new();
    let (mut vfs, _) = Vfs::open_store(&tmp.0).unwrap();
    let (file, ino) = create(&mut vfs, b"/file", b"retained until sync");
    drop(file);
    vfs.remove(None, b"/file", None).unwrap();
    vfs.sync().unwrap();
    assert!(!object(&tmp, ino).exists());
    drop(vfs); // Don't publish a clean checkpoint that forgets the marker.
    let (s, report) = tmp.open();
    assert_eq!(s.lookup(ROOT, b"file"), Err(abi::ENOENT));
    assert!(s.table.orphans().is_empty());
    assert_eq!(report.garbage, 0);
    assert!(report.missing.is_empty() && report.torn.is_empty());
}

#[test]
fn durable_orphan_parent_kill() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let tmp = Temp::new();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fs::store::tests::orphans::durable_orphan_child", "--nocapture"])
        .env("PL_ORPHAN_KILL_TEST_DIR", &tmp.0).stdout(Stdio::piped()).spawn().unwrap();
    let mut stream = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    let ino = loop {
        let n = stream.read_line(&mut line).unwrap();
        if let Some(pos) = line.find("orphan-ready=") { break line[pos + 13..].trim().parse::<u64>().unwrap(); }
        assert!(n != 0, "orphan child exited before publishing a durable unlink");
        line.clear();
    };
    assert!(object(&tmp, ino).exists());
    child.kill().unwrap();
    let status = child.wait().unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    let (s, report) = tmp.open();
    assert_eq!(s.lookup(ROOT, b"file"), Err(abi::ENOENT));
    assert_eq!(report.garbage, 1);
    assert!(report.missing.is_empty() && report.torn.is_empty());
    assert!(!object(&tmp, ino).exists());
}

#[test]
fn durable_orphan_child() {
    let Some(path) = std::env::var_os("PL_ORPHAN_KILL_TEST_DIR") else { return; };
    let (mut vfs, _) = Vfs::open_store(Path::new(&path)).unwrap();
    let (file, ino) = create(&mut vfs, b"/file", b"until killed");
    vfs.remove(None, b"/file", None).unwrap();
    vfs.sync().unwrap();
    println!("orphan-ready={ino}");
    std::thread::park_timeout(std::time::Duration::from_secs(30));
    drop(file);
}
