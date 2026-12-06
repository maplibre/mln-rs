using System.Text.Json.Nodes;

using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>Values cross as .NET's types, and a bad one throws an error that names it.</summary>
public sealed class ValueTests
{
    [Fact]
    public void Json_crosses_as_json_nodes()
    {
        using var expression = new StyleExpression(JsonNode.Parse("""["get", "values"]"""));
        JsonNode? feature = JsonNode.Parse(
            """{"type": "Feature", "geometry": null, "properties": {"values": [1, "Zürich", null, {"three": true}]}}""");
        JsonNode? values = expression.Evaluate(new StyleExpressionInputs { Feature = feature });
        Assert.True(JsonNode.DeepEquals(JsonNode.Parse("""[1, "Zürich", null, {"three": true}]"""), values));
    }

    [Fact]
    public void Options_and_inputs_reach_the_library()
    {
        var camera = new StyleExpressionCamera(2, 0, 0, 0, 36.87, new LatLng(10, 20), 0, 512, 512, 1, false);
        var number = new StyleExpressionType(StyleExpressionTypeKind.Number, StyleExpressionTypeKind.Value, 0);
        using var expression = new StyleExpression(
            JsonNode.Parse("""["+", ["zoom"], 1]"""),
            new StyleExpressionOptions { ExpectedType = number });
        JsonNode? result = expression.Evaluate(new StyleExpressionInputs
        {
            Zoom = 3,
            CanonicalTileId = new CanonicalTileId(1, 0, 1),
            AvailableImages = ["marker"],
            Camera = camera,
            GlobalState = new JsonObject(),
        });
        Assert.Equal(4.0, result!.GetValue<double>());
        Assert.Equal(new StyleExpressionInfo(IsFeatureConstant: true, IsZoomConstant: false), expression.GetInfo());
    }

    [Fact]
    public void An_unset_option_or_input_is_none()
    {
        var number = new StyleExpressionType(StyleExpressionTypeKind.Number, StyleExpressionTypeKind.Value, 0);
        Assert.Throws<InvalidArgumentException>(
            () => new StyleExpression(JsonValue.Create("text"), new StyleExpressionOptions { ExpectedType = number }));
        using var text = new StyleExpression(JsonValue.Create("text"), new StyleExpressionOptions());
        using var zoom = new StyleExpression(JsonNode.Parse("""["zoom"]"""));
        Assert.Throws<InvalidArgumentException>(() => zoom.Evaluate());
        using var image = new StyleExpression(JsonNode.Parse("""["image", "marker"]"""));
        Assert.Contains("\"available\":false", image.Evaluate()!.ToJsonString(), StringComparison.Ordinal);
        Assert.Contains(
            "\"available\":true",
            image.Evaluate(new StyleExpressionInputs { AvailableImages = ["pin", "marker"] })!.ToJsonString(),
            StringComparison.Ordinal);
    }

    [Fact]
    public void Returned_text_longer_than_the_first_buffer_arrives_whole()
    {
        string text = new('a', 10000);
        using var expression = new StyleExpression(JsonValue.Create(text));
        Assert.Equal(text, expression.Evaluate()!.GetValue<string>());
    }

    [Fact]
    public void Bad_values_throw_errors_that_name_them()
    {
        using var expression = new StyleExpression(JsonValue.Create(1));
        var pole = new StyleExpressionCamera(2, 0, 0, 0, 36.87, new LatLng(91, 0), 0, 512, 512, 1, false);
        (Action Call, string Message)[] cases =
        [
            (() => expression.Evaluate(new StyleExpressionInputs { Camera = pole }), "[-90, 90]"),
            (() => expression.Evaluate(new StyleExpressionInputs { AvailableImages = ["", "b"] }), "must not be empty"),
            (
                () => _ = new StyleExpression(
                    JsonValue.Create(1),
                    new StyleExpressionOptions
                    {
                        ExpectedType = new StyleExpressionType(StyleExpressionTypeKind.Array, (StyleExpressionTypeKind)99, 0),
                    }),
                "item_kind"
            ),
        ];
        foreach ((Action call, string message) in cases)
        {
            var thrown = Assert.Throws<InvalidArgumentException>(call);
            Assert.Contains(message, thrown.Message, StringComparison.Ordinal);
        }
    }

    [Fact]
    public void Records_compare_by_value()
    {
        var bounds = new LatLngBounds(new LatLng(-10, -10), new LatLng(10, 10));
        Assert.Equal(bounds, bounds with { });
        Assert.NotEqual(bounds, bounds with { Northeast = new LatLng(0, 0) });
        Assert.Equal(new CameraOptions { Zoom = 2 }, new CameraOptions { Zoom = 2 });
    }

    [Fact]
    public void Flags_have_a_bit_for_each_value_past_their_offset()
    {
        Assert.Equal(1U << 1, (uint)LogSeverities.Info);
        Assert.Equal(LogSeverities.Info | LogSeverities.Warning, LogSeverities.Default);
        Assert.Equal(1U, (uint)GpuExportKinds.IoSurface);
        Assert.Equal(8U, RenderTarget.TextureRingMaxDepth);
    }

    [Fact]
    public void A_union_is_a_record_of_its_variants()
    {
        RenderTarget target = new RenderTarget.Offscreen(new OffscreenTarget(new LogicalSize(256, 256)));
        Assert.Equal(new LogicalSize(256, 256), Assert.IsType<RenderTarget.Offscreen>(target).Value.LogicalSize);
        Assert.Equal(target, new RenderTarget.Offscreen(new OffscreenTarget(new LogicalSize(256, 256))));
    }

    [Fact]
    public async Task Inputs_and_events_cross_as_their_unions_variants()
    {
        var position = new ScreenPoint(10, 20);
        var down = new GestureInput.PointerDown(
            new GesturePointerDown(1, PointerKind.Mouse, position, GestureDragAction.Pan, GesturePointerFlags.None));
        var up = new GestureInput.PointerUp(new GesturePointer(1, position));
        await using var runtime = new Runtime();
        await using Map map = await runtime.CreateMapAsync(MapMode.Static, 256, 256);
        using GestureRecognizer recognizer = map.CreateGestureRecognizer(new GestureOptions
        {
            Axes = new GestureAxes { Zoom = new GestureAxisOptions { Notches = [new GestureNotch(1, 0, 7)] } },
        });
        GestureResult pressed = recognizer.HandleInput(down, 0);
        GestureResult lifted = recognizer.HandleInput(up, 10);
        Assert.True(pressed.Handled);
        Assert.Empty(pressed.Events);
        Assert.Equal([new GestureEvent.Tap(new GestureTap(1, position))], lifted.Events);
    }
}
