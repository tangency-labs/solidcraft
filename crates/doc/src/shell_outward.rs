//! Which faces a Shell to the outside, or to both sides, moves on a body of several solids that
//! touch (#41893). Two of its faces can lie on each other, facing apart, and a point where they do
//! names either: the walls it moves are told the kernel by number.

use std::collections::{HashMap, HashSet};

use crate::DocError;
use cad_values::Vec3;
use solidcraft_geom::{Aabb3, PlaneGeom as _, Vec3Geom as _};
use solidcraft_kernel::history::FaceOrigin;
use solidcraft_kernel::{Body, KernelError, PointClass};

/// The faces of a body of several solids that a Shell moves, by number.
pub(crate) struct Walls {
    /// A point on each of them, where no other solid's face lies if it has such a point.
    on: Vec<(usize, Vec3)>,
    /// The faces of the body another solid's face lies on, the opened ones too.
    touched: Vec<usize>,
    /// All of them, to move into their own solids.
    pub(crate) all: Vec<usize>,
    /// Those to move out: not the ones another solid's faces lie on all over.
    /// Outside such a face is the other solid, so a wall grown out of it is all inside the body.
    pub(crate) free: Vec<usize>,
}

impl Walls {
    /// `b` with `faces` moved by `distance`.
    ///
    /// # Errors
    /// The kernel's refusal; a face no point names, where the kernel can't be told it by number.
    pub(crate) fn moved(&self, b: &Body, faces: &[usize], distance: f64) -> std::result::Result<Body, KernelError> {
        if let Some(moved) = solidcraft_kernel::offset_faces_numbered(b, faces, distance)? {
            return Ok(moved);
        }
        let unnamed = |f: &usize| !self.on.iter().any(|(named, _)| named == f);
        let mixed = || KernelError::Invalid("solids of this body touch, and where they do the shell can't tell their faces apart".into());
        if faces.iter().any(unnamed) {
            return Err(mixed());
        }
        let mut points = Vec::new();
        for &(face, p) in self.on.iter().filter(|(f, _)| faces.contains(f)) {
            if b.face_within(p, b.tolerance())?.is_some_and(|found| found != face) {
                return Err(mixed());
            }
            points.push(p);
        }
        solidcraft_kernel::offset_faces(b, &points, distance)
    }

    /// The points of `open`'s faces to push out of the way of the cavity: not those of a face another
    /// solid lies on, which the push would run into. There the wall simply ends at the face.
    pub(crate) fn pushed(&self, open: &[(Option<usize>, Vec3)]) -> Vec<Vec3> {
        open.iter().filter(|(face, _)| face.is_none_or(|f| !self.touched.contains(&f))).map(|(_, p)| *p).collect()
    }

    /// Whether `made`, `b` shelled with walls `out` outward and `inn` inward, has each of them: the
    /// middle of the wall is material at a point of its face, or, outward, the next solid is there.
    ///
    /// # Errors
    /// The kernel's, asked for a normal or where a point lies.
    pub(crate) fn stand_in(&self, b: &Body, made: &Body, out: f64, inn: f64) -> std::result::Result<bool, KernelError> {
        let (mut beyond, mut within) = (Vec::new(), Vec::new());
        for &(face, on) in &self.on {
            let Some(normal) = b.face_normal_at(face, on)? else { continue };
            if self.free.contains(&face) {
                beyond.push(on + normal * (out / 2.0));
            }
            if inn > 0.0 {
                within.push(on - normal * (inn / 2.0));
            }
        }
        let outside = |body: &Body, points: &[Vec3]| -> std::result::Result<Vec<Vec3>, KernelError> {
            let classes = body.classify_points(points)?;
            Ok(points.iter().zip(classes).filter(|(_, c)| *c == PointClass::Outside).map(|(p, _)| *p).collect())
        };
        Ok(outside(made, &within)?.is_empty() && outside(b, &outside(made, &beyond)?)?.is_empty())
    }
}

/// The faces of `b` but those in `open`, for a body with solids that touch; `None` for any other
/// body, whose faces do not lie on each other, and for one whose solids share a wall.
///
/// # Errors
/// The kernel's, asked which faces lie on each other.
pub(crate) fn walls(b: &Body, open: &[usize]) -> std::result::Result<Option<Walls>, KernelError> {
    if b.is_mesh() || b.material_region_count() < 2 {
        return Ok(None);
    }
    let Some(faces) = b.touching_faces()? else { return Ok(None) };
    let mut walls = Walls { on: Vec::new(), touched: Vec::new(), all: Vec::new(), free: Vec::new() };
    for (i, face) in faces.into_iter().enumerate() {
        if face.touched {
            walls.touched.push(i);
        }
        if open.contains(&i) {
            continue;
        }
        walls.all.push(i);
        if face.free.is_some() || face.point.is_none() {
            walls.free.push(i);
        }
        walls.on.extend(face.point.map(|p| (i, Vec3::from(p))));
    }
    // solids that stay clear of each other are shelled as before: a point names their faces
    Ok((!walls.touched.is_empty()).then_some(walls))
}

