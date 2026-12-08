using System.Runtime.CompilerServices;

namespace MapLibre.Native;

/// <summary>
/// An object that a call returned at once, which becomes ready later, such as a map whose first
/// style loads after it's made. Await it for the object once it's ready.
/// </summary>
/// <typeparam name="T">The object's type.</typeparam>
public sealed class Started<T>
    where T : class, IDisposable
{
    private readonly Lazy<Task<T>> ready;

    internal Started(T value, Task readiness)
    {
        Object = value;
        Ready = readiness;
        ready = new Lazy<Task<T>>(WaitAsync);
    }

    /// <summary>The object, which the caller owns from the start, ready or not.</summary>
    public T Object { get; }

    /// <summary>Completes once the object is ready, or fails with why it can't be.</summary>
    public Task Ready { get; }

    /// <summary>
    /// Awaits the object's readiness, for the object; one that can't become ready is disposed,
    /// and the await throws why.
    /// </summary>
    public TaskAwaiter<T> GetAwaiter() => ready.Value.GetAwaiter();

    private async Task<T> WaitAsync()
    {
        try
        {
            await Ready.ConfigureAwait(false);
            return Object;
        }
        catch
        {
            Object.Dispose();
            throw;
        }
    }
}
