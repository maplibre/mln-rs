using System.Diagnostics;

using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>A process exits with the library's objects and callbacks live.</summary>
public sealed class ExitTests
{
    [Theory]
    [InlineData("live-objects")]
    [InlineData("waiting-consumer")]
    [InlineData("pending-calls")]
    [InlineData("logs-while-exiting")]
    public async Task The_process_exits_with_the_library_live(string live)
    {
        using var directory = new TemporaryDirectory();
        var start = new ProcessStartInfo(Dotnet, [Path.Combine(AppContext.BaseDirectory, "MapLibre.Native.ExitProbe.dll"), live, directory.CorruptCache()])
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        using Process probe = Process.Start(start)!;
        Task<string> output = probe.StandardOutput.ReadToEndAsync(Token);
        Task<string> error = probe.StandardError.ReadToEndAsync(Token);
        await probe.WaitForExitAsync(Token).Within();
        string stderr = await error;
        Assert.True(probe.ExitCode == 0, $"{live} exited with {probe.ExitCode}: {stderr}");
        Assert.DoesNotContain("Unhandled exception", stderr, StringComparison.Ordinal);
        _ = await output;
    }

    /// <summary>The <c>dotnet</c> host that runs the tests, which runs the probe.</summary>
    private static string Dotnet =>
        Environment.GetEnvironmentVariable("DOTNET_HOST_PATH") is { Length: > 0 } host ? host : "dotnet";
}
