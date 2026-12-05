//! Verifies per-target `scale` invariants at `pixel_ratio = 2.0`:
//! - `scale: 0.5`, `scale: 1`, and `scale: "device"` render the same physical
//!   feature and blur size in logical pixels (`blur.size = 10` looks 10 logical
//!   px wide regardless of target scale).
//! - Chaining an `image-process` layer into a scaled destination target
//!   (`scale: 0.5` / `scale: 1`) uses the destination target's pixel size so the
//!   image covers the full viewport without cropping or offset drift.

use mln_engine::RegistryBuilder;
use mln_engine::map::MapMode;
use mln_runtime::{AttachOptions, MapOptions, RenderTarget, Runtime, RuntimeOptions};
use mln_style::bitmap::PremultipliedImage;
use mln_style::size::Size;

fn render_still(style: &str, logical: Size, pixel_ratio: f32) -> PremultipliedImage {
    let device_size = Size::new(
        (logical.width as f32 * pixel_ratio).round() as u32,
        (logical.height as f32 * pixel_ratio).round() as u32,
    );
    let mut builder = RegistryBuilder::new();
    mln_builtins::register_builtins(&mut builder).unwrap();
    mln_image_process::register(&mut builder).unwrap();
    let registry = builder.build();

    let runtime = Runtime::with_registry(&RuntimeOptions::default(), registry).unwrap();
    let options = MapOptions {
        map: mln_engine::map::MapOptions {
            map_mode: MapMode::Static,
            size: logical,
            pixel_ratio,
            ..Default::default()
        },
        ..Default::default()
    };
    let (map, created) = runtime.create_map(options).unwrap();
    created.wait().unwrap();
    let target = RenderTarget::Offscreen { size: device_size, device: Some(render_test::harness_device().unwrap()) };
    let (session, attached) = map.attach(target, AttachOptions::default()).unwrap();
    attached.wait().unwrap();
    map.set_style_json(style).unwrap().wait().unwrap();
    map.request_still_image().unwrap().wait().unwrap();
    session.read_texture().unwrap().wait().unwrap()
}

fn blur_style(scale_json: &str) -> String {
    format!(
        r##"{{
  "version": 8,
  "center": [20.0, 20.0],
  "zoom": 3,
  "org.maplibre:targets": [
    {{ "id": "shapes", "scale": {scale_json} }}
  ],
  "sources": {{
    "disc": {{
      "type": "geojson",
      "data": {{
        "type": "Feature",
        "properties": {{}},
        "geometry": {{ "type": "Point", "coordinates": [20.0, 20.0] }}
      }}
    }}
  }},
  "layers": [
    {{ "id": "bg", "type": "background", "paint": {{ "background-color": "#000000" }} }},
    {{
      "id": "disc",
      "type": "circle",
      "source": "disc",
      "org.maplibre:destination-target": "shapes",
      "paint": {{ "circle-color": "#ffffff", "circle-radius": 14 }}
    }},
    {{
      "id": "glow",
      "type": "org.maplibre.image-process",
      "org.maplibre:source-target": "shapes",
      "org.maplibre:operations": [
        {{ "type": "blur", "size": 10 }},
        {{ "type": "color", "color": "#20d0ff" }}
      ]
    }}
  ]
}}"##
    )
}

fn chained_style(scale_json: &str) -> String {
    format!(
        r##"{{
  "version": 8,
  "center": [20.0, 20.0],
  "zoom": 3,
  "org.maplibre:targets": [
    {{ "id": "src", "scale": {scale_json} }},
    {{ "id": "mid", "scale": {scale_json} }}
  ],
  "sources": {{
    "disc": {{
      "type": "geojson",
      "data": {{
        "type": "Feature",
        "properties": {{}},
        "geometry": {{ "type": "Point", "coordinates": [20.0, 20.0] }}
      }}
    }}
  }},
  "layers": [
    {{ "id": "bg", "type": "background", "paint": {{ "background-color": "#000000" }} }},
    {{
      "id": "disc",
      "type": "circle",
      "source": "disc",
      "org.maplibre:destination-target": "src",
      "paint": {{ "circle-color": "#ffffff", "circle-radius": 14 }}
    }},
    {{
      "id": "step1",
      "type": "org.maplibre.image-process",
      "org.maplibre:source-target": "src",
      "org.maplibre:destination-target": "mid",
      "org.maplibre:operations": [
        {{ "type": "blur", "size": 10 }}
      ]
    }},
    {{
      "id": "step2",
      "type": "org.maplibre.image-process",
      "org.maplibre:source-target": "mid",
      "org.maplibre:operations": [
        {{ "type": "color", "color": "#20d0ff" }}
      ]
    }}
  ]
}}"##
    )
}

fn mean_abs_diff(a: &PremultipliedImage, b: &PremultipliedImage) -> f64 {
    assert_eq!(a.size, b.size);
    let total: u64 = a.data.iter().zip(&b.data).map(|(&x, &y)| u64::from(x.abs_diff(y))).sum();
    total as f64 / a.data.len() as f64
}

fn non_black_pixels(img: &PremultipliedImage) -> usize {
    img.data.as_chunks::<4>().0.iter().filter(|px| px[0] > 8 || px[1] > 8 || px[2] > 8).count()
}

#[test]
fn target_scales_preserve_physical_blur_size_and_chained_destination_coverage_at_2x() {
    let logical = Size::new(160, 96);
    let device = render_still(&blur_style(r#""device""#), logical, 2.0);
    let one = render_still(&blur_style("1"), logical, 2.0);
    let half = render_still(&blur_style("0.5"), logical, 2.0);

    let lit = non_black_pixels(&device);
    assert!(lit > 4000, "expected a visible blurred disc, got only {lit} lit pixels");

    let diff_one = mean_abs_diff(&device, &one);
    let diff_half = mean_abs_diff(&device, &half);
    assert!(diff_one < 1.5, "scale=1 drifted too far from scale=device (mean abs diff {diff_one:.3})");
    assert!(diff_half < 2.5, "scale=0.5 drifted too far from scale=device (mean abs diff {diff_half:.3})");

    // Chained into a scaled intermediate target (`src -> mid -> map`) must match
    // direct rendering (verifying `destination_size` covers the whole target).
    let chained_one = render_still(&chained_style("1"), logical, 2.0);
    let chained_half = render_still(&chained_style("0.5"), logical, 2.0);
    let diff_chained_one = mean_abs_diff(&one, &chained_one);
    let diff_chained_half = mean_abs_diff(&half, &chained_half);
    assert!(
        diff_chained_one < 1.0,
        "chained scale=1 destination drifted from direct render (mean abs diff {diff_chained_one:.3})"
    );
    assert!(
        diff_chained_half < 1.5,
        "chained scale=0.5 destination drifted from direct render (mean abs diff {diff_chained_half:.3})"
    );
}
