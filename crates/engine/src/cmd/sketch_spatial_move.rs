//! World-axis Move/Copy of sketch geometry. In-plane motion keeps the normal
//! sketch constraint rules, and an off-plane curve keeps its exact geometry.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Value, json};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::affine::{self, Matrix};
use solidcraft_kernel::api::{Plane, Vec3, curves::Curve};
use solidcraft_sketch::{CurveKind, Sketch, Wire, WireCurve, WireSpace};

use super::{TOL, edit, move_copy_in_plane, reply, sketch_store};
use crate::cmd::sketch_3d::{inverse_owner_frame, join_in, move_drawn_points_checked, off_traces, trace_wires};
use crate::params::{bad, bool_, string_list};
use crate::schema::sketch_modify::{MoveResult, SpatialMoveParams};
use crate::{Result, Session};

const CMD: &str = "sketch.move";

/// Compose the world-axis rotations first, then apply the world translation.
/// The local map does the same operation in the sketch owner's coordinates.
fn matrices(s: &Session, p: &Value, args: SpatialMoveParams) -> Result<(Matrix, Matrix)> {
    let center = args.center.map_or(Vec3::ZERO, |p| p.0);
    let angles = args.rotation.map_or(Vec3::ZERO, |p| p.0);
    let offset = args.translate.map_or(Vec3::ZERO, |p| p.0);
    let turn = |axis: Vec3, deg: f64| affine::rotation(center.into(), axis.into(), deg.to_radians()).map_err(|e| bad(CMD, e.to_string()));
    let then = |a: &Matrix, b: &Matrix| affine::then(a, b).map_err(|e| bad(CMD, e.to_string()));
    let (x, y, z) = (turn(Vec3::X, angles.x)?, turn(Vec3::Y, angles.y)?, turn(Vec3::Z, angles.z)?);
    let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [offset.x, offset.y, offset.z, 1.0]];
    let world = then(&then(&then(&x, &y)?, &z)?, &shift)?;
    let inverse = inverse_owner_frame(s, p, CMD)?;
    let owner = affine::inverse(&inverse).map_err(|e| bad(CMD, e.to_string()))?;
    let local = then(&then(&owner, &world)?, &inverse)?;
    Ok((world, local))
}

fn carried(matrix: &Matrix, p: Vec3) -> Vec3 {
    let [x, y, z] = affine::apply_point(matrix, p.into());
    Vec3::new(x, y, z)
}

/// A half turn about a line in the plane reverses the normal. It is not an
/// in-plane turn, even if the moved points happen to stay in the plane.
fn in_plane(plane: Plane, local: &Matrix) -> Option<([f64; 2], f64)> {
    if solidcraft_doc::is_identity(local) {
        return Some(([0.0; 2], 0.0));
    }
    if plane.height(carried(local, plane.origin)).abs() >= TOL {
        return None;
    }
    let (_, offset) = affine::projection_motion(&solidcraft_doc::IDENTITY, local, plane.origin.into(), plane.x.into(), plane.y.into())?;
    let turned_x = solidcraft_doc::apply_vector(local, plane.x);
    let turn = affine::signed_unit_angle(plane.normal().into(), plane.x.into(), turned_x.into()).ok()?;
    Some((offset, turn.to_degrees()))
}

