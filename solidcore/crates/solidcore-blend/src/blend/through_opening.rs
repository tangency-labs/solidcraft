//! Straight through openings temporarily filled for a convex round, then cut again.
//!
//! Not upstream. Eligibility is a topology certificate: two inner rims on opposite
//! parallel planes, joined only by a closed band of square planes and cylinders.
//! No projection or area measurement decides whether a rim is a hole. Unsupported
//! curve kinds and any extra wall trim leave the original blend refusal in place.

use crate::blend::fill_past_rim::{
    exact_implicit_of, exact_ruling, frame_square_to, seen, Piece, Ruling,
};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::CurveKind;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::implicit::Implicit;
use crate::topology::{edge, face, loopuse, EdgeId, FaceId, LoopId};
use crate::{Brep, EntityRef, Kernel, Result, Vec3};

/// A certified void, from one support plane to the opposite plane.
#[derive(Debug, Clone)]
pub struct ThroughOpening {
    /// Origin and in-plane axes; their cross product points out of the support.
    pub frame: [Vec3; 3],
    /// Exact boundary, oriented counter-clockwise for extrusion.
    pub profile: Vec<Piece>,
    /// Extrusion limits along the frame normal.
    pub levels: [f64; 2],
    /// The complete band of original wall faces.
    pub walls: Vec<FaceId>,
    /// Both original rims, for carrying surviving edge attributes.
    pub rims: Vec<EdgeId>,
    /// Support and opposite plane face.
    pub supports: [FaceId; 2],
    /// Remapping tolerance, using the existing opening replay scale.
    pub tolerance: f64,
}

fn rim(b: &Brep, l: LoopId) -> Result<Option<Vec<EdgeId>>> {
    Ok(loopuse::loop_edges(b, l)?.into_iter().collect())
}

fn plane(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Vec3, Vec3)>> {
    let Some(Implicit::Plane { origin, normal }) = exact_implicit_of(k, b, f)? else {
        return Ok(None);
    };
    let Some(fu) = face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let sign = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    Ok(Some((origin, normal.unitize()? * sign)))
}

// Comparisons of definitions allow only arithmetic roundoff, not modelling tolerance.
fn parallel(a: Vec3, b: Vec3) -> bool {
    a.cross(b).length() <= 64.0 * f64::EPSILON
}

/// How far apart, relative to the size of the numbers, two readings of one surface may be: the
/// column's walls are extruded from the rim, so they carry that arithmetic's roundoff.
const ALIKE: f64 = 1e-9;

/// Whether `a` and `b` are one plane or one cylinder, read twice.
fn same(a: &Implicit, b: &Implicit) -> bool {
    let alike = |a: Vec3, b: Vec3| a.cross(b).length() <= ALIKE;
    match (a, b) {
        (
            Implicit::Plane {
                origin: a,
                normal: n,
            },
            Implicit::Plane {
                origin: b,
                normal: m,
            },
        ) => alike(*n, *m) && (*a - *b).dot(*n).abs() <= ALIKE * (1.0 + a.length() + b.length()),
        (
            Implicit::Cone {
                origin: a,
                axis: n,
                radius: r,
                tan_angle: t,
            },
            Implicit::Cone {
                origin: b,
                axis: m,
                radius: s,
                tan_angle: u,
            },
        ) => {
            *t == 0.0
                && *u == 0.0
                && alike(*n, *m)
                && (*a - *b).cross(*n).length() <= ALIKE * (1.0 + a.length() + b.length())
                && (*r - *s).abs() <= ALIKE * (1.0 + r.abs() + s.abs())
        }
        _ => false,
    }
}

