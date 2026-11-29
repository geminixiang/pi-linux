mod stack;
#[cfg(feature = "xlat")]
pub(crate) mod vdso;

use crate::abi::{ENOEXEC, PATH_MAX};
use crate::fs::{DirPath, Vfs};
use crate::mm::{EXEC, FileSource, LIMIT, Mm, PAGE, READ, WRITE, page_down, page_up};
use std::sync::Arc;

const MAIN_BASE: u64 = 0x10_0000_0000;
const INTERP_BASE: u64 = 0x70_0000_0000;
const PT_LOAD: u32 = 1;
const PT_INTERP: u32 = 3;
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;

#[derive(Clone)]
pub(crate) struct Image<M = Mm> {
    pub mm: M,
    pub pc: u64,
    pub sp: u64,
    pub main: Mapped,
    pub interpreter: Option<Mapped>,
    pub interpreter_path: Option<Vec<u8>>,
    #[cfg(feature = "xlat")]
    pub path: Vec<u8>,
    #[cfg(feature = "xlat")]
    pub key: crate::mm::FileId,
    #[cfg(feature = "xlat")]
    pub interp_key: Option<crate::mm::FileId>,
    #[cfg(feature = "xlat")]
    pub cmdline: Arc<[u8]>,
    #[cfg(feature = "xlat")]
    pub auxv: Arc<[u8]>,
}

#[cfg(feature = "xlat")]
impl<M> Image<M> {
    pub(crate) fn map_mm<N>(self, f: impl FnOnce(M) -> N) -> Image<N> {
        Image { mm: f(self.mm), pc: self.pc, sp: self.sp, main: self.main,
            interpreter: self.interpreter, interpreter_path: self.interpreter_path,
            path: self.path, key: self.key, interp_key: self.interp_key, cmdline: self.cmdline, auxv: self.auxv }
    }
}

struct Elf<'a> {
    bytes: &'a [u8],
    kind: u16,
    entry: u64,
    phoff: u64,
    phnum: u16,
    interp: Option<&'a [u8]>,
}

#[derive(Clone)]
pub(crate) struct Mapped {
    pub bias: u64,
    end: u64,
    entry: u64,
    phdr: Option<u64>,
    phnum: u16,
    segments: Vec<(u64, u64, u64)>,
}

impl Mapped {
    pub fn file_offset(&self, pc: u64) -> Option<u64> {
        self.segments.iter().find_map(|&(start, end, file)| (start..end).contains(&pc).then(|| file + pc - start))
    }
}

