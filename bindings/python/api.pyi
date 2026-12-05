# The public API of mln-rs's Python binding: the stubs of the `mln` package, which tools/binding-gen
# generates from ffi/runtime/api.json (`mise run generate:bindings`). Do not edit.

# ---- mln.__init__ ----

"""mln-rs's MapLibre map renderer, for Python.

Each module of the package is one module of mln-rs's binding surface.
"""

from collections.abc import Mapping, Sequence
from types import TracebackType
from typing import Self, final

from mln import (
    errors,
    gpu_device,
    log,
    maps,
    registry,
    render_session,
    render_target,
    runtime,
    style,
    style_expression,
)

type Json = None | bool | int | float | str | Sequence[Json] | Mapping[str, Json]
"""A JSON value, as :func:`json.dumps` writes it and :func:`json.loads` reads it."""

@final
class Stream[T]:
    """The items that the library sends, in order, as an async iterator.

    A stream ends when the library stops sending, or once you close it with
    :meth:`aclose`, leave its ``async with`` block, or drop it, which revokes
    what sends to it. It holds a bounded number of items that wait: a full
    stream drops one and counts it in :attr:`dropped`, or raises
    :class:`~mln.errors.StreamOverflowError` once you have the items that
    wait, as the function that returns it says. One consumer waits for its
    next item at a time.
    """

    def __aiter__(self) -> Self: ...
    async def __anext__(self) -> T: ...
    async def aclose(self) -> None:
        """Ends the stream, and revokes what sends to it."""

    async def __aenter__(self) -> Self:
        """Returns the stream."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Ends the stream, as :meth:`aclose` does."""

    @property
    def dropped(self) -> int:
        """How many items the stream dropped because it was full."""

@final
class Signal:
    """The times that the library has work ready for you, as an async iterator.

    Pass a signal where a call takes a wake, and the library feeds it from
    any thread. Each item is ``None`` and stands for every wake since you
    took the last: wakes that come while one waits add none. A signal ends
    once you close it with :meth:`aclose` or leave its ``async with`` block,
    and wakes that come after are dropped. One consumer waits for its next
    item at a time.
    """

    def __init__(self) -> None:
        """A signal that no call feeds yet."""

    def __aiter__(self) -> Self: ...
    async def __anext__(self) -> None: ...
    async def aclose(self) -> None:
        """Ends the signal: later wakes are dropped."""

    async def __aenter__(self) -> Self:
        """Returns the signal."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Ends the signal, as :meth:`aclose` does."""

__all__ = [
    "Json",
    "Signal",
    "Stream",
    "errors",
    "gpu_device",
    "log",
    "maps",
    "registry",
    "render_session",
    "render_target",
    "runtime",
    "style",
    "style_expression",
]

# ---- mln.errors ----

"""The exceptions that the library's calls raise."""

class Error(Exception):
    """A call of the library failed: an instance of a subclass for each kind of
    failure.
    """

class InvalidArgumentError(Error, ValueError):
    """An argument is invalid, such as malformed JSON or a value out of range."""

class StateError(Error, RuntimeError):
    """The call doesn't fit the current state, such as adding a layer to a style that
    hasn't loaded.
    """

class UnsupportedError(Error):
    """The platform, the build or the render target lacks the feature."""

class FailedError(Error):
    """The library or the platform hit an error, such as a malformed tile or a failed
    graphics driver call.
    """

class OperationCancelledError(Error):
    """The work stopped before it finished, such as when its owner went away."""

class BusyError(Error, RuntimeError):
    """Another call is still using the same object."""

class TargetLostError(Error):
    """The render target can't be drawn to anymore."""

class NotFoundError(Error, LookupError):
    """Nothing has the given ID."""

class AlreadyExistsError(Error, ValueError):
    """Something already has the given ID."""

class StreamOverflowError(FailedError):
    """A stream that can't drop items held as many as it can, because its consumer
    fell behind, which ended it.
    """

class WrongThreadError(Error, RuntimeError):
    """A call came from a thread other than the one that the object's thread-bound
    methods belong to.
    """

__all__ = [
    "Error",
    "InvalidArgumentError",
    "StateError",
    "UnsupportedError",
    "FailedError",
    "OperationCancelledError",
    "BusyError",
    "TargetLostError",
    "NotFoundError",
    "AlreadyExistsError",
    "StreamOverflowError",
    "WrongThreadError",
]

# ---- mln.gpu_device ----

"""The GPU devices that render sessions render on."""

from typing import final

__all__ = [
    "GpuDevice",
]

@final
class GpuDevice:
    """A GPU, and the backend that render sessions render on it with.

    Render sessions on the device keep using it until they detach, or their
    release finishes. The library destroys a device of its own once every handle
    of it is released and no session uses it, so destroy the objects that you
    created with its context, such as Vulkan images, before then. A device that
    wraps yours lets go of its queue lock then.
    """

# ---- mln.log ----

"""Log messages from the library."""

import enum
from dataclasses import dataclass

from mln import Stream

__all__ = [
    "LogEvent",
    "LogMessage",
    "LogSeverities",
    "LogSeverity",
    "clear_callback",
    "messages",
    "set_async_severity_mask",
]

class LogSeverity(enum.IntEnum):
    """The severity of a log message."""

    INFO = 1
    WARNING = 2
    ERROR = 3

class LogSeverities(enum.IntFlag):
    """A set of log severities."""

    INFO = 2
    WARNING = 4
    ERROR = 8
    DEFAULT = 6
    """The severities logged on a background thread until
    :func:`~mln.log.set_async_severity_mask` changes them.
    """
    ALL = 14

class LogEvent(enum.IntEnum):
    """The part of the library that logged a message."""

    GENERAL = 0
    SETUP = 1
    PARSE_STYLE = 3
    PARSE_TILE = 4
    RENDER = 5
    STYLE = 6
    DATABASE = 7
    HTTP_REQUEST = 8
    SPRITE = 9
    IMAGE = 10
    GRAPHICS_BACKEND = 11
    CRASH = 14
    GLYPH = 15
    TIMING = 16

@dataclass(frozen=True, slots=True)
class LogMessage:
    """A log message, as a :func:`LogCallback <mln.log.messages>`'s stream yields it."""

    severity: LogSeverity
    """How severe the message is."""
    event: LogEvent
    """The event that the message reports."""
    code: int | None
    """The event's code, or none when the event has none."""
    message: str
    """The message's text."""

def messages(*, platform_severities: LogSeverities) -> Stream[LogMessage]:
    """Sends the log messages of every runtime in the process to a handler.

    The handler replaces the one set before.

    Returns a :class:`~mln.Stream` of :class:`~mln.log.LogMessage` items, which
    ends when the library stops sending them, as when another call takes its
    place.

    Closing the stream, or dropping it, ends it too, and calls
    :func:`~mln.log.clear_callback` unless it ended already.

    At most 1024 items wait: a full stream drops the oldest, and counts it in
    :attr:`~mln.Stream.dropped`.

    :param platform_severities: The severities whose messages also go to the
        platform's log, as every message does while no handler is set. They reach
        the platform's log even when the handler never receives them. An empty set
        sends the handler's messages nowhere else.
    """

def clear_callback() -> None:
    """Sends log messages to the platform's log again, instead of to a handler."""

def set_async_severity_mask(mask: LogSeverities) -> None:
    """Selects the severities that the library logs on a background thread.

    The library logs other severities on the thread that logged them. ``mask``
    applies to every runtime in the process.
    """

# ---- mln.maps ----

"""Maps, the types that describe their camera and view, and offline regions."""

import enum
from dataclasses import dataclass
from types import TracebackType
from typing import Self, final

__all__ = [
    "Camera",
    "ClipDepthRange",
    "ConstrainMode",
    "EdgeInsets",
    "FrameProjection",
    "LatLng",
    "LatLngBounds",
    "LogicalExtent",
    "LogicalSize",
    "Map",
    "MapMode",
    "MapUpdate",
    "MapView",
    "MapViewport",
    "Mat4",
    "NorthOrientation",
    "ProjectionDefinition",
    "ProjectionMode",
    "ProjectionType",
    "Quaternion",
    "ScreenBox",
    "ScreenPoint",
    "TerrainSkirtLength",
    "UnitBezier",
    "Vec3",
    "Vec4",
]

@dataclass(frozen=True, slots=True)
class LogicalSize:
    """A size in logical pixels, which the map's scale factor turns into pixels."""

    width: int
    height: int

@dataclass(frozen=True, slots=True)
class LatLng:
    """A geographic coordinate, in degrees."""

    latitude: float
    longitude: float

@dataclass(frozen=True, slots=True)
class LogicalExtent:
    """A size in logical pixels, and the physical pixels in each logical pixel."""

    width: int
    height: int
    scale_factor: float

