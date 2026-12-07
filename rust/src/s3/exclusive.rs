//! Seekable create-only writes with bounded upload buffers.
use super::*;
use sha2::{Digest, Sha256};
use std::io;
use tempfile::{spooled_tempfile, SpooledTempFile};

pub(super) struct ExclusiveFile {
    key: String,
    store: Arc<dyn ObjectStore>,
    rt: Arc<Runtime>,
    spool: SpooledTempFile,
    size: u64,
    part_size: usize,
    multipart: bool,
    done: bool,
    // Once submission is ambiguous, commit only verifies the existing object.
    pending: Option<[u8; 32]>,
}

impl ExclusiveFile {
    pub(super) fn new(
        key: String,
        store: Arc<dyn ObjectStore>,
        rt: Arc<Runtime>,
        block_size: usize,
        multipart: bool,
    ) -> Self {
        Self {
            key,
            store,
            rt,
            spool: spooled_tempfile(64 * 1024),
            size: 0,
            part_size: block_size.max(S3_MIN_MULTIPART_PART_SIZE),
            multipart,
            done: false,
            pending: None,
        }
    }

    fn resolve(&mut self, path: &ObjectPath, digest: [u8; 32]) -> FsResult<()> {
        match self
            .rt
            .block_on(verify_create(self.store.as_ref(), path, self.size, digest))
        {
            Ok((true, _)) => {
                self.pending = None;
                Ok(())
            }
            Ok((false, _)) => Err(FsError::AlreadyExists(self.key.clone())),
            Err(e) => Err(FsError::IoError(io::Error::other(
                OperationError::Detailed {
                    kind: ErrorKind::UnknownOutcome,
                    message: format!("unknown outcome creating {}: {e}", self.key),
                    retry_safe: false,
                },
            ))),
        }
    }

    fn publish(&mut self) -> FsResult<()> {
        let path = to_object_path(&self.key);
        if let Some(hash) = self.pending {
            return self.resolve(&path, hash);
        }
        let parts = self.size.div_ceil(self.part_size as u64);
        if parts > 1 && !self.multipart {
            return Err(FsError::NotSupported(
                "large exclusive writes require conditional multipart completion on this endpoint"
                    .into(),
            ));
        }
        if parts > 10_000 {
            return Err(FsError::InvalidArgument(
                "exclusive upload exceeds 10000 parts; increase block_size".into(),
            ));
        }
        self.spool.rewind()?;
        let mut hash = Sha256::new();
        let result = if parts <= 1 {
            let mut bytes = vec![0; self.size as usize];
            self.spool.read_exact(&mut bytes)?;
            hash.update(&bytes);
            self.rt.block_on(
                self.store
                    .put_opts(&path, bytes.into(), PutMode::Create.into()),
            )
        } else {
            let mut upload = self
                .rt
                .block_on(self.store.put_multipart(&path))
                .map_err(obj_err_to_fs)?;
            let mut remaining = self.size;
            while remaining > 0 {
                let len = remaining.min(self.part_size as u64) as usize;
                let mut bytes = vec![0; len];
                let part = self
                    .spool
                    .read_exact(&mut bytes)
                    .map_err(FsError::from)
                    .and_then(|()| {
                        hash.update(&bytes);
                        self.rt
                            .block_on(upload.put_part(bytes.into()))
                            .map_err(obj_err_to_fs)
                    });
                if let Err(e) = part {
                    let _ = self.rt.block_on(upload.abort());
                    return Err(e);
                }
                remaining -= len as u64;
            }
            let result = self.rt.block_on(upload.complete());
            if result.is_err() {
                let _ = self.rt.block_on(upload.abort());
            }
            result
        };
        match result {
            Ok(_) => Ok(()),
            Err(e) => match obj_err_to_fs(e) {
                FsError::Other(_) | FsError::IoError(_) => {
                    let digest = hash.finalize().into();
                    self.pending = Some(digest);
                    self.resolve(&path, digest)
                }
                definite => Err(definite),
            },
        }
    }
}

impl Read for ExclusiveFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.spool.read(buf)
    }
}
impl Seek for ExclusiveFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.spool.seek(pos)
    }
}
impl Write for ExclusiveFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.done || self.pending.is_some() {
            return Err(io::Error::other("exclusive writer is closed for writes"));
        }
        let n = self.spool.write(buf)?;
        if n > 0 {
            self.size = self.size.max(self.spool.stream_position()?);
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.spool.flush()
    }
}
impl FsFile for ExclusiveFile {
    fn info(&self) -> FsResult<FileInfo> {
        Ok(FileInfo::file(self.key.clone(), self.size))
    }
    fn size(&self) -> FsResult<Option<u64>> {
        Ok(Some(self.size))
    }
    fn commit(&mut self) -> FsResult<()> {
        if !self.done {
            self.publish()?;
            self.done = true;
        }
        Ok(())
    }
    fn discard(&mut self) -> FsResult<()> {
        self.done = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_staging_spills_to_disk_and_keeps_seekable_contents() {
        let mut file = ExclusiveFile::new(
            "key".into(),
            Arc::new(object_store::memory::InMemory::new()),
            Arc::new(Runtime::new().unwrap()),
            S3_MIN_MULTIPART_PART_SIZE,
            false,
        );
        file.write_all(&[1; 1024]).unwrap();
        assert!(!file.spool.is_rolled());
        for _ in 0..64 {
            file.write_all(&[2; 1024]).unwrap();
        }
        assert!(file.spool.is_rolled());
        file.seek(SeekFrom::Start(15)).unwrap();
        file.write_all(b"abc").unwrap();
        file.seek(SeekFrom::Start(15)).unwrap();
        let mut bytes = [0; 3];
        file.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"abc");
        file.seek(SeekFrom::Start(1_000_000)).unwrap();
        file.write_all(&[]).unwrap();
        assert_eq!(file.size().unwrap(), Some(65 * 1024));
    }
}
