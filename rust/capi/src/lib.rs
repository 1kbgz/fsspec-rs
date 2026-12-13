//! C ABI for fsspec-rs: `libfsspec`.
//!
//! One copy of the registry and the built-in backends per process, reached
//! through the functions declared in `include/fsspec.h`. The types of that
//! header live in `fsspec_sys`, which consumers depend on; this crate
//! provides the implementations. Fallible entry points return `fsspec_status`
//! or, for typed object I/O, `fsspec_operation_status`; the message for the last failure on the calling thread
//! comes from `fsspec_last_error_message`. No panic crosses the boundary: a
//! panic is reported as `FSSPEC_OTHER`.
//!
//! Strings are passed in as UTF-8 pointer plus length. Memory handed out by
//! this library (`fsspec_bytes`, `fsspec_string`, info lists) comes from the
//! platform allocator and is freed with the matching `fsspec_*_free`
//! function, never with another allocator.

#![allow(clippy::missing_safety_doc)]
#![allow(non_camel_case_types)]

mod async_files;
mod async_io;
mod file;
mod filesystem;
mod memory;
mod objects;
mod options;
mod registry;
mod status;
mod watch;

#[cfg(test)]
mod tests;

pub use fsspec_sys::types::*;

pub use async_files::*;
pub use async_io::*;
pub use file::*;
pub use filesystem::*;
pub use memory::*;
pub use objects::*;
pub use options::*;
pub use registry::*;
pub use status::{
    fsspec_abi_version, fsspec_clear_last_error, fsspec_last_error_message, fsspec_set_last_error,
    FSSPEC_ABI_VERSION, FSSPEC_CANCELLED, FSSPEC_CONDITION_MATCH, FSSPEC_CONDITION_MISSING,
    FSSPEC_CONFLICT, FSSPEC_CORRUPT, FSSPEC_ERROR_KIND_MASK, FSSPEC_GAP, FSSPEC_RETRY_SAFE,
    FSSPEC_TIMEOUT, FSSPEC_UNAVAILABLE, FSSPEC_UNKNOWN_OUTCOME,
};
pub use watch::*;
