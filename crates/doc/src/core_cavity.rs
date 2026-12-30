//! Core and Cavity: the two halves of a mold round a part (`FeatureKind::CoreCavity`, #34016).
//!
//! A stock box round the part is cut in two at a flat parting plane, and the part is cut out of
//! both halves. The cavity is the half the pull points to, the core is the other one; the part
//! itself is left as it is. With a shrinkage the part's shape in the mold is that much larger,
//! about the middle of the part on the parting plane, so the parting line stays in the plane.
//!
//! Each half leaves the part along the pull, the cavity with it and the core against it. A face
//! of the part that leans back against the way its half leaves is held by that half: the mold is
//! still made, and the feature's warning names the face.
//!
//! What fills a hollow of the part that is open only at the parting plane (a lid or a box
//! standing on it) touches nothing of the half on its own side. It stands on the other half, so
//! it belongs to that one and leaves the part with it.
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_PI_2;

use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel as kernel;
use solidcraft_kernel::BoolOp;
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::history::FaceOrigin;
use solidcraft_kernel::pull_side::{Catch, Lie, NormalsPast, Pull, Shape};
use solidcraft_kernel::{FaceSurface, face_surface};

use crate::eval::{body_world, construction_planes_in_frame, half_traced, rebuild_stopped, square_to_axes, unique_body_name, val};
use crate::expr::{Kind, Value};
use crate::lineage::{Lineage, Traced};
use crate::parting_draft::from_face;
use crate::{Dir, DocError, Document, Expr, Feature, ModelBody, ModelState, PlaneRef, Position, Result};

/// How far past square to the pull a face may lean before it counts as held: 0.01°, the same as
/// Parting Draft's.
const HELD_SLACK: f64 = 0.01 * std::f64::consts::PI / 180.0;
/// The least sine of the angle between the pull and the parting plane.
const LEAST_CROSSING: f64 = 1e-3;
/// The most shrinkage, in percent. Plastics shrink by up to about 5%.
const MOST_SHRINKAGE: f64 = 50.0;
/// The most faces a warning names.
const NAMED_FACES: usize = 6;

/// The feature's fields, as `FeatureKind::CoreCavity` keeps them.
pub(crate) struct Inputs<'a> {
    pub body: &'a crate::BodyName,
    pub plane: &'a PlaneRef,
    pub pull: Option<&'a Dir>,
    pub flip: bool,
    pub margin: &'a Expr,
    pub margins: Option<&'a [Expr; 6]>,
    pub corners: Option<&'a [Position; 2]>,
    pub shrinkage: Option<&'a Expr>,
}

fn refused(why: impl Into<String>) -> DocError {
    DocError::Invalid(format!("Core and Cavity: {}", why.into()))
}

