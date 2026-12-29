"""Renderer application client. Use one client per asyncio event loop."""

from __future__ import annotations

import asyncio
import inspect
import itertools
import json
import socket
import weakref
from contextlib import ExitStack
import struct
from dataclasses import dataclass, field
from enum import IntEnum, IntFlag
from typing import Callable, Generic, Literal, Optional, TypeVar, Union

import _mln

UNSET = object()
K = TypeVar("K")
T = TypeVar("T")


@dataclass
class Variant(Generic[K, T]):
    kind: K
    value: T


@dataclass
class Bulk(Generic[T]):
    value: T
    payload: bytes


@dataclass
class Completion(Generic[T]):
    value: T
    generation: int
    render_update_generation: int


class Error(RuntimeError):
    def __init__(self, status, diagnostic, generation=None, render_update_generation=None):
        super().__init__(diagnostic)
        self.status = Status(status) if status in Status._value2member_map_ else status
        self.generation = generation
        self.render_update_generation = render_update_generation


def _uint(out, value, bits=64):
    if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value < (1 << bits):
        raise ValueError(f"expected u{bits}")
    while value >= 128:
        out.append(128 | (value & 127))
        value >>= 7
    out.append(value)


def _json(value):
    return json.dumps(value, allow_nan=False, separators=(",", ":")).encode()


def _write(out, ty, value, transfers):
    kind, item = next(iter(ty.items())) if isinstance(ty, dict) else (ty, None)
    if kind == "unit":
        return
    if kind == "optional":
        present = value is not (UNSET if item in ("json", "jsonInput") else None)
        out.append(present)
        if present:
            _write(out, item, value, transfers)
    elif kind in ("sequence", "defaultEmpty"):
        _uint(out, len(value))
        for child in value:
            _write(out, item, child, transfers)
    elif kind == "named":
        shape = _types[item]
        if "fields" in shape:
            if not isinstance(value, globals()[item]):
                raise TypeError(f"expected {item}")
            for key, child in shape["fields"]:
                _write(out, child, getattr(value, key), transfers)
        else:
            tag = value if isinstance(value, str) else value.kind
            cases = shape["variants"]
            _uint(out, list(cases).index(tag))
            if cases[tag] is not None:
                _write(out, cases[tag], value.value, transfers)
    elif kind == "jsonInput":
        out.append(0)
        data = _json(value)
        _uint(out, len(data))
        out.extend(data)
    elif kind in ("string", "defaultText", "json", "bytes"):
        data = _json(value) if kind == "json" else value.encode() if kind != "bytes" else value
        _uint(out, len(data))
        out.extend(data)
    elif kind == "transfer":
        if not isinstance(value, globals()[item + "Handle"]):
            raise TypeError(f"expected {item}Handle")
        if any(other.id == value.id for other in transfers):
            raise ValueError("cannot transfer a handle twice")
        _uint(out, value.id)
        transfers.append(value)
    elif kind in ("u32", "platform", "u64", "handle"):
        _uint(out, value, 32 if kind in ("u32", "platform") else 64)
    elif kind in ("i32", "i64"):
        if isinstance(value, bool) or not isinstance(value, int):
            raise ValueError(f"expected {kind}")
        _uint(out, (value << 1) ^ -(value < 0), int(kind[1:]))
    elif kind == "bool":
        if not isinstance(value, bool):
            raise TypeError("expected bool")
        out.append(value)
    elif kind in ("f32", "f64"):
        out.extend(struct.pack("<f" if kind == "f32" else "<d", value))
    else:
        raise TypeError(kind)


