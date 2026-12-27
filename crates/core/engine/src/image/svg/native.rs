//! Native SVG rasterization using `usvg` (no text/fontdb) and `vello_cpu`.

use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::size::Size;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, Point, Stroke};
use vello_cpu::peniko::{BlendMode, ColorStop, ColorStops, Compose, Extend, Fill, Gradient, Mix};
use vello_cpu::{PaintType, Pixmap, RenderContext, Resources};

use super::{RasterizedSvg, compute_raster_geometry};

/// Rasterizes `svg_bytes` to premultiplied RGBA8 at `scale_bucket` (or
/// [`super::SDF_SVG_SCALE`] with padding when `sdf` is true).
pub(super) fn rasterize(svg_bytes: &[u8], scale_bucket: u8, sdf: bool) -> Result<RasterizedSvg, Error> {
    let options = usvg::Options::default();
    let resolvers = usvg::Resolvers::default();
    let tree = usvg::Tree::from_data(svg_bytes, &options, &resolvers)
        .map_err(|err| Error::invalid_argument(format!("invalid SVG: {err}")))?;

    let size = tree.size();
    let (draw_w, draw_h, pad_px, scale) = compute_raster_geometry(size.width(), size.height(), scale_bucket, sdf)?;
    let total_w = draw_w + 2 * pad_px;
    let total_h = draw_h + 2 * pad_px;

    let width_u16 = u16::try_from(total_w).map_err(|_| Error::invalid_argument("SVG width exceeds u16"))?;
    let height_u16 = u16::try_from(total_h).map_err(|_| Error::invalid_argument("SVG height exceeds u16"))?;

    let mut ctx = RenderContext::new(width_u16, height_u16);
    let sx = f64::from(draw_w) / f64::from(size.width());
    let sy = f64::from(draw_h) / f64::from(size.height());
    let root_transform = Affine::translate((f64::from(pad_px), f64::from(pad_px))) * Affine::scale_non_uniform(sx, sy);

    render_group(&mut ctx, tree.root(), root_transform);
    ctx.flush();

    let mut pixmap = Pixmap::new(width_u16, height_u16);
    let mut resources = Resources::new();
    ctx.render(&mut pixmap, &mut resources);

    let image = PremultipliedImage::from_vec(Size::new(total_w, total_h), pixmap.data_as_u8_slice().to_vec());
    Ok(RasterizedSvg { image, scale, padding_px: pad_px })
}

fn render_group(ctx: &mut RenderContext, group: &usvg::Group, parent_transform: Affine) {
    let transform = parent_transform * to_affine(group.transform());
    let opacity = group.opacity().get();
    let blend = to_blend_mode(group.blend_mode());
    let needs_layer = opacity < 1.0 || blend != BlendMode::default() || group.clip_path().is_some();

    if needs_layer {
        let clip_path = group.clip_path().and_then(|clip| build_clip_path(clip, transform));
        ctx.set_transform(Affine::IDENTITY);
        ctx.push_layer(
            clip_path.as_ref(),
            (blend != BlendMode::default()).then_some(blend),
            (opacity < 1.0).then_some(opacity),
            None,
            None,
        );
    }

    for child in group.children() {
        match child {
            usvg::Node::Group(sub) => render_group(ctx, sub, transform),
            usvg::Node::Path(path) => render_path(ctx, path, transform),
            usvg::Node::Image(_) | usvg::Node::Text(_) => {}
        }
    }

    if needs_layer {
        ctx.pop_layer();
    }
}

fn build_clip_path(clip: &usvg::ClipPath, group_transform: Affine) -> Option<BezPath> {
    let clip_transform = group_transform * to_affine(clip.transform());
    let mut combined = BezPath::new();
    collect_clip_paths(clip.root(), clip_transform, &mut combined);
    (!combined.elements().is_empty()).then_some(combined)
}

fn collect_clip_paths(group: &usvg::Group, parent_transform: Affine, out: &mut BezPath) {
    let transform = parent_transform * to_affine(group.transform());
    for child in group.children() {
        match child {
            usvg::Node::Group(sub) => collect_clip_paths(sub, transform, out),
            usvg::Node::Path(path) => {
                if path.is_visible() {
                    let mut bez = to_bez_path(path.data());
                    bez.apply_affine(transform);
                    out.extend(bez);
                }
            }
            usvg::Node::Image(_) | usvg::Node::Text(_) => {}
        }
    }
}

fn render_path(ctx: &mut RenderContext, path: &usvg::Path, transform: Affine) {
    if !path.is_visible() {
        return;
    }

    let bez = to_bez_path(path.data());
    ctx.set_transform(transform);

    let do_fill = |ctx: &mut RenderContext| {
        if let Some(fill) = path.fill()
            && let Some((paint, paint_transform)) = to_paint(fill.paint(), fill.opacity().get())
        {
            ctx.set_fill_rule(match fill.rule() {
                usvg::FillRule::NonZero => Fill::NonZero,
                usvg::FillRule::EvenOdd => Fill::EvenOdd,
            });
            ctx.set_paint_transform(paint_transform);
            ctx.set_paint(paint);
            ctx.fill_path(&bez);
        }
    };

    let do_stroke = |ctx: &mut RenderContext| {
        if let Some(stroke) = path.stroke()
            && let Some((paint, paint_transform)) = to_paint(stroke.paint(), stroke.opacity().get())
        {
            let mut kstroke = Stroke::new(f64::from(stroke.width().get()))
                .with_caps(match stroke.linecap() {
                    usvg::LineCap::Butt => Cap::Butt,
                    usvg::LineCap::Round => Cap::Round,
                    usvg::LineCap::Square => Cap::Square,
                })
                .with_join(match stroke.linejoin() {
                    usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => Join::Miter,
                    usvg::LineJoin::Round => Join::Round,
                    usvg::LineJoin::Bevel => Join::Bevel,
                })
                .with_miter_limit(f64::from(stroke.miterlimit().get()));
            if let Some(dashes) = stroke.dasharray() {
                kstroke = kstroke.with_dashes(
                    f64::from(stroke.dashoffset()),
                    dashes.iter().map(|&d| f64::from(d)).collect::<Vec<f64>>(),
                );
            }
            ctx.set_stroke(kstroke);
            ctx.set_paint_transform(paint_transform);
            ctx.set_paint(paint);
            ctx.stroke_path(&bez);
        }
    };

    match path.paint_order() {
        usvg::PaintOrder::FillAndStroke => {
            do_fill(ctx);
            do_stroke(ctx);
        }
        usvg::PaintOrder::StrokeAndFill => {
            do_stroke(ctx);
            do_fill(ctx);
        }
    }
    ctx.set_paint_transform(Affine::IDENTITY);
}

