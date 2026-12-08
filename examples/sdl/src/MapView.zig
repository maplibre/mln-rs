//! A continuous map on an SDL window. The view attaches a render session to
//! the window's native surface, and the session renders on a library thread
//! with a device that it creates.
//!
//! Every method runs on the main thread. The completions and the runtime's
//! events come through a delivery queue that `update` dispatches on the main
//! thread. The session's wakes run on the library's threads, where they only
//! set flags and wake the event loop.

const MapView = @This();

const std = @import("std");
const builtin = @import("builtin");
const maplibre = @import("maplibre_native");
const c = @import("sdl");
const Pacer = @import("Pacer.zig");
const StyleCatalog = @import("StyleCatalog.zig");

const log = std.log.scoped(.map);
const allocator = std.heap.smp_allocator;

/// The session paces its own frames on macOS. Elsewhere the library has no
/// source of display refreshes, so the view's pacer demands them.
const library_paced = builtin.os.tag == .macos;

pub const Status = union(enum) {
    loading,
    loaded,
    failed: []const u8,
};

window: *c.SDL_Window,
/// Wakes the event loop, from any thread.
wake: *const fn () void,
catalog: StyleCatalog,
/// The index of the style that the map shows.
style: usize,
status: Status = .loading,
queue: maplibre.DeliveryQueue,
runtime: maplibre.Runtime,
map: maplibre.Map,
/// Moves the map's camera with the window's input, once the map is ready.
recognizer: ?maplibre.GestureRecognizer = null,
session: ?maplibre.RenderSession = null,
/// The scale factor of the window's display and the window's size in
/// logical pixels, and what the session last got.
extent: maplibre.LogicalExtent,
session_extent: ?maplibre.LogicalExtent = null,
pacer: if (library_paced) void else Pacer = undefined,
/// SDL's view of the window on macOS, which holds the Metal layer.
metal_view: if (builtin.os.tag == .macos) ?c.SDL_MetalView else void = if (builtin.os.tag == .macos) null else {},

// Set on the library's threads.
redraw_woken: std.atomic.Value(bool) = .init(false),
frames_woken: std.atomic.Value(bool) = .init(false),

/// The session has something new to draw.
frame_wanted: bool = false,
/// The next frame draws even when nothing changed.
force: bool = false,
/// A demand that has no frame result yet.
frame_pending: bool = false,
/// The window can't take frames, as while it's hidden.
hidden: bool = false,

/// Starts the runtime and creates the map, which `update` attaches to the
/// window once it's ready, with the style of `style_key`, or else the
/// catalog's default. `wake` wakes the event loop, which then calls
/// `update`. The view stays where it is until `deinit`, as the library's
/// threads use it.
pub fn init(self: *MapView, window: *c.SDL_Window, wake: *const fn () void, style_key: ?[]const u8) !void {
    var diagnostic: maplibre.Diagnostic = .{};
    errdefer log.err("the map couldn't start: {s}", .{diagnostic.message()});

    var catalog: StyleCatalog = try .init(allocator);
    errdefer catalog.deinit();
    self.* = .{
        .window = window,
        .wake = wake,
        .catalog = catalog,
        .style = if (style_key) |key| catalog.find(key) orelse catalog.default else catalog.default,
        .queue = undefined,
        .runtime = undefined,
        .map = undefined,
        .extent = try windowExtent(window),
    };
    self.queue = try .create(.init(self, wakeLoop, null), &diagnostic);
    errdefer self.queue.deinit();
    self.runtime = try .create(.{}, &diagnostic);
    errdefer self.runtime.dispose(null) catch {};
    try self.runtime.setEventHandler(.{
        .callback = .init(self, onEvents, null),
        .queue = self.queue,
    }, null, &diagnostic);
    self.map = try self.runtime.createMap(.{
        .initial_extent = self.extent,
        .map_mode = .continuous,
        .event_mask = .{ .map_style_loaded = true, .map_loading_failed = true, .map_render_error = true },
    }, self.completion(void, onMapReady), &diagnostic);
    if (!library_paced) try self.pacer.init(window, wake);
}

/// Releases the session, the map and the runtime. The session lets go of
/// the window before this returns, so the window can go next.
pub fn deinit(self: *MapView) void {
    if (self.session) |session| release(session, "session");
    if (self.recognizer) |recognizer| recognizer.deinit();
    if (builtin.os.tag == .macos) if (self.metal_view) |view| c.SDL_Metal_DestroyView(view);
    if (!library_paced) self.pacer.deinit();
    release(self.map, "map");
    release(self.runtime, "runtime");
    self.queue.deinit();
    self.setStatus(.loading);
    self.catalog.deinit();
}

