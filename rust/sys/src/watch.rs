//! Forward native libfsspec events to Rust consumers, including async readers.
use std::ptr;
use std::sync::Arc;

use fsspec_rs::{ChangeKind, FsResult, PathEvent, PathWatch};

use crate::ffi;
use crate::foreign::take_string;
use crate::types::fsspec_watch_kind::*;
use crate::types::*;
use crate::util::{arg, check, invalid, null_string};

struct Handle {
    provider: fsspec_watch_provider,
}
// Only one worker reads. Cancellation can run concurrently with that read.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        if let Some(release) = self.provider.release {
            unsafe { release(self.provider.handle) };
        }
    }
}

struct Cancel(Arc<Handle>);
impl Drop for Cancel {
    fn drop(&mut self) {
        unsafe { self.0.provider.cancel.unwrap()(self.0.provider.handle) };
    }
}

impl Handle {
    fn next(&self) -> FsResult<Option<PathEvent>> {
        let mut kind = FSSPEC_WATCH_IDLE;
        let mut path = null_string();
        check(
            unsafe { self.provider.next.unwrap()(self.provider.handle, &mut kind, &mut path) },
            "fsspec_watch_next",
        )?;
        let path = unsafe { take_string(path) };
        let kind = match kind {
            FSSPEC_WATCH_IDLE => return Ok(None),
            FSSPEC_WATCH_CREATED => ChangeKind::Created,
            FSSPEC_WATCH_MODIFIED => ChangeKind::Modified,
            FSSPEC_WATCH_REMOVED => ChangeKind::Removed,
            FSSPEC_WATCH_RESCAN => ChangeKind::Rescan,
        };
        Ok(Some(PathEvent { path, kind }))
    }
}

pub(crate) fn subscribe(fs: *const fsspec_fs, path: &str, recursive: bool) -> FsResult<PathWatch> {
    let mut raw = ptr::null_mut();
    let (name, len) = arg(path);
    check(
        unsafe { ffi::fsspec_fs_watch(fs, name, len, recursive, 0, &mut raw) },
        "fsspec_fs_watch",
    )?;
    unsafe extern "C" fn next(
        handle: *const fsspec_watch,
        kind: *mut fsspec_watch_kind,
        path: *mut fsspec_string,
    ) -> fsspec_status {
        ffi::fsspec_watch_next(handle, u64::MAX, kind, path)
    }
    let provider = fsspec_watch_provider {
        handle: raw,
        next: Some(next),
        cancel: Some(ffi::fsspec_watch_cancel),
        release: Some(ffi::fsspec_watch_release),
    };
    unsafe { provider.into_watch(path) }
}

impl fsspec_watch_provider {
    /// Transfer an independent subscription to a Rust watch.
    ///
    /// # Safety
    /// The provider must obey the callback and ownership contract in fsspec.h.
    pub unsafe fn into_watch(self, path: &str) -> FsResult<PathWatch> {
        let handle = Arc::new(Handle { provider: self });
        if handle.provider.next.is_none()
            || handle.provider.cancel.is_none()
            || handle.provider.release.is_none()
        {
            return Err(invalid("incomplete watch provider"));
        }
        let cancel = Cancel(handle.clone());
        let (sender, watch) = PathWatch::channel(path);
        std::thread::Builder::new().spawn(move || loop {
            match handle.next() {
                Ok(Some(event)) => sender.send(event),
                Ok(None) => break,
                Err(error) => {
                    sender.fail(error);
                    break;
                }
            }
        })?;
        Ok(watch.with_guard(cancel))
    }
}
