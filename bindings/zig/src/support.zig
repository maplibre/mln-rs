//! The handwritten part of the Zig binding: diagnostics, delivery queues,
//! completions, and the user data that carries a host's callbacks through the
//! C API, with the generated errors, `errors`, which it re-exports. The
//! generated binding, `maplibre_native`, imports it as `support` and
//! re-exports what hosts use.

const std = @import("std");
const Allocator = std.mem.Allocator;

const c = @import("c");
const errors = @import("errors");

/// The errors of a call or of a completion, one for each failing
/// `mln_status`, which the generated `errors.zig` declares.
pub const Error = errors.Error;
/// The error of a failing status, or null for `MLN_STATUS_OK`.
pub const errorOf = errors.errorOf;
/// The status of an error, or `MLN_STATUS_OK` for null.
pub const statusOf = errors.statusOf;

/// The message that explains why a call failed.
///
/// A function that can fail takes an optional `*Diagnostic` last. When the
/// call returns an error, the diagnostic holds the library's message; when it
/// succeeds, the message is empty. Pass null to skip the message.
pub const Diagnostic = struct {
    raw: c.mln_diagnostic = .{ .size = @sizeOf(c.mln_diagnostic), .message = @splat(0) },

    /// The message, which lives as long as the diagnostic until its next call.
    pub fn message(self: *const Diagnostic) []const u8 {
        return std.mem.sliceTo(&self.raw.message, 0);
    }
};

/// Fails unless the library has the API epoch of the headers that this
/// binding was built with. Headers and a library of different epochs aren't
/// compatible.
pub fn checkVersion() error{Unsupported}!void {
    if (c.mln_c_version() != c.MLN_C_VERSION) return error.Unsupported;
}

/// Calls `function` with `args` and an out diagnostic, and returns the error
/// of the status that it returns.
pub fn call(comptime function: anytype, args: anytype, diagnostic: ?*Diagnostic) Error!void {
    const out: [*c]c.mln_diagnostic = if (diagnostic) |target| &target.raw else null;
    if (errorOf(@call(.auto, function, args ++ .{out}))) |err| return err;
}

/// Calls `function`, named `symbol`, which the binding model says can't fail.
/// The C API still rejects a handle that was released, which is the caller's
/// bug, so a failure panics with the library's message.
pub fn callInfallible(comptime symbol: []const u8, comptime function: anytype, args: anytype) void {
    var diagnostic: Diagnostic = .{};
    call(function, args, &diagnostic) catch |err|
        std.debug.panic("{s} failed with {t}: {s}", .{ symbol, err, diagnostic.message() });
}

/// Calls `function`, which writes text to a buffer that its caller provides,
/// with `args` before the buffer's pointer, capacity and out length, and
/// returns the text in memory of `allocator`'s, which the caller frees.
pub fn readText(
    allocator: Allocator,
    comptime function: anytype,
    args: anytype,
    diagnostic: ?*Diagnostic,
) (Error || Allocator.Error)![]u8 {
    var capacity: usize = 256;
    while (true) {
        const buffer = try allocator.alloc(u8, capacity);
        var length: usize = 0;
        call(function, args ++ .{ buffer.ptr, buffer.len, &length }, diagnostic) catch |err| {
            allocator.free(buffer);
            return err;
        };
        // The function wrote the text only when it fit with its terminator.
        if (length < capacity) {
            return allocator.realloc(buffer, length) catch |err| {
                allocator.free(buffer);
                return err;
            };
        }
        allocator.free(buffer);
        capacity = length + 1;
    }
}

/// A view of `text`, which the library reads only during the call.
pub fn view(text: []const u8) c.mln_buffer_view {
    return .{ .data = text.ptr, .size = text.len };
}

/// A view of `text`, empty for null.
pub fn optionalView(text: ?[]const u8) c.mln_buffer_view {
    return view(text orelse "");
}

