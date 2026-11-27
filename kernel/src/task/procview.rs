use super::*;
use crate::fs::ProcInfo;

pub(super) fn command_name(path: &[u8]) -> Vec<u8> {
    let base = path.rsplit(|&b| b == b'/').find(|n| !n.is_empty()).unwrap_or_default();
    base[..base.len().min(15)].to_vec()
}

impl Kernel {
    pub(super) fn update_proc(&mut self, pid: u32) {
        let Some(table) = self.fs.proc_table() else { return; };
        let Some(p) = self.procs.get(&pid) else { table.remove(&pid); return; };
        let threads = p.tids.iter().filter(|tid| !self.threads[tid].dying).count().max(1);
        let creds = &p.syscalls.creds;
        let (sig_ignore, sig_catch) = p.actions.disposition_masks();
        table.insert(pid, ProcInfo {
            ppid: p.ppid, pgid: p.group, sid: p.session, threads,
            uid: creds.uid, gid: creds.gid, groups: creds.groups.clone(), sig_ignore, sig_catch,
            comm: p.comm.clone(), exe: p.exe.clone(), cmdline: p.cmdline.clone(), auxv: p.auxv.clone(), zombie: p.zombie.is_some(), started: p.started,
        });
    }

    pub(super) fn reap_proc_view(&mut self) {
        if let Some(table) = self.fs.proc_table() {
            table.retain(|pid, p| {
                if let Some(current) = self.procs.get(pid) { p.ppid = current.ppid; true } else { false }
            });
        }
    }
}
