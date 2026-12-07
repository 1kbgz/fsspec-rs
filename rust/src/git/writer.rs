//! Stage one blob and advance its branch only if the opening tip still matches.
use super::*;
use git2::{build::TreeUpdateBuilder, FileMode, Tree};

pub(super) fn branch_tip(repo: &Repository, branch: &str) -> FsResult<Option<Oid>> {
    match repo.find_reference(branch) {
        Ok(reference) => reference.target().map(Some).ok_or_else(|| {
            FsError::InvalidArgument("writable branch must be a direct reference".into())
        }),
        Err(e) if e.code() == ErrorCode::NotFound => {
            let head = repo.find_reference("HEAD").map_err(git_error)?;
            if head.symbolic_target_bytes() == Some(branch.as_bytes()) {
                Ok(None)
            } else {
                Err(git_error(e))
            }
        }
        Err(e) => Err(git_error(e)),
    }
}

fn conflict(branch: &str) -> FsError {
    FsError::IoError(io::Error::other(OperationError::Conflict(branch.into())))
}

fn file_mode<'r>(
    repo: &'r Repository,
    mut tree: Tree<'r>,
    path: &str,
    exclusive: bool,
) -> FsResult<FileMode> {
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let Some((id, mode)) = tree
            .get_name(part)
            .map(|entry| (entry.id(), entry.filemode()))
        else {
            break;
        };
        if parts.peek().is_none() {
            if exclusive {
                return Err(FsError::AlreadyExists(path.into()));
            }
            return match mode {
                0o100644 => Ok(FileMode::Blob),
                0o100755 => Ok(FileMode::BlobExecutable),
                0o040000 => Err(FsError::IsADirectory(path.into())),
                _ => Err(FsError::NotSupported(
                    "Git writes require a regular file".into(),
                )),
            };
        }
        if mode != 0o040000 {
            return Err(FsError::NotADirectory(part.into()));
        }
        tree = repo.find_tree(id).map_err(git_error)?;
    }
    Ok(FileMode::Blob)
}

pub(super) fn open(fs: &GitFs, path: &str, mode: OpenMode) -> FsResult<Box<dyn FsFile>> {
    if !matches!(mode, OpenMode::Write | OpenMode::Exclusive) {
        return Err(FsError::NotSupported(
            "Git supports wb and xb writes".into(),
        ));
    }
    if path.contains(['\\', '\0'])
        || path.split('/').any(|part| {
            part.is_empty() || matches!(part, "." | "..") || part.eq_ignore_ascii_case(".git")
        })
    {
        return Err(FsError::InvalidArgument(
            "expected a relative Git file path".into(),
        ));
    }
    let repo = fs.repo.lock().unwrap_or_else(PoisonError::into_inner);
    let parent = branch_tip(&repo, &fs.reference)?;
    let mode = match parent {
        Some(id) => file_mode(
            &repo,
            repo.find_commit(id)
                .and_then(|c| c.tree())
                .map_err(git_error)?,
            path,
            mode == OpenMode::Exclusive,
        )?,
        None => FileMode::Blob,
    };
    Ok(Box::new(GitWriter {
        repo: fs.repo.clone(),
        branch: fs.reference.clone(),
        path: path.into(),
        parent,
        mode,
        data: Cursor::default(),
        closed: false,
    }))
}

struct GitWriter {
    repo: Arc<Mutex<Repository>>,
    branch: String,
    path: String,
    parent: Option<Oid>,
    mode: FileMode,
    data: Cursor<Vec<u8>>,
    closed: bool,
}

impl Write for GitWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.closed {
            return Err(io::Error::other("Git writer is closed"));
        }
        self.data.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for GitWriter {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("Git writer is write-only"))
    }
}
impl Seek for GitWriter {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.data.seek(pos)
    }
}
impl FsFile for GitWriter {
    fn info(&self) -> FsResult<FileInfo> {
        Ok(FileInfo::file(&self.path, self.data.get_ref().len() as u64))
    }
    fn size(&self) -> FsResult<Option<u64>> {
        Ok(Some(self.data.get_ref().len() as u64))
    }
    fn discard(&mut self) -> FsResult<()> {
        self.closed = true;
        Ok(())
    }
    fn commit(&mut self) -> FsResult<()> {
        if self.closed {
            return Ok(());
        }
        let repo = self.repo.lock().unwrap_or_else(PoisonError::into_inner);
        let parent = self
            .parent
            .map(|oid| repo.find_commit(oid))
            .transpose()
            .map_err(git_error)?;
        let baseline = match &parent {
            Some(commit) => commit.tree(),
            None => repo
                .treebuilder(None)
                .and_then(|tree| tree.write())
                .and_then(|oid| repo.find_tree(oid)),
        }
        .map_err(git_error)?;
        let blob = repo.blob(self.data.get_ref()).map_err(git_error)?;
        let updated = TreeUpdateBuilder::new()
            .upsert(self.path.as_str(), blob, self.mode)
            .create_updated(&repo, &baseline)
            .map_err(git_error)?;
        let tree = repo.find_tree(updated).map_err(git_error)?;
        let signature = repo.signature().map_err(git_error)?;
        let message = format!("Write {}", self.path);
        let commit = repo
            .commit(
                None,
                &signature,
                &signature,
                &message,
                &tree,
                &parent.iter().collect::<Vec<_>>(),
            )
            .map_err(git_error)?;
        let mut update = repo.transaction().map_err(git_error)?;
        update.lock_ref(&self.branch).map_err(|e| {
            if e.code() == ErrorCode::Locked {
                conflict(&self.branch)
            } else {
                git_error(e)
            }
        })?;
        match branch_tip(&repo, &self.branch) {
            Ok(tip) if tip == self.parent => {}
            Ok(_) | Err(FsError::NotFound(_) | FsError::InvalidArgument(_)) => {
                return Err(conflict(&self.branch))
            }
            Err(e) => return Err(e),
        }
        update
            .set_target(&self.branch, commit, Some(&signature), &message)
            .map_err(git_error)?;
        update.commit().map_err(git_error)?;
        self.closed = true;
        Ok(())
    }
}
