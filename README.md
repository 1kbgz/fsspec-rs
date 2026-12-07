# fsspec-rs

Use Rust-backed local, memory, Git and S3 filesystems through fsspec.

[![Build Status](https://github.com/1kbgz/fsspec-rs/actions/workflows/build.yaml/badge.svg?branch=main&event=push)](https://github.com/1kbgz/fsspec-rs/actions/workflows/build.yaml)
[![codecov](https://codecov.io/gh/1kbgz/fsspec-rs/branch/main/graph/badge.svg)](https://codecov.io/gh/1kbgz/fsspec-rs)
[![License](https://img.shields.io/github/license/1kbgz/fsspec-rs)](https://github.com/1kbgz/fsspec-rs)
[![PyPI](https://img.shields.io/pypi/v/fsspec-rs.svg)](https://pypi.python.org/pypi/fsspec-rs)

`fsspec-rs` provides Python classes that inherit from `fsspec.AbstractFileSystem`
and delegate core I/O to Rust. The native Rust crate provides shared filesystem
traits, these backends, and read caches. A separate bridge crate adapts
Python fsspec implementations for Rust callers.

## Documentation

Start with [Read and write a local file](docs/src/tutorial.md) for a Python example.
[Use Rust-backed filesystems](docs/src/how-to.md) covers backend selection, S3
endpoints, and caching. [Use the Rust crates](docs/src/how-to-rust.md) covers native
and Python-backed Rust access.

See [local Git repositories](docs/src/api.md#local-git-repositories) for reading files by branch, tag or commit.

Look up [filesystem behavior](docs/src/filesystems.md),
[Rust traits and types](docs/src/rust.md), or the [Python API](docs/src/api.md).
[Why fsspec-rs uses explicit protocols and shared traits](docs/src/explanation.md)
explains the design decisions.
