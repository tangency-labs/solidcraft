//! T-spline sheets: a T-spline surface (`solidcore_nurbs::tspline`) as a surface body of NURBS
//! faces. A T-mesh without T-junctions becomes one clamped tensor face; otherwise each Bézier
//! element is a face, and the faces share their edges and vertices — a side that meets two
//! neighbours is split at the T-point between them — so the sheet is one sewn open shell.
//!
//! solidcore lays every T-spline sheet out as faces with their sides keyed sheet-wide
//! (`solidcore_nurbs::tspline::sheet`: a plain sheet's tensor face or Bézier elements, an attached
//! sheet's rectangles of its (s, t) domain, each with its exact clamped surface), and assembles any
//! such list into one record one way (`solidcore_ops::tspline_sheet::sheet_record`, shared with
//! Fill): vertices by point key, edges by their two point keys and
//! their line, each edge's curve cut from the first face that meets it as that face says (a whole
//! side's boundary row, a Bézier segment of the side's control points, or an iso-curve segment),
//! and its pcurve on each face it bounds a straight line in that face's own parameters. Walking
//! the faces, their sides and the pieces of each side in order and making vertices at first sight
//! gives the vertex and edge order the tensor, Bézier and rectangle assemblies it replaces gave.
//! This module makes the record a body ([`sheet_body`]).
//!
//! Tolerances: a plain sheet carries what 0.69.0 and 0.70.0 gave it, `10⁻⁶` of its corners'
//! diagonal and at least the kernel's working tolerance, because the later trims, joins and thickens
//! of saved designs reach across gaps within it. An attached, filled or replaced sheet carries the
//! working tolerance at any size, as a planar patch does. Each edge has its rounding floor from
//! solidcore raised to the sheet's tolerance (validity-and-tolerances.md §5.2), each vertex the
//! largest of its edges'.

use cad_geom::det::DetMath;
use std::collections::HashMap;

use solidcore_nurbs::tspline::TSpline;
use solidcore_nurbs::tspline::sheet::SheetFace;
use solidcore_record::brep as b;
use solidcraft_geom::bspline::{NurbsSurface, SplineError};

use crate::body::Body;
use crate::surfaces::{PATCH_TOLERANCE, Parts, spline_curve, spline_surface, surface_body, tolerance_of, uv_line};
use crate::{KernelError, Result};

/// The surface the sheets here are made of, under a name the router can use: it names no spline crate.
#[doc(hidden)]
pub use solidcraft_geom::bspline::NurbsSurface as TensorSurface;

/// A T-spline as a surface body (an open shell of NURBS faces whose normals follow
/// `∂S/∂s × ∂S/∂t`): one tensor face without T-junctions, else its Bézier elements.
pub fn tspline_sheet(ts: &TSpline) -> Result<Body> {
    let faces = ts.sheet_faces().map_err(tspline_err)?;
    // Its corners give the tolerance, so the record is made once to have them.
    let corners = solidcore_ops::tspline_sheet::sheet_record(&faces, PATCH_TOLERANCE).map_err(fail)?.vertices;
    let tolerance = tolerance_of(corners.iter().map(|v| solidcore_record::Vec3::new(v.point[0], v.point[1], v.point[2])));
    surface_body(&solidcore_ops::tspline_sheet::sheet_record(&faces, tolerance).map_err(fail)?)
}

/// A tensor NURBS surface as an open sheet, retaining its exact rational boundaries
/// and original surface parameterization. Chart regularization is opt-in through
/// [`fitted_nurbs_sheet`].
pub fn nurbs_sheet(surface: &NurbsSurface) -> Result<Body> {
    crate::surfaces::tensor_sheet(&surface.clamped().map_err(spline_err)?)
}

/// A subdivision tensor sheet, retaining its exact rim but using a different
/// fitted chart where a smooth rim corner makes the original chart singular.
/// The returned distance is sampled in both directions, not a certified bound.
pub fn fitted_nurbs_sheet(surface: &NurbsSurface, tolerance: f64) -> Result<(Body, f64)> {
    let [[u0, u1], [v0, v1]] = surface.domain();
    let wire = vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    let body = nurbs_sheet(surface)?;
    recharted(surface, &[wire], tolerance, body)
}

/// [`fitted_nurbs_sheet`] for a trimmed region of the source tensor patch.
pub fn fitted_nurbs_region_sheet(surface: &NurbsSurface, boundaries: &[Vec<[f64; 2]>], tolerance: f64) -> Result<(Body, f64)> {
    let body = nurbs_region_sheet(surface, boundaries)?;
    recharted(surface, boundaries, tolerance, body)
}

fn recharted(surface: &NurbsSurface, boundaries: &[Vec<[f64; 2]>], tolerance: f64, body: Body) -> Result<(Body, f64)> {
    if !tolerance.is_finite() || !(0.0..=1.0).contains(&tolerance) {
        return Err(KernelError::Invalid("the subdivision chart error budget must be finite and 0..1 mm".into()));
    }
    // Only this fitted subdivision API may use a different nonplanar atlas.
    let body = planar_supported(body)?;
    if body.kernel_record().faces.iter().all(|face| matches!(face.surface, b::Surface::Plane { .. })) {
        return Ok((body, 0.0));
    }
    let [[u0, u1], [v0, v1]] = surface.domain();
    let singular = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].into_iter().any(|[u, v]| {
        surface
            .derivs([u, v])
            .and_then(|(_, a, c)| solidcore_ops::form_curves::transverse_sine(a, c))
            .is_none_or(|angle| angle < 0.5_f64.to_radians().det_sin())
    });
    if singular { crate::fill::rechart_tensor(&body, surface, boundaries, tolerance) } else { Ok((body, 0.0)) }
}

/// One exact trimmed face, using an analytic support only when its complete
/// positive-weight control hull certifies a plane. Nonplanar charts and their
/// UV map are unchanged: this never fits, composes a pole chart or adds faces.
pub fn nurbs_region_sheet_with_planar_support(surface: &NurbsSurface, boundaries: &[Vec<[f64; 2]>]) -> Result<Body> {
    planar_supported(nurbs_region_sheet(surface, boundaries)?)
}

fn planar_supported(body: Body) -> Result<Body> {
    let mut planar = body.kernel_record().as_ref().clone();
    for face in &mut planar.faces {
        solidcore_ops::face_surface::planar_tensor(face, &planar.edges).map_err(|error| fail(error.to_string()))?;
    }
    if planar.faces.iter().all(|face| matches!(face.surface, b::Surface::Plane { .. })) { surface_body(&planar) } else { Ok(body) }
}
/// Trim one tensor surface by closed straight wires in its parameter plane.
/// The edge and its pcurve share one parameter interval, including oblique trims.
pub fn nurbs_region_sheet(surface: &NurbsSurface, boundaries: &[Vec<[f64; 2]>]) -> Result<Body> {
    nurbs_region_sheet_with_budget(surface, boundaries, 16_000_000)
}

