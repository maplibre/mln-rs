using System.Text;
using System.Text.Json.Nodes;

namespace MapLibre.Native.Interop;

/// <summary>The text and JSON that the library lends, as .NET's own.</summary>
internal static unsafe class Text
{
    /// <summary>The text of <paramref name="view"/>.</summary>
    internal static string Decode(mln_buffer_view view) =>
        view.size == 0 ? string.Empty : Encoding.UTF8.GetString((byte*)view.data, checked((int)view.size));

    /// <summary>The text of <paramref name="view"/>, where empty text is none.</summary>
    internal static string? DecodeOptional(mln_buffer_view view) => view.size == 0 ? null : Decode(view);

    /// <summary>The JSON of <paramref name="view"/>, where empty text and <c>null</c> are none.</summary>
    internal static JsonNode? Json(mln_buffer_view view) => view.size == 0 ? null : JsonNode.Parse(Decode(view));

    /// <summary>The text of the first <paramref name="length"/> bytes of <paramref name="buffer"/>.</summary>
    internal static string Decode(byte[] buffer, nuint length) => Encoding.UTF8.GetString(buffer, 0, checked((int)length));
}

/// <summary>The lists that the library lends, as .NET's own.</summary>
internal static unsafe class Lists
{
    /// <summary>The items of a C array of <paramref name="count"/> items.</summary>
    internal static IReadOnlyList<T> Decode<TRaw, T>(TRaw* items, nuint count, Func<TRaw, T> decode)
        where TRaw : unmanaged => Decode(items, count, (nuint)sizeof(TRaw), decode);

    /// <summary>
    /// The items of a C array of <paramref name="count"/> items, each <paramref name="stride"/>
    /// bytes after the last, which a newer library's larger items make more than their size here.
    /// </summary>
    internal static IReadOnlyList<T> Decode<TRaw, T>(void* items, nuint count, nuint stride, Func<TRaw, T> decode)
        where TRaw : unmanaged
    {
        if (count == 0)
        {
            return [];
        }

        var list = new T[checked((int)count)];
        for (int index = 0; index < list.Length; index++)
        {
            list[index] = decode(Read<TRaw>((byte*)items + ((nuint)index * stride), stride));
        }

        return list;
    }

    /// <summary>
    /// A <typeparamref name="T"/> from the <paramref name="size"/> bytes at
    /// <paramref name="item"/>: an older library's smaller struct leaves the rest zero.
    /// </summary>
    internal static T Read<T>(void* item, nuint size)
        where T : unmanaged
    {
        if (size >= (nuint)sizeof(T))
        {
            return *(T*)item;
        }

        T value = default;
        Buffer.MemoryCopy(item, &value, sizeof(T), (long)size);
        return value;
    }

    /// <summary>A copy of <paramref name="count"/> bytes.</summary>
    internal static ReadOnlyMemory<byte> Bytes(byte* data, nuint count) =>
        count == 0 ? ReadOnlyMemory<byte>.Empty : new ReadOnlySpan<byte>(data, checked((int)count)).ToArray();

    /// <summary>The first <paramref name="count"/> items of a fixed list.</summary>
    /// <exception cref="FailedException">When the count is more than the list holds.</exception>
    internal static IReadOnlyList<T> Fixed<TRaw, T>(ReadOnlySpan<TRaw> array, nuint count, Func<TRaw, T> decode)
    {
        if (count > (nuint)array.Length)
        {
            throw new FailedException($"The library gave {count} items of a list of {array.Length}.");
        }

        var list = new T[(int)count];
        for (int index = 0; index < list.Length; index++)
        {
            list[index] = decode(array[index]);
        }

        return list;
    }
}

/// <summary>Diagnostics: the messages of failed calls.</summary>
internal static unsafe class Diagnostics
{
    /// <summary>Readies <paramref name="diagnostic"/> for a call.</summary>
    internal static void Prepare(mln_diagnostic* diagnostic)
    {
        diagnostic->size = (uint)sizeof(mln_diagnostic);
        diagnostic->message[0] = 0;
    }

    /// <summary>Throws the exception of <paramref name="status"/> unless it's success.</summary>
    internal static void Check(int status, mln_diagnostic* diagnostic)
    {
        if (status != 0)
        {
            throw Errors.Of(status, Message(diagnostic));
        }
    }

    /// <summary>The message that <paramref name="diagnostic"/> holds.</summary>
    internal static string Message(mln_diagnostic* diagnostic)
    {
        ReadOnlySpan<byte> message = diagnostic->message;
        int end = message.IndexOf((byte)0);
        return Encoding.UTF8.GetString(end < 0 ? message : message[..end]);
    }
}
