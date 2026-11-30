// A frame whose symbols wait for a placement that isn't due yet asks for no
// update, and the runtime repaints the map once the placement is due.

use mln_engine::RenderMode;
use mln_engine::camera::{CameraOptions, CameraUpdate};
use mln_runtime::{DemandMode, FrameDisposition, RenderTarget};
use mln_style::bitmap::PremultipliedImage;
use mln_style::geo::LatLng;
use mln_style::size::Size;

use crate::display::Wakes;
use crate::support::{map, runtime, wait};

const STYLE: &str = r#"{"version":8,"sources":{"points":{"type":"geojson","data":{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}}}},"layers":[{"id":"points","type":"symbol","source":"points","layout":{"icon-image":"marker"}}]}"#;

#[test]
fn the_runtime_repaints_a_map_whose_symbols_wait_for_a_placement() {
    let runtime = runtime();
    let map = map(&runtime);
    wait(map.set_style_json(STYLE));
    let marker = PremultipliedImage::from_vec(Size::new(16, 16), vec![255; 16 * 16 * 4]);
    let marker =
        mln_style::image::StyleImage::new("marker".to_owned(), marker, 1.0, false, vec![], vec![], None, None, None);
    wait(map.set_style_image(marker.unwrap()));
    let target = RenderTarget::Offscreen { size: Size::new(64, 64), device: None };
    let wakes = Wakes::default();
    let (session, attached) = map.attach(target, wakes.options()).unwrap();
    attached.wait().unwrap();
    let demand = |mode| wakes.frame(&session, mode);

    // Each settled map has just placed its symbols, so a camera move that
    // follows at once waits for the next placement; a slow machine may
    // place at once instead, and tries again.
    let mut longitude = 0.0;
    let waited = (0..5).find_map(|_| {
        loop {
            let frame = demand(DemandMode::Force);
            if frame.mode == RenderMode::Full && !frame.needs_repaint {
                break;
            }
            if !frame.needs_repaint {
                wakes.redraw();
            }
        }
        longitude += 0.001;
        let center = LatLng::new(0.0, longitude).unwrap();
        wait(map.update_camera(CameraUpdate {
            camera: CameraOptions { center: Some(center), ..Default::default() },
            ..CameraUpdate::default()
        }));
        let moved = demand(DemandMode::WaitForUpdate);
        moved.needs_repaint.then_some(moved)
    });
    let moved = waited.expect("a camera move whose symbols wait for a placement");

    // Nothing else changes the map: the runtime's repaint draws the
    // placement.
    let placed = demand(DemandMode::WaitForUpdate);
    assert_eq!(placed.disposition, FrameDisposition::Rendered);
    assert!(placed.map_update_generation > moved.map_update_generation);
    assert!(!placed.needs_repaint);
}
