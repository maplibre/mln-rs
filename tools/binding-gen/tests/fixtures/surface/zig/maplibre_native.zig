//! MapLibre Native for Zig: the binding of mln-rs's C API.
//!
//! Generated from mln-rs's binding model by `binding-gen emit zig`; don't edit
//! it.
//!
//! The types and constants are declared here, and each module's free
//! functions in a namespace of its name, such as `logging`. An object holds
//! its C handle. A function that can fail returns an error of `Error` and
//! takes an optional `*Diagnostic` last, which receives the library's
//! message. Callbacks and completions run on the library's threads, or in the
//! dispatch of the `DeliveryQueue` that they name, on a thread of yours.

const std = @import("std");
const Allocator = std.mem.Allocator;

const c = @import("c");
const support = @import("support");

pub const Error = support.Error;
pub const Diagnostic = support.Diagnostic;
pub const DeliveryQueue = support.DeliveryQueue;
pub const Wake = support.Wake;
pub const Completion = support.Completion;
pub const WebObject = support.WebObject;
pub const Strided = support.Strided;
pub const checkVersion = support.checkVersion;

/// The most messages that wait for a `LogCallback`.
///
/// C: `MLN_MAX_QUEUED_MESSAGES`
pub const max_queued_messages: u32 = c.MLN_MAX_QUEUED_MESSAGES;

/// The severity of a log message.
///
/// A newer library can return values that this binding doesn't name.
///
/// C: `mln_log_severity`
pub const LogSeverity = enum(u32) {
    info = c.MLN_LOG_SEVERITY_INFO,
    warning = c.MLN_LOG_SEVERITY_WARNING,
    @"error" = c.MLN_LOG_SEVERITY_ERROR,
    _,
};

/// A set of `LogSeverity` values.
///
/// C: `mln_log_severity_flags`
pub const LogSeverities = packed struct(u32) {
    _0: u1 = 0,
    info: bool = false,
    warning: bool = false,
    @"error": bool = false,
    _4: u28 = 0,

    /// The severities that `logging.setCallback()` logs on a background thread.
    pub const default: LogSeverities = .{ .info = true, .warning = true };

    pub const all: LogSeverities = .{ .info = true, .warning = true, .@"error" = true };

    comptime {
        // Each bit and set is the C API's.
        std.debug.assert(@as(u32, @bitCast(LogSeverities{ .info = true })) == c.MLN_LOG_SEVERITY_FLAG_INFO);
        std.debug.assert(@as(u32, @bitCast(LogSeverities{ .warning = true })) == c.MLN_LOG_SEVERITY_FLAG_WARNING);
        std.debug.assert(@as(u32, @bitCast(LogSeverities{ .@"error" = true })) == c.MLN_LOG_SEVERITY_FLAG_ERROR);
        std.debug.assert(@as(u32, @bitCast(LogSeverities.default)) == c.MLN_LOG_SEVERITY_FLAG_DEFAULT);
        std.debug.assert(@as(u32, @bitCast(LogSeverities.all)) == c.MLN_LOG_SEVERITY_FLAG_ALL);
    }
};

/// Receives a log message, of the `max_queued_messages` that wait.
///
/// Threads:
/// Runs on the thread that logged the message.
///
/// `message` is valid only until the callback returns.
///
/// C: `mln_log_callback`
pub const LogCallback = struct {
    context: ?*anyopaque,
    log: *const fn (context: ?*anyopaque, severity: LogSeverity, code: ?i64, message: []const u8) void,
    /// Runs once, after the library's last call, or when the function that
    /// takes the callback fails.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The callback that calls `log` with `context` and, once last,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime log: fn (@TypeOf(context), LogSeverity, ?i64, []const u8) void,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) LogCallback {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedCall(ptr: ?*anyopaque, severity: LogSeverity, code: ?i64, message: []const u8) void {
                return log(support.unerase(Context, ptr), severity, code, message);
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(support.unerase(Context, ptr));
            }
        };
        return .{
            .context = support.erase(context),
            .log = Erased.erasedCall,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    fn trampoline(user_data: ?*anyopaque, severity: c.mln_log_severity, code: [*c]const i64, message: c.mln_buffer_view) callconv(.c) void {
        const self = support.callback(LogCallback, user_data);
        self.log(self.context, @fromBackingInt(severity), if (code == null) null else code.*, support.slice(message));
    }
};

/// A log handler, for `logging.setCallback()`.
///
/// C: `mln_log_handler`
pub const LogHandler = struct {
    /// The callback that the library calls.
    callback: LogCallback,
    /// The queue whose dispatch runs the callback and its `deinit`, or null to
    /// run them on the library's threads.
    queue: ?DeliveryQueue = null,
    /// The severities that also go to the platform's log; none sends
    /// `LogSeverities.all` nowhere else.
    platform_severities: LogSeverities,

    /// Moves the registration into a C registration for a call. Its user data,
    /// in memory of `std.heap.c_allocator`'s, owns the callback from then on:
    /// the C API releases it, or the caller with `support.releaseUserData`
    /// when the function that takes it fails.
    pub fn intoC(self: LogHandler) Allocator.Error!c.mln_log_handler {
        var raw = std.mem.zeroes(c.mln_log_handler);
        raw.size = @sizeOf(c.mln_log_handler);
        raw.platform_severities = @bitCast(self.platform_severities);
        raw.callback = LogCallback.trampoline;
        raw.user_data = try support.userData(self.callback);
        raw.release_user_data = support.releaseUserData;
        raw.queue = DeliveryQueue.handleOf(self.queue);
        return raw;
    }
};

/// Log messages from the library.
pub const logging = struct {
    /// Sends log messages to a handler.
    ///
    /// Errors:
    /// - `error.InvalidArgument` when `LogHandler.platform_severities` names
    ///   unknown bits.
    /// - `error.InvalidState` when `handler`'s queue was released.
    ///
    /// C: `mln_log_set_callback`
    pub fn setCallback(handler: LogHandler, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_handler = try handler.intoC();
        errdefer support.releaseUserData(raw_handler.user_data);
        try support.call(c.mln_log_set_callback, .{&raw_handler}, diagnostic);
    }

    /// Stops logging; `logging.reset()` is this one, and `runtime.reset()`
    /// another.
    ///
    /// C: `mln_logging_reset`
    pub fn reset() void {
        support.callInfallible("mln_logging_reset", c.mln_logging_reset, .{});
    }
};

/// The most zoom levels that `ZoomLevels` holds.
///
/// C: `MLN_MAX_ZOOM_LEVELS`
pub const max_zoom_levels: u32 = c.MLN_MAX_ZOOM_LEVELS;

/// What a runtime reports about itself.
///
/// C: `mln_runtime_info`
pub const RuntimeInfo = struct {
    map_count: u32,
    cache_path: ?[]const u8 = null,
    /// The runtime's cache database, as it is on disk.
    snapshot: []const u8,

    /// The C value of `self`.
    pub fn toC(self: RuntimeInfo) c.mln_runtime_info {
        var raw = std.mem.zeroes(c.mln_runtime_info);
        raw.size = @sizeOf(c.mln_runtime_info);
        raw.map_count = self.map_count;
        raw.cache_path = support.optionalView(self.cache_path);
        raw.snapshot = self.snapshot.ptr;
        raw.snapshot_size = self.snapshot.len;
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_runtime_info) RuntimeInfo {
        return .{
            .map_count = raw.map_count,
            .cache_path = support.optionalSlice(raw.cache_path),
            .snapshot = support.items(u8, raw.snapshot, raw.snapshot_size),
        };
    }
};

/// An offline region of a runtime's cache database.
///
/// C: `mln_region`
pub const Region = struct {
    id: i64,
    name: []const u8,

    /// The C value of `self`.
    pub fn toC(self: Region) c.mln_region {
        var raw = std.mem.zeroes(c.mln_region);
        raw.size = @sizeOf(c.mln_region);
        raw.id = self.id;
        raw.name = support.view(self.name);
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_region) Region {
        return .{
            .id = raw.id,
            .name = support.slice(raw.name),
        };
    }
};

/// The regions that one download fetched.
///
/// C: `mln_region_batch`
pub const RegionBatch = struct {
    regions: support.Strided(Region),

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_region_batch) RegionBatch {
        return .{
            .regions = .{ .items = raw.regions, .item_size = raw.region_size, .len = raw.region_count },
        };
    }
};

/// The zoom levels that a runtime downloads, at most `max_zoom_levels`.
///
/// C: `mln_zoom_levels`
pub const ZoomLevels = struct {
    levels: support.Fixed(u16, c.MLN_MAX_ZOOM_LEVELS),

    /// The C value of `self`.
    pub fn toC(self: ZoomLevels) c.mln_zoom_levels {
        var raw = std.mem.zeroes(c.mln_zoom_levels);
        raw.levels = self.levels.toC(u16);
        raw.level_count = self.levels.len;
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_zoom_levels) ZoomLevels {
        return .{
            .levels = .fromC(&raw.levels, raw.level_count),
        };
    }
};

