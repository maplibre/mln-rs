using MapLibre.Native;

// Leaves the library's objects and callbacks live as Main returns, in the way
// that the first argument names, with the cache database that the second names.
// The process must exit, with status 0.
string cache = args[1];
switch (args[0])
{
    case "live-objects":
        // Live objects and a stream that nobody reads.
        _ = Logging.Messages(LogSeverities.All);
        _ = Enumerable.Range(0, 8).Select(_ => new Runtime(new RuntimeOptions { CachePath = cache })).ToList();
        break;
    case "waiting-consumer":
        // A consumer that waits on a stream.
        _ = Logging.Messages(LogSeverities.None).Reader.ReadAsync().AsTask();
        break;
    case "pending-calls":
        // A call that nothing awaits.
        var runtime = new Runtime(new RuntimeOptions { CachePath = cache });
        _ = runtime.RunCacheDatabaseOperationAsync(CacheDatabaseOperation.Pack);
        _ = runtime.RunCacheDatabaseOperationAsync(CacheDatabaseOperation.Pack);
        break;
    case "logs-while-exiting":
        // Logs from the library's threads as the process exits.
        Logging.SetAsyncSeverityMask(LogSeverities.All);
        _ = Logging.Messages(LogSeverities.None);
        foreach (Runtime disposed in Enumerable.Range(0, 8).Select(_ => new Runtime(new RuntimeOptions { CachePath = cache })))
        {
            disposed.Dispose();
        }

        break;
    default:
        return 2;
}

return 0;
