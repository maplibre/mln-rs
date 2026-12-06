# A host's project that builds against the binding: from its source directory
# with -DMLN_CPP_DIR=<bindings/cpp>, or else from an installation of it that
# find_package() finds.
cmake_minimum_required(VERSION 3.26)
project(MapLibreNativeCppConsumer LANGUAGES CXX)

if(MLN_CPP_DIR)
  add_subdirectory("${MLN_CPP_DIR}" maplibre_native_cpp)
else()
  find_package(MapLibreNativeCpp REQUIRED)
endif()

add_executable(consumer main.cpp)
target_link_libraries(consumer PRIVATE MapLibreNative::cpp)