/// The bytes of `raw`, which live as long as the library says it does.
pub fn slice(raw: c.mln_buffer_view) []const u8 {
    const data = raw.data orelse return "";
    return @as([*]const u8, @ptrCast(data))[0..raw.size];
}

/// The text of `raw`, or null for empty text.
pub fn optionalSlice(raw: c.mln_buffer_view) ?[]const u8 {
    const text = slice(raw);
    return if (text.len == 0) null else text;
}

/// The `count` items at `items`, which live as long as the library says
/// they do.
pub fn items(comptime T: type, raw: anytype, count: usize) []const T {
    if (count == 0) return &.{};
    return @as([*]const T, @ptrCast(raw))[0..count];
}

/// The item of type `T` whose C form is the `size` bytes at `data`: text
/// for `[]const u8`, the value of a type that decodes its C form with
/// `fromC`, or else a value whose Zig form is its C one. A C form larger
/// than this binding's, of a newer library's, is read as far as this binding
/// knows it, and a smaller one is read as zeros beyond its end. A `fromC`
/// that can fail, as one of a value that holds a union can, makes the item
/// `error.Failed` when it does.
fn itemOf(comptime T: type, data: [*]const u8, size: usize) Decoded(T) {
    if (T == []const u8) return slice(rawOf(c.mln_buffer_view, data, size));
    switch (@typeInfo(T)) {
        .@"struct", .@"enum", .@"union" => if (@hasDecl(T, "fromC")) {
            const Raw = @typeInfo(@TypeOf(T.fromC)).@"fn".param_types[0].?;
            return T.fromC(rawOf(Raw, data, size));
        },
        else => {},
    }
    return rawOf(T, data, size);
}

fn rawOf(comptime Raw: type, data: [*]const u8, size: usize) Raw {
    var raw = std.mem.zeroes(Raw);
    const known = @min(size, @sizeOf(Raw));
    @memcpy(std.mem.asBytes(&raw)[0..known], data[0..known]);
    return raw;
}

/// The item of `itemOf`, as `error{Failed}!T` whether its decoding can fail
/// or not.
fn decodeItem(comptime T: type, data: [*]const u8, size: usize) error{Failed}!T {
    return itemOf(T, data, size);
}

/// `T`, or `error{Failed}!T` when decoding a `T` can fail.
fn Decoded(comptime T: type) type {
    return if (decodesFallibly(T)) error{Failed}!T else T;
}

/// Whether decoding the C form of a `T` can fail.
fn decodesFallibly(comptime T: type) bool {
    if (T == []const u8 or !decodes(T)) return false;
    return switch (@typeInfo(T)) {
        .@"struct", .@"enum", .@"union" => @typeInfo(@typeInfo(@TypeOf(T.fromC)).@"fn".return_type.?) == .error_union,
        else => false,
    };
}

/// Whether an item of type `T` decodes its C form rather than being it.
fn decodes(comptime T: type) bool {
    if (T == []const u8) return true;
    return switch (@typeInfo(T)) {
        .@"struct", .@"enum", .@"union" => @hasDecl(T, "fromC"),
        else => false,
    };
}

/// A list of `T` that the library lends: its items are `item_size` bytes
/// apart, which a newer library's larger records make more than this
/// binding's size of them. `at` reads an item, and the items, with what they
/// point to, live as long as the library says they do.
pub fn Strided(comptime T: type) type {
    return struct {
        items: ?*const anyopaque = null,
        item_size: usize = 0,
        len: usize = 0,

        const Self = @This();

        /// The list that a C list view, `mln_<item>_list`, describes.
        pub fn fromList(raw: anytype) Self {
            return .{ .items = raw.items, .item_size = raw.item_size, .len = raw.count };
        }

        /// The item at `index`, which is less than `len`: `error.Failed`
        /// when `T` holds a union of a kind that this binding doesn't know.
        pub fn at(self: Self, index: usize) Decoded(T) {
            std.debug.assert(index < self.len);
            const data: [*]const u8 = @ptrCast(self.items.?);
            return itemOf(T, data + index * self.item_size, self.item_size);
        }
    };
}

