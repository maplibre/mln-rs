# MapLibre Native for Go

The Go binding of mln-rs's C API (`ffi/c`), the module
`github.com/maplibre/mln-rs/bindings/go`, whose package `mln` calls the C
library through cgo and wraps it in Go's terms.

- The `*_gen.go` files, the package's types and functions, are generated from
  the binding model (`ffi/runtime/api.json`) by `binding-gen emit go`
  (tools/binding-gen), which `go generate` runs in `mln/`. They aren't
  committed: `api.txt` is their public API, after the handwritten runtime's,
  which `mise run generate:bindings` writes and binding-gen's tests check, and
  tools/binding-gen/tests/fixtures/surface/go holds the emitter's output for the
  shapes that the C API's surface lacks so far.
- The other files of `mln/` are the handwritten runtime that the generated code
  builds on: calls and their errors, completions, streams, the user data that
  carries a Go value through the C API, and the registry that finds the caller's
  wrapper of an object that the library lends.

```go
expression, err := mln.NewStyleExpression(json.RawMessage(`["*", ["zoom"], 2]`), mln.StyleExpressionOptions{})
if err != nil {
	return err
}
defer expression.Close()
value, err := expression.Evaluate(mln.StyleExpressionInputs{Zoom: new(3.0)})
```

## Threads

The library works on threads of its own, and the binding keeps them out of the
caller's way:

- Asynchronous work is a method that takes a `context.Context` and blocks until
  the work completes, or until the context is done, which returns the context's
  error and leaves the work to go on. A context that is done first starts no
  work. A goroutine that waits holds no thread of the library's.
- A stream callback, such as the log handler or a resource provider, is a
  `*Stream[T]` that the function returns. The library pushes its items from its
  threads, and the caller takes them with `Next(ctx)` or ranges over `All(ctx)`.
  A stream holds as many items as the model says, and a full one drops its
  oldest or newest item, which `Dropped` counts, or ends with
  `ErrStreamOverflow`, as the model's overflow policy says. It ends with
  `io.EOF` once the library releases its registration, such as when a later call
  replaces it. `Close`, or the stream becoming unreachable, revokes the
  registration, unless the library ended it first.
- A synchronous callback, such as a resource transform, is a func field of its
  registration, which the library calls on its own threads and waits for: it
  must return soon, and be safe to call from several goroutines at once. A panic
  in it is recovered and logged, and counts as the callback's failure. Its doc
  comment says so.
- A wake is a `chan<- struct{}`, which the library signals without blocking: a
  signal that finds the channel full is dropped, so a channel with room for one
  folds wakes together. A nil channel turns the wake off.
- A function that the model binds to a thread fails with `ErrWrongThread` on
  another; a goroutine that calls one locks itself to its thread with
  `runtime.LockOSThread`.

## How the C API looks in Go

- A function that can fail returns an `error`, an `*mln.Error` whose `Kind`
  `errors.Is` matches against `ErrInvalidArgument` and the other kinds, and
  whose `Message` is the library's diagnostic. `ErrUnsupported` is also
  `errors.ErrUnsupported`. A function that the model says can't fail returns its
  value; it panics if the library rejects its arguments, which happens only for
  an object that was closed.
- An object is a pointer to a struct of its handle. One whose teardown is
  immediate has `Close`. One torn down in two phases, such as a runtime, has
  `Release(ctx)`, which waits for its teardown, and `Dispose`, which doesn't; a
  dispose after either does nothing. A `runtime.AddCleanup` releases an object
  that becomes unreachable, without waiting, through the C library's finalizer
  token: a collected render session makes no graphics call, since the host may
  have torn down its window or device. An object that the library lends, such as
  the map of a runtime's event, is the caller's own wrapper of it, so `==`
  compares objects.
- Work that returns an object at once and readies it later, such as
  `Runtime.CreateMap`, returns a `*Started[T]`, whose `Object` is there at once
  and whose `Wait(ctx)` waits until it's ready.
- Options and records are structs, whose optional fields are pointers, or nil
  slices and JSON, and zero values are the C API's defaults. Enums and flags are
  defined integer types with a constant per value, and a union, such as
  `RenderTarget`, is a sealed interface that each variant's type implements.
- Text is `string`, JSON is `json.RawMessage`, bytes are `[]byte` and lists are
  slices, all copied across the C API.
- Doc comments are the model's, with the errors that each function returns.
- The model's items that this binding has no form for yet are left out, and
  `api.txt` lists them.

## Building and testing

`mise run go:test` packs the C library with Cargo's dev profile, as
`mise run package:native` packs a release, points cgo at the extracted archive
through `CGO_CFLAGS` and `CGO_LDFLAGS`, and runs `go generate`, then gofmt,
`go vet` and golangci-lint (`.golangci.yml`), then `go test`. It passes its
arguments to `go test`, such as `-run Render`. It also vets the fixture snapshot
with the handwritten runtime against the fixture's headers. The tests render
offscreen, on Metal on macOS and on Vulkan elsewhere, such as Mesa's lavapipe on
a machine without a GPU, and skip what the machine can't do.

The package links `libmaplibre_native_c` by name, so a build sets the flags that
find an extracted native archive's headers and library:

```sh
CGO_CFLAGS="-I$native/include" \
  CGO_LDFLAGS="-L$native/lib -Wl,-rpath,$native/lib" \
  go test ./...
```

`go generate` runs binding-gen through Cargo, so it generates in this
repository. A module that depends on the binding from outside it needs the
generated sources, which a release would publish with the module.
