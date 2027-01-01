const std = @import("std");
const mln = @import("mln.zig");

test "platform adapters and discardable commands compile" {
    std.testing.refAllDecls(mln);
    std.testing.refAllDecls(mln.Client);
    inline for (comptime std.meta.declarations(mln)) |decl| {
        const T = @field(mln, decl);
        if (@TypeOf(T) == type and T != mln.c and @hasDecl(T, "Discarding")) std.testing.refAllDecls(T.Discarding);
    }
}

test "an expression borrows each result until the next evaluation" {
    var client = try mln.Client.init(null);
    defer client.deinit();
    const json = "[\"step\", [\"zoom\"], \"low\", 1, \"high\"]";
    var expression = try client.createExpression(.{ .json = .{ .text = json } });
    defer expression.deinit();
    const info = try expression.info();
    try std.testing.expect(!info.is_zoom_constant);
    try std.testing.expectEqualStrings("\"low\"", try expression.evaluate(.{ .zoom = 0 }));
    try std.testing.expectEqualStrings("\"high\"", try expression.evaluate(.{ .zoom = 2 }));
    try std.testing.expectError(error.InvalidArgument, client.createExpression(.{ .json = .{ .text = "{" } }));
    // ["+", 20, 22] in mln_wire::json format.
    var wire_expr = try client.createExpression(.{
        .json = .{ .wire = .{ .data = "\x06\x03\x05\x01+\x02\x14\x02\x16" } },
    });
    defer wire_expr.deinit();
    try std.testing.expectEqualStrings("42.0", try wire_expr.evaluate(.{}));
}

fn notify(context: ?*anyopaque) callconv(.c) void {
    const event: *std.Io.Event = @ptrCast(@alignCast(context.?));
    event.set(std.testing.io);
}

fn receive(client: *mln.Client, event: *std.Io.Event, ticket: anytype) !mln.Message {
    while (true) {
        try event.wait(std.testing.io);
        event.reset();
        var batch = try client.drain();
        defer batch.deinit();
        if (try batch.next()) |message| {
            try std.testing.expectEqual(ticket.correlation, message.envelope.correlation);
            try std.testing.expect(try batch.next() == null);
            return message;
        }
    }
}

test "map readiness, a query, bulk style data and orderly release" {
    var event: std.Io.Event = .unset;
    var client = try mln.Client.init(&.{ .callback = notify, .user_data = &event });
    defer client.deinit();
    var runtime = try client.createRuntime(.{});
    defer runtime.deinit();
    var map = try runtime.createMap(.{ .initial_extent = .{ .width = 128, .height = 128, .scale_factor = 1 }, .map_mode = .continuous });
    defer map.deinit();
    _ = try map.ready.result(try receive(&client, &event, map.ready));
    _ = try map.mapSnapshot();
    var projected = try map.pixelsForLatLngs(.{
        .view = try map.mapView(),
        .coordinates = &.{.{ .latitude = 0, .longitude = 0 }},
    });
    const center = (try projected.next()).?.point;
    try std.testing.expectApproxEqAbs(64.0, center.x, 0.001);
    try std.testing.expectApproxEqAbs(64.0, center.y, 0.001);
    const query = try map.camera();
    const state = try query.result(try receive(&client, &event, query));
    try std.testing.expectEqual(0, state.camera.zoom);
    const cancelled = try map.camera();
    try client.cancel(cancelled.correlation);
    // A published reply wins the race with cancellation.
    _ = cancelled.result(try receive(&client, &event, cancelled)) catch |err| {
        if (err != error.Cancelled) return err;
    };
    const style = try map.setStyleJson("{\"version\":8,\"sources\":{},\"layers\":[]}");
    _ = try style.result(try receive(&client, &event, style));
    const layers = try map.styleLayers();
    try std.testing.expectEqual(0, (try layers.result(try receive(&client, &event, layers))).len);
    const pixels = "\xff\x00\x00\xff";
    const image = try map.setStyleImage(.{
        .frame = .{ .id = "dot", .width = 1, .height = 1, .stride = 4 },
        .options = .{ .sdf = false, .keep_unused = true },
    }, pixels);
    _ = try image.result(try receive(&client, &event, image));
    const read = try map.styleImage("dot");
    const reply = try receive(&client, &event, read);
    const info = (try read.result(reply)).?;
    try std.testing.expectEqual(1, info.value.width);
    try std.testing.expectEqualSlices(u8, pixels, info.payload);

    const provider = try runtime.setResourceProvider(.{ .routes = &.{.{ .kinds = &.{.style}, .url_prefix = "host://" }} });
    _ = try provider.result(try receive(&client, &event, provider));
    const url = "host://style.json";
    const load = try map.setStyleUrl(url);
    var answered = false;
    var applied = false;
    while (!answered or !applied) {
        try event.wait(std.testing.io);
        event.reset();
        var batch = try client.drain();
        defer batch.deinit();
        while (try batch.next()) |message| {
            if (message.envelope.correlation != 0) {
                _ = try load.result(message);
                applied = true;
                continue;
            }
            const notice = try message.notice();
            try std.testing.expect(notice == .resource_request);
            const task = notice.resource_request;
            var request = task.request;
            defer request.deinit();
            try std.testing.expectEqualStrings(url, task.input.url);
            var answer = mln.Input.ResourceAnswer{
                .outcome = .{ .data = {} },
                .must_revalidate = false,
                .etag = "\xff",
                .no_store = true,
            };
            try std.testing.expectError(error.InvalidUtf8, request.answerResource(answer, ""));
            answer.etag = "";
            try request.answerResource(answer, "{\"version\":8,\"sources\":{},\"layers\":[]}");
            try std.testing.expectError(error.Consumed, request.resourceCancelled());
            answered = true;
        }
    }
    var device = try client.createGpuDevice(null);
    defer device.deinit();
    const caps = try device.gpuDeviceCapabilities();
    try std.testing.expect(caps.target_kinds != 0);
    const target = mln.offscreen(128, 128);
    var rendered: std.Io.Event = .unset;
    const options = mln.c.mln_render_attach_options{
        .size = @sizeOf(mln.c.mln_render_attach_options),
        .driver = mln.c.MLN_RENDER_DRIVER_CORE_WORKER,
        .frame_wake = .{ .callback = notify, .user_data = &rendered },
    };
    const attach = try map.attachTarget(device.id, &.{ .target = &target, .options = &options });
    _ = try attach.result(try receive(&client, &event, attach));
    try map.discarding().setStyleJson("{\"version\":8,\"sources\":{},\"layers\":[]}");
    try map.demandFrame(.{ .mode = .force, .token = 17 });
    try rendered.wait(std.testing.io);
    var frames = try map.drainFrameResults();
    const frame = (try frames.next()).?;
    try std.testing.expectEqual(17, frame.token);
    try std.testing.expect(frame.disposition == .rendered);
    const release = try map.release();
    try std.testing.expectError(error.Consumed, map.mapSnapshot());
    _ = try release.result(try receive(&client, &event, release));
    const done = try runtime.release();
    _ = try done.result(try receive(&client, &event, done));
}