pub(super) fn run(s: &mut Session, p: &Value, args: SpatialMoveParams) -> Result<Value> {
    if s.sheet_sketching() {
        return Err(bad(CMD, "world Move/Copy is only available in a model sketch"));
    }
    let (world, local) = matrices(s, p, args)?;
    let target = sketch_store::target(s, p, CMD)?;
    let plane = s.model.state().sketch(target).map(|ss| ss.plane).ok_or_else(|| bad(CMD, "the sketch has no plane"))?;
    let chosen = string_list(CMD, p, "entities")?;
    if chosen.is_empty() {
        return Err(bad(CMD, "`entities` must list sketch curves or points"));
    }
    let mut planar_reply = None;
    let mut chosen = chosen;
    if let Some((offset, turn)) = in_plane(plane, &local) {
        // Keep planar entities and their constraints in their original representation
        // even when the same selection also contains already-spatial geometry.
        let sk = sketch_store::read(&s.doc, target)?;
        let (drawn, planar): (Vec<_>, Vec<_>) =
            chosen.into_iter().partition(|id| sk.wire_index(id.split_once('@').map_or(id.as_str(), |(w, _)| w)).is_some());
        if !planar.is_empty() {
            let mut legacy = p.clone();
            if let Some(fields) = legacy.as_object_mut() {
                fields.remove("spatial");
                fields.insert("entities".into(), json!(planar));
                fields.insert("translate".into(), json!(offset));
                fields.insert("angle".into(), json!(turn));
            }
            planar_reply = Some(move_copy_in_plane(s, &legacy)?);
        }
        chosen = drawn;
    }
    if chosen.is_empty() {
        let mut result = planar_reply.ok_or_else(|| bad(CMD, "no sketch curves or points to move"))?;
        add_spatial_reply(&mut result, &[], &[], &[], None);
        return Ok(result);
    }
    let copy = bool_(p, "copy").unwrap_or(false);
    let ((out, promoted, released), info) = edit(s, p, CMD, false, |sk, doc| {
        let picks = Picks::read(sk, plane, &chosen, copy)?;
        let out = picks.apply(sk, doc, target, &world, &local, copy)?;
        sk.view.three_d = true;
        sk.validate_wires()?;
        Ok(out)
    })?;
    s.doc_mut().prune_model_params();
    if let Some(mut result) = planar_reply {
        add_spatial_reply(&mut result, &out, &promoted, &released, Some(info));
        return Ok(result);
    }
    reply(
        CMD,
        MoveResult {
            curves: out,
            promoted: Some(promoted),
            removed_constraints: Some(released.len()),
            released,
            added: Vec::new(),
            sketch: info,
            created: None,
            warning: None,
            param_warnings: Vec::new(),
        },
    )
}

/// Combine the legacy planar command's typed reply with the drawn picks from
/// the same undo step. The solver info is from the final edit, when there is one.
fn add_spatial_reply(result: &mut Value, curves: &[String], promoted: &[String], released: &[Value], info: Option<Value>) {
    if let Some(curve_ids) = result.get_mut("curves").and_then(Value::as_array_mut) {
        curve_ids.extend(curves.iter().map(|id| json!(id)));
    }
    let removed = result.get_mut("released").and_then(Value::as_array_mut).map_or(0, |all| {
        all.extend_from_slice(released);
        all.len()
    });
    if let Some(fields) = result.as_object_mut() {
        fields.insert("promoted".into(), json!(promoted));
        fields.insert("removed_constraints".into(), json!(removed));
        if let Some(info) = info {
            fields.insert("sketch".into(), info);
        }
    }
}

#[derive(Default)]
struct Picks {
    curves: Vec<usize>,
    points: Vec<String>,
    promoted: Vec<Wire>,
    whole_wires: Vec<Wire>,
    subpoints: Vec<(String, usize)>,
}

