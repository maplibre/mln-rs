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
        await using EventStream<ResourceRequested> requests = runtime.ResourceRequests(
            [new ResourceRoute(ResourceKinds.None, UrlMatchFlags.Glob, "test://**")]);
        var world = new LatLngBounds(new LatLng(-10, -10), new LatLng(10, 10));
        OfflineRegionInfo region = await runtime.CreateOfflineRegionAsync(
            new OfflineRegionDefinition.TilePyramid(new OfflineTilePyramidRegionDefinition(StyleUrl, world, 0, 0, 1, false)),
            "metadata"u8.ToArray(),
            Token).Within();
        Assert.Equal("metadata"u8.ToArray(), region.Metadata.ToArray());
        await runtime.SetOfflineRegionObservedAsync(region.Id, RuntimeEvents.OfflineRegionStatusChanged, Token).Within();
        await runtime.SetOfflineRegionDownloadStateAsync(region.Id, OfflineRegionDownloadState.Active, Token).Within();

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
}