fn nurbs_region_sheet_with_budget(surface: &NurbsSurface, boundaries: &[Vec<[f64; 2]>], mut oblique_work: usize) -> Result<Body> {
    if boundaries.is_empty()
        || boundaries.len() > 128
        || boundaries.iter().any(|w| !(3..=1024).contains(&w.len()))
        || boundaries.iter().map(Vec::len).sum::<usize>() > 100_000
    {
        return Err(fail("a trimmed region requires bounded closed wires"));
    }
    let mut parts = Parts::default();
    let mut vertices = HashMap::<Key, u32>::new();
    let mut loops = Vec::with_capacity(boundaries.len());
    let mut domain = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    let mut trim_coefficients = 1_000_000usize;
    for wire in boundaries {
        let mut uses = Vec::with_capacity(wire.len());
        for (&a, &z) in wire.iter().zip(wire.iter().cycle().skip(1)).take(wire.len()) {
            if a.iter().chain(&z).any(|v| !v.is_finite()) || a == z {
                return Err(fail("trim edges need finite distinct parameter points"));
            }
            let varying = if a[1] == z[1] {
                Some(0)
            } else if a[0] == z[0] {
                Some(1)
            } else {
                None
            };
            let (knots, controls, from, to, forward) = if let Some(varying) = varying {
                let dir = if varying == 0 { solidcraft_geom::bspline::Dir::S } else { solidcraft_geom::bspline::Dir::T };
                let range = [a[varying].min(z[varying]), a[varying].max(z[varying])];
                let (knots, controls) = surface.iso_curve_segment(dir, a[1 - varying], range).map_err(spline_err)?;
                if a[varying] < z[varying] { (knots, controls, a, z, true) } else { (knots, controls, z, a, false) }
            } else {
                let (knots, controls) = surface.parameter_line_bounded(a, z, &mut oblique_work).map_err(spline_err)?;
                (knots, controls, a, z, true)
            };
            trim_coefficients = trim_coefficients
                .checked_sub(knots.len() + controls.len())
                .ok_or_else(|| KernelError::TooLarge("trimmed tensor boundary coefficient budget exceeded".into()))?;
            let mut corner = |uv: [f64; 2]| -> Result<u32> {
                let k = key(uv[0], uv[1]);
                if let Some(&v) = vertices.get(&k) {
                    return Ok(v);
                }
                let p = surface.eval(uv[0], uv[1]).map_err(spline_err)?;
                if !p.is_finite() {
                    return Err(fail("trim corner does not evaluate to a finite point"));
                }
                let v = index(parts.vertices.len())?;
                parts.vertices.push(b::Vertex { point: [p.x, p.y, p.z], tolerance: 0.0 });
                bounds.add(p);
                vertices.insert(k, v);
                Ok(v)
            };
            let ends = [corner(from)?, corner(to)?];
            for uv in [a, z] {
                for (range, value) in domain.iter_mut().zip(uv) {
                    range[0] = range[0].min(value);
                    range[1] = range[1].max(value);
                }
            }
            let (curve, interval) = spline_curve(&controls, knots)?;
            let edge = index(parts.edges.len())?;
            parts.edges.push(b::Edge { nurbs: None, curve, interval, vertices: ends, tolerance: 0.0, uses: Vec::new() });
            uses.push(b::OrientedEdge { edge, forward, pcurve: uv_line(from, to, interval).into() });
        }
        loops.push(b::Loop::Edges { edges: uses });
    }
    if domain.iter().any(|r| !(r[1] > r[0])) {
        return Err(fail("trim parameter domain is degenerate"));
    }
    parts.tolerance = (bounds.diagonal() * 1e-6).max(1e-5);
    for vertex in &mut parts.vertices {
        vertex.tolerance = parts.tolerance;
    }
    for edge in &mut parts.edges {
        edge.tolerance = parts.tolerance;
    }
    let face = b::Face { nurbs: None, surface: spline_surface(surface), domain, loops };
    parts.faces.push((face, true));
    surface_body(&parts.canonical()?.brep)
}

fn spline_err(e: SplineError) -> KernelError {
    KernelError::Invalid(format!("t-spline: {e}"))
}

fn tspline_err(e: solidcore_nurbs::tspline::SplineError) -> KernelError {
    KernelError::Invalid(format!("t-spline: {e}"))
}

fn fail(m: impl std::fmt::Display) -> KernelError {
    KernelError::Failed(format!("t-spline sheet: {m}"))
}

fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| KernelError::TooLarge("t-spline sheet: too many patches".into()))
}

/// A parameter point, exact (knot values are shared, so equal points have equal bits).
type Key = (u64, u64);

fn key(s: f64, t: f64) -> Key {
    ((s + 0.0).to_bits(), (t + 0.0).to_bits())
}

/// A sheet's keyed faces (`solidcore_nurbs::tspline::sheet`) as one sewn open sheet with no
/// history: an attached T-spline's core, strips and corners (`solidcore_ops::tspline_attach`). The
/// record is solidcore's one assembly of a T-spline sheet
/// (`solidcore_ops::tspline_sheet::sheet_record`, which Fill sews too), at the kernel's working
/// tolerance.
pub(crate) fn sheet_body(faces: &[SheetFace]) -> Result<Body> {
    let record = solidcore_ops::tspline_sheet::sheet_record(faces, PATCH_TOLERANCE).map_err(fail)?;
    surface_body(&record)
}

/// The assemblies the keyed assembly (`solidcore_ops::tspline_sheet::sheet_record`) replaced, as they
/// were before it: the tensor face, the Bézier faces and the rectangles of an attached sheet. Kept for
/// the tests only, as the record old designs must keep (a plain sheet's with its tolerances).
#[cfg(test)]
pub(crate) mod before_keys {
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    use solidcore_nurbs::tspline::{BezierPatch, TSpline};
    use solidcore_record::brep as b;
    use solidcraft_geom::bspline::{Dir, HPoint, NurbsSurface, bezier_segment};

    use super::{Key, fail, index, key, spline_err, tspline_err};
    use crate::Result;
    use crate::body::Body;
    use crate::surfaces::{Parts, spline_curve, spline_surface, surface_body, uv_line};

    fn st(k: Key) -> [f64; 2] {
        [f64::from_bits(k.0), f64::from_bits(k.1)]
    }

    /// `tspline_sheet` before the keyed assembly.
    pub(crate) fn tspline_sheet(ts: &TSpline) -> Result<Body> {
        if ts.mesh().is_regular() {
            let t = ts.to_tensor().and_then(|t| t.clamped()).map_err(tspline_err)?;
            let n = NurbsSurface::from_homogeneous(t.degree, t.knots, t.ctrl).map_err(spline_err)?;
            return crate::surfaces::tensor_sheet(&n);
        }
        let patches = ts.bezier_elements().map_err(tspline_err)?;
        surface_body(&patch_faces(&patches)?.canonical()?.brep)
    }

    /// `rectangle_sheet` before the keyed assembly, of `(rectangle, surface)` pairs.
    pub(crate) fn rectangle_sheet(faces: &[([[f64; 2]; 2], NurbsSurface)]) -> Result<Body> {
        surface_body(&rectangle_faces(faces)?.canonical()?.brep)
    }