class _Reader:
    def __init__(self, client, data, parent=None):
        self.client = client
        self.parent = parent
        self.data = data
        self.pos = 0
        self.received = []

    def take(self, count):
        start = self.pos
        self.pos += count
        if self.pos > len(self.data):
            raise ValueError("truncated reply")
        return self.data[start : self.pos]

    def uint(self, bits=64):
        value = 0
        for shift in range(0, bits, 7):
            if self.pos == len(self.data):
                raise ValueError("truncated varint")
            byte = self.data[self.pos]
            self.pos += 1
            value |= (byte & 127) << shift
            if byte < 128:
                if value >= 1 << bits:
                    break
                return value
        raise ValueError("invalid varint")

    def read(self, ty):
        kind, item = next(iter(ty.items())) if isinstance(ty, dict) else (ty, None)
        if kind == "unit":
            return None
        if kind == "optional":
            return self.read(item) if self.read("bool") else (UNSET if item in ("json", "jsonInput") else None)
        if kind in ("sequence", "defaultEmpty"):
            return [self.read(item) for _ in range(self.uint())]
        if kind == "named":
            shape = _types[item]
            if "fields" in shape:
                return globals()[item](**{k: self.read(t) for k, t in shape["fields"]})
            index = self.uint(32)
            if index >= len(shape["variants"]):
                raise ValueError("unknown variant")
            tag, child = list(shape["variants"].items())[index]
            return tag if child is None else Variant(tag, self.read(child))
        if kind == "owned":
            owner = globals()[item + "Handle"](self.client, self.uint(), parent=self.parent)
            self.received.append(owner)
            return owner
        if kind in ("string", "defaultText", "json", "bytes"):
            data = self.take(self.uint())
            return json.loads(data) if kind == "json" else data.decode() if kind != "bytes" else data
        if kind == "platform":
            raw = self.uint(32)
            try:
                return globals()[item[0].upper() + item[1:]](raw)
            except ValueError:
                return raw
        if kind in ("u32", "u64", "handle"):
            return self.uint(32 if kind == "u32" else 64)
        if kind in ("i32", "i64"):
            value = self.uint(int(kind[1:]))
            return (value >> 1) ^ -(value & 1)
        if kind == "bool":
            value = self.take(1)[0]
            if value > 1:
                raise ValueError("invalid bool")
            return bool(value)
        if kind in ("f32", "f64"):
            return (
                struct.unpack("<f", self.take(4))[0]
                if kind == "f32"
                else struct.unpack("<d", self.take(8))[0]
            )
        raise TypeError(kind)

    def finish(self, ty):
        try:
            result = self.read(ty)
            if self.pos != len(self.data):
                raise ValueError("trailing bytes in reply")
            return result
        except Exception:
            for owner in self.received:
                owner.close()
            raise


@dataclass(frozen=True)
class OffscreenTarget:
    width: int
    height: int


@dataclass(frozen=True, kw_only=True)
class RenderOptions:
    """Wakes run on the client's event loop. A caller driver must service work until release completes."""

    on_frame: Optional[Callable[[], object]] = None
    on_redraw: Optional[Callable[[], object]] = None
    on_driver_work: Optional[Callable[[], object]] = None
    producer_sync_kinds: int = 0
    keep_depth: bool = False


async def _render_wakes(loop, reader, ref):
    with reader:
        while await loop.sock_recv(reader, 4096):
            # Neither the task nor the last result may root a map between wakes.
            owner = ref()
            if owner is None or reader not in owner._wakes:
                return
            try:
                result = owner._wakes[reader]()
                if inspect.isawaitable(result):
                    await result
            except Exception as exc:
                loop.call_exception_handler(dict(message="Renderer wake failed", exception=exc))
            finally:
                owner = result = None