impl<'a> Elf<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, i32> {
        if bytes.len() < 64 || &bytes[..7] != b"\x7fELF\x02\x01\x01" ||
            u16_at(bytes, 18) != 183 || u32_at(bytes, 20) != 1 || u16_at(bytes, 52) != 64 || u16_at(bytes, 54) != 56 {
            return Err(ENOEXEC);
        }
        let kind = u16_at(bytes, 16);
        let phoff = u64_at(bytes, 32);
        let phnum = u16_at(bytes, 56);
        if !matches!(kind, ET_EXEC | ET_DYN) || !(1..=1024).contains(&phnum) || phoff < 64 {
            return Err(ENOEXEC);
        }
        slice(bytes, phoff, u64::from(phnum) * 56)?;
        let mut result = Self { bytes, kind, entry: u64_at(bytes, 24), phoff, phnum, interp: None };
        for ph in result.headers() {
            if u32_at(ph, 0) == PT_INTERP {
                let n = u64_at(ph, 32);
                if result.interp.is_some() || !(2..=PATH_MAX as u64).contains(&n) { return Err(ENOEXEC); }
                let path = slice(bytes, u64_at(ph, 8), n)?.strip_suffix(&[0]).ok_or(ENOEXEC)?;
                if path[0] != b'/' || path.contains(&0) { return Err(ENOEXEC); }
                result.interp = Some(path);
            }
        }
        Ok(result)
    }

    fn headers(&self) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        let start = self.phoff as usize;
        self.bytes[start..start + usize::from(self.phnum) * 56].as_chunks::<56>().0.iter().map(<[u8; 56]>::as_slice)
    }

    fn map(&self, mm: &mut Mm, base: u64, source: Option<&Arc<FileSource>>) -> Result<Mapped, i32> {
        let bias = if self.kind == ET_DYN { base } else { 0 };
        let entry = add(bias, self.entry)?;
        let mut mapped = Mapped { bias, end: 0, entry, phdr: None, phnum: self.phnum, segments: Vec::new() };
        let phend = self.phoff + 56 * u64::from(self.phnum);
        let mut entry_exec = false;
        for ph in self.headers().filter(|ph| u32_at(ph, 0) == PT_LOAD) {
            let flags = u32_at(ph, 4);
            let offset = u64_at(ph, 8);
            let addr = add(bias, u64_at(ph, 16))?;
            let filesz = u64_at(ph, 32);
            let memsz = u64_at(ph, 40);
            let align = u64_at(ph, 48);
            let start = page_down(addr);
            let pad = addr - start;
            if filesz > memsz || offset % PAGE != pad ||
                (align > 1 && (!align.is_power_of_two() || offset % align != addr % align)) { return Err(ENOEXEC); }
            if memsz == 0 { continue; }
            let mem_end = add(addr, memsz)?;
            let end = page_up(mem_end).filter(|&end| end <= LIMIT).ok_or(ENOEXEC)?;
            let prot = (if flags & 4 != 0 { READ } else { 0 }) |
                (if flags & 2 != 0 { WRITE } else { 0 }) | (if flags & 1 != 0 { EXEC } else { 0 });
            mm.map_elf(start, end, prot).map_err(|_| ENOEXEC)?;
            mapped.end = mapped.end.max(end);
            if filesz != 0 {
                let file_offset = offset.checked_sub(pad).ok_or(ENOEXEC)?;
                let file = slice(self.bytes, file_offset, add(filesz, pad)?)?;
                let mut prefix = 0;
                if let Some(source) = source {
                    prefix = page_down(file.len() as u64);
                    if prefix != 0 {
                        mm.mmap_file(start, prefix, prot, true, source.clone(), file_offset)?;
                    }
                }
                mm.populate(start + prefix, &file[prefix as usize..])?;
                mapped.segments.push((addr, addr + filesz, offset));
                if offset <= self.phoff && phend <= offset + filesz {
                    mapped.phdr = Some(addr + (self.phoff - offset));
                }
            }
            entry_exec |= (addr..mem_end).contains(&entry) && prot & EXEC != 0;
        }
        if !entry_exec { return Err(ENOEXEC); }
        Ok(mapped)
    }
}

/// What spawn and execve ask the loader for.
pub(crate) struct Exec<'a> {
    pub cwd: Option<&'a DirPath>,
    pub path: &'a [u8],
    pub argv: &'a [&'a [u8]],
    pub env: &'a [&'a [u8]],
    /// Replaces the program's PT_INTERP path (`pilinux run --interp`).
    pub interpreter: Option<&'a [u8]>,
    /// The executable when execve already holds it open (a memfd, /proc/self/fd/N).
    pub opened: Option<Arc<FileSource>>,
    /// uid, euid, gid and egid for the auxiliary vector.
    pub ids: [u32; 4],
    pub vvar: Option<&'a Arc<crate::mm::LiveFile>>,
}

