use super::*;
use std::collections::VecDeque;

type ImageKey = (crate::mm::FileId, Option<crate::mm::FileId>);
pub(super) type Arena = Arc<xl::CacheOwner>;

#[derive(Default)]
pub(super) struct Caches {
    idle: VecDeque<(ImageKey, Arena)>,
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
            // Flush only after detaching from an arena another mm may be running.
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
