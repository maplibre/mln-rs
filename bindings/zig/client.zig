//! Single-consumer client. Keep its address stable while owners are live.
//! Synchronous views borrow the next-call scratch buffer. A drained batch
//! and its views live until the next drain, independently of sync calls.
pub const c = @import("c.zig");

const std = @import("std");
const handles = @This();

pub fn buffer(data: []const u8) c.mln_buffer_view {
    return .{ .data = data.ptr, .size = data.len };
}

pub fn slice(view: c.mln_buffer_view) []const u8 {
    return if (view.size == 0) &.{} else @as([*]const u8, @ptrCast(view.data.?))[0..view.size];
}

fn replyBytes(view: c.mln_reply_buffer) []const u8 {
    return if (view.length == 0) &.{} else view.data[0..view.length];
}

pub const Message = struct {
    client: *Client,
    envelope: View.Envelope,
    payload: []const u8,

    /// Answer or deinit each request owner delivered in a notice.
    pub fn notice(self: Message) !View.Notice {
        const env = self.envelope;
        if (env.correlation != 0 or env.opcode != 0 or env.status != 0) return error.NotNotice;
        return decode(self.client, View.Notice, env.message.data);
    }
};

pub const Batch = struct {
    messages: Reader,
    payload: Reader,
    remaining: u64,

    pub fn next(self: *Batch) !?Message {
        if (self.remaining == 0) {
            if (self.messages.bytes.len != 0 or self.payload.bytes.len != 0) return error.InvalidReply;
            return null;
        }
        // Commit the cursor only once the envelope and its payload agree.
        errdefer self.deinit();
        var cursor = self.messages;
        const env = try cursor.read(View.Envelope);
        const bulk = try self.payload.take(env.payload_size);
        self.messages = cursor;
        self.remaining -= 1;
        return .{ .client = self.messages.client, .envelope = env, .payload = bulk };
    }

    /// Draining transfers request ownership even if iteration stops early.
    /// Dispose unread notices before the next drain invalidates their bytes.
    pub fn deinit(self: *Batch) void {
        self.messages.disposing = true;
        while (self.remaining != 0) : (self.remaining -= 1) {
            // A request can precede a truncated payload size. Retain the
            // fields we could read, then stop if framing was lost.
            var env = std.mem.zeroes(View.Envelope);
            const complete = if (self.messages.readFields(View.Envelope, &env)) true else |_| false;
            if (env.correlation == 0 and env.opcode == 0 and env.status == 0) {
                var reader = Reader{ .client = self.messages.client, .bytes = env.message.data };
                reader.discard(View.Notice);
            }
            if (!complete) break;
        }
        self.remaining = 0;
        self.messages.bytes = &.{};
        self.payload.bytes = &.{};
    }
};

pub fn Completion(comptime T: type) type {
    return struct {
        value: T,
        generation: u64,
        render_update_generation: u64,
    };
}

pub fn Bulk(comptime T: type) type {
    return struct {
        value: T,
        payload: []const u8,
    };
}

const Result = enum { value, completion, bulk, optional_bulk };

pub fn Ticket(comptime T: type, comptime shape: Result) type {
    return struct {
        client: *Client,
        correlation: u64,
        opcode: u32,
        pub const Output = switch (shape) {
            .value => T,
            .completion => Completion(T),
            .bulk => Bulk(T),
            .optional_bulk => ?Bulk(@typeInfo(T).optional.child),
        };

        pub fn result(self: @This(), message: Message) !Output {
            const env = message.envelope;
            if (self.client != message.client or env.correlation != self.correlation or env.opcode != self.opcode) return error.WrongReply;
            try checkStatus(env.status);
            const value = try decode(self.client, T, env.message.data);
            if (shape == .bulk) return .{ .value = value, .payload = message.payload };
            if (shape == .optional_bulk and value != null) return .{ .value = value.?, .payload = message.payload };
            if (message.payload.len != 0) return error.InvalidReply;
            if (shape == .optional_bulk) return null;
            if (shape == .completion) return .{ .value = value, .generation = env.generation, .render_update_generation = env.render_update_generation };
            return value;
        }
    };
}

/// An open view pins the native texture even if its owner is retired.
pub fn NativeView(comptime Owner: type) type {
    const frame = Owner == AcquiredFrame;
    return struct {
        scope: ?*anyopaque = null,
        info: if (frame) c.mln_acquired_frame_texture else c.mln_gpu_texture_info = .{},

        pub fn deinit(self: *@This()) void {
            if (frame) c.mln_acquired_frame_view_end(self.scope) else c.mln_gpu_texture_view_end(self.scope);
            self.* = undefined;
        }
    };
}

pub fn textureView(owner: anytype, kind: u32) !NativeView(@TypeOf(owner.*)) {
    const Owner = @TypeOf(owner.*);
    const frame = Owner == AcquiredFrame;
    if (!frame and Owner != GpuTexture) @compileError("expected a texture or an acquired frame");
    if (owner.id == 0) return error.Consumed;
    const client = owner.client;
    var view = NativeView(Owner){};
    const begin = if (frame) c.mln_acquired_frame_view_begin else c.mln_gpu_texture_view_begin;
    const get = if (frame) c.mln_acquired_frame_get_texture else c.mln_gpu_texture_get_info;
    try client.check(begin(owner.id, &view.scope, &client.diagnostic));
    errdefer view.deinit();
    view.info.size = @sizeOf(@TypeOf(view.info));
    try client.check(get(owner.id, kind, &view.info, &client.diagnostic));
    return view;
}

pub fn releaseFrame(frame: *AcquiredFrame, completion: *const c.mln_gpu_sync) !void {
    if (frame.id == 0) return error.Consumed;
    try frame.client.check(c.mln_acquired_frame_release(frame.id, completion, &frame.client.diagnostic));
    frame.id = 0;
}