@dataclass(frozen=True, slots=True)
class ScreenPoint:
    """A point on the screen, in logical pixels from the map's top-left corner."""

    x: float
    y: float

@dataclass(frozen=True, slots=True)
class ScreenBox:
    """A rectangle of the screen, from its ``min`` corner to its ``max`` corner."""

    min: ScreenPoint
    max: ScreenPoint

@dataclass(frozen=True, slots=True)
class EdgeInsets:
    """Distances in logical pixels from each edge of the map."""

    top: float
    left: float
    bottom: float
    right: float

@dataclass(frozen=True, slots=True)
class LatLngBounds:
    """A rectangle of coordinates, from its southwest to its northeast corner."""

    southwest: LatLng
    northeast: LatLng

@dataclass(frozen=True, slots=True)
class Vec3:
    """A vector in three dimensions."""

    x: float
    y: float
    z: float

@dataclass(frozen=True, slots=True)
class Vec4:
    """A vector in four dimensions, such as a point in homogeneous coordinates."""

    x: float
    y: float
    z: float
    w: float

@dataclass(frozen=True, slots=True)
class Mat4:
    """A 4×4 matrix, by its columns: it takes a vector to ``x`` times the vector's
    x, plus ``y`` times its y, ``z`` times its z, and ``w`` times its w. In memory
    it is 16 doubles in column-major order, as OpenGL, Metal, Vulkan, and WebGPU
    shaders take a matrix.
    """

    x: Vec4
    y: Vec4
    z: Vec4
    w: Vec4

@dataclass(frozen=True, slots=True)
class Quaternion:
    """A rotation, as a quaternion."""

    x: float
    y: float
    z: float
    w: float

@dataclass(frozen=True, slots=True)
class UnitBezier:
    """A timing curve from (0, 0) to (1, 1), with the control points (``x1``, ``y1``)
    and (``x2``, ``y2``).

    ``x1`` and ``x2`` are between 0 and 1.
    """

    x1: float
    y1: float
    x2: float
    y2: float

@dataclass(frozen=True, slots=True)
class Camera:
    """A map's whole camera."""

    center: LatLng
    center_altitude: float
    """The altitude of the center, in meters above sea level."""
    padding: EdgeInsets
    """Insets from the map's edges. The camera centers within the rest."""
    zoom: float
    bearing: float
    """The rotation from north, in degrees."""
    pitch: float
    """The tilt toward the horizon, in degrees. 0 looks straight down."""
    roll: float
    """The roll, in degrees."""
    field_of_view: float
    """The vertical field of view, in degrees."""

class NorthOrientation(enum.IntEnum):
    """Which edge of the screen north points to."""

    UP = 0
    RIGHT = 1
    DOWN = 2
    LEFT = 3

class ConstrainMode(enum.IntEnum):
    """How the map keeps the camera within the world or within its bounds."""

    NONE = 0
    HEIGHT_ONLY = 1
    """Keeps the world filling the view from top to bottom."""
    WIDTH_AND_HEIGHT = 2
    """Keeps the world filling the view in both directions."""
    SCREEN = 3
    """Keeps the whole view inside the map's bounds."""

@dataclass(frozen=True, slots=True)
class MapViewport:
    """A map's whole viewport: how it orients and constrains its view."""

    north_orientation: NorthOrientation
    constrain_mode: ConstrainMode
    frustum_offset: EdgeInsets
    center_clamped_to_ground: bool
    """Whether the camera's center stands on the terrain, in place of the center
    altitude it's given, the style's included.
    """
    globe_free_bearing: bool
    """Whether drags and zooms on a globe turn the bearing to keep the planet's
    orientation, which lets a drag carry the camera over a pole.
    """

@dataclass(frozen=True, slots=True)
class ProjectionMode:
    """A map's whole projection mode: whether it skews the map or draws it without
    perspective.
    """

    axonometric: bool
    """Whether the map draws without perspective."""
    x_skew: float
    y_skew: float

class ProjectionType(enum.IntEnum):
    """A projection that a style's
    `projection <https://maplibre.org/maplibre-style-spec/projection/>`_ names.
    """

    MERCATOR = 0
    VERTICAL_PERSPECTIVE = 1
    """Draws the map as a globe."""
    GLOBE = 2
    """Draws the map as a globe at low zooms, and hands over to Mercator between zoom
    11 and 12.
    """

@dataclass(frozen=True, slots=True)
class ProjectionDefinition:
    """A style's projection at one zoom: ``from`` turning into ``to``."""

    from_: ProjectionType
    to: ProjectionType
    transition: float
    """How far ``from`` has turned into ``to``, from 0 to 1. Ignored when ``from``
    equals ``to``. A value outside that range holds at the nearer end.
    """

@dataclass(frozen=True, slots=True)
class MapView:
    """One view of a map: its camera, size, and projection."""

    camera: Camera
    extent: LogicalExtent
    projection_mode: ProjectionMode
    viewport: MapViewport
    projection: ProjectionDefinition
    """The style's projection at the camera's zoom."""

class ClipDepthRange(enum.IntEnum):
    """How a graphics API's clip space holds depth."""

    ZERO_TO_ONE = 1
    """Clip z runs from 0 to w, as in Metal, Vulkan, WebGPU, Direct3D, and OpenGL
    with ``glClipControl(GL_LOWER_LEFT, GL_ZERO_TO_ONE)``.
    """
    NEGATIVE_ONE_TO_ONE = 2
    """Clip z runs from -w to w, as in OpenGL by default."""

@dataclass(frozen=True, slots=True)
class FrameProjection:
    """Where a frame drew the map, and the depth that it wrote there.

    World coordinates are Web Mercator's. x runs from 0 at 180° west to 1 at
    180° east, and on past both into the copies of the world beside the first. y
    runs from 0 at the north edge of the Mercator world, about 85.05° north, to 1
    at its south edge. z is the altitude in meters above sea level, at the scale
    of the heights of the map's 3D layers, and the map draws its ground at 0.

    When the frame drew the map in a registered projection, such as ``identity``,
    x and y are that projection's instead, and the world has no copies: (0, 0) is
    the top-left corner of the projection's tile 0/0/0, and (1, 1) its
    bottom-right corner. For ``identity``, the tile spans -90° to 90° of
    longitude and of latitude.

    ``matrix`` takes a world point to the clip coordinates where the frame drew
    it, with the camera's padding, roll, field of view, and center altitude, and
    the map's viewport and projection mode. Clip y points up, as the map draws
    with OpenGL, Metal, and WebGPU. The map negates clip y with Vulkan, so negate
    it there too. At high zooms, single precision can't tell nearby world points
    apart: subtract an origin near your geometry from its coordinates in double
    precision, and fold the origin into the matrix, before you convert to float.

    Clip z follows ``clip_depth_range``, the convention of the device's graphics
    API. With the API's default depth range of 0 to 1, a fragment that you draw
    through ``matrix`` gets the depth that the map's 3D layers, such as fill
    extrusions, wrote at the same place: 0 at ``near_distance`` from the camera,
    up to ``far_depth`` at ``far_distance``. Depth-tested against the frame's
    depth, your fragments hide behind the map's 3D layers where those stand in
    front of them.

    The frame's depth starts at 1. The map's 3D layers write the depth of each of
    their fragments. A 2D layer below every 3D layer of the style that draws
    opaque fragments, such as an opaque fill, writes one depth over all of them,
    wherever they are: the higher the layer, the lower its depth, and every one
    between ``far_depth`` and 1. Backgrounds, translucent fragments, and the 2D
    layers above a 3D layer, such as labels, write no depth. So what you draw
    through ``matrix``, even on the ground, lies in front of every 2D layer.

    While ``globe`` is true, the frame drew the map onto a globe, and its 2D
    layers wrote no depth. ``matrix`` then is the map's Mercator one, which
    doesn't place points on the globe.
    """

    matrix: Mat4
    clip_depth_range: ClipDepthRange
    near_distance: float
    """The distance from the camera to the plane where the depth that you get through
    ``matrix`` is 0, along the camera's view. Like ``far_distance``, it is in
    pixels of the map at the camera's zoom, where the world is 512 × 2^zoom
    pixels wide.
    """
    far_distance: float
    """The distance to the plane where the depth is ``far_depth``."""
    far_depth: float
    """The depth at ``far_distance``, below 1."""
    globe: bool
    """Whether the frame drew the map as a globe, alone or blending into Mercator."""

class MapMode(enum.IntEnum):
    """How a map renders."""

    CONTINUOUS = 0
    """Renders continually as the map changes."""
    STATIC = 1
    """Renders still images of a view."""
    TILE = 2
    """Renders still images of single tiles."""

class TerrainSkirtLength(enum.IntEnum):
    """How far the terrain's skirts reach down from the edges of its tiles, which
    hide the gaps between tiles of different zooms.
    """

    AUTO = 0
    """A fifth of a tile's width at the map's zoom."""
    NONE = 1
    """No skirts."""

