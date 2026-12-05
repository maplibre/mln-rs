namespace MapLibre.Native;

/// <summary>
/// What becomes of the exceptions that the binding's callbacks throw on the library's threads,
/// where no caller could catch them: a synchronous callback that throws answers the library
/// with a failure, and <see cref="ExceptionThrown"/> reports the exception.
/// </summary>
public static class Callbacks
{
    /// <summary>
    /// Raised on the library's thread with each exception that a callback threw there, as a
    /// delegate of yours that a registration holds can.
    /// </summary>
    public static event EventHandler<CallbackExceptionEventArgs>? ExceptionThrown;

    /// <summary>Reports <paramref name="exception"/>, which a callback threw.</summary>
    internal static void Report(Exception exception)
    {
        try
        {
            ExceptionThrown?.Invoke(null, new CallbackExceptionEventArgs(exception));
        }
        catch (Exception)
        {
            // A handler's own exception has nowhere left to go.
        }
    }
}

/// <summary>An exception that a callback threw on the library's thread.</summary>
public sealed class CallbackExceptionEventArgs : EventArgs
{
    /// <summary>Holds <paramref name="exception"/>.</summary>
    public CallbackExceptionEventArgs(Exception exception) => Exception = exception;

    /// <summary>The exception that the callback threw.</summary>
    public Exception Exception { get; }
}
