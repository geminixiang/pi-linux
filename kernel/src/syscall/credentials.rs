use super::*;

const KEEP: u32 = u32::MAX;

/// Synthetic guest IDs, never host credentials. File permission enforcement
/// is independent of this state and remains deferred.
#[derive(Clone, Default)]
pub(crate) struct Credentials {
    pub(crate) uid: [u32; 3], // real, effective, saved
    pub(crate) gid: [u32; 3],
    pub(crate) groups: Arc<[u32]>,
    /// prctl PR_SET_NO_NEW_PRIVS: one-way, kept by fork and execve.
    pub(crate) no_new_privs: bool,
    /// prctl PR_SET_DUMPABLE 0; execve makes the process dumpable again.
    pub(crate) undumpable: bool,
    /// prctl PR_SET_KEEPCAPS; execve clears it.
    pub(crate) keep_caps: bool,
}

impl Credentials {
    pub(super) fn call(&mut self, mm: &mut Mm, nr: u64, [a, b, c, ..]: [u64; 6]) -> IoResult {
        let privileged = self.uid[1] == 0;
        match nr {
            GETUID | GETEUID | GETGID | GETEGID => {
                let value = match nr { GETUID => self.uid[0], GETEUID => self.uid[1], GETGID => self.gid[0], _ => self.gid[1] };
                return Ok((value.into(), Change::default()));
            }
            GETRESUID | GETRESGID => {
                let ids = if nr == GETRESUID { self.uid } else { self.gid }.map(u32::to_le_bytes);
                let change = io::copy_outputs(mm, [(a, ids[0].as_slice()), (b, &ids[1]), (c, &ids[2])].into_iter())?;
                return Ok((0, change));
            }
            GETGROUPS => {
                let size = a as i32;
                let count = self.groups.len();
                if size < 0 || size != 0 && (size as usize) < count { return Err(EINVAL.into()); }
                if size == 0 || count == 0 { return Ok((count as u64, Change::default())); }
                let wire: Vec<_> = self.groups.iter().flat_map(|g| g.to_le_bytes()).collect();
                return Ok((count as u64, mm.copy_out(b, &wire)?));
            }
            SETGROUPS => {
                if !privileged { return Err(EPERM.into()); }
                if a > 65536 { return Err(EINVAL.into()); }
                let mut wire = io::buffer(a as usize * 4)?;
                mm.copy_in(b, &mut wire)?;
                let mut groups: Vec<_> = wire.chunks_exact(4).map(|g| u32::from_le_bytes(g.try_into().unwrap())).collect();
                if groups.contains(&KEEP) { return Err(EINVAL.into()); }
                groups.sort_unstable();
                self.groups = groups.into();
            }
            _ => {
                let ids = if matches!(nr, SETUID | SETREUID | SETRESUID) { &mut self.uid } else { &mut self.gid };
                let [real, effective, saved] = *ids;
                let (a, b, c) = (a as u32, b as u32, c as u32);
                match nr {
                    SETUID | SETGID => {
                        if a == KEEP { return Err(EINVAL.into()); }
                        if privileged { *ids = [a; 3]; }
                        else if a == real || a == saved { ids[1] = a; }
                        else { return Err(EPERM.into()); }
                    }
                    SETREUID | SETREGID => {
                        if !privileged && (a != KEEP && a != real && a != effective || b != KEEP && !ids.contains(&b)) {
                            return Err(EPERM.into());
                        }
                        if a != KEEP { ids[0] = a; }
                        if b != KEEP { ids[1] = b; }
                        if a != KEEP || b != KEEP && b != real { ids[2] = ids[1]; }
                    }
                    SETRESUID | SETRESGID => {
                        let new = [a, b, c];
                        if !privileged && new.iter().any(|n| *n != KEEP && !ids.contains(n)) { return Err(EPERM.into()); }
                        for (old, n) in ids.iter_mut().zip(new) { if n != KEEP { *old = n; } }
                    }
                    _ => unreachable!(),
                }
            }
        }
        Ok((0, Change::default()))
    }
}
