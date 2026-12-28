"""Expose a registered Rust filesystem through Python fsspec."""

from __future__ import annotations

from shutil import copyfileobj

from fsspec_rs import fsspec_rs as _native
from fsspec_rs._conditions import pipe_file as _pipe_file, reject_unsupported_conditions
from fsspec_rs._files import FileSystem, _NativeFile
from fsspec_rs._ranges import cat_ranges as _cat_ranges
from fsspec_rs._watch import PathEvent, PathWatch


class _RegistryWatch(PathWatch):
    def __init__(self, watch, name):
        super().__init__(watch)
        self._name = name

    def wait(self, timeout=None):
        event = super().wait(timeout)
        return None if event is None else PathEvent(self._name(event.path), event.kind)


@reject_unsupported_conditions
class RegistryFileSystem(FileSystem):
    """Subclass with the protocol name registered by the native backend."""

    storage_options_type = None

    def __init__(self, **storage_options):
        super().__init__(**storage_options)
        # Unknown protocols fall back to Python fsspec, which would recurse here.
        if not isinstance(self.protocol, str) or self.protocol not in _native.protocols():
            raise ValueError(f"Native filesystem {self.protocol!r} is not registered")
        self._options = storage_options

    def _resolve(self, path):
        # The factory chooses the instance from the URL and storage options.
        return _native._resolve_native(self.unstrip_protocol(self._strip_protocol(path)), self._options)

    def _name(self, fs, key):
        # Restore the factory scope so ls, info and watch paths can be reopened.
        return self._strip_protocol(fs.unstrip_protocol(key))

    def ls(self, path, detail=True, **kwargs):
        fs, key = self._resolve(path)
        entries = fs.ls(key, detail=True)
        for entry in entries:
            entry["name"] = self._name(fs, entry["name"])
        return entries if detail else [entry["name"] for entry in entries]

    def info(self, path, **kwargs):
        fs, key = self._resolve(path)
        entry = fs.info(key)
        entry["name"] = self._name(fs, entry["name"])
        return entry

    def _open(self, path, mode="rb", block_size=None, autocommit=True, cache_options=None, cache_type=None, **kwargs):
        if not autocommit:
            raise NotImplementedError("Native handles commit on close")
        fs, key = self._resolve(path)
        return _NativeFile(self, path, mode, fs.open(key, mode, cache_type=cache_type, block_size=block_size))

    def mkdir(self, path, create_parents=True, **kwargs):
        fs, key = self._resolve(path)
        fs.mkdir(key, create_parents=create_parents)

    def rmdir(self, path):
        fs, key = self._resolve(path)
        fs.rmdir(key)

    def rm_file(self, path):
        fs, key = self._resolve(path)
        fs.rm_file(key)

    def cp_file(self, path1, path2, **kwargs):
        # The destination may belong to a different native instance.
        with self.open(path1, "rb") as src, self.open(path2, "wb") as dst:
            copyfileobj(src, dst)

    def cat_file(self, path, start=None, end=None, condition=None, **kwargs):
        fs, key = self._resolve(path)
        return bytes(fs.cat_file(key, start=start, end=end, condition=condition))

    def pipe_file(self, path, value, mode="overwrite", *, condition=None, **kwargs):
        fs, key = self._resolve(path)
        return _pipe_file(fs, key, value, mode, condition)

    def read(self, path, start=None, end=None, condition=None):
        fs, key = self._resolve(path)
        return fs.read(key, start=start, end=end, condition=condition)

    def write(self, path, data, condition=None):
        fs, key = self._resolve(path)
        return fs.write(key, data, condition=condition)

    def read_ranges(self, path, ranges, **kwargs):
        fs, key = self._resolve(path)
        return fs.read_ranges(key, ranges, **kwargs)

    def cat_ranges(self, paths, starts, ends, max_gap=None, on_error="return", **kwargs):
        return _cat_ranges(self, paths, starts, ends, max_gap, on_error, **kwargs)

    def io_capabilities(self, path=""):
        fs, _ = self._resolve(path)
        return fs.io_capabilities()

    def watch(self, path, *, recursive=False, poll_interval=None):
        fs, key = self._resolve(path)
        if not hasattr(fs, "watch"):
            raise NotImplementedError("Path watches require a native build")
        return _RegistryWatch(fs.watch(key, recursive, poll_interval), lambda name: self._name(fs, name))
