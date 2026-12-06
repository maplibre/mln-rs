"""A runtime's resource provider is a stream that a host answers, and its
transforms are rule tables, which the library applies on its own threads."""

import asyncio
import threading
from collections.abc import Iterator
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

import pytest
from conftest import map_options, run, runtime
from gi.repository import GLib, MapLibre

EMPTY_STYLE = b'{"version":8,"sources":{},"layers":[]}'


def style_response() -> MapLibre.ResourceResponse:
    return MapLibre.ResourceResponse.new(
        MapLibre.ResourceResponseStatus.OK,
        MapLibre.ResourceErrorReason.OTHER,
        GLib.Bytes.new(EMPTY_STYLE),
        None,
        False,
        False,
        0,
        False,
        0,
        None,
        False,
        0,
        False,
    )


def test_a_provider_serves_the_requests_that_its_routes_match() -> None:
    route = MapLibre.ResourceRoute.new(
        MapLibre.ResourceKinds(0), MapLibre.UrlMatchFlags.GLOB, "test://**"
    )

    async def serves() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        requests = rt.resource_requests([route])
        received: list[MapLibre.ResourceRequested] = []

        def serve(
            _stream: MapLibre.Stream, requested: MapLibre.ResourceRequested
        ) -> None:
            received.append(requested)
            assert requested.get_request().complete(style_response())

        requests.connect("item", serve)
        # The style loads once the provider answers.
        await the_map.set_style_url_async("test://style.json", None)
        [requested] = received
        info = requested.get_info()
        assert info.get_requested_url() == "test://style.json"
        assert info.get_kind() == MapLibre.ResourceKind.STYLE
        requests.close()
        assert await the_map.release_async(None)
        assert await rt.release_async(None)

    run(serves())


def test_a_refused_provider_leaves_the_one_before_it_serving() -> None:
    serving = MapLibre.ResourceRoute.new(
        MapLibre.ResourceKinds(0), MapLibre.UrlMatchFlags.GLOB, "test://**"
    )
    # A glob of more than 4096 tokens, which the library refuses.
    refused = MapLibre.ResourceRoute.new(
        MapLibre.ResourceKinds(0), MapLibre.UrlMatchFlags.GLOB, "test://" + "?" * 4097
    )

    async def serves() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        requests = rt.resource_requests([serving])
        served: list[str] = []
        closed: list[GLib.Error | None] = []

        def serve(
            _stream: MapLibre.Stream, requested: MapLibre.ResourceRequested
        ) -> None:
            served.append(requested.get_info().get_requested_url())
            assert requested.get_request().complete(style_response())

        requests.connect("item", serve)
        requests.connect("closed", lambda _stream, error: closed.append(error))
        with pytest.raises(GLib.Error) as raised:
            rt.resource_requests([refused])
        assert raised.value.code == MapLibre.Error.INVALID_ARGUMENT
        # The refused call's callback is dropped: the provider before it
        # still serves, and its stream stays open.
        await the_map.set_style_url_async("test://style.json", None)
        assert served == ["test://style.json"]
        assert closed == []
        requests.close()
        assert await the_map.release_async(None)
        assert await rt.release_async(None)

    run(serves())


class Recorded(BaseHTTPRequestHandler):
    """Answers every request with an empty style, and records its path and
    headers on its server."""

    def do_GET(self) -> None:  # noqa: N802
        # Header names are case-insensitive: HTTP/2 clients send them in
        # lowercase.
        headers = {name.lower(): value for name, value in self.headers.items()}
        self.server.requests.append((self.path, headers))  # type: ignore[attr-defined]
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(EMPTY_STYLE)))
        self.end_headers()
        self.wfile.write(EMPTY_STYLE)

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        pass


@pytest.fixture
def server() -> Iterator[ThreadingHTTPServer]:
    """A local HTTP server, on a thread of its own, that answers with an empty
    style."""
    with ThreadingHTTPServer(("127.0.0.1", 0), Recorded) as http:
        http.requests = []  # type: ignore[attr-defined]
        thread = threading.Thread(target=http.serve_forever, daemon=True)
        thread.start()
        yield http
        http.shutdown()
        thread.join(timeout=30)
        assert not thread.is_alive()


def test_transform_rules_rewrite_the_requests_that_they_match(
    server: ThreadingHTTPServer,
) -> None:
    query = MapLibre.ResourceTransformRule.new(
        MapLibre.ResourceKinds.STYLE,
        MapLibre.UrlMatchFlags.GLOB,
        "http://127.0.0.1*/**",
        [MapLibre.UrlQueryParameter.new("key", "a b")],
    )
    header = MapLibre.HttpHeaderRule.new(
        MapLibre.ResourceKinds.ALL,
        MapLibre.UrlMatchFlags.GLOB,
        "http://127.0.0.1*/**",
        [MapLibre.HttpHeader.new("X-Test", "yes")],
    )

    async def loads() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        assert await rt.set_resource_transform_async(
            MapLibre.ResourceTransformRules.new([query]), None
        )
        assert await rt.set_http_header_transform_async(
            MapLibre.HttpHeaderRules.new([header]), None
        )
        port = server.server_address[1]
        await asyncio.wait_for(
            the_map.set_style_url_async(f"http://127.0.0.1:{port}/style.json", None),
            timeout=30,
        )
        assert await the_map.release_async(None)
        assert await rt.release_async(None)

    run(loads())
    [(path, headers)] = server.requests  # type: ignore[attr-defined]
    url = urlsplit(path)
    assert url.path == "/style.json"
    assert parse_qs(url.query) == {"key": ["a b"]}
    assert headers.get("x-test") == "yes"


def test_a_rule_that_the_library_refuses_fails_its_command() -> None:
    rule = MapLibre.ResourceTransformRule.new(
        MapLibre.ResourceKinds(1 << 20), MapLibre.UrlMatchFlags.GLOB, "test://**", []
    )

    async def refuses() -> None:
        rt = runtime()
        with pytest.raises(GLib.Error) as raised:
            await rt.set_resource_transform_async(
                MapLibre.ResourceTransformRules.new([rule]), None
            )
        assert raised.value.code == MapLibre.Error.INVALID_ARGUMENT
        assert await rt.release_async(None)

    run(refuses())
