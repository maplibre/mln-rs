//! The styles that the example offers: examples/styles.json, which the build
//! embeds. The styles that only the Rust apps draw are left out: those that
//! add terrain to another style, and those in a projection that a plugin of
//! theirs registers, such as EPSG:3413.

const StyleCatalog = @This();

const std = @import("std");
const maplibre = @import("maplibre_native");

pub const Style = struct {
    key: []const u8,
    name: []const u8,
    provider: []const u8,
    source: Source,
    /// Where the camera goes for a style that covers one region.
    camera: ?maplibre.CameraOptions,

    pub const Source = union(enum) {
        url: []const u8,
        /// The style itself, for a style that no server hosts.
        json: []const u8,
    };
};

arena: std.heap.ArenaAllocator,
styles: []const Style,
/// The index of the style that the example starts with.
default: usize,

pub fn init(allocator: std.mem.Allocator) !StyleCatalog {
    var arena: std.heap.ArenaAllocator = .init(allocator);
    errdefer arena.deinit();
    const gpa = arena.allocator();
    // Numbers stay as their text, so a style's JSON passes on as it was.
    const root = try std.json.parseFromSliceLeaky(std.json.Value, gpa, @embedFile("styles.json"), .{
        .parse_numbers = false,
    });
    const entries = field(root, "styles", .array) orelse return error.MalformedCatalog;
    var styles: std.ArrayList(Style) = .empty;
    for (entries.items) |entry| {
        if (!drawable(entry)) continue;
        const source: Style.Source = if (field(entry, "url", .string)) |url|
            .{ .url = url }
        else if (entry.object.get("json")) |json|
            .{ .json = try std.json.Stringify.valueAlloc(gpa, json, .{}) }
        else
            return error.MalformedCatalog;
        try styles.append(gpa, .{
            .key = field(entry, "key", .string) orelse return error.MalformedCatalog,
            .name = field(entry, "name", .string) orelse return error.MalformedCatalog,
            .provider = field(entry, "provider", .string) orelse "",
            .source = source,
            .camera = try camera(entry),
        });
    }
    if (styles.items.len == 0) return error.MalformedCatalog;
    var catalog: StyleCatalog = .{ .arena = arena, .styles = styles.items, .default = 0 };
    catalog.default = catalog.find(field(root, "default", .string) orelse "") orelse 0;
    return catalog;
}

/// The index of the style of `key`.
pub fn find(self: *const StyleCatalog, key: []const u8) ?usize {
    for (self.styles, 0..) |style, index| {
        if (std.mem.eql(u8, style.key, key)) return index;
    }
    return null;
}

pub fn deinit(self: *StyleCatalog) void {
    self.arena.deinit();
}

fn drawable(entry: std.json.Value) bool {
    if (entry != .object or entry.object.get("terrain") != null) return false;
    const style = entry.object.get("json") orelse return true;
    const projection = field(style, "projection", .object) orelse return true;
    const kind = projection.get("type") orelse return true;
    if (kind != .string) return true;
    // The style specification's projections, which every map draws.
    for ([_][]const u8{ "mercator", "globe", "vertical-perspective" }) |spec| {
        if (std.mem.eql(u8, kind.string, spec)) return true;
    }
    return false;
}

fn camera(entry: std.json.Value) !?maplibre.CameraOptions {
    const options = entry.object.get("camera") orelse return null;
    const center = field(options, "center", .array) orelse return error.MalformedCatalog;
    if (center.items.len != 2) return error.MalformedCatalog;
    return .{
        .center = .{ .latitude = try number(center.items[1]), .longitude = try number(center.items[0]) },
        .zoom = if (options.object.get("zoom")) |zoom| try number(zoom) else null,
        .bearing = 0,
        .pitch = 0,
    };
}

fn number(value: std.json.Value) !f64 {
    return switch (value) {
        .number_string => |text| std.fmt.parseFloat(f64, text),
        else => error.MalformedCatalog,
    };
}

/// The member `name` of object `value`, when it's of `tag`.
fn field(
    value: std.json.Value,
    name: []const u8,
    comptime tag: std.meta.Tag(std.json.Value),
) ?@FieldType(std.json.Value, @tagName(tag)) {
    if (value != .object) return null;
    const member = value.object.get(name) orelse return null;
    return if (member == tag) @field(member, @tagName(tag)) else null;
}
