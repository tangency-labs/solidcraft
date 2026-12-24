//! Not in the fork: a stretch whose pieces move by different translations.
//!
//! The rigid stretch ([`super::plan`]) moves the face and every round hanging on it by one
//! translation `t`, and refuses where a face round them changes under `t`. An end of a block
//! whose top is turned across it is such a face: moving the end out along its normal, the
//! rounds of its top rim must follow the turned top, along the slope, while its bottom
//! moves straight out; the turned top itself, and the rounds along the slope, stay.
//!
//! Each face, edge and vertex `x` near the moved face gets its own translation `t_x`. A
//! plane slides along itself and a cylinder along its axis: those directions are the
//! face's slides `S(f)`, and a line edge's slides are its direction; any other surface or
//! curve has none. The translations keep the body together where:
//! - an edge on a face moves onto the face moved: `t_e - t_f` in `S(f)`;
//! - a vertex on a face or an edge moves onto it: `t_v - t_f` in `S(f)`, `t_v - t_e` in
//!   `S(e)`;
//! - the moved face moves as asked: `t_F - t` in `S(F)`.
//!
//! The faces round the rounds stay (`t = 0`). These conditions are linear; the
//! translations are their least solution (each piece moves as little as it can), found
//! from the normal equations by LU decomposition (`least_solution`), and used only where
//! it meets every condition. Each surface is then its own surface translated, so every
//! tangency and every edge angle is kept; a line edge whose ends move differently grows
//! or shrinks along itself, and the faces it lies on are extended along it exactly. The
//! topology is unchanged, and the result is checked a valid closed solid.

use super::super::{face_across, face_edges};
use super::{grow_toward, hangs_on, retrim_and_check, slip_across, SLIP, TANGENCY_TOL_DEG};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::matrix::Matrix;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::surface::surface::p2::SurfaceKind;
use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The most translations one solve takes (three unknowns each, within the dense
/// solver's size).
const MAX_PIECES: usize = 330;

/// What a stretch in pieces moves: found by [`plan`], applied by [`apply`].
#[derive(Debug)]
pub(crate) struct Pieces {
    /// The faces whose surfaces move, each by its translation.
    faces: Vec<(FaceId, Vec3)>,
    /// The vertices that move, each by its translation.
    vertices: Vec<(VertexId, Vec3)>,
    /// The line edges made again between their ends as moved.
    lines: Vec<EdgeId>,
    /// The other edges whose curves move, each by its translation.
    curves: Vec<(EdgeId, Vec3)>,
    /// The faces whose surfaces are extended, each for its vertices moving along it so.
    grow: Vec<(FaceId, Vec3)>,
    /// The faces whose trims are made again.
    retrim: Vec<FaceId>,
}

/// An orthonormal basis of the directions `v` span.
fn orthonormal(v: &[Vec3]) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for &d in v {
        let mut d = d;
        for &o in &out {
            d = d - o * d.dot(o);
        }
        if d.length() > 1e-9 {
            if let Ok(d) = d.unitize() {
                out.push(d);
            }
        }
    }
    out
}

/// An orthonormal basis of the directions square to the orthonormal `s`.
fn across(s: &[Vec3]) -> Vec<Vec3> {
    match s {
        [] => vec![Vec3::X, Vec3::Y, Vec3::Z],
        [a] => {
            // the axis least along `a`
            let e = [Vec3::X, Vec3::Y, Vec3::Z]
                .into_iter()
                .fold((Vec3::X, f64::INFINITY), |best, e| {
                    let d = e.dot(*a).abs();
                    if d < best.1 {
                        (e, d)
                    } else {
                        best
                    }
                })
                .0;
            orthonormal(&[a.cross(e), a.cross(a.cross(e))])
        }
        [a, c] => orthonormal(&[a.cross(*c)]),
        _ => Vec::new(),
    }
}

/// The directions the face `f`'s surface slides along onto itself: a plane's two, a
/// cylinder's axis, none for any other surface.
///
/// # Errors
///
/// Those of the face's surface lookup.
fn face_slides(b: &Brep, f: FaceId) -> Result<Vec<Vec3>> {
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(Vec::new());
    };
    Ok(match surface.kind() {
        SurfaceKind::Plane(p) => {
            let p = p.position();
            orthonormal(&[p.x_axis(), p.y_axis()])
        }
        SurfaceKind::Cone(c) if c.cylinder || c.semi_angle_deg == 0.0 => {
            orthonormal(&[c.rev.position.z_axis()])
        }
        _ => Vec::new(),
    })
}

/// The direction the edge `e`'s curve slides along onto itself: a line's, none for any
/// other curve.
///
/// # Errors
///
/// Those of the linearity test.
fn edge_slides(k: &Kernel, b: &Brep, e: EdgeId, tol: f64) -> Result<Vec<Vec3>> {
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(Vec::new());
    };
    let linear = curve.is_linear(k, tol, false)?;
    Ok(if linear.linear {
        orthonormal(&[linear.line_tangent])
    } else {
        Vec::new()
    })
}

