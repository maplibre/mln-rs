using System.Collections.Concurrent;
using System.Runtime.InteropServices;

namespace MapLibre.Native.Interop;

/// <summary>
/// An object's C handle. A handle that the binding owns holds a finalizer token of
/// binding_support.h's, so that an object that its owner never disposes is disposed once the
/// garbage collector finds it, on the finalizer's thread, as the token's
/// <c>mln_binding_owner_finalize</c> allows. A lent handle, which the library or another
/// object owns, holds none.
/// </summary>
/// <remarks>
/// The binding doesn't check a handle before a call: the library rejects one that it has
/// released. A call keeps the handle reachable until it returns (<see cref="NativeScope"/>), so
/// that its finalizer can't run during the call.
/// </remarks>
internal sealed unsafe class ObjectHandle : SafeHandle
{
    private int retired;

    private ObjectHandle(ulong value, void* token)
        : base(0, ownsHandle: token != null)
    {
        Value = value;
        SetHandle((nint)token);
    }

    /// <summary>The C handle, which outlives the binding's ownership of it.</summary>
    internal ulong Value { get; }

    /// <summary>Whether the binding owns the handle, until a release or a retire.</summary>
    internal bool Owned => !IsInvalid && Volatile.Read(ref retired) == 0;

    /// <inheritdoc/>
    public override bool IsInvalid => handle == 0;

    /// <summary>A handle that the binding owns, from a call that gave it.</summary>
    /// <exception cref="FailedException">When the token can't be made, which disposes the object.</exception>
    internal static ObjectHandle Own(ulong value)
    {
        void* token = NativeMethods.mln_binding_owner_token_create(value);
        if (token == null)
        {
            throw new FailedException("The library couldn't track the object, and disposed of it.");
        }

        return new ObjectHandle(value, token);
    }

    /// <summary>A handle that something else owns.</summary>
    internal static ObjectHandle Lend(ulong value) => new(value, null);

    /// <summary>
    /// Ends the binding's ownership without disposing the object, as a release, a call that
    /// consumes it or a method that retires it took it: true the first time for an owned handle.
    /// </summary>
    internal bool Retire()
    {
        if (IsInvalid || Interlocked.Exchange(ref retired, 1) != 0)
        {
            return false;
        }

        Dispose();
        return true;
    }

    /// <summary>Releases a single-phase object with its C release, once.</summary>
    internal void ReleaseWith(delegate*<ulong, void> release)
    {
        if (Retire())
        {
            release(Value);
        }
    }

    /// <summary>
    /// Disposes a two-phase object with its C dispose, or, where that fails, as the finalizer
    /// would, which any thread may.
    /// </summary>
    internal void DisposeWith(delegate*<ulong, mln_diagnostic*, int> dispose)
    {
        if (!Owned)
        {
            return;
        }

        if (dispose(Value, null) == 0)
        {
            Retire();
        }
        else
        {
            Dispose();
        }
    }

    /// <inheritdoc/>
    protected override bool ReleaseHandle()
    {
        Objects.Forget(Value);
        if (Volatile.Read(ref retired) != 0)
        {
            NativeMethods.mln_binding_owner_token_destroy((void*)handle);
        }
        else
        {
            NativeMethods.mln_binding_owner_finalize((void*)handle);
        }

        return true;
    }
}

/// <summary>
/// The objects that the binding owns, by their handles, so that a handle that the library
/// lends back, in a callback or a record, is the object that its owner holds.
/// </summary>
internal static class Objects
{
    private static readonly ConcurrentDictionary<ulong, WeakReference<object>> Owned = new();

    /// <summary>Remembers <paramref name="target"/> as the object of its owned handle.</summary>
    internal static void Register(ObjectHandle handle, object target)
    {
        if (handle.Owned)
        {
            Owned[handle.Value] = new WeakReference<object>(target);
        }
    }

    /// <summary>Forgets the object of <paramref name="value"/>, once its handle ends.</summary>
    internal static void Forget(ulong value) => Owned.TryRemove(value, out _);

    /// <summary>
    /// The object that the binding owns for lent handle <paramref name="value"/>, or else a
    /// wrapper that doesn't own it.
    /// </summary>
    internal static T Lent<T>(ulong value, Func<ObjectHandle, T> wrap)
        where T : class
    {
        if (Owned.TryGetValue(value, out WeakReference<object>? reference) && reference.TryGetTarget(out object? target) && target is T owned)
        {
            return owned;
        }

        return wrap(ObjectHandle.Lend(value));
    }

    /// <summary>The object of lent handle <paramref name="value"/>, or none for the null handle.</summary>
    internal static T? OptionalLent<T>(ulong value, Func<ObjectHandle, T> wrap)
        where T : class => value == 0 ? null : Lent(value, wrap);

    /// <summary>An object of the caller's own, of handle <paramref name="value"/> that a call gave.</summary>
    internal static T Own<T>(ulong value, Func<ObjectHandle, T> wrap)
        where T : class => wrap(ObjectHandle.Own(value));

    /// <summary>An object of the caller's own, or none for the null handle.</summary>
    internal static T? OptionalOwn<T>(ulong value, Func<ObjectHandle, T> wrap)
        where T : class => value == 0 ? null : Own(value, wrap);
}
