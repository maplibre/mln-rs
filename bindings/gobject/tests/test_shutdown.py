"""The process exits with the library's objects, calls and streams live."""

import subprocess
import sys
import textwrap
from pathlib import Path

PRELUDE = """
import gi

gi.require_version("MapLibre", "0")
from gi.repository import GLib, MapLibre


def runtime():
    options = MapLibre.RuntimeOptions.new()
    options.props.cache_path = cache
    return MapLibre.Runtime.new(options)
"""

EXITS = {
    "live objects and a stream that nothing dispatches": """
        messages = MapLibre.logging_messages(MapLibre.LogSeverities.ALL)
        runtimes = [runtime() for _ in range(8)]
    """,
    "a call whose callback never runs": """
        rt = runtime()
        rt.run_cache_database_operation_async(
            MapLibre.CacheDatabaseOperation.PACK, None, lambda *_: None
        )
    """,
    "a call that the main loop is waiting on": """
        rt = runtime()
        loop = GLib.MainLoop()
        rt.run_cache_database_operation_async(
            MapLibre.CacheDatabaseOperation.PACK, None, lambda *_: loop.quit()
        )
        loop.run()
        rt.run_cache_database_operation_async(
            MapLibre.CacheDatabaseOperation.PACK, None, lambda *_: None
        )
    """,
    "logs from the library's threads as it exits": """
        MapLibre.logging_set_async_severity_mask(MapLibre.LogSeverities.ALL)
        messages = MapLibre.logging_messages(MapLibre.LogSeverities(0))
        runtimes = [runtime() for _ in range(8)]
        for rt in runtimes:
            rt.release_in_background()
    """,
}


def test_the_process_exits_with_the_library_live(corrupt_cache: Path) -> None:
    for case, body in EXITS.items():
        corrupt_cache.write_bytes(b"not a database" * 100)
        script = f"cache = {str(corrupt_cache)!r}\n" + PRELUDE
        script += textwrap.dedent(body)
        exited = subprocess.run(
            [sys.executable, "-c", script], capture_output=True, text=True, timeout=60
        )
        assert exited.returncode == 0, f"{case}: {exited.stderr}"
        assert "Traceback" not in exited.stderr, f"{case}: {exited.stderr}"
        assert "CRITICAL" not in exited.stderr, f"{case}: {exited.stderr}"
