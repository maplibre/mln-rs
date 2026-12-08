// Package mln is the Go binding of MapLibre Native's C API, which mln-rs
// implements: maps that a runtime loads and that render sessions draw.
//
// Most of the package is generated from mln-rs's binding model, by
// `go generate`, which runs binding-gen from this checkout. The rest is its
// runtime: calls, completions, streams and the user data of callbacks.
//
// The library runs its work on threads of its own, which the package
// hides:
//
//   - A method whose work completes later blocks until it completes, or
//     until its context is done, which leaves the work to go on. A context
//     that is done before the call starts nothing.
//   - A callback that the library delivers items through, such as log
//     messages, is a [Stream] of the items.
//   - A callback that the library waits for is a func, which it calls on
//     its own threads: it returns soon, and is safe to call from several
//     goroutines at once. A panic in it counts as the callback's failure.
//   - A wake is a channel, which the library signals without blocking: a
//     signal that finds the channel full is dropped.
//
// An object holds the library's handle, which its Close, or its Release or
// Dispose for an object torn down in two phases, releases. An object that
// becomes unreachable is released too.
//
// A failure is an [*Error], whose kind errors.Is matches against the Err
// values, such as [ErrInvalidArgument].
package mln

//go:generate cargo run --quiet --locked --package mln-rs-binding-gen -- emit go --out .
