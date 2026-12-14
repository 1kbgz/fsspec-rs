# How to share filesystems through libfsspec

This guide shows how to build against `libfsspec`, open a URL through its registry,
and add a backend that every other consumer in the process can open. Each step has a
tab for Rust, C, C++, and Python. For every function and type, see the
[C API reference](c-api.md).

## Build against libfsspec

`libfsspec` and its header ship in the `fsspec-rs` wheel. Install it into the
environment you build in:

```bash
pip install fsspec-rs
```

`````{tab-set}
---
sync-group: lang
---
````{tab-item} Rust
:sync: rust

A Python extension written in Rust depends on `fsspec_sys` for the C API and on
`fsspec_rs` for the traits:

```toml
[dependencies]
fsspec_rs = { path = "../fsspec-rs/rust" }
fsspec_sys = { path = "../fsspec-rs/rust/sys" }
```

These paths assume a sibling checkout. For published packages, use matching
crate versions and a wheel that provides the required symbols. Declare the
wheel's library in `pyproject.toml` and link the extension to it:

```toml
[build-system]
requires = ["hatchling", "hatch-rs>=0.6.1", "fsspec-rs"]

[[tool.hatch.build.hooks.hatch-rs.artifacts]]
name = "fsspec"
python-package = "fsspec_rs"

[[tool.hatch.build.hooks.hatch-rs.artifacts]]
name = "my_extension"
destination = "my_package/{python_extension_name}"
links = ["fsspec"]
```

hatch-rs adds an rpath to `../fsspec_rs/lib`, so the extension finds the library when
both wheels are installed in the same `site-packages`.

A standalone Rust program that does not share a process with other extensions does not
need `libfsspec`; it uses `fsspec_rs` and its registry directly.
````

````{tab-item} C
:sync: c

```bash
PREFIX=$(python -c "import fsspec_rs; print(fsspec_rs.get_prefix())")
cc example.c -I"$PREFIX/include" -L"$PREFIX/lib" -lfsspec -Wl,-rpath,"$PREFIX/lib" -o example
```

```c
#include <fsspec/fsspec.h>
```
````

````{tab-item} C++
:sync: cpp

```cmake
find_package(Python COMPONENTS Interpreter REQUIRED)
execute_process(
  COMMAND ${Python_EXECUTABLE} -c "import fsspec_rs; print(fsspec_rs.get_prefix())"
  OUTPUT_VARIABLE FSSPEC_PREFIX
  OUTPUT_STRIP_TRAILING_WHITESPACE)
find_library(FSSPEC_LIBRARY fsspec PATHS ${FSSPEC_PREFIX}/lib NO_DEFAULT_PATH REQUIRED)

add_executable(example example.cpp)
target_include_directories(example PRIVATE ${FSSPEC_PREFIX}/include)
target_link_libraries(example PRIVATE ${FSSPEC_LIBRARY})
set_target_properties(example PROPERTIES BUILD_RPATH ${FSSPEC_PREFIX}/lib)
```

The header has `extern "C"` guards, so include it directly:

```cpp
#include <fsspec/fsspec.h>
```
````

````{tab-item} Python
:sync: python

The installed extension already uses `libfsspec`. Check it:

```python
import fsspec_rs

assert fsspec_rs.fsspec_rs.linked_to_libfsspec()
```

`linked_to_libfsspec()` is `False` in Pyodide builds, which compile the registry into
the extension.
````
`````

## Open a URL

`````{tab-set}
---
sync-group: lang
---
````{tab-item} Rust
:sync: rust

```rust
use fsspec_rs::{FileSystem, FsOptions};

let (fs, path) = fsspec_sys::url_to_fs("file:///tmp/fsspec-example.txt", &FsOptions::new())?;
fs.pipe_file(&path, b"hello")?;
assert_eq!(fs.cat_file(&path, None, None)?, b"hello");
# Ok::<(), fsspec_rs::FsError>(())
```

`fs` is a `SharedFileSystem` over a `libfsspec` handle and supports every
`FileSystem` method.
````

````{tab-item} C
:sync: c

```c
#include <stdio.h>
#include <string.h>
#include <fsspec/fsspec.h>

