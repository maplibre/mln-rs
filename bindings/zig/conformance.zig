// Link the Zig client to a transport that checks independently
// encoded requests and hands it the corresponding wire replies.
const std = @import("std");
const mln = @import("mln.zig");
const c = mln.c;

var expected: struct {
    opcode: u32,
    handle: u64,
    request: []const u8,
    reply: []const u8,
    payload: []const u8,
    async_call: bool,
    graphics: bool,
    creates: bool,
} = undefined;
var called: bool = false;

fn matches(opcode: u32, handle: u64, request: c.mln_buffer_view, payload: c.mln_buffer_view) bool {
    if (called) return false;
    called = true;
    return opcode == expected.opcode and handle == expected.handle and
        std.mem.eql(u8, mln.slice(request), expected.request) and
        std.mem.eql(u8, mln.slice(payload), expected.payload);
}

export fn mln_call_sync(opcode: u32, handle: u64, request: c.mln_buffer_view, payload: c.mln_buffer_view, reply: *c.mln_reply, _: ?*c.mln_diagnostic) c.mln_status {
    if (expected.async_call or !matches(opcode, handle, request, payload)) return c.MLN_STATUS_INVALID_ARGUMENT;
    reply.* = .{ .message = .{ .data = expected.reply.ptr, .length = expected.reply.len } };
    return c.MLN_STATUS_OK;
}

export fn mln_call_async(opcode: u32, handle: u64, request: c.mln_buffer_view, payload: c.mln_buffer_view, graphics: ?*const c.mln_render_input, mailbox_id: u64, correlation: u64, created: ?*u64, _: ?*c.mln_diagnostic) c.mln_status {
    if (!expected.async_call or !matches(opcode, handle, request, payload) or mailbox_id != 42 or correlation != 1 or
        (graphics != null) != expected.graphics or (created != null) != expected.creates) return c.MLN_STATUS_INVALID_ARGUMENT;
    if (created) |id| id.* = 43;
    return c.MLN_STATUS_OK;
}

var mailbox: []const u8 = "";
var bulk: []const u8 = "";

export fn mln_mailbox_drain(_: u64, reply: *c.mln_reply, _: ?*c.mln_diagnostic) c.mln_status {
    reply.* = .{
        .message = .{ .data = mailbox.ptr, .length = mailbox.len },
        .payload = .{ .data = bulk.ptr, .length = bulk.len },
    };
    return c.MLN_STATUS_OK;
}

var disposed: u64 = 0;
export fn mln_reply_free(_: *c.mln_reply) void {}
export fn mln_handle_dispose(id: u64, _: ?*c.mln_diagnostic) c.mln_status {
    disposed = id;
    return c.MLN_STATUS_OK;
}

test "a ticket validates the whole sequence before returning a borrowed view" {
    var client = mln.Client{};
    const ticket = mln.Ticket(mln.Sequence(bool), .value){ .client = &client, .correlation = 1, .opcode = 1 };
    for ([_][]const u8{
        "\x02\x01", // missing element
        "\x02\x01\x02", // invalid boolean
        "\x00\x00", // trailing data
        "\xff\xff\xff\xff\xff\xff\xff\xff\xff\x02", // length overflows u64
    }) |bytes| {
        try std.testing.expectError(error.InvalidReply, ticket.result(.{
            .client = &client,
            .envelope = .{ .correlation = 1, .opcode = 1, .status = 0, .generation = 0, .render_update_generation = 0, .diagnostic = "", .message = .{ .data = bytes }, .payload_size = 0 },
            .payload = "",
        }));
    }
}

test "a truncated notice releases its request" {
    var client = mln.Client{};
    disposed = 0;
    mailbox = "\x01\x00\x00\x00\x00\x00\x00\x03\x03\x63\x01\x00";
    var batch = try client.drain();
    const message = (try batch.next()).?;
    try std.testing.expectError(error.InvalidReply, message.notice());
    try std.testing.expectEqual(99, disposed);
}

test "a batch divides bulk bytes between replies" {
    var client = mln.Client{};
    mailbox = "\x02" ++
        "\x01\x01\x00\x00\x00\x00\x00\x02" ++
        "\x02\x01\x00\x00\x00\x00\x00\x01";
    bulk = "abc";
    defer bulk = "";
    var batch = try client.drain();
    try std.testing.expectEqualStrings("ab", (try batch.next()).?.payload);
    try std.testing.expectEqualStrings("c", (try batch.next()).?.payload);
    try std.testing.expect(try batch.next() == null);
}

test "ending a batch disposes only unread requests, even after a short payload" {
    var client = mln.Client{};
    const request = "\x00\x00\x00\x00\x00\x00\x06\x02\x63\x2a\x00\x01a";
    disposed = 0;
    mailbox = "\x02\x01\x01\x0b\x00\x00\x00\x00\x00" ++ request ++ "\x00";
    var batch = try client.drain();
    _ = try batch.next();
    batch.deinit();
    try std.testing.expectEqual(99, disposed);

    for ([_][]const u8{ "\x01" ++ request, "\x01" ++ request ++ "\x01" }) |truncated| {
        disposed = 0;
        mailbox = truncated;
        batch = try client.drain();
        try std.testing.expectError(error.InvalidReply, batch.next());
        try std.testing.expectEqual(99, disposed);
    }
}
