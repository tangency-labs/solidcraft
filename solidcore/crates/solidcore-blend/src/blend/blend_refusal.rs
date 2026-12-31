//! A blend refused on its edges or corners, as data ([`BlendRefusal`], carried by
//! [`crate::SolidError::BlendRefused`]), and the queries the refusals rest on: the tangent
//! chain of edges ([`tangent_chain`], [`chains_among`]), the edge a blended edge runs on into
//! ([`continuation`]), a round too small to change the part or to build ([`round_too_small`]),
//! an end where a chord round flattens out ([`chord_round_at_tangent_end`]),
//! a variable round of a closed edge whose law ends at another radius ([`law_ends_apart`])
//! or has a corner where the edge closes ([`law_corner_where_it_closes`])
//! and a chamfer's or weld bead's setback below the body's resolution
//! ([`setback_below_resolution`]).
//!
//! Not upstream (solidcore's). The chain follows the blend corner's own test of an edge
//! running on tangentially at a vertex ([`continuing_edges`], the fork's
//! `EndAtSmoothVertex`), and an edge has a blend where it has a blend edge use
//! ([`edge::blend_edgeuse_or_why`]). No recursion.

use std::collections::{HashMap, HashSet};

use crate::blend::blend_corner::end::continuing_edges;
use crate::blend::fillet_executive::p1::{is_radius_supported, SUPPORTED_TOLERANCES};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::fillet_standard_solver::p1::{FilletLaw, FilletLawKind};
use crate::error::blend::BlendFailure;
use crate::math::det;
use crate::math::{rad_to_deg, Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, face, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};
use crate::{EntityRef, Kernel, Result, SolidError};

pub use crate::error::blend::{
    BlendRefusal, SetbackTooLongWhy, SetbackTooShortWhy, SetbackUncertifiedWhy,
};
pub use crate::topology::edge::NotBlendable;

const OP: &str = "blend::blend_refusal";

/// The stations along an edge (fractions of its interval) where [`round_too_small`] takes
/// the faces' turn: [`crate::topology::edgeuse::p2::is_tangent_sector`]'s, the kernel's
/// tangency test of an edge.
const STATIONS: [f64; 5] = [0.34, 0.78, 0.55, 0.12, 0.93];

/// The edge uses round `vertex`, one per manifold edge there (its primary edge use).
fn edgeuses_round(b: &Brep, vertex: VertexId) -> Result<Vec<EdgeuseId>> {
    let mut out = Vec::new();
    for e in vertex::edges(b, vertex, None)? {
        if !edge::is_manifold(b, e)? {
            continue;
        }
        if let Some(eu) = edge::primary_edgeuse(b, e)? {
            out.push(eu);
        }
    }
    Ok(out)
}

/// The edges `e` runs on into, tangentially and of its convexity, at each of its vertices
/// (each with the vertex), within `tangency` radians; none for an edge without a blend
/// edge use. `run_out`: leave out an edge a blend of `e` run on would run out of the part
/// along, as the End does ([`continuing_edges`]); a tangent chain keeps it.
fn runs_on_into(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    tangency: f64,
    run_out: bool,
) -> Result<Vec<(VertexId, EdgeId)>> {
    let mut out = Vec::new();
    let Some(fil_eu) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(out);
    };
    let start = edge::start_vertex(b, e)?;
    let end = edge::end_vertex(b, e)?.filter(|&v| Some(v) != start); // a closed edge's one
    for v in [start, end].into_iter().flatten() {
        let round = edgeuses_round(b, v)?;
        let found = continuing_edges(
            k,
            b,
            v,
            fil_eu,
            &round,
            rad_to_deg(tangency),
            &[],
            false,
            run_out,
        )?;
        out.extend(found.into_iter().map(|f| (v, f)));
    }
    Ok(out)
}

struct ChainDsu {
    parent: Vec<usize>,
    size: Vec<usize>,
    label: Vec<usize>,
}

impl ChainDsu {
    fn new(len: usize) -> Self {
        Self {
            parent: (0..len).collect(),
            size: vec![1; len],
            label: (0..len).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while let Some(&p) = self.parent.get(x) {
            if p == x {
                break;
            }
            let gp = self.parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.parent.get_mut(x) {
                *slot = gp;
            }
            x = gp;
        }
        x
    }

    fn union_keep_first(&mut self, i: usize, j: usize) {
        let ri = self.find(i);
        let rj = self.find(j);
        if ri == rj {
            return;
        }
        let Some(&keep) = self.label.get(ri) else {
            return;
        };
        let si = self.size.get(ri).copied().unwrap_or(1);
        let sj = self.size.get(rj).copied().unwrap_or(1);
        let (big, small) = if si >= sj { (ri, rj) } else { (rj, ri) };
        if let Some(p) = self.parent.get_mut(small) {
            *p = big;
        }
        if let Some(s) = self.size.get_mut(big) {
            *s = si + sj;
        }
        if let Some(l) = self.label.get_mut(big) {
            *l = keep;
        }
    }

    fn finish(mut self) -> Vec<usize> {
        let n = self.parent.len();
        (0..n)
            .map(|i| {
                let r = self.find(i);
                self.label.get(r).copied().unwrap_or(i)
            })
            .collect()
    }
}

/// Which tangent chain among `edges` each of them is on: one number per edge, the same for
/// two edges exactly when a run of edges of `edges` joins them, each running on into the next
/// at a vertex as in [`tangent_chain`] (an edge not in `edges` joins nothing). A closed
/// rim's arcs are one chain.
///
/// # Errors
/// Those of [`edge::blend_edgeuse`] and [`continuing_edges`].
pub fn chains_among(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency: f64,
) -> Result<Vec<usize>> {
    let mut dsu = ChainDsu::new(edges.len());
    let mut ends: Vec<[Option<VertexId>; 2]> = Vec::new();
    let mut vertex_counts: HashMap<VertexId, usize> = HashMap::new();
    let mut edge_index: HashMap<EdgeId, usize> = HashMap::with_capacity(edges.len());
    for (i, &e) in edges.iter().enumerate() {
        edge_index.entry(e).or_insert(i);
        let pair = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        if let Some(v) = pair[0] {
            *vertex_counts.entry(v).or_insert(0) += 1;
        }
        if let Some(v) = pair[1] {
            if pair[1] != pair[0] {
                *vertex_counts.entry(v).or_insert(0) += 1;
            }
        }
        ends.push(pair);
    }
    for (i, &e) in edges.iter().enumerate() {
        // only an edge sharing a vertex with another of them can run on into it
        let shares = ends
            .get(i)
            .into_iter()
            .flatten()
            .flatten()
            .any(|v| vertex_counts.get(v).copied().unwrap_or(0) > 1);
        if !shares {
            continue;
        }
        for (_, f) in runs_on_into(k, b, e, tangency, false)? {
            let Some(&j) = edge_index.get(&f) else {
                continue;
            };
            dsu.union_keep_first(i, j);
        }
    }
    Ok(dsu.finish())
}

/// Which of `edges` only touch each other at a corner ([`corner_touches`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CornerTouches {
    /// The pairs that touch, each by its places in the edges asked.
    pub pairs: Vec<[usize; 2]>,
    /// A place that stands for each edge's group, the same for all of it: the edges joined to
    /// it, one after the other, by a face that two of them share at a common end.
    pub group: Vec<usize>,
}

