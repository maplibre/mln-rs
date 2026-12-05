# The TurboModule's native library on Android: its JNI half and its
# installation, the surface view's JNI half and the surface registry, the
# Node-API shim over React Native's JSI, and mln_js's
# static library for the ABI, which
# `mise -E target-android run typescript:react-native-build` puts in
# libs/<abi>, with what it links against.
cmake_minimum_required(VERSION 3.22)
project(mln_react_native LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# Gradle reaches this file through the app's node_modules link.
file(REAL_PATH "${CMAKE_CURRENT_SOURCE_DIR}/.." package)
set(libs "${package}/android/libs/${ANDROID_ABI}")
if(NOT EXISTS "${libs}/libmln_js.a")
  message(FATAL_ERROR
    "mln_js isn't built for ${ANDROID_ABI}. Build it with:\n"
    "  mise -E target-android run typescript:react-native-build android")
endif()
file(READ "${libs}/native-static-libs.txt" native_libs)
separate_arguments(native_libs UNIX_COMMAND "${native_libs}")

find_package(ReactAndroid REQUIRED CONFIG)
find_package(fbjni REQUIRED CONFIG)

add_library(mln_react_native SHARED
  "${package}/cpp/install.cpp"
  "${package}/cpp/node_api_jsi.cpp"
  "${package}/cpp/surfaces.cpp"
  src/main/jni/OnLoad.cpp
)
target_include_directories(mln_react_native PRIVATE "${package}/cpp")
target_link_libraries(mln_react_native PRIVATE
  "${libs}/libmln_js.a"
  ${native_libs}
  ReactAndroid::jsi
  ReactAndroid::reactnative
  fbjni::fbjni
  android
)
