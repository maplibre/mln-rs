# The app's JNI library, which sets the C library up with the app
# (maplibre_setup.c), against the C API's headers in this checkout.
cmake_minimum_required(VERSION 3.22)
project(maplibre_setup C)

add_library(maplibre_setup SHARED maplibre_setup.c)
target_include_directories(maplibre_setup PRIVATE ../../../../../../../ffi/c/include)
target_link_libraries(maplibre_setup PRIVATE dl)
