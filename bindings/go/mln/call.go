package mln

/*
#include <stdlib.h>
#include <string.h>

#include "capi.h"
*/
import "C"

import (
	"encoding/json"
	"strconv"
	"unsafe"
)

// call calls f with a diagnostic and returns the error of the status that it
// returns, with the diagnostic's message.
func call(f func(diagnostic *C.mln_diagnostic) C.mln_status) error {
	var diagnostic C.mln_diagnostic
	diagnostic.size = C.uint32_t(unsafe.Sizeof(diagnostic))
	status := f(&diagnostic)
	if status == C.MLN_STATUS_OK {
		return nil
	}
	return statusError(status, C.GoString(&diagnostic.message[0]))
}

// mustCall calls f, which the binding model says can't fail, as call does.
// The C API still rejects a handle that was closed, which is the caller's
// bug, so a failure panics with its error.
func mustCall(symbol string, f func(diagnostic *C.mln_diagnostic) C.mln_status) {
	if err := call(f); err != nil {
		panic(symbol + ": " + err.Error())
	}
}

// readText calls f, which writes text to a buffer that its caller gives,
// with a buffer, its capacity and the length that f reports, and returns the
// text. f reports the text's whole length whether or not it fit, so a call
// whose text didn't fit is made again with room for it.
func readText(f func(text *C.char, capacity C.size_t, length *C.size_t, diagnostic *C.mln_diagnostic) C.mln_status) (string, error) {
	buffer := make([]byte, 256)
	for {
		var length C.size_t
		err := call(func(diagnostic *C.mln_diagnostic) C.mln_status {
			return f((*C.char)(unsafe.Pointer(&buffer[0])), C.size_t(len(buffer)), &length, diagnostic)
		})
		if err != nil {
			return "", err
		}
		if int(length) < len(buffer) {
			return string(buffer[:length]), nil
		}
		buffer = make([]byte, int(length)+1)
	}
}

// arena holds the C memory of one call's arguments, and the user data that
// the call gives the library, until the call returns. Neither side frees
// what the other allocated, and Go memory that holds pointers can't cross to
// C, so the binding copies what an argument points to into C memory.
type arena struct {
	blocks []unsafe.Pointer
	// The user data that the call gives the library, which the library owns
	// only once the call succeeds.
	given []unsafe.Pointer
}

// alloc returns size zeroed bytes of C memory, or nil for none.
func (a *arena) alloc(size uintptr) unsafe.Pointer {
	if size == 0 {
		return nil
	}
	block := C.malloc(C.size_t(size))
	C.memset(block, 0, C.size_t(size))
	a.blocks = append(a.blocks, block)
	return block
}

// view returns a view of a copy of text, or an empty view for empty text.
func (a *arena) view(text string) C.mln_buffer_view {
	if text == "" {
		return C.mln_buffer_view{}
	}
	data := a.alloc(uintptr(len(text)))
	copy(unsafe.Slice((*byte)(data), len(text)), text)
	return C.mln_buffer_view{data: data, size: C.size_t(len(text))}
}

// json returns a view of a copy of value, or an empty view for none.
func (a *arena) json(value json.RawMessage) C.mln_buffer_view {
	return a.view(string(value))
}

// bytes returns a copy of value and its length.
func (a *arena) bytes(value []byte) (*C.uint8_t, C.size_t) {
	data := a.alloc(uintptr(len(value)))
	copy(unsafe.Slice((*byte)(data), len(value)), value)
	return (*C.uint8_t)(data), C.size_t(len(value))
}

// give hands userData to the call: the library owns it once the call
// succeeds, and free releases it otherwise.
func (a *arena) give(userData unsafe.Pointer) unsafe.Pointer {
	a.given = append(a.given, userData)
	return userData
}

// keep marks the call successful: the library owns what it was given.
func (a *arena) keep() {
	a.given = nil
}

// free frees the arena's memory, and releases the user data that the call
// gave the library unless it succeeded.
func (a *arena) free() {
	for _, userData := range a.given {
		releaseUserData(userData)
	}
	for _, block := range a.blocks {
		C.free(block)
	}
	a.blocks, a.given = nil, nil
}

// cArray returns count zeroed C values of type T in a's memory.
func cArray[T any](a *arena, count int) []T {
	if count == 0 {
		return nil
	}
	var item T
	return unsafe.Slice((*T)(a.alloc(uintptr(count)*unsafe.Sizeof(item))), count)
}

// first returns a pointer to the first item of items, or nil for none.
func first[T any](items []T) *T {
	if len(items) == 0 {
		return nil
	}
	return &items[0]
}

// goString returns a copy of the text that view lends.
func goString(view C.mln_buffer_view) string {
	if view.data == nil || view.size == 0 {
		return ""
	}
	return C.GoStringN((*C.char)(view.data), C.int(view.size))
}

// goJSON returns a copy of the JSON that view lends, or nil for none.
func goJSON(view C.mln_buffer_view) json.RawMessage {
	if view.data == nil || view.size == 0 {
		return nil
	}
	return json.RawMessage(C.GoBytes(view.data, C.int(view.size)))
}

// goBytes returns a copy of the count bytes at data.
func goBytes(data *C.uint8_t, count C.size_t) []byte {
	if data == nil || count == 0 {
		return nil
	}
	return C.GoBytes(unsafe.Pointer(data), C.int(count))
}

// itemAt returns the item at index of the items at data, which lie stride
// bytes apart: a copy of its C value as far as this binding knows it, as a
// newer library's larger items are wider than the binding's, and zeros
// beyond an older library's smaller ones.
func itemAt[R any](data unsafe.Pointer, index int, stride uintptr) R {
	var raw R
	size := min(stride, unsafe.Sizeof(raw))
	from := unsafe.Add(data, uintptr(index)*stride)
	copy(unsafe.Slice((*byte)(unsafe.Pointer(&raw)), size), unsafe.Slice((*byte)(from), size))
	return raw
}

// goList returns the Go value of each of the count items at data, which lie
// stride bytes apart, as convert makes it from the item's C value.
func goList[R, T any](data unsafe.Pointer, count C.size_t, stride uintptr, convert func(*R) T) []T {
	if data == nil || count == 0 {
		return nil
	}
	out := make([]T, int(count))
	for i := range out {
		raw := itemAt[R](data, i, stride)
		out[i] = convert(&raw)
	}
	return out
}

// goListErr is goList for a conversion that can fail.
func goListErr[R, T any](data unsafe.Pointer, count C.size_t, stride uintptr, convert func(*R) (T, error)) ([]T, error) {
	if data == nil || count == 0 {
		return nil, nil
	}
	out := make([]T, int(count))
	for i := range out {
		raw := itemAt[R](data, i, stride)
		value, err := convert(&raw)
		if err != nil {
			return nil, err
		}
		out[i] = value
	}
	return out, nil
}

// sizeOf returns the size of a C value of type R, as a stride.
func sizeOf[R any]() uintptr {
	var raw R
	return unsafe.Sizeof(raw)
}

// errNil is the error of a required object, named name, that is nil.
func errNil(name string) error {
	return errorOf(ErrInvalidArgument, name+" is nil")
}

// errCapacity is the error of a list, named name, longer than the capacity
// of the C array that holds it.
func errCapacity(name string, capacity int) error {
	return errorOf(ErrInvalidArgument, name+" holds more than its capacity of "+strconv.Itoa(capacity))
}

// errUnknownKind is the error of a union of a kind that this binding doesn't
// know, of a newer library's.
func errUnknownKind(union string) error {
	return errorOf(ErrFailed, "a "+union+" of a kind that this binding doesn't know")
}
