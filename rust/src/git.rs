//! Read committed trees from a local Git repository.
mod writer;

use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use git2::{ErrorCode, Oid, Repository};

use crate::{
    ByteRange, Condition, FileInfo, FileSystem, FileType, FilesystemFactory, FsError, FsFile,
    FsOptions, FsResult, IoCapabilities, OpenMode, OpenOptions, OperationError, RangeReadOptions,
    RangeReadResult, ReadOptions, ReadResult, SharedFileSystem, Validator,
};

fn git_error(e: git2::Error) -> FsError {
    match e.code() {
        ErrorCode::NotFound | ErrorCode::UnbornBranch => FsError::NotFound(e.message().into()),
        ErrorCode::InvalidSpec | ErrorCode::Ambiguous => {
            FsError::InvalidArgument(e.message().into())
        }
        _ => FsError::Other(e.to_string()),
    }
}

fn readonly() -> FsError {
    FsError::NotSupported("Git trees are read-only".into())
}

// fsspec's [repository:][ref@]path syntax. A Windows drive prefix belongs to the repository.
impl GitFs {
    /// Split an fsspec Git URL (without the protocol) into repository, revision and tree path.
    pub fn split_url(url: &str) -> (Option<&str>, Option<&str>, &str) {
        let offset = if url.as_bytes().get(1) == Some(&b':')
            && url.as_bytes()[0].is_ascii_alphabetic()
            && matches!(url.as_bytes().get(2), Some(b'/' | b'\\'))
        {
            2
        } else {
            0
        };
        let (repo, rest) = url[offset..].find(':').map_or((None, url), |n| {
            (Some(&url[..offset + n]), &url[offset + n + 1..])
        });
        let (reference, path) = rest
            .split_once('@')
            .map_or((None, rest), |(r, p)| (Some(r), p));
        (
            repo.filter(|value| !value.is_empty()),
            reference.filter(|value| !value.is_empty()),
            path.trim_matches('/'),
        )
    }
}

pub(crate) struct GitFactory;
impl FilesystemFactory for GitFactory {
    fn storage_options_schema(&self) -> Option<&str> {
        Some(include_str!("../schemas/git.json"))
    }

    fn instance_scope(&self, path: &str) -> String {
        let (repo, reference, _) = GitFs::split_url(path);
        // Options may also select a relative repository. Keep those handles scoped to cwd.
        format!(
            "{:?}\0{}\0{}",
            std::env::current_dir().ok(),
            repo.unwrap_or("."),
            reference.unwrap_or("HEAD")
        )
    }

    fn create(&self, path: &str, options: &FsOptions) -> FsResult<SharedFileSystem> {
        if let Some(key) = options
            .keys()
            .find(|s| !matches!(s.as_str(), "path" | "fo" | "ref" | "writable"))
        {
            return Err(FsError::InvalidArgument(format!(
                "unknown Git option: {key}"
            )));
        }
        let (repo, reference, _) = GitFs::split_url(path);
        let repo = options
            .get("fo")
            .or_else(|| options.get("path"))
            .map(String::as_str)
            .or(repo)
            .unwrap_or(".");
        let reference = options
            .get("ref")
            .map(String::as_str)
            .or(reference)
            .unwrap_or("HEAD");
        let writable = options
            .get("writable")
            .map(|s| crate::registry::parse_bool("writable", s))
            .transpose()?
            .unwrap_or(false);
        Ok(Arc::new(if writable {
            GitFs::writable(repo, reference)?
        } else {
            GitFs::new(repo, reference)?
        }))
    }
}

/// Read a local working or bare repository at a branch, tag or commit.
/// Symbolic refs are resolved per operation. Open handles retain the selected blob.
pub struct GitFs {
    repo: Arc<Mutex<Repository>>,
    writable: bool,
    path: PathBuf,
    reference: String,
}

impl GitFs {
    pub fn new(path: impl AsRef<Path>, reference: &str) -> FsResult<Self> {
        let path = std::path::absolute(path)?;
        let repo = Repository::open(&path).map_err(git_error)?;
        Ok(Self {
            repo: Arc::new(Mutex::new(repo)),
            writable: false,
            path,
            reference: reference.into(),
        })
    }

