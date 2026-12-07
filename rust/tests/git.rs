#![cfg(all(feature = "git", not(target_arch = "wasm32")))]

use std::io::{Read, Seek, SeekFrom, Write};

use fsspec_rs::{FileSystem, FileType, FilesystemRegistry, FsError, FsOptions, GitFs, OpenMode};
use git2::{Oid, Repository, Signature};

fn commit(repo: &Repository, data: &[u8], parent: Option<Oid>) -> Oid {
    let mut builder = repo.treebuilder(None).unwrap();
    builder
        .insert("file", repo.blob(data).unwrap(), 0o100755)
        .unwrap();
    builder
        .insert("link", repo.blob(b"../outside").unwrap(), 0o120000)
        .unwrap();
    if let Some(parent) = parent {
        builder.insert("submodule", parent, 0o160000).unwrap();
    }
    let tree = repo.find_tree(builder.write().unwrap()).unwrap();
    let sig = Signature::now("Tester", "tester@example.org").unwrap();
    let parent = parent.map(|p| repo.find_commit(p).unwrap());
    repo.commit(
        Some("HEAD"),
        &sig,
        &sig,
        "update",
        &tree,
        &parent.iter().collect::<Vec<_>>(),
    )
    .unwrap()
}

#[test]
fn reads_bare_revisions_and_keeps_open_blobs_stable() {
    let temp = tempfile::tempdir().unwrap();
    let repo = Repository::init_bare(temp.path()).unwrap();
    repo.set_head("refs/heads/main").unwrap();
    let first = commit(&repo, b"old bytes", None);
    let fs = GitFs::new(temp.path(), "HEAD").unwrap();
    let mut f = fs.open("file", OpenMode::Read, None).unwrap();
    commit(&repo, b"new", Some(first));
    f.seek(SeekFrom::Start(4)).unwrap();
    let mut data = vec![];
    f.read_to_end(&mut data).unwrap();
    assert_eq!(data, b"bytes");
    assert!(f.write_all(b"x").is_err());
    assert_eq!(fs.cat_file("file", None, None).unwrap(), b"new");
    assert_eq!(fs.cat_file("link", None, None).unwrap(), b"../outside");
    assert_eq!(fs.info("file").unwrap().extra["mode"], "100755");
    assert_eq!(fs.info("submodule").unwrap().file_type, FileType::Other);
    assert!(matches!(
        fs.open("submodule", OpenMode::Read, None),
        Err(FsError::NotSupported(_))
    ));
    assert!(matches!(
        fs.open("", OpenMode::Read, None),
        Err(FsError::IsADirectory(_))
    ));
    assert!(matches!(fs.info("file/no"), Err(FsError::NotADirectory(_))));
    assert!(matches!(
        fs.open("missing", OpenMode::Write, None),
        Err(FsError::NotSupported(_))
    ));

    let registry = FilesystemRegistry::default();
    for (reference, expected) in [
        (first.to_string(), &b"bytes"[..]),
        ("main".into(), &b"new"[..]),
    ] {
        let url = format!("git://{}:{reference}@file", temp.path().display());
        let (fs, path) = registry.url_to_fs(&url, &FsOptions::new()).unwrap();
        assert_eq!(path, "file");
        assert_eq!(fs.unstrip_protocol(&path), url);
        assert_eq!(fs.cat_file(&path, Some(-5), None).unwrap(), expected);
    }
}

#[test]
fn recognizes_windows_drive_prefixes_and_branch_paths() {
    assert_eq!(GitFs::split_url(":HEAD@file"), (None, Some("HEAD"), "file"));
    assert_eq!(
        GitFs::split_url(r"C:\data\repo:feature/x@a/b"),
        (Some(r"C:\data\repo"), Some("feature/x"), "a/b")
    );
    assert_eq!(
        GitFs::split_url("refs/tags/v1@a/b"),
        (None, Some("refs/tags/v1"), "a/b")
    );
}

#[test]
fn range_reads_use_scoped_blob_validators() {
    use fsspec_rs::{ByteRange, Condition, ErrorKind, RangeReadOptions};
    let temp = tempfile::tempdir().unwrap();
    let repo = Repository::init_bare(temp.path()).unwrap();
    let first = commit(&repo, b"abcdef", None);
    let fs = GitFs::new(temp.path(), "HEAD").unwrap();
    let validator = fs
        .read("file", Default::default())
        .unwrap()
        .validator
        .unwrap();
    let options = RangeReadOptions {
        condition: Some(Condition::Match(validator.clone())),
        ..Default::default()
    };
    let ranges = [
        ByteRange {
            start: Some(-2),
            end: None,
        },
        ByteRange {
            start: None,
            end: Some(2),
        },
    ];
    let result = fs.read_ranges("file", &ranges, options.clone()).unwrap();
    assert_eq!(result.data, [b"ef", b"ab"]);
    assert_eq!(result.validator, Some(validator));
    assert_eq!(
        fs.read_ranges("link", &[], options.clone())
            .unwrap_err()
            .kind(),
        ErrorKind::Invalid
    );
    commit(&repo, b"123456", Some(first));
    assert_eq!(
        fs.read_ranges("file", &[], options).unwrap_err().kind(),
        ErrorKind::Conflict
    );
}

