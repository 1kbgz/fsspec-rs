//! Forward native libfsspec events to Rust consumers, including async readers.
use std::ptr;
use std::sync::Arc;

use fsspec_rs::{ChangeKind, FsResult, PathEvent, PathWatch};

use crate::ffi;
use crate::foreign::take_string;
use crate::types::{fsspec_fs, fsspec_watch, fsspec_watch_kind::*};
use crate::util::{arg, check, null_string};

struct Handle {
    raw: *mut fsspec_watch,
}
// Only one worker reads. Cancellation can run concurrently with that read.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { ffi::fsspec_watch_release(self.raw) };
    }
}

struct Cancel(Arc<Handle>);
impl Drop for Cancel {
    fn drop(&mut self) {
        unsafe { ffi::fsspec_watch_cancel(self.0.raw) };
    }
}

impl Handle {
    fn next(&self) -> FsResult<Option<PathEvent>> {
        let mut kind = FSSPEC_WATCH_IDLE;
        let mut path = null_string();
        check(
            unsafe { ffi::fsspec_watch_next(self.raw, u64::MAX, &mut kind, &mut path) },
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
    let handle = Arc::new(Handle { raw });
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
