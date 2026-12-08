# .NET snapshot example

A console app in C# that renders a map offscreen through the .NET binding
(bindings/dotnet), without a window, and saves it as a PNG: a static map of
Paris in a style of examples/styles.json. It runs wherever the binding does, on
Metal on macOS, Vulkan on Linux and the platform's default backend on Windows.

```sh
mise run dotnet-snapshot:run map.png
mise run dotnet-snapshot:run map.png positron
```

The task builds the app, with the binding's project, whose build generates the
binding and builds this checkout's C library with Cargo
(bindings/dotnet/README.md), checks its format and runs it.

`Program.cs` makes a static map, attaches an offscreen render session, waits for
the still image, whose style and tiles have loaded, and reads it back. `Png.cs`
writes the image's pixels, which the library premultiplies by their alpha, as a
PNG with nothing but the base library.