/// At most `capacity` items of `T`, which a struct holds in place of a
/// pointer to them. `fromC` and `toC` copy items whose Zig form is their C
/// form, and `fromCEach` and `toCEach` convert the others.
pub fn Fixed(comptime T: type, comptime capacity: usize) type {
    return struct {
        buffer: [capacity]T = undefined,
        len: usize = 0,

        const Self = @This();

        /// A copy of `values`, which number at most `capacity`.
        pub fn init(values: []const T) error{Overflow}!Self {
            if (values.len > capacity) return error.Overflow;
            var self: Self = .{ .len = values.len };
            @memcpy(self.buffer[0..values.len], values);
            return self;
        }

        /// The items.
        pub fn slice(self: *const Self) []const T {
            return self.buffer[0..self.len];
        }

        /// The first `count` items of C array `raw`, as many as fit.
        pub fn fromC(raw: anytype, count: usize) Self {
            var self: Self = .{ .len = @min(count, capacity) };
            @memcpy(std.mem.sliceAsBytes(self.buffer[0..self.len]), std.mem.sliceAsBytes(raw[0..self.len]));
            return self;
        }

        /// The items as a C array of `Raw`, their C form, zero after them.
        pub fn toC(self: Self, comptime Raw: type) [capacity]Raw {
            var raw = std.mem.zeroes([capacity]Raw);
            @memcpy(std.mem.sliceAsBytes(raw[0..self.len]), std.mem.sliceAsBytes(self.buffer[0..self.len]));
            return raw;
        }

        /// The first `count` items of C array `raw`, as many as fit, each
        /// `T.fromC`'s value of its item.
        pub fn fromCEach(raw: anytype, count: usize) Self {
            var self: Self = .{ .len = @min(count, capacity) };
            for (raw[0..self.len], self.buffer[0..self.len]) |item, *out| out.* = T.fromC(item);
            return self;
        }

        /// As `fromCEach`, for a `T.fromC` that can fail, which fails the
        /// list.
        pub fn tryFromCEach(raw: anytype, count: usize) error{Failed}!Self {
            var self: Self = .{ .len = @min(count, capacity) };
            for (raw[0..self.len], self.buffer[0..self.len]) |item, *out| out.* = try T.fromC(item);
            return self;
        }

        /// The items as a C array of `Raw`, each `T.toC`'s value of its item,
        /// zero after them.
        pub fn toCEach(self: Self, comptime Raw: type) [capacity]Raw {
            var raw = std.mem.zeroes([capacity]Raw);
            for (self.buffer[0..self.len], raw[0..self.len]) |item, *out| out.* = item.toC();
            return raw;
        }
    };
}

/// `context`, a pointer, as the context of a callback struct.
pub fn erase(context: anytype) ?*anyopaque {
    return switch (@typeInfo(@TypeOf(context))) {
        .pointer => @ptrCast(@constCast(context)),
        .optional => if (context) |pointer| @ptrCast(@constCast(pointer)) else null,
        .null => null,
        else => @compileError("a callback's context is a pointer, not " ++ @typeName(@TypeOf(context))),
    };
}

/// The context of a callback struct as the pointer type `Context` that
/// `erase` took.
pub fn unerase(comptime Context: type, context: ?*anyopaque) Context {
    return switch (@typeInfo(Context)) {
        .optional => @ptrCast(@alignCast(context)),
        .null => null,
        else => @ptrCast(@alignCast(context.?)),
    };
}

/// The start of every user data that this binding gives the C API, which
/// lets a delivery queue release user data that it abandons whatever its
/// callback.
const Header = struct {
    release: *const fn (*Header) void,
};

/// The user data that carries `value`, a callback struct with `context`
/// and an optional `deinit`, through the C API, in memory of
/// `std.heap.c_allocator`'s: the C API releases it from any thread, where no
/// allocator of the host's is at hand. `releaseUserData` releases it and
/// calls `deinit` once.
pub fn userData(value: anytype) Allocator.Error!*anyopaque {
    const Box = UserData(@TypeOf(value));
    const box = try std.heap.c_allocator.create(Box);
    box.* = .{ .callback = value };
    return &box.header;
}

