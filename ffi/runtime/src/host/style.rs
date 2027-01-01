//! Shared conversions for map commands and plugin sources.

use mln_style::bitmap::PremultipliedImage;
use mln_style::geo::LatLng;
use mln_style::size::Size;

use crate::host::error::Error;
use crate::host::geo;

pub(crate) fn rgba(width: u32, height: u32, stride: u32, pixels: &[u8]) -> Result<PremultipliedImage, Error> {
    if width == 0 || height == 0 {
        return Err(Error::invalid_argument("image dimensions must be positive"));
    }
    let row = width.checked_mul(4).ok_or_else(|| Error::invalid_argument("image row byte length overflows"))?;
    if stride < row {
        return Err(Error::invalid_argument("image stride must be at least width * 4"));
    }
    let (stride, row) = (stride as usize, row as usize);
    let required = (height as usize - 1).checked_mul(stride).and_then(|rows| rows.checked_add(row));
    if required.is_none_or(|required| pixels.len() < required) {
        return Err(Error::invalid_argument("image byte_length is too small"));
    }
    let mut packed = Vec::with_capacity(row * height as usize);
    for line in pixels.chunks(stride).take(height as usize) {
        packed.extend_from_slice(&line[..row]);
    }
    Ok(PremultipliedImage::from_vec(Size::new(width, height), packed))
}

pub(crate) fn corners(input: mln_rpc::api::ImageCorners) -> Result<[LatLng; 4], Error> {
    let point = geo::wire_lat_lng;
    Ok([point(input.top_left)?, point(input.top_right)?, point(input.bottom_right)?, point(input.bottom_left)?])
}

#[cfg(feature = "video")]
pub(crate) fn video_update(input: &mln_rpc::api::VideoSourceUpdate) -> Result<crate::VideoSourceUpdate, Error> {
    let playback = input.playback.map(|value| match value {
        mln_rpc::api::VideoPlayback::Playing => crate::VideoPlayback::Playing,
        mln_rpc::api::VideoPlayback::Paused => crate::VideoPlayback::Paused,
    });
    let position = input.position_ms.map(|ms| crate::host::abi::duration_ms(ms, "position_ms")).transpose()?;
    Ok(crate::VideoSourceUpdate { coordinates: input.coordinates.map(corners).transpose()?, playback, position })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_rows_pack_and_short_buffers_fail() {
        let padded = [1, 2, 3, 4, 9, 9, 5, 6, 7, 8, 9, 9];
        let packed = rgba(1, 2, 6, &padded).unwrap();
        assert_eq!(packed.data, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(rgba(1, 2, 6, &padded[..10]).is_ok());
        assert_eq!(rgba(1, 2, 6, &padded[..9]).unwrap_err().message(), "image byte_length is too small");
        assert!(rgba(1, 2, 3, &padded).unwrap_err().message().contains("stride"));
        assert!(rgba(0, 2, 6, &padded).unwrap_err().message().contains("dimensions"));
        assert!(rgba(u32::MAX, 1, 4, &padded).is_err());
    }

    #[test]
    fn image_corners_must_be_on_the_globe() {
        use mln_rpc::types::WireLatLng;
        let point = WireLatLng::default();
        let mut coordinates =
            mln_rpc::api::ImageCorners { top_left: point, top_right: point, bottom_right: point, bottom_left: point };
        assert!(corners(coordinates).is_ok());
        coordinates.bottom_right.latitude = -91.0;
        assert!(corners(coordinates).is_err());
    }

    #[cfg(feature = "video")]
    #[test]
    fn video_updates_preserve_omitted_settings_and_validate_seek_positions() {
        let mut input = mln_rpc::api::VideoSourceUpdate {
            source_id: "movie".into(),
            coordinates: None,
            playback: Some(mln_rpc::api::VideoPlayback::Paused),
            position_ms: Some(250.0),
        };
        let parsed = video_update(&input).unwrap();
        assert!(parsed.coordinates.is_none());
        assert_eq!(parsed.playback, Some(crate::VideoPlayback::Paused));
        assert_eq!(parsed.position, Some(std::time::Duration::from_millis(250)));
        input.position_ms = Some(-1.0);
        assert!(video_update(&input).is_err());
    }
}
