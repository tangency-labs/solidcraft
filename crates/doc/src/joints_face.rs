//! Joint origins on named faces: a face found by its persistent name gives its own plane or
//! cylinder (axis, radius, extent) directly, instead of searching again for the face nearest a
//! point (on a thin plate the face nearest a point on a hole's wall is often the plate's face).
//! A round origin's end is kept by the name of the face across the rim at that end, so it is the
//! same end after the design changes; an x reference keeps the origin's turn about its axis.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::eval::{CurveEval as _, RecordEval as _};

use cad_values::{Loop2, Plane, Vec2, Vec3};
use solidcraft_geom::Ring;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::{Body, CylinderFace, EdgeCurveKind};

use super::{FacePick, Snap, XRef, component_bodies};
use crate::history_names::Match;
use crate::{DocError, Document, IDENTITY, Mat, ModelBody, ModelState, Result, apply_point, apply_vector, mat_inverse, mat_mul};

/// A face found by its persistent name: its body, its index there, the point of it nearest the
/// pick (the component's coordinates) and the body's offset (a body moved in from another
/// component keeps its geometry where it was made; the offset places it).
pub(super) struct NamedFace<'a> {
    pub body: &'a ModelBody,
    pub face: usize,
    pub point: Vec3,
    pub offset: Mat,
    /// The faces of the pieces the named face is split into, `face` among them, when it was found
    /// as one of them; empty for a whole face.
    pub pieces: Vec<usize>,
    /// Found as the whole wall an older version's piece `name` is part of now, not by the name itself.
    pub whole_of_piece: bool,
}

fn gone(name: &str) -> DocError {
    DocError::Invalid(format!("joint origin: the face `{name}` no longer exists (edit the joint to pick again)"))
}

/// The face called `name` on the bodies of `component` nearest `pick` (an error when it is gone:
/// a joint must not quietly attach elsewhere). Each body is looked at in its own coordinates, and
/// the nearest of the faces the name finds is taken. Only the component's own bodies: the parts of one STEP import share their face names, and another
/// part's face of that name can lie nearer the pick than this part's own.
///
/// When a change split the face into pieces that keep its name (a slot cut across a linked part's
/// face), the piece the pick lies on stands for it, else the nearest piece when all of them lie on
/// one plane ([`crate::name_lookup::split_face_piece_on`], #32313).
///
/// Last, a hole's wall saved by a version that built it in pieces (`F13:bore:side:1`) is the one
/// round wall it is now, when the pick lies on it or the piece's name still tells the wall
/// ([`crate::name_lookup::recover_round_face`], #4407).
pub(super) fn named_face<'a>(doc: &Document, st: &'a ModelState, component: u64, pick: Vec3, name: &str) -> Result<NamedFace<'a>> {
    face_by_name(doc, st, component, pick, name).or_else(|error| {
        nearest_found(doc, st, component, pick, &|body, at| crate::name_lookup::recover_round_face(body, name, at))
            .map(|nf| NamedFace { whole_of_piece: true, ..nf })
            .ok_or(error)
    })
}

/// The nearest to `pick` of the faces `find` gives on the bodies of `component`, each looked at in
/// its own coordinates.
fn nearest_found<'a>(
    doc: &Document,
    st: &'a ModelState,
    component: u64,
    pick: Vec3,
    find: &dyn Fn(&ModelBody, Vec3) -> Option<(usize, Vec3)>,
) -> Option<NamedFace<'a>> {
    component_bodies(doc, st, component)
        .into_iter()
        .filter_map(|body| {
            let offset = doc.model_body_offset(body).copied().unwrap_or(IDENTITY);
            let (face, at) = find(body, apply_point(&mat_inverse(&offset)?, pick))?;
            let point = apply_point(&offset, at);
            Some((point.dist(pick), NamedFace { body, face, point, offset, pieces: Vec::new(), whole_of_piece: false }))
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, nf)| nf)
}

/// [`named_face`] by the name itself: the face that has it, or a piece of that face.
fn face_by_name<'a>(doc: &Document, st: &'a ModelState, component: u64, pick: Vec3, name: &str) -> Result<NamedFace<'a>> {
    if let Some(nf) = nearest_found(doc, st, component, pick, &|body, at| crate::naming::face_on_body(body, name, at)) {
        return Ok(nf);
    }
    if let Some(nf) = nearest_found(doc, st, component, pick, &|body, at| crate::name_lookup::split_face_piece_on(body, name, at)) {
        let pieces = crate::name_lookup::split_pieces_on(nf.body, name);
        return Ok(NamedFace { pieces, ..nf });
    }
    // On none of them (the face's body has gone to another component since): wherever the name
    // is now. Never silently resolve onto a different linked component's own bodies (e.g. after
    // single-placement `component.relink` when a face was not matched onto the new source).
    super::LOOKED_EVERYWHERE.with_borrow_mut(|owners| {
        owners.get_or_insert_default();
    });
    let hit = crate::name_lookup::locate_face(st, name, pick).ok_or_else(|| gone(name))?;
    let body = st.bodies.get(hit.body).ok_or_else(|| gone(name))?;
    if body.component != component
        && doc.model_body_component(body) == body.component
        && doc.links.get(&body.component).is_some_and(|l| l.feature == body.feature)
    {
        return Err(gone(name));
    }
    // Nor onto a body that used up the face's own, where a joint can move this part: a Combine built
    // with the part where the joint holds it would place the part in turn (#41925). A part that is held
    // in place stands where the Combine took it from, whatever the result is; so does the part a solve
    // with nothing grounded keeps still, where the result's place is its own.
    if !was_in_component(doc, st, component, body, name) && !held_in_place(doc, component) {
        let place = |component| doc.component_transform(component);
        if !kept_in_place(doc, st, component) || super::placement_moved(&place(component), &place(doc.model_body_component(body))) {
            return Err(gone(name));
        }
        super::FOUND_FOR_THIS_SOLVE.set(true);
    }
    // The body's own coordinates are its component's: seen from the side's component, the body is where the
    // design shows it (#41827).
    let owner = doc.model_body_component(body);
    super::LOOKED_EVERYWHERE.with_borrow_mut(|owners| owners.get_or_insert_default().push(owner));
    super::FOUND_ON_ANOTHER_PART.set(super::FOUND_ON_ANOTHER_PART.get() + 1);
    let own = doc.model_body_offset(body).copied().unwrap_or(IDENTITY);
    let offset = mat_mul(&seen_from(doc, component, owner).ok_or_else(|| gone(name))?, &own);
    if offset == IDENTITY {
        return Ok(NamedFace { body, face: hit.face, point: hit.point, offset, pieces: Vec::new(), whole_of_piece: false });
    }
    let inv = mat_inverse(&offset).ok_or_else(|| gone(name))?;
    let (face, at) = crate::naming::face_on_body(body, name, apply_point(&inv, pick)).ok_or_else(|| gone(name))?;
    Ok(NamedFace { body, face, point: apply_point(&offset, at), offset, pieces: Vec::new(), whole_of_piece: false })
}

/// The joints' sides and named origins of `doc`, each with the faces (`true`) and edges (`false`) it names
/// beside a point saved on them, and that point.
/// With the face that turns a side about its axis, where that was picked.
fn named_sides(doc: &Document) -> impl Iterator<Item = (&super::JointOrigin, bool, Vec3, &str)> {
    let joints = doc.assembly.joints.iter().flat_map(|j| [&j.a, &j.b]);
    joints.chain(doc.assembly.origins.iter().map(|o| &o.origin)).flat_map(|side| {
        let (own, x) = match &side.snap {
            Snap::FaceCenter { pick, face, x, .. } | Snap::CircleCenter { pick, face, x, .. } => {
                (face.as_deref().map(|name| (true, *pick, name)), x.as_ref())
            }
            Snap::Edge { pick, edge, .. } => (edge.as_deref().map(|name| (false, *pick, name)), None),
            _ => (None, None),
        };
        let x = match x {
            Some(XRef::Face { face, pick: Some(pick) }) => Some((true, *pick, face.as_str())),
            _ => None,
        };
        own.into_iter().chain(x).map(move |(is_face, pick, name)| (side, is_face, pick, name))
    })
}

/// Whether a joint or a named origin is on a face or an edge whose name is one of `ours`.
pub(crate) fn names_a_side(doc: &Document, ours: &dyn Fn(&str) -> bool) -> bool {
    named_sides(doc).any(|(.., name)| ours(name))
}

/// Add to `off` how far the sides of joints and the named origins on faces and edges of `ours` lie from
/// what their names find on their own part.
pub(crate) fn sides_off(doc: &Document, st: &ModelState, ours: &dyn Fn(&str) -> bool, off: &mut crate::PicksOff) {
    for (side, is_face, pick, name) in named_sides(doc).filter(|(.., name)| ours(name)) {
        let Ok(component) = super::component_of(doc, side.part()) else { continue };
        let near = |find: &dyn Fn(&ModelBody, Vec3) -> Option<(usize, Vec3)>| {
            nearest_found(doc, st, component, pick, find).map(|found| found.point.dist(pick))
        };
        off.add(if is_face {
            near(&|body, at| crate::naming::face_on_body(body, name, at))
                .or_else(|| near(&|body, at| crate::name_lookup::split_face_piece_on(body, name, at)))
        } else {
            near(&|body, at| {
                let hit = crate::name_lookup::locate_edge(body, name, at).ok()?;
                Some((0, if hit.on_point { at } else { hit.point }))
            })
        });
    }
}

/// The component of the body that the first face `side`'s snap itself is on is found on, for a side on
/// `component`. A frame kept from an earlier solve under the component's own bodies was found on one of them.
pub(super) fn owner<'a, B: IntoIterator<Item = &'a ModelBody>>(
    doc: &Document,
    st: &ModelState,
    component: u64,
    side: &super::JointOrigin,
    bodies_for: &impl Fn(u64) -> B,
) -> Option<u64> {
    let (Snap::FaceCenter { pick, face, .. } | Snap::CircleCenter { pick, face, .. }) = &side.snap else { return None };
    if super::origin_key(doc, side, bodies_for).is_some_and(|(key, bodies)| matches!(st.origin_frames.get(&key, &bodies), Some(Ok(_)))) {
        return Some(component);
    }
    st.origin_frames.note_resolved();
    Some(doc.model_body_component(named_face(doc, st, component, *pick, face.as_deref()?).ok()?.body))
}

/// Where the design has component `other`, in the coordinates of `component` (`None`: a singular placement).
pub(super) fn seen_from(doc: &Document, component: u64, other: u64) -> Option<Mat> {
    let (here, there) = (doc.component_transform(component), doc.component_transform(other));
    if here == there { Some(IDENTITY) } else { Some(mat_mul(&mat_inverse(&here)?, &there)) }
}

