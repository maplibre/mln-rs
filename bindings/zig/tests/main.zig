//! The binding's tests: what it adds to the C API, which the C ABI suite
//! covers. Its generated conversions, errors and diagnostics, and its
//! handwritten user data, completions and delivery queues.

const std = @import("std");
const testing = std.testing;

const c = @import("c");
const mln = @import("maplibre_native");

/// References every public declaration of `T` and its containers, so that
/// every generated function compiles.
fn referenceAll(comptime T: type) void {
    inline for (comptime std.meta.declarations(T)) |name| {
        const value = @field(T, name);
        if (@TypeOf(value) == type) {
            switch (@typeInfo(value)) {
                .@"struct", .@"union", .@"enum" => referenceAll(value),
                else => {},
            }
        } else {
            _ = &value;
        }
    }
}

test "every declaration of the binding compiles" {
    referenceAll(mln);
}

test "the library has the headers' epoch" {
    try mln.checkVersion();
}

test "a style expression parses, reports what it reads and evaluates" {
    var diagnostic: mln.Diagnostic = .{};
    const expression = try mln.StyleExpression.create("[\"*\", [\"zoom\"], 2]", .{}, &diagnostic);
    defer expression.deinit();
    const info = expression.getInfo();
    try testing.expect(info.is_feature_constant);
    try testing.expect(!info.is_zoom_constant);

    const json = try expression.evaluate(testing.allocator, .{ .zoom = 3 }, &diagnostic);
    defer testing.allocator.free(json);
    try testing.expectEqualStrings("6.0", json);
}

test "a failing call returns its error and the library's message" {
    var diagnostic: mln.Diagnostic = .{};
    try testing.expectError(error.InvalidArgument, mln.StyleExpression.create("[\"no-such-operator\"]", .{}, &diagnostic));
    try testing.expect(std.mem.indexOf(u8, diagnostic.message(), "no-such-operator") != null);
    try testing.expectError(error.InvalidArgument, mln.StyleExpression.create("{", .{}, null));

    const expression = try mln.StyleExpression.create("[\"zoom\"]", .{}, null);
    defer expression.deinit();
    // An input that `inputs` leaves unset has no bit.
    try testing.expectError(error.InvalidArgument, expression.evaluate(testing.allocator, .{}, &diagnostic));
    try testing.expect(diagnostic.message().len > 0);
}

test "an options field sets its bit only when it holds a value" {
    const number: mln.StyleExpressionType = .{ .kind = .number, .item_kind = .value, .item_count = 0 };
    try testing.expectError(error.InvalidArgument, mln.StyleExpression.create("\"text\"", .{ .expected_type = number }, null));
    const expression = try mln.StyleExpression.create("\"text\"", .{ .expected_type = null }, null);
    expression.deinit();
}

test "an options list sets its bit only when it holds a list" {
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    try testing.expectEqual(@as(u32, 0), (try (mln.GestureAxisOptions{}).toC(arena)).fields);
    const notches = [_]mln.GestureNotch{.{ .spacing = 90, .offset = 0, .kind = 3 }};
    const raw = try (mln.GestureAxisOptions{ .notches = &notches }).toC(arena);
    try testing.expectEqual(@as(u32, c.MLN_GESTURE_AXIS_OPTION_NOTCHES), raw.fields);
    try testing.expectEqual(@as(usize, 1), raw.notch_count);
    try testing.expectEqual(@as(u32, 3), raw.notches[0].kind);
}

test "a fixed list of unions converts each item, and fails on a kind it doesn't know" {
    var raw = std.mem.zeroes(c.mln_gesture_result);
    raw.event_count = 2;
    raw.events[0].kind = c.MLN_GESTURE_EVENT_KIND_TAP;
    raw.events[0].data.tap = .{ .id = 3, .position = .{ .x = 1, .y = 2 } };
    raw.events[1].kind = c.MLN_GESTURE_EVENT_KIND_NOTCH;
    raw.events[1].data.notch = .{ .axis = c.MLN_GESTURE_AXIS_BEARING, .kind = 7, .value = 90 };
    const result = try mln.GestureResult.fromC(raw);
    const events = result.events.slice();
    try testing.expectEqual(@as(usize, 2), events.len);
    try testing.expectEqual(@as(u32, 3), events[0].tap.id);
    try testing.expectEqual(mln.GestureAxis.bearing, events[1].notch.axis);
    const back = result.toC();
    try testing.expectEqual(raw.event_count, back.event_count);
    try testing.expectEqual(raw.events[1].kind, back.events[1].kind);
    raw.events[1].kind = 99;
    try testing.expectError(error.Failed, mln.GestureResult.fromC(raw));
}

test "a union's variant that Zig reserves the name of converts to its C payload" {
    const response: mln.PluginTileResponse = .{ .@"error" = .{ .message = "offline", .retrying = true } };
    const raw = response.toC();
    try testing.expectEqual(@as(u32, c.MLN_PLUGIN_TILE_RESPONSE_KIND_ERROR), raw.kind);
    const message = raw.data.@"error".message;
    try testing.expectEqualStrings("offline", @as([*]const u8, @ptrCast(message.data.?))[0..message.size]);
    try testing.expect(raw.data.@"error".retrying);
}

