# mln-rs-example-common

Shared Lab core, plugin registry, style catalog, and runtime style helpers for
the desktop (`examples/desktop`) and web (`examples/web`) Lab apps.

## Adding a Lab probe

Both apps render the Lab generically from `LabSnapshot` through a fixed set of
controls (`Toggle`, `Slider`, `Choice`, `Button`, `Color`, `Text`, `Readout`).
Adding a probe requires no desktop `egui` or web TypeScript changes:

1. Register any new plugin in `registry_with_clock` (`src/lib.rs`).
2. Add a self-contained module implementing `Probe` under `src/lab/probes/` (one
   file per plugin or capability group) with inline fixtures or style patches
   and a short manual `checklist`.
3. Add it to `all_probes()` in `src/lab/probes/mod.rs`.
