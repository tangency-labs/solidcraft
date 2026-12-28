//! A T-spline sheet's keyed faces (`solidcore_nurbs::tspline::sheet`) as one record: the one
//! assembly every T-spline sheet goes through, plain or attached, which the kernel adapter makes
//! its sheet bodies of and Fill sews.
//!
//! Vertices by point key, edges by their two point keys and their line (two pieces with the same
//! ends on different lines are two edges), each edge's curve cut from the first face that meets it
//! as that face says ([`SheetFace::piece_curve`]), its pcurve on each face a straight line in that
//! face's parameters. Walking the faces, their sides and the pieces of each side in order and
//! making vertices at first sight gives the order the tensor, Bézier and rectangle assemblies it
//! replaced gave. Each edge's tolerance is its rounding floor raised to the body's, each vertex's
//! the largest of its edges' (validity-and-tolerances.md §5.2).
//!
//! The faces go in shells: faces joined by an edge are in one shell, shells in the order of their
//! first face, each shell's faces in face order, each face along its surface's natural normal. Every
//! shell lies in the infinite region, and a closed one (each of its edges used twice) bounds a
//! region of its own. Then the record is put in canonical order (docs/native-brep.md).
//!
//! Sequencing only: every curve and point comes from `solidcore_nurbs`' sheet faces (their piece
//! curves and their corners' projections); this module numbers them.
//!
//! Not upstream. Moved from the kernel adapter's `keyed_faces` (`crates/kernel-solidcore`), bit for
//! bit, so the adapter and Fill share it.

use std::collections::{BTreeMap, HashMap};

use solidcore_nurbs::spline::{HPoint, NurbsSurface};
use solidcore_nurbs::tspline::sheet::SheetFace;
use solidcore_record::brep::{
    Brep, Curve, Curve2, Edge, Face, Loop, OrientedEdge, OrientedFace, Region, Shell, Surface,
    Vertex, VERSION,
};

use crate::{Error, Result};

/// A defect of the sheet's own faces: a cause that names no user choice.
fn defect(what: &str) -> Error {
    Error::Internal(format!("a T-spline sheet's faces: {what}"))
}

fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| Error::Argument)
}

/// A NURBS surface as a record surface (a plain B-spline where every weight is 1).
fn spline_surface(n: &NurbsSurface) -> Surface {
    let [nu, nv] = n.count();
    let [ku, kv] = n.knots().clone();
    if n.homogeneous().iter().all(|h| h.w == 1.0) {
        let points = (0..nu)
            .map(|i| {
                (0..nv)
                    .map(|j| {
                        let h = n.point(i, j);
                        [h.x, h.y, h.z]
                    })
                    .collect()
            })
            .collect();
        return Surface::Spline {
            u_knots: ku,
            v_knots: kv,
            points,
        };
    }
    let homogeneous = (0..nu)
        .map(|i| {
            (0..nv)
                .map(|j| {
                    let h = n.point(i, j);
                    [h.x, h.y, h.z, h.w]
                })
                .collect()
        })
        .collect();
    Surface::RationalSpline {
        u_knots: ku,
        v_knots: kv,
        homogeneous,
    }
}

/// The NURBS curve of homogeneous control points `ctrl` on `knots` as a record curve, and its
/// interval.
fn spline_curve(ctrl: &[HPoint], knots: Vec<f64>) -> Result<(Curve, [f64; 2])> {
    let degree = knots
        .len()
        .checked_sub(ctrl.len() + 1)
        .filter(|d| *d >= 1)
        .ok_or_else(|| defect("a side's knots"))?;
    let interval = [
        *knots.get(degree).ok_or_else(|| defect("a side's knots"))?,
        *knots
            .get(ctrl.len())
            .ok_or_else(|| defect("a side's knots"))?,
    ];
    let curve = if ctrl.iter().all(|h| h.w == 1.0) {
        Curve::Spline {
            knots,
            points: ctrl.iter().map(|h| [h.x, h.y, h.z]).collect(),
        }
    } else {
        Curve::RationalSpline {
            knots,
            homogeneous: ctrl.iter().map(|h| [h.x, h.y, h.z, h.w]).collect(),
        }
    };
    Ok((curve, interval))
}

/// The pcurve of an edge along a straight line of its face's parameters, from `a` at the
/// interval's start to `z` at its end.
fn uv_line(a: [f64; 2], z: [f64; 2], [t0, t1]: [f64; 2]) -> Curve2 {
    Curve2::Spline {
        knots: vec![t0, t0, t1, t1],
        points: vec![a, z],
    }
}