/// The callback struct that `userData` carries in `user_data`.
pub fn callback(comptime Callback: type, user_data: ?*anyopaque) *const Callback {
    const header: *Header = @ptrCast(@alignCast(user_data.?));
    return &UserData(Callback).of(header).callback;
}

/// Releases user data of `userData`'s: calls its callback's `deinit` and
/// frees it. The C API calls it after a registration's last call, a delivery
/// queue for the calls that it abandons, and a generated function when the
/// call that takes the registration fails.
pub fn releaseUserData(user_data: ?*anyopaque) callconv(.c) void {
    const header: *Header = @ptrCast(@alignCast(user_data orelse return));
    header.release(header);
}

fn UserData(comptime Callback: type) type {
    return struct {
        header: Header = .{ .release = release },
        callback: Callback,

        fn of(header: *Header) *@This() {
            return @fieldParentPtr("header", header);
        }

        fn release(header: *Header) void {
            const self = of(header);
            if (self.callback.deinit) |deinit| deinit(self.callback.context);
            std.heap.c_allocator.destroy(self);
        }
    };
}

/// A queue that holds the library's calls of callbacks until the host
/// dispatches them, on a thread and at a time of its choosing.
///
/// Give a queue to a registration or completion to run its calls in
/// `dispatch`; without one, they run on the library's threads. Calls run in
/// the order that the library queued them.
pub const DeliveryQueue = struct {
    handle: c.mln_delivery_queue,

    /// Creates a queue that calls `wake` when it gains calls while empty:
    /// dispatch it after each wake. Without a wake, dispatch it when you
    /// choose.
    ///
    /// C: `mln_delivery_queue_create`
    pub fn create(wake: ?Wake, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!DeliveryQueue {
        var options: c.mln_delivery_queue_options = .{
            .size = @sizeOf(c.mln_delivery_queue_options),
            .release_abandoned_user_data = releaseUserData,
        };
        if (wake) |value| options.wake = try value.intoC();
        errdefer releaseUserData(options.wake.user_data);
        var handle: c.mln_delivery_queue = 0;
        try call(c.mln_delivery_queue_create, .{ &options, &handle }, diagnostic);
        return .{ .handle = handle };
    }

    /// Releases the queue. The calls in it, and any that its registrations
    /// would add later, never run, and their callbacks' `deinit` runs
    /// instead.
    ///
    /// C: `mln_delivery_queue_release`
    pub fn deinit(self: DeliveryQueue) void {
        c.mln_delivery_queue_release(self.handle);
    }

    /// Runs the calls in the queue on this thread.
    ///
    /// Errors:
    ///
    /// - `error.Busy` when another dispatch of the queue is running. That
    ///   dispatch runs the calls instead.
    ///
    /// C: `mln_delivery_queue_dispatch`
    pub fn dispatch(self: DeliveryQueue, diagnostic: ?*Diagnostic) Error!void {
        try call(c.mln_delivery_queue_dispatch, .{self.handle}, diagnostic);
    }

    /// The C handle of `queue`, or the null handle.
    pub fn handleOf(queue: ?DeliveryQueue) c.mln_delivery_queue {
        return if (queue) |value| value.handle else 0;
    }
};

/// Tells the host that a delivery queue has calls to dispatch. The queue
/// holds it in memory of `std.heap.c_allocator`'s until its `deinit` runs.
///
/// Threads:
/// Runs on any thread, including the host's own during a library call.
/// Return quickly and don't block: set an event that the host's loop waits
/// for, for example.
pub const Wake = struct {
    context: ?*anyopaque,
    wake: *const fn (context: ?*anyopaque) void,
    /// Runs once, after the last wake.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The wake that calls `wake(context)` and, once after the last wake,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime wake: fn (@TypeOf(context)) void,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) Wake {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedWake(ptr: ?*anyopaque) void {
                wake(unerase(Context, ptr));
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(unerase(Context, ptr));
            }
        };
        return .{
            .context = erase(context),
            .wake = Erased.erasedWake,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    /// Moves the wake into a C wake for a call. Its user data, in memory of
    /// `std.heap.c_allocator`'s, owns the wake from then on: the C API
    /// releases it, or the caller with `releaseUserData` when the function
    /// that takes it fails.
    pub fn intoC(self: Wake) Allocator.Error!c.mln_wake {
        return .{
            .callback = trampoline,
            .user_data = try userData(self),
            .release_user_data = releaseUserData,
            .queue = 0,
        };
    }

    fn trampoline(user_data: ?*anyopaque) callconv(.c) void {
        const self = callback(Wake, user_data);
        self.wake(self.context);
    }
};

