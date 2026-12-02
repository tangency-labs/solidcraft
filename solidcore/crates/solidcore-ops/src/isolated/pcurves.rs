//! SMLib's own pcurves for a face's uses that have no closed form (an approximated intersection
//! curve on a cone, a file's spline edge on a spline surface): the face goes to SMLib alone, an
//! open sheet, with the trims it has and without the others, and SMLib makes those as it makes
//! every trim it needs (`SmEdgeuse::GetOrCreateUVTrimCurve`, when the body is exported). They are
//! SMLib's, relayed as it holds them on the record's parameters; nothing here fits a curve.

use crate::isolated::vec::Vec3Geom as _;
use std::collections::HashSet;

use crate::pcurve::{TrimFace, Trims, SURFACE_GAP_MARGIN};
use solidcore_record::brep::{
    self as b, Curve2, EdgeUseRef, Loop, OrientedEdge, OrientedFace, Region, Shell, Vertex,
};

/// [`Trims`] by SMLib, with #18166's proved raise: every caller, the repair of a face included.
#[derive(Clone, Copy, Debug, Default)]
pub struct SmlibTrims;

impl Trims for SmlibTrims {
    fn trims(&self, face: &TrimFace<'_>) -> Result<Vec<Vec<Curve2>>, String> {
        trims(face, false).map_err(|e| format!("SMLib pcurves: {e}"))
    }
}

/// [`SmlibTrims`] of a file's translation: a file builds every trim of every face it reads,
/// so its trims raise their edges by upstream's sampled distance, not a proved one, which
/// cost many times the translation. A repair keeps [`SmlibTrims`]'s proved raise: it rebuilds
/// one face, and #18166 fixed the tolerance growth of repeated refits.
#[derive(Clone, Copy, Debug, Default)]
pub struct SmlibImportTrims;

impl Trims for SmlibImportTrims {
    fn trims(&self, face: &TrimFace<'_>) -> Result<Vec<Vec<Curve2>>, String> {
        trims(face, true).map_err(|e| format!("SMLib pcurves: {e}"))
    }
}

/// `sampled`: raise the trims' edges by upstream's sampled distance, as a file import asks
/// ([`SmlibImportTrims`]); else by #18166's proved one ([`SmlibTrims`]).
fn trims(face: &TrimFace<'_>, sampled: bool) -> Result<Vec<Vec<Curve2>>, String> {
    let (record, bare) = sheet(face)?;
    let mut arrays = crate::isolated::import::arrays_with_bare_uses(&record, &bare)
        .map_err(|e| e.to_string())?;
    let import = |a: &crate::isolated::import::Arrays| {
        crate::isolated::Brep::from_arrays(a).map_err(|e| e.to_string())
    };
    let mut body = import(&arrays)?;
    if cover_gaps(&body, face, &bare, &mut arrays)? {
        body = import(&arrays)?;
    }
    // SMLib's trims are made by dropping each edge onto the surface, and an edge that lies farther
    // off it than its tolerance never drops well enough: each span fails its test again at every
    // halving, over every edge and retry, without end. The work is limited, by its own count.
    let limit = work_limit(face);
    let (made, spent) = crate::isolated::stop::within_polls(limit, || {
        if sampled {
            body.to_native_ordered_sampled_trims()
        } else {
            body.to_native_ordered()
        }
    });
    let (out, order) = made.map_err(|e| {
        if spent {
            "the face's edges lie too far off its surface for SMLib to make their trims within the work allowed".to_string()
        } else {
            e.to_string()
        }
    })?;
    let [made] = out.faces.as_slice() else {
        return Err(format!("SMLib made {} faces of one", out.faces.len()));
    };
    let made_uses: Vec<&OrientedEdge> = made
        .loops
        .iter()
        .flat_map(|l| match l {
            Loop::Edges { edges } => edges.as_slice(),
            Loop::Vertex { .. } => &[],
        })
        .collect();
    // SMLib keeps the edges in the order they came; the record renumbers them.
    let edge_of = |u: u32| {
        order
            .edges
            .get(u as usize)
            .copied()
            .ok_or("an edge SMLib lost")
    };
    // A sheet's loops come back the way SMLib runs them, which may be against ours: a use is the
    // same pcurve either way (on its edge's interval in its curve's direction), and the loop's
    // way round is read from an edge the face uses once.
    let ours = face.loops.iter().flatten();
    let once = ours
        .clone()
        .find(|u| ours.clone().filter(|v| v.edge == u.edge).count() == 1)
        .ok_or("a face of seam edges only")?;
    let at = edge_of(once.edge)?;
    let reversed = made_uses
        .iter()
        .find(|m| m.edge as usize == at)
        .ok_or("a use SMLib did not keep")?
        .forward
        != once.forward;
    // Each edge's tolerance as SMLib held it (raised where it lies off the surface).
    let held = arrays
        .reals
        .get(&crate::isolated::flat::EDGE_TOLERANCE)
        .ok_or("edge tolerances")?;
    let mut result = Vec::with_capacity(face.loops.len());
    for l in &face.loops {
        let mut pcs = Vec::with_capacity(l.len());
        for u in l {
            let e = edge_of(u.edge)?;
            let edge = out.edges.get(e).ok_or("an edge SMLib lost")?;
            let ours = face.edges.get(u.edge as usize).ok_or("edge reference")?;
            let found = made_uses
                .iter()
                .find(|m| m.edge as usize == e && m.forward == (u.forward != reversed));
            let pc = found.ok_or("a use SMLib did not keep")?.pcurve.clone();
            let tolerance = held
                .get(u.edge as usize)
                .copied()
                .unwrap_or(ours.tolerance)
                .max(ours.tolerance);
            // How far each end may move: within its vertex's tolerance where the caller covers the
            // gap ([`TrimFace::vertex_tolerances`]), else within the edge's.
            let reach = ours.vertices.map(|v| {
                face.vertex_tolerances
                    .get(v as usize)
                    .copied()
                    .unwrap_or(0.0)
            });
            pcs.push(on_our_interval(pc, ours, edge.interval, tolerance, reach)?);
        }
        result.push(pcs);
    }
    Ok(result)
}