pub(crate) fn evaluate(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &mut ModelState,
    f: &Feature,
    inputs: &Inputs<'_>,
    warning: &mut Option<String>,
) -> Result<()> {
    let body = inputs.body;
    let mb = st.body(body).cloned().ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    if mb.body.is_mesh() || mb.body.is_surface() {
        return Err(refused(format!("`{body}` must be a solid body")));
    }
    // The part as this feature's component sees it.
    let own = doc.component_transform(f.component);
    let world = body_world(doc, &mb);
    let part = if world == own {
        mb
    } else {
        let back = crate::mat_inverse(&own).ok_or_else(|| refused(format!("component {}'s placement cannot be inverted", f.component)))?;
        st.body_in_frame(&mb, &crate::mat_mul(&back, &world))?
    };

    let framed = construction_planes_in_frame(doc, st, f.component, inputs.plane)?;
    let plane = square_to_axes(&doc.resolve_plane_in(vals, &framed, 0, f.component, Some(st))?);
    let normal = plane.normal();
    let pull = match inputs.pull {
        Some(d) => crate::unit_direction(d.0).ok_or_else(|| refused("the pull needs a direction"))?,
        None => normal,
    };
    let pull = if inputs.flip { -pull } else { pull };
    let crossing = kernel::form_maths::component_along(pull, normal);
    if !(crossing.abs() >= LEAST_CROSSING) {
        return Err(refused("the pull runs along the parting plane, so the halves cannot come apart: pick another plane or pull"));
    }
    let cavity_side = crossing > 0.0;

    let percent = inputs.shrinkage.map_or(Ok(0.0), |e| val(vals, e, Kind::Unitless))?;
    if !(0.0..=MOST_SHRINKAGE).contains(&percent) {
        return Err(refused(format!("the shrinkage must be from 0 to {MOST_SHRINKAGE} percent, not {percent}")));
    }
    let molded = if percent > 0.0 {
        let bounds = part.body.exact_bounds()?;
        let middle = (bounds.min + bounds.max) * 0.5;
        let fixed = middle - normal * plane.height(middle);
        let k = 1.0 + percent / 100.0;
        let grown = kernel::affine::scaling_along(fixed.into(), [k, k, k], None);
        Traced::step(kernel::transform_matrix(&part.body, grown)?, &[&part.traced()])
    } else {
        part.traced()
    };

    let stock = crate::lineage::numbered_tool(stock_box(vals, inputs, &molded.body)?);
    let mut halves = Vec::with_capacity(2);
    for (what, side) in [("core", !cavity_side), ("cavity", cavity_side)] {
        let half = half_traced(&stock, &plane, side)?
            .ok_or_else(|| refused(format!("the parting plane leaves no stock for the {what}: move the plane or make the stock larger")))?;
        // A half the part does not reach into stays a plain block.
        let half = if kernel::half_space(&molded.body, &plane, side)?.0.is_none() {
            half
        } else {
            let cut = kernel::boolean(&half.body, &molded.body, BoolOp::Cut)?
                .ok_or_else(|| refused(format!("the part leaves nothing of the {what}: make the stock larger")))?;
            Traced::step(cut, &[&half, &molded])
        };
        halves.push(half);
    }
    let room = molded.body.exact_bounds()?;
    let mut halves: Vec<Half> = halves.into_iter().map(|half| Half::of(half, room)).collect::<Result<_>>()?;
    if let [core, cavity] = halves.as_mut_slice() {
        hand_over(core, cavity)?;
        hand_over(cavity, core)?;
    }
    // The faces of the part each half handed over, by the part's own face order.
    let grown = (percent > 0.0).then_some(&molded.body);
    let handed: Vec<BTreeSet<usize>> = halves.iter().map(|half| half.handed_faces(grown)).collect();
    let halves = halves.into_iter().map(Half::whole).collect::<Result<Vec<_>>>()?;
    let halves: Vec<(&str, Traced)> = ["core", "cavity"].into_iter().zip(halves).collect();

    let mut notes = Vec::new();
    for (what, half) in &halves {
        let pieces = half.body.lumps()?.len();
        if pieces > 1 {
            notes.push(format!("the {what} comes out in {pieces} separate pieces"));
        }
    }
    let mut found = [Held::default(), Held::default()];
    for (own, side) in [!cavity_side, cavity_side].into_iter().enumerate() {
        let away = if side == cavity_side { pull } else { -pull };
        let none = BTreeSet::new();
        held_faces(&part, &plane, side, away, handed.get(own).unwrap_or(&none), own, &mut found)?;
    }
    for (what, found) in ["core", "cavity"].into_iter().zip(&found) {
        if !found.held.is_empty() {
            notes.push(format!("this pull cannot release the part from the {what}: {} (undercut)", listed(&found.held)));
        }
        if !found.unknown.is_empty() {
            notes.push(format!("not known whether the {what} releases {}", listed(&found.unknown)));
        }
    }
    if !notes.is_empty() {
        *warning = Some(format!("Core and Cavity: {}", notes.join("; ")));
    }

    for (k, ((_, half), default)) in halves.into_iter().zip(["Core", "Cavity"]).enumerate() {
        let asked = f.body_names.get(k).map(|n| n.trim()).filter(|n| !n.is_empty()).unwrap_or(default);
        let name = unique_body_name(st, asked);
        st.bodies.push(ModelBody::traced_new(name, half, f.id));
    }
    Ok(())
}

