# mln-rs-ffi-runtime

The internal runtime that mln-rs's language adapters share, such as the C API in
[ffi/c](../c). It holds the rules that every binding needs, over the public Rust
API, so that each adapter keeps only what is particular to its language.

It is not published.

## The binding surface

`src/api` is the binding surface: the types and functions that every language
binding presents. `mise run generate:bindings` extracts it into `api.json`, the
language-neutral model that the bindings are generated from, and writes the C
library's exports of its functions (ffi/c/src/exports) from that model; CI
checks that both are up to date. Each module of `src/api` is one module of the
bindings, such as a C header, and the crate's other modules implement it. An
`#[ffi::export]` impl of an object may sit in another module than the object:
its functions are the object's methods, which C declares in the impl's module's
header, and the bindings with classes gather into the object's class.

Its items carry the attribute macros of [ffi/macros](../macros), which check
each item as the crate compiles, with the rules that the extractor reads it by
(`mln_ffi_model`'s front-end):

| Attribute                                     | Item                                                           |
| --------------------------------------------- | -------------------------------------------------------------- |
| `#[ffi::object]`                              | A `Clone + Send + Sync` newtype of an `Arc`                    |
| `#[ffi::export]`                              | An inherent impl whose functions are exported, or a fn         |
| `#[ffi::record]`, `#[ffi::record(sized)]`     | A struct of public fields; `sized` begins with a size in C     |
| `#[ffi::options]`, `#[ffi::options(unsized)]` | A `Default` struct of settings; `unsized` has no size in C     |
| `#[ffi::enumeration]`                         | A `#[repr(u32)]` enum with explicit discriminants              |
| `#[ffi::flags(of, offset, constants)]`        | `pub struct Xs(u32);`, a set of an enumeration's values        |
| `#[ffi::flags(bits(..), constants)]`          | `pub struct Xs(u32);` or `(u64)`, a set of bits of its own     |
| `#[ffi::union]`, `#[ffi::union(sized)]`       | A `#[repr(u32)]` enum whose variants hold one payload, or none |
| `#[ffi::newtype]`                             | A tuple struct of one primitive or platform object             |
| `#[ffi::callback(..)]`                        | A `Send + Sync` trait of one `&self` method                    |
| `#[ffi::registration(revoke)]`                | A struct of a `Box<dyn Callback>` and its settings             |
| `#[ffi::remote(path)]`                        | A mirror of another crate's enum or struct                     |
| `#[ffi::constant]`                            | `pub const NAME: <integer> = <literal>;`                       |

Helpers follow the item attribute: `#[ffi(bit = n)]` on an options or record
field, `#[ffi(capacity = CONSTANT)]` on a record's list field,
`#[ffi(platforms(..))]` on a function or a union variant,
`#[ffi(execution = ..)]` on a function that returns a `Completion` or `Started`,
`#[ffi(result_len = param)]` on a function that returns a list as long as a list
parameter, `#[ffi(stream = "name")]` on a function that takes a stream
callback's registration, `#[ffi(thread_bound)]` and `#[ffi(after_release)]` on a
method that returns a `Result`, `#[ffi(retires)]` on a `&self` method that
returns a `Result`, and the C names below.

## Names

Types and constants share one flat namespace, as most of the bindings' languages
have one: each one's Rust name is unique across the surface. A free function is
scoped by its module, as `logging::set_callback`, and a method by its object, so
their names need only be unique there. A doc links a free function of its own
module by its bare name, and one of another module as `module::name` where the
bare name is ambiguous.

Each binding projects the Rust names into its language. Only the C projection is
part of the model, as api.json's `c` keys, which `mln_ffi_model::c` computes as
the surface is extracted: the C API's names are its ABI, which the bindings that
call it directly need exactly, and api.json's diff shows their changes. The
rules derive each C name from the Rust one, and the surface overrides them where
they can't or shouldn't:

- `#[ffi(c_name = "..")]` on a function gives its C symbol without `mln_`,
  instead of `mln_<module>_<name>` or `mln_<object>_<name>`.
- `#[ffi(c_count = "..")]` on a list or bytes field or parameter names the C
  member that holds its length, instead of `<stem>_count` for a list, where the
  stem is the name without its plural `s`, or `<name>_size` for bytes.
- `#[ffi::options(c_mask = "..")]` gives the stem of an options type's presence
  mask, `mln_<stem>_fields`, instead of the stem of its name.
- `#[ffi::object(c_receiver = "..")]` names an object's handle in its C
  functions, instead of the last word of its name, which none of its methods'
  parameters may take. `#[ffi::record(c_receiver = "..")]` names a returned
  record's out-parameter, `out_<word>`, the same way.
- `#[ffi::object(c_release = "..")]` gives a single-phase object's release its C
  symbol without `mln_`, instead of `mln_<object>_release`: an object that a
  scope holds, such as a view that a method begins, is released by the call that
  ends the scope, which Python's `close()` and `with` block make too. A
  two-phase object, and one that its methods retire, have no such release to
  name.
- `#[ffi(c_result = "..")]` on a function names the out-parameter of its result
  when the result has no type to take a name from: a primitive, or a list of
  primitives.
- `#[ffi::record(c_mask = "..")]` gives a record's presence mask as `c_mask`
  does an options type's.
- `#[ffi::union(c_kind = "..")]` gives the stem of a union's kind enum,
  `mln_<stem>`, instead of `mln_<union>_kind`.
- `#[ffi::flags(bits(..), c_bit_prefix = "..")]` gives the stem of the bits'
  constants, `MLN_<STEM>_FLAG_<BIT>`, instead of the singular of the flags'
  name.

Docs name items by intra-doc links, which each binding renders in its own terms,
and never by their C names, which the extractor rejects.

The rest comes from types and names:

- Every field, parameter and result is of the binding vocabulary
  (`src/vocab.rs`): primitives, `String`, `Json`, bytes (`Vec<u8>`), the
  platform objects `NativePointer`, `NativeId<u32>`, `NativeId<u64>` and
  `WebObject`, `Option`, `Vec`, the surface's items, and `Result<_, Error>`,
  `Completion` and `Started` in a returned result. A platform object is never
  null or 0, which is an `Option`'s none of it: the adapter checks that as it
  decodes one, and vouches for what it points to. A newtype of a platform
  object, such as a Vulkan handle, is one too, under a name of its own.
- A `Wake` is what the library calls when it has work ready for the host, or
  off, and only an options field of its own. C reads it as an `mln_wake`, which
  the function that takes the options accepts or revokes as it does a
  registration's user data, and Zig as a `?Wake = null` field that the function
  gives C the same way. A C wake that names a delivery queue is a queued one
  (`Wake::queued`): the call that takes the work it announces withdraws the call
  that the queue still holds. Python takes an `mln.Signal` or `None` as the
  keyword named after the field: the adapter gives the library a wake of its own
  that feeds the signal, an async iterator whose one item, `None`, stands for
  every wake that came since its consumer took the last.
- A flags value's bit is `1 << (value - offset)`. A value below the offset, such
  as one that names none, has no bit. Flags with `bits(NAME = n, ..)` name their
  own bits instead, in upper snake case, each below the width of their `u32` or
  `u64`, and the macro gives them the methods of a set.
- An associated function that returns `Self`, `Result<Self, Error>` or
  `Result<Started<Self>, Error>` is a constructor. An object with
  `release(&self) -> Result<Completion<()>, Error>` and
  `dispose(&self) -> Result<(), Error>` is torn down in two phases; one with
  neither is released by dropping it. Dropping an object never blocks, so an
  adapter may drop one on any thread: a two-phase object disposes of itself when
  its last clone drops unless it was released or disposed. A dispose of an
  object that was released or disposed already does nothing and succeeds, so a
  host's cleanup may dispose whatever happened before; a second release fails
  with `ErrorKind::InvalidState`. In C, disposing a retired handle succeeds too.
  An object with `after_release` methods disposes with
  `dispose(&self) -> Result<Completion<()>, Error>` instead, whose completion
  resolves once the teardown that a release or dispose started ends, even when
  an earlier one started it. The binding keeps it, never giving it to the host,
  and keeps the object for those methods until it resolves.
- An options or record field of type `Option<T>` has a bit unless `T` can hold
  "none" itself, as text, JSON, a platform object, an object or an error kind
  can. A `Vec` field defaults to empty, options inside options to their
  defaults, and any other field is required.
- `ErrorKind` is a value only as a record's `Option<ErrorKind>`, such as why
  something failed; C holds it as a status, whose OK is none.
- Rustdoc is the bindings' documentation. An item's doc starts with a summary,
  and may end with the sections `# Errors` and `# Completion errors` (bullets of
  ``[`ErrorKind::X`] when ..``, [below](#errors)), `# Threads` and `# Web`.
  Intra-doc links name items of the surface. A module whose code doesn't use
  `ErrorKind` imports it under `#[cfg(doc)]` for those links.
- The surface checks what every binding would: finite numbers, ranges, empty
  text and expressions, and a render target's sizes and rings, with the errors
  that name what is wrong. An adapter checks only what its language's form adds,
  such as a C struct's size, its `fields` bits and an enum's raw value, and
  makes the platform's objects that a value names, such as a window's surface.

## Values, objects and callbacks

The model records how each value crosses, so that every binding words it in its
own terms:

- A parameter is owned, lent or consumed (`pass`). An owned value is the
  callee's to keep: a primitive, a record, or text, a list or bytes that it
  copies. A lent one, `&str`, `&[T]` or `&Object`, is the caller's until the
  call returns, and the callee keeps nothing that points into it. An object
  passed by value is consumed: the call takes the host's handle, which is
  retired whatever the call returns, as a method that takes `self` does with its
  receiver (`consumes`): C retires the handles before the call, Zig's method
  takes the value and documents what it retires, and Python marks its object
  consumed, so that a later call raises `StateError` and dropping the object
  tears nothing down. A method that consumes its receiver has no receiver to
  lend its result from (below), so it returns no value that lends memory.
  `#[ffi(retires)]` on a `&self` method ends its object only once the call
  succeeds, as an acquired frame's release does, which a host may retry after it
  fails: C retires the handle once the call succeeds, Python marks its object
  consumed then, and Zig documents it. An object with such methods has no
  release of its own: the host ends it with one of them, and dropping it ends it
  as its doc says. Such a method returns no value that lends memory either. A
  callback lends its text, lists, bytes and `&Object`s, which stay valid until
  it returns, and gives its records as values: C passes an unsized one by value
  and a sized one behind a pointer, valid until the callback returns, as a
  function takes them. C passes a callback's list of records as a pointer to its
  list view, `mln_<item>_list`, as it returns one, and any other list as a
  pointer to its items and their count. An object that a callback takes by
  value, such as a question that the host answers, becomes the host's own: a new
  handle in C, which the host releases, and the host's object in Python.
  Dropping it gives the object's default answer, so the object's doc says what
  that is. An object inside a record that a callback passes is lent, as a C
  callback finds the host's handle of an object, or lends one until it returns.
- `Option` holds a primitive, an enum, flags, a record, a union, a platform
  object, an object, text or JSON, as a parameter, a result or a callback's
  parameter. An empty list is a list's none, so `Option<Vec<_>>` is an error. In
  C, an object's none is the null handle, a platform object's null or 0, and
  text's or JSON's is empty; any other optional parameter is a pointer to its
  value, null for none, and an optional result adds `bool* out_has_<word>`. Zig
  takes `?T`, and Python `T | None`, as a keyword-only argument that defaults to
  `None`. JSON's none is a binding's null, which is also what JSON `null`
  decodes to, so `Option<Json>` is only for a value whose `null` means none; a
  function whose `null` means something else returns `Json` and fails with
  `ErrorKind::NotFound` when there is none.
- C passes a record that has no size by value, and a sized record, options, a
  union and a registration by pointer, to a function or a callback alike, as a
  struct passed by value could never grow. A record of plain values, such as
  numbers, enums and flags, derives `Copy`, as the bindings that encode it read
  it by value. Options with `unsized` have no size of their own, so they cross
  only inside what holds them, as a field or a union's payload. A union is sized
  when it can grow; its kind enum selects the member of its data, which a
  variant without a payload leaves out. A record, options type or union that a
  field or a payload holds is unsized, as growing it would move what follows it
  in C's struct: a later release grows what holds it instead.
- A result of a primitive, enum, flags or newtype goes to C's `T* out_<word>`.
  An infallible free function of no parameters returns it directly.
- Bytes are `Vec<u8>`, or `&[u8]` in a parameter. C passes them as a pointer and
  their length, `<name>_size`.
- A method's result that holds text, bytes or lists lends them: in C, what
  `out_<word>` points to stays valid until the next call of the same function on
  the same handle, from any thread, or until the handle is released, and Zig
  borrows it as long. A host makes one such call at a time on a handle, and
  copies the result before the next, whichever threads they run on, as a runtime
  that moves its tasks between threads, such as Go's, needs. So does an object
  inside a returned record, options or union: C lends the host's own handle of
  it, or a handle of its own, which the host doesn't release. A free function
  has no receiver to lend from, so it returns such a value only as text itself,
  which C writes to the caller's buffer. Python and other managed bindings copy
  every value into their own.
- A returned `Vec` of records is a view in C, `mln_<item>_list`, of its size,
  its items' stride `item_size`, its items and their count, lent as above. Every
  list that the library lends of sized records carries its stride, which a newer
  library's larger records make greater than the caller's size of them: a
  record's list field adds `<stem>_size`, and a completion's value `value_size`.
  A record's list of sized records that the caller gives carries its stride the
  same way, and the library reads each item at it, up to the size the item
  declares.
- `#[ffi(capacity = CONSTANT)]` on a `Vec` field holds at most that many items
  inside the struct, as C's `T name[CAPACITY]` and its count, so the list lends
  no memory. The capacity is a constant from 1 to 65535, and every binding takes
  and gives the same lists, never one cut short: a host's longer list fails the
  call as an invalid argument (C's count, Python's `ValueError`, and Zig's
  `support.Fixed`, which can't hold it); the surface keeps the lists it gives
  within the capacity, and a binding fails a call whose result holds a longer
  one with `ErrorKind::Failed`. C logs and drops a callback's call whose
  arguments hold one, and Python's stream raises `FailedError` for such an item.
- `#[ffi(thread_bound)]` binds an object to the first thread that calls one of
  its thread-bound methods, until it's released, as an object whose work lives
  in that thread's locals needs. The binding checks the thread, since the
  surface's errors have no kind for it: a thread-bound call from another thread
  fails with C's `MLN_STATUS_WRONG_THREAD`, Zig's `error.WrongThread` and
  Python's `mln.errors.WrongThreadError`.
- `#[ffi(after_release)]` lets a two-phase object's method take its object while
  a release or dispose of it is pending, until the teardown that it started
  ends, as a teardown that waits for the host to service the object's last work
  needs. Other methods fail with `ErrorKind::InvalidState` from the release or
  dispose on, and the binding retires the handle once the teardown ends: when
  the release completes, or the dispose's completion resolves. A dispose while a
  release or dispose is pending leaves the object to that teardown, and
  succeeds.
- `#[ffi(result_len = param)]` writes a returned list as long as the list
  parameter `param` to the caller's array of that length, C's `T* out_<word>`,
  so its items hold no memory and aren't sized records.
- A completion's value crosses as items that it lends until its callback
  returns: one for a value, one or none for an `Option`, and one for each item
  of a `Vec`, each `value_size` bytes apart. The host owns the value that a
  `Completion<T>` resolves with once it copies it. A command's completion may be
  null in C, and a Python command is sent as it's called, returning an awaitable
  of its completion.
- `Started<T>` is an object that a constructor or method returns at once, with
  the completion of the work that makes it ready: C writes the handle to
  `out_<receiver>` before it returns and calls the completion once the object is
  ready, and Python awaits the readiness before it returns the object.
- A map's command completes with `mln_map_update` in C: the map's generation and
  render update generation once the command ran.
- Objects compare by identity: clones of an object are equal, and objects made
  apart differ. An object that a callback, an event or a result names equals the
  host's own in Python, which keeps one Python object for each object. C and Zig
  instead get a new handle for an object that a function returns, which differs
  from the host's other handles of the object and which the host releases on its
  own.

A registration (`#[ffi::registration]`) hands a callback to the library:
`callback: Box<dyn Callback>`, or `Option<Box<dyn Callback>>` for a registration
that means something without one, which C leaves null and which then carries no
user data or queue. A function takes a registration, or an options type's
`Option<Registration>` field without a bit holds one, which Python leaves none
and C and Zig pass as a nullable pointer and an optional field. The function
that takes it owns the callback only once the call succeeds; when it fails, it
drops the callback without calling it. The library drops a callback after its
last call, on any thread, a library thread included. C accepts and revokes the
host's user data in ffi/c, and a managed adapter releases its reference to the
host's callback and ends its stream when it drops the callback. `revoke = f`
names the function that revokes the registration, of no parameters and no value
but a `Completion<()>`: a free function of the module, or a method of the object
whose method takes it. A binding that hides the library's threads calls it when
the consumer ends the callback's stream, unless the library dropped the callback
already. When `f` is a command, so is each function that takes the registration,
as only the queue that runs both keeps a revocation after the registration it
ends. Python sends such a function as it returns the stream, which raises the
command's error, if it fails, after the items that wait.

A callback is delivered in one of two ways:

- `stream(capacity = N, overflow = drop_oldest | drop_newest | fail, item = Name)`
  queues its calls. A binding that hides the library's threads yields them as an
  ordered async stream of `Name` records: `Name` is a declared `#[ffi::record]`
  whose fields are the callback's parameters, in order, which C and Zig leave
  out when nothing else names it, as they call the callback with its fields. At
  most `capacity` items wait, and `overflow` says which item a full stream
  drops, or, with `fail`, ends the stream with an error once its consumer has
  the items that wait, for a consumer that can't make sense of the rest after it
  misses one. `batch` is for a callback of one list parameter of `Name`, whose
  items the stream yields one by one. The callback's drop ends the stream. A
  function that takes the callback's registration names the stream,
  `#[ffi(stream = "name")]`, as those bindings return the stream in its place
  and name the function for it: `logging::set_callback` is Python's
  `log.messages()`.
- A `synchronous` callback runs while the library waits for it, so it names
  `rules = Type`: a record or options type that the surface implements the
  callback for, as a table of rules. A host that can't safely run its code
  synchronously on a library thread gives the rules in the callback's place. A
  callback without rules is registered only by an options type's
  `Option<Registration>` field, which such a host leaves none. Its result type
  implements `Default`, the answer when the host's callback fails or can't run.
  In C the callback returns `mln_status` and writes its result to `out_result`,
  or answers through `out_response`, which copies what it's given: it adds each
  item of a list of records with `mln_<callback>_response_push`, and sets a
  value that holds text, bytes or lists with `mln_<callback>_response_set`. Zig
  answers with the callback's result, which stays valid until it returns. C and
  Zig flatten the rules' fields into the registration, whose callback a host
  leaves null to give the rules instead. Only a synchronous callback names
  rules: a callback that answers a question with a value, such as a request's
  rewritten URL, is synchronous, so that a table of rules can stand in for it,
  rather than an asynchronous callback with rules beside it.

A callback trait has one method, which every binding's streams, rule tables and
C registrations assume. What would need a second method takes another form: a
cancellation that the host must hear of is a method of the object that the
callback passes, which returns a `Completion<()>` that resolves once the library
cancels it, and a lock that the library takes and gives back is one method that
takes a `bool`. A callback that would run once, when something that a function
starts ends, is that function's `Completion` instead, never a registration in
its options.

`# Threads` says on which threads a callback runs or a function may be called.
Only the bindings that expose the library's threads, C, C++ and Zig, render it;
the others deliver on threads of their own. `# Web` says how an item behaves in
a browser, which only the bindings that run there render.

A doc is every binding's, so it words values by what they mean: "none", "empty"
or "without one" rather than null or 0, and the fields of an options or
registration parameter by links rather than the parameter's name, which some
bindings replace by the fields' own arguments. The extractor rejects null and
such a parameter's name.

Every item exists on every platform. Each emitter declares every item on every
target and decodes it everywhere, and the code that acts on it fails with
`ErrorKind::Unsupported` where it can't work: `#[cfg]` goes inside bodies, never
on a declaration. A function or union variant with `#[ffi(platforms(..))]` is
useful only on those platforms, which an emitter may note in its docs, but it
never omits, stubs or voids a declaration for them.

## Errors

A function fails with `mln_style::error::Error`, whose `ErrorKind` every binding
maps to an error type of its own, such as an exception class. Its `# Errors`
lists every kind that the surface raises when it is called, and
`# Completion errors` every kind that its completion fails with, each with when:
the lists are complete for the surface, so no flag marks them complete, but for
one rule that they leave out: every method of a two-phase object fails with
`ErrorKind::InvalidState` once the object was released or disposed, except an
`after_release` method while a release or dispose of it is pending. A binding
adds the failures of its own form, which the surface can't raise, and documents
them in its own terms: C adds `MLN_STATUS_INVALID_STATE` for a released handle
or delivery queue, `MLN_STATUS_INVALID_ARGUMENT` for a struct size, a `fields`
bit or an enum value that it doesn't know, and `MLN_STATUS_WRONG_THREAD` for a
call from a thread that can't make it.

C's statuses are `mln_ffi_model::c::Status`: one for each kind, and
`WRONG_THREAD`, which only C's projection has, as the bindings that hide the
library's threads make each call on the right thread themselves. The bindings
that call C directly take their errors from that table, as Zig's `Error` does.

Each kind has a category, `ErrorKind::category()`: an argument, a state, a
lookup, an unsupported feature, a cancellation or a failure. A binding's error
of a kind is also its language's error of the category where the language has
one, which tools/binding-gen keeps in one table for every emitter: Python's
`ValueError`, `RuntimeError` and `LookupError`, Java's and Kotlin's
`IllegalArgumentException`, `IllegalStateException`, `NoSuchElementException`
and `UnsupportedOperationException`, Java's `CancellationException`, which
Kotlin's coroutines would take for their own cancellation, and .NET's
`ArgumentException`, `InvalidOperationException`, `KeyNotFoundException`,
`NotSupportedException` and `OperationCanceledException`. A stream that fails on
overflow ends with the binding's error of its own for it, such as Python's
`StreamOverflowError`, which isn't a kind of the surface but is a failure, a
`FailedError`.

A binding whose errors carry their kind as a value, as an enum to switch on, has
one kind for each of C's failing statuses, wrong thread among them, so every
error of the library's has a kind, and one for a stream's overflow, which is
also the binding's failure: .NET's `ErrorKind.WrongThread` and
`ErrorKind.StreamOverflow`, whose `StreamOverflowException` is a
`FailedException`, Dart's alike, Swift's `MapLibreError.Kind` cases of the
`failure` category, Go's `ErrWrongThread` and `ErrStreamOverflow`, which wraps
`ErrFailed`, and C++'s `Errc::wrong_thread`, which has no streams.
