# The app's native module, libohos_window.so (ohos_window.c), which
# build-hap.sh configures with the OpenHarmony SDK's toolchain file and
# OHOS_ARCH, and packs into the HAP beside the binding's.
cmake_minimum_required(VERSION 3.22)
project(mln_arkui_example LANGUAGES C)

find_library(ACE_NAPI NAMES ace_napi.z REQUIRED)
find_library(NATIVE_WINDOW NAMES native_window REQUIRED)

add_library(ohos_window SHARED ohos_window.c)
set_target_properties(ohos_window PROPERTIES
  C_STANDARD 17
  C_STANDARD_REQUIRED YES
  C_VISIBILITY_PRESET hidden)
target_compile_options(ohos_window PRIVATE -Wall -Wextra -Werror
  -Wno-unused-command-line-argument)
target_link_libraries(ohos_window PRIVATE "${ACE_NAPI}" "${NATIVE_WINDOW}")
