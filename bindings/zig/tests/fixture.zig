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
