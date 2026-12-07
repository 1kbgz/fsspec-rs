#![cfg(all(feature = "async", not(target_arch = "wasm32")))]

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use fsspec_rs::{AsyncFileSystem, FileInfo, FsError, FsFile, FsResult, OpenMode, OpenOptions};

#[derive(Clone, Default)]
struct Store {
    fail_at: Option<&'static str>,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

impl Store {
    fn record(&self, operation: &'static str) -> io::Result<()> {
        self.calls.lock().unwrap().push(operation);
        if self.fail_at == Some(operation) {
            Err(io::Error::other(operation))
        } else {
            Ok(())
        }
    }
}

impl AsyncFileSystem for Store {
    fn protocol(&self) -> &[&str] {
        &["fixture"]
    }
    async fn open(
        &self,
        _: &str,
        mode: OpenMode,
        _: Option<OpenOptions>,
    ) -> FsResult<Box<dyn FsFile>> {
        assert_eq!(mode, OpenMode::Write);
        Ok(Box::new(self.clone()))
    }
    async fn ls(&self, _: &str, _: bool) -> FsResult<Vec<FileInfo>> {
        unreachable!()
    }
    async fn rm_file(&self, _: &str) -> FsResult<()> {
        unreachable!()
    }
    async fn cp_file(&self, _: &str, _: &str) -> FsResult<()> {
        unreachable!()
    }
    async fn info(&self, _: &str) -> FsResult<FileInfo> {
        unreachable!()
    }
    async fn mkdir(&self, _: &str, _: bool) -> FsResult<()> {
        unreachable!()
    }
    async fn rmdir(&self, _: &str) -> FsResult<()> {
        unreachable!()
    }
}

impl Write for Store {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.record("write")?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.record("flush")
    }
}
impl Read for Store {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        unreachable!()
    }
}
impl Seek for Store {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        unreachable!()
    }
}
impl FsFile for Store {
    fn info(&self) -> FsResult<FileInfo> {
        unreachable!()
    }
    fn size(&self) -> FsResult<Option<u64>> {
        unreachable!()
    }
    fn commit(&mut self) -> FsResult<()> {
        self.record("commit").map_err(FsError::from)
    }
    fn discard(&mut self) -> FsResult<()> {
        self.record("discard").map_err(FsError::from)
    }
}

#[tokio::test]
async fn writes_publish_or_return_the_original_failure() {
    let mut input = tempfile::NamedTempFile::new().unwrap();
    input.write_all(b"data").unwrap();
    for (fail_at, expected) in [
        (None, &["write", "flush", "commit"][..]),
        (Some("write"), &["write", "discard"]),
        (Some("flush"), &["write", "flush", "discard"]),
        (Some("commit"), &["write", "flush", "commit", "discard"]),
    ] {
        let store = Store {
            fail_at,
            ..Default::default()
        };
        for upload in [false, true] {
            let result = if upload {
                store.put_file(input.path().to_str().unwrap(), "key").await
            } else {
                store.pipe_file("key", b"data").await
            };
            match fail_at {
                None => result.unwrap(),
                Some(message) => assert!(result.unwrap_err().to_string().contains(message)),
            }
            assert_eq!(std::mem::take(&mut *store.calls.lock().unwrap()), expected);
        }
    }
}
