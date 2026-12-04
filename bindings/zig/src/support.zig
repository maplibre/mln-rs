//! The handwritten part of the Zig binding: errors and diagnostics, delivery
//! queues, completions, and the user data that carries a host's callbacks
//! through the C API. The generated binding, `maplibre_native`, imports it as
//! `support` and re-exports what hosts use.

const std = @import("std");
const Allocator = std.mem.Allocator;

const c = @import("c");

/// The errors of a call or of a completion, one for each failing
/// `mln_status`.
pub const Error = error{
    /// An argument is invalid, such as malformed JSON or a value out of range.
    InvalidArgument,
    /// The call doesn't fit the current state, such as releasing a runtime
    /// that still has maps.
    InvalidState,
    /// The call came from a thread that can't make it.
    WrongThread,
    /// The platform, the build, or the render target lacks the feature.
    Unsupported,
    /// The library or the platform hit an error, such as a failed graphics
    /// driver call. A status that this binding doesn't know is this error too.
    Failed,
    /// The work stopped before it finished, such as when its handle was
    /// released.
    Cancelled,
    /// Another call is still using the same object.
    Busy,
    /// The render target can't be drawn to anymore.
    TargetLost,
    /// Nothing has the given ID.
    NotFound,
    /// Something already has the given ID.
    AlreadyExists,
};

/// The error of a failing status, or null for `MLN_STATUS_OK`.
pub fn errorOf(status: c.mln_status) ?Error {
    return switch (status) {
        c.MLN_STATUS_OK => null,
        c.MLN_STATUS_INVALID_ARGUMENT => error.InvalidArgument,
        c.MLN_STATUS_INVALID_STATE => error.InvalidState,
        c.MLN_STATUS_WRONG_THREAD => error.WrongThread,
        c.MLN_STATUS_UNSUPPORTED => error.Unsupported,
        c.MLN_STATUS_CANCELLED => error.Cancelled,
        c.MLN_STATUS_BUSY => error.Busy,
        c.MLN_STATUS_TARGET_LOST => error.TargetLost,
        c.MLN_STATUS_NOT_FOUND => error.NotFound,
        c.MLN_STATUS_ALREADY_EXISTS => error.AlreadyExists,
        else => error.Failed,
    };
}

/// The status of an error, or `MLN_STATUS_OK` for null.
pub fn statusOf(err: ?Error) c.mln_status {
    const value = err orelse return c.MLN_STATUS_OK;
    return switch (value) {
        error.InvalidArgument => c.MLN_STATUS_INVALID_ARGUMENT,
        error.InvalidState => c.MLN_STATUS_INVALID_STATE,
        error.WrongThread => c.MLN_STATUS_WRONG_THREAD,
        error.Unsupported => c.MLN_STATUS_UNSUPPORTED,
        error.Failed => c.MLN_STATUS_NATIVE_ERROR,
        error.Cancelled => c.MLN_STATUS_CANCELLED,
        error.Busy => c.MLN_STATUS_BUSY,
        error.TargetLost => c.MLN_STATUS_TARGET_LOST,
        error.NotFound => c.MLN_STATUS_NOT_FOUND,
        error.AlreadyExists => c.MLN_STATUS_ALREADY_EXISTS,
    };
}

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

    fn intoC(self: Wake) Allocator.Error!c.mln_wake {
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
            /// The work's value, or its error. Text and lists that the value
            /// holds are valid only until `complete` returns.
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
            self.complete(self.context, .{
                .value = if (errorOf(result.status)) |err| err else completionValue(T, result),
                .message = slice(result.diagnostic),
            });
        }
    };
}

/// The value of a completion that succeeded: nothing for `void`, the value
/// of a type that decodes its C form with `fromC`, or else a value whose Zig
/// form is its C one. A result without the value that the function promises
/// is `error.Failed`.
fn completionValue(comptime T: type, result: *const c.mln_completion_result) Error!T {
    if (T == void) return {};
    const data = result.value orelse return error.Failed;
    if (result.value_count < 1) return error.Failed;
    switch (@typeInfo(T)) {
        .@"struct", .@"enum", .@"union" => if (@hasDecl(T, "fromC")) {
            const Raw = @typeInfo(@TypeOf(T.fromC)).@"fn".param_types[0].?;
            return T.fromC(@as(*const Raw, @ptrCast(@alignCast(data))).*);
        },
        else => {},
    }
    return @as(*const T, @ptrCast(@alignCast(data))).*;
}

/// A handle to a JavaScript object of a browser's, which only the browser
/// build of the library takes.
pub const WebObject = enum(c.mln_web_object) {
    none = 0,
    _,
};
