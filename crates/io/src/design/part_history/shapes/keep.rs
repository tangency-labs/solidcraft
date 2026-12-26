//! Lower Partdown guesses and equations into native, editable constraints.
//! Maintain declaration order independently of how the solver orients loops.
use super::{Context, ExprId, ExprKind, Item, Kind, Result, Sketch, Vec2, arg, check, curves, positive};
use solidcraft_sketch::ConstraintKind as Constraint;
use std::collections::BTreeMap;

struct Entity {
    vertices: Vec<usize>,
    edges: Vec<usize>,
    circle: bool,
}
type Entities<'a> = BTreeMap<&'a str, Entity>;

fn guess(ctx: &mut Context<'_>, id: ExprId) -> Result<(f64, bool)> {
    match ctx.kind(id)? {
        ExprKind::Unary { op, operand } if op == "~" => Ok((ctx.eval.length(*operand)?, true)),
        _ => Ok((ctx.eval.length(id)?, false)),
    }
}

fn vertex(ctx: &mut Context<'_>, sk: &mut Sketch, id: ExprId) -> Result<usize> {
    let ExprKind::List(coords) = ctx.kind(id)? else { return Err("expected a point in constrained sketch".into()) };
    let [x, y] = coords.as_slice() else { return Err("expected two coordinates".into()) };
    let (x, free_x) = guess(ctx, *x)?;
    let (y, free_y) = guess(ctx, *y)?;
    let v = Vec2::new(x, y);
    let p = curves::point(sk, v)?;
    match (free_x, free_y) {
        (true, true) => {}
        (false, false) => sk.points[p].fixed = true,
        _ => {
            // A single free coordinate needs a reference point so that a
            // solver edit can move along the requested axis and only that axis.
            let q = curves::point(sk, v)?;
            sk.points[q].fixed = true;
            sk.points[q].construction = true;
            let hold = if free_x { Constraint::HorizontalPoints { p, q } } else { Constraint::VerticalPoints { p, q } };
            sk.add_constraint(hold, None).map_err(|e| e.to_string())?;
        }
    }
    Ok(p)
}

