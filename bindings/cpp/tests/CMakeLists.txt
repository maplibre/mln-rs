# The binding's tests, which CTest runs (README.md).

include(FetchContent)
set(DOCTEST_WITH_TESTS OFF)
set(DOCTEST_WITH_MAIN_IN_STATIC_LIB OFF)
set(DOCTEST_NO_INSTALL ON)
FetchContent_Declare(
  doctest
  URL https://codeload.github.com/doctest/doctest/tar.gz/refs/tags/v2.4.12
  URL_HASH
    SHA256=73381c7aa4dee704bd935609668cf41880ea7f19fa0504a200e13b74999c2d70
  DOWNLOAD_EXTRACT_TIMESTAMP TRUE
  EXCLUDE_FROM_ALL SYSTEM
)
# doctest asks for the policies of a CMake older than the ones that CMake 4
# keeps.
set(CMAKE_POLICY_VERSION_MINIMUM 3.10)
FetchContent_MakeAvailable(doctest)
unset(CMAKE_POLICY_VERSION_MINIMUM)
include("${doctest_SOURCE_DIR}/scripts/cmake/doctest.cmake")

# The warnings that the generated and handwritten headers stay free of, which
# fail the build.
include(CheckCXXCompilerFlag)
check_cxx_compiler_flag(
  -Wmissing-designated-field-initializers
  cxx_missing_designated_field_initializers
)
function(mln_cpp_warnings target)
  if(CMAKE_CXX_COMPILER_ID MATCHES "Clang|GNU")
    target_compile_options(
      ${target}
      PRIVATE -Wall
              -Wextra
              -Wpedantic
              -Wshadow
              -Wconversion
              -Wsign-conversion
              -Wold-style-cast
              -Wextra-semi
              -Wnon-virtual-dtor
    )
  elseif(MSVC)
    target_compile_options(${target} PRIVATE /W4 /permissive-)
  endif()
  # Options leave out the fields that they don't set, which GCC's
  # -Wmissing-field-initializers and Clang's
  # -Wmissing-designated-field-initializers warn of.
  if(cxx_missing_designated_field_initializers)
    target_compile_options(
      ${target} PRIVATE -Wno-missing-designated-field-initializers
    )
  elseif(CMAKE_CXX_COMPILER_ID STREQUAL "GNU")
    target_compile_options(${target} PRIVATE -Wno-missing-field-initializers)
  endif()
  set_target_properties(${target} PROPERTIES COMPILE_WARNING_AS_ERROR ON)
  if(MLN_CPP_CLANG_TIDY)
    set_target_properties(
      ${target} PROPERTIES CXX_CLANG_TIDY "${MLN_CPP_CLANG_TIDY_COMMAND}"
    )
  endif()
endfunction()

# The checks of ../.clang-tidy, which run as the tests build.
option(MLN_CPP_CLANG_TIDY "Check the binding and its tests with clang-tidy" OFF)
if(MLN_CPP_CLANG_TIDY)
  find_program(MLN_CPP_CLANG_TIDY_COMMAND clang-tidy REQUIRED)
endif()

# A test that has no capability that it needs prints this, which CTest reads
# as a skip.
set(skipped "mln-test-skipped:")

add_executable(
  maplibre_native_cpp_tests
  main.cpp
  completions.cpp
  errors.cpp
  objects.cpp
  plugin_sources.cpp
  registrations.cpp
  render.cpp
  values.cpp
)
target_link_libraries(
  maplibre_native_cpp_tests PRIVATE MapLibreNative::cpp doctest::doctest
)
if(APPLE)
  # A test makes a `CAMetalLayer` through the Objective-C runtime.
  target_link_libraries(maplibre_native_cpp_tests PRIVATE objc)
endif()
mln_cpp_warnings(maplibre_native_cpp_tests)
doctest_discover_tests(
  maplibre_native_cpp_tests PROPERTIES SKIP_REGULAR_EXPRESSION "${skipped}"
                                       TIMEOUT 120
)

