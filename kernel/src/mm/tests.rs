use super::{Change, Code, EXEC, FLAGS, FLOOR, FileReader, FileSource, MAP_ANON, MAP_FIXED, MAP_PRIVATE, MAP_SHARED, Mm, PAGE, READ, WRITE, errno};

#[cfg(feature = "xlat")]
#[test]
fn additive_vm_changes_preserve_ptes_and_shared_arena_rules() {
    let mut mm = Mm::new(64 * PAGE as usize).unwrap();
    mm.set_brk_start(FLOOR).unwrap();
    assert!(mm.brk_preserves_access(0));
    assert!(mm.brk_preserves_access(FLOOR + 2 * PAGE));
    mm.brk(FLOOR + 2 * PAGE);
    assert!(mm.brk_preserves_access(FLOOR + PAGE + 1)); // same mapped end
    assert!(!mm.brk_preserves_access(FLOOR + PAGE)); // releases a page

    let addr = FLOOR + 8 * PAGE;
    assert!(mm.mmap_preserves_access(addr, PAGE, EXEC, true));
    mm.mmap(addr, PAGE, READ | EXEC, MAP_PRIVATE | MAP_ANON | MAP_FIXED).unwrap();
    mm.fault(addr, EXEC).unwrap();
    mm.protect_code(addr).unwrap();
    let prior = mm.pt.get(addr);
    assert!(mm.mprotect_preserves_access(addr, PAGE, READ | WRITE | EXEC));
    assert!(!mm.mprotect(addr, PAGE, READ | WRITE | EXEC).unwrap().flush_tlb);
    assert_eq!(mm.pt.get(addr), prior); // CODE and W restrictions stay lazy
    assert!(!mm.mprotect_preserves_access(addr, PAGE, READ));
    assert!(!mm.mmap_preserves_access(addr, PAGE, READ, true));

    mm.share_code(true);
    assert!(!mm.mmap_preserves_access(addr + PAGE, PAGE, EXEC, false));
    mm.mmap(addr + PAGE, PAGE, READ, MAP_PRIVATE | MAP_ANON | MAP_FIXED).unwrap();
    assert!(!mm.mprotect_preserves_access(addr + PAGE, PAGE, READ | EXEC));
    assert_eq!(mm.mprotect(addr + PAGE, PAGE, READ | EXEC).unwrap().code, Code::All);
}

#[test]
fn data_limit_rejects_growth_but_preserves_existing_mappings() {
    let mut mm = Mm::new(64 * PAGE as usize).unwrap();
    mm.set_brk_start(FLOOR).unwrap();
    assert_eq!(mm.brk_limited(FLOOR + PAGE, 0).0, FLOOR);
    assert_eq!(mm.brk_limited(FLOOR + PAGE, PAGE).0, FLOOR + PAGE);
    assert_eq!(mm.check_data_mapping(PAGE, None, PAGE), Err(errno::ENOMEM));
    assert_eq!(mm.check_data_mapping(PAGE, Some(FLOOR), PAGE), Ok(()));
    assert_eq!(mm.brk_limited(FLOOR + 2 * PAGE, PAGE).0, FLOOR + PAGE);
    assert_eq!(mm.brk_limited(FLOOR, 0).0, FLOOR);
    assert_eq!(mm.check_data_mapping(PAGE, None, PAGE), Ok(()));
}

