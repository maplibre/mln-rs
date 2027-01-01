import asyncio
import gc
import unittest
import weakref

import mln


class ClientTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.client = mln.Client()
        self.addCleanup(self.client.close)

    def test_malformed_wire(self):
        for kind, data in (
            ("bool", b"\x81\x00"),
            ("bool", b"\x02"),
            ("u32", b"\x80\x80\x80\x80\x10"),
            ("u64", b"\x80"),
        ):
            with self.subTest(kind=kind, data=data), self.assertRaises(ValueError):
                mln._Reader(self.client, data).finish(kind)
        self.assertEqual(mln._Reader(self.client, b"\x7f").finish({"platform": "renderBackend"}), 127)
        for kind in ("i32", "i64", "u32", "u64", {"handle": "Registry"}):
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                mln._write(bytearray(), kind, True, [])

    async def test_client_keeps_suspended_handlers_alive_until_close(self):
        loop = asyncio.get_running_loop()
        started = loop.create_future()
        cancelled = asyncio.Event()

        async def handle(event, payload):
            started.set_result(weakref.ref(asyncio.current_task()))
            try:
                await loop.create_future()
            except asyncio.CancelledError:
                cancelled.set()
                raise

        self.client.on("overflow", handle)
        self.client._notice(mln._Reader(self.client, b""), mln.Variant("overflow", None), b"")
        task = await started
        gc.collect()
        self.assertIsNotNone(task())
        self.client.close()
        await cancelled.wait()

    def test_abandoned_owner_is_retired(self):
        expression = self.client.create_expression(42)
        handle = expression.id
        del expression
        gc.collect()
        with self.assertRaises(mln.Error):
            self.client._call(
                next(m["opcode"] for m in mln._methods.values() if m["name"] == "expressionInfo"), handle
            )

    def test_client_does_not_keep_a_subscribed_owner_alive(self):
        runtime = self.client.create_runtime()
        owner = weakref.ref(runtime)
        runtime.on("resourceRequest", lambda event, payload, runtime=runtime: runtime.id)
        del runtime
        gc.collect()
        self.assertIsNone(owner())

    async def test_map_keeps_its_resource_provider_until_release(self):
        runtime = self.client.create_runtime()
        parent = weakref.ref(runtime)

        def answer(event, _):
            event.request.answer_resource(
                mln.ResourceAnswer(outcome="data", must_revalidate=False, no_store=True, etag=""),
                b'{"version":8,"sources":{},"layers":[]}',
            )

        runtime.on("resourceRequest", answer)
        route = mln.ResourceRoute(url_prefix="host://")
        await runtime.set_resource_provider(mln.ResourceProvider(routes=[route]))
        extent = mln.LogicalExtent(width=64, height=64, scale_factor=1)
        view = runtime.create_map(mln.CreateMap(initial_extent=extent, map_mode="continuous"))
        await view.ready
        del runtime
        gc.collect()
        await view.set_style_url("host://style.json")
        released = view.release()
        gc.collect()
        self.assertIsNotNone(parent())
        await released
        gc.collect()
        self.assertIsNone(parent())

    async def test_owner_receives_transition_end_during_release(self):
        async with self.client.create_runtime() as runtime:
            view = runtime.create_map(
                mln.CreateMap(
                    initial_extent=mln.LogicalExtent(width=128, height=128, scale_factor=1),
                    map_mode="continuous",
                )
            )
            await view.ready
            seen = []
            view.on("transitionEnd", lambda event, _: seen.append(event.token))
            moved = view.update_camera(
                mln.CameraUpdate(
                    mode="jump", camera=mln.CameraOptions(zoom=3), animation=mln.Animation(), end_token=74
                )
            )
            released = view.release()
            with self.assertRaises(RuntimeError):
                view.map_snapshot()
            # The runtime can report no target. The binding must still forward the wake.
            with self.assertRaises(mln.Error):
                view.service_driver_work()
            del view
            gc.collect()
            await moved
            await released
            self.assertEqual(seen, [74])

    async def test_offscreen_frame(self):
        async with self.client.create_runtime() as runtime:
            extent = mln.LogicalExtent(width=64, height=64, scale_factor=1)
            async with runtime.create_map(
                mln.CreateMap(initial_extent=extent, map_mode="continuous")
            ) as view:
                await view.ready
                view.discarding().set_style_json(
                    {"version": 8, "sources": {}, "layers": [{"id": "sky", "type": "background"}]}
                )
                wake = asyncio.Event()
                options = mln.RenderOptions(on_frame=wake.set)
                await view.attach_target(0, mln.RenderInput(mln.OffscreenTarget(64, 64), options))
                view.demand_frame(mln.FrameDemand(mode="force", token=17))
                await wake.wait()
                frames = view.drain_frame_results()
                self.assertIn((17, "rendered"), [(frame.token, frame.disposition) for frame in frames])
                await view.detach_target()

    def test_expression(self):
        with self.client.create_expression(["step", ["zoom"], "low", 1, "high"]) as expr:
            self.assertFalse(expr.info().is_zoom_constant)
            low = expr.evaluate(mln.ExpressionInputs(zoom=0))
            high = expr.evaluate(mln.ExpressionInputs(zoom=2))
        self.assertEqual((low, high), ("low", "high"))
        with self.assertRaises(RuntimeError):
            expr.info()

    def test_nested_arguments(self):
        expected = mln.ExpressionType(kind="string", array=False, count=0)
        with self.assertRaises(mln.Error):
            self.client.create_expression(42, expected=expected)
        with self.client.create_expression("42", expected=expected) as expr:
            self.assertEqual(expr.evaluate(), "42")
            with self.assertRaises(mln.Error):
                expr.evaluate(
                    mln.ExpressionInputs(canonical_tile_id=mln.WireCanonicalTileId(z=1, x=9, y=1))
                )
        with self.assertRaises(mln.Error):
            self.client.create_expression(1, registry=99999)

    def test_device(self):
        with self.client.create_gpu_device() as device:
            self.assertTrue(device.gpu_device_capabilities().target_kinds)
        with self.assertRaises(TypeError):
            self.client.wrap_gpu_device(123)

    def test_camera(self):
        camera = mln.ExpressionCamera(
            zoom=1,
            bearing=-15,
            pitch=45,
            roll=0,
            field_of_view=45,
            center=mln.WireLatLng(latitude=0, longitude=0),
            center_altitude=0,
            viewport_width=800,
            viewport_height=600,
            meters_per_pixel=1,
            is_globe=False,
        )
        with self.client.create_expression(["+", ["pitch"], ["bearing"]]) as expr:
            self.assertEqual(expr.evaluate(mln.ExpressionInputs(camera=camera)), 30)
            camera.center.latitude = float("nan")
            with self.assertRaises(mln.Error):
                expr.evaluate(mln.ExpressionInputs(camera=camera))

    async def test_map(self):
        async with self.client.create_runtime() as runtime:
            extent = mln.LogicalExtent(width=128, height=128, scale_factor=1)
            options = mln.CreateMap(
                initial_extent=extent, map_mode="continuous", event_mask=mln.EventMask.ALL_MAP_EVENTS
            )
            async with runtime.create_map(options) as view:
                ready = await view.ready
                self.assertIsInstance(view.map_snapshot(), mln.MapSnapshot)
                query = view.camera()
                query.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await query
                self.assertEqual((await view.camera()).camera.zoom, 0)
                loaded = asyncio.Event()
                requests = []

                async def answer(event, payload):
                    request = event.request
                    requests.append(request)
                    request.answer_resource(
                        mln.ResourceAnswer(outcome="data", must_revalidate=False, no_store=True, etag=""),
                        b'{"version":8,"sources":{},"layers":[]}',
                    )

                def events(event, payload):
                    if any(e.source == view.id and e.payload == "mapStyleLoaded" for e in event.events):
                        loaded.set()

                runtime.on("resourceRequest", answer)
                runtime.on("runtimeEvents", events)
                await runtime.set_runtime_events(True)
                route = mln.ResourceRoute(kinds=["style"], url_prefix="host://")
                await runtime.set_resource_provider(mln.ResourceProvider(routes=[route]))
                applied = await view.set_style_url("host://style.json")
                self.assertGreaterEqual(applied.generation, ready.generation)
                await loaded.wait()
                self.assertEqual((await view.loaded_style_json())["version"], 8)
                with self.assertRaises(RuntimeError):
                    requests[0].resource_cancelled()
                self.assertIsNone(await view.style_image("missing"))
                frame = mln.ImageFrame(id="dot", width=1, height=1, stride=4)
                image = mln.SetStyleImage(
                    frame=frame, options=mln.ImageOptions(sdf=False, keep_unused=True)
                )
                await view.set_style_image(image, b"\xff\0\0\xff")
                result = await view.style_image("dot")
                self.assertEqual(result.value.width, 1)
                self.assertEqual(result.payload, b"\xff\0\0\xff")
                with self.assertRaises(mln.Error) as failure:
                    await view.set_style_json(b"{")
                self.assertIsInstance(failure.exception.status, mln.Status)
                self.assertIsNotNone(failure.exception.generation)
            with self.assertRaises(RuntimeError):
                view.map_snapshot()


if __name__ == "__main__":
    unittest.main()