test "inputs pass their text, JSON and lists" {
    const image = try mln.StyleExpression.create("[\"image\", \"marker\"]", .{}, null);
    defer image.deinit();
    const missing = try image.evaluate(testing.allocator, .{}, null);
    defer testing.allocator.free(missing);
    try testing.expect(std.mem.indexOf(u8, missing, "\"available\":false") != null);
    const available = try image.evaluate(testing.allocator, .{ .available_images = &.{ "pin", "marker" } }, null);
    defer testing.allocator.free(available);
    try testing.expect(std.mem.indexOf(u8, available, "\"available\":true") != null);

    const get = try mln.StyleExpression.create("[\"get\", \"name\"]", .{}, null);
    defer get.deinit();
    const feature =
        \\{"type": "Feature", "properties": {"name": "Zürich"}, "geometry": null}
    ;
    const name = try get.evaluate(testing.allocator, .{ .feature = feature }, null);
    defer testing.allocator.free(name);
    try testing.expectEqualStrings("\"Zürich\"", name);
}

test "returned text longer than the first buffer arrives whole" {
    const long: [1000]u8 = @splat('a');
    const quoted = try std.fmt.allocPrint(testing.allocator, "\"{s}\"", .{&long});
    defer testing.allocator.free(quoted);
    const expression = try mln.StyleExpression.create(quoted, .{}, null);
    defer expression.deinit();
    const json = try expression.evaluate(testing.allocator, .{}, null);
    defer testing.allocator.free(json);
    try testing.expectEqualStrings(quoted, json);
}

/// Evaluates `expression`, with `registry`'s functions, into `expected`.
fn expectEvaluates(registry: mln.Registry, expression: []const u8, expected: []const u8) !void {
    const parsed = try mln.StyleExpression.create(expression, .{ .registry = registry }, null);
    defer parsed.deinit();
    const json = try parsed.evaluate(testing.allocator, .{}, null);
    defer testing.allocator.free(json);
    try testing.expectEqualStrings(expected, json);
}

test "a plugin library loads with its configuration, by its default or named entry" {
    // The plugin-c crate's dynamic_test_plugin example, whose path
    // `mise run zig:test` passes.
    const path = testing.environ.getAlloc(testing.allocator, "MLN_DYNAMIC_TEST_PLUGIN") catch |err| {
        std.debug.print("MLN_DYNAMIC_TEST_PLUGIN names no dynamic_test_plugin library: run the tests with `mise run zig:test`\n", .{});
        return err;
    };
    defer testing.allocator.free(path);

    const cases = [_]struct { symbol: ?[]const u8, config: []const u8, tag: []const u8 }{
        .{ .symbol = null, .config = "{\"tag\": \"zig-ok\"}", .tag = "\"zig-ok\"" },
        .{ .symbol = "mln_plugin_entry", .config = "", .tag = "\"default\"" },
    };
    for (cases) |case| {
        const builder: mln.RegistryBuilder = .create();
        defer builder.deinit();
        try builder.registerBuiltins(null);
        try builder.loadPlugin(.{ .library_path = .{ .path = path, .symbol = case.symbol, .config = case.config } }, null);
        const registry = try builder.build(null);
        defer registry.deinit();
        try expectEvaluates(registry, "[\"test.double\", 21]", "42.0");
        try expectEvaluates(registry, "[\"test.config-tag\"]", case.tag);
    }

    const builder: mln.RegistryBuilder = .create();
    defer builder.deinit();
    var diagnostic: mln.Diagnostic = .{};
    try testing.expectError(error.NotFound, builder.loadPlugin(.{ .library_path = .{
        .path = path,
        .symbol = "no_such_entry",
        .config = "",
    } }, &diagnostic));
    try testing.expect(std.mem.indexOf(u8, diagnostic.message(), "no_such_entry") != null);
}

test "flags hold a bit for each value from the offset" {
    try testing.expectEqual(@as(u32, 0b0110), @as(u32, @bitCast(mln.LogSeverities.default)));
    try testing.expectEqual(@as(u32, 0b1110), @as(u32, @bitCast(mln.LogSeverities.all)));
    // `none`, below the offset, has no bit; `io_surface` takes the first.
    try testing.expectEqual(@as(u32, 0b11), @as(u32, @bitCast(mln.GpuExportKinds{ .io_surface = true, .dma_buf = true })));
}

