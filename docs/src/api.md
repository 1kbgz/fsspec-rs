# API reference

```{eval-rst}
.. currentmodule:: fsspec_rs

.. autosummary::
   :nosignatures:

   GitFileSystem
   GitFileSystemOptions
   LocalFileSystem
   LocalFileSystemOptions
   LocalFile
   S3FileSystem
   S3FileSystemOptions
   S3File
   FileInfo
   FileType
```

## Local Git repositories

Open a committed file by branch, tag, or commit ID. The default revision is `HEAD`. Both working repositories and bare repositories are supported.

```python
import fsspec

with fsspec.open("git-rs:///srv/project:v1.0@data/orders.csv", mode="rt") as orders:
    header = orders.readline()

fs = fsspec.filesystem("git-rs", path="/srv/project", ref="main")
entries = fs.ls("data")
blob_id = fs.ukey("data/orders.csv")
```

The native Rust and C registries use `git:///srv/project:v1.0@data/orders.csv`. A native Rust build needs the `git` Cargo feature, enabled by default. The backend reads local objects through libgit2. Use a commit ID for a stable snapshot across operations. Branch reads follow new commits. Each open handle keeps its original bytes.

Listings include the object's hex ID and Git mode. Symlinks return the committed link text. Submodules appear as entries with mode `160000`. Tree paths use UTF-8. Open handles buffer their blob in memory. A single `read_ranges` resolves one blob for all requested offsets. Pass `Match(fs.read(path).validator)` to check the blob on a later read.

For writes, select a local bare repository and a named branch. Configure Git's `user.name` and `user.email` in the repository or user config.

```python
fs = fsspec.filesystem("git-rs", path="/srv/project.git", ref="main", writable=True)
with fs.open("data/orders.csv", "xb") as orders:
    orders.write(b"id,price\n1,25\n")
```

Closing a successful write creates one commit. Use `wb` to replace or create a file and `xb` to create it exclusively. A new bare repository can receive its first commit on its named default branch. Flushing keeps bytes private. An exceptional exit from `fs.open` or an explicit `discard()` abandons the write. If the branch tip changed after open, commit raises a conflict and preserves the current tip. Tags and commit IDs remain read-only.

## Filesystems

```{eval-rst}
.. autoclass:: fsspec_rs.LocalFileSystem
   :members:
   :undoc-members:
   :member-order: bysource
```

```{eval-rst}
.. autoclass:: fsspec_rs.S3FileSystem
   :members:
   :undoc-members:
   :member-order: bysource
```

## Watch a path

`fs.watch(path, *, recursive=False, poll_interval=None)` returns a `PathWatch`.
Local and memory filesystems send native notifications. For a local file that
does not exist yet, its parent directory must exist.

```python
from fsspec_rs import MemoryFileSystem

fs = MemoryFileSystem()
with fs.watch("/orders", recursive=True) as changes:
    fs.pipe_file("/orders/day/part.parquet", b"example")
    event = changes.wait(timeout=2)
    if event is not None:
        print(event.kind, event.path)
```

Use `for event in changes` or `async for event in changes` for a stream.
`wait()` and `await changes.wait_async()` accept a timeout in seconds.
Both return `None` on timeout or close. A timeout leaves the watch open.
Context exit, `close()` and cancellation of an async wait stop the subscription.

A `PathEvent` contains a path and a kind (`created`, `modified`, `removed` or
`rescan`). Directory watches include immediate children. Set `recursive=True`
for descendants. Operating systems may duplicate or combine events. Recheck the
affected path before reading it. If the 256-event queue overflows or the system
reports lost events, `rescan` asks you to refresh the watched root.

Backends without native notifications raise `NotImplementedError` unless you
pass a positive `poll_interval` in seconds. For example,
`fs.watch("bucket/orders", poll_interval=5)` permits S3 metadata requests.
Polling compares file metadata and directory listings against a starting
snapshot. Recursive polling can incur charges for many requests and can miss
short-lived changes or writes with identical metadata.

Rust callers use `fs.watch(path, recursive)` for native notifications or
`PathWatch::open(fs, path, recursive, Some(interval))` to allow polling.
Call `watch.wait(Some(timeout))` or `watch.next().await` to read events.
Drop the subscription or call `watch.cancel()` to stop it.

## S3 configuration

