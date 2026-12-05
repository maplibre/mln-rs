using System.Text.Json.Nodes;

using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>Plugin source types: a registry builder's stream of their tile fetches.</summary>
public sealed class PluginSourceTests
{
    private const string Name = "test.dotnet-source";

    /// <summary>
    /// A red background with a fill from a source of the plugin source type, in the color of its
    /// features' property.
    /// </summary>
    private static JsonNode PluginStyle => JsonNode.Parse(
        $$$"""
        {
          "version": 8,
          "sources": {"plugin": {"type": "{{{Name}}}"}},
          "layers": [
            {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
            {"id": "fill", "type": "fill", "source": "plugin", "paint": {"fill-color": ["get", "color"], "fill-antialias": false}}
          ]
        }
        """)!;

    /// <summary>A tile's GeoJSON that covers it with a blue feature.</summary>
    private static JsonNode BlueTile => JsonNode.Parse(
        """
        {
          "type": "FeatureCollection",
          "features": [{
            "type": "Feature",
            "properties": {"color": "blue"},
            "geometry": {"type": "Polygon", "coordinates": [[[-179, -85], [179, -85], [179, 85], [-179, 85], [-179, -85]]]}
          }]
        }
        """)!;

    [Fact]
    public async Task A_source_type_serves_the_tiles_that_a_map_draws()
    {
        using var builder = new RegistryBuilder();
        builder.RegisterBuiltins();
        using EventStream<TileRequested> requests = builder.TileRequests(
            new PluginSourceTypeOptions { Name = Name, Kind = new PluginSourceKindOptions.Geometry(new PluginGeometrySourceOptions()) });
        using Registry registry = builder.Build();
        await using var runtime = new Runtime(new RuntimeOptions { Registry = registry });
        await using Map map = await runtime.CreateMapAsync(MapMode.Static);
        await map.SetStyleJsonAsync(PluginStyle, Token);
        await using RenderSession session = await map.AttachAsync(
            RenderSessionTests.Offscreen(64, 32), null, RenderSessionTests.CoreWorker(), Token);

        // The source answers each fetch, which the still image waits for.
        Task served = Task.Run(
            async () =>
            {
                await foreach (TileRequested requested in requests.WithCancellation(Token))
                {
                    requested.Request.Deliver(requested.Info.SourceId == "plugin"
                        ? new PluginTileResponse.GeoJson(new PluginTileJson(BlueTile, default))
                        : new PluginTileResponse.Missing());
                }
            },
            Token);
        await map.RequestStillImageAsync(Token);
        PremultipliedRgba8Image image = await session.ReadTextureAsync(Token);
        Assert.Equal([0, 0, 255, 255], Pixel(image, 32, 16));
        requests.Dispose();
        await served;
    }

    [Fact]
    public async Task A_source_types_stream_ends_once_its_builder_is_disposed()
    {
        var builder = new RegistryBuilder();
        EventStream<TileRequested> requests = builder.TileRequests(
            new PluginSourceTypeOptions { Name = Name, Kind = new PluginSourceKindOptions.Raster() });
        builder.Dispose();
        Assert.False(await requests.Reader.WaitToReadAsync(Token));
    }

    [Fact]
    public void A_kinds_options_reach_the_library()
    {
        using var builder = new RegistryBuilder();
        // A buffer this wide overflows a 512 pixel tile's coordinates.
        var tooWide = new PluginSourceKindOptions.Geometry(new PluginGeometrySourceOptions { Buffer = 70000 });
        Assert.Throws<InvalidArgumentException>(
            () => builder.TileRequests(new PluginSourceTypeOptions { Name = Name, Kind = tooWide }));
        var fits = new PluginSourceTypeOptions
        {
            Name = Name,
            Kind = new PluginSourceKindOptions.Geometry(new PluginGeometrySourceOptions { Buffer = 64 }),
        };
        using EventStream<TileRequested> requests = builder.TileRequests(fits);
        Assert.Throws<AlreadyExistsException>(() => builder.TileRequests(fits));
    }
}
