use super::*;
use crate::host::{DirStream, HostFile};
use std::ffi::{c_long, c_void};

pub struct FileHandle {
    inst: Arc<Instance>,
    file: Arc<HostFile>,
}

#[repr(C)]
pub struct Stat {
    ino: u64,
    size: u64,
    mode: u32,
    uid: u32,
    gid: u32,
}

type DirentCb = unsafe extern "C" fn(*mut c_void, *const c_char, u64, u32) -> c_int;

#[unsafe(no_mangle)]
pub extern "C" fn pl_file_open(
    h: *const Handle, path: *const c_char, flags: c_int, _mode: c_int, out: *mut *mut FileHandle,
) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        if out.is_null() { return Err(ARG); }
        *out = ptr::null_mut();
        let h = h.ok_or(ARG)?;
        let path = bytes(path)?;
        h.0.with_fs(|fs| {
            if flags & !(abi::O_CLOEXEC as i32 | abi::O_NOFOLLOW as i32) != 0 {
                return Err(abi::EROFS);
            }
            let node = fs.open(None, path, flags as u32)?;
            if node.dir.is_some() { return Err(abi::EISDIR); }
            *out = Box::into_raw(Box::new(FileHandle { inst: h.0.clone(), file: node.file }));
            Ok(())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_file_read(f: *const FileHandle, buf: *mut c_void, n: usize, off: i64) -> c_long {
    let f = unsafe { f.as_ref() };
    boundary(f.map(|f| f.inst.as_ref()), || {
        let f = f.ok_or(ARG)?;
        f.inst.check()?;
        if off < 0 || n > isize::MAX as usize || (buf.is_null() && n != 0) { return Err(ARG); }
        if n == 0 { return Ok(0); }
        let buf = unsafe { std::slice::from_raw_parts_mut(buf.cast::<u8>(), n) };
        f.file.read_at(buf, off as u64).map(|r| r as c_long)
    }).unwrap_or_else(|e| -c_long::from(e))
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_file_close(f: *mut FileHandle) -> c_int {
    if f.is_null() { return call(None, || Err(ARG)); }
    call(None, || { drop(unsafe { Box::from_raw(f) }); Ok(()) })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_stat(h: *const Handle, path: *const c_char, out: *mut Stat) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        if out.is_null() { return Err(ARG); }
        let stat = h.ok_or(ARG)?.0.with_fs(|fs| fs.stat(None, bytes(path)?, true))?;
        out.write(Stat { ino: stat.ino, size: stat.size.max(0) as u64, mode: stat.mode, uid: 0, gid: 0 });
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_readdir(h: *const Handle, path: *const c_char, cb: Option<DirentCb>, ctx: *mut c_void) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        let cb = cb.ok_or(ARG)?;
        let dir = h.ok_or(ARG)?.0.with_fs(|fs| fs.open(None, bytes(path)?, abi::O_DIRECTORY))?;
        // Call external code only after releasing our kernel lock.
        let mut stream = DirStream::new(&dir.file)?;
        while let Some(e) = stream.next()? {
            let name = CString::new(e.name).map_err(|_| abi::EIO)?;
            if cb(ctx, name.as_ptr(), e.ino, u32::from(e.kind)) != 0 { break; }
        }
        Ok(())
    })
}

fn readonly(h: *const Handle) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || { h.ok_or(ARG)?.0.check()?; Err(abi::EROFS) })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_file_write(f: *const FileHandle, _: *const c_void, _: usize, _: i64) -> c_long {
    let f = unsafe { f.as_ref() };
    c_long::from(call(f.map(|f| f.inst.as_ref()), || { f.ok_or(ARG)?.inst.check()?; Err(abi::EROFS) }))
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_mkdir(h: *const Handle, _: *const c_char, _: c_int) -> c_int { readonly(h) }
#[unsafe(no_mangle)]
pub extern "C" fn pl_remove(h: *const Handle, _: *const c_char) -> c_int { readonly(h) }
#[unsafe(no_mangle)]
pub extern "C" fn pl_rename(h: *const Handle, _: *const c_char, _: *const c_char) -> c_int { readonly(h) }
