use std::time::Duration;

use fsspec_rs::{ChangeKind, PathWatch, SharedFileSystem};
use pyo3::prelude::*;

use crate::types::fs_error_to_pyerr;

fn seconds(value: f64) -> PyResult<Duration> {
    Duration::try_from_secs_f64(value)
        .map_err(|_| pyo3::exceptions::PyValueError::new_err("expected nonnegative finite seconds"))
}

#[pyclass(frozen)]
pub struct RustPathWatch(PathWatch);

impl RustPathWatch {
    pub fn open(
        py: Python<'_>,
        fs: SharedFileSystem,
        path: &str,
        recursive: bool,
        poll_interval: Option<f64>,
    ) -> PyResult<Self> {
        let interval = poll_interval.map(seconds).transpose()?;
        py.detach(|| PathWatch::open(fs, path, recursive, interval))
            .map(Self)
            .map_err(fs_error_to_pyerr)
    }
}

#[pymethods]
impl RustPathWatch {
    fn wait(
        &self,
        py: Python<'_>,
        timeout: Option<f64>,
    ) -> PyResult<Option<(String, &'static str)>> {
        let timeout = timeout.map(seconds).transpose()?;
        let event = py
            .detach(|| self.0.wait(timeout))
            .map_err(fs_error_to_pyerr)?;
        Ok(event.map(|event| {
            (
                event.path,
                match event.kind {
                    ChangeKind::Created => "created",
                    ChangeKind::Modified => "modified",
                    ChangeKind::Removed => "removed",
                    ChangeKind::Rescan => "rescan",
                },
            )
        }))
    }

    fn close(&self, py: Python<'_>) {
        py.detach(|| self.0.cancel());
    }
}