/// Refuses where one of the faces `open` is on in `b` does not lie on its own surface any more in
/// `moved`, `b` with its other faces moved: a face moves along with one it joins smoothly, a round
/// with the flat beside it, and what would be the opening is walled up (#42230). Also where the walls
/// beside it cover it whole.
///
/// # Errors
/// That refusal; the kernel's, asked where a point or a face lies.
pub(crate) fn stay_open(b: &Body, moved: &Body, open: &[Vec3]) -> crate::Result<()> {
    let near = 10.0 * b.tolerance().max(moved.tolerance());
    for q in open {
        let Some((_, face)) = b.nearest_face(*q) else { continue };
        // (a pick may lie a little off its face)
        let q = b.face_surface_points(face, &[[q.x, q.y, q.z]])?.into_iter().flatten().next().map_or(*q, Vec3::from);
        let from = FaceOrigin::Face { operand: 0, face };
        let now: Vec<usize> = match moved.history() {
            Some(history) => history.faces.iter().enumerate().filter(|(_, f)| f.origins.contains(&from)).map(|(i, _)| i).collect(),
            None => (0..moved.face_count()).collect(),
        };
        if moved.face_within(q, near)?.is_some_and(|f| now.contains(&f)) {
            continue;
        }
        // The point may lie under the wall of the face beside it: the surface tells then.
        let mut stays = false;
        for &f in &now {
            let on = moved.face_surface_points(f, &[[q.x, q.y, q.z]])?;
            stays |= on.iter().flatten().any(|p| (Vec3::from(*p) - q).length() <= near);
        }
        if !stays {
            let at = format!("the opened face at [{:.3}, {:.3}, {:.3}]", q.x, q.y, q.z);
            let picked: Vec<usize> = open.iter().filter_map(|q| b.nearest_face(*q)).map(|(_, f)| f).collect();
            let smooth = joints(b, &picked, true)?.iter().any(|j| j.opened == face);
            return Err(DocError::Invalid(if now.is_empty() && !smooth {
                format!("{at} is covered whole by the walls beside it; make the shell thinner, or open the faces beside it too")
            } else {
                format!(
                    "{at} joins the face beside it smoothly and moves with it, so a wall would close the opening; Tangent Chain opens every face it joins smoothly, the sides too"
                )
            }));
        }
    }
    Ok(())
}

/// Where a closed face meets an opened one: a point of the edge between them, and one across the
/// closed face from there.
struct Joint {
    closed: usize,
    opened: usize,
    smooth: bool,
    at: Vec3,
    /// The opened face's normal at `at`.
    out: Vec3,
    across: Vec3,
    /// For a smooth one, a point across the opened face from there.
    into: Option<Vec3>,
    /// Square to the edge in the opened face, to either side of it.
    beside: Vec3,
}

/// The polyline `points` with each piece cut in four: a straight edge has only its two ends.
fn quarters(points: &[Vec3]) -> Vec<Vec3> {
    let pieces = points.iter().zip(points.iter().skip(1));
    pieces.flat_map(|(p, q)| [0.0, 0.25, 0.5, 0.75].map(|s| *p + (*q - *p) * s)).chain(points.last().copied()).collect()
}

/// Three places along an edge given by its `points`, which lie on its curve: points of its own, as
/// one between two of them lies off a curved face. A straight edge has only its two ends, and there
/// the places are between them.
fn places_along(points: &[Vec3]) -> Vec<Vec3> {
    let inner = points.get(1..points.len().saturating_sub(1)).filter(|inner| !inner.is_empty());
    let from = inner.map_or_else(|| quarters(points).into_iter().skip(1).take(3).collect(), <[Vec3]>::to_vec);
    let mut places: Vec<usize> = [1, 2, 3].map(|part| from.len() * part / 4).into();
    places.dedup();
    places.into_iter().filter_map(|i| from.get(i).copied()).collect()
}

