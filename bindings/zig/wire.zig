/// An opaque byte slice. Text fields use UTF-8 validated []const u8.
pub const Bytes = struct { data: []const u8 };

/// A JSON input carried as UTF-8 text or `mln_wire::json` binary bytes.
pub const JsonInput = union(enum) {
    text: []const u8,
    wire: Bytes,
};

// An unavailable optional field still occupies a wire slot.
const Absent = struct {};

// The schema preserves declaration order and assigns the original wire tags
// even when the native API omits a platform-specific variant.
const Writer = struct {
    bytes: std.ArrayList(u8) = .empty,
    transfers: std.ArrayList(*u64) = .empty,

    fn deinit(self: *Writer) void {
        self.bytes.deinit(std.heap.c_allocator);
        self.transfers.deinit(std.heap.c_allocator);
    }

    fn encode(self: *Writer, value: anytype) !c.mln_buffer_view {
        self.bytes.clearRetainingCapacity();
        self.transfers.clearRetainingCapacity();
        try self.write(value);
        return buffer(self.bytes.items);
    }

    fn uint(self: *Writer, value: u64) !void {
        var n = value;
        while (n >= 128) : (n >>= 7) try self.bytes.append(std.heap.c_allocator, @truncate(n | 128));
        try self.bytes.append(std.heap.c_allocator, @intCast(n));
    }

    fn write(self: *Writer, value: anytype) !void {
        const T = @TypeOf(value);
        const allocator = std.heap.c_allocator;
        if (T == Absent) return self.bytes.append(allocator, 0);
        if (T == Bytes) {
            try self.uint(value.data.len);
            return self.bytes.appendSlice(allocator, value.data);
        }
        switch (@typeInfo(T)) {
            .void => {},
            .bool => try self.bytes.append(allocator, @intFromBool(value)),
            .int => |i| if (i.signedness == .unsigned) {
                try self.uint(value);
            } else {
                const n: i64 = value;
                try self.uint(@bitCast((n << 1) ^ (n >> 63)));
            },
            .float => |f| {
                const bytes = try self.bytes.addManyAsArray(allocator, @sizeOf(T));
                std.mem.writeInt(@Int(.unsigned, f.bits), bytes, @bitCast(value), .little);
            },
            .optional => {
                try self.write(value != null);
                if (value) |item| try self.write(item);
            },
            .pointer => |p| if (p.size == .slice) {
                try self.uint(value.len);
                if (p.child == u8) {
                    if (!std.unicode.utf8ValidateSlice(value)) return error.InvalidUtf8;
                    try self.bytes.appendSlice(allocator, value);
                } else {
                    for (value) |item| try self.write(item);
                }
            } else {
                // A pointer to an owner transfers its handle only after the
                // entire input, including any enclosing sequence, encodes.
                if (value.id == 0) return error.Consumed;
                for (self.transfers.items) |id| if (value.id == id.*) return error.DuplicateTransfer;
                try self.transfers.append(allocator, &value.id);
                try self.uint(value.id);
            },
            .@"struct" => |s| inline for (s.field_names) |name| try self.write(@field(value, name)),
            .@"enum" => try self.uint(@backingInt(value)),
            .@"union" => switch (value) {
                inline else => |payload, tag| {
                    try self.uint(@backingInt(tag));
                    try self.write(payload);
                },
            },
            else => @compileError("unsupported wire input " ++ @typeName(T)),
        }
    }

    fn finish(self: *Writer, status: c.mln_status) void {
        for (self.transfers.items) |id| {
            if (status != c.MLN_STATUS_OK) _ = c.mln_handle_dispose(id.*, null);
            id.* = 0;
        }
    }
};

