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

| Attribute                                 | Item                                                       |
| ----------------------------------------- | ---------------------------------------------------------- |
| `#[ffi::object]`                          | A `Clone + Send + Sync` newtype of an `Arc`                |
| `#[ffi::export]`                          | An inherent impl whose functions are exported, or a fn     |
| `#[ffi::record]`, `#[ffi::record(sized)]` | A struct of public fields; `sized` begins with a size in C |
| `#[ffi::options]`                         | A `Default` struct of a call's settings                    |
| `#[ffi::enumeration]`                     | A `#[repr(u32)]` enum with explicit discriminants          |
| `#[ffi::flags(of, offset, constants)]`    | `pub struct Xs(u32);`, a set of an enumeration's values    |
| `#[ffi::union]`                           | A `#[repr(u32)]` enum whose variants each hold one payload |
| `#[ffi::newtype]`                         | A tuple struct of one primitive                            |
| `#[ffi::callback(..)]`                    | A `Send + Sync` trait of one `&self` method                |
| `#[ffi::registration]`                    | A struct of a `Box<dyn Callback>` and its settings         |
| `#[ffi::remote(path)]`                    | A mirror of another crate's enum or struct                 |
| `#[ffi::constant]`                        | `pub const NAME: <integer> = <literal>;`                   |

Helpers follow the item attribute: `#[ffi(bit = n)]` on an options field,
`#[ffi(platforms(..))]` on a function or a union variant,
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
- `#[ffi(c_count = "..")]` on a list field or parameter names the C member that
  holds its length, instead of `<stem>_count`, where the stem is the name
  without its plural `s`.
- `#[ffi::options(c_mask = "..")]` gives the stem of an options type's presence
  mask, `mln_<stem>_fields`, instead of the stem of its name.
- `#[ffi::object(c_receiver = "..")]` names an object's handle in its C
  functions, instead of the last word of its name, which none of its methods'
  parameters may take.

Docs name items by intra-doc links, which each binding renders in its own terms,
and never by their C names, which the extractor rejects.

The rest comes from types and names:

- Every field, parameter and result is of the binding vocabulary
  (`src/vocab.rs`): primitives, `String`, `Json`, the platform objects
  `NativePointer`, `NativeId<u32>`, `NativeId<u64>` and `WebObject`, `Option`,
  `Vec`, the surface's items, and `Result<_, Error>` and `Completion` in a
  returned result. A platform object is never null or 0: the adapter checks that
  as it decodes one, and vouches for what it points to.
- A flags value's bit is `1 << (value - offset)`. A value below the offset, such
  as one that names none, has no bit.
- A union variant with `#[ffi(platforms(..))]` exists everywhere, and is useful
  only on those platforms: an adapter decodes it on every target, and the code
  that acts on it fails with `ErrorKind::Unsupported` elsewhere.
- An associated function that returns `Self` or `Result<Self, Error>` is a
  constructor. An object with `release(&self) -> Result<Completion<()>, Error>`
  and `dispose(&self) -> Result<(), Error>` is torn down in two phases; one with
  neither is released by dropping it. Dropping an object never blocks, so an
  adapter may drop one on any thread: a two-phase object disposes of itself when
  its last clone drops unless it was released or disposed.
- An options field of type `Option<T>` has a bit unless `T` can hold "none"
  itself, as text, JSON or an object can. A `Vec` field defaults to empty, and
  any other field is required.
- A declaration exists on every target: `#[cfg]` goes inside bodies, which fail
  with `ErrorKind::Unsupported` where something can't work.
- Rustdoc is the bindings' documentation. An item's doc starts with a summary,
  and may end with the sections `# Errors` and `# Completion errors` (bullets of
  ``[`ErrorKind::X`] when ..``), `# Threads` and `# Lifetimes`. Intra-doc links
  name items of the surface. A module whose code doesn't use `ErrorKind` imports
  it under `#[cfg(doc)]` for those links.
- The surface checks what every binding would: finite numbers, ranges, empty
  text and expressions, and a render target's sizes and rings, with the errors
  that name what is wrong. An adapter checks only what its language's form adds,
  such as a C struct's size, its `fields` bits and an enum's raw value, and
  makes the platform's objects that a value names, such as a window's surface.