test "a render target becomes its C kind and payload, with its lists" {
    var arena: std.heap.ArenaAllocator = .init(testing.allocator);
    defer arena.deinit();
    const size: mln.LogicalSize = .{ .width = 256, .height = 128 };

    const offscreen = try (mln.RenderTarget{ .offscreen = .{ .logical_size = size } }).toC(arena.allocator());
    try testing.expectEqual(@as(u32, @backingInt(mln.RenderTarget.Kind.offscreen)), offscreen.kind);
    try testing.expectEqual(@as(u32, 128), offscreen.data.offscreen.logical_size.height);

    const textures = [_]mln.VulkanBorrowedTexture{
        .{ .image = @fromBackingInt(1), .image_view = @fromBackingInt(2) },
        .{ .image = @fromBackingInt(3), .image_view = @fromBackingInt(4) },
    };
    const target: mln.RenderTarget = .{ .vulkan_borrowed_textures = .{
        .logical_size = size,
        .physical_width = 512,
        .physical_height = 256,
        .textures = &textures,
        .format = 37,
        .final_layout = 2,
        .owner = .external,
        .depth_textures = &.{},
        .depth_format = 0,
        .depth_final_layout = 0,
    } };
    const raw = try target.toC(arena.allocator());
    try testing.expectEqual(@as(u32, 13), raw.kind);
    const vulkan = raw.data.vulkan_borrowed_textures;
    try testing.expectEqual(@as(usize, 2), vulkan.texture_count);
    try testing.expectEqual(@as(u64, 4), vulkan.textures[1].image_view);
    try testing.expectEqual(@as(usize, 0), vulkan.depth_texture_count);
    try testing.expectEqual(@as(u32, @backingInt(mln.VulkanImageOwner.external)), vulkan.owner);

    const formats = [_]mln.DmaBufFormat{.{ .fourcc = 0x34324241, .modifier = 0 }};
    const ring = try (mln.RenderTarget{ .exported_ring = .{
        .logical_size = size,
        .texture_count = mln.texture_ring_max_depth,
        .export_kinds = .{ .dma_buf = true },
        .dma_buf_formats = &formats,
        .android_hardware_buffer_usage = 0,
    } }).toC(arena.allocator());
    try testing.expectEqual(@as(u32, 8), ring.data.exported_ring.texture_count);
    try testing.expectEqual(@as(u32, 0b10), ring.data.exported_ring.export_kinds);
    try testing.expectEqual(@as(u32, 0x34324241), ring.data.exported_ring.dma_buf_formats[0].fourcc);
}

/// A host's loop: a delivery queue whose wake sets an event, which the loop
/// waits for before it dispatches the queue.
const Loop = struct {
    event: std.Io.Event = .unset,
    queue: mln.DeliveryQueue = undefined,
    wakes: std.atomic.Value(u32) = .init(0),

    fn start(self: *Loop) !void {
        self.queue = try mln.DeliveryQueue.create(.init(self, wake, null), null);
    }

    fn wake(self: *Loop) void {
        _ = self.wakes.fetchAdd(1, .monotonic);
        self.event.set(testing.io);
    }
};

/// What a completion saw.
const Outcome = struct {
    completions: u32 = 0,
    status: ?mln.Error = null,
    thread: ?std.Thread.Id = null,
    deinits: u32 = 0,

    fn complete(self: *Outcome, result: mln.Completion(void).Result) void {
        self.completions += 1;
        self.thread = std.Thread.getCurrentId();
        result.value catch |err| {
            self.status = err;
        };
    }

    fn deinit(self: *Outcome) void {
        self.deinits += 1;
    }

    fn completion(self: *Outcome, queue: ?mln.DeliveryQueue) mln.Completion(void) {
        var value = mln.Completion(void).init(self, complete, deinit);
        value.queue = queue;
        return value;
    }
};

fn runUntilReleased(loop: *Loop, outcome: *const Outcome) !void {
    var finished = false;
    while (!finished) {
        try loop.event.wait(testing.io);
        loop.event.reset();
        try loop.queue.dispatch(null);
        finished = outcome.deinits > 0;
    }
}

test "a completion runs in its queue's dispatch, then its deinit" {
    var loop: Loop = .{};
    try loop.start();
    defer loop.queue.deinit();
    var tmp = testing.tmpDir(.{});
    defer tmp.cleanup();
    const cache_path = try std.fs.path.join(testing.allocator, &.{ ".zig-cache", "tmp", &tmp.sub_path, "cache.db" });
    defer testing.allocator.free(cache_path);

    var diagnostic: mln.Diagnostic = .{};
    const runtime = try mln.Runtime.create(.{ .cache_path = cache_path }, &diagnostic);
    var packed_cache: Outcome = .{};
    try runtime.runCacheDatabaseOperation(.pack, packed_cache.completion(loop.queue), &diagnostic);
    try runUntilReleased(&loop, &packed_cache);
    try testing.expectEqual(@as(u32, 1), packed_cache.completions);
    try testing.expectEqual(@as(?mln.Error, null), packed_cache.status);
    try testing.expectEqual(std.Thread.getCurrentId(), packed_cache.thread.?);

    var released: Outcome = .{};
    try runtime.release(released.completion(loop.queue), &diagnostic);
    try runUntilReleased(&loop, &released);
    try testing.expectEqual(@as(u32, 1), released.completions);
    try testing.expectEqual(@as(u32, 1), released.deinits);
    try testing.expectEqual(@as(?mln.Error, null), released.status);
    try testing.expect(loop.wakes.load(.monotonic) > 0);

    // The runtime is gone, so a second release fails, and drops its
    // completion before it returns, without completing it, while a dispose
    // has nothing left to do.
    var again: Outcome = .{};
    try testing.expectError(error.InvalidState, runtime.release(again.completion(loop.queue), &diagnostic));
    try testing.expectEqual(@as(u32, 0), again.completions);
    try testing.expectEqual(@as(u32, 1), again.deinits);
    try runtime.dispose(null);
}

