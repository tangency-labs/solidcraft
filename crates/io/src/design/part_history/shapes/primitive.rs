use super::{Context, Result, Shape, TOL, arg, check, count, curves, need, positive, union, xy};
use cad_geom::{buffer, constraint, det, prelude::*, sketch};
use cad_values::{Loop2, Seg2, Vec2};
use solidcraft_sketch::{CurveKind, Sketch};
use solidscript_lab::{Argument, ExprId, ExprKind};
use std::f64::consts::{PI, TAU};

fn center(ctx: &mut Context<'_>, args: &[Argument]) -> Result<Vec2> {
    Ok(arg(args, "center").map(|id| xy(ctx, id)).transpose()?.unwrap_or(Vec2::ZERO))
}
fn turn(ctx: &mut Context<'_>, args: &[Argument]) -> Result<f64> {
    Ok(arg(args, "turn").map(|id| ctx.eval.in_unit(id, "rad")).transpose()?.unwrap_or(0.))
}
fn points(ctx: &mut Context<'_>, id: ExprId) -> Result<Vec<Vec2>> {
    Ok(ctx.eval.xy_points(id)?.into_iter().map(|[x, y]| Vec2::new(x, y)).collect())
}

fn polygon(ctx: &mut Context<'_>, mut vertices: Vec<Vec2>, corner: Option<ExprId>) -> Result<Shape> {
    if vertices.len() > 1 && vertices.first() == vertices.last() {
        vertices.pop();
    }
    let n = vertices.len();
    if n < 3 {
        return Err("expected at least three vertices".into());
    }
    let Some(corner) = corner else { return Ok(Shape::filled(Loop2::polygon(&vertices))) };
    let radii = if matches!(ctx.kind(corner)?, ExprKind::List(_)) { ctx.eval.values(corner, "mm")? } else { vec![ctx.eval.length(corner)?; n] };
    if radii.len() != n {
        return Err("expected one radius per corner".into());
    }
    let mut corners = Vec::with_capacity(n);
    for (i, &v) in vertices.iter().enumerate() {
        if radii[i] == 0. {
            corners.push((v, v, None));
            continue;
        }
        let prev = vertices[(i + n - 1) % n];
        let next = vertices[(i + 1) % n];
        let (arc, _) = constraint::values::corner_round_fit(v.extend(0.), prev.extend(0.), next.extend(0.), positive(radii[i])?)
            .map_err(|_| "corner does not fit")?;
        let [a, m, b] = arc.map(|p| Vec2::new(p.x, p.y));
        corners.push((a, b, Some(through(a, m, b)?)));
    }
    let mut segs = Vec::new();
    for (i, &(_, a, arc)) in corners.iter().enumerate() {
        if let Some(s) = arc {
            segs.push(s);
        }
        let j = (i + 1) % n;
        let b = corners[j].0;
        if a.dist(b) > TOL {
            if !sketch::runs_along(a, b, vertices[i], vertices[j], TOL) {
                return Err("adjacent rounds overlap".into());
            }
            segs.push(Seg2::Line { a, b });
        }
    }
    Ok(Shape::filled(Loop2 { segs }))
}

fn through(a: Vec2, m: Vec2, b: Vec2) -> Result<Seg2> {
    let arc = solidcraft_sketch::arc_from_3_points(a.extend(0.), m.extend(0.), b.extend(0.)).ok_or("invalid three-point arc")?;
    let center = Vec2::new(arc.center.x, arc.center.y);
    let start = (a - center).angle();
    let sweep = solidcraft_sketch::arc_sweep(&arc).copysign(arc.normal.z);
    Ok(Seg2::Arc { center, radius: arc.radius, start, sweep })
}

fn arc(ctx: &mut Context<'_>, a: Vec2, b: Vec2, args: &[Argument]) -> Result<Seg2> {
    check(args, 1, &["through", "center", "radius", "way"])?;
    if let Some(id) = arg(args, "through") {
        if args.len() != 2 {
            return Err("through: defines the complete arc".into());
        }
        return through(a, xy(ctx, id)?, b);
    }
    let sign = match ctx.text(need(args, "way")?) {
        "cw" => -1.,
        "ccw" => 1.,
        _ => return Err("expected cw or ccw".into()),
    };
    let center = match (arg(args, "center"), arg(args, "radius")) {
        (Some(id), None) => xy(ctx, id)?,
        (None, Some(id)) => {
            let radius = positive(ctx.eval.length(id)?)?;
            let mid = a.lerp(b, 0.5);
            let dir = sketch::line_direction(a, b).ok_or("zero-length arc chord")?.perp();
            let [left, right] = sketch::line_meets_circle(mid, dir, a, radius).ok_or("radius too small")?;
            if sketch::along(left - mid, dir) * sign > 0. { left } else { right }
        }
        _ => return Err("arc needs through:, center: or radius:".into()),
    };
    let radius = positive(a.dist(center))?;
    if (radius - b.dist(center)).abs() > TOL {
        return Err("arc points have different radii".into());
    }
    let start = (a - center).angle();
    let sweep = (((b - center).angle() - start) * sign).rem_euclid(TAU) * sign;
    Ok(Seg2::Arc { center, radius, start, sweep })
}