int main(void) {
    const char *url = "file:///tmp/fsspec-example.txt";
    fsspec_fs *fs = NULL;
    fsspec_string path = {0};
    if (fsspec_url_to_fs(url, strlen(url), NULL, &fs, &path) != FSSPEC_OK) {
        fprintf(stderr, "%s\n", fsspec_last_error_message());
        return 1;
    }

    const char *text = "hello";
    fsspec_bytes data = {0};
    if (fsspec_fs_pipe_file(fs, path.data, path.len, (const uint8_t *)text, strlen(text)) != FSSPEC_OK ||
        fsspec_fs_cat_file(fs, path.data, path.len, NULL, NULL, &data) != FSSPEC_OK) {
        fprintf(stderr, "%s\n", fsspec_last_error_message());
    } else {
        printf("%.*s\n", (int)data.len, (const char *)data.data);
        fsspec_bytes_free(data);
    }

    fsspec_string_free(path);
    fsspec_fs_release(fs);
    return 0;
}
```
````

````{tab-item} C++
:sync: cpp

Wrap handles in `std::unique_ptr` and turn failing statuses into exceptions:

```cpp
#include <fsspec/fsspec.h>

#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>
#include <string_view>

struct FsRelease {
    void operator()(fsspec_fs *fs) const { fsspec_fs_release(fs); }
};
using Fs = std::unique_ptr<fsspec_fs, FsRelease>;

void check(fsspec_status status) {
    if (status != FSSPEC_OK) {
        const char *message = fsspec_last_error_message();
        throw std::runtime_error(message ? message : "fsspec error");
    }
}

int main() {
    std::string_view url = "file:///tmp/fsspec-example.txt";
    fsspec_fs *raw = nullptr;
    fsspec_string resolved{};
    check(fsspec_url_to_fs(url.data(), url.size(), nullptr, &raw, &resolved));
    Fs fs(raw);
    std::string path(resolved.data, resolved.len);
    fsspec_string_free(resolved);

    std::string_view text = "hello";
    check(fsspec_fs_pipe_file(fs.get(), path.data(), path.size(),
                              reinterpret_cast<const uint8_t *>(text.data()), text.size()));
    fsspec_bytes data{};
    check(fsspec_fs_cat_file(fs.get(), path.data(), path.size(), nullptr, nullptr, &data));
    std::cout << std::string(reinterpret_cast<const char *>(data.data), data.len) << "\n";
    fsspec_bytes_free(data);
}
```
````

````{tab-item} Python
:sync: python

Python code keeps using fsspec. The `-rs` protocols reach `libfsspec` through the
extension:

```python
import fsspec
import fsspec_rs

fs, path = fsspec.url_to_fs("file-rs:///tmp/fsspec-example.txt")
fs.pipe_file(path, b"hello")
assert fs.cat_file(path) == b"hello"
```
````
`````

Options are strings on every side. Pass them as `FsOptions` in Rust, an
`fsspec_options` map in C and C++, or keyword arguments in Python. The accepted keys
for each built-in protocol are listed under
"Filesystem registry" in the [Rust reference](rust.md).

## Register a backend

A backend registered in `libfsspec` can be opened by every consumer in the process,
whatever language it is written in. Register it once, when your library loads.

`````{tab-set}
---
sync-group: lang
---
````{tab-item} Rust
:sync: rust

Implement `FileSystem` and register a factory in the shared library. Any closure
from a path and options to a `SharedFileSystem` is a factory. A native plugin can
export a registration function without depending on Python:

```rust
use std::sync::Arc;
use fsspec_rs::{FsOptions, FsResult, SharedFileSystem};
use fsspec_sys::{fsspec_status, FSSPEC_OK};