/// The joints of the faces `open` of `b`, up to three points to an edge; with `smooth` the smooth ones only.
fn joints(b: &Body, open: &[usize], smooth: bool) -> std::result::Result<Vec<Joint>, KernelError> {
    let edges = b.edge_faces_and_points();
    let number = |f: &u32| usize::try_from(*f).ok();
    let near = 10.0 * b.tolerance();
    let opens: HashSet<usize> = open.iter().copied().collect();
    let mut of_face: HashMap<usize, Vec<usize>> = HashMap::new();
    for (e, (faces, _)) in edges.iter().enumerate() {
        for f in faces.iter().filter_map(number) {
            of_face.entry(f).or_default().push(e);
        }
    }
    // A flat has one normal: asked once, not at each edge of a plate with hundreds of holes.
    let mut flats: HashMap<usize, Option<Vec3>> = HashMap::new();
    let mut normal = |face: usize, at: Vec3| match *flats.entry(face).or_insert_with(|| b.planar_face(face).map(|p| p.normal())) {
        Some(n) => Ok(Some(n)),
        None => b.face_normal_at(face, at),
    };
    let mut out = Vec::new();
    for (e, (faces, points)) in edges.iter().enumerate() {
        let [f, g] = faces.as_slice() else { continue };
        let (Some(f), Some(g)) = (number(f), number(g)) else { continue };
        let (closed, opened) = match (opens.contains(&f), opens.contains(&g)) {
            (false, true) => (f, g),
            (true, false) => (g, f),
            _ => continue,
        };
        let mut found = Vec::new();
        for at in places_along(points) {
            let Some(n) = normal(opened, at)? else { continue };
            let joins = normal(closed, at)?.is_some_and(|m| (m - n).length() < 0.02);
            if joins || !smooth {
                found.push((at, n, joins));
            }
        }
        if found.is_empty() {
            continue;
        }
        // The way across leads to an edge of the closed face that doesn't start on this one, if it
        // has such an edge: the others are nearest where they start.
        let ends = |ps: &[Vec3]| ps.first().into_iter().chain(ps.last()).copied().collect::<Vec<_>>();
        let here = ends(points);
        let meets = |ps: &[Vec3]| ends(ps).iter().any(|p| here.iter().any(|q| (*p - *q).length() <= near));
        let others = |face: usize| {
            let rest = || of_face.get(&face).into_iter().flatten().filter(|o| **o != e).filter_map(|o| edges.get(*o)).map(|(_, ps)| ps);
            let far: Vec<Vec3> = rest().filter(|ps| !meets(ps)).flat_map(|ps| quarters(ps)).collect();
            if far.is_empty() { rest().flat_map(|ps| quarters(ps)).collect() } else { far }
        };
        // The edge's own way at one of its points, or between the two ends of a straight one.
        let way = |at: Vec3| {
            let on = points.iter().position(|p| *p == at);
            let pair = on.and_then(|i| points.get(i.checked_sub(1)?).zip(points.get(i + 1)));
            pair.or_else(|| points.first().zip(points.last())).map_or(Vec3::ZERO, |(p, q)| *q - *p)
        };
        let nearest = |of: &[Vec3], at: Vec3| of.iter().copied().min_by(|p, q| (*p - at).length().total_cmp(&(*q - at).length()));
        let past = others(closed);
        let within = if found.iter().any(|(.., smooth)| *smooth) { others(opened) } else { Vec::new() };
        for (at, out_there, smooth) in found {
            let Some(across) = nearest(&past, at) else { continue };
            let into = match within.as_slice() {
                _ if !smooth => None,
                // (all its other edges start on this one: a ball's corner, whose middle is the way in)
                ends if ends.iter().any(|p| here.iter().any(|q| (*p - *q).length() <= near)) => {
                    let sum = ends.iter().fold(Vec3::ZERO, |sum, p| sum + *p);
                    Some(sum * (1.0 / f64::from(u32::try_from(ends.len()).unwrap_or(u32::MAX))))
                }
                far => nearest(far, at),
            };
            let beside = cad_geom::space_points::square_to_both(way(at), out_there).unwrap_or(Vec3::ZERO);
            out.push(Joint { closed, opened, smooth, at, out: out_there, across, into, beside });
        }
    }
    Ok(out)
}

/// For each of `points`, whether it lies on the outer side of the surface of the opened face of the
/// joint `j`, more than `tol` from it.
fn beyond(b: &Body, j: &Joint, points: &[Vec3], tol: f64) -> crate::Result<Vec<bool>> {
    let at: Vec<[f64; 3]> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
    let feet = b.face_surface_points(j.opened, &at)?;
    let past = |p: &Vec3, foot: Option<[f64; 3]>| {
        foot.map(Vec3::from).is_some_and(|foot| {
            let off = (*p - foot).length();
            off > tol && (foot + j.out * off - *p).length() < off
        })
    };
    Ok(points.iter().zip(feet).map(|(p, foot)| past(p, foot)).collect())
}