impl Picks {
    fn read(sk: &Sketch, plane: Plane, chosen: &[String], copy: bool) -> Result<Self> {
        let mut out = Self::default();
        let mut selected = BTreeSet::new();
        let mut points = Vec::new();
        for id in chosen {
            if !selected.insert(id.as_str()) {
                continue;
            }
            if let Some(ci) = sk.curve_index(id) {
                out.curves.push(ci);
                out.promoted.push(promote_curve(sk, ci, id, plane, copy)?);
            } else if let Some(wire) = sk.wire_index(id).and_then(|i| sk.wires.get(i)) {
                if wire.link.is_some() {
                    return Err(bad(CMD, "linked 3D geometry cannot move or copy"));
                }
                if wire.exact.iter().any(|c| matches!(&c.curve, Curve::SurfaceIntersection { .. })) {
                    return Err(bad(CMD, "the selected wire has no movable exact spatial representation"));
                }
                // A tangent handle goes with its spline when both are picked.
                if !wire.handle_of.as_ref().is_some_and(|h| chosen.contains(&h.wire)) {
                    out.whole_wires.push(wire.clone());
                }
            } else if let Some((wire, index)) = id.split_once('@')
                && let Some(drawn) = sk.wire_index(wire).and_then(|i| sk.wires.get(i))
            {
                if copy {
                    return Err(bad(CMD, "not supported yet: copying drawn 3D points"));
                }
                let i =
                    index.parse::<usize>().ok().filter(|&i| i < drawn.fit.len()).ok_or_else(|| bad(CMD, format!("`{id}`: no such drawn point")))?;
                if drawn.link.is_some() {
                    return Err(bad(CMD, "linked 3D geometry cannot move or copy"));
                }
                if i > 0 && i < drawn.fit.len().saturating_sub(1) && sk.is_following_blend(wire) {
                    return Err(bad(CMD, format!("`{wire}` is a blend that follows its curves: its inner control points move with them")));
                }
                out.subpoints.push((wire.to_owned(), i));
            } else if let Some(pi) = sk.resolve_point(id) {
                if pi == 0 || (!copy && sk.point_locked(pi)) {
                    return Err(bad(CMD, "the sketch origin and fixed or projected points cannot move"));
                }
                points.push(pi);
            } else {
                return Err(bad(CMD, format!("unknown sketch entity `{id}`")));
            }
        }
        out.curves.sort_unstable();
        out.curves.dedup();
        points.sort_unstable();
        points.dedup();
        for pi in points {
            if out.curves.iter().any(|&ci| sk.curves.get(ci).is_some_and(|c| c.kind.uses(pi))) {
                continue;
            }
            if !copy && sk.curves.iter().any(|c| c.kind.uses(pi)) {
                return Err(bad(CMD, "select a point's curves to move their endpoints in 3D"));
            }
            let point = sk.points.get(pi).ok_or_else(|| bad(CMD, "a selected point is missing"))?;
            let at = plane.to_world(point.pos);
            out.points.push(point.id.clone());
            out.promoted.push(promoted_wire(point.id.clone(), vec![at], vec![at], Vec::new()));
        }
        Ok(out)
    }