@dataclass(frozen=True, slots=True)
class MapUpdate:
    """What a command of a map or its render session changed, which its completion
    resolves with.
    """

    generation: int
    """The first generation of the map's snapshots that includes the change."""
    render_update_generation: int
    """The first generation of the map's render updates, as its frames report them,
    that includes the change.
    """

@final
class Map:
    """A map: a style, a camera, and the state that its render session draws."""

    async def release(self) -> None:
        """Releases a map.

        Detach the map's render session first.

        :raises ~mln.errors.StateError: while a render session that wasn't
            released is attached to the map, or when the map was released.
        """

    def dispose(self) -> None:
        """Releases a map in any state, and finishes in the background.

        Use it from destructors and finalizers, and
        :meth:``release` <mln.maps.Map.release>` elsewhere. A map that was
        released or disposed already is left as it is.
        """

    async def __aenter__(self) -> Self:
        """Returns the map."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Releases the map, as :meth:`release` does, unless it was released already.
        When the block raised, a release that fails disposes of the map instead,
        so that the block's exception propagates.
        """

# ---- mln.registry ----

"""Build registries of layer types, source types, expression functions, and
projections for runtimes.
"""

from typing import final

__all__ = [
    "Registry",
]

@final
class Registry:
    """An immutable set of layer types, source types, expression functions, and
    projections, which runtimes and style expressions use.
    """

# ---- mln.render_session ----

"""The life of a render session, its frame demands and results, and the work it runs
on its driver.
"""

from types import TracebackType
from typing import Self, final

__all__ = [
    "RenderSession",
]

@final
class RenderSession:
    """A render session: what draws a map's frames into a target, on a GPU device."""

    async def detach(self) -> None:
        """Detaches the session from its map and frees its graphics objects.

        Release every acquired frame first. Pending frame demands finish as their
        target not being ready. Once the detach completes, the library no longer
        uses your graphics objects, and you can attach another session to the map.
        Release the session afterward.

        :raises ~mln.errors.StateError: when the session was released.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the detach runs.
        """

    async def release(self) -> None:
        """Releases the session, detaching it first when it is attached.

        Pending frame demands finish as their target not being ready. Once the
        release completes, the library no longer uses your graphics objects, and
        you can attach another session to the map.

        A session that your graphics thread drives detaches at your next service
        of its driver work, so keep servicing it until the release completes. When
        the session isn't attached, such as while it attaches or after it fails,
        or when you release or dispose its map before that service, the release
        abandons it.

        :raises ~mln.errors.StateError: while you hold one of the session's
            acquired frames, or when the session was released.
        """

    def dispose(self) -> None:
        """Releases the session in any state, and finishes in the background.

        Use it from destructors and finalizers, and
        :meth:``release` <mln.render_session.RenderSession.release>` elsewhere. It
        ends the session as a release does, except that it abandons a session
        whose frames you hold, which ends those frames. Keep servicing a session
        that your graphics thread drives until its driver work no longer accepts
        it. A session that was released or disposed already is left as it is.
        """

    async def __aenter__(self) -> Self:
        """Returns the render session."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Releases the render session, as :meth:`release` does, unless it was
        released already. When the block raised, a release that fails disposes of
        the render session instead, so that the block's exception propagates.
        """

# ---- mln.render_target ----

"""The targets that render sessions render into, and the options, capabilities,
graphics contexts, and GPU synchronization that they share.
"""

import enum
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Final, NewType

from mln.maps import LogicalSize

__all__ = [
    "AndroidWindowTarget",
    "D3d12BorrowedTexture",
    "D3d12BorrowedTexturesTarget",
    "D3d12CompositionKind",
    "D3d12CompositionTarget",
    "DepthStencilFormats",
    "DmaBufFormat",
    "ExportedRingTarget",
    "GpuExportKind",
    "GpuExportKinds",
    "GpuSync",
    "GpuSyncKind",
    "GpuSyncKinds",
    "MetalBorrowedTexture",
    "MetalBorrowedTexturesTarget",
    "MetalLayerTarget",
    "OffscreenTarget",
    "OhosWindowTarget",
    "OpenGlBorrowedTexture",
    "OpenGlBorrowedTexturesTarget",
    "OpenGlClientApi",
    "OpenGlContextProviders",
    "OpenGlSurfaceTarget",
    "PhysicalSize",
    "RenderBackend",
    "RenderBackends",
    "RenderDriverKind",
    "RenderSessionCapabilities",
    "RenderTarget",
    "RenderTargetKinds",
    "TEXTURE_RING_MAX_DEPTH",
    "VulkanBorrowedTexture",
    "VulkanBorrowedTexturesTarget",
    "VulkanImageOwner",
    "VulkanNonDispatchableHandle",
    "VulkanSurfaceTarget",
    "WaylandSurfaceTarget",
    "WebCanvasTarget",
    "WebGlBorrowedTexture",
    "WebGlBorrowedTexturesTarget",
    "WebGpuBorrowedTexture",
    "WebGpuBorrowedTexturesTarget",
    "Win32WindowTarget",
    "XlibWindowTarget",
]

VulkanNonDispatchableHandle = NewType("VulkanNonDispatchableHandle", int)
"""A Vulkan non-dispatchable handle, such as a ``VkImage``, as an integer."""

@dataclass(frozen=True, slots=True)
class PhysicalSize:
    """A size in physical pixels."""

    width: int
    height: int

class RenderBackend(enum.IntEnum):
    """A render backend."""

    METAL = 1
    VULKAN = 2
    OPEN_GL = 3
    WEB_GPU = 4
    D3D12 = 5
    """D3D12, on Windows. It compiles its shaders at run time with DXC, which your
    app ships: ``dxcompiler.dll``, 1.8.2502 or later, beside your app's executable
    or in another directory of the DLL search path, which doesn't take the
    library's own directory. Without it, the library renders on another backend.
    """

class RenderBackends(enum.IntFlag):
    """A set of render backends."""

    METAL = 1
    VULKAN = 2
    OPEN_GL = 4
    WEB_GPU = 8
    D3D12 = 16
    """D3D12, on Windows. It compiles its shaders at run time with DXC, which your
    app ships: ``dxcompiler.dll``, 1.8.2502 or later, beside your app's executable
    or in another directory of the DLL search path, which doesn't take the
    library's own directory. Without it, the library renders on another backend.
    """

class RenderDriverKind(enum.IntEnum):
    """The thread that runs a render session's graphics work."""

    CORE_WORKER = 1
    """A library thread."""
    CALLER_GRAPHICS_THREAD = 2
    """Your thread, when it services the session's driver work."""

class RenderSessionCapabilities(enum.IntFlag):
    """What a render session can do."""

    FRAME_ACQUISITION = 1
    """Acquiring the frames that it renders."""
    READBACK = 2
    """Copying its texture to memory."""
    PRESENTATION = 4
    """Showing frames on a surface."""

class GpuSyncKind(enum.IntEnum):
    """How one side waits for the other's GPU work on a shared texture.

    A sync file descriptor or an OpenGL fence signals once, so a release of an
    acquired frame that succeeds takes the one you pass. A Vulkan timeline
    semaphore, Metal shared event, or D3D12 fence counts up with each frame, so
    the one you pass stays yours. Keep it valid until a detach or release of the
    session completes.
    """

    CPU_COMPLETE = 0
    """The work has already finished, so there is nothing to wait for."""
    OPEN_GL_FENCE = 1
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``GLsync`` in the
    session's share group.
    """
    QUEUE_ORDER = 2
    """The work was submitted to the queue that both sides share, so work submitted
    to that queue later runs after it.
    """
    VULKAN_TIMELINE_SEMAPHORE = 3
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``VkSemaphore``.
    Wait until it reaches the :attr:`value <mln.render_target.GpuSync.value>`.
    """
    SYNC_FD = 4
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a sync file
    descriptor. A descriptor of -1, as Vulkan exports for a semaphore that has
    already signaled, counts as
    :attr:`~mln.render_target.GpuSyncKind.CPU_COMPLETE`.
    """
    METAL_SHARED_EVENT = 5
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is an
    ``MTLSharedEvent``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """
    D3D12_FENCE = 6
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a shared Windows
    handle to an ``ID3D12Fence``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """

class GpuSyncKinds(enum.IntFlag):
    """A set of GPU sync kinds."""

    CPU_COMPLETE = 1
    """The work has already finished, so there is nothing to wait for."""
    OPEN_GL_FENCE = 2
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``GLsync`` in the
    session's share group.
    """
    QUEUE_ORDER = 4
    """The work was submitted to the queue that both sides share, so work submitted
    to that queue later runs after it.
    """
    VULKAN_TIMELINE_SEMAPHORE = 8
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``VkSemaphore``.
    Wait until it reaches the :attr:`value <mln.render_target.GpuSync.value>`.
    """
    SYNC_FD = 16
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a sync file
    descriptor. A descriptor of -1, as Vulkan exports for a semaphore that has
    already signaled, counts as
    :attr:`~mln.render_target.GpuSyncKind.CPU_COMPLETE`.
    """
    METAL_SHARED_EVENT = 32
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is an
    ``MTLSharedEvent``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """
    D3D12_FENCE = 64
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a shared Windows
    handle to an ``ID3D12Fence``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """

