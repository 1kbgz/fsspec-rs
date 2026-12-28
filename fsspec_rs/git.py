"""Read committed files from a local Git repository."""

import io
import os

from fsspec_rs._conditions import pipe_file as _pipe_file, reject_unsupported_conditions
from fsspec_rs._files import FileSystem
from fsspec_rs._ranges import cat_ranges as _cat_ranges
from fsspec_rs._storage_options import GitFileSystemOptions
from fsspec_rs.fsspec_rs import RustGitFs


class _GitReader(io.BufferedReader):
    discard = io.BufferedReader.close


@reject_unsupported_conditions
class GitFileSystem(FileSystem):
    """Read committed Git files, or write one file per commit on a named bare branch."""

    storage_options_type = GitFileSystemOptions
    protocol = "git-rs"
    root_marker = ""
    cachable = False  # A relative repository or the default repository depends on cwd.

    def __init__(self, path=None, fo=None, ref=None, writable=False, **kwargs):
        if kwargs.get("target_protocol") not in (None, "file", "local"):
            raise ValueError("Git requires a local repository")
        super().__init__(**kwargs)
        if fo not in (None, ""):
            path = fo
        if isinstance(path, os.PathLike):
            path = os.fspath(path)
        options = self.storage_options_type(
            path=os.curdir if path in (None, "") else path,
            ref="HEAD" if ref in (None, "") else ref,
            writable=writable,
        )
        self.path = os.path.abspath(options.path)
        self.ref = options.ref
        self._writable = options.writable
        self._rust = RustGitFs(self.path, self.ref, self._writable)

    @classmethod
    def _get_kwargs_from_urls(cls, path):
        repo, ref, _ = RustGitFs.split_url(path.removeprefix("git-rs://"))
        return {key: value for key, value in (("path", repo), ("ref", ref)) if value is not None}

    @classmethod
    def _strip_protocol(cls, path):
        path = os.fspath(path)
        if path.startswith("git-rs://"):
            return RustGitFs.split_url(path[len("git-rs://") :])[2]
        return path.strip("/")

    def unstrip_protocol(self, name):
        return f"git-rs://{self.path}:{self.ref}@{self._strip_protocol(name)}"

    def _backend(self, ref):
        return self._rust if ref is None or ref == self.ref else RustGitFs(self.path, ref)

    def ls(self, path, detail=True, ref=None, **kwargs):
        entries = self._backend(ref).ls(self._strip_protocol(path))
        return entries if detail else [entry["name"] for entry in entries]

    def info(self, path, ref=None, **kwargs):
        return self._backend(ref).info(self._strip_protocol(path))

    def ukey(self, path, ref=None):
        return self.info(path, ref=ref)["hex"]

    def read(self, path, start=None, end=None, condition=None, *, ref=None):
        return self._backend(ref).read(self._strip_protocol(path), start, end, condition)

    def read_ranges(self, path, ranges, *, ref=None, **options):
        return self._backend(ref).read_ranges(self._strip_protocol(path), ranges, **options)

    def cat_ranges(self, paths, starts, ends, max_gap=None, on_error="return", **options):
        return _cat_ranges(self, paths, starts, ends, max_gap=max_gap, on_error=on_error, **options)

    def io_capabilities(self):
        return self._rust.io_capabilities()

    def cat_file(self, path, start=None, end=None, ref=None, *, condition=None, **kwargs):
        return self._backend(ref).cat_file(self._strip_protocol(path), start, end, condition)

    def write(self, path, data, condition=None):
        return self._rust.write(self._strip_protocol(path), data, condition)

    def pipe_file(self, path, value, mode="overwrite", *, condition=None, **kwargs):
        return _pipe_file(self._rust, self._strip_protocol(path), value, mode, condition)

    def _open(self, path, mode="rb", block_size=None, autocommit=True, cache_options=None, **kwargs):
        if mode == "rb":
            return _GitReader(io.BytesIO(self.cat_file(path, **kwargs)))
        if not autocommit:
            raise NotImplementedError("Git supports single-file commits")
        return self._backend(kwargs.get("ref")).open_writer(self._strip_protocol(path), mode)

    def mkdir(self, path, create_parents=True, **kwargs):
        raise NotImplementedError("Git trees are read-only")

    def makedirs(self, path, exist_ok=False):
        if self._writable and exist_ok:
            return  # Git stores parent trees with the first file.
        raise NotImplementedError("Git trees are read-only")

    def rmdir(self, path):
        raise NotImplementedError("Git trees are read-only")