@dataclass(frozen=True)
class RenderInput:
    """OffscreenTarget or an mln_render_target capsule, plus RenderOptions or a native options capsule."""

    target: object
    options: object = None

    def _prepare(self, client, owner, stack, attach):
        def wake(callback):
            if callback is None:
                return None
            reader, writer = socket.socketpair()
            stack.enter_context(writer)
            reader.setblocking(False)
            writer.setblocking(False)
            if owner._wakes is None:
                owner._wakes = weakref.WeakKeyDictionary()
            owner._wakes[reader] = callback
            client._track(_render_wakes(client._loop, reader, weakref.ref(owner)))
            return writer

        target = self.target
        if isinstance(target, OffscreenTarget):
            target = (target.width, target.height)
        options = self.options
        if attach and options is None:
            options = RenderOptions()
        if isinstance(options, RenderOptions):
            options = (
                options.on_driver_work is not None,
                options.producer_sync_kinds,
                options.keep_depth,
                wake(options.on_frame),
                wake(options.on_redraw),
                wake(options.on_driver_work),
            )
        return target, options


def _register(handlers, kind, callback):
    handlers[kind] = callback

    def remove():
        if handlers.get(kind) is callback:
            del handlers[kind]

    return remove


async def _listen(loop, reader, ref):
    while await loop.sock_recv(reader, 4096):
        client = ref()
        if client is None or client._closed:
            return
        client._drain()
        del client


class _Owner:
    def __init__(self, client, handle, ready=None, parent=None):
        if not 0 < handle < (1 << 64):
            raise ValueError("invalid handle")
        self._client = client
        self._parent = parent
        self._id = handle
        self._retiring = 0
        self._handlers = None
        self._wakes = None
        self._guard = weakref.finalize(self, client._finalize, handle)
        self.ready = ready

    @property
    def id(self) -> int:
        if not self._id:
            raise RuntimeError("handle consumed")
        return self._id

    def close(self):
        if self._id:
            self._client._invoke(_mln.dispose, self._id)
            self._consumed()

    def _consumed(self, releasing=False):
        self._guard.detach()
        self._retiring, self._id = self._id, 0
        if not releasing:
            self._retired()

    def _retired(self):
        if self._wakes is not None:
            self._wakes.clear()
        if self._handlers is not None:
            self._client._subscriptions.pop(self._retiring, None)
            self._handlers.clear()
        self._retiring = 0
        self._parent = None

    def _subscribe(self, kind, callback):
        self._client._subscriptions[self.id] = self
        if self._handlers is None:
            self._handlers = {}
        return _register(self._handlers, kind, callback)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    async def __aenter__(self):
        return self

    async def __aexit__(self, *_):
        try:
            if self._id and self._release:
                await getattr(self, self._release)()
        finally:
            self.close()


