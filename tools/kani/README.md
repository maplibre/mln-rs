# Kani proofs

[Kani](https://model-checking.github.io/kani/) checks a harness, a function
marked `#[kani::proof]`, for every value of its `kani::any()` inputs: no
assertion fails, and nothing the harness calls panics, overflows or reads out of
bounds. A proof is a unit test whose inputs are all of them.

```sh
mise run kani                                          # every proof
mise run kani -p mln-rs-style                          # one package's
mise run kani -p mln-rs-style --harness scaled_to      # those whose name matches
```

## What a proof owns

A proof owns a contract of a small, pure function that holds for every input and
that tests can only sample:

- arithmetic at the edges of its types: shifts, wraps, casts, offsets and
  lengths;
- an encoding that reads back what it wrote;
- a decoder that turns any bytes into a value or an error, never a panic;
- a function that agrees with a simpler one that says what it means.

A unit test doesn't check again what a proof pins. A proof doesn't replace a
test of what Kani can't reach: what a style draws, threads and time, a format
through a third-party parser, or a contract that differs on a 32-bit target,
since Kani checks the 64-bit host's build only.

## Where proofs live

Beside the module, as its tests do: `tile_id.rs` has `tile_id_test.rs` and
`tile_id_proof.rs`, which it declares last:

```rust
#[cfg(kani)]
#[path = "tile_id_proof.rs"]
mod proofs;
```

`mise run kani` checks every package with such a module. The modules build only
under Kani, so clippy and the tests don't see them.

## Writing one

```rust
/// Any tile of the pyramid down to zoom `max_z`.
fn any_tile(max_z: u8) -> CanonicalTileID {
    let (z, x, y): (u8, u32, u32) = kani::any();
    kani::assume(z <= max_z);
    kani::assume(u64::from(x) < (1u64 << z));
    kani::assume(u64::from(y) < (1u64 << z));
    CanonicalTileID::new(z, x, y)
}

/// Scaling a tile to a zoom above its own gives a tile of the pyramid that
/// it is a child of.
#[kani::proof]
fn scaled_to_a_lower_zoom_is_an_ancestor() {
    let tile = any_tile(32);
    let target_z: u8 = kani::any();
    kani::assume(target_z < tile.z);
    let ancestor = tile.scaled_to(target_z);
    assert!(in_pyramid(ancestor));
    assert!(tile.is_child_of(&ancestor));
}
```

- Name a harness for the behavior it proves and state the contract in its doc
  comment, as a test does. A name longer than about 60 characters can pass the
  length that some filesystems allow the files Kani names after it.
- An `any_*` function builds every valid value of a type: its `assume`s are the
  type's invariant. A harness's own `assume`s are the function's precondition,
  which the doc comment states.
- State the result in other terms than the code's: wider integers, a slower
  loop, the inverse function. A harness that repeats the implementation proves
  nothing.
- A loop needs a bound, `#[kani::unwind(n)]`, one more than its most iterations;
  Kani also proves the bound was enough. Bytes come as a fixed array and a
  length: `let bytes: [u8; 12] = kani::any();` and `&bytes[..len]`. The proof
  then holds for inputs up to that size, which the doc comment says.
- A harness takes seconds. One that takes more than a minute needs a smaller
  bound or a narrower function, or isn't Kani's to prove.

## Checking that a proof can fail

A harness whose `assume`s contradict each other, or whose assertions don't
depend on the code, passes whatever the code does. Before keeping one, break the
code it checks, as with a wrong constant or an off-by-one, and see it fail.
`kani::cover!(condition)` reports whether any input reaches a condition.

## When a proof fails

`mise run kani -p <package> --harness <name> -Z concrete-playback --concrete-playback=print`
prints the failing input as a unit test. Then either the contract was wrong, and
the harness changes, or the code is:

- A fix of a few lines that changes nothing for the inputs that worked goes in
  with the proof.
- Otherwise the harness excludes the failing inputs and says why, so that the
  proof holds for the rest and the bug stays written down:

  ```rust
  // FIXME: a row past u32::MAX wraps before it clamps: 1/0/4294967296 gives row 0.
  kani::assume(y <= i64::from(u32::MAX));
  ```

## What doesn't fit

- Floating point beyond comparisons, clamps and the four operations: Kani has no
  model of `powf`, `sin` or `ln`, and proofs over `f64` arithmetic are slow.
- Float `%` and `rem_euclid`: Kani 0.68's model of them is wrong. It gives
  counterexamples that a normal build doesn't reproduce, so neither a pass nor a
  failure of code built on them means anything.
- Maps, sets, strings and formatting: Kani checks them, in minutes rather than
  seconds, and a proof that goes through `HashMap`, `from_utf8` or `format!`
  rarely finishes.
- Anything behind a `parking_lot::Mutex`: Kani's compiler fails on it.
- Loops over a whole tile or font: the bound is too large. Prove the step, the
  function that handles one record, and test the loop.
- Code that calls the platform, a GPU or C.

## Keeping a proof fast

How a harness builds its inputs and states its result moves it between seconds
and tens of minutes:

- Compare the parts, not the whole: `assert_eq!` on a `Result` or `Option` that
  holds a slice or a `String` unwinds a byte comparison of unknown length.
- Compare floats by `to_bits`.
- Give a field before the one under test a fixed size: a variable-length one
  makes every later offset unknown.
- Keep a symbolic number out of error paths that format it.
- A multiplication or division of two unknown 64-bit values is slow: fix one, or
  use a shift.

## Running it safely

A solver that doesn't finish keeps growing: single harnesses have held 20 GB.
Stopping `cargo kani` leaves its `cbmc` running, so after stopping a run, stop
its solvers too (`pgrep -af cbmc`). Run a new harness under a time limit
(`timeout 300 mise run kani ...`), one at a time.
