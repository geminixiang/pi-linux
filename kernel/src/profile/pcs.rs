//! Opt-in (`PL_WALL_PCS` with `PL_WALL_PROFILE`, macOS): where translated
//! code spends its time, by the host PC of each worker the sampler finds in
//! translated code. Arenas then tag each host word with what emitted it.
use super::xlat::TAGS;
use crate::xl;
use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

struct Hot { seconds: f64, tags: [f64; 16], words: u32, mix: [u16; 32] }

#[derive(Default)]
pub(crate) struct Pcs {
    tags: [f64; 16],
    symbols: HashMap<String, f64>,
    blocks: HashMap<(u64, u32), Hot>,
    unpublished: f64,
    unread: f64,
    moved: f64,
}

/// Guest instructions of a block: the second part of its static mix.
fn guest_insns(mix: &[u16; 32]) -> u32 {
    mix[16..24].iter().map(|&v| u32::from(v & 0xff) + u32::from(v >> 8)).sum()
}

impl Pcs {
    pub(crate) fn enabled() -> bool { super::xlat::tags(false) == Some(false) }

    /// `phase` was CODE when the sampler looked; a worker that has left
    /// translated code by the time its PC is read counts as moved.
    pub(crate) fn sample(&mut self, thread: &AtomicU32, phase: &AtomicUsize, share: f64) {
        let mut s = xl::Sample { pc: 0, guest_pc: 0, symbol: std::ptr::null(), tag: 0, words: 0, mix: [0; 32] };
        // SAFETY: C writes `s`, of this frame. A thread that has exited makes thread_get_state
        // fail (kind 0), not fault.
        let kind = unsafe { xl::xl_prof_sample(thread.load(Relaxed), &mut s) };
        if phase.load(Relaxed) & super::PHASE_MASK != super::CODE { self.moved += share; return; }
        match kind {
            1 => {
                let tag = (s.tag as usize).min(15);
                self.tags[tag] += share;
                if s.guest_pc == 0 { self.unpublished += share; return; }
                let hot = self.blocks.entry((s.guest_pc, s.words))
                    .or_insert_with(|| Hot { seconds: 0.0, tags: [0.0; 16], words: s.words, mix: s.mix });
                hot.seconds += share;
                hot.tags[tag] += share;
            }
            2 => {
                let name = if s.symbol.is_null() { "?".into() }
                    // SAFETY: a symbol name from dladdr: NUL-terminated, in an image that stays
                    // loaded (this library or the system's).
                    else { unsafe { std::ffi::CStr::from_ptr(s.symbol) }.to_string_lossy().into_owned() };
                *self.symbols.entry(name).or_default() += share;
            }
            _ => self.unread += share,
        }
    }

    pub(crate) fn write(&self, f: &mut impl Write) -> io::Result<()> {
        for (name, seconds) in TAGS.iter().zip(self.tags) {
            if seconds > 0.0 { writeln!(f, "pc_tag:{name}\t{seconds:.6}")?; }
        }
        let mut symbols: Vec<_> = self.symbols.iter().collect();
        symbols.sort_by(|a, b| b.1.total_cmp(a.1));
        for (name, seconds) in symbols { writeln!(f, "pc_symbol:{name}\t{seconds:.6}")?; }
        writeln!(f, "pc_unpublished\t{:.6}\npc_unread\t{:.6}\npc_moved\t{:.6}", self.unpublished, self.unread, self.moved)?;
        // Hot words per tag are the block's static mix; seconds per tag are sampled.
        writeln!(f, "# pc_block\tguest_pc\tseconds\tguest_insns\thot_words\tall_words\tsampled seconds per tag\tstatic hot words per tag")?;
        let mut blocks: Vec<_> = self.blocks.iter().collect();
        blocks.sort_by(|a, b| b.1.seconds.total_cmp(&a.1.seconds));
        let total: f64 = blocks.iter().map(|b| b.1.seconds).sum();
        let (mut covered, mut rows) = (0.0, 0);
        for ((pc, _), hot) in blocks {
            if rows >= 400 || covered > 0.8 * total { break; }
            covered += hot.seconds;
            rows += 1;
            let words: u32 = hot.mix[..16].iter().map(|&v| u32::from(v)).sum();
            let sampled: Vec<String> = hot.tags.iter().map(|s| format!("{s:.4}")).collect();
            let fixed: Vec<String> = hot.mix[..16].iter().map(u16::to_string).collect();
            writeln!(f, "pc_block\t{pc:#x}\t{:.6}\t{}\t{words}\t{}\t{}\t{}", hot.seconds, guest_insns(&hot.mix),
                hot.words, sampled.join(","), fixed.join(","))?;
        }
        Ok(())
    }
}
