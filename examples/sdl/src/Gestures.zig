//! Input for the library's gesture recognizer, which moves the camera. A drag
//! pans, a right or Ctrl drag rotates and pitches, two fingers on a touch
//! screen pan, zoom, rotate and pitch, and a touchpad pinch zooms. The wheel
//! zooms about the pointer, a double click zooms in, or out with Shift, the
//! arrow keys pan, and plus and minus zoom. The recognizer keeps a release
//! gliding.
//!
//! Every method runs on the main thread.

const Gestures = @This();

const std = @import("std");
const maplibre = @import("maplibre_native");
const c = @import("sdl");
const MapView = @import("MapView.zig");
const Pacer = @import("Pacer.zig");

/// The mouse's pointer. A touch's is its finger's, from 1 on.
const mouse = 0;
const origin: maplibre.ScreenPoint = .{ .x = 0, .y = 0 };

view: *MapView,
/// The button that holds the mouse down.
button: ?u8 = null,
/// The touches that are down.
touches: [10]?u32 = @splat(null),
modes: maplibre.GestureModes = .{},
/// The scale that Wayland last reported for the pinch, since it began.
pinch_scale: f32 = 1,
/// When the recognizer next needs a tick, on SDL's clock in nanoseconds,
/// and the timer that wakes the event loop for it.
tick_at: ?u64 = null,
timer: c.SDL_TimerID = 0,

pub fn deinit(self: *Gestures) void {
    if (self.timer != 0) _ = c.SDL_RemoveTimer(self.timer);
}

/// Ticks the recognizer once it asked for a tick.
pub fn update(self: *Gestures) void {
    const at = self.tick_at orelse return;
    const recognizer = self.view.recognizer orelse return;
    const now = c.SDL_GetTicksNS();
    if (now < at) return;
    // The tick consumes its deadline, so the next frame tick waits a refresh.
    self.tick_at = null;
    var diagnostic: maplibre.Diagnostic = .{};
    const result = recognizer.tick(milliseconds(now), &diagnostic) catch
        return self.view.fail(diagnostic.message());
    self.schedule(result);
}

pub fn handle(self: *Gestures, event: *const c.SDL_Event) void {
    switch (event.type) {
        c.SDL_EVENT_MOUSE_BUTTON_DOWN, c.SDL_EVENT_MOUSE_BUTTON_UP => self.click(&event.button),
        c.SDL_EVENT_MOUSE_MOTION => if (event.motion.which != c.SDL_TOUCH_MOUSEID and self.button != null)
            self.input(event.motion.timestamp, .{ .pointer_move = .{
                .id = mouse,
                .position = self.point(event.motion.x, event.motion.y),
            } }),
        c.SDL_EVENT_MOUSE_WHEEL => self.scroll(&event.wheel),
        c.SDL_EVENT_FINGER_DOWN, c.SDL_EVENT_FINGER_MOTION, c.SDL_EVENT_FINGER_UP, c.SDL_EVENT_FINGER_CANCELED => self.touch(&event.tfinger),
        c.SDL_EVENT_PINCH_BEGIN, c.SDL_EVENT_PINCH_UPDATE, c.SDL_EVENT_PINCH_END => self.pinch(&event.pinch),
        c.SDL_EVENT_KEY_DOWN, c.SDL_EVENT_KEY_UP => self.key(&event.key),
        // The window can't see the end of a gesture or a held key from here.
        c.SDL_EVENT_WINDOW_FOCUS_LOST => self.cancel(event.window.timestamp),
        else => {},
    }
}

/// The left button drags, and the right one rotates and pitches. The others
/// mean nothing to the map. SDL turns touches into clicks too, which `touch`
/// handles instead.
fn click(self: *Gestures, button: *const c.SDL_MouseButtonEvent) void {
    if (button.which == c.SDL_TOUCH_MOUSEID) return;
    if (button.button != c.SDL_BUTTON_LEFT and button.button != c.SDL_BUTTON_RIGHT) return;
    const position = self.point(button.x, button.y);
    if (button.down and self.button == null) {
        self.button = button.button;
        self.input(button.timestamp, .{ .pointer_down = .{
            .id = mouse,
            .kind = .mouse,
            .position = position,
            .drag_action = if (button.button == c.SDL_BUTTON_RIGHT) .rotate else .pan,
            .flags = .{},
        } });
    } else if (!button.down and self.button == button.button) {
        self.button = null;
        self.input(button.timestamp, .{ .pointer_up = .{ .id = mouse, .position = position } });
    }
}