    /// Open an explicit local branch for single-file commits to a bare repository.
    pub fn writable(path: impl AsRef<Path>, branch: &str) -> FsResult<Self> {
        let name = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        let reference = format!("refs/heads/{name}");
        if name.is_empty()
            || name == "HEAD"
            || name.starts_with("refs/")
            || name.contains('\0')
            || !git2::Reference::is_valid_name(&reference)
        {
            return Err(FsError::InvalidArgument(
                "expected a named local branch".into(),
            ));
        }
        let mut fs = Self::new(path, &reference)?;
        {
            let repo = fs.repo.lock().unwrap_or_else(PoisonError::into_inner);
            if !repo.is_bare() {
                return Err(FsError::NotSupported(
                    "Git writes require a bare repository".into(),
                ));
            }
            writer::branch_tip(&repo, &reference)?;
        }
        fs.writable = true;
        Ok(fs)
    }

    fn lookup(&self, repo: &Repository, path: &str) -> FsResult<(Oid, i32)> {
        let commit = repo
            .revparse_single(&self.reference)
            .and_then(|o| o.peel_to_commit())
            .map_err(git_error)?;
        let mut id = commit.tree_id();
        let mut mode = 0o040000;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if mode != 0o040000 {
                return Err(FsError::NotADirectory(path.into()));
            }
            let tree = repo.find_tree(id).map_err(git_error)?;
            let entry = tree
                .get_name(part)
                .ok_or_else(|| FsError::NotFound(path.into()))?;
            id = entry.id();
            mode = entry.filemode();
        }
        Ok((id, mode))
    }

    fn blob<'r>(&self, repo: &'r Repository, path: &str) -> FsResult<(git2::Blob<'r>, i32)> {
        let (id, mode) = self.lookup(repo, path)?;
        match mode {
            0o040000 => Err(FsError::IsADirectory(path.into())),
            0o160000 => Err(FsError::NotSupported(
                "cannot open a Git submodule as a blob".into(),
            )),
            _ => Ok((repo.find_blob(id).map_err(git_error)?, mode)),
        }
    }
    fn checked_blob<'r>(
        &self,
        repo: &'r Repository,
        path: &str,
        condition: Option<&Condition>,
    ) -> Result<(git2::Blob<'r>, Validator), OperationError> {
        let scope = format!(
            "git:{:?}",
            (&self.path, &self.reference, path.trim_matches('/'))
        );
        match condition {
            Some(Condition::Missing) => {
                return Err(
                    FsError::InvalidArgument("Missing is only valid for writes".into()).into(),
                )
            }
            Some(Condition::Match(v)) if v.scope != scope => {
                return Err(FsError::InvalidArgument(
                    "validator belongs to a different object".into(),
                )
                .into())
            }
            _ => {}
        }
        let (blob, _) = self.blob(repo, path)?;
        let validator = Validator {
            scope,
            value: blob.id().to_string(),
        };
        if matches!(condition, Some(Condition::Match(v)) if v != &validator) {
            return Err(OperationError::Conflict(path.into()));
        }
        Ok((blob, validator))
    }
}

fn metadata(repo: &Repository, path: &str, id: Oid, mode: i32) -> FsResult<FileInfo> {
    let mut info = match mode {
        0o040000 => FileInfo::directory(path),
        0o160000 => {
            let mut info = FileInfo::file(path, 0);
            info.file_type = FileType::Other;
            info
        }
        _ => FileInfo::file(
            path,
            repo.odb()
                .and_then(|odb| odb.read_header(id))
                .map_err(git_error)?
                .0 as u64,
        ),
    };
    info.extra.insert("hex".into(), id.to_string());
    info.extra.insert("mode".into(), format!("{mode:o}"));
    Ok(info)
}

impl FileSystem for GitFs {
    fn protocol(&self) -> &[&str] {
        &["git"]
    }
    fn strip_protocol(&self, path: &str) -> String {
        GitFs::split_url(path.strip_prefix("git://").unwrap_or(path))
            .2
            .into()
    }
    fn unstrip_protocol(&self, path: &str) -> String {
        format!("git://{}:{}@{}", self.path.display(), self.reference, path)
    }