/// A maintenance action on a runtime's cache database.
///
/// A newer library can return values that this binding doesn't name.
///
/// C: `mln_cache_database_operation`
pub const CacheDatabaseOperation = enum(u32) {
    /// Deletes the ambient cache.
    clear = c.MLN_CACHE_DATABASE_OPERATION_CLEAR,
    reset = c.MLN_CACHE_DATABASE_OPERATION_RESET,
    _,
};

/// A registry of plugins.
///
/// C: `mln_registry`
pub const Registry = struct {
    /// The C API's handle.
    handle: c.mln_registry,

    /// Loads the plugins at `path`, which the registry holds once it's ready.
    ///
    /// Returns the new object at once; `completion` runs once it's ready.
    ///
    /// C: `mln_registry_load`
    pub fn load(path: []const u8, completion: Completion(void), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!Registry {
        var out: c.mln_registry = 0;
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_registry_load, .{ support.view(path), &out, &raw_completion }, diagnostic);
        return .{ .handle = out };
    }

    /// Releases the registry.
    ///
    /// C: `mln_registry_release`
    pub fn deinit(self: Registry) void {
        c.mln_registry_release(self.handle);
    }
};

/// A view of a runtime's cache database, which stays open while the view lives.
///
/// C: `mln_cache_view`
pub const CacheView = struct {
    /// The C API's handle.
    handle: c.mln_cache_view,

    /// Releases the cache view.
    ///
    /// Once the runtime's last view ends, the runtime can close its cache
    /// database.
    ///
    /// C: `mln_runtime_cache_view_end`
    pub fn deinit(self: CacheView) void {
        c.mln_runtime_cache_view_end(self.handle);
    }
};

