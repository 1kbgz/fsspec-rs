"""Text handles with the same write lifecycle as native binary handles."""

from __future__ import annotations

import io

from fsspec.spec import AbstractFileSystem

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
