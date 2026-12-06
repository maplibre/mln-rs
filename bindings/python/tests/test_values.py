"""Values cross as Python's types, and a bad one raises an error that names it."""

import dataclasses
import typing
from collections.abc import Callable

import mln
import pytest
from mln import errors, log, maps, render_target, style, style_expression

StyleExpression = style_expression.StyleExpression
Kind = style_expression.StyleExpressionTypeKind


def test_json_crosses_as_python_values() -> None:
    expression = StyleExpression(["get", "values"])
    feature = {
        "type": "Feature",
        "geometry": None,
        "properties": {"values": [1, "two", None, {"three": True}]},
    }
    assert expression.evaluate(feature=feature) == [1, "two", None, {"three": True}]


def test_options_and_inputs_are_keyword_arguments() -> None:
    camera = style_expression.StyleExpressionCamera(
        zoom=2.0,
        bearing=0.0,
        pitch=0.0,
        roll=0.0,
        field_of_view=36.87,
        center=maps.LatLng(latitude=10.0, longitude=20.0),
        center_altitude=0.0,
        viewport_width=512.0,
        viewport_height=512.0,
        meters_per_pixel=1.0,
        is_globe=False,
    )
    expected = style_expression.StyleExpressionType(Kind.NUMBER, Kind.VALUE, 0)
    expression = StyleExpression(["+", ["zoom"], 1], expected_type=expected)
    result = expression.evaluate(
        zoom=3,
        canonical_tile_id=style.CanonicalTileId(z=1, x=0, y=1),
        available_images=["marker"],
        camera=camera,
        global_state={},
    )
    assert result == 4.0


def test_records_are_frozen_dataclasses() -> None:
    info = StyleExpression(["zoom"]).get_info()
    assert info == style_expression.StyleExpressionInfo(
        is_feature_constant=True, is_zoom_constant=False
    )
    with pytest.raises(dataclasses.FrozenInstanceError):
        info.is_zoom_constant = True  # type: ignore[misc]


def test_bad_values_raise_errors_that_name_them() -> None:
    expression = StyleExpression(1)
    center = maps.LatLng(latitude=91.0, longitude=0.0)
    camera = style_expression.StyleExpressionCamera(
        2, 0, 0, 0, 36.87, center, 0, 512, 512, 1, False
    )
    bad_type = style_expression.StyleExpressionType(Kind.ARRAY, 99, 0)  # type: ignore[arg-type]
    cases: list[tuple[Callable[[], object], type[Exception], str]] = [
        (lambda: expression.evaluate(zoom="3"), TypeError, "zoom"),  # type: ignore[arg-type]
        (
            lambda: expression.evaluate(camera=center),  # type: ignore[arg-type]
            TypeError,
            "camera must be StyleExpressionCamera",
        ),
        (
            lambda: expression.evaluate(camera=camera),
            errors.InvalidArgumentError,
            r"within \[-90, 90\]",
        ),
        (
            lambda: expression.evaluate(available_images="marker"),
            TypeError,
            "available_images",
        ),
        (
            lambda: expression.evaluate(available_images=["", "b"]),
            errors.InvalidArgumentError,
            "must not be empty",
        ),
        (
            lambda: expression.evaluate(global_state=float("nan")),
            errors.InvalidArgumentError,
            "global_state",
        ),
        (
            lambda: StyleExpression(1, expected_type=bad_type),
            errors.InvalidArgumentError,
            "expected_type.item_kind",
        ),
        (lambda: StyleExpression(["nope"]), errors.InvalidArgumentError, "nope"),
    ]
    for call, error, message in cases:
        with pytest.raises(error, match=message):
            call()


def test_each_error_kind_is_an_exception_class() -> None:
    kinds = [
        errors.InvalidArgumentError,
        errors.StateError,
        errors.UnsupportedError,
        errors.FailedError,
        errors.OperationCancelledError,
        errors.BusyError,
        errors.TargetLostError,
        errors.NotFoundError,
        errors.AlreadyExistsError,
    ]
    for kind in kinds:
        assert issubclass(kind, errors.Error)
        assert kind.__doc__
    builtins = [
        (errors.InvalidArgumentError, ValueError),
        (errors.AlreadyExistsError, ValueError),
        (errors.StateError, RuntimeError),
        (errors.BusyError, RuntimeError),
        (errors.NotFoundError, LookupError),
    ]
    for kind, builtin in builtins:
        assert issubclass(kind, builtin), kind
    for kind in [errors.FailedError, errors.OperationCancelledError]:
        assert not issubclass(kind, (ValueError, RuntimeError, LookupError)), kind


def test_flags_have_a_bit_for_each_value_past_their_offset() -> None:
    assert log.LogSeverities.INFO == 1 << 1
    assert (
        log.LogSeverities.DEFAULT == log.LogSeverities.INFO | log.LogSeverities.WARNING
    )
    assert int(render_target.GpuExportKinds.IO_SURFACE) == 1
    assert "NONE" not in render_target.GpuExportKinds.__members__


def test_a_union_is_an_alias_of_its_variant_classes() -> None:
    variants = typing.get_args(render_target.RenderTarget.__value__)
    assert render_target.OffscreenTarget in variants
    assert render_target.MetalLayerTarget in variants
    assert len(variants) == len(set(variants)) == 18
    target = render_target.OffscreenTarget(
        logical_size=maps.LogicalSize(width=256, height=256)
    )
    assert isinstance(target, variants)


def test_every_module_declares_its_names() -> None:
    for module in [
        errors,
        log,
        maps,
        render_target,
        style,
        style_expression,
        mln.runtime,
        mln.registry,
    ]:
        for name in module.__all__:
            assert hasattr(module, name), f"{module.__name__}.{name}"
    assert render_target.TEXTURE_RING_MAX_DEPTH == 8