/// A runtime, which owns maps and their resources.
///
/// C: `mln_runtime`
pub const Runtime = struct {
    /// The C API's handle.
    handle: c.mln_runtime,

    /// Creates a runtime.
    ///
    /// C: `mln_runtime_new`
    pub fn new(allocator: Allocator, options: RuntimeOptions, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!Runtime {
        var arena_state: std.heap.ArenaAllocator = .init(allocator);
        defer arena_state.deinit();
        const arena = arena_state.allocator();
        const raw_options = try options.toC(arena);
        var out: c.mln_runtime = 0;
        try support.call(c.mln_runtime_new, .{ &raw_options, &out }, diagnostic);
        return .{ .handle = out };
    }

    /// Releases the runtime once its maps are gone.
    ///
    /// Errors:
    /// - `error.InvalidState` when the runtime still has maps.
    ///
    /// C: `mln_runtime_release`
    pub fn release(self: Runtime, completion: Completion(void), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_runtime_release, .{ self.handle, &raw_completion }, diagnostic);
    }

    /// Releases the runtime in the background.
    ///
    /// C: `mln_runtime_dispose`
    pub fn dispose(self: Runtime, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_dispose, .{self.handle}, diagnostic);
    }

    /// Runs a `CacheDatabaseOperation` on the runtime's database.
    ///
    /// Completion errors:
    /// - `error.Unsupported` when the runtime has no
    ///   `RuntimeOptions.cache_path`.
    ///
    /// C: `mln_runtime_run_cache_database_operation`
    pub fn runCacheDatabaseOperation(self: Runtime, operation: CacheDatabaseOperation, completion: Completion(void), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_runtime_run_cache_database_operation, .{ self.handle, @backingInt(operation), &raw_completion }, diagnostic);
    }

    /// Measures the runtime's cache database, in bytes.
    ///
    /// C: `mln_runtime_get_cache_size`
    pub fn getCacheSize(self: Runtime, completion: Completion(u64), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_runtime_get_cache_size, .{ self.handle, &raw_completion }, diagnostic);
    }

    /// Reads the runtime's info; see `Runtime.dispose()`.
    ///
    /// The result borrows its text, bytes and lists from the library until the
    /// next call of this function on `self`, from any thread, or until `self`
    /// is released, so make one such call at a time.
    ///
    /// C: `mln_runtime_get_info`
    pub fn getInfo(self: Runtime) RuntimeInfo {
        var out = std.mem.zeroes(c.mln_runtime_info);
        out.size = @sizeOf(c.mln_runtime_info);
        support.callInfallible("mln_runtime_get_info", c.mln_runtime_get_info, .{ self.handle, &out });
        return RuntimeInfo.fromC(out);
    }

    /// Reads the runtime's info once its pending commands have run.
    ///
    /// Completion errors:
    /// - `error.Cancelled` when the runtime is released first.
    ///
    /// C: `mln_runtime_read_info`
    pub fn readInfo(self: Runtime, completion: Completion(RuntimeInfo), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_runtime_read_info, .{ self.handle, &raw_completion }, diagnostic);
    }

    /// Replaces the runtime's cache database with a `RuntimeInfo.snapshot`.
    ///
    /// C: `mln_runtime_restore`
    pub fn restore(self: Runtime, snapshot: []const u8, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_restore, .{ self.handle, snapshot.ptr, snapshot.len }, diagnostic);
    }

    /// Names the runtime in its log messages, and shares `registry`'s plugins.
    ///
    /// C: `mln_runtime_set_label`
    pub fn setLabel(self: Runtime, label: []const u8, registry: Registry, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_set_label, .{ self.handle, support.view(label), registry.handle }, diagnostic);
    }

    /// Hands the runtime's maps to `other` and releases the runtime.
    ///
    /// The call retires `self` and `other` whatever it returns.
    ///
    /// C: `mln_runtime_merge_into`
    pub fn mergeInto(self: Runtime, other: Runtime, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_merge_into, .{ self.handle, other.handle }, diagnostic);
    }

    /// Opens a view of the runtime's cache database.
    ///
    /// The caller deinits the result.
    ///
    /// C: `mln_runtime_begin_cache_view`
    pub fn beginCacheView(self: Runtime, diagnostic: ?*Diagnostic) Error!CacheView {
        var out: c.mln_cache_view = 0;
        try support.call(c.mln_runtime_begin_cache_view, .{ self.handle, &out }, diagnostic);
        return .{ .handle = out };
    }

    /// Takes over `registry`'s plugins, if there is one.
    ///
    /// The call retires `registry` whatever it returns.
    ///
    /// C: `mln_runtime_take`
    pub fn take(self: Runtime, registry: ?Registry, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_take, .{ self.handle, if (registry) |value| value.handle else 0 }, diagnostic);
    }

    /// Creates a map on `surface`, a union of another module.
    ///
    /// The caller deinits the result.
    ///
    /// C: `mln_runtime_create_map`
    pub fn createMap(self: Runtime, surface: Surface, diagnostic: ?*Diagnostic) Error!Map {
        const raw_surface = surface.toC();
        var out: c.mln_map = 0;
        try support.call(c.mln_runtime_create_map, .{ self.handle, &raw_surface, &out }, diagnostic);
        return .{ .handle = out };
    }

    /// Filters the runtime's requests.
    ///
    /// C: `mln_runtime_set_request_filter`
    pub fn setRequestFilter(self: Runtime, allocator: Allocator, handler: RequestHandler, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        var arena_state: std.heap.ArenaAllocator = .init(allocator);
        defer arena_state.deinit();
        const arena = arena_state.allocator();
        const raw_handler = try handler.intoC(arena);
        errdefer support.releaseUserData(raw_handler.user_data);
        try support.call(c.mln_runtime_set_request_filter, .{ self.handle, &raw_handler }, diagnostic);
    }

    /// Creates work as `HostWork.new()` does, whose requests a filter checks
    /// until the work ends.
    ///
    /// Errors:
    /// - `error.InvalidArgument` when `services` is the largest count, which no
    ///   service can count past.
    ///
    /// The caller disposes of the result.
    ///
    /// C: `mln_runtime_create_work`
    pub fn createWork(self: Runtime, allocator: Allocator, services: u32, handler: RequestHandler, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!HostWork {
        var arena_state: std.heap.ArenaAllocator = .init(allocator);
        defer arena_state.deinit();
        const arena = arena_state.allocator();
        const raw_handler = try handler.intoC(arena);
        errdefer support.releaseUserData(raw_handler.user_data);
        var out: c.mln_host_work = 0;
        try support.call(c.mln_runtime_create_work, .{ self.handle, services, &raw_handler, &out }, diagnostic);
        return .{ .handle = out };
    }

    /// Adds headers to the runtime's requests.
    ///
    /// C: `mln_runtime_set_header_source`
    pub fn setHeaderSource(self: Runtime, allocator: Allocator, source: HeaderSourcing, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        var arena_state: std.heap.ArenaAllocator = .init(allocator);
        defer arena_state.deinit();
        const arena = arena_state.allocator();
        const raw_source = try source.intoC(arena);
        errdefer support.releaseUserData(raw_source.user_data);
        try support.call(c.mln_runtime_set_header_source, .{ self.handle, &raw_source }, diagnostic);
    }

    /// Prefetches tiles as `PrefetchOptions` say.
    ///
    /// C: `mln_runtime_prefetch`
    pub fn prefetch(self: Runtime, options: PrefetchOptions, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        var raw_options = options.toC();
        var raw_options_picker: c.mln_priority_picking = undefined;
        if (options.picker) |registration| {
            raw_options_picker = try registration.intoC();
            raw_options.picker = &raw_options_picker;
        }
        errdefer if (raw_options.picker != null) support.releaseUserData(raw_options_picker.user_data);
        try support.call(c.mln_runtime_prefetch, .{ self.handle, &raw_options }, diagnostic);
    }

    /// Watches the runtime's cache as `WatchOptions` say.
    ///
    /// C: `mln_runtime_watch`
    pub fn watch(self: Runtime, options: WatchOptions, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        var raw_options = options.toC();
        if (options.wake) |wake| raw_options.wake = try wake.intoC();
        errdefer support.releaseUserData(raw_options.wake.user_data);
        try support.call(c.mln_runtime_watch, .{ self.handle, &raw_options }, diagnostic);
    }

    /// Rewrites the URLs of the runtime's requests.
    ///
    /// C: `mln_runtime_set_url_rewriter`
    pub fn setUrlRewriter(self: Runtime, allocator: Allocator, rewriting: UrlRewriting, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        var arena_state: std.heap.ArenaAllocator = .init(allocator);
        defer arena_state.deinit();
        const arena = arena_state.allocator();
        const raw_rewriting = try rewriting.intoC(arena);
        errdefer support.releaseUserData(raw_rewriting.user_data);
        try support.call(c.mln_runtime_set_url_rewriter, .{ self.handle, &raw_rewriting }, diagnostic);
    }

    /// Asks about each of the runtime's requests.
    ///
    /// Errors:
    /// - `error.InvalidState` when `questioner`'s queue was released.
    ///
    /// C: `mln_runtime_set_request_callback`
    pub fn setRequestCallback(self: Runtime, questioner: RequestQuestioner, diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_questioner = try questioner.intoC();
        errdefer support.releaseUserData(raw_questioner.user_data);
        try support.call(c.mln_runtime_set_request_callback, .{ self.handle, &raw_questioner }, diagnostic);
    }

    /// Sends the runtime's events to a handler.
    ///
    /// Errors:
    /// - `error.InvalidState` when `handler`'s queue was released.
    ///
    /// `completion` may be null when the caller doesn't need the result.
    ///
    /// C: `mln_runtime_set_event_handler`
    pub fn setEventHandler(self: Runtime, handler: RuntimeEventHandler, completion: ?Completion(void), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_handler = try handler.intoC();
        errdefer support.releaseUserData(raw_handler.user_data);
        const raw_completion = if (completion) |value| try value.intoC() else null;
        errdefer if (raw_completion) |raw| support.releaseUserData(raw.user_data);
        try support.call(c.mln_runtime_set_event_handler, .{ self.handle, &raw_handler, if (raw_completion) |*raw| raw else null }, diagnostic);
    }

    /// Stops sending the runtime's events.
    ///
    /// `completion` may be null when the caller doesn't need the result.
    ///
    /// C: `mln_runtime_clear_event_handler`
    pub fn clearEventHandler(self: Runtime, completion: ?Completion(void), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = if (completion) |value| try value.intoC() else null;
        errdefer if (raw_completion) |raw| support.releaseUserData(raw.user_data);
        try support.call(c.mln_runtime_clear_event_handler, .{ self.handle, if (raw_completion) |*raw| raw else null }, diagnostic);
    }

    /// Limits the runtime's cache database to `bytes`.
    ///
    /// `completion` may be null when the caller doesn't need the result.
    ///
    /// C: `mln_runtime_set_cache_limit`
    pub fn setCacheLimit(self: Runtime, bytes: u64, completion: ?Completion(void), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = if (completion) |value| try value.intoC() else null;
        errdefer if (raw_completion) |raw| support.releaseUserData(raw.user_data);
        try support.call(c.mln_runtime_set_cache_limit, .{ self.handle, bytes, if (raw_completion) |*raw| raw else null }, diagnostic);
    }

    /// Finds the region named `name`, if there is one.
    ///
    /// C: `mln_runtime_find_region`
    pub fn findRegion(self: Runtime, name: []const u8, completion: Completion(?Region), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_runtime_find_region, .{ self.handle, support.view(name), &raw_completion }, diagnostic);
    }

    /// Lists the runtime's regions once its pending commands have run.
    ///
    /// C: `mln_runtime_list_regions`
    pub fn listRegions(self: Runtime, completion: Completion([]const Region), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_runtime_list_regions, .{ self.handle, &raw_completion }, diagnostic);
    }

    /// Reads the runtime's settings, as JSON.
    ///
    /// C: `mln_runtime_read_settings`
    pub fn readSettings(self: Runtime, completion: Completion([]const u8), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_runtime_read_settings, .{ self.handle, &raw_completion }, diagnostic);
    }

    /// The regions that the runtime knows of now.
    ///
    /// The result borrows its text, bytes and lists from the library until the
    /// next call of this function on `self`, from any thread, or until `self`
    /// is released, so make one such call at a time.
    ///
    /// C: `mln_runtime_regions`
    pub fn regions(self: Runtime) support.Strided(Region) {
        var out = std.mem.zeroes(c.mln_region_list);
        out.size = @sizeOf(c.mln_region_list);
        support.callInfallible("mln_runtime_regions", c.mln_runtime_regions, .{ self.handle, &out });
        return .fromList(out);
    }

    /// The regions that the runtime's last download fetched.
    ///
    /// The result borrows its text, bytes and lists from the library until the
    /// next call of this function on `self`, from any thread, or until `self`
    /// is released, so make one such call at a time.
    ///
    /// C: `mln_runtime_get_last_batch`
    pub fn getLastBatch(self: Runtime) RegionBatch {
        var out = std.mem.zeroes(c.mln_region_batch);
        support.callInfallible("mln_runtime_get_last_batch", c.mln_runtime_get_last_batch, .{ self.handle, &out });
        return RegionBatch.fromC(out);
    }

    /// The zoom levels that the runtime downloads.
    ///
    /// C: `mln_runtime_get_zoom_levels`
    pub fn getZoomLevels(self: Runtime) ZoomLevels {
        var out = std.mem.zeroes(c.mln_zoom_levels);
        support.callInfallible("mln_runtime_get_zoom_levels", c.mln_runtime_get_zoom_levels, .{ self.handle, &out });
        return ZoomLevels.fromC(out);
    }

    /// Downloads `levels` from now on.
    ///
    /// C: `mln_runtime_download_zoom_levels`
    pub fn downloadZoomLevels(self: Runtime, levels: ZoomLevels, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_download_zoom_levels, .{ self.handle, levels.toC() }, diagnostic);
    }

    /// The size of each region of `ids` in the cache database, in bytes.
    ///
    /// `sizes` holds as many values as `ids`, which the call writes.
    ///
    /// C: `mln_runtime_measure_regions`
    pub fn measureRegions(self: Runtime, ids: []const i64, sizes: []u64, diagnostic: ?*Diagnostic) Error!void {
        if (sizes.len != ids.len) return error.InvalidArgument;
        try support.call(c.mln_runtime_measure_regions, .{ self.handle, @as([*c]const i64, @ptrCast(ids.ptr)), ids.len, @as([*c]u64, @ptrCast(sizes.ptr)) }, diagnostic);
    }

    /// Makes a request of `url`, which the runtime's `UrlRewriter` rewrites,
    /// its `RequestFilter` allows or not, with the headers of its
    /// `HeaderSource`, and which its `RequestCallback` asks about.
    ///
    /// Errors:
    /// - `error.NotFound` when the filter doesn't allow the request.
    ///
    /// C: `mln_runtime_request`
    pub fn request(self: Runtime, url: []const u8, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_request, .{ self.handle, support.view(url) }, diagnostic);
    }

    /// Sets the least severity that the runtime's maps log.
    ///
    /// C: `mln_runtime_set_log_severity`
    pub fn setLogSeverity(self: Runtime, severity: LogSeverity, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_runtime_set_log_severity, .{ self.handle, @backingInt(severity) }, diagnostic);
    }
};

