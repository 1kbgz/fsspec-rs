"""One Rust backend, accessed from C and Python in the same process."""

import ctypes
import sys
from pathlib import Path

import fsspec

from fsspec_rs import PathEvent, RegistryFileSystem, storage_options_schema

directory = Path(sys.argv[1])
# Keep the plugin loaded while the registry holds its factory and callbacks.
plugin = ctypes.CDLL(str(directory / ("libscratch.dylib" if sys.platform == "darwin" else "libscratch.so")))
assert plugin.register_scratch() == 0
assert storage_options_schema("scratch") == {"type": "object", "properties": {}, "additionalProperties": False}
client = ctypes.CDLL(str(directory / "write.so"))
client.write_from_c.argtypes = [ctypes.c_char_p, ctypes.c_char_p]


class ScratchFileSystem(RegistryFileSystem):
    protocol = "scratch"


fsspec.register_implementation("scratch", ScratchFileSystem)
fs = fsspec.filesystem("scratch")
url = "scratch://first/item"
assert fs.io_capabilities(url).write_missing
with fs.watch("scratch://first") as watch:
    assert client.write_from_c(url.encode(), b"from C") == 0
    event = watch.wait(timeout=5)
    assert event == PathEvent("first/item", "created"), event
    assert fs.cat_file(event.path) == b"from C"

with fsspec.open(url, "rt") as handle:
    assert handle.read() == "from C"
try:
    fs.pipe_file(url, b"overwrite", mode="create")
except FileExistsError:
    pass
else:
    raise AssertionError("exclusive create overwrote C's file")
fs.pipe_file("scratch://second/item", b"from Python", mode="create")
assert fs.cat_file(url) == b"from C"
assert fs.ls("first", detail=False) == ["first/item"]
assert fs.info("second/item")["name"] == "second/item"
assert fs.cat_ranges([url, "second/item"], 5, None) == [b"C", b"Python"]