    fn patch_faces(patches: &[BezierPatch]) -> Result<Parts> {
        let mut on_t: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        let mut on_s: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        for p in patches {
            for s in p.s {
                for t in p.t {
                    let (ks, kt) = key(s, t);
                    on_t.entry(kt).or_default().insert(ks);
                    on_s.entry(ks).or_default().insert(kt);
                }
            }
        }
        let mut parts = Parts::default();
        let mut verts: HashMap<Key, u32> = HashMap::new();
        let mut edges: HashMap<(Key, Key), u32> = HashMap::new();
        let mut corners: Vec<[f64; 3]> = Vec::new();
        for p in patches {
            let local = |k: Key| {
                let [s, t] = st(k);
                [(s - p.s[0]) / (p.s[1] - p.s[0]), (t - p.t[0]) / (p.t[1] - p.t[0])]
            };
            let mut uses: Vec<b::OrientedEdge> = Vec::new();
            for side in 0..4 {
                let (along_s, fixed, [lo, hi]) = match side {
                    0 => (true, p.t[0], p.s),
                    1 => (false, p.s[1], p.t),
                    2 => (true, p.t[1], p.s),
                    _ => (false, p.s[0], p.t),
                };
                let line = if along_s { on_t.get(&key(0.0, fixed).1) } else { on_s.get(&key(fixed, 0.0).0) };
                let mut breaks: Vec<f64> = line.into_iter().flatten().map(|&b| f64::from_bits(b)).filter(|&x| x > lo && x < hi).collect();
                breaks.insert(0, lo);
                breaks.push(hi);
                let ctrl = p.side(side);
                let at = |x: f64| if along_s { key(x, fixed) } else { key(fixed, x) };
                let mut pieces = Vec::with_capacity(breaks.len());
                for w in breaks.windows(2) {
                    let &[x0, x1] = w else { continue };
                    let (ka, kb) = (at(x0), at(x1));
                    let (edge, made) = match (edges.get(&(ka, kb)), edges.get(&(kb, ka))) {
                        (Some(e), _) => (*e, (ka, kb)),
                        (None, Some(e)) => (*e, (kb, ka)),
                        (None, None) => {
                            let seg = bezier_segment(&ctrl, (x0 - lo) / (hi - lo), (x1 - lo) / (hi - lo)).map_err(spline_err)?;
                            let (Some(&first), Some(&last)) = (seg.first(), seg.last()) else { return Err(fail("an empty side")) };
                            let mut corner = |k: Key, h: HPoint| -> Result<u32> {
                                if let Some(v) = verts.get(&k) {
                                    return Ok(*v);
                                }
                                let q = h.project().ok_or_else(|| fail("a corner has no position"))?;
                                let v = index(corners.len())?;
                                corners.push([q.x, q.y, q.z]);
                                verts.insert(k, v);
                                Ok(v)
                            };
                            let vertices = [corner(ka, first)?, corner(kb, last)?];
                            let degree = seg.len().saturating_sub(1);
                            let knots = std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect();
                            let (curve, interval) = spline_curve(&seg, knots)?;
                            let e = index(parts.edges.len())?;
                            parts.edges.push(b::Edge { nurbs: None, curve, interval, vertices, tolerance: 0.0, uses: Vec::new() });
                            edges.insert((ka, kb), e);
                            (e, (ka, kb))
                        }
                    };
                    let pcurve = uv_line(local(made.0), local(made.1), [0.0, 1.0]);
                    pieces.push(b::OrientedEdge { edge, forward: made == (ka, kb), pcurve: pcurve.into() });
                }
                if side >= 2 {
                    pieces.reverse();
                    pieces.iter_mut().for_each(|u| u.forward = !u.forward);
                }
                uses.extend(pieces);
            }
            let [ps, pt] = p.degree;
            let knots = |d: usize| std::iter::repeat_n(0.0, d + 1).chain(std::iter::repeat_n(1.0, d + 1)).collect::<Vec<_>>();
            let ctrl: Vec<HPoint> = (0..=pt).flat_map(|j| (0..=ps).map(move |i| (i, j))).map(|(i, j)| p.point(i, j)).collect();
            let surface = NurbsSurface::from_homogeneous([ps, pt], [knots(ps), knots(pt)], ctrl).map_err(spline_err)?;
            parts.faces.push((
                b::Face {
                    nurbs: None,
                    surface: spline_surface(&surface),
                    domain: [[0.0, 1.0], [0.0, 1.0]],
                    loops: vec![b::Loop::Edges { edges: uses }],
                },
                true,
            ));
        }
        let mut bounds = solidcraft_geom::Aabb3::EMPTY;
        for c in &corners {
            bounds.add(solidcore_record::Vec3::new(c[0], c[1], c[2]));
        }
        parts.tolerance = (bounds.diagonal() * 1e-6).max(1e-5);
        parts.vertices = corners.into_iter().map(|point| b::Vertex { point, tolerance: parts.tolerance }).collect();
        for e in &mut parts.edges {
            e.tolerance = parts.tolerance;
        }
        Ok(parts)
    }

    fn rectangle_faces(faces: &[([[f64; 2]; 2], NurbsSurface)]) -> Result<Parts> {
        if faces.is_empty() {
            return Err(fail("no faces"));
        }
        for &(rect, ref surface) in faces {
            let d = surface.domain();
            let inside = rect.into_iter().zip(d).all(|([a, z], [lo, hi])| a.is_finite() && z.is_finite() && lo <= a && a < z && z <= hi);
            if !inside {
                return Err(fail("a face's rectangle is not inside its surface's domain"));
            }
        }
        let mut on_t: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        let mut on_s: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        for (rect, _) in faces {
            for s in rect[0] {
                for t in rect[1] {
                    let (ks, kt) = key(s, t);
                    on_t.entry(kt).or_default().insert(ks);
                    on_s.entry(ks).or_default().insert(kt);
                }
            }
        }
        let mut parts = Parts::default();
        let mut verts: BTreeMap<Key, u32> = BTreeMap::new();
        let mut edges: BTreeMap<(Key, Key), u32> = BTreeMap::new();
        let mut corners: Vec<[f64; 3]> = Vec::new();
        for (rect, surface) in faces {
            let [s, t] = *rect;
            let mut uses: Vec<b::OrientedEdge> = Vec::new();
            for side in 0..4 {
                let (along_s, fixed, [lo, hi]) = match side {
                    0 => (true, t[0], s),
                    1 => (false, s[1], t),
                    2 => (true, t[1], s),
                    _ => (false, s[0], t),
                };
                let line = if along_s { on_t.get(&key(0.0, fixed).1) } else { on_s.get(&key(fixed, 0.0).0) };
                let mut breaks: Vec<f64> = line.into_iter().flatten().map(|&b| f64::from_bits(b)).filter(|&x| x > lo && x < hi).collect();
                breaks.insert(0, lo);
                breaks.push(hi);
                let at = |x: f64| if along_s { key(x, fixed) } else { key(fixed, x) };
                let mut pieces = Vec::with_capacity(breaks.len());
                for w in breaks.windows(2) {
                    let &[x0, x1] = w else { continue };
                    let (ka, kb) = (at(x0), at(x1));
                    let (edge, made) = match (edges.get(&(ka, kb)), edges.get(&(kb, ka))) {
                        (Some(e), _) => (*e, (ka, kb)),
                        (None, Some(e)) => (*e, (kb, ka)),
                        (None, None) => {
                            let dir = if along_s { Dir::S } else { Dir::T };
                            let (knots, seg) = surface.iso_curve_segment(dir, fixed, [x0, x1]).map_err(spline_err)?;
                            let (Some(&first), Some(&last)) = (seg.first(), seg.last()) else { return Err(fail("an empty side")) };
                            let mut corner = |k: Key, h: HPoint| -> Result<u32> {
                                if let Some(v) = verts.get(&k) {
                                    return Ok(*v);
                                }
                                let q = h.project().ok_or_else(|| fail("a corner has no position"))?;
                                let v = index(corners.len())?;
                                corners.push([q.x, q.y, q.z]);
                                verts.insert(k, v);
                                Ok(v)
                            };
                            let vertices = [corner(ka, first)?, corner(kb, last)?];
                            let (curve, interval) = spline_curve(&seg, knots)?;
                            let e = index(parts.edges.len())?;
                            parts.edges.push(b::Edge { nurbs: None, curve, interval, vertices, tolerance: 0.0, uses: Vec::new() });
                            edges.insert((ka, kb), e);
                            (e, (ka, kb))
                        }
                    };
                    let interval = parts.edges.get(edge as usize).map(|e| e.interval).ok_or_else(|| fail("an edge reference"))?;
                    let pcurve = uv_line(st(made.0), st(made.1), interval);
                    pieces.push(b::OrientedEdge { edge, forward: made == (ka, kb), pcurve: pcurve.into() });
                }
                if side >= 2 {
                    pieces.reverse();
                    pieces.iter_mut().for_each(|u| u.forward = !u.forward);
                }
                uses.extend(pieces);
            }
            let face = b::Face { nurbs: None, surface: spline_surface(surface), domain: *rect, loops: vec![b::Loop::Edges { edges: uses }] };
            parts.faces.push((face, true));
        }
        let mut bounds = solidcraft_geom::Aabb3::EMPTY;
        for c in &corners {
            bounds.add(solidcore_record::Vec3::new(c[0], c[1], c[2]));
        }
        parts.tolerance = (bounds.diagonal() * 1e-6).max(1e-5);
        parts.vertices = corners.into_iter().map(|point| b::Vertex { point, tolerance: parts.tolerance }).collect();
        for e in &mut parts.edges {
            e.tolerance = parts.tolerance;
        }
        Ok(parts)
    }