/// Whether a solve keeps every placement of `component` where it is, though not all are grounded: the other
/// parts of its group move to it ([`super::kept_still`]).
pub(super) fn kept_in_place(doc: &Document, st: &ModelState, component: u64) -> bool {
    let kept = super::kept_still(doc, st);
    let mut placed = doc.occurrences.iter().filter(|o| o.component == component).peekable();
    !kept.is_empty() && placed.peek().is_some() && placed.all(|o| o.grounded || kept.contains(&o.id))
}

/// Whether no joint can move `component`: it is the root, or every placement of it is grounded, in a
/// component that is held in place itself.
pub(super) fn held_in_place(doc: &Document, component: u64) -> bool {
    let (mut todo, mut seen) = (vec![component], std::collections::BTreeSet::from([0]));
    while let Some(component) = todo.pop() {
        if !seen.insert(component) {
            continue;
        }
        let placed = todo.len();
        for o in doc.occurrences.iter().filter(|o| o.component == component) {
            if !o.grounded {
                return false;
            }
            todo.push(o.parent);
        }
        if todo.len() == placed {
            return false;
        }
    }
    true
}

/// Whether `body`, in another component now, is a body of `component` with its face `name`, and not
/// one that took the face over from a body it used up (a Combine without Keep Tools).
///
/// A Body Transfer says where it took a body from, and a design from before those the component of the
/// feature that made it. Move Features to Component leaves neither: there the body is one that the
/// feature the face is named after made or changed, under its name of now or the one it was made with.
/// Where that feature has several bodies and one of them is used up, it can't be told which had the face.
fn was_in_component(doc: &Document, st: &ModelState, component: u64, body: &ModelBody, name: &str) -> bool {
    let given_away = |f: &crate::Feature| match &f.kind {
        crate::FeatureKind::BodyTransfer { bodies, from, .. } => !f.suppressed && *from == component && bodies.iter().any(|b| b.0 == body.name),
        _ => false,
    };
    if doc.legacy_body_component(&body.name, body.feature) == component || doc.features.iter().any(given_away) {
        return true;
    }
    let Some(maker) = crate::persistent_name::made_by(name) else { return true };
    let worked_on = st.bodies_worked_on(maker);
    let made_as = st.bodies_worked_on(body.feature);
    (worked_on.contains(&body.name.as_str()) || worked_on.iter().any(|b| made_as.contains(b)))
        && (worked_on.len() < 2 || worked_on.iter().all(|b| st.body(b).is_some()))
}

/// Capture a between-faces pick on the exact trimmed geometry of this component's bodies.
/// Unlike the older face-centre picks, a wall must be found and named at creation.
pub fn between_face_pick(doc: &Document, st: &ModelState, component: u64, pick: Vec3) -> Result<FacePick> {
    let picked = component_bodies(doc, st, component)
        .into_iter()
        .filter_map(|body| {
            let offset = doc.model_body_offset(body).copied().unwrap_or(IDENTITY);
            let at = apply_point(&mat_inverse(&offset)?, pick);
            let tolerance = (body.body.size() * 1e-3).max(1e-3);
            let (distance, index) = body.body.face_and_dist_at(at, tolerance)?;
            Some((distance, body, index, at))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let no_face =
        || DocError::Invalid(format!("no face of this part at [{:.3}, {:.3}, {:.3}]; center takes two faces of one part", pick.x, pick.y, pick.z));
    let (_, body, index, at) = picked.ok_or_else(no_face)?;
    let face = body.picked_face_name(index, at).ok_or_else(no_face)?;
    Ok(FacePick { pick, face })
}

/// Resolve a between-faces pick strictly within its component. If several bodies have the
/// name, the saved pick distinguishes their copies by exact distance to the trimmed face.
pub(super) fn between_face<'a>(doc: &Document, st: &'a ModelState, component: u64, p: &FacePick) -> Result<NamedFace<'a>> {
    let mut found = component_bodies(doc, st, component).into_iter().filter(|b| !b.body.is_mesh()).flat_map(|body| {
        let offset = doc.model_body_offset(body).copied().unwrap_or(IDENTITY);
        (0..body.body.face_count()).filter_map(move |face| {
            crate::naming::face_has_name(body, face, &p.face).then_some(NamedFace {
                body,
                face,
                point: p.pick,
                offset,
                pieces: Vec::new(),
                whole_of_piece: false,
            })
        })
    });
    let first = found.next().ok_or_else(|| gone(&p.face))?;
    let Some(second) = found.next() else { return Ok(first) };
    [first, second]
        .into_iter()
        .chain(found)
        .filter_map(|f| {
            let local = apply_point(&mat_inverse(&f.offset)?, p.pick);
            let distance = f.body.body.closest_to_point(&[f.face], &[], local.into()).ok()??.distance;
            Some((distance, f))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, f)| f)
        .ok_or_else(|| gone(&p.face))
}

impl NamedFace<'_> {
    /// The exact plane of a between-faces wall in component coordinates.
    pub(super) fn wall_plane(&self, name: &str) -> Result<(Vec3, Vec3)> {
        let Some(solidcraft_kernel::FaceSurface::Plane { point, normal }) = solidcraft_kernel::face_surface(&self.body.body, self.face) else {
            return Err(DocError::Invalid(format!("joint origin: face `{name}` is not planar; center takes two planar faces")));
        };
        Ok((apply_point(&self.offset, point), apply_vector(&self.offset, *normal)))
    }

    /// A point of the component's coordinates in the body's own.
    fn local(&self, p: Vec3) -> Vec3 {
        if self.offset == IDENTITY {
            return p;
        }
        mat_inverse(&self.offset).map_or(p, |inv| apply_point(&inv, p))
    }

    /// The face as a cylinder, in the body's own coordinates (`None`: not a cylinder).
    fn own_cylinder(&self) -> Option<CylinderFace> {
        solidcraft_kernel::cylinder_between_rims(&self.body.body, self.face)
    }

    /// The face as a cylindrical or conical round face, in the body's own coordinates.
    fn own_round(&self) -> Option<RoundFace> {
        if let Some(cyl) = self.own_cylinder() {
            return Some(RoundFace { cyl, cone_half_angle: None });
        }
        cone_round_in(&self.body.body, self.face)
    }

    /// The exact cylinder with its boundary extent, even when a rim is oblique.
    /// Used only to resolve a saved end; unnamed end selection still requires circular rims.
    fn bounded_cylinder(&self) -> Option<RoundFace> {
        let body = &self.body.body;
        let solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius } = solidcraft_kernel::face_surface(body, self.face)? else {
            return None;
        };
        let extent = solidcraft_kernel::query::Query::of(body).cylinder_axial_extent(self.face, (body.size() * 1e-9).max(1e-9))?;
        if !extent.within_tolerance {
            return None;
        }
        let point = body.closest_to_point(&[self.face], &[], self.local(self.point).into()).ok()??.to.into();
        let normal = body.face_normal_at(self.face, point).ok()??;
        let internal = cad_geom::cylinder::inward_normal(point.into(), origin.into(), axis.vec().into(), normal.into());
        let [start, end] = extent.range;
        Some(RoundFace { cyl: CylinderFace { axis_point: origin, axis, radius, start, end, internal }, cone_half_angle: None })
    }

    /// The face as a torus (a ring, an eye or a round groove — never a lemon), in the
    /// component's coordinates (`None`: not a torus).
    fn torus(&self) -> Option<Round> {
        let surf @ solidcraft_kernel::FaceSurface::Torus { center, axis, .. } = solidcraft_kernel::face_surface(&self.body.body, self.face)? else {
            return None;
        };
        if surf.is_lemon() {
            return None;
        }
        Some(Round { cylinder: None, centre: apply_point(&self.offset, center), z: apply_vector(&self.offset, *axis) })
    }

    /// The face as a round end or torus centre, in the component's coordinates (`None`: not a
    /// cylinder, cone or torus).
    pub fn round(&self, raw_pick: Vec3) -> Option<Round> {
        if let Some(own) = self.own_round() {
            let chosen = end_by_pick(self, &own, raw_pick);
            return Some(own.at_end(chosen, &self.offset));
        }
        self.torus()
    }

    /// The face's centre ([`flat_centre`], with `mesh_centre` as the snap has it) and outward
    /// normal (the component's coordinates), when it is planar.
    ///
    /// A face split into pieces ([`named_face`]) is centred on the pieces on the plane of the one
    /// it was found on, each piece's centre weighed by its area: a slot cut across the face leaves
    /// the joint where the face's middle is now, not at the middle of the one piece it was found on
    /// (#32313). A piece a later change moved off that plane is left out, so the joint stays on the
    /// face it stands on.
    pub fn plane(&self, mesh_centre: bool) -> Result<Option<(Vec3, Vec3)>> {
        let faces = self.body.joint_faces()?;
        let centre = |face: usize| -> Result<Option<(Vec3, Vec3, f64)>> {
            let Some((f, n)) = faces.get(face).and_then(|f| Some((f, f.plane_normal?))) else { return Ok(None) };
            Ok(Some((flat_centre(self.body, f, n, mesh_centre)?, n, f.area)))
        };
        let Some((mut c, n, _)) = centre(self.face)? else { return Ok(None) };
        if self.pieces.len() > 1
            && let Some(found) = self.body.body.planar_face(self.face)
        {
            let on_its_plane =
                |&f: &usize| f == self.face || self.body.body.planar_face(f).is_some_and(|p| solidcraft_kernel::planar::same_plane(&found, &p));
            let mut sum = (Vec3::ZERO, 0.0);
            for &piece in self.pieces.iter().filter(|f| on_its_plane(f)) {
                let Some((pc, _, area)) = centre(piece)? else { continue };
                sum = (sum.0 + pc * area, sum.1 + area);
            }
            if sum.1 > 0.0 && sum.1.is_finite() {
                c = sum.0 * (1.0 / sum.1);
            }
        }
        Ok(Some((apply_point(&self.offset, c), apply_vector(&self.offset, n))))
    }
}

/// The centre of flat face `f` of `b`, with normal `n` (the body's own coordinates): the middle of
/// its outline where it has holes ([`outline_centre`]), else its centroid. With `mesh_centre`, the
/// centroid of a face with a curved edge is its mesh's, as builds before #34711 read it; between
/// straight edges the two are one.
pub(super) fn flat_centre(b: &ModelBody, f: &solidcraft_kernel::FaceInfo, n: Vec3, mesh_centre: bool) -> Result<Vec3> {
    if let Some(middle) = outline_centre(&b.body, f.index, f.centroid, n) {
        return Ok(middle);
    }
    if mesh_centre
        && !b.body.is_mesh()
        && has_curved_edge(&b.body, f.index)
        && let Some(centre) = b.joint_mesh_centre(f.index)?
    {
        return Ok(centre);
    }
    Ok(f.centroid)
}

