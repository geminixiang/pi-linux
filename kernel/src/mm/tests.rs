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
