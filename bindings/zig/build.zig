//! Builds the Zig binding of mln-rs's C API and runs its tests (README.md).
//!
//! `-Dnative=<dir>` names an extracted native archive of the C library, as
//! `mise run package:native` packs it, whose headers translate-c reads and
//! whose shared library the binding links. `binding-gen emit zig` generates
//! the binding's source from the binding model at build time, through Cargo
//! in this repository.

const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});
    const test_step = b.step("test", "Check the binding's format and run its tests");
    const native = b.option(
        []const u8,
        "native",
        "The absolute path of an extracted native archive of the C library (`mise run package:native`)",
    ) orelse {
        test_step.dependOn(&b.addFail("pass -Dnative=<the absolute path of an extracted native archive>").step);
        return;
    };
    if (!std.fs.path.isAbsolute(native)) std.debug.panic("-Dnative must be an absolute path, not {s}", .{native});
    const include = b.pathJoin(&.{ native, "include" });
    const lib = b.pathJoin(&.{ native, "lib" });

    // Cargo decides whether the generator is stale, so the step always runs.
    const generate = b.addSystemCommand(&.{
        "cargo", "run", "--quiet", "--locked", "--package", "mln-rs-binding-gen", "--",
        "emit",  "zig", "--out",
    });
    generate.setCwd(b.path("../.."));
    generate.has_side_effects = true;
    const generated = generate.addOutputDirectoryArg("generated");

    const translate = b.addTranslateC(.{
        .root_source_file = .{ .cwd_relative = b.pathJoin(&.{ include, "maplibre_native_c.h" }) },
        .target = target,
        .optimize = optimize,
    });
    translate.addIncludePath(.{ .cwd_relative = include });
    const c = translate.createModule();

    const errors = b.createModule(.{
        .root_source_file = generated.path(b, "errors.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "c", .module = c }},
    });
    const support = b.createModule(.{
        .root_source_file = b.path("src/support.zig"),
        .target = target,
        .optimize = optimize,
        .link_libc = true,
        .imports = &.{
            .{ .name = "c", .module = c },
            .{ .name = "errors", .module = errors },
        },
    });
    const maplibre_native = b.addModule("maplibre_native", .{
        .root_source_file = generated.path(b, "maplibre_native.zig"),
        .target = target,
        .optimize = optimize,
        .link_libc = true,
        .imports = &.{
            .{ .name = "c", .module = c },
            .{ .name = "support", .module = support },
        },
    });
    for ([_]*std.Build.Module{ support, maplibre_native }) |module| {
        module.addLibraryPath(.{ .cwd_relative = lib });
        module.addRPath(.{ .cwd_relative = lib });
        module.linkSystemLibrary("maplibre_native_c", .{ .use_pkg_config = .no });
    }

    // The generated source, the emitter's snapshot of the shapes that the C
    // API's surface lacks, and the handwritten code read as `zig fmt` writes.
    const fmt = b.addFmt(.{
        .paths = &.{
            generated.path(b, "maplibre_native.zig"),
            generated.path(b, "errors.zig"),
            b.path("../../tools/binding-gen/tests/fixtures/surface/zig"),
            b.path("build.zig"),
            b.path("src"),
            b.path("tests"),
        },
        .check = true,
    });
    test_step.dependOn(&fmt.step);

    const support_tests = b.addTest(.{ .name = "support", .root_module = support });
    test_step.dependOn(&b.addRunArtifact(support_tests).step);
    const binding_tests = b.addTest(.{
        .name = "binding",
        .root_module = b.createModule(.{
            .root_source_file = b.path("tests/main.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "c", .module = c },
                .{ .name = "maplibre_native", .module = maplibre_native },
            },
        }),
    });
    test_step.dependOn(&b.addRunArtifact(binding_tests).step);
    // `zig build` compiles the binding and its tests without running them.
    b.getInstallStep().dependOn(&support_tests.step);
    b.getInstallStep().dependOn(&binding_tests.step);
}