/// Whether an edge of face `face` is not a straight line (`true` where its edges can't be read).
fn has_curved_edge(body: &solidcraft_kernel::Body, face: usize) -> bool {
    let line = |e: u32| {
        let edge = body.edge_exact(e as usize);
        edge.is_some_and(|edge| matches!(edge.parameters(), solidcraft_kernel::api::record::brep::Curve::Line { .. }))
    };
    body.topology().face_edge_loops(face).is_none_or(|loops| loops.iter().flatten().any(|&(e, _)| !line(e)))
}

/// The middle of the area the outer boundary of planar face `face` encloses (the body's own
/// coordinates; `centroid` and `n` are the face's), for a face with holes: a hole cut into the
/// face, moved or suppressed changes the face's centroid but not its outline, so a joint at the
/// face's centre stays where it is. `None` for a face without holes (its centroid is that middle
/// already) and for one whose boundary gives no clean outline (the caller keeps the centroid).
pub(super) fn outline_centre(body: &solidcraft_kernel::Body, face: usize, centroid: Vec3, n: Vec3) -> Option<Vec3> {
    if body.is_mesh() {
        return None;
    }
    let plane = Plane::from_normal(centroid, n)?;
    // A face's edge loops: one with no hole has one, whatever loops of one vertex it has.
    let face_loops = body.topology().face_edge_loops(face)?;
    if face_loops.len() < 2 {
        return None;
    }
    let mut loops: Vec<Ring<Vec2>> = Vec::new();
    for edges in &face_loops {
        let mut ring = Vec::new();
        for &(e, forward) in edges {
            let edge = body.edge_exact(e as usize)?;
            let eval = solidcraft_kernel::record_eval().curve(edge.parameters()).ok()?;
            let [t0, t1] = edge.interval;
            let n_samples = if matches!(edge.parameters(), solidcraft_kernel::api::record::brep::Curve::Line { .. }) { 1 } else { 16 };
            for k in 0..n_samples {
                let frac = k as f64 / n_samples as f64;
                let t = if forward { t0 + (t1 - t0) * frac } else { t1 - (t1 - t0) * frac };
                let p = eval.point(t)?;
                ring.push(plane.to_local(p));
            }
        }
        if !ring.is_empty() {
            loops.push(Ring::new(ring));
        }
    }
    if loops.len() < 2 {
        return None;
    }
    let size = body.size().max(1e-9);
    let q = (size * 1e-9).max(1e-12);
    let outer = loops.iter().max_by(|a, b| a.signed_area().abs().total_cmp(&b.signed_area().abs()))?;
    (outer.signed_area().abs() > q * q).then(|| plane.to_world(Loop2::polygon(outer).centroid()))
}

/// A cylinder of a body's own coordinates placed by the body's (rigid) offset.
pub(super) fn placed(m: &Mat, c: CylinderFace) -> CylinderFace {
    CylinderFace { axis_point: apply_point(m, c.axis_point), axis: apply_vector(m, *c.axis).unit().unwrap_or(c.axis), ..c }
}

/// A cylindrical or conical face of a body (in the body's own coordinates).
/// For a cone, `cyl.axis_point` is the apex, `cyl.axis` points into the cone, and
/// `cone_half_angle` is `Some(half_angle)`, so the radius at axial coordinate `s` is
/// `s * half_angle.tan()`.
#[derive(Clone, Copy)]
struct RoundFace {
    cyl: CylinderFace,
    cone_half_angle: Option<f64>,
}

impl RoundFace {
    fn is_cone(&self) -> bool {
        self.cone_half_angle.is_some()
    }

    fn radius_at(&self, at: f64) -> f64 {
        match self.cone_half_angle {
            Some(h) => (at * h.det_tan()).abs(),
            None => self.cyl.radius,
        }
    }

    fn at_end(&self, chosen: (f64, f64), offset: &Mat) -> Round {
        let mut c = self.cyl;
        c.radius = self.radius_at(chosen.0);
        Round::at(placed(offset, c), chosen)
    }

    /// Valid circular rim ends `(at, dir)` along `cyl.axis`. A pointed cone reaching its apex has
    /// only its larger end; a cylinder or frustum has both.
    fn valid_ends(&self, body_size: f64) -> Vec<(f64, f64)> {
        let Some(h) = self.cone_half_angle else {
            return ends(&self.cyl).to_vec();
        };
        let tol = (body_size * 1e-6).max(1e-6);
        let tan_h = h.det_tan();
        let mut out = Vec::new();
        if self.cyl.start * tan_h > tol && (self.cyl.end - self.cyl.start).abs() > tol {
            out.push((self.cyl.start, -1.0));
        }
        if self.cyl.end * tan_h > tol {
            out.push((self.cyl.end, 1.0));
        }
        out
    }
}

/// Face `face` of `body` as a conical round face (exact B-rep, no display mesh).
fn cone_round_in(body: &solidcraft_kernel::Body, face: usize) -> Option<RoundFace> {
    let (cyl, half_angle) = solidcraft_kernel::cone_face(body, face)?;
    let rf = RoundFace { cyl, cone_half_angle: Some(half_angle) };
    (!rf.valid_ends(body.size()).is_empty()).then_some(rf)
}

/// The face across the rim at the `at` end (along the axis) of round face `c`, face `face` of `b`
/// (the body's own coordinates), found through its shared exact circular edge.
fn rim_neighbour(b: &ModelBody, face: usize, c: &CylinderFace, at: f64) -> Option<usize> {
    let tolerance = (b.body.size() * 1e-9).max(1e-9);
    adjacent_faces(b, face).into_iter().find_map(|(other, edge)| {
        let rim = solidcraft_kernel::edge_circle(&b.body, edge)?;
        let along = solidcraft_kernel::affine::distance_along(c.axis_point.into(), c.axis.vec().into(), rim.center.into());
        ((along - at).abs() <= tolerance).then_some(other)
    })
}

/// The ends of a cylinder: (place along the axis, which way out of the face).
fn ends(c: &CylinderFace) -> [(f64, f64); 2] {
    [(c.start, -1.0), (c.end, 1.0)]
}

/// The end of `c` nearer `pick` along the axis. On a tie, the end older builds took: the start
/// of the axis as the kernel turns it (toward +x, else +y, else +z), whichever way the face's
/// own surface runs.
fn nearer_end(c: &CylinderFace, pick: Vec3) -> (f64, f64) {
    let s = solidcraft_kernel::affine::distance_along(c.axis_point.into(), c.axis.vec().into(), pick.into());
    let [start, end] = ends(c);
    let (to_start, to_end) = ((s - c.start).abs(), (c.end - s).abs());
    let reversed = c.axis.x + c.axis.y * 1e-3 + c.axis.z * 1e-6 < 0.0;
    if to_start < to_end || (to_start == to_end && !reversed) { start } else { end }
}

/// The end a named round face takes without an `end` (a design saved before origins named
/// it): the one nearer the pick along the exact axis, with the canonical start on a tie.
/// Uses `raw_pick` directly: the named-face lookup point lies on display triangles,
/// whose projection can shift a midpoint pick along a cylinder or pull a pick on a
/// chamfer's wide rim toward its narrower rim.
fn end_by_pick(nf: &NamedFace, own: &RoundFace, raw_pick: Vec3) -> (f64, f64) {
    if own.is_cone() {
        let candidates = own.valid_ends(nf.body.body.size());
        return match candidates.as_slice() {
            [only] => *only,
            _ => nearer_end(&own.cyl, nf.local(raw_pick)),
        };
    }
    nearer_end(&own.cyl, nf.local(raw_pick))
}

/// A round joint origin worked out: its cylinder (when cylindrical or conical), and the centre
/// and outward axis of the end or torus it takes (the component's coordinates).
pub(super) struct Round {
    pub cylinder: Option<CylinderFace>,
    pub centre: Vec3,
    pub z: Vec3,
}

impl Round {
    fn at(c: CylinderFace, (at, dir): (f64, f64)) -> Round {
        Round { cylinder: Some(c), centre: c.axis_point + c.axis * at, z: c.axis * dir }
    }
}

/// How stored face name `name` matches face `f` of `b`.
fn face_name_match(b: &ModelBody, names: &crate::history_names::Names, f: usize, name: &str) -> Option<Match> {
    if crate::name_lookup::legacy_name(name).is_some() {
        return crate::name_lookup::face_has_name(b, f, name).then_some(Match::Exact);
    }
    match crate::history_names::matches(names, f, name) {
        Some(Match::Stem) if crate::name_lookup::unique_resuffixed_on_body(names, name) == Some(f) => Some(Match::Piece),
        other => other,
    }
}

/// Faces of `b` sharing a B-rep edge with `face` (other than `face` itself), as `(other_face, edge)`.
fn adjacent_faces(b: &ModelBody, face: usize) -> Vec<(usize, usize)> {
    let topology = b.body.topology();
    let mut out = Vec::new();
    for edge in solidcraft_kernel::face_edge_indices(&b.body, face) {
        let Some(uses) = topology.edge_uses(edge) else { continue };
        for u in uses {
            let other = u.face as usize;
            if other != face {
                out.push((other, edge));
            }
        }
    }
    out
}

/// Whether `face` on `b` is a coaxial cone (chamfer/countersink) or torus (fillet) on `own`'s axis.
fn is_coaxial_bevel(b: &ModelBody, face: usize, own: &CylinderFace) -> bool {
    let tol = (b.body.size() * 1e-5).max(1e-3);
    let (pt, axis) = match solidcraft_kernel::face_surface(&b.body, face) {
        Some(solidcraft_kernel::FaceSurface::Cone { apex, axis, .. }) => (apex, axis),
        // A lemon (a turned barrel's side, #34092) is no fillet, as before it was read as a torus.
        Some(s @ solidcraft_kernel::FaceSurface::Torus { center, axis, .. }) if !s.is_lemon() => (center, axis),
        _ => return false,
    };
    if (*axis - *own.axis).len() > 1e-3 && (*axis + *own.axis).len() > 1e-3 {
        return false;
    }
    Plane::from_normal(own.axis_point, *own.axis).is_some_and(|pl| pl.to_local(pt).len() <= tol)
}

/// Coaxial bevel faces (chamfers, countersinks, fillets) meeting cylinder `face` at its `at` rim.
fn rim_bevels(b: &ModelBody, face: usize, own: &CylinderFace, at: f64) -> Vec<usize> {
    let tol = (b.body.size() * 1e-5).max(1e-3);
    let at_point = own.axis_point + own.axis * at;
    let mut out = Vec::new();
    for (other, edge) in adjacent_faces(b, face) {
        if !is_coaxial_bevel(b, other, own) {
            continue;
        }
        if let Some(ec) = solidcraft_kernel::edge_circle(&b.body, edge)
            && ec.center.dist(at_point) <= tol
            && !out.contains(&other)
        {
            out.push(other);
        }
    }
    if out.is_empty()
        && let Some(other) = rim_neighbour(b, face, own, at)
        && is_coaxial_bevel(b, other, own)
    {
        out.push(other);
    }
    out
}

