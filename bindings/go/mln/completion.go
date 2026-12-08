package mln

/*
#include "capi.h"

extern void mlnGoComplete(void*, mln_completion_result*);
extern void mlnGoReleaseUserData(void*);
*/
import "C"

import (
	"context"
	"sync"
	"unsafe"
)

// completer receives a completion's result, on a library thread.
type completer interface {
	complete(result *C.mln_completion_result)
}

// outcome is how asynchronous work ended: its value, or its error.
type outcome[T any] struct {
	value T
	err   error
}

// completion is the Go side of a C completion: it decodes the value that
// the library lends, on the library's thread that completes it, and hands
// it to the goroutines that wait.
type completion[T any] struct {
	decode func(result *C.mln_completion_result) (T, error)
	once   sync.Once
	done   chan struct{}
	result outcome[T]
}

// newCompletion returns a completion, which decode reads the value of, and
// its C form, whose user data a's call gives the library.
func newCompletion[T any](a *arena, decode func(result *C.mln_completion_result) (T, error)) (*completion[T], *C.mln_completion) {
	c := &completion[T]{decode: decode, done: make(chan struct{})}
	raw := C.mln_completion{
		callback:          C.mln_completion_callback(C.mlnGoComplete),
		user_data:         a.give(newUserData(c)),
		release_user_data: C.mln_user_data_release(C.mlnGoReleaseUserData),
	}
	raw.size = C.uint32_t(unsafe.Sizeof(raw))
	return c, &raw
}

func (c *completion[T]) complete(result *C.mln_completion_result) {
	var done outcome[T]
	if result.status != C.MLN_STATUS_OK {
		done.err = statusError(result.status, goString(result.diagnostic))
	} else {
		done.value, done.err = c.decode(result)
	}
	c.finish(done)
}

// released ends the wait for a completion that the library released without
// completing it, as it does only as the process exits.
func (c *completion[T]) released() {
	c.finish(outcome[T]{err: errorOf(ErrCancelled, "the library dropped the completion")})
}

func (c *completion[T]) finish(done outcome[T]) {
	c.once.Do(func() {
		c.result = done
		close(c.done)
	})
}

// wait returns the completion's value, or ctx's error once ctx is done
// first. The work goes on either way, and a later wait still returns its
// value.
func (c *completion[T]) wait(ctx context.Context) (T, error) {
	select {
	case <-c.done:
		return c.result.value, c.result.err
	default:
	}
	select {
	case <-c.done:
		return c.result.value, c.result.err
	case <-ctx.Done():
		var zero T
		return zero, ctx.Err()
	}
}

//export mlnGoComplete
func mlnGoComplete(userData unsafe.Pointer, result *C.mln_completion_result) {
	defer recoverCallback("a completion")
	userDataValue(userData).(completer).complete(result)
}

// noValue decodes a completion without a value.
func noValue(*C.mln_completion_result) (struct{}, error) {
	return struct{}{}, nil
}

// completionOne returns the one item that a completion's result lends, as
// convert makes it from its C value.
func completionOne[R, T any](result *C.mln_completion_result, convert func(*R) (T, error)) (T, error) {
	if result.value == nil || result.value_count != 1 {
		var zero T
		return zero, errorOf(ErrFailed, "the completion has no value")
	}
	raw := itemAt[R](result.value, 0, uintptr(result.value_size))
	return convert(&raw)
}

// completionOptional returns the item that a completion's result lends, or
// nil for no item.
func completionOptional[R, T any](result *C.mln_completion_result, convert func(*R) (T, error)) (*T, error) {
	if result.value_count == 0 {
		return nil, nil
	}
	value, err := completionOne(result, convert)
	if err != nil {
		return nil, err
	}
	return &value, nil
}

// completionOrZero returns the item that a completion's result lends, or
// the zero value, which is none, for no item.
func completionOrZero[R, T any](result *C.mln_completion_result, convert func(*R) (T, error)) (T, error) {
	if result.value_count == 0 {
		var zero T
		return zero, nil
	}
	return completionOne(result, convert)
}

// completionBytes returns the bytes that a completion's result lends.
func completionBytes(result *C.mln_completion_result) ([]byte, error) {
	return goBytes((*C.uint8_t)(result.value), result.value_count), nil
}

// completionList returns every item that a completion's result lends.
func completionList[R, T any](result *C.mln_completion_result, convert func(*R) (T, error)) ([]T, error) {
	if result.value_count != 0 && result.value == nil {
		return nil, errorOf(ErrFailed, "the completion has no value")
	}
	return goListErr(result.value, result.value_count, uintptr(result.value_size), convert)
}

// Started is an object that a call returns at once, with the work that
// readies it, which [Started.Wait] waits for. The object is the caller's
// whether or not it becomes ready, so that a caller can serve the work that
// readies it, as a session that the caller's thread drives needs.
type Started[T any] struct {
	object T
	ready  *completion[struct{}]
}

// Object returns the object, which may not be ready yet.
func (s *Started[T]) Object() T { return s.object }

// Wait waits until the object is ready and returns it, or returns the error
// of the work that readies it, or ctx's error once ctx is done first.
func (s *Started[T]) Wait(ctx context.Context) (T, error) {
	_, err := s.ready.wait(ctx)
	return s.object, err
}
