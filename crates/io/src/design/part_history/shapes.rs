//! Lower a sketch expression to editable native curves. Unconsumed entities in
//! the same sketch contribute material. Named operands are local to that sketch.
mod artwork;
mod curves;
mod keep;
mod primitive;

use super::{Context, arg, need, validate as check};
use cad_geom::{
    prelude::*,
    profile::{ArcMap, Similarity2},
};
use cad_values::{Loop2, Region2, Vec2};
use solidcraft_doc::ProfileSel;
use solidcraft_kernel::{BoolOp, offset_planar_regions, planar_regions_boolean};
use solidcraft_sketch::Sketch;
use solidscript_lab::{Argument, ExprId, ExprKind, Item, Kind};
use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::TAU,
};

type Result<T> = std::result::Result<T, String>;
const MAX_SEGMENTS: usize = 8192;
const TOL: f64 = 1e-7;

enum Shape {
    Regions(Vec<Region2>),
    Native(Box<Sketch>),
}

fn positive(v: f64) -> Result<f64> {
    if !v.is_finite() || v <= 0. {
        return Err("expected a positive size".into());
    }
    Ok(v)
}

fn xy(ctx: &mut Context<'_>, id: ExprId) -> Result<Vec2> {
    let point = ctx.eval.point(id)?;
    let [u, v] = point.as_slice() else { return Err("expected a 2D point".into()) };
    Ok(Vec2::new(*u, *v))
}

fn count(ctx: &mut Context<'_>, id: ExprId, min: usize) -> Result<usize> {
    let n = ctx.eval.scalar(id)?;
    if n.fract() != 0. || n < min as f64 || n > 4096. {
        return Err(format!("expected a count between {min} and 4096"));
    }
    Ok(n as usize)
}

fn size(regions: &[Region2]) -> usize {
    regions.iter().flat_map(Region2::loops).map(|ring| ring.segs.len()).sum()
}

impl Shape {
    fn filled(outer: Loop2) -> Self {
        Self::Regions(vec![Region2 { outer: outer.ccw(), holes: vec![] }])
    }

    fn regions(self) -> Result<Vec<Region2>> {
        match self {
            Self::Regions(regions) => Ok(regions),
            Self::Native(sketch) => {
                let search = solidcraft_sketch::find_profiles_checked(&sketch);
                if search.incomplete || search.profiles.is_empty() {
                    return Err("expected complete closed profiles".into());
                }
                Ok(solidcraft_doc::material_profiles(&search.profiles, &[]).into_iter().map(|p| p.region.clone()).collect())
            }
        }
    }

    fn combine(self, other: Shape, operation: BoolOp) -> Result<Self> {
        let mut a = self.regions()?;
        let b = other.regions()?;
        if size(&a) + size(&b) > MAX_SEGMENTS {
            return Err("sketch expression produced too many segments".into());
        }
        if matches!(operation, BoolOp::Union) {
            let bounds = b.iter().map(Region2::bounds).collect::<Vec<_>>();
            if !a.iter().map(Region2::bounds).any(|x| bounds.iter().any(|y| x.overlaps(y))) {
                a.extend(b);
                return Ok(Self::Regions(a));
            }
        }
        let result = planar_regions_boolean(&a, &b, operation, TOL).map_err(|e| e.to_string())?;
        if result.is_empty() || size(&result) > MAX_SEGMENTS {
            return Err("empty or oversized sketch boolean".into());
        }
        Ok(Self::Regions(result))
    }

    fn transform(self, turn: f64, shift: Vec2) -> Result<Self> {
        let map = Similarity2::new(1., turn, shift).ok_or("invalid sketch transform")?;
        self.apply(|p| map.apply(p), false)
    }

    fn apply(mut self, map: impl Fn(Vec2) -> Vec2 + Copy, mirror: bool) -> Result<Self> {
        match &mut self {
            Self::Regions(regions) => {
                let arc = ArcMap::rigid(map);
                for r in regions {
                    for ring in std::iter::once(&mut r.outer).chain(&mut r.holes) {
                        for seg in &mut ring.segs {
                            *seg = seg.mapped(map, arc);
                        }
                        if mirror {
                            *ring = ring.reversed();
                        }
                    }
                }
            }
            Self::Native(sketch) => {
                while let Some(link) = sketch.links.last() {
                    let id = link.id.clone();
                    sketch.break_link(&id).map_err(|e| e.to_string())?;
                }
                for point in sketch.points.iter_mut() {
                    point.pos = map(point.pos);
                }
                if mirror {
                    for curve in sketch.curves.iter_mut() {
                        if let solidcraft_sketch::CurveKind::Arc { a, b, .. } = &mut curve.kind {
                            std::mem::swap(a, b);
                        }
                    }
                }
            }
        }
        Ok(self)
    }
}