/// The record vertex of point key `key`, made at first sight at `h`'s position.
fn corner(
    verts: &mut BTreeMap<u32, u32>,
    corners: &mut Vec<[f64; 3]>,
    key: u32,
    h: HPoint,
) -> Result<u32> {
    if let Some(v) = verts.get(&key) {
        return Ok(*v);
    }
    let q = h
        .project()
        .ok_or_else(|| defect("a corner has no position"))?;
    let v = index(corners.len())?;
    corners.push([q.x, q.y, q.z]);
    verts.insert(key, v);
    Ok(v)
}

/// A sheet's keyed faces as one record in canonical order (module notes), its edges shared where
/// the faces' keys meet, the body's tolerance `tolerance` (finite, positive).
///
/// # Errors
/// [`Error::Argument`] for no face or a tolerance that is not finite and positive;
/// [`Error::Internal`] for faces that make no record (a rectangle outside its surface's domain,
/// an empty side, knots that do not fit their points): a defect of the sheet;
/// [`Error::Record`] for a record the canonical order refuses.
pub fn sheet_record(faces: &[SheetFace], tolerance: f64) -> Result<Brep> {
    if faces.is_empty() || !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(Error::Argument);
    }
    for f in faces {
        let inside = f
            .rect
            .into_iter()
            .zip(f.surface.domain())
            .all(|([a, z], [lo, hi])| {
                a.is_finite() && z.is_finite() && lo <= a && a < z && z <= hi
            });
        if !inside {
            return Err(defect(
                "a face's rectangle is not inside its surface's domain",
            ));
        }
    }
    let mut verts: BTreeMap<u32, u32> = BTreeMap::new();
    // each edge by its ends' keys and its line, in the direction it was made
    let mut made: BTreeMap<(u32, u32, u32), u32> = BTreeMap::new();
    let mut edges: Vec<Edge> = Vec::new();
    let mut floors: Vec<Option<f64>> = Vec::new();
    let mut corners: Vec<[f64; 3]> = Vec::new();
    let mut records: Vec<Face> = Vec::new();
    for f in faces {
        let mut uses: Vec<OrientedEdge> = Vec::new();
        // side 0: v = v0, 1: u = u1, 2: v = v1, 3: u = u0, each with its parameter rising;
        // sides 2 and 3 are walked backwards
        for (side, (on, &line)) in f.sides.iter().zip(&f.lines).enumerate() {
            let mut pieces = Vec::new();
            for (piece, w) in on.windows(2).enumerate() {
                let [a, z] = w else { continue };
                let (ka, kb) = (a.key, z.key);
                let (edge, forward) = match (made.get(&(ka, kb, line)), made.get(&(kb, ka, line))) {
                    (Some(e), _) => (*e, true),
                    (None, Some(e)) => (*e, false),
                    (None, None) => {
                        let (knots, seg) = f
                            .piece_curve(side, piece)
                            .map_err(|e| defect(&e.to_string()))?;
                        let (Some(&first), Some(&last)) = (seg.first(), seg.last()) else {
                            return Err(defect("an empty side"));
                        };
                        let vertices = [
                            corner(&mut verts, &mut corners, ka, first)?,
                            corner(&mut verts, &mut corners, kb, last)?,
                        ];
                        let (curve, interval) = spline_curve(&seg, knots)?;
                        let e = index(edges.len())?;
                        edges.push(Edge {
                            nurbs: None,
                            curve,
                            interval,
                            vertices,
                            tolerance: 0.0,
                            uses: Vec::new(),
                        });
                        floors.push(
                            f.tolerance
                                .get(side)
                                .and_then(|t| t.get(piece))
                                .copied()
                                .flatten(),
                        );
                        made.insert((ka, kb, line), e);
                        (e, true)
                    }
                };
                let interval = edges
                    .get(edge as usize)
                    .map(|e| e.interval)
                    .ok_or_else(|| defect("an edge reference"))?;
                let (from, to) = if forward { (a.at, z.at) } else { (z.at, a.at) };
                pieces.push(OrientedEdge {
                    edge,
                    forward,
                    pcurve: uv_line(f.uv(side, from), f.uv(side, to), interval).into(),
                });
            }
            if side >= 2 {
                pieces.reverse();
                for u in &mut pieces {
                    u.forward = !u.forward;
                }
            }
            uses.extend(pieces);
        }
        records.push(Face {
            nurbs: None,
            surface: spline_surface(&f.surface),
            domain: f.rect,
            loops: vec![Loop::Edges { edges: uses }],
        });
    }
    // each edge its floor raised to the body's tolerance, each vertex the largest of its edges'
    let mut at_vertex = vec![tolerance; corners.len()];
    for (e, floor) in edges.iter_mut().zip(&floors) {
        e.tolerance = floor.map_or(tolerance, |x| x.max(tolerance));
        for v in e.vertices {
            if let Some(t) = at_vertex.get_mut(v as usize) {
                *t = t.max(e.tolerance);
            }
        }
    }
    let vertices = corners
        .into_iter()
        .zip(at_vertex)
        .map(|(point, tolerance)| Vertex { point, tolerance })
        .collect();
    let loose = loose_record(records, edges, vertices, tolerance)?;
    loose
        .canonical()
        .map(|p| p.brep)
        .map_err(|e| Error::Record(format!("a sheet's faces into a record: {}", e.0)))
}

