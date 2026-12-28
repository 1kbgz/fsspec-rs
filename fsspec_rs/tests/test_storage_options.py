"""Backend options can be inspected and validated before opening a filesystem."""

import json
import pickle
import subprocess
import sys
from dataclasses import asdict, fields
from decimal import Decimal
from enum import IntEnum
from pathlib import Path

import fsspec
import pytest
from fsspec.config import conf

import fsspec_rs
from fsspec_rs import (
    GitFileSystem,
    GitFileSystemOptions,
    LocalFileSystem,
    LocalFileSystemOptions,
    MemoryFileSystem,
    RegistryFileSystem,
    S3FileSystem,
    S3FileSystemOptions,
)


def test_native_registry_storage_options_schema():
    local = fsspec_rs.storage_options_schema("file")
    assert "auto_mkdir" in local["properties"]
    assert local == fsspec_rs.storage_options_schema("local")
    assert fsspec_rs.storage_options_schema("memory")["properties"] == {}
    assert fsspec_rs.storage_options_schema("unregistered-native-protocol") is None


def test_local_storage_options(tmp_path):
    cls = fsspec.get_filesystem_class("file-rs")
    assert cls.storage_options_type is LocalFileSystemOptions
    assert [field.name for field in fields(cls.storage_options_type)] == ["auto_mkdir"]
    options = cls.storage_options_type(auto_mkdir=True)
    fs = cls(**asdict(options), max_paths=3)
    assert fs.auto_mkdir is True
    assert type(fs.storage_options) is dict
    assert fs.storage_options == {"auto_mkdir": True, "max_paths": 3}
    assert fs.dircache.max_paths == 3
    fs.pipe_file(str(tmp_path / "a" / "b"), b"ok")
    assert (tmp_path / "a" / "b").read_bytes() == b"ok"
    assert LocalFileSystem(True).auto_mkdir is True
    with pytest.raises((TypeError, ValueError)):
        cls.storage_options_type(auto_mkdir="false")


def test_empty_memory_and_unknown_registry_options():
    cls = fsspec.get_filesystem_class("memory-rs")
    assert cls is MemoryFileSystem
    assert fields(cls.storage_options_type) == ()
    assert RegistryFileSystem.storage_options_type is None
    with pytest.raises((TypeError, ValueError)):
        cls.storage_options_type(unknown=True)
    fs = cls(max_paths=3)
    assert fs.dircache.max_paths == 3
    assert fs.storage_options == {"max_paths": 3}
    assert pickle.loads(pickle.dumps(fs)) is fs


def test_local_aliases_respect_config_and_explicit_options(monkeypatch):
    assert fsspec.get_filesystem_class("local-rs") is fsspec.get_filesystem_class("file-rs")
    monkeypatch.setitem(conf, "file-rs", {"auto_mkdir": True})
    fs = fsspec.filesystem("local-rs", auto_mkdir=False)
    assert fs.auto_mkdir is False
    assert fs is fsspec.filesystem("file-rs", auto_mkdir=False)
    assert pickle.loads(pickle.dumps(fs)) is fs
    assert fsspec.filesystem("file-rs").auto_mkdir is True


def test_git_storage_options():
    cls = fsspec.get_filesystem_class("git-rs")
    assert cls.storage_options_type is GitFileSystemOptions
    assert cls.storage_options_type().writable is False
    with pytest.raises((TypeError, ValueError)):
        cls(writable="false")


@pytest.mark.parametrize("kwargs", [{"path": False}, {"fo": 0}, {"ref": False}])
def test_invalid_git_options_do_not_select_defaults(kwargs):
    with pytest.raises((TypeError, ValueError), match="path|ref"):
        GitFileSystem(**kwargs)


def test_s3_url_storage_options(monkeypatch):
    monkeypatch.setitem(conf, "s3", {"region": "us-east-1"})
    fs, path = fsspec.core.url_to_fs("s3-rs://data/example", anon=True, client_options={"max_retries": 0}, skip_instance_cache=True)
    assert path == "data/example"
    assert fs.bucket == "data"
    assert type(fs.storage_options) is dict
    assert fs.storage_options == {"bucket": "data", "anon": True, "client_options": {"max_retries": 0}}
    assert not hasattr(fs, "config")
    assert not hasattr(fs, "configuration")


def test_secret_repr_and_instance_cache(monkeypatch):
    monkeypatch.setitem(conf, "s3", {})
    cls = fsspec.get_filesystem_class("s3-rs")
    assert cls.storage_options_type is S3FileSystemOptions
    first = cls.storage_options_type(bucket="data", key="key1", secret="secret1", token="token1")
    second = cls.storage_options_type(bucket="data", key="key1", secret="secret2", token="token1")
    assert repr(first) == repr(second)
    assert all(value not in repr(first) for value in ("key1", "secret1", "token1"))
    fs = cls(**asdict(first))
    assert fs.storage_options == asdict(first)
    assert fs is cls(**asdict(first))
    assert fs is not cls(**asdict(second))


