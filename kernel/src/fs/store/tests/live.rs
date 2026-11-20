use super::*;
use crate::{fs::{Fs, Node}, mm::{LiveFile, Mm, FLOOR, PAGE, READ}};
use std::{collections::BTreeSet, sync::Arc};

fn mapped(s: &StoreFs, ino: u64, mm: &mut Mm, len: u64) -> Arc<LiveFile> {
    let node = s.pinned_node(ino);
    let live = s.live_file(&node, mm.pool_frames()).unwrap();
    assert!(Arc::ptr_eq(&live, &s.live_file(&node, mm.pool_frames()).unwrap()));
    mm.mmap_live(FLOOR, len, READ, true, live.clone(), 0, false).unwrap();
    live
}

pub(in crate::fs) fn compare(fs: &dyn Fs, node: &Node, live: &LiveFile, shrank: bool) {
    let size = fs.getattr(node).unwrap().size as u64;
    let mut seen = BTreeSet::new();
    let tracked = live.inspect(|off, refs, bytes| {
        assert!(seen.insert(off));
        let mut read = [0; PAGE as usize];
        let n = fs.read_at(node, &mut read, off).unwrap();
        assert_eq!(n, size.saturating_sub(off).min(PAGE) as usize);
        assert_eq!(bytes, &read, "size={size}, offset={off}");
        if shrank && off >= size { assert!(refs > 1, "unmapped page past EOF"); }
    });
    assert_eq!(tracked, size);
}

pub(in crate::fs) fn exercise(fs: &mut dyn Fs, node: &Node, live: &LiveFile, mm: &mut Mm) {
    let mut seed = 17_u32;
    let mut next = || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 8) as u64 };
    fs.truncate(node, 7 * PAGE).unwrap();
    for _ in 0..280 {
        let old = fs.getattr(node).unwrap().size as u64;
        for i in 0..7 {
            let addr = FLOOR + i * PAGE;
            match next() % 3 {
                0 if i * PAGE < old => { mm.fault(addr, READ).unwrap(); },
                1 => { mm.madvise(addr, PAGE, 4).unwrap(); },
                _ => {},
            }
        }
        let shrank = if next() % 3 == 0 {
            let len = next() % (7 * PAGE);
            fs.truncate(node, len).unwrap();
            len < old
        } else {
            let off = next() % (6 * PAGE);
            let data = vec![(next() % 255 + 1) as u8; (next() % (2 * PAGE) + 1) as usize];
            assert_eq!(fs.write_at(node, &data, off).unwrap(), data.len());
            false
        };
        compare(fs, node, live, shrank);
    }
}

#[test]
fn store_resident_frames_follow_write_and_truncate_model() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let ino = s.create(ROOT, b"mapped", FILE | 0o600, vec![], 0).unwrap();
    let mut mm = Mm::new(64 * PAGE as usize).unwrap();
    let live = mapped(&s, ino, &mut mm, 8 * PAGE);
    let node = s.pinned_node(ino);
    exercise(&mut s, &node, &live, &mut mm);
}

#[test]
fn failed_journal_append_publishes_only_bytes_below_committed_eof() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let ino = s.create(ROOT, b"failure", FILE | 0o600, vec![], 0).unwrap();
    s.write_at(ino, b"original", 0).unwrap();
    let mut mm = Mm::new(64 * PAGE as usize).unwrap();
    let live = mapped(&s, ino, &mut mm, PAGE);
    mm.fault(FLOOR, READ).unwrap();
    s.disk.make_journal_read_only(); // the pwrite still succeeds, only journal write fails
    for (off, data, want) in [(0, &b"new"[..], b"newginal"), (5, &b"123456"[..], b"newgi123")] {
        assert_eq!(s.write_at(ino, data, off), Err(abi::EBADF));
        assert_eq!(s.stat(ino).unwrap().size, 8);
        assert_eq!(fs::metadata(s.object_path(ino)).unwrap().len(), 8);
        compare(&s, &s.pinned_node(ino), &live, false);
        let mut out = [0; 9];
        mm.copy_in(FLOOR, &mut out).unwrap();
        assert_eq!(&out[..8], want);
        assert_eq!(out[8], 0);
    }
}

#[test]
fn live_vma_pins_unlinked_inode_through_sync_and_first_fault() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let ino = s.create(ROOT, b"unlink", FILE | 0o600, vec![], 0).unwrap();
    s.write_at(ino, b"retained", PAGE).unwrap();
    let mut mm = Mm::new(64 * PAGE as usize).unwrap();
    drop(mapped(&s, ino, &mut mm, 2 * PAGE));
    mm.fault(FLOOR, READ).unwrap();
    let mut child = mm.fork().unwrap();
    s.unlink(ROOT, b"unlink", false).unwrap();
    s.sync().unwrap();
    assert_eq!(s.stat(ino).unwrap().nlink, 0);
    assert!(s.object_path(ino).exists());
    mm.munmap(FLOOR, 2 * PAGE).unwrap();
    s.snapshot().unwrap();
    assert!(s.object_path(ino).exists());
    let mut out = [0; 8];
    child.copy_in(FLOOR + PAGE, &mut out).unwrap();
    assert_eq!(&out, b"retained");
    drop(child);
    s.sync().unwrap();
    assert!(!s.object_path(ino).exists());
    assert!(s.stat(ino).is_err());
    assert!(!s.live.get_mut().contains_key(&ino));
    let next = s.create(ROOT, b"unlink", FILE | 0o600, vec![], 0).unwrap();
    assert!(next > ino);
}
