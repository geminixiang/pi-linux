use super::{Change, Mm, EXEC, MAP_ANON, MAP_FIXED, MAP_PRIVATE, PAGE, READ, WRITE};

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
    assert!(change.flush_tlb && change.flush_code);
    assert!(!mm.copy_out(a, &[5]).unwrap().flush_code);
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
    assert!(change.flush_tlb && change.flush_code);
    parent.copy_out(a, b"new").unwrap();
    let mut data = [0; 6];
    child.copy_in(a, &mut data).unwrap();
    assert_eq!(&data, b"parent");
    assert_ne!(parent.pt.get(a) & !FLAGS, child.pt.get(a) & !FLAGS);
    let change = child.copy_out(a, b"child!").unwrap();
    assert!(change.flush_tlb && !change.flush_code);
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
    assert!(parent.copy_out(split, b"XY").unwrap().flush_code);
}