fn profile(k: &Kernel, b: &Brep, l: LoopId, frame: &[Vec3; 3]) -> Result<Option<Vec<Piece>>> {
    let mut pieces = Vec::new();
    for u in loopuse::loop_edgeuses(b, l)? {
        let Some(e) = crate::topology::edgeuse::p1::edge(b, u)? else {
            return Ok(None);
        };
        let Some(c) = b.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        let ivl = b.edge(e)?.interval;
        let reversed = crate::topology::edgeuse::p1::orientation(b, u)? != OrientType::Same;
        let (t0, t1) = if reversed {
            (ivl.max(), ivl.min())
        } else {
            (ivl.min(), ivl.max())
        };
        let a = seen(frame, c.evaluate_point(k, t0)?);
        let z = seen(frame, c.evaluate_point(k, t1)?);
        let p = match c.kind() {
            CurveKind::Line(_) => Piece::Line { a, b: z },
            CurveKind::Ellipse(c)
                if c.x_radius() == c.y_radius()
                    && parallel(c.position().z_axis(), frame[1].cross(frame[2])) =>
            {
                let center = seen(frame, c.position().origin());
                let start = crate::math::det::atan2(a[1] - center[1], a[0] - center[0]);
                let end = crate::math::det::atan2(z[1] - center[1], z[0] - center[0]);
                let positive = (c.position().z_axis().dot(frame[1].cross(frame[2])) > 0.0)
                    ^ c.inside_out()
                    ^ reversed;
                let full = edge::start_vertex(b, e)? == edge::end_vertex(b, e)?;
                let mut sweep = if full {
                    if positive {
                        std::f64::consts::TAU
                    } else {
                        -std::f64::consts::TAU
                    }
                } else {
                    end - start
                };
                if positive {
                    if sweep <= 0.0 {
                        sweep += std::f64::consts::TAU;
                    }
                } else if sweep >= 0.0 {
                    sweep -= std::f64::consts::TAU;
                }
                Piece::Arc {
                    center,
                    radius: c.x_radius(),
                    start,
                    sweep,
                }
            }
            _ => return Ok(None),
        };
        pieces.push(p);
    }
    // L is an inner loop of an outward-oriented plane: reverse it to describe
    // the column's filled region. No signed area is used for classification.
    let Some(lu) = loopuse::loop_loopuse(b, l)? else {
        return Ok(None);
    };
    let Some(primary_fu) = loopuse::faceuse(b, lu)? else {
        return Ok(None);
    };
    let Some(f) = loopuse::loop_face(b, l)? else {
        return Ok(None);
    };
    if face::p2::outer_faceuse(b, f)? == Some(primary_fu) {
        pieces.reverse();
        for p in &mut pieces {
            *p = match *p {
                Piece::Line { a, b } => Piece::Line { a: b, b: a },
                Piece::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => Piece::Arc {
                    center,
                    radius,
                    start: start + sweep,
                    sweep: -sweep,
                },
            };
        }
    }
    Ok(Some(pieces))
}

