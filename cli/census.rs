use pilinux::task::{classify, XL_ILLEGAL};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

fn field<const N: usize>(bytes: &[u8], off: usize) -> Option<[u8; N]> {
    bytes.get(off..off.checked_add(N)?)?.try_into().ok()
}
fn u16at(bytes: &[u8], off: usize) -> Option<u16> { Some(u16::from_le_bytes(field(bytes, off)?)) }
fn u32at(bytes: &[u8], off: usize) -> Option<u32> { Some(u32::from_le_bytes(field(bytes, off)?)) }
fn u64at(bytes: &[u8], off: usize) -> Option<u64> { Some(u64::from_le_bytes(field(bytes, off)?)) }

#[derive(Default)]
struct Census {
    words: usize,
    illegal: usize,
    unknown: BTreeMap<u32, (usize, u32)>,
    locations: Vec<(u64, u32)>,
}

fn scan(bytes: &[u8], details: bool) -> Option<Census> {
    if bytes.get(..7)? != b"\x7fELF\x02\x01\x01" || u16at(bytes, 18)? != 183 || u16at(bytes, 58)? != 64 {
        return None;
    }
    let off = usize::try_from(u64at(bytes, 40)?).ok()?;
    let count = match u16at(bytes, 60)? {
        0 => usize::try_from(u64at(bytes, off.checked_add(32)?)?).ok()?,
        n => n as usize,
    };
    if off < 64 || count == 0 { return None; }
    let mut result = Census::default();
    for sh in bytes.get(off..off.checked_add(count.checked_mul(64)?)?)?.chunks_exact(64) {
        if u32at(sh, 4)? != 1 || u64at(sh, 8)? & 4 == 0 { continue; }
        let start = usize::try_from(u64at(sh, 24)?).ok()?;
        let len = usize::try_from(u64at(sh, 32)?).ok()?;
        if start % 4 != 0 || len % 4 != 0 { return None; }
        let address = u64at(sh, 16)?;
        for (i, chunk) in bytes.get(start..start.checked_add(len)?)?.chunks_exact(4).enumerate() {
            let word = u32::from_le_bytes(chunk.try_into().unwrap());
            result.words += 1;
            match classify(word) {
                0 => {
                    result.unknown.entry(word >> 25 & 15).or_insert((0, word)).0 += 1;
                    if details { result.locations.push((address.checked_add((i * 4) as u64)?, word)); }
                }
                XL_ILLEGAL => result.illegal += 1,
                _ => {}
            }
        }
    }
    Some(result)
}

pub fn run(mut files: impl Iterator<Item = OsString>) -> Result<u8, String> {
    let usage = "usage: pilinux census [--unknown-words] ELF...";
    let mut first = files.next().ok_or(usage)?;
    let details = first == "--unknown-words";
    if details { first = files.next().ok_or(usage)?; }
    let mut outside_fp = false;
    for file in std::iter::once(first).chain(files) {
        let path = Path::new(&file);
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let result = scan(&bytes, details).ok_or_else(|| format!("{}: invalid AArch64 ELF section table", path.display()))?;
        let unknown: usize = result.unknown.values().map(|e| e.0).sum();
        println!("{}: words={} unknown={} intentional_sigill={}", path.display(), result.words, unknown, result.illegal);
        for (addr, word) in result.locations { println!("unknown-word {addr:016x} {word:08x}"); }
        for (group, (count, example)) in result.unknown {
            let fp = group == 7 || group == 15;
            outside_fp |= !fp;
            println!("  group={group:04b}{} count={count} example={example:#010x}", if fp { " FP/SIMD" } else { "" });
        }
    }
    Ok(u8::from(outside_fp))
}
