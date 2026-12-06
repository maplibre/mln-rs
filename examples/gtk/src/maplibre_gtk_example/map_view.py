"""A widget that shows a continuous map.

The widget owns a runtime, a map and a render session that renders offscreen on
a library thread, with Metal on macOS and Vulkan elsewhere. A render loop
demands a frame at a tick of the widget's frame clock whenever the session's
redraw wake asks for one, waits for the session's frame wake, reads the frame
back and shows it as a texture.
"""

from __future__ import annotations

import asyncio
import contextlib
import itertools
import logging

from gi.repository import Gdk, GLib, GObject, Graphene, Gtk, MapLibre

from .gestures import Gestures
from .styles import Style, lat_lng

log = logging.getLogger(__name__)

# The events that the view follows: its status, and the style's terrain.
EVENTS = (
    MapLibre.RuntimeEvents.MAP_STYLE_LOADED
    | MapLibre.RuntimeEvents.MAP_LOADING_FAILED
    | MapLibre.RuntimeEvents.MAP_RENDER_ERROR
    | MapLibre.RuntimeEvents.MAP_IDLE
)


class MapView(Gtk.Widget):
    """Shows a map that fills the widget, and moves its camera with the widget's
    input (gestures.py).

    `status` is the map's progress, or its error once it fails, which later
    progress doesn't replace until another style loads. An empty status means
    that there's nothing to say.
    """

    __gtype_name__ = "MapLibreExampleMapView"

    status = GObject.Property(type=str, default="")
    failed = GObject.Property(type=bool, default=False)

    def __init__(self, style: Style) -> None:
        super().__init__(focusable=True, hexpand=True, vexpand=True)
        self._gestures = Gestures(self)
        self._texture: Gdk.Texture | None = None
        self._runtime: MapLibre.Runtime | None = None
        self._events: MapLibre.RuntimeEventStream | None = None
        self._map: MapLibre.Map | None = None
        self._style = style
        self._starting: asyncio.Task[None] | None = None
        self._render: asyncio.Task[None] | None = None
        # What the render loop waits on: a change of size or a redraw wake,
        # and a frame wake.
        self._dirty = asyncio.Event()
        self._frames = asyncio.Event()
        self._extent: MapLibre.LogicalExtent | None = None
        # Whether the next frame draws whether or not the map changed.
        self._force = True
        self._sized = asyncio.Event()
        self._idle = asyncio.Event()
        self._shown = asyncio.Event()

    async def start(self) -> None:
        """Starts the map at the widget's size, in the style that it was given
        last, and renders it until `stop()`, which cancels a start that hasn't
        finished."""
        self._starting = asyncio.create_task(self._start())
        try:
            await self._starting
        finally:
            self._starting = None

    async def _start(self) -> None:
        await self._sized.wait()
        self._runtime = MapLibre.Runtime.new(runtime_options())
        self._events = self._runtime.events()
        self._events.connect("item", self._on_event)
        options = MapLibre.MapOptions.new()
        options.props.initial_extent = self._extent
        options.props.map_mode = MapLibre.MapMode.CONTINUOUS
        options.props.event_mask = EVENTS
        self._map = await self._runtime.create_map_async(options, None)
        camera = MapLibre.CameraOptions.new()
        camera.props.center = lat_lng(48.8584, 2.2945)
        camera.props.zoom = 15.5
        camera.props.bearing = -30
        camera.props.pitch = 55
        await self._map.update_camera_async(
            MapLibre.CameraUpdateMode.JUMP, camera, None, None
        )
        self._gestures.set_map(self._map)
        await self.set_style(self._style)
        self._render = asyncio.create_task(self._render_loop())

    async def stop(self) -> None:
        """Releases the session, the map and the runtime, once their teardown
        finishes."""
        if (starting := self._starting) is not None:
            starting.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await starting
        self._gestures.set_map(None)
        if self._render is not None:
            self._render.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await self._render
            self._render = None
        if self._events is not None:
            self._events.close()
            self._events = None
        if self._map is not None:
            await self._map.release_async(None)
            self._map = None
        if self._runtime is not None:
            await self._runtime.release_async(None)
            self._runtime = None

    async def set_style(self, style: Style) -> None:
        """Loads `style`, or keeps it for the map to start in. A style's terrain
        follows once the style loads."""
        self._style = style
        if self._map is None:
            return
        self._idle.clear()
        self.props.failed = False
        self.props.status = f"Loading {style.name}…"
        try:
            await style.load(self._map)
        except GLib.Error as error:
            self._fail(error.message)

    async def loaded(self) -> None:
        """Waits until the map shows its style, fully loaded."""
        await self._idle.wait()
        self._shown.clear()
        self._force = True
        self._dirty.set()
        await self._shown.wait()

    # The map takes its size from the window, not the other way round.
    def do_measure(
        self, orientation: Gtk.Orientation, for_size: int
    ) -> tuple[int, int, int, int]:
        return (0, 0, -1, -1)

    def do_size_allocate(self, width: int, height: int, baseline: int) -> None:
        extent = MapLibre.LogicalExtent()
        extent.width = max(1, width)
        extent.height = max(1, height)
        extent.scale_factor = self._scale_factor()
        self._extent = extent
        self._sized.set()
        self._dirty.set()

    def do_snapshot(self, snapshot: Gtk.Snapshot) -> None:
        if self._texture is None:
            return
        bounds = Graphene.Rect().init(0, 0, self.get_width(), self.get_height())
        snapshot.append_texture(self._texture, bounds)

    def do_realize(self) -> None:
        Gtk.Widget.do_realize(self)
        surface = self.get_native().get_surface()
        surface.connect("notify::scale", lambda *_: self.queue_allocate())

    def do_map(self) -> None:
        Gtk.Widget.do_map(self)
        # The loop renders nothing while the widget is hidden, so what changed
        # meanwhile draws now.
        self._dirty.set()

    def _scale_factor(self) -> float:
        native = self.get_native()
        surface = native.get_surface() if native is not None else None
        return surface.get_scale() if surface is not None else 1.0

    async def _render_loop(self) -> None:
        """Renders a frame whenever the map or the widget's size changes, at the
        widget's frame clock's pace, until it's cancelled."""
        assert self._map is not None
        redraws = MapLibre.Wake.new()
        redraws.connect("wake", lambda _wake: self._dirty.set())
        frames = MapLibre.Wake.new()
        frames.connect("wake", lambda _wake: self._frames.set())
        attach = MapLibre.RenderSessionAttachOptions.new()
        attach.props.driver = MapLibre.RenderDriverKind.CORE_WORKER
        attach.props.producer_sync_kinds = MapLibre.GpuSyncKinds(0)
        attach.props.keep_depth = False
        attach.props.redraw_wake = redraws
        attach.props.frame_wake = frames
        target = MapLibre.OffscreenTarget()
        target.logical_size = logical_size(self._extent)
        session: MapLibre.RenderSession | None = None
        try:
            session = await self._map.attach_async(
                MapLibre.RenderTarget.new_offscreen(target), None, attach, None
            )
            extent = self._extent
            tokens = itertools.count(1)
            while True:
                await self._dirty.wait()
                await self._next_tick()
                self._dirty.clear()
                if not same_extent(extent, self._extent):
                    extent = self._extent
                    await session.resize_async(extent, None)
                    self._force = True
                flags = MapLibre.FrameDemandFlags(0)
                if self._force:
                    flags |= MapLibre.FrameDemandFlags.FORCE
                self._force = False
                session.demand_frame(MapLibre.FrameDemand.new(flags, next(tokens)))
                result = await self._frame_result(session)
                disposition = result.get_disposition()
                if disposition == MapLibre.RenderResult.FAILED:
                    self._fail(session.get_failure())
                elif disposition == MapLibre.RenderResult.RENDERED:
                    self._show(await session.read_texture_async(None))
                if result.get_needs_repaint():
                    self._dirty.set()
        except GLib.Error as error:
            self._fail(error.message)
        finally:
            redraws.close()
            frames.close()
            if session is not None:
                await session.release_async(None)

    async def _next_tick(self) -> None:
        """Waits for the next tick of the widget's frame clock, which runs only
        while the widget shows."""
        tick = asyncio.get_running_loop().create_future()

        def on_tick(_widget: Gtk.Widget, _clock: Gdk.FrameClock) -> bool:
            if not tick.done():
                tick.set_result(None)
            return GLib.SOURCE_REMOVE

        callback = self.add_tick_callback(on_tick)
        try:
            await tick
        finally:
            if not tick.done():
                self.remove_tick_callback(callback)

    async def _frame_result(
        self, session: MapLibre.RenderSession
    ) -> MapLibre.RenderFrameResult:
        """Waits for the result of the frame that the loop demanded."""
        while True:
            self._frames.clear()
            if results := session.drain_frame_results():
                return results[-1]
            await self._frames.wait()

    def _show(self, image: MapLibre.PremultipliedRgba8Image) -> None:
        self._texture = Gdk.MemoryTexture.new(
            image.get_width(),
            image.get_height(),
            Gdk.MemoryFormat.R8G8B8A8_PREMULTIPLIED,
            image.get_pixels(),
            image.get_stride(),
        )
        self.queue_draw()
        self._shown.set()

    def _on_event(self, _stream: MapLibre.Stream, event: MapLibre.RuntimeEvent) -> None:
        if event.get_source() is not self._map:
            return
        kind = event.get_event_type()
        if kind == MapLibre.RuntimeEventType.MAP_STYLE_LOADED:
            if not self.props.failed:
                self.props.status = ""
            if self._map is not None:
                asyncio.create_task(self._add_terrain(self._style, self._map))
        elif kind == MapLibre.RuntimeEventType.MAP_IDLE:
            self._idle.set()
        elif kind in (
            MapLibre.RuntimeEventType.MAP_LOADING_FAILED,
            MapLibre.RuntimeEventType.MAP_RENDER_ERROR,
        ):
            self._fail(event.get_message() or "The map failed to load")

    async def _add_terrain(self, style: Style, the_map: MapLibre.Map) -> None:
        try:
            await style.add_terrain(the_map)
        except GLib.Error as error:
            self._fail(error.message)

    def _fail(self, message: str) -> None:
        log.error("map error: %s", message)
        if not self.props.failed:
            self.props.failed = True
            self.props.status = message


def runtime_options() -> MapLibre.RuntimeOptions:
    """Options that keep the map's resources in the user's cache directory."""
    options = MapLibre.RuntimeOptions.new()
    cache = GLib.build_filenamev([GLib.get_user_cache_dir(), "maplibre-gtk-example"])
    GLib.mkdir_with_parents(cache, 0o755)
    options.props.cache_path = GLib.build_filenamev([cache, "cache.db"])
    return options


def logical_size(extent: MapLibre.LogicalExtent) -> MapLibre.LogicalSize:
    size = MapLibre.LogicalSize()
    (size.width, size.height) = (extent.width, extent.height)
    return size


def same_extent(a: MapLibre.LogicalExtent, b: MapLibre.LogicalExtent) -> bool:
    return (a.width, a.height, a.scale_factor) == (b.width, b.height, b.scale_factor)