/// The settings of a new runtime.
///
/// C: `mln_runtime_options`
pub const RuntimeOptions = struct {
    /// The cache database's path, or none for no cache.
    cache_path: ?[]const u8 = null,
    registry: ?Registry = null,
    maximum_cache_size: ?u64 = null,
    tags: []const []const u8 = &.{},
    statuses: []const u32 = &.{},
    stretch_x: []const f32 = &.{},

    /// The C value of `self`, whose lists are in memory of `arena`'s.
    pub fn toC(self: RuntimeOptions, arena: Allocator) Allocator.Error!c.mln_runtime_options {
        var raw = std.mem.zeroes(c.mln_runtime_options);
        raw.size = @sizeOf(c.mln_runtime_options);
        raw.cache_path = support.optionalView(self.cache_path);
        raw.registry = if (self.registry) |value| value.handle else 0;
        if (self.maximum_cache_size) |value| {
            raw.fields |= c.MLN_RUNTIME_OPTION_MAXIMUM_CACHE_SIZE;
            raw.maximum_cache_size = value;
        }
        const c_tags = try arena.alloc(c.mln_buffer_view, self.tags.len);
        for (self.tags, c_tags) |item, *out| out.* = support.view(item);
        raw.tags = c_tags.ptr;
        raw.tag_count = c_tags.len;
        raw.statuses = @ptrCast(self.statuses.ptr);
        raw.status_count = self.statuses.len;
        raw.stretch_x = @ptrCast(self.stretch_x.ptr);
        raw.stretch_x_count = self.stretch_x.len;
        return raw;
    }
};

/// Decides whether a request may go to the network.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// C: `mln_request_filter`
pub const RequestFilter = struct {
    context: ?*anyopaque,
    /// A request's URL; the result is whether the request may go.
    allows: *const fn (context: ?*anyopaque, url: []const u8) bool,
    /// Runs once, after the library's last call, or when the function that
    /// takes the callback fails.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The callback that calls `allows` with `context` and, once last,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime allows: fn (@TypeOf(context), []const u8) bool,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) RequestFilter {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedCall(ptr: ?*anyopaque, url: []const u8) bool {
                return allows(support.unerase(Context, ptr), url);
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(support.unerase(Context, ptr));
            }
        };
        return .{
            .context = support.erase(context),
            .allows = Erased.erasedCall,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    fn trampoline(user_data: ?*anyopaque, url: c.mln_buffer_view, out_result: [*c]bool) callconv(.c) c.mln_status {
        const self = support.callback(RequestFilter, user_data);
        out_result.* = self.allows(self.context, support.slice(url));
        return c.MLN_STATUS_OK;
    }
};

/// A request filter, for `Runtime.setRequestFilter()`.
///
/// C: `mln_request_handler`
pub const RequestHandler = struct {
    /// The callback that the library calls, or null for the rules that follow,
    /// which stand in for it.
    callback: ?RequestFilter = null,
    allowed_hosts: []const []const u8 = &.{},

    /// Moves the registration into a C registration for a call. Its user data,
    /// in memory of `std.heap.c_allocator`'s, owns the callback from then on:
    /// the C API releases it, or the caller with `support.releaseUserData`
    /// when the function that takes it fails.
    pub fn intoC(self: RequestHandler, arena: Allocator) Allocator.Error!c.mln_request_handler {
        var raw = std.mem.zeroes(c.mln_request_handler);
        raw.size = @sizeOf(c.mln_request_handler);
        if (self.callback) |callback| {
            raw.callback = RequestFilter.trampoline;
            raw.user_data = try support.userData(callback);
            raw.release_user_data = support.releaseUserData;
            return raw;
        }
        const c_allowed_hosts = try arena.alloc(c.mln_buffer_view, self.allowed_hosts.len);
        for (self.allowed_hosts, c_allowed_hosts) |item, *out| out.* = support.view(item);
        raw.allowed_hosts = c_allowed_hosts.ptr;
        raw.allowed_host_count = c_allowed_hosts.len;
        return raw;
    }
};

/// Picks a tile's priority, which only a host that can run its code on a
/// library thread gives.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// C: `mln_priority_picker`
pub const PriorityPicker = struct {
    context: ?*anyopaque,
    /// A tile's URL; the result is its priority.
    priority: *const fn (context: ?*anyopaque, url: []const u8) u32,
    /// Runs once, after the library's last call, or when the function that
    /// takes the callback fails.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The callback that calls `priority` with `context` and, once last,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime priority: fn (@TypeOf(context), []const u8) u32,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) PriorityPicker {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedCall(ptr: ?*anyopaque, url: []const u8) u32 {
                return priority(support.unerase(Context, ptr), url);
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(support.unerase(Context, ptr));
            }
        };
        return .{
            .context = support.erase(context),
            .priority = Erased.erasedCall,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    fn trampoline(user_data: ?*anyopaque, url: c.mln_buffer_view, out_result: [*c]u32) callconv(.c) c.mln_status {
        const self = support.callback(PriorityPicker, user_data);
        out_result.* = self.priority(self.context, support.slice(url));
        return c.MLN_STATUS_OK;
    }
};

/// A priority picker, for `PrefetchOptions.picker`.
///
/// C: `mln_priority_picking`
pub const PriorityPicking = struct {
    /// The callback that the library calls.
    callback: PriorityPicker,

    /// Moves the registration into a C registration for a call. Its user data,
    /// in memory of `std.heap.c_allocator`'s, owns the callback from then on:
    /// the C API releases it, or the caller with `support.releaseUserData`
    /// when the function that takes it fails.
    pub fn intoC(self: PriorityPicking) Allocator.Error!c.mln_priority_picking {
        var raw = std.mem.zeroes(c.mln_priority_picking);
        raw.size = @sizeOf(c.mln_priority_picking);
        raw.callback = PriorityPicker.trampoline;
        raw.user_data = try support.userData(self.callback);
        raw.release_user_data = support.releaseUserData;
        return raw;
    }
};

/// How a runtime prefetches tiles.
///
/// C: `mln_prefetch_options`
pub const PrefetchOptions = struct {
    /// What picks each tile's priority, or none for the order of requests.
    picker: ?PriorityPicking = null,
    /// The most tiles to prefetch.
    limit: ?u32 = null,

    /// The C value of `self`.
    pub fn toC(self: PrefetchOptions) c.mln_prefetch_options {
        var raw = std.mem.zeroes(c.mln_prefetch_options);
        raw.size = @sizeOf(c.mln_prefetch_options);
        if (self.limit) |value| {
            raw.fields |= c.MLN_PREFETCH_OPTION_LIMIT;
            raw.limit = value;
        }
        return raw;
    }
};

/// How a runtime tells its host that its cache changed.
///
/// C: `mln_watch_options`
pub const WatchOptions = struct {
    /// What the runtime calls once the cache changes.
    wake: ?Wake = null,
    /// The least time between two calls, in milliseconds.
    interval: ?u32 = null,

    /// The C value of `self`.
    pub fn toC(self: WatchOptions) c.mln_watch_options {
        var raw = std.mem.zeroes(c.mln_watch_options);
        raw.size = @sizeOf(c.mln_watch_options);
        if (self.interval) |value| {
            raw.fields |= c.MLN_WATCH_OPTION_INTERVAL;
            raw.interval = value;
        }
        return raw;
    }
};

/// Adds headers to a request before it goes out.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// The result needs to stay valid only until the callback returns.
///
/// C: `mln_header_source`
pub const HeaderSource = struct {
    context: ?*anyopaque,
    /// A request's URL; the result is the headers to add.
    headers: *const fn (context: ?*anyopaque, url: []const u8) []const RequestHeader,
    /// Runs once, after the library's last call, or when the function that
    /// takes the callback fails.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The callback that calls `headers` with `context` and, once last,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime headers: fn (@TypeOf(context), []const u8) []const RequestHeader,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) HeaderSource {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedCall(ptr: ?*anyopaque, url: []const u8) []const RequestHeader {
                return headers(support.unerase(Context, ptr), url);
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(support.unerase(Context, ptr));
            }
        };
        return .{
            .context = support.erase(context),
            .headers = Erased.erasedCall,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    fn trampoline(user_data: ?*anyopaque, url: c.mln_buffer_view, out_response: ?*c.mln_header_source_response) callconv(.c) c.mln_status {
        const self = support.callback(HeaderSource, user_data);
        const result = self.headers(self.context, support.slice(url));
        for (result) |item| {
            const raw = item.toC();
            const status = c.mln_header_source_response_push(out_response, &raw, null);
            if (status != c.MLN_STATUS_OK) return status;
        }
        return c.MLN_STATUS_OK;
    }
};

/// A header of a request.
///
/// C: `mln_request_header`
pub const RequestHeader = struct {
    name: []const u8,
    value: []const u8,

    /// The C value of `self`.
    pub fn toC(self: RequestHeader) c.mln_request_header {
        var raw = std.mem.zeroes(c.mln_request_header);
        raw.name = support.view(self.name);
        raw.value = support.view(self.value);
        return raw;
    }
};