fn draw(ctx: &mut Context<'_>, sk: &mut Sketch, id: ExprId) -> Result<Entity> {
    let (name, args) = ctx.call(id)?;
    match name {
        "polygon" => {
            check(args, 1, &[])?;
            let ExprKind::List(points) = ctx.kind(args[0].value)? else { return Err("constrained polygon needs a list of points".into()) };
            if points.len() < 3 || sk.points.len() + points.len() > 512 {
                return Err("invalid or oversized constrained polygon".into());
            }
            let vertices = points.iter().map(|p| vertex(ctx, sk, *p)).collect::<Result<Vec<_>>>()?;
            let edges = (0..vertices.len())
                .map(|i| sk.add_line_pts(vertices[i], vertices[(i + 1) % vertices.len()], None).map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>>>()?;
            Ok(Entity { vertices, edges, circle: false })
        }
        "circle" => {
            check(args, 0, &["center", "d", "r"])?;
            let p = if let Some(c) = arg(args, "center") {
                vertex(ctx, sk, c)?
            } else {
                let p = curves::point(sk, Vec2::ZERO)?;
                sk.points[p].fixed = true;
                p
            };
            let (value, free) = match (arg(args, "d"), arg(args, "r")) {
                (Some(d), None) => {
                    let (d, free) = guess(ctx, d)?;
                    (d / 2., free)
                }
                (None, Some(r)) => guess(ctx, r)?,
                _ => return Err("circle needs a diameter or radius".into()),
            };
            let c = sk.add_circle(sk.points[p].pos, positive(value)?, Some(p), None).map_err(|e| e.to_string())?;
            if !free {
                sk.add_constraint(Constraint::Radius { c, value }, None).map_err(|e| e.to_string())?;
            }
            Ok(Entity { vertices: vec![p], edges: vec![c], circle: true })
        }
        _ => Err(format!("unsupported constrained shape {name}")),
    }
}

fn reference(ctx: &mut Context<'_>, entities: &Entities<'_>, id: ExprId, point: bool) -> Result<usize> {
    let (name, key, index) = match ctx.kind(id)? {
        ExprKind::Index { base, index } => {
            let ExprKind::Member { base, member } = ctx.kind(*base)? else { return Err("expected a sketch element".into()) };
            let value = ctx.eval.scalar(*index)?;
            if value.fract() != 0. || value < 0. {
                return Err("expected an element index".into());
            }
            (ctx.text(*base), member.as_str(), value as usize)
        }
        ExprKind::Member { base, member } => (ctx.text(*base), member.as_str(), 0),
        ExprKind::Name => (ctx.text(id), "", 0),
        _ => return Err("expected an edge or point".into()),
    };
    let entity = entities.get(name).ok_or_else(|| format!("unknown sketch entity {name}"))?;
    let list = match (point, key) {
        (true, "point" | "vertex") => &entity.vertices,
        (true, "center") if entity.circle => &entity.vertices,
        (false, "edge") => &entity.edges,
        (false, "") if entity.circle => &entity.edges,
        _ => return Err(format!("invalid constraint reference {}", ctx.text(id))),
    };
    list.get(index).copied().ok_or_else(|| format!("element index out of bounds in {}", ctx.text(id)))
}

fn equation(ctx: &mut Context<'_>, entities: &Entities<'_>, id: ExprId) -> Result<Constraint> {
    let (call, target) = match ctx.kind(id)? {
        ExprKind::Binary { left, op, right } if op == "==" => (*left, Some(*right)),
        _ => (id, None),
    };
    let (op, args) = ctx.call(call)?;
    let n = match op {
        "horizontal" | "vertical" | "length" | "radius" => 1,
        "parallel" | "perpendicular" | "tangent" | "equal" | "on" | "midpoint" | "distance" | "angle" => 2,
        "symmetric" => 3,
        _ => return Err(format!("unsupported keep relation {op}")),
    };
    check(args, n, &[])?;
    let dimensional = matches!(op, "length" | "radius" | "distance" | "angle");
    if dimensional != target.is_some() {
        return Err(format!("invalid keep equation for {op}"));
    }
    let value = match target {
        Some(t) if op == "angle" => ctx.eval.in_unit(t, "rad")?,
        Some(t) => ctx.eval.length(t)?,
        None => 0.,
    };
    let mut element = |i: usize, point| reference(ctx, entities, args[i].value, point);
    let a = element(0, matches!(op, "distance" | "on" | "midpoint" | "symmetric"))?;
    let b = if n > 1 { element(1, matches!(op, "distance" | "symmetric"))? } else { 0 };
    Ok(match op {
        "length" => Constraint::Length { l: a, value },
        "radius" => Constraint::Radius { c: a, value },
        "distance" => Constraint::Distance { p: a, q: b, value },
        "angle" => Constraint::Angle { a, b, value, flip: false },
        "horizontal" => Constraint::Horizontal { l: a },
        "vertical" => Constraint::Vertical { l: a },
        "parallel" => Constraint::Parallel { a, b },
        "perpendicular" => Constraint::Perpendicular { a, b },
        "tangent" => Constraint::Tangent { a, b },
        "equal" => Constraint::Equal { a, b },
        "on" => Constraint::PointOnCurve { p: a, c: b },
        "midpoint" => Constraint::Midpoint { p: a, l: b },
        "symmetric" => Constraint::Symmetric { p: a, q: b, l: element(2, false)? },
        _ => return Err(format!("unsupported keep relation {op}")),
    })
}

pub(super) fn solve(ctx: &mut Context<'_>, items: &[Item]) -> Result<Sketch> {
    if items.len() > 512 {
        return Err("too many items in constrained sketch".into());
    }
    let mut sk = Sketch::new();
    let mut names = Entities::new();
    for item in items {
        let [id] = item.values.as_slice() else { return Err("expected one constrained sketch expression".into()) };
        match item.kind {
            Kind::Entity => {
                if names.insert(&item.name, draw(ctx, &mut sk, *id)?).is_some() {
                    return Err("duplicate constrained entity".into());
                }
            }
            Kind::Keep => {
                let constraint = equation(ctx, &names, *id)?;
                let n = sk.constraints.len();
                sk.add_constraint(constraint, None).map_err(|e| e.to_string())?;
                if sk.constraints.len() == n {
                    return Err("duplicate keep constraint".into());
                }
            }
            _ => return Err("expected constrained sketch entity or keep".into()),
        }
    }
    let report = solidcraft_sketch::solve(&mut sk);
    if !report.ok() {
        return Err(format!("keep constraints not satisfied: {:?}", report.failing));
    }
    Ok(sk)
}
