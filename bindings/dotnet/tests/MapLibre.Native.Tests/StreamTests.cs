using System.Runtime.CompilerServices;
using System.Threading.Channels;

using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>A callback that the library calls from its threads is a stream of its calls.</summary>
public sealed class StreamTests : LoggingTests
{
    [Fact]
    public async Task Calls_arrive_in_order_as_items()
    {
        using var directory = new TemporaryDirectory();
        EventStream<LogMessage> messages = Logging.Messages(LogSeverities.None);
        await OpenCacheAsync(directory.CorruptCache());
        Logging.ClearCallback();
        List<LogMessage> database = [.. (await ReadAllAsync(messages)).Where(message => message.Event == LogEvent.Database)];
        Assert.Equal([LogSeverity.Error, LogSeverity.Warning], database.Select(message => message.Severity));
        Assert.Contains("file is not a database", database[0].Message, StringComparison.Ordinal);
        // A database error's code is SQLite's: SQLITE_NOTADB.
        Assert.Equal(26, database[0].Code);
    }

    [Fact]
    public async Task A_waiting_consumer_wakes_for_the_next_item()
    {
        using var directory = new TemporaryDirectory();
        await using EventStream<LogMessage> messages = Logging.Messages(LogSeverities.None);
        ValueTask<LogMessage> waiting = messages.Reader.ReadAsync(Token);
        Assert.False(waiting.IsCompleted);
        await OpenCacheAsync(directory.CorruptCache());
        Assert.IsType<LogMessage>(await waiting.Within());
    }

    [Fact]
    public async Task Ending_the_callback_ends_the_stream()
    {
        Action[] ends = [() => Logging.Messages(LogSeverities.None), Logging.ClearCallback];
        foreach (Action end in ends)
        {
            EventStream<LogMessage> messages = Logging.Messages(LogSeverities.None);
            ValueTask<bool> waiting = messages.Reader.WaitToReadAsync(Token);
            end();
            Assert.False(await waiting.Within());
            Assert.Empty(await ReadAllAsync(messages));
        }
    }

    [Fact]
    public async Task Disposing_a_stream_ends_it_and_lets_the_library_let_go_of_it()
    {
        (WeakReference stream, Task<bool> waiting) = Abandon();
        Assert.False(await waiting.Within());
        GC.Collect();
        GC.WaitForPendingFinalizers();
        Assert.False(stream.IsAlive);
    }

    [Fact]
    public async Task Disposing_a_replaced_stream_keeps_its_replacement()
    {
        using var directory = new TemporaryDirectory();
        EventStream<LogMessage> first = Logging.Messages(LogSeverities.None);
        await using EventStream<LogMessage> second = Logging.Messages(LogSeverities.None);
        await first.DisposeAsync();
        await OpenCacheAsync(directory.CorruptCache());
        Assert.IsType<LogMessage>(await second.Reader.ReadAsync(Token).Within());
    }

    [Fact]
    public async Task A_cancelled_read_loses_no_item()
    {
        using var directory = new TemporaryDirectory();
        EventStream<LogMessage> messages = Logging.Messages(LogSeverities.None);
        using (var cancellation = CancellationTokenSource.CreateLinkedTokenSource(Token))
        {
            ValueTask<LogMessage> waiting = messages.Reader.ReadAsync(cancellation.Token);
            await cancellation.CancelAsync();
            await Assert.ThrowsAnyAsync<OperationCanceledException>(waiting.AsTask);
        }

        await OpenCacheAsync(directory.CorruptCache());
        Logging.ClearCallback();
        Assert.Equal(
            [LogSeverity.Error, LogSeverity.Warning],
            (await ReadAllAsync(messages)).Where(message => message.Event == LogEvent.Database).Select(message => message.Severity));
    }

    [Fact]
    public async Task A_full_stream_drops_items_as_its_policy_says()
    {
        (StreamOverflow Overflow, int[] Kept, int[] Dropped)[] cases =
        [
            (StreamOverflow.DropOldest, [3, 4], [1, 2]),
            (StreamOverflow.DropNewest, [1, 2], [3, 4]),
        ];
        foreach ((StreamOverflow overflow, int[] kept, int[] dropped) in cases)
        {
            List<int> discarded = [];
            var stream = new EventStream<int>(2, overflow, discarded.Add);
            foreach (int item in new[] { 1, 2, 3, 4 })
            {
                stream.Input.Write(item);
            }

            Assert.Equal(dropped.Length, stream.Dropped);
            List<int> read = [await stream.Reader.ReadAsync(Token), await stream.Reader.ReadAsync(Token)];
            Assert.Equal(kept, read);
            await stream.DisposeAsync();
            Assert.Equal(dropped, discarded);
        }
    }

    [Fact]
    public async Task A_full_stream_that_cant_drop_items_ends_with_an_error()
    {
        List<int> discarded = [];
        await using var stream = new EventStream<int>(2, StreamOverflow.Fail, discarded.Add);
        foreach (int item in new[] { 1, 2, 3, 4 })
        {
            stream.Input.Write(item);
        }

        List<int> read = [];
        await Assert.ThrowsAsync<StreamOverflowException>(() => ReadAllAsync(stream, read));
        Assert.Equal([1, 2], read);
        await Assert.ThrowsAsync<StreamOverflowException>(() => stream.Reader.Completion);
        Assert.Equal(1, stream.Dropped);
        Assert.Equal([3, 4], discarded);
    }

    [Fact]
    public async Task A_failed_registration_ends_the_stream_with_its_error()
    {
        (Task Registration, Type? Error)[] cases =
        [
            (Task.CompletedTask, null),
            (Task.FromException(new FailedException("no handler")), typeof(FailedException)),
        ];
        foreach ((Task registration, Type? error) in cases)
        {
            await using var stream = new EventStream<string>(4, StreamOverflow.Fail, null);
            stream.Input.Write("first");
            stream.Watch(registration);
            if (error is null)
            {
                Assert.Equal("first", await stream.Reader.ReadAsync(Token));
                Assert.False(stream.Reader.Completion.IsCompleted);
            }
            else
            {
                List<string> read = [];
                await Assert.ThrowsAsync(error, () => ReadAllAsync(stream, read));
                Assert.Equal(["first"], read);
            }
        }
    }

    [Fact]
    public async Task Disposing_a_stream_gives_back_the_items_that_wait()
    {
        List<int> discarded = [];
        var stream = new EventStream<int>(4, StreamOverflow.Fail, discarded.Add);
        stream.Input.Write(1);
        stream.Input.Write(2);
        await stream.DisposeAsync();
        stream.Input.Write(3);
        Assert.Equal([1, 2, 3], discarded);
        Assert.Equal(0, stream.Dropped);
        await Assert.ThrowsAsync<ChannelClosedException>(() => stream.Reader.ReadAsync(Token).AsTask());
    }

    /// <summary>A stream that waits for an item as it's disposed, and nothing holds once this returns.</summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static (WeakReference Stream, Task<bool> Waiting) Abandon()
    {
        EventStream<LogMessage> messages = Logging.Messages(LogSeverities.None);
        Task<bool> waiting = messages.Reader.WaitToReadAsync(Token).AsTask();
        messages.Dispose();
        return (new WeakReference(messages), waiting);
    }

    /// <summary>Reads the items of <paramref name="stream"/> until it ends, into <paramref name="items"/>.</summary>
    private static async Task<List<T>> ReadAllAsync<T>(EventStream<T> stream, List<T>? items = null)
    {
        items ??= [];
        await foreach (T item in stream.WithCancellation(Token))
        {
            items.Add(item);
        }

        return items;
    }
}
