//! Raster tiles fade in over `raster-fade-duration` from the first frame
//! that shows them: from their loaded parent's image, or from nothing. The
//! tiles that a zoom out replaces fade out to their parent's image as it
//! fades in. A fade that lasts an hour stays where it starts for a test's
//! frames, which the runtime times by the clock.

use std::sync::Arc;

use mln_engine::RenderMode;
use mln_engine::camera::CameraOptions;
use mln_engine::storage::Response;
use mln_runtime::DemandMode;
use mln_style::bitmap::PremultipliedImage;
use mln_style::size::Size;

use crate::support::still::{StillMap, pixel, serve};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const MAGENTA: [u8; 4] = [255, 0, 255, 255];
const CYAN: [u8; 4] = [0, 255, 255, 255];

/// A 64 px PNG whose quadrants are `top_left`, `top_right`, `bottom_left`
/// and `bottom_right`.
fn png(top_left: [u8; 4], top_right: [u8; 4], bottom_left: [u8; 4], bottom_right: [u8; 4]) -> Vec<u8> {
    let mut image = PremultipliedImage::new(Size::new(64, 64));
    for (index, pixel) in image.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (index % 64, index / 64);
        let color = match (x < 32, y < 32) {
            (true, true) => top_left,
            (false, true) => top_right,
            (true, false) => bottom_left,
            (false, false) => bottom_right,
        };
        pixel.copy_from_slice(&color);
    }
    mln_engine::image::encode_png(&image)
}

/// A continuous map at `zoom` of a raster layer over a red background,
/// fading tiles over `duration` milliseconds. The source's zoom 0 tile has
/// blue, yellow, cyan and magenta quadrants, and its other tiles are green.
fn fading_map(duration: u32, zoom: f64) -> StillMap {
    let map = StillMap::continuous();
    let parent = Arc::new(png(BLUE, YELLOW, CYAN, MAGENTA));
    let child = Arc::new(png(GREEN, GREEN, GREEN, GREEN));
    serve(&map.runtime, move |resource| {
        let z = resource.tile_data.as_ref().expect("tile data").z;
        Response { data: Some(Arc::clone(if z == 0 { &parent } else { &child })), ..Response::new() }
    });
    map.load_json(&format!(
        r##"{{
  "version": 8,
  "center": [0, 0],
  "zoom": {zoom},
  "sources": {{ "tiles": {{ "type": "raster", "tileSize": 512, "tiles": ["{{z}}/{{x}}/{{y}}"] }} }},
  "layers": [
    {{ "id": "background", "type": "background", "paint": {{ "background-color": "#f00" }} }},
    {{ "id": "raster", "type": "raster", "source": "tiles", "paint": {{ "raster-fade-duration": {duration} }} }}
  ]
}}"##
    ));
    map
}

const HOUR: u32 = 3_600_000;

/// Draws frames until one shows every tile loaded, and returns its pixels.
#[track_caller]
fn loaded(map: &StillMap) -> PremultipliedImage {
    for _ in 0..10_000 {
        let result = map.frame_with(DemandMode::WaitForUpdate);
        if result.mode == RenderMode::Full {
            return map.image();
        }
    }
    panic!("the tiles didn't load");
}

#[track_caller]
fn assert_color(image: &PremultipliedImage, (x, y): (u32, u32), expected: [u8; 4]) {
    let actual = pixel(image, x, y);
    let close = actual.iter().zip(expected).all(|(&a, e)| a.abs_diff(e) <= 2);
    assert!(close, "({x}, {y}) is {actual:?}, not {expected:?}");
}

fn zoom_to(map: &StillMap, zoom: f64) {
    map.jump(CameraOptions { zoom: Some(zoom), ..CameraOptions::default() });
}

/// The 256 px view's points in the top left and bottom right quarters of
/// its center tile at zoom 0, and in tiles 1/0/0 and 1/1/1 at zoom 1.
const TOP_LEFT: (u32, u32) = (64, 64);
const BOTTOM_RIGHT: (u32, u32) = (192, 192);

#[test]
fn a_tile_without_a_loaded_parent_fades_in_over_what_is_under_it() {
    assert_color(&loaded(&fading_map(HOUR, 0.0)), TOP_LEFT, RED);
    assert_color(&loaded(&fading_map(0, 0.0)), TOP_LEFT, BLUE);
}

/// A tile starts out showing its parent's image where the tile is in it.
#[test]
fn a_tile_fades_in_from_its_parent() {
    let map = fading_map(HOUR, 0.0);
    loaded(&map);
    zoom_to(&map, 1.0);
    let image = loaded(&map);
    assert_color(&image, TOP_LEFT, BLUE);
    assert_color(&image, BOTTOM_RIGHT, MAGENTA);

    let map = fading_map(0, 0.0);
    loaded(&map);
    zoom_to(&map, 1.0);
    let image = loaded(&map);
    assert_color(&image, TOP_LEFT, GREEN);
    assert_color(&image, BOTTOM_RIGHT, GREEN);
}

/// Zoomed out, the tiles shown before stay, and start out showing their
/// own image, while their parent fades in.
#[test]
fn tiles_that_a_zoom_out_replaces_fade_out_to_their_parent() {
    let map = fading_map(HOUR, 1.0);
    loaded(&map);
    zoom_to(&map, 0.0);
    let image = loaded(&map);
    assert_color(&image, TOP_LEFT, GREEN);
    assert_color(&image, BOTTOM_RIGHT, GREEN);

    let map = fading_map(0, 1.0);
    loaded(&map);
    zoom_to(&map, 0.0);
    let image = loaded(&map);
    assert_color(&image, TOP_LEFT, BLUE);
    assert_color(&image, BOTTOM_RIGHT, MAGENTA);
}