test "a completion without a queue runs on a library thread" {
    const Waiter = struct {
        event: std.Io.Event = .unset,
        outcome: Outcome = .{},

        fn complete(self: *@This(), result: mln.Completion(void).Result) void {
            self.outcome.complete(result);
        }

        fn deinit(self: *@This()) void {
            self.outcome.deinit();
            self.event.set(testing.io);
        }
    };
    const runtime = try mln.Runtime.create(.{}, null);
    var waiter: Waiter = .{};
    try runtime.release(.init(&waiter, Waiter.complete, Waiter.deinit), null);
    try waiter.event.wait(testing.io);
    try testing.expectEqual(@as(u32, 1), waiter.outcome.completions);
    try testing.expectEqual(@as(?mln.Error, null), waiter.outcome.status);
}

test "a disposed runtime fails its release" {
    const runtime = try mln.Runtime.create(.{}, null);
    try runtime.dispose(null);
    var outcome: Outcome = .{};
    try testing.expectError(error.InvalidState, runtime.release(outcome.completion(null), null));
    try testing.expectEqual(@as(u32, 1), outcome.deinits);
}

/// What a log handler saw.
const Logs = struct {
    messages: u32 = 0,
    deinits: u32 = 0,

    fn log(self: *Logs, severity: mln.LogSeverity, event: mln.LogEvent, code: ?i64, message: []const u8) void {
        _ = severity;
        _ = event;
        _ = code;
        _ = message;
        self.messages += 1;
    }

    fn deinit(self: *Logs) void {
        self.deinits += 1;
    }

    fn handler(self: *Logs, queue: ?mln.DeliveryQueue) mln.LogHandler {
        return .{
            .callback = .init(self, log, deinit),
            .queue = queue,
            .platform_severities = .{},
        };
    }
};

test "replacing and clearing a log handler releases each once, in its queue" {
    var loop: Loop = .{};
    try loop.start();
    defer loop.queue.deinit();
    var first: Logs = .{};
    var second: Logs = .{};
    try mln.logging.setCallback(first.handler(loop.queue), null);
    try mln.logging.setCallback(second.handler(loop.queue), null);
    mln.logging.clearCallback();
    mln.logging.clearCallback();
    try testing.expectEqual(@as(u32, 0), first.deinits + second.deinits);
    try loop.queue.dispatch(null);
    try testing.expectEqual(@as(u32, 1), first.deinits);
    try testing.expectEqual(@as(u32, 1), second.deinits);
}

test "a log handler on a released queue fails, and is dropped" {
    const queue = try mln.DeliveryQueue.create(null, null);
    queue.deinit();
    var logs: Logs = .{};
    var diagnostic: mln.Diagnostic = .{};
    try testing.expectError(error.InvalidState, mln.logging.setCallback(logs.handler(queue), &diagnostic));
    try testing.expectEqual(@as(u32, 1), logs.deinits);
    try testing.expectEqual(@as(u32, 0), logs.messages);
}

test "a registration in the options of a refused call is dropped once" {
    const Lock = struct {
        locks: u32 = 0,
        deinits: u32 = 0,

        fn setLocked(self: *@This(), locked: bool) void {
            _ = locked;
            self.locks += 1;
        }

        fn deinit(self: *@This()) void {
            self.deinits += 1;
        }
    };
    var lock: Lock = .{};
    const short_uuid: [7]u8 = @splat(0);
    var diagnostic: mln.Diagnostic = .{};
    try testing.expectError(error.InvalidArgument, mln.GpuDevice.create(.{
        .adapter_uuid = &short_uuid,
        .queue_lock = .{ .callback = .init(&lock, Lock.setLocked, Lock.deinit) },
    }, &diagnostic));
    try testing.expectEqual(@as(u32, 1), lock.deinits);
    try testing.expectEqual(@as(u32, 0), lock.locks);
}

test "the async severities take a flags set" {
    mln.logging.setAsyncSeverityMask(.{ .@"error" = true });
    mln.logging.setAsyncSeverityMask(.default);
}

