use super::{table::ROOT, *};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("pl-store-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self) -> (StoreFs, Recovery) { StoreFs::open(&self.0).unwrap() }
    fn journal(&self) -> PathBuf { self.0.join("meta/journal") }
}
impl Drop for Temp {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn add(s: &mut StoreFs, name: &[u8], data: &[u8]) -> u64 {
    let i = s.create(ROOT, name, FILE | 0o640, Vec::new(), 0).unwrap();
    assert_eq!(s.write_at(i, data, 0).unwrap(), data.len());
    i
}
fn body(s: &StoreFs, i: u64) -> Vec<u8> {
    let mut v = vec![0; s.stat(i).unwrap().size as usize];
    assert_eq!(s.read_at(i, &mut v, 0).unwrap(), v.len());
    v
}

fn copy_tree(src: &Path, dst: &Path) {
    for e in src.read_dir().unwrap() {
        let e = e.unwrap();
        let target = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            fs::create_dir(&target).unwrap();
            copy_tree(&e.path(), &target);
        } else { fs::copy(e.path(), target).unwrap(); }
    }
}

#[test]
fn every_rename_cut_recovers_a_complete_metadata_tree_and_synced_bytes() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let old = add(&mut s, b"dest", b"old version");
    let new = add(&mut s, b"temp", b"new version");
    s.sync().unwrap();
    let before = s.table.clone();
    let start = fs::metadata(tmp.journal()).unwrap().len();
    s.rename(ROOT, b"temp", ROOT, b"dest").unwrap();
    let mut after = s.table.clone();
    after.nodes.remove(&old);
    drop(s);
    let end = fs::metadata(tmp.journal()).unwrap().len();
    for cut in start..=end {
        let image = Temp::new();
        copy_tree(&tmp.0, &image.0);
        fs::OpenOptions::new().write(true).open(image.journal()).unwrap().set_len(cut).unwrap();
        let (s, report) = image.open();
        assert_eq!(fs::metadata(image.journal()).unwrap().len(), if cut < end { start } else { end });
        assert!(report.missing.is_empty() && report.torn.is_empty());
        if cut < end {
            assert_eq!(s.table, before, "cut={cut}");
            assert_eq!(body(&s, s.lookup(ROOT, b"dest").unwrap()), b"old version");
            assert_eq!(s.lookup(ROOT, b"temp"), Ok(new));
            assert_eq!(body(&s, new), b"new version");
        } else {
            assert_eq!(s.table, after);
            assert_eq!(body(&s, s.lookup(ROOT, b"dest").unwrap()), b"new version");
            assert_eq!(report.garbage, 1);
        }
    }
}

#[test]
fn replay_repairs_size_and_snapshot_watermark_covers_old_records() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    assert!(matches!(StoreFs::open(&tmp.0), Err(abi::EAGAIN)));
    let i = add(&mut s, b"file", b"abcdef");
    let obj = s.object_path(i);
    let stale = fs::read(tmp.journal()).unwrap();
    s.snapshot().unwrap();
    drop(s);

    // Snapshot rename landed, but the old journal and a damaged tail survived.
    fs::write(tmp.journal(), [stale, vec![0; 20]].concat()).unwrap();
    fs::write(&obj, b"abcdefEXTENSION NOT COMMITTED").unwrap();
    let (mut s, report) = tmp.open();
    assert_eq!(report.journal_tail, 20);
    assert!(report.torn.is_empty());
    assert_eq!(fs::read(&obj).unwrap(), b"abcdef");
    assert_eq!(fs::metadata(tmp.journal()).unwrap().len(), 0);
    s.truncate(i, 4).unwrap();
    drop(s);

    // An object shorter than its committed size is torn, not a metadata error.
    fs::write(&obj, b"ab").unwrap();
    let (mut s, report) = tmp.open();
    assert_eq!(report.torn, [i]);
    assert_eq!(body(&s, i), b"ab\0\0");
    s.truncate(i, 8).unwrap();
    s.maintain(true).unwrap();
    assert_eq!(body(&s, i), b"ab\0\0\0\0\0\0");
}

#[test]
fn metadata_persists_links_case_sensitive_names_and_ids() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let d = s.create(ROOT, b"dir", DIR | 0o755, vec![], 0).unwrap();
    let e = s.create(d, b"other", DIR | 0o700, vec![], 0).unwrap();
    let a = add(&mut s, b"A", b"one");
    let b = add(&mut s, b"a", b"two");
    let link = s.create(e, b"look\xff", LINK | 0o777, b"../../A".to_vec(), 0).unwrap();
    s.link(a, d, b"hard").unwrap();
    s.setattr(a, SetAttr { uid: Some(99), gid: Some(42), mode: Some(0o4750), mtime: Some((1,2)), ..SetAttr::default() }).unwrap();
    assert_eq!(s.rename(ROOT, b"dir", e, b"cycle"), Err(abi::EINVAL));
    assert_eq!(s.unlink(ROOT, b"dir", true), Err(abi::ENOTEMPTY));
    s.unlink(ROOT, b"a", false).unwrap();
    assert_eq!(body(&s, b), b"two");
    s.rename(d, b"other", ROOT, b"other").unwrap();
    s.snapshot().unwrap();
    drop(s);
    let (s, report) = tmp.open();
    let st = s.stat(a).unwrap();
    assert_eq!((st.uid, st.gid, st.nlink, st.mode, st.times[1]), (99, 42, 2, FILE | 0o4750, (1,2)));
    assert_eq!(s.lookup(d, b"hard"), Ok(a));
    assert_eq!(s.lookup(e, b".."), Ok(ROOT));
    assert_eq!(s.names(e).unwrap().collect::<Vec<_>>(), [(b"look\xff".as_slice(), link)]);
    assert_eq!(s.readlink(link).unwrap(), b"../../A");
    assert_eq!(s.stat(ROOT).unwrap().nlink, 4);
    assert_eq!(report.garbage, 1);
    assert_eq!(s.stat(b).err(), Some(abi::ENOENT));
}
