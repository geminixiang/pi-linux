use super::*;
use crate::fs::{OpenNode, S_IFDIR};
use std::ffi::{c_long, c_void};

pub struct FileHandle {
    inst: Arc<Instance>,
    file: OpenNode,
}

/// The size and field offsets of `Stat`, for `pl_test_abi`.
pub(super) fn stat_layout() -> [usize; 6] {
    use std::mem::{offset_of, size_of};
    [size_of::<Stat>(), offset_of!(Stat, ino), offset_of!(Stat, size), offset_of!(Stat, mode), offset_of!(Stat, uid), offset_of!(Stat, gid)]
}

#[repr(C)]
pub struct Stat {
    ino: u64,
    size: u64,
    mode: u32,
    uid: u32,
    gid: u32,
}

/// The handle and a path argument, in the order their errors are reported: no handle, a
/// failed instance, then no path.
unsafe fn target(h: Option<&Handle>, path: *const c_char) -> Result<(&Handle, &[u8]), ApiError> {
    let h = h.ok_or(ARG)?;
    h.0.check()?;
    Ok((h, unsafe { bytes(path) }?))
}

type DirentCb = unsafe extern "C" fn(*mut c_void, *const c_char, u64, u32) -> c_int;

#[unsafe(no_mangle)]
pub extern "C" fn pl_file_open(
    h: *const Handle, path: *const c_char, flags: c_int, mode: c_int, out: *mut *mut FileHandle,
) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        if out.is_null() { return Err(ARG); }
        *out = ptr::null_mut();
        let h = h.ok_or(ARG)?;
        let path = bytes(path)?;
        let file = h.0.with_fs(|fs| fs.open(None, path, flags as u32, mode as u32))?;
        if file.dir.is_some() { return Err(abi::EISDIR.into()); }
        *out = Box::into_raw(Box::new(FileHandle { inst: h.0.clone(), file }));
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_file_read(f: *const FileHandle, buf: *mut c_void, n: usize, off: i64) -> c_long {
    let f = unsafe { f.as_ref() };
    boundary(f.map(|f| f.inst.as_ref()), || {
        let f = f.ok_or(ARG)?;
        if off < 0 || n > isize::MAX as usize || (buf.is_null() && n != 0) { return Err(ARG); }
        let buf = if n == 0 { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(buf.cast::<u8>(), n) } };
        Ok(f.inst.with_fs(|fs| f.file.read_at(fs, buf, off as u64))? as c_long)
    }).unwrap_or_else(|e| c_long::from(e.code()))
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
        let (h, path) = target(h, path)?;
        let stat = h.0.with_fs(|fs| fs.stat(None, path, true))?;
        out.write(Stat { ino: stat.ino, size: stat.size.max(0) as u64, mode: stat.mode, uid: stat.uid, gid: stat.gid });
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_readdir(h: *const Handle, path: *const c_char, cb: Option<DirentCb>, ctx: *mut c_void) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        let cb = cb.ok_or(ARG)?;
        let (h, path) = target(h, path)?;
        let entries = h.0.with_fs(|fs| fs.list(None, path))?;
        // Call external code only after releasing our kernel lock.
        for e in entries {
            let name = CString::new(e.name).map_err(|_| abi::EIO)?;
            if cb(ctx, name.as_ptr(), e.ino, u32::from(e.kind)) != 0 { break; }
        }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_file_write(f: *const FileHandle, buf: *const c_void, n: usize, off: i64) -> c_long {
    let f = unsafe { f.as_ref() };
    boundary(f.map(|f| f.inst.as_ref()), || {
        let f = f.ok_or(ARG)?;
        if off < 0 || n > isize::MAX as usize || (buf.is_null() && n != 0) { return Err(ARG); }
        let buf = if n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(buf.cast::<u8>(), n) } };
        Ok(f.inst.with_fs(|fs| f.file.write_at(fs, buf, off as u64))?.0 as c_long)
    }).unwrap_or_else(|e| c_long::from(e.code()))
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_mkdir(h: *const Handle, path: *const c_char, mode: c_int) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        let (h, path) = target(h, path)?;
        Ok(h.0.with_fs(|fs| fs.create(None, path, S_IFDIR | (mode as u32 & 0o7777), vec![], 0))?)
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn pl_remove(h: *const Handle, path: *const c_char) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        let (h, path) = target(h, path)?;
        Ok(h.0.with_fs(|fs| fs.remove(None, path, None))?)
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn pl_rename(h: *const Handle, from: *const c_char, to: *const c_char) -> c_int {
    let h = unsafe { h.as_ref() };
    call(h.map(|h| h.0.as_ref()), || unsafe {
        let ((h, from), to) = (target(h, from)?, bytes(to)?);
        Ok(h.0.with_fs(|fs| fs.rename(None, from, None, to))?)
    })
}