test "a log callback receives the library's arguments as Zig values" {
    const Seen = struct {
        severity: mln.LogSeverity = .info,
        event: mln.LogEvent = .general,
        code: ?i64 = null,
        message: [32]u8 = undefined,
        length: usize = 0,
        deinits: u32 = 0,

        fn log(self: *@This(), severity: mln.LogSeverity, event: mln.LogEvent, code: ?i64, message: []const u8) void {
            self.severity = severity;
            self.event = event;
            self.code = code;
            // The text is lent until the callback returns.
            @memcpy(self.message[0..message.len], message);
            self.length = message.len;
        }

        fn deinit(self: *@This()) void {
            self.deinits += 1;
        }
    };
    var seen: Seen = .{};
    const handler: mln.LogHandler = .{
        .callback = .init(&seen, Seen.log, Seen.deinit),
        .platform_severities = .{ .@"error" = true },
    };
    // The C registration, called as the library calls it.
    const raw = try handler.intoC();
    try testing.expectEqual(@as(u32, 0b1000), raw.platform_severities);
    const text = "tile parsed";
    const code: i64 = 17;
    raw.callback.?(raw.user_data, 2, 4, &code, .{ .data = text, .size = text.len });
    try testing.expectEqual(@as(?i64, 17), seen.code);
    // A null code is none.
    raw.callback.?(raw.user_data, 3, 99, null, .{ .data = null, .size = 0 });
    try testing.expectEqual(mln.LogSeverity.@"error", seen.severity);
    // A value that this binding doesn't name still arrives.
    try testing.expectEqual(@as(u32, 99), @backingInt(seen.event));
    try testing.expectEqual(@as(?i64, null), seen.code);
    try testing.expectEqual(@as(usize, 0), seen.length);
    raw.callback.?(raw.user_data, 2, 4, &code, .{ .data = text, .size = text.len });
    try testing.expectEqual(mln.LogEvent.parse_tile, seen.event);
    try testing.expectEqualStrings(text, seen.message[0..seen.length]);
    try testing.expectEqual(@as(u32, 0), seen.deinits);
    raw.release_user_data.?(raw.user_data);
    try testing.expectEqual(@as(u32, 1), seen.deinits);
}

test "a runtime's event handler receives its map's events as Zig values" {
    const Events = struct {
        event: std.Io.Event = .unset,
        map: ?mln.Map = null,

        fn receive(self: *@This(), events: mln.Strided(mln.RuntimeEvent)) void {
            for (0..events.len) |index| {
                const event = events.at(index) catch continue;
                if (event.event_type != .map_style_loaded) continue;
                self.map = event.source;
                self.event.set(testing.io);
            }
        }
    };
    const runtime = try mln.Runtime.create(.{}, null);
    var events: Events = .{};
    var handled: Awaited(void) = .{};
    try runtime.setEventHandler(.{ .callback = .init(&events, Events.receive, null) }, handled.completion(), null);
    try handled.wait();
    var created: Awaited(void) = .{};
    const map = try runtime.createMap(.{
        .initial_extent = .{ .width = 64, .height = 32, .scale_factor = 1 },
        .map_mode = .continuous,
        .event_mask = .{ .map_style_loaded = true },
    }, created.completion(), null);
    try created.wait();
    try map.setStyleJson(red_style, null, null);
    try events.event.wait(testing.io);
    try testing.expectEqual(map.handle, events.map.?.handle);
    try release(runtime, map);
}

test "a completion's value arrives as its Zig value, and a failure as its error" {
    const Seen = struct {
        info: ?mln.StyleExpressionInfo = null,
        size: ?u64 = null,
        status: ?mln.Error = null,
        message: [32]u8 = undefined,
        length: usize = 0,

        fn completeInfo(self: *@This(), result: mln.Completion(mln.StyleExpressionInfo).Result) void {
            self.info = result.value catch null;
        }

        fn completeSize(self: *@This(), result: mln.Completion(u64).Result) void {
            self.size = result.value catch |err| {
                self.status = err;
                // The message is lent until the callback returns.
                @memcpy(self.message[0..result.message.len], result.message);
                self.length = result.message.len;
                return;
            };
        }
    };
    var seen: Seen = .{};
    // The C completions, called as the library calls them.
    const info_completion = try mln.Completion(mln.StyleExpressionInfo).init(&seen, Seen.completeInfo, null).intoC();
    defer info_completion.release_user_data.?(info_completion.user_data);
    var info = std.mem.zeroes(c.mln_style_expression_info);
    info.size = @sizeOf(c.mln_style_expression_info);
    info.is_zoom_constant = true;
    var result = std.mem.zeroes(c.mln_completion_result);
    result.size = @sizeOf(c.mln_completion_result);
    result.status = c.MLN_STATUS_OK;
    result.value = &info;
    result.value_size = @sizeOf(c.mln_style_expression_info);
    result.value_count = 1;
    info_completion.callback.?(info_completion.user_data, &result);
    try testing.expect(seen.info.?.is_zoom_constant);
    try testing.expect(!seen.info.?.is_feature_constant);

    const size_completion = try mln.Completion(u64).init(&seen, Seen.completeSize, null).intoC();
    defer size_completion.release_user_data.?(size_completion.user_data);
    const failure = "the runtime was released";
    result = std.mem.zeroes(c.mln_completion_result);
    result.size = @sizeOf(c.mln_completion_result);
    result.status = c.MLN_STATUS_CANCELLED;
    result.diagnostic = .{ .data = failure, .size = failure.len };
    size_completion.callback.?(size_completion.user_data, &result);
    try testing.expectEqual(@as(?u64, null), seen.size);
    try testing.expectEqual(@as(?mln.Error, error.Cancelled), seen.status);
    try testing.expectEqualStrings(failure, seen.message[0..seen.length]);
}

