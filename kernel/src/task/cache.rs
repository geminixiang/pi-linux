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
        if space.exclusive_arena() && snapshot(task, &space.arena) { self.insert(task, space.arena.clone()); }
    }

    pub fn insert(&mut self, task: &Task, arena: Arena) {
        let id = key(&task.image);
        self.idle.retain(|(other, _)| *other != id);
        if self.idle.len() == 8 { self.idle.pop_front(); }
        self.idle.push_back((id, arena));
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
        // SAFETY: with no buffer C only counts; the arena is this space's, and its one task
        // is in execve (no runner).
        let len = unsafe { xl::xl_cache_saved_pages(cache, std::ptr::null_mut(), 0) };
        let mut pages = vec![0; len];
        // SAFETY: C writes at most pages.len() words to `pages`.
        unsafe { xl::xl_cache_saved_pages(cache, pages.as_mut_ptr(), pages.len()); }
        let mut faulted = 0;
        let mut first = None;
        let mut mm = self.mm.lock();
        for va in pages {
            if let Err(fault) = mm.fault(va, crate::mm::EXEC) {
                faulted += 1;
                first.get_or_insert((va, fault.for_kernel())); // the trace column is an errno
            }
        }
        drop(mm);
        // SAFETY: the task is the caller, in execve, bound to this arena (`Task::state`).
        let hit = unsafe { xl::xl_cache_reuse(task.state.cpu.as_ptr()) };
        if let Some(trace) = self.arena.memory_trace() {
            if let Some((va, errno)) = first { trace.record(format_args!("reuse_faults\t{cache:p}\t{faulted}\t{va:#x}\t{errno}")); }
            trace.record(format_args!("reuse\t{cache:p}\t{hit}"));
        }
    }
}

/// Snapshot the arena of a task that alone owns it, for reuse by the next
/// image with the same key. Needs no lock: nobody else can reach the arena
/// (A2 of docs/kernel-lock.md takes it outside the kernel lock at exit).
pub(super) fn snapshot(task: &Task, arena: &Arena) -> bool {
    // SAFETY: the task alone owns the arena (above) and is not running.
    let saved = unsafe { xl::xl_cache_snapshot(task.state.cpu.as_ptr()) };
    if let Some(trace) = arena.memory_trace() {
        let cache = arena.as_ptr();
        // SAFETY: with no buffer C only counts.
        let pages = unsafe { xl::xl_cache_saved_pages(cache, std::ptr::null_mut(), 0) };
        trace.record(format_args!("snapshot\t{cache:p}\t{saved}\t{pages}"));
    }
    saved != 0
}

pub(super) fn fresh(dual: bool, profile: bool, trace: Option<&Arc<profile::memory::MemoryTrace>>, counted: bool) -> Result<Arena, Errno> {
    let mut arena = xl::CacheOwner::new(dual)?;
    // SAFETY: a new arena, before any CPU is bound to it.
    unsafe { xl::xl_cache_set_regprof(arena.as_ptr(), profile.into()); }
    if counted { arena.enable_counts(); }
    if let Some(mix) = profile::xlat::tags(counted).filter(|_| !profile) {
        // SAFETY: as above.
        unsafe { xl::xl_cache_enable_tags(arena.as_ptr(), mix.into()); }
    }
    if let Some(trace) = trace.filter(|t| t.records_events()) { arena.watch(trace); }
    Ok(Arc::new(arena))
}
