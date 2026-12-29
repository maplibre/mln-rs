use std::collections::BTreeMap;

use ab_glyph_rasterizer::{Rasterizer, point};
use data_url::DataUrl;
use mln_plugin::{Error, Result, SpriteAsset, SpriteBitmap, SpriteCatalog, SpritePlugin};
use mln_sdf::outline::{Distances, Segment};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};

/// A collection of SVGs. A named asset can override the collection's SDF mode.
pub struct Svg;

#[derive(Deserialize)]
struct Declaration {
    url: Option<String>,
    #[serde(default, rename = "org.maplibre.mlnrs:assets")]
    assets: BTreeMap<String, Asset>,
    #[serde(default, rename = "org.maplibre.mlnrs:sdf")]
    sdf: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Asset {
    Url(String),
    Options { url: String, sdf: Option<bool> },
}

#[derive(Deserialize, Serialize)]
struct Parameters {
    sdf: bool,
    inline: Option<String>,
}

fn invalid(error: impl std::fmt::Display) -> Error {
    Error::invalid_argument(error.to_string())
}

fn asset(mut url: String, sdf: bool) -> Result<SpriteAsset> {
    if url.trim().is_empty() {
        return Err(invalid("empty SVG URL"));
    }
    let inline = (url.trim_start().starts_with('<') || url.starts_with("data:")).then(|| std::mem::take(&mut url));
    Ok(SpriteAsset { url, parameters: serde_json::to_string(&Parameters { sdf, inline }).map_err(invalid)? })
}

impl SpritePlugin for Svg {
    fn name(&self) -> &'static str {
        "svg"
    }

    fn parse(&self, json: &str) -> Result<SpriteCatalog> {
        let Declaration { assets, url, sdf } = serde_json::from_str(json).map_err(invalid)?;
        let mut catalog = SpriteCatalog::default();
        if let Some(template) = url {
            if !template.contains("{name}") || template.starts_with("data:") || template.trim_start().starts_with('<') {
                return Err(invalid("expected an SVG URL template containing {name}"));
            }
            catalog.template = Some(asset(template, sdf)?);
        }
        for (name, value) in assets {
            let asset = match value {
                Asset::Url(url) => asset(url, sdf)?,
                Asset::Options { url, sdf: mode } => asset(url, mode.unwrap_or(sdf))?,
            };
            catalog.assets.push((name, asset));
        }
        Ok(catalog)
    }

    fn rasterize(&self, parameters: &str, data: &[u8], scale: u8) -> Result<SpriteBitmap> {
        let Parameters { inline, sdf } = serde_json::from_str(parameters).map_err(invalid)?;
        let source = inline.as_deref().map_or(data, str::as_bytes);
        if source.len() > 1024 * 1024 {
            return Err(invalid("SVG exceeds 1 MiB"));
        }
        let decoded;
        let mut xml = std::str::from_utf8(source).map_err(invalid)?;
        if xml.starts_with("data:") {
            let uri = DataUrl::process(xml).map_err(|_| invalid("invalid SVG data URI"))?;
            if !uri.mime_type().matches("image", "svg+xml") {
                return Err(invalid("expected image/svg+xml"));
            }
            (decoded, _) = uri.decode_to_vec().map_err(|_| invalid("invalid SVG data"))?;
            xml = std::str::from_utf8(&decoded).map_err(invalid)?;
        }
        render(xml, sdf, scale)
    }
}