/// Whether the face `f` is flat.
///
/// # Errors
///
/// Those of the face's surface lookup.
fn is_plane(b: &Brep, f: FaceId) -> Result<bool> {
    Ok(matches!(
        crate::topology::face::p2::surface(b, f)?.map(crate::surface::surface::Surface::kind),
        Some(SurfaceKind::Plane(_))
    ))
}

/// One linear condition on the translations: `sum(coefficient * unknown) = rhs`.
struct Row {
    terms: Vec<(usize, f64)>,
    rhs: f64,
}

/// The conditions `n . (t_a - t_b) = n . c` for each `n` across `slides`, `a` and `b`
/// the first unknowns of their translations (`None`: a translation that is zero).
fn keep_on(rows: &mut Vec<Row>, a: Option<usize>, b: Option<usize>, slides: &[Vec3], c: Vec3) {
    for n in across(slides) {
        let mut terms = Vec::new();
        for (i, x) in [n.x, n.y, n.z].into_iter().enumerate() {
            if let Some(a) = a {
                terms.push((a + i, x));
            }
            if let Some(b) = b {
                terms.push((b + i, -x));
            }
        }
        rows.push(Row {
            terms,
            rhs: n.dot(c),
        });
    }
}

/// The least solution of the conditions `rows` on `n` unknowns, by the normal equations
/// `(AᵀA + εI) x = Aᵀ rhs` (`ε` a 1e-12 part of their largest diagonal, which keeps the
/// directions no condition fixes at zero), solved by LU decomposition and refined three
/// times on the residual. `None` where the decomposition fails.
///
/// # Errors
///
/// Those of the matrix's construction.
fn least_solution(rows: &[Row], n: usize) -> Result<Option<Vec<f64>>> {
    let mut normal = Matrix::try_new(n, n)?;
    for row in rows {
        for &(i, a) in &row.terms {
            for &(j, c) in &row.terms {
                normal.add_to(i, j, a * c)?;
            }
        }
    }
    let mut largest: f64 = 0.0;
    for i in 0..n {
        largest = largest.max(normal.at(i, i)?);
    }
    if !(largest.is_finite() && largest > 0.0) {
        return Ok(None);
    }
    for i in 0..n {
        normal.add_to(i, i, largest * 1e-12)?;
    }
    let Ok(lu) = normal.lu_decompose() else {
        return Ok(None);
    };
    let mut x = vec![0.0; n];
    for _ in 0..4 {
        // Aᵀ (rhs - A x)
        let mut g = vec![0.0; n];
        for row in rows {
            let mut r = row.rhs;
            for &(c, a) in &row.terms {
                r -= a * x.get(c).copied().unwrap_or(0.0);
            }
            for &(c, a) in &row.terms {
                if let Some(gc) = g.get_mut(c) {
                    *gc += a * r;
                }
            }
        }
        let Ok(dx) = normal.solve_with_lu(&lu.index, &g) else {
            return Ok(None);
        };
        for (xi, d) in x.iter_mut().zip(dx) {
            *xi += d;
        }
    }
    Ok(Some(x))
}

