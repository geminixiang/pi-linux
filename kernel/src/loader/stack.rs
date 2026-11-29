use super::Mapped;
use crate::abi::{E2BIG, EINVAL, EIO, Errno};
use crate::mm::Mm;

const ARG_LIMIT: usize = 2 * 1024 * 1024;
const STRING_LIMIT: usize = 32 * 4096;

/// The auxiliary vector's inputs that the main image does not carry.
pub(super) struct Aux {
    pub interp_base: u64,
    /// uid, euid, gid and egid.
    pub ids: [u32; 4],
    pub vdso: Option<u64>,
}

pub(super) fn build(
    mm: &mut Mm, image: &Mapped, path: &[u8], argv: &[&[u8]], env: &[&[u8]], Aux { interp_base, ids, vdso }: Aux,
) -> Result<(u64, Vec<u8>), Errno> {
    let mut total = argv.len().checked_add(env.len()).and_then(|n| n.checked_mul(8)).ok_or(E2BIG)?;
    for s in argv.iter().chain(env).copied().chain([path]) {
        if s.contains(&0) { return Err(EINVAL); }
        if s.len() >= STRING_LIMIT { return Err(E2BIG); }
        total = total.checked_add(s.len() + 1).ok_or(E2BIG)?;
    }
    if total > ARG_LIMIT { return Err(E2BIG); }

    let (bottom, mut sp) = mm.map_stack()?;
    fn put(mm: &mut Mm, sp: &mut u64, bottom: u64, bytes: &[u8]) -> Result<u64, Errno> {
        *sp = sp.checked_sub(bytes.len() as u64).filter(|&a| a >= bottom).ok_or(E2BIG)?;
        mm.populate(*sp, bytes)?;
        Ok(*sp)
    }
    fn string(mm: &mut Mm, sp: &mut u64, bottom: u64, bytes: &[u8]) -> Result<u64, Errno> {
        put(mm, sp, bottom, &[0])?;
        put(mm, sp, bottom, bytes)
    }
    let platform = put(mm, &mut sp, bottom, b"aarch64\0")?;
    let execfn = string(mm, &mut sp, bottom, path)?;
    let mut random = [0; 16];
    crate::host::pool::random_bytes(&mut random).map_err(|_| EIO)?;
    let random = put(mm, &mut sp, bottom, &random)?;

    // Linux lays out argv and env strings in ascending addresses. libuv
    // uses the distance between the first and last string for setproctitle.
    let mut words = vec![0; 3 + argv.len() + env.len()];
    words[0] = argv.len() as u64;
    let (args, vars) = words[1..].split_at_mut(argv.len() + 1);
    for (slot, value) in vars[..env.len()].iter_mut().zip(env).rev() { *slot = string(mm, &mut sp, bottom, value)?; }
    for (slot, value) in args[..argv.len()].iter_mut().zip(argv).rev() { *slot = string(mm, &mut sp, bottom, value)?; }
    // The translator owns the intersection of host and validated features.
    // SAFETY: no precondition; it reads host features detected once.
    let caps = unsafe { crate::xl::xl_guest_hwcap() };
    let [uid, euid, gid, egid] = ids.map(u64::from);
    let aux_at = words.len() * 8;
    for (tag, val) in [
        (3, image.phdr.unwrap_or(0)), (4, 56), (5, u64::from(image.phnum)),
        (6, 4096), (7, interp_base), (9, image.entry), (11, uid), (12, euid), (13, gid),
        (14, egid), (15, platform), (16, caps), (17, 100), (23, 0), (25, random),
        (26, 0), (31, execfn),
    ] {
        words.extend([tag, val]);
    }
    if let Some(addr) = vdso { words.extend([33, addr]); } // AT_SYSINFO_EHDR
    words.extend([0, 0]);
    let bytes: Vec<u8> = words.into_iter().flat_map(u64::to_le_bytes).collect();
    sp -= (sp - bytes.len() as u64) & 15;
    let sp = put(mm, &mut sp, bottom, &bytes)?;
    Ok((sp, bytes[aux_at..].to_vec()))
}