fn union(mut shapes: Vec<Shape>) -> Result<Shape> {
    if shapes.is_empty() {
        return Err("no shapes in sketch".into());
    }
    // Pairwise joins keep generators balanced and avoid a deep recursive fold.
    while shapes.len() > 1 {
        let mut rest = shapes.into_iter();
        let mut next = Vec::new();
        while let Some(a) = rest.next() {
            next.push(if let Some(b) = rest.next() { a.combine(b, BoolOp::Union)? } else { a });
        }
        shapes = next;
    }
    shapes.pop().ok_or_else(|| "no sketch shape".into())
}

struct Scope<'a> {
    entities: BTreeMap<&'a str, ExprId>,
    formulas: BTreeMap<&'a str, (&'a [Argument], ExprId)>,
    budget: usize,
}

impl Scope<'_> {
    fn shape(&mut self, ctx: &mut Context<'_>, id: ExprId, depth: usize) -> Result<Shape> {
        if depth > 48 || self.budget == 0 {
            return Err("shape expression exceeds its work limit or is recursive".into());
        }
        self.budget -= 1;
        let expression = ctx.file.expressions.get(id).ok_or("missing sketch expression")?;
        let next = depth + 1;
        match &expression.kind {
            ExprKind::Group(child) => return self.shape(ctx, *child, next),
            ExprKind::Name => {
                let name = ctx.text(id);
                let &target = self.entities.get(name).ok_or_else(|| format!("unknown shape {name}"))?;
                if ctx.file.expressions[target].span.start >= expression.span.start {
                    return Err(format!("shape {name} must be defined before use"));
                }
                return self.shape(ctx, target, next);
            }
            ExprKind::Binary { left, op, right } => {
                let op = match op.as_str() {
                    "+" => BoolOp::Union,
                    "-" => BoolOp::Cut,
                    "&" => BoolOp::Intersect,
                    _ => return Err(format!("unsupported shape operator {op}")),
                };
                let lhs = self.shape(ctx, *left, next)?;
                return lhs.combine(self.shape(ctx, *right, next)?, op);
            }
            _ => {}
        }
        let (name, args) = ctx.call(id)?;
        if let Some(&(formal, body)) = self.formulas.get(name) {
            let checkpoint = ctx.eval.push_args(formal, args)?;
            let result = self.shape(ctx, body, next);
            ctx.eval.unbind(checkpoint);
            return result;
        }
        match name {
            "move" => {
                check(args, 1, &["by"])?;
                let p = xy(ctx, need(args, "by")?)?;
                self.shape(ctx, args[0].value, next)?.transform(0., p)
            }
            "turn" => {
                check(args, 2, &[])?;
                let angle = ctx.eval.in_unit(args[1].value, "rad")?;
                self.shape(ctx, args[0].value, next)?.transform(angle, Vec2::ZERO)
            }
            "mirror" => {
                check(args, 1, &["across", "at"])?;
                let axis = ctx.text(need(args, "across")?);
                let at = arg(args, "at").map(|id| ctx.eval.length(id)).transpose()?.unwrap_or(0.);
                let shape = self.shape(ctx, args[0].value, next)?;
                match axis {
                    "x" => shape.apply(|p| Vec2::new(p.x, 2. * at - p.y), true),
                    "y" => shape.apply(|p| Vec2::new(2. * at - p.x, p.y), true),
                    _ => Err("mirror expects across: x or y".into()),
                }
            }
            "offset" | "round" => {
                check(args, 2, &[])?;
                let d = ctx.eval.length(args[1].value)?;
                let mut regions = self.shape(ctx, args[0].value, next)?.regions()?;
                if name == "round" {
                    positive(d)?;
                    regions = offset_planar_regions(&regions, -d).map_err(|e| e.to_string())?;
                }
                let result = offset_planar_regions(&regions, d).map_err(|e| e.to_string())?;
                if result.is_empty() {
                    return Err("offset removed the whole shape".into());
                }
                Ok(Shape::Regions(result))
            }
            "repeat" | "spin" => {
                let transforms: Vec<_> = if name == "repeat" {
                    check(args, 1, &["at"])?;
                    ctx.eval.xy_points(need(args, "at")?)?.into_iter().map(|[x, y]| (0., Vec2::new(x, y))).collect()
                } else {
                    check(args, 1, &["count", "step"])?;
                    let n = count(ctx, need(args, "count")?, 1)?;
                    let step = arg(args, "step").map(|id| ctx.eval.in_unit(id, "rad")).transpose()?.unwrap_or(TAU / n as f64);
                    (0..n).map(|i| (step * i as f64, Vec2::ZERO)).collect()
                };
                let regions = self.shape(ctx, args[0].value, next)?.regions()?;
                if transforms.len().saturating_mul(size(&regions)) > MAX_SEGMENTS {
                    return Err("too many generated sketch segments".into());
                }
                let copies =
                    transforms.into_iter().map(|(turn, shift)| Shape::Regions(regions.clone()).transform(turn, shift)).collect::<Result<Vec<_>>>()?;
                union(copies)
            }
            _ => primitive::shape(ctx, name, args),
        }
    }
}

