from __future__ import annotations

from collections.abc import Sequence
from dataclasses import asdict

from fsspec.config import conf
from fsspec.spec import AbstractBufferedFile

from fsspec_rs._conditions import pipe_file as _pipe_file, reject_unsupported_conditions
from fsspec_rs._files import FileSystem
from fsspec_rs._ranges import cat_ranges as _cat_ranges
from fsspec_rs._storage_options import S3ClientOptions, S3FileSystemOptions
from fsspec_rs.fsspec_rs import IoCapabilities, Match, Missing, RangeReadResult, ReadResult, RustS3Fs, WriteResult


class _S3Defaults:
    def __get__(self, instance, owner):
        return conf.get("s3", {})


@reject_unsupported_conditions
class S3FileSystem(FileSystem):
    """S3 filesystem backed by the Rust ``S3Fs`` implementation.

    The protocol is registered as ``"s3-rs"`` so it can coexist with the
    pure-Python ``s3fs.S3FileSystem`` which owns the ``"s3"`` protocol.

    Credential resolution:
      1. Explicit keyword arguments (``key``, ``secret``, ``endpoint_url``, …)
      2. Values from ``fsspec.config.conf["s3"]`` (populated from ``FSSPEC_S3_*``
         environment variables)
      3. AWS environment credentials, then the AWS SDK chain for AWS endpoints.

    Use ``profile`` to select a named AWS profile instead of static credentials.

    Key, secret and optional token are selected together from one source.
    ``client_options`` accepts ``connect_timeout`` and ``request_timeout`` in
    seconds, ``max_retries``, and ``conditional_multipart`` for endpoints supporting
    create-only multipart completion. Typed writes always disable automatic retries.
    """

    storage_options_type = S3FileSystemOptions
    protocol = ("s3-rs",)
    # fsspec already includes s3-rs defaults in the cache key, but we also read s3.
    _s3_defaults = _S3Defaults()
    _extra_tokenize_attributes = ("_s3_defaults",)

    @classmethod
    def _strip_protocol(cls, path):
        """Strip ``s3-rs://`` prefix, returning ``bucket/key``."""
        for proto in cls.protocol:
            prefix = f"{proto}://"
            if path.startswith(prefix):
                return path[len(prefix) :].lstrip("/")
        return path

    @staticmethod
    def _get_kwargs_from_urls(path):
        """Extract ``bucket`` from a ``s3-rs://bucket/key`` URL."""
        for proto in ("s3-rs",):
            prefix = f"{proto}://"
            if path.startswith(prefix):
                rest = path[len(prefix) :].lstrip("/")
                bucket = rest.split("/", 1)[0]
                if bucket:
                    return {"bucket": bucket}
        return {}

    def unstrip_protocol(self, path):
        """Reconstruct ``s3-rs://bucket/key`` from ``bucket/key``."""
        if path == self.bucket:
            return f"s3-rs://{self.bucket}"
        bucket_prefix = f"{self.bucket}/"
        if path.startswith(bucket_prefix):
            key = path[len(bucket_prefix) :]
            return f"s3-rs://{self.bucket}/{key}" if key else f"s3-rs://{self.bucket}"
        return f"s3-rs://{self.bucket}/{path}" if path else f"s3-rs://{self.bucket}"

    def __init__(
        self,
        bucket: str | None = None,
        key: str | None = None,
        secret: str | None = None,
        endpoint_url: str | None = None,
        region: str | None = None,
        token: str | None = None,
        anon: bool = False,
        client_kwargs: dict | None = None,
        client_options: S3ClientOptions | None = None,
        profile: str | None = None,
        **storage_options,
    ):
        super().__init__(**storage_options)
        if bucket is None:
            raise ValueError("bucket is required unless it is provided by an s3-rs:// URL")

        # Merge from fsspec.config.conf (populated by FSSPEC_S3_* env vars)
        s3_conf = self._s3_defaults
        if profile is None and key is None and secret is None and token is None:
            if not anon:
                profile = s3_conf.get("profile")
            key = s3_conf.get("key")
            secret = s3_conf.get("secret")
            token = s3_conf.get("token")
        if endpoint_url in (None, ""):
            endpoint_url = s3_conf.get("endpoint_url")
        if region in (None, ""):
            region = s3_conf.get("region")

        # Also honour client_kwargs.endpoint_url (s3fs convention)
        if client_kwargs and endpoint_url in (None, ""):
            endpoint_url = client_kwargs.get("endpoint_url")

        options = self.storage_options_type(
            bucket=bucket,
            key=key,
            secret=secret,
            endpoint_url=endpoint_url,
            region=region,
            token=token,
            anon=anon,
            client_options=client_options,
            profile=profile,
        )
        self._rust = RustS3Fs(**asdict(options))
        self.bucket = options.bucket

    # Core primitives — delegated to Rust

    def ls(self, path: str, detail: bool = True, **kwargs):
        return self._rust.ls(path, detail=detail)

    def info(self, path: str, **kwargs):
        return self._rust.info(path)

    def _open(
        self,
        path: str,
        mode: str = "rb",
        block_size=None,
        autocommit: bool = True,
        cache_options=None,
        cache_type=None,
        **kwargs,
    ):
        """Return a Rust-backed S3 file object."""
        if "condition" in kwargs:
            raise NotImplementedError("conditions are supported by read/write, not open")
        return S3File(
            self,
            path,
            mode=mode,
            cache_type=cache_type,
            block_size=block_size,
        )

    def mkdir(self, path: str, create_parents: bool = True, **kwargs):
        return self._rust.mkdir(path, create_parents=create_parents)

    def rmdir(self, path: str):
        return self._rust.rmdir(path)

    def rm_file(self, path: str):
        return self._rust.rm_file(path)

    def rm(self, path, recursive: bool = False, maxdepth=None):
        if isinstance(path, str):
            return self._rust.rm(path, recursive=recursive)
        for p in path:
            self._rust.rm(p, recursive=recursive)

    def cp_file(self, path1: str, path2: str, **kwargs):
        return self._rust.cp_file(path1, path2)

    # Higher-level helpers — delegated to Rust for speed

    def exists(self, path: str, **kwargs) -> bool:
        return self._rust.exists(path)

    def isdir(self, path: str) -> bool:
        return self._rust.isdir(path)

    def isfile(self, path: str) -> bool:
        return self._rust.isfile(path)

    def size(self, path: str) -> int:
        return self._rust.size(path)

    def read(self, path: str, start=None, end=None, condition: Match | Missing | None = None) -> ReadResult:
        return self._rust.read(path, start=start, end=end, condition=condition)

    def write(self, path: str, data: bytes, condition: Match | Missing | None = None) -> WriteResult:
        return self._rust.write(path, data, condition=condition)

    def read_ranges(
        self,
        path: str,
        ranges: Sequence[tuple[int | None, int | None]],
        *,
        condition: Match | Missing | None = None,
        max_gap: int = 65536,
        max_request_size: int = 8388608,
        max_concurrency: int = 8,
    ) -> RangeReadResult:
        return self._rust.read_ranges(
            self._strip_protocol(path),
            ranges,
            condition=condition,
            max_gap=max_gap,
            max_request_size=max_request_size,
            max_concurrency=max_concurrency,
        )

    def cat_ranges(self, paths, starts, ends, max_gap=None, on_error="return", **kwargs):
        return _cat_ranges(self, paths, starts, ends, max_gap=max_gap, on_error=on_error, **kwargs)

    def io_capabilities(self) -> IoCapabilities:
        return self._rust.io_capabilities()

    def cat_file(self, path: str, start=None, end=None, condition: Match | Missing | None = None, **kwargs) -> bytes:
        if condition is not None:
            return self.read(path, start=start, end=end, condition=condition).data
        return bytes(self._rust.cat_file(path, start=start, end=end))

    def pipe_file(self, path: str, value: bytes, mode="overwrite", *, condition: Match | Missing | None = None, **kwargs):
        return _pipe_file(self._rust, path, value, mode, condition)

    def head(self, path: str, size: int = 1024) -> bytes:
        return bytes(self._rust.head(path, size))

    def tail(self, path: str, size: int = 1024) -> bytes:
        return bytes(self._rust.tail(path, size))

    def walk(self, path: str, maxdepth=None, topdown: bool = True, **kwargs):
        entries = self._rust.walk(path, max_depth=maxdepth, topdown=topdown)
        yield from entries

    def find(self, path: str, maxdepth=None, withdirs: bool = False, **kwargs):
        return self._rust.find(path, max_depth=maxdepth, with_dirs=withdirs)

    def __repr__(self) -> str:
        return f"S3FileSystem(bucket='{self.bucket}')"


class S3File(AbstractBufferedFile):
    """File-like wrapper delegating to the Rust ``RustS3File``."""

    def __init__(self, fs: S3FileSystem, path: str, mode: str = "rb", cache_type=None, block_size=None, **kwargs):
        self._rust_file = None  # set early so __del__/closed don't blow up
        if "condition" in kwargs:
            raise NotImplementedError("conditions are supported by read/write, not open")
        open_kwargs = {}
        if cache_type is not None:
            open_kwargs["cache_type"] = cache_type
        if block_size is not None:
            open_kwargs["block_size"] = block_size
        self._rust_file = fs._rust.open(path, mode, **open_kwargs)
        self.path = path
        self.mode = mode
        self.fs = fs
        # Minimal attributes — don't call super().__init__()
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

    def __repr__(self) -> str:
        state = "closed" if self.closed else "open"
        return f"S3File('{self.path}', {state})"
