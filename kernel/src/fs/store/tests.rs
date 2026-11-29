use super::{table::ROOT, *};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

mod orphans;
pub(in crate::fs) mod live;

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

#[test]
fn cached_readers_follow_writes_truncation_and_removal() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let a = add(&mut s, b"a", b"first");
    assert_eq!(body(&s, a), b"first");
    assert_eq!(s.readers.borrow().cached(), [a]);
    s.write_at(a, b"second", 0).unwrap();
    assert_eq!(body(&s, a), b"second");
    s.truncate(a, 3).unwrap();
    assert_eq!(body(&s, a), b"sec");
    let mut more = [0; 8];
    assert_eq!(s.read_at(a, &mut more, 0).unwrap(), 3);
    // Bounded: the oldest handles go first.
    let many: Vec<u64> = (0..data::READERS as u64 + 8).map(|n| add(&mut s, format!("f{n}").as_bytes(), &n.to_le_bytes())).collect();
    for (n, &i) in many.iter().enumerate() { assert_eq!(body(&s, i), (n as u64).to_le_bytes()); }
    let cached = s.readers.borrow().cached();
    assert_eq!(cached.len(), data::READERS);
    assert!(!cached.contains(&a) && cached.contains(many.last().unwrap()));
    // A removed object leaves with its handle.
    let last = *many.last().unwrap();
    s.unlink(ROOT, format!("f{}", many.len() - 1).as_bytes(), false).unwrap();
    s.sync().unwrap();
    assert!(!s.readers.borrow().cached().contains(&last));
    assert!(!tmp.0.join(format!("obj/{:02x}/{last:016x}", last & 255)).exists());
}

#[cfg(feature = "xlat")]
#[test]
fn unchanged_resolver_config_keeps_a_clean_store() {
    let tmp = Temp::new();
    let original = b"nameserver 1.1.1.1\n";
    let updated = b"nameserver 9.9.9.9\n";
    let (mut store, _) = tmp.open();
    let etc = store.create(ROOT, b"etc", DIR | 0o755, Vec::new(), 0).unwrap();
    let ino = store.create(etc, b"resolv.conf", FILE | 0o644, Vec::new(), 0).unwrap();
    store.write_at(ino, original, 0).unwrap();
    store.snapshot().unwrap();
    drop(store);
    assert_eq!(fs::metadata(tmp.journal()).unwrap().len(), 0);

    let (mut vfs, _) = crate::fs::Vfs::open_store(&tmp.0).unwrap();
    vfs.write_resolv_conf(original).unwrap();
    assert_eq!(fs::metadata(tmp.journal()).unwrap().len(), 0);
    assert!(tmp.0.join("meta/clean").exists());
    vfs.write_resolv_conf(updated).unwrap();
    vfs.close(true).unwrap();
    drop(vfs);
    let (store, _) = tmp.open();
    assert_eq!(store.lookup(etc, b"resolv.conf"), Ok(ino));
    assert_eq!(body(&store, ino), updated);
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
    after.forget_orphan(old);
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
fn clean_checkpoint_skips_object_audit_but_explicit_fsck_still_repairs() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let i = add(&mut s, b"file", b"abcdef");
    let obj = s.object_path(i);
    s.snapshot().unwrap();
    drop(s);
    // This is external corruption, not a replayable StoreFs mutation.
    fs::write(&obj, b"ab").unwrap();
    let (mut s, report) = tmp.open();
    assert!(report.torn.is_empty());
    assert!(s.dirty.is_empty());
    s.snapshot().unwrap();
    assert_eq!(fs::read(&obj).unwrap(), b"ab");
    drop(s);
    let report = crate::fsck(&tmp.0).unwrap();
    assert_eq!(report.torn, [i]);
    assert_eq!(fs::read(&obj).unwrap(), b"ab\0\0\0\0");
}