/// The stock: the box between the given corners, or the part's exact box grown by the margins.
/// The part must lie inside it, clear of every side: a mold open at a side does not fill.
fn stock_box(vals: &BTreeMap<String, Value>, inputs: &Inputs<'_>, molded: &kernel::Body) -> Result<kernel::Body> {
    let part = molded.exact_bounds()?;
    let (min, max) = match inputs.corners {
        Some([a, b]) => (a.0.min(b.0), a.0.max(b.0)),
        None => {
            let all = val(vals, inputs.margin, Kind::Length)?;
            let side = |i: usize| inputs.margins.and_then(|m| m.get(i)).map_or(Ok(all), |e| val(vals, e, Kind::Length));
            (part.min - Vec3::new(side(0)?, side(2)?, side(4)?), part.max + Vec3::new(side(1)?, side(3)?, side(5)?))
        }
    };
    let clear = 1e-6 * (1.0 + molded.size());
    let (below, above) = (part.min - min, max - part.max);
    let sides = [("-X", below.x), ("+X", above.x), ("-Y", below.y), ("+Y", above.y), ("-Z", below.z), ("+Z", above.z)];
    let short: Vec<&str> = sides.iter().filter(|(_, room)| !(*room > clear)).map(|(name, _)| *name).collect();
    if !short.is_empty() {
        return Err(refused(format!("the stock must reach past the part on every side; it does not on {}", short.join(", "))));
    }
    Ok(kernel::box_solid(min, max)?)
}

/// One half of the mold in its pieces: the stock less the part on one side of the plane.
struct Half {
    /// The stock less the part, all its pieces, as the cut left it.
    cut: Traced,
    /// The piece that reaches the outside of the stock.
    outer: Traced,
    /// The pieces inside the part's own box: what fills its hollows.
    inner: Vec<Traced>,
    /// The inner pieces the other half took.
    handed: Vec<Traced>,
    /// Whether pieces came or went, so that `cut` is no longer the half.
    changed: bool,
}

impl Half {
    /// `cut` in its pieces; `room` is the part's box. The stock reaches past the part on every
    /// side, so all of it outside that box is one piece.
    fn of(cut: Traced, room: Aabb3) -> Result<Half> {
        let pieces = cut.body.lumps()?;
        if pieces.len() < 2 {
            return Ok(Half { outer: cut.clone(), cut, inner: Vec::new(), handed: Vec::new(), changed: false });
        }
        let lineages = Lineage::lumps(&cut.body, cut.lineage.as_ref(), &pieces);
        let slack = 1e-9 * (1.0 + cut.body.size());
        let (mut outer, mut inner) = (None, Vec::new());
        for (body, lineage) in pieces.into_iter().zip(lineages) {
            let b = body.exact_bounds()?;
            let (low, high) = (b.min - room.min, room.max - b.max);
            let inside = [low.x, low.y, low.z, high.x, high.y, high.z].into_iter().all(|gap| gap >= -slack);
            let piece = Traced { body, lineage, recipe: None };
            if inside || outer.is_some() { inner.push(piece) } else { outer = Some(piece) }
        }
        let outer = outer.ok_or_else(|| refused("the part cuts the stock apart: make the stock larger"))?;
        Ok(Half { cut, outer, inner, handed: Vec::new(), changed: false })
    }

    /// The part's faces that the pieces handed over lie against. `grown`: the part's shape with
    /// its shrinkage, where that is a body of its own.
    fn handed_faces(&self, grown: Option<&kernel::Body>) -> BTreeSet<usize> {
        let of_part = |piece: &kernel::Body, k: usize| {
            let face = from_face(self.cut.body.history(), from_face(piece.history(), k, 0)?, 1)?;
            grown.map_or(Some(face), |grown| from_face(grown.history(), face, 0))
        };
        self.handed.iter().flat_map(|piece| (0..piece.body.face_count()).filter_map(|k| of_part(&piece.body, k))).collect()
    }

