use super::*;
use std::collections::VecDeque;

type ImageKey = (crate::mm::FileId, Option<crate::mm::FileId>);
pub(super) type Arena = Arc<xl::CacheOwner>;

#[derive(Default)]
pub(super) struct Caches {
    idle: VecDeque<(ImageKey, Arena)>,
    waiting: BTreeMap<usize, VecDeque<u32>>,
}

fn key(image: &loader::Image) -> ImageKey { (image.key, image.interp_key) }
pub(super) fn matches(a: &loader::Image, b: &loader::Image) -> bool { key(a) == key(b) }

impl Caches {
    pub fn take(&mut self, image: &loader::Image) -> Option<Arena> {
        let i = self.idle.iter().position(|(id, _)| *id == key(image))?;
        self.idle.remove(i).map(|(_, cache)| cache)
    }

    pub fn save(&mut self, task: &Task) {
        if Arc::strong_count(&task.state.cache) != 1 { return; }
        if unsafe { xl::xl_cache_snapshot(task.state.cpu.as_ptr()) } == 0 { return; }
        let id = key(&task.image);
        self.idle.retain(|(other, _)| *other != id);
        if self.idle.len() == 8 { self.idle.pop_front(); }
        self.idle.push_back((id, task.state.cache.clone()));
    }

    pub fn clear_idle(&mut self) { self.idle.clear(); }
}

impl Task {
    pub(super) fn reuse(&mut self) {
        let cache = self.state.cache.as_ptr();
        // Idle arenas predate the mm. Fault in translated pages before asking C
        // to validate full bytes and restore CODE protection for direct chains.
        let len = unsafe { xl::xl_cache_saved_pages(cache, std::ptr::null_mut(), 0) };
        let mut pages = vec![0; len];
        unsafe { xl::xl_cache_saved_pages(cache, pages.as_mut_ptr(), pages.len()); }
        for va in pages { let _ = self.image.mm.fault(va, crate::mm::EXEC); }
        unsafe { xl::xl_cache_reuse(self.state.cpu.as_ptr()); }
    }

    pub(super) fn flush(&mut self, change: Change, dual: bool, profile: bool) -> Result<(), i32> {
        let cpu = self.state.cpu.as_ptr();
        if change.flush_code && Arc::strong_count(&self.state.cache) > 1 {
            // Neither flush nor patch a cache still owned by a sibling mm.
            self.state.cache = fresh(dual, profile)?;
            self.image.mm.share_code(false);
            self.bind(unsafe { *cpu });
        } else {
            unsafe {
                if change.flush_tlb { xl::xl_tlb_flush(cpu); }
                if change.flush_code { xl::xl_cache_flush(self.state.cache.as_ptr()); }
            }
        }
        Ok(())
    }
}

pub(super) fn fresh(dual: bool, profile: bool) -> Result<Arena, i32> {
    let arena = Arc::new(xl::CacheOwner::new(dual)?);
    unsafe { xl::xl_cache_set_regprof(arena.as_ptr(), profile.into()); }
    Ok(arena)
}

impl Instance {
    pub(super) fn lease<'a>(&self, mut k: std::sync::MutexGuard<'a, Kernel>, pid: u32, task: &Task)
        -> std::sync::MutexGuard<'a, Kernel> {
        let arena = task.state.cache.as_ptr().addr();
        let shared = Arc::strong_count(&task.state.cache) > 1;
        if shared {
            // The W^X fallback changes protections on the whole arena. Share
            // arenas, not simultaneous execution: FIFO handoff at safe points.
            k.caches.waiting.entry(arena).or_default().push_back(pid);
            loop {
                if k.stopping || k.procs[&pid].signals.ready() { break; }
                let owner = k.procs.values().find(|p| p.running.as_ref().is_some_and(|l| l.1 == arena));
                if owner.is_none() && k.caches.waiting[&arena].front() == Some(&pid) { break; }
                if let Some(p) = owner {
                    // If every newcomer kicked immediately, two waiting CPUs
                    // could hand off forever without entering translated code.
                    let until = p.running.as_ref().unwrap().2 + Duration::from_micros(200);
                    if Instant::now() < until { k = self.wait_until(k, until); continue; }
                    p.kick();
                }
                k = self.wait_lock(k);
            }
            let queue = k.caches.waiting.get_mut(&arena).unwrap();
            queue.retain(|&p| p != pid);
            if queue.is_empty() { k.caches.waiting.remove(&arena); }
            else if k.procs[&pid].signals.ready() { self.wake.notify_all(); }
        }
        if !k.stopping && !k.procs[&pid].signals.ready() {
            k.procs.get_mut(&pid).unwrap().running = Some(Lease(task.state.cpu.as_ptr(), arena, Instant::now()));
            if k.caches.waiting.contains_key(&arena) { self.wake.notify_all(); }
        }
        k
    }

    pub(super) fn unlease(&self, k: &mut Kernel, pid: u32) {
        if let Some(Lease(_, arena, _)) = k.procs.get_mut(&pid).unwrap().running.take() {
            if k.caches.waiting.contains_key(&arena) { self.wake.notify_all(); }
        }
    }
}
