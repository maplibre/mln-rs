using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>A call that the library completes later is a task of its value.</summary>
public sealed class CompletionTests
{
    [Fact]
    public async Task A_completion_ends_its_task()
    {
        using var directory = new TemporaryDirectory();
        await using var runtime = new Runtime(new RuntimeOptions { CachePath = Path.Combine(directory.Path, "cache.db") });
        await runtime.RunCacheDatabaseOperationAsync(CacheDatabaseOperation.Pack, Token).Within();
    }

    [Fact]
    public async Task Calls_run_together()
    {
        using var directory = new TemporaryDirectory();
        await using var runtime = new Runtime(new RuntimeOptions { CachePath = Path.Combine(directory.Path, "cache.db") });
        Task[] operations =
        [
            .. Enum.GetValues<CacheDatabaseOperation>()
                .Select(operation => runtime.RunCacheDatabaseOperationAsync(operation, Token)),
        ];
        await Task.WhenAll(operations).Within();
    }

    [Fact]
    public async Task A_call_that_the_library_refuses_throws_at_once()
    {
        var runtime = new Runtime();
        await runtime.ReleaseAsync(Token).Within();
        var thrown = Assert.Throws<InvalidStateException>(
            () =>
            {
                _ = runtime.RunCacheDatabaseOperationAsync(CacheDatabaseOperation.Clear, Token);
            });
        Assert.Contains("released", thrown.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_cancelled_wait_ends_its_task_and_the_call_goes_ahead()
    {
        var runtime = new Runtime();
        Task release = runtime.ReleaseAsync(new CancellationToken(canceled: true));
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => release);
        // The release went ahead: the runtime is gone.
        await Assert.ThrowsAsync<InvalidStateException>(() => runtime.ReleaseAsync(Token));
    }

    [Fact]
    public async Task A_wait_ends_when_its_token_does()
    {
        await using var runtime = new Runtime();
        await using EventStream<ResourceRequested> requests = runtime.ResourceRequests(
            [new ResourceRoute(ResourceKinds.None, UrlMatchFlags.Glob, "test://**")]);
        await using Map map = await runtime.CreateMapAsync(MapMode.Static);
        // The style loads once the provider answers.
        Task loaded = map.SetStyleUrlAsync("test://style.json", Token);
        ResourceRequested requested = await requests.Reader.ReadAsync(Token).Within();
        using (requested.Request)
        {
            using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(Token);
            Task<bool> cancelled = requested.Request.WaitForCancellationAsync(cancellation.Token);
            Assert.False(cancelled.IsCompleted);
            await cancellation.CancelAsync();
            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => cancelled);
            requested.Request.Complete(new ResourceResponse
            {
                Status = ResourceResponseStatus.Ok,
                ErrorReason = ResourceErrorReason.Other,
                Bytes = """{"version":8,"sources":{},"layers":[]}"""u8.ToArray(),
                MustRevalidate = false,
                NoStore = false,
            });
        }

        await loaded.Within();
    }

    [Fact]
    public async Task A_started_object_is_there_at_once_and_awaits_its_readiness()
    {
        await using var runtime = new Runtime();
        Started<Map> started = runtime.CreateMapAsync(
            new MapOptions { InitialExtent = new LogicalExtent(64, 64, 1), MapMode = MapMode.Static },
            Token);
        Map map = started.Object;
        await using (map)
        {
            Assert.Same(map, await started);
            Assert.Same(map, await started);
            Assert.True(started.Ready.IsCompletedSuccessfully);
        }
    }

    [Fact]
    public async Task A_started_object_whose_wait_ends_before_its_readiness_is_disposed()
    {
        await using var runtime = new Runtime();
        Started<Map> started = runtime.CreateMapAsync(
            new MapOptions { InitialExtent = new LogicalExtent(64, 64, 1), MapMode = MapMode.Static },
            new CancellationToken(canceled: true));
        await Assert.ThrowsAnyAsync<OperationCanceledException>(async () => await started);
        await Assert.ThrowsAsync<InvalidStateException>(() => started.Object.ReleaseAsync(Token));
    }
}
