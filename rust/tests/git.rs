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
