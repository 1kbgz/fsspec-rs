#![allow(dead_code)]

use pyo3::prelude::*;
use pyo3::types::PyDict;

mod backend;
mod git;
mod io;
mod local;
mod memory;
#[cfg(not(target_arch = "wasm32"))]
mod objects;
mod registry;
#[cfg(not(target_arch = "wasm32"))]
mod s3;
mod types;
#[cfg(not(target_arch = "wasm32"))]
mod watch;
mod wrapper;

pub use local::{RustLocalFile, RustLocalFs};
pub use memory::{RustMemoryFile, RustMemoryFs};
#[cfg(not(target_arch = "wasm32"))]
pub use s3::{RustS3File, RustS3Fs};
pub use types::{PyFileInfo, PyFileType};

#[pymodule]
fn fsspec_rs(py: Python, m: &Bound<PyModule>) -> PyResult<()> {
    #[cfg(not(target_arch = "wasm32"))]
    m.add_class::<watch::RustPathWatch>()?;
    m.add_class::<io::PyValidator>()?;
    m.add_class::<io::PyMatch>()?;
    m.add_class::<io::PyMissing>()?;
    m.add_class::<io::PyReadResult>()?;
    m.add_class::<io::PyRangeReadResult>()?;
    m.add_class::<io::PyWriteResult>()?;
    m.add_class::<io::PyIoCapabilities>()?;
    m.add("ConflictError", py.get_type::<io::ConflictError>())?;
    m.add("GapError", py.get_type::<io::GapError>())?;
    m.add("UnavailableError", py.get_type::<io::UnavailableError>())?;
    m.add("CorruptError", py.get_type::<io::CorruptError>())?;
    m.add("CancelledError", py.get_type::<io::CancelledError>())?;
    m.add(
        "UnknownOutcomeError",
        py.get_type::<io::UnknownOutcomeError>(),
    )?;

    // Core types
    m.add_class::<PyFileType>()?;
    m.add_class::<PyFileInfo>()?;

    m.add_class::<git::RustGitFs>()?;
    m.add_class::<git::RustGitFile>()?;

    // Local filesystem
    m.add_class::<RustLocalFs>()?;
    m.add_class::<RustLocalFile>()?;

    // In-memory filesystem
    m.add_class::<RustMemoryFs>()?;
    m.add_class::<RustMemoryFile>()?;

    #[cfg(not(target_arch = "wasm32"))]
    {
        m.add_class::<RustS3Fs>()?;
        m.add_class::<objects::RustS3ObjectStore>()?;
        m.add_class::<RustS3File>()?;
    }

    // Add error types as module attributes
    let errors = PyDict::new(py);
    errors.set_item("NotFound", "NotFound")?;
    errors.set_item("PermissionDenied", "PermissionDenied")?;
    errors.set_item("AlreadyExists", "AlreadyExists")?;
    errors.set_item("NotADirectory", "NotADirectory")?;
    errors.set_item("IsADirectory", "IsADirectory")?;
    m.add("error_codes", errors)?;

    m.add_function(wrap_pyfunction!(registry::_resolve_native, m)?)?;
    m.add_function(wrap_pyfunction!(protocols, m)?)?;
    m.add_function(wrap_pyfunction!(storage_options_schema, m)?)?;
    m.add_function(wrap_pyfunction!(linked_to_libfsspec, m)?)?;

    // In a Python process every fsspec backend is reachable from the registry.
    backend::install_python_fallback().map_err(types::fs_error_to_pyerr)?;

    Ok(())
}

/// The protocols in the registry this extension uses, sorted.
#[pyfunction]
fn protocols() -> PyResult<Vec<String>> {
    backend::protocols().map_err(types::fs_error_to_pyerr)
}

#[pyfunction]
fn storage_options_schema(protocol: &str) -> PyResult<Option<String>> {
    backend::storage_options_schema(protocol).map_err(types::fs_error_to_pyerr)
}

/// Whether the extension reaches the backends through the shared libfsspec
/// rather than its own copy.
#[pyfunction]
fn linked_to_libfsspec() -> bool {
    backend::LINKED_TO_LIBFSSPEC
}
