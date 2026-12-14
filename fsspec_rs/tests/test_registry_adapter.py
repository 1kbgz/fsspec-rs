from uuid import uuid4

import pytest

from fsspec_rs import ConflictError, MemoryFileSystem, Missing, PathEvent, RegistryFileSystem


class NativeMemory(RegistryFileSystem):
    protocol = "memory"


def test_registry_uses_native_instance_and_conditions():
    fs = NativeMemory()
    path = f"/{uuid4()}"
    url = f"memory://{path}"
    assert fs.io_capabilities(url).write_missing
    fs.write(url, b"abcdef", condition=Missing())
    with pytest.raises(ConflictError):
        fs.write(path, b"overwrite", condition=Missing())
    assert MemoryFileSystem().cat_file(path) == b"abcdef"
    assert fs.cat_file(url, start=1, end=3) == b"bc"
    assert fs.read(path).data == b"abcdef"
    assert fs.cat_ranges([path, url], [2, 0], [4, 2]) == [b"cd", b"ab"]
    with pytest.raises(NotImplementedError):
        fs.open(path, condition=Missing())
    fs.rm_file(url)


def test_registry_files_and_watch():
    fs = NativeMemory()
    root = f"/{uuid4()}"
    path = f"{root}/data"
    fs.mkdir(root)
    with fs.watch(root) as watch:
        with fs.open(path, "wt") as handle:
            handle.write("hello")
        assert watch.wait(2) == PathEvent(path, "created")
    assert watch.wait(0) is None
    with pytest.raises(RuntimeError), fs.open(path, "wb") as handle:
        handle.write(b"discard")
        raise RuntimeError
    assert fs.ls(root, detail=False) == [path]
    assert fs.info(path)["name"] == path
    fs.cp_file(path, f"{path}-copy")
    with fs.open(f"{path}-copy", "rt") as handle:
        assert handle.read() == "hello"
    fs.rm_file(path)
    fs.rm_file(f"{path}-copy")
    fs.rmdir(root)


def test_unknown_protocol_does_not_reenter_python_fallback():
    class Unknown(RegistryFileSystem):
        protocol = "no-such-native-filesystem"

    with pytest.raises(ValueError, match="is not registered"):
        Unknown()
