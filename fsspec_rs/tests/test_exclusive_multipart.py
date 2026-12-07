from concurrent.futures import ThreadPoolExecutor
from threading import Barrier, Lock
from urllib.parse import parse_qs, urlsplit

import pytest

from fsspec_rs import S3FileSystem

PART = 5 * 1024 * 1024


@pytest.fixture
def multipart(s3_endpoint, monkeypatch):
    uploads = {}
    sizes = []
    lock = Lock()
    state = {"lost_response": False, "absent": False, "completions": 0, "aborts": 0}

    def post(handler):
        path = urlsplit(handler.path)
        if path.query.startswith("uploads"):
            with lock:
                upload_id = str(len(sizes) + len(uploads) + 1)
                uploads[upload_id] = []
            return handler.respond(200, f"<InitiateMultipartUploadResult><UploadId>{upload_id}</UploadId></InitiateMultipartUploadResult>".encode())
        handler.rfile.read(int(handler.headers["Content-Length"]))
        upload_id = parse_qs(path.query)["uploadId"][0]
        assert handler.headers.get("If-None-Match") == "*"
        with lock:
            state["completions"] += 1
            if path.path in s3_endpoint.objects:
                return handler.respond(412)
            if not state["absent"]:
                s3_endpoint.objects[path.path] = (b"".join(uploads.pop(upload_id)), '"etag"')
        if state["lost_response"]:
            return handler.respond(503)
        return handler.respond(200, b'<CompleteMultipartUploadResult><ETag>"etag"</ETag></CompleteMultipartUploadResult>')

    def put(handler):
        assert handler.headers.get("If-None-Match") is None
        data = handler.rfile.read(int(handler.headers["Content-Length"]))
        upload_id = parse_qs(urlsplit(handler.path).query)["uploadId"][0]
        with lock:
            uploads[upload_id].append(data)
            sizes.append(len(data))
        handler.respond(200, etag='"part"')

    def abort(handler):
        with lock:
            uploads.pop(parse_qs(urlsplit(handler.path).query)["uploadId"][0], None)
            state["aborts"] += 1
        handler.respond(204)

    monkeypatch.setattr(s3_endpoint.handler, "do_POST", post)
    monkeypatch.setattr(s3_endpoint.handler, "do_PUT", put)
    monkeypatch.setattr(s3_endpoint.handler, "do_DELETE", abort, raising=False)
    fs = S3FileSystem(bucket="test", endpoint_url=str(s3_endpoint), anon=True, client_options={"conditional_multipart": True})
    return fs, state, sizes


def test_exclusive_multipart_race_preserves_seek_and_part_bound(multipart, s3_endpoint):
    fs, state, sizes = multipart
    barrier = Barrier(2)

    def publish(byte):
        writer = fs.open("file", "xb", block_size=PART)
        writer.write(byte * (2 * PART + 1))
        writer.seek(PART)
        writer.write(b"!")
        barrier.wait(timeout=10)
        try:
            writer.close()
            return byte
        except FileExistsError:
            return None

    with ThreadPoolExecutor(2) as pool:
        [winner] = [v for v in pool.map(publish, [b"a", b"b"]) if v is not None]
    assert sorted(sizes) == [1, 1, PART, PART, PART, PART]
    assert state["completions"] == 2 and state["aborts"] == 1
    assert s3_endpoint.objects["/test/file"][0] == winner * PART + b"!" + winner * PART


@pytest.mark.parametrize("absent", [False, True])
def test_ambiguous_completion_checks_published_bytes(multipart, s3_endpoint, absent):
    fs, state, _ = multipart
    state.update(lost_response=True, absent=absent)
    writer = fs.open("file", "xb", block_size=PART)
    writer.write(b"a" * (PART + 1))
    if absent:
        with pytest.raises(OSError, match="unknown outcome"):
            writer.close()
        s3_endpoint.objects["/test/file"] = (b"a" * (PART + 1), '"recovered"')
    writer.close()
    assert state["completions"] == 1


def test_custom_endpoint_requires_conditional_completion_support(s3_endpoint):
    fs = S3FileSystem(bucket="test", endpoint_url=str(s3_endpoint), anon=True)
    with pytest.raises(NotImplementedError, match="conditional multipart"), fs.open("large", "xb", block_size=PART) as writer:
        writer.write(b"x" * (PART + 1))
    assert not s3_endpoint.objects
    with fs.open("small", "xb", block_size=PART) as writer:
        writer.write(b"small")
    assert s3_endpoint.objects["/test/small"][0] == b"small"
