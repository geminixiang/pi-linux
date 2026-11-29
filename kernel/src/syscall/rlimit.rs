use super::*;

pub(crate) const DATA: usize = 2;
pub(crate) const NOFILE: usize = 7;
const COUNT: usize = 16;
const INFINITY: u64 = u64::MAX;
pub(super) const FD_LIMIT: u64 = 1024;
// Linux's hard limit under systemd and in Docker; Node raises its soft limit to it.
const FD_HARD_LIMIT: u64 = 524_288;

#[derive(Clone, Copy)]
struct Limit { soft: u64, hard: u64 }

#[derive(Clone)]
pub(crate) struct Limits([Limit; COUNT]);

impl Default for Limits {
    fn default() -> Self {
        let mut limits = [Limit { soft: INFINITY, hard: INFINITY }; COUNT];
        limits[3].soft = 8 << 20; // reserved stack
        limits[4].soft = 0; // no core files
        limits[NOFILE] = Limit { soft: FD_LIMIT, hard: FD_HARD_LIMIT };
        Self(limits)
    }
}

impl Limits {
    pub fn soft(&self, resource: usize) -> u64 { self.0[resource].soft }

    pub fn update(&mut self, mm: &mut Mm, resource: u64, new: u64, old: u64) -> Result<Change, Fail> {
        let resource = resource as u32 as usize;
        let slot = self.0.get_mut(resource).ok_or(EINVAL)?;
        let next = if new == 0 { None } else {
            let mut wire = [0; 16];
            mm.copy_in(new, &mut wire)?;
            let soft = u64::from_le_bytes(wire[..8].try_into().unwrap());
            let hard = u64::from_le_bytes(wire[8..].try_into().unwrap());
            if soft > hard { return Err(EINVAL.into()); }
            if hard > slot.hard { return Err(EPERM.into()); }
            Some(Limit { soft, hard })
        };
        let change = if old == 0 { Change::default() } else {
            let mut wire = [0; 16];
            wire[..8].copy_from_slice(&slot.soft.to_le_bytes());
            wire[8..].copy_from_slice(&slot.hard.to_le_bytes());
            mm.copy_out(old, &wire)?
        };
        if let Some(next) = next { *slot = next; }
        Ok(change)
    }
}
