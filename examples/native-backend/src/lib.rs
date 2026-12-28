//! A native plugin with a separate in-memory filesystem per scratch://NAME/.
use std::sync::Arc;

use fsspec_rs::{
    FileInfo, FileSystem, FilesystemFactory, FsFile, FsOptions, FsResult, IoCapabilities, MemoryFs,
    OpenMode, OpenOptions, OperationError, PathWatch, SharedFileSystem, WriteOptions, WriteResult,
};
use fsspec_sys::{fsspec_status, FSSPEC_OK};

struct ScratchFactory;

impl FilesystemFactory for ScratchFactory {
    fn storage_options_schema(&self) -> Option<&str> {
        Some(r#"{"type":"object","properties":{},"additionalProperties":false}"#)
    }

    fn instance_scope(&self, path: &str) -> String {
        path.split('/').next().unwrap().to_owned()
    }

    fn create(&self, path: &str, _: &FsOptions) -> FsResult<SharedFileSystem> {
        Ok(Arc::new(Scratch {
            name: self.instance_scope(path),
            files: MemoryFs::new(),
        }))
    }
}

struct Scratch {
    name: String,
    files: MemoryFs,
}

impl FileSystem for Scratch {
    fn protocol(&self) -> &[&str] {
        &["scratch"]
    }

    fn strip_protocol(&self, path: &str) -> String {
        let path = path.strip_prefix("scratch://").unwrap_or(path);
        path.strip_prefix(&self.name)
            .filter(|suffix| suffix.is_empty() || suffix.starts_with('/'))
            .unwrap_or(path)
            .to_owned()
    }

    fn unstrip_protocol(&self, path: &str) -> String {
        format!("scratch://{}/{}", self.name, path.trim_start_matches('/'))
    }

    fn ls(&self, path: &str, detail: bool) -> FsResult<Vec<FileInfo>> {
        self.files.ls(path, detail)
    }

    fn info(&self, path: &str) -> FsResult<FileInfo> {
        self.files.info(path)
    }

    fn open(
        &self,
        path: &str,
        mode: OpenMode,
        opts: Option<OpenOptions>,
    ) -> FsResult<Box<dyn FsFile>> {
        self.files.open(path, mode, opts)
    }

    fn rm_file(&self, path: &str) -> FsResult<()> {
        self.files.rm_file(path)
    }

    fn cp_file(&self, src: &str, dst: &str) -> FsResult<()> {
        self.files.cp_file(src, dst)
    }

    fn mkdir(&self, path: &str, parents: bool) -> FsResult<()> {
        self.files.mkdir(path, parents)
    }

    fn rmdir(&self, path: &str) -> FsResult<()> {
        self.files.rmdir(path)
    }

    fn io_capabilities(&self) -> IoCapabilities {
        self.files.io_capabilities()
    }

    fn write(
        &self,
        path: &str,
        data: &[u8],
        options: WriteOptions,
    ) -> Result<WriteResult, OperationError> {
        self.files.write(path, data, options)
    }

    fn watch(&self, path: &str, recursive: bool) -> FsResult<PathWatch> {
        self.files.watch(path, recursive)
    }
}

#[no_mangle]
pub extern "C" fn register_scratch() -> fsspec_status {
    fsspec_sys::use_shared_registry();
    match fsspec_rs::try_register_filesystem("scratch", ScratchFactory) {
        Ok(()) => FSSPEC_OK,
        Err(error) => fsspec_sys::status_code(&error),
    }
}
