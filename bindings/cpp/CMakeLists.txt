# The C++ binding of mln-rs's C API (README.md): a header-only library over
# the shared C library of an extracted native archive, whose generated
# headers binding-gen writes at build time through Cargo in this repository.
#
# MapLibreNative::cpp is the binding and MapLibreNative::c the C library,
# from add_subdirectory() of this directory or, once installed,
# find_package(MapLibreNativeCpp).
cmake_minimum_required(VERSION 3.26)
project(MapLibreNativeCpp LANGUAGES CXX)

set(MLN_NATIVE_DIR
    ""
    CACHE PATH
          "The extracted native archive of the C library, as `mise run package:native` packs it"
)
option(MLN_CPP_TESTS "Build the binding's tests" ${PROJECT_IS_TOP_LEVEL})

if(NOT EXISTS "${MLN_NATIVE_DIR}/manifest.json")
  message(
    FATAL_ERROR
      "Set MLN_NATIVE_DIR to an extracted native archive of the C library, not '${MLN_NATIVE_DIR}'"
  )
endif()
file(READ "${MLN_NATIVE_DIR}/manifest.json" manifest)
string(JSON MLN_VERSION GET "${manifest}" version)

include(GNUInstallDirs)

# The C library, which the archive holds for one platform: a DLL in bin/
# beside its import library in lib/ on Windows, and a shared library in lib/
# elsewhere.
add_library(maplibre_native_c SHARED IMPORTED GLOBAL)
add_library(MapLibreNative::c ALIAS maplibre_native_c)
if(WIN32)
  set(native_runtime "bin/maplibre_native_c.dll")
  set(native_implib "lib/maplibre_native_c.dll.lib")
  set_target_properties(
    maplibre_native_c PROPERTIES IMPORTED_IMPLIB
                                 "${MLN_NATIVE_DIR}/${native_implib}"
  )
else()
  set(native_runtime
      "lib/${CMAKE_SHARED_LIBRARY_PREFIX}maplibre_native_c${CMAKE_SHARED_LIBRARY_SUFFIX}"
  )
endif()
set_target_properties(
  maplibre_native_c
  PROPERTIES IMPORTED_LOCATION "${MLN_NATIVE_DIR}/${native_runtime}"
             INTERFACE_INCLUDE_DIRECTORIES "${MLN_NATIVE_DIR}/include"
)

# The generated headers. Cargo decides whether the generator is stale, so the
# target always runs, and copies the headers over only when they change, so
# that what includes them rebuilds only then.
find_program(CARGO cargo REQUIRED)
cmake_path(
  ABSOLUTE_PATH CMAKE_CURRENT_SOURCE_DIR NORMALIZE OUTPUT_VARIABLE source_dir
)
cmake_path(GET source_dir PARENT_PATH bindings_dir)
cmake_path(GET bindings_dir PARENT_PATH repo_dir)
set(generated_dir "${CMAKE_CURRENT_BINARY_DIR}/generated")
set(generated_headers "${generated_dir}/maplibre_native.hpp"
                      "${generated_dir}/maplibre_native/errors.hpp"
)
add_custom_target(
  maplibre_native_cpp_generate
  COMMAND "${CARGO}" run --quiet --locked --package mln-rs-binding-gen -- emit
          cpp --out "${CMAKE_CURRENT_BINARY_DIR}/generating"
  COMMAND
    "${CMAKE_COMMAND}" -E copy_directory_if_different
    "${CMAKE_CURRENT_BINARY_DIR}/generating" "${generated_dir}"
  WORKING_DIRECTORY "${repo_dir}"
  BYPRODUCTS ${generated_headers}
  COMMENT "Generating the C++ binding"
  VERBATIM
)

add_library(maplibre_native_cpp INTERFACE)
add_library(MapLibreNative::cpp ALIAS maplibre_native_cpp)
# A dependency of an interface library becomes one of each target that links
# it.
add_dependencies(maplibre_native_cpp maplibre_native_cpp_generate)
target_include_directories(
  maplibre_native_cpp INTERFACE "${CMAKE_CURRENT_SOURCE_DIR}/include"
                                "${generated_dir}"
)
target_compile_features(maplibre_native_cpp INTERFACE cxx_std_20)
target_link_libraries(maplibre_native_cpp INTERFACE MapLibreNative::c)

# The installed package: the archive's headers and library, the binding's
# headers, and the config that find_package() reads.
install(DIRECTORY "${MLN_NATIVE_DIR}/include/"
        DESTINATION "${CMAKE_INSTALL_INCLUDEDIR}"
)
install(DIRECTORY include/ DESTINATION "${CMAKE_INSTALL_INCLUDEDIR}")
install(
  DIRECTORY "${generated_dir}/"
  DESTINATION "${CMAKE_INSTALL_INCLUDEDIR}"
  FILES_MATCHING
  PATTERN "*.hpp"
)
cmake_path(GET native_runtime PARENT_PATH native_runtime_dir)
install(FILES "${MLN_NATIVE_DIR}/${native_runtime}"
        DESTINATION "${native_runtime_dir}"
)
if(WIN32)
  install(FILES "${MLN_NATIVE_DIR}/${native_implib}" DESTINATION lib)
endif()
include(CMakePackageConfigHelpers)
set(package_dir "${CMAKE_INSTALL_LIBDIR}/cmake/MapLibreNativeCpp")
configure_package_config_file(
  cmake/MapLibreNativeCppConfig.cmake.in
  "${CMAKE_CURRENT_BINARY_DIR}/MapLibreNativeCppConfig.cmake"
  INSTALL_DESTINATION "${package_dir}"
)
# The binding is generated from one version's surface, which only that version
# of the library has.
write_basic_package_version_file(
  "${CMAKE_CURRENT_BINARY_DIR}/MapLibreNativeCppConfigVersion.cmake"
  VERSION "${MLN_VERSION}"
  COMPATIBILITY ExactVersion
)
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/MapLibreNativeCppConfig.cmake"
              "${CMAKE_CURRENT_BINARY_DIR}/MapLibreNativeCppConfigVersion.cmake"
        DESTINATION "${package_dir}"
)

if(MLN_CPP_TESTS)
  enable_testing()
  add_subdirectory(tests)
endif()