#[no_mangle]
pub extern "C" fn register_example() -> fsspec_status {
    let factory = |_path: &str, opts: &FsOptions| -> FsResult<SharedFileSystem> {
        Ok(Arc::new(ExampleFs::new(opts)?))
    };
    match fsspec_sys::register_filesystem("example", factory) {
        Ok(()) => FSSPEC_OK,
        Err(error) => fsspec_sys::status_code(&error),
    }
}
```

For separate instances per bucket or database, implement `FilesystemFactory`.
Its `instance_scope` receives the path after `://`. The registry caches instances
by protocol, scope and storage options. Implement `strip_protocol` to remove the
scope and `unstrip_protocol` to restore it on paths returned by the backend.

A Rust host can call `fsspec_sys::use_shared_registry()` at startup to route
`fsspec_rs::register_filesystem` and `fsspec_rs::url_to_fs` through the same
library. Call the plugin's registration function once and keep it loaded while
the registry holds callbacks.
````

````{tab-item} C
:sync: c

Fill a vtable with the operations the backend supports; null entries return
`FSSPEC_NOT_SUPPORTED`. Values returned through callbacks are freed by `libfsspec`, so
allocate them with `malloc` (`HeapAlloc(GetProcessHeap(), ...)` on Windows).

```c
#include <stdlib.h>
#include <string.h>
#include <fsspec/fsspec.h>

static fsspec_status example_info(void *data, const char *path, size_t path_len,
                                  fsspec_file_info *out) {
    (void)data;
    memset(out, 0, sizeof *out);
    out->name.data = malloc(path_len + 1);
    memcpy(out->name.data, path, path_len);
    out->name.data[path_len] = '\0';
    out->name.len = path_len;
    out->file_type = FSSPEC_FILE_TYPE_FILE;
    out->created_ns = -1;
    out->modified_ns = -1;
    return FSSPEC_OK;
}

static fsspec_status example_create(void *data, const char *path, size_t path_len,
                                    const fsspec_options *options, fsspec_fs **out) {
    (void)data, (void)path, (void)path_len, (void)options;
    fsspec_fs_vtable vtable = {0};
    vtable.struct_size = sizeof vtable;
    vtable.abi_version = FSSPEC_ABI_VERSION;
    vtable.protocol = "example";
    vtable.info = example_info;
    *out = fsspec_fs_from_vtable(&vtable, NULL);
    return *out ? FSSPEC_OK : FSSPEC_INVALID_ARGUMENT;
}

fsspec_status register_example(void) {
    fsspec_fs_factory factory = {0};
    factory.struct_size = sizeof factory;
    factory.abi_version = FSSPEC_ABI_VERSION;
    factory.create = example_create;
    return fsspec_register_filesystem("example", strlen("example"), &factory);
}
```

To keep state, pass a pointer as `data` and free it in `release`.
````

````{tab-item} C++
:sync: cpp

Captureless lambdas convert to the vtable's function pointers. Keep state in an
object passed as `data` and delete it in `release`:

```cpp
#include <fsspec/fsspec.h>

#include <cstdlib>
#include <cstring>
#include <string_view>

struct ExampleFs {
    // backend state
};

fsspec_status register_example() {
    fsspec_fs_factory factory{};
    factory.struct_size = sizeof factory;
    factory.abi_version = FSSPEC_ABI_VERSION;
    factory.create = [](void *, const char *, size_t, const fsspec_options *,
                        fsspec_fs **out) -> fsspec_status {
        fsspec_fs_vtable vtable{};
        vtable.struct_size = sizeof vtable;
        vtable.abi_version = FSSPEC_ABI_VERSION;
        vtable.protocol = "example";
        vtable.info = [](void *, const char *path, size_t path_len,
                         fsspec_file_info *out) -> fsspec_status {
            std::memset(out, 0, sizeof *out);
            out->name.data = static_cast<char *>(std::malloc(path_len + 1));
            std::memcpy(out->name.data, path, path_len);
            out->name.data[path_len] = '\0';
            out->name.len = path_len;
            out->file_type = FSSPEC_FILE_TYPE_FILE;
            out->created_ns = -1;
            out->modified_ns = -1;
            return FSSPEC_OK;
        };
        vtable.release = [](void *data) { delete static_cast<ExampleFs *>(data); };
        *out = fsspec_fs_from_vtable(&vtable, new ExampleFs{});
        return *out ? FSSPEC_OK : FSSPEC_INVALID_ARGUMENT;
    };
    std::string_view protocol = "example";
    return fsspec_register_filesystem(protocol.data(), protocol.size(), &factory);
}
```

