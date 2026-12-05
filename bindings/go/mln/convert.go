package mln

/*
#include <stdlib.h>

#include "capi.h"
*/
import "C"

import "unsafe"

// number is a type that a list converts between Go and C as it is.
type number interface {
	~int8 | ~int16 | ~int32 | ~int64 | ~uint8 | ~uint16 | ~uint32 | ~uint64 | ~uint | ~uintptr |
		~float32 | ~float64
}

// cValue returns a copy of value in a's memory, for C to read through a
// pointer.
func cValue[T any](a *arena, value T) *T {
	out := (*T)(a.alloc(unsafe.Sizeof(value)))
	*out = value
	return out
}

// cList returns the C array, in a's memory, of the C value of each item
// that convert makes, and its length.
func cList[T, R any](a *arena, items []T, convert func(T) R) (*R, C.size_t) {
	out := cArray[R](a, len(items))
	for i, item := range items {
		out[i] = convert(item)
	}
	return first(out), C.size_t(len(out))
}

// cListErr is cList for a conversion that can fail.
func cListErr[T, R any](a *arena, items []T, convert func(T) (R, error)) (*R, C.size_t, error) {
	out := cArray[R](a, len(items))
	for i, item := range items {
		value, err := convert(item)
		if err != nil {
			return nil, 0, err
		}
		out[i] = value
	}
	return first(out), C.size_t(len(out)), nil
}

// cNumbers returns the C array, in a's memory, of items as C numbers of
// type R, and its length.
func cNumbers[R, T number](a *arena, items []T) (*R, C.size_t) {
	out := cArray[R](a, len(items))
	for i, item := range items {
		out[i] = R(item)
	}
	return first(out), C.size_t(len(out))
}

// goNumbers returns items as Go numbers of type T.
func goNumbers[T, R number](items []R) []T {
	out := make([]T, len(items))
	for i, item := range items {
		out[i] = T(item)
	}
	return out
}

// fixed returns the first count items of a C array of a fixed capacity, at
// most all of them.
func fixed[R any](items []R, count C.size_t) []R {
	return items[:min(int(count), len(items))]
}

// goListOf returns the Go value of each item of items, a C array, as
// convert makes it.
func goListOf[R, T any](items []R, convert func(*R) T) []T {
	if len(items) == 0 {
		return nil
	}
	out := make([]T, len(items))
	for i := range items {
		out[i] = convert(&items[i])
	}
	return out
}

// goListOfErr is goListOf for a conversion that can fail.
func goListOfErr[R, T any](items []R, convert func(*R) (T, error)) ([]T, error) {
	if len(items) == 0 {
		return nil, nil
	}
	out := make([]T, len(items))
	for i := range items {
		value, err := convert(&items[i])
		if err != nil {
			return nil, err
		}
		out[i] = value
	}
	return out, nil
}

// goOptionalString returns a copy of the text that view lends, or nil for
// none: a view without data.
func goOptionalString(view C.mln_buffer_view) *string {
	if view.data == nil {
		return nil
	}
	return new(goString(view))
}

// optionalView returns a view of a copy of text, or the empty view, which
// is none, for nil.
func (a *arena) optionalView(text *string) C.mln_buffer_view {
	if text == nil {
		return C.mln_buffer_view{}
	}
	if *text == "" {
		// Text that is empty but some points somewhere.
		return C.mln_buffer_view{data: a.alloc(1)}
	}
	return a.view(*text)
}

// infallible returns convert as a conversion that can fail, as completions
// take it.
func infallible[R, T any](convert func(*R) T) func(*R) (T, error) {
	return func(raw *R) (T, error) { return convert(raw), nil }
}