@dataclass(frozen=True, slots=True)
class GpuSync:
    """A point in GPU work that the other side waits for before using a texture."""

    kind: GpuSyncKind
    handle: int
    """The object to wait on, for the kinds that name one."""
    value: int

class DepthStencilFormats(enum.IntFlag):
    """A set of formats of depth and stencil textures."""

    DEPTH24_STENCIL8 = 1
    """24-bit normalized depth and 8-bit stencil: ``VK_FORMAT_D24_UNORM_S8_UINT``,
    ``MTLPixelFormatDepth24Unorm_Stencil8``, ``GL_DEPTH24_STENCIL8``, or
    ``WGPUTextureFormat_Depth24PlusStencil8`` (``depth24plus-stencil8``).
    """
    DEPTH32_FLOAT_STENCIL8 = 2
    """32-bit float depth and 8-bit stencil: ``VK_FORMAT_D32_SFLOAT_S8_UINT``,
    ``MTLPixelFormatDepth32Float_Stencil8``, ``GL_DEPTH32F_STENCIL8``, or
    ``WGPUTextureFormat_Depth32FloatStencil8`` (``depth32float-stencil8``).
    """

class RenderTargetKinds(enum.IntFlag):
    """A set of kinds of :data:`render targets <mln.render_target.RenderTarget>`,
    each the bit of its kind's value less one.
    """

    OFFSCREEN = 1
    METAL_LAYER = 2
    WIN32_WINDOW = 4
    XLIB_WINDOW = 8
    WAYLAND_SURFACE = 16
    ANDROID_WINDOW = 32
    OHOS_WINDOW = 64
    VULKAN_SURFACE = 512
    OPEN_GL_SURFACE = 1024
    METAL_BORROWED_TEXTURES = 2048
    VULKAN_BORROWED_TEXTURES = 4096
    OPEN_GL_BORROWED_TEXTURES = 8192
    WEB_GPU_BORROWED_TEXTURES = 16384
    EXPORTED_RING = 32768
    WEB_CANVAS = 65536
    D3D12_BORROWED_TEXTURES = 131072
    D3D12_COMPOSITION = 262144
    WEB_GL_BORROWED_TEXTURES = 524288

class OpenGlClientApi(enum.IntEnum):
    """The OpenGL API that a context renders with."""

    UNSPECIFIED = 0
    GL = 1
    GLES = 2

class OpenGlContextProviders(enum.IntFlag):
    """A set of platform APIs that provide OpenGL contexts."""

    WGL = 1
    EGL = 2
    WEB_GL = 4

class GpuExportKind(enum.IntEnum):
    """A way to share a texture's memory with another API or process."""

    NONE = 0
    """The texture isn't shared."""
    IO_SURFACE = 1
    """An ``IOSurfaceRef``."""
    DMA_BUF = 2
    """A Linux dmabuf, as file descriptors with a DRM format and modifier."""
    ANDROID_HARDWARE_BUFFER = 3
    """An ``AHardwareBuffer*``."""
    DXGI_SHARED_HANDLE = 4
    """A DXGI shared texture's NT handle."""
    OPAQUE_FD = 5
    """A Vulkan or OpenGL opaque memory file descriptor."""

class GpuExportKinds(enum.IntFlag):
    """A set of ways to share a texture's memory."""

    IO_SURFACE = 1
    """An ``IOSurfaceRef``."""
    DMA_BUF = 2
    """A Linux dmabuf, as file descriptors with a DRM format and modifier."""
    ANDROID_HARDWARE_BUFFER = 4
    """An ``AHardwareBuffer*``."""
    DXGI_SHARED_HANDLE = 8
    """A DXGI shared texture's NT handle."""
    OPAQUE_FD = 16
    """A Vulkan or OpenGL opaque memory file descriptor."""

type RenderTarget = (
    OffscreenTarget
    | MetalLayerTarget
    | Win32WindowTarget
    | XlibWindowTarget
    | WaylandSurfaceTarget
    | AndroidWindowTarget
    | OhosWindowTarget
    | VulkanSurfaceTarget
    | OpenGlSurfaceTarget
    | MetalBorrowedTexturesTarget
    | VulkanBorrowedTexturesTarget
    | OpenGlBorrowedTexturesTarget
    | WebGpuBorrowedTexturesTarget
    | ExportedRingTarget
    | WebCanvasTarget
    | D3d12BorrowedTexturesTarget
    | D3d12CompositionTarget
    | WebGlBorrowedTexturesTarget
)
"""What a render session renders into: one kind of target, and its descriptor.

Every target has a size in logical pixels, which sets the map's size. The session
renders it at the map's scale factor. A borrowed or exported ring hands each frame
to you: acquire it from the session, and release it with your GPU's
synchronization once you have read it.

The session uses the objects that the descriptor names until a replacement or
release of the target completes, a detach or release of the session completes, or
an abandon of it returns, except as a kind's descriptor says. A window target
presents without waiting for the display, so demand at most one frame per display
refresh.

- :class:`OffscreenTarget`: An image that the session allocates, and that you read
  back.
- :class:`MetalLayerTarget`: A ``CAMetalLayer``. Only on iOS, macOS, tvOS and
  visionOS.
- :class:`Win32WindowTarget`: A Win32 window. Only on Windows.
- :class:`XlibWindowTarget`: An X11 window, through Xlib. Only on FreeBSD and
  Linux.
- :class:`WaylandSurfaceTarget`: A Wayland surface. Only on FreeBSD and Linux.
- :class:`AndroidWindowTarget`: An Android ``ANativeWindow``. Only on Android.
- :class:`OhosWindowTarget`: An OpenHarmony ``OHNativeWindow``. Only on
  OpenHarmony.
- :class:`VulkanSurfaceTarget`: A ``VkSurfaceKHR`` on the instance of a Vulkan
  device. Only on Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
- :class:`OpenGlSurfaceTarget`: An ``EGLSurface`` or ``HDC`` for the context that
  an OpenGL device wraps.
- :class:`MetalBorrowedTexturesTarget`: A ring of your Metal textures. Only on
  iOS, macOS, tvOS and visionOS.
- :class:`VulkanBorrowedTexturesTarget`: A ring of your Vulkan images. Only on
  Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
- :class:`OpenGlBorrowedTexturesTarget`: A ring of your OpenGL textures.
- :class:`WebGpuBorrowedTexturesTarget`: A ring of your WebGPU textures. Only on
  the web.
- :class:`ExportedRingTarget`: A ring of textures that the session allocates and
  shares with you.
- :class:`WebCanvasTarget`: A canvas to present to, with the device's backend.
  Only on the web.
- :class:`D3d12BorrowedTexturesTarget`: A ring of your D3D12 textures. Only on
  Windows.
- :class:`D3d12CompositionTarget`: A DirectComposition visual or XAML
  ``SwapChainPanel`` that shows a D3D12 swap chain. Only on Windows.
- :class:`WebGlBorrowedTexturesTarget`: A ring of your WebGL2 textures. Only on
  the web.
"""

@dataclass(frozen=True, slots=True)
class OffscreenTarget:
    """An image that the session allocates and renders at the map's scale factor,
    which you read back from the session.
    """

    logical_size: LogicalSize

@dataclass(frozen=True, slots=True)
class MetalLayerTarget:
    """A ``CAMetalLayer`` to present to.

    The session sets the layer's device, pixel format, and drawable size.
    """

    logical_size: LogicalSize
    layer: int
    """Your ``CAMetalLayer*``."""

@dataclass(frozen=True, slots=True)
class Win32WindowTarget:
    """A Win32 window to present to.

    On an OpenGL device, the session sets the window's pixel format, so don't set
    one yourself. While the window is minimized, frame demands finish without a
    frame, as the target isn't ready.
    """

    logical_size: LogicalSize
    window: int
    """Your ``HWND``."""

@dataclass(frozen=True, slots=True)
class XlibWindowTarget:
    """An X11 window to present to, through Xlib.

    Keep the display connected until the session's detach completes.
    """

    logical_size: LogicalSize
    display: int
    """Your ``Display*``."""
    window: int
    """Your ``Window``, on ``display``."""

@dataclass(frozen=True, slots=True)
class WaylandSurfaceTarget:
    """A Wayland surface to present to.

    Keep the display connected until the session's detach completes. On an OpenGL
    device, if you also use EGL on the display, initialize it before you attach.
    """

    logical_size: LogicalSize
    display: int
    """Your ``wl_display*``."""
    surface: int
    """Your ``wl_surface*``, on ``display``."""

