//! Python's generic adapter for a filesystem in the native registry.
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

use fsspec_rs::types::{OpenMode, OpenOptions};
use fsspec_rs::{CacheType, FsOptions, SharedFileSystem};
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::types::{fs_error_to_pyerr, PyFileInfo};
use crate::wrapper::{file_class, filesystem_methods};

file_class!(RegistryFile, "_RegistryFile");

#[pyclass(name = "_RegistryFs")]
pub struct RegistryFs {
    inner: SharedFileSystem,
}

#[pymethods]
impl RegistryFs {
    fn unstrip_protocol(&self, path: &str) -> String {
        self.inner.unstrip_protocol(path)
    }
}

filesystem_methods!(RegistryFs, RegistryFile);

#[pyfunction]
pub fn _resolve_native(
    py: Python<'_>,
    url: &str,
    options: FsOptions,
) -> PyResult<(RegistryFs, String)> {
    let (inner, path) = py
        .detach(|| crate::backend::url_to_fs(url, &options))
        .map_err(fs_error_to_pyerr)?;
    Ok((RegistryFs { inner }, path))
}
