using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;

using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>Objects: their constructors, their teardown, and who they are.</summary>
public sealed class ObjectTests
{
    [Fact]
    public async Task Disposing_an_object_asynchronously_releases_it()
    {
        var runtime = new Runtime();
        await using (runtime)
        {
        }

        await Assert.ThrowsAsync<InvalidStateException>(() => runtime.ReleaseAsync(Token));
    }

    [Fact]
    public async Task After_a_teardown_a_release_fails_and_a_dispose_does_nothing()
    {
        Func<Runtime, Task>[] teardowns =
        [
            runtime => runtime.ReleaseAsync(Token),
            runtime =>
            {
                runtime.Dispose();
                return Task.CompletedTask;
            },
            runtime => runtime.DisposeAsync().AsTask(),
        ];
        foreach (Func<Runtime, Task> teardown in teardowns)
        {
            var runtime = new Runtime();
            await teardown(runtime).Within();
            await Assert.ThrowsAsync<InvalidStateException>(() => runtime.ReleaseAsync(Token));
            runtime.Dispose();
            await runtime.DisposeAsync();
        }
    }

    [Fact]
    public void Disposing_a_single_phase_object_twice_does_nothing()
    {
        var expression = new StyleExpression(JsonValue.Create(1));
        expression.Dispose();
        expression.Dispose();
    }

    [Fact]
    public async Task Objects_that_nobody_disposes_are_finalized()
    {
        WeakReference[] runtimes = await Task.Run(Abandon, Token).Within();
        GC.Collect();
        GC.WaitForPendingFinalizers();
        Assert.All(runtimes, runtime => Assert.False(runtime.IsAlive));
    }

    [Fact]
    public async Task An_object_that_the_library_hands_back_is_the_one_its_owner_holds()
    {
        await using var runtime = new Runtime();
        await using EventStream<RuntimeEvent> events = runtime.Events();
        Started<Map> started = runtime.CreateMapAsync(
            new MapOptions
            {
                InitialExtent = new LogicalExtent(64, 32, 1),
                MapMode = MapMode.Static,
                EventMask = RuntimeEvents.MapStyleLoaded,
            },
            Token);
        await using Map map = await started;
        Assert.Same(started.Object, map);
        await map.SetStyleJsonAsync(Red, Token).Within();
        RuntimeEvent loaded = await events.FirstAsync(item => item.EventType == RuntimeEventType.MapStyleLoaded).Within();
        Assert.Same(map, loaded.Source);
    }

    /// <summary>Makes runtimes that nothing holds once it returns.</summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static WeakReference[] Abandon() =>
        [.. Enumerable.Range(0, 4).Select(_ => new WeakReference(new Runtime()))];
}