/// Receives the result of an asynchronous function: its value, of type `T`,
/// or its error. `Completion(void)` receives no value.
///
/// The function takes the completion only when it succeeds: then
/// `complete` runs once, perhaps before the function returns. When the
/// function fails, `complete` never runs. Either way, `deinit` runs once,
/// last.
///
/// The binding holds the completion in memory of `std.heap.c_allocator`'s
/// until `deinit` runs, which is why a function that takes one can fail with
/// `error.OutOfMemory`.
pub fn Completion(comptime T: type) type {
    return struct {
        context: ?*anyopaque,
        complete: *const fn (context: ?*anyopaque, result: Result) void,
        deinit: ?*const fn (context: ?*anyopaque) void = null,
        /// The queue whose dispatch runs `complete` and `deinit`, or null to
        /// run them on the library's threads. When the function that takes
        /// the completion fails, `deinit` runs before it returns instead, on
        /// the calling thread.
        queue: ?DeliveryQueue = null,

        const Self = @This();

        /// How the asynchronous work ended.
        pub const Result = struct {
            /// The work's value, or its error. The value is borrowed: it,
            /// with the text and lists that it holds, is valid only until
            /// `complete` returns. A list of values that decode their C form
            /// is decoded into memory of `std.heap.c_allocator`'s, which the
            /// binding frees then; when it runs out, the value is
            /// `error.Failed`.
            value: Error!T,
            /// The message that explains a failure, valid only until
            /// `complete` returns. Empty on success.
            message: []const u8,
        };

        /// The completion that calls `complete(context, result)` and, once
        /// last, `deinit(context)`.
        pub fn init(
            context: anytype,
            comptime complete: fn (@TypeOf(context), Result) void,
            comptime deinit: ?fn (@TypeOf(context)) void,
        ) Self {
            const Context = @TypeOf(context);
            const Erased = struct {
                fn erasedComplete(ptr: ?*anyopaque, result: Result) void {
                    complete(unerase(Context, ptr), result);
                }

                fn erasedDeinit(ptr: ?*anyopaque) void {
                    if (deinit) |function| function(unerase(Context, ptr));
                }
            };
            return .{
                .context = erase(context),
                .complete = Erased.erasedComplete,
                .deinit = if (deinit == null) null else Erased.erasedDeinit,
            };
        }

        /// Moves the completion into a C completion for the generated
        /// binding's call. Its user data owns the completion from then on:
        /// the C API releases it, or the caller with `releaseUserData` when
        /// the function that takes it fails.
        pub fn intoC(self: Self) Allocator.Error!c.mln_completion {
            return .{
                .size = @sizeOf(c.mln_completion),
                .callback = trampoline,
                .user_data = try userData(self),
                .release_user_data = releaseUserData,
                .queue = DeliveryQueue.handleOf(self.queue),
            };
        }

        fn trampoline(user_data: ?*anyopaque, raw: [*c]const c.mln_completion_result) callconv(.c) void {
            const self = callback(Self, user_data);
            const result: *const c.mln_completion_result = raw;
            const value = if (errorOf(result.status)) |err| err else completionValue(T, result);
            defer if (value) |decoded| freeCompletionValue(T, decoded) else |_| {};
            self.complete(self.context, .{ .value = value, .message = slice(result.diagnostic) });
        }
    };
}