/// A wheel's detent zooms a third of a level about the pointer. SDL can't
/// tell a touchpad's scrolling from a wheel's, so both zoom.
fn scroll(self: *Gestures, wheel: *const c.SDL_MouseWheelEvent) void {
    const detents = if (wheel.direction == c.SDL_MOUSEWHEEL_FLIPPED) -wheel.y else wheel.y;
    self.input(wheel.timestamp, .{ .delta = step(self.point(wheel.mouse_x, wheel.mouse_y), origin, detents / 3) });
}

/// A touch screen's touches. A touchpad's are on the touchpad rather than the
/// window, and its pinches come from `pinch`.
fn touch(self: *Gestures, finger: *const c.SDL_TouchFingerEvent) void {
    if (c.SDL_GetTouchDeviceType(finger.touchID) != c.SDL_TOUCH_DEVICE_DIRECT) return;
    const id: u32 = @intCast(finger.fingerID % std.math.maxInt(u32) + 1);
    const slot = for (&self.touches) |*held| {
        if (held.* == id) break held;
    } else null;
    const position = self.touchPoint(finger);
    switch (finger.type) {
        c.SDL_EVENT_FINGER_DOWN => {
            const free = for (&self.touches) |*free| {
                if (free.* == null) break free;
            } else return;
            free.* = id;
            // Touches pinch, and a held second tap zooms.
            self.input(finger.timestamp, .{ .pointer_down = .{
                .id = id,
                .kind = .touch,
                .position = position,
                .drag_action = .pan,
                .flags = .{ .allow_pinch = true, .allow_tap_drag = true },
            } });
        },
        c.SDL_EVENT_FINGER_MOTION => if (slot != null)
            self.input(finger.timestamp, .{ .pointer_move = .{ .id = id, .position = position } }),
        c.SDL_EVENT_FINGER_UP => if (slot) |down| {
            down.* = null;
            self.input(finger.timestamp, .{ .pointer_up = .{ .id = id, .position = position } });
        },
        else => if (slot) |down| {
            down.* = null;
            self.input(finger.timestamp, .{ .pointer_cancel = .{ .id = id, .position = position } });
        },
    }
}

/// A touchpad's pinch zooms about the pointer, and glides on at the speed of
/// its last updates when it ends.
fn pinch(self: *Gestures, event: *const c.SDL_PinchFingerEvent) void {
    switch (event.type) {
        c.SDL_EVENT_PINCH_BEGIN => self.pinch_scale = 1,
        c.SDL_EVENT_PINCH_UPDATE => {
            var x: f32 = 0;
            var y: f32 = 0;
            _ = c.SDL_GetMouseState(&x, &y);
            // SDL passes on Wayland's scale since the pinch began, where other
            // platforms report the change since the last update.
            var scale = event.scale;
            if (MapView.usesWayland()) {
                scale = event.scale / self.pinch_scale;
                self.pinch_scale = event.scale;
            }
            self.input(event.timestamp, .{ .delta = .{
                .anchor = self.point(x, y),
                .discrete = false,
                .pan = origin,
                .zoom = std.math.log2(@as(f64, scale)),
                .bearing = 0,
                .pitch = 0,
            } });
        },
        else => self.input(event.timestamp, .{ .delta_end = .{} }),
    }
}