#[test]
fn bare_branch_commits_and_rejects_stale_writers() {
    use fsspec_rs::ErrorKind;
    let temp = tempfile::tempdir().unwrap();
    let repo = Repository::init_bare(temp.path()).unwrap();
    repo.set_head("refs/heads/main").unwrap();
    let mut config = repo.config().unwrap();
    config.set_str("user.name", "Test").unwrap();
    config.set_str("user.email", "test@example.org").unwrap();
    let open = || GitFs::writable(temp.path(), "main").unwrap();
    let fs = open();
    let mut first = fs.open("nested/new", OpenMode::Exclusive, None).unwrap();
    let mut second = open()
        .open("nested/new", OpenMode::Exclusive, None)
        .unwrap();
    first.write_all(b"first").unwrap();
    first.flush().unwrap();
    assert!(repo.head().is_err());
    first.commit().unwrap();
    let tip = repo.head().unwrap().target().unwrap();
    first.commit().unwrap();
    assert_eq!(repo.head().unwrap().target(), Some(tip));
    assert_eq!(second.commit().unwrap_err().kind(), ErrorKind::Conflict);
    assert_eq!(fs.cat_file("nested/new", None, None).unwrap(), b"first");
    assert!(matches!(
        fs.open("nested/new", OpenMode::Exclusive, None),
        Err(FsError::AlreadyExists(_))
    ));
    for path in [
        "",
        "../outside",
        ".git/config",
        "nested//file",
        "nested/new/child",
    ] {
        assert!(fs.open(path, OpenMode::Write, None).is_err(), "{path}");
    }
    let mut discard = fs.open("nested/new", OpenMode::Write, None).unwrap();
    discard.write_all(b"unused").unwrap();
    discard.discard().unwrap();
    drop(fs.open("dropped", OpenMode::Write, None).unwrap());
    assert_eq!(repo.head().unwrap().target(), Some(tip));
    let executable = commit(&repo, b"old", Some(tip));
    fs.pipe_file("file", b"new").unwrap();
    assert_eq!(fs.info("file").unwrap().extra["mode"], "100755");
    assert_eq!(
        repo.head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .parent_id(0)
            .unwrap(),
        executable
    );
    for path in ["submodule", "link"] {
        assert!(matches!(
            fs.open(path, OpenMode::Write, None),
            Err(FsError::NotSupported(_))
        ));
    }
    assert!(GitFs::writable(temp.path(), "HEAD").is_err());
    assert!(GitFs::writable(temp.path(), "refs/tags/snap").is_err());
}

#[test]
fn independent_branch_writers_publish_exactly_one_commit() {
    use std::sync::{Arc, Barrier};
    let temp = tempfile::tempdir().unwrap();
    let repo = Repository::init_bare(temp.path()).unwrap();
    repo.set_head("refs/heads/main").unwrap();
    let mut config = repo.config().unwrap();
    config.set_str("user.name", "Test").unwrap();
    config.set_str("user.email", "test@example.org").unwrap();
    let first = commit(&repo, b"base", None);
    let barrier = Arc::new(Barrier::new(2));
    let workers: Vec<_> = [b'a', b'b']
        .into_iter()
        .map(|byte| {
            let fs = GitFs::writable(temp.path(), "main").unwrap();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut writer = fs.open("file", OpenMode::Write, None).unwrap();
                writer.write_all(&[byte]).unwrap();
                barrier.wait();
                writer.commit().map(|()| byte).map_err(|e| e.kind())
            })
        })
        .collect();
    let (wins, failures): (Vec<_>, Vec<_>) = workers
        .into_iter()
        .map(|w| w.join().unwrap())
        .partition(Result::is_ok);
    assert_eq!(wins.len(), 1);
    assert_eq!(failures, [Err(fsspec_rs::ErrorKind::Conflict)]);
    assert_eq!(
        repo.head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .parent_id(0)
            .unwrap(),
        first
    );
    assert_eq!(
        GitFs::new(temp.path(), "main")
            .unwrap()
            .cat_file("file", None, None)
            .unwrap(),
        [wins[0].unwrap()]
    );
}