#[test]
fn one_file_close_seals_the_journal_without_rewriting_the_snapshot() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let i = add(&mut s, b"file", b"base");
    s.snapshot().unwrap();
    let snap = tmp.0.join("meta/snapshot");
    let original = fs::read(&snap).unwrap();
    s.write_at(i, b"+", 4).unwrap();
    crate::fs::Fs::close(&mut s, true).unwrap();
    let committed = fs::read(tmp.journal()).unwrap();
    assert!(!committed.is_empty());
    assert_eq!(fs::read(&snap).unwrap(), original);
    drop(s);

    let (mut s, report) = tmp.open();
    assert_eq!(report.journal_tail, 0);
    assert!(s.dirty.is_empty(), "sealed replay must not scan live objects");
    assert_eq!(body(&s, i), b"base+");
    // Simulate a kill with a data extension but none of its metadata durable.
    s.write_at(i, b"tail", 5).unwrap();
    drop(s);
    fs::write(tmp.journal(), committed).unwrap();
    let (s, _) = tmp.open();
    assert_eq!(fs::read(s.object_path(i)).unwrap(), b"base+");
}

#[test]
fn journal_appended_after_seal_is_replayed_but_not_fast_opened() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let i = add(&mut s, b"file", b"base");
    crate::fs::Fs::close(&mut s, true).unwrap();
    let marker = fs::read(tmp.0.join("meta/clean")).unwrap();
    assert_eq!(marker.len(), 16);
    let (mut s, _) = tmp.open();
    s.setattr(i, SetAttr { mode: Some(0o600), ..SetAttr::default() }).unwrap();
    assert_eq!(fs::read(tmp.0.join("meta/clean")).unwrap(), marker);
    drop(s);
    let (s, _) = tmp.open();
    assert!(s.dirty.contains(&i), "unsealed journal suffix must trigger the audit");
    assert_eq!(s.stat(i).unwrap().mode & 0o777, 0o600);
}