@dataclass(frozen=True, slots=True)
class AndroidWindowTarget:
    """An Android window to present to.

    The session takes its own reference to the window, so you can release yours
    once the call returns. When the platform destroys the window, such as in
    ``SurfaceHolder.Callback.surfaceDestroyed``, release the session's target, or
    give the session another window, without waiting for that to complete. A frame
    to the destroyed window finishes as not ready, or as rendered if the window
    went away while the frame was presenting.
    """

    logical_size: LogicalSize
    window: int
    """Your ``ANativeWindow*``."""

@dataclass(frozen=True, slots=True)
class OhosWindowTarget:
    """An OpenHarmony window to present to.

    The session takes its own reference to the window, so you can release yours
    once the call returns. When the platform destroys the window, such as in an
    ``XComponent``'s ``onSurfaceDestroyed`` callback, release the target or give
    the session another window without waiting, as for an Android window.
    """

    logical_size: LogicalSize
    window: int
    """Your ``OHNativeWindow*``."""

@dataclass(frozen=True, slots=True)
class WebCanvasTarget:
    """A canvas to present to.

    The session makes the canvas's "webgpu" or "webgl2" context with the device's
    backend, and sets the canvas's size to ``logical_size`` at the map's scale
    factor. Attached without a device, it renders with the build's backend: a
    WebGPU build asks the browser for a device, and attaches once it has one. For
    an OpenGL device that wraps your WebGL2 context, the canvas must be the
    context's own.

    When the browser loses a WebGPU session's device, the session fails as its
    target is lost, and once you release it, you can attach a new session to the
    canvas. After Chromium's GPU process restarts, though, an ``OffscreenCanvas``
    in a Web Worker shows no new frames, and the worker gets no more animation
    frames: the page has to load again.
    """

    logical_size: LogicalSize
    canvas: int
    """An ``OffscreenCanvas``, such as one from
    ``HTMLCanvasElement.transferControlToOffscreen()`` that you posted to the
    library's Web Worker, or an ``HTMLCanvasElement`` when the library runs on the
    page's thread.
    """
    format: str | None
    """For a WebGPU device, the ``GPUTextureFormat`` to configure the canvas with,
    such as ``bgra8unorm``. Without one, the canvas takes the format that the
    device's adapter prefers.
    """

@dataclass(frozen=True, slots=True)
class VulkanSurfaceTarget:
    """Your Vulkan surface to present to.

    Make it with the instance of the Vulkan device that you attach on. The
    device's queue family must support presenting to the surface. The session
    creates the swapchain, and destroys it but not the surface.
    """

    logical_size: LogicalSize
    surface: VulkanNonDispatchableHandle
    """Your ``VkSurfaceKHR``."""

@dataclass(frozen=True, slots=True)
class OpenGlSurfaceTarget:
    """Your OpenGL surface to present to, with the context that the OpenGL device you
    attach on wraps.

    The session makes its context current on the surface for each frame, and swaps
    the surface's buffers to present.
    """

    logical_size: LogicalSize
    surface: int
    """Your ``EGLSurface`` on the context's display, with its config, or your ``HDC``
    with the context's pixel format.
    """

@dataclass(frozen=True, slots=True)
class MetalBorrowedTexture:
    """A Metal texture of a borrowed ring."""

    texture: int
    """Your ``MTLTexture``."""

@dataclass(frozen=True, slots=True)
class MetalBorrowedTexturesTarget:
    """A ring of your Metal textures to render into, on the Metal device that you
    attach on.

    ``physical_width`` and ``physical_height`` give the textures' size in pixels,
    which is usually ``logical_size`` times the map's scale factor. The textures
    must all have that size, the device's ``MTLDevice``, one pixel format, one
    sample, and ``MTLTextureUsageRenderTarget``. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct textures.

    Give the ring ``depth_textures`` to draw into each frame depth-tested against
    the map, as a frame's projection says: one for each of ``textures``, at the
    same index, or none. Each frame clears the one at its slot, renders the map's
    depth and stencil into it, and stores them. They must have the size of
    ``textures``, one of the depth and stencil pixel formats that the device's
    capabilities report, one sample, ``MTLTextureUsageRenderTarget``, and a
    storage mode other than ``MTLStorageModeMemoryless``.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[MetalBorrowedTexture]
    depth_textures: Sequence[MetalBorrowedTexture]

@dataclass(frozen=True, slots=True)
class VulkanBorrowedTexture:
    """A Vulkan image of a borrowed ring."""

    image: VulkanNonDispatchableHandle
    """Your ``VkImage``."""
    image_view: VulkanNonDispatchableHandle
    """A 2D ``VkImageView`` of ``image`` with one mip level and one layer."""

class VulkanImageOwner(enum.IntEnum):
    """The queue family that a borrowed image goes to after each frame.

    With :attr:`~mln.render_target.VulkanImageOwner.EXTERNAL` or
    :attr:`~mln.render_target.VulkanImageOwner.FOREIGN`, acquire the image on your
    side before you read it. You don't need to release it back.
    """

    GRAPHICS_QUEUE = 0
    """The image stays with the queue family of the device's queue."""
    EXTERNAL = 1
    """Each frame releases the image to ``VK_QUEUE_FAMILY_EXTERNAL``."""
    FOREIGN = 2
    """Each frame releases the image to ``VK_QUEUE_FAMILY_FOREIGN_EXT``."""

@dataclass(frozen=True, slots=True)
class VulkanBorrowedTexturesTarget:
    """A ring of your Vulkan images to render into, on the Vulkan device that you
    attach on.

    ``physical_width`` and ``physical_height`` give the images' size in pixels,
    which is usually ``logical_size`` times the map's scale factor. Each image
    must have that size, ``format``, and ``VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT``,
    and belong to the device's ``VkDevice``. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct images.

    Give the ring ``depth_textures`` to draw into each frame depth-tested against
    the map, as a frame's projection says: one for each of ``textures``, at the
    same index, or none. Each frame clears the one at its slot, renders the map's
    depth and stencil into it, stores them, and leaves it in
    ``depth_final_layout``, with ``owner`` as for the color image. They must have
    the size of ``textures``, ``depth_format``, one sample, and
    ``VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT``, and their views both the
    depth and the stencil aspect.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[VulkanBorrowedTexture]
    format: int
    """The images' ``VkFormat``."""
    final_layout: int
    """The ``VkImageLayout`` that each frame leaves its image in."""
    owner: VulkanImageOwner
    depth_textures: Sequence[VulkanBorrowedTexture]
    depth_format: int
    """The depth images' ``VkFormat``, one of the depth and stencil formats that the
    device's capabilities report.
    """
    depth_final_layout: int
    """The ``VkImageLayout`` that each frame leaves its depth image in."""

@dataclass(frozen=True, slots=True)
class OpenGlBorrowedTexture:
    """An OpenGL texture of a borrowed ring."""

    texture: int
    """Your texture name."""

@dataclass(frozen=True, slots=True)
class OpenGlBorrowedTexturesTarget:
    """A ring of your OpenGL textures to render into, on an OpenGL device that wraps
    your context.

    ``physical_width`` and ``physical_height`` give the textures' size in pixels,
    which is usually ``logical_size`` times the map's scale factor. Each texture
    must be in your context's share group, with RGBA8 storage of that size. The
    ring holds up to :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct
    textures.

    Give the ring ``depth_textures`` to draw into each frame depth-tested against
    the map, as a frame's projection says: one for each of ``textures``, at the
    same index, or none. Each frame clears the one at its slot, and renders the
    map's depth and stencil into it. They must be ``GL_TEXTURE_2D`` textures in
    the share group, with storage of the size of ``textures`` in one of the depth
    and stencil formats that the device's capabilities report.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[OpenGlBorrowedTexture]
    target: int
    """The textures' target. It must be ``GL_TEXTURE_2D``."""
    depth_textures: Sequence[OpenGlBorrowedTexture]

@dataclass(frozen=True, slots=True)
class WebGlBorrowedTexture:
    """A WebGL2 texture of a borrowed ring."""

    texture: int
    """Your ``WebGLTexture``."""