/// The first of `points`, each on the surface of a closed face of `b`, that lies on that face and
/// square to which `made`, `b` shelled with walls `out` outward and `inn` inward, has not the
/// whole wall. A wall ends where the opened face beside it begins: past the surface of one it meets
/// at an edge, or of a flat one, none is missed.
fn bare(b: &Body, made: &Body, points: &[(usize, Vec3)], joints: &[Joint], (out, inn): (f64, f64)) -> crate::Result<Option<(usize, Vec3)>> {
    let tol = 10.0 * b.tolerance().max(made.tolerance());
    let (mut on, mut tried, mut outward) = (Vec::new(), Vec::new(), Vec::new());
    let mut flats: HashMap<usize, Option<Vec3>> = HashMap::new();
    for &(face, p) in points {
        let flat = *flats.entry(face).or_insert_with(|| b.planar_face(face).map(|plane| plane.normal()));
        let Some(n) = (if flat.is_some() { flat } else { b.face_normal_at(face, p)? }) else { continue };
        for part in [0.4, 0.8] {
            for (side, deep) in [(true, out * part), (false, -inn * part)] {
                if deep != 0.0 {
                    on.push((face, p));
                    tried.push(p + n * deep);
                    outward.push(side);
                }
            }
        }
    }
    let ours = b.classify_points(&tried)?;
    let there = made.classify_points(&tried)?;
    // The points with no wall, each `(its place, face, point, where the wall should be)`.
    let mut lacks = Vec::new();
    for ((((&(face, p), &q), &side), ours), there) in on.iter().zip(&tried).zip(&outward).zip(ours).zip(there) {
        // (outward, the part itself may be there already; inward, its far side may be nearer)
        if there == PointClass::Outside && (ours == PointClass::Outside) == side {
            lacks.push((lacks.len(), face, p, q));
        }
    }
    // A wall ends at the surface of the opened face beside it.
    for j in joints.iter().filter(|j| !j.smooth || b.planar_face(j.opened).is_some()) {
        let (beside, rest): (Vec<_>, Vec<_>) = lacks.into_iter().partition(|(_, face, ..)| *face == j.closed);
        lacks = rest;
        if beside.is_empty() {
            continue;
        }
        let from = beyond(b, j, &beside.iter().map(|(_, _, p, _)| *p).collect::<Vec<_>>(), tol)?;
        let to = beyond(b, j, &beside.iter().map(|(.., q)| *q).collect::<Vec<_>>(), tol)?;
        lacks.extend(beside.into_iter().zip(from).zip(to).filter(|((_, from), to)| *from || !*to).map(|((lack, _), _)| lack));
    }
    // The way `along` takes across a face can leave it: past a pocket's round, over the pocket (#43354).
    // No wall is missing there. Asked only of points without one, so a whole shell asks nothing.
    lacks.sort_unstable_by_key(|(place, ..)| *place);
    for (_, face, p, _) in lacks {
        if b.point_lies_on_face(face, p, tol)?.is_some() {
            return Ok(Some((face, p)));
        }
    }
    Ok(None)
}

/// Points on the closed faces' surfaces from each joint across them, closer to it at first.
fn along<'a>(b: &Body, joints: impl Iterator<Item = &'a Joint>, wall: f64) -> crate::Result<Vec<(usize, Vec3)>> {
    let mut out = Vec::new();
    for j in joints {
        let way = j.across - j.at;
        let far = way.length();
        let near = [0.25, 0.5, 1.0].into_iter().map(|w| w * wall / far).filter(|s| *s < 0.95);
        let steps: Vec<[f64; 3]> = near
            .chain((1..20).map(|i| f64::from(i) / 20.0))
            .filter(|s| s.is_finite())
            .map(|s| {
                let p = j.at + way * s;
                [p.x, p.y, p.z]
            })
            .collect();
        out.extend(b.face_surface_points(j.closed, &steps)?.into_iter().flatten().map(|p| (j.closed, Vec3::from(p))));
    }
    Ok(out)
}

/// A point of a closed face that joins one of the faces `open` smoothly, where its wall in `made`
/// runs out thin toward the opening: the wall's surface there turns into the opened face's own.
///
/// # Errors
/// The kernel's, asked about a face or a point.
pub(crate) fn thin_beside(b: &Body, made: &Body, open: &[usize], out: f64, inn: f64) -> crate::Result<Option<Vec3>> {
    if b.is_mesh() || open.is_empty() {
        return Ok(None);
    }
    if joints(b, open, true)?.is_empty() {
        return Ok(None);
    }
    let joints = joints(b, open, false)?;
    let points = along(b, joints.iter().filter(|j| j.smooth), out + inn)?;
    Ok(bare(b, made, &points, &joints, (out, inn))?.map(|(_, p)| p))
}

