//! Values compare by their floats' bits, which reads a NaN back as
//! itself and keeps the solver from the floats' arithmetic.

use super::*;

/// A placement, its floats as their bits.
type PlacementBits = (OverlapModePod, [u32; 3], AlignmentPod, [bool; 3]);

fn placement_bits(p: &PlacementParamsPod) -> PlacementBits {
    (
        p.overlap,
        [p.translate_x.to_bits(), p.translate_y.to_bits(), p.box_scale.to_bits()],
        p.translate_anchor,
        [p.ignore_placement, p.pitch_with_map, p.rotate_with_map],
    )
}

/// An evaluation result, its floats as their bits.
type EvaluationBits = (u32, Option<[u32; 4]>, Option<u64>, [bool; 6], Option<PlacementBits>);

fn evaluation_bits(r: &EvaluationResultPod) -> EvaluationBits {
    (
        r.passes,
        r.solid_color.map(|color| color.map(f32::to_bits)),
        r.repaint_after_ns,
        [r.drapes_by_bearing, r.drapes_by_zoom, r.needs_repaint, r.reads_collision_shapes, r.reads_backdrop, r.blends],
        r.placement.as_ref().map(placement_bits),
    )
}

fn any_placement() -> PlacementParamsPod {
    PlacementParamsPod {
        overlap: kani::any(),
        translate_x: kani::any(),
        translate_y: kani::any(),
        translate_anchor: kani::any(),
        box_scale: kani::any(),
        ignore_placement: kani::any(),
        pitch_with_map: kani::any(),
        rotate_with_map: kani::any(),
    }
}

fn any_evaluation_result() -> EvaluationResultPod {
    EvaluationResultPod {
        passes: kani::any(),
        solid_color: kani::any(),
        drapes_by_bearing: kani::any(),
        drapes_by_zoom: kani::any(),
        needs_repaint: kani::any(),
        repaint_after_ns: kani::any(),
        reads_collision_shapes: kani::any(),
        reads_backdrop: kani::any(),
        blends: kani::any(),
        placement: kani::any::<bool>().then(any_placement),
    }
}

/// An evaluation result reads back from its bytes, but for a placement's
/// box scale of zero, which reads as the default, 1.
#[kani::proof]
fn an_evaluation_result_reads_back_with_box_scale_0_as_1() {
    let result = any_evaluation_result();
    let mut expected = evaluation_bits(&result);
    if let Some((_, [_, _, box_scale], ..)) = &mut expected.4
        && *box_scale & !(1 << 31) == 0
    {
        *box_scale = 1f32.to_bits();
    }
    assert!(EvaluationResultPod::from_bytes(&result.to_bytes()).is_ok_and(|read| evaluation_bits(&read) == expected));
}

/// An evaluation result read from any bytes, of its size or less, is a
/// value or an error.
#[kani::proof]
fn an_evaluation_result_of_any_bytes_is_a_value_or_an_error() {
    let bytes: [u8; EvaluationResultPod::BYTE_SIZE] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    if EvaluationResultPod::from_bytes(&bytes[..len]).is_ok() {
        assert!(len == EvaluationResultPod::BYTE_SIZE);
    }
}

/// The guest's fixed-size requests read back from their bytes.
#[kani::proof]
fn requests_read_back() {
    let evaluate = LayerEvaluateReqPod { evaluate_cx: kani::any(), evaluated: kani::any(), time_point_ns: kani::any() };
    assert!(LayerEvaluateReqPod::from_bytes(&evaluate.to_bytes()).is_ok_and(|value| value == evaluate));
    let tile = LayerCreateTileResourcesReqPod {
        tile_cx: kani::any(),
        evaluated: kani::any(),
        frame: kani::any(),
        tile: kani::any(),
        resources: kani::any(),
        previous_tile_resources: kani::any(),
        projection_variant: kani::any(),
    };
    assert!(LayerCreateTileResourcesReqPod::from_bytes(&tile.to_bytes()).is_ok_and(|value| value == tile));
    let prepare = LayerPrepareReqPod {
        prepare_cx: kani::any(),
        evaluated: kani::any(),
        frame: kani::any(),
        draws: kani::any(),
        projection_variant: kani::any(),
    };
    assert!(LayerPrepareReqPod::from_bytes(&prepare.to_bytes()).is_ok_and(|value| value == prepare));
    let update = LayerUpdateReqPod { update_cx: kani::any(), evaluated: kani::any() };
    assert!(LayerUpdateReqPod::from_bytes(&update.to_bytes()).is_ok_and(|value| value == update));
    let build = LayerBuildTileGeometryReqPod { build_cx: kani::any(), geometry_builder: kani::any() };
    assert!(LayerBuildTileGeometryReqPod::from_bytes(&build.to_bytes()).is_ok_and(|value| value == build));
    let radius = LayerQueryRadiusReqPod { geometry: kani::any(), evaluated: kani::any() };
    assert!(LayerQueryRadiusReqPod::from_bytes(&radius.to_bytes()).is_ok_and(|value| value == radius));
    let route = RouterRouteReqPod { style_view: kani::any(), routes: kani::any() };
    assert!(RouterRouteReqPod::from_bytes(&route.to_bytes()).is_ok_and(|value| value == route));
}