/// A header source, for `Runtime.setHeaderSource()`.
///
/// C: `mln_header_sourcing`
pub const HeaderSourcing = struct {
    /// The callback that the library calls, or null for the rules that follow,
    /// which stand in for it.
    callback: ?HeaderSource = null,
    /// The headers, in order.
    headers: []const RequestHeader = &.{},

    /// Moves the registration into a C registration for a call. Its user data,
    /// in memory of `std.heap.c_allocator`'s, owns the callback from then on:
    /// the C API releases it, or the caller with `support.releaseUserData`
    /// when the function that takes it fails.
    pub fn intoC(self: HeaderSourcing, arena: Allocator) Allocator.Error!c.mln_header_sourcing {
        var raw = std.mem.zeroes(c.mln_header_sourcing);
        raw.size = @sizeOf(c.mln_header_sourcing);
        if (self.callback) |callback| {
            raw.callback = HeaderSource.trampoline;
            raw.user_data = try support.userData(callback);
            raw.release_user_data = support.releaseUserData;
            return raw;
        }
        const c_headers = try arena.alloc(c.mln_request_header, self.headers.len);
        for (self.headers, c_headers) |item, *out| out.* = item.toC();
        raw.headers = c_headers.ptr;
        raw.header_count = c_headers.len;
        return raw;
    }
};

/// Rewrites a request's URL before it goes out.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// The result needs to stay valid only until the callback returns.
///
/// C: `mln_url_rewriter`
pub const UrlRewriter = struct {
    context: ?*anyopaque,
    /// A request's URL; the result is the URL to load instead, or none to keep
    /// it.
    rewrite: *const fn (context: ?*anyopaque, url: []const u8) ?[]const u8,
    /// Runs once, after the library's last call, or when the function that
    /// takes the callback fails.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The callback that calls `rewrite` with `context` and, once last,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime rewrite: fn (@TypeOf(context), []const u8) ?[]const u8,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) UrlRewriter {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedCall(ptr: ?*anyopaque, url: []const u8) ?[]const u8 {
                return rewrite(support.unerase(Context, ptr), url);
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(support.unerase(Context, ptr));
            }
        };
        return .{
            .context = support.erase(context),
            .rewrite = Erased.erasedCall,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    fn trampoline(user_data: ?*anyopaque, url: c.mln_buffer_view, out_response: ?*c.mln_url_rewriter_response) callconv(.c) c.mln_status {
        const self = support.callback(UrlRewriter, user_data);
        const value = self.rewrite(self.context, support.slice(url));
        const raw = support.optionalView(value);
        const status = c.mln_url_rewriter_response_set(out_response, raw, null);
        if (status != c.MLN_STATUS_OK) return status;
        return c.MLN_STATUS_OK;
    }
};

/// A query parameter that a `RewriteRule` adds to a URL.
///
/// C: `mln_query_parameter`
pub const QueryParameter = struct {
    name: []const u8,
    value: []const u8,

    /// The C value of `self`.
    pub fn toC(self: QueryParameter) c.mln_query_parameter {
        var raw = std.mem.zeroes(c.mln_query_parameter);
        raw.name = support.view(self.name);
        raw.value = support.view(self.value);
        return raw;
    }
};

/// Query parameters to add to the URLs that start with a prefix.
///
/// C: `mln_rewrite_rule`
pub const RewriteRule = struct {
    /// The start of the URLs to rewrite, as `https://example.com/` covers
    /// `https://example.com/*`.
    prefix: []const u8,
    /// The parameters, in order.
    parameters: []const QueryParameter,

    /// The C value of `self`, whose lists are in memory of `arena`'s.
    pub fn toC(self: RewriteRule, arena: Allocator) Allocator.Error!c.mln_rewrite_rule {
        var raw = std.mem.zeroes(c.mln_rewrite_rule);
        raw.size = @sizeOf(c.mln_rewrite_rule);
        raw.prefix = support.view(self.prefix);
        const c_parameters = try arena.alloc(c.mln_query_parameter, self.parameters.len);
        for (self.parameters, c_parameters) |item, *out| out.* = item.toC();
        raw.parameters = c_parameters.ptr;
        raw.parameter_count = c_parameters.len;
        return raw;
    }
};

/// A URL rewriter, for `Runtime.setUrlRewriter()`.
///
/// C: `mln_url_rewriting`
pub const UrlRewriting = struct {
    /// The callback that the library calls, or null for the rules that follow,
    /// which stand in for it.
    callback: ?UrlRewriter = null,
    rules: []const RewriteRule = &.{},

    /// Moves the registration into a C registration for a call. Its user data,
    /// in memory of `std.heap.c_allocator`'s, owns the callback from then on:
    /// the C API releases it, or the caller with `support.releaseUserData`
    /// when the function that takes it fails.
    pub fn intoC(self: UrlRewriting, arena: Allocator) Allocator.Error!c.mln_url_rewriting {
        var raw = std.mem.zeroes(c.mln_url_rewriting);
        raw.size = @sizeOf(c.mln_url_rewriting);
        if (self.callback) |callback| {
            raw.callback = UrlRewriter.trampoline;
            raw.user_data = try support.userData(callback);
            raw.release_user_data = support.releaseUserData;
            return raw;
        }
        const c_rules = try arena.alloc(c.mln_rewrite_rule, self.rules.len);
        for (self.rules, c_rules) |item, *out| out.* = try item.toC(arena);
        raw.rules = c_rules.ptr;
        raw.rule_count = c_rules.len;
        raw.rule_size = @sizeOf(c.mln_rewrite_rule);
        return raw;
    }
};

/// A question about a request, which its host answers, or drops for the default
/// answer: the request goes ahead.
///
/// C: `mln_request_question`
pub const RequestQuestion = struct {
    /// The C API's handle.
    handle: c.mln_request_question,

    /// Stops the request.
    ///
    /// C: `mln_request_question_block`
    pub fn block(self: RequestQuestion, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_request_question_block, .{self.handle}, diagnostic);
    }

    /// Releases the request question.
    ///
    /// C: `mln_request_question_release`
    pub fn deinit(self: RequestQuestion) void {
        c.mln_request_question_release(self.handle);
    }
};

/// What a `RequestCallback` learns of a request.
///
/// C: `mln_request_info`
pub const RequestInfo = struct {
    url: []const u8,
    /// The zoom levels that the runtime downloads.
    levels: ZoomLevels,

    /// The C value of `self`.
    pub fn toC(self: RequestInfo) c.mln_request_info {
        var raw = std.mem.zeroes(c.mln_request_info);
        raw.size = @sizeOf(c.mln_request_info);
        raw.url = support.view(self.url);
        raw.levels = self.levels.toC();
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_request_info) RequestInfo {
        return .{
            .url = support.slice(raw.url),
            .levels = ZoomLevels.fromC(raw.levels),
        };
    }
};

/// Asks about each request before it goes out.
///
/// `source` is valid only until the callback returns.
///
/// The callback owns `question` and releases it once done.
///
/// C: `mln_request_callback`
pub const RequestCallback = struct {
    context: ?*anyopaque,
    ask: *const fn (context: ?*anyopaque, info: RequestInfo, question: RequestQuestion, source: Runtime) void,
    /// Runs once, after the library's last call, or when the function that
    /// takes the callback fails.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The callback that calls `ask` with `context` and, once last,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime ask: fn (@TypeOf(context), RequestInfo, RequestQuestion, Runtime) void,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) RequestCallback {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedCall(ptr: ?*anyopaque, info: RequestInfo, question: RequestQuestion, source: Runtime) void {
                return ask(support.unerase(Context, ptr), info, question, source);
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(support.unerase(Context, ptr));
            }
        };
        return .{
            .context = support.erase(context),
            .ask = Erased.erasedCall,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    fn trampoline(user_data: ?*anyopaque, info: [*c]const c.mln_request_info, question: c.mln_request_question, source: c.mln_runtime) callconv(.c) void {
        const self = support.callback(RequestCallback, user_data);
        self.ask(self.context, RequestInfo.fromC(info.*), .{ .handle = question }, .{ .handle = source });
    }
};

/// A runtime's request questioner, for `Runtime.setRequestCallback()`, whose
/// callback is none to stop asking.
///
/// C: `mln_request_questioner`
pub const RequestQuestioner = struct {
    /// The callback that the library calls, or null for none.
    callback: ?RequestCallback = null,
    /// The queue whose dispatch runs the callback and its `deinit`, or null to
    /// run them on the library's threads.
    queue: ?DeliveryQueue = null,

    /// Moves the registration into a C registration for a call. Its user data,
    /// in memory of `std.heap.c_allocator`'s, owns the callback from then on:
    /// the C API releases it, or the caller with `support.releaseUserData`
    /// when the function that takes it fails.
    pub fn intoC(self: RequestQuestioner) Allocator.Error!c.mln_request_questioner {
        var raw = std.mem.zeroes(c.mln_request_questioner);
        raw.size = @sizeOf(c.mln_request_questioner);
        if (self.callback) |callback| {
            raw.callback = RequestCallback.trampoline;
            raw.user_data = try support.userData(callback);
            raw.release_user_data = support.releaseUserData;
            raw.queue = DeliveryQueue.handleOf(self.queue);
        }
        return raw;
    }
};