fn entities(items: &[Item], start: usize) -> Option<&[Item]> {
    items.iter().find(|item| item.kind == Kind::Sketch && item.span.contains(&start)).map(|s| s.children.as_slice())
}

/// Evaluate the last expression of a sketch, and every earlier entity not
/// consumed by a later expression. Inline profiles have just the single root.
pub(super) fn profile(ctx: &mut Context<'_>, id: ExprId) -> Result<(Sketch, ProfileSel)> {
    let start = ctx.file.expressions.get(id).ok_or("unknown shape")?.span.start;
    let def = ctx.file.definitions.iter().find(|d| d.span.contains(&start)).ok_or("shape outside definition")?;
    let mut scope = Scope { entities: BTreeMap::new(), formulas: BTreeMap::new(), budget: 4096 };
    for item in &def.items {
        if item.kind == Kind::Let
            && item.span.end <= start
            && let [value] = item.values.as_slice()
            && let Ok(("formula", args)) = ctx.call(*value)
            && let Some((_, formals)) = args.split_last()
        {
            scope.formulas.insert(item.name.as_str(), (formals, need(args, "is")?));
        }
    }
    let mut roots = vec![id];
    if let Some(items) = entities(&def.items, start) {
        if items.iter().any(|i| i.kind == Kind::Keep) {
            return Ok((keep::solve(ctx, items)?, ProfileSel::DrawnMaterial));
        }
        let mut used = BTreeSet::new();
        for item in items {
            let [root] = item.values.as_slice() else { return Err("expected one expression per sketch entity".into()) };
            if item.kind != Kind::Entity {
                return Err(format!("unsupported sketch item at byte {}", item.span.start));
            }
            for e in ctx.file.expressions.iter().take(*root + 1).rev().take_while(|e| e.span.start >= item.rhs.start) {
                if e.kind == ExprKind::Name
                    && let Some(name) = ctx.src.get(e.span.clone())
                    && scope.entities.contains_key(name)
                {
                    used.insert(name);
                }
            }
            scope.entities.insert(item.name.as_str(), *root);
        }
        roots = items.iter().filter(|i| !used.contains(i.name.as_str())).map(|i| i.values[0]).collect();
    }
    let mut shapes = vec![];
    let mut remaining = MAX_SEGMENTS;
    for root in roots {
        let shape = scope.shape(ctx, root, 0)?;
        let n = match &shape {
            Shape::Native(sketch) => sketch.curves.len(),
            Shape::Regions(r) => size(r),
        };
        remaining = remaining.checked_sub(n).ok_or("sketch curve limit exceeded")?;
        shapes.push(shape);
    }
    let sketch = match union(shapes)? {
        Shape::Native(s) => *s,
        Shape::Regions(regions) => curves::sketch(&regions)?,
    };
    Ok((sketch, ProfileSel::DrawnMaterial))
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::super::document;
    use solidcraft_doc::{FeatureKind, Model, part_source::PartSource};
    use std::f64::consts::PI;

    fn package(sketch: &str) -> PartSource {
        PartSource {
            root: format!(
                "partdown 3\npart \"Flange\" {{\n  let hub = formula(n, is: circle(d: n))\n  sketch plan on xy {{\n{sketch}\n  }}\n  pad = extrude(plan, 2 mm)\n}}"
            ),
            ..Default::default()
        }
    }

    fn volume(source: &PartSource) -> f64 {
        let doc = document(source).unwrap();
        assert!(matches!(doc.features[0].kind, FeatureKind::Sketch { .. }));
        let mut m = Model::new();
        m.evaluate(&doc);
        assert_eq!(m.results.iter().find_map(|r| r.error.as_ref()), None);
        m.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
    }

    #[test]
    fn formula_and_repeated_cutouts_are_consumed_by_the_final_outline() {
        let p = package("disc = hub(30 mm)\nports = spin(circle(d: 2 mm, center: [8 mm,0]), count: 5)\noutline = disc - ports");
        assert!((volume(&p) - 440. * PI).abs() < 1e-5);
    }

    #[test]
    fn adjacent_unused_shapes_both_add_material() {
        let p = package("tab = rect(20 mm, 10 mm)\nround = circle(r: 3 mm, center: [10 mm, 0])");
        assert!((volume(&p) - (400. + 9. * PI)).abs() < 1e-5);
    }

    #[test]
    fn analytic_profile_areas_survive_native_extrusion() {
        for (shape, area) in [
            ("slot(from: [0, 0], to: [16 mm, 0], width: 6 mm)", 96. + 9. * PI),
            ("path([0,0], line([8 mm,0]), arc([8 mm,6 mm], through: [11 mm,3 mm]), line([0,6 mm]))", 48. + 4.5 * PI),
            ("rect(12 mm, 18 mm, corner: 2 mm, turn: 30 deg)", 200. + 4. * PI),
            ("polygon([[0,0],[6 mm,0],[0,8 mm]])", 24.),
            ("ellipse(16 mm,8 mm)", 32. * PI),
            ("ngon(6, across: 10 mm)", 50. * 3_f64.sqrt()),
        ] {
            let v = volume(&package(&format!("section = {shape}")));
            assert!((v - 2. * area).abs() < 1e-4, "{shape} volume {v}");
        }
    }

    #[test]
    fn artwork_comes_from_the_package_and_accepts_one_size() {
        let mut p = package("badge = import(\"badge.svg\", width: 12 mm, at: [0,0], lines: true)");
        assert!(document(&p).is_err());
        p.assets.insert(
            "badge.svg".into(),
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect width="20" height="10"/></svg>"#
                .to_vec(),
        );
        assert!((volume(&p) - 144.).abs() < 1e-5);
        p.root = p.root.replace("width: 12 mm", "width: 12 mm, scale: 2");
        assert!(document(&p).is_err());
    }

    #[test]
    fn native_keep_solves_guesses_and_retains_dimensions() {
        let mut p = package("fin = polygon([[0, 0], [6 mm, 0], [~2 mm, ~3 mm]])\nkeep length(fin.edge[1]) == 5 mm\nkeep length(fin.edge[2]) == 5 mm");
        let doc = document(&p).unwrap();
        let FeatureKind::Sketch { sketch, .. } = &doc.features[0].kind else { panic!("missing sketch") };
        assert_eq!(sketch.constraints.len(), 2);
        assert!(sketch.points.iter().any(|p| p.fixed && p.pos.x == 6. && p.pos.y == 0.));
        assert!((volume(&p) - 24.).abs() < 1e-4);
        p.root = p.root.replace("5 mm", "2 mm");
        assert!(document(&p).is_err());
    }

    #[test]
    fn single_guessed_axis_and_circle_radius_solve() {
        let p = package("fin = polygon([[0,0],[6 mm,0],[0,~2 mm]])\nkeep length(fin.edge[1]) == 10 mm");
        assert!((volume(&p) - 48.).abs() < 1e-4);
        let p = package("cap = circle(r: ~3 mm)\nkeep radius(cap) == 4 mm");
        assert!((volume(&p) - 32. * PI).abs() < 1e-4);
    }

    #[test]
    fn sans_letters_use_editable_text_in_the_sketch() {
        let p = package("legend = text(\"HA\", height: 8 mm, font: sans, at: [0,0])");
        let doc = document(&p).unwrap();
        let FeatureKind::Sketch { sketch, .. } = &doc.features[0].kind else { panic!("missing sketch") };
        assert_eq!(sketch.links.len(), 1);
        assert!(volume(&p) > 0.);
        let mut implicit = p.clone();
        implicit.root = implicit.root.replace("font: sans, ", "");
        assert_eq!(volume(&implicit), volume(&p));
    }
}