    fn info(&self, path: &str) -> FsResult<FileInfo> {
        let repo = self.repo.lock().unwrap_or_else(PoisonError::into_inner);
        let path = path.trim_matches('/');
        let (id, mode) = self.lookup(&repo, path)?;
        metadata(&repo, path, id, mode)
    }
    fn ls(&self, path: &str, _detail: bool) -> FsResult<Vec<FileInfo>> {
        let repo = self.repo.lock().unwrap_or_else(PoisonError::into_inner);
        let path = path.trim_matches('/');
        let (id, mode) = self.lookup(&repo, path)?;
        if mode != 0o040000 {
            return Ok(vec![metadata(&repo, path, id, mode)?]);
        }
        let tree = repo.find_tree(id).map_err(git_error)?;
        tree.iter()
            .map(|e| {
                let name = e
                    .name()
                    .map_err(|_| FsError::NotSupported("Git entry name is not UTF-8".into()))?;
                let name = if path.is_empty() {
                    name.into()
                } else {
                    format!("{path}/{name}")
                };
                metadata(&repo, &name, e.id(), e.filemode())
            })
            .collect()
    }
    fn open(
        &self,
        path: &str,
        mode: OpenMode,
        _: Option<OpenOptions>,
    ) -> FsResult<Box<dyn FsFile>> {
        if mode != OpenMode::Read {
            if !self.writable {
                return Err(readonly());
            }
            return writer::open(self, path, mode);
        }
        let repo = self.repo.lock().unwrap_or_else(PoisonError::into_inner);
        let (blob, mode) = self.blob(&repo, path)?;
        Ok(Box::new(GitFile {
            data: Cursor::new(blob.content().to_vec()),
            info: metadata(&repo, path, blob.id(), mode)?,
        }))
    }
    fn cat_file(&self, path: &str, start: Option<i64>, end: Option<i64>) -> FsResult<Vec<u8>> {
        let repo = self.repo.lock().unwrap_or_else(PoisonError::into_inner);
        let (blob, _) = self.blob(&repo, path)?;
        let (start, end) = crate::fs::byte_range(blob.size() as u64, start, end);
        Ok(blob.content()[start as usize..end as usize].to_vec())
    }
    fn read(&self, path: &str, options: ReadOptions) -> Result<ReadResult, OperationError> {
        let repo = self.repo.lock().unwrap_or_else(PoisonError::into_inner);
        let (blob, validator) = self.checked_blob(&repo, path, options.condition.as_ref())?;
        let (start, end) = crate::fs::byte_range(blob.size() as u64, options.start, options.end);
        Ok(ReadResult {
            data: blob.content()[start as usize..end as usize].to_vec(),
            validator: Some(validator),
        })
    }
    fn read_ranges(
        &self,
        path: &str,
        ranges: &[ByteRange],
        options: RangeReadOptions,
    ) -> Result<RangeReadResult, OperationError> {
        crate::ranges::validate_options(&options)?;
        let repo = self.repo.lock().unwrap_or_else(PoisonError::into_inner);
        let (blob, validator) = self.checked_blob(&repo, path, options.condition.as_ref())?;
        let data = ranges
            .iter()
            .map(|range| {
                let (start, end) =
                    crate::fs::byte_range(blob.size() as u64, range.start, range.end);
                blob.content()[start as usize..end as usize].to_vec()
            })
            .collect();
        Ok(RangeReadResult {
            data,
            validator: Some(validator),
        })
    }
    fn write(
        &self,
        path: &str,
        bytes: &[u8],
        options: crate::WriteOptions,
    ) -> Result<crate::WriteResult, OperationError> {
        let mode = match options.condition {
            None => OpenMode::Write,
            Some(Condition::Missing) => OpenMode::Exclusive,
            Some(Condition::Match(_)) => {
                return Err(FsError::NotSupported("Git conditional replacement".into()).into())
            }
        };
        let mut file = self.open(path, mode, None).map_err(|e| match e {
            FsError::AlreadyExists(message) => OperationError::Conflict(message),
            other => other.into(),
        })?;
        crate::file::write_and_commit(file.as_mut(), |f| f.write_all(bytes))?;
        Ok(crate::WriteResult { validator: None })
    }
    fn io_capabilities(&self) -> IoCapabilities {
        IoCapabilities {
            read_match: true,
            write_missing: self.writable,
            ..Default::default()
        }
    }
    fn rm_file(&self, _: &str) -> FsResult<()> {
        Err(readonly())
    }
    fn cp_file(&self, _: &str, _: &str) -> FsResult<()> {
        Err(readonly())
    }
    fn mkdir(&self, _: &str, _: bool) -> FsResult<()> {
        Err(readonly())
    }
    fn rmdir(&self, _: &str) -> FsResult<()> {
        Err(readonly())
    }
}

struct GitFile {
    data: Cursor<Vec<u8>>,
    info: FileInfo,
}
impl Read for GitFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.data.read(buf)
    }
}
impl Seek for GitFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.data.seek(pos)
    }
}
impl Write for GitFile {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Git trees are read-only",
        ))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl FsFile for GitFile {
    fn size(&self) -> FsResult<Option<u64>> {
        Ok(Some(self.info.size))
    }
    fn info(&self) -> FsResult<FileInfo> {
        Ok(self.info.clone())
    }
}
