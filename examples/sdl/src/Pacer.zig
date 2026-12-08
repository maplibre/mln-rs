//! Paces the map's frames to the display on Linux, where the library has no
//! source of display refreshes: the window gets at most one frame per
//! refresh. The library presents each frame without waiting for the
//! display, and SDL has no frame clock for a window that it doesn't draw, so
//! a thread of the pacer's waits out the display's refresh period after each
//! demand.

const Pacer = @This();

const std = @import("std");
const c = @import("sdl");

thread: *c.SDL_Thread,
demanded: *c.SDL_Semaphore,
waiting: std.atomic.Value(bool) = .init(false),
stopping: std.atomic.Value(bool) = .init(false),
/// Wakes the event loop, from the pacer's thread.
wake: *const fn () void,
/// The display's refresh period, the least time between two frames.
period_ns: u64,

pub fn init(self: *Pacer, window: *c.SDL_Window, wake: *const fn () void) !void {
    self.* = .{
        .thread = undefined,
        .demanded = c.SDL_CreateSemaphore(0) orelse return error.SdlFailed,
        .wake = wake,
        .period_ns = refreshPeriod(window),
    };
    errdefer c.SDL_DestroySemaphore(self.demanded);
    self.thread = c.SDL_CreateThread(run, "frame pacer", self) orelse return error.SdlFailed;
}

pub fn deinit(self: *Pacer) void {
    self.stopping.store(true, .release);
    c.SDL_SignalSemaphore(self.demanded);
    c.SDL_WaitThread(self.thread, null);
    c.SDL_DestroySemaphore(self.demanded);
}

/// Whether the display is ready for another frame.
pub fn ready(self: *const Pacer) bool {
    return !self.waiting.load(.acquire);
}

/// A frame was demanded: the next waits for the next refresh, after which
/// the pacer wakes the event loop.
pub fn demanding(self: *Pacer) void {
    self.waiting.store(true, .release);
    c.SDL_SignalSemaphore(self.demanded);
}

fn run(data: ?*anyopaque) callconv(.c) c_int {
    const self: *Pacer = @ptrCast(@alignCast(data.?));
    var last = c.SDL_GetTicksNS();
    while (true) {
        c.SDL_WaitSemaphore(self.demanded);
        if (self.stopping.load(.acquire)) return 0;
        const now = c.SDL_GetTicksNS();
        if (now < last + self.period_ns) c.SDL_DelayPrecise(last + self.period_ns - now);
        last = c.SDL_GetTicksNS();
        self.waiting.store(false, .release);
        self.wake();
    }
}

/// The refresh period of the window's display, in nanoseconds.
pub fn refreshPeriod(window: *c.SDL_Window) u64 {
    const mode = c.SDL_GetCurrentDisplayMode(c.SDL_GetDisplayForWindow(window));
    const refresh_rate: f32 = if (mode != null and mode.*.refresh_rate > 0) mode.*.refresh_rate else 60;
    return @intFromFloat(std.time.ns_per_s / refresh_rate);
}
