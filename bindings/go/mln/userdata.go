package mln

/*
#include <stdint.h>
#include <stdlib.h>

#include "capi.h"

extern void mlnGoReleaseUserData(void*);
extern void mlnGoWake(void*);
*/
import "C"

import (
	"runtime/cgo"
	"unsafe"
)

// The user data that carries a Go value through the C API, such as the
// receiver of a completion or a stream's items, is C memory that holds the
// value's cgo.Handle. A handle is a small integer, which Go's stack copying
// rejects as a pointer, so the C API's user data pointer points to it
// instead of being it.

// released is a user data's value that learns when the library releases it,
// after the last call that the user data carries.
type released interface {
	released()
}

// newUserData returns user data that carries value, which releaseUserData
// releases.
func newUserData(value any) unsafe.Pointer {
	cell := (*C.uintptr_t)(C.malloc(C.size_t(unsafe.Sizeof(C.uintptr_t(0)))))
	*cell = C.uintptr_t(cgo.NewHandle(value))
	return unsafe.Pointer(cell)
}

// userDataValue returns the value that userData carries.
func userDataValue(userData unsafe.Pointer) any {
	return cgo.Handle(*(*C.uintptr_t)(userData)).Value()
}

// releaseUserData tells the value that userData carries that the library is
// done with it, and frees the user data.
func releaseUserData(userData unsafe.Pointer) {
	if userData == nil {
		return
	}
	handle := cgo.Handle(*(*C.uintptr_t)(userData))
	if value, ok := handle.Value().(released); ok {
		value.released()
	}
	handle.Delete()
	C.free(userData)
}

//export mlnGoReleaseUserData
func mlnGoReleaseUserData(userData unsafe.Pointer) {
	defer recoverCallback("a user data's release")
	releaseUserData(userData)
}

// wake is a wake's user data: the channel that it signals.
type wake chan<- struct{}

// wakeToC returns the C wake that signals channel, or the C wake that is off
// for nil. The arena releases the wake's user data unless the call succeeds.
func wakeToC(a *arena, channel chan<- struct{}) C.mln_wake {
	if channel == nil {
		return C.mln_wake{}
	}
	return C.mln_wake{
		callback:          C.mln_wake_callback(C.mlnGoWake),
		user_data:         a.give(newUserData(wake(channel))),
		release_user_data: C.mln_user_data_release(C.mlnGoReleaseUserData),
	}
}

//export mlnGoWake
func mlnGoWake(userData unsafe.Pointer) {
	defer recoverCallback("a wake")
	select {
	case userDataValue(userData).(wake) <- struct{}{}:
	default:
	}
}