pub fn nativeContext(device: *GpuDevice) !c.mln_gpu_device_native_context {
    if (device.id == 0) return error.Consumed;
    var context = c.mln_gpu_device_native_context{ .size = @sizeOf(c.mln_gpu_device_native_context) };
    try device.client.check(c.mln_gpu_device_get_native_context(device.id, &context, &device.client.diagnostic));
    return context;
}

pub fn loadEntry(builder: *RegistryBuilder, module: *const c.mln_plugin_entry_point_module) !void {
    if (builder.id == 0) return error.Consumed;
    try builder.client.check(c.mln_registry_load_entry(builder.id, module, &builder.client.diagnostic));
}

pub fn offscreen(width: u32, height: u32) c.mln_render_target {
    return .{ .size = @sizeOf(c.mln_render_target), .kind = c.MLN_RENDER_TARGET_KIND_OFFSCREEN, .data = .{ .offscreen = .{ .logical_size = .{ .width = width, .height = height } } } };
}

pub const Client = struct {
    request: Writer = .{},
    reply: c.mln_reply = .{},
    spare: c.mln_reply = .{},
    batch: c.mln_reply = .{},
    mailbox: u64 = 0,
    serial: u64 = 0,
    diagnostic: c.mln_diagnostic = .{ .size = @sizeOf(c.mln_diagnostic) },
    status: c.mln_status = 0,

    pub fn init(wake: ?*const c.mln_wake) !Client {
        if (c.mln_c_version() != c.MLN_C_VERSION or c.mln_rpc_compatibility_id() != compatibility_id) return error.IncompatibleAbi;
        var client = Client{};
        try client.check(c.mln_mailbox_create(wake, &client.mailbox, &client.diagnostic));
        return client;
    }

    pub fn deinit(self: *Client) void {
        _ = c.mln_handle_dispose(self.mailbox, null);
        c.mln_reply_free(&self.batch);
        c.mln_reply_free(&self.reply);
        c.mln_reply_free(&self.spare);
        self.request.deinit();
        self.* = undefined;
    }

    fn check(self: *Client, status: c.mln_status) !void {
        self.status = status;
        try checkStatus(status);
    }

    /// Call on the UI thread with a live NSView or UIView.
    pub fn appleFramePacer(self: *Client, view: *anyopaque, maximum_frames_per_second: u32) !FramePacer {
        var id: u64 = 0;
        try self.check(c.mln_apple_frame_pacer_create(view, maximum_frames_per_second, &id, &self.diagnostic));
        return self.adopt(FramePacer, id);
    }

    pub fn createGpuDevice(self: *Client, options: ?*const c.mln_gpu_device_options) !GpuDevice {
        var id: u64 = 0;
        try self.check(c.mln_gpu_device_create(options, &id, &self.diagnostic));
        return self.adopt(GpuDevice, id);
    }

    pub fn wrapGpuDevice(self: *Client, descriptor: *const c.mln_gpu_device_descriptor) !GpuDevice {
        var id: u64 = 0;
        try self.check(c.mln_gpu_device_wrap(descriptor, &id, &self.diagnostic));
        return self.adopt(GpuDevice, id);
    }

    pub fn importGpuImage(self: *Client, frame: *const c.mln_gpu_image_frame) !GpuImage {
        var id: u64 = 0;
        try self.check(c.mln_gpu_image_import(frame, &id, &self.diagnostic));
        return self.adopt(GpuImage, id);
    }

    pub fn drain(self: *Client) !Batch {
        try self.check(c.mln_mailbox_drain(self.mailbox, &self.batch, &self.diagnostic));
        const msg = self.batch.message;
        const bulk = self.batch.payload;
        var messages = Reader{ .client = self, .bytes = replyBytes(msg) };
        const count = try messages.uint();
        return .{
            .messages = messages,
            .payload = .{ .client = self, .bytes = replyBytes(bulk) },
            .remaining = count,
        };
    }

    fn call(self: *Client, comptime T: type, opcode: u32, handle: u64, request_bytes: c.mln_buffer_view, payload: []const u8) !T {
        // Bulk input can be a slice of the previous reply. Keep it alive
        // throughout the call without copying it or moving native storage.
        const start = @intFromPtr(self.reply.message.data);
        const input = @intFromPtr(payload.ptr);
        const overlaps = payload.len != 0 and input >= start and input - start < self.reply.message.length;
        const reply = if (overlaps) &self.spare else &self.reply;
        try self.check(c.mln_call_sync(opcode, handle, request_bytes, buffer(payload), reply, &self.diagnostic));
        const bytes = replyBytes(reply.message);
        if (reply.payload.length != 0) {
            var reader = Reader{ .client = self, .bytes = bytes };
            reader.discard(T);
            return error.InvalidReply;
        }
        return decode(self, T, bytes);
    }

    fn submit(self: *Client, opcode: u32, handle: u64, request_bytes: c.mln_buffer_view, payload: []const u8, graphics: ?*const c.mln_render_input, created: ?*u64, discard: bool) !void {
        if (!discard) self.serial = std.math.add(u64, self.serial, 1) catch return error.CorrelationExhausted;
        const code = c.mln_call_async(opcode, handle, request_bytes, buffer(payload), graphics, if (discard) 0 else self.mailbox, if (discard) 0 else self.serial, created, &self.diagnostic);
        self.request.finish(code);
        try self.check(code);
    }

    /// Take ownership of a returned handle, including request and frame fields.
    pub fn adopt(self: *Client, comptime T: type, id: u64) !T {
        if (id == 0) return error.InvalidHandle;
        return .{ .client = self, .id = id };
    }
};
