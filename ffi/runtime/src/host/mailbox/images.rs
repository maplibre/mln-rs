//! Validate image metadata independently of the storage backing each frame.

use mln_rpc::api::{self, ImageOptions, ImageStretch, ImageTextFit, StyleImageInfo};
use mln_style::image::{ImageContent, StyleImage, StyleImageSource, TextFit};

use crate::host::error::Error;

fn text_fit(fit: ImageTextFit) -> TextFit {
    match fit {
        ImageTextFit::StretchOrShrink => TextFit::StretchOrShrink,
        ImageTextFit::StretchOnly => TextFit::StretchOnly,
        ImageTextFit::Proportional => TextFit::Proportional,
    }
}

fn stretches(intervals: Vec<ImageStretch>, name: &str) -> Result<Vec<(f32, f32)>, Error> {
    let mut last = 0.0;
    intervals
        .into_iter()
        .map(|ImageStretch { from, to }| {
            if !from.is_finite() || !to.is_finite() {
                return Err(Error::invalid_argument(format!("{name} intervals must be finite")));
            }
            if from >= to {
                return Err(Error::invalid_argument(format!("{name} intervals must have a positive width")));
            }
            if from < last {
                return Err(Error::invalid_argument(format!("{name} intervals must increase and must not overlap")));
            }
            last = to;
            Ok((from, to))
        })
        .collect()
}

pub(super) fn make(id: String, source: StyleImageSource, options: ImageOptions) -> Result<StyleImage, Error> {
    let content = options.content.map(|c| ImageContent { left: c.left, top: c.top, right: c.right, bottom: c.bottom });
    if let Some(c) = content
        && ![c.left, c.top, c.right, c.bottom].into_iter().all(f32::is_finite)
    {
        return Err(Error::invalid_argument("content insets must be finite"));
    }
    let mut image = StyleImage::new(
        id,
        source,
        options.pixel_ratio.unwrap_or(1.0),
        options.sdf,
        stretches(options.stretch_x, "stretch_x")?,
        stretches(options.stretch_y, "stretch_y")?,
        content,
        options.text_fit_width.map(text_fit),
        options.text_fit_height.map(text_fit),
    )?;
    image.keep_unused = options.keep_unused;
    Ok(image)
}

pub(super) fn info(image: &StyleImage) -> StyleImageInfo {
    let fit = |value| match value {
        TextFit::StretchOrShrink => ImageTextFit::StretchOrShrink,
        TextFit::StretchOnly => ImageTextFit::StretchOnly,
        TextFit::Proportional => ImageTextFit::Proportional,
    };
    let intervals = |values: &[(f32, f32)]| values.iter().map(|&(from, to)| ImageStretch { from, to }).collect();
    StyleImageInfo {
        width: image.size().width,
        height: image.size().height,
        dynamic: image.is_dynamic(),
        options: ImageOptions {
            pixel_ratio: Some(image.pixel_ratio),
            sdf: image.sdf,
            keep_unused: image.keep_unused,
            stretch_x: intervals(&image.stretch_x),
            stretch_y: intervals(&image.stretch_y),
            content: image.content.map(|c| api::ImageContent {
                left: c.left,
                top: c.top,
                right: c.right,
                bottom: c.bottom,
            }),
            text_fit_width: image.text_fit_width.map(fit),
            text_fit_height: image.text_fit_height.map(fit),
        },
    }
}

#[cfg(test)]
pub(crate) fn register_dynamic(handle: u64, id: &str, side: u32) {
    let map = crate::host::map::resolve(handle).unwrap();
    let source = StyleImageSource::Dynamic(mln_style::size::Size::new(side, side));
    let image = make(id.into(), source, ImageOptions::default()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reply = crate::Reply::callback(move |result| {
        let _ = tx.send(result);
    });
    map.map.set_style_image(image, reply).unwrap();
    rx.recv().unwrap().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretches_widen_and_increase() {
        let check = |values: &[(f32, f32)]| {
            let values = values.iter().map(|&(from, to)| ImageStretch { from, to }).collect();
            stretches(values, "stretch_x").map_err(|error| error.message().to_owned())
        };
        assert_eq!(check(&[(0.0, 1.0), (1.0, 2.0)]).unwrap(), [(0.0, 1.0), (1.0, 2.0)]);
        assert_eq!(check(&[(2.0, 1.0)]).unwrap_err(), "stretch_x intervals must have a positive width");
        assert_eq!(
            check(&[(0.0, 2.0), (1.0, 3.0)]).unwrap_err(),
            "stretch_x intervals must increase and must not overlap"
        );
        assert_eq!(check(&[(0.0, f32::NAN)]).unwrap_err(), "stretch_x intervals must be finite");
    }
}
