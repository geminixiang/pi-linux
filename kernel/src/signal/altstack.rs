use super::*;

const ONSTACK: u32 = 1;
const DISABLE: u32 = 2;
const AUTODISARM: u32 = 1 << 31;
const MIN_STACK: u64 = 5120; // Linux arm64 MINSIGSTKSZ

#[derive(Clone, Copy, Default)]
pub(super) struct AltStack {
    base: u64,
    size: u64,
    flags: u32,
}

impl AltStack {
    fn on_stack(self, sp: u64) -> bool { self.size != 0 && sp > self.base && sp - self.base <= self.size }
    pub(super) fn top(self, sp: u64, use_alt: bool) -> u64 {
        if use_alt && self.size != 0 && !self.on_stack(sp) { self.base + self.size } else { sp }
    }
    pub(super) fn disarm(self) -> Self { if self.flags & AUTODISARM != 0 { Self::default() } else { self } }
    pub(super) fn encode(self, sp: u64) -> [u8; 24] {
        let mut bytes = [0; 24];
        put(&mut bytes, 0, self.base);
        let flags = if self.size == 0 { DISABLE } else if self.flags != 0 { self.flags } else if self.on_stack(sp) { ONSTACK } else { 0 };
        bytes[8..12].copy_from_slice(&flags.to_le_bytes());
        put(&mut bytes, 16, self.size);
        bytes
    }
    pub(super) fn decode(bytes: &[u8], restore: bool) -> Result<Self, Errno> {
        let flags = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) & if restore { !ONSTACK } else { u32::MAX };
        if flags == DISABLE { return Ok(Self::default()); }
        if flags & !AUTODISARM != 0 { return Err(abi::EINVAL); }
        let base = word(bytes, 0);
        let size = word(bytes, 16);
        if size < MIN_STACK { return Err(abi::ENOMEM); }
        if base.checked_add(size).is_none() { return Err(abi::EINVAL); }
        Ok(Self { base, size, flags })
    }
}

impl Signals {
    pub(crate) fn sigaltstack(&mut self, mm: &mut Mm, sp: u64, new: u64, old: u64) -> Result<Change, Fail> {
        let next = if new == 0 { self.altstack } else {
            if self.altstack.on_stack(sp) && self.altstack.flags & AUTODISARM == 0 { return Err(abi::EPERM.into()); }
            let mut wire = [0; 24];
            mm.copy_in(new, &mut wire)?;
            AltStack::decode(&wire, false)?
        };
        let change = if old == 0 { Change::default() } else { mm.copy_out(old, &self.altstack.encode(sp))? };
        self.altstack = next;
        Ok(change)
    }
}