/// Releases `object` and waits until its teardown completes.
fn release(object: anytype, comptime name: []const u8) void {
    const Released = struct {
        done: *c.SDL_Semaphore,

        fn complete(released: *@This(), result: maplibre.Completion(void).Result) void {
            _ = result.value catch log.warn(name ++ " release failed: {s}", .{result.message});
            c.SDL_SignalSemaphore(released.done);
        }
    };
    var released: Released = .{ .done = c.SDL_CreateSemaphore(0) orelse return };
    defer c.SDL_DestroySemaphore(released.done);
    var diagnostic: maplibre.Diagnostic = .{};
    object.release(.init(&released, Released.complete, null), &diagnostic) catch {
        log.warn("couldn't release the " ++ name ++ ": {s}", .{diagnostic.message()});
        return;
    };
    c.SDL_WaitSemaphore(released.done);
}

/// Acts on what the library reported since the last update.
pub fn update(self: *MapView) void {
    self.queue.dispatch(null) catch |err| log.warn("couldn't dispatch the map's calls: {t}", .{err});
    if (self.frames_woken.swap(false, .acq_rel)) self.drainFrameResults();
    if (self.redraw_woken.swap(false, .acq_rel)) self.frame_wanted = true;
    self.demandFrame();
}

pub fn currentStyle(self: *const MapView) StyleCatalog.Style {
    return self.catalog.styles[self.style];
}

/// Shows the style `step` places after the current one in the catalog.
pub fn cycleStyle(self: *MapView, step: isize) void {
    const count: isize = @intCast(self.catalog.styles.len);
    self.style = @intCast(@mod(@as(isize, @intCast(self.style)) + step, count));
    self.loadStyle();
}

fn loadStyle(self: *MapView) void {
    self.setStatus(.loading);
    const style = self.currentStyle();
    var diagnostic: maplibre.Diagnostic = .{};
    const loaded = switch (style.source) {
        .url => |url| self.map.setStyleUrl(url, null, &diagnostic),
        .json => |json| self.map.setStyleJson(json, null, &diagnostic),
    };
    loaded catch return self.fail(diagnostic.message());
    if (style.camera) |camera| {
        self.map.updateCamera(.ease, camera, .{ .duration_ms = 800 }, null, &diagnostic) catch
            return self.fail(diagnostic.message());
    }
}

/// Draws a frame even if nothing changed, such as when the window shows
/// again.
pub fn redraw(self: *MapView) void {
    self.hidden = false;
    self.frame_wanted = true;
    self.force = true;
    self.demandFrame();
}

/// Gives the session the window's new size and scale factor, after the
/// window changes size or moves to a display with another scale factor.
pub fn resize(self: *MapView) void {
    self.extent = windowExtent(self.window) catch return;
    const session = self.session orelse return;
    const current = self.session_extent orelse return;
    if (std.meta.eql(self.extent, current)) return;
    var diagnostic: maplibre.Diagnostic = .{};
    session.resize(self.extent, null, &diagnostic) catch return self.fail(diagnostic.message());
    self.session_extent = self.extent;
}

/// How many of the map's logical pixels a point of SDL's window coordinates
/// spans. Window coordinates are pixels on some platforms, and scaled ones on
/// others.
pub fn logicalPerPoint(self: *const MapView) f64 {
    return c.SDL_GetWindowPixelDensity(self.window) / self.extent.scale_factor;
}

/// A completion that runs `complete` in the view's queue.
fn completion(
    self: *MapView,
    comptime T: type,
    comptime complete: fn (*MapView, maplibre.Completion(T).Result) void,
) maplibre.Completion(T) {
    var result: maplibre.Completion(T) = .init(self, complete, null);
    result.queue = self.queue;
    return result;
}

fn onMapReady(self: *MapView, result: maplibre.Completion(void).Result) void {
    _ = result.value catch return self.fail(result.message);
    var diagnostic: maplibre.Diagnostic = .{};
    self.recognizer = self.map.createGestureRecognizer(allocator, .{}, &diagnostic) catch
        return self.fail(diagnostic.message());
    self.map.updateCamera(.jump, .{
        .center = .{ .latitude = 48.8584, .longitude = 2.2945 },
        .zoom = 15.5,
        .bearing = -30,
        .pitch = 55,
    }, .{}, null, &diagnostic) catch return self.fail(diagnostic.message());
    self.loadStyle();
    self.attach(&diagnostic) catch return self.fail(diagnostic.message());
}