const Reader = struct {
    client: *Client,
    bytes: []const u8,
    disposing: bool = false,

    // Revisit only the failed message or the unread tail. This avoids a
    // handle log or an allocation on a successful read.
    fn discard(self: *Reader, comptime T: type) void {
        self.disposing = true;
        _ = self.read(T) catch return;
    }

    fn take(self: *Reader, n: u64) ![]const u8 {
        if (n > self.bytes.len) return error.InvalidReply;
        const data = self.bytes[0..@intCast(n)];
        self.bytes = self.bytes[data.len..];
        return data;
    }

    fn uint(self: *Reader) !u64 {
        return self.uintOr(null);
    }

    // Only scalar values have a fallback on rollback. Never guess a
    // length or tag, or use a truncated integer as a handle.
    fn uintOr(self: *Reader, comptime fallback: ?u64) !u64 {
        var result: u64 = 0;
        var shift: u6 = 0;
        while (true) : (shift += 7) {
            const byte = (try self.take(1))[0];
            if (shift == 63 and byte > 1) {
                if (!self.disposing or fallback == null) return error.InvalidReply;
                if (byte >= 128) while ((try self.take(1))[0] >= 128) {};
                return fallback.?;
            }
            result |= @as(u64, byte & 127) << shift;
            if (byte < 128) return result;
        }
    }

    inline fn readFields(self: *Reader, comptime T: type, value: *T) error{ InvalidReply, InvalidHandle }!void {
        inline for (@typeInfo(T).@"struct".field_names) |name| @field(value, name) = try self.read(@FieldType(T, name));
    }

    inline fn read(self: *Reader, comptime T: type) error{ InvalidReply, InvalidHandle }!T {
        if (T == Absent) return if ((try self.take(1))[0] != 0) error.InvalidReply else .{};
        if (T == Bytes) {
            const len = try self.uint();
            return .{ .data = try self.take(if (self.disposing) @min(len, self.bytes.len) else len) };
        }
        if (T == []const u8) {
            const text = try self.take(try self.uint());
            if (!self.disposing and !std.unicode.utf8ValidateSlice(text)) return error.InvalidReply;
            return text;
        }
        switch (@typeInfo(T)) {
            .void => return {},
            .bool => return switch ((try self.take(1))[0]) {
                0 => false,
                1 => true,
                else => if (self.disposing) false else error.InvalidReply,
            },
            .int => |i| {
                const value = try self.uintOr(std.math.maxInt(u64));
                if (i.signedness == .unsigned) return std.math.cast(T, value) orelse if (self.disposing) std.math.maxInt(T) else error.InvalidReply;
                const signed = @as(i64, @intCast(value >> 1)) ^ -@as(i64, @intCast(value & 1));
                return std.math.cast(T, signed) orelse if (self.disposing) std.math.maxInt(T) else error.InvalidReply;
            },
            .float => |f| {
                const bytes = try self.take(@sizeOf(T));
                return @bitCast(std.mem.readInt(@Int(.unsigned, f.bits), bytes[0..@sizeOf(T)], .little));
            },
            // Rollback can skip invalid scalar values. Optional and union
            // tags determine the framing, so they must always be valid.
            .optional => |o| return switch ((try self.take(1))[0]) {
                0 => null,
                1 => try self.read(o.child),
                else => error.InvalidReply,
            },
            .@"enum" => return std.enums.fromInt(T, try self.uintOr(0)) orelse if (self.disposing) std.enums.values(T)[0] else error.InvalidReply,
            .@"union" => |u| {
                const tag = std.enums.fromInt(u.tag_type.?, try self.uint()) orelse return error.InvalidReply;
                return switch (tag) {
                    inline else => |t| @unionInit(T, @tagName(t), try self.read(@FieldType(T, @tagName(t)))),
                };
            },
            .@"struct" => {
                if (@hasDecl(T, "readWire")) return T.readWire(self);
                if (@hasDecl(T, "deinit")) {
                    const id = try self.uintOr(0);
                    if (!self.disposing) return self.client.adopt(T, id);
                    if (id != 0) _ = c.mln_handle_dispose(id, null);
                    return .{ .client = self.client, .id = 0 };
                }
                var value: T = undefined;
                try self.readFields(T, &value);
                return value;
            },
            else => @compileError("unsupported wire output " ++ @typeName(T)),
        }
    }
};

fn decode(client: *Client, comptime T: type, bytes: []const u8) !T {
    var reader = Reader{ .client = client, .bytes = bytes };
    errdefer {
        reader.bytes = bytes;
        reader.discard(T);
    }
    const value = try reader.read(T);
    if (reader.bytes.len != 0) return error.InvalidReply;
    return value;
}

/// A validated slice of the reply. Iterating it never allocates.
pub fn Sequence(comptime T: type) type {
    return struct {
        items: Reader,
        len: usize,

        pub fn readWire(reader: *Reader) !@This() {
            const count = try reader.uint();
            const start = reader.bytes;
            // Even a truncated sequence can transfer complete owners. Visit
            // its available prefix on rollback, bounded by the byte count.
            for (0..@min(count, start.len)) |_| _ = try reader.read(T);
            if (count > start.len) return error.InvalidReply;
            return .{
                .items = .{ .client = reader.client, .bytes = start[0 .. start.len - reader.bytes.len] },
                .len = @intCast(count),
            };
        }

        /// Dispose any owners in elements the caller did not take.
        pub fn deinit(self: *@This()) void {
            while (self.len > 0) : (self.len -= 1) self.items.discard(T);
        }

        pub fn next(self: *@This()) !?T {
            if (self.len == 0) return null;
            const item = try self.items.read(T);
            self.len -= 1;
            return item;
        }
    };
}