/// A completion that runs on a library thread, which a test waits for.
fn Awaited(comptime T: type) type {
    return struct {
        event: std.Io.Event = .unset,
        status: ?mln.Error = null,

        fn complete(self: *@This(), result: mln.Completion(T).Result) void {
            _ = result.value catch |err| {
                self.status = err;
            };
            self.event.set(testing.io);
        }

        fn completion(self: *@This()) mln.Completion(T) {
            return .init(self, complete, null);
        }

        /// Waits until the work completes, and returns its error.
        fn wait(self: *@This()) !void {
            try self.event.wait(testing.io);
            if (self.status) |err| return err;
        }
    };
}

/// The wakes of a session, which set an event that a test waits for.
const Wakes = struct {
    event: std.Io.Event = .unset,

    fn wake(self: *Wakes) void {
        self.event.set(testing.io);
    }

    fn init(self: *Wakes) mln.Wake {
        return .init(self, wake, null);
    }

    fn wait(self: *Wakes) !void {
        try self.event.wait(testing.io);
        self.event.reset();
    }
};

const red_style =
    \\{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}
;

/// A runtime and a map of `red_style`, 64 by 32 logical pixels.
fn redMap() !struct { mln.Runtime, mln.Map } {
    const runtime = try mln.Runtime.create(.{}, null);
    var created: Awaited(void) = .{};
    const map = try runtime.createMap(.{
        .initial_extent = .{ .width = 64, .height = 32, .scale_factor = 1 },
        .map_mode = .continuous,
    }, created.completion(), null);
    try created.wait();
    var styled: Awaited(mln.MapUpdate) = .{};
    try map.setStyleJson(red_style, styled.completion(), null);
    try styled.wait();
    return .{ runtime, map };
}

fn release(runtime: mln.Runtime, map: mln.Map) !void {
    var map_released: Awaited(void) = .{};
    try map.release(map_released.completion(), null);
    try map_released.wait();
    var runtime_released: Awaited(void) = .{};
    try runtime.release(runtime_released.completion(), null);
    try runtime_released.wait();
}

/// A red background with the western hemisphere filled blue, from inline
/// GeoJSON, so the map loads nothing over the network.
const west_blue_style =
    \\{"version":8,
    \\ "sources":{"west":{"type":"geojson","data":{"type":"Polygon",
    \\   "coordinates":[[[-180,-85],[0,-85],[0,85],[-180,85],[-180,-85]]]}}},
    \\ "layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},
    \\   {"id":"west","type":"fill","source":"west","paint":{"fill-color":"blue","fill-antialias":false}}]}
;

test "a map renders offscreen and reads back" {
    // Each object is disposed when the test ends, however it ends.
    const runtime = try mln.Runtime.create(.{}, null);
    defer runtime.dispose(null) catch unreachable;
    var created: Awaited(void) = .{};
    const map = try runtime.createMap(.{
        .initial_extent = .{ .width = 64, .height = 32, .scale_factor = 1 },
        .map_mode = .static,
    }, created.completion(), null);
    defer map.dispose(null) catch unreachable;
    try created.wait();
    var styled: Awaited(mln.MapUpdate) = .{};
    try map.setStyleJson(west_blue_style, styled.completion(), null);
    try styled.wait();

    var attached: Awaited(void) = .{};
    const session = try map.attach(testing.allocator, .{ .offscreen = .{ .logical_size = .{ .width = 64, .height = 32 } } }, null, .{
        .driver = .core_worker,
        .producer_sync_kinds = .{},
        .keep_depth = false,
    }, attached.completion(), null);
    defer session.dispose(null) catch unreachable;
    try attached.wait();

    // The image waits for the GeoJSON source's tiles, which the library's
    // threads make while this one waits.
    var still: Awaited(void) = .{};
    try map.requestStillImage(still.completion(), null);
    try still.wait();

    const Readback = struct {
        event: std.Io.Event = .unset,
        status: ?mln.Error = null,
        size: [2]u32 = .{ 0, 0 },
        west: [4]u8 = .{ 0, 0, 0, 0 },
        east: [4]u8 = .{ 0, 0, 0, 0 },

        fn complete(self: *@This(), read: mln.Completion(mln.PremultipliedRgba8Image).Result) void {
            // The image is lent until the callback returns.
            if (read.value) |image| {
                self.size = .{ image.width, image.height };
                const row = 16 * image.stride;
                @memcpy(&self.west, image.pixels[row + 16 * 4 ..][0..4]);
                @memcpy(&self.east, image.pixels[row + 48 * 4 ..][0..4]);
            } else |err| {
                self.status = err;
            }
            self.event.set(testing.io);
        }
    };
    var readback: Readback = .{};
    try session.readTexture(.init(&readback, Readback.complete, null), null);
    try readback.event.wait(testing.io);
    try testing.expectEqual(@as(?mln.Error, null), readback.status);
    try testing.expectEqual([2]u32{ 64, 32 }, readback.size);
    try testing.expectEqual([4]u8{ 0, 0, 255, 255 }, readback.west);
    try testing.expectEqual([4]u8{ 255, 0, 0, 255 }, readback.east);
}

