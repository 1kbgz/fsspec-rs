"""Text handles with the same write lifecycle as native binary handles."""

from __future__ import annotations

import io

from fsspec.spec import AbstractBufferedFile, AbstractFileSystem

from fsspec_rs._watch import PathWatch


class _TextFile(io.TextIOWrapper):
    def discard(self):
        try:
            buffer = self.buffer
        except ValueError:  # detached
            return
        if buffer is not None and not buffer.closed:
            buffer.discard()

    def __exit__(self, exc_type, exc_value, traceback):
        if exc_type is None:
            self.close()
        else:
            self.discard()

    def __del__(self):
        self.discard()


class FileSystem(AbstractFileSystem):
    storage_options_type = None

    def watch(self, path: str, *, recursive: bool = False, poll_interval: float | None = None) -> PathWatch:
        """Watch a file or directory. Set poll_interval in seconds to allow metadata polling."""
        watch = getattr(getattr(self, "_rust", None), "watch", None)
        if watch is None:
            raise NotImplementedError("Path watches require a native build")
        return PathWatch(watch(self._strip_protocol(path), recursive, poll_interval))

    def open(self, path, mode="rb", block_size=None, cache_options=None, compression=None, **kwargs):
        if "b" not in mode and compression is None:
            text_kwargs = {key: kwargs.pop(key) for key in ("encoding", "errors", "newline") if key in kwargs}
            binary = super().open(path, mode.replace("t", "") + "b", block_size, cache_options, **kwargs)
            return _TextFile(binary, **text_kwargs)
        return super().open(path, mode, block_size, cache_options, compression, **kwargs)


class _NativeFile(AbstractBufferedFile):
    """Use the native file's buffering, position and commit lifecycle."""

    def __init__(self, fs, path, mode, handle):
        self._rust_file = handle
        self.path = path
        self.mode = mode
        self.fs = fs
        # Do NOT call super().__init__() — we are a thin wrapper, and
        # AbstractBufferedFile's __init__ tries to call size() etc.
        # which does not apply for write-mode files. Instead we just
        # set the minimum attributes that __repr__ et al. need.
        self.blocksize = 0
        self.loc = 0

    # io.RawIOBase-like interface

    def read(self, length: int = -1) -> bytes:
        data = bytes(self._rust_file.read(length))
        self.loc += len(data)
        return data

    def write(self, data: bytes) -> int:
        n = self._rust_file.write(data)
        self.loc += n
        return n

    def seek(self, loc: int, whence: int = 0) -> int:
        pos = self._rust_file.seek(loc, whence)
        self.loc = pos
        return pos

    def tell(self) -> int:
        return self._rust_file.tell()

    def flush(self, force: bool = False):
        self._rust_file.flush()

    def close(self):
        self._rust_file.close()

    def discard(self):
        """Discard pending writes and close; direct local writes cannot be undone."""
        self._rust_file.discard()

    def __del__(self):
        if not self.closed:
            self.discard()

    @property
    def closed(self) -> bool:
        return self._rust_file is None or self._rust_file.closed

    def readable(self) -> bool:
        return "r" in self.mode

    def writable(self) -> bool:
        return "w" in self.mode or "a" in self.mode or "x" in self.mode

    def seekable(self) -> bool:
        return True

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc_value, traceback):
        if exc_type is None:
            self.close()
        else:
            self.discard()