/// The axial coordinate along `own` where `own`'s axis meets face `adj` across `bevel` (moving
/// outward from `at` in direction `dir`), if `adj` lies on that side of `at`.
fn axial_at_end_face(b: &ModelBody, own: &CylinderFace, (at, dir): (f64, f64), bevel: usize, adj: usize) -> Option<f64> {
    let tol = (b.body.size() * 1e-5).max(1e-3);
    let at_point = own.axis_point + own.axis * at;
    let out = *own.axis * dir;
    for (other, edge) in adjacent_faces(b, bevel) {
        if other != adj {
            continue;
        }
        if let Some(ec) = solidcraft_kernel::edge_circle(&b.body, edge)
            && ((*ec.axis - *own.axis).len() <= 1e-3 || (*ec.axis + *own.axis).len() <= 1e-3)
        {
            let shift = ec.center.dist(at_point);
            if (at_point + out * shift).dist(ec.center) <= tol {
                return Some(at + dir * shift);
            }
        }
    }
    let plane @ solidcraft_kernel::FaceSurface::Plane { .. } = solidcraft_kernel::face_surface(&b.body, adj)? else {
        return None;
    };
    let q0 = plane.nearest(at_point)?;
    let s0 = at_point.dist(q0);
    if s0 <= tol {
        return Some(at);
    }
    let p1 = at_point + out;
    let q1 = plane.nearest(p1)?;
    let (v0, v1) = (q0 - at_point, q1 - p1);
    let s1 = v1.len();
    let same_side = (v1 - v0).len() < (v1 + v0).len();
    let rate = if same_side { s0 - s1 } else { s0 + s1 };
    if rate <= 1e-6 {
        return None;
    }
    let shift = s0 / rate;
    let hit = at_point + out * shift;
    (shift >= -tol && shift <= b.body.size() && plane.nearest(hit).is_some_and(|q| q.dist(hit) <= tol)).then_some(at + dir * shift)
}

