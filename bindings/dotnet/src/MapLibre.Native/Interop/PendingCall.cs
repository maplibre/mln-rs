using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace MapLibre.Native.Interop;

/// <summary>Reads a completed call's value from its C result.</summary>
internal unsafe delegate T CompletionDecoder<T>(mln_completion_result* result);

/// <summary>
/// A call that the library completes later, whose <c>mln_completion</c> carries it as user
/// data.
/// </summary>
internal abstract unsafe class PendingCall : IUserData
{
    /// <summary>The <c>mln_completion</c>'s callback.</summary>
    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    internal static void Complete(void* userData, mln_completion_result* result)
    {
        if (Library.Exiting)
        {
            return;
        }

        try
        {
            UserData.Get<PendingCall>(userData).Completed(result);
        }
        catch (Exception exception)
        {
            Callbacks.Report(exception);
        }
    }

    /// <summary>Ends the call with its result.</summary>
    protected abstract void Completed(mln_completion_result* result);

    /// <summary>Lets go of the call's wait, which nothing awaits, as the library refused the call.</summary>
    internal abstract void Abandon();

    /// <inheritdoc/>
    public abstract void Released();
}

/// <summary>A pending call whose task gets a value of <typeparamref name="T"/>.</summary>
internal sealed unsafe class PendingCall<T> : PendingCall
{
    private readonly TaskCompletionSource<T> source = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly CompletionDecoder<T> decode;
    private readonly Action<bool>? completed;
    private readonly CancellationTokenRegistration cancellation;
    private int ended;

    /// <summary>
    /// A call whose value <paramref name="decode"/> reads, whose wait
    /// <paramref name="cancellationToken"/> ends, and that calls <paramref name="completed"/> with
    /// whether it succeeded, once it ends. A token that has ended already ends the wait at once,
    /// and the call goes ahead.
    /// </summary>
    internal PendingCall(CompletionDecoder<T> decode, CancellationToken cancellationToken, Action<bool>? completed = null)
    {
        this.decode = decode;
        this.completed = completed;
        if (cancellationToken.CanBeCanceled)
        {
            cancellation = cancellationToken.Register(
                static (state, token) => ((PendingCall<T>)state!).source.TrySetCanceled(token),
                this);
        }
    }

    /// <summary>The call's task.</summary>
    internal Task<T> Task => source.Task;

    /// <inheritdoc/>
    protected override void Completed(mln_completion_result* result)
    {
        if (result->status != 0)
        {
            Fail(Errors.Of(result->status, Text.Decode(result->diagnostic)));
            return;
        }

        T value;
        try
        {
            value = decode(result);
        }
        catch (Exception exception)
        {
            Fail(exception);
            return;
        }

        End(succeeded: true);
        source.TrySetResult(value);
    }

    /// <inheritdoc/>
    internal override void Abandon() => cancellation.Dispose();

    /// <inheritdoc/>
    public override void Released() =>
        Fail(new FailedException("The library dropped the call before it completed."));

    private void Fail(Exception exception)
    {
        End(succeeded: false);
        source.TrySetException(exception);
    }

    private void End(bool succeeded)
    {
        cancellation.Dispose();
        if (Interlocked.Exchange(ref ended, 1) == 0)
        {
            completed?.Invoke(succeeded);
        }
    }
}
