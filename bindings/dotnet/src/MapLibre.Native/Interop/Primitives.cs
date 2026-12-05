// C's own primitives, which the binding model doesn't describe: base.h's
// buffer view and diagnostic, completion.h's completion, and wake.h's wake.
// Their names are C's, as the generated C structs' are.

using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

[assembly: DisableRuntimeMarshalling]

namespace MapLibre.Native.Interop;

/// <summary>The C library that the binding calls.</summary>
internal static partial class Library
{
    /// <summary>The library's name, which the runtime resolves beside the app.</summary>
    internal const string Name = "maplibre_native_c";

    private static int exiting;

    static Library() => AppDomain.CurrentDomain.ProcessExit += static (_, _) => Volatile.Write(ref exiting, 1);

    /// <summary>
    /// Whether the process is exiting, after which callbacks return at once: the library's threads
    /// keep running while .NET shuts down, and must not wait on it.
    /// </summary>
    internal static bool Exiting => Volatile.Read(ref exiting) != 0;
}

/// <summary>Bytes that the library or the binding lends for a call.</summary>
internal unsafe struct mln_buffer_view
{
    internal void* data;
    internal nuint size;
}

/// <summary>The message of a failed call.</summary>
internal struct mln_diagnostic
{
    internal uint size;
    internal DiagnosticMessage message;
}

/// <summary>A diagnostic's NUL-terminated message.</summary>
[InlineArray(4096)]
internal struct DiagnosticMessage
{
    private byte element;
}

/// <summary>What a completed call ends with.</summary>
internal unsafe struct mln_completion_result
{
    internal uint size;
    internal int status;
    internal uint value_size;
    internal mln_buffer_view diagnostic;
    internal void* value;
    internal nuint value_count;
}

/// <summary>Where the library delivers a call's result.</summary>
internal unsafe struct mln_completion
{
    internal uint size;
    internal delegate* unmanaged[Cdecl]<void*, mln_completion_result*, void> callback;
    internal void* user_data;
    internal delegate* unmanaged[Cdecl]<void*, void> release_user_data;
    internal ulong queue;
}

/// <summary>A callback that the library calls to say that there's work.</summary>
internal unsafe struct mln_wake
{
    internal delegate* unmanaged[Cdecl]<void*, void> callback;
    internal void* user_data;
    internal delegate* unmanaged[Cdecl]<void*, void> release_user_data;
    internal ulong queue;
}

/// <summary>C's own functions, and binding_support.h's.</summary>
internal static unsafe partial class NativeMethods
{
    [LibraryImport(Library.Name)]
    internal static partial uint mln_c_version();

    [LibraryImport(Library.Name)]
    internal static partial void* mln_binding_owner_token_create(ulong handle);

    [LibraryImport(Library.Name)]
    internal static partial void mln_binding_owner_token_destroy(void* token);

    [LibraryImport(Library.Name)]
    internal static partial void mln_binding_owner_finalize(void* token);
}