/// The work SMLib may do making a face's trims, in the kernel's checks for a stop. A drop that
/// succeeds takes a few checks a span of its edge's curve; the limit is far above that, and
/// grows with the knots the edges' curves have.
// Measured on GitHub's runners on the five spring-wire files of #20575 (one face of about 115 edge
// knots, so 8000 + 100 per knot was ~19500 checks): faces that trim in a second used 8698, 15742,
// 20116 and 44828 checks, so that limit refused two good faces. Ten times it leaves more than four
// times the largest good count, and the face that never finishes is still refused in about 13 s.
fn work_limit(face: &TrimFace<'_>) -> u64 {
    const BASE: u64 = 80_000;
    const PER_KNOT: u64 = 1_000;
    let knots = face.edges.iter().fold(0u64, |sum, e| {
        let count = match e.nurbs.unwrap_or(e.curve) {
            b::Curve::Spline { knots, .. } | b::Curve::RationalSpline { knots, .. } => knots.len(),
            b::Curve::Polyline { points } => points.len(),
            _ => 8,
        };
        sum.saturating_add(u64::try_from(count).unwrap_or(u64::MAX))
    });
    BASE.saturating_add(PER_KNOT.saturating_mul(knots))
}

/// Each bare use's edge measured against the face's surface as SMLib measures it (over the
/// surface's own domain: an edge run a few um past its patch measures how far), and its
/// `EDGE_TOLERANCE` in `arrays` raised to cover that gap with [`SURFACE_GAP_MARGIN`]: SMLib keeps
/// an edge whole when making its trim only when its zone tolerance (half that) covers the gap, and
/// otherwise trims the edge back to the patch. Whether any was raised; an edge farther off than
/// SMLib's tolerances reach is refused with how far.
fn cover_gaps(
    body: &crate::isolated::Brep,
    face: &TrimFace<'_>,
    bare: &HashSet<(u32, u32, u32)>,
    arrays: &mut crate::isolated::import::Arrays,
) -> Result<bool, String> {
    let mut edges: Vec<usize> = Vec::new();
    for (li, l) in face.loops.iter().enumerate() {
        for (p, u) in l.iter().enumerate() {
            let (Ok(li), Ok(p)) = (u32::try_from(li), u32::try_from(p)) else {
                return Err("too many uses".into());
            };
            if bare.contains(&(0, li, p)) && !edges.contains(&(u.edge as usize)) {
                edges.push(u.edge as usize);
            }
        }
    }
    let mut raised = false;
    for e in edges {
        let gap = body.edge_face_distance(e, 0).map_err(|e| e.to_string())?;
        let need = SURFACE_GAP_MARGIN * gap;
        let tolerances = arrays
            .reals
            .get_mut(&crate::isolated::flat::EDGE_TOLERANCE)
            .ok_or("edge tolerances")?;
        let given = tolerances.get_mut(e).ok_or("edge reference")?;
        if need <= *given {
            continue;
        }
        if !(need <= crate::isolated::flat::MAX_TOLERANCE) {
            return Err(format!("an edge lies {gap} mm off the face's surface"));
        }
        *given = need;
        raised = true;
    }
    Ok(raised)
}