/// The value of a completion that succeeded, from its items
/// (`mln_completion_result.value`): nothing for `void`, the one item or
/// null of an optional, a slice of every item for a slice but text, and
/// otherwise the one item (`itemOf`). A result without the value that the
/// function promises is `error.Failed`.
fn completionValue(comptime T: type, result: *const c.mln_completion_result) Error!T {
    if (T == void) return {};
    const data: ?[*]const u8 = @ptrCast(result.value);
    const count = result.value_count;
    const size = result.value_size;
    switch (@typeInfo(T)) {
        .optional => |optional| {
            if (count == 0) return null;
            return try decodeItem(optional.child, data orelse return error.Failed, size);
        },
        .pointer => |pointer| if (T != []const u8 and pointer.size == .slice) {
            const Item = pointer.child;
            if (count == 0) return &.{};
            const first = data orelse return error.Failed;
            if (!comptime decodes(Item)) {
                // The items are their C form, which no newer library grows.
                if (size != @sizeOf(Item)) return error.Failed;
                return @as([*]const Item, @ptrCast(@alignCast(first)))[0..count];
            }
            const decoded = std.heap.c_allocator.alloc(Item, count) catch return error.Failed;
            errdefer std.heap.c_allocator.free(decoded);
            for (decoded, 0..) |*item, index| item.* = try decodeItem(Item, first + index * size, size);
            return decoded;
        },
        else => {},
    }
    if (count < 1) return error.Failed;
    return decodeItem(T, data orelse return error.Failed, size);
}

/// Frees what `completionValue` decoded `value` into.
fn freeCompletionValue(comptime T: type, value: T) void {
    switch (@typeInfo(T)) {
        .pointer => |pointer| if (T != []const u8 and pointer.size == .slice and comptime decodes(pointer.child)) {
            if (value.len != 0) std.heap.c_allocator.free(value);
        },
        else => {},
    }
}

/// A handle to a JavaScript object of a browser's, which only the browser
/// build of the library takes.
pub const WebObject = enum(c.mln_web_object) {
    none = 0,
    _,
};

const testing = std.testing;

/// The C form of a test record, which a newer library's `Newer` extends.
const RawRecord = extern struct { size: u32, id: i64 };
const Newer = extern struct { record: RawRecord, extra: u64 };

const Record = struct {
    id: i64,

    pub fn fromC(raw: RawRecord) Record {
        return .{ .id = raw.id };
    }
};

/// Calls `completion` as the library would, with `count` items of `size`
/// bytes at `value`, then releases it.
fn completeWith(completion: anytype, value: ?*const anyopaque, size: usize, count: usize) !void {
    const raw = try completion.intoC();
    defer raw.release_user_data.?(raw.user_data);
    var result = std.mem.zeroes(c.mln_completion_result);
    result.size = @sizeOf(c.mln_completion_result);
    result.status = c.MLN_STATUS_OK;
    result.value = value;
    result.value_size = @intCast(size);
    result.value_count = count;
    raw.callback.?(raw.user_data, &result);
}

test "each error is its status's, and an unknown status fails" {
    var status: c.mln_status = -32;
    while (status <= 0) : (status += 1) {
        const err = errorOf(status);
        if (status != c.MLN_STATUS_NATIVE_ERROR and statusOf(err) == c.MLN_STATUS_NATIVE_ERROR) continue;
        try testing.expectEqual(status, statusOf(err));
    }
    try testing.expectEqual(@as(?Error, error.WrongThread), errorOf(c.MLN_STATUS_WRONG_THREAD));
    try testing.expectEqual(@as(?Error, error.Failed), errorOf(-99));
    try testing.expectEqual(@as(?Error, null), errorOf(c.MLN_STATUS_OK));
    try testing.expectEqual(c.MLN_STATUS_OK, statusOf(null));
}

