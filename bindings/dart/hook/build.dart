// Bundles the C library that Cargo builds, maplibre_native_c, as the
// package's code asset, which `@Native` functions resolve.
//
// The library is the one at the user-define `library`, a path relative to
// pubspec.yaml, or else the one that `mise run dart:build` copies to
// .dart_tool/maplibre_native.

import 'dart:io';

import 'package:code_assets/code_assets.dart';
import 'package:hooks/hooks.dart';

void main(List<String> args) async {
  await build(args, (input, output) async {
    if (!input.config.buildCodeAssets) return;
    final os = input.config.code.targetOS;
    final library =
        input.userDefines.path('library') ??
        input.packageRoot.resolve(
          '.dart_tool/maplibre_native/${os.dylibFileName('maplibre_native_c')}',
        );
    if (!File.fromUri(library).existsSync()) {
      throw StateError(
        'No C library at ${library.toFilePath()}: build it with '
        '`mise run dart:build`, or set the user-define `library`.',
      );
    }
    output.assets.code.add(
      CodeAsset(
        package: input.packageName,
        name: 'maplibre_native_c',
        linkMode: DynamicLoadingBundled(),
        file: library,
      ),
    );
    output.dependencies.add(library);
  });
}
