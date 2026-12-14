use std::ffi::c_char;
use std::time::Duration;

use fsspec_rs::{ChangeKind, PathWatch};
use fsspec_sys::types::{
    fsspec_fs, fsspec_status, fsspec_string, fsspec_watch, fsspec_watch_kind, fsspec_watch_kind::*,
};

use crate::filesystem::fs_arg;
use crate::status::{guard, handle_arg, invalid, str_arg};

/// Subscribe to native events. A nonzero poll_interval_ms permits metadata
/// polling on unsupported backends. The returned handle owns the subscription.
#[no_mangle]
pub unsafe extern "C" fn fsspec_fs_watch(
    fs: *const fsspec_fs,
    path: *const c_char,
    path_len: usize,
    recursive: bool,
    poll_interval_ms: u64,
    out: *mut *mut fsspec_watch,
) -> fsspec_status {
    guard(|| {
        if out.is_null() {
            return Err(invalid("null watch output"));
        }
        let watch = PathWatch::open(
            fs_arg(fs)?.clone(),
            str_arg(path, path_len)?,
            recursive,
            (poll_interval_ms != 0).then(|| Duration::from_millis(poll_interval_ms)),
        )?;
        out.write(Box::into_raw(Box::new(watch)).cast());
        Ok(())
    })
}

/// Wait up to timeout_ms (UINT64_MAX waits indefinitely). IDLE means timeout
/// or cancellation. Free the returned path with fsspec_string_free on success.
/// RESCAN requests a refresh of the root after loss of events.
#[no_mangle]
pub unsafe extern "C" fn fsspec_watch_next(
    watch: *const fsspec_watch,
    timeout_ms: u64,
    kind: *mut fsspec_watch_kind,
    path: *mut fsspec_string,
) -> fsspec_status {
    guard(|| {
        let subscription: &PathWatch = handle_arg(watch, "watch")?;
        if kind.is_null() || path.is_null() {
            return Err(invalid("null watch event output"));
        }
        let timeout = (timeout_ms != u64::MAX).then(|| Duration::from_millis(timeout_ms));
        let (change, name) = match subscription.wait(timeout)? {
            Some(event) => (
                match event.kind {
                    ChangeKind::Created => FSSPEC_WATCH_CREATED,
                    ChangeKind::Modified => FSSPEC_WATCH_MODIFIED,
                    ChangeKind::Removed => FSSPEC_WATCH_REMOVED,
                    ChangeKind::Rescan => FSSPEC_WATCH_RESCAN,
                },
                event.path,
            ),
            None => (FSSPEC_WATCH_IDLE, String::new()),
        };
        path.write(fsspec_string::from_string(name));
        kind.write(change);
        Ok(())
    })
}

/// Wake pending waits. May run concurrently with fsspec_watch_next.
#[no_mangle]
pub unsafe extern "C" fn fsspec_watch_cancel(watch: *const fsspec_watch) {
    if let Some(subscription) = watch.cast::<PathWatch>().as_ref() {
        subscription.cancel();
    }
}

/// Release after pending calls return. Null is ignored.
#[no_mangle]
pub unsafe extern "C" fn fsspec_watch_release(watch: *mut fsspec_watch) {
    if !watch.is_null() {
        drop(Box::from_raw(watch.cast::<PathWatch>()));
    }
}