/// A pcurve SMLib made on its edge's interval `theirs`, on ours. SMLib may set an edge's end to
/// a parameter of its own (a knot its vertex lies at, the end of the part on the face: where an
/// edge runs past its face's patch, SMLib ends it where its drop onto the patch ends, when that
/// is within the edge's cross-section tolerance of its vertex; where an edge's first few um lie
/// across a closed patch's seam, SMLib drops that piece and starts the edge on the seam): where
/// each end it chose is within `tolerance` of ours on the edge's curve (the edge's tolerance as
/// SMLib held it, [`cover_gaps`]), or within `reach` of it (that end's vertex's tolerance, where
/// the caller covers the gap the move makes, [`TrimFace::vertex_tolerances`]), the pcurve is
/// mapped onto our interval by the affine change of parameter (exact for a B-spline: its knots
/// move), and the record's check measures it against the edge as any pcurve. Farther is SMLib
/// trimming the edge, refused with how far.
pub(crate) fn on_our_interval(
    pc: Curve2,
    ours: &crate::pcurve::TrimEdge<'_>,
    theirs: [f64; 2],
    tolerance: f64,
    reach: [f64; 2],
) -> Result<Curve2, String> {
    let [a, b] = ours.interval;
    let [c, d] = theirs;
    if a == c && b == d {
        return Ok(pc);
    }
    let curve = crate::isolated::eval::CurveEval::new(ours.nurbs.unwrap_or(ours.curve))
        .map_err(|e| e.to_string())?;
    let at = |t: f64| {
        curve
            .point(t)
            .ok_or_else(|| format!("the edge's curve has no point at {t}"))
    };
    let moved = [at(a)?.dist(at(c)?), at(b)?.dist(at(d)?)];
    let within = moved.iter().zip(reach).all(|(m, r)| *m <= tolerance.max(r));
    if !within || !(d > c) {
        let shift = moved[0].max(moved[1]);
        return Err(format!(
            "SMLib moved an edge's interval from {:?} to {:?}, its ends {shift} mm along its curve (tolerance {tolerance} mm, its vertices' {reach:?} mm)",
            ours.interval, theirs
        ));
    }
    let map = |k: f64| {
        if k == c {
            a
        } else if k == d {
            b
        } else {
            a + (k - c) * ((b - a) / (d - c))
        }
    };
    Ok(match pc {
        Curve2::Spline { knots, points } => Curve2::Spline {
            knots: knots.into_iter().map(map).collect(),
            points,
        },
        Curve2::RationalSpline { knots, homogeneous } => Curve2::RationalSpline {
            knots: knots.into_iter().map(map).collect(),
            homogeneous,
        },
    })
}

/// The face as a one-face open sheet, and its uses that go without trims.
fn sheet(face: &TrimFace<'_>) -> Result<(b::Brep, HashSet<(u32, u32, u32)>), String> {
    let mut edges: Vec<b::Edge> = face
        .edges
        .iter()
        .map(|e| b::Edge {
            curve: e.curve.clone(),
            nurbs: e.nurbs.cloned(),
            interval: e.interval,
            vertices: e.vertices,
            tolerance: e.tolerance,
            uses: Vec::new(),
        })
        .collect();
    let mut bare = HashSet::new();
    let mut loops = Vec::with_capacity(face.loops.len());
    for (li, l) in face.loops.iter().enumerate() {
        let li = u32::try_from(li).map_err(|_| "too many loops")?;
        let mut uses = Vec::with_capacity(l.len());
        for (p, u) in l.iter().enumerate() {
            let p = u32::try_from(p).map_err(|_| "too many uses")?;
            let edge = edges.get_mut(u.edge as usize).ok_or("edge reference")?;
            edge.uses.push(EdgeUseRef {
                face: 0,
                r#loop: li,
                position: p,
                upper: !u.forward,
            });
            let pcurve = match &u.pcurve {
                Some(pc) => pc.clone(),
                None => {
                    bare.insert((0, li, p));
                    // Not read: the use goes without a trim (`arrays_with_bare_uses`).
                    Curve2::Spline {
                        knots: vec![
                            edge.interval[0],
                            edge.interval[0],
                            edge.interval[1],
                            edge.interval[1],
                        ],
                        points: vec![[0.0; 2]; 2],
                    }
                }
            };
            uses.push(OrientedEdge {
                edge: u.edge,
                forward: u.forward,
                pcurve,
            });
        }
        loops.push(Loop::Edges { edges: uses });
    }
    let vertices = face
        .vertices
        .iter()
        .map(|&point| Vertex {
            point,
            tolerance: face.tolerance,
        })
        .collect();
    let record = b::Brep {
        version: b::VERSION,
        tolerance: face.tolerance,
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: Vec::new(),
        }],
        faces: vec![b::Face {
            surface: face.surface.clone(),
            nurbs: face.nurbs.cloned(),
            domain: face.domain,
            loops,
        }],
        edges,
        vertices,
    };
    Ok((record, bare))
}