/// Each enum of the ABI reads back from its number, and a number reads as
/// the value it is the number of.
#[kani::proof]
fn an_abi_enum_is_the_value_its_number_names() {
    let raw: u32 = kani::any();
    let value: ProjectionVariantPod = kani::any();
    assert!(ProjectionVariantPod::from_u32(value as u32) == Some(value));
    assert!(ProjectionVariantPod::from_u32(raw).is_none_or(|value| value as u32 == raw));
    let value: AlignmentPod = kani::any();
    assert!(AlignmentPod::from_u32(value as u32) == Some(value));
    assert!(AlignmentPod::from_u32(raw).is_none_or(|value| value as u32 == raw));
    let value: OverlapModePod = kani::any();
    assert!(OverlapModePod::from_u32(value as u32) == Some(value));
    assert!(OverlapModePod::from_u32(raw).is_none_or(|value| value as u32 == raw));
    let value: RenderBackendPod = kani::any();
    assert!(RenderBackendPod::from_u32(value as u32) == Some(value));
    assert!(RenderBackendPod::from_u32(raw).is_none_or(|value| value as u32 == raw));
    let value: LendAtPod = kani::any();
    assert!(LendAtPod::from_bytes(&value.to_bytes()).is_ok_and(|read| read == value));
    assert!(LendAtPod::from_u32(raw).is_none_or(|value| value as u32 == raw));
    let value: GpuEndPod = kani::any();
    assert!(GpuEndPod::from_bytes(&value.to_bytes()).is_ok_and(|read| read == value));
    assert!(GpuEndPod::from_u32(raw).is_none_or(|value| value as u32 == raw));
}

/// Two packed pairs or indices read back bit for bit.
#[kani::proof]
#[kani::unwind(17)]
fn packed_values_read_back() {
    let pairs: [[f64; 2]; 2] = kani::any();
    let Ok(read) = decode_f64_pairs(&encode_f64_pairs(&pairs)) else { unreachable!() };
    assert!(read.len() == 2);
    assert!(read[0].map(f64::to_bits) == pairs[0].map(f64::to_bits));
    assert!(read[1].map(f64::to_bits) == pairs[1].map(f64::to_bits));
    let points: [[i16; 2]; 2] = kani::any();
    let Ok(read) = decode_i16_pairs(&encode_i16_pairs(&points)) else { unreachable!() };
    assert!(read.len() == 2 && read[0] == points[0] && read[1] == points[1]);
    let indices: [u16; 2] = kani::any();
    let Ok(read) = decode_u16_slice(&encode_u16_slice(&indices)) else { unreachable!() };
    assert!(read.len() == 2 && read[0] == indices[0] && read[1] == indices[1]);
}

/// Bytes that aren't a whole number of packed pairs or indices are an
/// error, up to six of them.
#[kani::proof]
#[kani::unwind(7)]
fn a_partial_packed_value_is_an_error() {
    let len: usize = kani::any();
    kani::assume(len <= 6);
    let bytes = [0u8; 6];
    assert!(decode_f64_pairs(&bytes[..len]).is_ok() == len.is_multiple_of(16));
    assert!(decode_i16_pairs(&bytes[..len]).is_ok() == len.is_multiple_of(4));
    assert!(decode_u16_slice(&bytes[..len]).is_ok() == len.is_multiple_of(2));
}