@dataclass(frozen=True, slots=True)
class WebGlBorrowedTexturesTarget:
    """A ring of your WebGL2 textures to render into, on an OpenGL device that wraps
    your ``WebGL2RenderingContext``.

    ``physical_width`` and ``physical_height`` give the textures' size in pixels,
    which is usually ``logical_size`` times the map's scale factor. Each texture
    must be a ``GL_TEXTURE_2D`` texture of your context with ``RGBA8`` storage of
    that size. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct textures.

    Give the ring ``depth_textures`` to draw into each frame depth-tested against
    the map, as a frame's projection says: one for each of ``textures``, at the
    same index, or none. Each frame clears the one at its slot, and renders the
    map's depth and stencil into it. They must be distinct ``GL_TEXTURE_2D``
    textures of your context, with storage of the size of ``textures`` in one of
    the depth and stencil formats that the device's capabilities report.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[WebGlBorrowedTexture]
    depth_textures: Sequence[WebGlBorrowedTexture]

@dataclass(frozen=True, slots=True)
class WebGpuBorrowedTexture:
    """A WebGPU texture of a borrowed ring."""

    texture: int
    """Your ``GPUTexture``."""

@dataclass(frozen=True, slots=True)
class WebGpuBorrowedTexturesTarget:
    """A ring of your WebGPU textures to render into, on a WebGPU device that wraps
    yours.

    ``physical_width`` and ``physical_height`` give the textures' size in pixels,
    which is usually ``logical_size`` times the map's scale factor. Each texture
    must be 2D with that size, ``format``, one layer, one mip level, one sample,
    and ``GPUTextureUsage.RENDER_ATTACHMENT``. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct textures.

    Give the ring ``depth_textures`` to draw into each frame depth-tested against
    the map, as a frame's projection says: one for each of ``textures``, at the
    same index, or none. Each frame clears the one at its slot, renders the map's
    depth and stencil into it, and stores them. They must be 2D with the size of
    ``textures``, ``depth_format``, one layer, one mip level, one sample, and
    ``GPUTextureUsage.RENDER_ATTACHMENT``.

    The ring renders on a device that wraps your ``GPUDevice``, which no build
    makes yet: an attach with the ring fails as unsupported.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[WebGpuBorrowedTexture]
    format: str
    """The textures' ``GPUTextureFormat``, such as ``rgba8unorm``."""
    depth_textures: Sequence[WebGpuBorrowedTexture]
    depth_format: str | None
    """The depth textures' ``GPUTextureFormat``, one of the depth and stencil formats
    that the device's capabilities report.
    """

@dataclass(frozen=True, slots=True)
class D3d12BorrowedTexture:
    """A D3D12 texture of a borrowed ring."""

    resource: int
    """Your ``ID3D12Resource``."""

@dataclass(frozen=True, slots=True)
class D3d12BorrowedTexturesTarget:
    """A ring of your D3D12 textures to render into, on the D3D12 device that you
    attach on.

    ``physical_width`` and ``physical_height`` give the textures' size in pixels,
    which is usually ``logical_size`` times the map's scale factor. Each texture
    must be a 2D resource of the device with that size, one mip level, one array
    slice, one sample, ``D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET``, and one typed
    color format that the device renders into, such as
    ``DXGI_FORMAT_R8G8B8A8_UNORM`` or ``DXGI_FORMAT_B8G8R8A8_UNORM``. The ring
    holds up to :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct
    textures, and references each.

    Each texture is in ``state`` when the session has it, and each frame leaves it
    there.

    Give the ring ``depth_textures`` to draw into each frame depth-tested against
    the map, as a frame's projection says: one for each of ``textures``, at the
    same index, or none. Each frame clears the one at its slot, renders the map's
    depth and stencil into it, stores them, and leaves it in ``depth_state``. They
    must have the size of ``textures``, one of the depth and stencil formats that
    the device's capabilities report (``DXGI_FORMAT_D24_UNORM_S8_UINT`` or
    ``DXGI_FORMAT_D32_FLOAT_S8X24_UINT``), one sample, and
    ``D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL``.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[D3d12BorrowedTexture]
    state: int
    """The textures' ``D3D12_RESOURCE_STATES``."""
    depth_textures: Sequence[D3d12BorrowedTexture]
    depth_state: int
    """The depth textures' ``D3D12_RESOURCE_STATES``."""

class D3d12CompositionKind(enum.IntEnum):
    """What shows a D3D12 composition swap chain."""

    VISUAL = 1
    """An ``IDCompositionVisual``, whose content the session sets to its swap chain."""
    SWAP_CHAIN_PANEL = 2
    """A XAML ``SwapChainPanel``'s ``ISwapChainPanelNative``, of WinUI or UWP, whose
    swap chain the session sets.
    """

@dataclass(frozen=True, slots=True)
class D3d12CompositionTarget:
    """A composition swap chain to present to, which your DirectComposition visual or
    XAML ``SwapChainPanel`` shows.

    The session renders on D3D12: on the D3D12 device that you attach on, or on
    one that it makes without a device. It makes a flip-model swap chain for
    composition of ``logical_size`` at the map's scale factor, with premultiplied
    alpha, and sets it as the visual's content or the panel's swap chain. Commit
    your DirectComposition device once the attach completes. A panel takes its
    swap chain only on its UI thread: attach it there, with the session driven
    from the caller's graphics thread, and service the session there. Scale the
    visual or the panel to show the swap chain at the display's scale. The session
    references ``object`` until a replacement or release of the target completes,
    or the session ends.
    """

    logical_size: LogicalSize
    kind: D3d12CompositionKind
    object: int
    """Your ``IDCompositionVisual*`` or ``ISwapChainPanelNative*``."""

@dataclass(frozen=True, slots=True)
class DmaBufFormat:
    """A DRM format and modifier that you can import."""

    fourcc: int
    """A DRM fourcc code, such as ``DRM_FORMAT_ABGR8888``."""
    modifier: int
    """A DRM format modifier, such as ``DRM_FORMAT_MOD_LINEAR``."""

@dataclass(frozen=True, slots=True)
class ExportedRingTarget:
    """A ring of textures that the session allocates on its device and shares with
    you, in one of the ways that you can import.

    Each texture has the size in pixels of ``logical_size`` at the map's scale
    factor. A resize of the session gives the ring textures of the new size, and a
    frame that you hold keeps its texture of the old size until you release or
    discard it.

    The ring shares its textures in the first kind of ``export_kinds`` that the
    device exports, in this order, and the session's capabilities report it:

    - :attr:`~mln.render_target.GpuExportKind.IO_SURFACE`: IOSurfaces of the pixel
      format ``kCVPixelFormatType_32BGRA``, which Metal names
      ``MTLPixelFormatBGRA8Unorm``. An acquired frame gives its surface.
    - :attr:`~mln.render_target.GpuExportKind.ANDROID_HARDWARE_BUFFER`: hardware
      buffers of the format ``AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM``, with the
      usage ``AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT``,
      ``AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE``, and the bits of
      ``android_hardware_buffer_usage``. An acquired frame gives its buffer.
    - :attr:`~mln.render_target.GpuExportKind.DXGI_SHARED_HANDLE`: textures of the
      format ``DXGI_FORMAT_B8G8R8A8_UNORM`` on the device's GPU, which bind as
      shader resources and render targets: D3D11 textures on a Vulkan device, and
      committed D3D12 resources in a shared heap on a D3D12 device, which each
      frame leaves in ``D3D12_RESOURCE_STATE_COMMON``. Open them on a D3D11 or
      D3D12 device of the same adapter, which you pick with the device options'
      adapter LUID. An acquired frame gives its texture, and on a D3D12 device its
      resource.
    - :attr:`~mln.render_target.GpuExportKind.DMA_BUF`: dmabufs of a format and
      modifier from ``dma_buf_formats``. An acquired frame gives its buffer.
    - :attr:`~mln.render_target.GpuExportKind.OPAQUE_FD`: the memory of Vulkan
      images, which only a Vulkan device or an OpenGL context with
      ``GL_EXT_memory_object_fd`` on the same GPU and driver imports. To pick the
      GPU, create the device with the device options' adapter UUID set to your
      context's ``GL_DEVICE_UUID_EXT``. An acquired frame gives its memory.

    A device's capabilities report the kinds that it exports. Attach with the
    session driven by a core worker. Without a device, the session renders on the
    first of the platform's backends whose device exports one of ``export_kinds``.

    Each frame hands over finished on the CPU, or with the GPU synchronization
    that crosses APIs on its platform: a Metal shared event for an IOSurface, a
    D3D12 fence for a DXGI shared texture, and a sync file descriptor for the
    others, where the device has them. For a reader that waits on neither, such as
    a Wayland compositor without explicit synchronization or Flutter's
    ``copyPixelBuffer``, leave them out of the producer sync kinds of the attach
    options, so that each frame finishes before you acquire it, and release each
    frame only once the reader is done with its texture. Give the ring 3 textures,
    so the session can render while you hold two frames.
    """

    logical_size: LogicalSize
    texture_count: int
    """How many textures the ring has, from 1 to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH`.
    """
    export_kinds: GpuExportKinds
    """The ways of sharing a texture that you can import."""
    dma_buf_formats: Sequence[DmaBufFormat]
    """The dmabuf formats and modifiers that you import, most preferred first, such
    as those that ``eglQueryDmaBufModifiersEXT()`` reports. A ring exports dmabufs
    only of one of them. The library renders only ``DRM_FORMAT_ABGR8888`` and
    ``DRM_FORMAT_ARGB8888``. A modifier can give a buffer more planes than its
    format has, such as a plane of compression metadata, and the library takes any
    such modifier that its GPU can render into and share. The library takes no
    implicit modifier: it skips ``DRM_FORMAT_MOD_INVALID``, so a list of only that
    one gets no dmabuf.
    """
    android_hardware_buffer_usage: int
    """More ``AHARDWAREBUFFER_USAGE_*`` bits that your reads of a hardware buffer
    need, such as ``AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN``, or zero.
    """

