//! Delete Face with healing extends the neighbours of the selected faces to close the gap.
//! SolidCore closes a ring groove across both circular rims and trims intersecting sphere
//! and plane extensions to their common circle.
//!
//! For a planar gap the body is rebuilt from its own schema 4 record. Faces away from the gap
//! are kept as they are. Each neighbouring face keeps its plane and its edges outside the gap.
//! A loop that ran entirely along deleted faces is dropped for a hole's rim or a boss's
//! footprint, or restored at the moved corners for a face enclosed by rounds. A corner on the
//! gap moves to where its planes meet the neighbours across the gap (a fillet's tangent points
//! go to the sharp corner; the nearest such corner, or, for rounds alone that it does not close,
//! the one where the faces beside the rounds meet, [`flanks`]), and the stretch of loop that
//! bordered deleted faces closes with a straight edge between the moved corners. A corner left on
//! one neighbour only, with nowhere to move (the apex of a V notch or groove), drops out of that
//! edge. Where the gap is left between neighbours on one plane, that plane extends across it: the
//! region is filled and the faces on the plane become one. If the planes cannot close the gap, a
//! chain of curved fillet faces can also be taken off together where the kernel can restore their sharp edges, and a
//! flat face whose curved neighbour cannot move (a top between a groove's wall and a round or
//! spline side) goes to SolidCore, which extends every neighbour on its own surface to meet. So
//! does a round that fillet removal cannot take (the middle of a tangent chain of rounds, whose
//! rounds either side stretch along their length to meet each other and the faces beyond).
//! Curved faces refused as a whole that lie in parts that share no edge (the chamfers on the ends
//! of a spline's teeth) are taken off one part after another.
//! A round that ends in a later round's free-form corner patch, which no extension closes, takes
//! the later round off with it, and the later round goes back on round the new sharp edge
//! ([`later_round`]).
//!
//! A cone beside the gap (a countersink's end, when one of its flat strips goes) stretches as a
//! cylinder does: its corners slide round it to where the planes across the gap meet it, and
//! where it closes along one of those planes it meets it in that plane's section of it, an exact
//! conic ([`cone`]).
//!
//! Chamfer strips side by side, flat and curved ones, come off as one run ([`chamfer_run`]).
//!
//! The curved strip of a chamfer at a rounded corner, picked alone, goes by the flat ones beside it
//! running on to a mitre where nothing else closes the gap ([`mitre`]). A flat strip whose curved
//! ones are gone already goes by the walls under it running on ([`one_face`]). Any other strip
//! picked alone goes alone too: a strip beside it that bends or turns away from the gap is closed
//! by a small flat end face, which goes along when the strip on its other side does.
//!
//! A face whose whole outline lies on the cylinder beside it goes by that cylinder running on over
//! it ([`run_over`]), and so does a patch of that kind an extension closed the gap with.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use solidcore_ops::cap::{is_face_on_plane, is_point_on_plane};
use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve, Frame, Loop, Surface};
use solidcraft_geom::Aabb3;

use crate::assemble::{AFace, AUse, Assembly, Finish};
use crate::body::Body;
use crate::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side, faces_of};
use crate::offset::{Surf, surf_of};
use crate::{KernelError, Result, guard};

mod chamfer_run;
mod cone;
mod later_round;
mod mitre;
mod one_face;
mod run_over;
use cone::Cone;

fn fail(m: impl Into<String>) -> KernelError {
    KernelError::Invalid(format!("Delete Face: {}", m.into()))
}

/// How the neighbours of a selection extend to close it ([`heal_from_extensions`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Closing {
    /// One boundary loop ([`solidcore_ops::trim::remove_extending_neighbours`]).
    OneLoop,
    /// One boundary loop, at shorter distances and with round ends capped where solidcore's own
    /// one leaves it open ([`solidcore_ops::trim::remove_extending_neighbours_retrying`]).
    Retrying,
    /// Two loops whose extensions cross ([`solidcore_ops::trim::remove_feature_with_crossing_patches`]).
    CrossingPair,
    /// Two loops neither of which closes alone, the neighbours along one meeting those along the
    /// other ([`solidcore_ops::trim::remove_ring_extending_neighbours`]).
    Ring,
    /// Any number of loops, each neighbour run on across its own part of the opening
    /// ([`solidcore_ops::trim::remove_closing_openings`]).
    Openings,
}

/// solidcore's tries at closing a gap, beside each other, each under the token of its own try,
/// which one closing before it stops.
fn tries_beside(places: &[usize], attempt: &solidcore_ops::trim::ExtensionTry<'_>) -> Option<(solidcore_ops::Body, solidcore_ops::history::History)> {
    crate::par::first_beside(places, |place| match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, || attempt(place)),
        None => attempt(place),
    })
}

/// Extend the supports of a recognized feature. Carry the original face and edge names into the repaired body.
fn heal_from_extensions(body: &Body, selected: &BTreeSet<usize>, neighbours: &BTreeSet<usize>, closing: Closing) -> Result<Option<Body>> {
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (operand, order) = &*form;
    let picks: Vec<_> = selected.iter().copied().collect();
    drop(solidcore_ops::session::take_failure_detail());
    let heal = || -> solidcore_ops::Result<_> {
        let removed = match closing {
            Closing::OneLoop => solidcore_ops::trim::remove_extending_neighbours(operand, order, &picks)?,
            Closing::Retrying => solidcore_ops::trim::remove_extending_neighbours_retrying(operand, order, &picks, tries_beside)?,
            Closing::Ring => solidcore_ops::trim::remove_ring_extending_neighbours(operand, order, &picks, tries_beside)?,
            Closing::Openings => solidcore_ops::trim::remove_closing_openings(operand, order, &picks)?,
            Closing::CrossingPair => solidcore_ops::trim::remove_feature_with_crossing_patches(operand, order, &picks)?,
        };
        let Some((healed, history)) = removed else {
            return Ok(None);
        };
        Ok(Some((healed.to_record()?.0, history)))
    };
    let result = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, heal),
        None => heal(),
    }
    .map_err(|e| match e {
        solidcore_ops::Error::Internal(message) => KernelError::Internal(format!("Delete Face: {message}")),
        other => {
            let reason = solidcore_ops::session::take_failure_detail().unwrap_or_else(|| other.to_string());
            KernelError::Failed(format!("Delete Face: {reason}"))
        }
    })?;
    let Some((record, history)) = result else { return Ok(None) };
    let history = crate::record::from_ops_edit(&record, history, neighbours);
    Ok(Some(Body::from_record(record)?.with_history_counts(history, &crate::record::counts(&[body]))?.unchecked_as_in(&[body])))
}

/// A ball between three round strips is tangent along each whole boundary when
/// its centre is on each cylinder axis and its radius and outward side agree.
fn ball_end(rec: &solidcore_record::brep::Brep, face: usize, adjacent: &impl Fn(usize) -> BTreeSet<usize>) -> bool {
    let Some(Surf::Sphere { c, r, convex }) = surf_of(rec, face) else { return false };
    let around = adjacent(face);
    around.len() == 3
        && around.into_iter().all(|side| {
            matches!(surf_of(rec, side), Some(Surf::Cylinder { o, a, r: sr, convex: outward })
            if outward == convex && (sr - r).abs() <= rec.tolerance && (c - o).cross(a).len() <= rec.tolerance)
        })
}

/// Removing a straight round growing into rolling-ball corners also removes its end
/// patches. The other strips at each corner remain supports and extend to meet.
fn round_junction_faces(
    rec: &solidcore_record::brep::Brep,
    selected: &BTreeSet<usize>,
    adjacent: &impl Fn(usize) -> BTreeSet<usize>,
) -> Option<BTreeSet<usize>> {
    let mut removed = selected.clone();
    let mut has_corner = false;
    for &face in selected {
        if ball_end(rec, face, adjacent) {
            has_corner = true;
            continue;
        }
        let Some(Surf::Cylinder { o, a, r, .. }) = surf_of(rec, face) else { return None };
        let around = adjacent(face);
        if around.len() != 4 {
            return None;
        }
        let supports = around
            .iter()
            .filter(|&&f| {
                matches!(surf_of(rec, f), Some(Surf::Plane { n, d })
            if n.dot(a).abs() * r <= rec.tolerance && ((n.dot(o) - d).abs() - r).abs() <= rec.tolerance)
            })
            .count();
        if supports != 2 {
            return None;
        }
        for end in around {
            if ball_end(rec, end, adjacent) {
                removed.insert(end);
                has_corner = true;
            } else if !matches!(surf_of(rec, end), Some(Surf::Plane { .. })) {
                return None;
            }
        }
    }
    has_corner.then_some(removed)
}

type Key = (i64, i64, i64);

/// A short name for the kind of surface face `f` lies on, for refusal messages that tell the
/// user what a face is and how to get past the refusal.
fn surface_kind(rec: &solidcore_record::brep::Brep, f: usize) -> &'static str {
    match surf_of(rec, f) {
        Some(Surf::Plane { .. }) => "a plane",
        Some(Surf::Cylinder { .. }) => "a cylinder",
        Some(Surf::Sphere { .. }) => "a sphere",
        Some(Surf::Cone { .. }) => "a cone",
        Some(Surf::Torus { .. }) => "a torus (as a fillet or round often is)",
        None => "a free-form (spline) face",
    }
}

/// A length or coordinate for a message: to a thousandth, without trailing zeros or `-0`.
fn number_in_words(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { "0".to_string() } else { format!("{r}") }
}

/// Face `f` as a user finds it in the view: the kind of surface, which way a flat face looks,
/// and `point`, a point inside its edges, in millimetres, where the body could give one.
fn face_in_words(rec: &Brep, f: usize, point: Option<Vec3>) -> String {
    let kind = match surf_of(rec, f) {
        Some(Surf::Plane { n, .. }) => {
            let axis = [(n.x, "X", "", ""), (n.y, "Y", "", ""), (n.z, "Z", " (up)", " (down)")]
                .into_iter()
                .find(|(c, ..)| c.abs() > 1.0 - 1e-9)
                .map(|(c, name, up, down)| if c > 0.0 { format!("+{name}{up}") } else { format!("-{name}{down}") });
            let facing = axis.unwrap_or_else(|| format!("({}, {}, {})", number_in_words(n.x), number_in_words(n.y), number_in_words(n.z)));
            format!("the flat face facing {facing}")
        }
        Some(Surf::Cylinder { .. }) => "the cylindrical face".to_string(),
        Some(Surf::Sphere { .. }) => "the spherical face".to_string(),
        Some(Surf::Cone { .. }) => "the conical face".to_string(),
        Some(Surf::Torus { .. }) => "the round (torus) face".to_string(),
        None => "the free-form face".to_string(),
    };
    match point {
        Some(p) => format!("{kind} at ({}, {}, {})", number_in_words(p.x), number_in_words(p.y), number_in_words(p.z)),
        None => kind,
    }
}

/// The refusal of a selection that would leave face `fi`, which it does not take, with no edges
/// left: names that face and every other one left with only deleted faces around it in words
/// ([`face_in_words`]), and says what to pick instead (#34320).
fn loses_its_boundary(body: &Body, rec: &Brep, del: &BTreeSet<usize>, fi: usize) -> KernelError {
    let stranded = (0..rec.faces.len()).filter(|&f| {
        f != fi
            && !del.contains(&f)
            && rec.faces.get(f).is_some_and(|face| {
                face.loops.iter().all(|l| match l {
                    Loop::Edges { edges } => edges
                        .iter()
                        .all(|u| rec.edges.get(u.edge as usize).is_some_and(|e| faces_of(e).into_iter().all(|g| g == f || del.contains(&g)))),
                    Loop::Vertex { .. } => false,
                })
            })
    });
    // One query for the whole body names every face; without it the faces go unplaced.
    let points = crate::surface_untrim::face_points(body).ok();
    let faces: Vec<String> =
        std::iter::once(fi).chain(stranded).map(|f| face_in_words(rec, f, points.as_ref().and_then(|p| p.get(f).copied()))).collect();
    let (named, them, it, it_is) = match faces.as_slice() {
        [one] => (one.clone(), "that face", "it", "it is"),
        [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "those faces", "them", "they are"),
        [] => (String::new(), "that face", "it", "it is"),
    };
    fail(format!(
        "{named} would be left with no edges, because every face around {it} is deleted and {it_is} not. \
         Add {them} to the selection, keep a face next to {it}, or delete the whole body instead"
    ))
}

/// The lowest curved neighbour `f` of a chosen face `by` that `takes` does not take, as `(f, by)`.
fn curved_neighbour(rec: &Brep, del: &BTreeSet<usize>, takes: impl Fn(usize) -> bool) -> Option<(usize, usize)> {
    let mut found: BTreeSet<(usize, usize)> = BTreeSet::new();
    for &d in del {
        let Some(face) = rec.faces.get(d) else { continue };
        for l in &face.loops {
            let Loop::Edges { edges } = l else { continue };
            for oe in edges {
                let Some(e) = rec.edges.get(oe.edge as usize) else { continue };
                for f in faces_of(e) {
                    if !del.contains(&f) && !matches!(surf_of(rec, f), Some(Surf::Plane { .. })) && !takes(f) {
                        found.insert((f, d));
                    }
                }
            }
        }
    }
    found.into_iter().next()
}

/// The radius a face rounds with: a cylinder's, a ball's, or a torus's tube.
fn round_radius(rec: &Brep, f: usize) -> Option<f64> {
    match surf_of(rec, f)? {
        Surf::Cylinder { r, .. } | Surf::Sphere { r, .. } | Surf::Torus { r, .. } => Some(r),
        _ => None,
    }
}

/// A curved face left out of a picked chain that carries it on: it meets a picked face tangentially
/// along their edge, and is no wider a round than the picked ones (a curved wall a round is
/// tangent to is not one of them). As `(f, by)`, the lowest first.
fn next_in_chain(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Option<(usize, usize)> {
    // A free-form round has no radius to compare by, so the picked ones that have one decide.
    let picked: Vec<f64> = del.iter().filter_map(|&d| round_radius(rec, d)).collect();
    let alike = |f: usize| round_radius(rec, f).is_none_or(|a| picked.is_empty() || picked.iter().any(|b| (a - b).abs() <= 1e-6 * a.max(1.0)));
    let mut found: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
    for (e, edge) in rec.edges.iter().enumerate() {
        let faces = faces_of(edge);
        for &f in faces.iter().filter(|&&f| !del.contains(&f) && !matches!(surf_of(rec, f), Some(Surf::Plane { .. }))) {
            found.extend(faces.iter().filter(|&&d| del.contains(&d) && alike(f)).map(|&d| (f, d, e)));
        }
    }
    found.into_iter().find(|&(_, _, e)| crate::blend::smooth_joins(body, &[e]).is_ok_and(|s| s.first() == Some(&true))).map(|(f, d, _)| (f, d))
}

#[cfg(test)]
std::thread_local! {
    /// For tests: how often this thread worded a [`curved_refusal`].
    static WORDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The refusal for a gap that a curved neighbour `f` of face `by` cannot close.
fn curved_refusal(body: &Body, rec: &Brep, del: &BTreeSet<usize>, by: usize, f: usize) -> KernelError {
    #[cfg(test)]
    WORDED.with(|n| n.set(n.get() + 1));
    let next = (round_chain(rec, del)).then(|| next_in_chain(body, rec, del)).flatten();
    let (f, by) = next.unwrap_or((f, by));
    let reason = if matches!(surf_of(rec, by), Some(Surf::Plane { .. })) {
        "healing this selection requires planar neighbours to close the gap. If a feature created the selected face, edit that feature in the timeline".to_owned()
    } else if next.is_some() {
        format!(
            "face {f} may be a round or chamfer of this chain too: include it, or take off the feature that made the selected faces in the timeline"
        )
    } else if round_chain(rec, del) {
        // Several curved faces are already picked: asking for "all the round faces" would be a
        // guess (they may be all there are), so say what is known: nothing could be removed.
        // Face `f` is not named: it is only the face the walk stopped at (a tube's bore wall or
        // outer wall), which is not a round the user could add (#31702).
        "no round or chamfer could be taken off with this selection; take off the feature that made the selected faces in the timeline".to_owned()
    } else {
        format!(
            "to remove a tangent chain of rounds, select all the round faces. Include face {f} if it should go too, or take off the feature that made it in the timeline"
        )
    };
    fail(format!("face {by} ({}), borders face {f}, {}: {reason}", surface_kind(rec, by), surface_kind(rec, f)))
}

/// The refusal for a round that ends in face `f`, the corner patch of a later round, which
/// Delete Face could not rebuild for the round's sharp edge ([`later_round`]).
fn corner_patch_refusal(rec: &Brep, by: usize, f: usize) -> KernelError {
    fail(format!(
        "face {by} ({}) ends in face {f}, the corner of a round made after it, and Delete Face could not rebuild that corner for a sharp edge. Take off the later round in the timeline first, or the feature that made face {by}",
        surface_kind(rec, by)
    ))
}

/// Where the planes `n · x = d` of `a`, `b` and `c` meet, when they meet in one point.
fn corner_of(a: (Vec3, f64), b: (Vec3, f64), c: (Vec3, f64)) -> Option<Vec3> {
    solidcore_ops::cap::three_planes_point([(arr(a.0), a.1), (arr(b.0), b.1), (arr(c.0), c.1)]).map(Vec3::from)
}

/// Whether `p` lies within `tol` of the plane `n · x = d`.
fn on_plane(p: Vec3, (n, d): (Vec3, f64), tol: f64) -> bool {
    is_point_on_plane(arr(p), arr(n), d, tol)
}

/// Key of a point for sharing vertices and edges between rebuilt faces.
fn key(p: Vec3, q: f64) -> Key {
    let r = |x: f64| (x / q).round() as i64;
    (r(p.x), r(p.y), r(p.z))
}

/// The vertices and straight edges the rebuilt faces share, by where they are.
struct Shared {
    q: f64,
    vertices: HashMap<Key, u32>,
    lines: HashMap<(Key, Key), u32>,
    arcs: HashMap<(Key, Key, Key), u32>,
    conics: HashMap<(Key, Key), u32>,
}

impl Shared {
    fn vertex(&mut self, asm: &mut Assembly, p: Vec3) -> Result<u32> {
        let k = key(p, self.q);
        if let Some(v) = self.vertices.get(&k) {
            return Ok(*v);
        }
        let v = asm.vertex(p)?;
        self.vertices.insert(k, v);
        Ok(v)
    }

    /// The straight edge from `a` to `b`, made once and used both ways.
    fn line(&mut self, asm: &mut Assembly, a: Vec3, b: Vec3) -> Result<AUse> {
        let (ka, kb) = (key(a, self.q), key(b, self.q));
        if let Some(e) = self.lines.get(&(ka, kb)) {
            return Ok(AUse { edge: *e, forward: true, given: None });
        }
        if let Some(e) = self.lines.get(&(kb, ka)) {
            return Ok(AUse { edge: *e, forward: false, given: None });
        }
        let (va, vb) = (self.vertex(asm, a)?, self.vertex(asm, b)?);
        let e = asm.line(va, vb)?;
        self.lines.insert((ka, kb), e);
        Ok(AUse { edge: e, forward: true, given: None })
    }

    /// The conic section `curve` from `a` to `b` (t from 0 to 1), made once and used both ways.
    fn conic(&mut self, asm: &mut Assembly, a: Vec3, b: Vec3, curve: Curve) -> Result<AUse> {
        let (ka, kb) = (key(a, self.q), key(b, self.q));
        if let Some(e) = self.conics.get(&(ka, kb)) {
            return Ok(AUse { edge: *e, forward: true, given: None });
        }
        if let Some(e) = self.conics.get(&(kb, ka)) {
            return Ok(AUse { edge: *e, forward: false, given: None });
        }
        let (va, vb) = (self.vertex(asm, a)?, self.vertex(asm, b)?);
        let e = asm.edge(curve, [0.0, 1.0], va, vb)?;
        self.conics.insert((ka, kb), e);
        Ok(AUse { edge: e, forward: true, given: None })
    }

    /// The edge closing a gap from `x` to `y`: where both lie on a stretching cone or a mitred
    /// cylinder ([`Gap::mitred`]) and on one plane (this face's, or a neighbour's), the plane's
    /// section of it; else straight.
    #[allow(clippy::too_many_arguments)]
    fn closing_edge(
        &mut self,
        asm: &mut Assembly,
        x: Vec3,
        y: Vec3,
        plane: Option<(Vec3, f64)>,
        planes: &HashMap<usize, (Vec3, f64)>,
        cones: &BTreeMap<usize, Cone>,
        mitred: &BTreeMap<usize, Wrap>,
    ) -> Result<AUse> {
        let tol = self.q * 10.0;
        let on = |pl: &(Vec3, f64)| on_plane(x, *pl, tol) && on_plane(y, *pl, tol);
        let mut candidates: Vec<(Vec3, f64)> = plane.filter(on).into_iter().collect();
        let mut others: Vec<(usize, (Vec3, f64))> = planes.iter().map(|(f, p)| (*f, *p)).filter(|(_, p)| on(p)).collect();
        others.sort_by_key(|(f, _)| *f);
        candidates.extend(others.into_iter().map(|(_, p)| p));
        for c in cones.values() {
            if !(c.on_wall(x, tol) && c.on_wall(y, tol)) || c.ruling(x, y, tol) {
                continue;
            }
            if let Some(curve) = candidates.iter().find_map(|(n, _)| c.section(*n, x, y, self.q)) {
                return self.conic(asm, x, y, curve);
            }
            // Two cones meeting across the gap: the plane of their meeting's section.
            let met = cones.values().filter(|o| o.on_wall(x, tol) && o.on_wall(y, tol)).filter_map(|o| c.meeting(o, tol)).find(on);
            if let Some(curve) = met.and_then(|(n, _)| c.section(n, x, y, self.q)) {
                return self.conic(asm, x, y, curve);
            }
        }
        // A stretching cylinder cut by a plane at a slant (a round past the mitre whose partner
        // went): the plane's ellipse on it.
        for w in mitred.values() {
            if !(w.on_wall(arr(x), tol) && w.on_wall(arr(y), tol)) || w.runs_along_axis(arr(x), arr(y), tol) {
                continue;
            }
            if let Some(curve) = candidates.iter().find_map(|(n, _)| w.plane_section(arr(*n), arr(x), arr(y), self.q)) {
                return self.conic(asm, x, y, curve);
            }
        }
        self.line(asm, x, y)
    }

    /// The arc from `a` to `b` about `c` normal to `axis`, on `out`'s side of the chord (where the
    /// deleted face's material lay), made once and used both ways.
    fn arc(&mut self, asm: &mut Assembly, a: Vec3, b: Vec3, c: Vec3, axis: Vec3, out: Vec3) -> Result<AUse> {
        let (ka, kb, kc) = (key(a, self.q), key(b, self.q), key(c, self.q));
        if let Some(e) = self.arcs.get(&(ka, kb, kc)) {
            return Ok(AUse { edge: *e, forward: true, given: None });
        }
        if let Some(e) = self.arcs.get(&(kb, ka, kc)) {
            return Ok(AUse { edge: *e, forward: false, given: None });
        }
        let arc = solidcore_ops::cylinder_circle::arc_toward(arr(a), arr(b), arr(c), arr(axis), arr(out), self.q * 10.0)
            .ok_or_else(|| fail("an arc with no side to go round"))?;
        let (va, vb) = (self.vertex(asm, a)?, self.vertex(asm, b)?);
        let frame = Frame { origin: arr(c), x_axis: arc.x_axis, y_axis: arc.y_axis };
        let e = asm.edge(Curve::Circle { frame, radius: arc.radius }, [0.0, arc.sweep], va, vb)?;
        self.arcs.insert((ka, kb, kc), e);
        Ok(AUse { edge: e, forward: true, given: None })
    }
}

/// A cylinder neighbour that closes round over the gap: axis point, unit axis and radius.
type Wrap = solidcore_ops::cylinder_circle::Cylinder;

/// Whether edge `e` is used twice in loop `l`: a face's own seam, a ruling used both ways.
fn seam_of(l: &[AUse], e: u32) -> bool {
    l.iter().filter(|u| u.edge == e).count() == 2
}

/// Whether the loops of cylinder face `w` close round over the gap: each meets it along two rulings
/// one deleted plane borders, ending on the same circles, and every other edge runs along those
/// circles or is the face's own seam.
fn wraps_loops(
    asm: &Assembly,
    rec: &Brep,
    efaces: &HashMap<u32, Vec<usize>>,
    del: &BTreeSet<usize>,
    loops: &[Vec<AUse>],
    w: &Wrap,
    tol: f64,
) -> bool {
    let gap_edge = |e: u32| on_gap(efaces, del, e);
    let ruling = |u: &AUse| {
        asm.edges.get(u.edge as usize).is_some_and(|e| match &e.curve {
            Curve::Line { start, end } => w.runs_along_axis(arr(Vec3::from(*start)), arr(Vec3::from(*end)), tol),
            _ => false,
        })
    };
    let on_circle = |e: u32, h: f64| {
        asm.edges.get(e as usize).is_some_and(|edge| match &edge.curve {
            Curve::Circle { frame, radius } => w.is_circle_at(frame.origin, frame.x_axis, frame.y_axis, *radius, h, tol),
            _ => false,
        })
    };
    let borders = |u: &AUse| -> BTreeSet<usize> { efaces.get(&u.edge).into_iter().flatten().copied().filter(|x| del.contains(x)).collect() };
    let mut ends: Option<(f64, f64)> = None;
    for l in loops {
        let on: Vec<usize> = (0..l.len()).filter(|k| l.get(*k).is_some_and(|u| gap_edge(u.edge))).collect();
        match on[..] {
            [] => continue,
            [i, j] if j - i != 1 && !(i == 0 && j + 1 == l.len()) => {}
            _ => return false,
        }
        let (Some(ui), Some(uj)) = (on.first().and_then(|k| l.get(*k)), on.get(1).and_then(|k| l.get(*k))) else { return false };
        if !(ruling(ui) && ruling(uj)) || ends.is_some() {
            return false;
        }
        let Some((a, b)) = asm.ends(ui).and_then(|(a, b)| Some((asm.point(a)?, asm.point(b)?))) else { return false };
        let Some((r, s)) = asm.ends(uj).and_then(|(r, s)| Some((asm.point(r)?, asm.point(s)?))) else { return false };
        // One deleted plane borders both rulings, and the rulings end on the same circles.
        let shared: Vec<usize> = borders(ui).intersection(&borders(uj)).copied().collect();
        let [by] = shared[..] else { return false };
        if !matches!(surf_of(rec, by), Some(Surf::Plane { .. })) || !w.same_circle(arr(a), arr(s), tol) || !w.same_circle(arr(r), arr(b), tol) {
            return false;
        }
        let (h1, h2) = (w.height(arr(a)), w.height(arr(b)));
        if !l.iter().filter(|u| !gap_edge(u.edge)).all(|u| on_circle(u.edge, h1) || on_circle(u.edge, h2) || (seam_of(l, u.edge) && ruling(u))) {
            return false;
        }
        ends = Some((h1.min(h2), h1.max(h2)));
    }
    // A pocketed flat's end walls lie inside the solid, past these circles.
    let Some((lo, hi)) = ends else { return false };
    loops.iter().flatten().all(|u| {
        asm.ends(u).is_some_and(|(a, b)| [a, b].iter().all(|v| asm.point(*v).is_some_and(|p| (lo - tol..=hi + tol).contains(&w.height(arr(p))))))
    })
}

/// The circle where plane `n·x = d` cuts a cylinder of `wraps` square to it, if `a` and `b`
/// both lie on it: its centre and axis.
fn wrap_circle(wraps: &BTreeMap<usize, Wrap>, n: Vec3, d: f64, a: Vec3, b: Vec3, tol: f64) -> Option<(Vec3, Vec3)> {
    wraps.values().find_map(|w| Some((Vec3::from(w.plane_circle(arr(n), d, arr(a), arr(b), tol)?), Vec3::from(w.axis))))
}

fn arr(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The corners along a gap stretch, closed to `a`: straight edges between them, with corners
/// that coincide or lie in line with their neighbours dropped (two rounds meeting in a mitre
/// leave the sharp corner between them).
fn close(pts: Vec<Vec3>, a: Vec3, q: f64) -> Vec<(Vec3, Vec3)> {
    let mut c: Vec<Vec3> = Vec::new();
    for p in pts.into_iter().chain(std::iter::once(a)) {
        if c.last().is_some_and(|l| l.dist(p) <= q * 10.0) {
            continue;
        }
        if let [.., x, y] = c[..]
            && (y - x).cross(p - y).len() <= q * 10.0 * (p - x).len()
            && (y - x).dot(p - y) > 0.0
        {
            c.pop();
        }
        c.push(p);
    }
    c.windows(2).filter_map(|w| Some((*w.first()?, *w.get(1)?))).collect()
}

/// The edges closing a gap stretch through `pts` back to `a` on a plane neighbour: one arc on a
/// wrapping cylinder's circle (its ends stay), else straight edges ([`close`]), each a plane's
/// section of a stretching cone where it runs along one ([`Shared::closing_edge`]).
#[allow(clippy::too_many_arguments)]
fn closing(
    shared: &mut Shared,
    asm: &mut Assembly,
    pts: Vec<Vec3>,
    a: Vec3,
    plane: Option<(Vec3, f64)>,
    out: Option<Vec3>,
    wraps: &BTreeMap<usize, Wrap>,
    planes: &HashMap<usize, (Vec3, f64)>,
    cones: &BTreeMap<usize, Cone>,
    mitred: &BTreeMap<usize, Wrap>,
) -> Result<Vec<AUse>> {
    let q = shared.q;
    if let (Some((n, d)), Some(out), Some(&first)) = (plane, out, pts.first())
        && key(first, q) != key(a, q)
        && let Some((c, ax)) = wrap_circle(wraps, n, d, first, a, q * 100.0)
    {
        return Ok(vec![shared.arc(asm, first, a, c, ax, out)?]);
    }
    close(pts, a, q).into_iter().map(|(x, y)| shared.closing_edge(asm, x, y, plane, planes, cones, mitred)).collect()
}

/// Whether the use's edge has a corner that moves.
fn corner_moves(asm: &Assembly, moved: &HashMap<u32, Vec3>, u: &AUse) -> bool {
    asm.ends(u).is_some_and(|(a, b)| moved.contains_key(&a) || moved.contains_key(&b))
}

/// Where vertex `v` is after the corners move.
fn position(asm: &Assembly, moved: &HashMap<u32, Vec3>, v: u32) -> Result<Vec3> {
    moved.get(&v).copied().or_else(|| asm.point(v)).ok_or_else(|| fail("vertex"))
}

/// Whether face `g` lies on `plane` within `tol`: its own plane points the same way and every
/// corner of its loops is on `plane` ([`is_face_on_plane`]).
fn face_on_plane(asm: &Assembly, planes: &HashMap<usize, (Vec3, f64)>, g: usize, plane: (Vec3, f64), tol: f64) -> bool {
    let (Some(own), Some(face)) = (planes.get(&g), asm.faces.get(g).and_then(Option::as_ref)) else { return false };
    let corners: Vec<[f64; 3]> = face.loops.iter().flatten().filter_map(|u| asm.ends(u)).filter_map(|(a, _)| asm.point(a)).map(arr).collect();
    is_face_on_plane(arr(own.0), &corners, arr(plane.0), plane.1, tol)
}

/// Face `i`, or the face it was merged into.
fn surviving(alias: &HashMap<usize, usize>, mut i: usize) -> usize {
    while let Some(j) = alias.get(&i) {
        i = *j;
    }
    i
}

/// Loop `a` and loop `b` joined along the edge `e` that each uses once (in opposite
/// directions): `a` from after `e` round to before it, then `b` likewise. `None` when `e` is
/// not used exactly once in each, both run it the same way, or the joined loop would use an
/// edge twice.
fn splice(a: &[AUse], b: &[AUse], e: u32) -> Option<Vec<AUse>> {
    let once = |l: &[AUse]| if l.iter().filter(|u| u.edge == e).count() == 1 { l.iter().position(|u| u.edge == e) } else { None };
    let (i, j) = (once(a)?, once(b)?);
    if a.get(i)?.forward == b.get(j)?.forward {
        return None;
    }
    let out: Vec<AUse> = a.iter().skip(i + 1).chain(a.iter().take(i)).chain(b.iter().skip(j + 1)).chain(b.iter().take(j)).cloned().collect();
    let edges: HashSet<u32> = out.iter().map(|u| u.edge).collect();
    (!out.is_empty() && edges.len() == out.len()).then_some(out)
}

/// Close what the rebuilt faces leave open where the gap lies between neighbours on one plane
/// (a V notch through a wall, a V groove across a top). Only the closing edges the deletion made
/// count (`opened`, each with the deleted face it stands in for); a sheet's own free boundary
/// stays as it is. Those used by one face only make loops; a loop on a neighbour's plane is that
/// plane extended across the gap, a new face on it merged with the faces of that plane it
/// borders. A loop on no neighbour's plane cannot close (one face of a box: its sides are
/// parallel) and is refused, naming the deleted face (`fallback` when none is known).
fn fill_on_planes(
    asm: &mut Assembly,
    planes: &HashMap<usize, (Vec3, f64)>,
    tol: f64,
    history: &mut Vec<(usize, FaceProv)>,
    opened: &HashMap<u32, usize>,
    fallback: usize,
) -> Result<()> {
    let mut uses: HashMap<u32, Vec<(usize, AUse)>> = HashMap::new();
    for (fi, f) in asm.faces.iter().enumerate() {
        for u in f.iter().flat_map(|f| &f.loops).flatten() {
            if opened.contains_key(&u.edge) {
                uses.entry(u.edge).or_default().push((fi, u.clone()));
            }
        }
    }
    let cannot = |e: u32| {
        let f = opened.get(&e).copied().unwrap_or(fallback);
        fail(format!("the gap left by face {f} cannot close: no neighbouring plane extends across it"))
    };
    // The other side of each edge used once, by where it starts, with the face that uses it.
    let mut open: Vec<u32> = uses.iter().filter(|(_, us)| us.len() == 1).map(|(e, _)| *e).collect();
    open.sort_unstable();
    let mut next: HashMap<u32, (usize, AUse)> = HashMap::new();
    for e in &open {
        let Some((fi, u)) = uses.get(e).and_then(|us| us.first()).cloned() else { continue };
        let back = AUse { edge: *e, forward: !u.forward, given: None };
        let (a, _) = asm.ends(&back).ok_or_else(|| fail("edge"))?;
        if next.insert(a, (fi, back)).is_some() {
            return Err(cannot(*e));
        }
    }
    // Faces merged away, to the face they became part of.
    let mut alias: HashMap<usize, usize> = HashMap::new();
    let mut done: HashSet<u32> = HashSet::new();
    for e in open {
        if done.contains(&e) {
            continue;
        }
        let Some(first) = next.values().find(|(_, u)| u.edge == e).map(|(_, u)| u.clone()) else { continue };
        let (start, _) = asm.ends(&first).ok_or_else(|| fail("edge"))?;
        // Walk the loop, with the face on the other side of each edge. A chain that does not
        // close (it runs into a sheet's free boundary) is left open.
        let (mut lp, mut beside): (Vec<AUse>, Vec<usize>) = (Vec::new(), Vec::new());
        let mut at = start;
        let closed = loop {
            let Some((fi, u)) = next.get(&at).cloned() else { break false };
            if !done.insert(u.edge) {
                return Err(cannot(e));
            }
            at = asm.ends(&u).ok_or_else(|| fail("edge"))?.1;
            lp.push(u);
            beside.push(surviving(&alias, fi));
            if at == start {
                break true;
            }
        };
        if !closed {
            continue;
        }
        // The neighbour plane the loop lies on: every corner on it, and every curved edge on a
        // face of that plane.
        let on = |pl: (Vec3, f64)| {
            lp.iter().zip(&beside).all(|(u, fi)| {
                let corners_on = asm
                    .ends(u)
                    .is_some_and(|(a, b)| [a, b].iter().all(|v| asm.point(*v).is_some_and(|p| is_point_on_plane(arr(p), arr(pl.0), pl.1, tol))));
                let straight = matches!(asm.edges.get(u.edge as usize).map(|x| &x.curve), Some(Curve::Line { .. }));
                corners_on && (straight || face_on_plane(asm, planes, *fi, pl, tol))
            })
        };
        let Some(owner) = beside.iter().copied().find(|fi| planes.get(fi).is_some_and(|pl| on(*pl))) else {
            return Err(cannot(e));
        };
        let plane = *planes.get(&owner).ok_or_else(|| fail("plane"))?;
        let template = asm.faces.get(owner).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
        // Merge the new face with the faces of that plane it borders, one shared edge at a time;
        // where two outer loops cannot be joined the new face stays a face of its own.
        let mut merged = AFace { loops: vec![lp], domain: None, ..template };
        let mut into: Option<usize> = None;
        let mut origins = Vec::new();
        loop {
            let found = beside.iter().copied().find_map(|g| {
                if Some(g) == into || !face_on_plane(asm, planes, g, plane, tol) {
                    return None;
                }
                let face = asm.faces.get(g).and_then(Option::as_ref)?;
                let (m, o) = (merged.loops.first()?, face.loops.first()?);
                let e = m.iter().map(|u| u.edge).find(|e| o.iter().any(|x| x.edge == *e))?;
                Some((g, splice(m, o, e)?))
            });
            let Some((g, mut joined)) = found else { break };
            let mut face = asm.faces.get_mut(g).and_then(Option::take).ok_or_else(|| fail("face"))?;
            // A face on another surface (or NURBS form) keeps no pcurves: they are about its own
            // parameters, not the merged face's, and are made again on the merged face's surface.
            if face.surface != merged.surface || face.nurbs != merged.nurbs {
                let theirs: HashSet<u32> = face.loops.iter().flatten().map(|u| u.edge).collect();
                for u in joined.iter_mut().chain(face.loops.iter_mut().skip(1).flatten()) {
                    if theirs.contains(&u.edge) {
                        u.given = None;
                    }
                }
            }
            let holes: Vec<Vec<AUse>> = merged.loops.drain(1..).chain(face.loops.into_iter().skip(1)).collect();
            merged.loops = std::iter::once(joined).chain(holes).collect();
            let prov = history.iter().position(|(fi, _)| *fi == g).map(|k| history.remove(k).1);
            match into {
                None => into = Some(g),
                Some(k) => {
                    alias.insert(g, k);
                    asm.move_vertex_loops(g, k);
                }
            }
            origins.extend(prov.into_iter().flat_map(|p| p.origins));
        }
        match into {
            Some(g) => {
                if let Some(slot) = asm.faces.get_mut(g) {
                    *slot = Some(merged);
                }
                history.push((g, FaceProv { origins, change: Change::Modified }));
            }
            None => {
                asm.face(merged);
                history.push((asm.faces.len() - 1, crate::record::from_face(0, owner, Change::Modified)));
            }
        }
    }
    Ok(())
}

/// Remove a groove between two turned faces, with its history over the original body. The
/// kernel decides whether the rims bound a band and records the identity of the surfaces it joins.
fn heal_ring_groove(body: &Body, selected: &BTreeSet<usize>, neighbours: &BTreeSet<usize>) -> Result<Option<Body>> {
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (operand, order) = &*form;
    let picks: Vec<_> = selected.iter().copied().collect();
    let Some((healed, history)) = solidcore_ops::trim::remove_ring_groove(operand, order, &picks).map_err(|e| fail(e.to_string()))? else {
        return Ok(None);
    };
    let (record, _) = healed.to_record().map_err(|e| fail(e.to_string()))?;
    let history = crate::record::from_ops_edit(&record, history, neighbours);
    Ok(Some(Body::from_record(record)?.with_history_counts(history, &crate::record::counts(&[body]))?.unchecked_as_in(&[body])))
}

/// Delete faces (indices in the body's face order, as in its mesh's `tri_face`) and heal the
/// gap by extending the neighbours. The result's history is over `[body]`. The lines the body's
/// faces were split along on purpose stay on the result, so the pieces of another split face
/// stay apart through a further Delete Face (a pattern's next copy), as a shell's do.
pub fn delete_faces(body: &Body, faces: &[usize]) -> Result<Body> {
    let refused = match delete_faces_plain(body, faces) {
        Err(e) if !matches!(e, KernelError::Internal(_)) && !stopped() => e,
        done => return done,
    };
    // Only a refusal asks, so no selection healed above changes.
    match heal_last(body, faces)? {
        Some(healed) => Ok(healed),
        None => apart_or(body, faces, refused),
    }
}

/// [`heal_apart`], or the refusal of the whole pick (`refused`) where that does not take it off. A
/// stop is passed on as the stop, also where the stopped work only looked like no such pick.
fn apart_or(body: &Body, faces: &[usize], refused: KernelError) -> Result<Body> {
    match guard("delete face", || heal_apart(body, faces)) {
        Ok(Some(healed)) => Ok(healed),
        Err(e) if stopped() => Err(e),
        Ok(None) if stopped() => Err(crate::watch::cancelled_error("Delete Face")),
        Ok(None) | Err(_) => Err(refused),
    }
}

/// [`delete_faces`] without [`heal_last`] and [`heal_apart`], which [`delete_faces_grown`] asks
/// only after its larger selections, so none of those that heal changes.
fn delete_faces_plain(body: &Body, faces: &[usize]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "delete_faces");
    let refused = match heal_selection(body, faces) {
        // (the check last: a cone the plain heal ran through the floor is trimmed first)
        Ok(healed) => return Ok(clear_of_the_rest(body, cone_past_floor(body, faces, healed)?)?.inherit_split_lines(&[body])),
        Err(e @ KernelError::Internal(_)) => return Err(e),
        Err(e) if stopped() => return Err(e),
        Err(e) => e,
    };
    // Only a refusal asks the heals below, so no selection healed above changes. A refusal
    // for the cone's overlap, or for one that could not be checked, has had the cone run already.
    let cone_ran = is_cone_unchecked(&refused) || matches!(&refused, KernelError::Invalid(m) if m.ends_with(CONE_OVERLAP));
    if !cone_ran {
        match guard("delete face", || heal_by_cone(body, faces)) {
            Ok(Some(healed)) => return Ok(clear_of_the_rest(body, healed)?.inherit_split_lines(&[body])),
            Err(e) if stopped() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    match guard("delete face", || heal_by_flat_cap(body, faces)) {
        Ok(Some(healed)) => return Ok(clear_of_the_rest(body, healed)?.inherit_split_lines(&[body])),
        Err(e) if stopped() => return Err(e),
        Ok(None) | Err(_) => {}
    }
    if let [d] = faces {
        for heal in [mitre::heal, one_face::heal_strip] {
            match guard("delete face", || heal(body, &*crate::native::shared_brep_record(body)?, *d)) {
                Ok(Some(healed)) => return Ok(healed.inherit_split_lines(&[body])),
                Err(e) if stopped() => return Err(e),
                Err(e) => log::debug!("delete_faces: running the faces beside the pick on failed: {e}"),
                Ok(None) => {}
            }
        }
    }
    Err(match &refused {
        KernelError::Invalid(m) if m.ends_with(OPEN_GAP) => open_gap_with_faces_to_add(body, faces).unwrap_or(refused),
        _ => refused,
    })
}

/// `faces` in the parts that share no edge, each in the body's face order: the chamfers on the ends
/// of a spline's teeth, with the plain ends of the teeth between them, are one part each.
fn parts_apart(rec: &Brep, faces: &[usize]) -> Vec<Vec<usize>> {
    let mut left: BTreeSet<usize> = faces.iter().copied().collect();
    let mut parts = Vec::new();
    while let Some(first) = left.pop_first() {
        let (mut part, mut next) = (BTreeSet::from([first]), vec![first]);
        while let Some(f) = next.pop() {
            let beside: Vec<usize> = rec.edges.iter().map(faces_of).filter(|fs| fs.contains(&f)).flatten().filter(|g| left.contains(g)).collect();
            for g in beside {
                if left.remove(&g) {
                    part.insert(g);
                    next.push(g);
                }
            }
        }
        parts.push(part.into_iter().collect());
    }
    parts
}

/// Curved faces refused as a whole for a curved neighbour, in parts that share no edge (the
/// chamfers on a spline's teeth, #26563), taken off one part after another as if each were picked
/// alone: the heals for curved neighbours close one gap at a time. `None` where the pick is one
/// part or no such pick, where a round between its parts was left out (the refusal names it), or
/// where a face of a later part is no longer a face of its own once the parts before it are gone;
/// the first part that is refused refuses the pick. The result's history is over `[body]`.
fn heal_apart(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    let rec = crate::native::brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    // asked first: it looks at each picked face once, the parts walk the body's edges for each
    if !round_chain(&rec, &del) {
        return Ok(None);
    }
    let parts = parts_apart(&rec, faces);
    let [first, rest @ ..] = &parts[..] else { return Ok(None) };
    if rest.is_empty() {
        return Ok(None);
    }
    let gap = Gap::new(&rec, &del, body.size().max(1e-9), body);
    let takes = |f: usize| gap.as_ref().is_ok_and(|g| g.takes(f));
    if curved_neighbour(&rec, &del, takes).is_none() || next_in_chain(body, &rec, &del).is_some() {
        return Ok(None);
    }
    let mut healed = delete_faces(body, first)?;
    for part in rest {
        // where the part's faces are now: each made from picked faces of this part alone
        let Some(history) = healed.history().cloned() else { return Ok(None) };
        let of_part = |o: &FaceOrigin| matches!(o, FaceOrigin::Face { operand: 0, face } if part.contains(face));
        let mut now = Vec::new();
        for (f, prov) in history.faces.iter().enumerate() {
            if prov.origins.iter().any(of_part) {
                if !prov.origins.iter().all(of_part) {
                    return Ok(None);
                }
                now.push(f);
            }
        }
        if now.is_empty() {
            return Ok(None);
        }
        let next = delete_faces(&healed, &now)?;
        let through = crate::boolean_record::through(&next, 0, Some(&history));
        if through.is_none() {
            return Ok(None);
        }
        healed = next.with_checked_history(through, &crate::record::counts(&[body])).inherit_split_lines(&[body]);
    }
    Ok(Some(healed))
}

/// Run `run` (a [`delete_faces`] or [`delete_faces_grown`]) knowing, for the body it deletes
/// faces of (of `before.len()` faces), per face the timeline position of the feature that made
/// that face and the body as it was before that feature, where the timeline knows them (`None`
/// otherwise). A round that ends in the corner patch of a round made after it, which no
/// extension of the neighbours closes, is then taken off with that later round undone exactly by
/// the body before it, and the later round put back; only a feature made after the selection's
/// own is ever undone.
pub fn knowing_earlier_bodies<R>(before: Vec<Option<(usize, Body)>>, run: impl FnOnce() -> R) -> R {
    later_round::with_earlier(before, run)
}

pub use solidcraft_kernel_api::op_values::Growth;

/// A Delete Face that may delete more than the pick, over solidcore's body: the interface's.
pub type Grown = solidcraft_kernel_api::op_values::Grown<Body>;

/// `body` without the chamfer strip `faces`, closed by end faces, where `healed` (the plain heal's
/// result) turned a round or conical face beside the strip into a free-form one: no later Delete
/// Face, dimension or sketch finds the round in that. `None` where `healed` keeps them all, or the
/// strip's heal does not.
fn with_its_surfaces_kept(body: &Body, faces: &[usize], healed: &Body) -> Option<Body> {
    let [picked] = faces else { return None };
    let free = |b: &Body, but: Option<usize>| {
        let rec = crate::native::shared_brep_record(b).ok()?;
        Some((0..rec.faces.len()).filter(|f| but != Some(*f) && surf_of(&rec, *f).is_none()).count())
    };
    let before = free(body, Some(*picked))?;
    if free(healed, None)? <= before {
        return None;
    }
    let (strip, added) = guard("delete face", || one_face::heal_with_ends(body, &BTreeSet::from([*picked]))).ok().flatten()?;
    (added.is_empty() && free(&strip, None)? <= before).then(|| strip.inherit_split_lines(&[body]))
}

/// [`delete_faces`], and where it refuses, the pick grown by the first rule whose larger
/// selection heals. The plain pick always runs first and its result is the answer, but for
/// [`with_its_surfaces_kept`] and for the walls of a boss or a pocket picked with its top or floor
/// ([`whole_feature`]), so no other selection that heals on its own changes; if no rule heals, the
/// plain refusal stands. A larger
/// selection heals only by the heals main had: where only the cone run on or the flat cap closes
/// it, it does not count, so a pick never grows into a result those alone make.
/// A cone that the plain heal ran on past a hole's floor is trimmed there as in [`delete_faces`].
/// The pick is taken off part after part ([`heal_apart`]) only where no rule heals either, so a
/// pick that grew before the parts were tried still grows to the same faces.
pub fn delete_faces_grown(body: &Body, faces: &[usize]) -> Result<Grown> {
    let refused = match delete_faces_plain(body, faces) {
        Ok(healed) => {
            if let Some(whole) = whole_feature_or_none(body, faces)? {
                return Ok(whole);
            }
            let body = with_its_surfaces_kept(body, faces, &healed).unwrap_or(healed);
            return Ok(Grown { body, added: Vec::new(), growth: None });
        }
        Err(e) if ends_in_the_gap(&e) => return whole_feature_or_none(body, faces)?.ok_or(e),
        Err(e) => e,
    };
    let Ok(rec) = crate::native::shared_brep_record(body) else { return Err(refused) };
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if del.iter().any(|f| *f >= rec.faces.len()) {
        return Err(refused);
    }
    // Each rule gives the larger selections to try, in order; the first that heals wins.
    let continued = || vec![other_pieces(body, &rec, &del)];
    let enclosed = || vec![enclosed_faces(&rec, &del)];
    let emptied = || emptied_rounds(body, &rec, &del, Gaps::Apart);
    // (flat faces alone: rounds that leave several gaps are no pick of what lies between them)
    let between = || {
        if all_flat(&rec, &del) { guard("delete face", || wider(body, &rec, &del, false)).ok().flatten().into_iter().collect() } else { Vec::new() }
    };
    let stranded = || if refused.to_string().contains(OPEN_GAP) { vec![stranded_faces(&rec, &del)] } else { Vec::new() };
    let lump = || fallen_lump(body, &rec, &del).into_iter().collect();
    // The faces an open-gap refusal names are tried before the corner solve's guess: the
    // refusal has already healed with them.
    let rules: [(Growth, &dyn Fn() -> Vec<Vec<usize>>); 6] = [
        (Growth::Continued, &continued),
        (Growth::Enclosed, &enclosed),
        (Growth::Stranded, &stranded),
        (Growth::Emptied, &emptied),
        (Growth::Lump, &between),
        (Growth::Lump, &lump),
    ];
    for (growth, sets) in rules {
        for added in sets() {
            if added.is_empty() {
                continue;
            }
            if let Ok(healed) = heal_with_more(body, &del, &added) {
                return Ok(Grown { body: healed, added, growth: Some(growth) });
            }
        }
    }
    // Then the last ways, and part after part, in the order [`delete_faces`] asks them, so both give
    // the same body: the strips below would close the chamfers of separate teeth (#26563) as well,
    // but not to the same one.
    if let Some(body) = heal_last(body, faces)? {
        return Ok(Grown { body, added: Vec::new(), growth: None });
    }
    match apart_or(body, faces, refused.clone()) {
        Ok(body) => return Ok(Grown { body, added: Vec::new(), growth: None }),
        Err(e) if stopped() => return Err(e),
        Err(_) => {}
    }
    // Last as strips of a chamfer, and only those picked: at sharp corners the strips that stay run
    // on to the walls, and one that bends or turns away from the gap is closed by a small end face.
    let as_run = || Ok(chamfer_run::heal(body, &rec, &del)?.map(|healed| (healed, Vec::new())));
    let with_ends = || one_face::heal_with_ends(body, &del);
    let ways: [&dyn Fn() -> Result<Option<(Body, Vec<usize>)>>; 2] = [&as_run, &with_ends];
    for way in ways {
        match guard("delete face", way) {
            Ok(Some((healed, added))) => {
                let growth = (!added.is_empty()).then_some(Growth::Stranded);
                return Ok(Grown { body: healed.inherit_split_lines(&[body]), added, growth });
            }
            Err(e) if stopped() => return Err(e),
            Err(e) => log::debug!("delete_faces: taking the pick off as strips of a chamfer failed: {e}"),
            Ok(None) => {}
        }
    }
    Err(refused)
}

/// `body` without the faces `del` and the ones a rule of [`delete_faces_grown`] adds to them.
fn heal_with_more(body: &Body, del: &BTreeSet<usize>, added: &[usize]) -> Result<Body> {
    let with: Vec<usize> = del.iter().chain(added).copied().collect();
    let healed = cone_past_floor(body, &with, heal_selection_with(body, &with, false)?)?;
    Ok(clear_of_the_rest(body, healed)?.inherit_split_lines(&[body]))
}

/// Whether the faces `del` are all flat.
fn all_flat(rec: &Brep, del: &BTreeSet<usize>) -> bool {
    del.iter().all(|&f| flat(rec, f).is_some())
}

/// The pick `faces` with the faces between its parts, where it is the walls of a boss or a pocket
/// and its top or floor, and the chamfers between those stay ([`Parts::between`]). Each part closes
/// on its own there ([`beside_gaps`]), and the chamfers ran on to each other over the boss and down
/// to the plate under it: a roof where the boss was. `None` for any other pick, or where no larger
/// one heals ([`wider`]).
fn whole_feature(body: &Body, faces: &[usize]) -> Result<Option<Grown>> {
    let rec = crate::native::shared_brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if del.len() < 2 || !all_flat(&rec, &del) {
        return Ok(None);
    }
    let Some(added) = wider(body, &rec, &del, true)? else { return Ok(None) };
    Ok(Some(Grown { body: heal_with_more(body, &del, &added)?, added, growth: Some(Growth::Lump) }))
}

/// The faces to take along with the flat pick `del`, each boss or pocket of it ([`features`]) grown
/// by itself and by its own faces alone, to the first of its [`Parts::rounds`] that heals. Chamfers
/// may always go along; a wall, a top or a floor that wasn't picked only where the whole pick is on
/// one boss or pocket ([`Parts::on_feature`]), for of two, one would go whole and the other not. With
/// `ringed` only those grow that faces lie between ([`Parts::between`]), else each that doesn't
/// heal as picked. `None` where none grows, or one that should can't.
fn wider(body: &Body, rec: &Brep, del: &BTreeSet<usize>, ringed: bool) -> Result<Option<Vec<usize>>> {
    let features = features(rec, del);
    let mut all = BTreeSet::new();
    for feature in &features {
        let parts = Parts::of(body, rec, feature)?;
        let between: BTreeSet<usize> = parts.between(feature).into_keys().collect();
        if between.is_empty() && (ringed || (features.len() > 1 && heal_kept(body, rec, feature, &[])?.is_some())) {
            continue;
        }
        let mut grown = None;
        for added in parts.rounds(body) {
            let chamfers = || added.iter().all(|&f| parts.chamfer(f));
            let may = (!ringed || added.iter().any(|f| between.contains(f))) && (chamfers() || (features.len() == 1 && parts.on_feature(&added)));
            if may && heal_kept(body, rec, feature, &added)?.is_some() {
                grown = Some(added);
                break;
            }
        }
        match grown {
            Some(added) => all.extend(added),
            // (walls alone: what stays between them may run on)
            None if ringed && parts.ring(feature).is_empty() => {}
            None => return Ok(None),
        }
    }
    let all: Vec<usize> = all.difference(del).copied().collect();
    let heals = !all.is_empty() && (features.len() == 1 || heal_kept(body, rec, del, &all)?.is_some());
    Ok(heals.then_some(all))
}

/// [`heal_with_more`], where no other face goes: each flat one that stays beside the gap must still
/// have a face on its plane in the result. A plate that rose to its boss's top has none, and is nothing
/// the boss takes along. `None` there and where it doesn't heal; a stop is passed on.
fn heal_kept(body: &Body, rec: &Brep, del: &BTreeSet<usize>, added: &[usize]) -> Result<Option<Body>> {
    let healed = match guard("delete face", || heal_with_more(body, del, added)) {
        Ok(healed) => healed,
        Err(e) if stopped() => return Err(e),
        Err(e) => {
            log::debug!("delete_faces: taking the faces between the picked ones along failed: {e}");
            return Ok(None);
        }
    };
    let after = crate::native::shared_brep_record(&healed)?;
    let planes: Vec<(Vec3, f64)> = (0..after.faces.len()).filter_map(|g| flat(&after, g)).collect();
    let set: BTreeSet<usize> = del.iter().chain(added).copied().collect();
    let tol = body.size().max(1e-9) * 1e-6;
    let stays = |f: usize| {
        let points = || crate::offset::face_edges(rec, f).into_iter().filter_map(|e| rec.edges.get(e as usize)).flat_map(|e| e.vertices);
        let point = |v: u32| rec.vertices.get(v as usize).map(|v| Vec3::from(v.point));
        flat(rec, f).is_none() || planes.iter().any(|&plane| points().filter_map(point).all(|p| on_plane(p, plane, tol)))
    };
    Ok(neighbours_of(rec, &set).is_some_and(|beside| beside.into_iter().all(stays)).then_some(healed))
}

/// The plane of face `f`, where it is flat.
fn flat(rec: &Brep, f: usize) -> Option<(Vec3, f64)> {
    match surf_of(rec, f) {
        Some(Surf::Plane { n, d }) => Some((n, d)),
        _ => None,
    }
}

/// The flat pick `del` by boss and pocket: faces that touch, or have an edge on the same loop of a
/// face that stays (a chamfer between them), are of one. Two on a plate have a loop of it each.
fn features(rec: &Brep, del: &BTreeSet<usize>) -> Vec<BTreeSet<usize>> {
    let mut of = gaps_of(rec.faces.len(), &faces_at(rec), del);
    let mut first: HashMap<(u32, u32), usize> = HashMap::new();
    for edge in &rec.edges {
        let Some(gone) = faces_of(edge).into_iter().find(|f| del.contains(f)) else { continue };
        for u in edge.uses.iter().filter(|u| !del.contains(&(u.face as usize))) {
            let other = *first.entry((u.face, u.r#loop)).or_insert(gone);
            let (a, b) = (crate::heal::find(&mut of, gone), crate::heal::find(&mut of, other));
            if let Some(root) = of.get_mut(a) {
                *root = b;
            }
        }
    }
    let mut features: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for &f in del {
        features.entry(crate::heal::find(&mut of, f)).or_default().insert(f);
    }
    features.into_values().collect()
}

/// The faces at each vertex.
fn faces_at(rec: &Brep) -> HashMap<u32, Vec<usize>> {
    let mut at: HashMap<u32, Vec<usize>> = HashMap::new();
    for e in &rec.edges {
        for v in e.vertices {
            at.entry(v).or_default().extend(faces_of(e));
        }
    }
    at
}

/// [`whole_feature`], `None` where looking for it fails; a stop is passed on.
fn whole_feature_or_none(body: &Body, faces: &[usize]) -> Result<Option<Grown>> {
    match guard("delete face", || whole_feature(body, faces)) {
        Err(e) if !stopped() => {
            log::debug!("delete_faces: looking for what lies between the picked faces failed: {e}");
            Ok(None)
        }
        outcome => outcome,
    }
}

/// A pick of flat faces as the parts of a boss or a pocket.
struct Parts<'a> {
    body: &'a Body,
    rec: &'a Brep,
    del: &'a BTreeSet<usize>,
    sides: crate::blend::Faces,
    /// The picked faces that are walls: one turns one way at an edge on a face that stays and the
    /// other way at another (out at a boss's top, in at its foot). A chamfer, a top and a floor turn
    /// the same way at all of them.
    walls: BTreeSet<usize>,
    /// The faces at each vertex.
    at: HashMap<u32, Vec<usize>>,
}

impl<'a> Parts<'a> {
    fn of(body: &'a Body, rec: &'a Brep, del: &'a BTreeSet<usize>) -> Result<Parts<'a>> {
        let mut parts = Parts { body, rec, del, sides: crate::blend::Faces::of(body)?, walls: BTreeSet::new(), at: faces_at(rec) };
        let mut turns: BTreeMap<usize, BTreeSet<bool>> = BTreeMap::new();
        for (e, _, gone) in parts.rim(del) {
            turns.entry(gone).or_default().extend(parts.turn(e));
        }
        parts.walls = turns.into_iter().filter(|(_, ways)| ways.len() == 2).map(|(f, _)| f).collect();
        Ok(parts)
    }

    /// Whether the faces at edge `e` turn outwards there.
    fn turn(&self, e: usize) -> Option<bool> {
        crate::blend::convex_at(&self.sides, e, self.rec.edges.get(e)?.vertices[0])
    }

    /// The edges between a face that stays without `set` and one of it: the edge and the two.
    fn rim<'b>(&'b self, set: &'b BTreeSet<usize>) -> impl Iterator<Item = (usize, usize, usize)> + 'b {
        self.rec.edges.iter().enumerate().filter_map(|(e, edge)| match faces_of(edge)[..] {
            [a, b] if set.contains(&b) && !set.contains(&a) => Some((e, a, b)),
            [a, b] if set.contains(&a) && !set.contains(&b) => Some((e, b, a)),
            _ => None,
        })
    }

    /// The faces that stay without `set` and have an edge on two of the gaps it leaves, one of them
    /// on a wall; each with whether one of its edges is on a face of `set` that is no wall, in a gap
    /// without that wall: it lies between the walls and the top or floor.
    fn between(&self, set: &BTreeSet<usize>) -> BTreeMap<usize, bool> {
        let gaps = gaps_of(self.rec.faces.len(), &self.at, set);
        // Per face that stays, the gaps its edges are on: those on a wall, and the others.
        let mut beside: BTreeMap<usize, [BTreeSet<usize>; 2]> = BTreeMap::new();
        for (_, stays, gone) in self.rim(set) {
            let [on_wall, on_other] = beside.entry(stays).or_default();
            if let Some(&gap) = gaps.get(gone) {
                if self.walls.contains(&gone) {
                    on_wall.insert(gap)
                } else {
                    on_other.insert(gap)
                };
            }
        }
        beside
            .into_iter()
            .filter(|(_, [wall, other])| !wall.is_empty() && wall.union(other).count() > 1)
            .map(|(f, [wall, other])| (f, other.difference(&wall).next().is_some()))
            .collect()
    }

    /// The faces of [`Parts::between`] that lie between the walls and the top or floor.
    fn ring(&self, set: &BTreeSet<usize>) -> BTreeSet<usize> {
        self.between(set).into_iter().filter(|&(_, ring)| ring).map(|(f, _)| f).collect()
    }

    /// The larger picks to try, each as the faces it adds: round by round the faces the corners of
    /// all gaps taken together leave nothing of ([`Gaps::Together`]), or else the whole ring of
    /// faces between the walls and the top or floor; with such a ring, the chamfers at the walls'
    /// other end as well ([`Parts::feet`]). A round that leaves a ring is none to try, for its faces
    /// would run on to each other as they do without it.
    fn rounds(&self, body: &Body) -> Vec<Vec<usize>> {
        let ring = self.ring(self.del);
        // Which way the walls turn at that ring.
        let top = self.rim(self.del).find(|(_, stays, gone)| ring.contains(stays) && self.walls.contains(gone)).and_then(|(e, ..)| self.turn(e));
        let mut set = self.del.clone();
        let mut rounds = Vec::new();
        for _ in 0..4 {
            let mut more: BTreeSet<usize> =
                emptied_rounds(body, self.rec, &set, Gaps::Together).into_iter().next().unwrap_or_default().into_iter().collect();
            if more.is_empty() {
                more = self.ring(&set);
                // (only where nothing else lies beside that top or floor)
                let ends = |f: &usize| self.del.contains(f) && !self.walls.contains(f);
                if self.rim(&set).any(|(_, stays, gone)| ends(&gone) && !more.contains(&stays)) {
                    break;
                }
            }
            if more.is_empty() || more.iter().any(|&f| self.is_base(&set, f)) {
                break;
            }
            set.extend(more);
            if self.ring(&set).is_empty() {
                set.extend(top.map_or_else(BTreeSet::new, |top| self.feet(&set, top)));
                if set.len() >= self.rec.faces.len() {
                    break;
                }
                rounds.push(set.difference(self.del).copied().collect());
            }
        }
        rounds
    }

    /// Whether face `f` is one that `set` stands on or is cut into: it has an inner loop beside it.
    fn is_base(&self, set: &BTreeSet<usize>, f: usize) -> bool {
        self.rim(set)
            .any(|(e, stays, _)| stays == f && self.rec.edges.get(e).is_some_and(|x| x.uses.iter().any(|u| u.face as usize == f && u.r#loop > 0)))
    }

    /// The chamfers beside `set` at the end of the walls away from the ring, where they turn the
    /// other way than `top`: a boss's foot or a pocket's rim. Left alone, they would run on to each
    /// other over the boss.
    fn feet(&self, set: &BTreeSet<usize>, top: bool) -> BTreeSet<usize> {
        self.rim(set).filter(|&(e, f, _)| self.turn(e) == Some(!top) && self.strip_from(e, f)).map(|(_, f, _)| f).collect()
    }

    /// Whether face `f` is a chamfer: a strip smaller than the faces it lies between. The floor
    /// between two chamfers of a slot is a strip too, and larger than they are.
    fn chamfer(&self, f: usize) -> bool {
        let area = |f: usize| self.body.face_area(f).ok().flatten();
        let larger = |e: usize| self.over(e, f).is_some_and(|g| area(g).zip(area(f)).is_some_and(|(g, f)| g > f));
        self.edges(f).any(|e| larger(e) && self.strips(e, f).any(larger))
    }

    /// Whether face `f` is a strip from its edge `e` to one across it: it leans against the faces
    /// at both and turns the same way at both.
    fn strip_from(&self, e: usize, f: usize) -> bool {
        self.strips(e, f).next().is_some()
    }

    /// The edges [`Parts::strip_from`] finds across `f` from `e`.
    fn strips(&self, e: usize, f: usize) -> impl Iterator<Item = usize> + '_ {
        let leans = move |e: usize| match (flat(self.rec, f), self.over(e, f).and_then(|g| flat(self.rec, g))) {
            (Some((n, _)), Some((m, _))) => !cad_geom::vector::square_or_parallel_to_any(arr(n), &[arr(m)], 1e-6),
            _ => false,
        };
        let way = self.turn(e);
        let from = way.is_some() && leans(e);
        self.across(e, f).filter(move |&x| from && self.turn(x) == way && leans(x))
    }

    /// The edges of face `f`.
    fn edges(&self, f: usize) -> impl Iterator<Item = usize> + use<> {
        crate::offset::face_edges(self.rec, f).into_iter().map(|e| e as usize)
    }

    /// The face at the other side of edge `e` of face `f`.
    fn over(&self, e: usize, f: usize) -> Option<usize> {
        faces_of(self.rec.edges.get(e)?).into_iter().find(|&g| g != f)
    }

    /// The edges of face `f` on the loop of its edge `e`, without a corner in common with it.
    fn across(&self, e: usize, f: usize) -> impl Iterator<Item = usize> + '_ {
        let edge = |e: usize| self.rec.edges.get(e);
        let on_loop = move |e: usize| edge(e).and_then(|x| x.uses.iter().find(|u| u.face as usize == f)).map(|u| u.r#loop);
        let apart = move |x: usize| edge(e).zip(edge(x)).is_some_and(|(a, b)| a.vertices.iter().all(|v| !b.vertices.contains(v)));
        self.edges(f).filter(move |&x| apart(x) && on_loop(x) == on_loop(e))
    }

    /// Whether a wall stands at edge `e` of face `f`, there or across a chamfer: it turns the other
    /// way at its far end.
    fn wall_at(&self, e: usize, f: usize) -> bool {
        let other_way = |e: usize, g: usize| self.turn(e).is_some_and(|way| self.across(e, g).any(|x| self.turn(x) == Some(!way)));
        self.over(e, f).is_some_and(|g| other_way(e, g) || self.strips(e, g).any(|x| self.over(x, g).is_some_and(|wall| other_way(x, wall))))
    }

    /// Whether the pick and the faces `added` are all on one boss or pocket, none on the block it is
    /// of: a wall of it turns both ways, and its top or floor has only walls and chamfers beside it,
    /// or a wall at two edges across from each other (a rib's top, a slot's floor). The block's own
    /// side has its underside there, which turns out all round.
    fn on_feature(&self, added: &[usize]) -> bool {
        let set: BTreeSet<usize> = self.del.iter().chain(added).copied().collect();
        let side = |f: usize| {
            let ways: BTreeSet<bool> = self.edges(f).filter_map(|e| self.turn(e)).collect();
            ways.len() == 2 || self.edges(f).any(|e| self.strip_from(e, f))
        };
        let beside = |f: usize| self.rim(&set).filter(move |&(_, _, gone)| gone == f).map(|(_, stays, _)| stays);
        let between =
            |f: usize| self.edges(f).any(|e| self.wall_at(e, f) && self.across(e, f).any(|x| self.turn(x) == self.turn(e) && self.wall_at(x, f)));
        set.iter().all(|&f| side(f) || beside(f).all(side) || between(f))
    }
}

/// The ways a refused selection may still heal, asked after every other,
/// [`delete_faces_grown`]'s larger selections included, so none that heals without them changes:
/// the outline of a flat face made anew ([`heal_rebounding`]), the openings closed on the faces
/// they lie in ([`heal_openings`]), a chamfer all the way round
/// ([`heal_ring_of_chamfers`]) and a step between two parallel tops levelled
/// ([`heal_level_step`]). `None` where none heals; a stop is passed on, and so is
/// the refusal of a pick whose gap would close over a hole ([`clear_of_the_rest`], #39189), which the
/// later ways check too.
fn heal_last(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    let ways: [fn(&Body, &[usize]) -> Result<Option<Body>>; 4] = [heal_rebounding, heal_openings, heal_ring_of_chamfers, heal_level_step];
    if stopped() {
        // the refusal is the stop
        return Ok(None);
    }
    for way in ways {
        match guard("delete face", || way(body, faces)) {
            Ok(None) => {}
            Ok(Some(healed)) => return Ok(Some(healed.inherit_split_lines(&[body]))),
            Err(e) if stopped() || ends_in_the_gap(&e) => return Err(e),
            Err(e) => log::debug!("delete_faces: a last way to heal failed: {e}"),
        }
    }
    Ok(None)
}

/// The faces of `rec` beside the faces `del`, none of `del`; `None` where `del` is no selection
/// of some, but not all, of its faces.
fn neighbours_of(rec: &Brep, del: &BTreeSet<usize>) -> Option<BTreeSet<usize>> {
    if del.is_empty() || del.len() >= rec.faces.len() || del.iter().any(|&f| f >= rec.faces.len()) {
        return None;
    }
    let beside = rec.edges.iter().map(faces_of).filter(|fs| fs.iter().any(|f| del.contains(f)));
    Some(beside.flatten().filter(|f| !del.contains(f)).collect())
}

/// The heal of a hole, or of a boss, whose openings lie each across faces that touch or meet in a
/// straight line there (#41749: half in a wall, half in the round beside it). Extending the
/// neighbours does not find the line where a round touches a wall, so each of them runs on across
/// its part of the opening alone, and the line goes on between them
/// ([`solidcore_ops::trim::remove_closing_openings`]).
fn heal_openings(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    let rec = crate::native::shared_brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let Some(neighbours) = neighbours_of(&rec, &del) else { return Ok(None) };
    heal_from_extensions(body, &del, &neighbours, Closing::Openings)?.map(|healed| clear_of_the_rest(body, healed)).transpose()
}

/// A chamfer all the way round a shoulder, a boss or a hole, beside a cylindrical wall (#41754).
/// Fillet removal takes only a chamfer of one face, and only one narrower than the faces beside
/// it. A chamfer is as wide as it was made, so here the kinds of the faces tell it from a wall:
/// each picked face is a cone or a flat face that reaches from one loop round the pick to the
/// other, and the faces along the loops are flat or cylinders, one at least a cylinder. A drafted
/// wall under a chamfer has a cone beside it and stays refused. The faces along the two loops
/// extend, each on its own surface, until they meet.
fn heal_ring_of_chamfers(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    let rec = crate::native::shared_brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let Some(neighbours) = neighbours_of(&rec, &del) else { return Ok(None) };
    let is_bevel = |&f: &usize| matches!(surf_of(&rec, f), Some(Surf::Plane { .. } | Surf::Cone { .. }));
    let is_cylinder = |&f: &usize| matches!(surf_of(&rec, f), Some(Surf::Cylinder { .. }));
    let is_flat = |&f: &usize| matches!(surf_of(&rec, f), Some(Surf::Plane { .. }));
    if !del.iter().all(is_bevel) || !neighbours.iter().any(is_cylinder) || !neighbours.iter().all(|f| is_flat(f) || is_cylinder(f)) {
        return Ok(None);
    }
    let sides: Vec<Vec<usize>> = rec.edges.iter().map(faces_of).collect();
    let around: Vec<usize> = (0..sides.len())
        .filter(|&e| sides.get(e).is_some_and(|fs| fs.iter().any(|f| del.contains(f)) && fs.iter().any(|f| !del.contains(f))))
        .collect();
    let loops = loops_of(&rec, &around);
    let reaches = |f: usize, side: &BTreeSet<u32>| {
        around.iter().any(|&e| {
            sides.get(e).is_some_and(|fs| fs.contains(&f)) && rec.edges.get(e).is_some_and(|edge| edge.vertices.iter().any(|v| side.contains(v)))
        })
    };
    if loops.len() != 2 || !del.iter().all(|&f| loops.iter().all(|side| reaches(f, side))) {
        return Ok(None);
    }
    match heal_extending(body, &rec, &del, Closing::Ring)? {
        Some(healed) => without_slits(body, clear_of_the_rest(body, healed)?),
        None => Ok(None),
    }
}

/// The riser of a step between two parallel flat tops, picked alone (#44293). Neither top can
/// run on across the gap, as both are beside it at different heights, so no loop of the gap lies
/// on a neighbour's plane. The lower top moves out to the higher one's plane, which levels the
/// step as the planar healer does where the riser is picked with other faces. `None` where the
/// selection is not such a riser, or the move does not take off exactly the picked faces.
fn heal_level_step(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    let rec = crate::native::shared_brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let Some(neighbours) = neighbours_of(&rec, &del) else { return Ok(None) };
    let plane = |f: usize| match surf_of(&rec, f) {
        Some(Surf::Plane { n, d }) => Some((n, d)),
        _ => None,
    };
    let tol = body.size().max(1e-9) * 1e-7;
    let array = |v: Vec3| [v.x, v.y, v.z];
    let Some(risers) = del.iter().map(|&f| plane(f).map(|(n, d)| (array(n), d))).collect::<Option<Vec<_>>>() else { return Ok(None) };
    let beside: Vec<_> = neighbours.iter().filter_map(|&f| plane(f).map(|(m, e)| (f, array(m), e))).collect();
    let corners: Vec<[f64; 3]> = del
        .iter()
        .flat_map(|&f| crate::offset::face_edges(&rec, f))
        .filter_map(|e| rec.edges.get(e as usize))
        .flat_map(|e| e.vertices)
        .filter_map(|v| rec.vertices.get(v as usize))
        .map(|v| v.point)
        .collect();
    let Some((low, rise)) = solidcore_ops::level_step::level_step(&risers, &beside, &corners, tol) else { return Ok(None) };
    // A face across one of the lower top's edges on its plane is more of that top, as Split Face
    // leaves it: raising only this piece would stand a new step along the line.
    let at = |f: usize| plane(f).map(|(m, e)| (array(m), e));
    let Some(across) = neighbours_of(&rec, &BTreeSet::from([low])) else { return Ok(None) };
    let across: Vec<_> = across.into_iter().filter_map(at).collect();
    if at(low).is_none_or(|top| solidcore_ops::level_step::any_level(top, &across, tol)) {
        return Ok(None);
    }
    let Some(healed) = crate::offset_faces_numbered(body, &[low], rise)? else { return Ok(None) };
    let Some(history) = healed.history() else { return Ok(None) };
    let kept: BTreeSet<usize> = history
        .faces
        .iter()
        .flat_map(|f| &f.origins)
        .filter_map(|o| match *o {
            FaceOrigin::Face { operand: 0, face } => Some(face),
            _ => None,
        })
        .collect();
    if !(0..rec.faces.len()).all(|f| del.contains(&f) != kept.contains(&f)) {
        return Ok(None);
    }
    clear_of_the_rest(body, healed).map(Some)
}

/// The heal of a selection that takes every edge round a flat face it keeps (the six cones of a
/// hex head's chamfer hold the whole rim of its round top, #37558). The corner solve has no
/// place for that face's old corners (a point where the rim touches a side is as near one sharp
/// corner as the next), so its outline is made anew instead: the edges that close the other
/// neighbours across the gap, where they lie on its plane ([`rebound_loop`]). `None` where the
/// selection is not that shape, a neighbour is curved, or the heal or its check refuses; a stop
/// is passed on.
fn heal_rebounding(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    body.require_brep("Delete Face")?;
    let rec = crate::native::brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if neighbours_of(&rec, &del).is_none() {
        return Ok(None);
    }
    let size = body.size().max(1e-9);
    let gap = Gap::new(&rec, &del, size, body)?;
    let rebound = gap.outlines_taken(&del);
    if rebound.is_empty() || !gap.neighbours.iter().all(|f| gap.planes.contains_key(f)) {
        return Ok(None);
    }
    heal(gap, &rec, &del, &rebound, size, body)?.map(Some)
}

/// The outer loop of the flat face on `plane` (outward normal and offset), made of the heal's
/// closing edges (`closing`) that lie on it and that one rebuilt face alone uses, each run the
/// other way. `None` unless they are straight and make one loop that runs anticlockwise about
/// the normal, as an outer loop does.
fn rebound_loop(asm: &Assembly, rebuilt: &[(usize, AFace)], closing: &HashMap<u32, usize>, plane: (Vec3, f64), tol: f64) -> Option<Vec<AUse>> {
    let mut uses: BTreeMap<u32, Vec<&AUse>> = BTreeMap::new();
    for u in rebuilt.iter().flat_map(|(_, f)| f.loops.iter().flatten()) {
        if closing.contains_key(&u.edge) {
            uses.entry(u.edge).or_default().push(u);
        }
    }
    // By start vertex.
    let mut next: BTreeMap<u32, (u32, AUse)> = BTreeMap::new();
    for (e, us) in &uses {
        let [u] = us[..] else { continue };
        let back = AUse { edge: *e, forward: !u.forward, given: None };
        let (a, b) = asm.ends(&back)?;
        if ![a, b].iter().all(|v| asm.point(*v).is_some_and(|p| on_plane(p, plane, tol))) {
            continue;
        }
        if !matches!(asm.edges.get(*e as usize).map(|x| &x.curve), Some(Curve::Line { .. })) || next.insert(a, (b, back)).is_some() {
            return None;
        }
    }
    let start = *next.keys().next()?;
    let (mut at, mut outline, mut corners) = (start, Vec::new(), Vec::new());
    loop {
        let (to, u) = next.remove(&at)?;
        corners.push(asm.point(at)?);
        outline.push(u);
        at = to;
        if at == start {
            break;
        }
    }
    let (_, about) = cad_geom::loop_flatten::newell_plane(&corners)?;
    (next.is_empty() && cad_geom::vector::dot(about.into(), plane.0.into()) > 0.0).then_some(outline)
}

/// The faces [`Growth::Emptied`] adds, round by round (at most 3): each round the neighbours
/// the corner solve of the selection so far, its gaps taken as `gaps`, leaves with fewer than
/// three corners.
fn emptied_rounds(body: &Body, rec: &Brep, del: &BTreeSet<usize>, gaps: Gaps) -> Vec<Vec<usize>> {
    let size = body.size().max(1e-9);
    let mut set = del.clone();
    let mut rounds = Vec::new();
    for _ in 0..3 {
        let Ok(gap) = guard("delete face", || Gap::solve(rec, &set, size, body, Corners::Nearest, gaps)) else { break };
        let more = gap.emptied(size);
        if more.is_empty() || set.len() + more.len() >= rec.faces.len() {
            break;
        }
        set.extend(more);
        rounds.push(set.difference(del).copied().collect());
    }
    rounds
}

/// The faces [`Growth::Continued`] adds, for a pick of curved faces only: those that run on from
/// a picked one, or from one added, on the same surface ([`crate::surface_kind::same_face_record_surface`])
/// with the same side out. A line the user split a face along ([`Body::split_keep`]) is not crossed.
fn other_pieces(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Vec<usize> {
    if !one_round(rec, del) && !round_chain(rec, del) {
        return Vec::new();
    }
    let tol = (body.size() * 1e-7).max(1e-9) * 100.0;
    let keep = body.split_keep();
    let one_surface = |f: usize, g: usize| {
        let sense = |f| crate::offset::record_face_sense(rec, f);
        matches!((rec.faces.get(f), rec.faces.get(g)), (Some(a), Some(b)) if crate::surface_kind::same_face_record_surface(a, b, tol))
            && sense(f) == sense(g)
    };
    let mut all = del.clone();
    let mut next: Vec<usize> = del.iter().copied().collect();
    while let Some(f) = next.pop() {
        for e in crate::offset::face_edges(rec, f) {
            let beside = rec.edges.get(e as usize).map(faces_of).unwrap_or_default();
            for g in beside {
                let split = || !keep.is_empty() && crate::heal::on_split_line(&crate::heal::edge_points(rec, e), keep);
                if !all.contains(&g) && one_surface(f, g) && !split() {
                    all.insert(g);
                    next.push(g);
                }
            }
        }
    }
    all.difference(del).copied().collect()
}

/// Faces left with no edge on the rest of the body once `del` goes: every edge of theirs is
/// shared with a face of `del`. Only faces with no other neighbour, so it cannot spread.
fn enclosed_faces(rec: &Brep, del: &BTreeSet<usize>) -> Vec<usize> {
    let mut owners: HashMap<u32, Vec<usize>> = HashMap::new();
    for f in 0..rec.faces.len() {
        for e in crate::offset::face_edges(rec, f) {
            owners.entry(e).or_default().push(f);
        }
    }
    (0..rec.faces.len())
        .filter(|f| !del.contains(f))
        .filter(|&f| {
            let edges = crate::offset::face_edges(rec, f);
            !edges.is_empty() && edges.iter().all(|e| owners.get(e).is_some_and(|fs| fs.iter().any(|g| *g != f && del.contains(g))))
        })
        .collect()
}

/// The planar heal's refusal when its rebuilt faces do not close up.
const OPEN_GAP: &str = "the neighbouring faces do not close the gap";

/// The refusal for an open gap, naming the faces to add where the selection leaves faces
/// standing with at most one other face to meet (the last side of a wall whose top, ends and
/// other side are selected, #23699): nothing can close such a face, but with it in the selection
/// the rest heals. A face is named only once the heal with it has been tried and works;
/// [`delete_faces`] never takes away a face that was not picked ([`delete_faces_grown`] takes
/// these). `None` keeps the plain refusal.
fn open_gap_with_faces_to_add(body: &Body, faces: &[usize]) -> Option<KernelError> {
    let rec = crate::native::shared_brep_record(body).ok()?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let stranded = stranded_faces(&rec, &del);
    if stranded.is_empty() {
        return None;
    }
    let with: Vec<usize> = del.iter().chain(&stranded).copied().collect();
    heal_selection(body, &with).ok()?;
    let points =
        stranded.iter().map(|&f| crate::surface_untrim::face_point(body, f).map(crate::text::point_text)).collect::<Result<Vec<_>>>().ok()?;
    let (which, them) = if points.len() == 1 { ("the face at", "it") } else { ("the faces at", "them") };
    Some(fail(format!(
        "{OPEN_GAP}: the selection leaves {which} {} with nothing to close against. Select {them} too, and the rest heals",
        points.join(", ")
    )))
}

/// The rest of the boss or pocket the picks are on, where what is left of it cannot stand: its
/// faces reached from the picks across edges, never across a footprint (an edge of an inner loop
/// of the face across), bounded by whole inner loops of faces outside it (its bases), and no
/// longer closing round with them ([`solidcore_ops::lump::stands`]). It stays well inside the
/// body: at most half its size across, leaving it at least 4 faces. `None` where any of that fails.
fn fallen_lump(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Option<Vec<usize>> {
    use solidcore_ops::lump::Bound;

    let n = rec.faces.len();
    let edge_loops = |f: usize| -> Vec<(usize, Vec<u32>)> {
        rec.faces[f]
            .loops
            .iter()
            .enumerate()
            .filter_map(|(k, l)| match l {
                Loop::Edges { edges } => Some((k, edges.iter().map(|u| u.edge).collect())),
                Loop::Vertex { .. } => None,
            })
            .collect()
    };
    let mut owners: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
    for f in 0..n {
        for (k, edges) in edge_loops(f) {
            for e in edges {
                owners.entry(e).or_default().push((f, k));
            }
        }
    }
    let mut lump: BTreeSet<usize> = del.clone();
    let mut bases: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut todo: Vec<usize> = del.iter().copied().collect();
    while let Some(f) = todo.pop() {
        for e in crate::offset::face_edges(rec, f) {
            for &(g, k) in owners.get(&e).into_iter().flatten() {
                if g == f || lump.contains(&g) {
                    continue;
                }
                if k > 0 {
                    bases.insert((g, k));
                } else if lump.insert(g) {
                    if lump.len() + 4 > n {
                        return None;
                    }
                    todo.push(g);
                }
            }
        }
    }
    let foot_free = bases.iter().all(|(g, k)| {
        !lump.contains(g)
            && edge_loops(*g)
                .iter()
                .filter(|(j, _)| j == k)
                .flat_map(|(_, es)| es)
                .all(|e| owners.get(e).is_some_and(|os| os.iter().any(|(h, _)| lump.contains(h))))
    });
    if bases.is_empty() || !foot_free || lump.len() == del.len() {
        return None;
    }
    // By the edges' curves, not their ends: a circle edge has one vertex.
    let mut span = Aabb3::EMPTY;
    for e in lump.iter().flat_map(|&f| crate::offset::face_edges(rec, f)).filter_map(|e| rec.edges.get(e as usize)) {
        crate::body::curve_hull(e.nurbs.as_deref().unwrap_or(&e.curve), e.interval, &mut span);
    }
    if span.diagonal() > 0.5 * body.size() {
        return None;
    }
    let bound = |f: usize, base: bool| match surf_of(rec, f) {
        Some(Surf::Plane { n, .. }) if base => Bound::Base { n: arr(n) },
        Some(Surf::Plane { n, .. }) => Bound::Plane { n: arr(n) },
        Some(Surf::Cylinder { a, .. }) if !base => Bound::Axis { a: arr(a) },
        _ => Bound::Closed,
    };
    let bounds: Vec<Bound> =
        lump.iter().filter(|f| !del.contains(f)).map(|&f| bound(f, false)).chain(bases.iter().map(|&(g, _)| bound(g, true))).collect();
    if solidcore_ops::lump::stands(&bounds, 1e-6) {
        return None;
    }
    Some(lump.difference(del).copied().collect())
}

/// The faces `del` leaves bordering it with at most one other face to meet.
fn stranded_faces(rec: &Brep, del: &BTreeSet<usize>) -> Vec<usize> {
    let mut edge_faces: HashMap<u32, Vec<usize>> = HashMap::new();
    let face_edges: Vec<Vec<u32>> = (0..rec.faces.len()).map(|f| crate::offset::face_edges(rec, f)).collect();
    for (f, edges) in face_edges.iter().enumerate() {
        for e in edges {
            edge_faces.entry(*e).or_default().push(f);
        }
    }
    face_edges
        .iter()
        .enumerate()
        .filter(|(f, _)| !del.contains(f))
        .filter(|(f, edges)| {
            let across = || edges.iter().filter_map(|e| edge_faces.get(e)).flatten().copied().filter(|g| g != f);
            let met: BTreeSet<usize> = across().filter(|g| !del.contains(g)).collect();
            across().any(|g| del.contains(&g)) && met.len() <= 1
        })
        .map(|(f, _)| f)
        .collect()
}

fn heal_selection(body: &Body, faces: &[usize]) -> Result<Body> {
    heal_selection_with(body, faces, true)
}

/// [`heal_selection`], the cone run on of a flat pick (`cone`) asked first or left out: the plain
/// heals alone are what main had.
fn heal_selection_with(body: &Body, faces: &[usize], cone: bool) -> Result<Body> {
    match heal_selection_joining(body, faces, cone, &crate::body::planar_regularize::merge_edges) {
        // Only a refusal asks for the ring, so no selection healed before changes.
        Err(refused) if !stopped() && !matches!(refused, KernelError::Internal(_)) => match guard("delete face", || heal_ring_of_rounds(body, faces))
        {
            Ok(Some(healed)) => Ok(healed),
            Err(e) if stopped() || matches!(e, KernelError::Internal(_)) => Err(e),
            Ok(None) | Err(_) => Err(refused),
        },
        outcome => outcome,
    }
}

/// [`heal_selection`] without the last try, the ring of rounds: for a selection that has other
/// ways to go before it ([`later_round`]).
fn heal_selection_without_ring(body: &Body, faces: &[usize]) -> Result<Body> {
    heal_selection_joining(body, faces, true, &crate::body::planar_regularize::merge_edges)
}

/// [`heal_ring_of_rounds`], where any refusal or failure but a stop means `None`.
fn ring_of_rounds_off(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    guard("delete face", || heal_ring_of_rounds(body, faces)).or_else(|e| if stopped() { Err(e) } else { Ok(None) })
}

/// The rounds all the way round a pocket's floor or a wall's foot, one of whose neighbours is
/// curved (#38594). They meet in mitres at the walls' corners, so they are no tangent chain, and
/// the planes alone do not close the gap: walls and floor extend, each on its own surface, until
/// they meet. Only where each face of the pick runs smoothly into both sides, the walls and the
/// floor, as a round does: a chamfer or a hole's wall is no round, and its refusal stands. A round
/// may also have an edge that is not smooth, where it runs past a corner onto the next wall.
fn heal_ring_of_rounds(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    let rec = crate::native::brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if del.iter().any(|&f| f >= rec.faces.len()) || !round_chain(&rec, &del) || curved_neighbour(&rec, &del, |_| false).is_none() {
        return Ok(None);
    }
    let around: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            let sides = rec.edges.get(e).map(faces_of).unwrap_or_default();
            sides.iter().any(|f| del.contains(f)) && sides.iter().any(|f| !del.contains(f))
        })
        .collect();
    // (the loops first: whether an edge is smooth can take long)
    let loops = loops_of(&rec, &around);
    if loops.len() != 2 {
        return Ok(None);
    }
    let runs_smoothly = |smooth: &[bool]| {
        del.iter().all(|&f| {
            loops.iter().all(|side| {
                around.iter().zip(smooth).any(|(&e, &smooth)| {
                    smooth && rec.edges.get(e).is_some_and(|edge| faces_of(edge).contains(&f) && edge.vertices.iter().any(|v| side.contains(v)))
                })
            })
        })
    };
    // (solidcraft#41730) The blend's own test first: on a round between two curved faces the
    // proof takes seconds an edge and leaves it undecided. Where that test does not find the
    // rounds, the proof is asked as before.
    if !runs_smoothly(&crate::blend::found_smooth(body, &around)?) && !runs_smoothly(&crate::blend::smooth_joins(body, &around)?) {
        return Ok(None);
    }
    let Some(healed) = heal_extending(body, &rec, &del, Closing::Ring)? else { return Ok(None) };
    let Some(healed) = without_slits(body, healed)? else { return Ok(None) };
    // Between two curved faces the ring can cross a seam of either, and the pieces the faces grew
    // by there stay faces of their own.
    let plane_beside =
        around.iter().filter_map(|&e| rec.edges.get(e)).flat_map(faces_of).any(|f| matches!(surf_of(&rec, f), Some(Surf::Plane { .. })));
    if plane_beside || healed.face_count() <= rec.faces.len() - del.len() {
        return Ok(Some(healed));
    }
    Ok(Some(slit_merged(body, &healed, crate::heal::heal(&healed, body.split_keep()))?.unwrap_or(healed)))
}

/// The groups `edges` of `rec` fall into, edges with a vertex in common in one group: the vertices
/// of each.
fn loops_of(rec: &Brep, edges: &[usize]) -> Vec<BTreeSet<u32>> {
    let mut groups: Vec<BTreeSet<u32>> = Vec::new();
    for edge in edges.iter().filter_map(|&e| rec.edges.get(e)) {
        let mut group: BTreeSet<u32> = edge.vertices.into_iter().collect();
        groups.retain(|other| {
            let apart = other.is_disjoint(&group);
            if !apart {
                group.extend(other);
            }
            apart
        });
        groups.push(group);
    }
    groups
}

/// What the refusal of [`clear_of_the_rest`] says.
const ENDS_IN_THE_GAP: &str = "ends among the faces taken off";

/// Whether `e` is [`clear_of_the_rest`]'s refusal: the pick is refused then, by no other heal and
/// no larger pick closed.
fn ends_in_the_gap(e: &KernelError) -> bool {
    matches!(e, KernelError::Invalid(m) if m.contains(ENDS_IN_THE_GAP))
}

/// `healed`, the gap of a selection of `body` closed, unless a face it moved runs into a face of
/// the body that is not beside the gap: a hole from below that ends inside a deleted boss, which
/// would go on through the plate's new top with no opening there. SMLib's check compares no face
/// with another, so it finds nothing wrong with that body. Faces that ran into each other in
/// `body` already are no reason to refuse.
fn clear_of_the_rest(body: &Body, healed: Body) -> Result<Body> {
    let Some(history) = healed.history() else { return Ok(healed) };
    let was = |f: usize| -> Vec<usize> {
        let origins = history.faces.get(f).map_or(&[][..], |f| f.origins.as_slice());
        origins.iter().filter_map(|o| if let FaceOrigin::Face { operand: 0, face } = o { Some(*face) } else { None }).collect()
    };
    let moved: Vec<usize> = history.faces.iter().enumerate().filter(|(_, f)| f.change != Change::Kept).map(|(i, _)| i).collect();
    let runs_into = |b: &Body, faces: &[usize]| {
        let form = b.ops_body_result("Delete Face's check against the rest of the part", || fail("a mesh has no faces to check"))?;
        let (operand, order) = &*form;
        match solidcraft_smlib::stop::token() {
            Some(token) => solidcore_ops::cancel::within(&token, || operand.faces_run_into(order, faces)),
            None => operand.faces_run_into(order, faces),
        }
        .map_err(|e| KernelError::Failed(format!("Delete Face's check against the rest of the part: {e}")))
    };
    let met = match runs_into(&healed, &moved) {
        Ok(met) if met.is_empty() => return Ok(healed),
        Ok(met) => met,
        Err(e) if stopped() => return Err(e),
        // The heal's own checks have passed: this one failing says nothing against it.
        Err(e) => {
            log::warn!("delete_faces: {e}");
            return Ok(healed);
        }
    };
    let origins: Vec<usize> = met.iter().flat_map(|m| was(m.face)).collect();
    let before = runs_into(body, &origins)?;
    let new = met.iter().find(|m| {
        let (a, b) = (was(m.face), was(m.other));
        !before.iter().any(|p| (a.contains(&p.face) && b.contains(&p.other)) || (a.contains(&p.other) && b.contains(&p.face)))
    });
    let Some(new) = new else { return Ok(healed) };
    let rec = crate::native::brep_record(body)?;
    let name = |f: usize| was(f).first().map_or_else(|| "a new face".to_owned(), |f| format!("face {f} ({})", surface_kind(&rec, *f)));
    Err(fail(format!(
        "{} {ENDS_IN_THE_GAP}, past {}, which would close the gap. Select it too, with the faces it leads to",
        name(new.other),
        name(new.face)
    )))
}

/// The join of a body's faces across some of its record edges, as
/// [`crate::body::planar_regularize::merge_edges`] makes it.
type Join<'a> = &'a dyn Fn(&Body, &[usize]) -> Result<Option<(Body, History)>>;

/// [`heal_selection_with`] with the join [`rejoin_split_pieces`] asks for given (`join`), so a test
/// can refuse it.
fn heal_selection_joining(body: &Body, faces: &[usize], cone: bool, join: Join<'_>) -> Result<Body> {
    body.require_brep("Delete Face")?;
    let rec = crate::native::shared_brep_record(body)?;
    let n = rec.faces.len();
    if faces.is_empty() {
        return Err(fail("no faces given"));
    }
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if let Some(bad) = del.iter().find(|f| **f >= n) {
        return Err(fail(format!("there is no face {bad} (the body has {n})")));
    }
    if del.len() >= n {
        return Err(fail("that would delete every face of the body: to remove the body, select the body itself (not its faces) and delete it"));
    }
    let size = body.size().max(1e-9);
    if let Some(joined) = guard("delete face", || rejoin_split_pieces(body, &rec, &del, size, join))? {
        return Ok(joined);
    }
    // Classified before any healing: a curved neighbour the healer cannot take goes to fillet
    // removal. A record the healer cannot assemble takes none, so its error stands only when
    // every neighbour is planar.
    let gap = guard("delete face", || Gap::new(&rec, &del, size, body));
    // Gap::new fails only where main's healer failed before its first feature heal (no
    // assembly, or no neighbours), so these keep main's order.
    if let Ok(g) = &gap
        && let Some(healed) = guard("delete face", || heal_features(body, &rec, &del, g))?
    {
        return Ok(healed);
    }
    let takes = |f: usize| gap.as_ref().is_ok_and(|g| g.takes(f));
    if let Some((f, by)) = curved_neighbour(&rec, &del, takes) {
        // Worded only where the pick is refused in the end: naming the chain's next round proves
        // which edges are smooth, over a minute where two rounds run into each other.
        let refused = || curved_refusal(body, &rec, &del, by, f);
        // One face with its whole outline on the cylinder beside it: that cylinder runs on over it.
        if let [d] = faces {
            match guard("delete face", || run_over::heal(body, &rec, *d)) {
                Ok(Some(healed)) => return Ok(without_slits(body, healed.clone())?.unwrap_or(healed)),
                Err(e) if stopped() => return Err(e),
                Err(e) => log::debug!("delete_faces: running the cylinder beside the pick on over it failed: {e}"),
                Ok(None) => {}
            }
        }
        if del.iter().any(|&g| matches!(surf_of(&rec, g), Some(Surf::Plane { .. }))) {
            match guard("delete face", || chamfer_run::heal(body, &rec, &del)) {
                Ok(Some(healed)) => return Ok(healed),
                Err(e) if stopped() => return Err(e),
                Err(e) => log::debug!("delete_faces: taking the chamfer run off failed: {e}"),
                Ok(None) => {}
            }
            // Extending the neighbours does not look at the rest of the part: a cone run on
            // through other material (a pin's tip under an overhang) would overlap it. The cone
            // run is asked for that alone: where nothing is in its way the extension is still the
            // answer, since the cone run's union leaves one more edge and corner on the same
            // shape, and a design saved with the extension's would open as changed. Where the
            // way cannot be checked the pick is refused: the extension could be a wrong body.
            // An error or a panic before the shape is known leaves the extension to heal.
            let run = if cone { guard("delete face", || cone_run(body, faces, false)) } else { Ok(ConeRun::Not) };
            let by_cone = match run {
                Ok(ConeRun::Healed(healed)) => Some(*healed),
                Ok(ConeRun::Blocked) => return Err(fail(CONE_OVERLAP)),
                // a failure, not a wrong pick: certified proofs may still make the booleans
                Ok(ConeRun::Unchecked) => return Err(cone_unchecked()),
                Ok(ConeRun::Not) => None,
                Err(e) if stopped() || is_cone_unchecked(&e) => return Err(e),
                Err(e) => {
                    log::debug!("delete_faces: the cone run failed: {e}");
                    None
                }
            };
            return extension_or_cone(guard("delete face", || heal_extending_curved(body, &rec, &del)), by_cone, refused);
        }
        // Rounds fillet removal cannot take (one round in the middle of a tangent chain, its
        // neighbours rounds that must grow along their length): every neighbour extends on its
        // own surface to meet, as for a flat face. So do rounds whose removal the blend
        // cannot rebuild (a corner it cannot drop onto a side edge): extending the neighbours,
        // capping a round that runs on, may still close them; if not, the blend's error stands.
        // Where a round ends in a later round's free-form corner patch, the later round comes
        // off and goes back on round the sharp edge first ([`later_round`]). Where that does not
        // go, the neighbours' extensions are still tried, as for any other round, before the
        // refusal names the later round.
        let patch = later_round::corner_patch(body, &rec, &del);
        let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
        // solidcore's fillet removal, one face or a chain: its own error stands, and where it
        // finds no removable fillet the planar refusal does.
        let failed = match delete_fillet_chain(body, &del) {
            Ok(Some(healed)) => return run_over::without_patches(body, healed),
            Ok(None) => None,
            Err(e) => Some(e),
        };
        let refused = || failed.unwrap_or_else(refused);
        if stopped() {
            return Err(refused());
        }
        // Several rounds apart from each other, each in its own later round's corner: one after
        // the other, as they come off when picked one at a time.
        let one_by_one = |f, by| match guard("delete face", || later_round::heal_round_by_round(body, &rec, &del)) {
            Ok(Some(healed)) => Ok(healed),
            Err(e) if stopped() => Err(e),
            _ => Err(corner_patch_refusal(&rec, by, f)),
        };
        if let Some((f, by)) = patch {
            return match guard("delete face", || later_round::heal_through_later_round(body, &rec, &del, f))? {
                Some(later_round::Through::Healed(healed)) => Ok(*healed),
                // Not the extensions here: they can close over part of the round too (its top
                // under another later round's corner, #38572), or cut a later round off (#40019).
                Some(later_round::Through::PartLeft) => one_by_one(f, by),
                None => match guard("delete face", || heal_extending_curved(body, &rec, &del)) {
                    Ok(Some(healed)) => without_slits(body, healed)?.ok_or_else(|| corner_patch_refusal(&rec, by, f)),
                    Err(e) if stopped() => Err(e),
                    _ => one_by_one(f, by),
                },
            };
        }
        return match guard("delete face", || heal_extending_curved(body, &rec, &del))? {
            Some(healed) => without_slits(body, healed)?.ok_or_else(refused),
            None => Err(refused()),
        };
    }
    let closed = match guard("delete face", || heal(gap?, &rec, &del, &BTreeSet::new(), size, body)) {
        Err(e @ KernelError::Invalid(_)) if round_chain(&rec, &del) => delete_fillet_chain(body, &del).and_then(|healed| healed.ok_or(e)),
        // One round the healer cannot close (an upright round in a pocket's corner whose
        // foot ends on the bottom round, that round's arc on the wall running on round its
        // circle to the sharp corner): fillet removal, its refusal leaving the healer's.
        Err(e @ KernelError::Invalid(_)) if one_round(&rec, &del) => match delete_fillet_chain(body, &del) {
            Ok(Some(healed)) => Ok(healed),
            Err(stop) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Err(stop),
            _ => Err(e),
        },
        outcome => outcome.flatten(),
    };
    match closed {
        Err(e) if !matches!(e, KernelError::Internal(_)) && !stopped() => heal_to_flanks(body, &rec, &del, size)?.ok_or(e),
        closed => closed,
    }
}

/// The planar heal of a pick of rounds alone ([`all_rounds`]) between flat faces, each gap corner
/// where the faces on either side of the rounds meet ([`flanks`]), for a pick the nearest corners
/// do not close. The nearest corner is a wrong one where a pocket or boss is no deeper than twice
/// the round of its floor or top, or no wider than twice its corner rounds (#38568): its walls'
/// feet went to their other end, and the grown pick then took the walls as emptied
/// ([`Growth::Emptied`]). A round removed always leaves the faces beside it larger, so those
/// corners are the pick's own answer. That does not hold for a flat face: a pick with a chamfer, a
/// wall or a floor in it, or one that leaves a curved face beside the gap, is not healed here and
/// goes on as it did (a wall under a chamfer has the outline of a chamfer, and would be taken off
/// as one instead of with its pocket). `None` for those, where no corner goes elsewhere than to
/// the nearest, or where the heal or its check refuses, the check against the rest of the part
/// ([`clear_of_the_rest`]) among them, so that the first refusal stands; a stop is passed on.
fn heal_to_flanks(body: &Body, rec: &Brep, del: &BTreeSet<usize>, size: f64) -> Result<Option<Body>> {
    let healed = guard("delete face", || {
        if !all_rounds(body, rec, del)? {
            return Ok(None);
        }
        let gap = Gap::solve(rec, del, size, body, Corners::Flanks, Gaps::Apart)?;
        if !gap.off_nearest || !gap.neighbours.iter().all(|f| gap.planes.contains_key(f)) {
            return Ok(None);
        }
        clear_of_the_rest(body, heal(gap, rec, del, &BTreeSet::new(), size, body)??).map(Some)
    });
    match healed {
        Err(e) if !stopped() => {
            log::debug!("delete_faces: closing at the corners beside the rounds failed: {e}");
            Ok(None)
        }
        healed => healed,
    }
}

/// Whether every face of `del` is a round: curved, and running on smoothly
/// ([`crate::blend::smooth_joins`]) across two or more of its edges into faces on other surfaces.
/// A hole's or a post's wall meets the faces beside it at a corner, and a piece of a split wall
/// runs on into its own surface alone.
fn all_rounds(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Result<bool> {
    let tol = (body.size().max(1e-9) * 1e-7).max(1e-9) * 100.0;
    for &f in del {
        let own = surf_of(rec, f);
        if matches!(own, Some(Surf::Plane { .. })) {
            return Ok(false);
        }
        let other = |g: usize| g != f && !matches!((&own, surf_of(rec, g)), (Some(a), Some(b)) if a.same(&b, tol));
        let edges: Vec<usize> = crate::offset::face_edges(rec, f)
            .into_iter()
            .map(|e| e as usize)
            .filter(|&e| rec.edges.get(e).is_some_and(|x| faces_of(x).into_iter().any(other)))
            .collect();
        if crate::blend::smooth_joins(body, &edges)?.into_iter().filter(|smooth| *smooth).count() < 2 {
            return Ok(false);
        }
    }
    Ok(!del.is_empty())
}

/// Deleted faces that are pieces of split planar faces, each joined (through other deleted pieces
/// on its plane) to a piece that stays: the piece that stays, extended, covers them exactly, so
/// the heal is the join of the pieces across the edges between them, and nothing else of the
/// body moves (#32212). The corner solve does not see that: it closes the gap at the corner of
/// the neighbours' planes, which takes the end of a split line on the next face along with it
/// (a block's +X and +Y sides split at half height, the upper +X piece deleted: the +Y split
/// line's end went from mid height to the top corner, its pieces 300 and 100 mm² for 200 and
/// 200). `None` where some deleted face is not such a piece, or the join (`join`) does not take
/// the edges or fails (its check refuses the result, it cannot number the body's edges): the heal
/// goes on as it did, so no delete the corner solve closed is refused for it. A stop is passed
/// on. The result's history is over `[body]`: the joined face comes from the pieces it is made of.
fn rejoin_split_pieces(body: &Body, rec: &Brep, del: &BTreeSet<usize>, size: f64, join: Join<'_>) -> Result<Option<Body>> {
    let n = rec.faces.len();
    let tol = (size * 1e-7).max(1e-9) * 100.0;
    let plane = |f: usize| surf_of(rec, f).filter(|s| matches!(s, Surf::Plane { .. }));
    let mut uses: HashMap<u32, Vec<usize>> = HashMap::new();
    for f in 0..n {
        for e in crate::offset::face_edges(rec, f) {
            uses.entry(e).or_default().push(f);
        }
    }
    let mut group: Vec<usize> = (0..n).collect();
    let mut seams: Vec<usize> = Vec::new();
    for (e, fs) in &uses {
        let [a, b] = fs[..] else { continue };
        if a == b || !(del.contains(&a) || del.contains(&b)) {
            continue;
        }
        let (Some(pa), Some(pb)) = (plane(a), plane(b)) else { continue };
        if !pa.same(&pb, tol) {
            continue;
        }
        let (ra, rb) = (crate::heal::find(&mut group, a), crate::heal::find(&mut group, b));
        if let Some(slot) = group.get_mut(ra) {
            *slot = rb;
        }
        seams.push(*e as usize);
    }
    let staying: BTreeSet<usize> = (0..n).filter(|f| !del.contains(f)).map(|f| crate::heal::find(&mut group, f)).collect();
    if seams.is_empty() || !del.iter().all(|f| staying.contains(&crate::heal::find(&mut group, *f))) {
        return Ok(None);
    }
    seams.sort_unstable();
    let (joined, history) = match join(body, &seams) {
        Ok(Some(joined)) => joined,
        Ok(None) => return Ok(None),
        Err(e) if stopped() => return Err(e),
        Err(e) => {
            log::debug!("delete_faces: joining the split pieces failed, healing by the corner solve: {e}");
            return Ok(None);
        }
    };
    // Every deleted piece is gone: a join that left one standing is not this heal.
    if joined.face_count() + del.len() != n {
        return Ok(None);
    }
    Ok(Some(joined.with_split_lines(body.split_lines().cloned()).with_checked_history(Some(history), &crate::record::counts(&[body]))))
}

/// The planar heal moves the neighbours' corners and stretches their edges by the gap alone, not
/// looking at the rest of the body. Where the sharp corner it closes at lies past another face
/// of the part (a pocket's corner beyond the part's side, T-2531), the grown faces run through
/// that face: a loop of one face crosses another of its loops, which SMLib's check finds
/// (SmFace test #38). The check runs on every planar heal, as the heal's own test of its
/// result, under every validation mode: the result is made here, by no step whose check a
/// feature's validation would run. It is the check of the faces and edges the heal changed
/// ([`checked_locally`]), all the heal can break, so it takes their time and not the body's. A
/// result that fails it is closed instead by taking the gap's wedge away from the body (or adding
/// it) where the gap is one face between two walls ([`heal_by_wedge`]; `walls` are the
/// neighbours' planes where every neighbour is a plane); any other is refused, saying why. A
/// result the check cannot run on is not verified, so it goes the same way as one that fails
/// it: the wedge where it applies (whose own check must then pass), else a refusal saying the
/// check could not run. A stopped check is passed on as the stop.
fn confirm_planar_heal(
    body: &Body,
    rec: &solidcore_record::brep::Brep,
    del: &BTreeSet<usize>,
    walls: Option<&HashMap<usize, (Vec3, f64)>>,
    healed: Body,
) -> Result<Body> {
    let unverified = match checked_locally(body, &healed) {
        Ok(None) => return Ok(healed),
        Ok(Some(failure)) => Unverified::Failed(failure),
        Err(e) if stopped() => return Err(e),
        Err(e) => Unverified::NotRun(e),
    };
    if let Some(planes) = walls
        && let Some(wedged) = heal_by_wedge(body, rec, del, planes)?
    {
        return Ok(wedged);
    }
    let f = del.first().copied().unwrap_or(0);
    Err(fail(match unverified {
        Unverified::Failed(failure) => format!(
            "closing the gap left by face {f} would run its neighbouring faces through the rest of the part ({failure}). Edit the feature that made the face in the timeline instead"
        ),
        Unverified::NotRun(e) => format!(
            "closing the gap left by face {f} could not be checked against the rest of the part ({e}). Edit the feature that made the face in the timeline instead"
        ),
    }))
}

/// Why a heal's result was not taken: its check failed, or could not run.
enum Unverified {
    Failed(crate::validation::CheckFailure),
    NotRun(KernelError),
}

/// Whether the work on this thread was stopped: an error then is the stop, passed on as it is,
/// never read as a heal that failed.
fn stopped() -> bool {
    solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// SMLib's check of what an edit of `input` changed in `result`
/// ([`crate::validation::failing_check_local`]): the faces it changed and those beside an edge it
/// changed, and the edges it changed. A face is changed unless its history keeps it from `input`
/// (the edit's first operand) as it was; an edge unless its history takes it whole from one edge
/// of `input` with the same curve, interval, tolerance, number of uses and end vertices. An
/// unchanged edge between faces whose surfaces the edit keeps passes the check again. The whole
/// check where `result` has no history to say which. A check that cannot run, or does not run
/// because SMLib refuses `result` ([`crate::validation::Checked::gate`]), is the error why, never
/// a pass.
fn checked_locally(input: &Body, result: &Body) -> Result<Option<crate::validation::CheckFailure>> {
    let Some(history) = result.history() else { return crate::validation::failing_check(result)?.gate() };
    let (before, after) = (input.record(), result.record());
    let mut faces: BTreeSet<usize> = history
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| f.change != Change::Kept || f.origins.iter().any(|o| operand_of(o) != Some(0)))
        .map(|(i, _)| i)
        .collect();
    let vertex = |r: &solidcore_record::brep::Brep, v: u32| r.vertices.get(v as usize).map(|v| (v.point, v.tolerance));
    let kept = |i: usize, e: &solidcore_record::brep::Edge| {
        let Some(EdgeProv { origins, .. }) = history.edges.get(i) else { return false };
        let [EdgeOrigin::Edge { operand: 0, edge }] = origins[..] else { return false };
        let Some(was) = before.edges.get(edge) else { return false };
        was.curve == e.curve
            && was.nurbs == e.nurbs
            && was.interval == e.interval
            && was.tolerance == e.tolerance
            && was.uses.len() == e.uses.len()
            && was.vertices.iter().zip(&e.vertices).all(|(&a, &b)| vertex(before, a).is_some_and(|a| vertex(after, b) == Some(a)))
    };
    let mut edges = Vec::new();
    for (i, e) in after.edges.iter().enumerate() {
        if !kept(i, e) {
            edges.push(i);
            faces.extend(crate::history::faces_of(e));
        }
    }
    let faces: Vec<usize> = faces.into_iter().collect();
    if let Some(failure) = crate::validation::failing_check_local(result, &faces, &edges)?.gate()? {
        return Ok(Some(failure));
    }
    crossing_loop(result, &faces)
}

/// A face among `faces` (record indices of `body`) whose loop runs across itself: SMLib's check
/// compares two loops of a face (SmFace test #38), never one loop with itself, so a grown face
/// whose new corner lies past a curved face of the part (a fillet's sharp corner beyond a larger
/// round on the far side of the wall, T-3331) folds into a bow tie that the check lets pass. Its
/// faces' normals then point the wrong way over the fold. A check that cannot run (no
/// solidcore-ops form of the body, or the check's own error) is the error why, never a pass: the
/// caller then does not take the result.
fn crossing_loop(body: &Body, faces: &[usize]) -> Result<Option<crate::validation::CheckFailure>> {
    let form = body.ops_body_result("Delete Face's loop check", || fail("a mesh has no loops to check"))?;
    let (operand, order) = &*form;
    #[cfg(test)]
    if let Some(e) = tests::forced_loop_check_error() {
        return Err(e);
    }
    let crossing = solidcraft_smlib::stop::unstoppable(|| operand.faces_with_crossing_loop(order, faces))
        .map_err(|e| KernelError::Failed(format!("Delete Face's loop check: {e}")))?;
    let times = crossing.len();
    Ok((times > 0).then(|| crate::validation::CheckFailure {
        failures: times,
        tests: vec![crate::validation::FailedTest {
            name: "a face's loop crosses itself".into(),
            number: None,
            owners: vec!["SmLoop".into()],
            edges: Vec::new(),
            times,
        }],
    }))
}

/// The operand of an origin that has one.
fn operand_of(o: &FaceOrigin) -> Option<usize> {
    match *o {
        FaceOrigin::Face { operand, .. } | FaceOrigin::Edge { operand, .. } | FaceOrigin::Offset { operand, .. } => Some(operand),
        FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => None,
    }
}

/// Close the gap of one deleted face between two walls (a round or chamfer along an edge whose
/// ends lie on planes) with a boolean: the wedge between the face, the walls' planes and the
/// planes its ends lie on, as far as the sharp corner where the walls meet, is taken away from
/// the body where the face's material side faces the corner (a pocket's round), or added where
/// its outward side does (a round on a block's edge). Unlike the planar heal, the boolean trims
/// the wedge against every other face of the body, so the walls stop at the part's side where
/// the corner lies past it.
///
/// The wedge, its planes and which side of each, is the kernel's
/// ([`solidcore_ops::gap_wedge::wedge`]); here it is confirmed against the body (its middle on
/// the body's boundary, and for a round the segment it also holds already as the boolean leaves
/// it) and applied. `None` where the selection is not that shape, or the boolean fails, or its
/// check fails or cannot run. A stopped boolean or check is passed on as the stop.
fn heal_by_wedge(
    body: &Body,
    rec: &solidcore_record::brep::Brep,
    del: &BTreeSet<usize>,
    planes: &HashMap<usize, (Vec3, f64)>,
) -> Result<Option<Body>> {
    use solidcore_ops::gap_wedge::{GapFace, wedge};
    let mut picked = del.iter().copied();
    let (Some(face), None) = (picked.next(), picked.next()) else { return Ok(None) };
    let tol = body.size().max(1e-9) * 1e-6;
    let arr = |p: Vec3| [p.x, p.y, p.z];
    let point = |v: u32| rec.vertices.get(v as usize).map(|v| v.point);
    let mut lines: Vec<([f64; 3], [f64; 3])> = Vec::new();
    for e in crate::offset::face_edges(rec, face) {
        let Some(edge) = rec.edges.get(e as usize) else { return Ok(None) };
        if matches!(edge.curve, Curve::Line { .. }) {
            let (Some(a), Some(b)) = (point(edge.vertices[0]), point(edge.vertices[1])) else { return Ok(None) };
            lines.push((a, b));
        }
    }
    let [a, b] = lines[..] else { return Ok(None) };
    let gap = match surf_of(rec, face) {
        Some(Surf::Plane { n, .. }) => GapFace::Plane { n: arr(n) },
        Some(Surf::Cylinder { o, a, r, convex }) => GapFace::Cylinder { o: arr(o), a: arr(a), r, convex },
        _ => return Ok(None),
    };
    // the planes in face order, so the wedge is the same on every run
    let ordered: BTreeMap<usize, (Vec3, f64)> = planes.iter().map(|(f, pl)| (*f, *pl)).collect();
    let listed: Vec<(usize, [f64; 3], f64)> = ordered.iter().map(|(f, (n, d))| (*f, arr(*n), *d)).collect();
    let Some(w) = wedge([a, b], gap, &listed, tol) else { return Ok(None) };
    if body.classify_point(Vec3::from(w.middle))? != crate::PointClass::OnBoundary {
        return Ok(None);
    }
    // The corner on the outward side: the wedge is air, and is added.
    let op = if w.add { crate::BoolOp::Union } else { crate::BoolOp::Cut };
    let sides: Vec<crate::HalfSpace> = w.sides.iter().map(|(n, d)| crate::HalfSpace { n: Vec3::from(*n), d: *d }).collect();
    let Ok((wedge_body, side_of)) = crate::polyhedron::convex_polyhedron_sides(&sides) else { return Ok(None) };
    if let Some(p) = w.segment {
        let air_or_material = if w.add { crate::PointClass::Inside } else { crate::PointClass::Outside };
        if body.classify_point(Vec3::from(p))? != air_or_material {
            return Ok(None);
        }
    }
    let result = match crate::boolean(body, &wedge_body, op) {
        Ok(Some(result)) => result,
        Err(e) if stopped() => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    match checked_locally(body, &result) {
        Ok(None) => {}
        Err(e) if stopped() => return Err(e),
        Ok(Some(_)) | Err(_) => return Ok(None),
    }
    // The wedge's faces lie on the neighbours' planes: their pieces are those neighbours.
    on_neighbours(body, result, |g| side_of.get(g).and_then(|&s| w.faces.get(s).copied().flatten()))
}

/// The result of a boolean of `body` with a tool whose faces lie on faces of `body`, its history
/// over `[body]` alone: a piece of the tool's face `g` is a piece of `body`'s faces `neighbours(g)`
/// (more than one where the tool's one face runs on several of them), or new where that is empty. `None` where the result has no history.
pub(crate) fn on_neighbours<I: IntoIterator<Item = usize>>(body: &Body, result: Body, neighbours: impl Fn(usize) -> I) -> Result<Option<Body>> {
    let Some(history) = result.history().cloned() else { return Ok(None) };
    let map = |o: FaceOrigin| -> Vec<FaceOrigin> {
        match o {
            FaceOrigin::Face { operand: 1, face } => neighbours(face).into_iter().map(|face| FaceOrigin::Face { operand: 0, face }).collect(),
            o if operand_of(&o).is_some_and(|op| op != 0) => Vec::new(),
            o => vec![o],
        }
    };
    let faces = history
        .faces
        .into_iter()
        .map(|f| {
            let mut origins: Vec<FaceOrigin> = f.origins.into_iter().flat_map(map).collect();
            origins.sort_unstable();
            origins.dedup();
            let change = match (origins.len(), f.change) {
                (0, _) => Change::Generated,
                (2.., Change::Kept) => Change::Merged,
                (_, change) => change,
            };
            FaceProv { origins, change }
        })
        .collect();
    let edges = history
        .edges
        .into_iter()
        .map(|e| {
            let origins = e
                .origins
                .into_iter()
                .filter_map(|o| match o {
                    EdgeOrigin::Edge { operand: 0, .. } => Some(o),
                    EdgeOrigin::Edge { .. } => None,
                    EdgeOrigin::Meet { a, b } => {
                        let (a, b) = (Side::new(a.origins().iter().copied().flat_map(map))?, Side::new(b.origins().iter().copied().flat_map(map))?);
                        (a != b).then(|| EdgeOrigin::meet(a, b))
                    }
                })
                .collect();
            EdgeProv { faces: e.faces, origins }
        })
        .collect();
    Ok(Some(result.with_history(History { operands: 1, faces, edges }, &[body])?))
}

/// The answer for a pick with a flat face beside a curved one: the neighbours' extension where it
/// heals, the cone run's result (`cone`) where the extension does not, and else the extension's
/// error or `refused`. A stop is passed on.
fn extension_or_cone(extended: Result<Option<Body>>, cone: Option<Body>, refused: impl FnOnce() -> KernelError) -> Result<Body> {
    match extended {
        Ok(Some(healed)) => Ok(healed),
        Err(e) if stopped() => Err(e),
        Ok(None) => cone.ok_or_else(refused),
        Err(e) => cone.ok_or(e),
    }
}

/// Why a cone run on is refused where it would overlap the rest of the part.
const CONE_OVERLAP: &str = "the chamfer's cone would run on into other material of the part";

/// Why a cone run on is refused where nothing can tell whether it would overlap the part.
const CONE_UNCHECKED: &str = "it could not be checked whether the chamfer's cone would run on into other material of the part";

/// The refusal where a step of that check failed. A failure, not a wrong pick.
fn cone_unchecked() -> KernelError {
    KernelError::Failed(format!("Delete Face: {CONE_UNCHECKED}"))
}

fn is_cone_unchecked(e: &KernelError) -> bool {
    matches!(e, KernelError::Failed(m) if m.ends_with(CONE_UNCHECKED))
}

/// Where `p`, a point of the cone's plug, lies in the part. Without an answer the way cannot be
/// checked ([`cone_unchecked`]); a stop is passed on.
fn plug_point(body: &Body, p: impl Into<Vec3>) -> Result<crate::PointClass> {
    let p = p.into();
    let class = || {
        #[cfg(test)]
        if tests::plug_points_fail() {
            return Err(KernelError::Failed("the point could not be classified".into()));
        }
        body.classify_point(p)
    };
    guard("delete face", class).map_err(|e| if stopped() { e } else { cone_unchecked() })
}

/// What [`cone_run`] makes of a selection.
enum ConeRun {
    /// Not a wall (and its floor) or a pin's top under a chamfer's cone, or the plug cannot be made.
    Not,
    /// That shape, but the plug is not all air: the cone would run on into other material of the
    /// part. Main's extension of the neighbours would overlap it.
    Blocked,
    /// That shape, but the booleans or measures that say whether the plug is all air failed.
    Unchecked,
    Healed(Box<Body>),
}

fn heal_by_cone(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    Ok(match cone_run(body, faces, true)? {
        ConeRun::Healed(healed) => Some(*healed),
        ConeRun::Not | ConeRun::Blocked | ConeRun::Unchecked => None,
    })
}

/// `healed`, the plain heal of `faces`, unless it ran a blind hole's chamfer past the hole's
/// deleted floor through other faces of the part (#36310). The plain heal closes the cone at its
/// apex and looks at no face that is not beside the deleted ones, so in a thin plate the cone's
/// tip came out through the underside untrimmed, and a hole crossing the cone's way stayed whole
/// inside it. Where the cone past the floor is not all inside the part's material, the heal by
/// booleans ([`heal_by_cone`]) is the answer instead, or, where that does not build, a refusal.
/// Any other selection's `healed` is given back as it is, as is one where the cone's way cannot
/// be tested.
fn cone_past_floor(body: &Body, faces: &[usize], healed: Body) -> Result<Body> {
    let clear = guard("delete face", || {
        let Some(run) = cone_run_on(body, faces)?.filter(|run| !run.blocked) else { return Ok(true) };
        let Some(cut) = &run.plug.cut else { return Ok(true) };
        if body.classify_point(Vec3::from(run.plug.origin))? == crate::PointClass::Outside {
            return Ok(false);
        }
        let Some(cone) = run.turned(cut)? else { return Ok(true) };
        // All in material, what the part and the cone share is the cone as it stands.
        let Some(shared) = crate::boolean(body, &cone, crate::BoolOp::Intersect)? else { return Ok(false) };
        let (whole, inside) = (cone.measured_volume()?, shared.measured_volume()?);
        Ok(shared.face_count() == cone.face_count() && (whole - inside).abs() <= 1e-6 * whole)
    });
    match clear {
        Ok(true) => return Ok(healed),
        Err(e) if stopped() => return Err(e),
        Err(e) => {
            log::debug!("delete_faces: the cone's way past the floor could not be tested: {e}");
            return Ok(healed);
        }
        Ok(false) => {}
    }
    match guard("delete face", || heal_by_cone(body, faces)) {
        Ok(Some(trimmed)) => Ok(trimmed),
        Err(e) if stopped() => Err(e),
        Ok(None) | Err(_) => Err(fail(
            "the chamfer's cone would run on past the hole's floor through other faces of the part, and could not be trimmed by them. Select the chamfer too, or edit the hole in the timeline",
        )),
    }
}

/// A blind or through hole's wall, or a pin's top, deleted under its chamfer ([`cone_run_on`]).
struct ConeRunOn {
    plug: solidcore_ops::cone_plug::Plug,
    /// The chamfer's face, and the face the wall ended on where it stays.
    cone_face: Option<usize>,
    end_face: Option<usize>,
    /// Whether other material of the part is in the plug's way.
    blocked: bool,
}

impl ConeRunOn {
    /// `profile` turned about the cone's axis. `None` where it does not turn; a stop is passed on.
    fn turned(&self, profile: &[[f64; 2]]) -> Result<Option<Body>> {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let p = &self.plug;
        let Some(plane) = Plane::new(Vec3::from(p.origin), Vec3::from(p.x), Vec3::from(p.axis)) else { return Ok(None) };
        let outline: Vec<Vec2> = profile.iter().map(|&[rho, h]| Vec2::new(rho, h)).collect();
        let region = Region2 { outer: Loop2::polygon(&outline), holes: vec![] };
        let made = guard("delete face", || crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU));
        match made.map(|mut b| b.pop()) {
            Err(e) if stopped() => Err(e),
            Ok(tool) => Ok(tool),
            Err(_) => Ok(None),
        }
    }

    /// What to take away of `cone`, the cone past the deleted floor (`cut`, its profile): all of
    /// it, or, where the part's material in it is in separate pieces, those that reach the floor.
    /// The cone stops where it comes out of the material under the floor, as a through hole's does
    /// at the underside, so it leaves a second plate past a gap alone. `None` where it cannot be
    /// told; a stop is passed on.
    fn under_the_floor(&self, body: &Body, cone: Body, cut: &[[f64; 2]]) -> Result<Option<Vec<Body>>> {
        let pieces = match crate::boolean(body, &cone, crate::BoolOp::Intersect) {
            Ok(Some(shared)) => shared.lumps()?,
            Err(e) if stopped() => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
        if pieces.len() < 2 {
            return Ok(Some(vec![cone]));
        }
        let height = cut.iter().fold(0.0, |h: f64, p| h.max(p[1]));
        let Some(floor) = solidcore_record::Plane::from_normal(Vec3::from(self.plug.origin), Vec3::from(self.plug.axis)) else { return Ok(None) };
        let floor = floor.offset(height);
        let tol = body.size().max(1e-9) * 1e-6;
        let at_floor = |piece: &Body| {
            (0..piece.face_count()).filter_map(|f| piece.planar_face(f)).any(|p| floor.matches_oriented_face(p.origin, p.normal(), 1.0 - 1e-9, tol))
        };
        let under: Vec<Body> = pieces.into_iter().filter(at_floor).collect();
        Ok((!under.is_empty()).then_some(under))
    }
}

/// The plug ([`solidcore_ops::cone_plug::plug`]) for deleting `faces`, a hole's wall under its
/// chamfer, with its floor where the hole is blind, or a pin's top under its chamfer. `None` where the selection is not that shape.
fn cone_run_on(body: &Body, faces: &[usize]) -> Result<Option<ConeRunOn>> {
    use solidcore_ops::cone_plug::{Cone, Cylinder, EndPlane, plug};
    let rec = crate::native::brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let arr = |p: Vec3| [p.x, p.y, p.z];
    let mut edge_faces: HashMap<u32, Vec<usize>> = HashMap::new();
    for f in 0..rec.faces.len() {
        for e in crate::offset::face_edges(&rec, f) {
            edge_faces.entry(e).or_default().push(f);
        }
    }
    let (mut walls, mut ends) = (Vec::new(), Vec::new());
    for &f in &del {
        match surf_of(&rec, f) {
            Some(Surf::Cylinder { o, a, r, convex: false }) => walls.push(Cylinder { o: arr(o), a: arr(a), r }),
            Some(Surf::Plane { n, d }) => ends.push(EndPlane { n: arr(n), d, kept: false }),
            _ => return Ok(None),
        }
    }
    // The faces beside the deleted ones: the chamfer's cone at the rim, planes at the far end.
    let (mut cones, mut rims, mut cone_faces, mut end_faces) = (Vec::new(), Vec::new(), BTreeSet::new(), BTreeSet::new());
    for &f in &del {
        for e in crate::offset::face_edges(&rec, f) {
            for &g in edge_faces.get(&e).into_iter().flatten().filter(|g| !del.contains(g)) {
                match surf_of(&rec, g) {
                    Some(Surf::Cone { v, a, half, convex }) => {
                        if cone_faces.insert(g) {
                            cones.push(Cone { v: arr(v), a: arr(a), half, convex });
                        }
                        rims.extend(crate::heal::edge_points(&rec, e).into_iter().map(arr));
                    }
                    Some(Surf::Plane { n, d }) => {
                        if end_faces.insert(g) {
                            ends.push(EndPlane { n: arr(n), d, kept: true });
                        }
                    }
                    _ => return Ok(None),
                }
            }
        }
    }
    // Where the faces at the far end reach: their edges other than the wall's.
    let reach: Vec<[f64; 3]> = end_faces
        .iter()
        .flat_map(|&g| crate::offset::face_edges(&rec, g))
        .filter(|e| !edge_faces.get(e).is_some_and(|fs| fs.iter().any(|f| del.contains(f))))
        .flat_map(|e| crate::heal::edge_points(&rec, e))
        .map(arr)
        .collect();
    let tol = body.size().max(1e-9) * 1e-6;
    let Some(p) = plug(&cones, &rims, &walls, &ends, &reach, tol) else { return Ok(None) };
    // A pin's tip longer than the part's diagonal (a slowly drafted pin's cone): no tip.
    if walls.is_empty() && p.profile.iter().any(|&[_, h]| h.abs() > body.size()) {
        return Ok(None);
    }
    if plug_point(body, p.middle)? != crate::PointClass::OnBoundary {
        return Ok(None);
    }
    let end_face = end_faces.first().copied().filter(|_| p.beyond_air);
    let run = |plug, blocked| Ok(Some(ConeRunOn { cone_face: cone_faces.first().copied(), end_face, plug, blocked }));
    // The shape is known now: something in the plug's way is an overlap, not another shape. A
    // pin's tip that only just reaches other material shares too little with it for a volume to
    // show (the last hundredth of its height is a millionth of it): its point says so.
    if plug_point(body, p.inside)? != crate::PointClass::Outside {
        return run(p, true);
    }
    if walls.is_empty() && plug_point(body, p.origin)? == crate::PointClass::Inside {
        return run(p, true);
    }
    let past = if p.beyond_air { crate::PointClass::Outside } else { crate::PointClass::Inside };
    // Past a deleted floor the cone runs through, missing material says that the cone needs
    // trimming there (a thin floor, a bore under it), not that the shape is another.
    for q in p.beyond.iter().filter(|_| p.cut.is_none()) {
        if plug_point(body, *q)? != past {
            return Ok(None);
        }
    }
    run(p, false)
}

/// The volume of `b`, `None` where it cannot be measured; a stop is passed on.
fn volume_unless_stopped(b: &Body) -> Result<Option<f64>> {
    match guard("delete face", || b.measured_volume()) {
        Ok(v) => Ok(Some(v)),
        Err(e) if stopped() => Err(e),
        Err(_) => Ok(None),
    }
}

/// A boolean of the part and the cone's plug `tool`, a panic in it an error like any other.
fn plug_boolean(body: &Body, tool: &Body, op: crate::BoolOp) -> Result<Option<Body>> {
    #[cfg(test)]
    if let Some(e) = tests::forced_plug_error(op) {
        return Err(e);
    }
    guard("delete face", || crate::boolean(body, tool, op))
}

/// Whether the part has material in the plug `tool`, asked where their union does not say:
/// [`ConeRun::Blocked`] where they share any, [`ConeRun::Not`] where they share none (the
/// neighbours' extension is then safe), [`ConeRun::Unchecked`] where this fails too.
fn plug_way(body: &Body, tool: &Body) -> Result<ConeRun> {
    let shared = match plug_boolean(body, tool, crate::BoolOp::Intersect) {
        Ok(None) => return Ok(ConeRun::Not),
        Ok(Some(shared)) => shared,
        Err(e) if stopped() => return Err(e),
        Err(_) => return Ok(ConeRun::Unchecked),
    };
    Ok(match (volume_unless_stopped(&shared)?, volume_unless_stopped(tool)?) {
        (Some(shared), Some(whole)) if shared <= 1e-6 * whole => ConeRun::Not,
        (Some(_), Some(_)) => ConeRun::Blocked,
        _ => ConeRun::Unchecked,
    })
}

/// Run a hole's chamfer on to its apex where the hole's wall is deleted (with its floor, for a
/// blind hole): the chamfer's cone has nothing left to stop at, so the hole becomes a cone to a
/// point, or a conical through hole where the apex lies past the underside. A pin's chamfer runs
/// on the same way where the pin's top is deleted, and the pin gets a pointed tip. Like
/// [`heal_by_wedge`] this is a boolean: the plug between the wall and the cone run on
/// ([`solidcore_ops::cone_plug::plug`], which checks the shape and gives the profile) is turned
/// about the cone's axis and added to the body, which trims it against every other face of the
/// part. Asked where the plain heal refuses and, for a pick with a flat face, before the plain heal
/// that extends the neighbours, which does not look at the rest of the part: a pin under an
/// overhang is refused instead of overlapping the roof. Where nothing is in the cone's way the
/// extension's own result is the answer there, and this one only where the extension fails
/// ([`extension_or_cone`]).
///
/// Where the cone runs on past a deleted floor, the cone below the floor is then taken away in
/// the same way, but only with `past_floor`. Without it such a pick is [`ConeRun::Not`]: the plain
/// heal runs the cone there too, and [`cone_past_floor`] then looks at what it meets.
///
/// [`ConeRun::Blocked`] only where the plug overlaps the rest of the part. Where the union that
/// shows this fails, the plug's intersection with the part is asked ([`plug_way`]), and where that
/// fails too the answer is [`ConeRun::Unchecked`]. [`ConeRun::Not`] where the selection is not that
/// shape, or its way is clear but a boolean or the result's check fails or cannot run, so the plain
/// heals go on as before. A stopped revolve, boolean or check is passed on as the stop.
fn cone_run(body: &Body, faces: &[usize], past_floor: bool) -> Result<ConeRun> {
    let Some(run) = cone_run_on(body, faces)?.filter(|run| past_floor || run.plug.cut.is_none()) else { return Ok(ConeRun::Not) };
    if run.blocked {
        return Ok(ConeRun::Blocked);
    }
    let Some(tool) = run.turned(&run.plug.profile)? else { return Ok(ConeRun::Unchecked) };
    let result = match plug_boolean(body, &tool, crate::BoolOp::Union) {
        Ok(Some(result)) => result,
        Err(e) if stopped() => return Err(e),
        Ok(None) | Err(_) => return plug_way(body, &tool),
    };
    // The plug must be all air: where it reaches other material of the part (a pin's tip under
    // an overhang), the union would join them and add less than the plug.
    let (Some(before), Some(after), Some(plug_volume)) =
        (volume_unless_stopped(body)?, volume_unless_stopped(&result)?, volume_unless_stopped(&tool)?)
    else {
        return plug_way(body, &tool);
    };
    let added = after - before;
    let slack = 1e-6 * plug_volume + 1e-9 * before;
    if added < plug_volume - slack {
        return Ok(ConeRun::Blocked);
    }
    if added > plug_volume + slack {
        return plug_way(body, &tool);
    }
    // On a large part the slack for measuring the part twice can hide a small tip's overlap: what
    // the two share is measured on its own then.
    if 1e-9 * before > 1e-6 * plug_volume {
        let way = plug_way(body, &tool)?;
        if !matches!(way, ConeRun::Not) {
            return Ok(way);
        }
    }
    // The tool's cone lies on the chamfer's, the plug's end on the face the wall ended on.
    let own_faces = |tool: &Body, result: Body| -> Result<Option<Body>> {
        let tool_rec = crate::native::brep_record(tool)?;
        on_neighbours(body, result, |g| match surf_of(&tool_rec, g) {
            Some(Surf::Cone { .. }) => run.cone_face,
            Some(Surf::Plane { .. }) => run.end_face,
            _ => None,
        })
    };
    let Some(mut result) = own_faces(&tool, result)? else { return Ok(ConeRun::Not) };
    if let Some(cut) = &run.plug.cut {
        let Some(cone) = run.turned(cut)? else { return Ok(ConeRun::Not) };
        let cone_rec = crate::native::brep_record(&cone)?;
        let Some(own) = (0..cone.face_count()).filter_map(|g| surf_of(&cone_rec, g)).find(|s| matches!(s, Surf::Cone { .. })) else {
            return Ok(ConeRun::Not);
        };
        let Some(under) = run.under_the_floor(body, cone, cut)? else { return Ok(ConeRun::Not) };
        for piece in &under {
            let step = match crate::boolean(&result, piece, crate::BoolOp::Cut) {
                Ok(Some(step)) => step,
                Err(e) if stopped() => return Err(e),
                Ok(None) | Err(_) => return Ok(ConeRun::Not),
            };
            // The cone's face runs on from the chamfer's, which the plug's union already grew.
            let grown = result.history().and_then(|h| {
                let of = |f: &FaceProv| run.cone_face.is_some_and(|c| f.origins.contains(&FaceOrigin::Face { operand: 0, face: c }));
                h.faces.iter().position(of)
            });
            let piece_rec = crate::native::brep_record(piece)?;
            let tol = body.size().max(1e-9) * 1e-6;
            let of_cone = |g: usize| surf_of(&piece_rec, g).is_some_and(|s| s.same(&own, tol));
            let step = on_neighbours(&result, step, |g| if of_cone(g) { grown } else { None })?;
            let Some(step) = step else { return Ok(ConeRun::Not) };
            result = crate::record::after(step, &result, &crate::record::counts(&[body]));
        }
        // What the cone cuts loose (the end of a boss under a thin plate) is no part of the hole's
        // edit, and would be left as a separate piece of the same body.
        if result.material_region_count() > body.material_region_count() {
            return Ok(ConeRun::Not);
        }
    }
    match checked_locally(body, &result) {
        Ok(None) => Ok(ConeRun::Healed(Box::new(result))),
        Err(e) if stopped() => Err(e),
        Ok(Some(_)) | Err(_) => Ok(ConeRun::Not),
    }
}

/// Cap flat the one closed loop a deleted lump leaves on a plane no deleted face lies on (a pin's
/// pointed tip or dome), once the plain and cone heals have refused. The slab over the loop
/// ([`solidcore_ops::flat_cap::slab`]) is a box, so it can reach other material: the cut is kept
/// only if it took away exactly the deleted faces and made only the cap. `None` where the
/// selection is not that shape, or the cut fails, or its check fails or cannot run; a stopped
/// boolean or check is passed on as the stop.
fn heal_by_flat_cap(body: &Body, faces: &[usize]) -> Result<Option<Body>> {
    use solidcore_ops::flat_cap::slab;
    let rec = crate::native::brep_record(body)?;
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    let mut edge_faces: HashMap<u32, Vec<usize>> = HashMap::new();
    for f in 0..rec.faces.len() {
        for e in crate::offset::face_edges(&rec, f) {
            edge_faces.entry(e).or_default().push(f);
        }
    }
    // The loop: every edge between a deleted face and a kept one.
    let mut rim: BTreeSet<u32> = BTreeSet::new();
    let mut beside: BTreeSet<usize> = BTreeSet::new();
    for &f in &del {
        for e in crate::offset::face_edges(&rec, f) {
            let across = edge_faces.get(&e).map(Vec::as_slice).unwrap_or_default();
            if across.iter().any(|g| !del.contains(g)) {
                if across.len() != 2 {
                    return Ok(None);
                }
                rim.insert(e);
                beside.extend(across.iter().filter(|g| !del.contains(g)));
            }
        }
    }
    // One closed loop: each of its vertices ends two of its edges, and they all join up.
    let mut ends: BTreeMap<u32, usize> = BTreeMap::new();
    let mut curves = Vec::new();
    let mut parent: Vec<usize> = (0..rec.vertices.len()).collect();
    for &e in &rim {
        let Some(edge) = rec.edges.get(e as usize) else { return Ok(None) };
        for &v in &edge.vertices {
            *ends.entry(v).or_default() += 1;
        }
        let (a, b) = (crate::heal::find(&mut parent, edge.vertices[0] as usize), crate::heal::find(&mut parent, edge.vertices[1] as usize));
        if let Some(p) = parent.get_mut(a) {
            *p = b;
        }
        curves.push(edge.curve.clone());
    }
    let roots: BTreeSet<usize> = ends.keys().map(|&v| crate::heal::find(&mut parent, v as usize)).collect();
    if curves.is_empty() || ends.values().any(|&k| k != 2) || roots.len() != 1 {
        return Ok(None);
    }
    // A step the stop cut short gives the stop, not a heal that did not fit.
    let none = || if stopped() { Err(crate::watch::cancelled_error("Delete Face")) } else { Ok(None) };
    // Points of each deleted face (its corners and a point inside it), and the body's box.
    let arr = |p: Vec3| [p.x, p.y, p.z];
    let points_of = |f: usize| -> Option<Vec<[f64; 3]>> {
        let mut at: Vec<[f64; 3]> = crate::offset::face_edges(&rec, f)
            .into_iter()
            .filter_map(|e| rec.edges.get(e as usize))
            .flat_map(|e| e.vertices)
            .filter_map(|v| rec.vertices.get(v as usize).map(|v| v.point))
            .collect();
        at.push(arr(crate::surface_untrim::face_point(body, f).ok()?));
        Some(at)
    };
    let (Some(points), Some(beside_points)) =
        (del.iter().map(|&f| points_of(f)).collect::<Option<Vec<_>>>(), beside.iter().map(|&f| points_of(f)).collect::<Option<Vec<_>>>())
    else {
        return none();
    };
    let bounds = body.exact_bounds()?;
    let (lo, hi) = (bounds.min, bounds.max);
    let extent: Vec<[f64; 3]> =
        [lo.x, hi.x].into_iter().flat_map(|x| [lo.y, hi.y].into_iter().flat_map(move |y| [[x, y, lo.z], [x, y, hi.z]])).collect();
    let tol = body.size().max(1e-9) * 1e-6;
    let Some(s) = slab(&curves, &points, &beside_points, &extent, tol) else { return Ok(None) };
    let sides: Vec<crate::HalfSpace> = s.sides.iter().map(|(n, d)| crate::HalfSpace { n: Vec3::from(*n), d: *d }).collect();
    let Ok((tool, side_of)) = crate::polyhedron::convex_polyhedron_sides(&sides) else { return none() };
    let result = match crate::boolean(body, &tool, crate::BoolOp::Cut) {
        Ok(Some(result)) => result,
        Err(e) if stopped() => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    // The cut took away the deleted faces and touched nothing else: every kept face comes
    // through whole, and the one new face is the slab's side on the loop's plane, the cap.
    let Some(history) = result.history() else { return Ok(None) };
    // A face beside the loop is reported changed, as its edge there now meets the cap, but its
    // area must be as it was: the cut did not reach into it.
    let same_area = |i: usize, face: usize| match (result.face_area(i), body.face_area(face)) {
        (Ok(Some(now)), Ok(Some(was))) => (now - was).abs() <= 1e-6 * was.max(1e-12),
        _ => false,
    };
    let mut through: BTreeSet<usize> = BTreeSet::new();
    let mut caps = 0;
    for (i, f) in history.faces.iter().enumerate() {
        let mut from_body = f.origins.iter().filter_map(|o| match *o {
            FaceOrigin::Face { operand: 0, face } => Some(face),
            _ => None,
        });
        match (from_body.next(), from_body.next()) {
            (Some(face), None) if f.change == Change::Kept || (beside.contains(&face) && same_area(i, face)) => {
                through.insert(face);
            }
            (Some(_), _) => return none(),
            (None, _)
                if !f.origins.is_empty()
                    && f.origins.iter().all(|o| matches!(*o, FaceOrigin::Face { operand: 1, face } if side_of.get(face) == Some(&0))) =>
            {
                caps += 1;
            }
            (None, _) => return none(),
        }
    }
    if caps != 1 || through.len() + del.len() != rec.faces.len() || through.iter().any(|f| del.contains(f)) {
        return none();
    }
    match checked_locally(body, &result) {
        Ok(None) => {}
        Err(e) if stopped() => return Err(e),
        Ok(Some(_)) | Err(_) => return Ok(None),
    }
    on_neighbours(body, result, |_| None)
}

/// A selection with a flat face that the planar healer refuses because a neighbour is curved
/// where it cannot move one (a flat top between a groove's slanted wall and a round or spline
/// side, whose wall must rise until it meets the side): solidcore extends every neighbour on its
/// own surface into the selection's one boundary loop and trims them where they meet. The
/// result is taken only where every face that was not picked is still in it: Delete Face never
/// takes away a face that was not picked (a pocket flat's end walls would close inside the
/// shaft). `None` where solidcore cannot close the loop that way (for any reason: these
/// selections were all refused before), or that is what it would do, so the planar refusal
/// stands; a stop is passed on.
fn heal_extending_curved(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Result<Option<Body>> {
    let del = &with_faces_left_without_area(body, del)?;
    // solidcore tries shorter distances and caps a round that runs on past its end itself
    match heal_extending(body, rec, del, Closing::Retrying)? {
        Some(healed) => run_over::without_patches(body, healed).map(Some),
        None => Ok(None),
    }
}

/// The gap `del` leaves closed by its neighbours, extended as `closing` says, where every face
/// that was not picked is still in the result ([`heal_extending_curved`]).
fn heal_extending(body: &Body, rec: &Brep, del: &BTreeSet<usize>, closing: Closing) -> Result<Option<Body>> {
    let neighbours: BTreeSet<usize> =
        rec.edges.iter().map(faces_of).filter(|fs| fs.iter().any(|f| del.contains(f))).flatten().filter(|f| !del.contains(f)).collect();
    let ring = matches!(closing, Closing::Ring);
    let healed = match heal_from_extensions(body, del, &neighbours, closing) {
        Ok(Some(healed)) => healed,
        Ok(None) => return Ok(None),
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => return Err(e),
        Err(e @ KernelError::Internal(_)) if ring => return Err(e),
        Err(e) => {
            log::debug!("delete_faces: extending the curved neighbours failed: {e}");
            return Ok(None);
        }
    };
    let Some(history) = healed.history() else { return Ok(None) };
    let kept: BTreeSet<usize> = history
        .faces
        .iter()
        .flat_map(|f| &f.origins)
        .filter_map(|o| match *o {
            FaceOrigin::Face { operand: 0, face } => Some(face),
            _ => None,
        })
        .collect();
    Ok((0..rec.faces.len()).all(|f| del.contains(&f) || kept.contains(&f)).then_some(healed))
}

/// `del` with the faces its removal leaves with no area: a band beside a picked chamfer that
/// the chamfer's other neighbour, run on, covers (the side of a groove round a plug joined back
/// into a notch, [`solidcore_ops::trim::faces_left_without_area`]). No neighbour extended into
/// the gap can close over such a band, so it goes with the pick, as a round's end cap left with
/// no area goes with the round ([`delete_fillet_chain`]). Where solidcore cannot tell, `del`
/// as it is.
fn with_faces_left_without_area(body: &Body, del: &BTreeSet<usize>) -> Result<BTreeSet<usize>> {
    let Some(form) = body.ops_body() else { return Ok(del.clone()) };
    let picks: Vec<usize> = del.iter().copied().collect();
    let find = || solidcore_ops::trim::faces_left_without_area(&form.0, &form.1, &picks);
    let found = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, find),
        None => find(),
    };
    match found {
        Ok(bands) => Ok(del.iter().copied().chain(bands).collect()),
        Err(e) if stopped() => Err(KernelError::Failed(format!("Delete Face: {e}"))),
        Err(e) => {
            log::debug!("delete_faces: finding the faces the pick leaves with no area failed: {e}");
            Ok(del.clone())
        }
    }
}

/// Does a loop of a face of `rec` run along one edge both ways (a slit into the face, not a
/// periodic surface's seam: a seam's two uses lie at the two ends of the surface's period)?
fn has_slit(rec: &Brep) -> bool {
    rec.faces.iter().any(|f| {
        f.loops.iter().any(|l| {
            let Loop::Edges { edges } = l else { return false };
            let mut seen: HashMap<u32, bool> = HashMap::new();
            edges.iter().any(|u| match seen.insert(u.edge, u.forward) {
                Some(was) => was != u.forward && slit_end_dangles(rec, u.edge),
                None => false,
            })
        })
    })
}

/// Does an end of edge `e` belong to no other edge of `rec` (the inner end of a slit)?
fn slit_end_dangles(rec: &Brep, e: u32) -> bool {
    let Some(edge) = rec.edges.get(e as usize) else { return false };
    edge.vertices.iter().any(|&v| rec.edges.iter().enumerate().all(|(i, o)| i == e as usize || !o.vertices.contains(&v)))
}

/// SolidCore's extension heal can leave a stretched face with a slit along part of the old
/// boundary it grew across: an edge both of whose sides are that face, ending inside it. It
/// draws as nothing, but the next edit of the face reads it as a boundary and opens the body
/// there. Merging the faces again (as after a join, keeping the lines `input`'s faces were
/// split along on purpose) takes it out; the merged body stands, with its history through both
/// steps over `[input]`. `None` where the merge fails or leaves a slit: a body the next delete
/// beside it would open is no result. A stop is passed on.
fn without_slits(input: &Body, healed: Body) -> Result<Option<Body>> {
    let record = crate::native::shared_brep_record(&healed)?;
    if !has_slit(&record) {
        return Ok(Some(healed));
    }
    slit_merged(input, &healed, crate::heal::heal(&healed, input.split_keep()))
}

/// [`without_slits`] once `healed`'s faces are merged (`merged`): the merged body where no slit
/// is left, `None` where the merge failed or left one, a stop passed on.
fn slit_merged(input: &Body, healed: &Body, merged: Result<Body>) -> Result<Option<Body>> {
    let merged = match merged {
        Ok(merged) => merged,
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => return Err(e),
        Err(e) => {
            log::debug!("delete_faces: merging the faces to close a slit failed: {e}");
            return Ok(None);
        }
    };
    let record = crate::native::shared_brep_record(&merged)?;
    if has_slit(&record) {
        return Ok(None);
    }
    let history = crate::boolean_record::through(&merged, 0, healed.history());
    Ok(Some(merged.with_checked_history(history, &crate::record::counts(&[input]))))
}

/// Main's feature heals, tried in its order before the planes: a ring groove between two
/// turned faces, a straight round growing into rolling-ball corners, a feature between a
/// sphere and a plane. A heal's refusal is returned, not passed over.
fn heal_features(body: &Body, rec: &Brep, del: &BTreeSet<usize>, gap: &Gap) -> Result<Option<Body>> {
    let neighbours = &gap.neighbours;
    let plane = |f: &usize| matches!(surf_of(rec, *f), Some(Surf::Plane { .. }));
    if neighbours.len() == 2
        && !neighbours.iter().any(plane)
        && let Some(groove) = heal_ring_groove(body, del, neighbours)?
    {
        return Ok(Some(groove));
    }
    let adjacent = |face| {
        crate::offset::face_edges(rec, face)
            .into_iter()
            .filter_map(|edge| gap.efaces.get(&edge))
            .flatten()
            .copied()
            .filter(|&f| f != face)
            .collect::<BTreeSet<_>>()
    };
    if let Some(removed) = round_junction_faces(rec, del, &adjacent) {
        let supports = removed.iter().flat_map(|&face| adjacent(face)).filter(|f| !removed.contains(f)).collect();
        match heal_from_extensions(body, &removed, &supports, Closing::OneLoop) {
            Ok(Some(healed)) => return Ok(Some(healed)),
            // A whole inside corner picked, its rounds and their ball (#41735): only flat faces
            // are left round the gap, and the planes close it at their one sharp corner.
            Err(KernelError::Failed(why)) if removed == *del && !stopped() && neighbours.iter().all(plane) => {
                log::debug!("delete_faces: extending the walls of a rounded corner failed: {why}");
            }
            Err(e) => return Err(e),
            Ok(None) => {}
        }
    }
    if neighbours.len() == 2 && neighbours.iter().any(|f| matches!(surf_of(rec, *f), Some(Surf::Sphere { .. }))) && neighbours.iter().any(plane) {
        return heal_from_extensions(body, del, neighbours, Closing::CrossingPair);
    }
    Ok(None)
}

/// The planar healer: the body rebuilt with the deleted faces gone and their neighbours closing
/// the gap, over the neighbours [`Gap::new`] classified. The outer error is the healer's own
/// refusal; the inner result is the rebuilt body's check ([`confirm_planar_heal`]).
fn heal(gap: Gap, rec: &Brep, del: &BTreeSet<usize>, rebound: &BTreeSet<usize>, size: f64, body: &Body) -> Result<Result<Body>> {
    let n = rec.faces.len();
    if let Some(f) = gap.stuck {
        return Err(fail(format!("a corner of face {f} touches a face that cannot move")));
    }
    let Gap { mut asm, efaces, neighbours, planes, kept_whole, wraps, movers, cones, mitred, moved, slides, dropped, merged_into, .. } = gap;
    // A vertex loop has no edge use, so the corner solve cannot move it. Refuse a heal
    // that would leave one at the old point while moving or dropping its shared vertex.
    let detached = rec.faces.iter().enumerate().find(|(fi, face)| {
        !del.contains(fi)
            && face.loops.iter().any(|lp| matches!(lp, Loop::Vertex { vertex } if moved.contains_key(vertex) || dropped.contains(vertex)))
    });
    if let Some((fi, _)) = detached {
        return Ok(Err(fail(format!("healing the gap would detach a vertex loop on face {fi}"))));
    }
    let gap_edge = |e: u32| on_gap(&efaces, del, e);
    let outward = |f: usize| match surf_of(rec, f) {
        Some(Surf::Plane { n, .. }) => Some(n),
        _ => None,
    };
    // The surface a wrap face takes: its cylinder's frame starts at the kept seam.
    let mut seams: HashMap<usize, Surface> = HashMap::new();
    // Each wrap cylinder's kept seam (a point on it), so its faces share one form grid.
    let mut kept_seams: Vec<(Wrap, Vec3)> = Vec::new();
    let q = size * 1e-7;
    let mut shared = Shared { q, vertices: HashMap::new(), lines: HashMap::new(), arcs: HashMap::new(), conics: HashMap::new() };
    // The deleted face each closing edge stands in for, to name it if the gap cannot close.
    let mut closed_by: HashMap<u32, usize> = HashMap::new();
    for (i, v) in asm.vertices.iter().enumerate() {
        if !moved.contains_key(&(i as u32)) {
            shared.vertices.insert(key(Vec3::from(v.point), q), i as u32);
        }
    }
    let mut history: Vec<(usize, FaceProv)> = Vec::new();
    let mut rebuilt: Vec<(usize, AFace)> = Vec::new();
    for fi in 0..n {
        if del.contains(&fi) || merged_into.contains_key(&fi) || rebound.contains(&fi) {
            continue;
        }
        let f = asm.faces.get(fi).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
        if !neighbours.contains(&fi) {
            // Untouched, unless a corner moves: a plane meeting the gap only at a corner sliding along
            // its edge (a ridge) follows it when every moved corner stays on it; no other face can.
            if f.loops.iter().flatten().any(|u| corner_moves(&asm, &moved, u)) {
                let follows = match surf_of(rec, fi) {
                    Some(Surf::Plane { n, d }) => f
                        .loops
                        .iter()
                        .flatten()
                        .filter_map(|u| asm.ends(u))
                        .flat_map(|(a, b)| [a, b])
                        .filter_map(|v| moved.get(&v))
                        .all(|c| on_plane(*c, (n, d), size * 1e-6)),
                    _ => false,
                };
                if !follows {
                    return Err(fail(format!("face {fi} meets the gap only at a corner; it cannot follow")));
                }
            } else {
                history.push((fi, crate::record::from_face(0, fi, Change::Kept)));
                continue;
            }
        }
        let mut loops: Vec<Vec<AUse>> = Vec::new();
        for l in &f.loops {
            let gaps = l.iter().filter(|u| gap_edge(u.edge)).count();
            if gaps == 0 && !l.iter().any(|u| corner_moves(&asm, &moved, u)) {
                loops.push(l.clone());
                continue;
            }
            if let Some(w) = wraps.get(&fi).copied()
                && gaps == 2
            {
                // A cylinder closing round: the gap's first ruling gives way to two arcs.
                let on: Vec<usize> = (0..l.len()).filter(|k| l.get(*k).is_some_and(|u| gap_edge(u.edge))).collect();
                let (Some(&i), Some(&j)) = (on.first(), on.get(1)) else { return Err(fail("edge")) };
                // The ruling another wrap face of this cylinder kept stays the seam here too.
                let known = kept_seams.iter().find(|(o, _)| w.same_cylinder(o, q * 10.0)).map(|(_, s)| *s);
                let on_seam = |u: &AUse, s: Vec3| {
                    asm.ends(u)
                        .is_some_and(|(a, b)| [a, b].iter().any(|v| asm.point(*v).is_some_and(|p| w.runs_along_axis(arr(p), arr(s), q * 10.0))))
                };
                let (i, j) = match known {
                    None => (i, j),
                    Some(s) => match (l.get(i).is_some_and(|u| on_seam(u, s)), l.get(j).is_some_and(|u| on_seam(u, s))) {
                        (true, _) => (j, i),
                        (false, true) => (i, j),
                        (false, false) => return Err(fail("the wrap faces of one cylinder do not share a seam ruling")),
                    },
                };
                let (Some(ui), Some(uj)) = (l.get(i), l.get(j)) else { return Err(fail("edge")) };
                let (vp, vq) = asm.ends(ui).ok_or_else(|| fail("edge"))?;
                let (vr, vs) = asm.ends(uj).ok_or_else(|| fail("edge"))?;
                let pt = |v: u32| asm.point(v).ok_or_else(|| fail("vertex"));
                let (p, pq, r, ps) = (pt(vp)?, pt(vq)?, pt(vr)?, pt(vs)?);
                let (ax, centre) = (Vec3::from(w.axis), |x: Vec3| Vec3::from(w.centre_at(arr(x))));
                let (c1, c2) = (centre(p), centre(r));
                if known.is_none() {
                    kept_seams.push((w, r));
                }
                let (x_axis, y_axis) = w.frame_at(arr(r));
                seams.insert(fi, Surface::Cylinder { frame: Frame { origin: w.origin, x_axis, y_axis }, radius: w.radius });
                let by = efaces.get(&ui.edge).and_then(|fs| fs.iter().find(|x| del.contains(x)).copied());
                let out = by.and_then(outward).ok_or_else(|| fail(format!("face {fi}: the gap over it is not flat")))?;
                let top = shared.arc(&mut asm, p, ps, c1, ax, out)?;
                let bottom = shared.arc(&mut asm, r, pq, c2, ax, out)?;
                // Every use's pcurve is made again on the face's new form (the record's pcurves
                // are on its old, narrower one).
                let mut edges = Vec::with_capacity(l.len() + 2);
                for (k, u) in l.iter().enumerate() {
                    if k == i {
                        edges.push(top.clone());
                        edges.push(AUse { edge: uj.edge, forward: !uj.forward, given: None });
                        edges.push(bottom.clone());
                    } else if !gap_edge(u.edge) && seam_of(l, u.edge) {
                        continue;
                    } else {
                        edges.push(AUse { given: None, ..u.clone() });
                    }
                }
                if let Some(d) = by {
                    closed_by.entry(top.edge).or_insert(d);
                    closed_by.entry(bottom.edge).or_insert(d);
                }
                loops.push(edges);
                continue;
            }
            if gaps == l.len() {
                // A hole or boss footprint disappears with its walls. A face ringed by rounds does
                // not: its boundary moves back to the remaining planes' intersections (#1557).
                if !l.iter().any(|u| corner_moves(&asm, &moved, u)) {
                    continue;
                }
                let mut boundary = Vec::new();
                for u in l {
                    let (a, b) = asm.ends(u).ok_or_else(|| fail("edge"))?;
                    let (Some(pa), Some(pb)) = (moved.get(&a).copied(), moved.get(&b).copied()) else {
                        return Err(fail(format!("face {fi} has a closed gap boundary that cannot be restored completely")));
                    };
                    if pa.dist(pb) > q * 10.0 {
                        let restored = shared.line(&mut asm, pa, pb)?;
                        asm.piece(restored.edge, u.edge);
                        boundary.push(restored);
                    }
                }
                if !boundary.is_empty() {
                    loops.push(boundary);
                }
                continue;
            }
            // Start after a gap stretch so stretches don't wrap around.
            let m = l.len();
            let is_gap = |k: usize| l.get(k).is_some_and(|u| gap_edge(u.edge));
            let start = (0..m).find(|i| is_gap((i + m - 1) % m) && !is_gap(*i)).unwrap_or(0);
            let mut edges: Vec<AUse> = Vec::new();
            let mut pending: Option<Vec<Vec3>> = None;
            let mut pending_by: Option<usize> = None;
            for k in 0..m {
                let Some(u) = l.get((start + k) % m) else { continue };
                let (va, vb) = asm.ends(u).ok_or_else(|| fail("edge"))?;
                let (a, b) = (position(&asm, &moved, va)?, position(&asm, &moved, vb)?);
                if gap_edge(u.edge) {
                    // A corner that stays where a cone's corner slides away from it along the gap
                    // (a countersink's foot) reaches up to that corner on this plane.
                    let slid = |v: u32| -> Vec<Vec3> {
                        let on_face = |c: &Vec3| match (planes.get(&fi), cones.get(&fi), movers.get(&fi)) {
                            (Some(pl), _, _) => on_plane(*c, *pl, size * 1e-6),
                            (_, Some(k), _) => k.on_wall(*c, size * 1e-6),
                            (_, _, Some(w)) => mitred.contains_key(&fi) && w.on_wall(arr(*c), size * 1e-6),
                            _ => false,
                        };
                        slides.get(&v).into_iter().flatten().copied().filter(on_face).collect()
                    };
                    let stretch = pending.get_or_insert_with(Vec::new);
                    if !dropped.contains(&va) {
                        stretch.push(a);
                    }
                    stretch.extend(slid(va));
                    stretch.extend(slid(vb).into_iter().rev());
                    if !dropped.contains(&vb) {
                        stretch.push(b);
                    }
                    pending_by = pending_by.or_else(|| efaces.get(&u.edge).and_then(|fs| fs.iter().find(|x| del.contains(x)).copied()));
                    continue;
                }
                if let Some(p) = pending.take() {
                    let by = pending_by.take();
                    for line in
                        closing(&mut shared, &mut asm, p, a, planes.get(&fi).copied(), by.and_then(outward), &wraps, &planes, &cones, &mitred)?
                    {
                        if let Some(d) = by {
                            closed_by.entry(line.edge).or_insert(d);
                        }
                        edges.push(line);
                    }
                }
                if !corner_moves(&asm, &moved, u) {
                    edges.push(u.clone());
                } else if matches!(asm.edges.get(u.edge as usize).map(|e| &e.curve), Some(Curve::Line { .. })) {
                    if a.dist(b) > q * 10.0 {
                        let stretched = shared.line(&mut asm, a, b)?;
                        asm.piece(stretched.edge, u.edge);
                        edges.push(stretched);
                    }
                } else if a.dist(b) <= q * 10.0 {
                    // Collapsed to a point: nothing to stretch, as for a line.
                } else if let Some(w) = efaces.get(&u.edge).and_then(|fs| fs.iter().find_map(|f| movers.get(f))).copied()
                    && let Some((c, out)) = round_stretch(&asm, &w, u.edge, a, b, size * 1e-6)
                {
                    // It stretches round the moving cylinder it lies on: this face, or the one
                    // across the edge (a cap's rim goes with the shaft's).
                    let stretched = shared.arc(&mut asm, a, b, c, Vec3::from(w.axis), out)?;
                    asm.piece(stretched.edge, u.edge);
                    edges.push(stretched);
                } else if let Some(k) = efaces.get(&u.edge).and_then(|fs| fs.iter().find_map(|f| cones.get(f))).copied()
                    && let Some((c, out)) = cone_stretch(&asm, &k, u.edge, a, b, size * 1e-6)
                {
                    // It stretches round the cone it lies on, as round a cylinder.
                    let stretched = shared.arc(&mut asm, a, b, c, k.axis, out)?;
                    asm.piece(stretched.edge, u.edge);
                    edges.push(stretched);
                } else {
                    return Err(fail(format!("face {fi} has a curved edge that would have to stretch")));
                }
            }
            // A gap stretch at the end closes back to the first edge.
            if let (Some(p), Some(first)) = (pending, edges.first()) {
                let (v0, _) = asm.ends(first).ok_or_else(|| fail("edge"))?;
                let a = asm.point(v0).ok_or_else(|| fail("vertex"))?;
                for line in
                    closing(&mut shared, &mut asm, p, a, planes.get(&fi).copied(), pending_by.and_then(outward), &wraps, &planes, &cones, &mitred)?
                {
                    if let Some(d) = pending_by {
                        closed_by.entry(line.edge).or_insert(d);
                    }
                    edges.push(line);
                }
            }
            if edges.is_empty() {
                return Err(loses_its_boundary(body, rec, del, fi));
            }
            loops.push(edges);
        }
        if loops.is_empty() {
            return Err(loses_its_boundary(body, rec, del, fi));
        }
        // A moving cylinder's straight edges (the closing ones included) stay rulings: Gap::new
        // took it only if they do.
        if let Some(w) = movers.get(&fi) {
            for u in loops.iter().flatten() {
                let Some((va, vb)) = asm.ends(u) else { return Err(fail("edge")) };
                let (Some(a), Some(b)) = (asm.point(va), asm.point(vb)) else { return Err(fail("vertex")) };
                if matches!(asm.edges.get(u.edge as usize).map(|e| &e.curve), Some(Curve::Line { .. }))
                    && a.dist(b) > q * 10.0
                    && !w.runs_along_axis(arr(a), arr(b), size * 1e-6)
                {
                    return Err(fail(format!("face {fi} ({}): a straight edge on it would leave its surface", surface_kind(rec, fi))));
                }
            }
        }
        if let Some(k) = cones.get(&fi) {
            for u in loops.iter().flatten() {
                let Some((va, vb)) = asm.ends(u) else { return Err(fail("edge")) };
                let (Some(a), Some(b)) = (asm.point(va), asm.point(vb)) else { return Err(fail("vertex")) };
                if matches!(asm.edges.get(u.edge as usize).map(|e| &e.curve), Some(Curve::Line { .. }))
                    && a.dist(b) > q * 10.0
                    && !k.ruling(a, b, size * 1e-6)
                {
                    return Err(fail(format!("face {fi} ({}): a straight edge on it would leave its surface", surface_kind(rec, fi))));
                }
            }
        }
        // A curved neighbour only lost whole loops: its parameter box stands.
        let domain = if kept_whole.contains(&fi) { f.domain } else { None };
        let (nurbs, surface) = if wraps.contains_key(&fi) {
            let seam = seams.get(&fi).cloned().ok_or_else(|| fail(format!("face {fi}: its seam is not known")))?;
            (None, seam)
        } else {
            (if movers.contains_key(&fi) || cones.contains_key(&fi) { None } else { f.nurbs.clone() }, f.surface.clone())
        };
        // Stretched edges leave the old form and pcurves wrong.
        if movers.contains_key(&fi) || cones.contains_key(&fi) {
            for u in loops.iter_mut().flatten() {
                u.given = None;
            }
        }
        rebuilt.push((fi, AFace { loops, domain, nurbs, surface, ..f }));
        let mut prov = crate::record::from_face(0, fi, Change::Modified);
        for (g, _) in merged_into.iter().filter(|(_, t)| **t == fi) {
            prov.origins.extend(crate::record::from_face(0, *g, Change::Modified).origins);
        }
        history.push((fi, prov));
    }
    // After every other face: their closing edges are these faces' new outlines.
    for &fi in rebound {
        let mut face = asm.faces.get(fi).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
        let outline = planes.get(&fi).and_then(|&plane| rebound_loop(&asm, &rebuilt, &closed_by, plane, size * 1e-6));
        let (Some(outline), Some(first)) = (outline, face.loops.first_mut()) else { return Err(loses_its_boundary(body, rec, del, fi)) };
        *first = outline;
        rebuilt.push((fi, AFace { domain: None, nurbs: None, ..face }));
        history.push((fi, crate::record::from_face(0, fi, Change::Modified)));
    }
    // A wrap face's kept circles go on its new frame's form: each is relabelled as the arc
    // between its ends through its middle, and the pcurves about it are made again.
    let rims: HashMap<u32, Wrap> = rebuilt
        .iter()
        .filter_map(|(fi, f)| Some((wraps.get(fi).copied()?, f)))
        .flat_map(|(w, f)| f.loops.iter().flatten().map(move |u| (u.edge, w)))
        .filter(|(e, _)| asm.edges.get(*e as usize).is_some_and(|e| e.source.is_some() && matches!(e.curve, Curve::Circle { .. })))
        .collect();
    for (e, w) in &rims {
        let edge = asm.edges.get(*e as usize).ok_or_else(|| fail("edge"))?;
        let [va, vb] = edge.vertices;
        let (a, b) = (asm.point(va).ok_or_else(|| fail("vertex"))?, asm.point(vb).ok_or_else(|| fail("vertex"))?);
        let [t0, t1] = edge.interval;
        let mid = solidcore_ops::eval_curve::ExactCurve::read(edge.nurbs.as_deref().unwrap_or(&edge.curve))
            .ok()
            .and_then(|ev| ev.point(0.5 * (t0 + t1)))
            .ok_or_else(|| fail("a kept circle that cannot be evaluated"))?;
        let centre = w.centre_at(arr(a));
        let arc = solidcore_ops::cylinder_circle::circle_arc_through(arr(a), arr(mid), arr(b), centre, w.axis, q * 10.0)
            .ok_or_else(|| fail("a kept circle with no side to go round"))?;
        if let Some(edge) = asm.edges.get_mut(*e as usize) {
            edge.curve = Curve::Circle { frame: Frame { origin: centre, x_axis: arc.x_axis, y_axis: arc.y_axis }, radius: arc.radius };
            edge.nurbs = None;
            edge.interval = [0.0, arc.sweep];
        }
    }
    for u in rebuilt
        .iter_mut()
        .flat_map(|(_, f)| f.loops.iter_mut().flatten())
        .chain(asm.faces.iter_mut().flatten().flat_map(|f| f.loops.iter_mut().flatten()))
    {
        if rims.contains_key(&u.edge) {
            u.given = None;
        }
    }
    // A stretched cone stays a cone, on its NURBS form over its new boundary. A circle new on it
    // carries its own form, for the planes beside it; every use on the cone brings its pcurve on
    // the cone's form, as its section edge has no closed form there.
    for (fi, face) in rebuilt.iter_mut() {
        // So does a stretched cylinder that gained a plane's section (its pcurve no line).
        let sectioned = mitred.contains_key(fi)
            && face
                .loops
                .iter()
                .flatten()
                .any(|u| asm.edges.get(u.edge as usize).is_some_and(|e| e.source.is_none() && matches!(e.curve, Curve::RationalSpline { .. })));
        if !cones.contains_key(fi) && !sectioned {
            continue;
        }
        form_on_new_boundary(&mut asm, rec, *fi, face, sectioned, None, size)?;
    }
    for &fi in del {
        if let Some(slot) = asm.faces.get_mut(fi) {
            *slot = None;
        }
    }
    for (fi, face) in rebuilt {
        if let Some(slot) = asm.faces.get_mut(fi) {
            *slot = Some(face);
        }
    }
    let fallback = del.first().copied().unwrap_or(0);
    fill_on_planes(&mut asm, &planes, size * 1e-6, &mut history, &closed_by, fallback)?;
    hold_end_vertices(&mut asm);
    history.sort_by_key(|(fi, _)| *fi);
    let finished = asm.finish().map_err(|e| {
        log::debug!("delete_faces assembly finish failed: {e}");
        fail(OPEN_GAP)
    })?;
    let healed = crate::assemble::body_with_history(finished, &asm, body, history.into_iter().map(|(_, h)| h).collect())?;
    let walls = neighbours.iter().all(|f| planes.contains_key(f)).then_some(&planes);
    Ok(confirm_planar_heal(body, rec, del, walls, healed))
}

/// Puts stretched cone or cylinder face `fi` on a NURBS form over its new boundary, each use with
/// its pcurve on that form. A circle new on it carries its own form, for the planes beside it.
/// `sectioned`: a cylinder that gained a plane's section. With `fine` (a chamfer run's heal), an
/// edge the heal made has its pcurve within that where it is less than the edge's own tolerance (at
/// the loose one a part from another system came in with, the pcurve of a section is a polyline of
/// few, kinked pieces), and a face whose every edge is new is taken. Without, such a face is
/// refused: the planar heal leaves it to fillet removal.
#[allow(clippy::too_many_arguments)]
fn form_on_new_boundary(asm: &mut Assembly, rec: &Brep, fi: usize, face: &mut AFace, sectioned: bool, fine: Option<f64>, size: f64) -> Result<()> {
    let q = size * 1e-7;
    let no_form = || fail(format!("face {fi} ({}): no NURBS form over its new boundary", surface_kind(rec, fi)));
    let frame = solidcraft_kernel_services::brep::form::frame_of(&face.surface).ok_or_else(no_form)?;
    for u in face.loops.iter().flatten() {
        let edge = asm.edges.get_mut(u.edge as usize).ok_or_else(|| fail("edge"))?;
        if edge.nurbs.is_none()
            && edge.source.is_none()
            && matches!(edge.curve, Curve::Circle { .. })
            && let Some((label, _, Some((nurbs, interval)))) =
                solidcraft_kernel_services::brep::form::edge(&edge.curve, edge.interval, [&frame], q * 10.0)
        {
            edge.curve = label;
            edge.nurbs = Some(nurbs.into());
            edge.interval = interval;
        }
    }
    let boundary: Vec<Vec<(&Curve, [f64; 2], bool)>> = face
        .loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|u| {
                    let e = asm.edges.get(u.edge as usize)?;
                    let iv = solidcore_ops::label::curve_interval(&e.curve, e.nurbs.as_deref(), e.interval).unwrap_or(e.interval);
                    Some((&e.curve, iv, u.forward))
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| fail("edge"))?;
    // The face's tolerance: its edges' and the healer's.
    let reach = face.loops.iter().flatten().filter_map(|u| asm.edges.get(u.edge as usize)).map(|e| e.tolerance).fold(q, f64::max);
    let extent = solidcore_ops::eval_surface::extent(&face.surface, &boundary, reach).ok().flatten().ok_or_else(no_form)?;
    // A face reaching a quarter's end within the edges' tolerance ends its form there: an
    // unused quarter of exact cylinder past it would be extended round the back of the
    // cylinder by the next heal that extends this face (its second meeting with a round
    // beside it then leaves that heal's patch open).
    let (nurbs, domain) = if sectioned {
        solidcraft_kernel_services::brep::form::surface_on_own_arcs(&face.surface, extent, q * 10.0)
    } else {
        solidcraft_kernel_services::brep::form::surface(&face.surface, extent)
    }
    .ok_or_else(no_form)?;
    let on = solidcraft_kernel_services::brep::eval::SurfaceEval::new(&nurbs).map_err(|_| no_form())?;
    // The cone's old form may run the other way round: which side of the new one is out, by
    // the old face's outward normal at a point of its boundary.
    let outward = {
        let old = asm.faces.get(fi).and_then(Option::as_ref).ok_or_else(no_form)?;
        let old_on = solidcraft_kernel_services::brep::eval::SurfaceEval::new(old.nurbs.as_deref().unwrap_or(&old.surface)).map_err(|_| no_form())?;
        // where every edge is new, a point of the old boundary, which the new face holds too
        let kept = |f: &AFace| f.loops.iter().flatten().filter_map(|u| asm.edges.get(u.edge as usize)).find(|e| e.source.is_some());
        let e = kept(face).or_else(|| fine.and_then(|_| kept(old))).ok_or_else(no_form)?;
        let ev = solidcraft_kernel_services::brep::eval::CurveEval::new(e.nurbs.as_deref().unwrap_or(&e.curve)).map_err(|_| no_form())?;
        let p = ev.point(0.5 * (e.interval[0] + e.interval[1])).ok_or_else(no_form)?;
        let partials = |s: &solidcraft_kernel_services::brep::eval::SurfaceEval| {
            let uv = s.project(p, None, size * 1e-6)?;
            let (_, su, sv) = s.derivs(uv[0], uv[1])?;
            Some((su, sv))
        };
        let ((su, sv), (tu, tv)) = (partials(&old_on).ok_or_else(no_form)?, partials(&on).ok_or_else(no_form)?);
        cone::same_natural_side(su, sv, tu, tv) == old.natural_out
    };
    face.natural_out = outward;
    for u in face.loops.iter_mut().flatten() {
        let e = asm.edges.get(u.edge as usize).ok_or_else(|| fail("edge"))?;
        // every point of the pcurve proved within the tolerance the edge stores (the one a
        // checker reads it at), never a looser one
        let within = fine.filter(|_| e.source.is_none()).map_or(e.tolerance, |fine| e.tolerance.min(fine));
        let form = e.nurbs.as_deref().unwrap_or(&e.curve);
        let pcurve = solidcore_ops::cone_gap::proved_pcurve(&nurbs, domain, form, e.interval, within)
            .map_err(|e| fail(format!("face {fi} ({}): {e}", surface_kind(rec, fi))))?
            .ok_or_else(|| fail(format!("face {fi} ({}): an edge on it has no pcurve proved on it", surface_kind(rec, fi))))?;
        u.given = Some(pcurve.into());
    }
    face.nurbs = Some(nurbs.into());
    face.domain = Some(domain);
    Ok(())
}

/// Give each edge the heal made (a stretched edge, a closing edge) the tolerance of its end
/// vertices where theirs is the looser: the record's tolerance model, as a patch's
/// (`fill::hold_gap`). A kept vertex of faces that meet within their tolerance, not exactly (a
/// part joined 2e-5 mm off a box's side, its vertices and edges holding that gap, #34472), lies
/// off the planes beside it by up to that gap; an edge the heal draws from it starts there, and
/// at the assembly's tolerance alone it would not lie on those planes (its pcurve refused, the
/// gap left open). An edge never holds more than its vertices do, so it takes theirs.
fn hold_end_vertices(asm: &mut Assembly) {
    let Assembly { edges, vertices, .. } = asm;
    for e in edges.iter_mut().filter(|e| e.source.is_none()) {
        e.tolerance = e.vertices.iter().filter_map(|v| vertices.get(*v as usize)).map(|v| v.tolerance).fold(e.tolerance, f64::max);
    }
}

/// Where gap vertex `v` (at `p`) of planar neighbour `f` goes when it ends a free straight edge
/// of `f` (an edge of no other face, so only on a sheet): the nearest point near the gap where
/// that edge's line meets the plane of another of the faces `beside` its gap.
#[allow(clippy::too_many_arguments)]
fn free_end(
    asm: &Assembly,
    efaces: &HashMap<u32, Vec<usize>>,
    planes: &HashMap<usize, (Vec3, f64)>,
    beside: &BTreeSet<usize>,
    f: usize,
    v: u32,
    p: Vec3,
    near_gap: Aabb3,
    size: f64,
) -> Option<Vec3> {
    planes.get(&f)?;
    let face = asm.faces.get(f)?.as_ref()?;
    let others: Vec<([f64; 3], f64)> = beside.iter().filter(|g| **g != f).filter_map(|g| planes.get(g)).map(|&(n, d)| (arr(n), d)).collect();
    let mut best: Option<(f64, Vec3)> = None;
    for u in face.loops.iter().flatten() {
        let free = efaces.get(&u.edge).is_some_and(|fs| fs.len() == 1);
        let straight = matches!(asm.edges.get(u.edge as usize).map(|e| &e.curve), Some(Curve::Line { .. }));
        let Some((a, b)) = asm.ends(u) else { continue };
        let far = if a == v {
            b
        } else if b == v {
            a
        } else {
            continue;
        };
        let Some(q) = asm.point(far) else { continue };
        if !free || !straight {
            continue;
        }
        // where the edge's line meets the other neighbours' planes, measured from `p` (solidcore)
        for (gap, x) in solidcore_ops::cap::line_planes_points(arr(p), arr(q), &others, size * 1e-9) {
            let x = Vec3::from(x);
            if near_gap.contains(x) && best.is_none_or(|(g, _)| gap < g) {
                best = Some((gap, x));
            }
        }
    }
    best.map(|(_, x)| x)
}

fn on_gap(efaces: &HashMap<u32, Vec<usize>>, del: &BTreeSet<usize>, e: u32) -> bool {
    efaces.get(&e).is_some_and(|fs| fs.iter().any(|x| del.contains(x)))
}

/// Per vertex of a deleted face, the faces that stay beside its gap: the deleted faces of `del`
/// that hang together at their corners make one gap, and every other face at one of those corners
/// is beside it. The corners of one gap share its set. `vfaces` are the faces at each vertex, `n`
/// the number of faces.
fn beside_gaps(n: usize, vfaces: &HashMap<u32, Vec<usize>>, del: &BTreeSet<usize>) -> HashMap<u32, std::rc::Rc<BTreeSet<usize>>> {
    let gaps = gaps_of(n, vfaces, del);
    let of: HashMap<u32, usize> = vfaces.iter().filter_map(|(v, fs)| Some((*v, *gaps.get(*fs.iter().find(|f| del.contains(f))?)?))).collect();
    let mut beside: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for (v, gap) in &of {
        beside.entry(*gap).or_default().extend(vfaces.get(v).into_iter().flatten().filter(|f| !del.contains(f)));
    }
    let beside: HashMap<usize, std::rc::Rc<BTreeSet<usize>>> = beside.into_iter().map(|(gap, faces)| (gap, std::rc::Rc::new(faces))).collect();
    of.into_iter().filter_map(|(v, gap)| Some((v, std::rc::Rc::clone(beside.get(&gap)?)))).collect()
}

/// Per face, the gap it is in where it is one of `del`, as [`beside_gaps`] tells them apart: a face
/// of that gap, the same for all of its faces.
fn gaps_of(n: usize, vfaces: &HashMap<u32, Vec<usize>>, del: &BTreeSet<usize>) -> Vec<usize> {
    let mut gaps: Vec<usize> = (0..n).collect();
    for fs in vfaces.values() {
        let deleted: Vec<usize> = fs.iter().copied().filter(|f| del.contains(f)).collect();
        for pair in deleted.windows(2) {
            let [a, b] = pair[..] else { continue };
            let (a, b) = (crate::heal::find(&mut gaps, a), crate::heal::find(&mut gaps, b));
            if let Some(root) = gaps.get_mut(a) {
                *root = b;
            }
        }
    }
    (0..n).map(|f| crate::heal::find(&mut gaps, f)).collect()
}

/// The straight edges [`heal`] closes mover loop `l`'s gap stretches with, between the moved
/// corners. `None` where a loop that is all gap would be restored with a corner that stays.
#[allow(clippy::too_many_arguments)]
fn mover_closing(
    asm: &Assembly,
    efaces: &HashMap<u32, Vec<usize>>,
    del: &BTreeSet<usize>,
    moved: &HashMap<u32, Vec3>,
    dropped: &HashSet<u32>,
    slid: &dyn Fn(u32) -> Vec<Vec3>,
    l: &[AUse],
    q: f64,
) -> Option<Vec<(Vec3, Vec3)>> {
    let m = l.len();
    let is_gap = |k: usize| l.get(k % m).is_some_and(|u| on_gap(efaces, del, u.edge));
    let gaps = (0..m).filter(|k| is_gap(*k)).count();
    if gaps == 0 || (gaps == m && !l.iter().any(|u| corner_moves(asm, moved, u))) {
        return Some(Vec::new());
    }
    if gaps == m {
        return l.iter().map(|u| asm.ends(u).and_then(|(a, b)| Some((*moved.get(&a)?, *moved.get(&b)?)))).collect();
    }
    let start = (0..m).find(|i| is_gap(i + m - 1) && !is_gap(*i))?;
    let mut lines = Vec::new();
    let mut pending: Vec<Vec3> = Vec::new();
    // One past the end comes back to the first edge, where the last stretch closes.
    for k in start..=start + m {
        let (va, vb) = asm.ends(l.get(k % m)?)?;
        let (a, b) = (position(asm, moved, va).ok()?, position(asm, moved, vb).ok()?);
        if is_gap(k) {
            pending.extend((!dropped.contains(&va)).then_some(a));
            pending.extend(slid(va));
            pending.extend(slid(vb).into_iter().rev());
            pending.extend((!dropped.contains(&vb)).then_some(b));
        } else if !pending.is_empty() {
            lines.extend(close(std::mem::take(&mut pending), a, q));
        }
    }
    Some(lines)
}

/// The centre and outward side of a curved edge `edge` of mover `w` that runs round its cylinder
/// from `a` to `b`, from five samples of the edge (on its NURBS form when it has one).
fn round_stretch(asm: &Assembly, w: &Wrap, edge: u32, a: Vec3, b: Vec3, tol: f64) -> Option<(Vec3, Vec3)> {
    let e = asm.edges.get(edge as usize)?;
    let ev = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_deref().unwrap_or(&e.curve)).ok()?;
    let [t0, t1] = e.interval;
    let pts: Vec<[f64; 3]> = (0..=4).map(|i| ev.point(t0 + (t1 - t0) * f64::from(i) / 4.0).map(arr)).collect::<Option<_>>()?;
    let (c, out) = w.round_side(&pts, arr(a), arr(b), tol)?;
    Some((Vec3::from(c), Vec3::from(out)))
}

/// The centre and outward side of a curved edge `edge` of cone `k` that runs round it from `a` to
/// `b`, from five samples of the edge, as [`round_stretch`] for a cylinder.
fn cone_stretch(asm: &Assembly, k: &Cone, edge: u32, a: Vec3, b: Vec3, tol: f64) -> Option<(Vec3, Vec3)> {
    let e = asm.edges.get(edge as usize)?;
    let ev = solidcraft_kernel_services::brep::eval::CurveEval::new(e.nurbs.as_deref().unwrap_or(&e.curve)).ok()?;
    let [t0, t1] = e.interval;
    let pts: Vec<Vec3> = (0..=4).map(|i| ev.point(t0 + (t1 - t0) * f64::from(i) / 4.0)).collect::<Option<_>>()?;
    k.round_side(&pts, a, b, tol)
}

/// The neighbours of the chosen faces, classified before the healer runs; a boolean's split
/// cylinder is merged back where it closes round ([`Gap::merged_into`]). Planes extend, a cylinder
/// closes round (`wraps`), loses whole loops (`kept_whole`) or moves its corners (`movers`) when
/// they and its stretched edges fit. Any other curved neighbour goes to fillet removal.
struct Gap {
    asm: Assembly,
    efaces: HashMap<u32, Vec<usize>>,
    neighbours: BTreeSet<usize>,
    planes: HashMap<usize, (Vec3, f64)>,
    kept_whole: HashSet<usize>,
    wraps: BTreeMap<usize, Wrap>,
    movers: BTreeMap<usize, Wrap>,
    /// Cones that stretch across the gap as movers do ([`cone`]).
    cones: BTreeMap<usize, Cone>,
    /// Movers mitred to a deleted round: a curved gap edge of theirs is the round's. Where the
    /// round goes they stretch past the mitre to the planes it ran along, which cut them at a
    /// slant: their closing edges there are those planes' sections of them.
    mitred: BTreeMap<usize, Wrap>,
    /// Where each gap vertex goes: a corner on all of its remaining planes, of those the faces beside
    /// its own gap make ([`beside_gaps`]): the nearest, or the one beside the rounds ([`Corners`]).
    moved: HashMap<u32, Vec3>,
    /// Whether a gap vertex goes elsewhere than to the nearest corner.
    off_nearest: bool,
    /// For a gap corner that stays, where the corners at the other end of its gap edges along a
    /// stretching cone go: a plane's closing edge from it reaches up to them.
    slides: HashMap<u32, Vec<Vec3>>,
    /// Corners on a single neighbour with no corner to go to (a V notch's apex).
    dropped: HashSet<u32>,
    /// Faces merged away, each to the face it joined.
    merged_into: HashMap<usize, usize>,
    /// Curved neighbours at a corner the healer cannot move, or whose corner or stretched edge
    /// fails: they go to fillet removal.
    untaken: HashSet<usize>,
    /// A deleted face with a corner on a face the healer does not classify: the healer
    /// refuses it, after main's feature heals have had their turn.
    stuck: Option<usize>,
}

/// Which corner a gap vertex goes to where several lie on all of its remaining planes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Corners {
    /// The nearest.
    Nearest,
    /// The one where the faces on either side of the deleted rounds meet ([`flanks`]), the nearest
    /// where that names none. Only for a pick of rounds ([`heal_to_flanks`]).
    Flanks,
}

/// Per vertex on the outline of a flat neighbour, that face and the faces its outline runs along
/// before and after the vertex once the deleted rounds are gone: the face across a kept edge, or
/// the face on the far side of a deleted round ([`far_side`]). An edge along a deleted round with
/// no such side (a corner patch, a round's end) shrinks to the corner of the two sides around it,
/// so it is passed over. The three faces meet at the vertex's sharp corner.
fn flanks(
    asm: &Assembly,
    efaces: &HashMap<u32, Vec<usize>>,
    del: &BTreeSet<usize>,
    neighbours: &BTreeSet<usize>,
    planes: &HashMap<usize, (Vec3, f64)>,
) -> HashMap<u32, Vec<[usize; 3]>> {
    let mut found: HashMap<u32, Vec<[usize; 3]>> = HashMap::new();
    for f in neighbours.iter().copied().filter(|f| planes.contains_key(f)) {
        let Some(face) = asm.faces.get(f).and_then(Option::as_ref) else { continue };
        let mut across: HashMap<usize, Option<usize>> = HashMap::new();
        for l in &face.loops {
            // The sides in loop order, each with the index of its edge.
            let mut sides: Vec<(usize, usize)> = Vec::new();
            for (k, u) in l.iter().enumerate() {
                let Some(fs) = efaces.get(&u.edge) else { continue };
                let side = match fs.iter().find(|g| del.contains(g)) {
                    Some(&d) => *across.entry(d).or_insert_with(|| far_side(asm, efaces, del, d, f)),
                    None => fs.iter().copied().find(|g| *g != f),
                };
                sides.extend(side.map(|g| (k, g)));
            }
            for (k, u) in l.iter().enumerate() {
                let Some((v, _)) = asm.ends(u) else { continue };
                // The loop is closed: past its last side comes the first.
                let i = sides.partition_point(|(j, _)| *j < k);
                let after = sides.get(i).or(sides.first());
                let before = i.checked_sub(1).and_then(|i| sides.get(i)).or(sides.last());
                if let (Some(&(_, a)), Some(&(_, b))) = (before, after)
                    && a != b
                {
                    found.entry(v).or_default().push([f, a, b]);
                }
            }
        }
    }
    found
}

/// The kept face on the far side of deleted round `d` from its neighbour `f`: the one face across
/// `d`'s edges that touch no edge it shares with `f`. That is a round's other support where `f` is
/// one of the two (its ends touch both); a flat face between two others reads the same, so only a
/// pick of rounds asks ([`all_rounds`]). `None` where there is none or more than one, or it is
/// deleted too.
fn far_side(asm: &Assembly, efaces: &HashMap<u32, Vec<usize>>, del: &BTreeSet<usize>, d: usize, f: usize) -> Option<usize> {
    let [l] = &asm.faces.get(d)?.as_ref()?.loops[..] else { return None };
    let across = |u: &AUse| efaces.get(&u.edge).and_then(|fs| fs.iter().copied().find(|g| *g != d));
    let near: HashSet<u32> = l.iter().filter(|u| across(u) == Some(f)).filter_map(|u| asm.ends(u)).flat_map(|(a, b)| [a, b]).collect();
    let far: BTreeSet<Option<usize>> =
        l.iter().filter(|u| asm.ends(u).is_some_and(|(a, b)| !near.contains(&a) && !near.contains(&b))).map(across).collect();
    let mut far = far.into_iter();
    match (far.next(), far.next()) {
        (Some(Some(g)), None) if !del.contains(&g) => Some(g),
        _ => None,
    }
}

/// Which corners a gap may close on, where the pick leaves several gaps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gaps {
    /// Those of the faces beside it ([`beside_gaps`]).
    Apart,
    /// Those of the faces beside any of them. Only to tell what the pick leaves nothing of.
    Together,
}

impl Gap {
    /// The gap closed at the nearest corners.
    fn new(rec: &Brep, del: &BTreeSet<usize>, size: f64, body: &Body) -> Result<Gap> {
        Gap::solve(rec, del, size, body, Corners::Nearest, Gaps::Apart)
    }

    fn solve(rec: &Brep, del: &BTreeSet<usize>, size: f64, body: &Body, pick: Corners, gaps: Gaps) -> Result<Gap> {
        let mut asm = Assembly::keeping_vertex_loops(rec)?;
        // Edge and vertex → faces.
        let mut efaces: HashMap<u32, Vec<usize>> = HashMap::new();
        let mut vfaces: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, f) in asm.faces.iter().enumerate() {
            for u in f.iter().flat_map(|f| &f.loops).flatten() {
                let l = efaces.entry(u.edge).or_default();
                if !l.contains(&i) {
                    l.push(i);
                }
                let (a, b) = asm.ends(u).ok_or_else(|| fail("edge"))?;
                for v in [a, b] {
                    let l = vfaces.entry(v).or_default();
                    if !l.contains(&i) {
                        l.push(i);
                    }
                }
            }
        }
        // A boolean can leave one cylinder as two faces; merged, it can close round as one, and
        // only where the joined loop does. A user's split (Split Face) must stay, so a body with
        // splits, or regularization-protected, is not merged.
        let mut merged_into: HashMap<usize, usize> = HashMap::new();
        if !body.regularization_protected && body.split_lines().is_none() {
            let gap_e = |e: &u32| efaces.get(e).is_some_and(|fs| fs.iter().any(|x| del.contains(x)));
            let near: BTreeSet<usize> =
                efaces.values().filter(|fs| fs.iter().any(|f| del.contains(f))).flatten().copied().filter(|f| !del.contains(f)).collect();
            let cyls: Vec<(usize, Vec3, Vec3, f64)> = near
                .iter()
                .filter_map(|&f| match surf_of(rec, f) {
                    Some(Surf::Cylinder { o, a, r, .. }) => Some((f, o, a, r)),
                    _ => None,
                })
                .collect();
            let tol = size * 1e-6;
            let mut joins: Vec<(usize, usize, AFace)> = Vec::new();
            for (k, &(f, o, a, r)) in cyls.iter().enumerate() {
                let w = Wrap { origin: arr(o), axis: arr(a), radius: r };
                for &(g, og, ag, rg) in cyls.iter().skip(k + 1) {
                    if !w.same_cylinder(&Wrap { origin: arr(og), axis: arr(ag), radius: rg }, tol)
                        || joins.iter().any(|(x, y, _)| [*x, *y].iter().any(|z| *z == f || *z == g))
                    {
                        continue;
                    }
                    let (Some(ff), Some(gg)) = (asm.faces.get(f).and_then(Option::as_ref), asm.faces.get(g).and_then(Option::as_ref)) else {
                        continue;
                    };
                    let ([lf], [lg]) = (&ff.loops[..], &gg.loops[..]) else { continue };
                    let Some(e) = lf.iter().map(|u| u.edge).find(|e| lg.iter().any(|x| x.edge == *e) && !gap_e(e)) else { continue };
                    let Some(joined) = splice(lf, lg, e) else { continue };
                    if !wraps_loops(&asm, rec, &efaces, del, std::slice::from_ref(&joined), &w, tol) {
                        continue;
                    }
                    let joined: Vec<AUse> = joined.into_iter().map(|u| AUse { given: None, ..u }).collect();
                    joins.push((f, g, AFace { loops: vec![joined], nurbs: None, domain: None, ..ff.clone() }));
                }
            }
            for (f, g, face) in joins {
                if let Some(slot) = asm.faces.get_mut(f) {
                    *slot = Some(face);
                }
                if let Some(slot) = asm.faces.get_mut(g) {
                    *slot = None;
                }
                merged_into.insert(g, f);
            }
            for fs in efaces.values_mut().chain(vfaces.values_mut()) {
                for x in fs.iter_mut() {
                    if let Some(&t) = merged_into.get(x) {
                        *x = t;
                    }
                }
                fs.sort_unstable();
                fs.dedup();
            }
        }
        let gap_edge = |e: u32| on_gap(&efaces, del, e);
        // Neighbours: faces sharing an edge with a deleted face.
        let mut neighbours: BTreeSet<usize> = BTreeSet::new();
        for fs in efaces.values() {
            if fs.iter().any(|f| del.contains(f)) {
                neighbours.extend(fs.iter().filter(|f| !del.contains(f)));
            }
        }
        if neighbours.is_empty() {
            return Err(fail("the faces don't border the rest of the body"));
        }
        let wraps_round = |f: usize, w: &Wrap| {
            asm.faces.get(f).and_then(Option::as_ref).is_some_and(|face| wraps_loops(&asm, rec, &efaces, del, &face.loops, w, size * 1e-6))
        };
        let loses_whole_loops = |f: usize| {
            asm.faces
                .get(f)
                .and_then(Option::as_ref)
                .is_some_and(|face| face.loops.iter().all(|l| l.iter().all(|u| gap_edge(u.edge)) || !l.iter().any(|u| gap_edge(u.edge))))
        };
        let mut planes: HashMap<usize, (Vec3, f64)> = HashMap::new();
        let mut kept_whole: HashSet<usize> = HashSet::new();
        let mut wraps: BTreeMap<usize, Wrap> = BTreeMap::new();
        let mut movers: BTreeMap<usize, Wrap> = BTreeMap::new();
        let mut cones: BTreeMap<usize, Cone> = BTreeMap::new();
        for &f in &neighbours {
            match surf_of(rec, f) {
                Some(Surf::Plane { n, d }) => {
                    planes.insert(f, (n, d));
                }
                Some(Surf::Cylinder { o, a, r, .. }) => {
                    let w = Wrap { origin: arr(o), axis: arr(a), radius: r };
                    if wraps_round(f, &w) {
                        wraps.insert(f, w);
                    } else if loses_whole_loops(f) {
                        kept_whole.insert(f);
                    } else {
                        movers.insert(f, w);
                    }
                }
                _ if loses_whole_loops(f) => {
                    kept_whole.insert(f);
                }
                Some(Surf::Cone { v, a, half, .. }) => {
                    cones.insert(f, Cone { apex: v, axis: a, half });
                }
                _ => {}
            }
        }
        // The deleted faces' vertices, and the corners across the gap: three neighbour planes
        // meeting near the deleted faces, or a plane pair's line meeting a mover.
        let gap_vertices: BTreeSet<u32> = vfaces.iter().filter(|(_, fs)| fs.iter().any(|f| del.contains(f))).map(|(v, _)| *v).collect();
        let gap: Aabb3 = gap_vertices.iter().filter_map(|v| asm.point(*v)).collect();
        let near_gap = gap.inflated(gap.diagonal().max(size * 1e-3));
        let on = |p: Vec3, f: usize| {
            planes.get(&f).is_some_and(|plane| on_plane(p, *plane, size * 1e-6))
                || movers.get(&f).is_some_and(|w| w.on_wall(arr(p), size * 1e-6))
                || cones.get(&f).is_some_and(|k| k.on_wall(p, size * 1e-6))
        };
        let nb: Vec<(usize, (Vec3, f64))> = neighbours.iter().filter_map(|f| Some((*f, *planes.get(f)?))).collect();
        // Each with the three faces that meet there.
        let mut corners: Vec<(Vec3, [usize; 3])> = Vec::new();
        for (i, (fa, a)) in nb.iter().enumerate() {
            for (j, (fb, b)) in nb.iter().enumerate().skip(i + 1) {
                for (fc, c) in nb.iter().skip(j + 1) {
                    if let Some(x) = corner_of(*a, *b, *c)
                        && near_gap.contains(x)
                    {
                        corners.push((x, [*fa, *fb, *fc]));
                    }
                }
                if movers.is_empty() && cones.is_empty() {
                    continue;
                }
                // A sine, not a length: the same relative bound as the lengths' `size * 1e-6`.
                let Some((p0, u)) = solidcore_ops::cylinder_circle::plane_pair_line(arr(a.0), a.1, arr(b.0), b.1, 1e-6) else {
                    continue;
                };
                let (p0, u) = (Vec3::from(p0), Vec3::from(u));
                for (m, w) in &movers {
                    for x in w.line_hits(arr(p0), arr(u), size * 1e-6).into_iter().map(Vec3::from) {
                        if x.is_finite() && near_gap.contains(x) {
                            corners.push((x, [*fa, *fb, *m]));
                        }
                    }
                }
                for (m, k) in &cones {
                    for x in k.line_hits(p0, u, size * 1e-6) {
                        if near_gap.contains(x) {
                            corners.push((x, [*fa, *fb, *m]));
                        }
                    }
                }
            }
            // Two cones stretching towards each other across a short gap (a short slot's
            // countersink, its ends wider than the slot is long) meet before the planes beyond
            // them: where each plane crosses the plane of their meeting.
            for (i, (fk, k)) in cones.iter().enumerate() {
                for (fo, o) in cones.iter().skip(i + 1) {
                    let Some(mid) = k.meeting(o, size * 1e-6) else { continue };
                    let Some((p0, u)) = solidcore_ops::cylinder_circle::plane_pair_line(arr(a.0), a.1, arr(mid.0), mid.1, 1e-6) else {
                        continue;
                    };
                    for x in k.line_hits(Vec3::from(p0), Vec3::from(u), size * 1e-6) {
                        if near_gap.contains(x) && o.on_wall(x, size * 1e-6) {
                            corners.push((x, [*fa, *fk, *fo]));
                        }
                    }
                }
            }
        }
        // The corners (those `on_all` takes) of the gap vertex `v` is on. A pick can leave several
        // gaps apart from each other (the floor rounds of two pockets, or of the four corners where
        // walls cross). Each closes on its own, as when picked alone: a corner made by a face of
        // another gap is no corner of this one, however near it lies (the next pocket's floor, 1 mm
        // higher on the same wall planes, #38573; the next corner's wall, a wall's thickness away,
        // or the end of a round on the same cylinder, #38574).
        let mut beside = beside_gaps(rec.faces.len(), &vfaces, del);
        if gaps == Gaps::Together {
            let all: std::rc::Rc<BTreeSet<usize>> = std::rc::Rc::new(beside.values().flat_map(|own| own.iter().copied()).collect());
            beside.values_mut().for_each(|own| *own = std::rc::Rc::clone(&all));
        }
        let corners_at = |v: u32, on_all: &dyn Fn(Vec3) -> bool| -> Vec<Vec3> {
            let Some(own) = beside.get(&v) else { return Vec::new() };
            corners.iter().filter(|(c, by)| by.iter().all(|f| own.contains(f)) && on_all(*c)).map(|(c, _)| *c).collect()
        };
        let mut moved: HashMap<u32, Vec3> = HashMap::new();
        let mut dropped: HashSet<u32> = HashSet::new();
        let mut untaken: HashSet<usize> = HashSet::new();
        let mut stuck: Option<usize> = None;
        // The plane of a face that keeps a gap vertex: a neighbour's, or (a face meeting the gap
        // only at a corner) its own where it is planar.
        let kept_plane = |f: usize| -> Option<(Vec3, f64)> {
            planes.get(&f).copied().or_else(|| match surf_of(rec, f) {
                Some(Surf::Plane { n, d }) => Some((n, d)),
                _ => None,
            })
        };
        let sides = match pick {
            Corners::Nearest => HashMap::new(),
            Corners::Flanks => flanks(&asm, &efaces, del, &neighbours, &planes),
        };
        let mut off_nearest = false;
        for v in &gap_vertices {
            let Some(fs) = vfaces.get(v) else { continue };
            let keep: Vec<usize> = fs.iter().copied().filter(|x| !del.contains(x)).collect();
            if keep.is_empty() {
                continue;
            }
            if keep.len() >= 3 {
                // Three or more remaining faces hold the vertex where they meet, unless their
                // planes all run through one line (a ridge whose round is deleted at its end):
                // then it slides along that line to the corner the gap closes at, as a vertex of
                // two faces does.
                let Some(kp) = keep.iter().map(|f| kept_plane(*f)).collect::<Option<Vec<_>>>() else { continue };
                let pinned = kp
                    .iter()
                    .enumerate()
                    .any(|(i, a)| kp.iter().enumerate().skip(i + 1).any(|(j, b)| kp.iter().skip(j + 1).any(|c| corner_of(*a, *b, *c).is_some())));
                if pinned {
                    continue;
                }
                let p = asm.point(*v).ok_or_else(|| fail("vertex"))?;
                let on_all = |c: Vec3| kp.iter().all(|plane| on_plane(c, *plane, size * 1e-6));
                if let Some(c) = corners_at(*v, &on_all).into_iter().min_by(|a, b| a.dist(p).total_cmp(&b.dist(p))) {
                    moved.insert(*v, c);
                }
                continue;
            }
            // A corner of a loop that goes whole goes with it.
            if keep.iter().all(|x| kept_whole.contains(x)) {
                continue;
            }
            // A corner on a cylinder that closes round stays where it is (the arcs meet there).
            if keep.iter().any(|x| wraps.contains_key(x)) && keep.iter().all(|x| planes.contains_key(x) || wraps.contains_key(x)) {
                continue;
            }
            // A face the healer did not classify at all cannot move: main's refusal.
            if keep.iter().any(|x| {
                !(planes.contains_key(x) || movers.contains_key(x) || cones.contains_key(x) || wraps.contains_key(x) || kept_whole.contains(x))
            }) {
                stuck = stuck.or_else(|| fs.iter().find(|y| del.contains(y)).copied());
                continue;
            }
            // A corner the healer cannot move: its curved neighbours go to fillet removal.
            let stretches = |x: &usize| movers.contains_key(x) || cones.contains_key(x);
            if !keep.iter().all(|x| planes.contains_key(x) || stretches(x)) {
                untaken.extend(keep.iter().copied().filter(|x| kept_whole.contains(x) || wraps.contains_key(x) || stretches(x)));
                continue;
            }
            let p = asm.point(*v).ok_or_else(|| fail("vertex"))?;
            // A corner at the end of a sheet's free straight edge, on one plane (a round between
            // two sheets, open at its ends, #26563): it slides along that edge to where the edge
            // meets another neighbour's plane, not to a corner elsewhere on its plane.
            if let [f] = keep[..]
                && let Some(c) = beside.get(v).and_then(|own| free_end(&asm, &efaces, &planes, own, f, *v, p, near_gap, size))
            {
                moved.insert(*v, c);
                continue;
            }
            let mut fits = corners_at(*v, &|c| keep.iter().all(|x| on(c, *x)));
            // A line can cross a cone twice as far either way from a corner on it (a countersink's
            // corner between them): the corner goes the way the deleted face lay.
            if keep.iter().any(|x| cones.contains_key(x)) {
                let pts: Vec<Vec3> = fs
                    .iter()
                    .filter(|y| del.contains(y))
                    .filter_map(|y| asm.faces.get(*y).and_then(Option::as_ref))
                    .flat_map(|face| face.loops.iter().flatten())
                    .filter_map(|u| asm.ends(u).and_then(|(a, _)| asm.point(a)))
                    .collect();
                fits = cone::corners_ahead(p, &fits, &pts);
            }
            let nearest = fits.iter().copied().min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)));
            let flank = sides
                .get(v)
                .into_iter()
                .flatten()
                .filter_map(|[f, a, b]| corner_of(kept_plane(*f)?, kept_plane(*a)?, kept_plane(*b)?))
                .filter(|c| near_gap.contains(*c) && keep.iter().all(|x| on(*c, *x)))
                .min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)));
            if let Some(c) = flank.or(nearest) {
                off_nearest |= nearest.is_none_or(|n| n.dist(c) > size * 1e-6);
                moved.insert(*v, c);
            } else if keep.iter().any(stretches) {
                untaken.extend(keep.iter().copied().filter(stretches));
            } else if keep.len() == 1 {
                dropped.insert(*v);
            }
        }
        // Where a cone's gap corner slides away from a corner that stays, along the gap edge
        // between them (a countersink's ruling, its foot staying on the wall below).
        let mut slides: HashMap<u32, Vec<Vec3>> = HashMap::new();
        // So does one at the end of a mitre between a stretching cylinder and a deleted round:
        // the corner moves down to the plane the staying one is on.
        let curved = |e: &u32| !matches!(asm.edges.get(*e as usize).map(|x| &x.curve), Some(Curve::Line { .. }));
        let round = |f: &usize| del.contains(f) && matches!(surf_of(rec, *f), Some(Surf::Cylinder { .. }));
        let mitres: Vec<u32> = efaces.iter().filter(|(e, fs)| curved(e) && fs.iter().any(round)).map(|(e, _)| *e).collect();
        let mitred: BTreeMap<usize, Wrap> =
            movers.iter().filter(|(m, _)| mitres.iter().any(|e| efaces.get(e).is_some_and(|fs| fs.contains(m)))).map(|(m, w)| (*m, *w)).collect();
        let mut cone_gap_edges: Vec<u32> = efaces
            .iter()
            .filter(|(e, fs)| {
                fs.iter().any(|f| del.contains(f)) && fs.iter().any(|f| cones.contains_key(f) || (mitred.contains_key(f) && mitres.contains(e)))
            })
            .map(|(e, _)| *e)
            .collect();
        cone_gap_edges.sort_unstable();
        for e in cone_gap_edges {
            let Some(edge) = asm.edges.get(e as usize) else { continue };
            let [va, vb] = edge.vertices;
            for (stay, go) in [(va, vb), (vb, va)] {
                if moved.contains_key(&stay) || dropped.contains(&stay) {
                    continue;
                }
                let Some(&c) = moved.get(&go) else { continue };
                // Where the corner it slides to is where two cones meet, it gets there by the
                // corner where they meet on a plane at the corner that stays (the wall below).
                let tol = size * 1e-6;
                let met: Vec<&Cone> = cones.values().filter(|k| k.on_wall(c, tol)).collect();
                let stay_planes: Vec<(Vec3, f64)> = vfaces.get(&stay).into_iter().flatten().filter_map(|f| planes.get(f).copied()).collect();
                let by = match met[..] {
                    [k, o] => corners_at(stay, &|x| {
                        x.dist(c) > tol && k.on_wall(x, tol) && o.on_wall(x, tol) && stay_planes.iter().any(|pl| on_plane(x, *pl, tol))
                    })
                    .into_iter()
                    .min_by(|x, y| x.dist(c).total_cmp(&y.dist(c))),
                    _ => None,
                };
                slides.entry(stay).or_default().extend(by.into_iter().chain(std::iter::once(c)));
            }
        }
        // A mover's stretched edges must stay on it: a straight one a ruling, a curved one an arc
        // about the axis. So must the straight edges that close its gap stretches.
        let q = size * 1e-7;
        for (&m, w) in &movers {
            let Some(face) = asm.faces.get(m).and_then(Option::as_ref) else { continue };
            let slid = |v: u32| slides.get(&v).into_iter().flatten().copied().filter(|c| w.on_wall(arr(*c), size * 1e-6)).collect::<Vec<_>>();
            let closes = face.loops.iter().all(|l| {
                mover_closing(&asm, &efaces, del, &moved, &dropped, &slid, l, q).is_some_and(|lines| {
                    lines.iter().all(|(a, b)| {
                        let tol = size * 1e-6;
                        a.dist(*b) <= q * 10.0
                            || w.runs_along_axis(arr(*a), arr(*b), tol)
                            || mitred.contains_key(&m)
                                && planes.values().any(|pl| {
                                    on_plane(*a, *pl, tol) && on_plane(*b, *pl, tol) && w.plane_section(arr(pl.0), arr(*a), arr(*b), q).is_some()
                                })
                    })
                })
            });
            let fits = closes
                && face.loops.iter().flatten().filter(|u| !gap_edge(u.edge) && corner_moves(&asm, &moved, u)).all(|u| {
                    let Some((va, vb)) = asm.ends(u) else { return false };
                    let (Ok(a), Ok(b)) = (position(&asm, &moved, va), position(&asm, &moved, vb)) else { return false };
                    if a.dist(b) <= q * 10.0 {
                        return true;
                    }
                    match asm.edges.get(u.edge as usize).map(|e| &e.curve) {
                        Some(Curve::Line { .. }) => w.runs_along_axis(arr(a), arr(b), size * 1e-6),
                        _ => round_stretch(&asm, w, u.edge, a, b, size * 1e-6).is_some(),
                    }
                });
            if !fits {
                untaken.insert(m);
            }
        }
        // A stretching cone's closing edges must be rulings or a neighbour plane's section of it,
        // and its stretched curved edges circles round its axis.
        for (&m, k) in &cones {
            let Some(face) = asm.faces.get(m).and_then(Option::as_ref) else { continue };
            let tol = size * 1e-6;
            let met = |a: Vec3, b: Vec3| {
                cones
                    .values()
                    .filter_map(|o| k.meeting(o, tol))
                    .any(|pl| on_plane(a, pl, tol) && on_plane(b, pl, tol) && k.section(pl.0, a, b, q).is_some())
            };
            let section = |a: Vec3, b: Vec3| {
                met(a, b) || planes.values().any(|pl| on_plane(a, *pl, tol) && on_plane(b, *pl, tol) && k.section(pl.0, a, b, q).is_some())
            };
            let slid = |v: u32| slides.get(&v).into_iter().flatten().copied().filter(|c| k.on_wall(*c, tol)).collect::<Vec<_>>();
            let closes = face.loops.iter().all(|l| {
                mover_closing(&asm, &efaces, del, &moved, &dropped, &slid, l, q)
                    .is_some_and(|lines| lines.iter().all(|(a, b)| a.dist(*b) <= q * 10.0 || k.ruling(*a, *b, tol) || section(*a, *b)))
            });
            let fits = closes
                && face.loops.iter().flatten().filter(|u| !gap_edge(u.edge) && corner_moves(&asm, &moved, u)).all(|u| {
                    let Some((va, vb)) = asm.ends(u) else { return false };
                    let (Ok(a), Ok(b)) = (position(&asm, &moved, va), position(&asm, &moved, vb)) else { return false };
                    if a.dist(b) <= q * 10.0 {
                        return true;
                    }
                    match asm.edges.get(u.edge as usize).map(|e| &e.curve) {
                        Some(Curve::Line { .. }) => k.ruling(a, b, tol),
                        _ => cone_stretch(&asm, k, u.edge, a, b, tol).is_some(),
                    }
                });
            if !fits {
                untaken.insert(m);
            }
        }
        Ok(Gap {
            asm,
            efaces,
            neighbours,
            planes,
            kept_whole,
            wraps,
            movers,
            cones,
            mitred,
            moved,
            off_nearest,
            slides,
            dropped,
            merged_into,
            untaken,
            stuck,
        })
    }

    /// The planar neighbours the solve shrinks to nothing: every loop had three or more distinct
    /// corners and has fewer once the corners move and the dropped ones go. A loop of round edges
    /// (a counterbore's floor) has fewer to start with and never counts.
    fn emptied(&self, size: f64) -> Vec<usize> {
        let q = size * 1e-7;
        self.planes
            .keys()
            .copied()
            .filter(|f| !self.merged_into.contains_key(f))
            .filter(|&f| {
                let Some(face) = self.asm.faces.get(f).and_then(Option::as_ref) else { return false };
                !face.loops.is_empty()
                    && face.loops.iter().all(|l| {
                        let vertices = || l.iter().filter_map(|u| self.asm.ends(u)).flat_map(|(a, b)| [a, b]);
                        let before: HashSet<Key> = vertices().filter_map(|v| self.asm.point(v)).map(|p| key(p, q * 10.0)).collect();
                        let after: HashSet<Key> = vertices()
                            .filter(|v| !self.dropped.contains(v))
                            .filter_map(|v| position(&self.asm, &self.moved, v).ok())
                            .map(|p| key(p, q * 10.0))
                            .collect();
                        before.len() >= 3 && after.len() < 3
                    })
            })
            .collect::<BTreeSet<usize>>()
            .into_iter()
            .collect()
    }

    /// The planar neighbours whose whole outer loop borders faces of `del`, while their other
    /// loops stay as they are.
    fn outlines_taken(&self, del: &BTreeSet<usize>) -> BTreeSet<usize> {
        let taken = |u: &AUse| on_gap(&self.efaces, del, u.edge);
        self.neighbours
            .iter()
            .copied()
            .filter(|f| self.planes.contains_key(f) && !self.merged_into.contains_key(f))
            .filter(|&f| {
                let Some(face) = self.asm.faces.get(f).and_then(Option::as_ref) else { return false };
                let mut loops = face.loops.iter();
                loops.next().is_some_and(|outer| !outer.is_empty() && outer.iter().all(taken))
                    && loops.flatten().all(|u| !taken(u) && !corner_moves(&self.asm, &self.moved, u))
            })
            .collect()
    }

    /// Whether the planar healer takes curved neighbour `f` (or the face it was merged into): a
    /// wrap, one that only loses whole loops, or a mover whose corners and edges all fit.
    fn takes(&self, f: usize) -> bool {
        let f = self.merged_into.get(&f).copied().unwrap_or(f);
        (self.wraps.contains_key(&f) || self.kept_whole.contains(&f) || self.movers.contains_key(&f) || self.cones.contains_key(&f))
            && !self.untaken.contains(&f)
    }
}

/// One face, not planar: a round for [`delete_fillet_chain`] where the healer cannot close it.
fn one_round(rec: &Brep, del: &BTreeSet<usize>) -> bool {
    del.len() == 1 && del.iter().all(|&f| !matches!(surf_of(rec, f), Some(Surf::Plane { .. })))
}

/// Two or more faces, none planar: a chain of rounds for [`delete_fillet_chain`].
fn round_chain(rec: &Brep, del: &BTreeSet<usize>) -> bool {
    del.len() >= 2 && del.iter().all(|&f| !matches!(surf_of(rec, f), Some(Surf::Plane { .. })))
}

/// Retain the identity of every surviving face, including supports that ran on to the sharp
/// edges. An edge that used to bound the removed chain is now the meeting of its supports.
fn delete_fillet_chain(body: &Body, selected: &BTreeSet<usize>) -> Result<Option<Body>> {
    let Some(form) = body.ops_body() else { return Ok(None) };
    let faces = selected.iter().copied().collect::<Vec<_>>();
    let edit = || solidcore_ops::blend::delete_fillet_chain(&form.0, &form.1, &faces);
    let removed = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, edit),
        None => edit(),
    }
    .map_err(|e| match e {
        solidcore_ops::Error::Internal(why) => KernelError::Internal(format!("Delete Face: {why}")),
        e => KernelError::Failed(format!("Delete Face: {e}")),
    })?;
    let Some(removed) = removed else { return Ok(None) };
    let borders = crate::history::edge_faces(body.record());
    let at_gap = |fs: &[usize]| fs.iter().any(|f| selected.contains(f));
    let modified: HashSet<_> = borders.iter().filter(|fs| at_gap(fs)).flatten().copied().collect();
    let faces = removed
        .face_sources
        .into_iter()
        .map(|f| crate::record::from_face(0, f, if modified.contains(&f) { Change::Modified } else { Change::Kept }))
        .collect();
    let edges: Vec<_> =
        removed.edge_sources.into_iter().map(|e| crate::record::pieces_of(0, e.filter(|i| borders.get(*i).is_some_and(|fs| !at_gap(fs))))).collect();
    let healed = Body::from_smlib_record(removed.record)?;
    let history = crate::record::of_faces(healed.record(), 1, faces, &edges);
    Ok(Some(healed.with_history(history, &[body])?.unchecked_as_in(&[body])))
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use solidcore_record::Vec3;
    use solidcraft_geom::{MeshGeom, Vec3Geom as _};

    use super::delete_faces;
    use crate::{BoolOp, HalfSpace, boolean, box_solid, chamfer, convex_polyhedron, cylinder, fillet};

    fn volume(b: &crate::Body) -> f64 {
        b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume
    }

    /// The faces of `b` with every triangle corner passing `keep`.
    fn faces_where(b: &crate::Body, keep: impl Fn(Vec3) -> bool) -> Vec<usize> {
        let m = b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap();
        let n = m.tri_face.iter().max().map(|x| *x as usize + 1).unwrap_or(0);
        (0..n)
            .filter(|f| {
                m.triangles.iter().zip(&m.tri_face).filter(|(_, x)| **x as usize == *f).all(|(t, _)| m.tri(t).unwrap().iter().all(|p| keep(*p)))
            })
            .collect()
    }

    /// #26563: a splined shaft's teeth, both ends chamfered: a Ø28 × 20 cylinder with 1 mm
    /// chamfers, `spaces` flat-bottomed slots cut along it to 11.5 mm from the axis.
    fn toothed(spaces: usize, distance: f64) -> crate::Body {
        let mut shaft = cylinder(Vec3::ZERO, Vec3::Z, 14.0, 20.0).unwrap();
        if distance > 0.0 {
            shaft = chamfer(&shaft, &[Vec3::new(14.0, 0.0, 0.0), Vec3::new(14.0, 0.0, 20.0)], distance).unwrap();
        }
        for k in 0..spaces {
            let turn = std::f64::consts::TAU * (k as f64 + 0.5) / spaces as f64;
            let (out, across) = (Vec3::new(turn.det_cos(), turn.det_sin(), 0.0), Vec3::new(-turn.det_sin(), turn.det_cos(), 0.0));
            let sides = [(out, 20.0), (-out, -11.5), (across, 3.0), (-across, 3.0), (Vec3::Z, 21.0), (-Vec3::Z, 1.0)];
            let slot: Vec<HalfSpace> = sides.iter().map(|&(n, d)| HalfSpace { n, d }).collect();
            shaft = boolean(&shaft, &convex_polyhedron(&slot).unwrap(), BoolOp::Cut).unwrap().unwrap();
        }
        shaft
    }

    /// The chamfer faces of a [`toothed`] shaft at the ends whose height passes `end`.
    fn tooth_chamfers(b: &crate::Body, end: impl Fn(f64) -> bool) -> Vec<usize> {
        let rec = crate::native::brep_record(b).unwrap();
        let cones = faces_where(b, |p| end(p.z));
        cones.into_iter().filter(|&f| super::surface_kind(&rec, f) == "a cone").collect()
    }

    /// #26563: the chamfers on a spline's teeth, a cone each beside the round top of its own
    /// tooth, share no edge. One at a time they came off; picked together they were refused.
    #[test]
    fn the_chamfers_of_separate_teeth_picked_together_come_off() {
        let (plain, shaft) = (toothed(6, 0.0), toothed(6, 1.0));
        let (low, all) = (tooth_chamfers(&shaft, |z| z < 1.5), tooth_chamfers(&shaft, |z| !(1.5..=18.5).contains(&z)));
        assert_eq!((low.len(), all.len()), (6, 12));
        let mass = |b: &crate::Body| crate::measure_mass(b).unwrap().volume;
        let (without, with) = (mass(&plain), mass(&shaft));
        assert!(super::delete_faces_plain(&shaft, &all).is_err(), "the pick heals as a whole: this tests nothing");
        for (picked, expected) in [(&all, without), (&low, (without + with) / 2.0)] {
            let healed = delete_faces(&shaft, picked).unwrap();
            assert!((mass(&healed) - expected).abs() < 1e-9 * expected, "{} for {expected}", mass(&healed));
            assert_eq!(healed.face_count(), shaft.face_count() - picked.len());
            // every face left is the shaft's own, each once, and no picked one is among them
            let mut from: Vec<usize> = healed
                .history()
                .unwrap()
                .faces
                .iter()
                .map(|f| match f.origins[..] {
                    [super::FaceOrigin::Face { operand: 0, face }] => face,
                    ref o => panic!("{o:?}"),
                })
                .collect();
            from.sort_unstable();
            assert_eq!(from, (0..shaft.face_count()).filter(|f| !picked.contains(f)).collect::<Vec<_>>());
            // the pick given in another order makes the same body
            let turned: Vec<usize> = picked.iter().rev().copied().collect();
            assert_eq!(delete_faces(&shaft, &turned).unwrap().record(), healed.record());
            // the app's Delete Face may grow a pick: here it takes off the pick alone
            let grown = super::delete_faces_grown(&shaft, picked).unwrap();
            assert_eq!((grown.added.len(), grown.growth.is_none()), (0, true));
            assert_eq!(grown.body.record(), healed.record());
        }
    }

    /// Where one part of a pick cannot come off, the whole pick is refused as it was before its
    /// parts were tried one by one, and nothing else of it is taken off.
    #[test]
    fn a_pick_with_a_part_that_cannot_come_off_is_refused_as_a_whole() {
        let shaft = toothed(6, 1.0);
        let rec = crate::native::brep_record(&shaft).unwrap();
        let chamfers = tooth_chamfers(&shaft, |z| z < 1.5);
        let alone = |f: &usize| super::parts_apart(&rec, &[chamfers[0], *f]).len() == 2 && delete_faces(&shaft, &[*f]).is_err();
        let top = (0..shaft.face_count()).find(alone).expect("a face that cannot come off");
        let pick = [chamfers[0], top];
        let (whole, refused) = (super::delete_faces_plain(&shaft, &pick).unwrap_err(), delete_faces(&shaft, &pick).unwrap_err());
        assert_eq!(whole.to_string(), refused.to_string());
    }

    /// A Delete Face stopped while its parts are looked at gives the stop back, not the refusal of
    /// the whole pick: a stopped look finds no pick to take apart, as a pick of one part does.
    #[test]
    fn a_stop_while_the_parts_are_tried_gives_the_stop_back() {
        let shaft = toothed(6, 1.0);
        let chamfers = tooth_chamfers(&shaft, |z| z < 1.5);
        let refused = || crate::KernelError::Invalid("the whole pick".into());
        // not stopped, a pick of one part keeps its refusal
        assert_eq!(super::apart_or(&shaft, &chamfers[..1], refused()).unwrap_err(), refused());
        for pick in [&chamfers[..1], &chamfers[..]] {
            let stop = solidcraft_smlib::stop::Stop::new();
            stop.stop();
            let err = stop.within(|| super::apart_or(&shaft, pick, refused())).unwrap_err();
            assert!(matches!(&err, crate::KernelError::Failed(why) if why.contains("cancelled")), "{err}");
        }
    }

    /// Faces that share an edge are one part, each part in the body's face order.
    #[test]
    fn a_pick_falls_into_the_parts_that_share_no_edge() {
        let block = box_solid(Vec3::ZERO, Vec3::new(3.0, 2.0, 1.0)).unwrap();
        let rec = crate::native::brep_record(&block).unwrap();
        let on = |keep: &dyn Fn(Vec3) -> bool| faces_where(&block, keep)[0];
        let (bottom, top) = (on(&|p| p.z < 1e-9), on(&|p| p.z > 1.0 - 1e-9));
        let side = on(&|p| p.x < 1e-9);
        assert_eq!(super::parts_apart(&rec, &[top, bottom]), [[bottom.min(top)], [bottom.max(top)]]);
        let mut joined = vec![bottom, top, side];
        joined.sort_unstable();
        assert_eq!(super::parts_apart(&rec, &[side, top, bottom, top]), [joined]);
        assert!(super::parts_apart(&rec, &[]).is_empty());
    }

    /// #32212: a 40 × 40 × 10 block with its +X and +Y sides split at half height, the upper +X
    /// piece deleted. The join of the two +X pieces heals it: one face fewer, the +Y pieces still
    /// 200 mm² each. Where the join fails (SMLib's check refusing its result) or joins nothing,
    /// the delete still heals, by the corner solve as before the join was tried: the same block,
    /// one face fewer.
    #[test]
    fn a_split_piece_is_rejoined_and_a_refused_join_still_heals() {
        use solidcraft_geom::Vec3Geom;
        let block = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let side = |b: &crate::Body, at: Vec3, lo: f64, hi: f64| {
            faces_where(b, |p| (p - at).dot(at).abs() < 1e-9 * 400.0 && p.z > lo - 1e-9 && p.z < hi + 1e-9)
        };
        let (px, py) = (Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, 20.0, 0.0));
        let sides: Vec<usize> = [px, py].iter().flat_map(|at| side(&block, *at, 0.0, 10.0)).collect();
        assert_eq!(sides.len(), 2);
        let plane = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..solidcore_record::Plane::XY };
        let split = crate::split_faces(&block, &sides, &crate::SplitTool::Plane(plane)).unwrap();
        assert_eq!(split.face_count(), 8);
        let [upper] = side(&split, px, 5.0, 10.0)[..] else { panic!("the upper +X piece") };
        let area = |b: &crate::Body, f: usize| {
            let m = b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap();
            m.triangles
                .iter()
                .zip(&m.tri_face)
                .filter(|(_, x)| **x as usize == f)
                .map(|(t, _)| m.tri(t).unwrap())
                .map(|[a, b, c]| (b - a).cross(c - a).dist(Vec3::ZERO) / 2.0)
                .sum::<f64>()
        };
        let y_pieces = |b: &crate::Body| {
            let mut areas: Vec<f64> = [(0.0, 5.0), (5.0, 10.0)].iter().flat_map(|(lo, hi)| side(b, py, *lo, *hi)).map(|f| area(b, f)).collect();
            areas.sort_by(f64::total_cmp);
            areas
        };

        let joined = delete_faces(&split, &[upper]).unwrap();
        assert_eq!(joined.face_count(), 7);
        assert!((volume(&joined) - 16000.0).abs() < 1e-6);
        let pieces = y_pieces(&joined);
        assert!(pieces.len() == 2 && pieces.iter().all(|a| (a - 200.0).abs() < 1e-6), "{pieces:?}");

        let refused: super::Join<'_> = &|_, _| Err(crate::KernelError::Failed("SMLib's check refuses the result: a test".into()));
        let nothing: super::Join<'_> = &|_, _| Ok(None);
        for join in [refused, nothing] {
            let healed = super::heal_selection_joining(&split, &[upper], true, join).unwrap();
            assert_eq!(healed.face_count(), 7);
            assert!((volume(&healed) - 16000.0).abs() < 1e-6);
        }
    }

    /// A vertex loop on a plate face must survive healing its through hole.
    #[test]
    fn delete_face_keeps_a_vertex_loop_when_healing_a_through_hole() {
        use solidcore_record::brep::{Loop, Vertex};

        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 4.0, 12.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let point = Vec3::new(10.0, 10.0, 0.0);
        let bottom = holed.nearest_face(point).unwrap().1;
        let mut record = crate::brep_record(&holed).unwrap();
        let vertex = u32::try_from(record.vertices.len()).unwrap();
        record.vertices.push(Vertex { point: [point.x, point.y, point.z], tolerance: record.tolerance });
        record.faces[bottom].loops.push(Loop::Vertex { vertex });
        let input = crate::Body::from_record(record.canonical().unwrap().brep).unwrap();
        let wall = input.nearest_face(Vec3::new(24.0, 15.0, 5.0)).unwrap().1;

        let healed = delete_faces(&input, &[wall]).unwrap();
        assert_eq!(healed.face_count(), 6);
        assert!((healed.volume_at(1e-8).unwrap() - 12000.0).abs() < 1e-6);
        let record = healed.record();
        assert!(
            record
                .faces
                .iter()
                .flat_map(|face| &face.loops)
                .any(|l| matches!(l, Loop::Vertex { vertex } if Vec3::from(record.vertices[*vertex as usize].point) == point)),
            "the original vertex loop is still on the plate"
        );
    }

    #[test]
    fn delete_split_rim_keeps_both_supports_and_records_their_sharp_meeting() {
        use crate::history::{Change, EdgeOrigin, FaceOrigin};
        use std::collections::BTreeSet;

        let ball = crate::sphere(Vec3::ZERO, 5.0).unwrap();
        let upper = box_solid(Vec3::new(-6.0, -6.0, 0.0), Vec3::new(6.0, 6.0, 6.0)).unwrap();
        let half = boolean(&ball, &upper, BoolOp::Intersect).unwrap().unwrap();
        let rim = crate::tangent_chain(&half, &[Vec3::new(0.0, 5.0, 0.0)]).unwrap();
        let rounded = fillet(&half, &rim, 1.0).unwrap();
        let names = &rounded.history().unwrap().faces;
        let rounds: Vec<_> =
            names.iter().enumerate().filter(|(_, f)| f.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { .. }))).map(|(i, _)| i).collect();
        assert_eq!(rounds.len(), 2);
        // A body imported without a feature tree still carries both original support faces.
        let input = crate::Body::from_record(rounded.record().clone()).unwrap();
        let supports: BTreeSet<_> = (0..input.face_count()).filter(|i| !rounds.contains(i)).collect();
        let healed = delete_faces(&input, &[rounds[1], rounds[0], rounds[1]]).unwrap();
        let history = healed.history().unwrap();
        let kept: std::collections::BTreeSet<_> = history
            .faces
            .iter()
            .map(|f| {
                assert_eq!(f.change, Change::Modified);
                let [FaceOrigin::Face { operand: 0, face }] = f.origins[..] else { panic!("lost a rim support: {f:?}") };
                face
            })
            .collect();
        assert_eq!(kept, supports);
        assert!(history.edges.iter().any(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Meet { .. }])));
    }

    /// A stopped removal of a round beside a curved face returns its own "cancelled" failure,
    /// not the planar healer's refusal.
    #[test]
    fn a_stopped_round_removal_beside_a_cylinder_keeps_its_own_error() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let rounded = fillet(&bossed, &[Vec3::new(25.0, 15.0, 5.0)], 1.0).unwrap();
        let record = crate::brep_record(&rounded).unwrap();
        let round: Vec<usize> = (0..record.faces.len())
            .filter(|&f| {
                !matches!(crate::offset::surf_of(&record, f), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
            })
            .collect();
        assert_eq!(round.len(), 1, "{round:?}");
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let err = stop.within(|| delete_faces(&rounded, &round)).unwrap_err();
        assert!(matches!(&err, crate::KernelError::Failed(why) if why.contains("cancelled")), "{err}");
    }

    fn step_roundtrip(body: &crate::Body) -> crate::Body {
        let step = crate::step_export(&[body], "SolidCraft").unwrap();
        crate::step_import(&step).unwrap().bodies.remove(0).body
    }

    fn picked_faces(body: &crate::Body, samples: &[Vec3]) -> Vec<usize> {
        body.classify_points_with_normals(samples, None)
            .unwrap()
            .into_iter()
            .map(|hit| match hit {
                solidcraft_kernel_api::points::ClassifiedPoint::On { face, .. } => face,
                other => panic!("expected a point on the face, got {other:?}"),
            })
            .collect()
    }

    #[test]
    fn deleting_both_ring_chamfers_from_an_imported_annulus_restores_the_sharp_end() {
        // The STEP round trip bounds both cylindrical walls at their chamfer rails.
        let bevelled = turned(&[(6.0, 0.0), (12.0, 0.0), (12.0, 7.0), (11.0, 8.0), (7.0, 8.0), (6.0, 7.0)]);
        let imported = step_roundtrip(&bevelled);
        assert_eq!(imported.face_count(), 6);
        let chamfers = picked_faces(&imported, &[Vec3::new(11.5, 0.0, 7.5), Vec3::new(6.5, 0.0, 7.5)]);
        assert_ne!(chamfers[0], chamfers[1]);

        let healed = delete_faces(&imported, &chamfers).unwrap();
        let record = healed.record();
        assert_eq!((record.faces.len(), record.edges.len(), record.vertices.len(), record.shells.len()), (4, 6, 4, 1));
        assert_eq!(cylinder_faces(&healed).len(), 2);
        for radius in [6.0, 12.0] {
            assert_eq!(healed.classify_point(Vec3::new(radius, 0.0, 8.0)).unwrap(), crate::PointClass::OnBoundary);
        }
        assert!(crate::failing_check(&healed).unwrap().passed());
        let expected = 8.0 * (12.0 * 12.0 - 6.0 * 6.0) * std::f64::consts::PI;
        let measured = healed.volume_at(1e-8).unwrap();
        assert!((measured - expected).abs() < 1e-6, "{measured} vs {expected}");
    }

    #[test]
    fn delete_one_round_or_its_ball_corner_on_a_rounded_housing() {
        use solidcraft_geom::Vec3Geom;

        let origin = Vec3::new(11.0, -7.0, 4.0);
        let size = Vec3::new(36.0, 29.0, 24.0);
        let radius = 3.0;
        let block = box_solid(origin, origin + size).unwrap();
        let edges: Vec<_> = block.edges(0.001).unwrap().into_iter().map(|edge| edge.mid).collect();
        let rounded = fillet(&block, &edges, radius).unwrap();
        let input = crate::Body::from_record(rounded.record().clone()).unwrap();
        let strip_at = origin + Vec3::new(0.0, size.y / 2.0, 0.0);
        let remaining: Vec<_> = edges.into_iter().filter(|p| p.dist(strip_at) > 0.001).collect();
        assert_eq!(remaining.len(), 11);
        let control = fillet(&block, &remaining, radius).unwrap();

        let d = radius * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let strip = picked_faces(&input, &[strip_at + Vec3::new(d, 0.0, d)]);
        let healed = delete_faces(&input, &strip).unwrap();
        assert_eq!(healed.face_count(), control.face_count());
        assert!((healed.volume_at(1e-8).unwrap() - control.volume_at(1e-8).unwrap()).abs() < 1e-4);
        assert!(healed.edges(0.001).unwrap().iter().any(|edge| edge.mid.dist(strip_at) < 0.001));

        let d = radius * (1.0 - 1.0 / 3.0_f64.sqrt());
        let ball = picked_faces(&input, &[origin + Vec3::new(d, d, d)]);
        let healed = delete_faces(&input, &ball).unwrap();
        assert_eq!(healed.face_count() + 1, input.face_count());
        // The corner gains an octant of three intersecting cylinders less the ball octant.
        let gained = radius.det_powi(3) * (2.0 - 2.0_f64.sqrt() - std::f64::consts::PI / 6.0);
        assert!((healed.volume_at(1e-8).unwrap() - input.volume_at(1e-8).unwrap() - gained).abs() < 1e-4);
    }

    /// Rounds the edges at `corner` of `part` by `radius` and deletes what the fillet made there, the
    /// three rounds and the face between them: the part as it was.
    fn a_rounded_corner_comes_off(part: &crate::Body, corner: &[Vec3; 3], radius: f64, what: &str) {
        use crate::history::FaceOrigin;
        let rounded = fillet(part, corner, radius).unwrap();
        let history = rounded.history().unwrap();
        let copied = |f: usize| history.faces[f].origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. }));
        let made: Vec<usize> = (0..rounded.face_count()).filter(|&f| !copied(f)).collect();
        assert_eq!(made.len(), 4, "{what}: three rounds and the face between them");
        let sharp = delete_faces(&rounded, &made).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(sharp.face_count(), part.face_count(), "{what}");
        let (got, want) = (sharp.volume_at(1e-8).unwrap(), part.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{what}: {got} for {want}");
    }

    /// The three rounds of one inside corner with the ball between them (#41735): only flat faces
    /// are left round the gap. In a tray open on two sides, a pocket closed all round, and a pocket
    /// whose walls meet at 45 degrees. The volumes before the rounds are worked out by hand.
    #[test]
    fn the_rounds_of_one_inside_corner_come_off_with_their_ball() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 60.0, 40.0)).unwrap();
        let cut = |x: f64, slant: f64| {
            let ring = [Vec2::new(4.0, 4.0), Vec2::new(x, 4.0), Vec2::new(x + slant, x), Vec2::new(4.0 + slant, x)];
            let region = Region2 { outer: Loop2::polygon(&ring), holes: Vec::new() };
            let plane = Plane { origin: Vec3::new(0.0, 0.0, 4.0), ..Plane::XY };
            let tool = crate::extrude(&plane, &[region], 0.0, 40.0).unwrap().remove(0);
            boolean(&block, &tool, BoolOp::Cut).unwrap().unwrap()
        };
        let floor = Vec3::new(4.0, 4.0, 4.0);
        let square = [floor + Vec3::Z * 16.0, floor + Vec3::X * 20.0, floor + Vec3::Y * 20.0];
        // up the 45 degree wall, 28 mm along each way
        let slanted = [floor + Vec3::Z * 16.0, floor + Vec3::X * 14.0, floor + Vec3::new(14.0, 14.0, 0.0)];
        let cases = [
            ("a tray", cut(64.0, 0.0), square, 144_000.0 - 56.0 * 56.0 * 36.0),
            ("a pocket", cut(54.0, 0.0), square, 144_000.0 - 50.0 * 50.0 * 36.0),
            ("a slanted pocket", cut(32.0, 28.0), slanted, 144_000.0 - 28.0 * 28.0 * 36.0),
        ];
        for (what, part, corner, by_hand) in cases {
            assert!((part.volume_at(1e-8).unwrap() - by_hand).abs() < 1e-6 * by_hand, "{what}");
            for radius in [1.0, 3.0] {
                a_rounded_corner_comes_off(&part, &corner, radius, &format!("{what}, {radius} mm"));
            }
        }
    }

    /// The same between two walls that cross on a plate with an arched top (#41744): the upright
    /// sharp edge ends where it crosses the arch, and the arch's own edge at the plate's side runs on
    /// round its circle to the sharp corner there.
    #[test]
    fn the_rounds_of_a_corner_on_an_arched_top_come_off() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        // the arch through (0, 4), (45, 4 + rise) and (90, 4)
        let rise = 5.128_247_301_f64;
        let radius = (45.0 * 45.0 + rise * rise) / (2.0 * rise);
        let centre = Vec2::new(45.0, 4.0 + rise - radius);
        let start = (4.0 - centre.y).det_atan2(45.0);
        let outline = vec![
            Seg2::Line { a: Vec2::new(0.0, 4.0), b: Vec2::ZERO },
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(90.0, 0.0) },
            Seg2::Line { a: Vec2::new(90.0, 0.0), b: Vec2::new(90.0, 4.0) },
            Seg2::Arc { center: centre, radius, start, sweep: std::f64::consts::PI - 2.0 * start },
        ];
        let plane = Plane { origin: Vec3::new(0.0, 90.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2 { segs: outline }, holes: Vec::new() };
        let mut part = crate::extrude(&plane, &[region], 0.0, 90.0).unwrap().remove(0);
        for (from, to) in [([0.0, 43.0], [90.0, 47.0]), ([43.0, 0.0], [47.0, 90.0])] {
            let wall = box_solid(Vec3::new(from[0], from[1], 1.0), Vec3::new(to[0], to[1], 30.0)).unwrap();
            part = boolean(&part, &wall, BoolOp::Union).unwrap().unwrap();
        }
        let top = |x: f64| centre.y + (radius * radius - (x - 45.0) * (x - 45.0)).sqrt();
        let corner = [Vec3::new(43.0, 43.0, 20.0), Vec3::new(20.0, 43.0, top(20.0)), Vec3::new(43.0, 20.0, top(43.0))];
        for size in [1.0, 3.0, 8.0] {
            a_rounded_corner_comes_off(&part, &corner, size, &format!("{size} mm"));
        }
    }

    #[test]
    fn deleting_a_planar_cylinder_cap_explains_the_healing_limit() {
        let body = step_roundtrip(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap());
        let cap = picked_faces(&body, &[Vec3::new(0.0, 0.0, 20.0)])[0];
        let wall = picked_faces(&body, &[Vec3::new(6.0, 8.0, 10.0)])[0];

        let Err(crate::KernelError::Invalid(why)) = delete_faces(&body, &[cap]) else {
            panic!("expected Delete Face to refuse healing a planar cylinder cap");
        };
        assert!(why.contains(&format!("face {cap} (a plane), borders face {wall}, a cylinder")), "{why}");
        assert!(why.contains("healing this selection requires planar neighbours"), "{why}");
        assert!(!why.contains("tangent chain"), "{why}");
    }

    #[test]
    fn delete_step_ball_root_grows_its_spherical_support_back_to_the_plate() {
        let plate = cylinder(Vec3::new(0.0, 0.0, -2.0), Vec3::Z, 8.0, 2.0).unwrap();
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 1.0), 3.0).unwrap();
        let sharp = boolean(&plate, &ball, BoolOp::Union).unwrap().unwrap();
        let rim = crate::tangent_chain(&sharp, &[Vec3::new(0.0, 8.0_f64.sqrt(), 0.0)]).unwrap();
        let input = step_roundtrip(&fillet(&sharp, &rim, 1.0).unwrap());

        // The R1 round is centred at radius 4, height 1. At half height it covers this sphere point.
        let xy = (4.0 - 3.0_f64.sqrt() / 2.0) * std::f64::consts::FRAC_1_SQRT_2;
        let rounds = picked_faces(&input, &[Vec3::new(xy, xy, 0.5), Vec3::new(-xy, -xy, 0.5)]);
        assert_ne!(rounds[0], rounds[1]);
        let sphere_point = Vec3::new(0.0, 35.0_f64.sqrt() / 2.0, 0.5);
        assert_eq!(input.classify_point(sphere_point).unwrap(), crate::PointClass::Inside);
        let healed = delete_faces(&input, &rounds).unwrap();
        assert_eq!(healed.classify_point(sphere_point).unwrap(), crate::PointClass::OnBoundary);

        // The plate contributes 128π volume and 152π exposed area. Its R3 spherical cap
        // stands 4 high, adding 80π/3 volume and 24π area.
        let measure = crate::measure(&healed).unwrap();
        let volume = 464.0 * std::f64::consts::PI / 3.0;
        let area = 176.0 * std::f64::consts::PI;
        assert!((measure.volume - volume).abs() <= 1e-8 * volume, "{}", measure.volume);
        assert!((measure.area - area).abs() <= 1e-8 * area, "{}", measure.area);
    }

    #[test]
    fn delete_open_rim_of_step_block_keeps_the_unselected_bore() {
        use crate::history::{Change, FaceOrigin};

        let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 12.0, 8.0)).unwrap();
        let corners = fillet(&block, &[Vec3::new(20.0, 0.0, 4.0), Vec3::new(20.0, 12.0, 4.0)], 3.0).unwrap();
        let drill = cylinder(Vec3::new(10.0, 6.0, -1.0), Vec3::Z, 1.25, 10.0).unwrap();
        let drilled = boolean(&corners, &drill, BoolOp::Cut).unwrap().unwrap();
        let rim = crate::tangent_chain(&drilled, &[Vec3::new(10.0, 0.0, 8.0)]).unwrap();
        let rounded = fillet(&drilled, &rim, 1.0).unwrap();
        let input = step_roundtrip(&rounded);

        // Halfway around the R1 section, on each straight and around each R3 corner.
        // The turning section's centre is at radius 3 - 1 = 2 from the corner axis.
        let d = std::f64::consts::FRAC_1_SQRT_2;
        let turn = d * (2.0 + d);
        let top = 7.0 + d;
        let samples = [
            Vec3::new(10.0, 1.0 - d, top),
            Vec3::new(17.0 + turn, 3.0 - turn, top),
            Vec3::new(19.0 + d, 6.0, top),
            Vec3::new(17.0 + turn, 9.0 + turn, top),
            Vec3::new(10.0, 11.0 + d, top),
        ];
        let rounded_faces = picked_faces(&input, &samples);
        assert_eq!(rounded_faces.iter().collect::<std::collections::BTreeSet<_>>().len(), 5);
        let bore = [Vec3::new(10.0 + d * 1.25, 6.0 + d * 1.25, 4.0)];
        let bore_input = picked_faces(&input, &bore)[0];
        let healed = delete_faces(&input, &rounded_faces).unwrap();
        let bore_output = picked_faces(&healed, &bore)[0];
        let source = &healed.history().unwrap().faces[bore_output];
        assert_eq!(source.origins, [FaceOrigin::Face { operand: 0, face: bore_input }]);
        assert_eq!(source.change, Change::Kept);
        assert_eq!(healed.classify_point(Vec3::new(10.0, 6.0, 4.0)).unwrap(), crate::PointClass::Outside);
        assert_eq!(healed.classify_point(Vec3::new(10.0, 0.12, 7.88)).unwrap(), crate::PointClass::Inside);
    }

    #[test]
    fn deleting_ring_groove_faces_restores_the_shaft_and_tracks_both_supports() {
        use crate::history::{Change, FaceOrigin};

        let core = cylinder(Vec3::ZERO, Vec3::Z, 4.0, 20.0).unwrap();
        let collar = |z| cylinder(Vec3::new(0.0, 0.0, z), Vec3::Z, 5.0, 8.0).unwrap();
        let lower = boolean(&core, &collar(0.0), BoolOp::Union).unwrap().unwrap();
        let shaft = boolean(&lower, &collar(12.0), BoolOp::Union).unwrap().unwrap();
        let face_at = |r, z| shaft.nearest_face(Vec3::new(0.0, r, z)).unwrap().1;
        let selected = [face_at(4.5, 8.0), face_at(4.0, 10.0), face_at(4.5, 12.0)];
        let supports = [face_at(5.0, 4.0), face_at(5.0, 16.0)];

        let closed = delete_faces(&shaft, &selected).unwrap();
        assert_eq!(closed.face_count(), 3);
        assert!((closed.volume_at(1e-8).unwrap() - 500.0 * std::f64::consts::PI).abs() < 1e-6);
        let hist = closed.history().unwrap();
        let wall = closed.nearest_face(Vec3::new(0.0, 5.0, 10.0)).unwrap().1;
        assert_eq!(hist.faces[wall].change, Change::Merged);
        for support in supports {
            assert!(hist.faces[wall].origins.contains(&FaceOrigin::Face { operand: 0, face: support }));
        }
        for z in [0.0, 20.0] {
            let cap = closed.nearest_face(Vec3::new(0.0, 0.0, z)).unwrap().1;
            assert_eq!(hist.faces[cap].change, Change::Kept);
            assert_eq!(hist.faces[cap].origins, [FaceOrigin::Face { operand: 0, face: face_at(0.0, z) }]);
        }
    }

    #[test]
    fn deleting_a_round_between_curved_supports_restores_the_sharp_rim() {
        use crate::history::{EdgeOrigin, FaceOrigin};

        let post = cylinder(Vec3::ZERO, Vec3::Z, 4.0, 6.0).unwrap();
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 3.0), 5.0).unwrap();
        let upper = box_solid(Vec3::new(-6.0, -6.0, 6.0), Vec3::new(6.0, 6.0, 12.0)).unwrap();
        let cap = boolean(&ball, &upper, BoolOp::Intersect).unwrap().unwrap();
        // Rotating the spherical cap splits its common rim with the post at the two seams.
        let cap = crate::transform(&cap, Vec3::ZERO, Vec3::ZERO, Vec3::Z, 1.5).unwrap();
        let sharp = boolean(&post, &cap, BoolOp::Union).unwrap().unwrap();
        let rim = crate::tangent_chain(&sharp, &[Vec3::new(0.0, 4.0, 6.0)]).unwrap();
        let rounded = fillet(&sharp, &rim, 1.0).unwrap();
        let rounds: Vec<_> = rounded
            .history()
            .unwrap()
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { .. })))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(rounds.len(), 2);

        let input = crate::Body::from_record(rounded.record().clone()).unwrap();
        let healed = delete_faces(&input, &rounds).unwrap();
        // A fillet-chain removal records a new sharp edge between the two surviving supports.
        let edges = &healed.history().unwrap().edges;
        assert!(edges.iter().any(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Meet { .. }])));
        assert_eq!(healed.face_count(), sharp.face_count());
        // The R4 by 6 post contributes 96π and the R5 cap of height 2 contributes 52π/3.
        let expected = 340.0 * std::f64::consts::PI / 3.0;
        let actual = crate::measure_mass(&healed).unwrap().volume;
        assert!((actual - expected).abs() < 1e-7, "restored volume {actual}, expected {expected}");
    }

    #[test]
    fn issue1557_delete_closed_fillet_ring_keeps_the_floor() {
        let b = box_solid(Vec3::ZERO, Vec3::new(25.0, 25.0, 10.0)).unwrap();
        let picks = [Vec3::new(12.5, 0.0, 0.0), Vec3::new(25.0, 12.5, 0.0), Vec3::new(12.5, 25.0, 0.0), Vec3::new(0.0, 12.5, 0.0)];
        let rounded = fillet(&b, &picks, 2.0).unwrap();
        let record = crate::brep_record(&rounded).unwrap();
        let rounds: Vec<usize> =
            (0..record.faces.len()).filter(|i| !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. }))).collect();
        assert_eq!(rounds.len(), 4);
        let restored = delete_faces(&rounded, &rounds).unwrap();
        assert_eq!(restored.face_count(), 6);
        assert_eq!(restored.unmeshed_faces(), 0);
        assert!((volume(&restored) - 6250.0).abs() < 1e-6);
        assert_eq!(restored.classify_point(Vec3::new(0.1, 0.1, 0.1)).unwrap(), crate::PointClass::Inside);
    }

    #[test]
    fn delete_fillet_chamfer_hole_and_boss_faces() {
        let sharp = 24000.0;
        let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        // A fillet on a box edge: deleting it gives the sharp box back, exactly.
        let f = fillet(&b, &[Vec3::new(20.0, 30.0, 20.0)], 5.0).unwrap();
        assert!(volume(&f) < sharp - 1.0);
        let fi = faces_where(&f, |p| p.y > 25.0 - 1e-6 && p.z > 15.0 - 1e-6 && (p.y < 30.0 - 1e-9 || p.z < 20.0 - 1e-9));
        assert_eq!(fi.len(), 1, "{fi:?}");
        let back = delete_faces(&f, &fi).unwrap();
        assert!((volume(&back) - sharp).abs() < 1e-9 * sharp, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        // A chamfer likewise.
        let c = chamfer(&b, &[Vec3::new(20.0, 30.0, 20.0)], 4.0).unwrap();
        let ci = faces_where(&c, |p| p.y > 26.0 - 1e-6 && p.z > 16.0 - 1e-6 && (p.y < 30.0 - 1e-9 || p.z < 20.0 - 1e-9));
        let back = delete_faces(&c, &ci).unwrap();
        assert!((volume(&back) - sharp).abs() < 1e-9 * sharp, "{}", volume(&back));
        // A through hole: deleting its wall fills it.
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 4.0, 12.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let wall = faces_where(&holed, |p| ((p.x - 20.0).det_hypot(p.y - 15.0) - 4.0).abs() < 1e-2);
        assert!(!wall.is_empty());
        let filled = delete_faces(&holed, &wall).unwrap();
        assert!((volume(&filled) - 12000.0).abs() < 1e-9 * 12000.0, "{}", volume(&filled));
        // A blind hole: its wall and floor.
        let drill = cylinder(Vec3::new(20.0, 15.0, 4.0), Vec3::Z, 3.0, 7.0).unwrap();
        let blind = boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
        let hole = faces_where(&blind, |p| (p.x - 20.0).det_hypot(p.y - 15.0) < 3.0 + 1e-3 && p.z > 4.0 - 1e-6);
        let filled = delete_faces(&blind, &hole).unwrap();
        assert!((volume(&filled) - 12000.0).abs() < 1e-9 * 12000.0, "{}", volume(&filled));
        // A boss on the plate: deleting its wall and top takes it off.
        let boss = cylinder(Vec3::new(10.0, 10.0, 10.0), Vec3::Z, 3.0, 5.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let bf = faces_where(&bossed, |p| p.z > 10.0 - 1e-9 && (p.x - 10.0).det_hypot(p.y - 10.0) < 3.0 + 1e-6);
        let off = delete_faces(&bossed, &bf).unwrap();
        assert!((volume(&off) - 12000.0).abs() < 1e-9 * 12000.0, "{}", volume(&off));
        // A curved neighbour is refused, naming both faces' kinds and the way out.
        let rounded = fillet(&b, &[Vec3::new(20.0, 30.0, 20.0)], 5.0).unwrap();
        let round = faces_where(&rounded, |p| p.y > 25.0 - 1e-6 && p.z > 15.0 - 1e-6 && (p.y < 30.0 - 1e-9 || p.z < 20.0 - 1e-9));
        let top = faces_where(&rounded, |p| (p.z - 20.0).abs() < 1e-9 && (p.y - 30.0).det_hypot(p.x - 20.0) > 5.0 + 1e-6);
        let top = top.first().copied().unwrap();
        let why = delete_faces(&rounded, &[top]).unwrap_err().to_string();
        assert!(why.contains(&format!("face {top} (a plane), borders face {}, a cylinder", round[0])), "{why}");
        assert!(why.contains("the timeline"), "{why}");

        // Errors name what is wrong.
        assert!(delete_faces(&plate, &[99]).is_err());
        assert!(delete_faces(&plate, &[0, 1, 2, 3, 4, 5]).is_err());
        // One face of a box: the sides cannot close it.
        let top = faces_where(&plate, |p| (p.z - 10.0).abs() < 1e-9);
        let refused = delete_faces(&plate, &top).unwrap_err().to_string();
        assert!(refused.contains("cannot close: no neighbouring plane extends across it"), "{refused}");
        // The refusal names the face deleted, not face 0.
        let bottom = faces_where(&plate, |p| p.z.abs() < 1e-9);
        assert_eq!(bottom.len(), 1);
        assert_ne!(bottom[0], 0);
        let refused = delete_faces(&plate, &bottom).unwrap_err().to_string();
        assert!(refused.contains(&format!("the gap left by face {} cannot close", bottom[0])), "{refused}");

        // A selection that leaves an unpicked face with no edges names that face in words (its
        // kind, the way it faces and a point on it) and says what to pick instead, not only
        // `face 0 would lose its boundary` (#34320).
        let point_after = |msg: &str, key: &str| -> Vec<f64> {
            let at = msg.find(key).map(|i| i + key.len()).unwrap_or(msg.len());
            let inner = msg.get(at..).and_then(|rest| rest.split(')').next()).unwrap_or("");
            inner.split(", ").filter_map(|v| v.parse().ok()).collect()
        };
        let cube = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let sides: Vec<usize> = [
            faces_where(&cube, |p| p.x.abs() < 1e-9),
            faces_where(&cube, |p| (p.x - 20.0).abs() < 1e-9),
            faces_where(&cube, |p| p.y.abs() < 1e-9),
            faces_where(&cube, |p| (p.y - 20.0).abs() < 1e-9),
        ]
        .concat();
        assert_eq!(sides.len(), 4);
        let why = delete_faces(&cube, &sides).unwrap_err().to_string();
        assert!(!why.contains("lose its boundary"), "{why}");
        assert!(why.contains("would be left with no edges") && why.contains("they are not"), "{why}");
        assert!(why.contains("Add those faces to the selection") && why.contains("delete the whole body"), "{why}");
        let top = point_after(&why, "the flat face facing +Z (up) at (");
        let bottom = point_after(&why, "the flat face facing -Z (down) at (");
        assert!(top.len() == 3 && top[2] == 20.0 && (0.0..=20.0).contains(&top[0]) && (0.0..=20.0).contains(&top[1]), "{why}");
        assert!(bottom.len() == 3 && bottom[2] == 0.0, "{why}");
        // A cylinder's round side alone strands both its ends.
        let can = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 10.0).unwrap();
        let ends = [faces_where(&can, |p| p.z.abs() < 1e-9), faces_where(&can, |p| (p.z - 10.0).abs() < 1e-9)].concat();
        let wall: Vec<usize> = (0..can.face_count()).filter(|f| !ends.contains(f)).collect();
        assert_eq!(wall.len(), 1);
        let why = delete_faces(&can, &wall).unwrap_err().to_string();
        assert!(why.contains("would be left with no edges") && why.contains("Add those faces to the selection"), "{why}");
        let top = point_after(&why, "the flat face facing +Z (up) at (");
        let bottom = point_after(&why, "the flat face facing -Z (down) at (");
        assert!(top.len() == 3 && top[2] == 10.0, "{why}");
        assert!(bottom.len() == 3 && bottom[2] == 0.0, "{why}");
    }

    #[test]
    fn deleting_a_bevel_keeps_the_ball_and_plate_face_origins() {
        use crate::history::{Change, FaceOrigin};
        use solidcore_ops::boolean::{BooleanOp, boolean as join};

        let plate = solidcore_ops::make_cylinder([0.0, 0.0, -2.0], 8.0, 2.0).unwrap();
        let ball = solidcore_ops::make_sphere([0.0, 0.0, 1.0], 3.0).unwrap();
        let bevel = solidcore_ops::make_cone([0.0; 3], 4.0, 3.0, 1.0).unwrap();
        let sharp = join(plate, ball, BooleanOp::Union).unwrap().unwrap();
        let beveled = join(sharp, bevel, BooleanOp::Union).unwrap().unwrap();
        let part = crate::Body::from_record(beveled.to_record().unwrap().0).unwrap();
        let offset = Vec3::new(11.0, -6.0, 9.0);
        let original = crate::transform(&part, offset, Vec3::ZERO, Vec3::Y, std::f64::consts::FRAC_PI_2).unwrap();
        let placed = |p: Vec3| offset + Vec3::new(p.z, p.y, -p.x);
        let (_, picked) = original.nearest_face(placed(Vec3::new(0.0, 3.5, 0.5))).unwrap();
        let healed = delete_faces(&original, &[picked]).unwrap();
        let history = healed.history().unwrap();
        assert_eq!(healed.face_count(), 4);
        for (point, change) in [
            (Vec3::new(6.0, 0.0, 0.0), Change::Modified),
            (Vec3::new(0.0, 5.0_f64.sqrt(), 3.0), Change::Modified),
            (Vec3::new(1.0, 0.0, -2.0), Change::Kept),
            (Vec3::new(8.0, 0.0, -1.0), Change::Kept),
        ] {
            let (_, parent) = original.nearest_face(placed(point)).unwrap();
            let (_, face) = healed.nearest_face(placed(point)).unwrap();
            assert_eq!(history.faces[face].origins, [FaceOrigin::Face { operand: 0, face: parent }]);
            assert_eq!(history.faces[face].change, change);
        }
    }

    /// A half-space `n · x <= d` with `n` made unit.
    fn half(n: Vec3, d: f64) -> crate::HalfSpace {
        let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
        crate::HalfSpace { n: n / len, d: d / len }
    }

    /// #14257, #15775: two faces of a V notch or groove whose neighbours across the gap lie on
    /// one plane (the wall either side of the notch, the top either side of the groove) left an
    /// open shell. That plane now extends across the gap and the faces on it become one.
    #[test]
    fn deleting_a_v_notch_or_groove_extends_the_plane_across_it() {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        // A V notch through the front wall: mouth x 15..25 at y = 0, apex at (20, 5).
        let wedge = crate::convex_polyhedron(&[
            half(Vec3::new(0.0, 0.0, -1.0), 1.0),
            half(Vec3::new(0.0, 0.0, 1.0), 11.0),
            half(Vec3::new(0.0, -1.0, 0.0), 1.0),
            half(Vec3::new(-1.0, 1.0, 0.0), -15.0),
            half(Vec3::new(1.0, 1.0, 0.0), 25.0),
        ])
        .unwrap();
        let notched = boolean(&block, &wedge, BoolOp::Cut).unwrap().unwrap();
        assert!((volume(&notched) - 7750.0).abs() < 1e-6);
        let sides = faces_where(&notched, |p| ((p.x - 20.0).abs() + p.y - 5.0).abs() < 1e-3);
        assert_eq!(sides.len(), 2, "{sides:?}");
        let back = delete_faces(&notched, &sides).unwrap();
        assert!((volume(&back) - 8000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        assert_eq!(back.unmeshed_faces(), 0);
        assert_eq!(back.classify_point(Vec3::new(20.0, 1.0, 5.0)).unwrap(), crate::PointClass::Inside);
        // The notch apex also serves as a point boundary of the top face. Healing must not
        // detach that vertex loop from the edges that meet it.
        let mut record = crate::brep_record(&notched).unwrap();
        let apex = [20.0, 5.0, 10.0];
        let pole = record.vertices.iter().position(|v| v.point.into_iter().zip(apex).all(|(a, b)| (a - b).abs() < 1e-7)).unwrap() as u32;
        let top = notched.nearest_face(Vec3::new(10.0, 10.0, 10.0)).unwrap().1;
        record.faces[top].loops.push(solidcore_record::brep::Loop::Vertex { vertex: pole });
        let with_pole = crate::Body::from_record(record.canonical().unwrap().brep).unwrap();
        let result = delete_faces(&with_pole, &sides);
        assert!(
            result.is_err_and(|err| err.to_string().contains("would detach a vertex loop")),
            "the heal must refuse to detach the top face's vertex loop"
        );
        // A V groove along x across the top: mouth y 5..15 at z = 10, apex at z = 5.
        let cutter = crate::convex_polyhedron(&[
            half(Vec3::new(-1.0, 0.0, 0.0), 1.0),
            half(Vec3::new(1.0, 0.0, 0.0), 41.0),
            half(Vec3::new(0.0, 0.0, 1.0), 11.0),
            half(Vec3::new(0.0, -1.0, -1.0), -15.0),
            half(Vec3::new(0.0, 1.0, -1.0), 5.0),
        ])
        .unwrap();
        let grooved = boolean(&block, &cutter, BoolOp::Cut).unwrap().unwrap();
        assert!((volume(&grooved) - 7000.0).abs() < 1e-6);
        let walls = faces_where(&grooved, |p| (p.y + p.z - 15.0).abs() < 1e-3 || (p.y - p.z - 5.0).abs() < 1e-3);
        assert_eq!(walls.len(), 2, "{walls:?}");
        let back = delete_faces(&grooved, &walls).unwrap();
        assert!((volume(&back) - 8000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        assert_eq!(back.classify_point(Vec3::new(20.0, 10.0, 9.0)).unwrap(), crate::PointClass::Inside);
    }

    /// #16864 review: faces merged into the filled face keep no pcurves from their own surface
    /// frames. Two notched halves, the right one turned half a turn about y: their front faces
    /// lie on one plane, either side of the notch, with opposite u axes.
    #[test]
    fn filling_across_faces_on_two_surfaces_remakes_their_pcurves() {
        let wedge = crate::convex_polyhedron(&[
            half(Vec3::new(0.0, 0.0, -1.0), 1.0),
            half(Vec3::new(0.0, 0.0, 1.0), 11.0),
            half(Vec3::new(0.0, -1.0, 0.0), 1.0),
            half(Vec3::new(-1.0, 1.0, 0.0), -15.0),
            half(Vec3::new(1.0, 1.0, 0.0), 25.0),
        ])
        .unwrap();
        let left = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let right = box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let right = crate::transform(&right, Vec3::ZERO, Vec3::new(30.0, 10.0, 5.0), Vec3::new(0.0, 1.0, 0.0), std::f64::consts::PI).unwrap();
        let left = boolean(&left, &wedge, BoolOp::Cut).unwrap().unwrap();
        let right = boolean(&right, &wedge, BoolOp::Cut).unwrap().unwrap();
        let notched = boolean(&left, &right, BoolOp::Union).unwrap().unwrap();
        let fronts = faces_where(&notched, |p| p.y.abs() < 1e-9);
        let surfaces: Vec<_> = fronts.iter().map(|f| notched.record().faces[*f].surface.clone()).collect();
        assert_eq!(fronts.len(), 2, "{fronts:?}");
        assert_ne!(surfaces[0], surfaces[1], "the fronts must be on two surfaces for this test");
        let sides = faces_where(&notched, |p| ((p.x - 20.0).abs() + p.y - 5.0).abs() < 1e-3);
        assert_eq!(sides.len(), 2, "{sides:?}");
        let back = delete_faces(&notched, &sides).unwrap();
        assert!((volume(&back) - 8000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(faces_where(&back, |p| p.y.abs() < 1e-9).len(), 1);
        solidcore_ops::record_check::agreement(back.record()).unwrap();
    }

    /// #16864 review: a sheet's own free boundary is not part of the gap. An open box (no top)
    /// with a chamfered bottom edge: deleting the chamfer heals the corner and leaves the rim open.
    #[test]
    fn deleting_on_a_sheet_leaves_its_free_boundary_open() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let cham = chamfer(&plate, &[Vec3::new(20.0, 0.0, 0.0)], 2.0).unwrap();
        let top = faces_where(&cham, |p| (p.z - 10.0).abs() < 1e-9);
        assert_eq!(top.len(), 1);
        let open_box = crate::remove_faces(&cham, &top).unwrap();
        let bevel = faces_where(&open_box, |p| (p.y + p.z - 2.0).abs() < 1e-3);
        assert_eq!(bevel.len(), 1, "{bevel:?}");
        let healed = delete_faces(&open_box, &bevel).unwrap();
        assert_eq!(healed.face_count(), 5);
        assert!(faces_where(&healed, |p| (p.z - 10.0).abs() < 1e-9).is_empty());
        assert_eq!(faces_where(&healed, |p| p.y.abs() < 1e-9).len(), 1);
    }

    /// #16864 review: two V grooves either side of one strip of the top. The first fill merges
    /// the strip into a face; the second must find that face, not the strip's old slot.
    #[test]
    fn two_grooves_beside_one_strip_both_fill() {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let groove = |left: f64, right: f64| {
            crate::convex_polyhedron(&[
                half(Vec3::new(-1.0, 0.0, 0.0), 1.0),
                half(Vec3::new(1.0, 0.0, 0.0), 41.0),
                half(Vec3::new(0.0, 0.0, 1.0), 11.0),
                half(Vec3::new(0.0, -1.0, -1.0), -left),
                half(Vec3::new(0.0, 1.0, -1.0), right),
            ])
            .unwrap()
        };
        let one = boolean(&block, &groove(14.0, 2.0), BoolOp::Cut).unwrap().unwrap();
        let two = boolean(&one, &groove(28.0, 16.0), BoolOp::Cut).unwrap().unwrap();
        assert!((volume(&two) - 10720.0).abs() < 1e-6, "{}", volume(&two));
        // Each wall by its own plane: a top strip has every corner on one wall plane or another.
        let walls: Vec<usize> = [(1.0, 14.0), (-1.0, 2.0), (1.0, 28.0), (-1.0, 16.0)]
            .iter()
            .flat_map(|(s, d)| faces_where(&two, |p| (p.y + s * p.z - d).abs() < 1e-3))
            .collect();
        assert_eq!(walls.len(), 4, "{walls:?}");
        let back = delete_faces(&two, &walls).unwrap();
        assert!((volume(&back) - 12000.0).abs() < 1e-6, "{}", volume(&back));
        assert_eq!(back.face_count(), 6);
        assert_eq!(back.classify_point(Vec3::new(20.0, 8.0, 9.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(back.classify_point(Vec3::new(20.0, 22.0, 9.0)).unwrap(), crate::PointClass::Inside);
    }

    /// A round whose end lies on a ridge (T-219): a wedge, its top sloping down from the ridge
    /// x = 0, z = 26 to x = -37, with a rib on its wall x = 0 (x 0..20, y -22.5..-17.5, up to the
    /// ridge's height), the inside corner between the wall and the rib rounded r2. The round's
    /// top end on the wall, (0, -24.5, 26), lies on the rib's top, the wall and the wedge's
    /// slope, three planes through the ridge: it slides along the ridge to the sharp corner at
    /// y = -22.5 with the slope's edges. It stayed, and the rib's top came back with an edge
    /// along the ridge out to -24.5 and back (SmFace test #34).
    ///
    /// Closed form: the wedge 37 x 26 / 2 over y -40..10 (24050) and the rib 20 x 5 x 26 (2600).
    #[test]
    fn delete_a_round_ending_on_a_ridge() {
        let slope = Vec3::new(-26.0, 0.0, 37.0);
        let wedge = convex_polyhedron(&[
            HalfSpace { n: Vec3::new(1.0, 0.0, 0.0), d: 0.0 },
            HalfSpace { n: Vec3::new(0.0, 0.0, -1.0), d: 0.0 },
            HalfSpace { n: Vec3::new(0.0, -1.0, 0.0), d: 40.0 },
            HalfSpace { n: Vec3::new(0.0, 1.0, 0.0), d: 10.0 },
            HalfSpace { n: slope, d: 37.0 * 26.0 },
        ])
        .unwrap();
        let rib = box_solid(Vec3::new(0.0, -22.5, 0.0), Vec3::new(20.0, -17.5, 26.0)).unwrap();
        let ribbed = boolean(&wedge, &rib, BoolOp::Union).unwrap().unwrap();
        let rounded = fillet(&ribbed, &[Vec3::new(0.0, -22.5, 13.0)], 2.0).unwrap();
        let round = faces_where(&rounded, |p| ((p.x - 2.0).det_hypot(p.y + 24.5) - 2.0).abs() < 1e-2);
        assert_eq!(round.len(), 1, "{round:?}");
        let back = delete_faces(&rounded, &round).unwrap();
        assert!(crate::failing_check(&back).unwrap().passed(), "{:?}", crate::failing_check(&back));
        let want = 37.0 * 26.0 / 2.0 * 50.0 + 20.0 * 5.0 * 26.0;
        assert!((volume(&back) - want).abs() < 1e-9 * want, "{} against {want}", volume(&back));
    }

    /// #20671: deleting an unsupported face (e.g. one face of a box or tube wall whose neighbours
    /// can't close the gap) reports a usable error without dumping raw internal B-rep rebuild text.
    #[test]
    fn unclosable_gap_refusal_omits_internal_brep_text() {
        let outer = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let inner = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 6.0, 22.0).unwrap();
        let tube = boolean(&outer, &inner, BoolOp::Cut).unwrap().unwrap();
        let wall = faces_where(&tube, |p| (p.x.det_hypot(p.y) - 10.0).abs() < 1e-2);
        let err = delete_faces(&tube, &wall).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("the neighbouring faces do not close the gap"), "{msg}");
        assert!(!msg.contains("rebuilding the B-rep"), "{msg}");
        assert!(!msg.contains("outer loop"), "{msg}");
    }

    /// #23699: deleting the top, both ends and one side of a wall standing on a plate leaves the
    /// wall's other side standing on the plate with nothing to close against. The refusal names
    /// that face by a point on it, and with it in the selection the wall goes, leaving the plate.
    #[test]
    fn a_wall_side_left_standing_is_named_in_the_refusal() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(400.0, 200.0, 40.0)).unwrap();
        let wall = box_solid(Vec3::new(180.0, 40.0, 40.0), Vec3::new(220.0, 160.0, 120.0)).unwrap();
        let body = boolean(&plate, &wall, BoolOp::Union).unwrap().unwrap();
        let top_ends_and_side =
            [Vec3::new(200.0, 100.0, 120.0), Vec3::new(220.0, 100.0, 80.0), Vec3::new(200.0, 40.0, 80.0), Vec3::new(200.0, 160.0, 80.0)];
        let picked = picked_faces(&body, &top_ends_and_side);
        let msg = delete_faces(&body, &picked).unwrap_err().to_string();
        assert!(msg.contains("the neighbouring faces do not close the gap"), "{msg}");
        let other_side = picked_faces(&body, &[Vec3::new(180.0, 100.0, 80.0)]);
        let named = crate::surface_untrim::face_point(&body, other_side[0]).unwrap();
        assert!((named.x - 180.0).abs() < 1e-6, "{named:?}");
        assert!(msg.contains(&crate::text::point_text(named)), "{msg}");
        let all: Vec<usize> = picked.iter().chain(&other_side).copied().collect();
        let plate_left = delete_faces(&body, &all).unwrap();
        assert!((volume(&plate_left) - 3_200_000.0).abs() < 1e-6 * 3_200_000.0, "{}", volume(&plate_left));
    }

    /// The grown entry takes the face the refusal above names, and the wall goes.
    #[test]
    fn the_grown_entry_takes_the_wall_side_left_standing() {
        use super::{Growth, delete_faces_grown};

        let plate = box_solid(Vec3::ZERO, Vec3::new(400.0, 200.0, 40.0)).unwrap();
        let wall = box_solid(Vec3::new(180.0, 40.0, 40.0), Vec3::new(220.0, 160.0, 120.0)).unwrap();
        let body = boolean(&plate, &wall, BoolOp::Union).unwrap().unwrap();
        let top_ends_and_side =
            [Vec3::new(200.0, 100.0, 120.0), Vec3::new(220.0, 100.0, 80.0), Vec3::new(200.0, 40.0, 80.0), Vec3::new(200.0, 160.0, 80.0)];
        let picked = picked_faces(&body, &top_ends_and_side);
        let other_side = picked_faces(&body, &[Vec3::new(180.0, 100.0, 80.0)]);
        let grown = delete_faces_grown(&body, &picked).unwrap();
        assert_eq!((grown.added, grown.growth), (other_side, Some(Growth::Stranded)));
        assert!((volume(&grown.body) - 3_200_000.0).abs() < 1e-6 * 3_200_000.0, "{}", volume(&grown.body));
        assert_eq!(grown.body.face_count(), 6);
    }

    /// A plate 40 x 20 x 4 with its corner at (0, 20) rounded r5 (centre (5, 15)), and a pocket
    /// x 1..30, y 1..19, 1 deep from the top, its corners rounded r2.
    fn plate_with_a_pocket() -> crate::Body {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 4.0)).unwrap();
        let plate = fillet(&plate, &[Vec3::new(0.0, 20.0, 2.0)], 5.0).unwrap();
        let pocket = box_solid(Vec3::new(1.0, 1.0, 3.0), Vec3::new(30.0, 19.0, 5.0)).unwrap();
        let corners = [Vec3::new(1.0, 1.0, 4.0), Vec3::new(30.0, 1.0, 4.0), Vec3::new(30.0, 19.0, 4.0), Vec3::new(1.0, 19.0, 4.0)];
        let pocket = fillet(&pocket, &corners, 2.0).unwrap();
        boolean(&plate, &pocket, BoolOp::Cut).unwrap().unwrap()
    }

    /// The pocket's r2 round about the vertical axis at (`cx`, `cy`).
    fn pocket_round(b: &crate::Body, cx: f64, cy: f64) -> Vec<usize> {
        let round = faces_where(b, |p| ((p.x - cx).det_hypot(p.y - cy) - 2.0).abs() < 1e-2 && p.z > 3.0 - 1e-6);
        assert_eq!(round.len(), 1, "{round:?}");
        round
    }

    /// The plate of [`plate_with_a_pocket`] in closed form: the block, less the round's corner
    /// (5² - π 5²/4 over 4 high) and the pocket 29 x 18 x 1, its four rounds giving back 2² - π 2²/4
    /// each over 1 high.
    fn pocket_plate_volume() -> f64 {
        use std::f64::consts::PI;
        3200.0 - (25.0 - 25.0 * PI / 4.0) * 4.0 - 29.0 * 18.0 + 4.0 * (4.0 - PI)
    }

    /// T-2531 (#22905): the pocket's corner at (1, 19) made sharp lies outside the plate, past its
    /// r5 round: the pocket breaks through the plate's side there. Delete Face moved the
    /// pocket's walls out to that corner and kept the plate's side, so the pocket's rim crossed
    /// the top face's outer boundary (SmFace test #38) and the walls ran through the round,
    /// a body every feature after it built on. It now takes the corner's wedge away from the
    /// plate where the plate has material, and the plate keeps the rest of its side.
    ///
    /// Closed form: the wedge between the pocket's walls x = 1, y = 19 and the round about
    /// (3, 17) is 1 deep; at each x in 1..3 it runs in y from the round, 17 + √(4 - (x-3)²), up
    /// to the pocket's wall y = 19 or the plate's round about (5, 15), 15 + √(25 - (x-5)²), the
    /// lower. The plate loses that area times 1, integrated here by Simpson's rule.
    #[test]
    fn deleting_a_pocket_round_whose_sharp_corner_breaks_through_the_side() {
        let pocketed = plate_with_a_pocket();
        assert!((pocketed.volume_at(1e-8).unwrap() - pocket_plate_volume()).abs() < 1e-6, "{}", pocketed.volume_at(1e-8).unwrap());
        let round = pocket_round(&pocketed, 3.0, 17.0);
        let healed = delete_faces(&pocketed, &round).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));

        let width = |x: f64| {
            let top = (15.0 + (25.0 - (x - 5.0).det_powi(2)).max(0.0).sqrt()).min(19.0);
            (top - 17.0 - (4.0 - (x - 3.0).det_powi(2)).max(0.0).sqrt()).max(0.0)
        };
        let n = 1_000_000;
        let h = 2.0 / f64::from(n);
        let lost: f64 = (0..=n)
            .map(|i| {
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * width(1.0 + f64::from(i) * h)
            })
            .sum::<f64>()
            * h
            / 3.0;
        let want = pocket_plate_volume() - lost;
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
        // The wedge is gone where the plate had it, and the plate's side past the pocket stays.
        assert_eq!(healed.classify_point(Vec3::new(1.2, 18.0, 3.5)).unwrap(), crate::PointClass::Outside);
        assert_eq!(healed.classify_point(Vec3::new(0.5, 17.0, 3.5)).unwrap(), crate::PointClass::Inside);
        assert_eq!(healed.classify_point(Vec3::new(1.2, 18.0, 2.5)).unwrap(), crate::PointClass::Inside);
    }

    /// The pocket's corner at (1, 1) made sharp stays inside the plate: the neighbouring walls
    /// extend to it as before, and the plate gains nothing but loses the wedge, 2² - π 2²/4 over
    /// 1 deep.
    #[test]
    fn deleting_a_pocket_round_inside_the_plate_extends_its_walls() {
        let pocketed = plate_with_a_pocket();
        let round = pocket_round(&pocketed, 3.0, 3.0);
        let healed = delete_faces(&pocketed, &round).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        assert_eq!(healed.face_count() + 1, pocketed.face_count());
        let want = pocket_plate_volume() - (4.0 - std::f64::consts::PI);
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
    }

    /// Both rounds at the pocket's end x = 1 taken off at once: the planar heal makes the corner
    /// at (1, 19) sharp past the plate's side as before, and the wedge closes one face only.
    /// The result is never the body whose faces cross (SmFace test #38).
    #[test]
    fn deleting_two_pocket_rounds_when_one_breaks_through_is_never_a_crossed_body() {
        let pocketed = plate_with_a_pocket();
        let mut rounds = pocket_round(&pocketed, 3.0, 17.0);
        rounds.extend(pocket_round(&pocketed, 3.0, 3.0));
        match delete_faces(&pocketed, &rounds) {
            Err(e) => {
                let why = e.to_string();
                assert!(why.contains("would run its neighbouring faces through the rest of the part"), "{why}");
                assert!(why.contains("SmFace::Test #38"), "{why}");
            }
            Ok(b) => panic!("PROBE-OK check={:?} volume={:?}", crate::failing_check(&b), b.volume_at(1e-8)),
        }
    }

    thread_local! {
        /// The error [`super::crossing_loop`] gives on this thread in place of running its check,
        /// for each call: `None` runs the check.
        static LOOP_CHECK_ERROR: std::cell::RefCell<Option<Box<dyn Fn() -> Option<crate::KernelError>>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// The forced error of the loop check, where a test set one.
    pub(super) fn forced_loop_check_error() -> Option<crate::KernelError> {
        LOOP_CHECK_ERROR.with(|f| f.borrow().as_ref().and_then(|f| f()))
    }

    thread_local! {
        /// The booleans of the cone's plug that fail on this thread ([`super::plug_boolean`]).
        static PLUG_FAILS: std::cell::RefCell<Vec<BoolOp>> = const { std::cell::RefCell::new(Vec::new()) };
        /// Whether classifying a point of the plug fails on this thread ([`super::plug_point`]).
        static PLUG_POINTS_FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub(super) fn plug_points_fail() -> bool {
        PLUG_POINTS_FAIL.with(std::cell::Cell::get)
    }

    /// `run` with every classification of a point of the plug failing.
    fn with_plug_points_failing<R>(run: impl FnOnce() -> R) -> R {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                PLUG_POINTS_FAIL.with(|f| f.set(false));
            }
        }
        PLUG_POINTS_FAIL.with(|f| f.set(true));
        let _reset = Reset;
        run()
    }

    /// The forced error of the plug's boolean `op`, where a test set one.
    pub(super) fn forced_plug_error(op: BoolOp) -> Option<crate::KernelError> {
        PLUG_FAILS.with(|f| f.borrow().contains(&op)).then(|| crate::KernelError::Failed("the plug's boolean failed".into()))
    }

    /// `run` with the plug's booleans `ops` failing.
    fn with_plug_failing<R>(ops: &[BoolOp], run: impl FnOnce() -> R) -> R {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                PLUG_FAILS.with(|f| f.borrow_mut().clear());
            }
        }
        PLUG_FAILS.with(|f| *f.borrow_mut() = ops.to_vec());
        let _reset = Reset;
        run()
    }

    /// `run` with the loop check failing to run, each call giving `error()`.
    fn with_loop_check_error<R>(error: impl Fn() -> Option<crate::KernelError> + 'static, run: impl FnOnce() -> R) -> R {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                LOOP_CHECK_ERROR.with(|f| *f.borrow_mut() = None);
            }
        }
        LOOP_CHECK_ERROR.with(|f| *f.borrow_mut() = Some(Box::new(error)));
        let _reset = Reset;
        run()
    }

    fn loop_check_cannot_run() -> Option<crate::KernelError> {
        Some(crate::KernelError::Failed("the loop check could not run".into()))
    }

    /// The planar heal of the round at (1, 1), which heals and passes its check
    /// ([`deleting_a_pocket_round_inside_the_plate_extends_its_walls`]), is refused where the loop
    /// check of its result cannot run: an unchecked result is never kept as if it passed. The
    /// refusal says the check could not run, not that the faces cross. The wedge it then tries
    /// runs the same check, which cannot run either, so it is not kept either.
    #[test]
    fn a_planar_heal_whose_loop_check_cannot_run_is_refused() {
        let pocketed = plate_with_a_pocket();
        let round = pocket_round(&pocketed, 3.0, 3.0);
        let err = with_loop_check_error(loop_check_cannot_run, || delete_faces(&pocketed, &round)).unwrap_err();
        let why = err.to_string();
        assert!(why.contains("could not be checked against the rest of the part"), "{why}");
        assert!(why.contains("the loop check could not run"), "{why}");
        assert!(!why.contains("would run its neighbouring faces"), "{why}");
        // The same pick with the check running heals, as before.
        assert!(delete_faces(&pocketed, &round).is_ok());
    }

    /// The pocket round at (3, 3), which heals when SMLib's check of the heal runs and passes, is
    /// refused where SMLib's check does not run on the healed part (SMLib refuses it): a heal
    /// nobody checked is never kept as if it passed, and the wedge it then tries is not kept
    /// either, for the same reason.
    #[test]
    fn a_planar_heal_smlib_does_not_check_is_refused() {
        let pocketed = plate_with_a_pocket();
        let round = pocket_round(&pocketed, 3.0, 3.0);
        let err = crate::validation::with_check_refused(|| delete_faces(&pocketed, &round)).unwrap_err();
        let why = err.to_string();
        assert!(why.contains("could not be checked against the rest of the part"), "{why}");
        assert!(why.contains("SMLib's check did not run") && why.contains("refused for a test"), "{why}");
        assert!(delete_faces(&pocketed, &round).is_ok(), "checked, the heal is kept as before");
    }

    /// The round at (3, 17), whose planar heal fails its check and is closed by the wedge
    /// ([`deleting_a_pocket_round_whose_sharp_corner_breaks_through_the_side`]), is refused where
    /// the wedge's loop check cannot run. The planar heal's result fails SMLib's local check
    /// (SmFace test #38) before its loop check is reached; the wedge's result reaches its loop
    /// check, which cannot run, and the wedge is not kept. The refusal is the planar heal's,
    /// naming the test its result failed.
    #[test]
    fn a_wedge_heal_whose_loop_check_cannot_run_is_refused() {
        let pocketed = plate_with_a_pocket();
        let round = pocket_round(&pocketed, 3.0, 17.0);
        let err = with_loop_check_error(loop_check_cannot_run, || delete_faces(&pocketed, &round)).unwrap_err();
        let why = err.to_string();
        assert!(why.contains("would run its neighbouring faces through the rest of the part"), "{why}");
        assert!(why.contains("SmFace::Test #38"), "{why}");
    }

    /// A Delete Face stopped while its loop check runs gives the stop's own error back: neither
    /// the heal kept unchecked, nor a refusal.
    #[test]
    fn a_stopped_loop_check_gives_the_stop_back() {
        let pocketed = plate_with_a_pocket();
        let round = pocket_round(&pocketed, 3.0, 3.0);
        let stop = solidcraft_smlib::stop::Stop::new();
        let stopping = || {
            if let Some(s) = solidcraft_smlib::stop::current() {
                s.stop();
            }
            Some(crate::KernelError::Failed("cancelled".into()))
        };
        let err = stop.within(|| with_loop_check_error(stopping, || delete_faces(&pocketed, &round))).unwrap_err();
        assert!(stop.is_stopped());
        assert_eq!(err, crate::KernelError::Failed("cancelled".into()), "{err}");
    }

    /// An L bracket 40 wide with 4 thick legs 60 long (the base y -30..30, z 0..4, the upright
    /// y -30..-26, z 0..60), its inner corner rounded r5 (about y = -21, z = 9) and its outer
    /// corner by `outer` (about y = -30 + outer, z = outer).
    fn rounded_bracket(outer: f64) -> crate::Body {
        let base = box_solid(Vec3::new(-20.0, -30.0, 0.0), Vec3::new(20.0, 30.0, 4.0)).unwrap();
        let upright = box_solid(Vec3::new(-20.0, -30.0, 4.0), Vec3::new(20.0, -26.0, 60.0)).unwrap();
        let l = boolean(&base, &upright, BoolOp::Union).unwrap().unwrap();
        let inner = fillet(&l, &[Vec3::new(0.0, -26.0, 4.0)], 5.0).unwrap();
        fillet(&inner, &[Vec3::new(0.0, -30.0, 0.0)], outer).unwrap()
    }

    /// The bracket's inner r5 round.
    fn inner_round(b: &crate::Body) -> Vec<usize> {
        let round = faces_where(b, |p| ((p.y + 21.0).det_hypot(p.z - 9.0) - 5.0).abs() < 1e-2);
        assert_eq!(round.len(), 1, "{round:?}");
        round
    }

    /// The inner round of a bracket whose outer round is r10 (about y = -20, z = 10) comes off
    /// with the inner corner made sharp again: the corner (-26, 4) is 6√2 < 10 from the outer
    /// round's axis, inside the wall. The bracket is then the L, 40 × (60·4 + 56·4) = 18560, less
    /// the outer round's corner, 40 × (10² - π 10²/4).
    #[test]
    fn deleting_an_inner_round_of_a_bracket_restores_its_sharp_corner() {
        let bracket = rounded_bracket(10.0);
        let healed = delete_faces(&bracket, &inner_round(&bracket)).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        let want = 18560.0 - 40.0 * (100.0 - 25.0 * std::f64::consts::PI);
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
    }

    /// T-3331: with the outer corner rounded r18 (about y = -12, z = 18), the inner corner
    /// (-26, 4) is √(14² + 14²) ≈ 19.8 from the outer round's axis, past the round: the r18 round
    /// leaves the corner 0.27 thick only because the r5 round fills it. Delete Face grew the
    /// inner walls out to the sharp corner and kept the r18 round, so each end face's loop ran
    /// across itself where the walls passed the round: a bow tie with the triangle beyond the
    /// round turned inside out, shown with its normals flipped. SMLib's check compares two loops
    /// of a face (test #38), never one loop with itself, so that body passed it. Now the fold is
    /// found and the round's wedge is taken away instead, trimmed against every face: with the
    /// r5 round gone nothing joins the legs past the r18 round, and the bracket is its two legs.
    ///
    /// Closed form: the L's section, 60·4 + 56·4 = 464, less the outer round's corner,
    /// 18² - π 18²/4, gives back the part of that corner outside the L, the lobe past the inner
    /// walls: with u = y + 12, ∫ (14 - √(18² - u²)) du from u = -14 to -√128 (where the round
    /// meets z = 4), all over 40 wide.
    #[test]
    fn deleting_an_inner_round_whose_sharp_corner_lies_past_the_outer_round_leaves_the_two_legs() {
        let bracket = rounded_bracket(18.0);
        let healed = delete_faces(&bracket, &inner_round(&bracket)).unwrap();
        assert!(crate::failing_check(&healed).unwrap().passed(), "{:?}", crate::failing_check(&healed));
        let edge = |u: f64| (u * (324.0 - u * u).sqrt() + 324.0 * (u / 18.0).det_asin()) / 2.0;
        let meet = -(128.0f64.sqrt());
        let lobe = 14.0 * (meet + 14.0) - (edge(meet) - edge(-14.0));
        let want = 40.0 * (464.0 - (324.0 - 81.0 * std::f64::consts::PI) + lobe);
        assert!((healed.volume_at(1e-8).unwrap() - want).abs() < 1e-6, "{} against {want}", healed.volume_at(1e-8).unwrap());
        assert_eq!(healed.lumps().unwrap().len(), 2);
        // No inside-out triangle past the round: the old sharp corner is outside the part.
        assert_eq!(healed.classify_point(Vec3::new(0.0, -25.5, 4.5)).unwrap(), crate::PointClass::Outside);
        assert_eq!(healed.classify_point(Vec3::new(0.0, -28.0, 40.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(healed.classify_point(Vec3::new(0.0, 0.0, 2.0)).unwrap(), crate::PointClass::Inside);
    }

    /// A round beside a curved neighbour goes to fillet removal: the sharp boss comes back.
    #[test]
    fn deleting_a_round_beside_a_cylinder_gives_the_sharp_boss() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let sharp = 6000.0 + 200.0 * std::f64::consts::PI;
        let round_at = |b: &crate::Body| {
            let record = crate::brep_record(b).unwrap();
            (0..record.faces.len())
                .filter(|i| {
                    !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
                })
                .collect::<Vec<usize>>()
        };
        for edge in [Vec3::new(25.0, 15.0, 5.0), Vec3::new(25.0, 15.0, 13.0)] {
            let rounded = fillet(&bossed, &[edge], 1.0).unwrap();
            let round = round_at(&rounded);
            assert_eq!(round.len(), 1, "{edge:?}: {round:?}");
            let back = delete_faces(&rounded, &round).unwrap();
            let v = back.volume_at(1e-3).unwrap();
            assert!((v - sharp).abs() < 1e-6 * sharp, "{edge:?}: {v}");
            assert_eq!(back.face_count(), 8, "{edge:?}");
            assert_eq!(back.unmeshed_faces(), 0);
        }
    }

    #[test]
    fn deleting_a_round_on_a_small_boss_gives_the_sharp_boss() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(0.4, 0.3, 0.05)).unwrap();
        let boss = cylinder(Vec3::new(0.2, 0.15, 0.05), Vec3::Z, 0.05, 0.08).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let sharp = 0.006 + 0.0002 * std::f64::consts::PI;
        let rounded = fillet(&bossed, &[Vec3::new(0.25, 0.15, 0.05)], 0.01).unwrap();
        let record = crate::brep_record(&rounded).unwrap();
        let round: Vec<usize> = (0..record.faces.len())
            .filter(|i| {
                !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
            })
            .collect();
        assert_eq!(round.len(), 1, "{round:?}");
        let back = delete_faces(&rounded, &round).unwrap();
        let v = back.volume_at(1e-9).unwrap();
        assert!((v - sharp).abs() < 1e-6 * sharp, "{v}");
        // The plate's faces 2·(0.4·0.3) + 2·(0.4·0.05) + 2·(0.3·0.05) = 0.31, and the boss's
        // lateral 2π·0.05·0.08 = 0.008π.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 0.31 + 0.008 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 8);
    }

    /// A hole's chamfer (a cone between the top and the wall) is removed: the plain hole returns.
    #[test]
    fn deleting_a_hole_chamfer_gives_the_plain_hole() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let plain = holed.volume_at(1e-3).unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 1.0).unwrap();
        let record = crate::brep_record(&chamfered).unwrap();
        let cone: Vec<usize> =
            (0..record.faces.len()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cone { .. }))).collect();
        assert_eq!(cone.len(), 1, "{cone:?}");
        let back = delete_faces(&chamfered, &cone).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - plain).abs() < 1e-6 * plain, "{v} vs {plain}");
        assert_eq!(back.face_count(), holed.face_count());
        assert_eq!(back.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&back));
    }

    /// A hole's chamfer left as a groove round a plug joined back into the hole: deleting its cone
    /// fills the groove, giving back the plain block.
    #[test]
    fn deleting_a_chamfer_groove_round_a_plug_fills_it() {
        let block = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let plain = block.volume_at(1e-3).unwrap();
        let pin = cylinder(Vec3::ZERO, Vec3::Z, 3.0, 11.0).unwrap();
        let holed = boolean(&block, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(0.0, -3.0, 10.0)], 1.0).unwrap();
        let plug = cylinder(Vec3::ZERO, Vec3::Z, 3.0, 10.0).unwrap();
        let plugged = boolean(&chamfered, &plug, BoolOp::Union).unwrap().unwrap();
        let record = crate::brep_record(&plugged).unwrap();
        let cone: Vec<usize> =
            (0..record.faces.len()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cone { .. }))).collect();
        assert_eq!(cone.len(), 1, "{cone:?}");
        let back = delete_faces(&plugged, &cone).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - plain).abs() < 1e-6 * plain, "{v} vs {plain}");
        assert_eq!(back.unmeshed_faces(), 0);
    }

    /// Three open notches 7 mm apart through a block's side, their top arcs chamfered so the
    /// chamfers meet in ridges, the middle notch filled by a plug: deleting the middle chamfer
    /// fills its groove and runs the next chamfers on to the side, as if it had never been made.
    /// Both ways of joining the plug (the plug the target, or the block) heal.
    #[test]
    fn deleting_a_notch_chamfer_groove_between_chamfers_round_a_plug_fills_it() {
        let notched = |chamfered: &[f64]| {
            let mut body = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 0.0, 10.0)).unwrap();
            for x in [-7.0, 0.0, 7.0] {
                let pocket = cylinder(Vec3::new(x, 0.5, 0.0), Vec3::Z, 3.0, 11.0).unwrap();
                body = boolean(&body, &pocket, BoolOp::Cut).unwrap().unwrap();
            }
            let edges: Vec<Vec3> = chamfered.iter().map(|&x| Vec3::new(x, -2.5, 10.0)).collect();
            chamfer(&body, &edges, 1.0).unwrap()
        };
        let disc = cylinder(Vec3::new(0.0, 0.5, 0.0), Vec3::Z, 3.0, 10.0).unwrap();
        let half = box_solid(Vec3::new(-5.0, -5.0, 0.0), Vec3::new(5.0, 0.0, 10.0)).unwrap();
        let plug = boolean(&disc, &half, BoolOp::Intersect).unwrap().unwrap();
        let want = boolean(&plug, &notched(&[-7.0, 7.0]), BoolOp::Union).unwrap().unwrap().volume_at(1e-3).unwrap();
        let block = notched(&[-7.0, 0.0, 7.0]);
        for plugged in [boolean(&plug, &block, BoolOp::Union).unwrap().unwrap(), boolean(&block, &plug, BoolOp::Union).unwrap().unwrap()] {
            let cone = plugged.nearest_face(Vec3::new(0.0, -3.0, 9.5)).unwrap().1;
            let back = delete_faces(&plugged, &[cone]).unwrap();
            let v = back.volume_at(1e-3).unwrap();
            assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
            assert_eq!(back.unmeshed_faces(), 0);
        }
    }

    fn cylinder_faces(body: &crate::Body) -> Vec<usize> {
        let record = crate::brep_record(body).unwrap();
        (0..record.faces.len()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cylinder { .. }))).collect()
    }

    /// The wall under a hole's chamfer is no chamfer, so the fillet removal still refuses it; the
    /// chamfer's cone then runs on to its apex: the hole becomes a cone to a point, 4 deep.
    #[test]
    fn deleting_the_wall_under_a_hole_chamfer_runs_the_chamfer_to_a_point() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 1.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let e = super::heal_selection(&chamfered, &wall).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{e}");
        let pointed = delete_faces(&chamfered, &wall).unwrap();
        cone_hole(&pointed, 6000.0 - 64.0 * std::f64::consts::PI / 3.0, &chamfered);
    }

    /// The wall of a boss under its top chamfer is no chamfer either: the boss does not become a cone.
    #[test]
    fn deleting_the_wall_under_a_boss_chamfer_is_still_refused() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let chamfered = chamfer(&bossed, &[Vec3::new(25.0, 15.0, 13.0)], 1.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let e = delete_faces(&chamfered, &wall).unwrap_err().to_string();
        assert!(e.contains("to remove a tangent chain of rounds, select all the round faces"), "{e}");
    }

    /// The wall of a wide hole under its chamfer: the chamfer's cone runs on past the bottom (its
    /// apex 6 under it), so the hole goes through as a cone, r 11 at the top and r 6 at the bottom.
    #[test]
    fn deleting_the_wall_under_a_wide_hole_chamfer_gives_a_conical_through_hole() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 10.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(30.0, 15.0, 5.0)], 1.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let through = delete_faces(&chamfered, &wall).unwrap();
        cone_hole(&through, 6000.0 - 1115.0 * std::f64::consts::PI / 3.0, &chamfered);
    }

    /// Checks a hole whose chamfer ran on as a cone: `volume`, the plate's six faces and the
    /// cone, sound, and no edge wider than in `was`.
    fn cone_hole(b: &crate::Body, volume: f64, was: &crate::Body) {
        let v = b.volume_at(1e-3).unwrap();
        assert!((v - volume).abs() < 1e-6 * volume, "{v} vs {volume}");
        assert_eq!(b.face_count(), 7);
        assert_eq!(cone_faces(b, false).len(), 1);
        assert!(cylinder_faces(b).is_empty());
        assert_eq!(b.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(b) <= widest_edge_tolerance(was), "{}", widest_edge_tolerance(b));
        sound(b);
        // the cone run on is the chamfer, grown
        let (cone, chamfer) = (cone_faces(b, false)[0], cone_faces(was, false)[0]);
        let origins = &b.history().unwrap().faces[cone].origins;
        assert!(origins.contains(&crate::history::FaceOrigin::Face { operand: 0, face: chamfer }), "{origins:?}");
    }

    /// A plate 10 high with a hole `depth` deep from the top (through when `None`): r 3, or with
    /// a counterbore r 5.5 down to z 3.5 over a bore of radius `under` when that is given; the
    /// top edge chamfered by `c`.
    fn holed_plate(depth: Option<f64>, under: Option<f64>, c: f64) -> crate::Body {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let bottom = depth.map_or(-1.0, |d| 10.0 - d);
        let bore = cylinder(Vec3::new(20.0, 15.0, bottom), Vec3::Z, under.unwrap_or(3.0), 11.0 - bottom).unwrap();
        b = boolean(&b, &bore, BoolOp::Cut).unwrap().unwrap();
        let mut rim = 23.0;
        if under.is_some() {
            let wide = cylinder(Vec3::new(20.0, 15.0, 3.5), Vec3::Z, 5.5, 7.5).unwrap();
            b = boolean(&b, &wide, BoolOp::Cut).unwrap().unwrap();
            rim = 25.5;
        }
        chamfer(&b, &[Vec3::new(rim, 15.0, 10.0)], c).unwrap()
    }

    /// A blind hole: its wall and floor together run the chamfer to a point 4 under the top. The
    /// wall alone (its floor would stay as an end the plug cannot close against) keeps the plain
    /// refusal. A floor short of the apex gives the same cone: it runs on into the plate under the
    /// floor, as it runs past a through hole's underside (the plain heal extends the neighbours).
    #[test]
    fn a_blind_holes_wall_runs_its_chamfer_on_only_with_its_floor() {
        let blind = holed_plate(Some(6.0), None, 1.0);
        let wall = cylinder_faces(&blind);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let floor = faces_where(&blind, |p| (p.z - 4.0).abs() < 1e-6);
        assert_eq!(floor.len(), 1, "{floor:?}");
        let plain = super::heal_selection(&blind, &wall).map(|_| ()).map_err(|e| e.to_string());
        assert!(plain.is_err());
        assert_eq!(delete_faces(&blind, &wall).map(|_| ()).map_err(|e| e.to_string()), plain);
        let both: Vec<usize> = wall.iter().chain(&floor).copied().collect();
        let pointed = delete_faces(&blind, &both).unwrap();
        cone_hole(&pointed, 12000.0 - 64.0 * std::f64::consts::PI / 3.0, &blind);
        let shallow = holed_plate(Some(2.0), None, 1.0);
        let floor = faces_where(&shallow, |p| (p.z - 8.0).abs() < 1e-6);
        let both: Vec<usize> = cylinder_faces(&shallow).into_iter().chain(floor).collect();
        assert_eq!(both.len(), 2, "{both:?}");
        let dimple = delete_faces(&shallow, &both).unwrap();
        cone_hole(&dimple, 12000.0 - 64.0 * std::f64::consts::PI / 3.0, &shallow);
    }

    /// A counterbore's wall under its chamfer ends on the step down to the bore, not on a face
    /// across the whole hole: the plug's end would close the bore, so the plain refusal stands.
    #[test]
    fn a_chamfered_counterbores_wall_keeps_the_plain_refusal() {
        // a wide step, and a narrow one (bore r 5.3 under the r 5.5 counterbore)
        for bore in [3.0, 5.3] {
            let counterbored = holed_plate(None, Some(bore), 0.5);
            let wall: Vec<usize> =
                cylinder_faces(&counterbored).into_iter().filter(|&f| faces_where(&counterbored, |p| p.z > 3.4).contains(&f)).collect();
            assert_eq!(wall.len(), 1, "{bore}: {wall:?}");
            let plain = super::heal_selection(&counterbored, &wall).map(|_| ()).map_err(|e| e.to_string());
            assert!(plain.is_err());
            assert_eq!(delete_faces(&counterbored, &wall).map(|_| ()).map_err(|e| e.to_string()), plain, "{bore}");
        }
    }

    /// A plate `thick` high with a r 10 hole through it, its top edge chamfered by 1.
    fn chamfered_hole(thick: f64) -> crate::Body {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, thick)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 10.0, thick + 2.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        chamfer(&holed, &[Vec3::new(30.0, 15.0, thick)], 1.0).unwrap()
    }

    /// The plan's chamfered hole (r 10, chamfer 1): its wall alone in a 20 mm plate leaves the
    /// plate less an 11 mm deep cone, in a 10 mm plate a conical through hole (r 1 at the
    /// bottom); deleting that cone then gives the plain plate.
    #[test]
    fn deleting_a_chamfered_holes_wall_runs_the_cone_to_its_apex_and_the_cone_then_goes() {
        use std::f64::consts::PI;
        for (thick, volume) in [(20.0, 24000.0 - 121.0 * 11.0 * PI / 3.0), (10.0, 12000.0 - 1330.0 * PI / 3.0)] {
            let chamfered = chamfered_hole(thick);
            let pointed = delete_faces(&chamfered, &cylinder_faces(&chamfered)).unwrap();
            cone_hole(&pointed, volume, &chamfered);
            let plain = delete_faces(&pointed, &cone_faces(&pointed, false)).unwrap();
            let v = plain.volume_at(1e-3).unwrap();
            assert!((v - 1200.0 * thick).abs() < 1e-6 * 1200.0 * thick, "{thick}: {v}");
            assert_eq!(plain.face_count(), 6, "{thick}");
        }
    }

    /// A plate with a pin (r 5, 10 high) whose top edge is chamfered by 1.
    fn chamfered_pin() -> crate::Body {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 10.0).unwrap();
        let pinned = boolean(&plate, &pin, BoolOp::Union).unwrap().unwrap();
        chamfer(&pinned, &[Vec3::new(25.0, 15.0, 15.0)], 1.0).unwrap()
    }

    /// A chamfered pin's top alone (its only neighbour is the chamfer's cone): the cone runs on
    /// to its apex 5 over the wall's top, a pointed pin. The neighbours' extension gives it, with
    /// its 16 edges and 11 vertices: the cone run, asked first for an overlap, gives the same
    /// shape with one more of each, and a pin saved before would open as changed.
    #[test]
    fn deleting_a_chamfered_pins_top_gives_the_pointed_pin() {
        use std::f64::consts::PI;
        let chamfered = chamfered_pin();
        let top = faces_where(&chamfered, |p| (p.z - 15.0).abs() < 1e-6);
        assert_eq!(top.len(), 1, "{top:?}");
        assert!(super::heal_selection(&chamfered, &top).is_ok());
        let pointed = delete_faces(&chamfered, &top).unwrap();
        let want = 6000.0 + 225.0 * PI + 125.0 * PI / 3.0;
        let v = pointed.volume_at(1e-3).unwrap();
        assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
        assert_eq!(pointed.face_count(), 8);
        let edges_and_vertices = |b: &crate::Body| {
            let rec = crate::native::brep_record(b).unwrap();
            (rec.edges.len(), rec.vertices.len())
        };
        assert_eq!(edges_and_vertices(&pointed), (16, 11));
        let cone = super::heal_by_cone(&chamfered, &top).unwrap().unwrap();
        assert_eq!(edges_and_vertices(&cone), (17, 12), "the cone run's own result is told apart by these");
        assert_eq!(cone_faces(&pointed, false).len(), 1);
        assert_eq!(pointed.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(&pointed) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&pointed));
        sound(&pointed);
        let b = pointed.exact_bounds().unwrap();
        assert!((b.max.z - 19.0).abs() < 1e-6, "{:?}", b.max);
    }

    /// A small tip on a large part: a pin of radius 2 chamfered by 1, its tip 1 high, on a 200 x
    /// 200 plate. A slab beside the axis cuts a sliver of about 1e-4 mm³ off the tip's foot, less
    /// than the slack the part's own volume gives the union's check, and the tip's point is
    /// clear: what the two share is measured on its own, and the pick refused. With the slab clear
    /// of the tip the pin gets it.
    #[test]
    fn a_small_tip_grazing_a_slab_on_a_large_part_is_refused() {
        let beside_slab = |x0: f64| {
            let plate = box_solid(Vec3::ZERO, Vec3::new(200.0, 200.0, 5.0)).unwrap();
            let pin = cylinder(Vec3::new(100.0, 100.0, 5.0), Vec3::Z, 2.0, 10.0).unwrap();
            let pinned = boolean(&plate, &pin, BoolOp::Union).unwrap().unwrap();
            let chamfered = chamfer(&pinned, &[Vec3::new(102.0, 100.0, 15.0)], 1.0).unwrap();
            let wall = box_solid(Vec3::new(195.0, 0.0, 5.0), Vec3::new(200.0, 200.0, 18.0)).unwrap();
            let slab = box_solid(Vec3::new(x0, 0.0, 15.01), Vec3::new(200.0, 200.0, 18.0)).unwrap();
            let part = boolean(&boolean(&chamfered, &wall, BoolOp::Union).unwrap().unwrap(), &slab, BoolOp::Union).unwrap().unwrap();
            let top = faces_where(&part, |p| (p.z - 15.0).abs() < 1e-6);
            assert_eq!(top.len(), 1, "{top:?}");
            delete_faces(&part, &top).map(|b| b.face_count() == part.face_count() - 1).map_err(|e| e.to_string())
        };
        let refused = beside_slab(100.96).unwrap_err();
        assert!(refused.ends_with(super::CONE_OVERLAP), "{refused}");
        assert_eq!(beside_slab(101.04), Ok(true));
    }

    /// The plug's union fails on a chamfered pin. A slab that cuts into the tip's side (the tip's
    /// point is clear) makes the neighbours' extension a wrong body: it adds the whole tip,
    /// 64 pi / 3, though part of it is in the slab already. So the pick is refused: for the
    /// overlap where the plug's intersection with the part shows it, and as unchecked where that
    /// fails too. The same pin with nothing beside it still heals by the extension where the
    /// intersection finds nothing.
    #[test]
    fn a_pin_whose_plug_does_not_unite_is_never_run_into_the_part() {
        use std::f64::consts::PI;
        let pin = chamfered_pin();
        let wall = box_solid(Vec3::new(35.0, 0.0, 5.0), Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let slab = box_solid(Vec3::new(21.0, 0.0, 16.0), Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let bracket = boolean(&boolean(&pin, &wall, BoolOp::Union).unwrap().unwrap(), &slab, BoolOp::Union).unwrap().unwrap();
        let top_of = |b: &crate::Body| {
            let top = faces_where(b, |p| (p.z - 15.0).abs() < 1e-6);
            assert_eq!(top.len(), 1, "{top:?}");
            top
        };
        let extended = |b: &crate::Body| {
            let rec = crate::native::brep_record(b).unwrap();
            super::heal_extending_curved(b, &rec, &top_of(b).into_iter().collect()).unwrap().unwrap()
        };
        // what the extension alone gives counts the part of the tip in the slab twice
        let tip = crate::ops::transform(&turned(&[(0.0, 15.0), (4.0, 15.0), (0.0, 19.0)]), Vec3::new(20.0, 15.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
        let shared = boolean(&bracket, &tip.unwrap(), BoolOp::Intersect).unwrap().unwrap().volume_at(1e-3).unwrap();
        assert!(shared > 1.0, "{shared}");
        let added = extended(&bracket).volume_at(1e-3).unwrap() - bracket.volume_at(1e-3).unwrap();
        assert!((added - 64.0 * PI / 3.0).abs() < 1e-2, "{added}");

        let refusal =
            |b: &crate::Body, fails: &[BoolOp]| with_plug_failing(fails, || delete_faces(b, &top_of(b))).map(|_| ()).unwrap_err().to_string();
        let one = refusal(&bracket, &[BoolOp::Union]);
        assert!(one.ends_with(super::CONE_OVERLAP), "{one}");
        for b in [&bracket, &pin] {
            let both = with_plug_failing(&[BoolOp::Union, BoolOp::Intersect], || delete_faces(b, &top_of(b))).map(|_| ()).unwrap_err();
            // a failure, so a feature's certified second run is not skipped
            assert!(matches!(&both, crate::KernelError::Failed(m) if m.ends_with(super::CONE_UNCHECKED)), "{both:?}");
        }
        let healed = with_plug_failing(&[BoolOp::Union], || delete_faces(&pin, &top_of(&pin))).unwrap();
        let counts = |b: &crate::Body| {
            let rec = crate::native::brep_record(b).unwrap();
            (rec.faces.len(), rec.edges.len(), rec.vertices.len())
        };
        assert_eq!(counts(&healed), (8, 16, 11));
        assert_eq!(counts(&healed), counts(&extended(&pin)));
    }

    /// A step of the check for other material in the tip's way that fails is no clear way: where a
    /// point of the plug cannot be classified, and where a large part (the slack for measuring it
    /// hides a small overlap) needs the intersection and that fails, the pick is refused in words
    /// and the neighbours are not extended.
    #[test]
    fn a_pin_whose_way_cannot_be_checked_is_refused() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(200.0, 200.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(100.0, 100.0, 5.0), Vec3::Z, 2.0, 10.0).unwrap();
        let large = chamfer(&boolean(&plate, &pin, BoolOp::Union).unwrap().unwrap(), &[Vec3::new(102.0, 100.0, 15.0)], 1.0).unwrap();
        let small = chamfered_pin();
        let delete_top = |b: &crate::Body| {
            let top = faces_where(b, |p| (p.z - 15.0).abs() < 1e-6);
            assert_eq!(top.len(), 1, "{top:?}");
            delete_faces(b, &top)
        };
        let unchecked = |r: crate::Result<crate::Body>| {
            let e = r.map(|_| ()).unwrap_err();
            assert!(matches!(&e, crate::KernelError::Failed(m) if m.ends_with(super::CONE_UNCHECKED)), "{e:?}");
        };
        unchecked(with_plug_points_failing(|| delete_top(&small)));
        unchecked(with_plug_failing(&[BoolOp::Intersect], || delete_top(&large)));
        // with nothing failing both heal; the small part does not need the intersection
        assert!(delete_top(&small).is_ok() && delete_top(&large).is_ok());
        assert!(with_plug_failing(&[BoolOp::Intersect], || delete_top(&small)).is_ok());
    }

    /// Both rounds of a mitred elbow, which run into each other at the mitre's tangent points, come
    /// off with no refusal worded: that took over a minute, proving which edges there are smooth,
    /// for a message nobody saw. A pick that is refused has its refusal worded.
    #[test]
    fn a_refusal_is_worded_only_where_the_pick_is_refused() {
        let worded = |f: &dyn Fn()| {
            super::WORDED.with(|n| n.set(0));
            f();
            super::WORDED.with(std::cell::Cell::get)
        };
        let elbow = crate::tests::mitred_elbow(
            &cylinder(Vec3::ZERO, Vec3::Z, 40.0, 120.0).unwrap(),
            &cylinder(Vec3::new(80.0, 0.0, 80.0), -Vec3::X, 40.0, 120.0).unwrap(),
        );
        let r = elbow.record();
        let picks: Vec<Vec3> = (0..r.edges.len())
            .map(|e| crate::heal::edge_points(r, e as u32))
            .filter(|ps| ps.iter().all(|p| (p.x + p.z - 80.0).abs() < 1e-6))
            .map(|ps| ps[2])
            .collect();
        let rounded = fillet(&elbow, &picks, 5.0).unwrap();
        let made = |b: &crate::Body| -> Vec<usize> {
            let faces = &b.history().unwrap().faces;
            (0..faces.len()).filter(|&i| faces[i].change == crate::history::Change::Generated).collect()
        };
        let both = made(&rounded);
        assert_eq!(both.len(), 2, "{both:?}");
        let at_once = worded(&|| {
            let healed = delete_faces(&rounded, &both).unwrap();
            let [got, before] = [&healed, &elbow].map(|b| crate::measure(b).unwrap().volume);
            assert!((got - before).abs() < 1e-6 * before, "volume {got}, the elbow's {before}");
        });
        assert_eq!(at_once, 0, "a refusal was worded for a pick that heals");

        // a block's top beside a round on one of its edges
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let block = fillet(&block, &[Vec3::new(20.0, 30.0, 20.0)], 5.0).unwrap();
        let top = faces_where(&block, |p| (p.z - 20.0).abs() < 1e-9 && (p.y - 30.0).det_hypot(p.x - 20.0) > 5.0 + 1e-6);
        let refused = worded(&|| {
            let why = delete_faces(&block, &top[..1]).unwrap_err().to_string();
            assert!(why.contains(&format!("face {} (a plane), borders face", top[0])), "{why}");
        });
        assert!(refused > 0);
    }

    /// The cone run's result is taken only where the neighbours' extension does not heal: it finds
    /// nothing, or fails. With no cone either, the refusal or the extension's error stands.
    #[test]
    fn the_cone_run_answers_only_where_the_extension_does_not_heal() {
        let chamfered = chamfered_pin();
        let top = faces_where(&chamfered, |p| (p.z - 15.0).abs() < 1e-6);
        let rec = crate::native::brep_record(&chamfered).unwrap();
        let del: std::collections::BTreeSet<usize> = top.iter().copied().collect();
        let extended = || super::heal_extending_curved(&chamfered, &rec, &del).unwrap();
        let cone = || super::heal_by_cone(&chamfered, &top).unwrap();
        let edges = |b: crate::Body| crate::native::brep_record(&b).unwrap().edges.len();
        let refused = || super::fail("refused");
        let failed = || Err(crate::KernelError::Failed("the extension failed".into()));
        assert_eq!(edges(super::extension_or_cone(Ok(extended()), cone(), refused).unwrap()), 16);
        assert_eq!(edges(super::extension_or_cone(Ok(None), cone(), refused).unwrap()), 17);
        assert_eq!(edges(super::extension_or_cone(failed(), cone(), refused).unwrap()), 17);
        let said = |r: crate::Result<crate::Body>| r.map(|_| ()).unwrap_err().to_string();
        assert_eq!(said(super::extension_or_cone(Ok(None), None, refused)), refused().to_string());
        assert_eq!(said(super::extension_or_cone(failed(), None, refused)), failed().map(|_| ()).unwrap_err().to_string());
    }

    /// A post standing alone (r 10, 30 high, a 2 mm top chamfer): its top gives the post with a
    /// cone 10 high on it, the chamfer and its run-on one face.
    #[test]
    fn deleting_a_chamfered_posts_top_gives_the_pointed_post() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
        let chamfered = chamfer(&post, &[Vec3::new(10.0, 0.0, 30.0)], 2.0).unwrap();
        let top = faces_where(&chamfered, |p| (p.z - 30.0).abs() < 1e-6);
        assert_eq!(top.len(), 1, "{top:?}");
        assert!(super::heal_selection(&chamfered, &top).is_ok());
        let pointed = delete_faces(&chamfered, &top).unwrap();
        let want = 2800.0 * std::f64::consts::PI + 1000.0 * std::f64::consts::PI / 3.0;
        let v = pointed.volume_at(1e-3).unwrap();
        assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
        assert_eq!(pointed.face_count(), 3);
        assert_eq!(pointed.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(&pointed) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&pointed));
        sound(&pointed);
    }

    /// A cone heal that fails its check where nothing overlaps the plug (here the loop check
    /// cannot run, the first time it is asked) is no overlap: the pick heals as it did before,
    /// by extending the neighbours, not with the cone's refusal.
    #[test]
    fn a_cone_whose_check_fails_without_an_overlap_leaves_the_plain_extension() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
        let chamfered = chamfer(&post, &[Vec3::new(10.0, 0.0, 30.0)], 2.0).unwrap();
        let top = faces_where(&chamfered, |p| (p.z - 30.0).abs() < 1e-6);
        assert_eq!(top.len(), 1, "{top:?}");
        let rec = crate::native::brep_record(&chamfered).unwrap();
        let del: std::collections::BTreeSet<usize> = top.iter().copied().collect();
        let extended = super::heal_extending_curved(&chamfered, &rec, &del).unwrap().unwrap();
        let same = |a: &crate::Body, b: &crate::Body| {
            let (va, vb) = (a.volume_at(1e-3).unwrap(), b.volume_at(1e-3).unwrap());
            a.face_count() == b.face_count() && (va - vb).abs() < 1e-6 * va
        };
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = calls.clone();
        let first_fails = move || {
            counted.set(counted.get() + 1);
            (counted.get() == 1).then(|| crate::KernelError::Failed("the loop check could not run".into()))
        };
        let back = with_loop_check_error(first_fails, || delete_faces(&chamfered, &top)).unwrap();
        assert!(calls.get() >= 1, "the cone run's loop check was never asked");
        assert!(same(&back, &extended));
    }

    /// A stop at any check of the cone run on a pin's top is the run's answer, never "not that
    /// shape".
    #[test]
    fn a_stop_during_the_cone_run_on_a_pin_is_not_a_refusal() {
        let chamfered = chamfered_pin();
        let top = faces_where(&chamfered, |p| (p.z - 15.0).abs() < 1e-6);
        a_stop_is_never_no_heal(|| super::heal_by_cone(&chamfered, &top));
    }

    /// The chamfered pin under an overhang of the same part, 3 over its top or 1 (the tip's apex
    /// is 4 over the top, its middle too in the roof for the second): the tip would run into it,
    /// so the refusal stands. The neighbours extended alone would leave the tip inside the roof.
    /// A roof 3.97 over the top is reached by the last 0.03 of the tip only, a millionth of its
    /// volume, and refused too; 4.03 over it the pin gets its tip.
    #[test]
    fn a_chamfered_pins_top_under_an_overhang_keeps_the_plain_refusal() {
        for roof_at in [18.0, 16.0, 18.97, 19.03] {
            let wall = box_solid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(5.0, 30.0, 20.0)).unwrap();
            let roof = box_solid(Vec3::new(0.0, 0.0, roof_at), Vec3::new(40.0, 30.0, 20.0)).unwrap();
            let walled = boolean(&chamfered_pin(), &wall, BoolOp::Union).unwrap().unwrap();
            let bracket = boolean(&walled, &roof, BoolOp::Union).unwrap().unwrap();
            let top = faces_where(&bracket, |p| (p.z - 15.0).abs() < 1e-6);
            assert_eq!(top.len(), 1, "{roof_at}: {top:?}");
            let plain = super::heal_selection(&bracket, &top).map(|_| ()).map_err(|e| e.to_string());
            if roof_at > 19.0 {
                let added = delete_faces(&bracket, &top).unwrap().volume_at(1e-3).unwrap() - bracket.volume_at(1e-3).unwrap();
                assert!((added - 64.0 * std::f64::consts::PI / 3.0).abs() < 1e-2, "{roof_at}: {added}");
                continue;
            }
            assert!(plain.as_ref().is_err_and(|e| e.ends_with(super::CONE_OVERLAP)), "{roof_at}: {plain:?}");
            assert_eq!(delete_faces(&bracket, &top).map(|_| ()).map_err(|e| e.to_string()), plain, "{roof_at}");
        }
    }

    /// A pin's pointed tip deleted: the pin's wall (a cylinder) cannot close it, so the plain
    /// heal refuses; the circle the tip stands on lies on a plane the tip does not, so it is
    /// capped flat there: the plain pin up to the chamfer's rim, 9 high.
    #[test]
    fn deleting_a_pointed_pins_tip_gives_the_flat_pin() {
        let pointed = delete_faces(&chamfered_pin(), &faces_where(&chamfered_pin(), |p| (p.z - 15.0).abs() < 1e-6)).unwrap();
        let tip = cone_faces(&pointed, false);
        assert_eq!(tip.len(), 1, "{tip:?}");
        assert!(super::heal_selection(&pointed, &tip).is_err());
        let flat = delete_faces(&pointed, &tip).unwrap();
        flat_pin(&flat, 6000.0 + 225.0 * std::f64::consts::PI, 14.0, &pointed);
    }

    /// Checks a pin capped flat: `volume`, the plate's six faces, the wall and the cap at
    /// `height`, sound, and no edge wider than in `was`.
    fn flat_pin(b: &crate::Body, volume: f64, height: f64, was: &crate::Body) {
        let v = b.volume_at(1e-3).unwrap();
        assert!((v - volume).abs() < 1e-6 * volume, "{v} vs {volume}");
        assert_eq!(b.face_count(), 8);
        assert_eq!(cylinder_faces(b).len(), 1);
        assert_eq!(faces_where(b, |p| (p.z - height).abs() < 1e-6).len(), 1);
        assert!((b.exact_bounds().unwrap().max.z - height).abs() < 1e-6);
        assert_eq!(b.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(b) <= widest_edge_tolerance(was), "{}", widest_edge_tolerance(b));
        sound(b);
    }

    /// A stop at any check of the flat cap (its cut, its checks) is the cap's answer, never "not
    /// that shape", which would leave the plain refusal.
    #[test]
    fn a_stop_during_the_flat_cap_is_not_a_refusal() {
        let chamfered = chamfered_pin();
        let pointed = delete_faces(&chamfered, &faces_where(&chamfered, |p| (p.z - 15.0).abs() < 1e-6)).unwrap();
        let tip = cone_faces(&pointed, false);
        assert_eq!(tip.len(), 1, "{tip:?}");
        a_stop_is_never_no_heal(|| super::heal_by_flat_cap(&pointed, &tip));
    }

    /// The flat cap's result is checked like any other: where its loop check cannot run the plain
    /// refusal stands, and where it is stopped the stop is the answer.
    #[test]
    fn a_flat_cap_whose_loop_check_cannot_run_is_refused_and_a_stop_is_passed_on() {
        let chamfered = chamfered_pin();
        let pointed = delete_faces(&chamfered, &faces_where(&chamfered, |p| (p.z - 15.0).abs() < 1e-6)).unwrap();
        let tip = cone_faces(&pointed, false);
        let plain = super::heal_selection(&pointed, &tip).unwrap_err().to_string();
        let err = with_loop_check_error(loop_check_cannot_run, || delete_faces(&pointed, &tip)).unwrap_err();
        assert_eq!(err.to_string(), plain);
        let stop = solidcraft_smlib::stop::Stop::new();
        let stopping = || {
            if let Some(s) = solidcraft_smlib::stop::current() {
                s.stop();
            }
            Some(crate::KernelError::Failed("cancelled".into()))
        };
        let err = stop.within(|| with_loop_check_error(stopping, || delete_faces(&pointed, &tip))).unwrap_err();
        assert!(stop.is_stopped());
        assert_eq!(err, crate::KernelError::Failed("cancelled".into()), "{err}");
    }

    /// A pin (r 5, 10 high) with a dome on it (a half ball of r 5): the dome deleted gives the
    /// pin a flat top at the dome's rim.
    #[test]
    fn deleting_a_dome_on_a_pin_gives_a_flat_top() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 10.0).unwrap();
        let ball = crate::sphere(Vec3::new(20.0, 15.0, 15.0), 5.0).unwrap();
        let pinned = boolean(&plate, &pin, BoolOp::Union).unwrap().unwrap();
        let domed = boolean(&pinned, &ball, BoolOp::Union).unwrap().unwrap();
        let record = crate::brep_record(&domed).unwrap();
        let dome: Vec<usize> =
            (0..record.faces.len()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Sphere { .. }))).collect();
        assert!(!dome.is_empty());
        let flat = delete_faces(&domed, &dome).unwrap();
        flat_pin(&flat, 6000.0 + 250.0 * std::f64::consts::PI, 15.0, &domed);
    }

    /// A thin post beside the pointed pin, outside its rim but inside the box over it: cutting
    /// the tip off flat would cut the post too, so the plain refusal stands.
    #[test]
    fn a_pointed_pins_tip_beside_a_post_keeps_the_plain_refusal() {
        let pointed = delete_faces(&chamfered_pin(), &faces_where(&chamfered_pin(), |p| (p.z - 15.0).abs() < 1e-6)).unwrap();
        let post = cylinder(Vec3::new(24.5, 19.5, 5.0), Vec3::Z, 0.3, 15.0).unwrap();
        let beside = boolean(&pointed, &post, BoolOp::Union).unwrap().unwrap();
        let tip = cone_faces(&beside, false);
        assert_eq!(tip.len(), 1, "{tip:?}");
        let plain = super::heal_selection(&beside, &tip).map(|_| ()).map_err(|e| e.to_string());
        assert!(plain.is_err());
        assert_eq!(delete_faces(&beside, &tip).map(|_| ()).map_err(|e| e.to_string()), plain);
    }

    /// The control for the cap: a plain pin's top lies on the plane of the circle it leaves, so
    /// it is no lump to cap (capping it would give the face just deleted): deleting it gives
    /// exactly what the plain heal gives.
    #[test]
    fn deleting_a_plain_pins_top_is_the_plain_heal() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 10.0).unwrap();
        let pinned = boolean(&plate, &pin, BoolOp::Union).unwrap().unwrap();
        let top = faces_where(&pinned, |p| (p.z - 15.0).abs() < 1e-6);
        assert_eq!(top.len(), 1, "{top:?}");
        let outcome = |r: crate::Result<crate::Body>| r.map(|b| (b.face_count(), b.volume_at(1e-3).unwrap())).map_err(|e| e.to_string());
        assert_eq!(outcome(delete_faces(&pinned, &top)), outcome(super::heal_selection(&pinned, &top)));
    }

    /// The control for the pin: a square boss with its top edges chamfered. Its chamfers are
    /// planes, so no cone runs on: deleting its top gives exactly what the plain heal gives.
    #[test]
    fn deleting_a_chamfered_square_boss_top_is_the_plain_heal() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = box_solid(Vec3::new(15.0, 10.0, 5.0), Vec3::new(25.0, 20.0, 15.0)).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let rim = [Vec3::new(20.0, 10.0, 15.0), Vec3::new(20.0, 20.0, 15.0), Vec3::new(15.0, 15.0, 15.0), Vec3::new(25.0, 15.0, 15.0)];
        let chamfered = chamfer(&bossed, &rim, 1.0).unwrap();
        let top = faces_where(&chamfered, |p| (p.z - 15.0).abs() < 1e-6);
        assert_eq!(top.len(), 1, "{top:?}");
        let outcome = |r: crate::Result<crate::Body>| r.map(|b| (b.face_count(), b.volume_at(1e-3).unwrap())).map_err(|e| e.to_string());
        assert_eq!(outcome(delete_faces(&chamfered, &top)), outcome(super::heal_selection(&chamfered, &top)));
    }

    /// #36310: a blind hole (r 10, 4 deep) under a 1 mm chamfer, its wall and floor deleted, or its
    /// wall alone, which grows to take the floor. The chamfer's cone is `z = t - 11 + r` for a plate `t` thick, so in 5 mm it
    /// comes out through the underside with radius 6: `6000 - 5 pi (11² + 11 6 + 6²) / 3`, where
    /// the plain heal gave the whole cone's 6000 - 1331 pi / 3 with its tip 6 below the plate.
    /// In 10.95 mm only the last 0.05 comes out. In 20 mm the tip is inside and the plain heal
    /// is right, so it is kept as it was.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form volumes, not geometry
    fn deleting_a_blind_chamfered_holes_wall_trims_the_cone_by_the_underside() {
        use std::f64::consts::PI;
        for thick in [5.0, 7.0, 10.95, 20.0] {
            let blind = blind_chamfered_hole(thick, None);
            let out = (11.0_f64 - thick).max(0.0);
            let expected = 1200.0 * thick - PI * (1331.0 - out.powi(3)) / 3.0;
            let wall = cylinder_faces(&blind);
            let floor = faces_where(&blind, |p| (p.z - (thick - 4.0)).abs() < 1e-9 && (p.x - 20.0).hypot(p.y - 15.0) < 10.1);
            assert_eq!((wall.len(), floor.len()), (1, 1), "{thick}");
            let picks = [wall[0], floor[0]];
            let grown = super::delete_faces_grown(&blind, &wall).unwrap();
            assert_eq!(grown.added, floor, "{thick}");
            for healed in [delete_faces(&blind, &picks).unwrap(), grown.body] {
                let v = healed.volume_at(1e-6).unwrap();
                assert!((v - expected).abs() < 1e-7 * expected, "{thick} {picks:?}: {v} vs {expected}");
                assert_eq!(healed.face_count(), 7, "{thick} {picks:?}");
                assert_eq!(cone_faces(&healed, false).len(), 1, "{thick} {picks:?}");
                assert_eq!(crate::validity::crossing(&healed).unwrap(), None, "{thick} {picks:?}");
                if thick == 20.0 {
                    let plain = super::heal_selection(&blind, &picks).unwrap();
                    assert_eq!(healed.record(), plain.record(), "{picks:?}");
                }
                // the cone is still the chamfer's face, and every other face its own
                let history = healed.history().unwrap();
                let from: std::collections::BTreeSet<_> = history.faces.iter().flat_map(|f| f.origins.iter().copied()).collect();
                let kept: std::collections::BTreeSet<_> = (0..blind.face_count())
                    .filter(|f| *f != wall[0] && *f != floor[0])
                    .map(|face| crate::history::FaceOrigin::Face { operand: 0, face })
                    .collect();
                assert_eq!(from, kept, "{thick} {picks:?}");
            }
        }
    }

    /// #36310 review: a floor thinner than a fiftieth of the hole's radius (0.15 of 10) lets the
    /// cone through the underside too, with radius 6.85 there; a bore along either axis whose top
    /// is 0.1 under the floor is crossed by the cone the same either way.
    #[test]
    fn a_thin_floor_over_air_does_not_hide_that_the_cone_needs_trimming() {
        use std::f64::consts::PI;
        let picks = |b: &crate::Body, thick: f64| {
            faces_where(b, |p| {
                let rho = Vec3::new(p.x, p.y, 0.0).distance(Vec3::new(20.0, 15.0, 0.0));
                p.z > thick - 4.0 - 1e-9 && p.z < thick - 1.0 + 1e-9 && rho < 10.0 + 1e-3
            })
        };
        let thin = blind_chamfered_hole(4.15, None);
        let expected = 1200.0 * 4.15 - PI * (1331.0 - 6.85 * 6.85 * 6.85) / 3.0;
        let v = delete_faces(&thin, &picks(&thin, 4.15)).unwrap().volume_at(1e-6).unwrap();
        assert!((v - expected).abs() < 1e-6 * expected, "{v} vs {expected}");
        // The bores: each is the plate less the bore and the cone, as cuts make it.
        let volumes = [(Vec3::new(-1.0, 15.0, 14.9), Vec3::X), (Vec3::new(20.0, -1.0, 14.9), Vec3::Y)].map(|(from, along)| {
            let bore = cylinder(from, along, 1.0, 42.0).unwrap();
            let blind = blind_chamfered_hole(20.0, Some(&bore));
            let v = delete_faces(&blind, &picks(&blind, 20.0)).unwrap().volume_at(1e-6).unwrap();
            let whole = blind_chamfered_hole(20.0, None);
            let pit = delete_faces(&whole, &picks(&whole, 20.0)).unwrap();
            assert!((pit.volume_at(1e-6).unwrap() - (24000.0 - 1331.0 * PI / 3.0)).abs() < 1e-3);
            let expected = boolean(&pit, &bore, BoolOp::Cut).unwrap().unwrap().volume_at(1e-6).unwrap();
            assert!((v - expected).abs() < 1e-6 * expected, "{along:?}: {v} vs {expected}");
            v
        });
        assert!(volumes[1] > volumes[0], "the bore along Y is the shorter one: {volumes:?}");
    }

    /// #36310 review: a boss (r 2, 8 long) under the 5 mm plate at the hole's middle would be cut
    /// off it by the cone, its end left loose, so the edit is refused in words. A second plate
    /// 2 mm under the first, joined to it by a post at the corner, is past the underside: the cone
    /// stops at the first, as a through hole's does.
    #[test]
    fn the_cone_leaves_no_loose_piece_and_does_not_cross_a_gap() {
        use std::f64::consts::PI;
        let union = |a: &crate::Body, b: &crate::Body| boolean(a, b, BoolOp::Union).unwrap().unwrap();
        let thin = blind_chamfered_hole(5.0, None);
        let picks = |b: &crate::Body| {
            faces_where(b, |p| p.z > 1.0 - 1e-9 && p.z < 4.0 + 1e-9 && Vec3::new(p.x, p.y, 0.0).distance(Vec3::new(20.0, 15.0, 0.0)) < 10.0 + 1e-3)
        };
        let bossed = union(&thin, &cylinder(Vec3::new(20.0, 15.0, -8.0), Vec3::Z, 2.0, 8.0).unwrap());
        let err = delete_faces(&bossed, &picks(&bossed)).map(|b| b.volume_at(1e-3)).unwrap_err().to_string();
        assert!(err.contains("could not be trimmed"), "{err}");
        let post = box_solid(Vec3::new(0.0, 0.0, -2.0), Vec3::new(5.0, 5.0, 0.0)).unwrap();
        let lower = box_solid(Vec3::new(0.0, 0.0, -7.0), Vec3::new(40.0, 30.0, -2.0)).unwrap();
        let double = union(&union(&thin, &post), &lower);
        let healed = delete_faces(&double, &picks(&double)).unwrap();
        let expected = 6000.0 - 5.0 * PI * 223.0 / 3.0 + 50.0 + 6000.0;
        let v = healed.volume_at(1e-6).unwrap();
        assert!((v - expected).abs() < 1e-7 * expected, "{v} vs {expected}");
        assert_eq!(cone_faces(&healed, false).len(), 1);
        crate::history::BodyHistory::check(healed.history().unwrap(), &healed, &[&double]).unwrap();
    }

    /// The same in a 20 mm plate with a hole r 1 bored across it, its axis 2 above the cone's
    /// apex: the plain heal left the bore whole inside the cone. The bore's 40 pi less what it
    /// shares with the cone, both all air: in the slice at height `h` over the apex the cone is a
    /// disc of radius `h` and the bore a strip of half-width `√(1 - (h - 2)²)`.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form volumes, not geometry
    fn deleting_a_blind_chamfered_holes_wall_trims_the_cone_by_a_hole_across_it() {
        use std::f64::consts::PI;
        let bore = cylinder(Vec3::new(-1.0, 15.0, 11.0), Vec3::X, 1.0, 42.0).unwrap();
        let blind = blind_chamfered_hole(20.0, Some(&bore));
        let n = 200_000;
        let slice = |i: i32| {
            // h = 2 - cos(a), so that the strip's half-width is sin(a)
            let a = PI * (f64::from(i) + 0.5) / f64::from(n);
            let (h, w) = (2.0 - a.cos(), a.sin().min(2.0 - a.cos()));
            2.0 * (w * (h * h - w * w).max(0.0).sqrt() + h * h * (w / h).asin()) * a.sin() * PI / f64::from(n)
        };
        let shared: f64 = (0..n).map(slice).sum();
        let expected = 24000.0 - 1331.0 * PI / 3.0 - (40.0 * PI - shared);
        let wall: Vec<usize> = cylinder_faces(&blind).into_iter().filter(|f| faces_where(&blind, |p| p.z > 15.9).contains(f)).collect();
        assert_eq!(wall.len(), 1, "{wall:?}");
        let healed = super::delete_faces_grown(&blind, &wall).unwrap().body;
        let v = healed.volume_at(1e-6).unwrap();
        assert!((v - expected).abs() < 1e-7 * expected, "{v} vs {expected}");
        assert_eq!(crate::validity::crossing(&healed).unwrap(), None);
    }

    /// A plate 40 x 30 x `thick` less `bore`, with a hole r 10 and 4 deep at its middle, its rim
    /// chamfered 1.
    fn blind_chamfered_hole(thick: f64, bore: Option<&crate::Body>) -> crate::Body {
        let cut = |a: &crate::Body, b: &crate::Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, thick)).unwrap();
        let plate = bore.map_or(plate.clone(), |b| cut(&plate, b));
        let holed = cut(&plate, &cylinder(Vec3::new(20.0, 15.0, thick - 4.0), Vec3::Z, 10.0, 6.0).unwrap());
        chamfer(&holed, &[Vec3::new(30.0, 15.0, thick)], 1.0).unwrap()
    }

    /// The cone heal's result is checked like any other: where the loop check of the plug's
    /// result cannot run, the plain refusal stands, and where it is stopped the stop is the answer.
    #[test]
    fn a_cone_heal_whose_loop_check_cannot_run_is_refused_and_a_stop_is_passed_on() {
        let chamfered = chamfered_hole(10.0);
        let wall = cylinder_faces(&chamfered);
        let plain = super::heal_selection(&chamfered, &wall).unwrap_err().to_string();
        assert!(plain.contains(NO_ROUND), "{plain}");
        let err = with_loop_check_error(loop_check_cannot_run, || delete_faces(&chamfered, &wall)).unwrap_err();
        assert_eq!(err.to_string(), plain);
        let stop = solidcraft_smlib::stop::Stop::new();
        let stopping = || {
            if let Some(s) = solidcraft_smlib::stop::current() {
                s.stop();
            }
            Some(crate::KernelError::Failed("cancelled".into()))
        };
        let err = stop.within(|| with_loop_check_error(stopping, || delete_faces(&chamfered, &wall))).unwrap_err();
        assert!(stop.is_stopped());
        assert_eq!(err, crate::KernelError::Failed("cancelled".into()), "{err}");
    }

    /// `heal` stopped after 1, 2, ... checks for a stop, until it finishes: it either gives the
    /// heal or the stop as an error, never `None` (no heal), which would leave the refusal.
    fn a_stop_is_never_no_heal(heal: impl Fn() -> crate::Result<Option<crate::Body>>) {
        let mut polls = 1_u64;
        let mut stopped_in_the_heal = 0;
        loop {
            let (answer, spent) = solidcraft_smlib::stop::within_polls(polls, &heal);
            match (answer, spent) {
                (Ok(Some(_)), false) => break,
                (Ok(None), _) => panic!("stopped at check {polls}: no heal, as if it had failed"),
                (Err(_), true) => stopped_in_the_heal += 1,
                (Ok(Some(_)), true) => {}
                (Err(e), false) => panic!("failed without a stop: {e}"),
            }
            polls = polls + 1 + polls / 8;
        }
        assert!(stopped_in_the_heal > 0);
    }

    /// A stop at any check of the cone heal (its revolve, its boolean, its checks) is the heal's
    /// answer: it is not read as the plug failing, which would leave the plain refusal.
    #[test]
    fn a_stop_during_the_cone_heal_is_not_a_refusal() {
        let chamfered = chamfered_hole(10.0);
        let wall = cylinder_faces(&chamfered);
        a_stop_is_never_no_heal(|| super::heal_by_cone(&chamfered, &wall));
    }

    /// A hole in a 10 mm plate whose chamfered wall is deleted, with a block floating in the hole
    /// where the plug would go (its points the heal tests are clear of it): the union would not
    /// add the plug's whole volume, so the plug is not all air and the plain refusal stands.
    #[test]
    fn a_plug_that_reaches_other_material_keeps_the_plain_refusal() {
        let chamfered = chamfered_hole(10.0);
        let block = box_solid(Vec3::new(19.0, 7.0, 2.0), Vec3::new(21.0, 9.0, 4.0)).unwrap();
        let blocked = boolean(&chamfered, &block, BoolOp::Union).unwrap().unwrap();
        let wall = cylinder_faces(&blocked);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let (volume, faces) = (blocked.volume_at(1e-3).unwrap(), blocked.face_count());
        let plain = super::heal_selection(&blocked, &wall).unwrap_err().to_string();
        assert!(plain.contains(NO_ROUND), "{plain}");
        let err = delete_faces(&blocked, &wall).unwrap_err().to_string();
        assert_eq!(err, plain);
        assert_eq!((blocked.volume_at(1e-3).unwrap(), blocked.face_count()), (volume, faces));
        // without the block the same pick runs the cone on
        assert!(delete_faces(&chamfered, &cylinder_faces(&chamfered)).is_ok());
    }

    /// The control: a rectangular pocket with its rim chamfered. Its walls are planes, so no cone
    /// runs on: deleting a wall gives exactly what the plain heal gives.
    #[test]
    fn deleting_a_chamfered_pockets_wall_is_the_plain_heal() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let cut = box_solid(Vec3::new(11.0, 9.0, 5.0), Vec3::new(29.0, 21.0, 11.0)).unwrap();
        let pocket = boolean(&plate, &cut, BoolOp::Cut).unwrap().unwrap();
        let rim = [Vec3::new(20.0, 9.0, 10.0), Vec3::new(20.0, 21.0, 10.0), Vec3::new(11.0, 15.0, 10.0), Vec3::new(29.0, 15.0, 10.0)];
        let chamfered = chamfer(&pocket, &rim, 1.0).unwrap();
        let wall = faces_where(&chamfered, |p| (p.y - 9.0).abs() < 1e-6 && p.z > 4.99 && p.z < 9.01);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let outcome = |r: crate::Result<crate::Body>| r.map(|b| (b.face_count(), b.volume_at(1e-3).unwrap())).map_err(|e| e.to_string());
        assert_eq!(outcome(delete_faces(&chamfered, &wall)), outcome(super::heal_selection(&chamfered, &wall)));
    }

    /// #39189: a hole from below ends inside the boss (radius 16, 4 high) taken off a 100 x 100 x 8
    /// plate, above the plate's top or level with it, or a ball does: the plate's top would close
    /// over it, so the pick is refused and the hole's face named, also where the pick may grow.
    /// The hole's faces picked too, the plain plate comes back, 80000. One that ends in the plate,
    /// 5 deep and of radius 2, stays as it is: 80000 less 20 pi.
    #[test]
    fn a_hole_from_below_that_ends_in_a_deleted_boss_is_refused() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 8.0)).unwrap();
        let boss = cylinder(Vec3::new(50.0, 50.0, 8.0), Vec3::Z, 16.0, 4.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let hole =
            |top: f64| boolean(&bossed, &cylinder(Vec3::new(57.0, 50.0, -1.0), Vec3::Z, 2.0, top + 1.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
        let picks = [Vec3::new(34.0, 50.0, 10.0), Vec3::new(50.0, 65.5, 12.0)];
        for top in [10.0, 8.0] {
            let body = hole(top);
            let mut faces = picked_faces(&body, &picks);
            for refused in [delete_faces(&body, &faces).map(|_| ()), super::delete_faces_grown(&body, &faces).map(|_| ())] {
                let e = refused.unwrap_err().to_string();
                assert!(e.contains(super::ENDS_IN_THE_GAP), "{top}: {e}");
            }
            faces.extend(picked_faces(&body, &[Vec3::new(55.0, 50.0, 4.0), Vec3::new(57.0, 50.0, top)]));
            let whole = delete_faces(&body, &faces).unwrap();
            assert!((whole.volume_at(1e-8).unwrap() - 80000.0).abs() < 1e-3, "{top}");
        }
        let short = hole(5.0);
        let v = delete_faces(&short, &picked_faces(&short, &picks)).unwrap().volume_at(1e-8).unwrap();
        assert!((v - (80000.0 - 20.0 * std::f64::consts::PI)).abs() < 1e-3, "{v}");
        // a ball-shaped cavity across the plate's top, which no edge runs over
        let ball = boolean(&bossed, &crate::sphere(Vec3::new(57.0, 50.0, 8.5), 2.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
        let e = delete_faces(&ball, &picked_faces(&ball, &picks)).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(super::ENDS_IN_THE_GAP), "{e}");
    }

    /// A hole of radius 2.5 all the way across a 60 x 40 x 10 plate, under a boss (radius 9, 6 high)
    /// that is taken off. With its axis at 7.5 the hole's highest line lies in the plate's top, which
    /// closes the gap and only touches it: the boss goes, as where the hole runs lower. What is left
    /// is the plate less the hole, 24000 - 60 (6.25 pi).
    #[test]
    fn a_boss_over_a_hole_that_only_touches_the_plates_top_is_deleted() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let boss = cylinder(Vec3::new(30.0, 20.0, 10.0), Vec3::Z, 9.0, 6.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        for z in [7.0, 7.49, 7.5] {
            let hole = cylinder(Vec3::new(-5.0, 20.0, z), Vec3::X, 2.5, 80.0).unwrap();
            let body = boolean(&bossed, &hole, BoolOp::Cut).unwrap().unwrap();
            let faces = picked_faces(&body, &[Vec3::new(39.0, 20.0, 13.0), Vec3::new(30.0, 20.0, 16.0)]);
            let v = delete_faces(&body, &faces).unwrap_or_else(|e| panic!("{z}: {e}")).volume_at(1e-8).unwrap();
            assert!((v - (24000.0 - 375.0 * std::f64::consts::PI)).abs() < 1e-3, "{z}: {v}");
        }
    }

    /// Both chamfers of a tube picked (every blend face there is) come off, one after the other,
    /// and leave the plain tube (#41754 takes one off, #26563 the two). With the bore wall picked
    /// too, the hole goes with them and a plain rod is left. The refusal of either pick as a whole,
    /// shown where a part cannot come off, does not ask for "all the round faces" (#31702).
    #[test]
    fn deleting_every_chamfer_of_a_tube_does_not_ask_for_more_round_faces() {
        let tube = turned(&[(14.0, 0.0), (20.0, 0.0), (20.0, 60.0), (14.0, 60.0)]);
        let chamfered = chamfer(&tube, &[Vec3::new(14.0, 0.0, 60.0), Vec3::new(20.0, 0.0, 60.0)], 2.0).unwrap();
        let cones = cone_faces(&chamfered, false);
        assert_eq!(cones.len(), 2, "{cones:?}");
        let left = |picked: &[usize], square: f64, faces: usize| {
            let plain = delete_faces(&chamfered, picked).unwrap_or_else(|e| panic!("{e}"));
            let (volume, expected) = (plain.volume_at(1e-8).unwrap(), 60.0 * std::f64::consts::PI * square);
            assert!((volume - expected).abs() < 1e-3, "{volume}, not {expected}");
            assert_eq!(plain.face_count(), faces);
        };
        left(&cones, 400.0 - 196.0, 4);
        let e = super::delete_faces_plain(&chamfered, &cones).unwrap_err().to_string();
        assert!(!e.contains("select all the round faces"), "{e}");
        assert!(e.contains("no round or chamfer could be taken off"), "{e}");
        // The issue's second row: both chamfers and the bore wall (radius 14). Neither wall is a
        // round, so no face is offered as one worth adding.
        let record = crate::brep_record(&chamfered).unwrap();
        let bore = (0..record.faces.len())
            .find(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cylinder { r, .. }) if (r - 14.0).abs() < 1e-6))
            .expect("the bore wall");
        let picked: Vec<usize> = cones.iter().copied().chain([bore]).collect();
        left(&picked, 400.0, 3);
        let e = super::delete_faces_plain(&chamfered, &picked).unwrap_err().to_string();
        assert!(e.contains("no round or chamfer could be taken off"), "{e}");
        assert!(!e.contains("worth adding") && !e.contains("select all the round faces"), "{e}");
        assert!(!e.contains("is only") && !e.contains("Include face"), "no face is offered as a round: {e}");
    }

    /// Two of the three tangent rounds round a corner picked: the refusal names the third.
    #[test]
    fn deleting_two_of_three_tangent_rounds_names_the_third() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let cornered = fillet(&plate, &[Vec3::new(40.0, 0.0, 5.0)], 8.0).unwrap();
        let top = [Vec3::new(20.0, 0.0, 10.0), Vec3::new(37.657, 2.343, 10.0), Vec3::new(40.0, 20.0, 10.0)];
        let rounded = fillet(&cornered, &top, 2.0).unwrap();
        let record = crate::brep_record(&rounded).unwrap();
        // The corner's round is a free-form face (no `Surf`), the two straight ones cylinders.
        let rounds: Vec<usize> = (0..record.faces.len())
            .filter(|&i| crate::offset::surf_of(&record, i).is_none() || super::round_radius(&record, i).is_some_and(|r| (r - 2.0).abs() < 1e-6))
            .collect();
        assert_eq!(rounds.len(), 3, "{rounds:?}");
        for left_out in &rounds {
            let picked: Vec<usize> = rounds.iter().copied().filter(|f| f != left_out).collect();
            let result = delete_faces(&rounded, &picked);
            // Only the corner round in the middle of the chain holds the others: with a straight
            // end left out, the other two come off and the gap closes.
            if crate::offset::surf_of(&record, *left_out).is_some() {
                let body = result.unwrap();
                sound(&body);
                continue;
            }
            let e = result.unwrap_err().to_string();
            assert!(e.contains(&format!("face {left_out} may be a round or chamfer of this chain too")), "{picked:?}: {e}");
        }
    }

    /// The body of the profile `(r, z)` turned about the z axis.
    fn turned(profile: &[(f64, f64)]) -> crate::Body {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let pts: Vec<Vec2> = profile.iter().map(|&(r, z)| Vec2::new(r, z)).collect();
        let region = Region2 { outer: Loop2::polygon(&pts), holes: vec![] };
        crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap()
    }

    /// The cone faces of `body` leaning less (`drafted`) or more than 5 degrees from their axis.
    fn cone_faces(body: &crate::Body, drafted: bool) -> Vec<usize> {
        let record = crate::brep_record(body).unwrap();
        (0..record.faces.len())
            .filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Cone { half, .. }) if (half < 5f64.to_radians()) == drafted))
            .collect()
    }

    /// A removal leaves no edge wider than the widest before it.
    fn widest_edge_tolerance(body: &crate::Body) -> f64 {
        crate::brep_record(body).unwrap().edges.iter().map(|e| e.tolerance).fold(0.0, f64::max)
    }

    const NO_ROUND: &str = "to remove a tangent chain of rounds, select all the round faces";

    /// A drafted post's wall (9 long) under its top chamfer (1.4) is no chamfer, though the
    /// chamfer's cone and the bottom meet past both its rails: it is wider than the chamfer.
    #[test]
    fn deleting_a_drafted_post_wall_under_its_chamfer_is_still_refused() {
        let post = turned(&[(0.0, 0.0), (5.0, 0.0), (4.8, 9.0), (3.8, 10.0), (0.0, 10.0)]);
        let wall = cone_faces(&post, true);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let e = delete_faces(&post, &wall).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{e}");
    }

    /// A drafted wide hole's wall (4 long) under its chamfer (1.4) is no chamfer: wider than it.
    #[test]
    fn deleting_a_drafted_wide_hole_wall_under_its_chamfer_is_still_refused() {
        let plate = box_solid(Vec3::new(-20.0, -15.0, 0.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let pin = turned(&[(0.0, -1.0), (9.9, -1.0), (10.0, 4.0), (12.0, 6.0), (0.0, 6.0)]);
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let wall = cone_faces(&holed, true);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let e = delete_faces(&holed, &wall).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{e}");
    }

    /// A drafted boss's short wall (0.5) is narrower than its chamfer (4.2) and the plate's top,
    /// but the chamfer's cone meets the plate's top within it, not past the wall's foot.
    #[test]
    fn deleting_a_short_drafted_boss_wall_under_its_chamfer_is_still_refused() {
        let bossed = turned(&[(0.0, 0.0), (20.0, 0.0), (20.0, 5.0), (5.0, 5.0), (4.98, 5.5), (2.0, 8.48), (0.0, 8.48)]);
        let wall = cone_faces(&bossed, true);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let e = delete_faces(&bossed, &wall).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{e}");
    }

    /// A 3 mm chamfer (4.2 wide) of a hole (r 3) in a 5 mm plate leaves 2 mm of wall. A cone
    /// between a flat face and a cylinder is the chamfer however wide it is (#41754), so the hole
    /// comes back through the whole plate: 6000 - 9π·5.
    #[test]
    fn deleting_a_hole_chamfer_wider_than_the_wall_left_gives_the_plain_hole() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 3.0).unwrap();
        let cone = cone_faces(&chamfered, false);
        assert_eq!(cone.len(), 1, "{cone:?}");
        gives(&delete_faces(&chamfered, &cone).unwrap(), 6000.0 - 45.0 * std::f64::consts::PI, holed.face_count());
    }

    /// solidcraft#41730: a pipe r 3.6 joined to a cylinder r 6, 24 tall, square to it or rising at
    /// 20 degrees, with a round all the way round its foot. The round's faces come off together, and
    /// the part is the one before the round: the cylinder, and the pipe from where each of its lines
    /// leaves the cylinder to its end 16 from the axis. Refused before, after some 20 seconds spent
    /// on a proof that the round runs smoothly into both, which came out undecided.
    #[test]
    fn a_round_between_two_crossing_cylinders_comes_off() {
        let (big, small, long) = (6.0f64, 3.6f64, 16.0f64);
        let wall = cylinder(Vec3::ZERO, Vec3::Z, big, 24.0).unwrap();
        for (lean, radius) in [(0.0f64, 0.5), (20.0, 0.5)] {
            let (up, along) = (lean.to_radians().det_sin(), lean.to_radians().det_cos());
            let pipe = cylinder(Vec3::new(0.0, 0.0, 12.0), Vec3::new(along, 0.0, up), small, long).unwrap();
            let sharp = boolean(&wall, &pipe, BoolOp::Union).unwrap().unwrap();
            // the pipe's top line, where it leaves the cylinder
            let foot = Vec3::new(big, 0.0, 12.0 + (big * up + small) / along);
            let rounded = fillet(&sharp, &[foot], radius).unwrap();
            let names = &rounded.history().unwrap().faces;
            let round: Vec<usize> =
                (0..names.len()).filter(|&i| !names[i].origins.iter().any(|o| matches!(o, crate::history::FaceOrigin::Face { .. }))).collect();
            assert!(round.len() >= 2, "{lean}: {round:?}");
            let back = delete_faces(&rounded, &round).unwrap_or_else(|e| panic!("{lean}: {e}"));
            assert!(crate::failing_check(&back).unwrap().passed(), "{lean}");
            assert_eq!(back.face_count(), sharp.face_count(), "{lean}");
            // the pipe's section in strips 2 small cos t wide in height, small sin t aside
            let strips = 64;
            let outside: f64 = (0..strips)
                .map(|i| {
                    let t = ((f64::from(i) + 0.5) / f64::from(strips) - 0.5) * std::f64::consts::PI;
                    let (x, half) = (small * t.det_sin(), small * t.det_cos());
                    2.0 * half * (long - (big * big - x * x).sqrt() / along) * half * std::f64::consts::PI / f64::from(strips)
                })
                .sum();
            let want = std::f64::consts::PI * big * big * 24.0 + outside;
            let v = back.volume_at(1e-8).unwrap();
            assert!((v - want).abs() < 1e-7 * want, "{lean}: {v}, want {want}");
        }
    }

    /// A ridge between the cones `r = 10 - |z|`, chamfered to a cylinder (r 9.5): the bevel is
    /// removed and the sharp ridge returns. The ring-groove heal takes it, between two turned
    /// faces, before any round removal is asked; as a ring chamfer it would be refused.
    #[test]
    fn deleting_a_ridge_chamfer_that_is_a_cylinder_gives_the_sharp_ridge() {
        let ridge = turned(&[(0.0, -5.0), (5.0, -5.0), (9.5, -0.5), (9.5, 0.5), (5.0, 5.0), (0.0, 5.0)]);
        let bevel = cylinder_faces(&ridge);
        assert_eq!(bevel.len(), 1, "{bevel:?}");
        let back = delete_faces(&ridge, &bevel).unwrap();
        let sharp = 1750.0 * std::f64::consts::PI / 3.0;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - sharp).abs() < 1e-6 * sharp, "{v} vs {sharp}");
        assert_eq!(back.face_count(), ridge.face_count() - 1);
        assert_eq!(back.unmeshed_faces(), 0);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&ridge), "{}", widest_edge_tolerance(&back));
    }

    /// A dovetail post (r 4 at its foot, leaning out to r 6 at z 4) whose top edge is cut back
    /// to a cylinder (r 5.5). The cylinder between a cone and the flat top is no chamfer and is
    /// not removed. The cone between the flat foot and the cylinder is one by its kind, however
    /// wide (#41754): the cylinder runs down to the foot, 4·5.5²·π.
    #[test]
    fn deleting_a_cone_wall_gives_the_cylinder_and_the_cylinder_bevel_on_it_is_refused() {
        let flared = turned(&[(0.0, 0.0), (4.0, 0.0), (8.0, 8.0), (0.0, 8.0)]);
        let lid = turned(&[(0.0, 4.0), (9.0, 4.0), (9.0, 9.0), (0.0, 9.0)]);
        let tube = turned(&[(5.5, 2.0), (7.0, 2.0), (7.0, 5.0), (5.5, 5.0)]);
        let post = boolean(&flared, &lid, BoolOp::Cut).unwrap().unwrap();
        let dovetail = boolean(&post, &tube, BoolOp::Cut).unwrap().unwrap();
        let (bevel, wall) = (cylinder_faces(&dovetail), cone_faces(&dovetail, false));
        assert_eq!((bevel.len(), wall.len()), (1, 1), "{bevel:?} {wall:?}");
        let e = delete_faces(&dovetail, &bevel).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{bevel:?}: {e}");
        gives(&delete_faces(&dovetail, &wall).unwrap(), 121.0 * std::f64::consts::PI, 3);
    }

    /// A post (r 10, 30 high) with a 2 mm top chamfer: the chamfer (a cone, the narrower) is
    /// removed, the wall under it (a cylinder) is not.
    #[test]
    fn deleting_a_post_chamfer_gives_the_plain_post_and_its_wall_is_refused() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
        let chamfered = chamfer(&post, &[Vec3::new(10.0, 0.0, 30.0)], 2.0).unwrap();
        let back = delete_faces(&chamfered, &cone_faces(&chamfered, false)).unwrap();
        let plain = 3000.0 * std::f64::consts::PI;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - plain).abs() < 1e-6 * plain, "{v} vs {plain}");
        assert_eq!(back.face_count(), 3);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&back));
        let e = delete_faces(&chamfered, &cylinder_faces(&chamfered)).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{e}");
    }

    /// A puck (r 10, 3 high) with a 2 mm top chamfer (2.8 wide) over 1 mm of wall: the cone is
    /// the chamfer, however wide (#41754), and comes off, 300π; the wall under it does not.
    #[test]
    fn deleting_a_puck_chamfer_wider_than_its_wall_gives_the_plain_puck_and_its_wall_is_refused() {
        let puck = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 3.0).unwrap();
        let chamfered = chamfer(&puck, &[Vec3::new(10.0, 0.0, 3.0)], 2.0).unwrap();
        let (cone, wall) = (cone_faces(&chamfered, false), cylinder_faces(&chamfered));
        assert_eq!((cone.len(), wall.len()), (1, 1), "{cone:?} {wall:?}");
        gives(&delete_faces(&chamfered, &cone).unwrap(), 300.0 * std::f64::consts::PI, 3);
        let e = delete_faces(&chamfered, &wall).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{wall:?}: {e}");
    }

    /// `b` is sound, of `volume` and `faces` faces.
    fn gives(b: &crate::Body, volume: f64, faces: usize) {
        let v = b.volume_at(1e-6).unwrap();
        assert!((v - volume).abs() < 1e-7 * volume, "{v} vs {volume}");
        assert_eq!(b.face_count(), faces);
        assert_eq!(b.unmeshed_faces(), 0);
        sound(b);
    }

    /// The faces of `b` at `points`.
    fn faces_at(b: &crate::Body, points: &[Vec3]) -> Vec<usize> {
        points.iter().map(|&p| b.nearest_face(p).unwrap().1).collect()
    }

    /// #41754: a shaft (r 7) with a 2 mm shoulder up to r 5, its edge chamfered by up to almost
    /// the whole shoulder. The chamfer comes off at every size: π·(49·30 + 25·10).
    #[test]
    fn deleting_a_chamfer_as_wide_as_the_shoulder_left_gives_the_sharp_shoulder() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 7.0, 30.0).unwrap();
        let end = cylinder(Vec3::new(0.0, 0.0, 30.0), Vec3::Z, 5.0, 10.0).unwrap();
        let stepped = boolean(&shaft, &end, BoolOp::Union).unwrap().unwrap();
        for c in [0.8, 0.9, 1.0, 1.9] {
            let chamfered = chamfer(&stepped, &[Vec3::new(7.0, 0.0, 30.0)], c).unwrap();
            let cone = cone_faces(&chamfered, false);
            assert_eq!(cone.len(), 1, "{cone:?}");
            gives(&delete_faces(&chamfered, &cone).unwrap(), 1720.0 * std::f64::consts::PI, stepped.face_count());
        }
    }

    /// #41754: a rounded rectangular hole (6.625 × 12, corners r 3) through a 5 mm plate with a
    /// 0.4 mm chamfer round one end, four cones and four flat faces. All eight picked, they come
    /// off: 4500 - 5·(6.625·12 - (4 - π)·9). Seven of them are refused.
    #[test]
    fn deleting_every_chamfer_face_of_a_rounded_hole_gives_the_plain_hole() {
        let (x, y) = (3.3125, 6.0);
        let pin = box_solid(Vec3::new(-x, -y, -1.0), Vec3::new(x, y, 6.0)).unwrap();
        let corners = [(x, y), (-x, y), (x, -y), (-x, -y)].map(|(x, y)| Vec3::new(x, y, 2.0));
        let pin = fillet(&pin, &corners, 3.0).unwrap();
        let plate = box_solid(Vec3::new(-15.0, -15.0, 0.0), Vec3::new(15.0, 15.0, 5.0)).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        // the middles of the eight sides `off` outside the hole's edge, at `z`
        let sides = |off: f64, z: f64| {
            let q = (3.0 + off) * std::f64::consts::FRAC_1_SQRT_2;
            let mut at = vec![Vec3::new(x + off, 0.0, z), Vec3::new(-x - off, 0.0, z), Vec3::new(0.0, y + off, z), Vec3::new(0.0, -y - off, z)];
            for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                at.push(Vec3::new(sx * (x - 3.0 + q), sy * (y - 3.0 + q), z));
            }
            at
        };
        let chamfered = chamfer(&holed, &sides(0.0, 0.0), 0.4).unwrap();
        let picked = faces_at(&chamfered, &sides(0.2, 0.2));
        let plain = 4500.0 - 5.0 * (6.625 * 12.0 - (4.0 - std::f64::consts::PI) * 9.0);
        gives(&delete_faces(&chamfered, &picked).unwrap(), plain, holed.face_count());
        assert!(delete_faces(&chamfered, &picked[..7]).is_err());
    }

    /// What only [`super::heal_last`] takes off comes off the same through [`delete_faces_grown`],
    /// which asks the strips of a chamfer after it: a shoulder's wide chamfer (#41754) and a hole
    /// across the line where a round meets a wall (#41749), with nothing else taken along.
    #[test]
    fn a_ring_of_chamfers_and_a_hole_in_a_round_come_off_the_same_where_the_pick_may_grow() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 7.0, 30.0).unwrap();
        let end = cylinder(Vec3::new(0.0, 0.0, 30.0), Vec3::Z, 5.0, 10.0).unwrap();
        let stepped = boolean(&shaft, &end, BoolOp::Union).unwrap().unwrap();
        let chamfered = chamfer(&stepped, &[Vec3::new(7.0, 0.0, 30.0)], 1.9).unwrap();
        let (angle, volume) = rounded_angle();
        let drill = cylinder(Vec3::new(0.0, 15.0, 12.5), Vec3::X, 1.75, 30.0).unwrap();
        let holed = boolean(&angle, &drill, BoolOp::Cut).unwrap().unwrap();
        let record = crate::brep_record(&holed).unwrap();
        let wall: Vec<usize> =
            (0..record.faces.len()).filter(|&f| super::round_radius(&record, f).is_some_and(|r| (r - 1.75).abs() < 1e-9)).collect();
        for (body, picked, volume, faces) in [
            (&chamfered, cone_faces(&chamfered, false), 1720.0 * std::f64::consts::PI, stepped.face_count()),
            (&holed, wall, volume, angle.face_count()),
        ] {
            let grown = super::delete_faces_grown(body, &picked).unwrap();
            assert!(grown.added.is_empty(), "{:?}", grown.added);
            gives(&grown.body, volume, faces);
        }
    }

    /// An L of a 40 × 30 × 8 floor and an 8 × 30 × 32 wall, a 4.5 mm round in its inner corner:
    /// the block and its volume.
    fn rounded_angle() -> (crate::Body, f64) {
        let floor = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 8.0)).unwrap();
        let wall = box_solid(Vec3::new(0.0, 0.0, 8.0), Vec3::new(8.0, 30.0, 40.0)).unwrap();
        let angle = boolean(&floor, &wall, BoolOp::Union).unwrap().unwrap();
        let volume = 9600.0 + 7680.0 + (1.0 - std::f64::consts::FRAC_PI_4) * 4.5 * 4.5 * 30.0;
        (fillet(&angle, &[Vec3::new(8.0, 1.0, 8.0)], 4.5).unwrap(), volume)
    }

    /// #41749: a hole (r 1.75) through the wall of [`rounded_angle`], its mouth in the round, in
    /// the round and the wall, or in the wall, and one leaning through both. Each closes, and the
    /// block is the one the hole was cut from.
    #[test]
    fn deleting_a_hole_across_the_line_where_a_round_meets_a_wall_closes_it() {
        let (angle, volume) = rounded_angle();
        let level = [2.0, 3.0, 4.5, 6.0, 17.0].map(|up| (Vec3::new(0.0, 15.0, 8.0 + up), Vec3::X));
        let leaning = (Vec3::new(-4.0, 15.0, 9.0), Vec3::new(1.0, 0.2, 0.25));
        for (base, axis) in level.into_iter().chain([leaning]) {
            let drill = cylinder(base, axis, 1.75, 30.0).unwrap();
            let holed = boolean(&angle, &drill, BoolOp::Cut).unwrap().unwrap();
            assert_eq!(holed.face_count(), angle.face_count() + 1);
            let record = crate::brep_record(&holed).unwrap();
            let wall: Vec<usize> =
                (0..record.faces.len()).filter(|&f| super::round_radius(&record, f).is_some_and(|r| (r - 1.75).abs() < 1e-9)).collect();
            gives(&delete_faces(&holed, &wall).unwrap(), volume, angle.face_count());
        }
    }

    /// A separate box in the hole a selection would close: closed, the plate would hold the box
    /// inside it, its 1 mm³ counted twice (9001 of the plate's 9000). In the middle of the hole and
    /// at its mouth it is left as it is, in the plate and where the hole crosses the line between
    /// a round and a wall.
    #[test]
    fn a_hole_with_a_separate_box_in_it_is_not_closed_over_the_box() {
        let boxed = |at: [f64; 3], size: [f64; 3]| {
            let [x, y, z] = at;
            let [a, b, c] = size;
            box_solid(Vec3::new(x, y, z), Vec3::new(x + a, y + b, z + c)).unwrap()
        };
        let joined = |a: &crate::Body, b: &crate::Body, op| boolean(a, b, op).unwrap().unwrap();
        let plate = boxed([0.0; 3], [30.0, 30.0, 10.0]);
        let drill = cylinder(Vec3::new(15.0, 15.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 20.0).unwrap();
        let holed = joined(&plate, &drill, BoolOp::Cut);
        let close = |body: &crate::Body, on_wall: Vec3| {
            let wall = body.face_at(on_wall, 1e-6).unwrap();
            let form = body.ops_body().unwrap();
            let (operand, order) = &*form;
            let closed = solidcore_ops::trim::remove_closing_openings(operand, order, &[wall]).unwrap();
            closed.map(|(closed, _)| closed.volume(1e-9).unwrap())
        };
        let on_wall = Vec3::new(18.0, 15.0, 5.0);
        let alone = close(&holed, on_wall).unwrap();
        assert!((alone - 9000.0).abs() < 1e-6, "{alone}");
        for z in [4.0, 9.5] {
            let with_box = joined(&holed, &boxed([14.5, 14.5, z], [1.0; 3]), BoolOp::Union);
            assert_eq!(close(&with_box, on_wall), None, "box at z {z}");
        }
        let foot = joined(&boxed([0.0; 3], [40.0, 30.0, 10.0]), &boxed([0.0, 0.0, 10.0], [8.0, 30.0, 30.0]), BoolOp::Union);
        let foot = fillet(&foot, &[Vec3::new(8.0, 1.0, 10.0)], 4.0).unwrap();
        let drill = cylinder(Vec3::new(-1.0, 15.0, 14.0), Vec3::new(1.0, 0.0, 0.0), 2.0, 60.0).unwrap();
        let holed = joined(&foot, &drill, BoolOp::Cut);
        for x in [3.0, 7.5] {
            let with_box = joined(&holed, &boxed([x, 14.5, 13.5], [1.0; 3]), BoolOp::Union);
            let wall = with_box.face_at(Vec3::new(4.0, 15.0, 16.0), 1e-6).unwrap();
            assert!(delete_faces(&with_box, &[wall]).is_err(), "box at x {x}");
        }
    }

    /// A wide hole (r 10) in a 5 mm plate with a 1 mm chamfer: the chamfer is removed.
    #[test]
    fn deleting_a_wide_hole_chamfer_gives_the_plain_hole() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 10.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(30.0, 15.0, 5.0)], 1.0).unwrap();
        let back = delete_faces(&chamfered, &cone_faces(&chamfered, false)).unwrap();
        let plain = 6000.0 - 500.0 * std::f64::consts::PI;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - plain).abs() < 1e-6 * plain, "{v} vs {plain}");
        assert_eq!(back.face_count(), holed.face_count());
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&chamfered), "{}", widest_edge_tolerance(&back));
    }

    /// A thin sheet's countersink: the wall left (2 mm, a cylinder) is narrower than the chamfer
    /// (4.2), but a cylinder beside a cone is the wall, so the fillet removal refuses it; the
    /// countersink then runs on through the sheet, r 1 at the bottom.
    #[test]
    fn deleting_the_wall_left_under_a_wider_hole_chamfer_runs_the_countersink_through() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap();
        let holed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&holed, &[Vec3::new(23.0, 15.0, 5.0)], 3.0).unwrap();
        let wall = cylinder_faces(&chamfered);
        assert_eq!(wall.len(), 1, "{wall:?}");
        let e = super::heal_selection(&chamfered, &wall).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{e}");
        let through = delete_faces(&chamfered, &wall).unwrap();
        cone_hole(&through, 6000.0 - 215.0 * std::f64::consts::PI / 3.0, &chamfered);
    }

    /// A countersunk screw hole cut by booleans (block 40 x 30 x 16, hole r 2, well r 4 up to
    /// z = 1.5, a 45 degree seat between): the seat's axis and the hole's are one line only
    /// within rounding, as each boolean computes its own. The seat moved `d` off the material
    /// is `r + z = 5.5 - d√2`, so both its circles drop `d√2` and the ring r 2 to 4 gains
    /// `12 pi d√2`. Past `d = √2` its apex is below the hole's edge, where the two were met on
    /// the cone's other nappe and the offset refused. At 3.5 the seat passes the well's foot
    /// (z = -3) and meets the underside at `R = 8.5 - 3.5√2`: the block less the hole and a
    /// frustum from R to 2 over `R - 2`.
    #[test]
    fn a_countersinks_seat_moves_past_its_apex_after_booleans() {
        use std::f64::consts::{PI, SQRT_2};
        let cut = |a: &crate::Body, b: &crate::Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let countersink = |at: Vec3| {
            use solidcore_record::{Loop2, Plane, Region2, Vec2};
            use solidcraft_geom::PlaneGeom;
            let plane = Plane::new(at, Vec3::X, Vec3::Z).unwrap();
            let profile = [(0.0, 1.5), (4.0, 1.5), (2.0, 3.5), (0.0, 3.5)].map(|(r, z)| Vec2::new(r, z));
            let region = Region2 { outer: Loop2::polygon(&profile), holes: vec![] };
            crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap()
        };
        let whole = 19200.0 - 64.0 * PI;
        let seat = |r: f64| PI * (r - 2.0) / 3.0 * (r * r + 2.0 * r + 4.0) - 4.0 * PI * (r - 2.0);
        let before = whole - 12.0 * PI * 4.5 - seat(4.0);
        // at the origin, and far enough from it that the axes' directions differ by more
        // than a unit vector's rounding
        for at in [Vec3::ZERO, Vec3::new(123.4, -57.3, 0.0)] {
            let block = box_solid(at + Vec3::new(-20.0, -15.0, -3.0), at + Vec3::new(20.0, 15.0, 13.0)).unwrap();
            let block = cut(&block, &cylinder(at + Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 2.0, 20.0).unwrap());
            let block = cut(&block, &cylinder(at + Vec3::new(0.0, 0.0, -3.0), Vec3::Z, 4.0, 4.5).unwrap());
            let block = cut(&block, &countersink(at));
            for d in [1.0, 1.4, 1.5, 2.0, 3.0, 3.5] {
                let moved = crate::offset_faces(&block, &[at + Vec3::new(0.0, 3.0, 2.5)], d).unwrap_or_else(|e| panic!("{at:?} {d}: {e}"));
                let expected = if d < 3.18 { before + 12.0 * PI * d * SQRT_2 } else { whole - seat(8.5 - d * SQRT_2) };
                let v = moved.volume_at(1e-6).unwrap();
                assert!((v - expected).abs() < 1e-8 * expected, "{at:?} {d}: {v} vs {expected}");
            }
        }
    }

    /// A drafted post's chamfer over its drafted wall: two cones, so neither is told from the
    /// other by kind, and the chamfer keeps the curved-neighbour refusal as the wall does.
    #[test]
    fn deleting_a_drafted_chamfer_over_a_drafted_wall_is_refused() {
        let post = turned(&[(0.0, 0.0), (5.0, 0.0), (4.8, 9.0), (3.8, 10.0), (0.0, 10.0)]);
        let chamfer = cone_faces(&post, false);
        assert_eq!(chamfer.len(), 1, "{chamfer:?}");
        let e = delete_faces(&post, &chamfer).unwrap_err().to_string();
        assert!(e.contains(NO_ROUND), "{e}");
    }

    /// A post (r 5) cut from taller and wider stock with a round (r 1) cut on its top edge, so
    /// the wall and the top stop at the round: the round is removed, and the sharp edge lies on
    /// both.
    #[test]
    fn deleting_a_round_cut_on_a_post_gives_the_sharp_post() {
        let (rounded, round) = post_with_a_round_cut();
        let back = delete_faces(&rounded, &round).unwrap();
        let sharp = 250.0 * std::f64::consts::PI;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - sharp).abs() < 1e-6 * sharp, "{v} vs {sharp}");
        assert_eq!(back.face_count(), 3);
        assert!(widest_edge_tolerance(&back) <= widest_edge_tolerance(&rounded), "{}", widest_edge_tolerance(&back));
    }

    /// A r5 post 10 high whose top edge is a r1 round cut by a turned cutter, with the round's face.
    fn post_with_a_round_cut() -> (crate::Body, Vec<usize>) {
        use solidcore_record::{Loop2, Region2, Seg2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let stock = turned(&[(0.0, 0.0), (5.0, 0.0), (5.0, 12.0), (0.0, 12.0)]);
        let lid = turned(&[(0.0, 10.0), (9.0, 10.0), (9.0, 13.0), (0.0, 13.0)]);
        let post = boolean(&stock, &lid, BoolOp::Cut).unwrap().unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let arc = Seg2::Arc { center: Vec2::new(4.0, 9.0), radius: 1.0, start: std::f64::consts::FRAC_PI_2, sweep: -std::f64::consts::FRAC_PI_2 };
        let outline = Loop2 {
            segs: vec![
                line((5.0, 9.0), (6.0, 9.0)),
                line((6.0, 9.0), (6.0, 11.0)),
                line((6.0, 11.0), (4.0, 11.0)),
                line((4.0, 11.0), (4.0, 10.0)),
                arc,
            ],
        };
        let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let cutter =
            crate::revolve(&plane, &[Region2 { outer: outline, holes: vec![] }], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
        let rounded = boolean(&post, &cutter, BoolOp::Cut).unwrap().unwrap();
        let record = crate::brep_record(&rounded).unwrap();
        let round: Vec<usize> =
            (0..record.faces.len()).filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Torus { .. }))).collect();
        assert_eq!(round.len(), 1, "{round:?}");
        (rounded, round)
    }

    /// A flat face beside curved faces is no round: the planar healer's refusal stands, and
    /// fillet removal is not asked.
    #[test]
    fn a_flat_side_of_an_obround_boss_keeps_the_planar_refusal() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let mut part = boolean(&plate, &box_solid(Vec3::new(10.0, 10.0, 5.0), Vec3::new(30.0, 20.0, 10.0)).unwrap(), BoolOp::Union).unwrap().unwrap();
        for x in [10.0, 30.0] {
            let end = cylinder(Vec3::new(x, 15.0, 5.0), Vec3::Z, 5.0, 5.0).unwrap();
            part = boolean(&part, &end, BoolOp::Union).unwrap().unwrap();
        }
        let record = crate::brep_record(&part).unwrap();
        let side: Vec<usize> = (0..record.faces.len())
            .filter(|&f| matches!(crate::offset::surf_of(&record, f), Some(crate::offset::Surf::Plane { n, d }) if n.y.abs() > 0.99 && (d.abs() - 10.0).abs() < 1e-9))
            .collect();
        assert_eq!(side.len(), 1, "{side:?}");
        let e = delete_faces(&part, &side).unwrap_err().to_string();
        assert!(e.contains("healing this selection requires planar neighbours"), "{e}");
    }

    /// A cross hole's wall in a rod gives the whole rod back, 4000π.
    #[test]
    fn deleting_a_cross_hole_wall_gives_the_whole_rod() {
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let pin = cylinder(Vec3::new(-11.0, 0.0, 20.0), Vec3::X, 2.0, 22.0).unwrap();
        let holed = boolean(&rod, &pin, BoolOp::Cut).unwrap().unwrap();
        let wall = faces_where(&holed, |p| (p.y.det_hypot(p.z - 20.0) - 2.0).abs() < 1e-2);
        assert!(!wall.is_empty());
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&holed, &wall).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 3);
    }

    /// A flat on a shaft gives the round shaft back, 4000π.
    #[test]
    fn deleting_a_flat_on_a_shaft_gives_the_round_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x - 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // Lateral 2π·10·40 and two caps 2π·10²: 800π + 200π.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 1000.0 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 3);
        sound(&back);
    }

    /// A flat on a boss gives the round boss back, 6000 + 200π (the plate's top closes over its foot).
    #[test]
    fn deleting_a_flat_on_a_boss_gives_the_round_boss() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let cut = box_solid(Vec3::new(23.0, 9.0, 5.0), Vec3::new(26.0, 21.0, 14.0)).unwrap();
        let flatted = boolean(&bossed, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x - 23.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 6000.0 + 200.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // The plate's faces 2·(40·30) + 2·(40·5) + 2·(30·5) = 3100 (its top keeps the boss's
        // footprint as the boss's top), and the boss's lateral 2π·5·8 = 80π.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 3100.0 + 80.0 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 8);
        assert_eq!(back.unmeshed_faces(), 0);
        sound(&back);
    }

    /// A cross hole's rim chamfer on a rod is refused: it lies between two cylinders, and its curve is no circle.
    #[test]
    fn deleting_a_cross_hole_chamfer_is_refused() {
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let pin = cylinder(Vec3::new(-11.0, 0.0, 20.0), Vec3::X, 2.0, 22.0).unwrap();
        let holed = boolean(&rod, &pin, BoolOp::Cut).unwrap().unwrap();
        let x = (100.0f64 - 4.0).sqrt();
        let chamfered = chamfer(&holed, &[Vec3::new(x, 2.0, 20.0)], 0.5).unwrap();
        let record = crate::brep_record(&chamfered).unwrap();
        let new: Vec<usize> = (0..chamfered.face_count())
            .filter(|i| {
                !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
            })
            .collect();
        assert_eq!(new.len(), 1, "{new:?}");
        let Err(crate::KernelError::Invalid(why)) = delete_faces(&chamfered, &new) else {
            panic!("expected the curved-neighbour refusal");
        };
        assert!(why.contains("borders face") && why.contains("select all the round faces"), "{why}");
    }

    /// The record's pcurves agree with its edges and the body checks clean.
    fn sound(b: &crate::Body) {
        let record = crate::brep_record(b).unwrap();
        solidcore_ops::record_check::agreement(&record).unwrap();
        let problems = b.validity();
        assert!(problems.is_empty(), "{problems:?}");
    }

    /// A flat past the axis (x = −3 on a shaft Ø20) gives the round shaft back, 4000π.
    #[test]
    fn deleting_a_flat_past_the_axis_gives_the_round_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(-3.0, -11.0, -1.0), Vec3::new(11.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x + 3.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // The same round shaft as the flat on it: 800π lateral + 200π caps.
        let area = crate::measure(&back).unwrap().area;
        let whole_area = 1000.0 * std::f64::consts::PI;
        assert!((area - whole_area).abs() < 1e-6 * whole_area, "{area} vs {whole_area}");
        assert_eq!(back.face_count(), 3);
        sound(&back);
    }

    /// A pocket flat (z 10 to 30, with end walls) alone is refused: its end walls would close inside the solid.
    #[test]
    fn deleting_a_pocket_flat_alone_is_refused() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, 10.0), Vec3::new(11.0, 11.0, 30.0)).unwrap();
        let pocketed = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&pocketed, |p| (p.x - 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let Err(crate::KernelError::Invalid(why)) = delete_faces(&pocketed, &flat) else {
            panic!("expected the curved-neighbour refusal");
        };
        assert!(why.contains("a cylinder") && why.contains("requires planar neighbours"), "{why}");
    }

    /// `body` (top at z = 20) with a V groove along y across its top: apex x = 0 at z = 14, walls
    /// at 45° (z = 14 + |x|), mouth x = ±6. Also the top face beside the groove at x ≥ 6.
    fn grooved_top(body: &crate::Body) -> (crate::Body, Vec<usize>) {
        let cutter = convex_polyhedron(&[
            half(Vec3::new(1.0, 0.0, -1.0), -14.0),
            half(Vec3::new(-1.0, 0.0, -1.0), -14.0),
            half(Vec3::new(0.0, 0.0, 1.0), 21.0),
            half(Vec3::new(0.0, 1.0, 0.0), 21.0),
            half(Vec3::new(0.0, -1.0, 0.0), 21.0),
        ])
        .unwrap();
        let grooved = boolean(body, &cutter, BoolOp::Cut).unwrap().unwrap();
        let top = faces_where(&grooved, |p| (p.z - 20.0).abs() < 1e-6 && p.x > 5.9);
        assert_eq!(top.len(), 1, "{top:?}");
        (grooved, top)
    }

    /// The flat top beside a V groove on a round post (r 10, 20 high): the groove's wall rises
    /// until it meets the post's side along an ellipse, where the planar healer refused the
    /// cylinder. The post less the groove, 2·∫₀⁶ (6 − x)·2√(100 − x²) dx, is
    /// 2000π − 1200·asin 0.6 + 224/3; the face's gap adds ∫∫ (x − 6) dA over the disc's segment
    /// x ≥ 6, 1024/3 − 6·(50π − 48 − 100·asin 0.6): 1700π − 600·asin 0.6 + 704 in all.
    #[test]
    fn deleting_a_flat_top_beside_a_groove_raises_its_wall_to_a_round_side() {
        use std::f64::consts::PI;
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let (grooved, top) = grooved_top(&post);
        let asin = 0.6f64.det_asin();
        let cut = 2000.0 * PI - 1200.0 * asin + 224.0 / 3.0;
        let v = grooved.volume_at(1e-3).unwrap();
        assert!((v - cut).abs() < 1e-6 * cut, "{v} vs {cut}");
        let back = delete_faces(&grooved, &top).unwrap();
        let whole = 1700.0 * PI - 600.0 * asin + 704.0;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // The wall and the side each run on into the gap as the same face.
        assert_eq!(back.face_count(), grooved.face_count() - 1);
        // Under the risen wall (z = 23 at x = 9); the groove's other side stays open.
        assert_eq!(back.classify_point(Vec3::new(9.0, 0.0, 22.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(back.classify_point(Vec3::new(-2.0, 0.0, 19.0)).unwrap(), crate::PointClass::Outside);
        sound(&back);
    }

    /// The same on a block whose right side is a spline: the cubic (10, −10), (16, −10/3),
    /// (16, 10/3), (10, 10) is the parabola x = 10 + 0.045·(100 − y²). The profile is 400 + 60,
    /// 20 high, less the groove's 36 · 20: 8480. The face's gap adds ∫∫ (x − 6) dA over
    /// 6 ≤ x ≤ 10 + 0.045·(100 − y²), ∫ (8.5 − 0.045·y²)² / 2 dy over y ±10 = 508: 8988.
    #[test]
    fn deleting_a_flat_top_beside_a_groove_raises_its_wall_to_a_spline_side() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let v = Vec2::new;
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let outer = Loop2 {
            segs: vec![
                line(v(-10.0, -10.0), v(10.0, -10.0)),
                Seg2::Cubic { p0: v(10.0, -10.0), p1: v(16.0, -10.0 / 3.0), p2: v(16.0, 10.0 / 3.0), p3: v(10.0, 10.0) },
                line(v(10.0, 10.0), v(-10.0, 10.0)),
                line(v(-10.0, 10.0), v(-10.0, -10.0)),
            ],
        };
        let block = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let (grooved, top) = grooved_top(&block);
        let record = crate::brep_record(&grooved).unwrap();
        assert!((0..record.faces.len()).any(|f| crate::offset::surf_of(&record, f).is_none()), "the side is a spline");
        let cut = grooved.volume_at(1e-3).unwrap();
        assert!((cut - 8480.0).abs() < 1e-6 * 8480.0, "{cut}");
        let back = delete_faces(&grooved, &top).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - 8988.0).abs() < 1e-6 * 8988.0, "{v}");
        // The planes' extensions join their faces. The spline's is a new B-spline that SolidCore
        // does not join to the side without growing a tolerance, so it stays a face of its own:
        // one face gone, one made.
        assert_eq!(back.face_count(), grooved.face_count());
        // Under the risen wall (z = 26 at x = 12), inside the side (x = 14.5 at y = 0).
        assert_eq!(back.classify_point(Vec3::new(12.0, 0.0, 22.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(back.classify_point(Vec3::new(-2.0, 0.0, 19.0)).unwrap(), crate::PointClass::Outside);
        sound(&back);
    }

    #[test]
    fn deleting_a_flat_away_from_the_seam_gives_the_round_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(-11.0, -11.0, -1.0), Vec3::new(-8.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let flat = faces_where(&flatted, |p| (p.x + 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 3);
        sound(&back);
    }

    #[test]
    fn deleting_a_shallow_flat_on_a_large_shaft_gives_the_round_shaft() {
        let r = 1.0e5;
        let x = r * 0.01f64.det_cos();
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, r, r).unwrap();
        let cut = box_solid(Vec3::new(x, -1.1 * r, -1.0), Vec3::new(1.1 * r, 1.1 * r, r + 1.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let record = crate::brep_record(&flatted).unwrap();
        let flat: Vec<usize> = (0..record.faces.len())
            .filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { n, .. }) if n.x.abs() > 0.5))
            .collect();
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = std::f64::consts::PI * r * r * r;
        let back = delete_faces(&flatted, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 3);
    }

    #[test]
    fn deleting_a_chamfer_on_a_shaft_flat_gives_the_flatted_shaft() {
        // At radius 9.8 the top rim's form runs on another parameter than its circle: the circle
        // at the form's middle parameter lies over the flat, on the wrong side of the chord.
        for r in [10.0, 9.8] {
            let d = 0.8 * r;
            let shaft = cylinder(Vec3::ZERO, Vec3::Z, r, 40.0).unwrap();
            let cut = box_solid(Vec3::new(d, -r - 1.0, -1.0), Vec3::new(r + 3.0, r + 1.0, 41.0)).unwrap();
            let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
            let sharp = flatted.volume_at(1e-3).unwrap();
            let chamfered = chamfer(&flatted, &[Vec3::new(d, 0.0, 40.0)], 1.0).unwrap();
            assert_eq!(chamfered.face_count(), flatted.face_count() + 1);
            let bevel = faces_where(&chamfered, |p| (p.x + p.z - (d + 39.0)).abs() < 1e-4);
            assert_eq!(bevel.len(), 1, "{r}: {bevel:?}");
            let back = delete_faces(&chamfered, &bevel).unwrap();
            // The shaft's top edge closes the long way round, past the flat's corners: its middle
            // lies on the material's side of the flat, however the edge is parameterised.
            let record = crate::brep_record(&back).unwrap();
            let top: Vec<_> = record
                .edges
                .iter()
                .filter(|e| matches!(&e.curve, solidcore_record::brep::Curve::Circle { frame, radius } if (radius - r).abs() < 1e-6 && (frame.origin[2] - 40.0).abs() < 1e-6))
                .collect();
            assert!(!top.is_empty());
            for e in top {
                let [t0, t1] = e.interval;
                let ev = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_deref().unwrap_or(&e.curve)).unwrap();
                let mid = ev.point(0.5 * (t0 + t1)).unwrap();
                assert!(mid.x < d - 1e-6, "{r}: {mid:?}");
            }
            let v = back.volume_at(1e-3).unwrap();
            assert!((v - sharp).abs() < 1e-6 * sharp, "{r}: {v} vs {sharp}");
            assert_eq!(back.face_count(), flatted.face_count());
            sound(&back);
        }
    }

    #[test]
    fn a_split_on_the_shaft_stays_through_deleting_its_flat() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let round = |p: Vec3| (p.x.det_hypot(p.y) - 10.0).abs() < 1e-6;
        let side = faces_where(&flatted, round);
        assert_eq!(side.len(), 1, "{side:?}");
        let plane = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 20.0), ..solidcore_record::Plane::XY };
        let split = crate::split_faces(&flatted, &side, &crate::SplitTool::Plane(plane)).unwrap();
        assert_eq!(faces_where(&split, round).len(), 2);
        let flat = faces_where(&split, |p| (p.x - 8.0).abs() < 1e-6);
        assert_eq!(flat.len(), 1, "{flat:?}");
        let whole = 4000.0 * std::f64::consts::PI;
        let back = delete_faces(&split, &flat).unwrap();
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        assert_eq!(back.face_count(), 4);
        assert_eq!(faces_where(&back, round).len(), 2);
        sound(&back);
    }

    /// Two flats at different depths on the two halves of one split shaft, their rulings at
    /// different angles: each half closes round over its own flat, but the second half cannot
    /// keep the first half's seam, so it is refused.
    #[test]
    fn two_flats_at_different_angles_on_one_cylinder_are_refused() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        // The flat at x = 8 runs the whole height, so neither half of the split shaft goes all
        // the way round: a half that did would have a seam of its own and be two faces.
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let side = faces_where(&flatted, |p| (p.x.det_hypot(p.y) - 10.0).abs() < 1e-6);
        assert_eq!(side.len(), 1, "{side:?}");
        let plane = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 20.0), ..solidcore_record::Plane::XY };
        let split = crate::split_faces(&flatted, &side, &crate::SplitTool::Plane(plane)).unwrap();
        // The upper half's flat goes deeper, to x = 6: its rulings stand at (6, ±8), the lower's at (8, ±6).
        let high = box_solid(Vec3::new(6.0, -11.0, 20.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let both = boolean(&split, &high, BoolOp::Cut).unwrap().unwrap();
        let record = crate::brep_record(&both).unwrap();
        let surf = |i: usize| crate::offset::surf_of(&record, i);
        let halves = (0..record.faces.len()).filter(|i| matches!(surf(*i), Some(crate::offset::Surf::Cylinder { .. }))).count();
        assert_eq!(halves, 2, "one face for each half of the shaft");
        let flats: Vec<usize> =
            (0..record.faces.len()).filter(|i| matches!(surf(*i), Some(crate::offset::Surf::Plane { n, .. }) if n.x.abs() > 0.5)).collect();
        assert_eq!(flats.len(), 2, "{flats:?}");
        let err = delete_faces(&both, &flats).expect_err("refused");
        assert!(format!("{err:?}").contains("do not share a seam ruling"), "{err:?}");
    }

    /// A cut across a shaft's sloping notch: the shaft's corners would move to the notch wall's
    /// two ends, and no ruling joins them (the wall meets the shaft in an ellipse), so the planar
    /// healer cannot take the shaft. SolidCore's extension of the neighbours closes the gap: the
    /// notched shaft comes back. The notch takes the disc's segment x ≥ d = 0.3·z − 4 over
    /// z 30 to 40, ∫ A(d) dd / 0.3 over d 5 to 8 with A(d) = 100·acos(d/10) − d·√(100 − d²),
    /// whose antiderivative is F(d) = 100·(d·acos(d/10) − √(100 − d²)) + (100 − d²)^(3/2) / 3.
    #[test]
    fn a_cut_across_a_shaft_notch_heals_back_to_the_notched_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        // The notch: above z = 30, beyond a wall from x = 5 at the floor to x = 8 at the top.
        let notch = crate::convex_polyhedron(&[
            half(Vec3::new(-1.0, 0.0, 0.3), 4.0),
            half(Vec3::new(0.0, 0.0, -1.0), -30.0),
            half(Vec3::new(0.0, 0.0, 1.0), 41.0),
            half(Vec3::new(1.0, 0.0, 0.0), 13.0),
            half(Vec3::new(0.0, 1.0, 0.0), 11.0),
            half(Vec3::new(0.0, -1.0, 0.0), 11.0),
        ])
        .unwrap();
        let notched = boolean(&shaft, &notch, BoolOp::Cut).unwrap().unwrap();
        // The cut y + z/2 >= 22 crosses the top, the wall, the floor and the shaft below it.
        let chunk = crate::convex_polyhedron(&[
            half(Vec3::new(0.0, -1.0, -0.5), -22.0),
            half(Vec3::new(0.0, 1.0, 0.0), 11.0),
            half(Vec3::new(0.0, 0.0, 1.0), 41.0),
            half(Vec3::new(1.0, 0.0, 0.0), 11.0),
            half(Vec3::new(-1.0, 0.0, 0.0), 11.0),
        ])
        .unwrap();
        let cut = boolean(&notched, &chunk, BoolOp::Cut).unwrap().unwrap();
        let record = crate::brep_record(&cut).unwrap();
        let across: Vec<usize> = (0..record.faces.len())
            .filter(|i| matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { n, .. }) if n.y.abs() > 0.5))
            .collect();
        assert_eq!(across.len(), 1, "{across:?}");
        let back = delete_faces(&cut, &across).unwrap();
        let f = |d: f64| 100.0 * (d * (d / 10.0).det_acos() - (100.0 - d * d).sqrt()) + (100.0 - d * d).det_powf(1.5) / 3.0;
        let whole = 4000.0 * std::f64::consts::PI - (f(8.0) - f(5.0)) / 0.3;
        let v = back.volume_at(1e-3).unwrap();
        assert!((v - whole).abs() < 1e-6 * whole, "{v} vs {whole}");
        // The shaft, its top, the notch's wall and floor, and the bottom.
        assert_eq!(back.face_count(), 5);
        // Where the cut took material: y + z/2 = 22.2, inside the shaft and short of the notch.
        assert_eq!(back.classify_point(Vec3::new(0.0, 9.7, 25.0)).unwrap(), crate::PointClass::Inside);
        sound(&back);
    }

    /// The faces a round or chamfer on the x = 8 shaft flat adds: not the lateral (radius 10), the caps or the flat.
    fn shaft_rims(b: &crate::Body) -> Vec<usize> {
        let record = crate::brep_record(b).unwrap();
        (0..record.faces.len())
            .filter(|i| match crate::offset::surf_of(&record, *i) {
                Some(crate::offset::Surf::Plane { n, .. }) => n.x.abs() < 1.0 - 1e-9 && n.z.abs() < 1.0 - 1e-9,
                Some(crate::offset::Surf::Cylinder { r, .. }) => (r - 10.0).abs() > 1e-9,
                _ => true,
            })
            .collect()
    }

    #[test]
    fn deleting_two_rounds_on_a_shaft_flat_gives_the_flatted_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let rounded = fillet(&flatted, &[Vec3::new(8.0, 6.0, 20.0), Vec3::new(8.0, -6.0, 20.0)], 1.0).unwrap();
        let rounds = shaft_rims(&rounded);
        assert_eq!(rounds.len(), 2, "{rounds:?}");
        let back = delete_faces(&rounded, &rounds).unwrap();
        assert_eq!(back.face_count(), flatted.face_count());
        let (v, w) = (back.volume_at(1e-3).unwrap(), flatted.volume_at(1e-3).unwrap());
        assert!((v - w).abs() < 1e-6 * w, "{v} vs {w}");
        sound(&back);
    }

    #[test]
    fn deleting_two_chamfers_on_a_shaft_flat_gives_the_flatted_shaft() {
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let cut = box_solid(Vec3::new(8.0, -11.0, -1.0), Vec3::new(13.0, 11.0, 41.0)).unwrap();
        let flatted = boolean(&shaft, &cut, BoolOp::Cut).unwrap().unwrap();
        let chamfered = chamfer(&flatted, &[Vec3::new(8.0, 6.0, 20.0), Vec3::new(8.0, -6.0, 20.0)], 0.5).unwrap();
        let chamfers = shaft_rims(&chamfered);
        assert_eq!(chamfers.len(), 2, "{chamfers:?}");
        let back = delete_faces(&chamfered, &chamfers).unwrap();
        assert_eq!(back.face_count(), flatted.face_count());
        let (v, w) = (back.volume_at(1e-3).unwrap(), flatted.volume_at(1e-3).unwrap());
        assert!((v - w).abs() < 1e-6 * w, "{v} vs {w}");
        sound(&back);
    }

    /// A 160 x 100 x 10 plate whose back right corner is a round of radius 32.5 about (130, 67.5),
    /// tangent to the back at (130, 100) and meeting the right side at (160, 80) at a sharp
    /// edge. With `bevel`, a sketched chamfer cuts that edge instead: the right side stops at
    /// (160, `bevel`) and a line runs from there to the round at 40 degrees.
    fn arc_corner_plate(bevel: Option<f64>) -> crate::Body {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let (center, radius) = (Vec2::new(130.0, 67.5), 32.5);
        let at = |t: f64| Vec2::new(center.x + radius * t.det_cos(), center.y + radius * t.det_sin());
        let meet = 12.5f64.det_atan2(30.0);
        let (side_top, from) = match bevel {
            Some(y) => (y, 40f64.to_radians()),
            None => (80.0, meet),
        };
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let mut segs = vec![line(Vec2::new(0.0, 0.0), Vec2::new(160.0, 0.0)), line(Vec2::new(160.0, 0.0), Vec2::new(160.0, side_top))];
        if bevel.is_some() {
            segs.push(line(Vec2::new(160.0, side_top), at(from)));
        }
        let quarter = std::f64::consts::FRAC_PI_2;
        segs.push(Seg2::Arc { center, radius, start: from, sweep: quarter - from });
        segs.push(line(at(quarter), Vec2::new(0.0, 100.0)));
        segs.push(line(Vec2::new(0.0, 100.0), Vec2::new(0.0, 0.0)));
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        crate::extrude(&plane, &[region], 0.0, 10.0).unwrap().pop().unwrap()
    }

    #[test]
    fn deleting_a_sketched_chamfer_beside_a_round_corner_gives_the_sharp_corner() {
        let plain = arc_corner_plate(None);
        // At 65 the side's end lies nearer (160, 55), where the side's line meets the round's
        // circle on the far side, off the round, than (160, 80), where the corner closes.
        for side_top in [70.0, 65.0] {
            let bevelled = arc_corner_plate(Some(side_top));
            let bevel = faces_where(&bevelled, |p| p.x > 154.0 && p.y > side_top - 1.0 && p.y < 89.0);
            assert_eq!(bevel.len(), 1, "{side_top}: {bevel:?}");
            // The right side runs up to the round and the round back down to it: the gap's
            // corner moves along the cylinder, from the chamfer's end to (160, 80).
            let back = delete_faces(&bevelled, &bevel).unwrap_or_else(|e| panic!("{side_top}: {e}"));
            let (v, w) = (back.volume_at(1e-3).unwrap(), plain.volume_at(1e-3).unwrap());
            assert!((v - w).abs() < 1e-6 * w, "{side_top}: {v} vs {w}");
            assert_eq!(back.face_count(), plain.face_count(), "{side_top}");
            sound(&back);
        }
    }

    #[test]
    fn deleting_a_chamfer_on_the_edge_where_a_round_corner_meets_a_side_gives_the_sharp_edge() {
        let plain = arc_corner_plate(None);
        let chamfered = chamfer(&plain, &[Vec3::new(160.0, 80.0, 5.0)], 2.0).unwrap();
        assert_eq!(chamfered.face_count(), plain.face_count() + 1);
        let bevel = faces_where(&chamfered, |p| p.x > 155.0 && p.y > 75.0);
        assert_eq!(bevel.len(), 1, "{bevel:?}");
        let back = delete_faces(&chamfered, &bevel).unwrap();
        let (v, w) = (back.volume_at(1e-3).unwrap(), plain.volume_at(1e-3).unwrap());
        assert!((v - w).abs() < 1e-6 * w, "{v} vs {w}");
        assert_eq!(back.face_count(), plain.face_count());
        sound(&back);
    }

    /// A 60 x 40 x 10 plate with corners rounded at radius 8 and an obround slot through it, 12
    /// wide, its round ends about (20, 20) and (40, 20): profiles that run on smoothly, one round
    /// the outside of its corners and one round the inside.
    fn rounded_plate_with_a_slot() -> crate::Body {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let quarter = std::f64::consts::FRAC_PI_2;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let arc = |c: (f64, f64), radius: f64, start: f64, sweep: f64| Seg2::Arc { center: Vec2::new(c.0, c.1), radius, start, sweep };
        let outer = Loop2 {
            segs: vec![
                line((8.0, 0.0), (52.0, 0.0)),
                arc((52.0, 8.0), 8.0, -quarter, quarter),
                line((60.0, 8.0), (60.0, 32.0)),
                arc((52.0, 32.0), 8.0, 0.0, quarter),
                line((52.0, 40.0), (8.0, 40.0)),
                arc((8.0, 32.0), 8.0, quarter, quarter),
                line((0.0, 32.0), (0.0, 8.0)),
                arc((8.0, 8.0), 8.0, 2.0 * quarter, quarter),
            ],
        };
        let slot = Loop2 {
            segs: vec![
                line((20.0, 26.0), (40.0, 26.0)),
                arc((40.0, 20.0), 6.0, quarter, -2.0 * quarter),
                line((40.0, 14.0), (20.0, 14.0)),
                arc((20.0, 20.0), 6.0, -quarter, -2.0 * quarter),
            ],
        };
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        crate::extrude(&plane, &[Region2 { outer, holes: vec![slot] }], 0.0, 10.0).unwrap().pop().unwrap()
    }

    /// [`rounded_plate_with_a_slot`] and the same with 1 mm chamfers round both top edges, whose
    /// strips are the faces wholly above 8.9 but for the top.
    fn chamfered_plate_with_a_slot() -> (crate::Body, crate::Body) {
        let plain = rounded_plate_with_a_slot();
        let rims: Vec<Vec3> = plain.edges(0.001).unwrap().into_iter().map(|e| e.mid).filter(|p| (p.z - 10.0).abs() < 1e-9).collect();
        let chamfered = chamfer(&plain, &rims, 1.0).unwrap();
        (plain, chamfered)
    }

    /// The chamfer strips of `b` with every corner passing `keep`.
    fn chamfer_strips(b: &crate::Body, keep: impl Fn(Vec3) -> bool) -> Vec<usize> {
        let strips = faces_where(b, |p| p.z > 8.9 && keep(p));
        strips.into_iter().filter(|f| !faces_where(b, |p| p.z > 9.99).contains(f)).collect()
    }

    /// A chamfer's curved strip at an inside corner, picked alone: the flat strips beside it run on
    /// to a mitre, so the chamfer is what lies above both strips' planes at once.
    #[test]
    fn deleting_the_curved_strip_of_a_chamfer_at_an_inside_corner_mitres_the_flat_ones() {
        use solidcore_record::{Seg2, Vec2};
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let quarter = std::f64::consts::FRAC_PI_2;
        for r in [2.0, 5.0, 12.0] {
            let c = 20.0 + r;
            let segs = vec![
                line((0.0, 0.0), (60.0, 0.0)),
                line((60.0, 0.0), (60.0, 20.0)),
                line((60.0, 20.0), (c, 20.0)),
                Seg2::Arc { center: Vec2::new(c, c), radius: r, start: -quarter, sweep: -quarter },
                line((20.0, c), (20.0, 60.0)),
                line((20.0, 60.0), (0.0, 60.0)),
                line((0.0, 60.0), (0.0, 0.0)),
            ];
            let (plain, chamfered) = plate_and_chamfered(segs, |p| (19.0..59.0).contains(&p.x) && (19.0..59.0).contains(&p.y));
            let bend = chamfer_strips(&chamfered, |p| p.x > 18.9 && p.x < c + 0.01 && p.y > 18.9 && p.y < c + 0.01);
            assert_eq!((bend.len(), chamfered.face_count()), (1, plain.face_count() + 3), "{r}");
            let healed = delete_faces(&chamfered, &bend).unwrap_or_else(|e| panic!("{r}: {e}"));
            sound(&healed);
            assert_eq!(healed.face_count(), chamfered.face_count() - 1, "{r}");
            // The strips' planes: z + x = 29 and z + y = 29.
            let s = std::f64::consts::FRAC_1_SQRT_2;
            let above = [
                HalfSpace { n: Vec3::new(-s, 0.0, -s), d: -29.0 * s },
                HalfSpace { n: Vec3::new(0.0, -s, -s), d: -29.0 * s },
                HalfSpace { n: Vec3::new(1.0, 0.0, 0.0), d: 70.0 },
                HalfSpace { n: Vec3::new(0.0, 1.0, 0.0), d: 70.0 },
                HalfSpace { n: Vec3::new(0.0, 0.0, 1.0), d: 11.0 },
            ];
            let expected = boolean(&plain, &convex_polyhedron(&above).unwrap(), BoolOp::Cut).unwrap().unwrap();
            let (v, w) = (healed.volume_at(1e-8).unwrap(), expected.volume_at(1e-8).unwrap());
            assert!((v - w).abs() < 1e-4, "{r}: {v} vs {w}");
        }
    }

    /// A chamfer taken off strip by strip, its two round ends first and the flat strip between them
    /// last, leaves the rounds whole up to the edge, with no patch of their own surface on them. So
    /// it does where the rounds are held as cones that do not open, as a heal can leave them.
    #[test]
    fn a_chamfer_taken_off_strip_by_strip_leaves_no_patch_on_the_rounds() {
        use solidcore_record::brep::Surface;
        let (_, chamfered) = chamfered_plate_with_a_slot();
        let together = delete_faces(&chamfered, &chamfer_strips(&chamfered, |p| p.x > 51.99)).unwrap();
        let mut record = crate::brep_record(&chamfered).unwrap();
        for face in &mut record.faces {
            if let Surface::Cylinder { frame, radius } = face.surface.clone() {
                face.surface = Surface::Cone { frame, radius_at_origin: radius, half_angle: 0.0 };
            }
        }
        let as_cones = crate::Body::from_record(record).unwrap();
        let held = crate::brep_record(&as_cones).unwrap();
        assert!(held.faces.iter().any(|f| matches!(f.surface, Surface::Cone { half_angle: 0.0, .. })), "read back as cylinders");
        let m = 7.5 * std::f64::consts::FRAC_1_SQRT_2;
        for mut body in [chamfered, as_cones] {
            for on in [Vec3::new(52.0 + m, 8.0 - m, 9.5), Vec3::new(52.0 + m, 32.0 + m, 9.5), Vec3::new(59.5, 20.0, 9.5)] {
                let (gap, pick) = body.nearest_face(on).unwrap();
                assert!(gap < 1e-3, "{gap}");
                body = super::delete_faces_grown(&body, &[pick]).unwrap_or_else(|e| panic!("{on:?}: {e}")).body;
                sound(&body);
            }
            let rec = crate::brep_record(&body).unwrap();
            assert!((0..rec.faces.len()).all(|f| super::surf_of(&rec, f).is_some()), "a free-form patch is left");
            let (v, w) = (body.volume_at(1e-8).unwrap(), together.volume_at(1e-8).unwrap());
            assert!((v - w).abs() < 1e-3, "{v} vs {w}");
        }
    }

    /// Every strip of a chamfer round rounded corners goes when picked alone, and only that one. A
    /// strip beside it that cannot reach the wall gets a flat end face, which goes with the strip
    /// on its other side, so strip by strip, in any order, the part gets its sharp edge back.
    #[test]
    fn a_chamfer_goes_strip_by_strip_in_any_order_and_no_other_strip_with_it() {
        use solidcore_record::{Seg2, Vec2};
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let quarter = std::f64::consts::FRAC_PI_2;
        // An L with its inside corner and one outside corner rounded, the others sharp.
        let segs = vec![
            line((0.0, 0.0), (52.0, 0.0)),
            Seg2::Arc { center: Vec2::new(52.0, 8.0), radius: 8.0, start: -quarter, sweep: quarter },
            line((60.0, 8.0), (60.0, 20.0)),
            line((60.0, 20.0), (25.0, 20.0)),
            Seg2::Arc { center: Vec2::new(25.0, 25.0), radius: 5.0, start: -quarter, sweep: -quarter },
            line((20.0, 25.0), (20.0, 60.0)),
            line((20.0, 60.0), (0.0, 60.0)),
            line((0.0, 60.0), (0.0, 0.0)),
        ];
        let (plain, chamfered) = plate_and_chamfered(segs, |_| true);
        let strips = chamfer_strips(&chamfered, |_| true);
        assert_eq!((plain.face_count(), strips.len()), (10, 8));
        let volume = |b: &crate::Body| b.volume_at(1e-8).unwrap();
        for (i, &first) in strips.iter().enumerate() {
            // What each strip is now, by its place in the row.
            let mut left: Vec<usize> = (0..8).map(|k| strips[(i + k * 3) % 8]).collect();
            let mut body = chamfered.clone();
            while !left.is_empty() {
                let pick = left.remove(0);
                let grown = super::delete_faces_grown(&body, &[pick]).unwrap_or_else(|e| panic!("from {first}, {} left: {e}", left.len()));
                sound(&grown.body);
                let rec = crate::brep_record(&grown.body).unwrap();
                assert!((0..rec.faces.len()).all(|f| super::surf_of(&rec, f).is_some()), "from {first}: a wall went free-form");
                let history = grown.body.history().unwrap().clone();
                let count = left.len();
                for f in &mut left {
                    let is = |o: &super::FaceOrigin| matches!(o, super::FaceOrigin::Face { operand: 0, face } if face == f);
                    let now = history.faces.iter().position(|h| h.origins.iter().any(is));
                    *f = now.unwrap_or_else(|| panic!("from {first}, {count} left: strip {f} went along"));
                }
                body = grown.body;
            }
            assert_eq!(body.face_count(), plain.face_count(), "from {first}");
            assert!((volume(&body) - volume(&plain)).abs() < 1e-3, "from {first}: {} vs {}", volume(&body), volume(&plain));
        }
    }

    /// A flat strip of a chamfer whose curved neighbour is gone already, picked alone beside a strip
    /// that stays: the wall under it runs up to the top, and the other strip ends on that wall, at
    /// an outside corner and at an inside one.
    #[test]
    fn deleting_a_flat_chamfer_strip_between_a_bare_round_and_another_strip_ends_that_strip_on_the_wall() {
        use solidcore_record::{Seg2, Vec2};
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let quarter = std::f64::consts::FRAC_PI_2;
        for x in [56.0, 64.0] {
            let segs = vec![
                line((0.0, 0.0), (52.0, 0.0)),
                Seg2::Arc { center: Vec2::new(52.0, 8.0), radius: 8.0, start: -quarter, sweep: quarter },
                line((60.0, 8.0), (60.0, 40.0)),
                line((60.0, 40.0), (x, 60.0)),
                line((x, 60.0), (0.0, 60.0)),
                line((0.0, 60.0), (0.0, 0.0)),
            ];
            let (plain, chamfered) = plate_and_chamfered(segs, |p| p.x > 53.0 && p.y < 59.0 || p.y < 0.5);
            // The strips along y = 0, round the corner, and along the two sides past it.
            assert_eq!(chamfered.face_count(), plain.face_count() + 4, "{x}");
            let m = 7.5 * std::f64::consts::FRAC_1_SQRT_2;
            let mut healed = chamfered.clone();
            for on in [Vec3::new(52.0 + m, 8.0 - m, 9.5), Vec3::new(59.5, 20.0, 9.5)] {
                let (gap, pick) = healed.nearest_face(on).unwrap();
                assert!(gap < 1e-3, "{x}: {gap}");
                healed = delete_faces(&healed, &[pick]).unwrap_or_else(|e| panic!("{x}, {on:?}: {e}"));
                sound(&healed);
            }
            assert_eq!(healed.face_count(), plain.face_count() + 2, "{x}");
            // Off the plain plate goes what lies above the two strips that stay, and at the inside
            // corner only what is past the wall the one there ends on.
            let out = Vec3::new(20.0, 60.0 - x, 0.0) * (1.0 / (400.0 + (60.0 - x) * (60.0 - x)).sqrt());
            let s = std::f64::consts::FRAC_1_SQRT_2;
            let above = [
                HalfSpace { n: Vec3::new(-out.x * s, -out.y * s, -s), d: -(out.dot(Vec3::new(60.0, 40.0, 0.0)) + 9.0) * s },
                HalfSpace { n: Vec3::new(-1.0, 0.0, 0.0), d: if x > 60.0 { -60.0 } else { -50.0 } },
                HalfSpace { n: Vec3::new(0.0, -1.0, 0.0), d: -30.0 },
                HalfSpace { n: Vec3::new(1.0, 0.0, 0.0), d: 70.0 },
                HalfSpace { n: Vec3::new(0.0, 1.0, 0.0), d: 70.0 },
                HalfSpace { n: Vec3::new(0.0, 0.0, 1.0), d: 11.0 },
            ];
            let along = [
                HalfSpace { n: Vec3::new(0.0, s, -s), d: -9.0 * s },
                HalfSpace { n: Vec3::new(-1.0, 0.0, 0.0), d: 10.0 },
                HalfSpace { n: Vec3::new(1.0, 0.0, 0.0), d: 70.0 },
                HalfSpace { n: Vec3::new(0.0, -1.0, 0.0), d: 10.0 },
                HalfSpace { n: Vec3::new(0.0, 0.0, 1.0), d: 11.0 },
            ];
            let cut = |b: &crate::Body, by: &[HalfSpace]| boolean(b, &convex_polyhedron(by).unwrap(), BoolOp::Cut).unwrap().unwrap();
            let expected = cut(&cut(&plain, &above), &along);
            let (v, w) = (healed.volume_at(1e-8).unwrap(), expected.volume_at(1e-8).unwrap());
            assert!((v - w).abs() < 1e-3, "{x}: {v} vs {w}");
        }
    }

    /// Two neighbouring strips of a chamfer round a box's top come off alone: the two that stay run
    /// on to the walls, and nothing goes that was not picked.
    #[test]
    fn deleting_two_neighbouring_chamfer_strips_of_a_box_leaves_the_other_two() {
        use solidcore_record::{Seg2, Vec2};
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let at = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)];
        let segs = (0..4).map(|i| line(at[i], at[(i + 1) % 4])).collect();
        let (plain, _) = plate_and_chamfered(segs, |_| true);
        let rims: Vec<Vec3> = plain.edges(0.001).unwrap().into_iter().map(|e| e.mid).filter(|p| (p.z - 10.0).abs() < 1e-9).collect();
        let chamfered = chamfer(&plain, &rims, 2.0).unwrap();
        assert_eq!(chamfered.face_count(), 10);
        let strips = [Vec3::new(20.0, 1.0, 9.0), Vec3::new(39.0, 15.0, 9.0), Vec3::new(20.0, 29.0, 9.0), Vec3::new(1.0, 15.0, 9.0)];
        for i in 0..4 {
            let pick = [strips[i], strips[(i + 1) % 4]].map(|on| chamfered.nearest_face(on).unwrap().1);
            let grown = super::delete_faces_grown(&chamfered, &pick).unwrap_or_else(|e| panic!("{i}: {e}"));
            sound(&grown.body);
            assert!(grown.added.is_empty() && grown.growth.is_none(), "{i}: {:?}", grown.added);
            assert_eq!(grown.body.face_count(), 8, "{i}");
            // The box less two prisms of 2 mm legs, which share a pyramid of 2 x 2 x 2 at their corner.
            let full = 12000.0 - (0.5 * 2.0 * 2.0 * (40.0 + 30.0) - 8.0 / 3.0);
            let v = grown.body.volume_at(1e-8).unwrap();
            assert!((v - full).abs() < 1e-6, "{i}: {v} vs {full}");
        }
    }

    /// The whole chamfer round a profile that runs on smoothly comes off in one pick, outside
    /// corners and inside ones, alone and both at once: the plate as it was before the chamfer.
    #[test]
    fn deleting_a_whole_chamfer_round_rounded_corners_gives_the_plain_plate() {
        let (plain, chamfered) = chamfered_plate_with_a_slot();
        let slot = |p: Vec3| (12.0..=48.0).contains(&p.x) && (12.0..=28.0).contains(&p.y);
        let (inner, all) = (chamfer_strips(&chamfered, slot), chamfer_strips(&chamfered, |_| true));
        let outer: Vec<usize> = all.iter().copied().filter(|f| !inner.contains(f)).collect();
        assert_eq!((outer.len(), inner.len()), (8, 4));
        let volume = |b: &crate::Body| b.volume_at(1e-8).unwrap();
        // 60 x 40 less the corners' squares outside their quarter circles, less the slot.
        let pi = std::f64::consts::PI;
        let full = 10.0 * (2400.0 - 64.0 * (4.0 - pi) - (240.0 + 36.0 * pi));
        assert!((volume(&plain) - full).abs() < 1e-4, "{}", volume(&plain));
        let mut bare = 0.0;
        for (pick, left) in [(&outer, 4), (&inner, 8), (&all, 0)] {
            let healed = delete_faces(&chamfered, pick).unwrap();
            sound(&healed);
            assert_eq!(healed.face_count(), plain.face_count() + left);
            let gain = volume(&healed) - volume(&chamfered);
            if left == 0 {
                assert!((volume(&healed) - full).abs() < 1e-4, "{} vs {full}", volume(&healed));
                assert!((gain - bare).abs() < 1e-4, "{gain} vs {bare}");
            }
            bare += gain;
        }
    }

    /// A chamfer's strips round two corners and the side between them come off, and the strips
    /// that stay run on to the new sharp edge: the bevelled plate with, over the end it was
    /// taken from, the plain plate cut by the two planes of those strips.
    #[test]
    fn deleting_part_of_a_chamfer_runs_the_strips_that_stay_on_to_the_sharp_edge() {
        let (plain, chamfered) = chamfered_plate_with_a_slot();
        let end = chamfer_strips(&chamfered, |p| p.x > 51.99);
        assert_eq!(end.len(), 3);
        let healed = delete_faces(&chamfered, &end).unwrap();
        sound(&healed);
        assert_eq!(healed.face_count(), chamfered.face_count() - 3);
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let tip = box_solid(Vec3::new(52.0, -5.0, -5.0), Vec3::new(65.0, 45.0, 15.0)).unwrap();
        // The front strip's plane: z - y = 9; the back one's: z + y = 49.
        let under = [HalfSpace { n: Vec3::new(0.0, -s, s), d: 9.0 * s }, HalfSpace { n: Vec3::new(0.0, s, s), d: 49.0 * s }];
        let sides = [
            HalfSpace { n: Vec3::new(1.0, 0.0, 0.0), d: 90.0 },
            HalfSpace { n: Vec3::new(-1.0, 0.0, 0.0), d: 90.0 },
            HalfSpace { n: Vec3::new(0.0, 0.0, -1.0), d: 90.0 },
        ];
        let roof = convex_polyhedron(&under.into_iter().chain(sides).collect::<Vec<_>>()).unwrap();
        let end_of_it = boolean(&plain, &tip, BoolOp::Intersect).unwrap().unwrap();
        let cut = boolean(&end_of_it, &roof, BoolOp::Intersect).unwrap().unwrap();
        let rest = boolean(&chamfered, &tip, BoolOp::Cut).unwrap().unwrap();
        let expected = cut.volume_at(1e-8).unwrap() + rest.volume_at(1e-8).unwrap();
        let measured = healed.volume_at(1e-8).unwrap();
        assert!((measured - expected).abs() < 1e-4, "{measured} vs {expected}");
        assert!(measured > chamfered.volume_at(1e-8).unwrap() + 1.0);
        // Turned to any angle the same: the strips' edges touch the rounds' rims midway between
        // the two points where they cross the walls, and only one of those is past the strip.
        for degrees in [7.0, 23.0, 41.0, 58.0, 101.0, 163.0, 222.0, 311.0f64] {
            let turned = crate::transform(&chamfered, Vec3::ZERO, Vec3::ZERO, Vec3::Z, degrees.to_radians()).unwrap();
            let healed = delete_faces(&turned, &end).unwrap_or_else(|e| panic!("{degrees}: {e}"));
            let v = healed.volume_at(1e-8).unwrap();
            assert!((v - expected).abs() < 1e-4, "{degrees}: {v} vs {expected}");
        }
    }

    /// One flat strip picked alone is still refused by the plain entry (the curved strips beside it
    /// bend away from the gap). The grown one takes it off alone and closes each of those two with
    /// an end face square to the edge, so just the 24 mm of the strip fill up again.
    #[test]
    fn deleting_one_flat_strip_of_a_chamfer_closes_the_bends_beside_it() {
        let (_, chamfered) = chamfered_plate_with_a_slot();
        let end = chamfer_strips(&chamfered, |p| p.x > 51.99);
        let flat = chamfer_strips(&chamfered, |p| p.x > 58.9);
        assert_eq!((flat.len(), end.len()), (1, 3));
        assert!(delete_faces(&chamfered, &flat).is_err());
        let grown = super::delete_faces_grown(&chamfered, &flat).unwrap();
        assert_eq!((grown.growth, &grown.added[..]), (None, &[][..]));
        sound(&grown.body);
        assert_eq!(grown.body.face_count(), chamfered.face_count() + 1);
        let volume = |b: &crate::Body| b.volume_at(1e-8).unwrap();
        assert!((volume(&grown.body) - volume(&chamfered) - 12.0).abs() < 1e-6);
        // The strip with one of the two bends: only the other is closed.
        let bend = end.iter().copied().find(|f| !flat.contains(f)).unwrap();
        let grown = super::delete_faces_grown(&chamfered, &[flat[0], bend]).unwrap();
        assert_eq!((grown.growth, &grown.added[..]), (None, &[][..]));
        sound(&grown.body);
        assert_eq!(grown.body.face_count(), chamfered.face_count() - 1);
    }

    /// A round strip that meets a flat one at a sharp, narrow corner, where that one cannot run on
    /// to the round wall, goes alone at either end of the part. The wall is chamfered at both ends,
    /// so the other end's strip shares the wall whose outline is made anew.
    #[test]
    fn deleting_a_round_strip_beside_a_narrow_corner_leaves_the_strips_of_both_ends() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let (sin, cos) = cad_geom::det::sin_cos(16f64.to_radians());
        let tip = (6.0 * cos, 6.0 * sin);
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 6.0, start: 16f64.to_radians(), sweep: -196f64.to_radians() };
        let to = [(-6.0, 12.0), (-12.0, 12.0), (-12.0, -10.0), (15.0, -10.0), (15.0, 12.0), (2.0, 12.0), (5.25, 0.6), tip];
        let mut segs = vec![round, line((-6.0, 0.0), to[0])];
        segs.extend(to.windows(2).map(|w| line(w[0], w[1])));
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let plain = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        let rims: Vec<Vec3> = plain.edges(0.001).unwrap().into_iter().map(|e| e.mid).filter(|p| (p.z - 5.0).abs() > 4.9).collect();
        let chamfered = chamfer(&plain, &rims, 0.5).unwrap();
        assert_eq!(chamfered.face_count(), plain.face_count() + rims.len());
        let mut body = chamfered.clone();
        for z in [0.25, 9.75] {
            let before = body.volume_at(1e-8).unwrap();
            let (gap, pick) = body.nearest_face(Vec3::new(0.0, -6.25, z)).unwrap();
            assert!(gap < 1e-3, "{gap}");
            let grown = super::delete_faces_grown(&body, &[pick]).unwrap_or_else(|e| panic!("{z}: {e}"));
            assert!(grown.added.is_empty(), "{z}");
            sound(&grown.body);
            // The strip's own part: a triangle 0.5 x 0.5 swept round 196 degrees, its middle 1/6 off
            // the wall, and what the flat strip leaves at the narrow corner.
            let swept = 0.125 * (6.0 + 0.5 / 3.0) * 196f64.to_radians();
            let filled = grown.body.volume_at(1e-8).unwrap() - before;
            assert!((filled - swept).abs() < 0.1, "{z}: {filled} vs {swept}");
            body = grown.body;
        }
    }

    /// A block whose top front edge is rounded (r 3) and whose sides bend where that round ends,
    /// chamfered 0.75 round both sides. The strip on the round goes the same way at either side,
    /// whichever face its outline starts at: the upright strip in front runs on up to the round, and
    /// only the one on top, which bends away, gets an end face.
    #[test]
    fn deleting_the_chamfer_strip_on_a_rounded_edge_ends_the_strips_beside_it_alike_at_both_sides() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let quarter = std::f64::consts::FRAC_PI_2;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let bend = |x: f64, start: f64| Seg2::Arc { center: Vec2::new(x, 3.0), radius: 9.0, start, sweep: quarter };
        let segs = vec![
            line((0.0, 0.0), (20.0, 0.0)),
            line((20.0, 0.0), (20.0, 3.0)),
            bend(11.0, 0.0),
            line((11.0, 12.0), (9.0, 12.0)),
            bend(9.0, quarter),
            line((0.0, 3.0), (0.0, 0.0)),
        ];
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let plain = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 12.0).unwrap().pop().unwrap();
        let (big, small) = (3.0f64, 0.75f64);
        let plain = fillet(&plain, &[Vec3::new(10.0, 0.0, 12.0)], big).unwrap();
        let round_sides = |p: &Vec3| {
            let side = (p.x - 10.0).abs() > 9.99 && p.y < 2.9 && p.z > 0.1;
            side || (p.z > 11.99 && p.y > 3.1)
        };
        let rims: Vec<Vec3> = plain.edges(0.001).unwrap().into_iter().map(|e| e.mid).filter(round_sides).collect();
        assert_eq!(rims.len(), 7, "{rims:?}");
        let chamfered = chamfer(&plain, &rims, small).unwrap();
        assert_eq!(chamfered.face_count(), 16);
        // The strip was a triangle swept a quarter turn, its middle a third of its width off the
        // round. The upright strip's plane, run on, cuts off what lies outside it above z 9: at the
        // height h over that, a triangle with legs of sqrt(9 - h^2) - 2.25.
        let swept = 0.5 * small * small * quarter * (big - small / 3.0);
        let inner = big - small;
        let up = (big * big - inner * inner).sqrt();
        let cut = 0.5 * (big * big * up - up * up * up / 3.0 - inner * big * big * cad_geom::det::atan(up / inner));
        let on_round = (big - 0.5 * small) * std::f64::consts::FRAC_1_SQRT_2;
        let strip = |x: f64| Vec3::new(x, big - on_round, 12.0 - big + on_round);
        let mut both = chamfered.clone();
        for (x, gone) in [(0.5 * small, 1.0), (20.0 - 0.5 * small, 2.0)] {
            // alone, and with the ones before it gone
            for (body, count) in [(chamfered.clone(), 1.0), (both.clone(), gone)] {
                let (gap, pick) = body.nearest_face(strip(x)).unwrap();
                assert!(gap < 1e-3, "{gap}");
                let grown = super::delete_faces_grown(&body, &[pick]).unwrap_or_else(|e| panic!("{x}: {e}"));
                sound(&grown.body);
                assert!(grown.added.is_empty(), "{x}");
                assert_eq!(grown.body.face_count(), 16, "{x}: one strip gone, one end face made");
                let filled = grown.body.volume_at(1e-8).unwrap() - chamfered.volume_at(1e-8).unwrap();
                assert!((filled - count * (swept - cut)).abs() < 1e-5, "{x}: {filled} vs {count} x {}", swept - cut);
                both = grown.body;
            }
        }
    }

    /// The top and the walls would run on through an arm of the part that ends over the chamfer,
    /// inside the sharp edge: refused, not a part that passes through itself.
    #[test]
    fn a_chamfer_under_an_arm_that_ends_inside_the_sharp_edge_is_refused() {
        let (_, chamfered) = chamfered_plate_with_a_slot();
        let union = |a: &crate::Body, b: &crate::Body| boolean(a, b, BoolOp::Union).unwrap().unwrap();
        let block = |a: [f64; 3], b: [f64; 3]| box_solid(Vec3::from(a), Vec3::from(b)).unwrap();
        // up from the plate, out over its front edge, and a tip down to 9.8 at y 0.1 to 0.3, over
        // the strip there (9.1 to 9.3)
        let arm = union(
            &union(&block([28.0, 5.0, 9.0], [32.0, 9.0, 16.0]), &block([28.0, 0.1, 14.0], [32.0, 9.0, 16.0])),
            &block([29.0, 0.1, 9.8], [31.0, 0.3, 15.0]),
        );
        let part = union(&chamfered, &arm);
        let strips: Vec<usize> = chamfer_strips(&part, |p| p.z < 10.01 && !((12.0..=48.0).contains(&p.x) && (12.0..=28.0).contains(&p.y)));
        let strips: Vec<usize> = strips.into_iter().filter(|f| faces_where(&part, |p| p.z < 10.01 && (p.z - 9.8).abs() > 1e-6).contains(f)).collect();
        assert_eq!(strips.len(), 8);
        assert!(delete_faces(&part, &strips).is_err());
        assert!(super::delete_faces_grown(&part, &strips).is_err());
    }

    /// An edge that stays is carried on along its own line, never turned to reach a new corner (a
    /// line that splits the top, between two corners the chamfer goes back from).
    #[test]
    fn an_edge_is_carried_on_only_along_its_own_line() {
        let was = [Vec3::new(8.0, 1.0, 10.0), Vec3::new(52.0, 39.0, 10.0)];
        let along = |a: Vec3, b: Vec3| super::chamfer_run::runs_on(was, [a, b], 1e-6);
        // from the walls' sharp corners it would be another line
        assert!(!along(Vec3::new(8.0, 0.0, 10.0), Vec3::new(52.0, 40.0, 10.0)));
        // run on both ways, or cut short, it is the same one; the other way round it is not
        let d = was[1] - was[0];
        assert!(along(was[0] - d * 0.1, was[1] + d * 0.1) && along(was[0] + d * 0.4, was[1] - d * 0.4));
        assert!(!along(was[1], was[0]));
    }

    /// A part that came in through STEP holds its edges to a looser tolerance than one made here;
    /// its chamfer comes off to the same shape.
    #[test]
    fn deleting_a_chamfer_run_from_an_imported_part_gives_the_same_shape() {
        let (plain, chamfered) = chamfered_plate_with_a_slot();
        let imported = step_roundtrip(&chamfered);
        let volume = |b: &crate::Body| b.volume_at(1e-8).unwrap();
        for keep in [|_: Vec3| true, |p: Vec3| p.x > 51.99] {
            let (here, there) = (chamfer_strips(&chamfered, keep), chamfer_strips(&imported, keep));
            assert_eq!(here.len(), there.len());
            let (a, b) = (delete_faces(&chamfered, &here).unwrap(), delete_faces(&imported, &there).unwrap());
            sound(&b);
            assert_eq!(a.face_count(), b.face_count());
            assert!((volume(&a) - volume(&b)).abs() < 1e-3, "{} vs {}", volume(&a), volume(&b));
        }
        assert_eq!(delete_faces(&imported, &chamfer_strips(&imported, |_| true)).unwrap().face_count(), plain.face_count());
    }

    /// A part whose faces meet only within its edges' tolerance (one worked on for long): the top of
    /// the plate leans by 4 um a metre about its middle, so it leaves the circles round the corners
    /// by up to 8 x 4e-6 = 3.2e-5 mm, more than an edge made new is held to and less than the
    /// chamfer's edges are. The lean takes off on one side what it adds on the other.
    #[test]
    fn a_chamfer_comes_off_a_part_whose_faces_meet_only_within_its_edges_tolerance() {
        let (plain, chamfered) = chamfered_plate_with_a_slot();
        let mut record = chamfered.record().clone();
        let lean = 4e-6;
        let top = record.faces.iter_mut().find_map(|f| match &mut f.surface {
            solidcore_record::brep::Surface::Plane { origin, u_axis, v_axis }
                if u_axis[2].abs() + v_axis[2].abs() < 1e-9 && (origin[2] - 10.0).abs() < 1e-9 =>
            {
                Some((origin, u_axis, v_axis))
            }
            _ => None,
        });
        let (origin, u_axis, v_axis) = top.unwrap();
        origin[2] += lean * (origin[0] - 30.0);
        u_axis[2] += lean * u_axis[0];
        v_axis[2] += lean * v_axis[0];
        record.edges.iter_mut().for_each(|e| e.tolerance = 3.2e-4);
        record.vertices.iter_mut().for_each(|v| v.tolerance = 3.2e-4);
        let leaning = crate::Body::from_record(record).unwrap();
        let healed = delete_faces(&leaning, &chamfer_strips(&leaning, |_| true)).unwrap();
        sound(&healed);
        assert_eq!(healed.face_count(), plain.face_count());
        let volume = |b: &crate::Body| b.volume_at(1e-8).unwrap();
        assert!((volume(&healed) - volume(&plain)).abs() < 1e-2, "{} vs {}", volume(&healed), volume(&plain));
        let tolerance = healed.record().edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
        assert!(tolerance <= 3.2e-4, "no edge is looser than the ones the part had: {tolerance}");
    }

    /// An L 60 x 60 x 10 with legs 20 wide, its inside corner rounded at radius 5, chamfered 1 mm
    /// round the top. The round strip of the inside corner and a flat one beside it come off alone:
    /// the wall runs away from the plane of the flat strip past the corner, which an end face
    /// closes. What is left is the L with the other edges and that strip chamfered.
    #[test]
    fn strips_round_an_inside_corner_leave_the_one_past_the_corner() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let quarter = std::f64::consts::FRAC_PI_2;
        let segs = vec![
            line((0.0, 0.0), (60.0, 0.0)),
            line((60.0, 0.0), (60.0, 20.0)),
            line((60.0, 20.0), (25.0, 20.0)),
            Seg2::Arc { center: Vec2::new(25.0, 25.0), radius: 5.0, start: -quarter, sweep: -quarter },
            line((20.0, 25.0), (20.0, 60.0)),
            line((20.0, 60.0), (0.0, 60.0)),
            line((0.0, 60.0), (0.0, 0.0)),
        ];
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let plain = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        let rims: Vec<Vec3> = plain.edges(0.001).unwrap().into_iter().map(|e| e.mid).filter(|p| (p.z - 10.0).abs() < 1e-9).collect();
        let outside: Vec<Vec3> = rims.iter().copied().filter(|p| p.x < 1.0 || p.y < 1.0 || p.x > 59.0 || p.y > 59.0).collect();
        assert_eq!((rims.len(), outside.len()), (7, 4));
        let chamfered = chamfer(&plain, &rims, 1.0).unwrap();
        let expected = chamfer(&plain, &outside, 1.0).unwrap();
        let past = chamfer_strips(&chamfered, |p| p.x > 18.9 && p.x < 20.1 && p.y > 24.9);
        let picked = chamfer_strips(&chamfered, |p| p.x > 18.9 && p.y > 18.9 && p.y < 25.1);
        assert_eq!((past.len(), picked.len()), (1, 2));
        assert!(delete_faces(&chamfered, &picked).is_err());
        let grown = super::delete_faces_grown(&chamfered, &picked).unwrap();
        assert_eq!((grown.growth, &grown.added[..]), (None, &[][..]));
        sound(&grown.body);
        assert_eq!(grown.body.face_count(), expected.face_count() + 2);
        // Its strip is 35 long, and where it meets the one across its end only one of them counts.
        let (v, w) = (grown.body.volume_at(1e-8).unwrap(), expected.volume_at(1e-8).unwrap() - (17.5 - 1.0 / 3.0));
        assert!((v - w).abs() < 1e-4, "{v} vs {w}");
    }

    /// The walls of a drafted plate with rounded corners are planes and cones side by side too, but
    /// no chamfer: a wall takes none beside it along, also where it stands on a straight band.
    #[test]
    fn a_drafted_wall_beside_round_corners_takes_no_other_wall_along() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_geom::PlaneGeom;
        let quarter = std::f64::consts::FRAC_PI_2;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let arc = |c: (f64, f64), start: f64| Seg2::Arc { center: Vec2::new(c.0, c.1), radius: 8.0, start, sweep: quarter };
        let segs = vec![
            line((8.0, 0.0), (52.0, 0.0)),
            arc((52.0, 8.0), -quarter),
            line((60.0, 8.0), (60.0, 32.0)),
            arc((52.0, 32.0), 0.0),
            line((52.0, 40.0), (8.0, 40.0)),
            arc((8.0, 32.0), quarter),
            line((0.0, 32.0), (0.0, 8.0)),
            arc((8.0, 8.0), 2.0 * quarter),
        ];
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let drafted = crate::extrude_tapered(&plane, &region, 10.0, 1.0, -0.2, Default::default()).unwrap();
        assert_eq!(drafted.face_count(), 10);
        let wall = faces_where(&drafted, |p| p.x > 57.9);
        assert_eq!(wall.len(), 1);
        assert!(super::one_face::heal_with_ends(&drafted, &wall.iter().copied().collect()).unwrap().is_none());
        // under a straight band 2 high the band and the plate it stands on do meet
        let band = crate::extrude(&plane, std::slice::from_ref(&region), -2.0, 0.0).unwrap().pop().unwrap();
        let post = boolean(&band, &drafted, BoolOp::Union).unwrap().unwrap();
        let wall = faces_where(&post, |p| p.x > 57.9 && p.z > -0.1);
        assert_eq!((post.face_count(), wall.len()), (18, 1));
        assert!(super::delete_faces_grown(&post, &wall).is_err());
    }

    /// A 10 mm plate of `segs` and the same with `rims` picks its top edges to chamfer 1 mm.
    fn plate_and_chamfered(segs: Vec<solidcore_record::Seg2>, rims: impl Fn(Vec3) -> bool) -> (crate::Body, crate::Body) {
        use solidcore_record::{Loop2, Plane, Region2};
        use solidcraft_geom::PlaneGeom;
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let plain = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        let top = |p: &Vec3| (p.z - 10.0).abs() < 1e-9 && rims(*p);
        let picked: Vec<Vec3> = plain.edges(0.001).unwrap().into_iter().map(|e| e.mid).filter(top).collect();
        let chamfered = chamfer(&plain, &picked, 1.0).unwrap();
        (plain, chamfered)
    }

    /// A keyhole: a neck of half width 4.9 runs into a lobe of radius 5 about 11 degrees off
    /// tangent. The chamfer that stays on one side of the neck stops where it meets the lobe's
    /// wall, and does not run on over the lobe to its far side.
    #[test]
    fn a_strip_that_stays_beside_a_round_met_at_an_angle_stops_at_its_near_side() {
        use solidcore_record::{Seg2, Vec2};
        let (r, w) = (5.0f64, 4.9f64);
        let x = (r * r - w * w).sqrt();
        let half = std::f64::consts::PI - cad_geom::det::atan(w / x);
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let segs = vec![
            line((-30.0, -w), (-x, -w)),
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start: -half, sweep: 2.0 * half },
            line((-x, w), (-30.0, w)),
            line((-30.0, w), (-30.0, -w)),
        ];
        let (_, chamfered) = plate_and_chamfered(segs.clone(), |_| true);
        // the upper side of the neck and its end stay chamfered
        let (_, expected) = plate_and_chamfered(segs, |p| p.x < -29.0 || (p.x < -5.5 && p.y > 0.0));
        let lobe = chamfer_strips(&chamfered, |p| p.x > -1.1);
        let lower = chamfer_strips(&chamfered, |p| p.x < 0.0 && p.y < -3.8);
        assert_eq!((lobe.len(), lower.len()), (1, 1));
        let healed = delete_faces(&chamfered, &[lobe[0], lower[0]]).unwrap();
        sound(&healed);
        let (v, e) = (healed.volume_at(1e-8).unwrap(), expected.volume_at(1e-8).unwrap());
        assert!((v - e).abs() < 1e-4, "{v} vs {e}");
    }

    /// A stop at any check of a chamfer run's heal is the heal's answer, not a refusal.
    #[test]
    fn a_stop_during_a_chamfer_runs_heal_is_not_a_refusal() {
        let (_, chamfered) = chamfered_plate_with_a_slot();
        let rec = crate::brep_record(&chamfered).unwrap();
        let end = chamfer_strips(&chamfered, |p| p.x > 51.99).into_iter().collect();
        a_stop_is_never_no_heal(|| super::chamfer_run::heal(&chamfered, &rec, &end));
    }

    /// A blind hole's wall picked alone: its floor has no edge left on the rest of the body, so
    /// the plain pick is refused and the grown entry takes the floor along and closes the hole,
    /// in a plain plate and where the floor lies on a plate under a pin.
    #[test]
    fn deleting_a_blind_holes_wall_alone_closes_the_hole() {
        use super::{Growth, delete_faces_grown};

        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let drill = cylinder(Vec3::new(30.0, 20.0, 5.0), Vec3::Z, 3.0, 6.0).unwrap();
        let holed = boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
        let wall = holed.nearest_face(Vec3::new(33.0, 20.0, 7.0)).unwrap().1;
        let floor = holed.nearest_face(Vec3::new(30.0, 20.0, 5.0)).unwrap().1;
        assert!(delete_faces(&holed, &[wall]).is_err(), "the plain pick stays refused");
        let grown = delete_faces_grown(&holed, &[wall]).unwrap();
        assert_eq!((grown.added.clone(), grown.growth), (vec![floor], Some(Growth::Enclosed)));
        assert!((grown.body.volume_at(1e-8).unwrap() - 24000.0).abs() < 1e-6);
        assert_eq!(grown.body.face_count(), 6);
        sound(&grown.body);

        let plate = box_solid(Vec3::ZERO, Vec3::new(160.0, 100.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(80.0, 30.0, 10.0), Vec3::Y, 2.5, 40.0).unwrap();
        let pinned = boolean(&plate, &pin, BoolOp::Union).unwrap().unwrap();
        let want = pinned.volume_at(1e-8).unwrap();
        let drill = cylinder(Vec3::new(80.0, 50.0, 10.0), Vec3::Z, 1.0, 4.0).unwrap();
        let holed = boolean(&pinned, &drill, BoolOp::Cut).unwrap().unwrap();
        let wall = holed.nearest_face(Vec3::new(81.0, 50.0, 11.0)).unwrap().1;
        let grown = delete_faces_grown(&holed, &[wall]).unwrap();
        assert_eq!(grown.added.len(), 1);
        let v = grown.body.volume_at(1e-8).unwrap();
        assert!((v - want).abs() < 1e-6 * want, "{v} against {want}");
        assert_eq!(grown.body.face_count(), pinned.face_count());
    }

    /// Only a face whose every edge borders the chosen faces goes along: a blind hole's floor
    /// does when its wall is chosen, a notch's floor does not when its three walls are (one of
    /// its edges is on the plate's side).
    #[test]
    fn only_a_face_with_no_free_edge_goes_with_the_chosen_faces() {
        use std::collections::BTreeSet;

        use super::enclosed_faces;

        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let drill = cylinder(Vec3::new(30.0, 20.0, 5.0), Vec3::Z, 3.0, 6.0).unwrap();
        let holed = boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
        let rec = crate::brep_record(&holed).unwrap();
        let wall = holed.nearest_face(Vec3::new(33.0, 20.0, 7.0)).unwrap().1;
        let floor = holed.nearest_face(Vec3::new(30.0, 20.0, 5.0)).unwrap().1;
        assert_eq!(enclosed_faces(&rec, &BTreeSet::from([wall])), vec![floor]);

        let notch = box_solid(Vec3::new(50.0, 15.0, 5.0), Vec3::new(61.0, 25.0, 11.0)).unwrap();
        let notched = boolean(&plate, &notch, BoolOp::Cut).unwrap().unwrap();
        let rec = crate::brep_record(&notched).unwrap();
        let walls: BTreeSet<usize> = [Vec3::new(55.0, 15.0, 7.0), Vec3::new(55.0, 25.0, 7.0), Vec3::new(50.0, 20.0, 7.0)]
            .iter()
            .map(|p| notched.nearest_face(*p).unwrap().1)
            .collect();
        assert_eq!(walls.len(), 3);
        assert!(enclosed_faces(&rec, &walls).is_empty());
    }

    /// The plain pick runs first: a pick that heals on its own grows nothing and gives the plain
    /// result (a boss top inside its deleted round has the topology of a hole's floor, yet must
    /// stay). A chamfered post's wall alone is refused plain; growing it would take the floor
    /// along and cap the chamfer's band flat, keeping a 2 mm frustum (488pi/3 of about 2963pi):
    /// only the flat cap closes that, so the grown pick keeps the plain refusal.
    #[test]
    fn a_pick_that_heals_on_its_own_grows_nothing() {
        use super::delete_faces_grown;

        let same = |body: &crate::Body, picks: &[usize]| {
            let plain = delete_faces(body, picks).unwrap();
            let grown = delete_faces_grown(body, picks).unwrap();
            assert!(grown.added.is_empty() && grown.growth.is_none(), "{picks:?}: {:?}", grown.added);
            assert_eq!(grown.body.face_count(), plain.face_count());
            let (v, w) = (grown.body.volume_at(1e-3).unwrap(), plain.volume_at(1e-3).unwrap());
            assert!((v - w).abs() < 1e-9 * w.abs().max(1.0), "{picks:?}: {v} vs {w}");
        };
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
        let chamfered = chamfer(&post, &[Vec3::new(10.0, 0.0, 30.0)], 2.0).unwrap();
        same(&chamfered, &cone_faces(&chamfered, false));
        let wall = cylinder_faces(&chamfered);
        assert!(delete_faces(&chamfered, &wall).is_err());
        let refusal = delete_faces_grown(&chamfered, &wall).unwrap_err().to_string();
        assert_eq!(refusal, delete_faces(&chamfered, &wall).unwrap_err().to_string());

        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let boss = cylinder(Vec3::new(20.0, 15.0, 5.0), Vec3::Z, 5.0, 8.0).unwrap();
        let bossed = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        for edge in [Vec3::new(25.0, 15.0, 5.0), Vec3::new(25.0, 15.0, 13.0)] {
            let rounded = fillet(&bossed, &[edge], 1.0).unwrap();
            let record = crate::brep_record(&rounded).unwrap();
            let round: Vec<usize> = (0..record.faces.len())
                .filter(|i| {
                    !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. } | crate::offset::Surf::Cylinder { .. }))
                })
                .collect();
            assert_eq!(round.len(), 1, "{edge:?}");
            same(&rounded, &round);
        }

        let b = box_solid(Vec3::ZERO, Vec3::new(25.0, 25.0, 10.0)).unwrap();
        let picks = [Vec3::new(12.5, 0.0, 0.0), Vec3::new(25.0, 12.5, 0.0), Vec3::new(12.5, 25.0, 0.0), Vec3::new(0.0, 12.5, 0.0)];
        let rounded = fillet(&b, &picks, 2.0).unwrap();
        let record = crate::brep_record(&rounded).unwrap();
        let rounds: Vec<usize> =
            (0..record.faces.len()).filter(|i| !matches!(crate::offset::surf_of(&record, *i), Some(crate::offset::Surf::Plane { .. }))).collect();
        same(&rounded, &rounds);

        let (post, round) = post_with_a_round_cut();
        same(&post, &round);

        let ball = crate::sphere(Vec3::ZERO, 5.0).unwrap();
        let upper = box_solid(Vec3::new(-6.0, -6.0, 0.0), Vec3::new(6.0, 6.0, 6.0)).unwrap();
        let half = boolean(&ball, &upper, BoolOp::Intersect).unwrap().unwrap();
        let rim = crate::tangent_chain(&half, &[Vec3::new(0.0, 5.0, 0.0)]).unwrap();
        let rounded = fillet(&half, &rim, 1.0).unwrap();
        let names = &rounded.history().unwrap().faces;
        let rounds: Vec<usize> = names
            .iter()
            .enumerate()
            .filter(|(_, f)| f.origins.iter().any(|o| matches!(o, crate::history::FaceOrigin::Edge { .. })))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(rounds.len(), 2);
        let input = crate::Body::from_record(rounded.record().clone()).unwrap();
        same(&input, &[rounds[1], rounds[0], rounds[1]]);
    }

    /// A round along a bottom edge meets, in a mitre, the round on a chamfer's edge beside it.
    /// Deleting the bottom round leaves the chamfer's round stretching down to the bottom, which
    /// cuts it at a slant in an ellipse: the bottom face reaches round to that ellipse and every
    /// face still meshes (the fillet removal it fell to before left a stub edge the mesher
    /// could not close, so the bottom face went missing).
    #[test]
    fn deleting_a_round_mitred_to_a_chamfers_round_stretches_that_round_to_the_floor() {
        use solidcraft_geom::Vec3Geom;

        let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
        let chamfered = chamfer(&block, &[Vec3::new(0.0, 10.0, 0.0)], 5.0).unwrap();
        let input = fillet(&chamfered, &[Vec3::new(17.5, 0.0, 0.0), Vec3::new(2.5, 0.0, 2.5)], 1.5).unwrap();
        let round = input.nearest_face(Vec3::new(17.5, 0.44, 0.44)).unwrap().1;
        assert!(!input.contains(Vec3::new(8.0, 0.05, 0.05)), "the round is there before");

        let healed = delete_faces(&input, &[round]).unwrap();
        assert_eq!(healed.face_count(), input.face_count() - 1);
        assert_eq!(healed.unmeshed_display_faces(), 0);
        let m = healed.mesh(&crate::display_tolerance(healed.size())).unwrap();
        for f in 0..healed.face_count() {
            let meshed: f64 = m
                .triangles
                .iter()
                .zip(&m.tri_face)
                .filter(|(_, x)| **x as usize == f)
                .map(|(t, _)| {
                    let [a, b, c] = m.tri(t).unwrap();
                    (b - a).cross(c - a).len() * 0.5
                })
                .sum();
            let exact = healed.face_area(f).unwrap().unwrap();
            assert!((meshed - exact).abs() <= 0.05 * exact.max(1.0), "face {f}: meshed {meshed} of {exact}");
        }
        assert!(healed.volume_at(1e-8).unwrap() > input.volume_at(1e-8).unwrap());
        // The sharp corner fills along the bottom, up to where the chamfer's round, stretched down,
        // meets the floor (x = 5 + 1.5 √2); past it the round still bounds the block.
        assert!(healed.contains(Vec3::new(8.0, 0.05, 0.05)));
        assert!(healed.contains(Vec3::new(20.0, 0.05, 0.05)));
        assert!(!healed.contains(Vec3::new(6.0, 0.05, 0.05)));
    }

    /// A block's bottom edge chamfered and the chamfer's top edge rounded (r10 about x 10,
    /// z 10 + 10 tan 22.5°), then the front face's edges along the side, that round and the
    /// chamfer rounded in one tangent chain (r1.5). Deleting the middle round of the chain, a
    /// torus that fillet removal cannot take: the side's round and the chamfer's round, stretched
    /// along their length, meet each other in a mitre on the front face before either reaches the
    /// big round, and the big round grows to the front between them.
    #[test]
    fn deleting_the_middle_round_of_a_tangent_chain_stretches_the_rounds_either_side() {
        let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 20.0)).unwrap();
        let chamfered = chamfer(&block, &[Vec3::new(0.0, 10.0, 0.0)], 10.0).unwrap();
        let rounded = fillet(&chamfered, &[Vec3::new(0.0, 10.0, 10.0)], 10.0).unwrap();
        let mut chain = crate::tangent_chain(&rounded, &[Vec3::new(0.0, 0.0, 17.0)]).unwrap();
        // The front's bottom edge too, its round mitred to the chamfer's.
        chain.push(Vec3::new(20.0, 0.0, 0.0));
        let input = fillet(&rounded, &chain, 1.5).unwrap();
        let torus = input.nearest_face(Vec3::new(1.168, 0.44, 10.48)).unwrap().1;
        let added = Vec3::new(1.223, 0.2, 10.5);
        assert!(!input.contains(added), "the torus is there before");

        let healed = delete_faces(&input, &[torus]).unwrap();
        // The big round's grown part is the big round: one face fewer, and no slit left of the
        // torus's old boundary in either stretched round.
        assert_eq!(healed.face_count() + 1, input.face_count());
        assert!(!super::has_slit(&crate::native::brep_record(&healed).unwrap()));
        assert_eq!(healed.unmeshed_display_faces(), 0);
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert!(healed.volume_at(1e-8).unwrap() > input.volume_at(1e-8).unwrap());
        // Within the big round's surface, outside where the torus cut: material now.
        assert!(healed.contains(added));
        // Within the big round's surface but in the side's round, stretched down: still air (a
        // sharp corner there would have filled it).
        assert!(!healed.contains(Vec3::new(0.5, 0.1, 12.0)));
        // Then the bottom round: a sound body (a slit left in the chamfer's round, read as a
        // boundary, opened it), the chamfer's round stretched down to the floor.
        let bottom_round = healed.nearest_face(Vec3::new(20.0, 0.44, 0.44)).unwrap().1;
        let again = delete_faces(&healed, &[bottom_round]).unwrap();
        assert!(crate::validation::failing_check(&again).unwrap().passed());
        assert_eq!(again.unmeshed_display_faces(), 0);
        assert!(again.volume_at(1e-8).unwrap() > healed.volume_at(1e-8).unwrap());
        // Then the side's round, all the way up: the chamfer's round, extended round its own
        // cylinder past its face, met the big round a second time and the heal was refused.
        let side_round = again.nearest_face(Vec3::new(0.44, 0.44, 18.0)).unwrap().1;
        let last = delete_faces(&again, &[side_round]).unwrap();
        assert!(crate::validation::failing_check(&last).unwrap().passed());
        assert_eq!(last.unmeshed_display_faces(), 0);
        assert!(last.contains(Vec3::new(0.05, 0.05, 18.0)), "the side's corner is sharp");
    }

    /// The ways to close a gap, tried beside each other, give the body that trying them in turn
    /// gives (as they are where the kernel counts its work): for a tangent chain's middle round,
    /// which the tries do close, and for a straight round and a flat side of the same block.
    #[test]
    fn heals_tried_beside_each_other_give_the_body_of_trying_them_in_turn() {
        let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 20.0)).unwrap();
        let chamfered = chamfer(&block, &[Vec3::new(0.0, 10.0, 0.0)], 10.0).unwrap();
        let rounded = fillet(&chamfered, &[Vec3::new(0.0, 10.0, 10.0)], 10.0).unwrap();
        let mut chain = crate::tangent_chain(&rounded, &[Vec3::new(0.0, 0.0, 17.0)]).unwrap();
        chain.push(Vec3::new(20.0, 0.0, 0.0));
        let input = fillet(&rounded, &chain, 1.5).unwrap();
        let rec = crate::native::brep_record(&input).unwrap();
        for at in [Vec3::new(1.168, 0.44, 10.48), Vec3::new(20.0, 0.44, 0.44), Vec3::new(30.0, 10.0, 10.0)] {
            let face = std::collections::BTreeSet::from([input.nearest_face(at).unwrap().1]);
            let heal = || super::heal_extending_curved(&input, &rec, &face).unwrap().map(|b| format!("{:?}", b.record()));
            let (in_turn, spent) = solidcraft_smlib::stop::within_polls(u64::MAX, heal);
            assert!(!spent);
            assert!(in_turn.is_some() || at.x > 2.0, "the middle round heals");
            assert_eq!(heal(), in_turn, "at {at:?}");
        }
    }

    /// The extension heal of the tangent chain's middle round leaves a slit in a stretched round.
    /// Where merging the faces does not take it out (the merge fails, or leaves it), the slit
    /// body is no result, so the blend's refusal stands; a stop during the merge is passed on.
    #[test]
    fn a_slit_the_merge_cannot_close_is_no_result() {
        let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 20.0)).unwrap();
        let chamfered = chamfer(&block, &[Vec3::new(0.0, 10.0, 0.0)], 10.0).unwrap();
        let rounded = fillet(&chamfered, &[Vec3::new(0.0, 10.0, 10.0)], 10.0).unwrap();
        let mut chain = crate::tangent_chain(&rounded, &[Vec3::new(0.0, 0.0, 17.0)]).unwrap();
        chain.push(Vec3::new(20.0, 0.0, 0.0));
        let input = fillet(&rounded, &chain, 1.5).unwrap();
        let torus = input.nearest_face(Vec3::new(1.168, 0.44, 10.48)).unwrap().1;
        let rec = crate::native::brep_record(&input).unwrap();
        let slit = super::heal_extending_curved(&input, &rec, &std::collections::BTreeSet::from([torus])).unwrap().unwrap();
        assert!(super::has_slit(&crate::native::brep_record(&slit).unwrap()), "the heal leaves a slit");

        let failed = || Err(crate::KernelError::Failed("merge".into()));
        assert!(super::slit_merged(&input, &slit, failed()).unwrap().is_none());
        assert!(super::slit_merged(&input, &slit, Ok(slit.clone())).unwrap().is_none());
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        assert!(stop.within(|| super::slit_merged(&input, &slit, failed())).is_err());
        // The merge itself closes it.
        let merged = super::without_slits(&input, slit).unwrap().unwrap();
        assert!(!super::has_slit(&crate::native::brep_record(&merged).unwrap()));
    }

    /// The same chain, deleting the chamfer's round instead: at its top it runs smoothly on
    /// into the torus, whose extension only touches the front face and the chamfer (it curves
    /// away into the part), so no extension closes the gap there. The torus is capped across
    /// its end in the plane of that section; the front face and the chamfer meet in a sharp
    /// edge up to the cap, and the bottom round stretches up to meet them at the other end.
    #[test]
    fn deleting_a_round_that_runs_on_into_the_next_round_caps_that_round_across_its_end() {
        let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 20.0)).unwrap();
        let chamfered = chamfer(&block, &[Vec3::new(0.0, 10.0, 0.0)], 10.0).unwrap();
        let rounded = fillet(&chamfered, &[Vec3::new(0.0, 10.0, 10.0)], 10.0).unwrap();
        let mut chain = crate::tangent_chain(&rounded, &[Vec3::new(0.0, 0.0, 17.0)]).unwrap();
        chain.push(Vec3::new(20.0, 0.0, 0.0));
        let input = fillet(&rounded, &chain, 1.5).unwrap();
        // The middle of the chamfer's round, 1.5 (√2 - 1) in from its edge at (6.46, 0, 3.54).
        let round = input.nearest_face(Vec3::new(6.77, 0.44, 3.85)).unwrap().1;
        let corner = Vec3::new(6.495, 0.05, 3.575);
        let torus_air = Vec3::new(1.223, 0.2, 10.5);
        assert!(!input.contains(corner), "the round is there before");
        assert!(!input.contains(torus_air), "the torus is there before");

        let healed = delete_faces(&input, &[round]).unwrap();
        // The round goes and the cap comes in.
        assert_eq!(healed.face_count(), input.face_count());
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert_eq!(healed.unmeshed_display_faces(), 0);
        assert!(healed.volume_at(1e-8).unwrap() > input.volume_at(1e-8).unwrap());
        // The chamfer's edge is sharp; the torus, capped, still rounds the corner above it.
        assert!(healed.contains(corner));
        assert!(!healed.contains(torus_air));

        // The upright round goes too, the torus capped at its top as well; then the torus,
        // whose new corners are the far ends of its caps' edges: the caps go with it.
        let upright = healed.nearest_face(Vec3::new(0.44, 0.44, 17.0)).unwrap().1;
        let capped = delete_faces(&healed, &[upright]).unwrap();
        assert!(crate::validation::failing_check(&capped).unwrap().passed());
        assert!(!capped.contains(torus_air));
        let torus = capped.nearest_face(torus_air).unwrap().1;
        let sharp = delete_faces(&capped, &[torus]).unwrap();
        assert!(crate::validation::failing_check(&sharp).unwrap().passed(), "{:?}", crate::validation::failing_check(&sharp));
        assert!(sharp.face_count() < capped.face_count());
        assert!(sharp.volume_at(1e-8).unwrap() > capped.volume_at(1e-8).unwrap());
        assert!(sharp.contains(torus_air));
    }

    /// An upright round whose foot a later round runs round (from the side across the bottom
    /// round and up over the upright's end) ends in that round's free-form corner patch, which
    /// no extension of the neighbours closes. The later round comes off, then the upright, and
    /// the later round goes back on along the side's bottom edges: its corner is made anew
    /// against the sharp upright edge, as if the upright round had never been there.
    #[test]
    fn deleting_a_round_that_ends_in_a_later_rounds_corner_patch_rebuilds_that_corner() {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 30.0)).unwrap();
        let bottom = fillet(&block, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let upright = fillet(&bottom, &[Vec3::new(0.0, 0.0, 15.0)], 3.0).unwrap();
        let chain = crate::tangent_chain(&upright, &[Vec3::new(0.0, 4.0, 0.101)]).unwrap();
        let input = fillet(&upright, &chain, 1.0).unwrap();
        let round = input.nearest_face(Vec3::new(0.879, 0.879, 15.0)).unwrap().1;
        // The later round along the side's bottom edge, whose name the healed face keeps.
        let side_round = Vec3::new(0.293, 12.5, 0.293);
        let side_face = input.nearest_face(side_round).unwrap().1;
        let corner = Vec3::new(0.05, 0.05, 18.0);
        assert!(!input.contains(corner), "the round is there before");

        let healed = delete_faces(&input, &[round]).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert_eq!(healed.unmeshed_display_faces(), 0);
        assert!(healed.volume_at(1e-8).unwrap() > input.volume_at(1e-8).unwrap());
        assert!(healed.contains(corner), "the upright edge is sharp");
        // Just above the bottom round the corner is sharp too; just below, the later round
        // rounds the side's bottom edge right up to it.
        assert!(healed.contains(Vec3::new(0.05, 0.05, 5.05)));
        assert!(!healed.contains(Vec3::new(0.1, 0.1, 4.98)));
        // As if the upright had never been rounded: the same as the later round put on the
        // side's two bottom edges of the block with only the bottom round.
        let never = fillet(&bottom, &[Vec3::new(0.0, 4.0, 0.101), Vec3::new(0.0, 12.5, 0.0)], 1.0).unwrap();
        assert_eq!(healed.face_count(), never.face_count());
        let (got, want) = (healed.volume_at(1e-8).unwrap(), never.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        // The later round's face along the side keeps its name.
        let history = healed.history().unwrap();
        let kept = healed.nearest_face(side_round).unwrap().1;
        assert_eq!(history.faces[kept].origins, vec![crate::history::FaceOrigin::Face { operand: 0, face: side_face }]);
    }

    /// The same in a pocket's corner, where every round is concave (it fills the corner, so the
    /// round's corner patch runs out to a point where the upright and bottom rounds touch). The
    /// later round comes off by its neighbours' extensions; the upright comes off its bottom
    /// round, whose arc on the wall runs on round its own circle to the sharp corner; and the
    /// later round goes back on.
    #[test]
    fn deleting_a_pocket_corners_round_that_ends_in_a_later_rounds_corner_patch_rebuilds_that_corner() {
        let outer = box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(50.0, 30.0, 30.0)).unwrap();
        let hole = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 40.0)).unwrap();
        let pocket = boolean(&outer, &hole, BoolOp::Cut).unwrap().unwrap();
        let bottom = fillet(&pocket, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let upright = fillet(&bottom, &[Vec3::new(0.0, 0.0, 15.0)], 3.0).unwrap();
        let chain = crate::tangent_chain(&upright, &[Vec3::new(0.0, 12.0, 0.0)]).unwrap();
        let input = fillet(&upright, &chain, 1.0).unwrap();
        let round = input.nearest_face(Vec3::new(0.879, 0.879, 15.0)).unwrap().1;
        let side_round = Vec3::new(0.293, 12.5, 0.293);
        let side_face = input.nearest_face(side_round).unwrap().1;
        let corner = Vec3::new(0.05, 0.05, 18.0);
        assert!(input.contains(corner), "the round fills the corner before");

        let healed = delete_faces(&input, &[round]).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert_eq!(healed.unmeshed_display_faces(), 0);
        assert!(healed.volume_at(1e-8).unwrap() < input.volume_at(1e-8).unwrap());
        assert!(!healed.contains(corner), "the upright corner is sharp");
        // As if the upright had never been rounded: the later round on the wall's two bottom
        // edges of the pocket with only the bottom round.
        let never = fillet(&bottom, &[Vec3::new(0.0, 4.0, 0.101), Vec3::new(0.0, 12.5, 0.0)], 1.0).unwrap();
        assert_eq!(healed.face_count(), never.face_count());
        let (got, want) = (healed.volume_at(1e-8).unwrap(), never.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        let history = healed.history().unwrap();
        let kept = healed.nearest_face(side_round).unwrap().1;
        assert_eq!(history.faces[kept].origins, vec![crate::history::FaceOrigin::Face { operand: 0, face: side_face }]);
    }

    /// A pocket's upright round (r3) whose foot ends on the bottom round (r5) along the wall it
    /// is tangent to: the bottom round's arc on the other wall stops short of the sharp corner
    /// and runs on round its own circle to it.
    #[test]
    fn deleting_a_pocket_corners_upright_round_runs_the_bottom_rounds_arc_on_to_the_corner() {
        let outer = box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(50.0, 30.0, 30.0)).unwrap();
        let hole = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 40.0)).unwrap();
        let pocket = boolean(&outer, &hole, BoolOp::Cut).unwrap().unwrap();
        let bottom = fillet(&pocket, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let input = fillet(&bottom, &[Vec3::new(0.0, 0.0, 15.0)], 3.0).unwrap();
        let round = input.nearest_face(Vec3::new(0.879, 0.879, 15.0)).unwrap().1;
        let healed = delete_faces(&input, &[round]).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert_eq!(healed.face_count(), bottom.face_count());
        let (got, want) = (healed.volume_at(1e-8).unwrap(), bottom.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        assert!(!healed.contains(Vec3::new(0.05, 0.05, 18.0)));
    }

    /// A short slot (2.5 between its end centres, r2) countersunk 2 deep, saved and read back as a
    /// design is: its end cones (r4 at the top) stretching round towards each other meet before
    /// they reach the wall, on the plane halfway between them. The top and the wall never meet.
    #[test]
    fn deleting_a_short_countersunk_slots_strip_lets_its_end_cones_meet() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 5.0)).unwrap();
        let mid = box_solid(Vec3::new(28.75, 18.0, -1.0), Vec3::new(31.25, 22.0, 6.0)).unwrap();
        let ends: Vec<crate::Body> = [28.75, 31.25].iter().map(|x| cylinder(Vec3::new(*x, 20.0, -1.0), Vec3::Z, 2.0, 7.0).unwrap()).collect();
        let tool = ends.iter().fold(mid, |t, e| boolean(&t, e, BoolOp::Union).unwrap().unwrap());
        let slotted = boolean(&plate, &tool, BoolOp::Cut).unwrap().unwrap();
        let rim = crate::tangent_chain(&slotted, &[Vec3::new(30.0, 22.0, 5.0)]).unwrap();
        let sunk = chamfer(&slotted, &rim, 2.0).unwrap();
        let input = crate::native::decode_native_body(&crate::native::encode_native_body(&sunk).unwrap()).unwrap();
        let strip = picked_faces(&input, &[Vec3::new(30.0, 23.0, 4.0)]);
        let healed = delete_faces(&input, &strip).unwrap();
        assert_eq!(healed.face_count() + 1, input.face_count());
        assert_eq!(healed.unmeshed_faces(), 0);
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        assert!(healed.volume_at(1e-8).unwrap() > input.volume_at(1e-8).unwrap());
        // The strip's wedge fills, outside both cones; the countersink stays open within them.
        assert!(healed.contains(Vec3::new(30.0, 23.9, 4.95)));
        assert!(!healed.contains(Vec3::new(30.0, 23.5, 4.9)));
    }

    /// A plate with a slot through it, its rim countersunk 2 mm: the slot's two straight walls
    /// (y 16 and 24) and round ends (radius 4 about x 25 and 35), and the countersink's flat
    /// strips and end cones (45°) to the top at z 5.
    fn countersunk_slot() -> crate::Body {
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 5.0)).unwrap();
        let mid = box_solid(Vec3::new(25.0, 16.0, -1.0), Vec3::new(35.0, 24.0, 6.0)).unwrap();
        let ends: Vec<crate::Body> = [25.0, 35.0].iter().map(|x| cylinder(Vec3::new(*x, 20.0, -1.0), Vec3::Z, 4.0, 7.0).unwrap()).collect();
        let tool = ends.iter().fold(mid, |t, e| boolean(&t, e, BoolOp::Union).unwrap().unwrap());
        let slotted = boolean(&plate, &tool, BoolOp::Cut).unwrap().unwrap();
        let rim = crate::tangent_chain(&slotted, &[Vec3::new(30.0, 24.0, 5.0)]).unwrap();
        chamfer(&slotted, &rim, 2.0).unwrap()
    }

    /// Deleting one flat strip of a countersunk slot: its neighbours are the slot's end cones as
    /// well as planes. The wall rises to the top, and each cone stretches round past its old end
    /// until it meets the wall, in a hyperbola, and the top, in its circle.
    #[test]
    fn deleting_a_countersunk_slots_flat_strip_stretches_its_end_cones() {
        let input = countersunk_slot();
        let strip = picked_faces(&input, &[Vec3::new(30.0, 25.0, 4.0)]);
        let healed = delete_faces(&input, &strip).unwrap();
        assert_eq!(healed.face_count() + 1, input.face_count());
        assert_eq!(healed.unmeshed_faces(), 0);
        assert!(crate::validation::failing_check(&healed).unwrap().passed());
        // The wedge gained: under the top, between the wall's plane (y 24) and the strip's, outside
        // both cones. At cone radius R (height R - 1) its section is
        // 10 (R - 4) - (π R² / 2 - 4 √(R² - 16) - R² asin(4 / R)), integrated over R from 4 to 6.
        let section = |r: f64| {
            10.0 * (r - 4.0) - (r * r * std::f64::consts::FRAC_PI_2 - 4.0 * (r * r - 16.0).max(0.0).sqrt() - r * r * cad_geom::det::asin(4.0 / r))
        };
        let n = 20000;
        let h = 2.0 / f64::from(n);
        let weight = |i: u32| {
            if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            }
        };
        let simpson: f64 = (0..=n).map(|i| section(4.0 + h * f64::from(i)) * weight(i)).sum();
        let gained = simpson * h / 3.0;
        let grew = healed.volume_at(1e-8).unwrap() - input.volume_at(1e-8).unwrap();
        assert!((grew - gained).abs() < 1e-5, "{grew} vs {gained}");
        // Where the strip was is material now, and the cone's hollow beyond its old end stays.
        assert!(healed.contains(Vec3::new(30.0, 25.5, 4.9)));
        assert!(!healed.contains(Vec3::new(26.0, 24.5, 4.9)));
    }

    /// #26563: a round or bevel between two sheets, open at its ends (no face beyond them).
    /// Deleting it runs the two sheets back to their seam: two planar faces of 20 x 10 mm meeting
    /// in a sharp edge, whether both ends are open or one end keeps its 10 x 10 mm face.
    #[test]
    fn deleting_a_round_open_at_both_or_one_end_of_a_sheet_meets_in_a_sharp_edge() {
        let block = box_solid(Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        for bevel in [true, false] {
            for both_ends in [true, false] {
                let cut = if bevel { chamfer(&block, &[Vec3::ZERO], 2.0) } else { fillet(&block, &[Vec3::ZERO], 2.0) }.unwrap();
                let mut away = faces_where(&cut, |p| (p.y - 10.0).abs() < 1e-9);
                away.extend(faces_where(&cut, |p| (p.z - 10.0).abs() < 1e-9));
                away.extend(faces_where(&cut, |p| (p.x - 10.0).abs() < 1e-9));
                if both_ends {
                    away.extend(faces_where(&cut, |p| (p.x + 10.0).abs() < 1e-9));
                }
                assert_eq!(away.len(), if both_ends { 4 } else { 3 }, "{away:?}");
                let sheet = crate::remove_faces(&cut, &away).unwrap();
                let round = faces_where(&sheet, |p| p.y < 2.0 + 1e-6 && p.z < 2.0 + 1e-6);
                assert_eq!(round.len(), 1, "{round:?}");
                let healed = delete_faces(&sheet, &round).unwrap();
                assert_eq!(healed.face_count(), if both_ends { 2 } else { 3 });
                assert_eq!(faces_where(&healed, |p| p.z.abs() < 1e-9).len(), 1);
                assert_eq!(faces_where(&healed, |p| p.y.abs() < 1e-9).len(), 1);
                let area = healed.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().area;
                let want = if both_ends { 400.0 } else { 500.0 };
                assert!((area - want).abs() < 1e-6, "bevel {bevel}, both ends {both_ends}: {area} mm², want {want}");
            }
        }
    }

    /// A tetra on a 60 x 40 x 10 plate: base (20, 10), (40, 10), (30, 30) on the plate's top and
    /// apex (30, 17, 20), with the points on its three sloped faces.
    fn tetra_on_a_plate() -> (crate::Body, [Vec3; 3]) {
        use solidcraft_geom::Vec3Geom;

        let (a, b, c, apex) = (Vec3::new(20.0, 10.0, 10.0), Vec3::new(40.0, 10.0, 10.0), Vec3::new(30.0, 30.0, 10.0), Vec3::new(30.0, 17.0, 20.0));
        let middle = (a + b + c + apex) / 4.0;
        let side = |p: Vec3, q: Vec3| {
            let n = (q - p).cross(apex - p);
            let n = if n.dot(middle - p) > 0.0 { -n } else { n };
            half(n, n.dot(p))
        };
        let tetra = convex_polyhedron(&[half(-Vec3::Z, -9.0), side(a, b), side(b, c), side(c, a)]).unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        (boolean(&plate, &tetra, BoolOp::Union).unwrap().unwrap(), [(a + b + apex) / 3.0, (b + c + apex) / 3.0, (c + a + apex) / 3.0])
    }

    /// A lump the corner solve shrinks to nothing goes with the pick: any one face of a tetra on
    /// a plate, or a ramp wedge's slope, gives the plate back. The plain pick stays refused.
    #[test]
    fn one_face_of_a_tetra_or_a_ramp_takes_the_faces_the_heal_empties() {
        use super::{Growth, delete_faces_grown};

        let (tetra, sides) = tetra_on_a_plate();
        for p in sides {
            let face = tetra.nearest_face(p).unwrap().1;
            assert!(delete_faces(&tetra, &[face]).is_err(), "{p:?}");
            let grown = delete_faces_grown(&tetra, &[face]).unwrap_or_else(|e| panic!("{p:?}: {e}"));
            assert_eq!((grown.added.len(), grown.growth), (2, Some(Growth::Emptied)), "{p:?}");
            assert!((grown.body.volume_at(1e-8).unwrap() - 24000.0).abs() < 1e-6, "{p:?}");
            assert_eq!(grown.body.face_count(), 6);
            sound(&grown.body);
        }

        let ramp = convex_polyhedron(&[
            half(-Vec3::Z, -9.0),
            half(Vec3::X, 40.0),
            half(-Vec3::Y, -10.0),
            half(Vec3::Y, 30.0),
            half(Vec3::new(-1.0, 0.0, 2.0), 0.0),
        ])
        .unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let ramped = boolean(&plate, &ramp, BoolOp::Union).unwrap().unwrap();
        let slope = ramped.nearest_face(Vec3::new(30.0, 20.0, 15.0)).unwrap().1;
        assert!(delete_faces(&ramped, &[slope]).is_err());
        let grown = delete_faces_grown(&ramped, &[slope]).unwrap();
        assert_eq!((grown.added.len(), grown.growth), (3, Some(Growth::Emptied)));
        assert!((grown.body.volume_at(1e-8).unwrap() - 24000.0).abs() < 1e-6);
        assert_eq!(grown.body.face_count(), 6);
        sound(&grown.body);
    }

    /// One wall of a notch is both: the other wall shrinks to its own mouth edge and goes along,
    /// for the V notch through a block's front and a flat arrow notched in its back edge.
    #[test]
    fn one_wall_of_a_notch_takes_the_other_wall_along() {
        use super::{Growth, delete_faces_grown};

        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let wedge = convex_polyhedron(&[
            half(-Vec3::Z, 1.0),
            half(Vec3::Z, 11.0),
            half(-Vec3::Y, 1.0),
            half(Vec3::new(-1.0, 1.0, 0.0), -15.0),
            half(Vec3::new(1.0, 1.0, 0.0), 25.0),
        ])
        .unwrap();
        let notched = boolean(&block, &wedge, BoolOp::Cut).unwrap().unwrap();
        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let arrow = convex_polyhedron(&[
            half(-Vec3::Z, 1.0),
            half(Vec3::Z, 11.0),
            half(Vec3::Y, 41.0),
            half(Vec3::new(-1.0, -1.0, 0.0), -65.0),
            half(Vec3::new(1.0, -1.0, 0.0), -5.0),
        ])
        .unwrap();
        let arrowed = boolean(&plate, &arrow, BoolOp::Cut).unwrap().unwrap();
        for (body, wall, whole) in [(&notched, Vec3::new(17.5, 2.5, 5.0), 8000.0), (&arrowed, Vec3::new(27.5, 37.5, 5.0), 24000.0)] {
            let face = body.nearest_face(wall).unwrap().1;
            assert!(delete_faces(body, &[face]).is_err(), "{wall:?}");
            let grown = delete_faces_grown(body, &[face]).unwrap_or_else(|e| panic!("{wall:?}: {e}"));
            assert_eq!((grown.added.len(), grown.growth), (1, Some(Growth::Emptied)), "{wall:?}");
            let v = grown.body.volume_at(1e-8).unwrap();
            assert!((v - whole).abs() < 1e-6 * whole, "{wall:?}: {v}");
            assert_eq!(grown.body.face_count(), 6, "{wall:?}");
            sound(&grown.body);
        }
    }

    /// A face the solve never emptied is not taken along: a ring of two round loops (fewer than
    /// three corners before any move) stays when the wall beside it is picked, a counterbore's
    /// floor or a stepped pin's shoulder.
    #[test]
    fn a_round_loop_face_is_never_taken_as_emptied() {
        use super::{Growth, delete_faces_grown};

        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let bore = cylinder(Vec3::new(30.0, 20.0, 7.0), Vec3::Z, 6.0, 4.0).unwrap();
        let through = cylinder(Vec3::new(30.0, 20.0, -1.0), Vec3::Z, 3.0, 12.0).unwrap();
        let cut = boolean(&plate, &bore, BoolOp::Cut).unwrap().unwrap();
        let counterbored = boolean(&cut, &through, BoolOp::Cut).unwrap().unwrap();
        let stepped = boolean(&plate, &cylinder(Vec3::new(30.0, 20.0, 10.0), Vec3::Z, 5.0, 5.0).unwrap(), BoolOp::Union).unwrap().unwrap();
        let stepped = boolean(&stepped, &cylinder(Vec3::new(30.0, 20.0, 15.0), Vec3::Z, 3.0, 5.0).unwrap(), BoolOp::Union).unwrap().unwrap();
        for (body, at, ring) in [
            (&counterbored, Vec3::new(36.0, 20.0, 8.5), Vec3::new(34.5, 20.0, 7.0)),
            (&stepped, Vec3::new(35.0, 20.0, 12.5), Vec3::new(34.0, 20.0, 15.0)),
        ] {
            let wall = body.nearest_face(at).unwrap().1;
            let ring = body.nearest_face(ring).unwrap().1;
            let (rec, size) = (crate::brep_record(body).unwrap(), body.size().max(1e-9));
            let gap = super::Gap::new(&rec, &std::collections::BTreeSet::from([wall]), size, body).unwrap();
            assert!(!gap.emptied(size).contains(&ring), "{at:?}");
            match (delete_faces(body, &[wall]), delete_faces_grown(body, &[wall])) {
                (Ok(_), Ok(grown)) => assert!(grown.added.is_empty(), "{at:?}"),
                (Err(plain), Ok(grown)) => assert_ne!(grown.growth, Some(Growth::Emptied), "{at:?} {plain}: {:?}", grown.added),
                (Err(plain), Err(e)) => assert_eq!(e.to_string(), plain.to_string(), "{at:?}"),
                (Ok(_), Err(e)) => panic!("{at:?}: {e}"),
            }
        }
    }

    /// What is left of a boss or pocket that no longer closes round goes whole: a box boss short
    /// of a side or its top, a ramp short of a side, a truncated pyramid short of a side, a pin
    /// short of its top, a pocket short of a wall or its floor. Each gives the plate back; the
    /// plain pick stays refused.
    #[test]
    fn a_boss_or_pocket_that_cannot_stand_goes_whole() {
        use super::{Growth, delete_faces_grown};

        let plate = || box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let join = |b: &crate::Body| boolean(&plate(), b, BoolOp::Union).unwrap().unwrap();
        let boss = join(&box_solid(Vec3::new(20.0, 10.0, 10.0), Vec3::new(40.0, 30.0, 20.0)).unwrap());
        let ramp = join(
            &convex_polyhedron(&[
                half(-Vec3::Z, -9.0),
                half(Vec3::X, 40.0),
                half(-Vec3::Y, -10.0),
                half(Vec3::Y, 30.0),
                half(Vec3::new(-1.0, 0.0, 2.0), 0.0),
            ])
            .unwrap(),
        );
        let frustum = join(
            &convex_polyhedron(&[
                half(-Vec3::Z, -9.0),
                half(Vec3::Z, 15.0),
                half(Vec3::new(-1.0, 0.0, 1.0), -10.0),
                half(Vec3::new(1.0, 0.0, 1.0), 50.0),
                half(Vec3::new(0.0, -1.0, 1.0), 0.0),
                half(Vec3::new(0.0, 1.0, 1.0), 40.0),
            ])
            .unwrap(),
        );
        let pin = join(&cylinder(Vec3::new(30.0, 20.0, 10.0), Vec3::Z, 5.0, 10.0).unwrap());
        let pocket = boolean(&plate(), &box_solid(Vec3::new(20.0, 10.0, 5.0), Vec3::new(40.0, 30.0, 11.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
        let cases = [
            ("box boss side", &boss, Vec3::new(20.0, 20.0, 15.0), 4),
            ("box boss top", &boss, Vec3::new(30.0, 20.0, 20.0), 4),
            ("ramp side", &ramp, Vec3::new(35.0, 10.0, 12.0), 3),
            ("truncated pyramid side", &frustum, Vec3::new(22.5, 20.0, 12.5), 4),
            ("pin top", &pin, Vec3::new(30.0, 20.0, 20.0), 1),
            ("pocket wall", &pocket, Vec3::new(20.0, 20.0, 7.0), 4),
            ("pocket floor", &pocket, Vec3::new(30.0, 20.0, 5.0), 4),
        ];
        for (name, body, at, added) in cases {
            let face = body.nearest_face(at).unwrap().1;
            assert!(delete_faces(body, &[face]).is_err(), "{name}");
            let grown = delete_faces_grown(body, &[face]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((grown.added.len(), grown.growth), (added, Some(Growth::Lump)), "{name}");
            assert!((grown.body.volume_at(1e-8).unwrap() - 24000.0).abs() < 1e-6, "{name}");
            assert_eq!(grown.body.face_count(), 6, "{name}");
            sound(&grown.body);
        }
    }

    /// The grown pick takes what is left of a boss that stands on a plate thinner than the boss
    /// is tall, as it always did: the result is the plate, whatever share of the body that is.
    /// A pin 40 high on a 60 x 40 x 1 plate with its wall picked, and a box boss on the same plate.
    #[test]
    fn a_boss_on_a_thin_plate_goes_whole_however_little_is_left() {
        use super::delete_faces_grown;

        let plate = || box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 1.0)).unwrap();
        let join = |b: &crate::Body| boolean(&plate(), b, BoolOp::Union).unwrap().unwrap();
        let pin = join(&cylinder(Vec3::new(30.0, 20.0, 1.0), Vec3::Z, 5.0, 40.0).unwrap());
        let boss = join(&box_solid(Vec3::new(20.0, 10.0, 1.0), Vec3::new(40.0, 30.0, 11.0)).unwrap());
        let cases = [
            ("pin wall", &pin, Vec3::new(35.0, 20.0, 20.0), super::Growth::Enclosed),
            ("box boss side", &boss, Vec3::new(20.0, 20.0, 6.0), super::Growth::Lump),
        ];
        for (name, body, at, growth) in cases {
            let face = body.nearest_face(at).unwrap().1;
            assert!(delete_faces(body, &[face]).is_err(), "{name}");
            let grown = delete_faces_grown(body, &[face]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(grown.growth, Some(growth), "{name}");
            assert!((grown.body.volume_at(1e-8).unwrap() - 2400.0).abs() < 1e-6, "{name}");
            assert_eq!(grown.body.face_count(), 6, "{name}");
            sound(&grown.body);
        }
    }

    /// A grown Delete Face keeps the lines the body was split along on purpose, as the plain
    /// pick does (`split_lines_stay_through_delete_offset_and_draft`): the 60 x 40 x 1 plate with
    /// the r5 h40 pin, its four sides split at half height, the pin's wall picked (Enclosed). The
    /// grown result is the plate, 2400 mm³, still carrying the four lines.
    #[test]
    fn a_grown_delete_face_keeps_the_split_lines() {
        use super::delete_faces_grown;

        let plate = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 1.0)).unwrap();
        let pinned = boolean(&plate, &cylinder(Vec3::new(30.0, 20.0, 1.0), Vec3::Z, 5.0, 40.0).unwrap(), BoolOp::Union).unwrap().unwrap();
        let mut sides = Vec::new();
        for on in [|p: Vec3| p.x.abs() < 1e-6, |p: Vec3| (p.x - 60.0).abs() < 1e-6, |p: Vec3| p.y.abs() < 1e-6, |p: Vec3| (p.y - 40.0).abs() < 1e-6] {
            sides.extend(faces_where(&pinned, on));
        }
        let half = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 0.5), ..solidcore_record::Plane::XY };
        let split = crate::split_faces(&pinned, &sides, &crate::SplitTool::Plane(half)).unwrap();
        assert_eq!(split.split_lines().map(|l| l.len()), Some(4), "a line round each side");
        let wall = split.nearest_face(Vec3::new(35.0, 20.0, 20.0)).unwrap().1;
        assert!(delete_faces(&split, &[wall]).is_err());
        let grown = delete_faces_grown(&split, &[wall]).unwrap();
        assert_eq!(grown.growth, Some(super::Growth::Enclosed));
        assert!((grown.body.volume_at(1e-8).unwrap() - 2400.0).abs() < 1e-6);
        assert_eq!(grown.body.split_lines(), split.split_lines(), "the grown result keeps the authored lines");
        sound(&grown.body);
    }

    /// A lump that still closes round, or is not a lump on a base, keeps the plain refusal word
    /// for word: a boss flush with the plate's edge (no footprint loop), and a boss or a low wide
    /// disc over half the body's size. A truncated pyramid's top and a hex boss's side heal plain and grow nothing.
    #[test]
    fn a_lump_past_the_bounds_keeps_the_plain_refusal() {
        use super::delete_faces_grown;

        let plate = || box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
        let join = |b: &crate::Body| boolean(&plate(), b, BoolOp::Union).unwrap().unwrap();
        let flush = join(&box_solid(Vec3::new(0.0, 10.0, 10.0), Vec3::new(20.0, 30.0, 20.0)).unwrap());
        let big = join(&box_solid(Vec3::new(5.0, 5.0, 10.0), Vec3::new(55.0, 35.0, 40.0)).unwrap());
        let disc = join(&cylinder(Vec3::new(30.0, 20.0, 10.0), Vec3::Z, 19.0, 5.0).unwrap());
        for (name, body, at) in [
            ("flush side", &flush, Vec3::new(20.0, 20.0, 15.0)),
            ("flush top", &flush, Vec3::new(10.0, 20.0, 20.0)),
            ("big side", &big, Vec3::new(5.0, 20.0, 25.0)),
            ("wide disc top", &disc, Vec3::new(30.0, 20.0, 15.0)),
        ] {
            let face = body.nearest_face(at).unwrap().1;
            let plain = delete_faces(body, &[face]).unwrap_err().to_string();
            let grown = delete_faces_grown(body, &[face]).unwrap_err().to_string();
            assert_eq!(grown, plain, "{name}");
        }

        let frustum = join(
            &convex_polyhedron(&[
                half(-Vec3::Z, -9.0),
                half(Vec3::Z, 15.0),
                half(Vec3::new(-1.0, 0.0, 1.0), -10.0),
                half(Vec3::new(1.0, 0.0, 1.0), 50.0),
                half(Vec3::new(0.0, -1.0, 1.0), 0.0),
                half(Vec3::new(0.0, 1.0, 1.0), 40.0),
            ])
            .unwrap(),
        );
        let hex: Vec<crate::HalfSpace> = (0..6)
            .map(|k| f64::from(k) * std::f64::consts::FRAC_PI_3)
            .map(|t| half(Vec3::new(t.det_cos(), t.det_sin(), 0.0), 30.0 * t.det_cos() + 20.0 * t.det_sin() + 8.0))
            .chain([half(-Vec3::Z, -9.0), half(Vec3::Z, 20.0)])
            .collect();
        let hex = join(&convex_polyhedron(&hex).unwrap());
        for (name, body, at) in [("frustum top", &frustum, Vec3::new(30.0, 20.0, 15.0)), ("hex side", &hex, Vec3::new(38.0, 20.0, 15.0))] {
            let face = body.nearest_face(at).unwrap().1;
            let plain = delete_faces(body, &[face]).unwrap_or_else(|e| panic!("{name}: {e}"));
            let grown = delete_faces_grown(body, &[face]).unwrap();
            assert!(grown.added.is_empty(), "{name}");
            assert_eq!(grown.body.face_count(), plain.face_count(), "{name}");
        }
    }

    /// A step's round (0.37) run along a pocket floor's edge, up a bottom round (R8) and into
    /// the foot of an upright round (R2), ending there in a three-sided corner patch that
    /// thins out: no extension of the neighbours takes it off, and fillet removal cannot (its
    /// rails change faces, it thins to nothing). Knowing the body before it, Delete Face of the
    /// upright round undoes it exactly, deletes the round and puts the step's round back on
    /// the edges it ran along: as if the upright round had never been there.
    #[test]
    fn deleting_a_round_that_ends_in_a_later_rounds_thinning_corner_patch_undoes_it_by_the_body_before_it() {
        let block = box_solid(Vec3::new(-50.0, -30.0, -10.0), Vec3::new(0.0, 10.0, 30.0)).unwrap();
        let pocket = box_solid(Vec3::new(-36.5, -16.5, 0.0), Vec3::new(-23.5, -2.0, 40.0)).unwrap();
        let slot = box_solid(Vec3::new(-31.5, -18.5, 0.0), Vec3::new(-23.5, -16.4, 40.0)).unwrap();
        let cut = boolean(&boolean(&block, &pocket, BoolOp::Cut).unwrap().unwrap(), &slot, BoolOp::Cut).unwrap().unwrap();
        let r5 = fillet(&cut, &[Vec3::new(-31.5, -17.5, 0.0)], 5.0).unwrap();
        let r8 = fillet(&r5, &[Vec3::new(-36.5, -9.0, 0.0)], 8.0).unwrap();
        let r2 = fillet(&r8, &[Vec3::new(-36.5, -16.5, 15.0)], 2.0).unwrap();
        let step = crate::tangent_chain(&r2, &[Vec3::new(-27.5, -16.5, 0.0)]).unwrap();
        let input = fillet(&r2, &step, 0.37).unwrap();
        let upright = input.nearest_face(Vec3::new(-35.914, -15.914, 15.0)).unwrap().1;

        // Without the body before the step's round, the refusal names it.
        let refused = delete_faces(&input, &[upright]).unwrap_err().to_string();
        assert!(refused.contains("the corner of a round made after it"), "{refused}");

        // The faces the step's round made: none of the body before it.
        let made = input.history().unwrap();
        // (timeline positions: the step's round 7, made on the body after the upright round)
        let before: Vec<Option<(usize, crate::Body)>> = (0..input.face_count())
            .map(|f| (!matches!(made.faces[f].origins.first(), Some(crate::history::FaceOrigin::Face { .. }))).then(|| (7, r2.clone())))
            .collect();
        let healed = crate::knowing_earlier_bodies(before, || delete_faces(&input, &[upright])).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());

        let ends = [Vec3::new(-27.5, -16.5, 0.0), Vec3::new(-31.667, -16.5, 0.6538)];
        let expected = fillet(&r8, &ends, 0.37).unwrap();
        assert_eq!(healed.face_count(), expected.face_count());
        let (got, want) = (healed.volume_at(1e-8).unwrap(), expected.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6, "volume {got} against {want}");
        // the step's round is back, the upright round gone
        assert!(healed.nearest_face(Vec3::new(-35.914, -15.914, 15.0)).unwrap().0 > 0.5);
    }

    /// The same, with a window cut through the wall after the upright round, its side flush
    /// with the round's rail on that wall: the round's face borders the wall twice and the
    /// window's side between, and deleting the round alone does not close. Knowing the body
    /// before the window too, Delete Face undoes the window beside the round as well, deletes
    /// the round, and cuts the same window again.
    #[test]
    fn deleting_a_round_a_later_window_breaks_undoes_and_redoes_the_window() {
        let block = box_solid(Vec3::new(-50.0, -30.0, -10.0), Vec3::new(0.0, 10.0, 30.0)).unwrap();
        let pocket = box_solid(Vec3::new(-36.5, -16.5, 0.0), Vec3::new(-23.5, -2.0, 40.0)).unwrap();
        let slot = box_solid(Vec3::new(-31.5, -18.5, 0.0), Vec3::new(-23.5, -16.4, 40.0)).unwrap();
        let cut = boolean(&boolean(&block, &pocket, BoolOp::Cut).unwrap().unwrap(), &slot, BoolOp::Cut).unwrap().unwrap();
        let r5 = fillet(&cut, &[Vec3::new(-31.5, -17.5, 0.0)], 5.0).unwrap();
        let r8 = fillet(&r5, &[Vec3::new(-36.5, -9.0, 0.0)], 8.0).unwrap();
        let r2 = fillet(&r8, &[Vec3::new(-36.5, -16.5, 15.0)], 2.0).unwrap();
        let window = box_solid(Vec3::new(-45.0, -14.5, 15.0), Vec3::new(-36.5, -8.0, 20.0)).unwrap();
        let windowed = boolean(&r2, &window, BoolOp::Cut).unwrap().unwrap();
        let step = crate::tangent_chain(&windowed, &[Vec3::new(-27.5, -16.5, 0.0)]).unwrap();
        let input = fillet(&windowed, &step, 0.37).unwrap();
        let upright = input.nearest_face(Vec3::new(-35.914, -15.914, 10.0)).unwrap().1;

        // Per face of the input, the timeline position of the feature that made it and the body
        // before it: the upright round's (5) the body after the R8 round, the window's (6) the
        // body before it, the step's round's (7) the windowed body.
        let rounded = input.history().unwrap();
        let cut_by = windowed.history().unwrap();
        let before: Vec<Option<(usize, crate::Body)>> = (0..input.face_count())
            .map(|f| match rounded.faces[f].origins.first() {
                _ if f == upright => Some((5, r8.clone())),
                Some(crate::history::FaceOrigin::Face { operand: 0, face }) => match cut_by.faces[*face].origins.first() {
                    Some(crate::history::FaceOrigin::Face { operand: 1, .. }) => Some((6, r2.clone())),
                    _ => None,
                },
                _ => Some((7, windowed.clone())),
            })
            .collect();
        // Not knowing the body before the window, the round does not come off.
        let round_only: Vec<Option<(usize, crate::Body)>> = before.iter().map(|b| b.clone().filter(|(at, _)| *at != 6)).collect();
        assert!(crate::knowing_earlier_bodies(round_only, || delete_faces(&input, &[upright])).is_err());
        // Taken for a feature made before the upright round (the pocket), the window is never
        // undone: the selection's own feature comes after it.
        let as_older: Vec<Option<(usize, crate::Body)>> = before.iter().map(|b| b.clone().map(|(at, b)| (if at == 6 { 2 } else { at }, b))).collect();
        assert!(crate::knowing_earlier_bodies(as_older, || delete_faces(&input, &[upright])).is_err());
        let healed = crate::knowing_earlier_bodies(before, || delete_faces(&input, &[upright])).unwrap();
        assert!(crate::validation::failing_check(&healed).unwrap().passed());

        let sharp = boolean(&r8, &window, BoolOp::Cut).unwrap().unwrap();
        let ends = [Vec3::new(-27.5, -16.5, 0.0), Vec3::new(-31.667, -16.5, 0.6538)];
        let expected = fillet(&sharp, &ends, 0.37).unwrap();
        let (got, want) = (healed.volume_at(1e-8).unwrap(), expected.volume_at(1e-8).unwrap());
        assert!((got - want).abs() < 1e-6, "volume {got} against {want}");
        assert_eq!(healed.face_count(), expected.face_count());
    }

    /// A block's upright round (R3, convex) with a later notch cut into its corner, reaching into
    /// the volume the round took away, and a later round along the side's bottom edges ending in
    /// the upright's corner patch. The notch's piece of the body before it lies on the upright
    /// round's cylinder: done again once the corner is sharp, it would leave the sharp corner's
    /// material inside the notch. So Delete Face refuses rather than undo and redo the notch.
    #[test]
    fn deleting_a_round_a_later_cut_reaches_into_refuses_rather_than_cut_short() {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 30.0)).unwrap();
        let bottom = fillet(&block, &[Vec3::new(20.0, 0.0, 0.0)], 5.0).unwrap();
        let upright = fillet(&bottom, &[Vec3::new(0.0, 0.0, 15.0)], 3.0).unwrap();
        let notch = box_solid(Vec3::new(-1.0, -1.0, 15.0), Vec3::new(2.0, 2.0, 20.0)).unwrap();
        let notched = boolean(&upright, &notch, BoolOp::Cut).unwrap().unwrap();
        let chain = crate::tangent_chain(&notched, &[Vec3::new(0.0, 4.0, 0.101)]).unwrap();
        let input = fillet(&notched, &chain, 1.0).unwrap();
        let round = input.nearest_face(Vec3::new(0.879, 0.879, 10.0)).unwrap().1;
        // timeline positions: the upright round 2, the notch 3, the later round 4
        let rounded = input.history().unwrap();
        let cut_by = notched.history().unwrap();
        let before: Vec<Option<(usize, crate::Body)>> = (0..input.face_count())
            .map(|f| match rounded.faces[f].origins.first() {
                _ if f == round => Some((2, bottom.clone())),
                Some(crate::history::FaceOrigin::Face { operand: 0, face }) => match cut_by.faces[*face].origins.first() {
                    Some(crate::history::FaceOrigin::Face { operand: 1, .. }) => Some((3, upright.clone())),
                    _ => None,
                },
                _ => Some((4, notched.clone())),
            })
            .collect();
        let refused = crate::knowing_earlier_bodies(before, || delete_faces(&input, &[round])).unwrap_err().to_string();
        assert!(refused.contains("the corner of a round made after it"), "{refused}");
    }

    /// The lines a box's sides were split along (at z = 5) stay through deleting the +X side's
    /// upper piece, healed or left open, and through an offset or draft of it: a second Delete
    /// Face of the +Y side's upper piece, as a pattern's next copy makes it, takes that piece
    /// alone, not the +Y side's lower piece with it. Before, the result had no split lines, so
    /// the two pieces of the +Y side, on one plane, were taken together.
    #[test]
    fn split_lines_stay_through_delete_offset_and_draft() {
        let b = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let mut sides = Vec::new();
        for on in [
            |p: Vec3| (p.x - 20.0).abs() < 1e-6,
            |p: Vec3| (p.x + 20.0).abs() < 1e-6,
            |p: Vec3| (p.y - 20.0).abs() < 1e-6,
            |p: Vec3| (p.y + 20.0).abs() < 1e-6,
        ] {
            sides.extend(faces_where(&b, on));
        }
        let plane = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..solidcore_record::Plane::XY };
        let split = crate::split_faces(&b, &sides, &crate::SplitTool::Plane(plane)).unwrap();
        assert_eq!(split.split_lines().map(|l| l.len()), Some(4), "a line round each side");
        let upper_x = faces_where(&split, |p| (p.x - 20.0).abs() < 1e-6 && p.z > 5.0 - 1e-6);
        let at = [Vec3::new(20.0, 0.0, 7.5)];
        let neutral = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..solidcore_record::Plane::XY };
        let results = [
            ("left open", crate::remove_faces(&split, &upper_x).unwrap()),
            ("healed", delete_faces(&split, &upper_x).unwrap()),
            ("offset", crate::offset_faces(&split, &at, 1.0).unwrap()),
            ("drafted", crate::draft(&split, &at, &neutral, Vec3::Z, 0.1).unwrap()),
        ];
        for (what, after) in results {
            assert_eq!(after.split_lines(), split.split_lines(), "{what}");
            if what == "healed" {
                // The heal moves the corner at (20, 20, 5) up to the top, so the +Y side's pieces
                // meet on a slanted edge off the split line; that is the heal's own matter.
                continue;
            }
            let upper_y = faces_where(&after, |p| (p.y - 20.0).abs() < 1e-6 && p.z > 5.0 - 1e-6);
            assert_eq!(upper_y.len(), 1, "{what}: {upper_y:?}");
            assert_eq!(crate::with_same_surface(&after, &upper_y), upper_y, "{what}: the +Y side's upper piece alone");
        }
    }

    /// #44293: the riser of a 0.05 mm step between two flat tops, picked alone on an imported
    /// part, levels the step at the higher top: the 60 × 40 block is 20.05 high. Picked from
    /// either side, and with growing on, which adds no face to the pick.
    #[test]
    fn a_step_between_two_flat_tops_is_levelled_by_its_riser_alone() {
        for high_side in [30.0, 0.0] {
            let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 20.0)).unwrap();
            let pad = box_solid(Vec3::new(high_side, 0.0, 0.0), Vec3::new(high_side + 30.0, 40.0, 20.05)).unwrap();
            let stepped = step_roundtrip(&boolean(&block, &pad, BoolOp::Union).unwrap().unwrap());
            let riser = picked_faces(&stepped, &[Vec3::new(30.0, 20.0, 20.025)]);

            let healed = delete_faces(&stepped, &riser).unwrap();
            assert_eq!((healed.face_count(), healed.edge_count()), (6, 12));
            assert!(crate::failing_check(&healed).unwrap().passed());
            let measured = healed.volume_at(1e-8).unwrap();
            assert!((measured - 48_120.0).abs() < 1e-6, "{measured}");

            let grown = super::delete_faces_grown(&stepped, &riser).unwrap();
            assert!(grown.added.is_empty(), "{:?}", grown.added);
            assert_eq!(grown.body.face_count(), 6);
        }
    }

    /// A lower top split across the step's direction (Split Face): raising the piece beside the
    /// riser alone would stand a new step along the split line, so the pick is refused.
    #[test]
    fn a_step_whose_lower_top_is_split_across_is_refused() {
        let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let pad = box_solid(Vec3::new(30.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 21.0)).unwrap();
        let stepped = boolean(&block, &pad, BoolOp::Union).unwrap().unwrap();
        let top = picked_faces(&stepped, &[Vec3::new(15.0, 20.0, 20.0)]);
        let across = crate::splitface::SplitTool::Plane(solidcore_record::Plane { origin: Vec3::new(15.0, 0.0, 0.0), ..solidcore_record::Plane::YZ });
        let split = crate::split_faces(&stepped, &top, &across).unwrap();
        let riser = picked_faces(&split, &[Vec3::new(30.0, 20.0, 20.5)]);

        assert!(delete_faces(&split, &riser).is_err());
    }

    /// A rib raised across a block leaves two low tops on one plane: levelling the step on one
    /// side of it takes that side's riser and leaves the other side's step as it was.
    #[test]
    fn levelling_one_step_of_a_rib_leaves_the_other() {
        let block = box_solid(Vec3::ZERO, Vec3::new(90.0, 40.0, 20.0)).unwrap();
        let rib = box_solid(Vec3::new(30.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.05)).unwrap();
        let ribbed = boolean(&block, &rib, BoolOp::Union).unwrap().unwrap();
        let riser = picked_faces(&ribbed, &[Vec3::new(30.0, 20.0, 20.025)]);

        let healed = delete_faces(&ribbed, &riser).unwrap();
        assert_eq!(healed.face_count(), 8);
        assert!(crate::failing_check(&healed).unwrap().passed());
        let measured = healed.volume_at(1e-8).unwrap();
        assert!((measured - 72_120.0).abs() < 1e-6, "{measured}");
    }
}
