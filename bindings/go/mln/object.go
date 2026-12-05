package mln

// #include "capi.h"
import "C"

import (
	"log/slog"
	"sync"
	"sync/atomic"
	"unsafe"
	"weak"
)

// ownerToken is the finalizer token of a handle that a wrapper owns
// (binding_support.h). A cleanup runs on a goroutine of the runtime's, at a
// time of the garbage collector's, perhaps after the host has torn down the
// window or graphics device behind a render session: the token's finalize
// disposes of the handle as any thread may, keeping a render session's
// graphics resources and making no graphics call after the one in flight.
type ownerToken struct {
	handle uint64
	token  atomic.Pointer[byte]
}

// own returns the owner token of handle, a new handle of the caller's. A
// token that the library can't make leaves the handle disposed of, and
// later calls fail as the C API's do for a handle that's gone.
func own(handle uint64) *ownerToken {
	owner := &ownerToken{handle: handle}
	owner.token.Store((*byte)(C.mln_binding_owner_token_create(C.uint64_t(handle))))
	return owner
}

// finalize disposes of the handle, once its wrapper is unreachable.
func (o *ownerToken) finalize() {
	if token := o.token.Swap(nil); token != nil {
		C.mln_binding_owner_finalize(unsafe.Pointer(token))
	}
}

// retire destroys the token once a call ended the handle. A wrapper of a
// lent handle has no token.
func (o *ownerToken) retire() {
	if o == nil {
		return
	}
	if token := o.token.Swap(nil); token != nil {
		C.mln_binding_owner_token_destroy(unsafe.Pointer(token))
	}
}

// objects is the wrappers of one type of object that the caller owns, by
// handle, so that an object that the library lends, such as the map of a
// runtime's event, is the caller's own wrapper of it.
type objects[T any] struct {
	mu       sync.Mutex
	byHandle map[uint64]weak.Pointer[T]
}

// add records object, the wrapper of handle.
func (o *objects[T]) add(handle uint64, object *T) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.byHandle == nil {
		o.byHandle = make(map[uint64]weak.Pointer[T])
	}
	o.byHandle[handle] = weak.Make(object)
}

// find returns the wrapper of handle, or nil for none.
func (o *objects[T]) find(handle uint64) *T {
	o.mu.Lock()
	defer o.mu.Unlock()
	return o.byHandle[handle].Value()
}

// remove forgets the wrapper of handle, before the handle's release.
func (o *objects[T]) remove(handle uint64) {
	o.mu.Lock()
	defer o.mu.Unlock()
	delete(o.byHandle, handle)
}

// forget forgets object, the wrapper of handle, after a call ended the
// handle. The library may have given the handle to a new object since,
// whose wrapper stays.
func (o *objects[T]) forget(handle uint64, object *T) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.byHandle[handle] == weak.Make(object) {
		delete(o.byHandle, handle)
	}
}

// recoverCallback ends a panic of a function that C calls, as Go can't
// unwind into C, and logs it. A callback that panics returns what a
// failure returns, if it returns anything.
func recoverCallback(what string) {
	if recovered := recover(); recovered != nil {
		slog.Error("mln: a callback panicked", "callback", what, "panic", recovered)
	}
}
