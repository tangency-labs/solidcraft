//! Closed artwork uses SolidCraft's existing sketch readers. The only bytes
//! supplied to these readers are those of an explicitly packaged asset.
use super::{Context, MAX_SEGMENTS, Result, Shape, arg, check, need, positive, xy};
use crate::Geom2;
use cad_geom::{Aabb2, profile::Similarity2};
use cad_values::Vec2;
use solidcraft_sketch::{CurveKind, LinkGeom, LinkKind, LinkSource, Nurbs, Sketch, TextAlign, TextStyle};
use solidscript_lab::Argument;

fn curve(entity: Geom2) -> Option<LinkGeom> {
    Some(match entity {
        Geom2::Arc { c, a, b } => LinkGeom::Arc { c, a, b },
        Geom2::Line(a, b) => LinkGeom::Line(a, b),
        Geom2::Circle(c, r) => LinkGeom::Circle(c, r),
        Geom2::Ellipse { c, major, minor } => LinkGeom::Ellipse { c, major, minor },
        Geom2::Spline { pts, control, degree } => LinkGeom::Spline { pts, control, degree, periodic: false, nurbs: None },
        Geom2::Nurbs { pts, degree, knots, weights } => {
            LinkGeom::Spline { pts, degree, control: true, periodic: false, nurbs: Some(Nurbs { knots, weights }) }
        }
        Geom2::Conic { a, apex, b, rho } => LinkGeom::Conic { a, apex, b, rho },
        Geom2::Point(_) | Geom2::Text { .. } => return None,
    })
}

pub(super) fn import(ctx: &mut Context<'_>, args: &[Argument]) -> Result<Shape> {
    check(args, 1, &["width", "height", "scale", "at", "lines"])?;
    let path: String = serde_json::from_str(ctx.text(args[0].value)).map_err(|_| "expected a packaged artwork path")?;
    let bytes = ctx.source.assets.get(&path).ok_or_else(|| format!("missing packaged artwork {path}"))?;
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    let entities = if ext.eq_ignore_ascii_case("svg") {
        if arg(args, "lines").is_some_and(|id| ctx.text(id) != "true") {
            return Err("SVG fill compositing is unsupported, use lines: true for closed contours".into());
        }
        let svg = crate::decode_svg(bytes).map_err(|e| e.to_string())?;
        let drawing = crate::read_svg_drawing(&svg).map_err(|e| e.to_string())?;
        if !drawing.warnings.is_empty() {
            return Err("SVG contains unchecked curves".into());
        }
        drawing.geometry
    } else if ext.eq_ignore_ascii_case("dxf") {
        let dxf = crate::dxf_text_from_bytes(bytes).map_err(|e| e.to_string())?;
        crate::read_dxf(&dxf).map_err(|e| e.to_string())?
    } else {
        return Err("expected SVG or DXF artwork".into());
    };
    if entities.len() > MAX_SEGMENTS {
        return Err("too many artwork curves".into());
    }
    let geometry: Vec<_> = entities.into_iter().filter_map(curve).collect();
    // Retain shared endpoints using the native sketch import layout. The
    // package itself owns the source, so there is no external sketch link.
    let mut sketch = Sketch::new();
    let link = sketch.add_link(LinkKind::Include, LinkSource::Origin, &geometry).map_err(|e| e.to_string())?;
    sketch.break_link(&link).map_err(|e| e.to_string())?;
    let (min, max) = sketch.bounds().ok_or("empty artwork")?;
    let bounds = Aabb2 { min, max };
    let scale = match (arg(args, "width"), arg(args, "height"), arg(args, "scale")) {
        (Some(id), None, None) => ctx.eval.length(id)? / bounds.size().x,
        (None, Some(id), None) => ctx.eval.length(id)? / bounds.size().y,
        (None, None, Some(id)) => ctx.eval.scalar(id)?,
        (None, None, None) => 1.,
        _ => return Err("use only one of width:, height: or scale:".into()),
    };
    positive(scale)?;
    let shift = match arg(args, "at") {
        Some(id) => xy(ctx, id)? - bounds.center() * scale,
        None => Vec2::ZERO,
    };
    let map = Similarity2::new(scale, 0., shift).ok_or("invalid artwork placement")?;
    for p in sketch.points.iter_mut() {
        p.pos = map.apply(p.pos);
    }
    for curve in sketch.curves.iter_mut() {
        if let CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } = &mut curve.kind {
            *r *= scale;
        }
    }
    Ok(Shape::Native(Box::new(sketch)))
}

pub(super) fn text(ctx: &mut Context<'_>, args: &[Argument]) -> Result<Shape> {
    check(args, 1, &["font", "height", "at", "align", "italic"])?;
    // The embedded sans family is independent of installed fonts. No font
    // identifier supplied by a document may request a local path or file.
    if arg(args, "font").is_some_and(|id| ctx.text(id) != "sans") {
        return Err("native Partdown text currently supports font: sans".into());
    }
    let text: String = serde_json::from_str(ctx.text(args[0].value)).map_err(|_| "expected quoted lettering")?;
    let at = arg(args, "at").map(|id| xy(ctx, id)).transpose()?.unwrap_or(Vec2::ZERO);
    let height = positive(ctx.eval.length(need(args, "height")?)?)?;
    let align = match arg(args, "align").map(|id| ctx.text(id)) {
        Some("center") => TextAlign::Center,
        Some("right") => TextAlign::Right,
        Some("left") | None => TextAlign::Left,
        _ => return Err("expected left, center or right".into()),
    };
    let italic = match arg(args, "italic").map(|id| ctx.text(id)) {
        Some("true") => true,
        Some("false") | None => false,
        _ => return Err("expected italic: true or false".into()),
    };
    let style = TextStyle { italic, align, ..Default::default() };
    let source = LinkSource::Text { text, at, height, style, angle: 0., font: None, color: None, exprs: Default::default() };
    let mut sketch = Sketch::new();
    let (curves, missing) = sketch.text_source_geometry_with_missing(&source).map_err(|e| e.to_string())?;
    if !missing.is_empty() || curves.len() > MAX_SEGMENTS {
        return Err("unsupported characters or too many text curves".into());
    }
    sketch.add_link(LinkKind::Text, source, &curves).map_err(|e| e.to_string())?;
    Ok(Shape::Native(Box::new(sketch)))
}
