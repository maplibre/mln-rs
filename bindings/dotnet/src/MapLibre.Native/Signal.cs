using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Threading.Channels;

using MapLibre.Native.Interop;

namespace MapLibre.Native;

/// <summary>
/// A wake, which the library fires from its threads to say that there's work for yours, such as
/// a render session's driver work: wait for it with <see cref="WaitAsync"/>, then do the work. The
/// fires between two waits are one.
/// </summary>
public sealed class Signal : IDisposable
{
    private readonly Channel<bool> fires = Channel.CreateBounded<bool>(
        new BoundedChannelOptions(1) { FullMode = BoundedChannelFullMode.DropWrite });

    /// <summary>Creates a signal that hasn't fired, to give a call that wakes it.</summary>
    public Signal()
    {
    }

    /// <summary>
    /// Waits for the signal to fire, and takes the fire: true once it has, false once the signal
    /// is disposed.
    /// </summary>
    /// <exception cref="OperationCanceledException">When <paramref name="cancellationToken"/> ends the wait.</exception>
    public async ValueTask<bool> WaitAsync(CancellationToken cancellationToken = default)
    {
        while (await fires.Reader.WaitToReadAsync(cancellationToken).ConfigureAwait(false))
        {
            if (fires.Reader.TryRead(out _))
            {
                return true;
            }
        }

        return false;
    }

    /// <summary>Takes a fire that waits, if one does, without waiting.</summary>
    public bool TryTake() => fires.Reader.TryRead(out _);

    /// <summary>Ends the signal: a wait returns false, and the library's later fires go nowhere.</summary>
    public void Dispose() => fires.Writer.TryComplete();

    /// <summary>The wake's C callback.</summary>
    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    internal static unsafe void Fire(void* userData)
    {
        if (Library.Exiting)
        {
            return;
        }

        UserData.Get<Signal>(userData).fires.Writer.TryWrite(true);
    }
}