    /// The half as one body.
    fn whole(self) -> Result<Traced> {
        if !self.changed {
            return Ok(self.cut);
        }
        let mut whole = self.outer;
        for piece in &self.inner {
            let joined =
                kernel::boolean(&whole.body, &piece.body, BoolOp::Union)?.ok_or_else(|| refused("joining the pieces of a half left nothing"))?;
            whole = Traced::step(joined, &[&whole, piece]);
        }
        Ok(whole)
    }
}

/// Gives `to` the inner pieces of `from` that stand on it: those that become one piece with its
/// outer one. A piece in a closed hollow stands on nothing and stays.
fn hand_over(from: &mut Half, to: &mut Half) -> Result<()> {
    for piece in std::mem::take(&mut from.inner) {
        let joined = match kernel::boolean(&to.outer.body, &piece.body, BoolOp::Union).map_err(DocError::from) {
            Ok(joined) => joined,
            Err(e) if rebuild_stopped(&e) => return Err(e),
            Err(_) => None,
        };
        match joined {
            Some(joined) if joined.lumps()?.len() == 1 => {
                to.outer = Traced::step(joined, &[&to.outer, &piece]);
                (from.changed, to.changed) = (true, true);
                from.handed.push(piece);
            }
            _ => from.inner.push(piece),
        }
    }
    Ok(())
}

/// Faces of the part by name: those a half holds, and those not known.
#[derive(Default)]
struct Held {
    held: BTreeSet<String>,
    unknown: BTreeSet<String>,
}

/// Adds to `found` (the core's and the cavity's, `own` the one on this `side` of the parting
/// plane) the faces of `part` on that side that hold a half when it leaves: the half there along
/// `away`, and the other one, against it, at the faces of the pieces it was `handed`. A half
/// runs into the part exactly where the part's outward normal points against its move. The part
/// is cut at the plane first, so a face that crosses it is judged on each side alone.
fn held_faces(part: &ModelBody, plane: &Plane, side: bool, away: Vec3, handed: &BTreeSet<usize>, own: usize, found: &mut [Held; 2]) -> Result<()> {
    let (Some(piece), _) = kernel::half_space(&part.body, plane, side)? else { return Ok(()) };
    let on_plane = 1e-7 * (1.0 + piece.size());
    // Where the part meets the plane, the half does not touch it from the other side.
    let square = kernel::pull_side_facts(&piece, &Pull { origin: plane.origin, direction: plane.normal(), on_plane })?;
    let in_plane = |k: usize| {
        square.get(k).is_some_and(|f| f.lie == Lie::Across) && piece.planar_face(k).is_some_and(|p| plane.height(p.origin).abs() <= on_plane)
    };
    let source = |k: usize| {
        piece.history().and_then(|h| h.faces.get(k)).and_then(|p| {
            p.origins.iter().find_map(|o| match *o {
                FaceOrigin::Face { operand: 0, face } => Some(face),
                _ => None,
            })
        })
    };
    let names = crate::naming::face_names(part);
    let name = |k: usize| source(k).and_then(|i| names.get(i)).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| "a face without a name".into());
    let is_handed = |k: usize| source(k).is_some_and(|face| handed.contains(&face));
    for (theirs, away) in [(false, away), (true, -away)] {
        let faces: Vec<usize> = (0..piece.face_count()).filter(|&k| is_handed(k) == theirs && !in_plane(k)).collect();
        if faces.is_empty() {
            continue;
        }
        let Some(found) = found.get_mut(if theirs { 1 - own } else { own }) else { continue };
        let pull = Pull { origin: plane.origin, direction: away, on_plane };
        let past = kernel::normals_past(&piece, &faces, &pull, FRAC_PI_2 + HELD_SLACK)?;
        // A proved range of normals can settle a face the search for a point could not: a round
        // wall across the pull faces both ways, and the search answers only for a face that
        // faces one.
        let facts = if past.contains(&NormalsPast::Unknown) { kernel::pull_side_facts(&piece, &pull)? } else { Vec::new() };
        for (i, &k) in faces.iter().enumerate() {
            let held = match past.get(i) {
                Some(NormalsPast::Nowhere) => Some(false),
                Some(NormalsPast::Somewhere { .. }) => Some(true),
                Some(NormalsPast::Unknown) | None => {
                    let fact = facts.get(k);
                    match fact.and_then(|f| f.normals) {
                        Some([_, most]) if most <= FRAC_PI_2 + HELD_SLACK => Some(false),
                        // On a cylinder or a cone the normal turns only with the way round, so
                        // the face reaches both ends of its range.
                        Some(_) if fact.is_some_and(|f| matches!(f.shape, Shape::Cylinder | Shape::Cone)) => Some(true),
                        // A whole turn of a cylinder faces every way round its axis, so no range
                        // is proved for it: a hole or a boss that runs across the pull.
                        None if fact.is_some_and(|f| f.shape == Shape::Cylinder && matches!(f.catch, Catch::Hole | Catch::FacesBack)) => Some(true),
                        _ => round_face_held(&piece, k, away),
                    }
                }
            };
            match held {
                Some(false) => {}
                Some(true) => {
                    found.held.insert(name(k));
                }
                None => {
                    found.unknown.insert(name(k));
                }
            }
        }
    }
    Ok(())
}