class _Client:
    _finalize = staticmethod(_mln.finalize)

    def __init__(self):
        if _mln.compatibility_id != _compatibility_id:
            raise RuntimeError("incompatible renderer ABI")
        # A handler may capture its owner. Only the pending release keeps it alive.
        self._subscriptions = weakref.WeakValueDictionary()
        self._handlers = {}
        self._tasks = set()
        self._mailbox = 0
        self._pending = {}
        self._next = itertools.count(1)
        self._closed = False
        self.on_notice = None

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def close(self):
        if self._mailbox:
            if not self._loop.is_closed():
                self._listener.cancel()
            self._reader.close()
            self._mailbox_guard.detach()
            self._invoke(_mln.dispose, self._mailbox)
            self._mailbox = 0
        for task in self._tasks:
            if not task.get_loop().is_closed():
                task.cancel()
        self._tasks.clear()
        self._handlers.clear()
        self.on_notice = None
        for owner in list(self._subscriptions.values()):
            owner._handlers.clear()
        self._subscriptions.clear()
        self._closed = True
        for future, _, _ in self._pending.values():
            future.cancel()
        self._pending.clear()

    @staticmethod
    def _invoke(fn, *args):
        try:
            return fn(*args)
        except _mln.RendererError as error:
            raise Error(*error.args) from error

    def on(self, kind, handler):
        """Handle notices of one kind when the receiver has no more specific handler."""
        return _register(self._handlers, kind, handler)

    def _platform(self, fn, *args):
        if self._closed:
            raise RuntimeError("client closed")
        return self._invoke(fn, *args)

    def apple_frame_pacer(self, view, maximum_frames_per_second: int = 0) -> FramePacerHandle:
        """Borrow an mln_apple_view capsule for an NSView or UIView on the UI thread."""
        return FramePacerHandle(
            self, self._platform(_mln.apple_frame_pacer, view, maximum_frames_per_second)
        )

    def create_gpu_device(self, options=None) -> GpuDeviceHandle:
        """Select the default device or borrow an mln_gpu_device_options capsule."""
        return GpuDeviceHandle(self, self._platform(_mln.create_gpu_device, options))

    def wrap_gpu_device(self, descriptor) -> GpuDeviceHandle:
        """Borrow an mln_gpu_device_descriptor capsule."""
        return GpuDeviceHandle(self, self._platform(_mln.wrap_gpu_device, descriptor))

    def import_gpu_image(self, frame) -> GpuImageHandle:
        """Borrow an mln_gpu_image_frame capsule. Keep the image alive through release."""
        return GpuImageHandle(self, self._platform(_mln.import_gpu_image, frame))

    def native_context(self, device: GpuDeviceHandle, output) -> None:
        """Fill an mln_gpu_device_native_context capsule borrowed for the device lifetime."""
        self._platform(_mln.native_context, device.id, output)

    def with_texture(self, owner: GpuTextureHandle | AcquiredFrameHandle, kind: int, output, visit):
        """Fill a native texture descriptor for the duration of a synchronous visit."""
        if not isinstance(owner, (AcquiredFrameHandle, GpuTextureHandle)):
            raise TypeError("expected a frame or GPU texture")
        if inspect.iscoroutinefunction(visit):
            raise TypeError("a texture visit must be synchronous")
        return self._platform(
            _mln.with_texture, owner.id, isinstance(owner, AcquiredFrameHandle), kind, output, visit
        )

    def release_frame(self, frame: AcquiredFrameHandle, completion) -> None:
        """Hand a consumer's native mln_gpu_sync capsule to the producer."""
        self._platform(_mln.release_frame, frame.id, completion)
        frame._consumed()

    def load_entry(self, builder: RegistryBuilderHandle, module) -> None:
        """Register a native plugin from an mln_plugin_entry_point_module capsule."""
        self._platform(_mln.load_entry, builder.id, module)

    def _call(self, opcode, owner, value=None, payload=b"", graphics=None, *, discard=False, parent=None):
        if self._closed:
            raise RuntimeError("client closed")
        method = _methods[opcode]
        data, transfers = bytearray(), []
        _write(data, method["input"], value, transfers)
        if isinstance(owner, _Owner):
            handle = (owner._retiring if method["detached"] else 0) or owner.id
        else:
            handle = owner or 0
        if method["jsonPayload"] and not isinstance(payload, bytes):
            payload = _json(payload)
        args = opcode, handle, bytes(data), payload
        if method["execution"] == "sync":
            try:
                message = self._invoke(_mln.sync, *args)
            except Error:
                if method["consumes"] == "onDecode":
                    owner.close()
                raise
            if method["consumes"]:
                owner._consumed()
            return _Reader(self, message, parent).finish(method["output"])

        if discard:
            if method["execution"] != "command":
                raise TypeError("only commands can discard completion")
            self._invoke(_mln.submit, *args, (0, 0, False), None)
            return None

        loop = asyncio.get_running_loop()
        if not self._mailbox:
            self._loop = loop
            reader, writer = socket.socketpair()
            with writer:
                writer.setblocking(False)
                reader.setblocking(False)
                self._mailbox = self._invoke(_mln.mailbox, writer)
            self._reader = reader
            self._mailbox_guard = weakref.finalize(self, self._finalize, self._mailbox)
            self._listener = loop.create_task(_listen(loop, reader, weakref.ref(self)))
        if loop is not self._loop:
            raise RuntimeError("client belongs to another event loop")
        correlation = next(self._next)
        try:
            with ExitStack() as stack:
                descriptors = None
                if graphics is not None:
                    descriptors = graphics._prepare(
                        self, owner, stack, method["parameters"]["platform"] == "renderAttach"
                    )
                created = self._invoke(
                    _mln.submit, *args, (self._mailbox, correlation, bool(method["immediate"])), descriptors
                )
        except Error:
            for moved in transfers:
                moved.close()
            raise
        for moved in transfers:
            moved._consumed()
        retiring = owner if method["consumes"] == "releaseOnAcceptance" else None
        if retiring:
            retiring._consumed(releasing=True)
        future = loop.create_future()
        self._pending[correlation] = future, method, retiring

        def cancel(done):
            # A cancelled release wait still needs the actual teardown barrier.
            if not retiring and done.cancelled() and correlation in self._pending:
                self.cancel(correlation)

        future.add_done_callback(cancel)
        if method["immediate"]:
            return globals()[method["immediate"] + "Handle"](self, created, future, parent)
        return future

    def _track(self, awaitable):
        # The event loop holds tasks weakly, including handlers that own a request.
        task = asyncio.ensure_future(awaitable)
        self._tasks.add(task)
        task.add_done_callback(self._tasks.discard)
        return task

    def _notice_failed(self, reader, error=None):
        for owner in reader.received:
            owner.close()
        if error is not None and not isinstance(error, asyncio.CancelledError):
            self._loop.call_exception_handler({"message": "renderer notice failed", "exception": error})

    def _notice(self, reader, notice, payload):
        if self._closed:
            self._notice_failed(reader)
            return
        handler = None
        if notice.kind in _routes:
            receiver = notice.value
            for key in _routes[notice.kind]:
                receiver = getattr(receiver, key)
            owner = self._subscriptions.get(receiver)
            if owner is not None:
                handler = owner._handlers.get(notice.kind)
        handler = handler or self._handlers.get(notice.kind)
        if not handler and not self.on_notice:
            self._notice_failed(reader)
            return
        try:
            result = handler(notice.value, payload) if handler else self.on_notice(notice, payload)
            if inspect.isawaitable(result):

                def finished(task):
                    error = asyncio.CancelledError() if task.cancelled() else task.exception()
                    if error is not None:
                        self._notice_failed(reader, error)

                self._track(result).add_done_callback(finished)
        except (Exception, asyncio.CancelledError) as error:
            self._notice_failed(reader, error)

    def _drain(self):
        message, bulk = self._invoke(_mln.drain, self._mailbox)
        envelopes = _Reader(self, message).finish({"sequence": {"named": "Envelope"}})
        offset = 0
        for env in envelopes:
            end = offset + env.payload_size
            payload = bulk[offset:end]
            offset = end
            reader = _Reader(self, env.message)
            if not env.correlation:
                notice = reader.finish({"named": "Notice"})
                self._loop.call_soon(self._notice, reader, notice, payload)
                continue
            future, method, retiring = self._pending.pop(env.correlation)
            if retiring:
                self._loop.call_soon(retiring._retired)
            if env.opcode != method["opcode"]:
                raise ValueError("unexpected operation")
            if env.status:
                if not future.cancelled():
                    future.set_exception(
                        Error(env.status, env.diagnostic, env.generation, env.render_update_generation)
                    )
                continue
            try:
                value = reader.finish(method["output"])
                if future.cancelled():
                    for owner in reader.received:
                        owner.close()
                else:
                    if method["result"] == "bulk" or (
                        method["result"] == "optionalBulk" and value is not None
                    ):
                        value = Bulk(value, payload)
                    elif method["result"] in ("completion", "ready"):
                        value = Completion(value, env.generation, env.render_update_generation)
                    future.set_result(value)
            except Exception as error:
                if not future.cancelled():
                    future.set_exception(error)
