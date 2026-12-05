package mln

// The package links the C library, libmaplibre_native_c, which the compiler
// and the linker find through CGO_CFLAGS and CGO_LDFLAGS. The go:test task
// sets them for this checkout's library.

// #cgo LDFLAGS: -lmaplibre_native_c
import "C"
