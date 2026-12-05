using System.Threading.Channels;

using MapLibre.Native.Interop;

namespace MapLibre.Native;

/// <summary>
/// The calls of a callback that the library makes from its threads, as a stream of items for
/// a thread of yours. The stream holds up to its capacity of items that wait for its consumer,
/// and its overflow policy decides what becomes of more: the oldest or the newest are dropped,
/// which <see cref="Dropped"/> counts, or the stream ends with a
/// <see cref="StreamOverflowException"/> once the consumer has read those that wait.
/// </summary>
/// <remarks>
/// The stream ends once the library stops calling, as when a later registration takes the
/// callback's place or its object is torn down, and once it's disposed, which revokes the
/// registration. A dropped item, and one that waits when the stream is disposed, gives back any
/// object that it holds.
/// </remarks>
/// <typeparam name="T">The type of the items.</typeparam>
public sealed class EventStream<T> : IAsyncEnumerable<T>, IAsyncDisposable, IDisposable
{
    private readonly Channel<T> channel;
    private readonly bool failOnOverflow;
    private readonly Action<T>? discard;
    private Action? revoke;
    private Registrations.Registration registration;
    private long dropped;
    private int released;
    private int disposed;

    internal EventStream(int capacity, StreamOverflow overflow, Action<T>? discard)
    {
        Input = new Sink(this);
        this.discard = discard;
        failOnOverflow = overflow == StreamOverflow.Fail;
        var options = new BoundedChannelOptions(capacity)
        {
            SingleWriter = false,
            FullMode = overflow switch
            {
                StreamOverflow.DropOldest => BoundedChannelFullMode.DropOldest,
                StreamOverflow.DropNewest => BoundedChannelFullMode.DropWrite,
                _ => BoundedChannelFullMode.Wait,
            },
        };
        channel = Channel.CreateBounded<T>(options, Drop);
    }

    /// <summary>The user data that carries the stream through the library.</summary>
    internal Sink Input { get; }

    /// <summary>How many items the stream has dropped, as its overflow policy has it.</summary>
    public long Dropped => Interlocked.Read(ref dropped);

    /// <summary>The items, for a consumer that reads them as a channel's.</summary>
    public ChannelReader<T> Reader => channel.Reader;

    /// <inheritdoc/>
    public IAsyncEnumerator<T> GetAsyncEnumerator(CancellationToken cancellationToken = default) =>
        channel.Reader.ReadAllAsync(cancellationToken).GetAsyncEnumerator(cancellationToken);

    /// <summary>Ends the stream, and revokes its registration unless the library has ended it.</summary>
    public void Dispose()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0)
        {
            return;
        }

        if (Interlocked.Exchange(ref revoke, null) is { } action)
        {
            Registrations.Revoke(registration, () =>
            {
                // The library dropped the callback already, as when it released the callback's
                // object.
                if (Volatile.Read(ref released) == 0)
                {
                    action();
                }
            });
        }

        channel.Writer.TryComplete();
        while (channel.Reader.TryRead(out T? item))
        {
            discard?.Invoke(item);
        }
    }

    /// <inheritdoc/>
    public ValueTask DisposeAsync()
    {
        Dispose();
        return ValueTask.CompletedTask;
    }

    /// <summary>
    /// Starts the stream, whose <paramref name="registered"/> callback <paramref name="revocation"/>
    /// revokes, or that lasts as long as its object without one.
    /// </summary>
    internal void Start(Registrations.Registration registered, Action? revocation)
    {
        registration = registered;
        Volatile.Write(ref revoke, revocation);
        if (Volatile.Read(ref disposed) != 0 || Volatile.Read(ref released) != 0)
        {
            Interlocked.Exchange(ref revoke, null);
        }
    }

    /// <summary>Adds an item from the library's thread.</summary>
    internal void Write(T item)
    {
        if (channel.Writer.TryWrite(item))
        {
            return;
        }

        // A full stream that fails, which drops this item and ends, or one that has ended.
        discard?.Invoke(item);
        if (failOnOverflow && Volatile.Read(ref disposed) == 0 && channel.Writer.TryComplete(new StreamOverflowException(channel.Reader.Count)))
        {
            Interlocked.Increment(ref dropped);
        }
    }

    /// <summary>Ends the stream with the error of <paramref name="registration"/>, the call that registered it, if it fails.</summary>
    internal void Watch(Task registration) =>
        registration.ContinueWith(
            static (task, state) => ((EventStream<T>)state!).channel.Writer.TryComplete(task.Exception?.InnerException),
            this,
            CancellationToken.None,
            TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);

    /// <summary>Ends the stream once the library has released its callback.</summary>
    private void Released()
    {
        Volatile.Write(ref released, 1);
        channel.Writer.TryComplete();
    }

    private void Drop(T item)
    {
        Interlocked.Increment(ref dropped);
        discard?.Invoke(item);
    }

    /// <summary>What a callback's user data stands for: the stream that its calls feed.</summary>
    internal sealed class Sink(EventStream<T> stream) : IUserData
    {
        /// <summary>Adds an item from the library's thread.</summary>
        internal void Write(T item) => stream.Write(item);

        /// <inheritdoc/>
        public void Released() => stream.Released();
    }
}

