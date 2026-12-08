//! Builds the SDL example against the Zig binding in this checkout
//! (README.md).
//!
//! `-Dnative=<dir>` names an extracted native archive of the C library, as
//! `mise run package:native` packs it, which the binding builds and links
//! against. The executable finds the archive's shared library where it is.

const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});
    switch (target.result.os.tag) {
        .linux, .macos => {},
        else => @panic("the SDL example runs on Linux and macOS"),
    }

    // The source reads as `zig fmt` writes it.
    const fmt = b.addFmt(.{ .paths = &.{ b.path("build.zig"), b.path("src") }, .check = true });
    b.step("check", "Check the example's format").dependOn(&fmt.step);

    const native = b.option(
        []const u8,
        "native",
        "The absolute path of an extracted native archive of the C library (`mise run package:native`)",
    ) orelse {
        b.getInstallStep().dependOn(&b.addFail("pass -Dnative=<the absolute path of an extracted native archive>").step);
        return;
    };
    const maplibre = b.dependency("maplibre_native", .{
        .target = target,
        .optimize = optimize,
        .native = native,
    });

    const sdl = b.dependency("sdl", .{ .target = target, .optimize = optimize });
    const sdl_headers = b.addTranslateC(.{
        .root_source_file = b.addWriteFiles().add("sdl.h",
            \\#include <SDL3/SDL.h>
            \\// The example enters SDL's main callbacks itself.
            \\#define SDL_MAIN_NOIMPL
            \\#include <SDL3/SDL_main.h>
            \\
        ),
        .target = target,
        .optimize = optimize,
    });
    sdl_headers.addIncludePath(sdl.path("include"));

    const module = b.createModule(.{
        .root_source_file = b.path("src/main.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "maplibre_native", .module = maplibre.module("maplibre_native") },
            .{ .name = "sdl", .module = sdl_headers.createModule() },
        },
    });
    module.linkLibrary(sdl.artifact("SDL3"));
    // The styles that the example offers, which it shares with the others.
    module.addAnonymousImport("styles.json", .{ .root_source_file = b.path("../styles.json") });

    const exe = b.addExecutable(.{ .name = "maplibre-sdl-example", .root_module = module });
    b.installArtifact(exe);

    const run = b.addRunArtifact(exe);
    run.step.dependOn(b.getInstallStep());
    b.step("run", "Run the example").dependOn(&run.step);
}
