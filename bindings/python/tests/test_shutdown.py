"""The interpreter exits with the library's objects and callbacks live."""

import os
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

EXITS = {
    "live objects and a stream nobody reads": """
        messages = log.messages(platform_severities=log.LogSeverities.ALL)
        runtimes = [runtime.Runtime(cache_path=str(cache)) for _ in range(8)]
    """,
    "a consumer waiting on a stream": """
        async def wait() -> None:
            none = log.LogSeverities(0)
            messages = log.messages(platform_severities=none)
            asyncio.ensure_future(anext(messages))
            await asyncio.sleep(0)

        asyncio.run(wait())
    """,
    "a coroutine left unawaited and one never finished": """
        rt = runtime.Runtime(cache_path=str(cache))
        unawaited = rt.run_cache_database_operation(runtime.CacheDatabaseOperation.PACK)

        async def start() -> None:
            asyncio.ensure_future(rt.run_cache_database_operation(runtime.CacheDatabaseOperation.PACK))
            await asyncio.sleep(0)

        asyncio.run(start())
    """,
    "logs from the library's threads as it exits": """
        log.set_async_severity_mask(log.LogSeverities.ALL)
        messages = log.messages(platform_severities=log.LogSeverities(0))
        runtimes = [runtime.Runtime(cache_path=str(cache)) for _ in range(8)]
        for rt in runtimes:
            rt.dispose()
    """,
}


def test_the_interpreter_exits_with_the_library_live(corrupt_cache: Path) -> None:
    for case, body in EXITS.items():
        script = "import asyncio\nfrom pathlib import Path\n"
        script += "from mln import log, runtime\n"
        script += f"cache = Path({str(corrupt_cache)!r})\n" + textwrap.dedent(body)
        corrupt_cache.write_bytes(b"not a database" * 100)
        exited = subprocess.run(
            [sys.executable, "-c", script], capture_output=True, text=True, timeout=60
        )
        assert exited.returncode == 0, f"{case}: {exited.stderr}"
        assert "Traceback" not in exited.stderr, f"{case}: {exited.stderr}"


# The parent's dispatcher runs as it forks, and the child awaits through one of
# its own. The awaitables complete through the dispatcher without the library's
# work, which macOS's system libraries don't allow in a forked child.
FORK = """
import asyncio
import importlib
import os

testing = importlib.import_module("mln._native")._testing


async def ready(value: int) -> int:
    result: int = await testing.ready(value)
    return result


assert asyncio.run(ready(1)) == 1
child = os.fork()
if child == 0:
    value = asyncio.run(asyncio.wait_for(ready(2), timeout=30))
    os._exit(0 if value == 2 else 1)
assert asyncio.run(ready(3)) == 3
_, status = os.waitpid(child, 0)
assert os.waitstatus_to_exitcode(status) == 0
"""


@pytest.mark.skipif(not hasattr(os, "fork"), reason="the platform has no fork")
def test_a_forked_child_awaits_with_a_dispatcher_of_its_own() -> None:
    exited = subprocess.run(
        [sys.executable, "-W", "ignore::DeprecationWarning", "-c", FORK],
        capture_output=True,
        text=True,
        timeout=60,
    )
    assert exited.returncode == 0, exited.stderr