/// Attaches a session to the window's native surface. With no device, the
/// session creates one with the default options, on a backend that renders
/// to the surface.
fn attach(self: *MapView, diagnostic: *maplibre.Diagnostic) !void {
    const size: maplibre.LogicalSize = .{ .width = self.extent.width, .height = self.extent.height };
    const properties = c.SDL_GetWindowProperties(self.window);
    const target: maplibre.RenderTarget = switch (builtin.os.tag) {
        .linux => if (usesWayland()) .{ .wayland_surface = .{
            .logical_size = size,
            .display = c.SDL_GetPointerProperty(properties, c.SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER, null) orelse
                return error.NoNativeWindow,
            .surface = c.SDL_GetPointerProperty(properties, c.SDL_PROP_WINDOW_WAYLAND_SURFACE_POINTER, null) orelse
                return error.NoNativeWindow,
        } } else .{ .xlib_window = .{
            .logical_size = size,
            .display = c.SDL_GetPointerProperty(properties, c.SDL_PROP_WINDOW_X11_DISPLAY_POINTER, null) orelse
                return error.NoNativeWindow,
            .window = @bitCast(c.SDL_GetNumberProperty(properties, c.SDL_PROP_WINDOW_X11_WINDOW_NUMBER, 0)),
        } },
        .macos => target: {
            const view = c.SDL_Metal_CreateView(self.window) orelse return error.NoNativeWindow;
            self.metal_view = view;
            break :target .{ .metal_layer = .{
                .logical_size = size,
                .layer = c.SDL_Metal_GetLayer(view) orelse return error.NoNativeWindow,
            } };
        },
        else => @compileError("the SDL example runs on Linux and macOS"),
    };
    self.session = try self.map.attach(allocator, target, null, .{
        .driver = .core_worker,
        .producer_sync_kinds = .{},
        .frame_wake = .init(self, onFrameWake, null),
        .redraw_wake = if (library_paced) null else .init(self, onRedrawWake, null),
        .keep_depth = false,
    }, self.completion(void, onAttached), diagnostic);
}

fn onAttached(self: *MapView, result: maplibre.Completion(void).Result) void {
    _ = result.value catch return self.fail(result.message);
    const session = self.session.?;
    self.session_extent = .{ .width = self.extent.width, .height = self.extent.height, .scale_factor = self.extent.scale_factor };
    var diagnostic: maplibre.Diagnostic = .{};
    // The library demands each frame at a refresh of the display that shows
    // the window.
    if (library_paced) session.setFramePacing(.{ .view = self.metal_view.? }, &diagnostic) catch
        return self.fail(diagnostic.message());
    // The window may have changed while the session attached.
    self.resize();
    self.redraw();
}

/// Whether SDL drives the window through Wayland rather than X11.
pub fn usesWayland() bool {
    const driver = c.SDL_GetCurrentVideoDriver() orelse return false;
    return std.mem.eql(u8, std.mem.span(driver), "wayland");
}

/// Demands a frame when the session has one to draw and the display is ready
/// for it. One demand runs at a time.
fn demandFrame(self: *MapView) void {
    if (library_paced) return;
    const session = self.session orelse return;
    if (self.session_extent == null) return;
    if (!self.frame_wanted or self.frame_pending or self.hidden or !self.pacer.ready()) return;
    self.pacer.demanding();
    var diagnostic: maplibre.Diagnostic = .{};
    session.demandFrame(.{ .flags = .{ .force = self.force }, .token = 0 }, &diagnostic) catch
        return self.fail(diagnostic.message());
    self.frame_wanted = false;
    self.force = false;
    self.frame_pending = true;
}

fn drainFrameResults(self: *MapView) void {
    const session = self.session orelse return;
    var diagnostic: maplibre.Diagnostic = .{};
    const results = session.drainFrameResults(&diagnostic) catch return self.fail(diagnostic.message());
    for (0..results.len) |index| {
        self.frame_pending = false;
        switch (results.at(index).disposition) {
            .rendered, .no_update, .superseded => {},
            // The window can't take frames; demand one again once it shows.
            .target_not_ready => {
                self.hidden = true;
                self.frame_wanted = true;
            },
            .failed => {
                const failure = session.getFailure(allocator, null) catch
                    return self.fail("The map failed to render a frame.");
                defer allocator.free(failure);
                self.fail(failure);
            },
            _ => {},
        }
    }
}