`S3FileSystem` and `RustS3Fs` accept `client_options`, a dictionary with
`connect_timeout` and `request_timeout` in finite positive seconds, and
`max_retries` as a nonnegative integer. The optional boolean `conditional_multipart`
enables or disables create-only multipart completion. Unknown keys and invalid values are
rejected. Omitted settings retain the backend defaults: 5 seconds to connect,
30 seconds per request, and 10 retries. Typed writes always use zero retries;
the setting applies to the general client used by reads and legacy operations.
The request timeout covers one HTTP attempt. Clients sharing an endpoint allow
up to eight simultaneous requests, including streamed bodies. HTTP 429 and 503
pause new requests across those clients for 100 ms or the numeric `Retry-After`
delay, capped at 30 seconds. New connections shuffle resolved addresses.
Interrupted reads with an ETag can resume within the configured retry limit.

For `S3FileSystem`, explicit credentials take precedence over
`fsspec.config.conf["s3"]`, then AWS environment credentials. Each source supplies
key, secret and optional token together; partial explicit credentials are errors.
`RustS3Fs` uses explicit credentials or AWS environment values directly.
`anon=True` ignores credentials. Region precedence is explicit, Python fsspec
configuration where applicable, `AWS_REGION`, then `AWS_DEFAULT_REGION`.
Custom endpoints are explicit; AWS endpoint environment variables are ignored.

To use a named AWS profile, pass `profile="analytics"` to either constructor.
A named profile takes precedence over environment keys. A missing profile fails
on first use. Combining a profile with explicit keys, a token or `anon=True`
raises an error. `S3FileSystem` also accepts `profile` in `fsspec.config.conf["s3"]`.

The bundled AWS SDK reads shared credentials and config files, including
`credential_process` and existing SSO sessions. Sign in to SSO separately.
Each client caches its credentials and refreshes temporary credentials within
one minute of expiry. Reads and writes share the same provider.
A profile region supplies the fallback after the region settings above.

For AWS endpoints without explicit credentials, the SDK uses its default
credential chain, including `AWS_PROFILE` and instance roles. Custom endpoints
require an explicit profile to use shared profile credentials.

```python
from fsspec_rs import S3FileSystem

aws = S3FileSystem(bucket="reports", profile="analytics")
local = S3FileSystem(bucket="reports", endpoint_url="http://localhost:9000", profile="minio")
```

Instance caches retain construction-time environment defaults. Explicit endpoint,
credentials and client options distinguish configured instances. To select a
new credential context in Python, pass the new credentials explicitly; bypassing
fsspec's Python cache with `skip_instance_cache=True` also creates a new native
S3 client. `S3FileSystem` and `RustS3Fs` use the built-in S3 constructor, bypassing
protocol overrides and the shared C registry cache. General `url_to_fs` calls
continue to use that registry.

## S3 object-store adapter

`fsspec_rs.obspec.S3ObjectStore(fs, *, prefix="")` provides the synchronous
`Head`, `GetRange` and `GetRanges` protocols from obspec 0.1.0. It requires a
`fsspec_rs.S3FileSystem` and shares that filesystem's native S3 client, credentials,
runtime and range-request concurrency limit. It retains its own handle, so it
remains usable after the filesystem is dropped. Construction performs no I/O.
The adapter is included in both direct builds and wheels linked to `libfsspec`;
`obspec` is not a runtime dependency.

```python
from fsspec_rs import S3FileSystem
from fsspec_rs.obspec import S3ObjectStore

fs = S3FileSystem(bucket="measurements", region="us-east-1")
store = S3ObjectStore(fs, prefix="daily")
meta = store.head("data.parquet")
footer = store.get_range("data.parquet", start=meta["size"] - 8, length=8)
buffers = store.get_ranges("data.parquet", starts=[0, 4], ends=[4, 12])
```

Keys are nonempty paths relative to the bucket or optional prefix. URLs, leading
or trailing slashes, empty segments, `.` and `..` segments, backslashes and control
characters are rejected. A bucket name inside a key is literal. Spaces, Unicode
and percent signs are literal object-key characters; the adapter does not decode
URL escapes. The filesystem currently escapes some characters in its logical
paths before storage, while this native view uses the stored S3 key directly. Prefix follows the same rules, but may be empty.

| Method                                                 | Result                                                                                |
| ------------------------------------------------------ | ------------------------------------------------------------------------------------- |
| `head(path)`                                           | Metadata dictionary: `path`, `size`, UTC `last_modified` datetime, `e_tag`, `version` |
| `get_range(path, *, start, end=None, length=None)`     | `bytes` for one range                                                                 |
| `get_ranges(path, *, starts, ends=None, lengths=None)` | List of `bytes`, in input order including duplicates                                  |

Metadata uses native HEAD and never infers directories. `path` is relative to the
adapter's prefix; ETag and version are strings or `None`. Datetimes have Python's
microsecond precision. Modification times before the Unix epoch are unsupported
and raise `NotSupportedError`. Each metadata call makes a fresh request. Filesystem
`fs.head(path)` retains its existing meaning: read the first bytes of a file.

