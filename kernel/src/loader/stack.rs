use super::Mapped;
use crate::mm::Mm;
use crate::mm::errno::{E2BIG, EIO, EINVAL};

const ARG_LIMIT: usize = 2 * 1024 * 1024;
const STRING_LIMIT: usize = 32 * 4096;

pub(super) fn build(
    mm: &mut Mm, image: &Mapped, interp_base: u64, path: &[u8], argv: &[&[u8]], env: &[&[u8]], ids: [u32; 4],
) -> Result<(u64, Vec<u8>), i32> {
    let mut total = argv.len().checked_add(env.len()).and_then(|n| n.checked_mul(8)).ok_or(E2BIG)?;
    for s in argv.iter().chain(env).copied().chain([path]) {
        if s.contains(&0) { return Err(EINVAL); }
        if s.len() >= STRING_LIMIT { return Err(E2BIG); }
        total = total.checked_add(s.len() + 1).ok_or(E2BIG)?;
    }
    if total > ARG_LIMIT { return Err(E2BIG); }

    let (bottom, mut sp) = mm.map_stack()?;
    fn put(mm: &mut Mm, sp: &mut u64, bottom: u64, bytes: &[u8]) -> Result<u64, i32> {
        *sp = sp.checked_sub(bytes.len() as u64).filter(|&a| a >= bottom).ok_or(E2BIG)?;
        mm.populate(*sp, bytes)?;
        Ok(*sp)
    }
    fn string(mm: &mut Mm, sp: &mut u64, bottom: u64, bytes: &[u8]) -> Result<u64, i32> {
        put(mm, sp, bottom, &[0])?;
        put(mm, sp, bottom, bytes)
    }
    let platform = put(mm, &mut sp, bottom, b"aarch64\0")?;
    let execfn = string(mm, &mut sp, bottom, path)?;
    let mut random = [0; 16];
    crate::host::pool::random_bytes(&mut random).map_err(|_| EIO)?;
    let random = put(mm, &mut sp, bottom, &random)?;

    let mut words = vec![argv.len() as u64];
    for arg in argv { words.push(string(mm, &mut sp, bottom, arg)?); }
    words.push(0);
    for var in env { words.push(string(mm, &mut sp, bottom, var)?); }
    words.push(0);
    // The translator owns the intersection of host and validated features.
    let caps = unsafe { crate::xl::xl_guest_hwcap() };
    let [uid, euid, gid, egid] = ids.map(u64::from);
    let aux_at = words.len() * 8;
    for (tag, val) in [
        (3, image.phdr.unwrap_or(0)), (4, 56), (5, u64::from(image.phnum)),
        (6, 4096), (7, interp_base), (9, image.entry), (11, uid), (12, euid), (13, gid),
        (14, egid), (15, platform), (16, caps), (17, 100), (23, 0), (25, random),
        (26, 0), (31, execfn), (0, 0),
    ] {
        words.extend([tag, val]);
    }
    let bytes: Vec<u8> = words.into_iter().flat_map(u64::to_le_bytes).collect();
    sp -= (sp - bytes.len() as u64) & 15;
    let sp = put(mm, &mut sp, bottom, &bytes)?;
    Ok((sp, bytes[aux_at..].to_vec()))
}
