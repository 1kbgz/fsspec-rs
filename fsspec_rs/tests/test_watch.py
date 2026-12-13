import asyncio
from pathlib import Path
from time import monotonic
from uuid import uuid4

import pytest

from fsspec_rs import LocalFileSystem, MemoryFileSystem, PathEvent, S3FileSystem


def test_memory_watch_lifecycle():
    fs = MemoryFileSystem()
    root = f"/{uuid4()}"
    with fs.watch(f"memory-rs://{root}", recursive=True) as watch:
        assert watch.wait(0.001) is None
        fs.pipe_file(f"{root}/day/file", b"abc")
        assert watch.wait(2) == PathEvent(f"{root}/day/file", "created")
        fs.rm_file(f"{root}/day/file")
        assert next(watch) == PathEvent(f"{root}/day/file", "removed")
    assert watch.wait(0) is None
    assert list(watch) == []


def test_local_watch(tmp_path):
    fs = LocalFileSystem()
    with fs.watch(str(tmp_path)) as watch:
        path = tmp_path / "orders"
        path.write_bytes(b"abc")
        # Some platforms also report the directory itself.
        deadline = monotonic() + 5
        while True:
            event = watch.wait(max(0, deadline - monotonic()))
            assert event is not None
            if Path(event.path) == path:
                break


def test_async_wait_and_cancellation():
    async def run():
        fs = MemoryFileSystem()
        path = f"/{uuid4()}"
        with fs.watch(path) as watch:
            fs.pipe_file(path, b"abc")
            assert await asyncio.wait_for(anext(watch), 2) == PathEvent(path, "created")
            pending = asyncio.create_task(watch.wait_async())
            await asyncio.sleep(0.01)
            pending.cancel()
            with pytest.raises(asyncio.CancelledError):
                await pending
            assert await asyncio.wait_for(watch.wait_async(), 2) is None
        fs.rm_file(path)

    asyncio.run(run())


@pytest.mark.parametrize("interval", [0, -1, float("nan"), float("inf")])
def test_invalid_intervals(interval):
    with pytest.raises(ValueError):
        MemoryFileSystem().watch("/orders", poll_interval=interval)


def test_s3_only_polls_on_request(s3_endpoint):
    fs = S3FileSystem(bucket="test", region="us-east-1", anon=True, endpoint_url=s3_endpoint)
    s3_endpoint.objects["/test/orders"] = (b"old", '"v1"')
    with pytest.raises(NotImplementedError):
        fs.watch("s3-rs://test/orders")
    assert not s3_endpoint.requests
    with fs.watch("s3-rs://test/orders", poll_interval=0.02) as watch:
        s3_endpoint.objects["/test/orders"] = (b"new", '"v2"')
        assert watch.wait(3) == PathEvent("test/orders", "modified")