/// <summary>
/// The registrations of the streams' callbacks, which the calls that register them and the
/// revocations go through one at a time.
/// </summary>
/// <remarks>
/// The library applies a runtime's commands in the order they are sent, and drops a replaced
/// callback later, on its own thread. A stream that its consumer disposes revokes its
/// registration only while it is still the latest of its revocation's key, so that it never
/// revokes the registration that replaced it.
/// </remarks>
internal static class Registrations
{
    /// <summary>The lock of the calls that register a revocable stream's callback.</summary>
    internal static readonly Lock Gate = new();

    private static readonly Dictionary<(string Revoke, ulong Receiver), long> Latest = [];
    private static long serial;

    /// <summary>
    /// Notes the callback that a call holding <see cref="Gate"/> registered as the latest of
    /// the revocation <paramref name="revoke"/> of <paramref name="receiver"/>, or of no object.
    /// </summary>
    internal static Registration Note(string revoke, ulong receiver = 0)
    {
        var key = (revoke, receiver);
        Latest[key] = ++serial;
        return new Registration(key, serial);
    }

    /// <summary>Runs <paramref name="revoke"/> when <paramref name="registration"/> is still the latest of its key.</summary>
    internal static void Revoke(Registration registration, Action revoke)
    {
        lock (Gate)
        {
            if (!Latest.TryGetValue(registration.Key, out long latest) || latest != registration.Serial)
            {
                return;
            }

            Latest.Remove(registration.Key);
            revoke();
        }
    }

    /// <summary>One stream's registration under its revocation's key.</summary>
    internal readonly record struct Registration((string Revoke, ulong Receiver) Key, long Serial);
}

/// <summary>What a stream does with an item that comes while it's full.</summary>
internal enum StreamOverflow
{
    /// <summary>Drops the oldest item that waits.</summary>
    DropOldest,

    /// <summary>Drops the new item.</summary>
    DropNewest,

    /// <summary>Ends the stream with an error once its consumer has the items that wait.</summary>
    Fail,
}

/// <summary>
/// The error that ends a stream that couldn't keep an item, whose consumer would make no sense
/// of the items after one it missed.
/// </summary>
public sealed class StreamOverflowException : FailedException
{
    /// <summary>The exception of a stream that was full with <paramref name="capacity"/> items.</summary>
    public StreamOverflowException(int capacity)
        : base($"The stream's consumer fell {capacity} items behind, so the stream dropped one and ended.")
    {
    }

    /// <inheritdoc/>
    public override ErrorKind Kind => ErrorKind.StreamOverflow;
}