# A process that exits with the library's objects and callbacks live, a test
# for each way.
add_executable(maplibre_native_cpp_exit exit.cpp)
target_link_libraries(maplibre_native_cpp_exit PRIVATE MapLibreNative::cpp)
mln_cpp_warnings(maplibre_native_cpp_exit)
foreach(case IN ITEMS objects queued-calls pending-completions thread-logs)
  add_test(NAME "a process exits with the library live: ${case}"
           COMMAND maplibre_native_cpp_exit ${case}
  )
  set_tests_properties(
    "a process exits with the library live: ${case}" PROPERTIES TIMEOUT 60
  )
endforeach()

# tools/binding-gen's fixture binding, the emitter's snapshot of the shapes
# that the C API's surface lacks, against the fixture's headers. Its tests
# convert values without calling the library, so they link without it.
set(fixture_snapshot
    "${repo_dir}/tools/binding-gen/tests/fixtures/surface/cpp"
)
add_executable(maplibre_native_cpp_fixture_tests main.cpp fixture.cpp)
target_include_directories(
  maplibre_native_cpp_fixture_tests
  PRIVATE
    # maplibre_native_c.h, which includes the fixture's header in place of
    # the library's.
    fixture
    "${repo_dir}/tools/binding-gen/fixture/include"
    "${repo_dir}/tools/binding-gen/tests/fixtures/surface/c/include"
    "${repo_dir}/ffi/c/include"
    "${repo_dir}/ffi/c/include/maplibre_native_c"
    "${fixture_snapshot}"
    "${PROJECT_SOURCE_DIR}/include"
)
target_compile_features(maplibre_native_cpp_fixture_tests PRIVATE cxx_std_20)
target_link_libraries(maplibre_native_cpp_fixture_tests PRIVATE doctest::doctest)
mln_cpp_warnings(maplibre_native_cpp_fixture_tests)
doctest_discover_tests(maplibre_native_cpp_fixture_tests TEST_PREFIX "fixture.")

# A project of a host's that builds against the binding, from its source
# directory and from an installation of it.
set(consumer_args
    --build-generator "${CMAKE_GENERATOR}"
    --build-options "-DMLN_NATIVE_DIR=${MLN_NATIVE_DIR}"
                    "-DCMAKE_CXX_COMPILER=${CMAKE_CXX_COMPILER}"
)
add_test(
  NAME "a host's project adds the binding's directory"
  COMMAND
    "${CMAKE_CTEST_COMMAND}" --build-and-test
    "${CMAKE_CURRENT_SOURCE_DIR}/consumer"
    "${CMAKE_CURRENT_BINARY_DIR}/consumer-subdirectory" ${consumer_args}
    "-DMLN_CPP_DIR=${PROJECT_SOURCE_DIR}" --test-command consumer
)
set(install_dir "${CMAKE_CURRENT_BINARY_DIR}/consumer-install")
# The C library's package gives its headers one fixed timestamp, which
# `cmake --install` takes for up to date, so each run installs into an empty
# directory.
add_test(NAME "the install directory starts empty"
         COMMAND "${CMAKE_COMMAND}" -E rm -rf "${install_dir}"
)
set_tests_properties(
  "the install directory starts empty" PROPERTIES FIXTURES_SETUP
                                                  cpp_empty_install
)
add_test(NAME "the binding installs" COMMAND "${CMAKE_COMMAND}" --install
                                             "${PROJECT_BINARY_DIR}" --prefix "${install_dir}"
)
set_tests_properties(
  "the binding installs" PROPERTIES FIXTURES_REQUIRED cpp_empty_install
                                    FIXTURES_SETUP cpp_install
)
add_test(
  NAME "a host's project finds the installed binding"
  COMMAND
    "${CMAKE_CTEST_COMMAND}" --build-and-test
    "${CMAKE_CURRENT_SOURCE_DIR}/consumer"
    "${CMAKE_CURRENT_BINARY_DIR}/consumer-package" ${consumer_args}
    "-DCMAKE_PREFIX_PATH=${install_dir}" --test-command consumer
)
set_tests_properties(
  "a host's project finds the installed binding" PROPERTIES FIXTURES_REQUIRED
                                                            cpp_install
)
set_tests_properties(
  "a host's project adds the binding's directory"
  "a host's project finds the installed binding" PROPERTIES TIMEOUT 600
)
