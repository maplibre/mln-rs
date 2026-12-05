using MapLibre.Native.Interop;

using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>A wake fires a signal, which a thread of the host's waits for.</summary>
public sealed class SignalTests
{
    [Fact]
    public async Task A_signal_takes_the_wakes_before_and_during_a_wait_as_one()
    {
        using var signal = new Signal();
        using var scope = new NativeScope();
        mln_wake wake = scope.Wake(signal);
        for (int fire = 0; fire < 3; fire++)
        {
            Fire(wake);
        }

        Assert.True(await signal.WaitAsync(Token).Within());
        Assert.False(signal.TryTake());
        ValueTask<bool> waiting = signal.WaitAsync(Token);
        Assert.False(waiting.IsCompleted);
        Fire(wake);
        Assert.True(await waiting.Within());
    }

    [Fact]
    public async Task A_disposed_signal_ends_its_waits_and_drops_later_wakes()
    {
        var signal = new Signal();
        using var scope = new NativeScope();
        mln_wake wake = scope.Wake(signal);
        ValueTask<bool> waiting = signal.WaitAsync(Token);
        signal.Dispose();
        Fire(wake);
        Assert.False(await waiting.Within());
        Assert.False(signal.TryTake());
    }

    [Fact]
    public void No_signal_is_no_wake()
    {
        using var scope = new NativeScope();
        Assert.True(IsNone(scope.Wake(null)));
    }

    /// <summary>Fires <paramref name="wake"/>, as the library does.</summary>
    private static unsafe void Fire(mln_wake wake) => wake.callback(wake.user_data);

    private static unsafe bool IsNone(mln_wake wake) => wake.callback == null;
}
