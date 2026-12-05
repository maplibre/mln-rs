using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json.Nodes;

namespace MapLibre.Native.Interop;

/// <summary>
/// The memory of one call: the C forms of its arguments, which live until the call returns, the
/// objects whose handles it passes, which stay reachable until then, and the user data that it
/// hands the library, which the scope frees unless the call succeeds.
/// </summary>
internal sealed unsafe class NativeScope : IDisposable
{
    private List<nint>? blocks;
    private List<object>? alive;
    private List<GCHandle>? pending;

    /// <summary>Zeroed memory of <paramref name="size"/> bytes, until the scope ends.</summary>
    internal void* Alloc(nuint size)
    {
        void* block = NativeMemory.AllocZeroed(size == 0 ? 1 : size);
        (blocks ??= []).Add((nint)block);
        return block;
    }

    /// <summary>A pointer to a copy of <paramref name="value"/>, until the scope ends.</summary>
    internal T* Pointer<T>(T value)
        where T : unmanaged
    {
        T* pointer = (T*)Alloc((nuint)sizeof(T));
        *pointer = value;
        return pointer;
    }

    /// <summary>The UTF-8 of <paramref name="text"/>; none is empty text.</summary>
    internal mln_buffer_view Utf8(string? text)
    {
        if (string.IsNullOrEmpty(text))
        {
            return default;
        }

        int length = Encoding.UTF8.GetByteCount(text);
        byte* bytes = (byte*)Alloc((nuint)length);
        Encoding.UTF8.GetBytes(text, new Span<byte>(bytes, length));
        return new mln_buffer_view { data = bytes, size = (nuint)length };
    }

    /// <summary>The JSON text of <paramref name="node"/>, where none is JSON's <c>null</c>.</summary>
    internal mln_buffer_view Json(JsonNode? node) => Utf8(node?.ToJsonString() ?? "null");

    /// <summary>The JSON text of <paramref name="node"/>, where none is empty text.</summary>
    internal mln_buffer_view OptionalJson(JsonNode? node) => node is null ? default : Utf8(node.ToJsonString());

    /// <summary>A copy of <paramref name="bytes"/>, and their count.</summary>
    internal byte* Bytes(ReadOnlyMemory<byte> bytes, out nuint count)
    {
        count = (nuint)bytes.Length;
        byte* data = (byte*)Alloc(count);
        bytes.Span.CopyTo(new Span<byte>(data, bytes.Length));
        return data;
    }

    /// <summary>The C items of <paramref name="items"/>, and their count; none is no items.</summary>
    internal TRaw* List<T, TRaw>(IReadOnlyList<T>? items, Func<NativeScope, T, TRaw> encode, out nuint count)
        where TRaw : unmanaged
    {
        count = (nuint)(items?.Count ?? 0);
        if (items is null || items.Count == 0)
        {
            return null;
        }

        TRaw* raw = (TRaw*)Alloc(count * (nuint)sizeof(TRaw));
        for (int index = 0; index < items.Count; index++)
        {
            raw[index] = encode(this, items[index]);
        }

        return raw;
    }

    /// <summary>
    /// Fills <paramref name="array"/>, a fixed list, with
    /// <paramref name="items"/>.
    /// </summary>
    /// <exception cref="ArgumentException">When there are more items than fit.</exception>
    internal void Fixed<T, TRaw>(IReadOnlyList<T> items, Span<TRaw> array, Func<NativeScope, T, TRaw> encode, out nuint count)
    {
        if (items.Count > array.Length)
        {
            throw new ArgumentException($"The list holds {items.Count} items, more than its {array.Length}.", nameof(items));
        }

        for (int index = 0; index < items.Count; index++)
        {
            array[index] = encode(this, items[index]);
        }

        count = (nuint)items.Count;
    }

    /// <summary>A pointer to the C value of <paramref name="value"/>, or null for none.</summary>
    internal TRaw* Optional<T, TRaw>(T? value, Func<NativeScope, T, TRaw> encode)
        where T : class
        where TRaw : unmanaged => value is null ? null : Pointer(encode(this, value));

    /// <summary>A pointer to the C value of <paramref name="value"/>, or null for none.</summary>
    internal TRaw* OptionalValue<T, TRaw>(T? value, Func<NativeScope, T, TRaw> encode)
        where T : struct
        where TRaw : unmanaged => value is { } present ? Pointer(encode(this, present)) : null;

    /// <summary>The handle of <paramref name="handle"/>'s object, which stays reachable until the scope ends; none is the null handle.</summary>
    internal ulong Object(ObjectHandle? handle)
    {
        if (handle is null)
        {
            return 0;
        }

        (alive ??= []).Add(handle);
        return handle.Value;
    }

    /// <summary>
    /// User data that stands for <paramref name="target"/> in the library, which releases it with
    /// <see cref="UserData.Release"/>, or the scope, unless <see cref="Commit"/> says that the
    /// call took it.
    /// </summary>
    internal void* UserData(object target)
    {
        _ = Library.Exiting;
        GCHandle handle = GCHandle.Alloc(target);
        (pending ??= []).Add(handle);
        return (void*)GCHandle.ToIntPtr(handle);
    }

    /// <summary>The wake that fires <paramref name="signal"/>; none is no wake.</summary>
    internal mln_wake Wake(Signal? signal)
    {
        if (signal is null)
        {
            return default;
        }

        return new mln_wake
        {
            callback = &Signal.Fire,
            user_data = UserData(signal),
            release_user_data = &Interop.UserData.Release,
        };
    }

    /// <summary>The completion that delivers <paramref name="call"/>'s result.</summary>
    internal mln_completion* Completion(PendingCall call) =>
        Pointer(new mln_completion
        {
            size = (uint)sizeof(mln_completion),
            callback = &PendingCall.Complete,
            user_data = UserData(call),
            release_user_data = &Interop.UserData.Release,
        });

    /// <summary>Says that the call succeeded, so the library has the user data that it was handed.</summary>
    internal void Commit() => pending = null;

    /// <inheritdoc/>
    public void Dispose()
    {
        if (pending is not null)
        {
            // The call failed, so nothing waits on what the user data stands for.
            foreach (GCHandle handle in pending)
            {
                (handle.Target as PendingCall)?.Abandon();
                handle.Free();
            }

            pending = null;
        }

        if (blocks is not null)
        {
            foreach (nint block in blocks)
            {
                NativeMemory.Free((void*)block);
            }

            blocks = null;
        }

        GC.KeepAlive(alive);
        alive = null;
    }
}

/// <summary>What the binding hands the library as user data, which learns when it's released.</summary>
internal interface IUserData
{
    /// <summary>Called once the library, or a call that failed, releases the user data.</summary>
    void Released();
}

/// <summary>The user data that carries a callback's target through the C API.</summary>
internal static unsafe class UserData
{
    /// <summary>The target of <paramref name="userData"/>.</summary>
    internal static T Get<T>(void* userData)
        where T : class => (T)GCHandle.FromIntPtr((nint)userData).Target!;

    /// <summary>The C API's <c>mln_user_data_release</c> of every user data of the binding's.</summary>
    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    internal static void Release(void* userData)
    {
        GCHandle handle = GCHandle.FromIntPtr((nint)userData);
        try
        {
            if (handle.Target is IUserData data)
            {
                data.Released();
            }
        }
        catch (Exception exception)
        {
            Callbacks.Report(exception);
        }
        finally
        {
            handle.Free();
        }
    }
}