Ranges require exactly one of end/length (or ends/lengths), nonnegative integer
bounds through `2**63 - 1`, equal vector lengths, and a nonempty interval. Boolean
bounds are rejected; integer-like bounds implementing `__index__` are accepted.
Starts at or past EOF fail; ends past EOF are clipped. Empty
vectors return `[]` without I/O. Reads use the native coalescing defaults and
require an ETag; every GET is checked against the metadata request's validator.
No cached metadata, async methods, streaming, listing or writes are exposed.

Exceptions named `NotFoundError`, `PermissionDeniedError`, `PreconditionError`,
`NotSupportedError` and `InvalidPathError` support
`obspec.exceptions.map_exception`. Native errors retain `.kind` and `.retry_safe`,
with the original exception as their cause when mapped. Invalid range arguments
raise `ValueError` or `TypeError`; other backend errors retain the normal operation
error contract. Range request sizes and concurrency are bounded, but the returned
buffers occupy memory proportional to the requested output.

## Object I/O and conditions

Local, memory and S3 filesystems expose `read(path, start=None, end=None, condition=None)`, `write(path, data, condition=None)` and `io_capabilities()`.
`read` returns a frozen `ReadResult` with `.data` and `.validator`; `write`
returns a frozen `WriteResult` with the committed object's `.validator`.
A backend without validators returns `None`.

```python
from fsspec_rs import ConflictError, Match, Missing

created = fs.write("manifest.json", b"first", condition=Missing())
current = fs.read("manifest.json")
if current.validator is not None:
    try:
        updated = fs.write("manifest.json", b"next", condition=Match(current.validator))
    except ConflictError:
        # Another writer changed or deleted the object. Read again before retrying.
        pass
```

`Match` requires a `Validator` obtained from the same object's read or write
result. Validators are opaque equality tokens; retain both `.scope` and `.value`
unchanged. S3 supports Match for reads and writes. Local and memory support
Missing writes but do not provide validators or Match operations.

`cat_file(..., condition=...)` and `pipe_file(..., condition=...)` accept the same
conditions and keep their existing return values. Use `read` and `write` to obtain
validators. Missing is valid only for writes. Unknown condition types raise
`TypeError`; invalid conditions or validator scope raise `ValueError`;
unsupported conditions raise `NotImplementedError`. Conflicts raise
`ConflictError`, an `OSError` subclass. Other filesystem errors keep their usual
Python exception types. Passing `condition=` to open handles is unsupported.

For the standard fsspec interface, `pipe_file(path, data, mode="create")` publishes
only if the path is absent and raises `FileExistsError` if it exists. The default
`mode="overwrite"` replaces the object. An explicit `condition=Missing()` with
the default mode retains its typed `ConflictError`. Combining create mode with
`Match` raises `ValueError` before writing.

See [Rust object I/O](rust.md) for capability flags,
range consistency and local exclusive-creation semantics.

### Operation errors

Errors returned by typed `read`, `write` and `read_ranges` expose `.kind` and
`.retry_safe`. The kind is one of `not_found`, `already_exists`, `conflict`,
`gap`, `permission_denied`, `unavailable`, `timeout`, `corrupt`, `invalid`,
`cancelled`, `unknown_outcome`, or the compatibility categories `not_a_directory`,
`is_a_directory`, `io`, `not_supported` and `other`.

Standard Python exceptions remain available: `FileNotFoundError`,
`FileExistsError`, `PermissionError`, `TimeoutError`, `ValueError` and
`NotImplementedError`. Additional `OSError` subclasses are `ConflictError`,
`GapError`, `UnavailableError`, `CorruptError`, `CancelledError` and
`UnknownOutcomeError`. `GapError` is available for backends with positioned
writes; byte writes do not produce it themselves. Argument errors raised before
backend dispatch do not necessarily have operation metadata.

`retry_safe=True` means repeating the operation is safe. False includes cases
where safety cannot be established. Transient S3 read failures are safe to retry;
an uncertain write is not. Legacy file-handle operations retain their existing
error contract.

### Uncertain creates

S3 typed writes send one PUT attempt. Following an uncertain response to
`write(..., condition=Missing())`, the backend reads the object and compares its
SHA-256 checksum with the supplied bytes. Matching content acknowledges success;
different content returns `ConflictError`. An absent object or failed verification
returns `UnknownOutcomeError` with `retry_safe=False`. Local exclusive writes
use the same content check after an I/O failure. An ETag is never treated as a
content checksum.

