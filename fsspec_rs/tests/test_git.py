import os
import subprocess

import fsspec
import pytest

from fsspec_rs import GitFileSystem


def git(path, *args):
    return subprocess.run(
        ["git", "-C", str(path), "-c", "user.name=Test", "-c", "user.email=t@example.org", *args],
        env={**os.environ, "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull},
        stdout=subprocess.PIPE,
        check=True,
    ).stdout.strip()


@pytest.fixture
def repository(tmp_path):
    repo = tmp_path / "test repo"
    repo.mkdir()
    git(repo, "init", "-b", "main")
    (repo / "dir").mkdir()
    path = repo / "dir" / "binary"
    path.write_bytes(b"first\x00\xff")
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "first")
    git(repo, "tag", "-am", "snapshot", "snap")
    path.write_bytes(b"second")
    git(repo, "commit", "-qam", "second")
    path.write_bytes(b"uncommitted")
    return repo


def test_fsspec_urls_and_metadata(repository, monkeypatch):
    repo = repository
    url = f"git-rs://{repo}:snap@dir/binary"
    fs, path = fsspec.core.url_to_fs(url)
    assert fs.unstrip_protocol(path) == url
    assert path == "dir/binary"
    assert fs.ls("/", detail=False) == ["dir"]
    assert fs.ls("dir") == [fs.info(path)]
    assert fs.find("") == [path]
    assert fs.info(path)["mode"] == "100644"
    assert fs.ukey(path) == git(repo, "rev-parse", "snap:dir/binary").decode()
    assert fs.ukey(path, ref="main") != fs.ukey(path)
    assert fs.cat_file(path, -2) == b"\x00\xff"
    with fsspec.open(url) as reader:
        reader.seek(2)
        assert reader.read(2) == b"rs"
        assert not reader.writable()
    with fs.open(path, ref="main", mode="rt") as reader:
        assert reader.read() == "second"
    with fsspec.open(f"git-rs://snap@dir/binary::file://{repo}") as reader:
        assert reader.read() == b"first\x00\xff"
    monkeypatch.chdir(repo)
    with fsspec.open("git-rs://dir/binary") as reader:
        assert reader.read() == b"second"
    with fsspec.open("git-rs://snap@dir/binary") as reader:
        assert reader.read() == b"first\x00\xff"


def test_read_only_errors_and_bare_repository(repository, tmp_path):
    bare = tmp_path / "bare.git"
    git(tmp_path, "clone", "--bare", str(repository), str(bare))
    fs = GitFileSystem(fo=bare, ref="main")
    assert fs.cat_file("dir/binary") == b"second"
    for path in ["missing", "../outside", "dir/binary/missing"]:
        with pytest.raises((FileNotFoundError, NotADirectoryError)):
            fs.info(path)
    with pytest.raises(IsADirectoryError):
        fs.open("dir")
    with pytest.raises(FileNotFoundError):
        fs.cat_file("dir/binary", ref="missing-branch")
    for mode in ["wb", "ab", "xb", "rb+"]:
        with pytest.raises(NotImplementedError):
            fs.open("dir/binary", mode)
    with pytest.raises(NotImplementedError):
        fs.mkdir("dir/new")
    with pytest.raises(NotImplementedError):
        fs.rm_file("dir/binary")
    assert fs.cat_file("dir/binary") == b"second"
