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
bindings, such as a C header, and the crate's other modules implement it.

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
| `#[ffi::newtype]`                             | A tuple struct of one primitive                                |
| `#[ffi::callback(..)]`                        | A `Send + Sync` trait of one `&self` method                    |
| `#[ffi::registration(revoke)]`                | A struct of a `Box<dyn Callback>` and its settings             |
| `#[ffi::remote(path)]`                        | A mirror of another crate's enum or struct                     |
| `#[ffi::constant]`                            | `pub const NAME: <integer> = <literal>;`                       |

Helpers follow the item attribute: `#[ffi(bit = n)]` on an options or record
field, `#[ffi(platforms(..))]` on a function or a union variant,
`#[ffi(execution = ..)]` on a function that returns a `Completion`, and the C
names below.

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
- `#[ffi(c_result = "..")]` on a function names the out-parameter of its result
  when that is a primitive, which has no name to take one from.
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
  `WebObject`, `Option`, `Vec`, the surface's items, and `Result<_, Error>` and
  `Completion` in a returned result. A platform object is never null or 0: the
  adapter checks that as it decodes one, and vouches for what it points to.
- A flags value's bit is `1 << (value - offset)`. A value below the offset, such
  as one that names none, has no bit. Flags with `bits(NAME = n, ..)` name their
  own bits instead, in upper snake case, each below the width of their `u32` or
  `u64`, and the macro gives them the methods of a set.
- An associated function that returns `Self` or `Result<Self, Error>` is a
  constructor. An object with `release(&self) -> Result<Completion<()>, Error>`
  and `dispose(&self) -> Result<(), Error>` is torn down in two phases; one with
  neither is released by dropping it. Dropping an object never blocks, so an
  adapter may drop one on any thread: a two-phase object disposes of itself when
  its last clone drops unless it was released or disposed.
- An options or record field of type `Option<T>` has a bit unless `T` can hold
  "none" itself, as text, JSON, an object or an error kind can. A `Vec` field
  defaults to empty, options inside options to their defaults, and any other
  field is required.
- `ErrorKind` is a value only as a record's `Option<ErrorKind>`, such as why
  something failed; C holds it as a status, whose OK is none.
- Rustdoc is the bindings' documentation. An item's doc starts with a summary,
  and may end with the sections `# Errors` and `# Completion errors` (bullets of
  ``[`ErrorKind::X`] when ..``), `# Threads` and `# Web`. Intra-doc links name
  items of the surface. A module whose code doesn't use `ErrorKind` imports it
  under `#[cfg(doc)]` for those links.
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
  receiver (`consumes`). A callback lends its text, lists, bytes and objects, so
  they stay valid until it returns, and takes records by value.
- `Option` holds a primitive, an enum, flags, a record, a union, an object, text
  or JSON, as a parameter, a result or a callback's parameter. An empty list is
  a list's none, so `Option<Vec<_>>` is an error. In C, an object's none is the
  null handle and text's or JSON's is empty; any other optional parameter is a
  pointer to its value, null for none, and an optional result adds
  `bool* out_has_<word>`. Zig takes `?T`, and Python `T | None`, as a
  keyword-only argument that defaults to `None`.
- C passes a record that has no size by value, and a sized record, options, a
  union and a registration by pointer. Options with `unsized` have no size of
  their own, so they cross only inside what holds them, as a field or a union's
  payload. A union is sized when it can grow; its kind enum selects the member
  of its data, which a variant without a payload leaves out.
- A result of a primitive, enum, flags or newtype goes to C's `T* out_<word>`.
  An infallible free function of no parameters returns it directly.
- Bytes are `Vec<u8>`, or `&[u8]` in a parameter. C passes them as a pointer and
  their length, `<name>_size`.
- The host owns the value that a `Completion<T>` resolves with.
- Objects compare by identity: clones of an object are equal, and objects made
  apart differ, as do their handles in a binding. An object that a callback, an
  event or a result names equals the host's own.

A registration (`#[ffi::registration]`) hands a callback to the library. The
function that takes it owns the callback only once the call succeeds; when it
fails, it drops the callback without calling it. The library drops a callback
after its last call, on any thread, a library thread included. C accepts and
revokes the host's user data in ffi/c, and a managed adapter releases its
reference to the host's callback and ends its stream when it drops the callback.
`revoke = f` names the function that revokes the registration, of no parameters:
a free function of the module, or a method of the object whose method takes it.
A binding that hides the library's threads calls it when the consumer ends the
callback's stream, unless the library dropped the callback already.

A callback is delivered in one of two ways:

- `stream(capacity = N, overflow = drop_oldest | drop_newest, item = Name)`
  queues its calls. A binding that hides the library's threads yields them as an
  ordered async stream of `Name` records, whose fields are the callback's
  parameters; at most `capacity` wait, and `overflow` says which call a full
  stream drops. The callback's drop ends the stream. An item's name shares the
  namespace of types and constants.
- A `synchronous` callback runs while the library waits for it, so it names
  `rules = Type`: a record or options type that the surface implements the
  callback for, as a table of rules. A host that can't safely run its code
  synchronously on a library thread gives the rules in the callback's place.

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
