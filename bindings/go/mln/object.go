package mln

import (
	"log/slog"
	"sync"
	"weak"
)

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
