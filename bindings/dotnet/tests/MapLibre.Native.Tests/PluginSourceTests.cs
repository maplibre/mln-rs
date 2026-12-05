using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>Plugin source types: a registry builder's stream of their tile fetches.</summary>
public sealed class PluginSourceTests
{
    private const string Name = "test.dotnet-source";

    [Fact]
    public async Task A_source_types_stream_ends_once_its_builder_is_disposed()
    {
        var builder = new RegistryBuilder();
        EventStream<TileRequested> requests = builder.TileRequests(
            new PluginSourceTypeOptions { Name = Name, Kind = new PluginSourceKindOptions.Raster() });
        builder.Dispose();
        Assert.False(await requests.Reader.WaitToReadAsync(Token).Within());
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