fn render(xml: &str, sdf: bool, scale: u8) -> Result<SpriteBitmap> {
    // The host owns all file access. In particular, a downloaded document
    // cannot load a local file or recursively decode nested image documents.
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(xml, &options).map_err(invalid)?;
    let w = tree.size().width().ceil() as u32;
    let h = tree.size().height().ceil() as u32;
    if w == 0 || h == 0 || w > 1024 || h > 1024 || scale == 0 {
        return Err(invalid("SVG dimensions outside 1..=1024 pixels"));
    }
    // Reduce the sampling density, preserving the logical size of the icon.
    let ratio = if sdf { 2 } else { u32::from(scale) }.min(1024 / w.max(h));
    let (width, height) = (w * ratio, h * ratio);
    let pixel_ratio = ratio as f32;
    let transform = tiny_skia::Transform::from_scale(pixel_ratio, pixel_ratio);
    let raster = || {
        let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or_else(|| invalid("invalid SVG size"))?;
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        Ok(pixmap.take())
    };
    let pixels = if sdf {
        let field = if ratio == 2
            && let Some(segments) = outline(tree.root(), width, height)
        {
            let mut coverage = Rasterizer::new(width as usize, height as usize);
            Distances::default().draw(&mut coverage, pixel_ratio, &segments, |p| p)
        } else {
            // Composited silhouettes may have interior edges, masks or clipping.
            let alpha: Vec<_> = raster()?.into_iter().skip(3).step_by(4).collect();
            mln_sdf::transform(&alpha, width as usize, 8.0 * f64::from(ratio), 0.25, &mut mln_sdf::SdfScratch::new())
        };
        field.into_iter().flat_map(|a| [a; 4]).collect()
    } else {
        raster()?
    };
    Ok(SpriteBitmap { width, height, pixel_ratio, sdf, pixels })
}

/// A single opaque path has the same winding semantics as a glyph. Only
/// accept contours contained in the viewport, including their controls.
fn outline(group: &usvg::Group, width: u32, height: u32) -> Option<Vec<Segment>> {
    use tiny_skia::PathSegment;
    if group.should_isolate() {
        return None;
    }
    let path = match group.children() {
        [usvg::Node::Group(child)] => return outline(child, width, height),
        [usvg::Node::Path(path)] if path.is_visible() => path,
        _ => return None,
    };
    let fill = path.fill()?;
    if path.stroke().is_some()
        || !matches!(fill.paint(), usvg::Paint::Color(_))
        || fill.opacity().get() != 1.0
        || fill.rule() != usvg::FillRule::NonZero
        || path.data().len() > 4096
    {
        return None;
    }
    let map = |mut p: tiny_skia::Point| {
        path.abs_transform().map_point(&mut p);
        let p = point(p.x * 2.0, p.y * 2.0);
        ((0.0..=width as f32).contains(&p.x) && (0.0..=height as f32).contains(&p.y)).then_some(p)
    };
    let mut start = point(0.0, 0.0);
    let mut from = start;
    let mut segments = Vec::with_capacity(path.data().len());
    for segment in path.data().segments() {
        let to = match segment {
            PathSegment::MoveTo(p) => {
                if from != start {
                    segments.push(Segment::Line(from, start));
                }
                start = map(p)?;
                from = start;
                continue;
            }
            PathSegment::LineTo(p) | PathSegment::QuadTo(_, p) | PathSegment::CubicTo(_, _, p) => map(p)?,
            PathSegment::Close => start,
        };
        segments.push(match segment {
            PathSegment::QuadTo(c, _) => Segment::Quad(from, map(c)?, to),
            PathSegment::CubicTo(a, b, _) => Segment::Cubic(from, map(a)?, map(b)?, to),
            _ => Segment::Line(from, to),
        });
        from = to;
    }
    if from != start {
        segments.push(Segment::Line(from, start));
    }
    Some(segments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversampling_is_bounded_but_invalid_and_oversized_documents_fail() {
        assert!(render("<svg>", false, 1).is_err());
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="24"/>"#;
        let image = render(svg, false, 8).unwrap();
        assert_eq!((image.width, image.height, image.pixel_ratio), (1024, 96, 4.0));
        assert!(render(&svg.replace("256", "2048"), false, 1).is_err());
        assert!(Svg.parse(r#"{"url":"https://example.org/icons.svg"}"#).is_err());
    }

    #[test]
    fn an_asset_can_override_the_collection_scale_mode() {
        let catalog = Svg.parse(r#"{
            "org.maplibre.mlnrs:sdf":true,
            "org.maplibre.mlnrs:assets":{
                "mark":"data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIyNCIgaGVpZ2h0PSIyNCIvPg==",
                "color":{"url":"<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'/>","sdf":false}
            }
        }"#).unwrap();
        for (name, asset) in catalog.assets {
            assert_eq!(asset.url, "");
            let image = Svg.rasterize(&asset.parameters, &[], 8).unwrap();
            assert_eq!(image.sdf, name == "mark");
            assert_eq!(image.width, if image.sdf { 48 } else { 192 });
            assert_eq!(image.width as f32 / image.pixel_ratio, 24.0);
        }
    }
}