/// Something that happened to a runtime.
///
/// C: `mln_runtime_event`
pub const RuntimeEvent = struct {
    /// The id of the region that the event concerns.
    region: i64,
    message: []const u8,
    /// The zoom levels that the region downloads.
    levels: ZoomLevels,

    /// The C value of `self`.
    pub fn toC(self: RuntimeEvent) c.mln_runtime_event {
        var raw = std.mem.zeroes(c.mln_runtime_event);
        raw.region = self.region;
        raw.message = support.view(self.message);
        raw.levels = self.levels.toC();
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_runtime_event) RuntimeEvent {
        return .{
            .region = raw.region,
            .message = support.slice(raw.message),
            .levels = ZoomLevels.fromC(raw.levels),
        };
    }
};

/// Receives a runtime's events, each batch in the order they happened.
///
/// `events` is valid only until the callback returns.
///
/// C: `mln_runtime_event_callback`
pub const RuntimeEventCallback = struct {
    context: ?*anyopaque,
    events: *const fn (context: ?*anyopaque, events: support.Strided(RuntimeEvent)) void,
    /// Runs once, after the library's last call, or when the function that
    /// takes the callback fails.
    deinit: ?*const fn (context: ?*anyopaque) void = null,

    /// The callback that calls `events` with `context` and, once last,
    /// `deinit(context)`.
    pub fn init(
        context: anytype,
        comptime events: fn (@TypeOf(context), support.Strided(RuntimeEvent)) void,
        comptime deinit: ?fn (@TypeOf(context)) void,
    ) RuntimeEventCallback {
        const Context = @TypeOf(context);
        const Erased = struct {
            fn erasedCall(ptr: ?*anyopaque, events_arg: support.Strided(RuntimeEvent)) void {
                return events(support.unerase(Context, ptr), events_arg);
            }

            fn erasedDeinit(ptr: ?*anyopaque) void {
                if (deinit) |function| function(support.unerase(Context, ptr));
            }
        };
        return .{
            .context = support.erase(context),
            .events = Erased.erasedCall,
            .deinit = if (deinit == null) null else Erased.erasedDeinit,
        };
    }

    fn trampoline(user_data: ?*anyopaque, events: [*c]const c.mln_runtime_event_list) callconv(.c) void {
        const self = support.callback(RuntimeEventCallback, user_data);
        self.events(self.context, support.Strided(RuntimeEvent).fromList(events.*));
    }
};

/// A runtime's event handler, for `Runtime.setEventHandler()`.
///
/// C: `mln_runtime_event_handler`
pub const RuntimeEventHandler = struct {
    /// The callback that the library calls.
    callback: RuntimeEventCallback,
    /// The queue whose dispatch runs the callback and its `deinit`, or null to
    /// run them on the library's threads.
    queue: ?DeliveryQueue = null,

    /// Moves the registration into a C registration for a call. Its user data,
    /// in memory of `std.heap.c_allocator`'s, owns the callback from then on:
    /// the C API releases it, or the caller with `support.releaseUserData`
    /// when the function that takes it fails.
    pub fn intoC(self: RuntimeEventHandler) Allocator.Error!c.mln_runtime_event_handler {
        var raw = std.mem.zeroes(c.mln_runtime_event_handler);
        raw.size = @sizeOf(c.mln_runtime_event_handler);
        raw.callback = RuntimeEventCallback.trampoline;
        raw.user_data = try support.userData(self.callback);
        raw.release_user_data = support.releaseUserData;
        raw.queue = DeliveryQueue.handleOf(self.queue);
        return raw;
    }
};

/// Work that a host runs on a thread of its own, which only its service
/// finishes.
///
/// C: `mln_host_work`
pub const HostWork = struct {
    /// The C API's handle.
    handle: c.mln_host_work,

    /// Creates work that no thread has serviced yet, whose count of services
    /// starts at `services`.
    ///
    /// C: `mln_host_work_new`
    pub fn new(services: u32, diagnostic: ?*Diagnostic) Error!HostWork {
        var out: c.mln_host_work = 0;
        try support.call(c.mln_host_work_new, .{ services, &out }, diagnostic);
        return .{ .handle = out };
    }

    /// Ends the work once a service runs what it left.
    ///
    /// C: `mln_host_work_release`
    pub fn release(self: HostWork, completion: Completion(void), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_host_work_release, .{ self.handle, &raw_completion }, diagnostic);
    }

    /// Ends the work in the background, once a service runs what it left.
    ///
    /// The functions that take `self` after a release take it until the
    /// teardown that this starts ends. A dispose while a release or dispose is
    /// pending leaves `self` to that teardown.
    ///
    /// C: `mln_host_work_dispose`
    pub fn dispose(self: HostWork, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_host_work_dispose, .{self.handle}, diagnostic);
    }

    /// Runs the work that's ready, and finishes a pending release or dispose;
    /// the result is how many services ran.
    ///
    /// `self` belongs to the first thread that calls one of its thread-bound
    /// functions, until it's released: a call from another thread fails with
    /// `error.WrongThread`.
    ///
    /// It takes `self` while a release or dispose of it is pending, until the
    /// teardown that it started ends.
    ///
    /// C: `mln_host_work_service`
    pub fn service(self: HostWork, diagnostic: ?*Diagnostic) Error!u32 {
        var out = std.mem.zeroes(u32);
        try support.call(c.mln_host_work_service, .{ self.handle, &out }, diagnostic);
        return out;
    }

    /// How many services ran.
    ///
    /// `self` belongs to the first thread that calls one of its thread-bound
    /// functions, until it's released: a call from another thread fails with
    /// `error.WrongThread`.
    ///
    /// C: `mln_host_work_get_service_count`
    pub fn getServiceCount(self: HostWork, diagnostic: ?*Diagnostic) Error!u32 {
        var out = std.mem.zeroes(u32);
        try support.call(c.mln_host_work_get_service_count, .{ self.handle, &out }, diagnostic);
        return out;
    }
};

/// Runtimes.
pub const runtime = struct {
    /// Resets every runtime, unlike `logging.reset()`; see `runtime.reset()`.
    ///
    /// C: `mln_runtime_reset`
    pub fn reset() void {
        support.callInfallible("mln_runtime_reset", c.mln_runtime_reset, .{});
    }
};

/// A point on the map.
///
/// C: `mln_lat_lng`
pub const LatLng = struct {
    latitude: f64,
    longitude: f64,

    /// The C value of `self`.
    pub fn toC(self: LatLng) c.mln_lat_lng {
        var raw = std.mem.zeroes(c.mln_lat_lng);
        raw.latitude = self.latitude;
        raw.longitude = self.longitude;
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_lat_lng) LatLng {
        return .{
            .latitude = raw.latitude,
            .longitude = raw.longitude,
        };
    }
};

/// The overlays that show how the map draws, each a bit of its own.
///
/// C: `mln_debug_overlay_flags`
pub const DebugOverlays = packed struct(u64) {
    /// The borders of each tile.
    tile_borders: bool = false,
    _1: u39 = 0,
    /// The boxes that keep labels apart, which `DebugOverlays.tile_borders` and
    /// `DebugOverlays.tile_borders` draw beside.
    collision: bool = false,
    _41: u23 = 0,

    /// Every overlay.
    pub const all: DebugOverlays = .{ .tile_borders = true, .collision = true };

    comptime {
        // Each bit and set is the C API's.
        std.debug.assert(@as(u64, @bitCast(DebugOverlays{ .tile_borders = true })) == c.MLN_DEBUG_OVERLAY_FLAG_TILE_BORDERS);
        std.debug.assert(@as(u64, @bitCast(DebugOverlays{ .collision = true })) == c.MLN_DEBUG_OVERLAY_FLAG_COLLISION);
        std.debug.assert(@as(u64, @bitCast(DebugOverlays.all)) == c.MLN_DEBUG_OVERLAY_FLAG_ALL);
    }
};

/// Space around the map's center, in pixels.
///
/// C: `mln_edges`
pub const Edges = struct {
    top: ?f64 = null,
    bottom: ?f64 = null,

    /// The C value of `self`.
    pub fn toC(self: Edges) c.mln_edges {
        var raw = std.mem.zeroes(c.mln_edges);
        if (self.top) |value| {
            raw.fields |= c.MLN_EDGE_TOP;
            raw.top = value;
        }
        if (self.bottom) |value| {
            raw.fields |= c.MLN_EDGE_BOTTOM;
            raw.bottom = value;
        }
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_edges) Edges {
        return .{
            .top = if (raw.fields & c.MLN_EDGE_TOP != 0) raw.top else null,
            .bottom = if (raw.fields & c.MLN_EDGE_BOTTOM != 0) raw.bottom else null,
        };
    }
};