    fn apply(
        self,
        sk: &mut Sketch,
        doc: &solidcraft_doc::Document,
        target: u64,
        world: &Matrix,
        local: &Matrix,
        copy: bool,
    ) -> Result<(Vec<String>, Vec<String>, Vec<Value>)> {
        let matrix = |space| if space == WireSpace::Component { local } else { world };
        let mut out = Vec::new();
        let mut promoted = Vec::new();
        let mut released = Vec::new();
        if !copy {
            let wire_ids = self.whole_wires.iter().map(|w| w.id.as_str()).chain(self.subpoints.iter().map(|(id, _)| id.as_str()));
            off_traces(doc, target, wire_ids, CMD)?;
            self.move_drawn(sk, matrix, &trace_wires(doc, target))?;
            let held: BTreeMap<_, _> = sk.constraints.iter().map(|c| (c.id.clone(), c.kind.name())).collect();
            sk.remove_curves(&self.curves);
            let points: Vec<_> = self.points.iter().filter_map(|id| sk.point_index(id)).collect();
            sk.remove_points(&points);
            let remain: BTreeSet<_> = sk.constraints.iter().map(|c| c.id.as_str()).collect();
            released.extend(held.into_iter().filter(|(id, _)| !remain.contains(id.as_str())).map(|(id, kind)| json!({"id":id,"kind":kind})));
            out.extend(self.whole_wires.iter().map(|w| w.id.clone()));
            for (id, _) in &self.subpoints {
                if !out.contains(id) {
                    out.push(id.clone());
                }
            }
        }
        let mut new = Vec::new();
        let new_curves = self.promoted.into_iter().map(|wire| (wire, true));
        let drawn_copies = self.whole_wires.into_iter().filter(|_| copy).map(|wire| (wire, false));
        for (mut wire, became_3d) in new_curves.chain(drawn_copies) {
            if copy {
                wire.id = sk.fresh(if wire.fit.len() == 1 && wire.exact.is_empty() { "q" } else { "w" })?;
                // A copy of a blend is a curve of its own: it follows no curves.
                wire.blend = None;
                // Its tangent handles are drawn again below; the copy of a handle alone is a line.
                wire.handle_of = None;
            }
            if became_3d {
                promoted.push(wire.id.clone());
            }
            out.push(wire.id.clone());
            if !wire.fit.is_empty() {
                new.push(wire.id.clone());
            }
            let transform = matrix(wire.space);
            carry_wire(&mut wire, transform);
            sk.wires.push(wire);
        }
        for id in &new {
            if sk.wires.iter().any(|w| w.id == *id && !w.handles.is_empty()) {
                sk.add_wire_handles(id)?;
            }
        }
        if !new.is_empty() {
            join_in(sk, doc, target, &new)?;
        }
        Ok((out, promoted, released))
    }

    /// Fit-point edits re-use the normal drawn-point operation so coincident
    /// endpoints, fixed points and held 3D constraints behave as they do in Move.
    /// A whole exact wire is carried as a rigid record. Its own points may participate
    /// in the batch, but refitting another exact curve from a shared point would make
    /// that curve's analytic record inconsistent.
    fn move_drawn<'a>(&self, sk: &mut Sketch, matrix: impl Fn(WireSpace) -> &'a Matrix, traces: &HashSet<&str>) -> Result<()> {
        let whole: BTreeSet<_> = self.whole_wires.iter().map(|w| w.id.as_str()).collect();
        let mut moves = Vec::new();
        let protected: Vec<_> = sk
            .wires
            .iter()
            .filter(|w| {
                !w.fit.is_empty() && w.link.is_none() && !whole.contains(w.id.as_str()) && (!w.exact.is_empty() || traces.contains(w.id.as_str()))
            })
            .collect();
        let mut push = |wire: &Wire, index: usize, from: Vec3| -> Result<()> {
            // The drawn-point operation also changes every fit point at the old
            // position, even the points of wires not present in the selection.
            let shared = protected
                .iter()
                .filter(|w| w.space == wire.space)
                .find(|w| w.fit.iter().any(|&at| solidcraft_kernel::points::point_distance(at.into(), from.into()).is_ok_and(|d| d.value < 1e-9)));
            if let Some(w) = shared {
                if traces.contains(w.id.as_str()) {
                    return Err(bad(CMD, "a selected point meets a generated motion trace that cannot be moved"));
                }
                return Err(bad(CMD, "select the whole exact 3D curve to move one of its points"));
            }
            moves.push((wire.id.clone(), index, carried(matrix(wire.space), from)));
            Ok(())
        };
        for wire in &self.whole_wires {
            for (i, &p) in wire.fit.iter().enumerate() {
                push(wire, i, p)?;
            }
            // A spline takes its tangent handles along.
            for line in sk.handle_lines(&wire.id).into_iter().filter_map(|i| sk.wires.get(i)).filter(|l| !whole.contains(l.id.as_str())) {
                if let Some(&end) = line.fit.get(1) {
                    push(line, 1, end)?;
                }
            }
        }
        for (id, i) in &self.subpoints {
            if whole.contains(id.as_str()) {
                continue;
            }
            let wire = sk.wire_index(id).and_then(|w| sk.wires.get(w)).ok_or_else(|| bad(CMD, "a selected 3D curve is missing"))?;
            let at = wire.fit.get(*i).copied().ok_or_else(|| bad(CMD, "a selected 3D point is missing"))?;
            push(wire, *i, at)?;
        }
        if !moves.is_empty() {
            move_drawn_points_checked(sk, CMD, &moves)?;
        }
        for wire in &self.whole_wires {
            if wire.fit.is_empty() || !wire.exact.is_empty() {
                let i = sk.wire_index(&wire.id).ok_or_else(|| bad(CMD, "a selected 3D curve is missing"))?;
                let slot = sk.wires.get_mut(i).ok_or_else(|| bad(CMD, "a selected 3D curve is missing"))?;
                let mut moved = wire.clone();
                carry_wire(&mut moved, matrix(wire.space));
                *slot = moved;
            }
        }
        Ok(())
    }
}