#[test]
fn anonymous_shared_pages_keep_identity_across_lazy_faults_and_vma_splits() {
    let mut parent = Mm::new(64 * PAGE as usize).unwrap();
    let flags = MAP_ANON | MAP_SHARED;
    assert_eq!(parent.mmap(FLOOR, PAGE, READ | EXEC, flags), Err(errno::EINVAL));
    let (base, _) = parent.mmap(FLOOR, 2 * PAGE, READ | WRITE, flags).unwrap();
    parent.copy_out(base, b"parent").unwrap();
    let mut child = parent.fork().unwrap();
    assert_eq!(child.pt.get(base) & !FLAGS, parent.pt.get(base) & !FLAGS);
    assert_eq!(child.pt.get(base + PAGE), 0);
    child.mprotect(base, PAGE, READ).unwrap();
    assert_eq!(child.mprotect(base, 2 * PAGE, READ | EXEC), Err(errno::EINVAL));
    assert_eq!(child.vmas.prot(base), Some(READ));
    assert_eq!(child.vmas.prot(base + PAGE), Some(READ | WRITE));
    child.copy_out(base + PAGE, b"child!").unwrap();
    let mut buf = [0; 6];
    parent.copy_in(base + PAGE, &mut buf).unwrap();
    assert_eq!(&buf, b"child!");
    assert_eq!(child.pt.get(base + PAGE) & !FLAGS, parent.pt.get(base + PAGE) & !FLAGS);
    child.munmap(base + PAGE, PAGE).unwrap();
    parent.copy_in(base + PAGE, &mut buf).unwrap();
    assert_eq!(&buf, b"child!");
}

#[test]
fn private_file_mapping_shares_clean_frames_and_remaps_without_copying() {
    use std::io::Write as _;
    let path = std::env::temp_dir().join(format!("pl-mm-file-{}", std::process::id()));
    let mut file = std::fs::File::options().read(true).write(true).create_new(true).open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    file.write_all(&vec![0x17; PAGE as usize]).unwrap();
    file.write_all(&[0x56; 11]).unwrap();
    let source = FileSource::new(FileReader::Store { file, _inode: std::sync::Arc::new(7) }, crate::abi::Stat { ino: 7, size: PAGE as i64 + 11, ..Default::default() });
    let mut a = Mm::new(64 * PAGE as usize).unwrap();
    let mut b = a.empty_peer().unwrap();
    let x = 0x20_0000;
    let y = 0x50_0000;
    a.mmap_file(x, 2 * PAGE, READ | WRITE, true, source.clone(), 0).unwrap();
    b.mmap_file(y, PAGE, READ, true, source, PAGE).unwrap();
    a.mprotect(x + PAGE, PAGE, READ).unwrap();
    a.mprotect(x + PAGE, PAGE, READ | WRITE).unwrap();
    let mut got = [0; 12];
    a.copy_in(x + PAGE, &mut got).unwrap();
    assert_eq!(got, [0x56, 0x56, 0x56, 0x56, 0x56, 0x56, 0x56, 0x56, 0x56, 0x56, 0x56, 0]);
    b.copy_in(y, &mut got).unwrap();
    assert_eq!(a.pt.get(x + PAGE) & !FLAGS, b.pt.get(y) & !FLAGS);
    a.copy_out(x + PAGE, b"private").unwrap();
    let private = a.pt.get(x + PAGE) & !FLAGS;
    assert_ne!(private, b.pt.get(y) & !FLAGS);
    let (moved, ch) = a.mremap(x + PAGE, PAGE, PAGE, 3, y).unwrap();
    assert_eq!(moved, y);
    assert!(ch.flush_tlb);
    assert_eq!(a.pt.get(y) & !FLAGS, private);
    assert!(a.copy_in(x + PAGE, &mut got).is_err());
    a.copy_in(y, &mut got).unwrap();
    assert_eq!(&got[..7], b"private");
    a.madvise(y, PAGE, 4).unwrap();
    a.copy_in(y, &mut got).unwrap();
    assert_eq!(a.pt.get(y) & !FLAGS, b.pt.get(y) & !FLAGS);
    assert_eq!(got[0], 0x56);
}