fn path(ctx: &mut Context<'_>, args: &[Argument]) -> Result<Shape> {
    check(args, args.len(), &[])?;
    let [start, rest @ ..] = args else { return Err("expected a path start".into()) };
    let start = xy(ctx, start.value)?;
    let mut last = start;
    let mut sk = Sketch::new();
    let first = curves::point(&mut sk, start)?;
    let mut from = first;
    for (i, piece) in rest.iter().enumerate() {
        let (name, args) = ctx.call(piece.value)?;
        let target = args.first().ok_or("expected path endpoint")?.value;
        let mut fit = match name {
            "spline" => {
                check(args, 1, &[])?;
                points(ctx, target)?
            }
            "line" | "arc" => vec![xy(ctx, target)?],
            _ => return Err(format!("unknown path segment {name}")),
        };
        let end = fit.pop().ok_or("empty path segment")?;
        let to = if i + 1 == rest.len() && start.dist(end) < TOL { first } else { curves::point(&mut sk, end)? };
        match name {
            "spline" => {
                let mut pts = vec![from];
                for v in fit {
                    pts.push(curves::point(&mut sk, v)?);
                }
                pts.push(to);
                curves::spline(&mut sk, pts, false, false, 3)?;
            }
            "arc" => curves::segment(&mut sk, &arc(ctx, last, end, args)?, from, to)?,
            _ => {
                check(args, 1, &[])?;
                sk.add_line_pts(from, to, None).map_err(|e| e.to_string())?;
            }
        }
        from = to;
        last = end;
    }
    if from != first {
        sk.add_line_pts(from, first, None).map_err(|e| e.to_string())?;
    }
    Ok(Shape::Native(Box::new(sk)))
}

pub(super) fn shape(ctx: &mut Context<'_>, name: &str, args: &[Argument]) -> Result<Shape> {
    match name {
        "rect" => {
            check(args, 2, &["corner", "center", "turn"])?;
            let w = positive(ctx.eval.length(args[0].value)?)?;
            let h = positive(ctx.eval.length(args[1].value)?)?;
            let corner = arg(args, "corner");
            let shape = if let Some(id) = corner
                && matches!(ctx.kind(id)?, ExprKind::List(_))
            {
                let rect = buffer::rounded_rectangle(w, h, 0.).map_err(|_| "invalid rectangle")?;
                polygon(ctx, rect.segs.iter().map(|s| s.start()).collect(), corner)?
            } else {
                let r = corner.map(|id| ctx.eval.length(id)).transpose()?.unwrap_or(0.);
                Shape::filled(buffer::rounded_rectangle(w, h, r).map_err(|_| "invalid rectangle or corner radius")?)
            };
            shape.transform(turn(ctx, args)?, center(ctx, args)?)
        }
        "circle" => {
            check(args, 0, &["d", "r", "center"])?;
            let r = match (arg(args, "d"), arg(args, "r")) {
                (Some(id), None) => ctx.eval.length(id)? / 2.,
                (None, Some(id)) => ctx.eval.length(id)?,
                _ => return Err("circle needs either d: or r:".into()),
            };
            Ok(Shape::filled(Loop2::circle(center(ctx, args)?, positive(r)?)))
        }
        "ellipse" => {
            check(args, 2, &["center", "turn"])?;
            let a = positive(ctx.eval.length(args[0].value)?)? / 2.;
            let b = positive(ctx.eval.length(args[1].value)?)? / 2.;
            let mut sk = Sketch::new();
            let c = curves::point(&mut sk, Vec2::ZERO)?;
            let m = curves::point(&mut sk, if a >= b { Vec2::new(a, 0.) } else { Vec2::new(0., b) })?;
            sk.add_curve(CurveKind::Ellipse { c, m, r: a.min(b) }, None).map_err(|e| e.to_string())?;
            Shape::Native(Box::new(sk)).transform(turn(ctx, args)?, center(ctx, args)?)
        }
        "slot" => {
            check(args, 0, &["from", "to", "width"])?;
            let a = xy(ctx, need(args, "from")?)?;
            let b = xy(ctx, need(args, "to")?)?;
            let r = positive(ctx.eval.length(need(args, "width")?)?)? / 2.;
            Ok(Shape::Regions(buffer::segment(&Seg2::Line { a, b }, r).map_err(|_| "invalid slot")?))
        }
        "stroke" => {
            check(args, 1, &["width"])?;
            let pts = points(ctx, args[0].value)?;
            let r = positive(ctx.eval.length(need(args, "width")?)?)? / 2.;
            let mut parts = vec![];
            for pair in pts.windows(2) {
                let seg = Seg2::Line { a: pair[0], b: pair[1] };
                parts.push(Shape::Regions(buffer::segment(&seg, r).map_err(|_| "invalid stroke")?));
            }
            union(parts)
        }
        "polygon" => {
            check(args, 1, &["corner"])?;
            let pts = points(ctx, args[0].value)?;
            polygon(ctx, pts, arg(args, "corner"))
        }
        "ngon" => {
            check(args, 1, &["across", "center", "turn", "corner"])?;
            let n = count(ctx, args[0].value, 3)?;
            let r = positive(ctx.eval.length(need(args, "across")?)?)? / (2. * det::cos(PI / n as f64));
            let vertices = (0..n).map(|i| Vec2::from_angle(TAU * i as f64 / n as f64) * r).collect();
            polygon(ctx, vertices, arg(args, "corner"))?.transform(turn(ctx, args)?, center(ctx, args)?)
        }
        "spline" => {
            check(args, 1, &[])?;
            let mut points = points(ctx, args[0].value)?;
            if points.first() == points.last() {
                points.pop();
            }
            if points.len() < 3 {
                return Err("expected at least three spline points".into());
            }
            let mut sk = Sketch::new();
            let mut pts = points.into_iter().map(|p| curves::point(&mut sk, p)).collect::<Result<Vec<_>>>()?;
            pts.push(pts[0]);
            curves::spline(&mut sk, pts, true, false, 3)?;
            Ok(Shape::Native(Box::new(sk)))
        }
        "import" => super::artwork::import(ctx, args),
        "text" => super::artwork::text(ctx, args),
        "path" => path(ctx, args),
        _ => Err(format!("unsupported shape {name}")),
    }
}