/// Held Ctrl rotates and pitches on a drag, and held Shift zooms out on a
/// double click. The arrow keys pan, and plus and minus zoom.
fn key(self: *Gestures, event: *const c.SDL_KeyboardEvent) void {
    const modes: maplibre.GestureModes = .{
        .rotate = event.mod & c.SDL_KMOD_CTRL != 0,
        .zoom_out = event.mod & c.SDL_KMOD_SHIFT != 0,
    };
    if (!std.meta.eql(modes, self.modes)) {
        self.modes = modes;
        self.input(event.timestamp, .{ .modes = modes });
    }
    if (!event.down) return;
    const distance = 100;
    const delta: maplibre.GestureDelta = switch (event.key) {
        c.SDLK_LEFT => step(null, .{ .x = distance, .y = 0 }, 0),
        c.SDLK_RIGHT => step(null, .{ .x = -distance, .y = 0 }, 0),
        c.SDLK_UP => step(null, .{ .x = 0, .y = distance }, 0),
        c.SDLK_DOWN => step(null, .{ .x = 0, .y = -distance }, 0),
        c.SDLK_PLUS, c.SDLK_EQUALS, c.SDLK_KP_PLUS => step(null, origin, 1),
        c.SDLK_MINUS, c.SDLK_KP_MINUS => step(null, origin, -1),
        else => return,
    };
    self.input(event.timestamp, .{ .delta = delta });
}

/// A step that the recognizer eases the camera through, about `anchor` or
/// the camera's center.
fn step(anchor: ?maplibre.ScreenPoint, pan: maplibre.ScreenPoint, zoom: f64) maplibre.GestureDelta {
    return .{ .anchor = anchor, .discrete = true, .pan = pan, .zoom = zoom, .bearing = 0, .pitch = 0 };
}

/// Cancels the pointers that are down and lets go of the held keys.
fn cancel(self: *Gestures, timestamp: u64) void {
    if (self.button != null) {
        self.button = null;
        self.input(timestamp, .{ .pointer_cancel = .{ .id = mouse, .position = origin } });
    }
    for (&self.touches) |*slot| if (slot.*) |id| {
        slot.* = null;
        self.input(timestamp, .{ .pointer_cancel = .{ .id = id, .position = origin } });
    };
    self.modes = .{};
    self.input(timestamp, .{ .modes = .{} });
}

fn input(self: *Gestures, timestamp: u64, gesture_input: maplibre.GestureInput) void {
    const recognizer = self.view.recognizer orelse return;
    var diagnostic: maplibre.Diagnostic = .{};
    const result = recognizer.handleInput(gesture_input, milliseconds(timestamp), &diagnostic) catch
        return self.view.fail(diagnostic.message());
    self.schedule(result);
}

/// Wakes the event loop when the recognizer next needs a tick: at the next
/// refresh of the window's display, or at the time it asks for. A frame tick
/// that is already due by then stays, so input faster than the display can't
/// put it off.
fn schedule(self: *Gestures, result: maplibre.GestureResult) void {
    const now = c.SDL_GetTicksNS();
    self.tick_at = switch (result.next_tick) {
        .frame => @min(self.tick_at orelse std.math.maxInt(u64), now + Pacer.refreshPeriod(self.view.window)),
        .at => @intFromFloat(@max(0, result.next_tick_ms) * std.time.ns_per_ms),
        else => null,
    };
    if (self.timer != 0) _ = c.SDL_RemoveTimer(self.timer);
    self.timer = 0;
    const at = self.tick_at orelse return;
    self.timer = c.SDL_AddTimerNS(at -| now, onTimer, self);
}

/// Runs on SDL's timer thread, and reads only what never changes.
fn onTimer(data: ?*anyopaque, _: c.SDL_TimerID, _: u64) callconv(.c) u64 {
    const self: *Gestures = @ptrCast(@alignCast(data.?));
    self.view.wake();
    return 0;
}

/// A point in window coordinates, in the map's logical pixels.
fn point(self: *const Gestures, x: f32, y: f32) maplibre.ScreenPoint {
    const scale = self.view.logicalPerPoint();
    return .{ .x = x * scale, .y = y * scale };
}

/// A touch's point, which SDL reports as a fraction of the window's size.
fn touchPoint(self: *const Gestures, finger: *const c.SDL_TouchFingerEvent) maplibre.ScreenPoint {
    var width: c_int = 0;
    var height: c_int = 0;
    _ = c.SDL_GetWindowSize(self.view.window, &width, &height);
    return self.point(finger.x * @as(f32, @floatFromInt(width)), finger.y * @as(f32, @floatFromInt(height)));
}

/// SDL's timestamps and ticks, in nanoseconds, in the recognizer's
/// milliseconds.
fn milliseconds(nanoseconds: u64) f64 {
    return @as(f64, @floatFromInt(nanoseconds)) / std.time.ns_per_ms;
}