/// Faces reachable from cylinder `face` at end `(at, dir)` across one or two coaxial bevels
/// (chamfers, countersinks, fillets), with the axial coordinate where `own`'s axis meets each
/// face.
fn bevel_end_faces(b: &ModelBody, face: usize, own: &CylinderFace, (at, dir): (f64, f64)) -> Vec<(usize, f64)> {
    if b.body.is_mesh() {
        return Vec::new();
    }
    let mut seen = vec![face];
    let mut frontier = rim_bevels(b, face, own, at);
    seen.extend(frontier.iter().copied());
    let mut out: Vec<(usize, f64)> = Vec::new();
    for _ in 0..2 {
        let mut next = Vec::new();
        for bevel in frontier {
            for (adj, _) in adjacent_faces(b, bevel) {
                if seen.contains(&adj) {
                    continue;
                }
                if is_coaxial_bevel(b, adj, own) {
                    seen.push(adj);
                    next.push(adj);
                } else if let Some(t) = axial_at_end_face(b, own, (at, dir), bevel, adj)
                    && !out.iter().any(|&(f, _)| f == adj)
                {
                    out.push((adj, t));
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    out
}

/// When a chamfer or fillet is added to a cylinder's rim, the cylinder no longer directly meets
/// the face `name` across that rim: a coaxial cone or torus now sits between them. Walk across up
/// to two coaxial bevel faces from each cylinder end to find `name`, keeping the origin on `name`
/// instead of shifting inward to the recessed cylinder end.
fn end_across_bevel(b: &ModelBody, face: usize, own: &CylinderFace, name: &str) -> Option<(f64, f64)> {
    if b.body.is_mesh() {
        return None;
    }
    let names = crate::naming::names(b);
    let find = |end: (f64, f64)| -> Option<(Match, f64)> {
        let mut best: Option<(Match, f64)> = None;
        for (adj, t) in bevel_end_faces(b, face, own, end) {
            if let Some(m) = face_name_match(b, &names, adj, name)
                && best.is_none_or(|(bm, _)| m > bm)
            {
                best = Some((m, t));
            }
        }
        best
    };
    let [start, end] = ends(own);
    match (find(start), find(end)) {
        (Some((ms, ts)), Some((me, te))) => {
            if ms > me {
                Some((ts, start.1))
            } else if me > ms {
                Some((te, end.1))
            } else {
                None
            }
        }
        (Some((_, ts)), None) => Some((ts, start.1)),
        (None, Some((_, te))) => Some((te, end.1)),
        (None, None) => None,
    }
}

/// A circle-centre snap's cylinder or cone found through its named face (`None`: the snap names no
/// face, or the face is not round any more; the caller looks by point, as older builds did). The
/// end is the one whose rim meets the face called `end` (directly or across an added chamfer or
/// fillet), else the one nearer `pick`. On a wall that stands for an older version's piece, an end
/// no rim meets is an error: the pick was made on that version's hole, and nearest it the joint
/// could jump to the hole's other side.
pub(super) fn named_round(doc: &Document, st: &ModelState, component: u64, pick: Vec3, face: &str, end: Option<&str>) -> Result<Option<Round>> {
    let nf = named_face(doc, st, component, pick, face)?;
    let own = nf.own_round();
    if own.is_none()
        && let Some(name) = end
        && let Some(bounded) = nf.bounded_cylinder()
        && let Some(chosen) = end_by_name(&nf, &bounded, name)
    {
        return Ok(Some(bounded.at_end(chosen, &nf.offset)));
    }
    let Some(own) = own else { return Ok(nf.torus()) };
    let chosen = match (end, end.and_then(|name| end_by_name(&nf, &own, name))) {
        (_, Some(chosen)) => chosen,
        (Some(name), None) if nf.whole_of_piece => return Err(gone(name)),
        _ => end_by_pick(&nf, &own, pick),
    };
    Ok(Some(own.at_end(chosen, &nf.offset)))
}

/// Flat supports reached from each end of the named cylindrical wall. The kernel owns the
/// topology walk and circle measurements; names and fallback selection stay with the joint.
fn flat_supports(nf: &NamedFace, own: &RoundFace) -> Vec<((f64, f64), solidcraft_kernel::FlatHoleSupport)> {
    if own.is_cone() {
        return Vec::new();
    }
    ends(&own.cyl)
        .into_iter()
        .filter_map(|end| {
            let near = Round::at(own.cyl, end).centre;
            let support = solidcraft_kernel::flat_hole_support(&nf.body.body, nf.face, near)?;
            Some((end, support))
        })
        .collect()
}

fn support_named(nf: &NamedFace, support: &solidcraft_kernel::FlatHoleSupport, name: &str) -> bool {
    let names = crate::naming::names(nf.body);
    face_name_match(nf.body, &names, support.face, name).is_some()
}

/// A flat seat past a chamfer keeps the cylindrical wall as its anchor. Other circle snaps
/// use exactly the original resolver, including its special cases for old face names.
pub(super) fn named_round_support(
    doc: &Document,
    st: &ModelState,
    component: u64,
    pick: Vec3,
    face: &str,
    end: Option<&str>,
    past_chamfer: bool,
) -> Result<Option<Round>> {
    if !past_chamfer {
        return named_round(doc, st, component, pick, face, end);
    }
    let nf = named_face(doc, st, component, pick, face)?;
    let Some(own) = nf.own_round() else { return Ok(nf.torus()) };
    let supports = flat_supports(&nf, &own);
    let found = end.and_then(|name| supports.iter().find(|(_, support)| support_named(&nf, support, name)));
    let chosen = match found {
        Some((end, _)) => *end,
        None => end_by_pick(&nf, &own, pick),
    };
    let mut round = own.at_end(chosen, &nf.offset);
    if let Some((_, support)) = found.or_else(|| supports.iter().find(|(end, _)| *end == chosen)) {
        round.centre = apply_point(&nf.offset, support.centre);
        round.z = apply_vector(&nf.offset, support.outward);
    }
    Ok(Some(round))
}

/// The end of named round face `own` whose rim meets the face called `name`, directly or across
/// an added chamfer or fillet; `None` when neither rim does. A countersink saved in pieces
/// (`F4:csink:side:1`) is the one round face it is now, as the wall is in [`named_face`].
fn end_by_name(nf: &NamedFace, own: &RoundFace, name: &str) -> Option<(f64, f64)> {
    let meets = |name: &str| {
        end_named(nf.body, nf.face, own, name).or_else(|| (!own.is_cone()).then(|| end_across_bevel(nf.body, nf.face, &own.cyl, name)).flatten())
    };
    meets(name).or_else(|| {
        let whole = crate::name_lookup::renumbered_round_face(nf.body, name)?;
        meets(crate::naming::face_names(nf.body).get(whole)?)
    })
}

/// Whether a rim of the round face called `face` meets the face called `end`, as
/// [`named_round`] looks for it (`false`: it takes the end nearer `pick` instead). `None` when
/// the face is gone or not round.
pub(super) fn named_end_meets(
    doc: &Document,
    st: &ModelState,
    component: u64,
    pick: Vec3,
    face: &str,
    end: &str,
    past_chamfer: bool,
) -> Option<bool> {
    let nf = named_face(doc, st, component, pick, face).ok()?;
    let own = nf.own_round().or_else(|| nf.bounded_cylinder())?;
    if past_chamfer {
        return Some(flat_supports(&nf, &own).iter().any(|(_, support)| support_named(&nf, support, end)));
    }
    Some(end_by_name(&nf, &own, end).is_some())
}

/// A circle-centre snap that names the end of round face `face` whose rim is an exact circle, for
/// a face whose other end is not (a hole that opens into a cross bore: [`NamedFace::own_cylinder`]
/// finds no two circular rims there, so an unnamed end could not be resolved, #34468). `None` when
/// both ends are circles (the unnamed snap works) or no end has a named neighbour across a circle.
pub fn single_rim_end(doc: &Document, st: &ModelState, component: u64, pick: Vec3, face: &str) -> Option<Snap> {
    let nf = named_face(doc, st, component, pick, face).ok()?;
    if nf.own_cylinder().is_some() {
        return None;
    }
    let bounded = nf.bounded_cylinder()?;
    let names = crate::naming::face_names(nf.body);
    let s = solidcraft_kernel::affine::distance_along(bounded.cyl.axis_point.into(), bounded.cyl.axis.vec().into(), nf.local(pick).into());
    let mut best: Option<(f64, String)> = None;
    for (at, _) in ends(&bounded.cyl) {
        let Some(name) = rim_neighbour(nf.body, nf.face, &bounded.cyl, at).and_then(|n| names.get(n)).filter(|n| !n.is_empty()) else {
            continue;
        };
        let off = (s - at).abs();
        if best.as_ref().is_none_or(|(b, _)| off < *b) {
            best = Some((off, name.clone()));
        }
    }
    best.map(|(_, end)| Snap::CircleCenter { pick, face: Some(face.to_string()), end: Some(end), past_chamfer: false, x: None })
}

/// A conical round face at `pick` (component coordinates) and its circular rim end nearer `pick`,
/// for an unnamed circle-centre snap on a chamfer or countersink rim.
pub(super) fn cone_round_at(doc: &Document, st: &ModelState, component: u64, pick: Vec3) -> Option<Round> {
    let mut best: Option<(f64, Round)> = None;
    for b in component_bodies(doc, st, component) {
        if b.body.is_mesh() {
            continue;
        }
        let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
        let Some(inv) = mat_inverse(&offset) else {
            continue;
        };
        let p = apply_point(&inv, pick);
        let size = b.body.size();
        let tol = (size * 1e-3).max(1e-3);
        for f in 0..b.body.face_count() {
            let Some(surf @ solidcraft_kernel::FaceSurface::Cone { .. }) = solidcraft_kernel::face_surface(&b.body, f) else {
                continue;
            };
            let Some((cyl, half_angle)) = solidcraft_kernel::cone_face(&b.body, f) else { continue };
            let rf = RoundFace { cyl, cone_half_angle: Some(half_angle) };
            let candidates = rf.valid_ends(size);
            if candidates.is_empty() {
                continue;
            }
            let Some(q) = surf.nearest(p) else { continue };
            let sq = q.dist(cyl.axis_point) * half_angle.det_cos();
            let off = if sq >= cyl.start && sq <= cyl.end {
                q.dist(p)
            } else {
                let sc = sq.clamp(cyl.start, cyl.end);
                let rim_pt = if sq > 1e-12 { cyl.axis_point + (q - cyl.axis_point) * (sc / sq) } else { cyl.axis_point + cyl.axis * sc };
                rim_pt.dist(p)
            };
            if off <= tol && best.as_ref().is_none_or(|(bo, _)| off < *bo) {
                let chosen = candidates.into_iter().min_by(|(a, _), (b, _)| (sq - *a).abs().total_cmp(&(sq - *b).abs()))?;
                best = Some((off, rf.at_end(chosen, &offset)));
            }
        }
    }
    best.map(|(_, r)| r)
}

/// How close a pick must be to a torus face to count as lying on its surface (rather than
/// merely near at the scale of a large part, such as at the centre of a small pipe bend or
/// rounded hole). Bounded by both `display_tol` and 5% of the tube radius — well below any
/// pipe centre (`1.0 * minor`) or rounded-hole mouth centre (`>= (sqrt(2) - 1) * minor`),
/// while comfortably above the tube's `DISPLAY_ANGLE` mesh sag (`~0.015 * minor`).
fn torus_surface_tol(b: &ModelBody, minor: f64) -> f64 {
    let floor = b.body.tolerance().max(1e-4);
    b.display_tol().min(minor.abs() * 0.05).max(floor)
}

/// For `nf`, returns `(is_non_lemon_torus, pick_lies_on_trimmed_surface)`.
fn named_torus_on_surface(nf: &NamedFace, pick: Vec3) -> (bool, bool) {
    let Some(surf @ solidcraft_kernel::FaceSurface::Torus { minor, .. }) = solidcraft_kernel::face_surface(&nf.body.body, nf.face) else {
        return (false, false);
    };
    if surf.is_lemon() {
        return (false, false);
    }
    let tol = torus_surface_tol(nf.body, minor);
    let on = nf.body.body.closest_to_point(&[nf.face], &[], nf.local(pick).into()).ok().flatten().is_some_and(|hit| hit.distance <= tol);
    (true, on)
}

/// When `pick` (component coordinates) lies on a circular rim edge where a non-lemon torus
/// face (such as a fillet rounding) meets a planar face, returns that circular rim's centre
/// (component coordinates).
pub fn torus_flat_rim_centre(doc: &Document, st: &ModelState, component: u64, pick: Vec3) -> Option<Vec3> {
    let mut best: Option<(f64, Vec3)> = None;
    for b in component_bodies(doc, st, component) {
        if b.body.is_mesh() {
            continue;
        }
        let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
        let Some(inv) = mat_inverse(&offset) else {
            continue;
        };
        let p = apply_point(&inv, pick);
        let body_tol = b.body.tolerance();
        let Ok(near) = b.body.faces_within(p, 1e-2_f64.max(body_tol)) else {
            continue;
        };
        if !near.iter().any(|(f, _)| matches!(solidcraft_kernel::face_surface(&b.body, *f), Some(solidcraft_kernel::FaceSurface::Plane { .. }))) {
            continue;
        }
        for &(f, dist) in &near {
            let Some(surf @ solidcraft_kernel::FaceSurface::Torus { minor, .. }) = solidcraft_kernel::face_surface(&b.body, f) else {
                continue;
            };
            if surf.is_lemon() || dist > torus_surface_tol(b, minor) {
                continue;
            }
            for (adj, edge) in adjacent_faces(b, f) {
                if !matches!(solidcraft_kernel::face_surface(&b.body, adj), Some(solidcraft_kernel::FaceSurface::Plane { .. })) {
                    continue;
                }
                let Some(ec) = solidcraft_kernel::edge_circle(&b.body, edge) else {
                    continue;
                };
                let edge_tol = torus_surface_tol(b, minor).min(ec.radius.abs() * 0.05).min(1e-2).max(body_tol.max(1e-4));
                let Ok(Some(hit)) = b.body.closest_to_point(&[], &[edge], p.into()) else {
                    continue;
                };
                if hit.distance <= edge_tol && best.as_ref().is_none_or(|(bd, _)| hit.distance < *bd) {
                    best = Some((hit.distance, apply_point(&offset, ec.center)));
                }
            }
        }
    }
    best.map(|(_, c)| c)
}

/// A torus face at `pick` (component coordinates) and its centre and axis, for an unnamed
/// circle-centre snap on a ring, eye or round groove (never a lemon).
pub(super) fn torus_round_at(doc: &Document, st: &ModelState, component: u64, pick: Vec3) -> Option<Round> {
    if torus_flat_rim_centre(doc, st, component, pick).is_some() {
        return None;
    }
    let mut best: Option<(f64, Round)> = None;
    for b in component_bodies(doc, st, component) {
        if b.body.is_mesh() {
            continue;
        }
        let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
        let Some(inv) = mat_inverse(&offset) else {
            continue;
        };
        let p = apply_point(&inv, pick);
        let tol = b.display_tol();
        let Ok(near) = b.body.faces_within(p, tol) else {
            continue;
        };
        for (f, dist) in near {
            if best.as_ref().is_some_and(|(bd, _)| dist >= *bd) {
                continue;
            }
            if let Some(surf @ solidcraft_kernel::FaceSurface::Torus { center, axis, minor, .. }) = solidcraft_kernel::face_surface(&b.body, f)
                && !surf.is_lemon()
                && dist <= torus_surface_tol(b, minor)
            {
                best = Some((dist, Round { cylinder: None, centre: apply_point(&offset, center), z: apply_vector(&offset, *axis) }));
            }
        }
    }
    best.map(|(_, r)| r)
}

/// The end of round face `own` (face `face` of `b`) whose rim meets the face called `name` better
/// than the other end's rim does: the very face, or one merged into it, else a piece of it whose
/// neighbours have changed (the face round a hole in a sheet is told apart from its other pieces
/// by the faces around it, and those change when the hole moves). `None` when neither rim, or
/// both, meet it as well.
fn end_named(b: &ModelBody, face: usize, own: &RoundFace, name: &str) -> Option<(f64, f64)> {
    let names = crate::naming::names(b);
    let candidates = own.valid_ends(b.body.size());
    match candidates.as_slice() {
        [only] => rim_neighbour(b, face, &own.cyl, only.0).and_then(|f| face_name_match(b, &names, f, name)).map(|_| *only),
        [start, end] => {
            let how = |at: f64| rim_neighbour(b, face, &own.cyl, at).and_then(|f| face_name_match(b, &names, f, name));
            match (how(start.0), how(end.0)) {
                (s, e) if s > e => Some(*start),
                (s, e) if e > s => Some(*end),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Bound the work for the joint picker and for resolving the same opening on a later solve.
pub const MAX_OUTLINE_EDGES: usize = 4096;

/// Only two semicircles and two straight sides on a single closed rim qualify.
/// Check the rim before asking the hole reader about the rest of the body.
fn slot_rim(body: &Body, edges: &[(u32, bool)]) -> Option<([usize; 2], Vec3)> {
    let [a, b, c, d] = edges else { return None };
    let line = |e: u32| body.edge_curve(e as usize).is_some_and(|c| matches!(c.kind(), EdgeCurveKind::Line));
    let (first, second) = if line(a.0) && line(c.0) {
        (b.0, d.0)
    } else if line(b.0) && line(d.0) {
        (a.0, c.0)
    } else {
        return None;
    };
    let end = |e| solidcraft_kernel::edge_circle(body, e as usize).filter(|c| (c.angle.abs() - std::f64::consts::PI).abs() <= 1e-7);
    let (p, q) = (end(first)?, end(second)?);
    let at = p.center.lerp(q.center, 0.5);
    (at.is_finite() && p.center.dist(q.center) > 1e-6 && (p.radius - q.radius).abs() <= 1e-6).then_some(([first as usize, second as usize], at))
}

/// The hole reader already knows which walls form one inward-facing slot.
/// Match both round edges by identity, never by how close two holes are.
pub fn slot_middles(body: &Body, face: usize) -> Vec<(Vec3, [usize; 2])> {
    let Some(loops) = body.topology().face_loops(face) else { return Vec::new() };
    let mut rims = Vec::new();
    let mut left = MAX_OUTLINE_EDGES;
    for ring in &loops {
        let TopoLoop::Edges(edges) = ring else { continue };
        let Some(rest) = left.checked_sub(edges.len()) else { break };
        left = rest;
        if let Some(rim) = slot_rim(body, edges) {
            rims.push(rim);
        }
    }
    if rims.is_empty() {
        return Vec::new();
    }
    let Ok(bores) = solidcraft_feature_holes::hole_stacks_route::hole_bores(body) else { return Vec::new() };
    rims.into_iter()
        .filter_map(|(ends, at)| {
            let mut slots = bores.iter().filter(|b| b.slot.is_some() && b.rims.len() == 4 && ends.iter().all(|e| b.rims.binary_search(e).is_ok()));
            let walls = slots.next()?.faces.as_slice().try_into().ok()?;
            slots.next().is_none().then_some((at, walls))
        })
        .collect()
}

/// Find the same opening again. A missing wall must not redirect a joint to another slot.
pub(super) fn slot_middle(doc: &Document, st: &ModelState, component: u64, names: &[String; 3]) -> Result<(Vec3, Vec3)> {
    let lost = || DocError::Invalid("joint origin: the slot no longer has one matching rim on this component".into());
    let [rim, first, second] = names;
    let (body, face) = alignment_face(doc, st, component, rim).map_err(|_| lost())?;
    let wall = |name: &str| {
        let (owner, index) = alignment_face(doc, st, component, name).ok()?;
        std::ptr::eq(body, owner).then_some(index)
    };
    let ends = [wall(first).ok_or_else(lost)?, wall(second).ok_or_else(lost)?];
    let mut found = slot_middles(&body.body, face).into_iter().filter(|(_, [a, b])| ends == [*a, *b] || ends == [*b, *a]);
    let (at, _) = found.next().ok_or_else(lost)?;
    let Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) = solidcraft_kernel::face_surface(&body.body, face) else {
        return Err(lost());
    };
    if found.next().is_some() {
        return Err(lost());
    }
    let offset = doc.model_body_offset(body).unwrap_or(&IDENTITY);
    Ok((apply_point(offset, at), apply_vector(offset, *normal)))
}

/// One exact named face on the permitted component; no proximity tie-break.
fn alignment_face<'a>(doc: &Document, st: &'a ModelState, component: u64, name: &str) -> Result<(&'a ModelBody, usize)> {
    let mut found = None;
    for body in component_bodies(doc, st, component) {
        for index in 0..body.body.topology().face_count() {
            if crate::naming::face_has_name(body, index, name) {
                if !crate::naming::face_name_exact(body, index) {
                    return Err(DocError::Invalid("alignment needs an exact persistent face identity".into()));
                }
                if found.replace((body, index)).is_some() {
                    return Err(DocError::Invalid("alignment face identity is ambiguous".into()));
                }
            }
        }
    }
    found.ok_or_else(|| DocError::Invalid("alignment face no longer exists on the origin's component".into()))
}

/// A named edge is the unique exact intersection of its named incident faces.
fn alignment_edge<'a>(doc: &Document, st: &'a ModelState, component: u64, name: &str) -> Result<(&'a ModelBody, usize)> {
    let parsed = crate::persistent_name::EdgeName::parse(name).map_err(|_| DocError::Invalid("alignment needs an exact edge identity".into()))?;
    if parsed.tie.is_some() || parsed.faces.is_empty() {
        return Err(DocError::Invalid("alignment edge identity is ambiguous".into()));
    }
    let mut owning: Option<&ModelBody> = None;
    let mut faces = Vec::new();
    for name in &parsed.faces {
        let (body, face) = alignment_face(doc, st, component, &name.to_string())?;
        if owning.is_some_and(|b| !std::ptr::eq(b, body)) {
            return Err(DocError::Invalid("alignment edge faces are on different bodies".into()));
        }
        if faces.contains(&face) {
            return Err(DocError::Invalid("alignment edge identity is ambiguous".into()));
        }
        owning = Some(body);
        faces.push(face);
    }
    let body = owning.ok_or_else(|| DocError::Invalid("alignment edge has no incident face".into()))?;
    let topology = body.body.topology();
    let mut found = (0..topology.edge_count()).filter(|&e| {
        let uses = topology.edge_faces(e);
        uses.len() == faces.len() && faces.iter().all(|f| uses.contains(f))
    });
    let edge = found.next().ok_or_else(|| DocError::Invalid("alignment edge no longer exists".into()))?;
    if found.next().is_some() {
        return Err(DocError::Invalid("alignment edge identity is ambiguous".into()));
    }
    Ok((body, edge))
}

pub(super) fn alignment_direction(doc: &Document, st: &ModelState, reference: &super::AlignmentRef, component: u64, origin: Vec3) -> Result<Vec3> {
    use super::AlignmentRef;
    let bad = |message: &str| DocError::Invalid(message.into());
    let owns = |feature| -> Result<()> {
        let f = doc.feature(feature).ok_or_else(|| bad("alignment feature no longer exists"))?;
        if f.component != component {
            return Err(bad("alignment reference is not on the origin's component"));
        }
        Ok(())
    };
    match reference {
        AlignmentRef::CircleCenter(rim) => {
            let (body, face) = alignment_face(doc, st, component, &rim.name)?;
            let (end_body, end) = alignment_face(doc, st, component, &rim.end)?;
            if !std::ptr::eq(body, end_body)
                || !matches!(solidcraft_kernel::face_surface(&body.body, face), Some(solidcraft_kernel::FaceSurface::Cylinder { .. }))
            {
                return Err(bad("alignment center must remain a cylindrical rim"));
            }
            let ends = solidcraft_kernel::face_edge_indices(&body.body, end);
            let mut shared = solidcraft_kernel::face_edge_indices(&body.body, face).into_iter().filter(|e| {
                ends.contains(e)
                    && body.body.edge_exact(*e).is_some_and(|e| matches!(e.curve, solidcraft_kernel::api::record::brep::Curve::Circle { .. }))
            });
            let edge = shared.next().ok_or_else(|| bad("alignment circle rim no longer exists"))?;
            if shared.next().is_some() {
                return Err(bad("alignment circle rim is ambiguous"));
            }
            let circle = solidcraft_kernel::edge_circle(&body.body, edge).ok_or_else(|| bad("alignment circle is unavailable"))?;
            let center = doc.model_body_offset(body).map_or(circle.center, |m| apply_point(m, circle.center));
            Ok(center - origin)
        }
        AlignmentRef::Edge { name } => {
            let (body, edge) = alignment_edge(doc, st, component, name)?;
            let direction = match body.body.edge_exact(edge).map(|e| e.curve) {
                Some(solidcraft_kernel::api::record::brep::Curve::Line { start, end }) => Vec3::from(end) - Vec3::from(start),
                Some(solidcraft_kernel::api::record::brep::Curve::Circle { .. }) => {
                    let c = solidcraft_kernel::edge_circle(&body.body, edge).ok_or_else(|| bad("alignment circle is unavailable"))?;
                    *c.axis
                }
                _ => return Err(bad("alignment edge must remain an exact line or circle")),
            };
            Ok(doc.model_body_offset(body).map_or(direction, |m| apply_vector(m, direction)))
        }
        AlignmentRef::Cylinder { name } => {
            let (body, face) = alignment_face(doc, st, component, name)?;
            match solidcraft_kernel::face_surface(&body.body, face) {
                Some(solidcraft_kernel::FaceSurface::Cylinder { axis, .. }) => {
                    let direction = *axis;
                    Ok(doc.model_body_offset(body).map_or(direction, |m| apply_vector(m, direction)))
                }
                _ => Err(bad("alignment reference must remain cylindrical")),
            }
        }
        AlignmentRef::Construction { feature } | AlignmentRef::ConstructionPlane { feature } => {
            owns(*feature)?;
            let plane = matches!(reference, AlignmentRef::ConstructionPlane { .. });
            let f = doc.feature(*feature).ok_or_else(|| bad("alignment feature no longer exists"))?;
            if if plane {
                !matches!(f.kind, crate::FeatureKind::ConstructionPlane { .. })
            } else {
                !matches!(f.kind, crate::FeatureKind::ConstructionAxis { .. })
            } {
                return Err(bad("alignment construction has the wrong kind"));
            }
            let mut found = st.construct.iter().filter(|c| c.feature == *feature);
            let c = found.next().ok_or_else(|| bad("alignment construction is not evaluated"))?;
            if found.next().is_some() {
                return Err(bad("alignment construction identity is ambiguous"));
            }
            match (&c.geom, plane) {
                (crate::construct::ConstructGeom::Axis { dir, .. }, false) => Ok(*dir),
                (crate::construct::ConstructGeom::Plane(p), true) => Ok(p.normal()),
                _ => Err(bad("alignment evaluated construction has the wrong kind")),
            }
        }
        AlignmentRef::SketchLine { sketch, curve } => {
            owns(*sketch)?;
            let ss = st.sketch(*sketch).ok_or_else(|| bad("alignment sketch no longer exists"))?;
            let index = ss.sketch.curve_index(curve).ok_or_else(|| bad("alignment line no longer exists"))?;
            if !matches!(ss.sketch.curves[index].kind, solidcraft_sketch::CurveKind::Line { .. }) {
                return Err(bad("alignment sketch curve must remain a line"));
            }
            let solidcraft_sketch::CurveKind::Line { a, b } = ss.sketch.curves[index].kind else {
                return Err(bad("alignment sketch curve must remain a line"));
            };
            let (a, b) = (
                ss.sketch.point(a).ok_or_else(|| bad("alignment endpoint is missing"))?,
                ss.sketch.point(b).ok_or_else(|| bad("alignment endpoint is missing"))?,
            );
            Ok(ss.plane.to_world(b) - ss.plane.to_world(a))
        }
        AlignmentRef::OriginAxis { axis } => match axis.as_str() {
            "X" => Ok(Vec3::X),
            "Y" => Ok(Vec3::Y),
            "Z" => Ok(Vec3::Z),
            _ => Err(bad("unknown alignment axis")),
        },
        AlignmentRef::OriginPlane { plane } => match plane.as_str() {
            "XY" => Ok(Vec3::Z),
            "XZ" => Ok(-Vec3::Y),
            "YZ" => Ok(Vec3::X),
            _ => Err(bad("unknown alignment plane")),
        },
    }
}

/// The unprojected direction of a secondary reference. The existing frame resolver performs
/// the one strict projection; legacy references retain their fallback policy.
pub(super) fn x_axis(doc: &Document, st: &ModelState, component: u64, x: Option<&XRef>, o: Vec3) -> Result<Option<Vec3>> {
    Ok(match x {
        None => None,
        Some(XRef::Dir(d)) => Some(*d),
        Some(XRef::Reference { reference, reverse }) => {
            let direction = alignment_direction(doc, st, reference, component, o)?;
            Some(if *reverse { -direction } else { direction })
        }
        Some(XRef::Planar { planar_face, reverse }) => {
            let (body, face) = alignment_face(doc, st, component, planar_face)?;
            let Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) = solidcraft_kernel::face_surface(&body.body, face) else {
                return Err(DocError::Invalid("alignment reference must remain planar".into()));
            };
            let n = doc.model_body_offset(body).map_or(*normal, |m| apply_vector(m, *normal));
            Some(if *reverse { -n } else { n })
        }
        Some(XRef::Face { face, pick }) => {
            let nf = named_face(doc, st, component, pick.unwrap_or(o), face)?;
            if let Some((_, n)) = nf.plane(false)? {
                Some(n)
            } else if let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, .. }) =
                solidcraft_kernel::face_surface(&nf.body.body, nf.face)
            {
                let origin = apply_point(&nf.offset, origin);
                let axis = apply_vector(&nf.offset, *axis);
                Some(cad_geom::cylinder::towards_axis(o.into(), origin.into(), axis.into()).into())
            } else {
                Some(nf.point - o)
            }
        }
    })
}

/// The persistent name of the exact trimmed face at `pick`, in component coordinates.
/// `round` prefers a cylinder or cone when faces meet at a rim.
pub fn face_name_at(doc: &Document, st: &ModelState, component: u64, pick: Vec3, round: bool) -> Option<String> {
    let mut best: Option<(f64, &ModelBody, usize, Vec3)> = None;
    for b in component_bodies(doc, st, component) {
        if b.body.is_mesh() {
            continue;
        }
        let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
        let Some(inv) = mat_inverse(&offset) else {
            continue;
        };
        let p = apply_point(&inv, pick);
        let tol = (b.body.size() * 1e-3).max(1e-3);
        let near = b.body.faces_within(p, tol * 5.0).ok()?;
        let nearest = near.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
        for (f, d) in near.into_iter().filter(|(_, d)| *d <= nearest + tol) {
            let is_round = matches!(
                solidcraft_kernel::face_surface(&b.body, f),
                Some(solidcraft_kernel::FaceSurface::Cylinder { .. } | solidcraft_kernel::FaceSurface::Cone { .. })
            );
            let score = d - if round && is_round { tol } else { 0.0 };
            if best.as_ref().is_none_or(|(s, ..)| score < *s) {
                best = Some((score, b, f, p));
            }
        }
    }
    let (_, b, f, p) = best?;
    b.picked_face_name(f, p)
}

/// The names of the faces of `component` that hold `pick` (the component's coordinates), each to its
/// body's tolerance: one inside a face, several on an edge or a corner. A face without a name is
/// left out.
pub fn face_names_holding(doc: &Document, st: &ModelState, component: u64, pick: Vec3) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for b in component_bodies(doc, st, component).into_iter().filter(|b| !b.body.is_mesh()) {
        let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
        let Some(p) = mat_inverse(&offset).map(|inv| apply_point(&inv, pick)) else { continue };
        let Ok(held) = b.body.faces_within(p, b.body.tolerance()) else { continue };
        let all = crate::naming::face_names(b);
        for name in held.into_iter().filter_map(|(f, _)| all.get(f)).filter(|n| !n.is_empty()) {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    names
}

/// Whether the face called `name` nearest `pick` (the component's coordinates) on the bodies of
/// `component` is a non-lemon torus whose trimmed surface does not contain `pick`.
pub fn face_is_off_surface_torus(doc: &Document, st: &ModelState, component: u64, pick: Vec3, name: &str) -> bool {
    named_face(doc, st, component, pick, name).is_ok_and(|f| matches!(named_torus_on_surface(&f, pick), (true, false)))
}

/// Whether the face called `name` nearest `pick` (the component's coordinates) on the bodies of
/// `component` is round: a cylinder, cone or non-lemon torus (whose surface contains `pick`), as
/// its exact surface says. `false` when no face has that name.
pub fn face_is_round(doc: &Document, st: &ModelState, component: u64, pick: Vec3, name: &str) -> bool {
    named_face(doc, st, component, pick, name).is_ok_and(|f| match solidcraft_kernel::face_surface(&f.body.body, f.face) {
        Some(solidcraft_kernel::FaceSurface::Cylinder { .. } | solidcraft_kernel::FaceSurface::Cone { .. }) => true,
        Some(s @ solidcraft_kernel::FaceSurface::Torus { .. }) => !s.is_lemon() && named_torus_on_surface(&f, pick).1,
        _ => false,
    })
}

/// The supporting axis of a round wall, without the name or location of either rim.
/// The saved pick only chooses a point along the line, not a restriction on axial travel.
pub fn round_face_axis(doc: &Document, st: &ModelState, component: u64, pick: Vec3, name: &str, x: Option<super::XRef>) -> Result<Snap> {
    let nf = named_face(doc, st, component, pick, name)?;
    if !matches!(
        solidcraft_kernel::face_surface(&nf.body.body, nf.face),
        Some(solidcraft_kernel::FaceSurface::Cylinder { .. } | solidcraft_kernel::FaceSurface::Cone { .. })
    ) {
        return Err(DocError::Invalid("joint origin: pick a cylindrical or conical wall".into()));
    }
    let at = nf.local(nf.point);
    // Normally the feature-derived face name identifies the wall on its own. Name the body
    // as well when two bodies share that face name, rather than taking another body's axis.
    let unique = crate::name_lookup::locate_axis_face(st, None, name, at)
        .and_then(|hit| st.bodies.get(hit.body))
        .is_some_and(|body| body.name == nf.body.name);
    let body = (!unique).then(|| nf.body.name.as_str().into());
    let geo = crate::construct::GeoRef::Face { at, name: Some(name.to_owned()), body };
    Ok(Snap::Axis { axis: Box::new(super::AxisRef::geo(geo)), pick: Some(pick), x })
}

/// The axis two between-faces walls `a` and `b` of `component` share when they are the flat ends
/// of one round part (#29653): a circle-centre snap at the first wall's end (in the order the
/// frame is built from, so either pick order saves the same snap) of the widest round face it
/// borders, so the origin between them sits on the part's axis wherever the walls were picked.
/// `None` (the picks' midpoint stays) when the walls are on different bodies, or the walls and
/// the faces they border are not all about one axis ([`solidcraft_kernel::common_axis`]: round
/// faces on it, planes square to it): a slot's walls, a plate's faces around a hole.
pub fn between_round_axis(doc: &Document, st: &ModelState, component: u64, a: &FacePick, b: &FacePick) -> Option<Snap> {
    let (a, b) = super::walls_in_order(a, b);
    let fa = between_face(doc, st, component, a).ok()?;
    let fb = between_face(doc, st, component, b).ok()?;
    if !std::ptr::eq(fa.body, fb.body) || fa.face == fb.face {
        return None;
    }
    fa.wall_plane(&a.face).ok()?;
    fb.wall_plane(&b.face).ok()?;
    let body = fa.body;
    let mut faces = vec![(&body.body, fa.face), (&body.body, fb.face)];
    let mut widest: Option<(f64, usize)> = None;
    for wall in [fa.face, fb.face] {
        for (f, _) in adjacent_faces(body, wall) {
            let radius = match solidcraft_kernel::face_surface(&body.body, f)? {
                solidcraft_kernel::FaceSurface::Cylinder { radius, .. } => radius,
                solidcraft_kernel::FaceSurface::Cone { .. } => 0.0,
                _ => return None,
            };
            if wall == fa.face && widest.is_none_or(|(w, _)| radius > w) {
                widest = Some((radius, f));
            }
            faces.push((&body.body, f));
        }
    }
    let (_, f) = widest?;
    let solidcraft_kernel::CommonAxis::About { .. } = solidcraft_kernel::common_axis(&faces).ok()? else {
        return None;
    };
    let face = crate::naming::face_names(body).get(f).filter(|n| !n.is_empty()).cloned()?;
    Some(Snap::CircleCenter { pick: a.pick, face: Some(face), end: Some(a.face.clone()), past_chamfer: false, x: None })
}

/// How far, in degrees, the two ends of a prism may lean apart and still be its ends
/// ([`between_prism_ends`]): the kernel's angular tolerance, the window this test has always had.
const PRISM_ENDS_DEGREES: f64 = 0.5;

/// The centre of the first wall (in the order the frame is built from) when between-faces walls
/// `a` and `b` of `component` are the two flat ends of one prism, an extruded profile of lines
/// and arcs (#32214): a face-centre snap there, so the origin between them sits at the ends'
/// centre, halfway along, wherever the walls were picked. The ends are told by their faces alone:
/// on one body, facing each other across material ([`solidcraft_kernel::midsurface::facing_planes`],
/// as the record has their sides), each with no hole in it, and bordered by the same faces, every
/// one of them running from one end to the other. `None` (the picks' midpoint stays) otherwise: a
/// slot's walls face each other across no material, a plate's faces around a hole have a hole in
/// them.
pub fn between_prism_ends(doc: &Document, st: &ModelState, component: u64, a: &FacePick, b: &FacePick) -> Option<Snap> {
    let (a, b) = super::walls_in_order(a, b);
    let fa = between_face(doc, st, component, a).ok()?;
    let fb = between_face(doc, st, component, b).ok()?;
    if !std::ptr::eq(fa.body, fb.body) || fa.face == fb.face || fa.body.body.is_mesh() {
        return None;
    }
    let body = fa.body;
    let topology = body.body.topology();
    let sides = |wall: usize| -> Option<std::collections::BTreeSet<usize>> {
        // One loop: no hole in the end.
        (topology.face_edge_loops(wall)?.len() == 1).then(|| adjacent_faces(body, wall).into_iter().map(|(f, _)| f).collect())
    };
    let (sa, sb) = (sides(fa.face)?, sides(fb.face)?);
    if sa.is_empty() || sa != sb || sa.contains(&fa.face) || sa.contains(&fb.face) {
        return None;
    }
    let outward = |f: &NamedFace| -> Option<solidcraft_kernel::midsurface::OutwardPlane> {
        let at = body.body.closest_to_point(&[f.face], &[], f.local(f.point).into()).ok()??.to;
        let out = body.body.face_normal_at(f.face, at.into()).ok()??;
        Some(solidcraft_kernel::midsurface::OutwardPlane { point: at, outward: [out.x, out.y, out.z] })
    };
    // Recognising the ends moves no geometry, so it keeps the angular window it always had
    // (`PRISM_ENDS_DEGREES`): an imported prism whose ends sit a little off parallel still offers
    // their centre. Parallel by length over the body (`facing_planes`), or drafted within it.
    let (pa, pb) = (outward(&fa)?, outward(&fb)?);
    let size = body.body.size();
    let parallel = solidcraft_kernel::midsurface::facing_planes(&pa, &pb, [size, size]).ok()?.is_some();
    if !parallel {
        let drafted = solidcraft_kernel::midsurface::drafted_planes(&pa, &pb, [size, size]).ok()??;
        (drafted.draft_degrees <= PRISM_ENDS_DEGREES).then_some(())?;
    }
    Some(Snap::FaceCenter { pick: a.pick, face: Some(a.face.clone()), x: None, mesh_centre: false })
}

/// The valid round end `(centre, outward_axis)` of cylindrical, conical or non-lemon torus face
/// `face` of `body` nearest `pick` (body coordinates): a pointed cone uses its base rim (never its
/// zero-radius apex), a cylinder or frustum uses whichever valid rim is nearer `pick`, and a
/// torus uses its centre and axis.
pub fn round_face_end_near(body: &solidcraft_kernel::Body, face: usize, pick: Vec3) -> Option<(Vec3, Vec3)> {
    if let Some(rf) =
        solidcraft_kernel::cylinder_between_rims(body, face).map(|cyl| RoundFace { cyl, cone_half_angle: None }).or_else(|| cone_round_in(body, face))
    {
        let along = solidcraft_kernel::affine::distance_along(rf.cyl.axis_point.into(), rf.cyl.axis.vec().into(), pick.into());
        let (at, dir) = rf.valid_ends(body.size()).into_iter().min_by(|(a, _), (b, _)| (along - *a).abs().total_cmp(&(along - *b).abs()))?;
        return Some((rf.cyl.axis_point + rf.cyl.axis * at, rf.cyl.axis * dir));
    }
    let surf @ solidcraft_kernel::FaceSurface::Torus { center, axis, .. } = solidcraft_kernel::face_surface(body, face)? else {
        return None;
    };
    (!surf.is_lemon()).then_some((center, *axis))
}

/// A circle-centre snap for the round end of a component's cylindrical or conical face centred at
/// `centre` (the component's coordinates; a circle given by its centre, where no face lies),
/// with the face's name and its end's: `None` when no named cylinder or cone ends there.
pub fn round_end_at(doc: &Document, st: &ModelState, component: u64, centre: Vec3) -> Option<Snap> {
    round_ends_at(doc, st, component, centre, None).into_iter().next()
}

/// All circle-centre snaps for cylindrical or conical faces of `component` whose direct end or
/// coaxial-bevel outer rim is centred at `centre` (component coordinates), ordered best first:
/// when `axis` is given, ends pointing along `axis` precede ends pointing opposite `axis`, which
/// precede other axes; within each tier, candidates within `1e-9` of the closest match prefer
/// direct ends over bevel outer rims and cylinders over cones.
pub fn round_ends_at(doc: &Document, st: &ModelState, component: u64, centre: Vec3, axis: Option<Vec3>) -> Vec<Snap> {
    let mut found: Vec<(u8, f64, bool, bool, Snap)> = Vec::new();
    for b in component_bodies(doc, st, component) {
        if b.body.is_mesh() {
            continue;
        }
        let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
        let Some(inv) = mat_inverse(&offset) else { continue };
        let p = apply_point(&inv, centre);
        let local_axis = axis.map(|z| apply_vector(&inv, z));
        let axis_tier = |end_dir: Vec3| -> u8 {
            match local_axis {
                None => 0,
                Some(want) => match solidcraft_kernel::direction_cosine(end_dir.into(), want.into()) {
                    Some(cos) if cos > 1.0 - 1e-9 => 0,
                    Some(cos) if cos < -(1.0 - 1e-9) => 1,
                    _ => 2,
                },
            }
        };
        let names = crate::naming::face_names(b);
        let size = b.body.size();
        let tol = (size * 1e-3).max(1e-3);
        for f in 0..b.body.face_count() {
            let Some(face) = names.get(f).filter(|n| !n.is_empty()) else { continue };
            let Some(rf) = solidcraft_kernel::cylinder_between_rims(&b.body, f)
                .map(|cyl| RoundFace { cyl, cone_half_angle: None })
                .or_else(|| cone_round_in(&b.body, f))
            else {
                continue;
            };
            let c = rf.cyl;
            let along = solidcraft_kernel::affine::distance_along(c.axis_point.into(), c.axis.vec().into(), p.into());
            let radial = (p - (c.axis_point + c.axis * along)).len();
            if !radial.is_finite() || radial > tol {
                continue;
            }
            for end_pair @ (at, dir) in rf.valid_ends(size) {
                let end_dir = c.axis * dir;
                let tier = axis_tier(end_dir);
                let off = radial + (along - at).abs();
                if off <= tol {
                    let end = rim_neighbour(b, f, &c, at).and_then(|n| names.get(n)).filter(|n| !n.is_empty()).cloned();
                    found.push((
                        tier,
                        off,
                        false,
                        rf.is_cone(),
                        Snap::CircleCenter { pick: centre, face: Some(face.clone()), end, past_chamfer: false, x: None },
                    ));
                }
                if !rf.is_cone() {
                    for (adj, bevel_at) in bevel_end_faces(b, f, &c, end_pair) {
                        let bevel_off = radial + (along - bevel_at).abs();
                        if bevel_off <= tol
                            && let Some(end_name) = names.get(adj).filter(|n| !n.is_empty()).cloned()
                        {
                            found.push((
                                tier,
                                bevel_off,
                                true,
                                false,
                                Snap::CircleCenter { pick: centre, face: Some(face.clone()), end: Some(end_name), past_chamfer: false, x: None },
                            ));
                        }
                    }
                }
            }
        }
    }
    let mut min_off = [f64::INFINITY; 3];
    for &(tier, off, ..) in &found {
        if let Some(slot) = min_off.get_mut(usize::from(tier)) {
            *slot = slot.min(off);
        }
    }
    found.sort_by(|a, b| {
        let near = |t: u8, o: f64| min_off.get(usize::from(t)).is_some_and(|&m| o <= m + 1e-9);
        let key = |(t, o, bevel, cone, _): &(u8, f64, bool, bool, Snap)| {
            let close = near(*t, *o);
            (*t, !close, if close { (*bevel, *cone) } else { (false, false) })
        };
        key(a).cmp(&key(b)).then_with(|| a.1.total_cmp(&b.1))
    });
    found.into_iter().map(|(.., snap)| snap).collect()
}

/// An exact circular edge axis snap for a named circular or partial-arc edge of `component`
/// centred at `centre` (component coordinates) and coaxial with `axis` when given: fallback when
/// the edge does not bound a cylindrical or conical face (for example a circular arc on a
/// standalone torus or spline wall).
pub fn round_edge_axis_at(doc: &Document, st: &ModelState, component: u64, centre: Vec3, axis: Option<Vec3>) -> Option<Snap> {
    let mut best: Option<(u8, f64, Snap)> = None;
    for b in component_bodies(doc, st, component) {
        if b.body.is_mesh() {
            continue;
        }
        let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
        let Some(inv) = mat_inverse(&offset) else { continue };
        let p = apply_point(&inv, centre);
        let local_axis = axis.map(|z| apply_vector(&inv, z));
        let size = b.body.size();
        let tol = (size * 1e-3).max(1e-3);
        let edge_names = crate::naming::edge_name_index(b);
        for e in 0..b.body.edge_count() {
            let Ok((ec_center, ec_axis, _)) = solidcraft_kernel::datum::edge_circle(&b.body, e) else { continue };
            let off = ec_center.dist(p);
            if !off.is_finite() || off > tol {
                continue;
            }
            let tier = match local_axis {
                None => 0u8,
                Some(want) => match solidcraft_kernel::direction_cosine(ec_axis.into(), want.into()) {
                    Some(cos) if cos > 1.0 - 1e-9 => 0,
                    Some(cos) if cos < -(1.0 - 1e-9) => 1,
                    _ => continue,
                },
            };
            let Some(name) = edge_names.names.get(e).filter(|n| !n.is_empty()).cloned() else { continue };
            let Ok(Some(mid)) = solidcraft_kernel::edge_middle(&b.body, e) else { continue };
            let better = best.as_ref().is_none_or(|&(bt, bo, _)| tier < bt || (tier == bt && off < bo));
            if better {
                let snap = Snap::Axis {
                    axis: Box::new(super::AxisRef::geo(crate::construct::GeoRef::Edge { at: mid, name: Some(name) })),
                    pick: Some(centre),
                    x: None,
                };
                best = Some((tier, off, snap));
            }
        }
    }
    best.map(|(.., snap)| snap)
}

/// Name the end a named circle-centre snap of `component` takes now (the face across the rim
/// there), so it keeps that end when the design changes. Other snaps, and one whose end is named
/// already, are left as they are.
pub fn pin_end(doc: &Document, st: &ModelState, component: u64, snap: &mut Snap) {
    let Snap::CircleCenter { pick, face: Some(face), end: end @ None, past_chamfer, .. } = snap else { return };
    let Ok(nf) = named_face(doc, st, component, *pick, face) else { return };
    let Some(own) = nf.own_round() else { return };
    let chosen = end_by_pick(&nf, &own, *pick);
    let neighbour = if *past_chamfer {
        flat_supports(&nf, &own).into_iter().find(|(end, _)| *end == chosen).map(|(_, support)| support.face)
    } else {
        rim_neighbour(nf.body, nf.face, &own.cyl, chosen.0)
    };
    *end = neighbour.and_then(|n| crate::naming::face_names(nf.body).get(n).cloned()).filter(|n| !n.is_empty());
}

/// The names of the faces across the rims at the ends of the cylindrical or conical face a named
/// circle-centre snap of `component` names (what its `end` can be, including planar ends
/// reachable across an added chamfer or fillet); empty when the snap names no round face.
pub fn end_faces(doc: &Document, st: &ModelState, component: u64, snap: &Snap) -> Vec<String> {
    let Snap::CircleCenter { pick, face: Some(face), past_chamfer, .. } = snap else { return Vec::new() };
    let Ok(nf) = named_face(doc, st, component, *pick, face) else { return Vec::new() };
    // A round face with one circular rim only (a hole into a cross bore) still has that end to name (#34468).
    let Some(own) = nf.own_round().or_else(|| nf.bounded_cylinder()) else { return Vec::new() };
    let names = crate::naming::face_names(nf.body);
    let mut out = Vec::new();
    let mut push = |f: usize| {
        if let Some(n) = names.get(f)
            && !n.is_empty()
            && !out.contains(n)
        {
            out.push(n.clone());
        }
    };
    if *past_chamfer {
        for (_, support) in flat_supports(&nf, &own) {
            push(support.face);
        }
        return out;
    }
    for end in own.valid_ends(nf.body.body.size()) {
        if let Some(direct) = rim_neighbour(nf.body, nf.face, &own.cyl, end.0) {
            push(direct);
        }
        if !own.is_cone() {
            for (across, _) in bevel_end_faces(nf.body, nf.face, &own.cyl, end) {
                push(across);
            }
        }
    }
    out
}

/// The face `model.faces` calls `name` (on the body called `body`, or any body): the component
/// it belongs to and a point on it in that component's coordinates, for a joint origin given by
/// a face's name. `Err` says why there is no one such face.
pub fn named_face_spot(doc: &Document, st: &ModelState, body: Option<&str>, name: &str) -> std::result::Result<(u64, Vec3), String> {
    let hit = crate::name_lookup::locate_one(st, body, name)?;
    let b = st.bodies.get(hit.body).ok_or_else(|| format!("no face is named `{name}`"))?;
    let spot = crate::naming::face_spot(b, hit.face).ok_or_else(|| format!("face `{name}` has no surface to pick"))?;
    let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
    Ok((doc.model_body_component(b), apply_point(&offset, spot.point)))
}