    /// `record` with its tolerance fields (the body's, each edge's and each vertex's) set to 0.
    pub(crate) fn masked(record: &b::Brep) -> b::Brep {
        let mut r = record.clone();
        r.tolerance = 0.0;
        r.edges.iter_mut().for_each(|e| e.tolerance = 0.0);
        r.vertices.iter_mut().for_each(|v| v.tolerance = 0.0);
        r
    }
}

#[cfg(test)]
mod tests {
    use solidcore_nurbs::tspline::sheet::{SheetFace, SideCut, Unkeyed, keyed};
    use solidcore_nurbs::tspline::{Cut, TSpline, Tensor};
    use solidcore_record::Vec3;
    use solidcraft_geom::bspline::{HPoint, NurbsSurface};
    use solidcraft_geom::prelude::*;

    use super::before_keys::{self, masked};
    use super::tspline_sheet;
    use crate::fuzz::Rng;

    /// A rational bicubic with uneven knots over a 10 × 8 mm area, bulging up to ~3 mm.
    fn surface(seed: u64) -> TSpline {
        let mut rng = Rng::new(seed);
        let ku = vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.45, 0.5, 0.8, 1.0, 1.0, 1.0, 1.0];
        let kv = vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.6, 1.0, 1.0, 1.0, 1.0];
        let (nu, nv) = (ku.len() - 4, kv.len() - 4);
        let mut pts = Vec::new();
        for j in 0..nv {
            for i in 0..nu {
                pts.push(Vec3::new(10.0 * i as f64 / (nu - 1) as f64, 8.0 * j as f64 / (nv - 1) as f64, 3.0 * rng.unit()));
            }
        }
        let w: Vec<f64> = (0..pts.len()).map(|_| 0.7 + 0.6 * rng.unit()).collect();
        let ctrl = pts.iter().zip(&w).map(|(p, w)| HPoint::weighted(*p, *w)).collect();
        TSpline::from_tensor(&Tensor { degree: [3, 3], knots: [ku, kv], ctrl }).unwrap()
    }

    /// Distance from `p` to the T-spline: nearest of a sample grid, then Gauss–Newton.
    fn distance(ts: &TSpline, p: Vec3) -> f64 {
        let [ds, dt] = ts.domain();
        let n = 24;
        let mut best = (f64::MAX, 0.0, 0.0);
        for i in 0..=n {
            for j in 0..=n {
                let (s, t) = (ds[0] + (ds[1] - ds[0]) * i as f64 / n as f64, dt[0] + (dt[1] - dt[0]) * j as f64 / n as f64);
                let d = ts.eval(s, t).unwrap().dist(p);
                if d < best.0 {
                    best = (d, s, t);
                }
            }
        }
        let (_, mut s, mut t) = best;
        for _ in 0..60 {
            let [q, a, b] = ts.derivs(s, t).unwrap();
            let r = q - p;
            let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
            let det = aa * bb - ab * ab;
            if det.abs() < 1e-30 {
                break;
            }
            let (ga, gb) = (a.dot(r), b.dot(r));
            s = (s - (bb * ga - ab * gb) / det).clamp(ds[0], ds[1]);
            t = (t - (aa * gb - ab * ga) / det).clamp(dt[0], dt[1]);
        }
        ts.eval(s, t).unwrap().dist(p)
    }

    fn check_sheet(ts: &TSpline, faces: usize) {
        let body = tspline_sheet(ts).unwrap();
        assert!(body.is_surface());
        assert_eq!(body.shell_count(), 1);
        assert_eq!(body.face_count(), faces);
        let record = body.record();
        assert!(
            record.edges.iter().all(|e| e.uses.len() == 1 || (e.uses.len() == 2 && e.uses[0].upper != e.uses[1].upper)),
            "neighbours share edges, run opposite ways"
        );
        let euler = body.vertex_count() as i64 - body.edge_count() as i64 + body.face_count() as i64;
        assert_eq!(euler, 1, "one sewn sheet (a disc)");
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        assert!(!mesh.triangles.is_empty());
        // Mesh points lie on the surface (not merely within the tessellation tolerance).
        let step = (mesh.positions.len() / 300).max(1);
        let worst = mesh.positions.iter().step_by(step).map(|p| distance(ts, *p)).fold(0.0, f64::max);
        eprintln!("t-spline sheet: {faces} faces, {} mesh points, farthest checked {worst:e} mm from the surface", mesh.positions.len());
        assert!(worst < 1e-6, "a mesh point is {worst} mm off the T-spline");
    }

    #[test]
    fn regular_tspline_becomes_one_nurbs_face() {
        check_sheet(&surface(1), 1);
    }

    #[test]
    fn generic_planar_tensor_and_trimmed_sheets_keep_their_original_uv_map() {
        use solidcore_ops::eval_surface::ExactSurface;
        let knots = [vec![2.0, 2.0, 2.0, 5.0, 5.0, 5.0], vec![-3.0, -3.0, -3.0, 7.0, 7.0, 7.0]];
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for j in 0..3 {
            for i in 0..3 {
                let (x, y) = ([0.0, 0.1, 1.0][i], [0.0, 0.7, 1.0][j]);
                points.push(Vec3::new(10.0 * x, 4.0 * y, 5.0 + 2.0 * x + 3.0 * y));
                weights.push(1.0 + 0.15 * (i + j) as f64);
            }
        }
        let surface = NurbsSurface::new([2, 2], knots, &points, &weights).unwrap();
        let wire = vec![[2.5, -1.0], [4.5, -1.0], [4.5, 6.0], [2.5, 6.0]];
        for (body, domain) in [
            (super::nurbs_sheet(&surface).unwrap(), surface.domain()),
            (super::nurbs_region_sheet(&surface, &[wire]).unwrap(), [[2.5, 4.5], [-1.0, 6.0]]),
        ] {
            let face = &body.record().faces[0];
            assert_eq!(face.domain, domain);
            let exact = ExactSurface::new(face.parameters()).unwrap();
            for uv in [[2.6, -0.7], [3.1, 2.4], [4.3, 5.8]] {
                assert!(exact.point(uv).unwrap().dist(surface.eval(uv[0], uv[1]).unwrap()) < 1e-11, "original UV map at{uv:?}");
            }
        }
    }
    #[test]
    fn planar_only_regions_preserve_one_face_and_a_nonplanar_singular_chart() {
        let mut points = Vec::new();
        for j in 0..4 {
            for i in 0..4 {
                points.push(Vec3::new(i as f64, j as f64, if (1..3).contains(&i) && (1..3).contains(&j) { 1.0 } else { 0.0 }));
            }
        }
        points[4] = points[1]; // Parallel corner tangents, but a nonplanar interior.
        let surface = NurbsSurface::new([3, 3], std::array::from_fn(|_| vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]), &points, &[1.0; 16]).unwrap();
        let wire = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let exact = super::nurbs_region_sheet(&surface, std::slice::from_ref(&wire)).unwrap();
        let supported = super::nurbs_region_sheet_with_planar_support(&surface, &[wire]).unwrap();
        assert_eq!(supported.face_count(), 1);
        assert_eq!(supported.edge_count(), exact.edge_count());
        assert_eq!(supported.record().faces[0].surface, exact.record().faces[0].surface);
        assert_eq!(supported.record().faces[0].domain, exact.record().faces[0].domain);
        let eval = solidcore_ops::eval_surface::ExactSurface::new(supported.record().faces[0].parameters()).unwrap();
        for uv in [[0.1, 0.2], [0.5, 0.5], [0.8, 0.7]] {
            assert!(eval.point(uv).unwrap().dist(surface.eval(uv[0], uv[1]).unwrap()) < 1e-12);
        }
    }
    #[test]
    fn fitted_planar_tensor_sheets_use_regular_supports_with_exact_rational_trims() {
        use solidcore_ops::eval_curve::ExactCurve;
        use solidcore_ops::eval_surface::ExactSurface;
        use solidcore_record::brep::{self as b, Curve2};
        use solidcraft_feature_forms::primitives::Parameters;
        use solidcraft_geom::bspline::HPoint;
        let cage = Parameters { kind: "plane".into(), dimensions: [10.0; 3], segments: [1; 3], ..Default::default() }.build().unwrap();
        let fitted = cage.fit_patches(0.05).unwrap().patches.remove(0);
        let controls = fitted
            .homogeneous()
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let p = h.project().unwrap();
                HPoint::weighted(Vec3::new(p.x + 0.3 * p.y, 0.7 * p.y, 5.0 + 0.5 * p.x + 0.25 * p.y), [0.8, 1.0, 1.2][i % 3])
            })
            .collect();
        let surface = NurbsSurface::from_homogeneous(fitted.degree(), fitted.knots().clone(), controls).unwrap();
        for body in [
            super::fitted_nurbs_sheet(&surface, 0.0).unwrap().0,
            super::fitted_nurbs_region_sheet(&surface, &[vec![[0.5, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 0.5]]], 0.0).unwrap().0,
            super::nurbs_region_sheet_with_planar_support(&surface, &[vec![[0.5, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 0.5]]]).unwrap(),
        ] {
            let r = body.record();
            assert!(matches!(r.faces[0].surface, b::Surface::Plane { .. }));
            let support = ExactSurface::new(r.faces[0].parameters()).unwrap();
            for boundary in &r.faces[0].loops {
                let b::Loop::Edges { edges } = boundary else { panic!("edge loop") };
                for edge_use in edges {
                    assert!(matches!(&*edge_use.pcurve, Curve2::RationalSpline { .. }));
                    let edge = &r.edges[edge_use.edge as usize];
                    assert!(matches!(edge.curve, b::Curve::RationalSpline { .. }));
                    let exact = ExactCurve::read(edge.parameters()).unwrap();
                    for f in [0.0, 0.13, 0.57, 0.91, 1.0] {
                        let t = edge.interval[0] * (1.0 - f) + edge.interval[1] * f;
                        let uv = solidcore_ops::pcurve::eval(&edge_use.pcurve, t).unwrap();
                        let lifted = support.derivs(uv[0], uv[1]).unwrap().0;
                        assert!(lifted.dist(exact.point(t).unwrap()) < 1e-10);
                    }
                }
            }
            let native = solidcraft_smlib::Brep::from_record(r, true).unwrap();
            assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
            let (sewn, closed) = native.stitch(1e-7).unwrap();
            assert!(!closed);
            assert!(sewn.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
        }
    }

    #[test]
    fn planar_support_never_flattens_a_nonplanar_tensor_interior() {
        let points: Vec<_> = (0..4)
            .flat_map(|j| (0..4).map(move |i| Vec3::new(i as f64, j as f64, if (1..3).contains(&i) && (1..3).contains(&j) { 1e-8 } else { 0.0 })))
            .collect();
        let surface = NurbsSurface::new([3, 3], std::array::from_fn(|_| vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]), &points, &[1.0; 16]).unwrap();
        let (body, deviation) = super::fitted_nurbs_sheet(&surface, 0.0).unwrap();
        assert_eq!(deviation, 0.0);
        assert!(matches!(body.record().faces[0].surface, solidcore_record::brep::Surface::Spline { .. }));
        let exact = solidcore_ops::eval_surface::ExactSurface::new(body.record().faces[0].parameters()).unwrap();
        let centre = exact.derivs(0.5, 0.5).unwrap().0;
        assert!((centre.z - 5.625e-9).abs() < 1e-20);
    }

    // A flat cap's patch as Form Finish meets it on a pipe end: its corner lies on the rim where
    // the rim runs straight through, so its two sides there are in line and the chart is
    // singular at that corner. In the patch's own plane, the side v = 0 runs from (0, -1) along
    // +s and the side u = 0 along -s, and the net between is their sum lifted by 0.15 i j. It is
    // placed 12000 from the origin across a slanted plane: 5 times (s, t) along e1 = (1, 2, 2) / 3
    // and e2 = (2, 1, -2) / 3 from O = (-8000, 8000, -4000), whose normal e1 × e2 is
    // (-2, 2, -1) / 3 and O · n = 12000. The coordinates, near 8000, round at 4.5e-13, and the net
    // lies up to about 1e-12 off its plane through its first point (point and anchor each round):
    // 1/160 of the 64 roundings of what the normal reads (1.7e-10), but 7.7 times those of its
    // extent, 9.75 (1.4e-13). Finish takes it as that plane.
    #[test]
    fn a_flat_patch_with_a_singular_corner_far_across_a_slanted_plane_finishes_as_that_plane() {
        let local = |i: usize, j: usize| {
            let along = [[0.0, -1.0], [0.25, -1.0], [0.5, -0.93], [0.7, -0.7]];
            let back = [[0.0, -1.0], [-0.25, -1.0], [-0.5, -0.93], [-0.7, -0.7]];
            [along[i][0] + back[j][0], along[i][1] + back[j][1] + 1.0 + 0.15 * (i * j) as f64]
        };
        let (o, e1, e2) = ([-8000.0, 8000.0, -4000.0], [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0], [2.0 / 3.0, 1.0 / 3.0, -2.0 / 3.0]);
        let points: Vec<_> = (0..4)
            .flat_map(|j| {
                (0..4).map(move |i| {
                    let [s, t] = local(i, j);
                    let at = |k: usize| o[k] + 5.0 * s * e1[k] + 5.0 * t * e2[k];
                    Vec3::new(at(0), at(1), at(2))
                })
            })
            .collect();
        let surface = NurbsSurface::new([3, 3], std::array::from_fn(|_| vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]), &points, &[1.0; 16]).unwrap();
        let (_, su, sv) = surface.derivs([0.0, 0.0]).unwrap();
        assert!(solidcore_ops::form_curves::transverse_sine(su, sv).is_none_or(|sine| sine < 1e-9), "the corner is singular");
        let (body, deviation) = super::fitted_nurbs_sheet(&surface, 0.05).unwrap();
        assert_eq!(deviation, 0.0);
        let record = body.record();
        assert_eq!(record.faces.len(), 1);
        let &solidcore_record::brep::Surface::Plane { origin, u_axis, v_axis } = &record.faces[0].surface else {
            panic!("{:?}", record.faces[0].surface)
        };
        let [u, v] = [u_axis, v_axis].map(|a| Vec3::new(a[0], a[1], a[2]));
        let normal = Vec3::new(-2.0, 2.0, -1.0) * (1.0 / 3.0);
        // The plane faces as the patch does. At the middle S_u = 5 (0.7125 e1 + 0.9525 e2) and
        // S_v = 5 (-0.7125 e1 + 0.9525 e2), so S_u × S_v points along e1 × e2.
        let (_, su, sv) = surface.derivs([0.5, 0.5]).unwrap();
        assert!(su.cross(sv).dot(normal) > 0.0);
        assert!((u.cross(v).normalized().unwrap() - normal).len() < 1e-12, "{u:?} {v:?}");
        assert!((Vec3::new(origin[0], origin[1], origin[2]) - Vec3::new(o[0], o[1], o[2])).dot(normal).abs() < 1e-9);
        let native = solidcraft_smlib::Brep::from_record(record, true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
    }

    #[test]
    fn planar_support_keeps_curvature_when_translated_far_along_the_plane() {
        let points: Vec<_> = (0..4)
            .flat_map(|j| {
                (0..4).map(move |i| {
                    let z = if (1..3).contains(&i) && (1..3).contains(&j) { 1e-8 } else { 0.0 };
                    Vec3::new(1e9 + i as f64, j as f64, z)
                })
            })
            .collect();
        let surface = NurbsSurface::new([3, 3], std::array::from_fn(|_| vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]), &points, &[1.0; 16]).unwrap();
        let wire = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let body = super::nurbs_region_sheet_with_planar_support(&surface, &[wire]).unwrap();
        let record = body.record();
        let face = &record.faces[0];
        assert!(matches!(face.surface, solidcore_record::brep::Surface::Spline { .. }));
        let exact = solidcore_ops::eval_surface::ExactSurface::new(face.parameters()).unwrap();
        assert!((exact.derivs(0.5, 0.5).unwrap().0.z - 5.625e-9).abs() < 1e-20);
        let [solidcore_record::brep::Loop::Edges { edges }] = face.loops.as_slice() else { panic!("expected one trim") };
        for use_ in edges {
            let edge = &record.edges[use_.edge as usize];
            let t = f64::midpoint(edge.interval[0], edge.interval[1]);
            let p = solidcore_ops::eval_curve::ExactCurve::read(edge.parameters()).unwrap().point(t).unwrap();
            let [u, v] = solidcore_ops::pcurve::eval(&use_.pcurve, t).unwrap();
            assert!(exact.derivs(u, v).unwrap().0.dist(p) < 2e-7);
        }
    }

    #[test]
    fn oblique_trim_edges_share_the_region_extraction_budget() {
        let degree = 4;
        let count = degree + 1;
        let knots: Vec<_> = std::iter::repeat_n(0.0, count).chain(std::iter::repeat_n(1.0, count)).collect();
        let points: Vec<_> = (0..count).flat_map(|v| (0..count).map(move |u| Vec3::new(u as f64, v as f64, 0.0))).collect();
        let surface = NurbsSurface::new([degree; 2], [knots.clone(), knots], &points, &vec![1.0; count * count]).unwrap();
        let a = [0.1, 0.2];
        let b = [0.8, 0.3];
        let c = [0.2, 0.9];
        let budget = 3_000;
        for (start, end) in [(a, b), (b, c), (c, a)] {
            let mut remaining = budget;
            assert!(surface.parameter_line_bounded(start, end, &mut remaining).is_ok());
        }
        let wire = vec![a, b, c];
        let error = super::nurbs_region_sheet_with_budget(&surface, &[wire], budget).unwrap_err();
        assert!(error.to_string().contains("shared work budget"), "{error}");
    }

    #[test]
    fn sculpted_open_subdivision_charts_retain_their_rim_and_pass_native_checks() {
        use solidcraft_feature_forms::primitives::Parameters;
        std::thread::scope(|scope| {
            let handles: Vec<_> = [2usize, 4]
                .into_iter()
                .map(|picked| {
                    scope.spawn(move || {
                        let mut cage =
                            Parameters { kind: "face".into(), dimensions: [10.0; 3], segments: [2; 3], ..Default::default() }.build().unwrap();
                        cage.points[picked].z = 2.0;
                        let fit = cage.fit_patches(0.05).unwrap();
                        let sheets: Vec<_> = std::thread::scope(|ps| {
                            let hs: Vec<_> = fit
                                .patches
                                .iter()
                                .map(|patch| {
                                    ps.spawn(move || {
                                        let exact = super::nurbs_sheet(patch).unwrap();
                                        let (sheet, deviation) = super::fitted_nurbs_sheet(patch, 0.05 - fit.sampled_deviation).unwrap();
                                        assert!(fit.sampled_deviation + deviation <= 0.05);
                                        assert_eq!(deviation, 0.0, "exact pole charts must retain the original fitting error");
                                        let native = solidcraft_smlib::Brep::from_record(sheet.record(), true).unwrap();
                                        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
                                        // Every original rim point remains on an exact output edge;
                                        // the alternative chart changes only the surface's interior fit.
                                        let old = crate::face_geometry(&exact, 0).unwrap();
                                        let new = crate::edge_geometry(&sheet, &(0..sheet.edge_count()).collect::<Vec<_>>()).unwrap();
                                        for edge in old.loops.into_iter().flatten() {
                                            for f in [0.0, 0.13, 0.57, 0.91, 1.0] {
                                                let point = edge.at(f).unwrap().0;
                                                assert!(new.iter().any(|curve| {
                                                    let distance = |t: f64| curve.at(t).unwrap().0.dist(point);
                                                    let best: usize = (0..=32)
                                                        .min_by(|a, b| distance(*a as f64 / 32.0).total_cmp(&distance(*b as f64 / 32.0)))
                                                        .unwrap();
                                                    let mut lo = best.saturating_sub(1) as f64 / 32.0;
                                                    let mut hi = (best + 1).min(32) as f64 / 32.0;
                                                    for _ in 0..72 {
                                                        let a = lo + (hi - lo) / 3.0;
                                                        let b = hi - (hi - lo) / 3.0;
                                                        if distance(a) < distance(b) {
                                                            hi = b;
                                                        } else {
                                                            lo = a;
                                                        }
                                                    }
                                                    distance((lo + hi) * 0.5) < 1e-9
                                                }));
                                            }
                                        }
                                        sheet
                                    })
                                })
                                .collect();
                            hs.into_iter().map(|h| h.join().unwrap()).collect()
                        });
                        let sewn = crate::stitch(&sheets.iter().collect::<Vec<_>>(), 1e-7).unwrap();
                        assert!(sewn.is_surface());
                        assert_eq!(sewn.face_count(), 20);
                        assert_eq!(sewn.edge_count(), 44);
                        let native = solidcraft_smlib::Brep::from_record(sewn.record(), true).unwrap();
                        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
                    })
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }

    #[test]
    fn dissolved_subdivision_cusps_use_exact_pole_charts_and_close_as_cad() {
        use solidcore_ops::eval_curve::ExactCurve;
        use solidcore_ops::eval_surface::ExactSurface;
        use solidcore_record::brep;
        use solidcraft_feature_forms::primitives::Parameters;
        let cube = Parameters { segments: [1; 3], dimensions: [10.0; 3], ..Default::default() }.build().unwrap();
        let cage = cube.dissolve_edge([cube.faces[0][0], cube.faces[0][1]]).unwrap();
        assert!(cage.faces.iter().any(|face| face.len() > 4));
        let fit = cage.fit_patches(0.05).unwrap();
        let mut sheets = Vec::new();
        for patch in &fit.patches {
            let (sheet, additional_error) = super::fitted_nurbs_sheet(patch, 0.05 - fit.sampled_deviation).unwrap();
            assert_eq!(additional_error, 0.0, "pole composition must preserve the source exactly");
            let record = sheet.record();
            let native = solidcraft_smlib::Brep::from_record(record, true).unwrap();
            assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
            for face in &record.faces {
                let support = ExactSurface::new(face.parameters()).unwrap();
                for boundary in &face.loops {
                    let brep::Loop::Edges { edges } = boundary else { panic!("edge loop") };
                    for edge_use in edges {
                        let edge = &record.edges[edge_use.edge as usize];
                        let curve = ExactCurve::read(edge.parameters()).unwrap();
                        for f in [0.0, 0.13, 0.57, 0.91, 1.0] {
                            let t = edge.interval[0] * (1.0 - f) + edge.interval[1] * f;
                            let uv = solidcore_ops::pcurve::eval(&edge_use.pcurve, t).unwrap();
                            assert!(support.point(uv).unwrap().dist(curve.point(t).unwrap()) < 1e-10);
                        }
                    }
                }
            }
            sheets.push(sheet);
        }
        let sewn = crate::stitch(&sheets.iter().collect::<Vec<_>>(), 1e-7).unwrap();
        assert!(!sewn.is_surface());
        assert!(sewn.validity().is_empty());
        assert_eq!(sewn.face_count(), 38);
        let native = solidcraft_smlib::Brep::from_record(sewn.record(), true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
    }

    #[test]
    fn recharted_leaf_trims_keep_original_curves_and_exact_native_pcurves() {
        use solidcore_ops::eval_curve::ExactCurve;
        use solidcore_ops::eval_surface::ExactSurface;
        use solidcore_record::brep;
        use solidcraft_feature_forms::primitives::Parameters;
        let mut cage = Parameters { kind: "face".into(), dimensions: [10.0; 3], segments: [2; 3], ..Default::default() }.build().unwrap();
        cage.points[2].z = 2.0;
        let source = cage.fit_patches(0.05).unwrap().patches.remove(0);
        for wire in [
            vec![[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]],
            vec![[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0]],
            vec![[0.5, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 0.5]],
        ] {
            let exact = super::nurbs_region_sheet(&source, std::slice::from_ref(&wire)).unwrap();
            let (fitted, deviation) = super::fitted_nurbs_region_sheet(&source, &[wire], 0.04).unwrap();
            assert!(deviation <= 0.04);
            let original_curves = crate::edge_geometry(&exact, &(0..exact.edge_count()).collect::<Vec<_>>()).unwrap();
            let record = fitted.record();
            for face in &record.faces {
                let support = ExactSurface::new(face.parameters()).unwrap();
                for boundary in &face.loops {
                    let brep::Loop::Edges { edges } = boundary else { panic!("edge loop") };
                    for edge_use in edges {
                        let edge = &record.edges[edge_use.edge as usize];
                        let curve = ExactCurve::read(edge.parameters()).unwrap();
                        for fraction in [0.0, 0.13, 0.57, 0.91, 1.0] {
                            let t = edge.interval[0] * (1.0 - fraction) + edge.interval[1] * fraction;
                            let point = curve.point(t).unwrap();
                            let uv = solidcore_ops::pcurve::eval(&edge_use.pcurve, t).unwrap();
                            assert!(support.point(uv).unwrap().dist(point) < 1e-7);
                            if edge.uses.len() == 1 {
                                assert!(original_curves.iter().any(|old| {
                                    let distance = |t: f64| old.at(t).unwrap().0.dist(point);
                                    let best: usize =
                                        (0..=32).min_by(|a, b| distance(*a as f64 / 32.0).total_cmp(&distance(*b as f64 / 32.0))).unwrap();
                                    let mut lo = best.saturating_sub(1) as f64 / 32.0;
                                    let mut hi = (best + 1).min(32) as f64 / 32.0;
                                    for _ in 0..72 {
                                        let a = lo + (hi - lo) / 3.0;
                                        let b = hi - (hi - lo) / 3.0;
                                        if distance(a) < distance(b) {
                                            hi = b;
                                        } else {
                                            lo = a;
                                        }
                                    }
                                    distance((lo + hi) * 0.5) < 1e-8
                                }));
                            }
                        }
                    }
                }
            }
            let native = solidcraft_smlib::Brep::from_record(record, true).unwrap();
            assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
        }
    }

    #[test]
    fn sharp_thickened_subdivision_sheet_sews_without_singular_planar_supports() {
        use solidcraft_feature_forms::primitives::Parameters;
        let cage = Parameters { kind: "face".into(), dimensions: [10.0; 3], segments: [2; 3], ..Default::default() }
            .build()
            .unwrap()
            .thicken(2.0, true)
            .unwrap();
        let patches = cage.fit_patches(0.02).unwrap();
        let sheets: Vec<_> = patches.patches.iter().map(|surface| super::fitted_nurbs_sheet(surface, 0.0).unwrap().0).collect();
        let solid = crate::stitch(&sheets.iter().collect::<Vec<_>>(), 1e-7).unwrap();
        assert!(!solid.is_surface());
        assert!(solid.validity().is_empty());
        let native = solidcraft_smlib::Brep::from_record(solid.record(), true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
        let (lo, hi) = native.bounds().unwrap();
        assert!(lo[2].abs() < 1e-10 && (hi[2] - 2.0).abs() < 1e-10);
    }

    #[test]
    fn tspline_with_t_junctions_becomes_sewn_bezier_faces() {
        let ts = surface(2).refine(&[Cut::S { s: 0.33, t0: 0.3, t1: 0.6 }, Cut::T { t: 0.45, s0: 0.2, s1: 0.45 }]).unwrap();
        assert!(!ts.mesh().is_regular());
        let n = ts.bezier_elements().unwrap().len();
        check_sheet(&ts, n);
    }

    /// Four rectangles of a flat sheet over `[0, 1]²` with T-points on the line s = ½ (the left
    /// faces meet at t = ½, the right at t = 0.3), one of them quadratic: an attached sheet's kind
    /// of faces, as `(rectangle, surface)`. The flat sheet (10 s, 8 t, 0) over each rectangle is a
    /// clamped surface of `degree` both ways on the domain's own parameters (even control points
    /// keep the map linear).
    fn rectangles() -> Vec<([[f64; 2]; 2], NurbsSurface)> {
        let piece = |rect: [[f64; 2]; 2], degree: usize| {
            let knots = |[a, z]: [f64; 2]| std::iter::repeat_n(a, degree + 1).chain(std::iter::repeat_n(z, degree + 1)).collect::<Vec<_>>();
            let along = |[a, z]: [f64; 2], k: usize| a + (z - a) * k as f64 / degree as f64;
            let points: Vec<Vec3> = (0..=degree)
                .flat_map(|j| (0..=degree).map(move |i| (i, j)))
                .map(|(i, j)| Vec3::new(10.0 * along(rect[0], i), 8.0 * along(rect[1], j), 0.0))
                .collect();
            let weights = vec![1.0; points.len()];
            (rect, NurbsSurface::new([degree; 2], [knots(rect[0]), knots(rect[1])], &points, &weights).unwrap())
        };
        vec![
            piece([[0.0, 0.5], [0.0, 0.5]], 1),
            piece([[0.0, 0.5], [0.5, 1.0]], 1),
            piece([[0.5, 1.0], [0.0, 0.3]], 1),
            piece([[0.5, 1.0], [0.3, 1.0]], 2),
        ]
    }

    /// `(rectangle, surface)` pairs keyed as an attached sheet's faces are.
    fn keyed_rectangles(faces: &[([[f64; 2]; 2], NurbsSurface)]) -> Vec<SheetFace> {
        let unkeyed =
            faces.iter().map(|(rect, surface)| Unkeyed { surface: surface.clone(), sheet: *rect, cut: SideCut::Iso, rounding: None }).collect();
        keyed(unkeyed).unwrap()
    }

    /// An attached sheet's faces, rectangles of one domain with T-points between them, assemble
    /// into one sewn sheet that passes the B-rep check, each shared side split at the T-points into
    /// edges both faces use.
    #[test]
    fn rectangles_of_one_domain_share_their_edges() {
        let body = super::sheet_body(&keyed_rectangles(&rectangles())).unwrap();
        assert!(body.is_surface());
        assert_eq!(body.shell_count(), 1);
        assert_eq!(body.face_count(), 4);
        // Corners: 3 + 3 along t = 0 and t = 1, and (0, ½), (½, 0.3), (½, ½), (1, 0.3).
        assert_eq!(body.vertex_count(), 10);
        // Sides: 2 + 2 along the rim's t lines, 2 + 2 along its s lines, 3 on s = ½ (split at
        // 0.3 and ½), one on each inner t line.
        assert_eq!(body.edge_count(), 13);
        let record = body.record();
        let shared: Vec<_> = record.edges.iter().filter(|e| e.uses.len() == 2).collect();
        assert_eq!(shared.len(), 5, "the three pieces of s = ½ and the two inner t lines");
        assert!(
            shared.iter().all(|e| e.uses[0].face != e.uses[1].face && e.uses[0].upper != e.uses[1].upper),
            "neighbours share edges, run opposite ways"
        );
        assert!(record.edges.iter().all(|e| e.uses.len() <= 2));
        let native = solidcraft_smlib::Brep::from_record(record, true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid());
    }

    /// Old designs keep their records: the one keyed
    /// assembly gives the record of the assembly it replaced, kept as it was (`before_keys`): vertex,
    /// edge and face order, every curve and pcurve and every tolerance included. Cages:
    /// flat, rational with uneven knots, split once, split at a corner (lines carried across two
    /// frame bands), split and merged back, and rational with T-junctions; each as one face (lines
    /// carried across) and as its Bézier elements. Then the rectangles of an attached sheet, their
    /// tolerances aside.
    #[test]
    fn the_keyed_assembly_keeps_old_records() {
        let flat = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap();
        let split = flat.split_squares(&[[1.5, 1.5]]).unwrap();
        let quarters = [[1.25, 1.25], [1.75, 1.25], [1.25, 1.75], [1.75, 1.75]];
        let cages = [
            flat.clone(),
            surface(1),
            split.clone(),
            flat.split_squares(&[[0.5, 0.5]]).unwrap(),
            split.merge_squares(&quarters).unwrap(),
            surface(2).refine(&[Cut::S { s: 0.33, t0: 0.3, t1: 0.6 }, Cut::T { t: 0.45, s0: 0.2, s1: 0.45 }]).unwrap(),
        ];
        let mut bezier = 0;
        for ts in &cages {
            for one in [ts.as_one_tensor(), ts.clone()] {
                bezier += usize::from(!one.mesh().is_regular());
                let (now, before) = (tspline_sheet(&one).unwrap(), before_keys::tspline_sheet(&one).unwrap());
                assert_eq!(now.record(), before.record());
            }
        }
        assert!(bezier >= 3, "the Bézier assembly is compared too");
        let faces = rectangles();
        let now = super::sheet_body(&keyed_rectangles(&faces)).unwrap();
        assert_eq!(masked(now.record()), masked(before_keys::rectangle_sheet(&faces).unwrap().record()));
    }

    /// Edge tolerances are the derived floors: on a sheet with T-points (a split
    /// cage's Bézier elements) every edge carries its floor from solidcore raised to the sheet's
    /// working tolerance, every vertex the largest of its edges', and the body the working
    /// tolerance; every floor is counted, and a shared edge's is positive. The same sheet moved
    /// 10⁷ mm along x has floors past the working tolerance, which its edges carry.
    #[test]
    fn edge_tolerances_are_the_derived_floors() {
        let split = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap().split_squares(&[[1.5, 1.5]]).unwrap();
        let body = crate::surfaces::PATCH_TOLERANCE;
        for offset in [0.0, 1e7] {
            let points: Vec<Vec3> = split.points().iter().map(|p| *p + Vec3::new(offset, 0.0, 0.0)).collect();
            let ts = TSpline::new(split.mesh().clone(), split.degree(), &points, &split.weights()).unwrap();
            let faces = ts.sheet_faces().unwrap();
            // The floor of each edge, in the order the assembly makes the edges, and how many
            // faces use it.
            let mut floors: Vec<(Option<f64>, usize)> = Vec::new();
            let mut made: Vec<(u32, u32, u32)> = Vec::new();
            for f in &faces {
                for (side, (on, &line)) in f.sides.iter().zip(&f.lines).enumerate() {
                    for (piece, w) in on.windows(2).enumerate() {
                        let id = (w[0].key.min(w[1].key), w[0].key.max(w[1].key), line);
                        let floor = f.tolerance[side][piece];
                        match made.iter().position(|m| *m == id) {
                            Some(k) => {
                                assert_eq!(floors[k].0, floor, "both faces carry the edge's floor");
                                floors[k].1 += 1;
                            }
                            None => {
                                made.push(id);
                                floors.push((floor, 1));
                            }
                        }
                    }
                }
            }
            let parts = solidcore_ops::tspline_sheet::sheet_record(&faces, body).unwrap();
            assert_eq!(parts.tolerance, body);
            assert_eq!(parts.edges.len(), floors.len());
            // the record is in canonical order: each edge's tolerance is its floor raised to the
            // sheet's, compared as a whole list
            let mut wanted: Vec<f64> = floors
                .iter()
                .map(|&(floor, uses)| {
                    let floor = floor.expect("a plain sheet's floors are all counted");
                    assert!(floor >= 0.0 && (uses == 1 || floor > 0.0), "a shared edge's floor is positive: {floor}");
                    floor.max(body)
                })
                .collect();
            let mut made_tolerances: Vec<f64> = parts.edges.iter().map(|e| e.tolerance).collect();
            wanted.sort_by(f64::total_cmp);
            made_tolerances.sort_by(f64::total_cmp);
            assert_eq!(made_tolerances, wanted);
            for (k, v) in parts.vertices.iter().enumerate() {
                let at = parts.edges.iter().filter(|e| e.vertices.contains(&(k as u32))).map(|e| e.tolerance).fold(body, f64::max);
                assert_eq!(v.tolerance, at);
            }
            let past = parts.edges.iter().any(|e| e.tolerance > body);
            assert_eq!(past, offset > 0.0, "floors pass the working tolerance only far from the origin (offset {offset})");
        }
    }

    #[test]
    fn hostile_tsplines_never_panic() {
        let base = surface(3);
        let n = base.mesh().vertices().len();
        let mesh = base.mesh().clone();
        // Every control point at one place, enormous coordinates, a needle-thin patch.
        let cases: Vec<Vec<Vec3>> = vec![
            vec![Vec3::new(1.0, 2.0, 3.0); n],
            (0..n).map(|k| Vec3::new(1e300, -1e300, k as f64 * 1e299)).collect(),
            (0..n).map(|k| Vec3::new(k as f64 * 1e-12, 0.0, 0.0)).collect(),
        ];
        for pts in cases {
            let Ok(ts) = TSpline::new(mesh.clone(), [3, 3], &pts, &vec![1.0; n]) else { continue };
            if let Ok(body) = tspline_sheet(&ts) {
                let _ = body.mesh(&crate::MeshTolerance::chord(0.01));
            }
            if let Ok(r) = ts.refine(&[Cut::S { s: 0.33, t0: 0.3, t1: 0.6 }])
                && let Ok(body) = tspline_sheet(&r)
            {
                let _ = body.mesh(&crate::MeshTolerance::chord(0.01));
            }
        }
    }
}