Recovered success acknowledges matching content for immutable publication; it
does not establish ownership of a lock or prove which writer created the object.
A definitive precondition failure remains a conflict, including when existing
content matches. Ordinary overwrites and Match writes with uncertain outcomes
return `UnknownOutcomeError` without content-based recovery.

## File write lifecycle

Native Python handles and the filesystem wrappers publish buffered writes on
explicit `close()` or clean context-manager exit. `discard()` closes the handle
without publishing pending data. Exceptional exits and finalizers discard.
Uncompressed text handles returned by `fs.open` follow the same rules.

Direct local append writes are immediately visible and cannot be rolled back.
Explicit flushes can pass text to the underlying handle. External wrappers,
including compression and `fsspec.open`'s `OpenFile`, control their own close
behavior; their exception handling is outside this lifecycle contract.

S3 exclusive handles (`xb`) keep 64 KiB in memory while writing and spill larger
writes to a temporary file to preserve seeking. On close, objects up to one part use
a conditional PUT. Larger objects upload one part at a time and use
`If-None-Match: *` on multipart completion. The part size is the larger of
`block_size` and 5 MiB. Temporary disk usage can reach the object size. A crash
during multipart upload may leave parts for the bucket's lifecycle policy to remove.

AWS endpoints selected by the native client enable conditional completion by default.
For a custom endpoint, verify that two completions for the same key produce a single
winner, then pass `client_options={"conditional_multipart": True}`. The default for
custom endpoints rejects large exclusive uploads at commit. A lost completion
response triggers a streaming size and SHA-256 check. Failure to establish the
result raises an error reporting an unknown outcome. The legacy C file API returns
`FSSPEC_IO` with that explanation in its last-error message. These buffering rules
apply to file handles. One-shot `write` and `pipe_file` calls take a complete payload.

## Range reads

`read_ranges(path, ranges, *, condition=None, max_gap=65536, max_request_size=8388608, max_concurrency=8)` returns a frozen `RangeReadResult`.
Its `.data` is a tuple of bytes in requested order; `.validator` identifies the
shared S3 object version or is `None` when unavailable. `ranges` contains
`(start, end)` pairs with signed integers or `None`, as for `read` bounds.

```python
result = fs.read_ranges("events.parquet", [(0, 16), (32, 48), (-8, None)])
first, second, footer = result.data
```

Nearby ranges are merged and oversized requests split. S3 fetches merged ranges
concurrently against one validator. Local and memory use sequential reads without
a snapshot guarantee. Match is supported by S3; Missing is invalid. Conditions and
errors follow the typed read API. A failed operation returns no partial result.

`cat_ranges(paths, starts, ends, max_gap=None, on_error="return", *, condition=None, max_request_size=8388608, max_concurrency=8)` adapts fsspec's list interface.
`paths` is a list; scalar start/end bounds broadcast to its length. List lengths
must match. Requests for the same normalized path are grouped and coalesced, then
restored to input order. Different path groups execute sequentially. A condition
cannot span multiple unique paths. An empty path list returns an empty list without I/O. `max_gap=None` selects the 65,536-byte default.

With `on_error="return"`, a failed path group places its exception at each of that
group's output positions; `"raise"` propagates the error. Invalid argument shapes,
options and condition types raise before I/O. Unknown keyword arguments are rejected.
Use `read_ranges` to retain the validator with the bytes.

Compatibility with the inherited fsspec implementation:

- `cat_ranges` is an existing fsspec API; `read_ranges` is the typed single-object batch API added by fsspec-rs.
- Errors apply to a normalized path group. If a later request fails, previously fetched bytes for that path are discarded. With `on_error="return"`, other path groups still run. The inherited implementation handled each range independently.
- All offsets are validated before any path is read. Invalid offsets raise even with `on_error="return"`.
- S3 batches issue a metadata request and require an ETag when fetching bytes, even without `condition`. A missing ETag produces `NotImplementedError`; an object changed between requests can produce `ConflictError`. These errors follow `on_error`. Individual unconditional `cat_file` reads do not require an ETag or check consistency across calls.

See the [Rust reference](rust.md) for shared endpoint concurrency limits, empty
range behavior and memory bounds.

## Open files

```{eval-rst}
.. autoclass:: fsspec_rs.LocalFile
   :members:
   :undoc-members:
   :member-order: bysource
```

```{eval-rst}
.. autoclass:: fsspec_rs.S3File
   :members:
   :undoc-members:
   :member-order: bysource
```

## Metadata types

```{eval-rst}
.. autoclass:: fsspec_rs.FileInfo
   :members:
   :undoc-members:
```

```{eval-rst}
.. autoclass:: fsspec_rs.FileType
   :members:
   :undoc-members:
```
