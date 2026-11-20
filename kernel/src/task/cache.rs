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
        if unsafe { xl::xl_cache_snapshot(task.state.cpu.as_ptr()) } == 0 { return; }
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
        for va in pages { let _ = self.mm.fault(va, crate::mm::EXEC); }
        unsafe { xl::xl_cache_reuse(task.state.cpu.as_ptr()); }
    }
}

pub(super) fn fresh(dual: bool, profile: bool) -> Result<Arena, i32> {
    let arena = Arc::new(xl::CacheOwner::new(dual)?);
    unsafe { xl::xl_cache_set_regprof(arena.as_ptr(), profile.into()); }
    Ok(arena)
}