/// The pairs of `edges` that end at one vertex, share no face and do not run on into each other
/// there within `tangency` radians (opposite edges of a corner of four), and the groups their
/// blends must be built in. The blends of such a pair have no wall in common. Two edges with a
/// common end and a face between them are of one group: their blends meet on that face.
///
/// `sides`, where it is not empty, says of each edge whether it is an inside one. An inside and an
/// outside edge at one vertex are then a pair whatever they share: an inside edge that runs
/// straight on into the outside edge above it has one wall in common with it, and their blends lie
/// on opposite sides of that wall, one above the vertex and one below it.
///
/// # Errors
/// The kernel's, reading the edges' ends, faces and end tangents.
pub fn corner_touches(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    tangency: f64,
    sides: &[bool],
) -> Result<CornerTouches> {
    let mut at: HashMap<VertexId, Vec<usize>> = HashMap::new();
    let mut faces = Vec::new();
    for (i, &e) in edges.iter().enumerate() {
        faces.push(edge::faces(b, e, None)?);
        let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
        for v in start.into_iter().chain(end.filter(|_| end != start)) {
            at.entry(v).or_default().push(i);
        }
    }
    let mut dsu = ChainDsu::new(edges.len());
    let mut pairs = Vec::new();
    for (&v, here) in &at {
        for (n, &i) in here.iter().enumerate() {
            for &j in here.iter().skip(n + 1) {
                let (Some(&e), Some(&f), Some(fe), Some(ff)) =
                    (edges.get(i), edges.get(j), faces.get(i), faces.get(j))
                else {
                    continue;
                };
                let one_side = sides.get(i) == sides.get(j);
                if one_side
                    && (fe.iter().any(|x| ff.contains(x))
                        || vertex::are_edges_tangent(k, b, v, e, f, rad_to_deg(tangency))?)
                {
                    dsu.union_keep_first(i, j);
                } else {
                    pairs.push([i, j]);
                }
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    Ok(CornerTouches {
        pairs,
        group: dsu.finish(),
    })
}

/// The inside (concave) blends that go before the others ([`inside_beside_outside`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsideFirst {
    /// Whether each edge asked is one of them.
    pub first: Vec<bool>,
    /// The pairs of the other edges that meet where one of them ends, each by its places in the
    /// edges asked: at a vertex of three edges, all asked. Once the inside blend stands, its end
    /// lies between the two ([`rim_between`]).
    pub rims: Vec<[usize; 2]>,
}

/// Which of `edges` are inside edges whose blends go before the others: at a vertex of four
/// edges, one of them lies next to an outside edge of `edges` (a face there holds both). The
/// blend of the inside edge fills beside that face and the outside one's cuts into it, so the two
/// have no crossing. The whole chain of such an edge goes with it ([`chains_among`], within
/// `tangency` radians). `None` where there is no such vertex.
///
/// # Errors
/// Those of [`chains_among`]; the kernel's, reading the edges' ends, faces and convexity.
pub fn inside_beside_outside(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency: f64,
) -> Result<Option<InsideFirst>> {
    let mut at: HashMap<VertexId, Vec<usize>> = HashMap::new();
    let (mut faces, mut inside) = (Vec::new(), Vec::new());
    for (i, &e) in edges.iter().enumerate() {
        faces.push(edge::faces(b, e, None)?);
        inside.push(is_concave_edge(k, b, e)?);
        let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
        for v in start.into_iter().chain(end.filter(|_| end != start)) {
            at.entry(v).or_default().push(i);
        }
    }
    let is_inside = |i: usize| inside.get(i).copied().unwrap_or(false);
    let beside = |i: usize, j: usize| match (faces.get(i), faces.get(j)) {
        (Some(own), Some(other)) => own.iter().any(|f| other.contains(f)),
        _ => false,
    };
    let mut seeds = HashSet::new();
    for (&v, here) in &at {
        let mut found = Vec::new();
        for &i in here {
            if is_inside(i) && here.iter().any(|&j| !is_inside(j) && beside(i, j)) {
                found.push(i);
            }
        }
        if !found.is_empty() && vertex::edges(b, v, None)?.len() == 4 {
            seeds.extend(found);
        }
    }
    if seeds.is_empty() {
        return Ok(None);
    }
    let chains = chains_among(k, b, edges, tangency)?;
    let of_first: HashSet<usize> = seeds
        .iter()
        .filter_map(|&i| chains.get(i).copied())
        .collect();
    let first: Vec<bool> = chains.iter().map(|c| of_first.contains(c)).collect();
    let goes_first = |i: usize| first.get(i).copied().unwrap_or(false);
    let mut rims = Vec::new();
    for (&v, here) in &at {
        let others: Vec<usize> = here.iter().copied().filter(|&i| !goes_first(i)).collect();
        if let (3, &[i, j]) = (here.len(), others.as_slice()) {
            if beside(i, j) && vertex::edges(b, v, None)?.len() == 3 {
                rims.push([i, j]);
            }
        }
    }
    rims.sort_unstable();
    Ok(Some(InsideFirst { first, rims }))
}

/// The edge of a blend's end that carries on a rim: it joins an end of `e` to an end of `f`, two
/// edges of one face that met before that blend cut across their corner, along that face. `None`
/// where they still meet, or where no one edge joins them.
///
/// # Errors
/// The kernel's, reading the edges' ends and faces.
pub fn rim_between(b: &Brep, e: EdgeId, f: EdgeId) -> Result<Option<EdgeId>> {
    let of_f = [edge::start_vertex(b, f)?, edge::end_vertex(b, f)?];
    let on = edge::faces(b, f, None)?;
    let mut found = None;
    for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
        .into_iter()
        .flatten()
    {
        if of_f.contains(&Some(v)) {
            return Ok(None);
        }
        for face in edge::faces(b, e, None)? {
            if !on.contains(&face) {
                continue;
            }
            for g in vertex::edges(b, v, Some(face))? {
                let ends = [edge::start_vertex(b, g)?, edge::end_vertex(b, g)?];
                if g == e || g == f || !ends.iter().flatten().any(|w| of_f.contains(&Some(*w))) {
                    continue;
                }
                if found.is_some_and(|h| h != g) {
                    return Ok(None);
                }
                found = Some(g);
            }
        }
    }
    Ok(found)
}

/// The tangent chain of `edges`: `edges` (each once, in order), then every edge with a
/// blend that one of them runs on into tangentially at a vertex, and so on until no more
/// do. An edge runs on into another where the blend corner would end a blend of it
/// there at a smooth vertex ([`continuing_edges`]): the other edge runs on along one of its
/// faces, leaves the vertex opposite to it within `tangency` radians, has the same
/// convexity (a round cannot pass from one side of the faces to the other), and its faces
/// do not meet tangentially at the vertex. Whether a blend run on past the vertex would run
/// out of the part (#2656) is the End's question, not the chain's. An edge without a blend
/// edge use (a smooth edge, a lamina edge) ends the chain.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a tangency not finite or not in `(0, pi / 2)`; those of
/// [`edge::blend_edgeuse`] and [`continuing_edges`].
pub fn tangent_chain(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency: f64,
) -> Result<Vec<EdgeId>> {
    if !(tangency > 0.0 && tangency < 0.5 * PI) {
        return Err(SolidError::invalid_input(
            OP,
            "a tangency angle between 0 and a right angle",
        ));
    }
    let mut chain: Vec<EdgeId> = Vec::new();
    let mut seen: HashSet<EdgeId> = HashSet::with_capacity(edges.len());
    for &e in edges {
        b.edge(e)?;
        if seen.insert(e) {
            chain.push(e);
        }
    }
    let mut next = 0;
    while let Some(&e) = chain.get(next) {
        next += 1;
        for (_, f) in runs_on_into(k, b, e, tangency, false)? {
            if !seen.contains(&f) && edge::blend_edgeuse(k, b, f)?.is_some() {
                seen.insert(f);
                chain.push(f);
            }
        }
    }
    Ok(chain)
}

/// The first edge not in `edges` that one of them runs on into, as [`tangent_chain`] takes
/// the next edge: the blended edge, the vertex and the edge it runs on into.
///
/// # Errors
/// Those of [`tangent_chain`].
pub fn continuation(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency: f64,
) -> Result<Option<(EdgeId, VertexId, EdgeId)>> {
    let in_edges: HashSet<EdgeId> = edges.iter().copied().collect();
    for &e in edges {
        for (v, f) in runs_on_into(k, b, e, tangency, true)? {
            if !in_edges.contains(&f) && edge::blend_edgeuse(k, b, f)?.is_some() {
                return Ok(Some((e, v, f)));
            }
        }
    }
    Ok(None)
}

/// The first edge not in `blended` that `e` runs on into at its vertex `v`, as
/// [`tangent_chain`] takes the next edge.
///
/// # Errors
/// Those of [`tangent_chain`].
pub fn continuation_at(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
    tangency: f64,
    blended: &[EdgeId],
) -> Result<Option<EdgeId>> {
    for (w, f) in runs_on_into(k, b, e, tangency, true)? {
        if w == v && !blended.contains(&f) && edge::blend_edgeuse(k, b, f)?.is_some() {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

/// Not upstream: [`continuation`] as [`tangent_chain`] takes the next edge, a run-on that would
/// run out of the part kept (the End's question, which [`continuation`] asks): the first of
/// `edges` that runs on at a vertex into an edge with a blend not among them, the edge a
/// tangent chain of `edges` would blend with them there: the blended edge, the vertex and that
/// edge.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a tangency not finite or not in `(0, pi / 2)`, as
/// [`tangent_chain`]; those of its walk.
pub fn chain_continuation(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency: f64,
) -> Result<Option<(EdgeId, VertexId, EdgeId)>> {
    if !(tangency > 0.0 && tangency < 0.5 * PI) {
        return Err(SolidError::invalid_input(
            OP,
            "a tangency angle between 0 and a right angle",
        ));
    }
    let in_edges: HashSet<EdgeId> = edges.iter().copied().collect();
    for &e in edges {
        for (v, f) in runs_on_into(k, b, e, tangency, false)? {
            if !in_edges.contains(&f) && edge::blend_edgeuse(k, b, f)?.is_some() {
                return Ok(Some((e, v, f)));
            }
        }
    }
    Ok(None)
}

/// Trimmed rational B-spline control polygon of `e` over its edge interval, returned only when
/// every weight is strictly positive so the convex-hull property certifies that every point of
/// `e` lies in `conv(pts)`.
fn edge_control_polygon(k: &Kernel, b: &Brep, e: EdgeId, tol: f64) -> Result<Option<Vec<Point3>>> {
    let Some(mut curve) = edge::curve(b, e)?.cloned() else {
        return Ok(None);
    };
    let ivl = edge::interval(b, e)?;
    let nat = curve.natural_interval();
    if ivl.min() > nat.min() + EFF_ZERO || ivl.max() < nat.max() - EFF_ZERO {
        let mut trim_ivl = ivl;
        curve.trim_with_zone_tol(k, &mut trim_ivl, TrimMode::Silent, tol)?;
    }
    let Some(bs) = curve.bspline_part(k)? else {
        return Ok(None);
    };
    let (pts, weights) = bs.control_polygon()?;
    if pts.is_empty() || !weights.iter().all(|&w| w > 0.0 && w.is_finite()) {
        return Ok(None);
    }
    Ok(Some(pts))
}

/// Whether the convex hull of `pts` (and therefore every point of a positive-weight rational
/// B-spline curve with control polygon `pts`) is certified to lie within distance `r` of
/// `wall_surface` (with model tolerance `tol`), without fixed-count sampling (#33398).
///
/// - For a plane, signed distance is affine so `max_i |n · (P_i - o)|` is exact on `conv(pts)`.
/// - For a cylinder, cone, or sphere, signed outer distance `g(p)` is convex so `max_i g(P_i)`
///   bounds `sup_{p ∈ conv(pts)} g(p)` from above, and `g(c) - ρ · sec(α)` bounds it from below
///   where `B(c, ρ)` encloses `pts`.
/// - For a torus or general surface, the enclosing ball `B(c, ρ)` certifies `dist(p, S) <= d(c, S) + ρ`.
fn hull_within_wall_band(
    k: &Kernel,
    pts: &[Point3],
    wall_surface: &Surface,
    r: f64,
    tol: f64,
) -> Result<bool> {
    let Some(&first) = pts.first() else {
        return Ok(false);
    };
    let (mut lo, mut hi) = (first, first);
    for &p in pts {
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let centre = (lo + hi) * 0.5;
    let rho = pts
        .iter()
        .map(|&p| centre.distance(p))
        .fold(0.0_f64, f64::max);
    if let Some(rec) = analytic_of(k, wall_surface, tol)? {
        let limit = r + if rec.exact { tol } else { 2.0 * tol };
        return Ok(match rec.implicit {
            Implicit::Plane { origin, normal } => {
                pts.iter().all(|&p| (p - origin).dot(normal).abs() <= limit)
            }
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => {
                let inv_sec = (1.0 + tan_angle * tan_angle).sqrt();
                let signed_outer = |p: Point3| -> f64 {
                    let v = p - origin;
                    let h = v.dot(axis);
                    let perp = (v - axis * h).length();
                    perp - (radius + tan_angle * h)
                };
                let max_outer = pts
                    .iter()
                    .map(|&p| signed_outer(p))
                    .fold(f64::NEG_INFINITY, f64::max);
                let min_outer_lb = signed_outer(centre) - rho * inv_sec;
                max_outer <= limit * inv_sec && min_outer_lb >= -limit * inv_sec
            }
            Implicit::Sphere {
                centre: s_centre,
                radius,
            } => {
                let max_outer = pts
                    .iter()
                    .map(|&p| p.distance(s_centre) - radius)
                    .fold(f64::NEG_INFINITY, f64::max);
                let min_outer_lb = centre.distance(s_centre) - radius - rho;
                max_outer <= limit && min_outer_lb >= -limit
            }
            Implicit::Torus { .. } => rec.implicit.distance(centre) + rho <= limit,
        });
    }
    let natural = wall_surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        wall_surface.drop_point::<NoObject>(k, centre, &natural, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(false);
    }
    let foot = wall_surface.evaluate_point(k, dropped.result_uv)?;
    Ok(centre.distance(foot) + rho <= r + tol)
}

/// Unique face of `e` other than `shared` (returning `None` if `e` does not have exactly two
/// distinct incident faces including `shared`).
fn other_face_of_edge(b: &Brep, e: EdgeId, shared: FaceId) -> Result<Option<FaceId>> {
    let faces = edge::faces(b, e, None)?;
    if faces.len() != 2 || !faces.contains(&shared) {
        return Ok(None);
    }
    Ok(faces.into_iter().find(|&f| f != shared))
}

/// Perpendicular distance from the rolling-ball rail on `f_common` to a wall face whose
/// outward normal makes angle `turn` with `f_common`'s outward normal:
/// `r * (1 - cos(turn))` (`r` at 90°, `0.5 r` at 120° dihedral, `1.5 r` at 60° dihedral,
/// for both convex and concave edges). `None` for non-positive or non-finite inputs.
fn wall_band_reach_from_normals(n0: Vec3, n1: Vec3, radius: f64) -> Result<Option<f64>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(None);
    }
    let turn = n0.angle_between(n1)?;
    let reach = radius * (1.0 - det::cos(turn));
    Ok((reach.is_finite() && reach > 0.0).then_some(reach))
}

/// The unit gradient of [`Implicit::signed_distance`] at `x`; `None` where it has none (on an
/// axis, at a centre).
fn distance_gradient(s: &Implicit, x: Point3) -> Option<Vec3> {
    let radial = |o: Point3, axis: Vec3| {
        let v = x - o;
        (v - axis * v.dot(axis)).unitize().ok()
    };
    match *s {
        Implicit::Plane { normal, .. } => Some(normal),
        Implicit::Cone {
            origin,
            axis,
            tan_angle,
            ..
        } => (radial(origin, axis)? - axis * tan_angle).unitize().ok(),
        Implicit::Sphere { centre, .. } => (x - centre).unitize().ok(),
        Implicit::Torus {
            centre,
            axis,
            major,
            ..
        } => (x - (centre + radial(centre, axis)? * major))
            .unitize()
            .ok(),
    }
}

/// [`wall_band_reach_from_normals`] where a face is curved: the distance to `wall` from the
/// point where the ball of `radius` rolling along the edge touches `common`. `at` is a point of
/// the edge, `n0` and `n1` the outward normals of `common` and `wall` there, `into` the
/// direction square to the edge into the common face.
///
/// The ball's centre lies in the plane square to the edge, `radius` from both surfaces: inside
/// the material at a convex edge, outside at a concave one. Newton's method finds it from the
/// centre the tangent planes give. `None` where it finds no such ball (one wider than a concave
/// face it would roll in).
fn curved_wall_band_reach(
    [common, wall]: [&Implicit; 2],
    at: Point3,
    [n0, n1]: [Vec3; 2],
    into: Vec3,
    radius: f64,
) -> Option<f64> {
    const MOST_STEPS: usize = 50;
    let (n0, n1) = (n0.unitize().ok()?, n1.unitize().ok()?);
    let offset = if into.dot(n1) < 0.0 { -radius } else { radius };
    // the section's axes: the common face's normal and the direction across it
    let across = (n1 - n0 * n0.dot(n1)).unitize().ok()?;
    // each surface's distance, signed as its face's outward normal is
    let outward = |s: &Implicit, n: Vec3| {
        distance_gradient(s, at).map(|g| if g.dot(n) < 0.0 { -1.0 } else { 1.0 })
    };
    let (o0, o1) = (outward(common, n0)?, outward(wall, n1)?);
    let close = 1e-12 * (radius + at.length());
    let mut centre = at + (n0 + n1) * (offset / (1.0 + n0.dot(n1)));
    for _ in 0..MOST_STEPS {
        let g0 = distance_gradient(common, centre)? * o0;
        let g1 = distance_gradient(wall, centre)? * o1;
        let f0 = common.signed_distance(centre) * o0 - offset;
        let f1 = wall.signed_distance(centre) * o1 - offset;
        if f0.abs().max(f1.abs()) <= close {
            let reach = wall.distance(centre - g0 * offset);
            return (reach.is_finite() && reach > 0.0).then_some(reach);
        }
        let (a, b, c, d) = (g0.dot(n0), g0.dot(across), g1.dot(n0), g1.dot(across));
        let det = a * d - b * c;
        let (x, y) = ((b * f1 - d * f0) / det, (c * f0 - a * f1) / det);
        if !(x.is_finite() && y.is_finite()) {
            return None;
        }
        centre = centre + n0 * x + across * y;
    }
    None
}

/// Wall-band reach of a round of `radius` along `e` at its arriving vertex `vertex`, `common`
/// and `wall` the faces it rolls on: from the ball's contacts where a face is a cylinder, cone,
/// sphere or torus ([`curved_wall_band_reach`]), else from the faces' normals there, exact for
/// two planes and the tangent planes' reach for a free-form face.
fn wall_band_reach(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    vertex: VertexId,
    [common, wall]: [FaceId; 2],
    radius: f64,
) -> Result<Option<f64>> {
    let Some(eu) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(other) = eu1::radial(b, eu)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let t = if edge::start_vertex(b, e)? == Some(vertex) {
        interval.min()
    } else if edge::end_vertex(b, e)? == Some(vertex) {
        interval.max()
    } else {
        return Ok(None);
    };
    let options = BinormalOptions::default();
    let (eu, other) = if eu1::face(b, eu)? == Some(wall) {
        (other, eu)
    } else {
        (eu, other)
    };
    let on_common = evaluate_binormal(k, b, eu, t, false, &options)?;
    let normals = [
        on_common.face_normal,
        evaluate_binormal(k, b, other, t, false, &options)?.face_normal,
    ];
    let tol = b.tolerance();
    let mut analytic = Vec::new();
    for f in [common, wall] {
        if let Some(surface) = face::p2::surface(b, f)? {
            analytic.extend(analytic_of(k, surface, tol)?.map(|found| found.implicit));
        }
    }
    if let [c, w] = analytic.as_slice() {
        let flat = |s: &Implicit| matches!(s, Implicit::Plane { .. });
        if radius.is_finite() && radius > 0.0 && !(flat(c) && flat(w)) {
            let into = on_common.binormal;
            return Ok(curved_wall_band_reach(
                [c, w],
                on_common.point,
                normals,
                into,
                radius,
            ));
        }
    }
    let [n0, n1] = normals;
    wall_band_reach_from_normals(n0, n1, radius)
}

/// Unpicked edges that tangentially bridge two distinct picked edges of `edges` at matching
/// radii `radii`, where both picked edges' blends run out past their vertices into the bridge
/// (`run_on_leaves_the_part`) and the entire bridge curve (certified via its positive-weight
/// rational B-spline control polygon) lies within both arriving rounds' wall bands so the two
/// rounds geometrically swallow it (#33398).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a tangency not finite or not in `(0, pi / 2)` or mismatched
/// `edges`/`radii` lengths; those of [`edge::blend_edgeuse`], [`runs_on_into`], face/curve
/// queries, and surface recognition.
pub fn swallowed_tangent_bridges(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
    tangency: f64,
) -> Result<Vec<(EdgeId, f64)>> {
    struct Arrival {
        vertex: VertexId,
        edge: EdgeId,
        radius: f64,
    }
    if !(tangency > 0.0 && tangency < 0.5 * PI) {
        return Err(SolidError::invalid_input(
            OP,
            "a tangency angle between 0 and a right angle",
        ));
    }
    if edges.len() != radii.len() {
        return Err(SolidError::invalid_input(
            OP,
            "one radius for each picked edge",
        ));
    }
    let tol = b.tolerance();
    let mut arrivals: Vec<(EdgeId, Vec<Arrival>)> = Vec::new();
    for (&e, &r) in edges.iter().zip(radii.iter()) {
        if !(r > 0.0 && r.is_finite()) {
            continue;
        }
        let all = runs_on_into(k, b, e, tangency, false)?;
        if all.is_empty() {
            continue;
        }
        let capped = runs_on_into(k, b, e, tangency, true)?;
        for (v, cand) in all {
            if edges.contains(&cand) || capped.iter().any(|&(cv, cf)| cv == v && cf == cand) {
                continue;
            }
            if edge::blend_edgeuse(k, b, cand)?.is_none() {
                continue;
            }
            if let Some((_, list)) = arrivals.iter_mut().find(|(id, _)| *id == cand) {
                if !list.iter().any(|a| a.vertex == v && a.edge == e) {
                    list.push(Arrival {
                        vertex: v,
                        edge: e,
                        radius: r,
                    });
                }
            } else {
                arrivals.push((
                    cand,
                    vec![Arrival {
                        vertex: v,
                        edge: e,
                        radius: r,
                    }],
                ));
            }
        }
    }
    let mut bridges = Vec::new();
    for (cand, list) in arrivals {
        let (Some(sv), Some(ev)) = (edge::start_vertex(b, cand)?, edge::end_vertex(b, cand)?)
        else {
            continue;
        };
        if sv == ev {
            continue;
        }
        let a0 = list.iter().find(|a| a.vertex == sv);
        let a1 = list.iter().find(|a| a.vertex == ev);
        let (Some(a0), Some(a1)) = (a0, a1) else {
            continue;
        };
        if a0.edge == a1.edge || (a0.radius - a1.radius).abs() > tol {
            continue;
        }
        let f_cand = edge::faces(b, cand, None)?;
        let f_e0 = edge::faces(b, a0.edge, None)?;
        let f_e1 = edge::faces(b, a1.edge, None)?;
        let Some(&f_common) = f_cand.iter().find(|f| f_e0.contains(f) && f_e1.contains(f)) else {
            continue;
        };
        let (Some(f_wall_0), Some(f_wall_1)) = (
            other_face_of_edge(b, a0.edge, f_common)?,
            other_face_of_edge(b, a1.edge, f_common)?,
        ) else {
            continue;
        };
        let (Some(s_wall_0), Some(s_wall_1)) = (
            face::p2::surface(b, f_wall_0)?.cloned(),
            face::p2::surface(b, f_wall_1)?.cloned(),
        ) else {
            continue;
        };
        let Some(pts) = edge_control_polygon(k, b, cand, tol)? else {
            continue;
        };
        let (Some(reach_0), Some(reach_1)) = (
            wall_band_reach(k, b, a0.edge, a0.vertex, [f_common, f_wall_0], a0.radius)?,
            wall_band_reach(k, b, a1.edge, a1.vertex, [f_common, f_wall_1], a1.radius)?,
        ) else {
            continue;
        };
        if hull_within_wall_band(k, &pts, &s_wall_0, reach_0, tol)?
            && hull_within_wall_band(k, &pts, &s_wall_1, reach_1, tol)?
        {
            bridges.push((cand, a0.radius));
        }
    }
    Ok(bridges)
}

/// [`BlendRefusal::RoundTooSmall`] for a circular round of `radius` on `e`, or `None` where
/// it changes the part and the kernel builds it. Across an edge whose faces' normals turn
/// by `turn`, a round of radius r lies `r (sec(turn / 2) - 1)` inside the sharp edge at its
/// middle, the farthest it moves the part; below the edge's tolerance (at least the body's)
/// the round is the edge itself to the model's accuracy. Its width across the faces, the
/// chord `2 r sin(turn / 2)` between its edges, must be one the blend takes
/// ([`is_radius_supported`]: eight times the body's tolerance, raised by one part in a
/// million, as a chord of exactly that fails at some turns); a narrower round fails in the
/// kernel, untyped or with no faces made. The turns are taken at the kernel's stations along
/// the edge (those of its tangency test). The chord is taken at the least of them, where the
/// round is narrowest. How far the round reaches is taken at the greatest (#31046): a round
/// changes the part wherever it reaches past the tolerance, so on an edge whose crease fades
/// to tangent (where two rounds meet) a round that stands well off the crease at its sharp
/// end is not refused for lying on the edge where the crease fades. The refusal names the
/// least turn. An edge whose faces turn by no more than the blend's tangency angle somewhere
/// ([`edge::blend_edgeuse`]'s) is left to the blend, as is an edge without a blend edge use.
///
/// Its queries build the UV trim curves `e`'s edge uses lack and refit the edge's tolerance
/// to them, so a caller that must leave a body as it is passes a copy (the session does).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a radius not finite and positive, or an edge use without
/// a radial partner; those of [`edge::blend_edgeuse`] and the binormal evaluations.
pub fn round_too_small(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
) -> Result<Option<BlendRefusal>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(SolidError::invalid_input(OP, "a finite positive radius"));
    }
    let Some(eu) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let other = eu1::radial(b, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a blend edge use without its radial"))?;
    let interval = b.edge(e)?.interval;
    let options = BinormalOptions::default();
    let (mut turn, mut widest) = (PI, 0.0_f64);
    for s in STATIONS {
        let t = interval.evaluate(s);
        let n0 = evaluate_binormal(k, b, eu, t, false, &options)?.face_normal;
        let n1 = evaluate_binormal(k, b, other, t, false, &options)?.face_normal;
        let here = n0.angle_between(n1)?;
        if here < turn {
            turn = here;
        }
        widest = widest.max(here);
    }
    // the blend's tangency angle: faces within it are tangent ([`edge::blend_edgeuse`])
    let tangent = PI / 180.0 * (90.0 - edge::CREASE_ANGLE);
    let reach = 1.0 / det::cos(0.5 * widest.max(turn)) - 1.0;
    if turn <= tangent || !(reach.is_finite() && reach > 0.0) {
        return Ok(None);
    }
    let tolerance = b.edge(e)?.tolerance.max(b.tolerance());
    // the round's width across its faces, the chord between its two edges
    let chord = 2.0 * det::sin(0.5 * turn);
    let narrowest = SUPPORTED_TOLERANCES * b.tolerance() / chord * (1.0 + EFF_ZERO_SQRT);
    if radius * reach >= tolerance && radius >= narrowest {
        return Ok(None);
    }
    Ok(Some(BlendRefusal::RoundTooSmall {
        edge: e,
        turn,
        tolerance,
        smallest_radius: (tolerance / reach).max(narrowest),
    }))
}

/// The first end of `edges` where the edge's two faces turn tangent (within
/// [`edge::blend_edgeuse`]'s tangency angle), or `None` (#37786). A chord round keeps its width
/// w, so where the faces' normals turn by a its ball's radius is w / (2 sin(a / 2)): towards
/// such an end the round flattens out and the radius grows without bound. The round can still
/// be a sound shape there, but the trace follows the ball's centre, to a radius of ten widths
/// ([`crate::blend::fillet_standard_solver::p1::ConstantDistanceFs`]), and does not reach it.
/// Edges without a blend edge use are passed over.
///
/// # Errors
/// Those of [`edge::blend_edgeuse`], the binormal evaluations and the edge's curve.
pub fn chord_round_at_tangent_end(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
) -> Result<Option<Point3>> {
    let tangent = PI / 180.0 * (90.0 - edge::CREASE_ANGLE);
    let options = BinormalOptions::default();
    for &e in edges {
        let Some(eu) = edge::blend_edgeuse(k, b, e)? else {
            continue;
        };
        let Some(other) = eu1::radial(b, eu)? else {
            continue;
        };
        let interval = b.edge(e)?.interval;
        for t in [interval.min(), interval.max()] {
            let n0 = evaluate_binormal(k, b, eu, t, false, &options)?.face_normal;
            let n1 = evaluate_binormal(k, b, other, t, false, &options)?.face_normal;
            if n0.angle_between(n1)? > tangent {
                continue;
            }
            if let Some(curve) = edge::evaluation_curve(b, e)? {
                return Ok(Some(curve.evaluate_point(k, t)?));
            }
        }
    }
    Ok(None)
}

/// [`BlendRefusal::LawEndsApart`] for a variable round of `e` by `law`, or `None` where `e` is
/// not closed or the law's two end balls are not shown apart by the body's intersection
/// tolerance.
///
/// A closed edge's two ends are one vertex, so a variable round of it ends there twice: with a
/// ball of the law's radius at the edge's start and with one of its radius at the edge's end.
/// A closed blend meeting itself shares one section where its two balls are one within the
/// body's intersection tolerance (the Join of `docs/generic-blend.md` §3.2, the gap
/// [`crate::blend::blend_corner::join_within_xsect_tolerance_deg`] holds below it). Past that
/// tolerance the vertex needs two radii at once, and no round has them.
///
/// The two balls are compared by a lower bound on how far apart their centres stand, so a law
/// whose balls are one is never refused. Both balls touch the same face at the vertex, each
/// centre its own radius off that face, and a point's distance to a face changes no faster than
/// the point moves: the centres stand at least `|r0 - r1|` apart, whatever the angle between
/// the faces. The bound is shrunk by the rounding of the two radii and their difference,
/// sixteen `eps` of the larger radius (eight of each, without the sum's overflow), before it is
/// compared with the tolerance. A law whose radii are not finite is left to the trace's own
/// refusals.
///
/// # Errors
/// Those of [`edge::is_closed`] and of the law's evaluation at the edge's ends.
pub fn law_ends_apart(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    law: &FilletLaw,
) -> Result<Option<BlendRefusal>> {
    if !edge::is_closed(b, e)? {
        return Ok(None);
    }
    let interval = b.edge(e)?.interval;
    let mut law = law.clone();
    let start_radius = law.fillet_radius(interval.min(), &interval, false)?;
    let end_radius = law.fillet_radius(interval.max(), &interval, false)?;
    if !(start_radius.is_finite() && end_radius.is_finite()) {
        return Ok(None);
    }
    let rounding = 16.0 * f64::EPSILON * start_radius.abs().max(end_radius.abs());
    let apart = (start_radius - end_radius).abs() - rounding;
    let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b);
    Ok((apart >= tolerance).then_some(BlendRefusal::LawEndsApart {
        edge: e,
        start_radius,
        end_radius,
        tolerance,
    }))
}

/// [`BlendRefusal::LawCornerWhereItCloses`] for a variable round of `e` by `law`, or `None`
/// where `e` is not closed, the law is not a B-spline law (a linear law has one slope
/// throughout), or its slopes at the edge's two ends are one (#24765).
///
/// A closed edge's start and end are one vertex, and the round has one ball there. Each end
/// of the round is that ball's touch circle, tilted along the edge by the law's slope there
/// (the envelope's `<p - c, c'> = -r r'`): where the slopes differ, the two ends are two
/// circles of the ball, as at a corner of the law inside an edge, where the round is built as
/// two pieces meeting on the ball (`blend::law_corners`). A round closing on itself is joined
/// at its vertex in one section (the closed Join), so it has no such corner: where the two
/// circles nearly coincide the join still builds, and where they do not the round can fail
/// later, at the law's corners or its trim. So this refuses nothing by itself: it tells that
/// the law has the corner (`solidcore_ops`' variable round builds a circular rim again with its
/// vertex moved off the corner, `blend::closed_rim`, and gives this, with the failure as its
/// cause, where that does not build either, in place of a failure with no reason of its own).
///
/// The slopes are taken along the edge's length: the law's derivative at the edge map's two
/// ends (from inside it), times the map's scale, times the edge's interval over its arc
/// length, as the round reads the law along the edge's arc length (T-5031). A law with corners
/// inside the edge, which the round reads in the edge's parameter, and an edge whose length
/// cannot be measured take the law's slope over the edge curve's speed at each end. They differ as
/// [`FilletLaw::corner_parameters`] tells a corner inside the edge: by more than `EFF_ZERO`
/// of one plus their sizes, the same test, so a law smooth where the edge closes (a law
/// rising and falling back with zero slope at both ends) never has this corner, and one that
/// turns there has it as a turn inside the edge is taken for a corner.
///
/// # Errors
/// Those of [`edge::is_closed`], of the edge's curve and of the evaluations.
pub fn law_corner_where_it_closes(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    law: &FilletLaw,
) -> Result<Option<BlendRefusal>> {
    if !edge::is_closed(b, e)? {
        return Ok(None);
    }
    let FilletLawKind::BSpline { law_curve, .. } = &law.kind else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let map = law.edge_map;
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None); // an edge without a curve: the preparation refuses it
    };
    if !(interval.length() > 0.0 && map.length() > 0.0) {
        return Ok(None); // the law's own evaluation refuses it
    }
    let scale = map.length() / interval.length();
    // a law with corners inside the edge runs in the edge's parameter
    // (`FilletLaw::along_arc_length`)
    let length = if law.corner_parameters(&interval, false)?.is_empty() {
        match curve.length(k, &interval, 1.0e-9 * (1.0 + interval.length())) {
            Ok(l) => Some(l).filter(|l| *l > 0.0 && l.is_finite()),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        }
    } else {
        None
    };
    // the law's slope along the edge's length at edge parameter `t`, law parameter `at`,
    // from inside the edge
    let slope = |t: f64, at: f64, from_left: bool| -> Result<f64> {
        let law_d = law_curve.evaluate(at, 1, from_left, false)?;
        let edge_d = curve.evaluate(k, t, 1, from_left, false)?;
        let (Some(law_d), Some(edge_d)) = (law_d.get(1), edge_d.get(1)) else {
            return Ok(f64::NAN);
        };
        // (T-5031) the law runs along the edge's arc length: its slope along the length is
        // the same multiple of its own slope at both ends (`length` the edge's arc length);
        // an edge with no length or no speed takes its speed at the end, as before
        Ok(match length {
            Some(l) => law_d.x * scale * interval.length() / l,
            None => law_d.x * scale / edge_d.length(),
        })
    };
    let start_slope = slope(interval.min(), map.min(), false)?;
    let end_slope = slope(interval.max(), map.max(), true)?;
    // (a NaN, from an edge with no speed at an end, is no corner shown: the trace's own
    // refusals take that edge)
    let turns =
        (start_slope - end_slope).abs() > EFF_ZERO * (1.0 + start_slope.abs() + end_slope.abs());
    Ok(turns.then_some(BlendRefusal::LawCornerWhereItCloses {
        edge: e,
        start_slope,
        end_slope,
    }))
}