pub(crate) fn load_in(mut mm: Mm, fs: &Vfs, exec: Exec<'_>) -> Result<Image, i32> {
    let Exec { cwd, path, argv, env, interpreter, mut opened, ids, vvar } = exec;
    let mut resolved = path.to_vec();
    let mut args: Vec<Vec<u8>> = argv.iter().map(|arg| arg.to_vec()).collect();
    let mut depth = 0;
    let (bytes, source) = loop {
        let (bytes, source) = match opened.take() {
            Some(source) => (source.read_all()?, source),
            None => fs.read_elf(cwd, &resolved)?,
        };
        let Some(script) = bytes.strip_prefix(b"#!") else { break (bytes, source); };
        if depth == 5 { return Err(crate::abi::ELOOP); }
        depth += 1;
        let head = &script[..script.len().min(254)];
        let line = head.split(|&b| b == b'\n' || b == 0).next().unwrap();
        let line = trim_right(trim_left(line));
        if line.is_empty() { return Err(ENOEXEC); }
        let end = line.iter().position(|b| matches!(b, b' ' | b'\t')).unwrap_or(line.len());
        if line.len() == end && line.len() == 254 && script.len() > 254 { return Err(ENOEXEC); }
        let name = line[..end].to_vec();
        let arg = trim_left(&line[end..]);
        let mut next = vec![name.clone()];
        if !arg.is_empty() { next.push(arg.to_vec()); }
        next.push(std::mem::replace(&mut resolved, name));
        next.extend(args.into_iter().skip(1));
        args = next;
    };
    let elf = Elf::parse(&bytes)?;
    let main = elf.map(&mut mm, MAIN_BASE, Some(&source))?;
    // Tiny freestanding ELFs may omit mapped program headers; musl cannot.
    if elf.interp.is_some() && main.phdr.is_none() { return Err(ENOEXEC); }
    mm.set_brk_start(main.end).map_err(|_| ENOEXEC)?;
    #[cfg(feature = "xlat")]
    let mut interp_key = None;
    let interpreter = if let Some(path) = elf.interp {
        let (bytes, source) = fs.read_elf(cwd, interpreter.unwrap_or(path))?;
        #[cfg(feature = "xlat")]
        { interp_key = Some(source.identity()); }
        let interp = Elf::parse(&bytes)?;
        if interp.kind != ET_DYN || interp.interp.is_some() { return Err(ENOEXEC); }
        Some(interp.map(&mut mm, INTERP_BASE, Some(&source))?)
    } else { None };
    #[cfg(feature = "xlat")]
    let vdso = if let Some(page) = vvar { mm.map_vdso(page, vdso::ELF)? } else { None };
    #[cfg(not(feature = "xlat"))]
    let vdso = { let _ = vvar; None };
    let args: Vec<_> = args.iter().map(Vec::as_slice).collect();
    let aux = stack::Aux { interp_base: interpreter.as_ref().map_or(0, |i| i.bias), ids, vdso };
    let (sp, _auxv) = stack::build(&mut mm, &main, path, &args, env, aux)?;
    let pc = interpreter.as_ref().unwrap_or(&main).entry;
    Ok(Image { mm, pc, sp, main, interpreter, interpreter_path: elf.interp.map(<[u8]>::to_vec),
        #[cfg(feature = "xlat")]
        path: resolved,
        #[cfg(feature = "xlat")]
        key: source.identity(),
        #[cfg(feature = "xlat")]
        interp_key,
        #[cfg(feature = "xlat")]
        auxv: _auxv.into(),
        #[cfg(feature = "xlat")]
        cmdline: args.iter().flat_map(|arg| arg.iter().copied().chain([0])).collect() })
}

fn trim_left(bytes: &[u8]) -> &[u8] {
    &bytes[bytes.iter().position(|b| !matches!(b, b' ' | b'\t')).unwrap_or(bytes.len())..]
}
fn trim_right(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.iter().rposition(|b| !matches!(b, b' ' | b'\t')).map_or(0, |i| i + 1)]
}

fn add(a: u64, b: u64) -> Result<u64, i32> { a.checked_add(b).ok_or(ENOEXEC) }
fn slice(bytes: &[u8], off: u64, n: u64) -> Result<&[u8], i32> {
    let end = add(off, n)?;
    if end > bytes.len() as u64 { return Err(ENOEXEC); }
    Ok(&bytes[off as usize..end as usize])
}
fn u16_at(b: &[u8], i: usize) -> u16 { u16::from_le_bytes(b[i..i + 2].try_into().unwrap()) }
fn u32_at(b: &[u8], i: usize) -> u32 { u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) }
fn u64_at(b: &[u8], i: usize) -> u64 { u64::from_le_bytes(b[i..i + 8].try_into().unwrap()) }

#[cfg(test)]
mod tests;
