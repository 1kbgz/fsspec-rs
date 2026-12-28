"""fsspec-rs: fsspec-compatible backends with Rust acceleration."""

__version__ = "0.6.0"

import json as _json
import os as _os
from pathlib import Path as _Path

_PREFIX = _Path(__file__).resolve().parent
if _os.name == "nt" and (_PREFIX / "lib").is_dir():
    # The extension links libfsspec from here; Windows does not search the extension's own directory.
    _DLL_DIRECTORY = _os.add_dll_directory(str(_PREFIX / "lib"))

# Re-export Rust types
# Register with fsspec so protocols are usable immediately after import
from fsspec.registry import register_implementation as _register

# Re-export Python wrappers
from fsspec_rs import fsspec_rs as _native
from fsspec_rs._registry import RegistryFileSystem
from fsspec_rs._watch import PathEvent, PathWatch
from fsspec_rs.fsspec_rs import (
    CancelledError,
    ConflictError,
    CorruptError,
    FileInfo,
    FileType,
    GapError,
    IoCapabilities,
    Match,
    Missing,
    RangeReadResult,
    ReadResult,
    RustLocalFile,
    RustLocalFs,
    RustMemoryFile,
    RustMemoryFs,
    UnavailableError,
    UnknownOutcomeError,
    Validator,
    WriteResult,
)
from fsspec_rs.git import GitFileSystem, GitFileSystemOptions
from fsspec_rs.local import LocalFile, LocalFileSystem, LocalFileSystemOptions
from fsspec_rs.memory import MemoryFile, MemoryFileSystem, MemoryFileSystemOptions

_register("git-rs", GitFileSystem)
_register("file-rs", LocalFileSystem)
_register("local-rs", LocalFileSystem)
_register("memory-rs", MemoryFileSystem)
if hasattr(_native, "RustS3Fs"):
    from fsspec_rs.fsspec_rs import RustS3File, RustS3Fs
    from fsspec_rs.s3 import S3File, S3FileSystem, S3FileSystemOptions

    _register("s3-rs", S3FileSystem)
del _register


def get_prefix() -> str:
    """The installed package directory, usable as a CMake prefix for libfsspec."""
    return str(_PREFIX)


def storage_options_schema(protocol: str) -> dict | bool | None:
    """Inspect a native registry protocol without opening it."""
    schema = _native.storage_options_schema(protocol)
    return None if schema is None else _json.loads(schema)


def get_include() -> str:
    """The directory holding ``fsspec/fsspec.h``."""
    return str(_Path(get_prefix()) / "include")


def get_library_dirs() -> list[str]:
    """Directories holding the bundled libfsspec shared library."""
    return [str(_Path(get_prefix()) / "lib")]


def get_libraries() -> list[str]:
    """Link names for libfsspec, for ``-l`` or ``target_link_libraries``."""
    return ["fsspec"]