test "an offscreen session renders a frame that reads back" {
    const runtime, const map = try redMap();
    var frames: Wakes = .{};
    var attached: Awaited(void) = .{};
    var diagnostic: mln.Diagnostic = .{};
    const session = try map.attach(testing.allocator, .{ .offscreen = .{ .logical_size = .{ .width = 64, .height = 32 } } }, null, .{
        .driver = .core_worker,
        .producer_sync_kinds = .{},
        .frame_wake = frames.init(),
        .keep_depth = false,
    }, attached.completion(), &diagnostic);
    try attached.wait();

    try session.demandFrame(.{ .flags = .{ .force = true }, .token = 7 }, null);
    var results = try session.drainFrameResults(null);
    while (results.len == 0) {
        try frames.wait();
        results = try session.drainFrameResults(null);
    }
    try testing.expectEqual(@as(usize, 1), results.len);
    const result = results.at(0);
    try testing.expectEqual(@as(u64, 7), result.token);
    try testing.expectEqual(mln.RenderResult.rendered, result.disposition);

    const Readback = struct {
        event: std.Io.Event = .unset,
        size: [2]u32 = .{ 0, 0 },
        pixel: [4]u8 = .{ 0, 0, 0, 0 },

        fn complete(self: *@This(), read: mln.Completion(mln.PremultipliedRgba8Image).Result) void {
            // The image is lent until the callback returns.
            if (read.value) |image| {
                self.size = .{ image.width, image.height };
                @memcpy(&self.pixel, image.pixels[0..4]);
            } else |_| {}
            self.event.set(testing.io);
        }
    };
    var readback: Readback = .{};
    try session.readTexture(.init(&readback, Readback.complete, null), null);
    try readback.event.wait(testing.io);
    try testing.expectEqual([2]u32{ 64, 32 }, readback.size);
    try testing.expectEqual([4]u8{ 255, 0, 0, 255 }, readback.pixel);

    var released: Awaited(void) = .{};
    try session.release(released.completion(), null);
    try released.wait();
    try release(runtime, map);
}

/// The Objective-C runtime's functions on macOS, and stand-ins that find no
/// class elsewhere, so that no other target links the runtime.
const objc = if (@import("builtin").os.tag == .macos) struct {
    extern "objc" fn objc_getClass(name: [*:0]const u8) ?*anyopaque;
    extern "objc" fn sel_registerName(name: [*:0]const u8) ?*anyopaque;
    extern "objc" fn objc_msgSend() void;

    /// Sends `selector`, which takes no arguments, to `receiver`.
    fn send(receiver: ?*anyopaque, selector: [*:0]const u8) ?*anyopaque {
        const msg_send: *const fn (?*anyopaque, ?*anyopaque) callconv(.c) ?*anyopaque = @ptrCast(&objc_msgSend);
        return msg_send(receiver, sel_registerName(selector));
    }
} else struct {
    fn objc_getClass(_: [*:0]const u8) ?*anyopaque {
        return null;
    }

    fn send(_: ?*anyopaque, _: [*:0]const u8) ?*anyopaque {
        return null;
    }
};

/// A new `CAMetalLayer`, which the caller releases, on macOS.
fn metalLayer() ?*anyopaque {
    const class = objc.objc_getClass("CAMetalLayer") orelse return null;
    return objc.send(class, "new");
}