/// [`BlendFailure::SizeBelowResolution`] of `op` at edge `id` for the first of `setbacks`
/// below the smallest size a fillet builds on a body of `tolerance`
/// ([`is_radius_supported`]: eight times the tolerance; NaN fails too): a setback is how far
/// a rail or a toe lies from the edge along its face, whether it was given as a distance or
/// computed from an angle or a chord, and one that small puts it on the edge within
/// tolerance, a sliver. Shared by the chamfer's preparation and the weld bead (#21004,
/// #21138), so a size refused by one is refused alike by the other.
///
/// # Errors
///
/// That refusal (class `InvalidInput`, status `SM_ERR_INVALID_INPUT`), naming the setback
/// and the tolerance.
#[track_caller]
pub fn setback_below_resolution(
    op: &'static str,
    id: EdgeId,
    setbacks: [f64; 2],
    tolerance: f64,
) -> Result<()> {
    match setbacks
        .into_iter()
        .find(|&s| !is_radius_supported(s, tolerance))
    {
        None => Ok(()),
        Some(size) => Err(SolidError::blend_at(
            op,
            BlendFailure::SizeBelowResolution { size, tolerance },
            EntityRef::Edge(id),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::plane::Plane;

    #[test]
    fn hull_within_wall_band_rejects_interior_excursion_even_when_ends_and_mid_fit() {
        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        // Plane y = 0, round radius r = 5.0.
        let plane = Surface::from(Plane::from_normal(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ));
        // Control points whose endpoints and midpoint stay at y <= 1, while one interior control
        // point leaves the r = 5 band (y = 8 > 5): must be rejected.
        let excursion = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 8.0, 0.0),
            Point3::new(2.0, 0.5, 0.0),
            Point3::new(3.0, 0.0, 0.0),
        ];
        assert!(!hull_within_wall_band(&k, &excursion, &plane, 5.0, 1e-5).unwrap());

        // Control polygon entirely within y <= 3.3 <= 5.0: accepted.
        let contained = [
            Point3::new(0.0, 3.3, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(5.5, 0.0, 0.0),
        ];
        assert!(hull_within_wall_band(&k, &contained, &plane, 5.0, 1e-5).unwrap());
        // Same polygon at r = 2.0 (< 3.3): rejected.
        assert!(!hull_within_wall_band(&k, &contained, &plane, 2.0, 1e-5).unwrap());
    }

    fn quick_find_reference(len: usize, merges: &[(usize, usize)]) -> Vec<usize> {
        let mut chains: Vec<usize> = (0..len).collect();
        for &(i, j) in merges {
            if let (Some(&keep), Some(&gone)) = (chains.get(i), chains.get(j)) {
                for c in &mut chains {
                    if *c == gone {
                        *c = keep;
                    }
                }
            }
        }
        chains
    }

    #[test]
    fn chain_dsu_matches_quick_find_bit_for_bit() {
        let small_cases: &[(usize, &[(usize, usize)])] = &[
            (0, &[]),
            (1, &[]),
            (6, &[(0, 1), (1, 2), (3, 4), (4, 5), (2, 3)]),
            (8, &[(7, 6), (5, 4), (6, 4), (0, 2), (2, 4), (1, 1), (4, 0)]),
            (
                10,
                &[(0, 5), (2, 7), (5, 2), (9, 8), (8, 7), (1, 3), (3, 1)],
            ),
        ];
        for &(len, merges) in small_cases {
            let expected = quick_find_reference(len, merges);
            let mut dsu = ChainDsu::new(len);
            for &(i, j) in merges {
                dsu.union_keep_first(i, j);
            }
            assert_eq!(dsu.finish(), expected, "len={len}, merges={merges:?}");
        }

        // Large chain parity check (n = 2000) alternating merge directions.
        let n = 2000_usize;
        let merges: Vec<(usize, usize)> = (0..n.saturating_sub(1))
            .map(|i| if i % 3 == 0 { (i + 1, i) } else { (i, i + 1) })
            .collect();
        let expected = quick_find_reference(n, &merges);
        let mut dsu = ChainDsu::new(n);
        for &(i, j) in &merges {
            dsu.union_keep_first(i, j);
        }
        assert_eq!(dsu.finish(), expected, "parity mismatch at n={n}");
    }

    #[test]
    fn chains_among_and_tangent_chain_preserve_behavior_on_box() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let edges = crate::topology::brep::p1::edges(&b, None).unwrap();
        let tangency = 0.25;
        let chains = chains_among(&k, &mut b, &edges, tangency).unwrap();
        assert_eq!(chains.len(), edges.len());
        // Sharp box edges do not run on tangentially into one another.
        assert_eq!(chains, (0..edges.len()).collect::<Vec<_>>());
        // Duplicate edge in slice preserves distinct indices and completes cleanly.
        let dup = vec![edges[0], edges[0], edges[1]];
        assert_eq!(chains_among(&k, &mut b, &dup, tangency).unwrap().len(), 3);
        // Deduplicating tangent_chain seed preserves order.
        let tc = tangent_chain(&k, &mut b, &[edges[0], edges[0], edges[1]], tangency).unwrap();
        assert_eq!(tc, vec![edges[0], edges[1]]);
        assert_eq!(continuation(&k, &mut b, &edges, tangency).unwrap(), None);
        assert_eq!(
            chain_continuation(&k, &mut b, &edges, tangency).unwrap(),
            None
        );
    }

    /// The ball's contacts worked out by hand, in the plane `x = 0` square to an edge along `x`.
    #[test]
    fn a_curved_walls_band_reach_is_measured_from_the_balls_contact() {
        let top = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let reach = |wall: &Implicit, y: f64, n1: Vec3, into: Vec3, r: f64| {
            let at = Point3::new(0.0, y, 0.0);
            curved_wall_band_reach([&top, wall], at, [Vec3::Z, n1], into, r)
        };
        let cylinder = |radius: f64, z: f64| Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, z),
            axis: Vec3::X,
            radius,
            tan_angle: 0.0,
        };

        // A bar of radius 5 about z = -0.5, cut flat at z = 0. A ball of 1 inside it stands 4
        // from the axis at z = -1, so it touches the flat at y² = 16 - 0.25, 4 from the axis: 1
        // from the wall, where the normals alone give 0.9.
        let bar = cylinder(5.0, -0.5);
        let y = 24.75_f64.sqrt();
        let n1 = Vec3::new(0.0, y, 0.5) / 5.0;
        let got = reach(&bar, y, n1, -Vec3::Y, 1.0).unwrap();
        assert!((got - 1.0).abs() < 1e-10, "{got}");
        let wedge = wall_band_reach_from_normals(Vec3::Z, n1, 1.0)
            .unwrap()
            .unwrap();
        assert!((wedge - 0.9).abs() < 1e-10, "{wedge}");

        // The same bar standing out of the flat z = 0, the ball in the notch beside it: 6 from
        // the axis at z = 1, touching the flat at y² = 36 - 2.25, sqrt(34) from the axis.
        let got = reach(&bar, y, n1, Vec3::Y, 1.0).unwrap();
        assert!((got - (34.0_f64.sqrt() - 5.0)).abs() < 1e-10, "{got}");

        // A round boss square to the flat: the ball touches the flat its radius from the wall.
        let boss = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 5.0,
            tan_angle: 0.0,
        };
        let got = reach(&boss, 5.0, Vec3::Y, Vec3::Y, 2.0).unwrap();
        assert!((got - 2.0).abs() < 1e-10, "{got}");

        // A cone's wall is straight in the section, so the normals' reach is its own.
        let cone = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 20.0,
            tan_angle: -1.0,
        };
        let n1 = Vec3::new(0.0, 0.5_f64.sqrt(), 0.5_f64.sqrt());
        let got = reach(&cone, 20.0, n1, -Vec3::Y, 2.0).unwrap();
        let want = 2.0 * (1.0 - 0.5_f64.sqrt());
        assert!((got - want).abs() < 1e-10, "{got} against {want}");

        // No ball of 6 fits inside a bar of radius 5.
        assert_eq!(
            reach(&bar, y, Vec3::new(0.0, y, 0.5) / 5.0, -Vec3::Y, 6.0),
            None
        );
    }

    #[test]
    fn wall_band_reach_follows_dihedral_angle_not_radius() {
        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        let n_common = Vec3::new(0.0, 0.0, 1.0);
        let radius = 10.0;

        // 90° dihedral (normal turn = 90°): reach == r.
        let reach_90 = wall_band_reach_from_normals(n_common, Vec3::new(0.0, 1.0, 0.0), radius)
            .unwrap()
            .unwrap();
        assert!((reach_90 - 10.0).abs() < 1e-12, "{reach_90}");

        // 120° obtuse dihedral (normal turn = 60°): reach == 0.5 * r.
        let n_obtuse = Vec3::new(0.0, 3.0_f64.sqrt() / 2.0, 0.5);
        let reach_120 = wall_band_reach_from_normals(n_common, n_obtuse, radius)
            .unwrap()
            .unwrap();
        assert!((reach_120 - 5.0).abs() < 1e-12, "{reach_120}");

        // 60° acute dihedral (normal turn = 120°): reach == 1.5 * r.
        let n_acute = Vec3::new(0.0, 3.0_f64.sqrt() / 2.0, -0.5);
        let reach_60 = wall_band_reach_from_normals(n_common, n_acute, radius)
            .unwrap()
            .unwrap();
        assert!((reach_60 - 15.0).abs() < 1e-12, "{reach_60}");

        // Tangent edge (normal turn = 0°): no positive band reach.
        assert_eq!(
            wall_band_reach_from_normals(n_common, n_common, radius).unwrap(),
            None
        );

        // Plane y = 0 representing the wall face.
        let wall = Surface::from(Plane::from_normal(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ));
        // On a 120° obtuse wall (reach = 5.0), a bridge at distance 8.0 (0.8 * r) is outside.
        let at_8 = [Point3::new(0.0, 8.0, 0.0), Point3::new(1.0, 8.0, 0.0)];
        assert!(!hull_within_wall_band(&k, &at_8, &wall, reach_120, 1e-5).unwrap());
        // On a 60° acute wall (reach = 15.0), a bridge at distance 12.0 (1.2 * r) is inside.
        let at_12 = [Point3::new(0.0, 12.0, 0.0), Point3::new(1.0, 12.0, 0.0)];
        assert!(hull_within_wall_band(&k, &at_12, &wall, reach_60, 1e-5).unwrap());
    }
}
