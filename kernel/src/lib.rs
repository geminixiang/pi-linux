// Without the translator this crate is built for the independent kernel tests.
#![cfg_attr(not(feature = "xlat"), allow(dead_code, reason = "the task loop that calls most of the kernel needs the translator"))]
mod abi;
// The lint set is in Cargo.toml. The three expectations below are debts, not exemptions:
// they cover what clippy found in modules that other work held when the set was pinned
// (2026-11-29). Each fails the build once its module is clean; delete it then.
#[expect(clippy::collapsible_if, reason = "debt: fs/open.rs and fs/procfs.rs, to fix with the FIFO work landed")]
mod fs;
mod host;
mod loader;
#[expect(clippy::collapsible_if, clippy::manual_is_multiple_of, clippy::too_many_arguments, clippy::allow_attributes_without_reason,
    reason = "debt: mm/vma.rs, mm/change.rs and mm/mod.rs, to fix with the fault-path work landed")]
mod mm;
#[cfg(feature = "xlat")]
mod profile;
#[expect(clippy::collapsible_if, clippy::chunks_exact_to_as_chunks, clippy::type_complexity,
    reason = "debt: syscall/{mod,transfer,credentials,io,path,poll}.rs and syscall/socket, to fix with the FIFO work landed")]
mod syscall;
mod signal;
#[cfg(feature = "xlat")]
pub mod task;
#[cfg(feature = "xlat")]
mod xl;
#[cfg(feature = "xlat")]
mod api;

pub use fs::store::Recovery;

/// Replay and check a store while holding its exclusive lock. Repairs a torn
/// journal tail, unreferenced objects and lengths according to the journal.
pub fn fsck(path: &std::path::Path) -> Result<Recovery, i32> {
    fs::store::StoreFs::fsck(path)
}