/// The edges each face's loops use, in order.
fn uses_of(f: &Face) -> impl Iterator<Item = u32> + '_ {
    f.loops.iter().flat_map(|l| match l {
        Loop::Edges { edges } => edges.iter().map(|u| u.edge).collect::<Vec<_>>(),
        Loop::Vertex { .. } => Vec::new(),
    })
}

/// The faces in shells (module notes): faces joined by an edge are in one shell, shells in the
/// order of their first face, each shell's faces in face order.
fn shells(faces: &[Face], edges: usize) -> Result<Vec<Vec<usize>>> {
    let n = faces.len();
    let mut root: Vec<usize> = (0..n).collect();
    let find = |root: &[usize], mut i: usize| {
        while let Some(&g) = root.get(i).filter(|g| **g != i) {
            i = g;
        }
        i
    };
    let mut first: Vec<Option<usize>> = vec![None; edges];
    for (fi, f) in faces.iter().enumerate() {
        for e in uses_of(f) {
            let slot = first
                .get_mut(e as usize)
                .ok_or_else(|| defect("an edge reference"))?;
            match *slot {
                None => *slot = Some(fi),
                Some(other) => {
                    let (a, c) = (find(&root, other), find(&root, fi));
                    if let Some(g) = root.get_mut(a.max(c)) {
                        *g = a.min(c);
                    }
                }
            }
        }
    }
    let mut shells: Vec<Vec<usize>> = Vec::new();
    let mut shell_of: HashMap<usize, usize> = HashMap::new();
    for fi in 0..n {
        let s = *shell_of.entry(find(&root, fi)).or_insert_with(|| {
            shells.push(Vec::new());
            shells.len() - 1
        });
        if let Some(list) = shells.get_mut(s) {
            list.push(fi);
        }
    }
    Ok(shells)
}

/// The faces, edges and vertices as one record before its canonical order (module notes): every
/// shell in the infinite region, a closed one bounding a region of its own.
fn loose_record(
    faces: Vec<Face>,
    edges: Vec<Edge>,
    vertices: Vec<Vertex>,
    tolerance: f64,
) -> Result<Brep> {
    let groups = shells(&faces, edges.len())?;
    let mut regions = vec![Region {
        shells: Vec::new(),
        void: false,
    }];
    let mut shell_records = Vec::with_capacity(groups.len());
    for (s, members) in groups.iter().enumerate() {
        let mut count: HashMap<u32, usize> = HashMap::new();
        let mut list = Vec::with_capacity(members.len());
        for &fi in members {
            let f = faces.get(fi).ok_or_else(|| defect("a face reference"))?;
            for e in uses_of(f) {
                *count.entry(e).or_default() += 1;
            }
            list.push(OrientedFace {
                face: index(fi)?,
                forward: true,
            });
        }
        shell_records.push(Shell::Faces {
            faces: list,
            wires: Vec::new(),
        });
        let s = index(s)?;
        if let Some(infinite) = regions.first_mut() {
            infinite.shells.push(s);
        }
        if count.values().all(|c| *c >= 2) {
            regions.push(Region {
                shells: vec![s],
                void: false,
            });
        }
    }
    Ok(Brep {
        version: VERSION,
        tolerance,
        regions,
        shells: shell_records,
        faces,
        edges,
        vertices,
    })
}
