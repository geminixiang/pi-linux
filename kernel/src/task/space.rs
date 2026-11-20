use super::*;
use crate::mm::Mm;
use std::ops::{Index, IndexMut};

/// Stable across vfork and independent of the process and the arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SpaceId(u64);

pub(super) struct Space {
    pub mm: Mm,
    pub arena: cache::Arena,
    pub cpus: BTreeMap<u32, Arc<xl::State>>,
}

#[derive(Default)]
pub(super) struct Spaces {
    next: u64,
    by_id: BTreeMap<SpaceId, Space>,
}

impl Spaces {
    pub fn insert(&mut self, mm: Mm, arena: cache::Arena) -> SpaceId {
        let id = SpaceId(self.next);
        self.next = self.next.checked_add(1).unwrap();
        self.by_id.insert(id, Space { mm, arena, cpus: BTreeMap::new() });
        id
    }

    pub fn remove_task(&mut self, id: SpaceId, tid: u32) {
        let space = &mut self[id];
        space.cpus.remove(&tid).unwrap();
        if space.cpus.is_empty() { self.by_id.remove(&id); }
    }

    pub fn remove_failed_task(&mut self, tid: u32) {
        if let Some((&id, _)) = self.by_id.iter().find(|(_, space)| space.cpus.contains_key(&tid)) {
            self.remove_task(id, tid);
        }
    }
}

impl Index<SpaceId> for Spaces {
    type Output = Space;
    fn index(&self, id: SpaceId) -> &Space { &self.by_id[&id] }
}

impl IndexMut<SpaceId> for Spaces {
    fn index_mut(&mut self, id: SpaceId) -> &mut Space { self.by_id.get_mut(&id).unwrap() }
}

impl Space {
    pub fn attach(&mut self, tid: u32, task: &Task, regs: xl::Cpu) {
        let cpu = task.state.cpu.as_ptr();
        let (base, len) = self.mm.pool_bounds();
        unsafe {
            *cpu = regs;
            xl::xl_cpu_set_pool(cpu, base.cast(), len);
            xl::xl_cpu_bind(cpu, self.mm.root(), self.arena.as_ptr());
        }
        assert!(self.cpus.insert(tid, task.state.clone()).is_none());
    }

    // At this stage, vfork is the only way to share an mm, and its parent
    // parks until the child leaves. All CPUs of this mm are out of xl_run.
    pub fn flush(&mut self, change: Change, dual: bool, profile: bool) -> Result<(), i32> {
        if change.flush_code && Arc::strong_count(&self.arena) > 1 {
            let next = cache::fresh(dual, profile)?;
            for state in self.cpus.values() {
                unsafe { xl::xl_cpu_bind(state.cpu.as_ptr(), self.mm.root(), next.as_ptr()); }
            }
            self.mm.share_code(false);
            self.arena = next;
        } else {
            if change.flush_tlb {
                for state in self.cpus.values() { unsafe { xl::xl_tlb_flush(state.cpu.as_ptr()); } }
            }
            if change.flush_code { unsafe { xl::xl_cache_flush(self.arena.as_ptr()); } }
        }
        Ok(())
    }
}