Callbacks must not let exceptions escape. Catch them, call `fsspec_set_last_error`,
and return a failing status.
````

````{tab-item} Python
:sync: python

Expose the plugin to Python fsspec with one subclass per protocol. Import
`fsspec_rs` first so Windows can find its DLL. Keep the library handle alive
at module scope in your package:

```python
import ctypes
import fsspec
from fsspec_rs import RegistryFileSystem

plugin = ctypes.CDLL("/path/to/libexample.so")
if plugin.register_example() != 0:
    raise RuntimeError("Could not register example")


class ExampleFileSystem(RegistryFileSystem):
    protocol = "example"


fsspec.register_implementation("example", ExampleFileSystem)
with fsspec.open("example://bucket/file", "rb") as handle:
    data = handle.read()
```

For automatic discovery, replace the explicit Python registration with an
entry point. Loading the module must still register the native factory.

```toml
[project.entry-points."fsspec.specs"]
example = "my_package:ExampleFileSystem"
```

Pass storage options as strings. Use `fs.io_capabilities(url)` to query a
specific instance. The adapter resolves each path independently, so one
filesystem can access multiple buckets or databases.
````
`````

## Test a native backend

From a checkout on Linux or macOS, install the local package and run the
[standalone backend](https://github.com/1kbgz/fsspec-rs/tree/main/examples/native-backend):

```bash
pip install .
sh examples/native-backend/run.sh
```

The script locates the installed headers and library through Python. A separate
Rust executable loads the plugin and watches a write without a Python interpreter.
Then a C client writes a file that Python observes and reopens in the same process.

Advertise only conditions your backend can enforce atomically in `io_capabilities`.
Leave write flags false for a read-only instance and reject mutations with
`FsError::NotSupported`. False flags alone do not establish that a filesystem is
read-only. A backend may support unconditional writes. Conditional append has
no capability flag or operation. Implement `FileSystem::watch` for native events.
Otherwise the default returns `NotSupported`, and callers can opt into polling.

## Ship a wheel that links libfsspec

Wheel repair tools copy external libraries into the wheel by default, which would give
your package its own copy of `libfsspec` and its own registry. Exclude it:

```bash
auditwheel repair --exclude 'libfsspec.so*' dist/*.whl
delvewheel repair --exclude fsspec.dll dist/*.whl
```

On macOS, delocate resolves every dependency before it applies `--exclude`, and your
extension's `@rpath` only finds `libfsspec` inside an environment where `fsspec_rs` is
installed. Put the library from an fsspec-rs wheel on `DYLD_LIBRARY_PATH` while
repairing:

```bash
python -m pip download --no-deps --only-binary=:all: --dest fsspec-rs-wheel 'fsspec-rs>=0.2.1,<0.3'
python -m zipfile -e fsspec-rs-wheel/fsspec_rs-*.whl fsspec-rs-wheel
DYLD_LIBRARY_PATH=fsspec-rs-wheel/fsspec_rs/lib delocate-wheel --exclude libfsspec dist/*.whl
```

Require `fsspec-rs` at run time, at least the version you built against:

```toml
[project]
dependencies = ["fsspec-rs>=0.2"]
```

To fail early on a mismatched library, compare `fsspec_abi_version()` with
`FSSPEC_ABI_VERSION` (`fsspec_sys::abi_version()` in Rust) when your library loads.
