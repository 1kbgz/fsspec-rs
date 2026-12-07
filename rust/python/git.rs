use fsspec_rs::{FileInfo, FsOptions, SharedFileSystem};
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::types::fs_error_to_pyerr;
use crate::wrapper::{byte_methods, file_class};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

file_class!(RustGitFile, "RustGitFile");

fn info_dict(py: Python<'_>, info: FileInfo) -> PyResult<Bound<'_, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("name", info.name)?;
    dict.set_item("type", info.file_type.to_string())?;
    dict.set_item("size", info.size)?;
    for (key, value) in info.extra {
        dict.set_item(key, value)?;
    }
    Ok(dict)
}

#[pyclass]
pub struct RustGitFs {
    inner: SharedFileSystem,
}

byte_methods!(RustGitFs);

#[pymethods]
impl RustGitFs {
    #[new]
    #[pyo3(signature = (path, r#ref, writable=false))]
    fn new(py: Python<'_>, path: String, r#ref: String, writable: bool) -> PyResult<Self> {
        if cfg!(target_arch = "wasm32") {
            return Err(pyo3::exceptions::PyNotImplementedError::new_err(
                "Git requires a native filesystem",
            ));
        }
        let options = FsOptions::from([
            ("path".into(), path),
            ("ref".into(), r#ref),
            ("writable".into(), writable.to_string()),
        ]);
        py.detach(|| fsspec_rs::url_to_fs("git://", &options))
            .map(|(fs, _)| Self { inner: fs })
            .map_err(fs_error_to_pyerr)
    }

    #[staticmethod]
    fn split_url(url: &str) -> PyResult<(Option<&str>, Option<&str>, &str)> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Ok(fsspec_rs::GitFs::split_url(url))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = url;
            Err(pyo3::exceptions::PyNotImplementedError::new_err(
                "Git requires a native filesystem",
            ))
        }
    }

    fn info<'py>(&self, py: Python<'py>, path: &str) -> PyResult<Bound<'py, PyDict>> {
        info_dict(
            py,
            py.detach(|| self.inner.info(path))
                .map_err(fs_error_to_pyerr)?,
        )
    }
    fn ls<'py>(&self, py: Python<'py>, path: &str) -> PyResult<Vec<Bound<'py, PyDict>>> {
        py.detach(|| self.inner.ls(path, true))
            .map_err(fs_error_to_pyerr)?
            .into_iter()
            .map(|info| info_dict(py, info))
            .collect()
    }
    fn open_writer(&self, py: Python<'_>, path: &str, mode: &str) -> PyResult<RustGitFile> {
        let mode = match mode {
            "wb" => fsspec_rs::OpenMode::Write,
            "xb" => fsspec_rs::OpenMode::Exclusive,
            _ => {
                return Err(pyo3::exceptions::PyNotImplementedError::new_err(
                    "Git writes support wb and xb",
                ))
            }
        };
        let file = py
            .detach(|| self.inner.open(path, mode, None))
            .map_err(fs_error_to_pyerr)?;
        Ok(RustGitFile {
            inner: Mutex::new(Some(file)),
            path: path.into(),
        })
    }
}
