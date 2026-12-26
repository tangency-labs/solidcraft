//! Face and edge queries on the current B-rep. A missing reference is an
//! error, never permission to try an arbitrary face or edge of another body.

use super::{Result, Selection, arguments, named};
use cad_geom::prelude::*;
use cad_values::Vec3;
use solidcraft_doc::{FacePick, Position, naming};
use solidcraft_kernel::{api::body_values::EdgeCurveKind, query::Query};
use solidscript_lab::{ExprId, ExprKind};
use std::collections::BTreeSet;

type Faces = BTreeSet<usize>;

pub(super) fn direction(side: &str) -> Option<Vec3> {
    match side {
        "top" => Some(Vec3::Z),
        "bottom" => Some(-Vec3::Z),
        "right" => Some(Vec3::X),
        "left" => Some(-Vec3::X),
        "front" => Some(-Vec3::Y),
        "back" => Some(Vec3::Y),
        _ => None,
    }
}

fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

impl Selection<'_> {
    pub(super) fn faces(&self, id: ExprId) -> Result<Faces> {
        let mut result = Faces::new();
        let mut todo = vec![(id, None)];
        let mut count = 0;
        while let Some((id, near)) = todo.pop() {
            count += 1;
            if count > 256 {
                return Err("too many face terms".into());
            }
            match self.reader.kind(id)? {
                ExprKind::Binary { left, op, right } if op == "+" => {
                    todo.extend([(*left, near), (*right, near)]);
                }
                ExprKind::Group(child) => todo.push((*child, near)),
                ExprKind::Call { callee, args } => {
                    let ExprKind::Member { base, member } = self.reader.kind(*callee)? else { return Err("expected a face selector".into()) };
                    arguments(args, 1, &[])?;
                    match member.as_str() {
                        "near" if near.is_none() => todo.push((*base, Some(self.reader.point(args[0].value)?))),
                        "side" => result.extend(self.select(self.reader.text(*base)?, self.reader.text(args[0].value)?, near)?),
                        _ => return Err(format!("unsupported selector {member}")),
                    }
                }
                ExprKind::Member { base, member } => result.extend(self.select(self.reader.text(*base)?, member, near)?),
                ExprKind::Name => result.extend(self.select(self.reader.text(id)?, "", near)?),
                _ => return Err(format!("unsupported face expression {}", self.reader.text(id)?)),
            }
        }
        Ok(result)
    }

    fn select(&self, owner: &str, side: &str, near: Option<Vec3>) -> Result<Faces> {
        let body = &self.body.body;
        let feature = self.doc.features.iter().find(|f| f.name == owner).ok_or_else(|| format!("unknown feature {owner}"))?;
        // Native naming carries the generating feature through cuts, joins and blends.
        let prefix = format!("F{}:", feature.id);
        let single = owner == self.stock
            && self.doc.features.iter().all(|f| {
                f.id == feature.id
                    || matches!(
                        f.kind,
                        solidcraft_doc::FeatureKind::Sketch { .. }
                            | solidcraft_doc::FeatureKind::Move { .. }
                            | solidcraft_doc::FeatureKind::Scale { .. }
                    )
            });
        let names = (!single || matches!(side, "start" | "end" | "sides" | "walls" | "wall" | "floor")).then(|| naming::face_names(self.body));
        let mut candidates = Faces::new();
        let mut outer = f64::NEG_INFINITY;
        let mut levels = Vec::new();
        for face in 0..body.face_count() {
            let role = names.as_ref().and_then(|list| list.get(face)).and_then(|s| s.strip_prefix(&prefix));
            if !single && role.is_none() {
                continue;
            }
            let keep = match side {
                "" => true,
                "start" => role == Some("start") || role == Some("-z"),
                "end" => matches!(role, Some("end" | "+z" | "top" | "bottom")),
                "sides" | "walls" | "wall" => {
                    if role.is_some_and(|name| name.starts_with("side:") || name.contains(":side:") || name == "wall") {
                        true
                    } else if matches!(role, Some("top" | "bottom" | "start" | "end" | "bore:base")) {
                        false
                    } else {
                        body.face_square_level(face, Vec3::Z, Vec3::ZERO).map_err(|e| e.to_string())?.is_none()
                    }
                }
                "floor" => matches!(role, Some("floor" | "end" | "bore:base" | "bottom" | "top")),
                _ => {
                    let axis = direction(side).ok_or_else(|| format!("unsupported face selector {side}"))?;
                    let Some(level) = body.face_square_level(face, axis, Vec3::ZERO).map_err(|e| e.to_string())? else { continue };
                    let Some(normal) = body.face_plane_normal(face).map_err(|e| e.to_string())? else { continue };
                    if !xyz(axis).iter().zip(normal.value).any(|(&want, got)| want != 0. && want.signum() == got.signum()) {
                        continue;
                    }
                    outer = outer.max(level.level);
                    levels.push((face, level));
                    false
                }
            };
            if keep {
                candidates.insert(face);
            }
        }
        for (face, level) in levels {
            if near.is_some() || outer - level.level <= level.tolerance {
                candidates.insert(face);
            }
        }
        if candidates.is_empty() {
            return Err(format!("no matching faces for {owner}.{side}"));
        }
        if let Some(point) = near {
            let pairs: Vec<_> = candidates.iter().map(|&face| (face, xyz(point))).collect();
            let hits = body.closest_on_faces(&pairs).map_err(|e| e.to_string())?;
            let closest = candidates
                .iter()
                .zip(hits)
                .filter_map(|(&index, hit)| Some((index, hit?.distance)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .ok_or("could not resolve near point")?;
            return Ok(Faces::from([closest.0]));
        }
        Ok(candidates)
    }

    pub(super) fn face_picks(&self, id: ExprId) -> Result<Vec<FacePick>> {
        self.faces(id)?.into_iter().map(|i| self.body.body.point_inside_face(i).map(FacePick).map_err(|e| e.to_string())).collect()
    }

    pub(super) fn edges(&self, id: ExprId) -> Result<Vec<Position>> {
        let ExprKind::Call { callee, args } = self.reader.kind(id)? else { return Err("expected edges(...)".into()) };
        if self.reader.text(*callee)? != "edges" {
            return Err("expected edges(...)".into());
        }
        let n = args.iter().take_while(|a| a.label.is_none()).count();
        arguments(args, n, &["near"])?;
        let near = named(args, "near").map(|id| self.reader.point(id)).transpose()?;
        let mut sets = Vec::new();
        let mut filters = Vec::new();
        for arg in args.iter().take(n) {
            match self.reader.text(arg.value)? {
                flag @ ("vertical" | "horizontal" | "straight" | "circular" | "convex" | "concave") => filters.push(flag),
                _ if sets.len() < 2 => sets.push(self.faces(arg.value)?),
                _ => return Err("expected at most two groups of faces".into()),
            }
        }
        if sets.is_empty() && near.is_none() {
            return Err("edges needs faces or near:".into());
        }
        self.match_edges(&sets, &filters, near)
    }

    pub(super) fn match_edges(&self, sets: &[Faces], filters: &[&str], near: Option<Vec3>) -> Result<Vec<Position>> {
        let body = &self.body.body;
        let query = Query::of(body);
        let mut picks = Vec::new();
        let mut best = f64::INFINITY;
        for edge in 0..body.edge_count() {
            let adjacent = query.edge_faces(edge);
            let [a, b] = adjacent.as_slice() else { continue };
            if a == b {
                continue;
            }
            let matches = match sets {
                [one] => one.contains(a) || one.contains(b),
                [one, two] => one.contains(a) && two.contains(b) || one.contains(b) && two.contains(a),
                _ => true,
            };
            if !matches
                || !filters.iter().all(|&flag| match flag {
                    "vertical" => body.edge_line(edge).is_some_and(|l| l.direction.z.abs() >= 1. - 1e-10),
                    "horizontal" => body.edge_line(edge).is_some_and(|l| l.direction.z.abs() < 1e-10),
                    "straight" => body.edge_line(edge).is_some(),
                    "circular" => matches!(body.edge_curve_kind(edge), EdgeCurveKind::Circle { .. }),
                    "convex" | "concave" => query.sharp_edge_side(edge, 1e-8, body.tolerance()) == Some(flag == "convex"),
                    _ => false,
                })
            {
                continue;
            }
            let [lo, hi] = query.edge_interval(edge).ok_or("no edge interval")?;
            let (point, _) = query.edge_at(edge, lo.midpoint(hi)).ok_or("could not resolve an edge midpoint")?;
            if let Some(target) = near {
                let hit = body.closest_to_point(&[], &[edge], xyz(target)).map_err(|e| e.to_string())?.ok_or("could not measure edge")?;
                // On-edge points take precedence. Otherwise compare edge middles.
                let distance = if hit.distance <= body.tolerance() { 0. } else { target.dist(point) };
                if distance >= best {
                    continue;
                }
                picks.clear();
                best = distance;
            }
            picks.push(Position(point));
        }
        if picks.is_empty() {
            return Err("edge selector matched nothing".into());
        }
        Ok(picks)
    }
}