/// [`plan`], where any failure of it but a cancel or an unported call is `None`: the
/// stretch in pieces is only tried for a move that refuses otherwise, and its planning
/// must never turn a move that builds into a refusal.
///
/// # Errors
///
/// An unported or cancelled call of [`plan`].
pub(crate) fn try_plan(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    t: Vec3,
    tol: f64,
) -> Result<Option<Pieces>> {
    match plan(k, b, face, t, tol) {
        Ok(pieces) => Ok(pieces),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The stretch in pieces that moves the face `face` by `t` with the rounds hanging on it,
/// or `None` where none applies: nothing hangs on the face, the conditions have no
/// solution, or a line edge would shrink to nothing or turn over.
///
/// # Errors
///
/// Those of the topology and geometry queries and of the decomposition.
fn plan(k: &Kernel, b: &mut Brep, face: FaceId, t: Vec3, tol: f64) -> Result<Option<Pieces>> {
    let Ok(motion) = FaceMotion::new(t, Vec3::ZERO, Vec3::Z, 0.0) else {
        return Ok(None);
    };
    // whether a face's surface changes under the translation (`None`: not decided)
    let changes = |b: &Brep, f: FaceId| -> Result<Option<bool>> {
        if let Some(slips) = slip_across(b, f, t)? {
            return Ok(Some(slips > SLIP * tol));
        }
        match transformed_face_surface(k, b, f, &motion) {
            Ok(moved) => Ok(Some(moved.is_some())),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    if changes(b, face)? != Some(true) {
        return Ok(None);
    }
    // the cap: from the face across tangent edges, to the rounds and corner patches the
    // translation changes; every flat face stays where it is
    let mut cap = vec![face];
    let mut i = 0;
    while let Some(&f) = cap.get(i) {
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                continue;
            };
            if cap.contains(&g)
                || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?
                || is_plane(b, g)?
            {
                continue;
            }
            if changes(b, g)? == Some(true) && hangs_on(k, b, g, tol, &changes)? {
                cap.push(g);
            }
        }
        i += 1;
    }
    if cap.len() < 2 {
        return Ok(None);
    }
    let mut vertices: Vec<VertexId> = Vec::new();
    for &f in &cap {
        for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            if !vertices.contains(&v) {
                vertices.push(v);
            }
        }
    }
    // the faces with a vertex on the cap, and their vertices
    let mut touching: Vec<(FaceId, Vec<VertexId>)> = Vec::new();
    for f in b.face_list().to_vec() {
        let on = crate::topology::face::p4::vertices(b, f, None, false, None)?;
        if cap.contains(&f) || on.iter().any(|v| vertices.contains(v)) {
            touching.push((f, on));
        }
    }
    // the edges with an end on the cap
    let mut edges: Vec<EdgeId> = Vec::new();
    for (f, _) in &touching {
        for e in face_edges(b, *f)? {
            if edges.contains(&e) {
                continue;
            }
            let (s, u) = edge::start_end_vertices(b, e)?;
            if [s, u].into_iter().flatten().any(|v| vertices.contains(&v)) {
                edges.push(e);
            }
        }
    }
    let count = cap.len() + edges.len() + vertices.len();
    if count > MAX_PIECES {
        return Ok(None);
    }
    let face_at = |f: FaceId| cap.iter().position(|&x| x == f).map(|i| 3 * i);
    let edge_at = |e: EdgeId| {
        edges
            .iter()
            .position(|&x| x == e)
            .map(|i| 3 * (cap.len() + i))
    };
    let vertex_at = |v: VertexId| {
        vertices
            .iter()
            .position(|&x| x == v)
            .map(|i| 3 * (cap.len() + edges.len() + i))
    };
    let mut slides: Vec<(FaceId, Vec<Vec3>)> = Vec::new();
    for (f, _) in &touching {
        slides.push((*f, face_slides(b, *f)?));
    }
    let slides_of = |f: FaceId| -> Vec<Vec3> {
        slides
            .iter()
            .find(|(x, _)| *x == f)
            .map(|(_, s)| s.clone())
            .unwrap_or_default()
    };
    let mut rows = Vec::new();
    keep_on(&mut rows, face_at(face), None, &slides_of(face), t);
    for &e in &edges {
        for f in edge::faces(b, e, None)? {
            keep_on(&mut rows, edge_at(e), face_at(f), &slides_of(f), Vec3::ZERO);
        }
    }
    for &v in &vertices {
        for (f, on) in &touching {
            if on.contains(&v) {
                keep_on(
                    &mut rows,
                    vertex_at(v),
                    face_at(*f),
                    &slides_of(*f),
                    Vec3::ZERO,
                );
            }
        }
        for &e in &edges {
            let (s, u) = edge::start_end_vertices(b, e)?;
            if s == Some(v) || u == Some(v) {
                let along = edge_slides(k, b, e, tol)?;
                keep_on(&mut rows, vertex_at(v), edge_at(e), &along, Vec3::ZERO);
            }
        }
    }
    // the least translations meeting the conditions
    let Some(x) = least_solution(&rows, 3 * count)? else {
        return Ok(None);
    };
    let close = SLIP * tol;
    for row in &rows {
        let mut sum = -row.rhs;
        for &(c, coefficient) in &row.terms {
            sum += coefficient * x.get(c).copied().unwrap_or(f64::NAN);
        }
        if sum.is_nan() || sum.abs() > close {
            return Ok(None);
        }
    }
    let at = |i: Option<usize>| match i {
        Some(i) => match (x.get(i), x.get(i + 1), x.get(i + 2)) {
            (Some(&a), Some(&b), Some(&c)) => Vec3::new(a, b, c),
            _ => Vec3::ZERO,
        },
        None => Vec3::ZERO,
    };
    let small = |d: Vec3| d.length() <= close;
    // each face's translation less its slides along itself
    let mut moved_faces = Vec::new();
    let face_move = |f: FaceId| {
        let mut d = at(face_at(f));
        for s in slides_of(f) {
            d = d - s * d.dot(s);
        }
        if small(d) {
            Vec3::ZERO
        } else {
            d
        }
    };
    for &f in &cap {
        let d = face_move(f);
        if !small(d) {
            moved_faces.push((f, d));
        }
    }
    if moved_faces.is_empty() {
        return Ok(None);
    }
    let vertex_move = |v: VertexId| {
        let d = at(vertex_at(v));
        if small(d) {
            Vec3::ZERO
        } else {
            d
        }
    };
    let moved_vertices: Vec<(VertexId, Vec3)> = vertices
        .iter()
        .map(|&v| (v, vertex_move(v)))
        .filter(|&(_, d)| !small(d))
        .collect();
    let mut lines = Vec::new();
    let mut curves = Vec::new();
    for &e in &edges {
        let (Some(s), Some(u)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        let (ds, du) = (vertex_move(s), vertex_move(u));
        if small(ds) && small(du) {
            continue;
        }
        if !edge_slides(k, b, e, tol)?.is_empty() && s != u {
            let (ps, pu) = (vertex::point(b, s)?, vertex::point(b, u)?);
            let (chord, after) = (pu - ps, (pu + du) - (ps + ds));
            if after.dot(chord) <= 0.0 || after.length() <= 10.0 * tol {
                return Ok(None);
            }
            lines.push(e);
        } else {
            let de = at(edge_at(e));
            if !(small(ds - de) && small(du - de)) {
                return Ok(None);
            }
            curves.push((e, de));
        }
    }
    // each face extended for its vertices moving along it
    let mut grow: Vec<(FaceId, Vec3)> = Vec::new();
    for (f, on) in &touching {
        let df = face_move(*f);
        for &v in on {
            let r = vertex_move(v) - df;
            if small(r) {
                continue;
            }
            let Ok(dir) = r.unitize() else {
                continue;
            };
            match grow
                .iter_mut()
                .find(|(g, d)| g == f && d.unitize().is_ok_and(|d| d.cross(dir).length() < 1e-9))
            {
                Some((_, d)) => {
                    if r.length() > d.length() {
                        *d = dir * r.length();
                    }
                }
                None => grow.push((*f, r)),
            }
        }
    }
    Ok(Some(Pieces {
        faces: moved_faces,
        vertices: moved_vertices,
        lines,
        curves,
        grow,
        retrim: touching.into_iter().map(|(f, _)| f).collect(),
    }))
}

/// `pieces` applied to `b`: the faces extended, the surfaces, vertices and curves moved,
/// the line edges made again between their ends, the trims made again, and the result
/// checked a valid closed solid. Returns whether it was; on `false` or an error the B-rep
/// is half edited: run it under [`Brep::with_rollback`].
///
/// # Errors
///
/// Those of the geometry transforms, the extensions, the trims and the validity check.
pub(crate) fn apply(k: &mut Kernel, b: &mut Brep, pieces: &Pieces) -> Result<bool> {
    for &(f, r) in &pieces.grow {
        if !grow_toward(k, b, f, r)? {
            return Ok(false);
        }
    }
    for &(v, d) in &pieces.vertices {
        let p = b.vertex(v)?.point;
        b.vertex_mut(v)?.point = p + d;
    }
    for &(e, d) in &pieces.curves {
        let mut placement = Axis2Placement::IDENTITY;
        placement.translate(d);
        if let Some(curve) = b.edge_mut(e)?.curve.as_mut() {
            curve.transform(k, &placement, None)?;
        }
    }
    for &(f, d) in &pieces.faces {
        let mut placement = Axis2Placement::IDENTITY;
        placement.translate(d);
        let Some(surface) = b.face_mut(f)?.surface.as_mut() else {
            return Ok(false);
        };
        surface.transform(k, &placement, None)?;
    }
    for &e in &pieces.lines {
        let (Some(s), Some(u)) = edge::start_end_vertices(b, e)? else {
            return Ok(false);
        };
        let line = Line::create_line_segment(3, vertex::point(b, s)?, vertex::point(b, u)?, None)?;
        let owner = b.edge(e)?.curve.as_ref().and_then(Curve::owner);
        let mut curve = Curve::from(line);
        curve.set_owner(owner, None);
        // the edge's tolerance on its curve, as the B-rep keeps it
        curve.set_owner_zone_tol_3d(Some(b.edge(e)?.tolerance));
        b.edge_mut(e)?.curve = Some(curve);
        edge::set_interval(b, e, &Extent1d::from_min_max(0.0, 1.0))?;
    }
    if !retrim_and_check(k, b, &pieces.retrim)? {
        return Ok(false);
    }
    // (solidcraft#34093) the faces that moved or grew, tested as a rigid stretch's are
    let mut reaching: Vec<FaceId> = pieces.faces.iter().map(|&(f, _)| f).collect();
    for &(f, _) in &pieces.grow {
        if !reaching.contains(&f) {
            reaching.push(f);
        }
    }
    Ok(!crate::offset::offset_executive::breakthrough::faces_break_through(k, b, &reaching)?)
}
