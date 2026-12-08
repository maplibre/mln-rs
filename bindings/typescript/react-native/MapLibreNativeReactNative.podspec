# The TurboModule on iOS: the module, mln_js's static library for the
# device and the simulator (ios/MlnJs.xcframework, which
# `mise -E target-apple run typescript:react-native-build` builds), and the
# Node-API shim over React Native's JSI that the library calls.
require "json"

package = JSON.parse(File.read(File.join(__dir__, "package.json")))

Pod::Spec.new do |s|
  s.name = "MapLibreNativeReactNative"
  s.version = package["version"]
  s.summary = package["description"]
  s.homepage = "https://github.com/maplibre/mln-rs"
  s.license = package["license"]
  s.authors = "MapLibre contributors"
  s.platforms = { :ios => min_ios_version_supported }
  s.source = { :git => "https://github.com/maplibre/mln-rs.git", :tag => "v#{s.version}" }

  s.source_files = ["ios/*.{h,mm}", "cpp/*.{h,cpp}"]
  s.public_header_files = "ios/*.h"
  s.vendored_frameworks = "ios/MlnJs.xcframework"
  # What mln_js links against.
  s.frameworks = %w[Foundation CoreFoundation CoreGraphics CoreText QuartzCore Metal IOSurface UIKit]
  s.libraries = %w[sqlite3 iconv]
  s.pod_target_xcconfig = {
    "HEADER_SEARCH_PATHS" => "\"${PODS_TARGET_SRCROOT}/cpp\"",
    "CLANG_CXX_LANGUAGE_STANDARD" => "c++20",
  }

  # React Native's helper adds JSI and React Native's other pods.
  install_modules_dependencies(s)
end
