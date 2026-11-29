use super::*;

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

#[test]
fn pie_segment_maps_headers_and_zero_fills_bss() {
    let mut bytes = [0u8; 128];
    put(&mut bytes, 0, b"\x7fELF\x02\x01\x01");
    put(&mut bytes, 16, &ET_DYN.to_le_bytes());
    put(&mut bytes, 18, &183u16.to_le_bytes());
    put(&mut bytes, 20, &1u32.to_le_bytes());
    put(&mut bytes, 24, &120u64.to_le_bytes());
    put(&mut bytes, 32, &64u64.to_le_bytes());
    put(&mut bytes, 52, &64u16.to_le_bytes());
    put(&mut bytes, 54, &56u16.to_le_bytes());
    put(&mut bytes, 56, &1u16.to_le_bytes());
    put(&mut bytes, 64, &PT_LOAD.to_le_bytes());
    put(&mut bytes, 68, &5u32.to_le_bytes());
    put(&mut bytes, 96, &128u64.to_le_bytes());
    put(&mut bytes, 104, &(2 * PAGE).to_le_bytes());
    put(&mut bytes, 112, &PAGE.to_le_bytes());
    put(&mut bytes, 120, &[0xaa, 0xbb]);
    let mut mm = Mm::new(16 * PAGE as usize).unwrap();
    let image = Elf::parse(&bytes).unwrap().map(&mut mm, MAIN_BASE, None).unwrap();
    assert_eq!(image.entry, MAIN_BASE + 120);
    assert_eq!(image.phdr, Some(MAIN_BASE + 64));
    assert_eq!(image.file_offset(image.entry), Some(120));
    let mut out = [0xff; 2];
    mm.copy_in(image.entry, &mut out).unwrap();
    assert_eq!(out, [0xaa, 0xbb]);
    mm.copy_in(MAIN_BASE + PAGE, &mut out).unwrap();
    assert_eq!(out, [0, 0]);
    assert!(mm.copy_out(image.entry, &out).is_err());
    let (sp, auxv) = stack::build(&mut mm, &image, b"/bin/a", &[b"a", b"b"], &[b"K=V", b"X=Y"], stack::Aux { interp_base: INTERP_BASE, ids: [0; 4], vdso: None }).unwrap();
    assert_eq!(sp % 16, 0);
    let mut word = [0; 8];
    mm.copy_in(sp, &mut word).unwrap();
    assert_eq!(u64::from_le_bytes(word), 2);
    mm.copy_in(sp + 8, &mut word).unwrap();
    let argv0 = u64::from_le_bytes(word);
    let mut strings = [0; 12];
    mm.copy_in(argv0, &mut strings).unwrap();
    assert_eq!(strings, *b"a\0b\0K=V\0X=Y\0");
    for (slot, expected) in [(2, argv0 + 2), (3, 0), (4, argv0 + 4), (5, argv0 + 8), (6, 0), (8, MAIN_BASE + 64)] {
        mm.copy_in(sp + slot * 8, &mut word).unwrap();
        assert_eq!(u64::from_le_bytes(word), expected);
    }
    let mut from_stack = vec![0; auxv.len()];
    mm.copy_in(sp + 7 * 8, &mut from_stack).unwrap();
    assert_eq!(from_stack, auxv);
    assert_eq!(auxv[auxv.len() - 16..], [0; 16]);
    assert!(Elf::parse(&bytes[..119]).is_err());
}
