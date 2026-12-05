// The styles that the app offers, from the catalog that mln-rs's examples
// share (examples/styles.json), and the 3D terrain that some of them add.
using System.IO;
using System.Text.Json.Nodes;

using MapLibre.Native;

namespace MapLibre.Examples.Wpf;

/// <summary>The catalog's styles, in order, and the one that the app shows first.</summary>
internal sealed record StyleCatalog(IReadOnlyList<MapStyle> Styles, MapStyle Default)
{
    // The projections that a style may name without a plugin that registers them.
    private static readonly HashSet<string> BuiltInProjections = ["mercator", "globe", "vertical-perspective"];

    /// <summary>
    /// Reads the catalog's styles that the library draws without plugins. A style in another
    /// projection, such as EPSG:4326, needs a plugin that registers it.
    /// </summary>
    public static StyleCatalog Load(string path)
    {
        JsonNode catalog = JsonNode.Parse(File.ReadAllText(path))
            ?? throw new InvalidDataException($"{path} holds no catalog");
        var styles = catalog["styles"]!.AsArray()
            .Select(entry => entry!.AsObject())
            .Where(entry => BuiltInProjections.Contains(Projection(entry["json"])))
            .Select(entry => new MapStyle(
                Key: (string)entry["key"]!,
                Name: (string)entry["name"]!,
                Provider: (string)entry["provider"]!,
                Url: (string?)entry["url"],
                Json: entry["json"],
                Dark: (bool?)entry["dark"] ?? false,
                Terrain: entry["terrain"]?.AsObject(),
                Camera: entry["camera"]?.AsObject()))
            .ToList();
        var defaultKey = (string)catalog["default"]!;
        return new StyleCatalog(styles, styles.First(style => style.Key == defaultKey));
    }

    // A style's projection, or mercator for an expression, which moves between built-in
    // projections.
    private static string Projection(JsonNode? style) =>
        style?["projection"]?["type"] is JsonValue type && type.TryGetValue(out string? name)
            ? name
            : "mercator";
}

/// <summary>
/// A style of the catalog: its URL or its inline JSON, and what the app adds or changes once it
/// loads.
/// </summary>
/// <param name="Camera">The center, as [longitude, latitude], and zoom of a style that shows one region.</param>
internal sealed record MapStyle(
    string Key,
    string Name,
    string Provider,
    string? Url,
    JsonNode? Json,
    bool Dark,
    JsonObject? Terrain,
    JsonObject? Camera)
{
    private const string TerrainSource = "terrain";
    private const string TerrainHillshade = "terrain-hillshade";

    /// <summary>Sets the map's style, and jumps to the style's region if it has one.</summary>
    public async Task LoadAsync(Map map)
    {
        if (Url is not null)
        {
            await map.SetStyleUrlAsync(Url);
        }
        else
        {
            await map.SetStyleJsonAsync(Json?.DeepClone());
        }

        if (Camera is not null)
        {
            var center = Camera["center"]!.AsArray();
            await map.UpdateCameraAsync(CameraUpdateMode.Jump, new CameraOptions
            {
                Center = new LatLng((double)center[1]!, (double)center[0]!),
                Zoom = (double)Camera["zoom"]!,
            });
        }
    }

    /// <summary>
    /// Adds the style's terrain once it loads: a <c>raster-dem</c> source, the style's
    /// <c>terrain</c> on it, a hillshade under its first layer that stands on the ground, and a
    /// sky where the style has none.
    /// </summary>
    public async Task AddTerrainAsync(Map map)
    {
        if (Terrain is null)
        {
            return;
        }

        await map.AddStyleSourceJsonAsync(TerrainSource, Terrain["source"]?.DeepClone());
        await map.SetStyleRootPropertyAsync("terrain", new JsonObject
        {
            ["source"] = TerrainSource,
            ["exaggeration"] = Terrain["exaggeration"]?.DeepClone(),
        });
        if (Terrain["hillshade"] is JsonObject hillshade)
        {
            var layers = (await map.ListStyleLayersAsync()).Select(layer => layer.Id).ToHashSet();
            var before = (string?)hillshade["before"];
            await map.AddStyleLayerJsonAsync(
                new JsonObject
                {
                    ["id"] = TerrainHillshade,
                    ["type"] = "hillshade",
                    ["source"] = TerrainSource,
                    ["paint"] = hillshade["paint"]?.DeepClone() ?? new JsonObject(),
                },
                before is not null && layers.Contains(before) ? before : null);
        }

        if (Terrain["sky"] is JsonObject sky && await map.GetStyleRootPropertyAsync("sky") is null)
        {
            await map.SetStyleRootPropertyAsync("sky", sky.DeepClone());
        }
    }

    public override string ToString() => Name;
}
