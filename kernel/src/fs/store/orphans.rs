use crate::abi::Errno;
use super::{StoreFs, disk::sync_dir, table::{DIR, FILE}};
use crate::host::map_error;
use std::{collections::BTreeSet, io::ErrorKind};

impl StoreFs {
    // Caller has synced data and the journal, or is recovering a clean snapshot.
    // A crash before checkpoint replays the orphan marker and retries deletion.
    pub(super) fn reap_orphans(&mut self) -> Result<u64, Errno> {
        let pending = self.table.orphans();
        if pending.is_empty() { return Ok(0); }
        let mut keep = BTreeSet::new();
        let pins = self.pins.get_mut();
        for &ino in pending {
            if !pins.get(&ino).is_some_and(|pin| pin.strong_count() != 0) { continue; }
            // A directory handle or cwd can still traverse "..". Retain its
            // orphaned ancestors even if no separate handle owns them.
            let mut at = ino;
            while pending.contains(&at) && keep.insert(at) {
                let attr = self.table.attr(at)?;
                if attr.kind() != DIR { break; }
                at = attr.parent;
            }
        }
        let mut buckets = BTreeSet::new();
        let mut removed = 0;
        let ready: Vec<_> = pending.difference(&keep).copied().collect();
        for &ino in &ready {
            if self.table.attr(ino)?.kind() != FILE { continue; }
            match self.rm_object(ino) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == ErrorKind::NotFound => {},
                Err(e) => return Err(map_error(e)),
            }
            buckets.insert(ino & 255);
        }
        for shard in buckets {
            // ENOENT from remove_file may be a previous interrupted reap. Sync
            // its directory too before a new checkpoint forgets the inode.
            match sync_dir(&self.bucket(shard)) {
                Ok(()) => {},
                Err(e) if e.kind() == ErrorKind::NotFound => {},
                Err(e) => return Err(map_error(e)),
            }
        }
        self.pruned |= !ready.is_empty();
        for ino in ready {
            self.table.forget_orphan(ino);
            self.pins.get_mut().remove(&ino);
            self.live.get_mut().remove(&ino);
        }
        Ok(removed)
    }
}