#[test]
fn fixed_guard_preserves_heap_above_it_and_growth_starts_zeroed() {
    let mut mm = Mm::new(256 * 1024).unwrap();
    let base = 0x10_0010_0000;
    mm.set_brk_start(base).unwrap();
    assert_eq!(mm.brk(0).0, base);
    assert_eq!(mm.brk(base + 2 * PAGE).0, base + 2 * PAGE);
    mm.copy_out(base + PAGE, b"heap").unwrap();
    mm.mmap(base, PAGE, 0, MAP_ANON | MAP_PRIVATE | MAP_FIXED).unwrap();
    assert!(mm.fault(base, READ).is_err());
    let mut buf = [0; 4];
    mm.copy_in(base + PAGE, &mut buf).unwrap();
    assert_eq!(&buf, b"heap");
    assert!(mm.brk(base + PAGE).1.flush_tlb);
    assert!(mm.copy_in(base + PAGE, &mut buf).is_err());
    assert_eq!(mm.brk(base + 2 * PAGE).0, base + 2 * PAGE);
    mm.copy_in(base + PAGE, &mut buf).unwrap();
    assert_eq!(buf, [0; 4]);
    assert!(mm.fault(base, READ).is_err());
}

#[test]
fn permission_downgrade_preserves_contents_across_prot_none() {
    let mut mm = Mm::new(256 * 1024).unwrap();
    let (a, _) = mm.mmap(0, 3 * PAGE, READ | WRITE, MAP_ANON | MAP_PRIVATE).unwrap();
    mm.copy_out(a + PAGE - 1, b"xy").unwrap();
    assert!(mm.mprotect(a + PAGE, PAGE, 0).unwrap().flush_tlb);
    let mut bytes = [0; 2];
    assert!(mm.copy_in(a + PAGE - 1, &mut bytes).is_err());
    assert_eq!(bytes, [0; 2]);
    assert!(mm.copy_out(a + PAGE - 1, b"AB").is_err());
    mm.mprotect(a + PAGE, PAGE, READ).unwrap();
    mm.copy_in(a + PAGE - 1, &mut bytes).unwrap();
    assert_eq!(&bytes, b"xy");
    assert!(mm.fault(a + PAGE, WRITE).is_err());
    mm.copy_out(a + 2 * PAGE, b"still writable").unwrap();
}

#[test]
fn writable_code_requires_invalidation_before_store() {
    let mut mm = Mm::new(256 * 1024).unwrap();
    let (a, _) = mm.mmap(0, PAGE, READ | WRITE | EXEC, MAP_ANON | MAP_PRIVATE).unwrap();
    mm.copy_out(a, &[9]).unwrap();
    assert_eq!(mm.fault(a, EXEC), Ok(Change::default()));
    assert!(mm.protect_code(a).unwrap().flush_tlb);
    let change = mm.copy_out(a, &[4]).unwrap();
    assert!(change.flush_tlb && change.code == pages(a, a + PAGE));
    assert!(!mm.copy_out(a, &[5]).unwrap().code.any());
}

fn pages(start: u64, end: u64) -> Code {
    let mut code = Code::Keep;
    code.pages(start, end);
    code
}

/// Six pages with CODE at 0, 1, 3 and 5; W is still allowed by the mapping.
#[cfg(feature = "xlat")]
fn code_pages() -> (Mm, u64) {
    let mut mm = Mm::new(64 * PAGE as usize).unwrap();
    let (a, _) = mm.mmap(0, 6 * PAGE, READ | WRITE | EXEC, MAP_ANON | MAP_PRIVATE).unwrap();
    for i in [0, 1, 3, 5] {
        mm.fault(a + i * PAGE, EXEC).unwrap();
        mm.protect_code(a + i * PAGE).unwrap();
    }
    (mm, a)
}

