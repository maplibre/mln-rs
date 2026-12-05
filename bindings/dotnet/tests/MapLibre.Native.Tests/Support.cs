using System.Text.Json.Nodes;

// The library's log callback and network status are the process's, which tests
// that set them would trade between each other.
[assembly: CollectionBehavior(DisableTestParallelization = true)]

namespace MapLibre.Native.Tests;

/// <summary>What the tests share: their styles, their waits, and the files they make.</summary>
internal static class Support
{
    /// <summary>A style of a red background.</summary>
    internal static JsonNode Red => JsonNode.Parse(
        """{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}""")!;

    /// <summary>
    /// A red background with the western hemisphere filled blue, from inline GeoJSON, so the map
    /// loads nothing over the network.
    /// </summary>
    internal static JsonNode WestBlue => JsonNode.Parse(
        """
        {
          "version": 8,
          "sources": {
            "west": {
              "type": "geojson",
              "data": {
                "type": "Polygon",
                "coordinates": [[[-180, -85], [0, -85], [0, 85], [-180, 85], [-180, -85]]]
              }
            }
          },
          "layers": [
            {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
            {"id": "west", "type": "fill", "source": "west", "paint": {"fill-color": "blue", "fill-antialias": false}}
          ]
        }
        """)!;

    /// <summary>The test's cancellation, which ends a test that the runner stops.</summary>
    internal static CancellationToken Token => TestContext.Current.CancellationToken;

    /// <summary>
    /// Waits for <paramref name="task"/>, and fails the test rather than hang when the library
    /// never ends it.
    /// </summary>
    internal static Task<T> Within<T>(this Task<T> task) => task.WaitAsync(TimeSpan.FromSeconds(30), Token);

    /// <inheritdoc cref="Within{T}(Task{T})"/>
    internal static Task Within(this Task task) => task.WaitAsync(TimeSpan.FromSeconds(30), Token);

    /// <inheritdoc cref="Within{T}(Task{T})"/>
    internal static Task<T> Within<T>(this ValueTask<T> task) => task.AsTask().Within();

    /// <summary>The first of <paramref name="items"/> that <paramref name="match"/> takes.</summary>
    internal static async Task<T> FirstAsync<T>(this IAsyncEnumerable<T> items, Func<T, bool> match)
    {
        await foreach (T item in items.WithCancellation(Token))
        {
            if (match(item))
            {
                return item;
            }
        }

        throw new InvalidOperationException("The stream ended before an item matched.");
    }

    /// <summary>A map of <paramref name="mode"/>, <paramref name="width"/> by <paramref name="height"/> logical pixels.</summary>
    internal static async Task<Map> CreateMapAsync(this Runtime runtime, MapMode mode, uint width = 64, uint height = 32) =>
        await runtime.CreateMapAsync(
            new MapOptions { InitialExtent = new LogicalExtent(width, height, 1), MapMode = mode },
            Token);
}

/// <summary>A directory of the test's own, which it deletes once the test ends.</summary>
internal sealed class TemporaryDirectory : IDisposable
{
    public TemporaryDirectory() => Path = Directory.CreateTempSubdirectory("mln-dotnet-").FullName;

    public string Path { get; }

    /// <summary>
    /// A cache database file that isn't a database, which a runtime that opens it logs about, as
    /// an error and a warning, before it starts an empty one.
    /// </summary>
    public string CorruptCache(string name = "cache.db")
    {
        string path = System.IO.Path.Combine(Path, name);
        File.WriteAllBytes(path, [.. Enumerable.Repeat("not a database"u8.ToArray(), 100).SelectMany(bytes => bytes)]);
        return path;
    }

    public void Dispose()
    {
        try
        {
            Directory.Delete(Path, recursive: true);
        }
        catch (IOException)
        {
            // A runtime that a test leaves to the finalizer may still hold its cache.
        }
    }
}

/// <summary>
/// Logs every message on the thread that logs it, so that a stream has it by the time the call
/// that logs it returns, and leaves no log callback behind.
/// </summary>
public abstract class LoggingTests : IDisposable
{
    protected LoggingTests() => Logging.SetAsyncSeverityMask(LogSeverities.None);

    public void Dispose()
    {
        Logging.ClearCallback();
        Logging.SetAsyncSeverityMask(LogSeverities.Default);
        GC.SuppressFinalize(this);
    }

    /// <summary>Opens the cache database at <paramref name="path"/>, and waits until the runtime has.</summary>
    protected static async Task OpenCacheAsync(string path)
    {
        await using var runtime = new Runtime(new RuntimeOptions { CachePath = path });
        await runtime.RunCacheDatabaseOperationAsync(CacheDatabaseOperation.Pack, Support.Token).Within();
    }
}
