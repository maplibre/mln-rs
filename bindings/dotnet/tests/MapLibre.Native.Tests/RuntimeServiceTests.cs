using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>A runtime's resource provider and events, which a host answers and reads as .NET values.</summary>
public sealed class RuntimeServiceTests
{
    private const string StyleUrl = "test://style.json";

    [Fact]
    public async Task A_provider_serves_a_download_that_events_report()
    {
        using var directory = new TemporaryDirectory();
        await using var runtime = new Runtime(new RuntimeOptions { CachePath = Path.Combine(directory.Path, "cache.db") });
        await using EventStream<RuntimeEvent> events = runtime.Events();
        await using EventStream<ResourceRequested> requests = runtime.ResourceRequests(Routes);
        OfflineRegionInfo region = await StartDownloadAsync(runtime);
        Assert.Equal("metadata"u8.ToArray(), region.Metadata.ToArray());

        ResourceRequested requested = await requests.Reader.ReadAsync(Token).Within();
        Assert.Equal(StyleUrl, requested.Info.RequestedUrl);
        Assert.Equal(ResourceKind.Style, requested.Info.Kind);
        using (requested.Request)
        {
            requested.Request.Complete(new ResourceResponse
            {
                Status = ResourceResponseStatus.Ok,
                ErrorReason = ResourceErrorReason.Other,
                Bytes = """{"version":8,"sources":{},"layers":[]}"""u8.ToArray(),
                MustRevalidate = false,
                NoStore = false,
            });
        }

        RuntimeEvent complete = await events.FirstAsync(
            item => item.Payload is RuntimeEventPayload.OfflineRegionStatus { Value: var status }
                && status.RegionId == region.Id
                && status.Status.Complete).Within();
        Assert.Equal(RuntimeEventType.OfflineRegionStatusChanged, complete.EventType);
        Assert.Null(complete.Source);
        Assert.Equal(0UL, complete.Generation);
    }

    [Fact]
    public async Task Disposing_a_replaced_provider_keeps_its_replacement()
    {
        using var directory = new TemporaryDirectory();
        await using var runtime = new Runtime(new RuntimeOptions { CachePath = Path.Combine(directory.Path, "cache.db") });
        EventStream<ResourceRequested> first = runtime.ResourceRequests(Routes);
        await using EventStream<ResourceRequested> second = runtime.ResourceRequests(Routes);
        await first.DisposeAsync();
        await StartDownloadAsync(runtime);
        ResourceRequested requested = await second.Reader.ReadAsync(Token);
        using (requested.Request)
        {
            Assert.Equal(StyleUrl, requested.Info.RequestedUrl);
        }
    }

    private static IReadOnlyList<ResourceRoute> Routes => [new ResourceRoute(ResourceKinds.None, UrlMatchFlags.Glob, "test://**")];

    /// <summary>
    /// Starts the download of an offline region of the style, which requests the style first,
    /// and observes its status.
    /// </summary>
    private static async Task<OfflineRegionInfo> StartDownloadAsync(Runtime runtime)
    {
        var world = new LatLngBounds(new LatLng(-10, -10), new LatLng(10, 10));
        OfflineRegionInfo region = await runtime.CreateOfflineRegionAsync(
            new OfflineRegionDefinition.TilePyramid(new OfflineTilePyramidRegionDefinition(StyleUrl, world, 0, 0, 1, false)),
            "metadata"u8.ToArray(),
            Token);
        await runtime.SetOfflineRegionObservedAsync(region.Id, RuntimeEvents.OfflineRegionStatusChanged, Token);
        await runtime.SetOfflineRegionDownloadStateAsync(region.Id, OfflineRegionDownloadState.Active, Token);
        return region;
    }
}
