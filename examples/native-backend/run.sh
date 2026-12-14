#!/bin/sh
set -eu
cd "$(dirname "$0")"
lib=$(python -c 'import fsspec_rs; print(fsspec_rs.get_library_dirs()[0])')
include=$(python -c 'import fsspec_rs; print(fsspec_rs.get_include())')
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo rustc --lib -- -L "native=$lib" -l dylib=fsspec -C "link-arg=-Wl,-rpath,$lib"
cargo rustc --bin client -- -L "native=$lib" -l dylib=fsspec -C "link-arg=-Wl,-rpath,$lib" \
    -L "native=$CARGO_TARGET_DIR/debug" -l dylib=scratch -C "link-arg=-Wl,-rpath,$CARGO_TARGET_DIR/debug"
"$CARGO_TARGET_DIR/debug/client"
cc -shared -fPIC -Wall -Werror -I"$include" write.c -L"$lib" -lfsspec -Wl,-rpath,"$lib" -o "$CARGO_TARGET_DIR/debug/write.so"
python check.py "$CARGO_TARGET_DIR/debug"
