//! Multi-backend render tests and runtime behavior checks for
//! `org.maplibre.particles` and `org.maplibre.particle-volume`.

use std::time::Duration;

use mln_engine::RegistryBuilder;
use mln_engine::map::MapMode;
use mln_runtime::{
    AttachOptions, DemandMode, FrameDemand, Map, MapOptions, RenderSession, RenderTarget, Runtime, RuntimeOptions,
};
use mln_style::bitmap::PremultipliedImage;
use mln_style::image::StyleImage;
use mln_style::size::Size;

#[test]
fn render_tests() {
    let (built, tmp) = (env!("CARGO_MANIFEST_DIR"), env!("CARGO_TARGET_TMPDIR"));
    for (name, tile_worker_codec) in [("particles_render_tests", 0), ("particles_render_tests_through_the_codec", 2)] {
        assert!(
            render_test::crate_tests_pass(built, tmp, name, tile_worker_codec, mln_particles::register),
            "particles render tests failed (tile_worker_codec={tile_worker_codec})"
        );
    }
}

fn offscreen_map(mode: MapMode, size: Size) -> (Runtime, Map, RenderSession) {
    let mut builder = RegistryBuilder::new();
    mln_builtins::register_builtins(&mut builder).expect("register built-ins");
    mln_particles::register(&mut builder).expect("register particles");
    let runtime = Runtime::with_registry(&RuntimeOptions::default(), builder.build()).expect("start runtime");
    let options = MapOptions {
        map: mln_engine::map::MapOptions { map_mode: mode, size, pixel_ratio: 1.0, ..Default::default() },
        ..Default::default()
    };
    let (map, created) = runtime.create_map(options).expect("create map");
    created.wait().expect("map created");
    let target = RenderTarget::Offscreen { size, device: Some(render_test::harness_device().expect("device")) };
    let (session, attached) = map.attach(target, AttachOptions::default()).expect("attach");
    attached.wait().expect("attached");
    (runtime, map, session)
}

fn render_continuous_frame(map: &Map, session: &RenderSession, token: u64) -> PremultipliedImage {
    map.request_repaint().expect("repaint").wait().expect("repainted");
    session.demand_frame(FrameDemand::new(DemandMode::Force, token)).expect("demand frame");
    loop {
        if let Ok(results) = session.drain_frame_results()
            && results.iter().any(|r| r.token == Some(token))
        {
            break;
        }
        std::thread::yield_now();
    }
    session.read_texture().expect("read_texture").wait().expect("pixels")
}

