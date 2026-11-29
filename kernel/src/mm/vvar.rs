//! Backing and mapping for the guest vDSO. This object has no guest fd/name.
use super::*;

const DATA: u64 = 0x7f_ffff_1000; // above the stack and existing signal trampoline
const CODE: u64 = DATA + PAGE;

impl Mm {
    pub(crate) fn new_vvar(&self) -> Result<(Arc<LiveFile>, OwnedPage), Errno> {
        let pool = self.pool_frames();
        let object = Arc::new(TmpObject::default());
        let page = object.frame(&pool, 0)?;
        Ok((Arc::new(LiveFile::tmp(0, 0, PAGE, object, pool)), page))
    }

    pub(crate) fn map_vdso(&mut self, vvar: &Arc<LiveFile>, elf: &[u8]) -> Result<Option<u64>, Errno> {
        assert!(elf.len() <= PAGE as usize);
        // Don't displace any program segment, including unusual fixed ELFs.
        if !self.vmas.free(DATA, CODE + PAGE) { return Ok(None); }
        self.mmap_live(DATA, PAGE, READ, true, vvar.clone(), 0, false)?;
        self.map_elf(CODE, CODE + PAGE, READ | EXEC)?;
        self.populate(CODE, elf)?;
        Ok(Some(CODE))
    }
}

impl OwnedPage {
    pub(crate) fn vvar_address(&self) -> usize { self.addr() as usize }
}

#[cfg(test)]
#[test]
fn data_is_read_only_and_shared_across_fork_without_overwriting_elf_segments() {
    let mut parent = Mm::new(24 * PAGE as usize).unwrap();
    let (mapping, mut page) = parent.new_vvar().unwrap();
    assert_eq!(parent.map_vdso(&mapping, b"ELF"), Ok(Some(CODE)));
    parent.fault(DATA, READ).unwrap();
    assert_eq!(parent.map_vdso(&mapping, b"another ELF"), Ok(None));
    let mut child = parent.fork().unwrap();
    assert_eq!(child.mprotect(DATA, PAGE, READ | WRITE), Err(crate::abi::EACCES));
    assert_eq!(child.copy_out(DATA, b"guest"), Err(abi::EFAULT.into()));
    page.write(0, b"kernel"); // neither address space has a run lease here
    let mut bytes = [0; 6];
    child.copy_in(DATA, &mut bytes).unwrap();
    assert_eq!(&bytes, b"kernel");
    parent.copy_in(CODE, &mut bytes[..3]).unwrap();
    assert_eq!(&bytes[..3], b"ELF");
}
