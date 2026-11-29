use super::{StoreFs, table::*};
use crate::{abi::{self, Errno}, host::map_error};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

impl Table {
    pub(super) fn validate(&self) -> Result<(), Errno> {
        let root = self.attr(ROOT).map_err(|_| abi::EIO)?;
        if root.kind() != DIR || root.parent != ROOT || root.links < 2 { return Err(abi::EIO); }
        let mut seen = BTreeSet::from([ROOT]);
        let mut refs = BTreeMap::<u64, u64>::new();
        let mut pending = vec![ROOT];
        while let Some(dir) = pending.pop() {
            let node = &self.nodes[&dir];
            let mut children = 0u64;
            for (name, &ino) in &node.names {
                check_name(name).map_err(|_| abi::EIO)?;
                let a = self.attr(ino).map_err(|_| abi::EIO)?;
                if a.kind() == DIR {
                    if a.parent != dir || !seen.insert(ino) { return Err(abi::EIO); }
                    pending.push(ino);
                    children += 1;
                } else { *refs.entry(ino).or_default() += 1; }
            }
            if u64::from(node.attr.links) != 2 + children { return Err(abi::EIO); }
        }
        for (&ino, n) in &self.nodes {
            let a = &n.attr;
            if a.mode & !0o177777 != 0 || a.size > i64::MAX as u64
                || a.times.iter().any(|&(_, ns)| !(0..1_000_000_000).contains(&ns)) { return Err(abi::EIO); }
            if a.kind() == DIR {
                if !a.target.is_empty() || a.size != 0 || !seen.contains(&ino) && (a.links != 0 || !n.names.is_empty()) {
                    return Err(abi::EIO);
                }
            } else {
                if !n.names.is_empty() || a.parent != 0 || refs.remove(&ino).unwrap_or(0) != u64::from(a.links) {
                    return Err(abi::EIO);
                }
                match a.kind() {
                    LINK if a.size == a.target.len() as u64 && !a.target.is_empty()
                        && !a.target.contains(&0) && a.target.len() < abi::PATH_MAX => {},
                    FILE if a.target.is_empty() => {},
                    0o010000 | 0o020000 | 0o060000 | 0o140000 if a.target.is_empty() && a.size == 0 => {},
                    _ => return Err(abi::EIO),
                }
            }
        }
        Ok(())
    }
}

impl StoreFs {
    pub(super) fn unreferenced_objects(&self) -> Result<Vec<PathBuf>, Errno> {
        let mut garbage = Vec::new();
        for bucket in self.disk.obj.read_dir().map_err(map_error)? {
            let bucket = bucket.map_err(map_error)?;
            if !bucket.file_type().map_err(map_error)?.is_dir() { return Err(abi::EIO); }
            for file in bucket.path().read_dir().map_err(map_error)? {
                let file = file.map_err(map_error)?;
                if !file.file_type().map_err(map_error)?.is_file() { return Err(abi::EIO); }
                let name = file.file_name();
                let ino = name.to_str().and_then(|n| u64::from_str_radix(n, 16).ok()).ok_or(abi::EIO)?;
                if self.object_path(ino) != file.path() { return Err(abi::EIO); }
                if self.table.attr(ino).is_err() { garbage.push(file.path()); }
                else if self.table.attr(ino)?.kind() != FILE { return Err(abi::EIO); }
            }
        }
        Ok(garbage)
    }
}
