// Without the translator this crate is built for the independent kernel tests.
#![cfg_attr(not(feature = "xlat"), allow(dead_code))]
mod abi;
mod fs;
mod host;
mod loader;
mod mm;
#[cfg(feature = "xlat")]
mod profile;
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
