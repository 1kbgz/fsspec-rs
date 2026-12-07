use std::io::{Read, Seek, Write};

use crate::error::FsResult;
use crate::types::FileInfo;

/// Trait for file-like objects returned by `FileSystem::open()`.
///
/// Mirrors fsspec's `AbstractBufferedFile` — backends implement
/// the raw I/O methods and get buffered read/write for free.
pub trait FsFile: Read + Write + Seek + crate::platform::MaybeSend {
    /// Return metadata about the open file.
    fn info(&self) -> FsResult<FileInfo>;

    /// The total size of the file (if known).
    fn size(&self) -> FsResult<Option<u64>>;

    /// Commit the file (for transaction support).
    /// Default: no-op.
    fn commit(&mut self) -> FsResult<()> {
        Ok(())
    }

    /// Discard the file (for transaction support).
    /// Default: no-op.
    fn discard(&mut self) -> FsResult<()> {
        Ok(())
    }
}

/// Publish a completed write. Discard staged bytes on error before dropping the handle.
pub(crate) fn write_and_commit(
    file: &mut dyn FsFile,
    write: impl FnOnce(&mut dyn FsFile) -> std::io::Result<()>,
) -> FsResult<()> {
    let result = write(file)
        .and_then(|()| file.flush())
        .map_err(crate::FsError::from)
        .and_then(|()| file.commit());
    if result.is_err() {
        let _ = file.discard();
    }
    result
}