def test_s3_defaults_are_part_of_instance_identity(monkeypatch):
    monkeypatch.setitem(conf, "s3", {"key": "user", "secret": "first"})
    first = S3FileSystem(bucket="data")
    monkeypatch.setitem(conf, "s3", {"key": "user", "secret": "second"})
    second = S3FileSystem(bucket="data")
    assert first is not second
    assert first.storage_options == second.storage_options == {"bucket": "data"}


@pytest.mark.parametrize("constructor, kwargs", [(S3FileSystemOptions, {"secret": "private-value"}), (S3FileSystem, {})])
def test_storage_options_error_hides_credentials(monkeypatch, constructor, kwargs):
    monkeypatch.setitem(conf, "s3", {"secret": "private-value"})
    with pytest.raises(ValueError) as caught:
        constructor(bucket="data", **kwargs)
    assert "private-value" not in str(caught.value)


@pytest.mark.parametrize("constructor, kwargs", [(S3FileSystemOptions, {"secret": "private-value"}), (S3FileSystem, {})])
def test_pydantic_errors_redact_credential_inputs(monkeypatch, constructor, kwargs):
    pydantic = pytest.importorskip("pydantic", minversion="2")
    monkeypatch.setitem(conf, "s3", {"secret": "private-value"})
    with pytest.raises(pydantic.ValidationError) as caught:
        constructor(bucket="data", **kwargs)
    assert "private-value" not in repr(caught.value.errors())
    assert "private-value" not in caught.value.json()


@pytest.mark.parametrize("timeout", [Decimal("0.25"), 0.25])
def test_numeric_client_options(timeout):
    class Retries(IntEnum):
        ONCE = 1

    options = S3FileSystemOptions(bucket="data", client_options={"max_retries": Retries.ONCE, "connect_timeout": timeout})
    assert options.client_options == {"max_retries": 1, "connect_timeout": 0.25}
    assert type(options.client_options["connect_timeout"]) is float
    assert type(options.client_options["max_retries"]) is int


@pytest.mark.parametrize(
    "options",
    [
        {"key": "incomplete"},
        {"token": "token"},
        {"anon": True, "profile": "dev"},
        {"profile": " "},
        {"anon": "false"},
        {"bucket": "a/b"},
        {"region": 0},
        {"endpoint_url": False},
        {"client_options": {"max_retries": 2**64}},
        {"client_options": {"request_timeout": 1e-10}},
        {"client_options": {"connect_timeout": 1e22}},
        {"client_options": {"max_retries": True}},
        {"client_options": {"connect_timeout": 0}},
        {"client_options": {"bogus": 1}},
    ],
)
def test_invalid_s3_options(options, monkeypatch):
    monkeypatch.setitem(conf, "s3", {})
    options.setdefault("bucket", "test")
    for constructor in (S3FileSystem.storage_options_type, S3FileSystem):
        with pytest.raises((ValueError, TypeError)):
            constructor(**options)


@pytest.mark.parametrize("cls,name", [(LocalFileSystem, "local"), (S3FileSystem, "s3"), (GitFileSystem, "git"), (MemoryFileSystem, "memory")])
def test_rust_schema_matches_model(cls, name):
    pydantic = pytest.importorskip("pydantic", minversion="2")
    path = Path(__file__).resolve().parents[2] / "rust" / "schemas" / f"{name}.json"
    if not (path.parents[1] / "Cargo.toml").exists():
        pytest.skip("Rust sources are not installed in wheels")
    assert json.loads(path.read_text()) == pydantic.TypeAdapter(cls.storage_options_type).json_schema()


@pytest.mark.parametrize(
    "cls, options, location",
    [
        (LocalFileSystem, {"auto_mkdir": "false"}, ("auto_mkdir",)),
        (GitFileSystem, {"writable": "false"}, ("writable",)),
        (S3FileSystem, {"bucket": "a/b"}, ("bucket",)),
        (S3FileSystem, {"bucket": "test", "client_options": {"max_retries": -1}}, ("client_options", "max_retries")),
        (S3FileSystem, {"bucket": "test", "client_options": {"typo": 1}}, ("client_options", "typo")),
    ],
)
def test_constructor_uses_pydantic(cls, options, location):
    pydantic = pytest.importorskip("pydantic", minversion="2")
    with pytest.raises(pydantic.ValidationError) as caught:
        cls(**options)
    assert caught.value.errors()[0]["loc"] == location


def test_without_pydantic():
    # Exercise the base installation even when the development extra includes Pydantic.
    subprocess.run(
        [
            sys.executable,
            "-c",
            """
import sys
from dataclasses import asdict

sys.modules["pydantic"] = None
from fsspec_rs import LocalFileSystem, S3FileSystemOptions

assert asdict(LocalFileSystem.storage_options_type()) == {"auto_mkdir": False}
assert LocalFileSystem(auto_mkdir=True).auto_mkdir
try:
    S3FileSystemOptions(bucket="test", client_options={"max_retries": -1})
except ValueError as exc:
    assert "max_retries" in str(exc)
else:
    raise AssertionError("negative retry limit accepted")
""",
        ],
        check=True,
    )