#[cfg(feature = "xlat")]
#[test]
fn a_sole_space_names_the_pages_whose_code_is_gone() {
    // A write fault names its page; the other marks survive.
    let (mut mm, a) = code_pages();
    assert_eq!(mm.fault(a + PAGE + 8, WRITE).unwrap(), Change { flush_tlb: true, code: pages(a + PAGE, a + 2 * PAGE) });
    assert!(!mm.code_write_fault(a + PAGE, WRITE));
    for i in [0, 3, 5] { assert!(mm.code_write_fault(a + i * PAGE, WRITE)); }
    assert!(!mm.fault(a + 2 * PAGE, WRITE).unwrap().code.any());
    // A copy across three pages names only the one that had the mark.
    let change = mm.copy_out(a + 3 * PAGE - 1, &[0; PAGE as usize + 2]).unwrap();
    assert_eq!(change.code, pages(a + 3 * PAGE, a + 4 * PAGE));
    assert!(mm.code_write_fault(a, WRITE) && mm.code_write_fault(a + 5 * PAGE, WRITE));
    // Two marked pages in a row are one range.
    let (mut mm, a) = code_pages();
    assert_eq!(mm.copy_out(a + PAGE - 1, &[0; 2]).unwrap().code, pages(a, a + 2 * PAGE));

    // Unmapping, discarding and losing PROT_EXEC name the range of the call.
    let (mut mm, a) = code_pages();
    assert_eq!(mm.munmap(a + 4 * PAGE, 2 * PAGE).unwrap().code, pages(a + 4 * PAGE, a + 6 * PAGE));
    assert!(!mm.munmap(a + 2 * PAGE, PAGE).unwrap().code.any());
    assert_eq!(mm.madvise(a + PAGE, PAGE, 4).unwrap().code, pages(a + PAGE, a + 2 * PAGE));
    assert_eq!(mm.mprotect(a, 2 * PAGE, READ | WRITE).unwrap().code, pages(a, a + 2 * PAGE));
    assert!(!mm.mprotect(a, 2 * PAGE, READ).unwrap().code.any());
    assert!(mm.code_write_fault(a + 3 * PAGE, WRITE));
    // Replacing a mapping names the replaced range.
    let (_, change) = mm.mmap(a + 3 * PAGE, PAGE, READ, MAP_ANON | MAP_PRIVATE | MAP_FIXED).unwrap();
    assert_eq!(change.code, pages(a + 3 * PAGE, a + 4 * PAGE));

    // A move names the old addresses; the entries arrive without the mark.
    let (mut mm, a) = code_pages();
    let (to, change) = mm.mremap(a, 2 * PAGE, 4 * PAGE, 1, 0).unwrap();
    assert!(to != a && change.flush_tlb && change.code == pages(a, a + 2 * PAGE));
    assert!(!mm.code_write_fault(to, WRITE) && mm.code_write_fault(a + 3 * PAGE, WRITE));
    // A move onto code names the destination as well.
    let (to, change) = mm.mremap(a + 5 * PAGE, PAGE, PAGE, 3, a + 3 * PAGE).unwrap();
    let mut both = pages(a + 3 * PAGE, a + 4 * PAGE);
    both.pages(a + 5 * PAGE, a + 6 * PAGE);
    assert!(to == a + 3 * PAGE && change.code == both);

    // In the shared state the same events give up everything.
    let (mut mm, a) = code_pages();
    mm.share_code(true);
    assert_eq!(mm.fault(a + 2 * PAGE, WRITE).unwrap().code, Code::All);
    assert_eq!(mm.munmap(a + 4 * PAGE, PAGE).unwrap().code, Code::All);
}

#[test]
fn resource_exhaustion_and_sparse_unmap_are_bounded_by_resident_frames() {
    let mut mm = Mm::new(4 * PAGE as usize).unwrap();
    let len = 64 << 30;
    let (a, _) = mm.mmap(0, len, READ | WRITE, MAP_ANON | MAP_PRIVATE).unwrap();
    mm.copy_out(a + len - PAGE, &[99]).unwrap();
    assert!(mm.fault(a + len - 2 * PAGE, WRITE).is_err());
    assert!(mm.munmap(a, len).unwrap().flush_tlb);
    let (b, _) = mm.mmap(a + len - PAGE, PAGE, READ, MAP_ANON | MAP_PRIVATE | MAP_FIXED).unwrap();
    let mut byte = [255];
    mm.copy_in(b, &mut byte).unwrap();
    assert_eq!(byte, [0]);
}