/// Whether face `k` of `piece` leans back against a move along `away`, for a face whose range of
/// normals does not say: the rounds and corners of a filleted part, a ball. `None` when the
/// kernel does not settle it.
fn round_face_held(piece: &kernel::Body, k: usize, away: Vec3) -> Option<bool> {
    if let Ok(Some([least, most])) = piece.face_normal_angle_interval_on_rounds(k, away) {
        if most <= FRAC_PI_2 + HELD_SLACK {
            return Some(false);
        }
        if least > FRAC_PI_2 + HELD_SLACK {
            return Some(true);
        }
    }
    let lean = |v: Vec3| kernel::form_maths::component_along(v, away);
    // Points of the face itself, with the normals of its exact surface: one that leans back is
    // proof. Four on each of eight lines leave no gap of a quarter turn on a ball.
    let samples = piece
        .with_trimmed_face(k, |face| {
            let [[u0, u1], _] = face.uv_bounds();
            let mut samples = Vec::new();
            for i in 0..8 {
                let u = u0 + (u1 - u0) * (f64::from(i) + 0.5) / 8.0;
                for [v0, v1] in face.v_spans(u).unwrap_or_default() {
                    samples.extend((0..4).filter_map(|j| face.sample([u, v0 + (v1 - v0) * (f64::from(j) + 0.5) / 4.0])));
                }
            }
            samples
        })
        .ok()
        .flatten()?;
    if samples.iter().any(|s| lean(s.normal.into()) < -HELD_SLACK) {
        return Some(true);
    }
    // On a ball the lean goes with the height over its centre. Its least is on the face's edges,
    // or at the ball's own end, and a face that holds the end holds the half ball round it,
    // which the points above would have found.
    let Some(FaceSurface::Sphere { center, radius }) = face_surface(piece, k) else { return None };
    let first = samples.first()?;
    let outward = lean_sense(first.normal.into(), Vec3::from(first.point) - center);
    let ends = piece.face_boundary_ends(&[k], away).ok().flatten()?;
    Some(ends.into_iter().any(|p| outward * lean(p - center) < -HELD_SLACK * radius))
}

/// 1 where a ball's face looks away from its centre, -1 where it looks at it.
fn lean_sense(normal: Vec3, from_centre: Vec3) -> f64 {
    kernel::form_maths::component_along(normal, from_centre).signum()
}

/// `F1:side:l2, F3:cap and 4 more`.
fn listed(names: &BTreeSet<String>) -> String {
    let shown: Vec<&str> = names.iter().take(NAMED_FACES).map(String::as_str).collect();
    match names.len().saturating_sub(shown.len()) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}
