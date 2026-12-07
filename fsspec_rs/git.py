"""Read committed files from a local Git repository."""

import io
import os

from fsspec.spec import AbstractFileSystem

from fsspec_rs.fsspec_rs import RustGitFs


class GitFileSystem(AbstractFileSystem):
    """Read a working or bare repository at HEAD, a branch, a tag, or a commit."""

    protocol = "git-rs"
    root_marker = ""
    cachable = False  # A relative repository or the default repository depends on cwd.

    def __init__(self, path=None, fo=None, ref=None, **kwargs):
        if kwargs.get("target_protocol") not in (None, "file", "local"):
            raise ValueError("Git requires a local repository")
        super().__init__(**kwargs)
        self.path = os.path.abspath(fo or path or os.curdir)
        self.ref = ref or "HEAD"
        self._rust = RustGitFs(self.path, self.ref)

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

    def cat_file(self, path, start=None, end=None, ref=None, **kwargs):
        if "condition" in kwargs:
            raise NotImplementedError("Git reads do not support conditions")
        return self._backend(ref).cat_file(self._strip_protocol(path), start, end)

    def _open(self, path, mode="rb", block_size=None, autocommit=True, cache_options=None, **kwargs):
        if mode != "rb":
            raise NotImplementedError("Git trees are read-only")
        return io.BufferedReader(io.BytesIO(self.cat_file(path, **kwargs)))

    def mkdir(self, path, create_parents=True, **kwargs):
        raise NotImplementedError("Git trees are read-only")

    def makedirs(self, path, exist_ok=False):
        raise NotImplementedError("Git trees are read-only")

    def rmdir(self, path):
        raise NotImplementedError("Git trees are read-only")
