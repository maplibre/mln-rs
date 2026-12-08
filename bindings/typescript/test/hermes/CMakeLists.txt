# The desktop Hermes host (host.cpp), which runs the TypeScript binding's
# suite on Hermes as React Native runs the package: mln_js's static library
# over the Node-API shim of the React Native package (react-native/cpp).
# `mise run typescript:hermes-test` configures it with:
#
# - HERMES_DIR: tools/hermes-build.sh's directory, whose `src` holds Hermes's
#   sources and `build` its build.
# - MLN_JS_LIBRARY: mln_js's static library.
# - MLN_JS_NATIVE_LIBS: what the static library links against, as rustc's
#   `--print native-static-libs` says.
cmake_minimum_required(VERSION 3.21)
project(mln_hermes_host LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

set(HERMES_DIR "" CACHE PATH "Hermes's sources and build, from tools/hermes-build.sh")
set(MLN_JS_LIBRARY "" CACHE FILEPATH "mln_js's static library")
set(MLN_JS_NATIVE_LIBS "" CACHE STRING "What mln_js's static library links against")
foreach(variable HERMES_DIR MLN_JS_LIBRARY)
  if(NOT ${variable})
    message(FATAL_ERROR "set ${variable}")
  endif()
endforeach()

set(shim "${CMAKE_CURRENT_SOURCE_DIR}/../../react-native/cpp")
add_executable(mln-hermes-host host.cpp "${shim}/node_api_jsi.cpp")
target_include_directories(mln-hermes-host PRIVATE "${shim}")
# Hermes's headers, whose warnings aren't the host's.
target_include_directories(mln-hermes-host SYSTEM PRIVATE
  "${HERMES_DIR}/src/API"
  "${HERMES_DIR}/src/API/jsi"
  "${HERMES_DIR}/src/public"
  "${HERMES_DIR}/build/lib/config"
)
if(CMAKE_CXX_COMPILER_ID MATCHES "Clang|GNU")
  target_compile_options(mln-hermes-host PRIVATE -Wall -Wextra -Werror)
endif()
# rustc names Apple's frameworks as `-framework <name>`, two words, which the
# linker takes as one.
string(REGEX REPLACE "-framework ([A-Za-z0-9_]+)" "-Wl,-framework,\\1"
  native_libs "${MLN_JS_NATIVE_LIBS}")
separate_arguments(native_libs UNIX_COMMAND "${native_libs}")
target_link_libraries(mln-hermes-host PRIVATE
  "${HERMES_DIR}/build/lib/${CMAKE_SHARED_LIBRARY_PREFIX}hermesvm${CMAKE_SHARED_LIBRARY_SUFFIX}"
  "${HERMES_DIR}/build/jsi/${CMAKE_SHARED_LIBRARY_PREFIX}jsi${CMAKE_SHARED_LIBRARY_SUFFIX}"
  "${MLN_JS_LIBRARY}"
  ${native_libs}
)
set_target_properties(mln-hermes-host PROPERTIES
  BUILD_RPATH "${HERMES_DIR}/build/lib;${HERMES_DIR}/build/jsi"
)