fn at(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    l: LoopId,
    picked: &[EdgeId],
) -> Result<Option<ThroughOpening>> {
    let Some((origin, n)) = plane(k, b, f)? else {
        return Ok(None);
    };
    let Some(edges) = rim(b, l)? else {
        return Ok(None);
    };
    if edges.is_empty() {
        return Ok(None);
    }
    let mut forbidden = Vec::new();
    for outer in face::p2::outer_loops(b, f)? {
        forbidden.extend(loopuse::loop_vertices(b, outer)?.into_iter().flatten());
    }
    for &e in picked {
        forbidden.extend(
            [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
                .into_iter()
                .flatten(),
        );
    }
    if loopuse::loop_vertices(b, l)?
        .into_iter()
        .flatten()
        .any(|v| forbidden.contains(&v))
    {
        return Ok(None);
    }
    let mut walls = Vec::new();
    for &e in &edges {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        let fs = edge::faces(b, e, None)?;
        let others: Vec<_> = fs.into_iter().filter(|g| *g != f).collect();
        let [w] = others.as_slice() else {
            return Ok(None);
        };
        let Some(r) = exact_ruling(k, b, *w)? else {
            return Ok(None);
        };
        let square = match r {
            Ruling::Plane { normal, .. } => normal.dot(n).abs() <= 64.0 * f64::EPSILON,
            Ruling::Axis { axis, .. } => parallel(axis, n),
        };
        if !square {
            return Ok(None);
        }
        if !walls.contains(w) {
            walls.push(*w);
        }
    }
    let mut far = Vec::new();
    let mut opposite = None;
    for &w in &walls {
        let ls = face::p2::loops(b, w, false, None)?;
        let cylinder = matches!(
            exact_implicit_of(k, b, w)?,
            Some(Implicit::Cone { tan_angle: 0.0, .. })
        );
        if ls.len() != 1 && !(cylinder && ls.len() == 2) {
            return Ok(None);
        }
        for e in face::p4::edges(b, w, None, false, None)? {
            if edges.contains(&e) {
                continue;
            }
            let adjacent = edge::faces(b, e, None)?;
            if adjacent.iter().all(|g| walls.contains(g)) {
                if ls.len() == 2 && adjacent.len() == 1 {
                    return Ok(None);
                }
                let Some(c) = b.edge(e)?.curve.as_ref() else {
                    return Ok(None);
                };
                let CurveKind::Line(line) = c.kind() else {
                    return Ok(None);
                };
                if !parallel(line.line_vector().unitize()?, n) {
                    return Ok(None);
                }
                continue;
            }
            let gs: Vec<_> = adjacent.into_iter().filter(|g| *g != w).collect();
            let [g] = gs.as_slice() else { return Ok(None) };
            let Some((o, m)) = plane(k, b, *g)? else {
                return Ok(None);
            };
            if !parallel(m, n) || m.dot(n) >= 0.0 || (o - origin).dot(n) >= 0.0 {
                return Ok(None);
            }
            if opposite.is_some_and(|h| h != *g) {
                return Ok(None);
            }
            opposite = Some(*g);
            if !far.contains(&e) {
                far.push(e);
            }
        }
    }
    let Some(g) = opposite else { return Ok(None) };
    let mut matched = false;
    for m in face::p2::loops(b, g, false, None)? {
        if loopuse::is_outer_loop(b, m)? {
            continue;
        }
        if let Some(es) = rim(b, m)? {
            if es.len() == far.len() && es.iter().all(|e| far.contains(e)) {
                matched = true;
                break;
            }
        }
    }
    if !matched {
        return Ok(None);
    }
    let Some((far_origin, _)) = plane(k, b, g)? else {
        return Ok(None);
    };
    let frame = frame_square_to(origin, n)?;
    let Some(profile) = profile(k, b, l, &frame)? else {
        return Ok(None);
    };
    let levels = [(far_origin - origin).dot(n), 0.0];
    let mut rims = edges;
    rims.extend(far);
    Ok(Some(ThroughOpening {
        frame,
        profile,
        levels,
        walls,
        rims,
        supports: [f, g],
        tolerance: 0.0,
    }))
}

/// Certify the complete straight wall bands of inner loops on both supports.
/// Reading remote inner loops is conservative: all are filled and cut back. A loop with no
/// such band is left alone. `None` where none has one.
/// # Errors
/// Propagates topology and exact surface recognition errors.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    radius: f64,
) -> Result<Option<Vec<ThroughOpening>>> {
    if picked.is_empty()
        || !(radius > 0.0 && radius.is_finite())
        || !crate::topology::brep::p2::is_manifold_solid(b)?
    {
        return Ok(None);
    }
    let mut supports = Vec::new();
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        let fs = edge::faces(b, e, None)?;
        if fs.len() != 2 {
            return Ok(None);
        }
        for f in fs {
            if plane(k, b, f)?.is_none() {
                return Ok(None);
            }
            if !supports.contains(&f) {
                supports.push(f);
            }
        }
    }
    let tolerance = crate::query::brep::calculate_bounding_box(
        k,
        &mut *b,
        crate::query::brep::BoundingBoxOptions::default(),
    )?
    .size()
    .length()
        * 1e-6;
    let mut out: Vec<ThroughOpening> = Vec::new();
    for f in supports {
        for l in face::p2::loops(b, f, false, None)? {
            if loopuse::is_outer_loop(b, l)? {
                continue;
            }
            // a boss, a blind or a tapered hole stays as it is: where the round reaches it,
            // the round on the filled part is refused as it was
            let Some(mut p) = at(k, b, f, l, picked)? else {
                continue;
            };
            p.tolerance = tolerance;
            if !out
                .iter()
                .any(|q| q.walls.iter().any(|w| p.walls.contains(w)))
            {
                out.push(p);
            }
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The faces of `b` whose surface is a plane or a cylinder, with that surface.
fn read_surfaces(k: &Kernel, b: &Brep) -> Result<Vec<(FaceId, Implicit)>> {
    let mut out = Vec::new();
    for &f in b.face_list() {
        if let Some(s) = exact_implicit_of(k, b, f)? {
            out.push((f, s));
        }
    }
    Ok(out)
}

/// Verify that filling took away the openings' walls and rims and nothing else: on each wall's
/// surface the walls are gone and as many other faces are left as before (a hole in line with
/// this one), and on each support's plane the same faces are left, each with its other loops.
/// A second face on that plane (a step level with the opening's far side) stays as it was.
/// # Errors
/// Propagates topology and exact recognition errors.
pub fn vanished(
    k: &Kernel,
    original: &Brep,
    filled: &Brep,
    plans: &[ThroughOpening],
) -> Result<bool> {
    let before = read_surfaces(k, original)?;
    let after = read_surfaces(k, filled)?;
    let of = |f: FaceId| before.iter().find(|(g, _)| *g == f).map(|(_, s)| s);
    for &w in plans.iter().flat_map(|p| &p.walls) {
        let Some(s) = of(w) else {
            return Ok(false);
        };
        let others = before
            .iter()
            .filter(|(f, t)| same(s, t) && !plans.iter().any(|p| p.walls.contains(f)))
            .count();
        if after.iter().filter(|(_, t)| same(s, t)).count() != others {
            return Ok(false);
        }
    }
    for &support in plans.iter().flat_map(|p| &p.supports) {
        let Some(s) = of(support) else {
            return Ok(false);
        };
        let mut expected = Vec::new();
        for (f, _) in before.iter().filter(|(_, t)| same(s, t)) {
            let removed = plans.iter().filter(|p| p.supports.contains(f)).count();
            let loops = face::p2::loops(original, *f, false, None)?.len();
            let Some(left) = loops.checked_sub(removed) else {
                return Ok(false);
            };
            expected.push(left);
        }
        let mut found = Vec::new();
        for (f, _) in after.iter().filter(|(_, t)| same(s, t)) {
            found.push(face::p2::loops(filled, *f, false, None)?.len());
        }
        expected.sort_unstable();
        found.sort_unstable();
        if expected != found {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Carry wall and boundary attributes onto a column before boolean replay.
/// # Errors
/// Propagates recognition and attribute-store errors.
pub fn inherit(k: &Kernel, source: &Brep, column: &mut Brep, p: &ThroughOpening) -> Result<bool> {
    for &w in &p.walls {
        let Some(s) = exact_implicit_of(k, source, w)? else {
            return Ok(false);
        };
        for &other in &p.walls {
            if other != w && exact_implicit_of(k, source, other)?.is_some_and(|t| same(&s, &t)) {
                return Ok(false);
            }
        }
        let mut found = 0;
        for f in column.face_list().to_vec() {
            if exact_implicit_of(k, column, f)?.is_some_and(|t| same(&s, &t)) {
                for (_, a) in source.entity_attributes(EntityRef::Face(w)) {
                    column.add_attribute(EntityRef::Face(f), a.make_copy())?;
                }
                found += 1;
            }
        }
        if found != 1 {
            return Ok(false);
        }
    }
    let mut edges = p.rims.clone();
    for &w in &p.walls {
        for e in face::p4::edges(source, w, None, false, None)? {
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
    }
    for e in edges {
        if source.entity_attributes(EntityRef::Edge(e)).is_empty() {
            continue;
        }
        let adjacent = edge::faces(source, e, None)?;
        let mut on_same_faces = Vec::new();
        for d in column.edge_list().to_vec() {
            if between_same_faces(k, (source, &adjacent), (column, d))? {
                on_same_faces.push(d);
            }
        }
        // two pieces of one cylinder can meet along two lines: the ends tell them apart
        if on_same_faces.len() > 1 {
            let ends = end_points(source, e)?;
            let mut there = Vec::new();
            for d in on_same_faces {
                if let (Some([a, z]), Some([q, r])) = (ends, end_points(column, d)?) {
                    let near = |a: Vec3, b: Vec3| (a - b).length() <= p.tolerance;
                    if (near(a, q) && near(z, r)) || (near(a, r) && near(z, q)) {
                        there.push(d);
                    }
                }
            }
            on_same_faces = there;
        }
        let [d] = on_same_faces.as_slice() else {
            return Ok(false);
        };
        for (_, a) in source.entity_attributes(EntityRef::Edge(e)) {
            column.add_attribute(EntityRef::Edge(*d), a.make_copy())?;
        }
    }
    Ok(true)
}

/// Whether edge `d` of the column lies between faces on the surfaces of `adjacent`, an edge's
/// faces on the part.
fn between_same_faces(
    k: &Kernel,
    (source, adjacent): (&Brep, &[FaceId]),
    (column, d): (&Brep, EdgeId),
) -> Result<bool> {
    let there = edge::faces(column, d, None)?;
    if adjacent.len() != there.len() {
        return Ok(false);
    }
    for &f in adjacent {
        let Some(s) = exact_implicit_of(k, source, f)? else {
            return Ok(false);
        };
        let mut found = false;
        for &g in &there {
            found |= exact_implicit_of(k, column, g)?.is_some_and(|t| same(&s, &t));
        }
        if !found {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The points of an edge's two vertices.
fn end_points(b: &Brep, e: EdgeId) -> Result<Option<[Vec3; 2]>> {
    let (Some(a), Some(z)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    Ok(Some([
        crate::topology::vertex::point(b, a)?,
        crate::topology::vertex::point(b, z)?,
    ]))
}
