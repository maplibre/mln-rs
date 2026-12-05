//! tools/binding-gen's fixture binding, which the build compiles against the
//! fixture's headers: every shape of the model that the fixture holds and the
//! C API's surface doesn't yet compiles before the C API relies on it. The
//! fixture's exports run in tools/binding-gen/fixture's tests.

const std = @import("std");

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

test "every declaration of the fixture binding compiles" {
    referenceAll(mln);
}

/// The type of the list that a callback of type `Callback` takes as its
/// method's last parameter.
fn ListOf(comptime Callback: type, comptime method: []const u8) type {
    const function = @typeInfo(@typeInfo(@FieldType(Callback, method)).pointer.child).@"fn";
    return function.param_types[function.param_types.len - 1].?;
}

test "a callback that takes a list of records compiles" {
    const Events = ListOf(mln.RuntimeEventCallback, "events");
    const Count = struct {
        fn events(count: *usize, list: Events) void {
            for (0..list.len) |index| count.* += list.at(index).message.len;
        }
    };
    var count: usize = 0;
    const callback = mln.RuntimeEventCallback.init(&count, Count.events, null);
    _ = &callback;
}

/// The type of the C value that `T.fromC` decodes.
fn RawOf(comptime T: type) type {
    return @typeInfo(@TypeOf(T.fromC)).@"fn".param_types[0].?;
}

test "a union of a kind that the binding doesn't know fails to decode" {
    var raw = std.mem.zeroes(RawOf(mln.Surface));
    raw.kind = 99;
    try std.testing.expectError(error.Failed, mln.Surface.fromC(raw));
    raw.kind = @backingInt(mln.Surface.Kind.anchored);
    raw.data.anchored.latitude = 1;
    try std.testing.expectEqual(1, (try mln.Surface.fromC(raw)).anchored.latitude);
}

test "a record's list of sized records reads each item at the library's stride" {
    const Raw = RawOf(mln.RegionBatch);
    const Item = @typeInfo(@FieldType(Raw, "regions")).pointer.child;
    // A newer library's larger items.
    const Wide = extern struct { item: Item, extra: u64 };
    var items: [2]Wide = .{ .{ .item = std.mem.zeroes(Item), .extra = 0 }, .{ .item = std.mem.zeroes(Item), .extra = 0 } };
    items[1].item.id = 2;
    var raw = std.mem.zeroes(Raw);
    raw.regions = @ptrCast(&items);
    raw.region_count = items.len;
    raw.region_size = @sizeOf(Wide);
    const batch = mln.RegionBatch.fromC(raw);
    try std.testing.expectEqual(2, batch.regions.at(1).id);
}

test "a platform object's none is null or 0 in C" {
    var object: u8 = 0;
    const window: mln.NativeWindow = .{ .window = &object };
    const raw = window.toC();
    try std.testing.expectEqual(null, raw.display);
    try std.testing.expectEqual(0, raw.texture);
    try std.testing.expectEqual(0, raw.canvas);
    const back = mln.NativeWindow.fromC(raw);
    try std.testing.expectEqual(null, back.display);
    try std.testing.expectEqual(null, back.texture);
    try std.testing.expectEqual(null, back.canvas);

    const full: mln.NativeWindow = .{ .window = &object, .display = &object, .texture = 7, .canvas = @fromBackingInt(9) };
    const round = mln.NativeWindow.fromC(full.toC());
    try std.testing.expectEqual(@as(?*anyopaque, &object), round.display);
    try std.testing.expectEqual(7, round.texture.?);
    try std.testing.expectEqual(9, @backingInt(round.canvas.?));
}
