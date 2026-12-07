"""Read a committed blob through the Git backend."""

import subprocess

from fsspec_rs import GitFileSystem


def test_read_blob(benchmark, tmp_path):
    payload = bytes(range(256)) * 1024
    (tmp_path / "data.bin").write_bytes(payload)
    for args in (["init", "-q"], ["add", "data.bin"], ["commit", "--no-gpg-sign", "-qm", "data"]):
        subprocess.run(["git", "-c", "user.name=Benchmark", "-c", "user.email=bench@example.org", "-C", str(tmp_path), *args], check=True)
    fs = GitFileSystem(path=tmp_path)
    assert benchmark(fs.cat_file, "data.bin") == payload
