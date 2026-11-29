use super::*;
use crate::abi::{EAGAIN, EINVAL};

pub(super) const CLONE_THREAD: u64 = 0x0001_0000;
const CLONE_VM: u64 = 0x100;
const CLONE_FS: u64 = 0x200;
const CLONE_FILES: u64 = 0x400;
const CLONE_SIGHAND: u64 = 0x800;
const CLONE_SYSVSEM: u64 = 0x0004_0000;
const CLONE_SETTLS: u64 = 0x0008_0000;
const CLONE_PARENT_SETTID: u64 = 0x0010_0000;
const CLONE_CHILD_CLEARTID: u64 = 0x0020_0000;
const CLONE_DETACHED: u64 = 0x0040_0000;
const CLONE_CHILD_SETTID: u64 = 0x0100_0000;
const REQUIRED: u64 = CLONE_VM | CLONE_FILES | CLONE_SIGHAND | CLONE_THREAD;
const ALLOWED: u64 = REQUIRED | CLONE_FS | CLONE_SYSVSEM | CLONE_SETTLS | CLONE_PARENT_SETTID
    | CLONE_CHILD_CLEARTID | CLONE_DETACHED | CLONE_CHILD_SETTID;

impl Kernel {
    pub(super) fn exit_status(&self, pid: u32, tid: u32) -> Option<i32> {
        if self.stopping || self.threads[&tid].dying { Some(i32::from(signal::SIGKILL)) } else { self.procs[&pid].group_exit }
    }
}

impl Instance {
    pub(super) fn exit_group(&self, k: &mut Kernel, pid: u32, status: i32) -> i32 {
        let process = k.procs.get_mut(&pid).unwrap();
        let status = *process.group_exit.get_or_insert(status);
        for tid in &process.tids { k.threads[tid].kick(); }
        self.wake.notify_all();
        status
    }

    pub(super) fn clone_thread(self: &Arc<Self>, k: &mut Kernel, tid: u32, parent: &Task,
        [flags, stack, ptid, tls, ctid, _]: [u64; 6]) -> Result<u32, Errno> {
        if flags & REQUIRED != REQUIRED || flags & !ALLOWED != 0 || stack == 0 { return Err(EINVAL); }
        if self.regprof || !k.has_task_capacity(self.config.max_tasks) { return Err(EAGAIN); }
        let child = k.next_pid;
        let next = child.checked_add(1).filter(|n| *n <= i32::MAX as u32).ok_or(EAGAIN)?;
        let pid = k.threads[&tid].pid;
        // SAFETY: `parent` is the calling task, in a system call: this worker, without a lease
        // (`Task::state`).
        let mut regs = unsafe { *parent.state.cpu.as_ptr() };
        regs.x[0] = 0;
        regs.sp = stack;
        if flags & CLONE_SETTLS != 0 { regs.tpidr = tls; }
        let task = Task { image: parent.image.clone(), state: Arc::new(xl::State::new(self.config.fault_guard)?),
            deadline: None, fifo_wait: None, clear_child_tid: if flags & CLONE_CHILD_CLEARTID != 0 { ctid } else { 0 } };
        let inst = self.clone();
        Self::worker(child).spawn(move || inst.run_task(child)).map_err(|_| EAGAIN)?;
        let space = &mut k.spaces[task.image.mm];
        let mut invalidation_failed = false;
        for ptr in [if flags & CLONE_PARENT_SETTID != 0 { ptid } else { 0 }, if flags & CLONE_CHILD_SETTID != 0 { ctid } else { 0 }] {
            if ptr == 0 { continue; }
            let stored = space.mm.lock().futex_store(ptr, child);
            if let Ok(change) = stored {
                invalidation_failed |= space.flush(change, self.config.dual, false, profile::stops::Cause::Syscall(abi::CLONE)).is_err();
            }
        }
        space.attach(child, pid, &task.state, regs);
        let parent = &k.threads[&tid];
        let mut thread = Thread::new(pid, child, task, parent.signals.fork(true), parent.comm);
        thread.sched = parent.sched;
        k.threads.insert(child, thread);
        k.procs.get_mut(&pid).unwrap().tids.insert(child);
        k.update_proc(pid);
        k.next_pid = next;
        if invalidation_failed { self.fail_locked(k, "failed to invalidate code after storing a clone TID".into()); }
        Ok(child)
    }

    pub(super) fn clear_tid(&self, k: &mut Kernel, task: &Task) {
        let id = task.image.mm;
        let addr = task.clear_child_tid;
        let space = &mut k.spaces[id];
        if addr == 0 || space.cpus.len() == 1 { return; }
        let stored = space.mm.lock().futex_store(addr, 0);
        let Ok(change) = stored else { return; };
        if space.flush(change, self.config.dual, self.regprof, profile::stops::Cause::ClearTid).is_err() {
            self.fail_locked(k, "failed to invalidate code after clearing a clone TID".into());
            return;
        }
        let key = space.mm.lock().futex_key(id.0, addr, false);
        if let Ok(key) = key && k.futexes.wake(key.key, 1, u32::MAX) != 0 {
            self.wake.notify_tids(&k.futexes.take_notify());
        }
    }
}
