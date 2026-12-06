# Examples

Apps that run mln-rs. The Rust apps use the crates directly; the others are map
apps over a language binding (bindings/), each as an app of its platform would
be written. Each example's README says how it fits together.

| Example                            | Over                                 | Platforms              | Run                                                   |
| ---------------------------------- | ------------------------------------ | ---------------------- | ----------------------------------------------------- |
| [desktop](desktop)                 | the Rust crates                      | macOS, Linux, Windows  | `mise run desktop`                                    |
| [web](web)                         | the Rust crates, in Wasm             | browsers               | `mise run web:dev`                                    |
| [custom-layer](custom-layer)       | the Rust crates                      | any                    | `cargo run -p mln-rs-example-custom-layer`            |
| [browser](browser)                 | TypeScript, the browser package      | browsers               | `mise run browser:dev`                                |
| [react-native](react-native)       | TypeScript, the React Native package | Android, iOS           | `mise -E target-android run react-native:run android` |
| [arkui](arkui)                     | TypeScript, the ArkTS HAR            | OpenHarmony, HarmonyOS | `mise -E target-ohos run arkui:run`                   |
| [compose](compose)                 | Kotlin                               | desktop JVM, Android   | `mise run compose:run desktop`                        |
| [flutter](flutter)                 | Dart                                 | macOS, Android         | `mise run flutter:run macos`                          |
| [swiftui](swiftui)                 | Swift                                | macOS, iOS             | `mise run swiftui:run macos`                          |
| [sdl](sdl)                         | Zig                                  | macOS, Linux           | `mise run sdl:run`                                    |
| [gtk](gtk)                         | GObject, from Python                 | Linux, macOS           | `mise run gtk:run`                                    |
| [wpf](wpf)                         | .NET                                 | Windows                | `mise run wpf:run`                                    |
| [dotnet-snapshot](dotnet-snapshot) | .NET                                 | any                    | `mise run dotnet-snapshot:run map.png`                |

`common` is the Rust apps' shared code.

## The style catalog

`styles.json` is the catalog of styles that every app offers, and `default`
names the one that they start with. Each style has a `key`, a `name` and a
`provider`, a `url` or the style itself as `json`, and whether it's `dark`. Some
have more:

- `terrain`: 3D terrain that an app adds once the style loads, a `raster-dem`
  `source`, its `exaggeration`, and an optional `hillshade` and `sky`.
- `camera`: the `center` and `zoom` that an app moves to for a style that shows
  one region.
- `plugins`: the plugins that draw the style, such as `projections` for a style
  in a projection that a plugin registers. The bindings' default registry has no
  plugins, so their apps leave such styles out.
