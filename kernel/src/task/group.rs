use super::*;
use crate::abi::*;

impl Kernel {
    pub(super) fn groups(&mut self, caller: u32, nr: u64, a: i32, b: i32) -> Result<u32, Errno> {
        let id = if a == 0 { caller } else { a as u32 };
        let group = self.procs[&caller].group;
        let session = self.procs[&caller].session;
        match nr {
            GETPGID => Ok(self.procs.get(&id).ok_or(ESRCH)?.group),
            GETSID => Ok(self.procs.get(&id).ok_or(ESRCH)?.session),
            SETSID => {
                if self.procs.values().any(|p| p.group == caller) { return Err(EPERM); }
                let p = self.procs.get_mut(&caller).unwrap();
                p.group = caller;
                p.session = caller;
                self.update_proc(caller);
                Ok(caller)
            }
            SETPGID => {
                if a < 0 || b < 0 { return Err(EINVAL); }
                let p = self.procs.get(&id).ok_or(ESRCH)?;
                if id != caller && p.ppid != caller { return Err(ESRCH); }
                if p.session != session || id == session { return Err(EPERM); }
                if id != caller && p.execed { return Err(EACCES); }
                let destination = if b == 0 { id } else { b as u32 };
                if destination != id && !self.procs.values().any(|p| p.group == destination && p.session == session) {
                    return Err(EPERM);
                }
                self.procs.get_mut(&id).unwrap().group = destination;
                self.update_proc(id);
                Ok(0)
            }
            KILL => {
                if !(0..=64).contains(&b) { return Err(EINVAL); }
                let mut targets = Vec::new();
                for (&id, p) in &self.procs {
                    let matches = match a {
                        ..=-2 => p.group == a.unsigned_abs(),
                        -1 => id > 1 && id != caller,
                        0 => p.group == group,
                        _ => id == a as u32,
                    };
                    if !matches { continue; }
                    targets.push(id);
                }
                if targets.is_empty() { return Err(ESRCH); }
                if b != 0 {
                    for pid in targets { self.post_process(pid, Event::user(b as u8, caller)); }
                }
                Ok(0)
            }
            _ => unreachable!(),
        }
    }
}