/// Whether a closed face joins one of the faces `open` smoothly: only then can its wall run out thin
/// toward the opening ([`thin_beside`]).
///
/// # Errors
/// The kernel's, asked about a face.
pub(crate) fn joins_smoothly(b: &Body, open: &[usize]) -> crate::Result<bool> {
    Ok(!b.is_mesh() && !open.is_empty() && !joints(b, open, true)?.is_empty())
}

/// Where the wall of a face that joins one of the faces `open` smoothly runs on over that opening in
/// `made`, `b` shelled with walls `out` outward: a place with material just outside the opened face, beside the
/// joint. `None` if there is none.
///
/// # Errors
/// The kernel's, asked about a face or a point.
pub(crate) fn runs_over(b: &Body, made: &Body, open: &[usize], out: f64) -> crate::Result<Option<Vec3>> {
    if b.is_mesh() || open.is_empty() {
        return Ok(None);
    }
    let near = 10.0 * b.tolerance();
    let mut over = Vec::new();
    for j in joints(b, open, true)? {
        // The way in leads to the face's nearest other edge. Beside a boss with several sides that can be
        // one behind the boss, off the face: then square to the joint (#43354).
        let ways = [j.into.map_or(Vec3::ZERO, |p| p - j.at), j.beside, -j.beside];
        for way in ways {
            let steps: Vec<[f64; 3]> = [0.25, 0.5, 1.0]
                .map(|s| j.at + way * (s * out / way.length()))
                .into_iter()
                .filter(|p| p.is_finite())
                .map(|p| [p.x, p.y, p.z])
                .collect();
            let found = over.len();
            for p in b.face_surface_points(j.opened, &steps)?.into_iter().flatten().map(Vec3::from) {
                // (a narrow opened face ends before)
                if b.point_lies_on_face(j.opened, p, near)?.is_some()
                    && let Some(n) = b.face_normal_at(j.opened, p)?
                {
                    over.push(p + n * (0.4 * out));
                }
            }
            if over.len() > found {
                break;
            }
        }
    }
    let ours = b.classify_points(&over)?;
    let there = made.classify_points(&over)?;
    let over = over.into_iter().zip(ours.into_iter().zip(there));
    Ok(over.filter(|(_, both)| *both == (PointClass::Outside, PointClass::Inside)).map(|(p, _)| p).next())
}

/// Whether `made`, `b` shelled with walls `out` outward and `inn` inward, is closed solids with the
/// whole wall at every point tried of every face but those opened, `open`.
///
/// # Errors
/// The kernel's, asked about a face or a point.
pub(crate) fn whole_walls(b: &Body, made: &Body, open: &[usize], (out, inn): (f64, f64)) -> crate::Result<bool> {
    let samples = b.area_samples(out + inn, 1500, solidcraft_kernel::api::AreaPart::ALL)?;
    if samples.unsampled.iter().any(|f| !open.contains(f)) {
        return Ok(false);
    }
    let joints = joints(b, open, false)?;
    let mut points = along(b, joints.iter(), out + inn)?;
    points.extend(samples.points.iter().filter(|s| s.area > 0.0 && !open.contains(&s.face)).map(|s| (s.face, Vec3::from(s.point))));
    Ok(bare(b, made, &points, &joints, (out, inn))?.is_none())
}

