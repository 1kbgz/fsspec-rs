"""Synchronous and asynchronous access to one path subscription."""

from __future__ import annotations

import asyncio
from typing import TYPE_CHECKING, Literal, NamedTuple

if TYPE_CHECKING:
    from fsspec_rs.fsspec_rs import RustPathWatch


class PathEvent(NamedTuple):
    path: str
    kind: Literal["created", "modified", "removed", "rescan"]


class PathWatch:
    def __init__(self, watch: RustPathWatch):
        self._watch = watch

    def wait(self, timeout: float | None = None) -> PathEvent | None:
        """Wait up to timeout seconds. Return None on timeout or close."""
        event = self._watch.wait(timeout)
        return None if event is None else PathEvent(*event)

    async def wait_async(self, timeout: float | None = None) -> PathEvent | None:
        """Wait without blocking the event loop. Task cancellation closes the watch."""
        try:
            return await asyncio.to_thread(self.wait, timeout)
        except asyncio.CancelledError:
            self.close()
            raise

    def close(self) -> None:
        """Stop the watch and wake pending waits."""
        self._watch.close()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def __iter__(self):
        return self

    def __next__(self) -> PathEvent:
        event = self.wait()
        if event is None:
            raise StopIteration
        return event

    def __aiter__(self):
        return self

    async def __anext__(self) -> PathEvent:
        event = await self.wait_async()
        if event is None:
            raise StopAsyncIteration
        return event
