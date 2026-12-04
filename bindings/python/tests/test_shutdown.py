"""The interpreter exits with the library's objects and callbacks live."""

import subprocess
import sys
import textwrap
from pathlib import Path

EXITS = {
    "live objects and a stream nobody reads": """
        messages = logging.set_callback(platform_severities=logging.LogSeverities.ALL)
        runtimes = [runtime.Runtime(cache_path=str(cache)) for _ in range(8)]
    """,
    "a consumer waiting on a stream": """
        async def wait() -> None:
            none = logging.LogSeverities(0)
            messages = logging.set_callback(platform_severities=none)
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
        logging.set_async_severity_mask(logging.LogSeverities.ALL)
        messages = logging.set_callback(platform_severities=logging.LogSeverities(0))
        runtimes = [runtime.Runtime(cache_path=str(cache)) for _ in range(8)]
        for rt in runtimes:
            rt.dispose()
    """,
}


def test_the_interpreter_exits_with_the_library_live(corrupt_cache: Path) -> None:
    for case, body in EXITS.items():
        script = "import asyncio\nfrom pathlib import Path\n"
        script += "from mln import logging, runtime\n"
        script += f"cache = Path({str(corrupt_cache)!r})\n" + textwrap.dedent(body)
        corrupt_cache.write_bytes(b"not a database" * 100)
        exited = subprocess.run(
            [sys.executable, "-c", script], capture_output=True, text=True, timeout=60
        )
        assert exited.returncode == 0, f"{case}: {exited.stderr}"
        assert "Traceback" not in exited.stderr, f"{case}: {exited.stderr}"