/// `b` without the rounds of inside corners that walls `out` outward use up: its faces but those in
/// `open` that curve in on a radius no larger than `out`, all along their edges too, and go on
/// smoothly into other faces across two edges or more. The faces beside them are extended to meet.
/// `None` if there are none (#43354).
///
/// The part of the round in the corner lies within its radius of the faces beside it, so walls
/// grown out of the body without it cover it. The caller asks the shell it makes of them for
/// every wall of `b` ([`whole_walls`]).
///
/// # Errors
/// The kernel's, asked about a face; its refusal where the faces beside a round do not meet.
pub(crate) fn without_used_up_rounds(b: &Body, open: &[usize], out: f64) -> std::result::Result<Option<Body>, KernelError> {
    if b.is_mesh() {
        return Ok(None);
    }
    let curved: Vec<usize> = (0..b.face_count()).filter(|f| !open.contains(f) && b.planar_face(*f).is_none()).collect();
    let most = out + b.tolerance();
    // Each of `at`, a face and a point of it, with whether the face is used up there: all asked in
    // one go, as each asking copies the body. (A surface that bends round the space outside it
    // curves below zero.)
    let used_up = |at: Vec<(usize, Vec3)>| -> std::result::Result<Vec<(usize, Option<bool>)>, KernelError> {
        let found = b.face_principal_curvatures_at_points(&at)?;
        Ok(at.iter().zip(found).map(|((face, _), k)| (*face, k.map(|[_, least]| least * most <= -1.0))).collect())
    };
    let inside = curved.iter().zip(b.points_inside_faces(&curved)?).filter_map(|(&face, inside)| Some((face, inside?.0))).collect();
    let mut tight: HashMap<usize, usize> = used_up(inside)?.into_iter().filter(|(_, used)| *used == Some(true)).map(|(face, _)| (face, 0)).collect();
    if tight.is_empty() {
        return Ok(None);
    }
    let edges: Vec<(Vec<usize>, Vec<Vec3>)> = b
        .edge_faces_and_points()
        .into_iter()
        .map(|(faces, points)| (faces.iter().filter_map(|f| usize::try_from(*f).ok()).collect(), points))
        .collect();
    // (a round that grows along its edge is used up only in part: its wider end keeps a wall)
    let along = edges.iter().flat_map(|(faces, points)| {
        let asked = faces.iter().copied().filter(|face| tight.contains_key(face));
        asked.flat_map(|face| points.iter().map(move |at| (face, *at)))
    });
    for (face, used) in used_up(along.collect())? {
        if used == Some(false) {
            tight.remove(&face);
        }
    }
    let beside: Vec<([usize; 2], Vec3)> = edges
        .iter()
        .filter_map(|(faces, points)| {
            let pair: [usize; 2] = faces.as_slice().try_into().ok()?;
            pair.iter().any(|face| tight.contains_key(face)).then_some((pair, *points.get(points.len() / 2)?))
        })
        .collect();
    let sides: Vec<(usize, Vec3)> = beside.iter().flat_map(|(pair, at)| pair.map(|face| (face, *at))).collect();
    let normals = b.face_normals_at(&sides)?;
    for ((pair, _), normals) in beside.iter().zip(normals.as_chunks::<2>().0) {
        if let [Some(m), Some(n)] = normals
            && (*m - *n).length() < 0.02
        {
            for face in pair {
                if let Some(smooth) = tight.get_mut(face) {
                    *smooth += 1;
                }
            }
        }
    }
    let mut rounds: Vec<usize> = tight.into_iter().filter(|(_, smooth)| *smooth >= 2).map(|(face, _)| face).collect();
    rounds.sort_unstable();
    if rounds.is_empty() { Ok(None) } else { solidcraft_kernel::delete_faces(b, &rounds).map(Some) }
}

/// The faces of `b` picked at `open`, each with the others on its surface that join it, and a point on
/// each of its other faces.
///
/// # Errors
/// The kernel's, asked for a point inside a face.
pub(crate) fn opened_and_walls(b: &Body, open: &[Vec3]) -> std::result::Result<(Vec<usize>, Vec<Vec3>), KernelError> {
    let picked: Vec<usize> = open.iter().filter_map(|q| b.nearest_face(*q)).map(|(_, face)| face).collect();
    let opened = solidcraft_kernel::with_same_surface(b, &picked);
    // (moving the other half of a picked face would take the picked half with it)
    let walls = (0..b.face_count()).filter(|f| !opened.contains(f)).map(|f| b.point_inside_face(f)).collect::<std::result::Result<_, _>>()?;
    Ok((opened, walls))
}

/// What a Shell says of a wall that runs out thin at `p` ([`thin_beside`]).
pub fn thin_wall_notice(p: Vec3) -> String {
    format!("the wall beside the round at [{:.3}, {:.3}, {:.3}] runs out thin toward the opening; direction Inside keeps it whole", p.x, p.y, p.z)
}

/// What a Shell says of metal it leaves over the opening, at `p` ([`runs_over`]).
pub fn over_opening_notice(p: Vec3) -> String {
    format!("metal stands over the opening near [{:.3}, {:.3}, {:.3}]; direction Inside keeps the opening clear", p.x, p.y, p.z)
}

/// The refusal of a Shell with a wall that runs out thin at `thin`, or metal over the opening at
/// `over`, or with neither known, in a design whose kernel has no shell that would keep it whole.
pub(crate) fn not_whole_yet(thin: Option<Vec3>, over: Option<Vec3>) -> DocError {
    let at = |p: Vec3| format!("[{:.3}, {:.3}, {:.3}]", p.x, p.y, p.z);
    let why = match (thin, over) {
        (Some(p), _) => format!("the wall beside the round at {} would run out thin toward the opening", at(p)),
        (None, Some(p)) => format!("metal would stand over the opening near {}", at(p)),
        (None, None) => "a wall beside the opening may not be whole".to_owned(),
    };
    DocError::Invalid(format!("{why}, and in this design SolidCraft can't build it whole yet; use direction Inside"))
}

/// The box round the faces `open` of `b` and where they are in `clear`, pushed out of the way: what
/// the push goes through lies between. `None` if a face came or went, or has no box.
fn passed(b: &Body, clear: &Body, open: &[usize]) -> Option<Aabb3> {
    let (from, to) = (b.face_boxes()?, clear.face_boxes()?);
    if from.len() != to.len() {
        return None;
    }
    let mut all: Option<Aabb3> = None;
    for &face in open {
        let both = from.get(face)?.union(to.get(face)?);
        all = Some(all.map_or(both, |z| z.union(&both)));
    }
    all
}

