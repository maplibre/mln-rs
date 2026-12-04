from collections.abc import Iterator
from pathlib import Path

import pytest

from mln import logging


@pytest.fixture
def corrupt_cache(tmp_path: Path) -> Path:
    """A cache database file that isn't a database, which a runtime that opens
    it logs about, as an error and a warning, before it starts an empty one."""
    path = tmp_path / "cache.db"
    path.write_bytes(b"not a database" * 100)
    return path


@pytest.fixture(autouse=True)
def synchronous_logs() -> Iterator[None]:
    """Logs every message on the thread that logs it, so that a callback has
    it by the time the call that logs it returns, and leaves no callback
    behind."""
    logging.set_async_severity_mask(logging.LogSeverities(0))
    yield
    logging.clear_callback()
    logging.set_async_severity_mask(logging.LogSeverities.DEFAULT)