test "a session that the caller's thread drives runs its work in that thread's services" {
    // A Metal layer is the target that a session driven on the caller's
    // thread renders to without the host's device or textures.
    const layer = metalLayer() orelse return error.SkipZigTest;
    defer _ = objc.send(layer, "release");
    const runtime, const map = try redMap();
    var wakes: Wakes = .{};

    // The attach completes in a service, on this thread, but nothing
    // promises that, so the flag is atomic.
    const Done = struct {
        done: std.atomic.Value(bool) = .init(false),
        status: ?mln.Error = null,

        fn complete(self: *@This(), result: mln.Completion(void).Result) void {
            _ = result.value catch |err| {
                self.status = err;
            };
            self.done.store(true, .release);
        }

        fn isDone(self: *const @This()) bool {
            return self.done.load(.acquire);
        }
    };
    var attached: Done = .{};
    const session = try map.attach(testing.allocator, .{ .metal_layer = .{
        .logical_size = .{ .width = 64, .height = 32 },
        .layer = layer,
    } }, null, .{
        .driver = .caller_graphics_thread,
        .producer_sync_kinds = .{},
        .frame_wake = wakes.init(),
        .driver_work_wake = wakes.init(),
        .keep_depth = false,
    }, .init(&attached, Done.complete, null), null);
    // A dispose after the release below finds the handle retired, and does
    // nothing.
    defer session.dispose(null) catch {};
    while (!attached.isDone()) {
        try session.serviceDriverWork(null);
        if (!attached.isDone()) try wakes.wait();
    }
    try testing.expectEqual(@as(?mln.Error, null), attached.status);
    try testing.expectEqual(mln.RenderDriverKind.caller_graphics_thread, (try session.getCapabilities(null)).driver);

    try session.demandFrame(.{ .flags = .{ .force = true }, .token = 3 }, null);
    var results = try session.drainFrameResults(null);
    while (results.len == 0) {
        try session.serviceDriverWork(null);
        results = try session.drainFrameResults(null);
        if (results.len == 0) try wakes.wait();
    }
    try testing.expectEqual(@as(u64, 3), results.at(0).token);
    try testing.expectEqual(mln.RenderResult.rendered, results.at(0).disposition);

    // The release detaches the session in the next service, which still
    // takes the released session, and the handle goes once it completes.
    var released: Done = .{};
    try session.release(.init(&released, Done.complete, null), null);
    while (!released.isDone()) {
        try session.serviceDriverWork(null);
        if (!released.isDone()) try wakes.wait();
    }
    try testing.expectEqual(@as(?mln.Error, null), released.status);
    try testing.expectError(error.InvalidState, session.serviceDriverWork(null));
    try release(runtime, map);
}

/// Renders a frame of `token` and acquires it.
fn renderAndAcquire(session: mln.RenderSession, frames: *Wakes, token: u64) !mln.AcquiredFrame {
    try session.demandFrame(.{ .flags = .{ .force = true }, .token = token }, null);
    var results = try session.drainFrameResults(null);
    while (results.len == 0) {
        try frames.wait();
        results = try session.drainFrameResults(null);
    }
    try testing.expectEqual(token, results.at(0).token);
    try testing.expectEqual(mln.RenderResult.rendered, results.at(0).disposition);
    return (try session.acquireFrame(null)) orelse error.TestUnexpectedResult;
}

test "an exported ring lends its frames until a release or discard ends them" {
    const runtime, const map = try redMap();
    defer runtime.dispose(null) catch unreachable;
    defer map.dispose(null) catch unreachable;
    var frames: Wakes = .{};
    var attached: Awaited(void) = .{};
    // Without a device, the session renders on the first of the platform's
    // backends whose device exports one of the kinds: IOSurfaces on Apple's
    // platforms, and Vulkan memory elsewhere.
    const session = try map.attach(testing.allocator, .{ .exported_ring = .{
        .logical_size = .{ .width = 64, .height = 32 },
        .texture_count = 3,
        .export_kinds = .{ .io_surface = true, .opaque_fd = true },
        .dma_buf_formats = &.{},
        .android_hardware_buffer_usage = 0,
    } }, null, .{
        .driver = .core_worker,
        .producer_sync_kinds = .{},
        .frame_wake = frames.init(),
        .keep_depth = false,
    }, attached.completion(), null);
    defer session.dispose(null) catch unreachable;
    attached.wait() catch |err| switch (err) {
        error.Unsupported => return error.SkipZigTest,
        else => return err,
    };
    const capabilities = try session.getCapabilities(null);
    const finished: mln.GpuSync = .{ .kind = .cpu_complete, .handle = 0, .value = 0 };

    // Without producer sync kinds, a frame finishes before it's acquired.
    const first = try renderAndAcquire(session, &frames, 1);
    try testing.expectEqual(@as(u64, 1), (try first.getResult(null)).token);
    try testing.expectEqual(mln.GpuSyncKind.cpu_complete, (try first.getProducerSync(null)).kind);
    // The texture has the ring's size in pixels.
    const width: u32, const height: u32, const scale_factor: f64 = switch (capabilities.export_kind) {
        .io_surface => texture: {
            const surface = try first.getIoSurface(null);
            break :texture .{ surface.width, surface.height, surface.scale_factor };
        },
        .opaque_fd => texture: {
            const memory = try first.getOpaqueFd(null);
            try testing.expect(memory.fd >= 0);
            break :texture .{ memory.width, memory.height, memory.scale_factor };
        },
        else => return error.TestUnexpectedResult,
    };
    const size = try mln.render_target.computePhysicalSize(.{ .width = 64, .height = 32, .scale_factor = scale_factor }, null);
    try testing.expectEqual([2]u32{ size.width, size.height }, [2]u32{ width, height });
    // A view holds the frame, so a release fails and leaves it to release
    // again once the view ends.
    const view = try first.viewBegin(null);
    try testing.expectError(error.Busy, first.release(finished, null));
    view.deinit();
    try first.release(finished, null);
    try testing.expectError(error.InvalidState, first.getResult(null));

    // A discard ends the frame even while a view of it is open.
    const second = try renderAndAcquire(session, &frames, 2);
    const second_view = try second.viewBegin(null);
    try second.discard(null);
    try testing.expectError(error.InvalidState, second.getResult(null));
    second_view.deinit();
}
