// Renders a map offscreen, without a window, and saves it as a PNG: a static map in a style of
// the catalog that mln-rs's examples share (examples/styles.json).
using System.Text.Json.Nodes;

using MapLibre.Examples.Snapshot;
using MapLibre.Native;

if (args.Length is 0 or > 2)
{
    Console.Error.WriteLine("Usage: maplibre-snapshot <output.png> [style key]");
    return 2;
}

string output = args[0];
JsonNode catalog = JsonNode.Parse(File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "styles.json")))!;
string key = args.Length > 1 ? args[1] : (string)catalog["default"]!;
string? url = catalog["styles"]!.AsArray()
    .Where(entry => (string?)entry!["key"] == key)
    .Select(entry => (string?)entry!["url"])
    .FirstOrDefault();
if (url is null)
{
    Console.Error.WriteLine($"No style with a URL has the key {key}.");
    return 2;
}

var extent = new LogicalExtent(1024, 768, 2);
await using var runtime = new Runtime();
await using Map map = await runtime.CreateMapAsync(new MapOptions { InitialExtent = extent, MapMode = MapMode.Static });
await map.UpdateCameraAsync(CameraUpdateMode.Jump, new CameraOptions
{
    Center = new LatLng(48.8584, 2.2945),
    Zoom = 15.5,
    Bearing = -30,
    Pitch = 55,
});
await map.SetStyleUrlAsync(url);

var target = new RenderTarget.Offscreen(new OffscreenTarget(new LogicalSize(extent.Width, extent.Height)));
await using RenderSession session = await map.AttachAsync(target, null, new RenderSessionAttachOptions
{
    Driver = RenderDriverKind.CoreWorker,
    ProducerSyncKinds = GpuSyncKinds.None,
    KeepDepth = false,
});
// The still image waits for the style and every tile that the camera shows.
await map.RequestStillImageAsync();
PremultipliedRgba8Image image = await session.ReadTextureAsync();
await using (FileStream file = File.Create(output))
{
    Png.Write(file, image);
}

Console.WriteLine($"Saved {image.Width}×{image.Height} pixels of {key} to {output}.");
return 0;
