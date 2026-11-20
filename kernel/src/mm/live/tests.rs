use super::*;
use crate::mm::{Mm, FLAGS, FLOOR, READ, WRITE, EXEC, FILE_BUS, FileReader, FileSource, errno};

fn file(size: u64, test: &str) -> File {
    let path = std::env::temp_dir().join(format!("pl-live-{}-{test}", std::process::id()));
    let file = File::options().read(true).write(true).create_new(true).open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    file.set_len(size).unwrap();
    file
}

fn live(mm: &Mm, size: u64, test: &str) -> Arc<LiveFile> {
    Arc::new(LiveFile::store(11, Arc::new(13), size, file(size, test), mm.pool_frames()))
}

#[test]
fn live_frame_identity_fork_split_remap_and_last_unmap() {
    let idle = Mm::new(32 * PAGE as usize).unwrap();
    let mut a = idle.empty_peer().unwrap();
    let mut b = idle.empty_peer().unwrap();
    let file = live(&a, 2 * PAGE, "identity");
    file.file.write_at(b"second", PAGE).unwrap();
    a.mmap_live(FLOOR, 2 * PAGE, READ, true, file.clone(), 0).unwrap();
    let x = FLOOR + PAGE;
    b.mmap_live(FLOOR, PAGE, READ, true, file, PAGE).unwrap();
    a.fault(x, READ).unwrap();
    b.fault(FLOOR, READ).unwrap();
    let pte = a.pt.get(x);
    assert_eq!(pte, b.pt.get(FLOOR));
    assert_eq!(pte & u64::from(READ | WRITE | EXEC), u64::from(READ));
    let mut child = a.fork().unwrap();
    assert_eq!(child.pt.get(x), pte);
    let refs = || idle.pt.pool.lock().unwrap().ref_count(pte);
    assert_eq!(refs(), 4);
    a.munmap(FLOOR, 2 * PAGE).unwrap();
    assert_eq!(refs(), 3);
    child.munmap(FLOOR, PAGE).unwrap(); // leaves a split VMA with a nonzero offset
    let y = FLOOR + 3 * PAGE;
    child.mremap(x, PAGE, PAGE, 3, y).unwrap();
    assert_eq!(child.pt.get(y), pte);
    child.madvise(y, PAGE, 4).unwrap();
    let mut out = [0; 6];
    child.copy_in(y, &mut out).unwrap();
    assert_eq!(&out, b"second");
    assert_eq!(child.pt.get(y), pte);
    drop(child);
    assert_eq!(refs(), 2);
    b.munmap(FLOOR, PAGE).unwrap();
    assert_eq!(refs(), 0);
    drop((a, b));
    assert_eq!(idle.pt.audit_idle(), Ok(1));
}

#[test]
fn reclaim_prefers_idle_live_then_snapshot_and_never_takes_mapped_frames() {
    let mut mm = Mm::new(6 * PAGE as usize).unwrap();
    let live = live(&mm, 2 * PAGE, "reclaim");
    mm.mmap_live(FLOOR, 2 * PAGE, READ, true, live.clone(), 0).unwrap();
    let snap = FileSource::new(FileReader::Store { file: file(PAGE, "reclaim-snapshot"), _inode: Arc::new(42) },
        crate::abi::Stat { ino: 42, size: PAGE as i64, ..Default::default() });
    let addr = FLOOR + 2 * PAGE;
    mm.mmap_file(addr, PAGE, READ, true, snap, 0).unwrap();
    for addr in [FLOOR, FLOOR + PAGE, addr] { mm.fault(addr, READ).unwrap(); }
    let mapped = mm.pt.get(FLOOR) & !FLAGS;
    mm.madvise(FLOOR + PAGE, 2 * PAGE, 4).unwrap();
    let mut pool = mm.pt.pool.lock().unwrap();
    assert_eq!((pool.live.len(), pool.snapshot_count()), (2, 1));
    let a = pool.alloc().unwrap();
    assert_eq!((pool.live.len(), pool.snapshot_count()), (1, 1));
    let b = pool.alloc().unwrap();
    assert_eq!((pool.live.len(), pool.snapshot_count()), (1, 0));
    assert_eq!(pool.live[&live.key(0)], mapped);
    assert_eq!(pool.alloc(), Err(errno::ENOMEM));
    pool.release(a);
    pool.release(b);
}

#[test]
fn first_fault_past_eof_is_bus_even_if_a_peer_retains_the_page() {
    let mut a = Mm::new(16 * PAGE as usize).unwrap();
    let mut b = a.empty_peer().unwrap();
    let file = live(&a, 2 * PAGE, "eof");
    a.mmap_live(FLOOR, 3 * PAGE, READ, true, file.clone(), 0).unwrap();
    b.mmap_live(FLOOR, 3 * PAGE, READ, true, file.clone(), 0).unwrap();
    assert_eq!(a.fault(FLOOR + 2 * PAGE, READ), Err(FILE_BUS));
    a.fault(FLOOR + PAGE, READ).unwrap();
    file.size.store(PAGE, Relaxed); // unchanged zero page models a retained truncated tail
    assert!(a.fault(FLOOR + PAGE, READ).is_ok());
    assert_eq!(b.fault(FLOOR + PAGE, READ), Err(FILE_BUS));
    assert_eq!(b.copy_in(FLOOR + PAGE, &mut [0]), Err(errno::EFAULT));
    assert_eq!(b.pt.get(FLOOR + PAGE), 0);
}