#[test]
fn custom_rgba_and_sdf_style_images_render_particles() {
    let (_runtime, map, session) = offscreen_map(MapMode::Static, Size::new(128, 128));
    let style = r##"{
        "version": 8,
        "center": [0, 0],
        "zoom": 4,
        "sources": {
            "pts": {
                "type": "geojson",
                "data": {
                    "type": "FeatureCollection",
                    "features": [
                        {"type": "Feature", "id": 1, "properties": {}, "geometry": {"type": "Point", "coordinates": [0, 0]}}
                    ]
                }
            }
        },
        "layers": [
            {"id": "bg", "type": "background", "paint": {"background-color": "#000000"}},
            {
                "id": "rgba-sprites",
                "type": "org.maplibre.particles",
                "source": "pts",
                "paint": {
                    "particle-space": "screen",
                    "particle-density": 32,
                    "particle-emit-radius": 30,
                    "particle-size": [20, 24],
                    "particle-speed": [0, 0],
                    "particle-color": "#ff4020",
                    "particle-image": "diamond",
                    "particle-time": 1.0
                }
            },
            {
                "id": "sdf-sprites",
                "type": "org.maplibre.particles",
                "source": "pts",
                "paint": {
                    "particle-space": "screen",
                    "particle-density": 32,
                    "particle-emit-radius": 30,
                    "particle-size": [20, 24],
                    "particle-speed": [0, 0],
                    "particle-color": "#2080ff",
                    "particle-image": "ring-sdf",
                    "particle-seed": 5,
                    "particle-time": 1.0
                }
            }
        ]
    }"##;
    map.set_style_json(style.to_owned()).expect("set style").wait().expect("style loaded");

    // 16x16 white opaque diamond sprite (premultiplied RGBA8).
    let mut rgba_pixels = vec![0u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            let dx = (x as f32 - 7.5).abs();
            let dy = (y as f32 - 7.5).abs();
            if dx + dy <= 6.5 {
                let idx = (y * 16 + x) * 4;
                rgba_pixels[idx..idx + 4].fill(255);
            }
        }
    }
    let rgba_img = StyleImage::new(
        "diamond".to_owned(),
        PremultipliedImage::from_vec(Size::new(16, 16), rgba_pixels),
        1.0,
        false,
        Vec::new(),
        Vec::new(),
        None,
        None,
        None,
    );
    map.set_style_image(rgba_img.expect("valid RGBA image")).expect("add RGBA image").wait().expect("RGBA applied");

    // 16x16 SDF ring sprite (`sdf: true`, alpha = 0.75 at boundary).
    let mut sdf_pixels = vec![0u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            let r = ((x as f32 - 7.5).hypot(y as f32 - 7.5) - 4.5).abs() - 1.5;
            let a = ((0.75 - r / 4.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            let idx = (y * 16 + x) * 4;
            sdf_pixels[idx..idx + 4].fill(a);
        }
    }
    let sdf_img = StyleImage::new(
        "ring-sdf".to_owned(),
        PremultipliedImage::from_vec(Size::new(16, 16), sdf_pixels),
        1.0,
        true,
        Vec::new(),
        Vec::new(),
        None,
        None,
        None,
    );
    map.set_style_image(sdf_img.expect("valid SDF image")).expect("add SDF image").wait().expect("SDF applied");

    map.request_still_image().expect("request still").wait().expect("render sprite particles");
    let frame = session.read_texture().expect("read_texture").wait().expect("pixels");
    let red_pixels = frame.data.as_chunks::<4>().0.iter().filter(|px| px[0] > 80 && px[0] > px[2]).count();
    let blue_pixels = frame.data.as_chunks::<4>().0.iter().filter(|px| px[2] > 80 && px[2] > px[0]).count();
    assert!(red_pixels > 50, "expected tinted RGBA sprite particles to draw red pixels, found {red_pixels}");
    assert!(blue_pixels > 50, "expected tinted SDF sprite particles to draw blue pixels, found {blue_pixels}");
}

#[test]
fn host_frame_clock_drives_animation_and_particle_time_freezes_it() {
    let (_runtime, map, session) = offscreen_map(MapMode::Continuous, Size::new(128, 128));
    let t0 = mln_style::time::Instant::now();
    mln_runtime::testing::hold_frame_clock(&map, t0);

    let live_style = r##"{
        "version": 8,
        "center": [0, 0],
        "zoom": 10,
        "sources": {},
        "layers": [
            {"id": "bg", "type": "background", "paint": {"background-color": "#000000"}},
            {
                "id": "live",
                "type": "org.maplibre.particle-volume",
                "paint": {
                    "particle-space": "screen",
                    "particle-count": 64,
                    "particle-size": [10, 14],
                    "particle-speed": [60, 80],
                    "particle-spread": [60, 0],
                    "particle-color": "#ffffff"
                }
            }
        ]
    }"##;
    map.set_style_json(live_style.to_owned()).expect("load live style").wait().expect("style loaded");
    let frame_a = render_continuous_frame(&map, &session, 1);

    mln_runtime::testing::hold_frame_clock(&map, t0 + Duration::from_secs(1));
    let frame_b = render_continuous_frame(&map, &session, 2);
    assert_ne!(frame_a.data, frame_b.data, "advancing host frame clock must advance live particles");

    let frozen_style = live_style
        .replace(r##""particle-color": "#ffffff""##, r##""particle-color": "#ffffff", "particle-time": 0.5"##);
    map.set_style_json(frozen_style).expect("load frozen style").wait().expect("frozen style loaded");
    let frozen_a = render_continuous_frame(&map, &session, 3);
    mln_runtime::testing::hold_frame_clock(&map, t0 + Duration::from_secs(3));
    let frozen_b = render_continuous_frame(&map, &session, 4);
    assert_eq!(frozen_a.data, frozen_b.data, "particle-time >= 0 must freeze simulation across clock advances");
}