fn to_affine(t: usvg::Transform) -> Affine {
    Affine::new([f64::from(t.sx), f64::from(t.ky), f64::from(t.kx), f64::from(t.sy), f64::from(t.tx), f64::from(t.ty)])
}

fn to_bez_path(data: &usvg::tiny_skia_path::Path) -> BezPath {
    use usvg::tiny_skia_path::PathSegment;

    let mut bez = BezPath::new();
    for seg in data.segments() {
        match seg {
            PathSegment::MoveTo(p) => bez.move_to(Point::new(f64::from(p.x), f64::from(p.y))),
            PathSegment::LineTo(p) => bez.line_to(Point::new(f64::from(p.x), f64::from(p.y))),
            PathSegment::QuadTo(p1, p2) => {
                bez.quad_to(Point::new(f64::from(p1.x), f64::from(p1.y)), Point::new(f64::from(p2.x), f64::from(p2.y)));
            }
            PathSegment::CubicTo(p1, p2, p3) => {
                bez.curve_to(
                    Point::new(f64::from(p1.x), f64::from(p1.y)),
                    Point::new(f64::from(p2.x), f64::from(p2.y)),
                    Point::new(f64::from(p3.x), f64::from(p3.y)),
                );
            }
            PathSegment::Close => bez.close_path(),
        }
    }
    bez
}

fn to_color(c: usvg::Color, opacity: f32) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8(c.red, c.green, c.blue, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn to_stops(stops: &[usvg::Stop], opacity: f32) -> ColorStops {
    ColorStops(
        stops
            .iter()
            .map(|stop| {
                let alpha = stop.opacity().get() * opacity;
                ColorStop { offset: stop.offset().get(), color: to_color(stop.color(), alpha).into() }
            })
            .collect(),
    )
}

fn to_extend(method: usvg::SpreadMethod) -> Extend {
    match method {
        usvg::SpreadMethod::Pad => Extend::Pad,
        usvg::SpreadMethod::Reflect => Extend::Reflect,
        usvg::SpreadMethod::Repeat => Extend::Repeat,
    }
}

fn to_paint(paint: &usvg::Paint, opacity: f32) -> Option<(PaintType, Affine)> {
    match paint {
        usvg::Paint::Color(c) => Some((PaintType::Solid(to_color(*c, opacity)), Affine::IDENTITY)),
        usvg::Paint::LinearGradient(grad) => {
            let gradient = Gradient::new_linear(
                Point::new(f64::from(grad.x1()), f64::from(grad.y1())),
                Point::new(f64::from(grad.x2()), f64::from(grad.y2())),
            )
            .with_extend(to_extend(grad.spread_method()))
            .with_stops(to_stops(grad.stops(), opacity));
            Some((PaintType::Gradient(gradient), to_affine(grad.transform())))
        }
        usvg::Paint::RadialGradient(grad) => {
            let gradient = Gradient::new_two_point_radial(
                Point::new(f64::from(grad.fx()), f64::from(grad.fy())),
                0.0,
                Point::new(f64::from(grad.cx()), f64::from(grad.cy())),
                grad.r().get(),
            )
            .with_extend(to_extend(grad.spread_method()))
            .with_stops(to_stops(grad.stops(), opacity));
            Some((PaintType::Gradient(gradient), to_affine(grad.transform())))
        }
        usvg::Paint::Pattern(_) => None,
    }
}

fn to_blend_mode(mode: usvg::BlendMode) -> BlendMode {
    let mix = match mode {
        usvg::BlendMode::Normal => Mix::Normal,
        usvg::BlendMode::Multiply => Mix::Multiply,
        usvg::BlendMode::Screen => Mix::Screen,
        usvg::BlendMode::Overlay => Mix::Overlay,
        usvg::BlendMode::Darken => Mix::Darken,
        usvg::BlendMode::Lighten => Mix::Lighten,
        usvg::BlendMode::ColorDodge => Mix::ColorDodge,
        usvg::BlendMode::ColorBurn => Mix::ColorBurn,
        usvg::BlendMode::HardLight => Mix::HardLight,
        usvg::BlendMode::SoftLight => Mix::SoftLight,
        usvg::BlendMode::Difference => Mix::Difference,
        usvg::BlendMode::Exclusion => Mix::Exclusion,
        usvg::BlendMode::Hue => Mix::Hue,
        usvg::BlendMode::Saturation => Mix::Saturation,
        usvg::BlendMode::Color => Mix::Color,
        usvg::BlendMode::Luminosity => Mix::Luminosity,
        usvg::BlendMode::PlusLighter => return BlendMode::new(Mix::Normal, Compose::Plus),
    };
    BlendMode::new(mix, Compose::SrcOver)
}