/// How the camera moves.
///
/// C: `mln_camera_options`
pub const CameraOptions = struct {
    /// Where the camera looks, or none to keep its center.
    center: ?LatLng = null,
    padding: Edges = .{},
    /// Where the map draws from now on, or none to keep its surface.
    surface: ?Surface = null,

    /// The C value of `self`.
    pub fn toC(self: CameraOptions) c.mln_camera_options {
        var raw = std.mem.zeroes(c.mln_camera_options);
        raw.size = @sizeOf(c.mln_camera_options);
        if (self.center) |value| {
            raw.fields |= c.MLN_CAMERA_OPTION_CENTER;
            raw.center = value.toC();
        }
        raw.padding = self.padding.toC();
        if (self.surface) |value| {
            raw.fields |= c.MLN_CAMERA_OPTION_SURFACE;
            raw.surface = value.toC();
        }
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    /// A union of a kind that this binding doesn't know is `error.Failed`.
    pub fn fromC(raw: c.mln_camera_options) error{Failed}!CameraOptions {
        return .{
            .center = if (raw.fields & c.MLN_CAMERA_OPTION_CENTER != 0) LatLng.fromC(raw.center) else null,
            .padding = Edges.fromC(raw.padding),
            .surface = if (raw.fields & c.MLN_CAMERA_OPTION_SURFACE != 0) try Surface.fromC(raw.surface) else null,
        };
    }
};

/// How the camera is padded, each setting given or kept.
///
/// C: `mln_padding_options`
pub const PaddingOptions = struct {
    /// The camera's padding.
    edges: ?Edges = null,
    /// The zooms at which the padding applies, of which the map keeps the first
    /// as its zoom.
    zooms: ?[]const f64 = null,

    /// The C value of `self`.
    pub fn toC(self: PaddingOptions) c.mln_padding_options {
        var raw = std.mem.zeroes(c.mln_padding_options);
        raw.size = @sizeOf(c.mln_padding_options);
        if (self.edges) |value| {
            raw.fields |= c.MLN_PADDING_OPTION_EDGES;
            raw.edges = value.toC();
        }
        if (self.zooms) |value| {
            raw.fields |= c.MLN_PADDING_OPTION_ZOOMS;
            raw.zooms = @ptrCast(value.ptr);
            raw.zoom_count = value.len;
        }
        return raw;
    }
};

/// What a source reports about itself.
///
/// C: `mln_source_state`
pub const SourceState = struct {
    /// The zoom that the source has loaded, if any.
    zoom: ?f64 = null,
    /// Why the source failed, or none.
    @"error": ?Error = null,

    /// The C value of `self`.
    pub fn toC(self: SourceState) c.mln_source_state {
        var raw = std.mem.zeroes(c.mln_source_state);
        if (self.zoom) |value| {
            raw.fields |= c.MLN_SOURCE_STATE_ZOOM;
            raw.zoom = value;
        }
        raw.@"error" = support.statusOf(self.@"error");
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_source_state) SourceState {
        return .{
            .zoom = if (raw.fields & c.MLN_SOURCE_STATE_ZOOM != 0) raw.zoom else null,
            .@"error" = support.errorOf(raw.@"error"),
        };
    }
};

/// Where a map draws.
///
/// C: `mln_surface`
pub const Surface = union(Surface.Kind) {
    /// Nowhere, until it gets a surface.
    detached: void,
    /// Around a point.
    anchored: LatLng,

    /// The kind of a surface.
    ///
    /// C: `mln_surface_kind`
    pub const Kind = enum(u32) {
        detached = c.MLN_SURFACE_KIND_DETACHED,
        anchored = c.MLN_SURFACE_KIND_ANCHORED,
    };

    /// The C value of `self`.
    pub fn toC(self: Surface) c.mln_surface {
        var raw = std.mem.zeroes(c.mln_surface);
        raw.kind = @backingInt(std.meta.activeTag(self));
        switch (self) {
            .detached => {},
            .anchored => |payload| raw.data.anchored = payload.toC(),
        }
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's. A kind
    /// that this binding doesn't know, of a newer library's, is `error.Failed`.
    pub fn fromC(raw: c.mln_surface) error{Failed}!Surface {
        const kind = std.enums.fromInt(Kind, raw.kind) orelse return error.Failed;
        return switch (kind) {
            .detached => .detached,
            .anchored => .{ .anchored = LatLng.fromC(raw.data.anchored) },
        };
    }
};

/// What a map shows and follows.
///
/// C: `mln_map_status`
pub const MapStatus = struct {
    /// Where the map draws.
    surface: Surface,
    /// The map that this one follows, if any.
    leader: ?Map = null,

    /// The C value of `self`.
    pub fn toC(self: MapStatus) c.mln_map_status {
        var raw = std.mem.zeroes(c.mln_map_status);
        raw.size = @sizeOf(c.mln_map_status);
        raw.surface = self.surface.toC();
        raw.leader = if (self.leader) |value| value.handle else 0;
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    /// A union of a kind that this binding doesn't know is `error.Failed`.
    pub fn fromC(raw: c.mln_map_status) error{Failed}!MapStatus {
        return .{
            .surface = try Surface.fromC(raw.surface),
            .leader = if (raw.leader == 0) null else .{ .handle = raw.leader },
        };
    }
};

/// A window of the host's that a map draws into, by its platform's objects.
///
/// C: `mln_native_window`
pub const NativeWindow = struct {
    /// The window.
    window: *anyopaque,
    /// The window's display, or none for the platform's default one.
    display: ?*anyopaque = null,
    /// The texture that the window shows, or none.
    texture: ?u32 = null,
    /// The canvas of the window's page, or none.
    canvas: ?WebObject = null,

    /// The C value of `self`.
    pub fn toC(self: NativeWindow) c.mln_native_window {
        var raw = std.mem.zeroes(c.mln_native_window);
        raw.size = @sizeOf(c.mln_native_window);
        raw.window = self.window;
        raw.display = self.display;
        raw.texture = self.texture orelse 0;
        raw.canvas = if (self.canvas) |value| @backingInt(value) else 0;
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_native_window) NativeWindow {
        return .{
            .window = raw.window.?,
            .display = raw.display,
            .texture = if (raw.texture == 0) null else raw.texture,
            .canvas = if (raw.canvas == 0) null else @as(WebObject, @fromBackingInt(raw.canvas)),
        };
    }
};

/// An image of the host's swapchain, by its platform's nonzero integer.
///
/// C: `mln_image_id`
pub const ImageId = enum(u64) {
    _,
};

/// The images that a frame draws into.
///
/// C: `mln_frame_images`
pub const FrameImages = struct {
    /// The image of the frame's colors.
    color: ImageId,
    /// The image of its depth, or none.
    depth: ?ImageId = null,

    /// The C value of `self`.
    pub fn toC(self: FrameImages) c.mln_frame_images {
        var raw = std.mem.zeroes(c.mln_frame_images);
        raw.size = @sizeOf(c.mln_frame_images);
        raw.color = @backingInt(self.color);
        raw.depth = if (self.depth) |value| @backingInt(value) else 0;
        return raw;
    }

    /// The value of `raw`, whose text, lists and handles stay the library's.
    pub fn fromC(raw: c.mln_frame_images) FrameImages {
        return .{
            .color = @fromBackingInt(raw.color),
            .depth = if (raw.depth == 0) null else @as(ImageId, @fromBackingInt(raw.depth)),
        };
    }
};

/// A frame that a map lends its host until one of its methods ends it. Dropping
/// it discards it.
///
/// C: `mln_frame`
pub const Frame = struct {
    /// The C API's handle.
    handle: c.mln_frame,

    /// Reads the images that the frame draws into.
    ///
    /// Only on Linux and Windows: elsewhere the library fails with
    /// `error.Unsupported`.
    ///
    /// C: `mln_frame_get_images`
    pub fn getImages(self: Frame, diagnostic: ?*Diagnostic) Error!FrameImages {
        var out = std.mem.zeroes(c.mln_frame_images);
        out.size = @sizeOf(c.mln_frame_images);
        try support.call(c.mln_frame_get_images, .{ self.handle, &out }, diagnostic);
        return FrameImages.fromC(out);
    }

    /// Gives the frame back once the host has shown it `times` times.
    ///
    /// Errors:
    /// - `error.InvalidArgument` when `times` is 0, which leaves the frame to
    ///   give back again.
    ///
    /// The call retires `self` once it succeeds, and leaves it to call again
    /// after a failure.
    ///
    /// C: `mln_frame_present`
    pub fn present(self: Frame, times: u32, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_frame_present, .{ self.handle, times }, diagnostic);
    }

    /// Gives the frame back without showing it.
    ///
    /// The call retires `self` once it succeeds, and leaves it to call again
    /// after a failure.
    ///
    /// C: `mln_frame_discard`
    pub fn discard(self: Frame, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_frame_discard, .{self.handle}, diagnostic);
    }
};

/// A map.
///
/// C: `mln_map`
pub const Map = struct {
    /// The C API's handle.
    handle: c.mln_map,

    /// Creates a map.
    ///
    /// C: `mln_map_new`
    pub fn new(surface: Surface, diagnostic: ?*Diagnostic) Error!Map {
        const raw_surface = surface.toC();
        var out: c.mln_map = 0;
        try support.call(c.mln_map_new, .{ &raw_surface, &out }, diagnostic);
        return .{ .handle = out };
    }

    /// Releases the map.
    ///
    /// C: `mln_map_release`
    pub fn deinit(self: Map) void {
        c.mln_map_release(self.handle);
    }

    /// Moves the camera.
    ///
    /// C: `mln_map_jump_to`
    pub fn jumpTo(self: Map, options: CameraOptions, diagnostic: ?*Diagnostic) Error!void {
        const raw_options = options.toC();
        try support.call(c.mln_map_jump_to, .{ self.handle, &raw_options }, diagnostic);
    }

    /// Pads the camera as `PaddingOptions` say.
    ///
    /// C: `mln_map_pad`
    pub fn pad(self: Map, options: PaddingOptions, diagnostic: ?*Diagnostic) Error!void {
        const raw_options = options.toC();
        try support.call(c.mln_map_pad, .{ self.handle, &raw_options }, diagnostic);
    }

    /// Centers the map, or keeps its center for none, at a zoom, or its zoom
    /// for none, and shows overlays, or keeps its overlays for none.
    ///
    /// C: `mln_map_set_center`
    pub fn setCenter(self: Map, center: ?LatLng, zoom: ?f64, overlays: ?DebugOverlays, diagnostic: ?*Diagnostic) Error!void {
        const raw_center: ?c.mln_lat_lng = if (center) |value| value.toC() else null;
        const raw_zoom: ?f64 = if (zoom) |value| value else null;
        const raw_overlays: ?c.mln_debug_overlay_flags = if (overlays) |value| @bitCast(value) else null;
        try support.call(c.mln_map_set_center, .{ self.handle, if (raw_center) |*value| value else null, if (raw_zoom) |*value| value else null, if (raw_overlays) |*value| value else null }, diagnostic);
    }

    /// Reads the map's center.
    ///
    /// C: `mln_map_get_center`
    pub fn getCenter(self: Map) LatLng {
        var out = std.mem.zeroes(c.mln_lat_lng);
        support.callInfallible("mln_map_get_center", c.mln_map_get_center, .{ self.handle, &out });
        return LatLng.fromC(out);
    }

    /// Reads the map's zoom, if it has one.
    ///
    /// C: `mln_map_get_zoom`
    pub fn getZoom(self: Map) ?f64 {
        var out = std.mem.zeroes(f64);
        var has = false;
        support.callInfallible("mln_map_get_zoom", c.mln_map_get_zoom, .{ self.handle, &out, &has });
        return if (has) out else null;
    }

    /// Reads the overlays that the map shows.
    ///
    /// C: `mln_map_get_debug`
    pub fn getDebug(self: Map) DebugOverlays {
        var out = std.mem.zeroes(c.mln_debug_overlay_flags);
        support.callInfallible("mln_map_get_debug", c.mln_map_get_debug, .{ self.handle, &out });
        return @bitCast(out);
    }

    /// Reads a source's state, or none when the map has no such source.
    ///
    /// C: `mln_map_get_source_state`
    pub fn getSourceState(self: Map, id: []const u8, diagnostic: ?*Diagnostic) Error!?SourceState {
        var out = std.mem.zeroes(c.mln_source_state);
        var has = false;
        try support.call(c.mln_map_get_source_state, .{ self.handle, support.view(id), &out, &has }, diagnostic);
        return if (has) SourceState.fromC(out) else null;
    }

    /// Reads where the map draws.
    ///
    /// Errors:
    /// - `error.Failed` when the result holds a kind of union that this binding
    ///   doesn't know, of a newer library's.
    ///
    /// C: `mln_map_get_surface`
    pub fn getSurface(self: Map, diagnostic: ?*Diagnostic) Error!Surface {
        var out = std.mem.zeroes(c.mln_surface);
        try support.call(c.mln_map_get_surface, .{ self.handle, &out }, diagnostic);
        return try Surface.fromC(out);
    }

    /// Reads how the camera was last moved, as `Map.jumpTo()` takes it.
    ///
    /// Errors:
    /// - `error.Failed` when the result holds a kind of union that this binding
    ///   doesn't know, of a newer library's.
    ///
    /// C: `mln_map_get_camera`
    pub fn getCamera(self: Map, diagnostic: ?*Diagnostic) Error!CameraOptions {
        var out = std.mem.zeroes(c.mln_camera_options);
        out.size = @sizeOf(c.mln_camera_options);
        try support.call(c.mln_map_get_camera, .{ self.handle, &out }, diagnostic);
        return try CameraOptions.fromC(out);
    }

    /// Reads how the camera was last moved, as `Map.getCamera()` does, once the
    /// map has applied its earlier commands.
    ///
    /// C: `mln_map_read_camera`
    pub fn readCamera(self: Map, completion: Completion(CameraOptions), diagnostic: ?*Diagnostic) (Error || Allocator.Error)!void {
        const raw_completion = try completion.intoC();
        errdefer support.releaseUserData(raw_completion.user_data);
        try support.call(c.mln_map_read_camera, .{ self.handle, &raw_completion }, diagnostic);
    }

    /// Reads what the map shows and follows.
    ///
    /// Errors:
    /// - `error.Failed` when the result holds a kind of union that this binding
    ///   doesn't know, of a newer library's.
    ///
    /// The result borrows its text, bytes, lists and objects from the library
    /// until the next call of this function on `self`, from any thread, or
    /// until `self` is released, so make one such call at a time.
    ///
    /// C: `mln_map_get_status`
    pub fn getStatus(self: Map, diagnostic: ?*Diagnostic) Error!MapStatus {
        var out = std.mem.zeroes(c.mln_map_status);
        out.size = @sizeOf(c.mln_map_status);
        try support.call(c.mln_map_get_status, .{ self.handle, &out }, diagnostic);
        return try MapStatus.fromC(out);
    }

    /// Reads the map that this one follows, if any.
    ///
    /// The caller deinits the result.
    ///
    /// C: `mln_map_get_leader`
    pub fn getLeader(self: Map, diagnostic: ?*Diagnostic) Error!?Map {
        var out: c.mln_map = 0;
        try support.call(c.mln_map_get_leader, .{ self.handle, &out }, diagnostic);
        return if (out == 0) null else .{ .handle = out };
    }

    /// Follows another map, or stops following for none.
    ///
    /// C: `mln_map_follow`
    pub fn follow(self: Map, leader: ?Map, diagnostic: ?*Diagnostic) Error!void {
        try support.call(c.mln_map_follow, .{ self.handle, if (leader) |value| value.handle else 0 }, diagnostic);
    }

    /// Draws into a window from now on.
    ///
    /// C: `mln_map_set_window`
    pub fn setWindow(self: Map, window: NativeWindow, diagnostic: ?*Diagnostic) Error!void {
        const raw_window = window.toC();
        try support.call(c.mln_map_set_window, .{ self.handle, &raw_window }, diagnostic);
    }

    /// Reads the window that the map draws into.
    ///
    /// Errors:
    /// - `error.NotFound` when the map has no window.
    ///
    /// C: `mln_map_get_window`
    pub fn getWindow(self: Map, diagnostic: ?*Diagnostic) Error!NativeWindow {
        var out = std.mem.zeroes(c.mln_native_window);
        out.size = @sizeOf(c.mln_native_window);
        try support.call(c.mln_map_get_window, .{ self.handle, &out }, diagnostic);
        return NativeWindow.fromC(out);
    }

    /// Lends the map's next frame, drawn into `images`, or none while the map
    /// has no surface to draw.
    ///
    /// The caller ends the result with `present` or `discard`.
    ///
    /// C: `mln_map_acquire_frame`
    pub fn acquireFrame(self: Map, images: FrameImages, diagnostic: ?*Diagnostic) Error!?Frame {
        const raw_images = images.toC();
        var out: c.mln_frame = 0;
        try support.call(c.mln_map_acquire_frame, .{ self.handle, &raw_images, &out }, diagnostic);
        return if (out == 0) null else .{ .handle = out };
    }
};

/// Values of every shape.
pub const values = struct {
    /// The most maps at once.
    ///
    /// C: `mln_values_max_maps`
    pub fn maxMaps() u32 {
        return c.mln_values_max_maps();
    }
};