/// The window's size in logical pixels, from its size in pixels and its
/// display's scale factor.
fn windowExtent(window: *c.SDL_Window) !maplibre.LogicalExtent {
    var width: c_int = 0;
    var height: c_int = 0;
    if (!c.SDL_GetWindowSizeInPixels(window, &width, &height)) return error.SdlFailed;
    const display_scale: f64 = c.SDL_GetWindowDisplayScale(window);
    const scale = if (display_scale > 0) display_scale else 1;
    return .{
        .width = @max(1, @as(u32, @intFromFloat(@round(@as(f64, @floatFromInt(width)) / scale)))),
        .height = @max(1, @as(u32, @intFromFloat(@round(@as(f64, @floatFromInt(height)) / scale)))),
        .scale_factor = scale,
    };
}

/// Shows an error until another style loads.
pub fn fail(self: *MapView, message: []const u8) void {
    log.err("the map failed: {s}", .{message});
    if (self.status == .failed) return;
    const copy = allocator.dupe(u8, message) catch return;
    self.setStatus(.{ .failed = copy });
}

fn setStatus(self: *MapView, status: Status) void {
    if (self.status == .failed) allocator.free(self.status.failed);
    self.status = status;
}

fn onEvents(self: *MapView, events: maplibre.Strided(maplibre.RuntimeEvent)) void {
    for (0..events.len) |index| {
        const event = events.at(index) catch continue;
        const source = event.source orelse continue;
        if (source.handle != self.map.handle) continue;
        switch (event.event_type) {
            .map_style_loaded => {
                if (self.status == .loading) self.setStatus(.loaded);
                if (self.currentStyle().terrain) |terrain| self.addTerrain(terrain);
            },
            .map_loading_failed, .map_render_error => self.fail(event.message orelse "The map failed to load."),
            else => {},
        }
    }
}

/// Adds `terrain` to the loaded style: its source, the style's terrain on it,
/// a hillshade under the layer that it names, if the style has it, and a sky
/// if the style has none. The map runs the commands in order.
fn addTerrain(self: *MapView, terrain: StyleCatalog.Terrain) void {
    const Terrain = StyleCatalog.Terrain;
    const edited = self.completion(maplibre.MapUpdate, onTerrainEdited);
    var diagnostic: maplibre.Diagnostic = .{};
    self.map.addStyleSourceJson(Terrain.source_id, terrain.source, edited, &diagnostic) catch
        return self.fail(diagnostic.message());
    self.map.setStyleRootProperty("terrain", terrain.terrain, edited, &diagnostic) catch
        return self.fail(diagnostic.message());
    if (terrain.hillshade != null) {
        self.map.listStyleLayers(self.completion([]const maplibre.StyleLayerInfo, onLayersListed), &diagnostic) catch
            return self.fail(diagnostic.message());
    }
    if (terrain.sky != null) {
        self.map.getStyleRootProperty("sky", self.completion(?[]const u8, onSkyRead), &diagnostic) catch
            return self.fail(diagnostic.message());
    }
}

/// Adds the hillshade under the layer that it names, once the style's layers
/// show whether the style has it.
fn onLayersListed(self: *MapView, result: maplibre.Completion([]const maplibre.StyleLayerInfo).Result) void {
    const layers = result.value catch return self.fail(result.message);
    const hillshade = (self.currentStyle().terrain orelse return).hillshade orelse return;
    const before = for (layers) |layer| {
        if (hillshade.before) |name| if (std.mem.eql(u8, layer.id, name)) break name;
    } else null;
    var diagnostic: maplibre.Diagnostic = .{};
    const edited = self.completion(maplibre.MapUpdate, onTerrainEdited);
    self.map.addStyleLayerJson(hillshade.layer, before, edited, &diagnostic) catch
        return self.fail(diagnostic.message());
}

/// Adds the terrain's sky, unless the style has one.
fn onSkyRead(self: *MapView, result: maplibre.Completion(?[]const u8).Result) void {
    const current = result.value catch return self.fail(result.message);
    if (current != null) return;
    const sky = (self.currentStyle().terrain orelse return).sky orelse return;
    var diagnostic: maplibre.Diagnostic = .{};
    const edited = self.completion(maplibre.MapUpdate, onTerrainEdited);
    self.map.setStyleRootProperty("sky", sky, edited, &diagnostic) catch
        return self.fail(diagnostic.message());
}

fn onTerrainEdited(self: *MapView, result: maplibre.Completion(maplibre.MapUpdate).Result) void {
    _ = result.value catch return self.fail(result.message);
}

fn wakeLoop(self: *MapView) void {
    self.wake();
}

fn onRedrawWake(self: *MapView) void {
    self.redraw_woken.store(true, .release);
    self.wake();
}

fn onFrameWake(self: *MapView) void {
    self.frames_woken.store(true, .release);
    self.wake();
}
