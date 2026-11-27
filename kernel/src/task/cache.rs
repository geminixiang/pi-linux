use super::*;
use std::collections::VecDeque;

type ImageKey = (crate::mm::FileId, Option<crate::mm::FileId>);
pub(super) type Arena = Arc<xl::CacheOwner>;

#[derive(Default)]
pub(super) struct Caches {
    idle: VecDeque<(ImageKey, Arena)>,
}

fn key<M>(image: &loader::Image<M>) -> ImageKey { (image.key, image.interp_key) }
pub(super) fn matches<M, N>(a: &loader::Image<M>, b: &loader::Image<N>) -> bool { key(a) == key(b) }

impl Caches {
    pub fn take(&mut self, image: &loader::Image) -> Option<Arena> {
        let i = self.idle.iter().position(|(id, _)| *id == key(image))?;
        self.idle.remove(i).map(|(_, cache)| cache)
    }

    pub fn save(&mut self, task: &Task, space: &space::Space) {
        if !space.exclusive_arena() { return; }
        let saved = unsafe { xl::xl_cache_snapshot(task.state.cpu.as_ptr()) };
        if let Some(trace) = space.arena.memory_trace() {
            let cache = space.arena.as_ptr();
            let pages = unsafe { xl::xl_cache_saved_pages(cache, std::ptr::null_mut(), 0) };
            trace.record(format_args!("snapshot\t{cache:p}\t{saved}\t{pages}"));
        }
        if saved == 0 { return; }
        let id = key(&task.image);
        self.idle.retain(|(other, _)| *other != id);
        if self.idle.len() == 8 { self.idle.pop_front(); }
        self.idle.push_back((id, space.arena.clone()));
    }

    pub fn clear_idle(&mut self) { self.idle.clear(); }
}

impl space::Space {
    pub(super) fn exclusive_arena(&self) -> bool {
        self.cpus.len() == 1 && Arc::strong_count(&self.arena) == 1
    }

    pub(super) fn reuse(&mut self, task: &Task) {
        let cache = self.arena.as_ptr();
        // Idle arenas predate the mm. Fault in translated pages before asking C
        // to validate full bytes and restore CODE protection for direct chains.
        let len = unsafe { xl::xl_cache_saved_pages(cache, std::ptr::null_mut(), 0) };
        let mut pages = vec![0; len];
        unsafe { xl::xl_cache_saved_pages(cache, pages.as_mut_ptr(), pages.len()); }
        let mut faulted = 0;
        let mut first = None;
        let mut mm = self.mm.lock();
        for va in pages {
            if let Err(errno) = mm.fault(va, crate::mm::EXEC) {
                faulted += 1;
                first.get_or_insert((va, errno));
            }
        }
        drop(mm);
        let hit = unsafe { xl::xl_cache_reuse(task.state.cpu.as_ptr()) };
        if let Some(trace) = self.arena.memory_trace() {
            if let Some((va, errno)) = first { trace.record(format_args!("reuse_faults\t{cache:p}\t{faulted}\t{va:#x}\t{errno}")); }
            trace.record(format_args!("reuse\t{cache:p}\t{hit}"));
        }
    }
}

pub(super) fn fresh(dual: bool, profile: bool, trace: Option<&Arc<profile::memory::MemoryTrace>>, counted: bool) -> Result<Arena, i32> {
    let mut arena = xl::CacheOwner::new(dual)?;
    unsafe { xl::xl_cache_set_regprof(arena.as_ptr(), profile.into()); }
    if counted { arena.enable_counts(); }
    if let Some(trace) = trace.filter(|t| t.records_events()) { arena.watch(trace); }
    Ok(Arc::new(arena))
}