/// Whether `made`, `b` shelled with walls `out` outward and `inn` inward, is open at the faces
/// `open`, picked at `picks`, and has the whole wall at every point tried of every other face:
/// all along the opened ones, and where else `clear`, the hollow with its opened faces pushed out
/// by `push`, can have gone through one.
///
/// # Errors
/// The kernel's, asked about a face, a point or a solid.
pub(crate) fn stands_open(
    b: &Body,
    (made, clear, push): (&Body, &Body, f64),
    open: &[usize],
    picks: &[Vec3],
    (out, inn): (f64, f64),
) -> crate::Result<bool> {
    // A hollow no opening reaches is one shell more.
    let near = 10.0 * b.tolerance();
    let opened = b.lumps()?.iter().filter(|solid| picks.iter().any(|q| solid.nearest_face(*q).is_some_and(|(d, _)| d <= near))).count();
    if made.shell_count() + opened > 2 * b.shell_count() {
        return Ok(false);
    }
    let joints = joints(b, open, false)?;
    let samples = b.area_samples(out + inn, 1500, solidcraft_kernel::api::AreaPart::ALL)?;
    if samples.unsampled.iter().any(|f| !open.contains(f)) {
        return Ok(false);
    }
    let mut points = along(b, joints.iter(), out + inn)?;
    let passed = passed(b, clear, open).map(|z| z.inflated(push + out + inn));
    let reached = |p: Vec3| passed.is_none_or(|z| z.contains(p));
    points.extend(
        samples
            .points
            .iter()
            .filter(|s| s.area > 0.0 && !open.contains(&s.face) && reached(Vec3::from(s.point)))
            .map(|s| (s.face, Vec3::from(s.point))),
    );
    Ok(bare(b, made, &points, &joints, (out, inn))?.is_none())
}

/// The points to push open the `cavity` of a Both shell by, `b` with its faces but the opened ones
/// moved in: one well inside each cavity face that a face picked at `picks` became. The cavity's
/// face is smaller than the body's by the wall inside, so a pick near an edge lies beside it, on no
/// face or on the next wall's (#42154), and a neck can part it in several. A face the walls close
/// over has none. Where the cavity's history isn't known the picks are kept.
///
/// # Errors
/// The kernel's, asked for a point inside a face.
pub(crate) fn cavity_mouths(b: &Body, cavity: &Body, picks: &[Vec3]) -> std::result::Result<Vec<Vec3>, KernelError> {
    let Some(history) = cavity.history() else { return Ok(picks.to_vec()) };
    let picked: HashSet<FaceOrigin> =
        picks.iter().filter_map(|q| b.nearest_face(*q)).map(|(_, face)| FaceOrigin::Face { operand: 0, face }).collect();
    let mouths = history.faces.iter().enumerate().filter(|(_, made)| made.origins.iter().any(|from| picked.contains(from)));
    mouths.map(|(i, _)| cavity.point_inside_face(i)).collect()
}

/// Whether `cut`, `outer` less the `cavity` with its opened faces pushed out through it, holds all that
/// the cavity itself leaves of `outer`: the push went through no wall beside the opening (#42230).
/// Nothing is measured where no wall stands past the flats `open` of the shelled body `b` and none
/// of them joins a face smoothly, as on an open box: there was none to go through. A flat pushed
/// off a round it joins smoothly takes the round along, and that cuts below the flat too.
///
/// # Errors
/// The kernel's, asked for a volume or how far a body reaches.
pub(crate) fn push_cut_no_wall(b: &Body, open: &[usize], outer: &Body, cavity: &Body, cut: &Body) -> std::result::Result<bool, KernelError> {
    let mut clear = joints(b, open, true)?.is_empty();
    for &face in open {
        clear = clear
            && match b.planar_face(face) {
                Some(plane) => !solidcraft_kernel::reaches_past_plane(outer, &plane, outer.tolerance())?,
                None => false,
            };
    }
    if clear {
        return Ok(true);
    }
    let whole = solidcraft_kernel::measure(outer)?.volume;
    let left = whole - solidcraft_kernel::measure(cavity)?.volume;
    Ok((solidcraft_kernel::measure(cut)?.volume - left).abs() <= 1e-8 * whole.abs())
}