TEXTURE_RING_MAX_DEPTH: Final = 8
"""The most textures that a borrowed or exported ring holds."""

# ---- mln.runtime ----

"""Create runtimes, control how they load and cache resources, and receive their
events.
"""

import enum
from collections.abc import Awaitable
from types import TracebackType
from typing import Self, final

from mln import Json
from mln.maps import LogicalExtent, Map, MapMode, TerrainSkirtLength
from mln.registry import Registry

__all__ = [
    "CacheDatabaseOperation",
    "RenderMode",
    "Runtime",
    "RuntimeEventType",
    "RuntimeEvents",
]

class RuntimeEventType(enum.IntEnum):
    """The kind of an event.

    Only maps in :attr:``MapMode::Continuous` <mln.maps.MapMode.CONTINUOUS>` raise
    :attr:``MapLoadingFinished` <mln.runtime.RuntimeEventType.MAP_LOADING_FINISHED>`,
    :attr:``MapIdle` <mln.runtime.RuntimeEventType.MAP_IDLE>`, and the render
    frame and render map events. Offline region events come only for the regions
    and types that the runtime observes.
    """

    MAP_CAMERA_WILL_CHANGE = 1
    MAP_CAMERA_IS_CHANGING = 2
    MAP_CAMERA_DID_CHANGE = 3
    MAP_STYLE_LOADED = 4
    MAP_LOADING_STARTED = 5
    """The map started to load a style."""
    MAP_LOADING_FINISHED = 6
    """The map loaded its style and everything that the current view needs, and
    rendered the result.
    """
    MAP_LOADING_FAILED = 7
    """The map failed to load a style."""
    MAP_IDLE = 8
    """The map rendered a complete frame and has nothing left to load, animate, or
    redraw.
    """
    MAP_RENDER_ERROR = 9
    """Rendering a frame failed on the GPU, as when the device runs out of memory or
    the driver rejects a shader. The frame shows what did render. A map in
    :attr:``MapMode::Continuous` <mln.maps.MapMode.CONTINUOUS>` raises it once for
    a run of failed frames, and renders again shortly in case the failure passes.
    """
    MAP_RENDER_FRAME_STARTED = 10
    MAP_RENDER_FRAME_FINISHED = 11
    MAP_RENDER_MAP_STARTED = 12
    MAP_RENDER_MAP_FINISHED = 13
    MAP_STYLE_IMAGE_MISSING = 14
    """The style uses an image that it doesn't have."""
    MAP_TILE_ACTION = 15
    """A tile moved to another step of loading."""
    MAP_SOURCE_CHANGED = 16
    """A source in the style changed, such as when its TileJSON loads."""
    OFFLINE_REGION_STATUS_CHANGED = 17
    OFFLINE_REGION_RESPONSE_ERROR = 18
    """A resource that the region needs failed to download."""
    MAP_GLYPHS_REQUESTED = 19
    MAP_GLYPHS_LOADED = 20
    MAP_GLYPHS_ERROR = 21
    MAP_SPRITE_REQUESTED = 22
    MAP_SPRITE_LOADED = 23
    MAP_SPRITE_ERROR = 24

class RuntimeEvents(enum.IntFlag):
    """A set of event types."""

    MAP_CAMERA_WILL_CHANGE = 2
    MAP_CAMERA_IS_CHANGING = 4
    MAP_CAMERA_DID_CHANGE = 8
    MAP_STYLE_LOADED = 16
    MAP_LOADING_STARTED = 32
    """The map started to load a style."""
    MAP_LOADING_FINISHED = 64
    """The map loaded its style and everything that the current view needs, and
    rendered the result.
    """
    MAP_LOADING_FAILED = 128
    """The map failed to load a style."""
    MAP_IDLE = 256
    """The map rendered a complete frame and has nothing left to load, animate, or
    redraw.
    """
    MAP_RENDER_ERROR = 512
    """Rendering a frame failed on the GPU, as when the device runs out of memory or
    the driver rejects a shader. The frame shows what did render. A map in
    :attr:``MapMode::Continuous` <mln.maps.MapMode.CONTINUOUS>` raises it once for
    a run of failed frames, and renders again shortly in case the failure passes.
    """
    MAP_RENDER_FRAME_STARTED = 1024
    MAP_RENDER_FRAME_FINISHED = 2048
    MAP_RENDER_MAP_STARTED = 4096
    MAP_RENDER_MAP_FINISHED = 8192
    MAP_STYLE_IMAGE_MISSING = 16384
    """The style uses an image that it doesn't have."""
    MAP_TILE_ACTION = 32768
    """A tile moved to another step of loading."""
    MAP_SOURCE_CHANGED = 65536
    """A source in the style changed, such as when its TileJSON loads."""
    OFFLINE_REGION_STATUS_CHANGED = 131072
    OFFLINE_REGION_RESPONSE_ERROR = 262144
    """A resource that the region needs failed to download."""
    MAP_GLYPHS_REQUESTED = 524288
    MAP_GLYPHS_LOADED = 1048576
    MAP_GLYPHS_ERROR = 2097152
    MAP_SPRITE_REQUESTED = 4194304
    MAP_SPRITE_LOADED = 8388608
    MAP_SPRITE_ERROR = 16777216
    ALL_MAP_EVENTS = 33161214
    """Every event that a map raises."""
    ALL_RUNTIME_EVENTS = 393216
    """Every event that a runtime raises itself."""
    ALL = 33554430
    """Every event."""

class RenderMode(enum.IntEnum):
    """Whether a frame drew the map complete, or lacked resources that are still
    loading.
    """

    PARTIAL = 0
    FULL = 1

class CacheDatabaseOperation(enum.IntEnum):
    """A maintenance action on a runtime's cache database.

    The cache database is the file that :class:`cache_path <mln.runtime.Runtime>`
    names. It holds the ambient cache, meaning the resources that maps loaded, and
    the offline regions.
    """

    CLEAR = 1
    """Deletes the ambient cache's resources and frees the space they used. Offline
    regions keep their resources.
    """
    INVALIDATE = 2
    """Keeps the ambient cache's resources, but makes them stale: maps check each one
    with the server when they next use it, and show it meanwhile unless the server
    requires checking it first. Offline regions keep their resources as they are.
    """
    PACK = 3
    """Compacts the whole database file to free the disk space that it no longer
    uses.
    """
    RESET = 4
    """Deletes the whole database, offline regions included, and starts an empty one."""