/// The exact pieces, not their preview polylines, define the new 3D geometry.
pub(in crate::cmd) fn promote_curve(sk: &Sketch, ci: usize, id: &str, plane: Plane, copy: bool) -> Result<Wire> {
    let c = sk.curves.get(ci).ok_or_else(|| bad(CMD, "a selected curve is missing"))?;
    let associated = sk.offsets.iter().any(|o| o.sources.iter().any(|(source, _)| source == id) || o.owns_output(id))
        || sk.freeform_offsets.iter().any(|o| o.source == id || o.output == id)
        || sk.patterns.iter().any(|pattern| pattern.contains(id))
        || sk.equations.iter().any(|equation| equation.curve == id);
    if (!copy && sk.curve_locked(ci)) || associated || c.link.is_some() || c.infinite || c.construction || c.centerline {
        return Err(bad(CMD, "3D Move/Copy needs ordinary unlinked curves: release links, offsets and patterns first"));
    }
    if !copy && c.kind.point_ids().iter().any(|&pi| pi != 0 && sk.point_locked(pi)) {
        return Err(bad(CMD, "fixed or projected geometry cannot move"));
    }
    let no_exact = || bad(CMD, "the selected curve has no exact spatial representation");
    let segments = sk.exact_segs(ci).or_else(|| (!c.kind.is_freeform()).then(|| sk.segs(ci))).ok_or_else(no_exact)?;
    let exact = segments
        .iter()
        .map(|segment| {
            solidcraft_kernel::sketch_record_curve(&plane, segment).map(|(curve, interval)| WireCurve { curve, interval }).ok_or_else(no_exact)
        })
        .collect::<Result<Vec<_>>>()?;
    if exact.is_empty() {
        return Err(no_exact());
    }
    if let [WireCurve { curve: Curve::Line { start, end }, .. }] = exact.as_slice()
        && matches!(c.kind, CurveKind::Line { .. })
    {
        // Drawn lines are exact through their two authored endpoints. A
        // second line record would become stale when Move refits an endpoint.
        let fit = vec![Vec3::from(*start), Vec3::from(*end)];
        return Ok(promoted_wire(id.to_owned(), fit.clone(), fit, Vec::new()));
    }
    let pts = sk.polyline(ci).into_iter().map(|point| plane.to_world(point)).collect();
    Ok(promoted_wire(id.to_owned(), pts, Vec::new(), exact))
}

fn promoted_wire(id: String, pts: Vec<Vec3>, fit: Vec<Vec3>, exact: Vec<WireCurve>) -> Wire {
    Wire {
        id,
        pts,
        fit,
        exact,
        space: WireSpace::Component,
        link: None,
        arc: None,
        control: None,
        ink_diameter: None,
        ink_color: None,
        blend: None,
        handles: Vec::new(),
        handle_of: None,
    }
}

fn carry_wire(wire: &mut Wire, matrix: &Matrix) {
    wire.map(|p| carried(matrix, p), |v| solidcraft_doc::apply_vector(matrix, v));
}