#[test]
fn missing_journal_record_after_object_write_is_not_a_clean_checkpoint() {
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let i = add(&mut s, b"file", b"base");
    s.snapshot().unwrap();
    assert_eq!(s.write_at(i, b"uncommitted tail", 4).unwrap(), 16);
    let created = add(&mut s, b"uncommitted", b"bytes");
    let obj = s.object_path(created);
    drop(s);
    // Model a kill after the data and creation reached disk, with neither
    // metadata record complete. Empty journal must not imply clean recovery.
    fs::write(tmp.journal(), b"").unwrap();
    let (s, report) = tmp.open();
    assert_eq!(body(&s, i), b"base");
    assert_eq!(fs::metadata(s.object_path(i)).unwrap().len(), 4);
    assert_eq!(s.lookup(ROOT, b"uncommitted"), Err(abi::ENOENT));
    assert_eq!(report.garbage, 1);
    assert!(!obj.exists());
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
fn random_cuts_match_an_independent_name_and_inode_model() {
    use std::collections::BTreeMap;
    #[derive(Clone, Debug)]
    struct Model {
        names: BTreeMap<Vec<u8>, u64>,
        files: BTreeMap<u64, (Vec<u8>, u32, u32, bool)>, // bytes, mode, uid, synced after last write
    }
    let tmp = Temp::new();
    let (mut s, _) = tmp.open();
    let mut m = Model { names: BTreeMap::new(), files: BTreeMap::new() };
    let mut expected = Vec::new();
    let mut cuts = Vec::new();
    let mut durable = 0;
    let mut random = 0x3823_6d63u32;
    let mut next = || { random = random.wrapping_mul(1664525).wrapping_add(1013904223); random >> 12 };
    let mut seq = 0;
    let journal = tmp.journal();
    let len = || fs::metadata(&journal).unwrap().len();
    for n in 0..100 {
        let step = next() % 6;
        let name = format!("new{seq}").into_bytes();
        if step == 0 || m.names.is_empty() {
            seq += 1;
            let ino = s.create(ROOT, &name, FILE | 0o640, vec![], 0).unwrap();
            m.names.insert(name, ino);
            m.files.insert(ino, (Vec::new(), FILE | 0o640, 0, false));
        } else {
            let (old, &ino) = m.names.iter().nth(next() as usize % m.names.len()).unwrap();
            let old = old.clone();
            match step {
                1 => {
                    let f = m.files.get_mut(&ino).unwrap();
                    let bytes = [n as u8; 3];
                    assert_eq!(s.write_at(ino, &bytes, f.0.len() as u64).unwrap(), 3);
                    f.0.extend(bytes);
                    f.3 = false;
                }
                2 => {
                    seq += 1;
                    s.link(ino, ROOT, &name).unwrap();
                    m.names.insert(name, ino);
                }
                3 => {
                    seq += 1;
                    s.rename(ROOT, &old, ROOT, &name).unwrap();
                    m.names.remove(&old);
                    m.names.insert(name, ino);
                }
                4 => {
                    s.unlink(ROOT, &old, false).unwrap();
                    m.names.remove(&old);
                }
                _ => {
                    let mode = 0o600 | next() & 0o77;
                    s.setattr(ino, SetAttr { mode: Some(mode), uid: Some(42), ..SetAttr::default() }).unwrap();
                    let f = m.files.get_mut(&ino).unwrap();
                    f.1 = FILE | mode;
                    f.2 = 42;
                }
            }
        }
        if n % 9 == 0 {
            s.sync().unwrap();
            durable = len();
            for (_, _, _, synced) in m.files.values_mut() { *synced = true; }
        }
        expected.push((len(), m.clone()));
        if n >= 11 && (n - 11) % 4 == 0 {
            let image = Temp::new();
            copy_tree(&tmp.0, &image.0);
            cuts.push((image, len(), durable));
        }
    }
    drop(s);
    // Copy the object state as it was at the cut, and never roll back before
    // the last sync: a later durable unlink may already have freed its bytes.
    for (limit, (image, end, durable)) in cuts.into_iter().enumerate() {
        let cut = (end - u64::from(next() % 18)).max(durable);
        let (_, model) = expected.iter().rev().find(|(record, _)| *record <= cut).unwrap();
        fs::OpenOptions::new().write(true).open(image.journal()).unwrap().set_len(cut).unwrap();
        let (s, report) = image.open();
        assert!(report.missing.is_empty());
        let names: BTreeMap<_, _> = s.names(ROOT).unwrap().map(|(name, ino)| (name.to_vec(), ino)).collect();
        assert_eq!(names, model.names, "cut {limit} at {cut}");
        for &ino in names.values() {
            let stat = s.stat(ino).unwrap();
            let (bytes, mode, uid, synced) = &model.files[&ino];
            let links = model.names.values().filter(|&&i| i == ino).count() as u32;
            assert_eq!((stat.size, stat.mode, stat.uid, stat.nlink), (bytes.len() as i64, *mode, *uid, links));
            // This workload only appends. A later write can add a tail but cannot
            // change previously synced bytes; replay must discard that tail.
            if *synced { assert_eq!(body(&s, ino), *bytes); }
        }
    }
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
    assert!(!s.object_path(b).exists());
    drop(s);
    let (s, report) = tmp.open();
    let st = s.stat(a).unwrap();
    assert_eq!((st.uid, st.gid, st.nlink, st.mode, st.times[1]), (99, 42, 2, FILE | 0o4750, (1,2)));
    assert_eq!(s.lookup(d, b"hard"), Ok(a));
    assert_eq!(s.lookup(e, b".."), Ok(ROOT));
    assert_eq!(s.names(e).unwrap().collect::<Vec<_>>(), [(b"look\xff".as_slice(), link)]);
    assert_eq!(s.readlink(link).unwrap(), b"../../A");
    assert_eq!(s.stat(ROOT).unwrap().nlink, 4);
    assert_eq!(report.garbage, 0);
    assert_eq!(s.stat(b).err(), Some(abi::ENOENT));
}