@final
class Runtime:
    """A runtime: maps, and the resource loading, cache, and offline regions that
    they share.
    """

    def __init__(
        self,
        *,
        asset_path: str | None = None,
        cache_path: str | None = None,
        registry: Registry | None = None,
    ) -> None:
        """Creates a runtime.

        A runtime holds maps and the resource loading, cache, and offline regions
        that they share.

        :param asset_path: The directory that ``asset://`` URLs load from. Without
            one, they load from the working directory, or the app's assets on
            Android.
        :param cache_path: The path of the cache database file, which holds the
            ambient cache and offline regions. Its directory must be writable.
            Without one, the cache stays in memory.
        :param registry: A registry of layer types, source types, and expression
            functions. Without one, the runtime uses the library's default
            registry (the MapLibre Style Spec built-ins plus bundled layer plugins
            such as ``org.maplibre.location-puck``).
        :raises ~mln.errors.InvalidArgumentError: when the cache database file
            that :class:`cache_path <mln.runtime.Runtime>` names can't be opened
            or created.
        :raises ~mln.errors.UnsupportedError: in a browser for a cache path: the
            browser caches the runtime's requests.
        """

    async def run_cache_database_operation(
        self,
        operation: CacheDatabaseOperation,
    ) -> None:
        """Runs a maintenance action on the runtime's cache database.

        :raises ~mln.errors.StateError: when the runtime was released.
        :raises ~mln.errors.UnsupportedError: without a cache database: in a
            browser, or in a build without SQLite.
        """

    def clear_event_handler(self) -> Awaitable[None]:
        """Stops sending the events of the runtime and its maps to a callback.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.StateError: when the runtime was released.
        """

    async def release(self) -> None:
        """Releases a runtime.

        Release the runtime's maps first.

        :raises ~mln.errors.StateError: when the runtime has maps that aren't
            released, or was released.
        """

    def dispose(self) -> None:
        """Releases a runtime in any state, without waiting.

        The runtime finishes its teardown after its maps are released. A runtime
        that was released or disposed already is left as it is.
        """

    async def create_map(
        self,
        *,
        initial_extent: LogicalExtent,
        map_mode: MapMode,
        event_mask: RuntimeEvents | None = None,
        tile_cache_enabled: bool | None = None,
        fallback_font_faces: Json | None = None,
        system_fonts_enabled: bool | None = None,
        local_ideographs_enabled: bool | None = None,
        terrain_skirt_length: TerrainSkirtLength | None = None,
        terrain_drape_memory_limit: int | None = None,
    ) -> Map:
        """Creates a map on the runtime.

        Calls on the map before it's ready wait for it, and those that complete
        fail as invalid state when its creation fails.

        Returns the object once it's ready.

        :param initial_extent: The map's first size, and its scale factor. The
            map's render sessions render at its scale factor.
        :param event_mask: The events that the map reports. Without it, the map
            reports them all.
        :param tile_cache_enabled: Whether the map keeps tiles in memory after
            they leave the view, so they show again without loading. Without it,
            the map keeps them.
        :param fallback_font_faces: Fonts for the text that a style's own fonts
            don't draw. A JSON array of font files, each an object with a ``url``
            and an optional ``unicode-range``, as in a font face of a style's
            ``font-faces``. They shape, in order, the text that glyph PBFs can't
            shape, such as Myanmar or Devanagari, or all the text of a style
            without glyph PBFs, and draw the glyphs that come from local fonts:
            those a style's PBFs lack, and CJK with :meth:`local ideographs
            <mln.runtime.Runtime.create_map>`. Without them, the system's fonts
            alone.
        :param system_fonts_enabled: Whether the map draws from the system's fonts
            what the style's fonts and the :meth:`fallback font faces
            <mln.runtime.Runtime.create_map>` don't: fonts that the platform's
            font matcher picks for the font stack's names, or for the character
            and the user's preferred languages. It shapes with them the text that
            glyph PBFs can't shape, and all the text of a style without glyph
            PBFs. Without it, the map does. The first map that uses them waits for
            the matcher to load. In the browser, the browser draws those glyphs in
            the font stack's families, then its sans-serif font, one at a time.
        :param local_ideographs_enabled: Whether CJK ideographs, kana and hangul
            come from local fonts (the :meth:`fallback font faces
            <mln.runtime.Runtime.create_map>`, then the system's) before glyph
            PBFs, rather than from a glyph PBF downloaded for every few
            characters. Without it, they do.
        :param terrain_skirt_length: The terrain's skirts. Without it,
            :attr:`~mln.maps.TerrainSkirtLength.AUTO`.
        :param terrain_drape_memory_limit: The most GPU memory, in bytes, for the
            layers drawn over the terrain. Past it, the terrain farthest from the
            center of the view looks blurrier. Without it, there's no limit.
        :raises ~mln.errors.InvalidArgumentError: when the :meth:`initial extent
            <mln.runtime.Runtime.create_map>` has no area or a scale factor that
            isn't finite and positive, or the :meth:`fallback font faces
            <mln.runtime.Runtime.create_map>` aren't a list of font files.
        :raises ~mln.errors.StateError: when the runtime was released.
        """

    async def __aenter__(self) -> Self:
        """Returns the runtime."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Releases the runtime, as :meth:`release` does, unless it was released
        already. When the block raised, a release that fails disposes of the
        runtime instead, so that the block's exception propagates.
        """

# ---- mln.style ----

"""Read and change the sources, layers, and images of a map's style."""

from dataclasses import dataclass

__all__ = [
    "CanonicalTileId",
]

@dataclass(frozen=True, slots=True)
class CanonicalTileId:
    """A tile's zoom level ``z``, column ``x``, and row ``y``, with row 0 at the
    north.
    """

    z: int
    x: int
    y: int

# ---- mln.style_expression ----

"""Parse and evaluate style expressions without a map."""

import enum
from collections.abc import Sequence
from dataclasses import dataclass
from typing import final

from mln import Json
from mln.maps import LatLng
from mln.registry import Registry
from mln.style import CanonicalTileId

__all__ = [
    "StyleExpression",
    "StyleExpressionCamera",
    "StyleExpressionInfo",
    "StyleExpressionType",
    "StyleExpressionTypeKind",
]

class StyleExpressionTypeKind(enum.IntEnum):
    """The type of a style expression's result, or of the items of an array result."""

    VALUE = 0
    """Any type."""
    NUMBER = 1
    STRING = 2
    BOOLEAN = 3
    COLOR = 4
    OBJECT = 5
    FORMATTED = 6
    IMAGE = 7
    PADDING = 8
    VARIABLE_ANCHOR_OFFSET_COLLECTION = 9
    ARRAY = 10

@dataclass(frozen=True, slots=True)
class StyleExpressionType:
    """The type of a style expression's result."""

    kind: StyleExpressionTypeKind
    item_kind: StyleExpressionTypeKind
    """The type of each item when ``kind`` is
    :attr:`~mln.style_expression.StyleExpressionTypeKind.ARRAY`. It can't be an
    array itself.
    """
    item_count: int
    """The length of an array, or 0 for any length."""

@dataclass(frozen=True, slots=True)
class StyleExpressionCamera:
    """Camera state supplied when evaluating a standalone style expression."""

    zoom: float
    bearing: float
    """Bearing in degrees clockwise from north."""
    pitch: float
    """Pitch in degrees from nadir."""
    roll: float
    """Roll in degrees."""
    field_of_view: float
    """Vertical field of view in degrees."""
    center: LatLng
    """Camera center in WGS84 degrees."""
    center_altitude: float
    """Center altitude in meters above sea level."""
    viewport_width: float
    """Viewport width in logical pixels."""
    viewport_height: float
    """Viewport height in logical pixels."""
    meters_per_pixel: float
    """Ground resolution at the camera center in meters per logical pixel."""
    is_globe: bool
    """True when evaluating in globe projection."""

@dataclass(frozen=True, slots=True)
class StyleExpressionInfo:
    """What a style expression's result depends on."""

    is_feature_constant: bool
    """True when the result doesn't depend on the feature or its state."""
    is_zoom_constant: bool
    """True when the result doesn't depend on the zoom level."""

@final
class StyleExpression:
    """A parsed style expression, which any number of threads may evaluate at once."""

    def __init__(
        self,
        expression: Json,
        *,
        expected_type: StyleExpressionType | None = None,
        registry: Registry | None = None,
    ) -> None:
        """Parses a style
        `expression <https://maplibre.org/maplibre-style-spec/expressions/>`_ to
        evaluate without a map.

        :param expected_type: The type that the result must have.
        :param registry: The registry whose expression functions are available
            while parsing. Without one, parsing has the MapLibre Style Spec's
            built-in functions.
        :raises ~mln.errors.InvalidArgumentError: when ``expression`` isn't a
            valid expression, or its result can't have the expected type.
        """

    def get_info(self) -> StyleExpressionInfo:
        """Reads what a style expression's result depends on."""

    def evaluate(
        self,
        *,
        zoom: float | None = None,
        color_ramp_parameter: float | None = None,
        feature: Json | None = None,
        feature_state: Json | None = None,
        global_state: Json | None = None,
        canonical_tile_id: CanonicalTileId | None = None,
        available_images: Sequence[str] = (),
        camera: StyleExpressionCamera | None = None,
    ) -> Json:
        """Evaluates a style expression, and returns its result as a JSON value.

        A number in the result that isn't finite has no value. An sRGB color is
        ``["rgba", r, g, b, a]``, with red, green, and blue from 0 to 255 and
        alpha from 0 to 1, and a wide-gamut color is ``["to-color",
        "color(display-p3 …)"]``, each exact only to single precision. Formatted
        text is a ``["format", …]`` expression, an image is ``{"name": …,
        "available": …}``, padding is ``[top, right, bottom, left]``, and a
        variable anchor offset is ``[anchor, [x, y], …]``.

        :param color_ramp_parameter: The value of ``heatmap-density``,
            ``line-progress``, and ``elevation``.
        :param feature: The feature to evaluate against, as a GeoJSON feature, if
            any.
        :param feature_state: The feature's state, as a JSON object, if any.
        :param global_state: The values that ``global-state`` reads, as a JSON
            object, if any.
        :param canonical_tile_id: The tile that holds the feature. ``within`` and
            ``distance`` need it to read the feature's geometry.
        :param available_images: The IDs of the images that ``image`` treats as
            available.
        :param camera: Camera state read by custom ``CAMERA`` expression
            functions.
        :raises ~mln.errors.InvalidArgumentError: when the expression fails to
            evaluate, such as when it reads an input that isn't set.
        """
