using System.Text.Json.Nodes;

using MapLibre.Native.Interop;

namespace MapLibre.Native.Tests;

/// <summary>A failed call throws the exception of its error's kind, with the library's message.</summary>
public sealed class ErrorTests
{
    public static TheoryData<ErrorKind, Type, Type> Kinds => new()
    {
        { ErrorKind.InvalidArgument, typeof(InvalidArgumentException), typeof(ArgumentException) },
        { ErrorKind.InvalidState, typeof(InvalidStateException), typeof(InvalidOperationException) },
        { ErrorKind.Unsupported, typeof(UnsupportedException), typeof(NotSupportedException) },
        { ErrorKind.Failed, typeof(FailedException), typeof(Exception) },
        { ErrorKind.Cancelled, typeof(CancelledException), typeof(OperationCanceledException) },
        { ErrorKind.Busy, typeof(BusyException), typeof(InvalidOperationException) },
        { ErrorKind.TargetLost, typeof(TargetLostException), typeof(Exception) },
        { ErrorKind.NotFound, typeof(NotFoundException), typeof(KeyNotFoundException) },
        { ErrorKind.AlreadyExists, typeof(AlreadyExistsException), typeof(ArgumentException) },
    };

    [Theory]
    [MemberData(nameof(Kinds))]
    public void Each_kind_has_an_exception_of_the_framework_exception_it_is(ErrorKind kind, Type exception, Type framework)
    {
        Exception thrown = Errors.Of(Errors.StatusOf(kind), "the library's message");
        Assert.IsType(exception, thrown);
        Assert.IsAssignableFrom(framework, thrown);
        Assert.Equal(kind, Assert.IsAssignableFrom<IMapLibreException>(thrown).Kind);
        Assert.Equal("the library's message", thrown.Message);
        Assert.Equal(kind, Errors.KindOf(Errors.StatusOf(kind)));
    }

    [Fact]
    public void Every_kind_is_in_the_table()
    {
        Assert.Equal(Enum.GetValues<ErrorKind>().Order(), Kinds.Select(row => row.Data.Item1).Order());
    }

    [Fact]
    public void A_status_without_a_message_has_its_kinds_meaning()
    {
        Assert.Contains("Another call", Errors.Of(Errors.StatusOf(ErrorKind.Busy), "").Message, StringComparison.Ordinal);
        Assert.Null(Assert.IsType<WrongThreadException>(Errors.Of(-3, "")).Kind);
        Assert.IsType<FailedException>(Errors.Of(-99, ""));
    }

    [Fact]
    public void A_refused_call_throws_its_kinds_exception_with_the_librarys_message()
    {
        var thrown = Assert.Throws<InvalidArgumentException>(
            () => new StyleExpression(JsonNode.Parse("""["no-such-operator"]""")));
        Assert.Contains("no-such-operator", thrown.Message, StringComparison.Ordinal);
    }
}