/// The most a wall between `outer` and the `cavity` inside it can hold, with a millionth of `outer`
/// to spare. Grown solids that touch can count a place twice in `outer`, so a wall can hold less.
///
/// # Errors
/// The kernel's, asked for a volume.
pub(crate) fn between(outer: &Body, cavity: &Body) -> std::result::Result<f64, KernelError> {
    let outer = solidcraft_kernel::measure(outer)?.volume;
    Ok(outer - solidcraft_kernel::measure(cavity)?.volume + outer.abs() * 1e-6)
}

/// Whether no two solids of `made` are proved or may be inside each other: walls grown into one
/// another would fill the same space twice.
///
/// # Errors
/// The kernel's, asked for the solids.
pub(crate) fn none_overlap(made: &Body) -> std::result::Result<bool, KernelError> {
    let solids = made.lumps()?;
    let near = solidcraft_kernel::overlapping_piece_pairs(&solids);
    let clear = |[i, j]: &[usize; 2]| solids.get(*i).zip(solids.get(*j)).and_then(|(a, b)| solidcraft_kernel::interiors_disjoint(a, b)) == Some(true);
    Ok(near.iter().all(clear))
}

/// Shell's refusal of walls that came out open, or left a solid full, where solids touch.
pub(crate) fn not_solid() -> DocError {
    DocError::Invalid("the shell's walls don't come out right where the solids of this body touch; another thickness may work".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A curved edge is asked about at points of its own, whatever their number: one between two of
    /// them lies off the curve, and the face there has no normal to give. A straight edge, given by
    /// its ends alone, is asked about between them.
    #[test]
    fn a_curved_edge_is_looked_at_on_its_curve() {
        let arc = |n: u32| -> Vec<Vec3> {
            let at = |i: u32| f64::from(i) / f64::from(n - 1);
            (0..n).map(|i| Vec3::new(at(i), at(i) * at(i), 0.0)).collect()
        };
        for (n, places) in [(3, vec![1]), (4, vec![1, 2]), (5, vec![1, 2, 3]), (6, vec![2, 3, 4]), (18, vec![5, 9, 13])] {
            let points = arc(n);
            let want: Vec<Vec3> = places.into_iter().map(|i| points[i]).collect();
            assert_eq!(places_along(&points), want, "{n} points");
        }
        let straight = [Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)];
        assert_eq!(places_along(&straight), [1.0, 2.0, 3.0].map(|x| Vec3::new(x, 0.0, 0.0)));
        assert!(places_along(&[]).is_empty());
    }

    /// A wall is missed only on its face, and there wherever it lacks (#43354). One wall of a pocket
    /// with rounded upright edges is opened; the way from it across the top runs over the pocket,
    /// where no wall belongs. The kernel's shell is whole, outside and inside. With a piece taken
    /// out of the wall of a flat side, of the pocket's round, or of the top, which the pocket and a
    /// bore go through, it is not.
    #[test]
    fn a_wall_is_missed_on_its_face_only() {
        use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder, fillet, shell, shell_outward};
        let at = Vec3::new;
        let bore = |x: f64, y: f64, radius: f64, from: f64, to: f64| cylinder(at(x, y, from), Vec3::Z, radius, to - from).unwrap();
        let less = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let (r, t) = (7.5, 3.0);
        let block = box_solid(Vec3::ZERO, at(100.0, 75.0, 40.0)).unwrap();
        let cut = less(&block, &box_solid(at(25.0, 20.0, 15.0), at(75.0, 55.0, 45.0)).unwrap());
        let upright = [(25.0, 20.0), (75.0, 20.0), (25.0, 55.0), (75.0, 55.0)].map(|(x, y)| at(x, y, 27.0));
        let part = less(&fillet(&cut, &upright, r).unwrap(), &bore(13.0, 61.0, 4.0, -1.0, 41.0));
        let wall = at(50.0, 20.0, 27.0);
        let open = [part.face_at(wall, 1e-6).unwrap()];
        let outside = shell_outward(&part, &[wall], t).unwrap().unwrap().0;
        let inside = shell(&part, &[wall], t).unwrap();
        for (name, made, grown) in [("outside", outside, (t, 0.0)), ("inside", inside, (0.0, t))] {
            assert!(whole_walls(&part, &made, &open, grown).unwrap(), "{name}");
            let (out, inn) = grown;
            let pieces = [
                ("flat side", box_solid(at(100.0 - inn, 30.0, 10.0), at(100.0 + out, 50.0, 30.0)).unwrap()),
                ("round", bore(25.0 + r, 55.0 - r, r + inn, 20.0, 35.0)),
                ("top", box_solid(at(4.0, 4.0, 40.0 - inn), at(20.0, 20.0, 40.0 + out)).unwrap()),
            ];
            for (place, piece) in pieces {
                assert!(!whole_walls(&part, &less(&made, &piece), &open, grown).unwrap(), "{name}: no wall at the {place}");
            }
        }
    }
}