test "a completion's optional value is its one item, or null for none" {
    const Seen = struct {
        calls: u32 = 0,
        id: ?i64 = null,

        fn complete(self: *@This(), result: Completion(?Record).Result) void {
            self.calls += 1;
            const value = result.value catch return;
            self.id = if (value) |record| record.id else null;
        }
    };
    var seen: Seen = .{};
    const one = Newer{ .record = .{ .size = @sizeOf(Newer), .id = 7 }, .extra = 1 };
    try completeWith(Completion(?Record).init(&seen, Seen.complete, null), &one, @sizeOf(Newer), 1);
    try testing.expectEqual(@as(?i64, 7), seen.id);
    try completeWith(Completion(?Record).init(&seen, Seen.complete, null), null, @sizeOf(Newer), 0);
    try testing.expectEqual(@as(?i64, null), seen.id);
    try testing.expectEqual(@as(u32, 2), seen.calls);
}

test "a completion's list steps through a newer library's larger items" {
    const Seen = struct {
        ids: [4]i64 = undefined,
        len: usize = 0,

        fn complete(self: *@This(), result: Completion([]const Record).Result) void {
            // The list is lent until this returns.
            const records = result.value catch return;
            for (records, 0..) |record, index| self.ids[index] = record.id;
            self.len = records.len;
        }
    };
    var seen: Seen = .{};
    const newer = [_]Newer{
        .{ .record = .{ .size = @sizeOf(Newer), .id = 7 }, .extra = 1 },
        .{ .record = .{ .size = @sizeOf(Newer), .id = 9 }, .extra = 2 },
    };
    try completeWith(Completion([]const Record).init(&seen, Seen.complete, null), &newer, @sizeOf(Newer), newer.len);
    try testing.expectEqualSlices(i64, &.{ 7, 9 }, seen.ids[0..seen.len]);
}

test "a completion's list of C values is the library's items, and text its view" {
    const Seen = struct {
        sum: u32 = 0,
        text: [8]u8 = undefined,
        length: usize = 0,

        fn completeCounts(self: *@This(), result: Completion([]const u32).Result) void {
            for (result.value catch return) |count| self.sum += count;
        }

        fn completeText(self: *@This(), result: Completion([]const u8).Result) void {
            const text = result.value catch return;
            @memcpy(self.text[0..text.len], text);
            self.length = text.len;
        }
    };
    var seen: Seen = .{};
    const counts = [_]u32{ 3, 4 };
    try completeWith(Completion([]const u32).init(&seen, Seen.completeCounts, null), &counts, @sizeOf(u32), 2);
    try testing.expectEqual(@as(u32, 7), seen.sum);
    const json = view("{}");
    try completeWith(Completion([]const u8).init(&seen, Seen.completeText, null), &json, @sizeOf(c.mln_buffer_view), 1);
    try testing.expectEqualStrings("{}", seen.text[0..seen.length]);
}

test "a lent list reads each item at its stride" {
    const newer = [_]Newer{
        .{ .record = .{ .size = @sizeOf(Newer), .id = 7 }, .extra = 1 },
        .{ .record = .{ .size = @sizeOf(Newer), .id = 9 }, .extra = 2 },
    };
    const list: Strided(Record) = .{ .items = &newer, .item_size = @sizeOf(Newer), .len = newer.len };
    try testing.expectEqual(@as(i64, 9), list.at(1).id);
}

test "a fixed list holds at most its capacity, and crosses as a C array" {
    const Levels = Fixed(u16, 4);
    try testing.expectError(error.Overflow, Levels.init(&.{ 1, 2, 3, 4, 5 }));
    const levels = try Levels.init(&.{ 3, 5 });
    const raw = levels.toC(u16);
    try testing.expectEqualSlices(u16, &.{ 3, 5, 0, 0 }, &raw);
    const back = Levels.fromC(&raw, 9);
    try testing.expectEqual(@as(usize, 4), back.len);
    try testing.expectEqualSlices(u16, &.{ 3, 5 }, back.slice()[0..2]);
}