#[test]
fn fork_shares_present_frames_and_splits_only_on_write() {
    use super::{pt::FLAGS, CODE};
    let mut parent = Mm::new(24 * PAGE as usize).unwrap();
    let (a, _) = parent.mmap(0, 3 * PAGE, READ | WRITE | EXEC, MAP_ANON | MAP_PRIVATE).unwrap();
    parent.copy_out(a, b"parent").unwrap();
    parent.copy_out(a + PAGE, b"protected").unwrap();
    parent.mprotect(a + PAGE, PAGE, 0).unwrap();
    parent.protect_code(a).unwrap();
    let old = parent.pt.get(a);
    let mut child = parent.fork().unwrap();
    assert_eq!(parent.pt.get(a), old);
    assert_eq!(child.pt.get(a), old & !CODE);
    assert_eq!(child.pt.get(a + PAGE), parent.pt.get(a + PAGE));
    assert_eq!(child.pt.get(a + 2 * PAGE), 0);
    assert_ne!(child.root(), parent.root());
    assert_eq!(child.pool_bounds(), parent.pool_bounds());

    // The parent's write fault replaces its frame and invalidates its code;
    // the child still sees the original and has no inherited code bit.
    let change = parent.fault(a, WRITE).unwrap();
    assert!(change.flush_tlb && change.code.any());
    parent.copy_out(a, b"new").unwrap();
    let mut data = [0; 6];
    child.copy_in(a, &mut data).unwrap();
    assert_eq!(&data, b"parent");
    assert_ne!(parent.pt.get(a) & !FLAGS, child.pt.get(a) & !FLAGS);
    let change = child.copy_out(a, b"child!").unwrap();
    assert!(change.flush_tlb && !change.code.any());
    assert_eq!(child.pt.get(a) & !FLAGS, old & !FLAGS);
    parent.copy_in(a, &mut data).unwrap();
    assert_eq!(&data, b"newent");

    // A previously unwriteable resident frame still needs COW after mprotect.
    child.mprotect(a + PAGE, PAGE, READ | WRITE).unwrap();
    child.copy_out(a + PAGE, b"modified!").unwrap();
    parent.mprotect(a + PAGE, PAGE, READ).unwrap();
    let mut data = [0; 9];
    parent.copy_in(a + PAGE, &mut data).unwrap();
    assert_eq!(&data, b"protected");
}

#[test]
fn failed_fork_preserves_parent_permissions_and_releases_partial_child() {
    let mut parent = Mm::new(6 * PAGE as usize).unwrap();
    let (a, _) = parent.mmap(0, PAGE, READ | WRITE, MAP_ANON | MAP_PRIVATE).unwrap();
    parent.copy_out(a, b"x").unwrap();
    // Four frames in parent, leaving a root and one branch frame for child.
    assert!(matches!(parent.fork(), Err(super::errno::ENOMEM)));
    assert_ne!(parent.pt.get(a) & u64::from(WRITE), 0);
    let first = parent.empty_peer().unwrap();
    let second = first.empty_peer().unwrap();
    assert!(matches!(second.empty_peer(), Err(super::errno::ENOMEM)));
    assert_eq!(first.pt.get(a), 0);
    drop(second);
    assert!(first.empty_peer().is_ok());
}

#[test]
fn out_of_memory_across_cow_boundary_changes_neither_pte() {
    let mut parent = Mm::new(9 * PAGE as usize).unwrap();
    let (a, _) = parent.mmap(0, 2 * PAGE, READ | WRITE | EXEC, MAP_ANON | MAP_PRIVATE).unwrap();
    let split = a + PAGE - 1;
    parent.copy_out(split, b"AB").unwrap();
    parent.protect_code(split).unwrap();
    let child = parent.fork().unwrap();
    let before = [parent.pt.get(split), parent.pt.get(split + 1)];
    assert_eq!(parent.copy_out(split, b"xy"), Err(super::errno::ENOMEM));
    assert_eq!([parent.pt.get(split), parent.pt.get(split + 1)], before);
    let mut data = [0; 2];
    parent.copy_in(split, &mut data).unwrap();
    assert_eq!(&data, b"AB");
    drop(child);
    assert_eq!(parent.copy_out(split, b"XY").unwrap().code, pages(super::page_down(split), super::page_down(split) + PAGE));
}
