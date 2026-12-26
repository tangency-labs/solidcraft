//! Geometric agreement of a record (docs/native-brep.md, "Validation and trust"): what a kernel
//! assumes when it builds topology from the records without checking them itself. Each edge's
//! curve meets its vertices at its interval's ends; each oriented edge's pcurve, lifted through
//! its face's surface, lies on the edge's curve at the interval's ends and middle, and continues
//! the use before it without jumping a period; each edge loop's pcurves enclose (u, v) area,
//! one loop of each face counter-clockwise about the natural normal (the outer) and the rest
//! clockwise; each vertex loop's vertex lies on its surface.
//!
//! The winding check reports only errors established by certified signed-area bounds.
//! The other checks sample three points
//! of each edge, [`AREA_SAMPLES`] of each use and one projection per vertex loop.
//! Every distance is held to the record's own tolerance:
//! an edge's for its pcurves, an edge's and its vertex's together where they meet, a vertex's on
//! its surface. A point that cannot be evaluated is an error, never a panic.
//!
//! Origin: SolidCraft's `crates/geom/src/brep/geometry.rs` (MIT OR Apache-2.0), moved here with
//! its history (RFC 0003). It reads the record through a plain view of it ([`Edge`], [`Vertex`],
//! [`Face`]) in the kernel's evaluation types, which `solidcore-ops`' `record_check::agreement`
//! builds from a record.
use super::pcurve::loop_is_clockwise;
use super::vec::{v3, VecExt};
use super::{Curve, Curve2, CurveEval, Surface, SurfaceEval};

/// An edge as the check reads it: the curve it is parameterised on (its NURBS form where it has
/// one), its interval there, its vertices (into the vertex list) and its tolerance.
#[derive(Clone, Copy, Debug)]
pub struct Edge<'a> {
    /// The curve the edge's interval is on.
    pub curve: &'a Curve,
    /// The edge's interval.
    pub interval: [f64; 2],
    /// Its start and end vertices.
    pub vertices: [u32; 2],
    /// Its tolerance.
    pub tolerance: f64,
}

/// A vertex: its point and tolerance.
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    /// The point.
    pub point: [f64; 3],
    /// Its tolerance.
    pub tolerance: f64,
}

/// One oriented edge of an edge loop: its edge (into the edge list), whether the loop runs along
/// it, and its pcurve.
#[derive(Clone, Copy, Debug)]
pub struct Use<'a> {
    /// Into the edge list.
    pub edge: u32,
    /// Whether the loop runs along the edge.
    pub forward: bool,
    /// The use's pcurve.
    pub pcurve: &'a Curve2,
}

/// A face's loop: a single vertex, or edge uses.
#[derive(Clone, Debug)]
pub enum Loop<'a> {
    /// A vertex loop (into the vertex list).
    Vertex(u32),
    /// An edge loop.
    Edges(Vec<Use<'a>>),
}

/// A face: the surface its parameters are on (its NURBS form where it has one), and its loops.
#[derive(Clone, Debug)]
pub struct Face<'a> {
    /// The surface the face's (u, v) are on.
    pub surface: &'a Surface,
    /// Its loops.
    pub loops: Vec<Loop<'a>>,
}

/// A record as the check reads it.
#[derive(Clone, Copy, Debug)]
pub struct View<'a> {
    /// The edges.
    pub edges: &'a [Edge<'a>],
    /// The vertices.
    pub vertices: &'a [Vertex],
    /// The faces.
    pub faces: &'a [Face<'a>],
}

/// Where a record disagrees with itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Record {
    /// `edges[edge]`.
    Edge(u32),
    /// `faces[face]`.
    Face(u32),
    /// `faces[face].loops[loop].edges[position]`.
    Use {
        /// The face.
        face: u32,
        /// The loop.
        r#loop: u32,
        /// The use's position in the loop.
        position: u32,
    },
    /// `faces[face].loops[loop]`, a vertex loop.
    VertexLoop {
        /// The face.
        face: u32,
        /// The loop.
        r#loop: u32,
    },
    /// `faces[face].loops[loop]`, an edge loop.
    Loop {
        /// The face.
        face: u32,
        /// The loop.
        r#loop: u32,
    },
}

impl std::fmt::Display for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Record::Edge(e) => write!(f, "edge {e}"),
            Record::Face(i) => write!(f, "face {i}"),
            Record::Use {
                face,
                r#loop,
                position,
            } => write!(f, "face {face} loop {loop} use {position}"),
            Record::VertexLoop { face, r#loop } | Record::Loop { face, r#loop } => {
                write!(f, "face {face} loop {loop}")
            }
        }
    }
}

/// What disagrees.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Problem {
    /// Two points that should coincide are `gap` mm apart, more than `tolerance`.
    #[error("{what} by {gap} mm (tolerance {tolerance} mm)")]
    Off {
        /// What should coincide.
        what: &'static str,
        /// How far apart.
        gap: f64,
        /// The tolerance.
        tolerance: f64,
    },
    /// A pcurve starts `gap` in a periodic parameter from where the use before it ends: on
    /// another period.
    #[error("pcurve starts {gap} from the end of the use before it, on another period (period {period})")]
    Period {
        /// The jump.
        gap: f64,
        /// The period.
        period: f64,
    },
    /// An edge loop's pcurves enclose no (u, v) area, within rounding of the loop's size: its
    /// face has no surface to it (a seam's two uses on one parameter line).
    #[error("loop encloses no (u, v) area (signed area {area})")]
    Empty {
        /// The signed area.
        area: f64,
    },
    /// An edge loop runs the wrong way round in (u, v), seen from the surface's natural normal:
    /// no loop of the face runs counter-clockwise (`outer`: the largest runs clockwise), or a
    /// second one does (an inner loop, the smaller of them).
    #[error("{} loop runs {} in (u, v) (signed area {area})", if *outer { "outer" } else { "inner" }, if *outer { "clockwise" } else { "counter-clockwise" })]
    Turn {
        /// Whether it is the outer loop.
        outer: bool,
        /// The estimated area with its certified sign.
        area: f64,
    },
    /// A point of the record cannot be evaluated (an unsupported kind, a non-finite value).
    #[error("{0}")]
    Unevaluable(String),
}

/// A record whose geometry disagrees with its topology, and where.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("portable B-rep: {record}: {problem}")]
pub struct Mismatch {
    /// Where.
    pub record: Record,
    /// What.
    pub problem: Problem,
}

type Result<T> = std::result::Result<T, Mismatch>;

fn index(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}
fn unevaluable(record: Record, what: impl std::fmt::Display) -> Mismatch {
    Mismatch {
        record,
        problem: Problem::Unevaluable(what.to_string()),
    }
}
/// A use's pcurve at its edge's parameter `t`. The pcurve's interval is its edge's to within
/// rounding ([`Brep::validate`], `PCURVE_INTERVAL`), so an edge parameter just past it is read at
/// the pcurve's end.
fn on_pcurve(pc: &Curve2, t: f64) -> Option<[f64; 2]> {
    let [a, b] = pc.interval()?;
    super::pcurve::eval(pc, t.max(a.min(b)).min(a.max(b)))
}

/// `gap` within `tolerance` (a non-finite gap never is).
fn within(record: Record, what: &'static str, gap: f64, tolerance: f64) -> Result<()> {
    if gap <= tolerance {
        Ok(())
    } else {
        Err(Mismatch {
            record,
            problem: Problem::Off {
                what,
                gap,
                tolerance,
            },
        })
    }
}

/// Points of each use's pcurve that its loop's (u, v) area is taken over.
pub const AREA_SAMPLES: usize = 16;
/// Signed area this small against the square of the loop's (u, v) extent is none.
const EMPTY_AREA: f64 = 1e-9;

const PCURVE_POINTS: [&str; 3] = [
    "pcurve start lifts off its edge's curve",
    "pcurve middle lifts off its edge's curve",
    "pcurve end lifts off its edge's curve",
];

/// Check that the record's geometry agrees with its topology, within its tolerances (module
/// docs). Call on a record its structural validation accepted: this checks geometry, not
/// structure, though a malformed record is refused, never a panic.
///
/// # Errors
/// The first record that disagrees, and how.
pub fn check(brep: &View<'_>) -> Result<()> {
    let kernel = crate::Kernel::default();
    if crate::beside::declines(&kernel) || (brep.edges.len() < 64 && brep.faces.len() < 16) {
        return walk(brep, &mut within);
    }
    let mut points: Vec<[crate::math::Vec3; 3]> = Vec::new();
    in_rounds(
        &kernel,
        brep.edges.len(),
        brep.edges.len() >= 64,
        |_, i| {
            let at = Record::Edge(index(i));
            let e = brep
                .edges
                .get(i)
                .ok_or_else(|| unevaluable(at, "edge reference"))?;
            check_edge(brep, i, e, &mut within)
        },
        |p| points.push(p),
    )?;
    let points = &points;
    in_rounds(
        &kernel,
        brep.faces.len(),
        brep.faces.len() >= 16,
        |wk, fi| {
            let at = Record::Face(index(fi));
            let f = brep
                .faces
                .get(fi)
                .ok_or_else(|| unevaluable(at, "face reference"))?;
            check_face(wk, brep, points, fi, f, &mut within)
        },
        |()| {},
    )
}

/// `work(kernel, i)` for each `i` in `0..n` in order, each answer handed to `keep`, up to the
/// first mismatch, which is returned. With `beside`, a round of items at a time is worked out
/// on threads beside each other ([`crate::beside::work_beside`]) and its answers taken in order
/// before the next round starts, so past the first mismatch at most the rest of its round is
/// worked out, as one after another none is; a round the threads decline is worked out here.
fn in_rounds<T: Send>(
    k: &crate::Kernel,
    n: usize,
    beside: bool,
    work: impl Fn(&crate::Kernel, usize) -> Result<T> + Sync,
    mut keep: impl FnMut(T),
) -> Result<()> {
    // (a few items for each thread: enough to keep them busy, few past a mismatch)
    let round = if beside {
        crate::beside::one_round().saturating_mul(4)
    } else {
        n
    };
    let mut start = 0;
    while start < n {
        let end = n.min(start.saturating_add(round.max(1)));
        let done = if beside {
            crate::beside::work_beside(k, end - start, |wk, j| work(wk, start + j))
        } else {
            None
        };
        match done {
            Some(done) => {
                for (answer, _) in done {
                    keep(answer?);
                }
            }
            None => {
                for i in start..end {
                    keep(work(k, i)?);
                }
            }
        }
        start = end;
    }
    Ok(())
}

/// The largest distance [`check`] measures between two points of the record that should
/// coincide (an edge's curve and its vertex, a pcurve lifted onto its surface and its edge's
/// curve, a vertex loop's vertex and its surface), and where: how far the record's geometry
/// strays from its topology, whatever tolerances it declares. `Ok(None)` for a record with no
/// such point (no edges and no vertex loops).
///
/// The same samples as [`check`]; a gap past its tolerance is measured, not refused. A non-finite
/// gap is the largest.
///
/// # Errors
/// What [`check`] refuses other than a gap: a point that cannot be evaluated, a pcurve on
/// another period, a loop that encloses nothing or runs the wrong way.
pub fn largest_gap(brep: &View<'_>) -> Result<Option<Gap>> {
    let mut largest: Option<Gap> = None;
    walk(brep, &mut |record, what, gap, tolerance| {
        // A NaN gap (a point that came out not a number) outranks every number.
        let larger = match &largest {
            None => true,
            Some(g) => !g.gap.is_nan() && (gap.is_nan() || gap > g.gap),
        };
        if larger {
            largest = Some(Gap {
                record,
                what,
                gap,
                tolerance,
            });
        }
        Ok(())
    })?;
    Ok(largest)
}

/// Points along each use that [`uncovered`] measures, its two ends among them.
const UNCOVERED_SAMPLES: usize = 17;

/// Pairs of points that should be one, an edge's and that of a face it bounds, yet lie further
/// apart than the kernel takes for one point: than the zone of the edge's tolerance, half of it
/// ([`zone_tolerance`](crate::curve::from_parameters::zone_tolerance)). Only edges whose tolerance
/// is `least` or more are measured. A tolerance [`check`] accepts can leave such a pair: it holds
/// the gap to the whole of it.
///
/// # Errors
/// A point that cannot be evaluated, or a reference past the record's lists.
pub fn uncovered(brep: &View<'_>, least: f64) -> Result<Vec<[[f64; 3]; 2]>> {
    let mut apart = Vec::new();
    for (fi, f) in brep.faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            let Loop::Edges(uses) = l else { continue };
            for (position, u) in uses.iter().enumerate() {
                let at = Record::Use {
                    face: index(fi),
                    r#loop: index(li),
                    position: index(position),
                };
                let e = brep
                    .edges
                    .get(u.edge as usize)
                    .ok_or_else(|| unevaluable(at, "edge reference"))?;
                if e.tolerance < least {
                    continue;
                }
                let zone = crate::curve::from_parameters::zone_tolerance(e.tolerance);
                let curve = CurveEval::new(e.curve).map_err(|err| unevaluable(at, err))?;
                let surface = SurfaceEval::new(f.surface).map_err(|err| unevaluable(at, err))?;
                let [t0, t1] = e.interval;
                let last = UNCOVERED_SAMPLES - 1;
                for k in 0..=last {
                    let t = if k == last {
                        t1
                    } else {
                        t0 + (t1 - t0) * (k as f64 / last as f64)
                    };
                    let (Some(p), Some(q)) = (
                        curve.point(t),
                        on_pcurve(u.pcurve, t).and_then(|uv| surface.point(uv)),
                    ) else {
                        return Err(unevaluable(at, format!("no point at {t}")));
                    };
                    if p.dist(q) > zone {
                        apart.push([[p.x, p.y, p.z], [q.x, q.y, q.z]]);
                    }
                }
            }
        }
    }
    Ok(apart)
}

/// A distance [`largest_gap`] measured: between which points, how far, against which tolerance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// Where.
    pub record: Record,
    /// What should coincide.
    pub what: &'static str,
    /// How far apart, in mm.
    pub gap: f64,
    /// The tolerance the record holds it to, in mm.
    pub tolerance: f64,
}

/// [`check`], each measured distance handed to `on_gap` (where, what, the distance, the
/// tolerance) instead of held to its tolerance.
fn walk(
    brep: &View<'_>,
    on_gap: &mut dyn FnMut(Record, &'static str, f64, f64) -> Result<()>,
) -> Result<()> {
    // Each edge's curve at its interval's start, middle and end, shared by all its uses.
    let mut points = Vec::with_capacity(brep.edges.len());
    for (i, e) in brep.edges.iter().enumerate() {
        points.push(check_edge(brep, i, e, on_gap)?);
    }
    let kernel = crate::Kernel::default();
    for (fi, f) in brep.faces.iter().enumerate() {
        check_face(&kernel, brep, &points, fi, f, on_gap)?;
    }
    Ok(())
}

fn check_edge(
    brep: &View<'_>,
    i: usize,
    e: &Edge<'_>,
    on_gap: &mut dyn FnMut(Record, &'static str, f64, f64) -> Result<()>,
) -> Result<[crate::math::Vec3; 3]> {
    let at = Record::Edge(index(i));
    let curve = CurveEval::new(e.curve).map_err(|err| unevaluable(at, err))?;
    let [t0, t1] = e.interval;
    let p = [t0, 0.5 * (t0 + t1), t1].map(|t| curve.point(t).ok_or(t));
    let p = match p {
        [Ok(a), Ok(m), Ok(z)] => [a, m, z],
        [Err(t), ..] | [_, Err(t), _] | [.., Err(t)] => {
            return Err(unevaluable(at, format!("the curve has no point at {t}")))
        }
    };
    for (end, what) in [
        (0, "curve start misses its start vertex"),
        (1, "curve end misses its end vertex"),
    ] {
        let v = e
            .vertices
            .get(end)
            .and_then(|&v| brep.vertices.get(v as usize))
            .ok_or_else(|| unevaluable(at, "edge vertices"))?;
        let q = if end == 0 { p[0] } else { p[2] };
        on_gap(at, what, q.dist(v3(v.point)), v.tolerance + e.tolerance)?;
    }
    Ok(p)
}

fn check_face(
    kernel: &crate::Kernel,
    brep: &View<'_>,
    points: &[[crate::math::Vec3; 3]],
    fi: usize,
    f: &Face<'_>,
    on_gap: &mut dyn FnMut(Record, &'static str, f64, f64) -> Result<()>,
) -> Result<()> {
    let face = index(fi);
    let surface =
        SurfaceEval::new(f.surface).map_err(|err| unevaluable(Record::Face(face), err))?;
    let period = surface.domain().period;
    // Each certified winding with an estimate of its signed (u, v) area.
    let mut areas: Vec<(u32, bool, f64)> = Vec::new();
    let mut winding_undecided = false;
    for (li, l) in f.loops.iter().enumerate() {
        let r#loop = index(li);
        match l {
            Loop::Vertex(vertex) => {
                let at = Record::VertexLoop { face, r#loop };
                let v = brep
                    .vertices
                    .get(*vertex as usize)
                    .ok_or_else(|| unevaluable(at, "vertex reference"))?;
                let p = v3(v.point);
                let on = surface
                    .project(p, None, f64::INFINITY)
                    .and_then(|q| surface.point(q));
                let gap = on.map_or(f64::INFINITY, |s| s.dist(p));
                on_gap(at, "vertex lies off its face's surface", gap, v.tolerance)?;
            }
            Loop::Edges(edges) => {
                // Where each use starts and ends in (u, v), in the loop's direction.
                let mut ends: Vec<[[f64; 2]; 2]> = Vec::new();
                for (position, u) in edges.iter().enumerate() {
                    let at = Record::Use {
                        face,
                        r#loop,
                        position: index(position),
                    };
                    let i = u.edge as usize;
                    let (e, p) = brep
                        .edges
                        .get(i)
                        .zip(points.get(i))
                        .ok_or_else(|| unevaluable(at, "edge reference"))?;
                    let [t0, t1] = e.interval;
                    let mut uv = [[0.0; 2]; 3];
                    for (k, t) in [t0, 0.5 * (t0 + t1), t1].into_iter().enumerate() {
                        let q = on_pcurve(u.pcurve, t).ok_or_else(|| {
                            unevaluable(at, format!("the pcurve has no point at {t}"))
                        })?;
                        let s = surface.point(q).ok_or_else(|| {
                            unevaluable(at, format!("the surface has no point at {q:?}"))
                        })?;
                        let (Some(c), Some(what), Some(slot)) =
                            (p.get(k), PCURVE_POINTS.get(k), uv.get_mut(k))
                        else {
                            return Err(unevaluable(at, "pcurve sample"));
                        };
                        on_gap(at, what, s.dist(*c), e.tolerance)?;
                        *slot = q;
                    }
                    ends.push(if u.forward {
                        [uv[0], uv[2]]
                    } else {
                        [uv[2], uv[0]]
                    });
                }
                // Each use continues the one before it (the last closes the loop), except
                // along a direction that collapses there (a pole): at the vertex where
                // they meet, to within the vertex's tolerance.
                for (position, pair) in ends.iter().enumerate() {
                    let before = ends.get(
                        position
                            .checked_sub(1)
                            .unwrap_or_else(|| ends.len().saturating_sub(1)),
                    );
                    let (Some([_, end]), [start, _]) = (before, pair) else {
                        continue;
                    };
                    let reach = edges
                        .get(position)
                        .and_then(|u| {
                            brep.edges.get(u.edge as usize).map(|e| {
                                if u.forward {
                                    e.vertices[0]
                                } else {
                                    e.vertices[1]
                                }
                            })
                        })
                        .and_then(|v| brep.vertices.get(v as usize))
                        .map_or(0.0, |v| v.tolerance);
                    let record = Record::Use {
                        face,
                        r#loop,
                        position: index(position),
                    };
                    let pole = surface
                        .pole_if_certified(*start, reach)
                        .map_err(|err| unevaluable(record, err))?;
                    for d in 0..2 {
                        let (Some(Some(p)), Some(false)) = (period.get(d), pole.get(d)) else {
                            continue;
                        };
                        let (Some(a), Some(b)) = (start.get(d), end.get(d)) else {
                            continue;
                        };
                        let gap = (a - b).abs();
                        #[allow(clippy::neg_cmp_op_on_partial_ord)] // a NaN gap is a jump
                        if !(gap < 0.5 * p) {
                            return Err(Mismatch {
                                record,
                                problem: Problem::Period { gap, period: *p },
                            });
                        }
                    }
                }
                // The sampled area detects collapsed loops and estimates their sizes.
                // Where uses meet at a pole the ring runs along the pole's line.
                let at = Record::Loop { face, r#loop };
                let mut ring: Vec<[f64; 2]> = Vec::new();
                for u in edges {
                    let [t0, t1] = brep
                        .edges
                        .get(u.edge as usize)
                        .ok_or_else(|| unevaluable(at, "edge reference"))?
                        .interval;
                    for k in 0..AREA_SAMPLES {
                        let f = k as f64 / AREA_SAMPLES as f64;
                        let t = if u.forward {
                            t0 + (t1 - t0) * f
                        } else {
                            t1 - (t1 - t0) * f
                        };
                        ring.push(on_pcurve(u.pcurve, t).ok_or_else(|| {
                            unevaluable(at, format!("the pcurve has no point at {t}"))
                        })?);
                    }
                }
                let area = signed_area(&ring);
                let extent = (0..2)
                    .map(|d| {
                        let (lo, hi) =
                            ring.iter()
                                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| {
                                    let x = q.get(d).copied().unwrap_or(f64::NAN);
                                    (a.min(x), b.max(x))
                                });
                        hi - lo
                    })
                    .fold(0.0, f64::max);
                // A NaN area is empty.
                let encloses = area.abs() > EMPTY_AREA * extent * extent;
                let curves: Vec<_> = edges.iter().map(|u| (u.pcurve, u.forward)).collect();
                if let Some(clockwise) =
                    loop_is_clockwise(kernel, &curves).map_err(|e| unevaluable(at, e))?
                {
                    let signed = if clockwise { -area.abs() } else { area.abs() };
                    areas.push((r#loop, clockwise, signed));
                } else {
                    if !encloses {
                        return Err(Mismatch {
                            record: at,
                            problem: Problem::Empty { area },
                        });
                    }
                    winding_undecided = true;
                }
            }
        }
    }
    // One loop runs counter-clockwise, the outer; every other one clockwise. Which is
    // which comes from the areas, not the loops' order: the truck adapter writes a face's
    // wires in truck's order, which need not put the outer one first.
    let by_size = |a: &(u32, bool, f64), b: &(u32, bool, f64)| a.2.abs().total_cmp(&b.2.abs());
    let ccw: Vec<_> = areas
        .iter()
        .copied()
        .filter(|(_, clockwise, _)| !clockwise)
        .collect();
    let wrong = match ccw.len() {
        0 if !winding_undecided => areas
            .into_iter()
            .max_by(by_size)
            .map(|(l, _, area)| (l, true, area)),
        0 | 1 => None,
        _ => ccw
            .into_iter()
            .min_by(by_size)
            .map(|(l, _, area)| (l, false, area)),
    };
    if let Some((r#loop, outer, area)) = wrong {
        return Err(Mismatch {
            record: Record::Loop { face, r#loop },
            problem: Problem::Turn { outer, area },
        });
    }
    Ok(())
}

/// Signed area of a closed polygon in (u, v): positive counter-clockwise.
pub fn signed_area(ring: &[[f64; 2]]) -> f64 {
    0.5 * ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
        .sum::<f64>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn off(i: usize) -> Mismatch {
        Mismatch {
            record: Record::Face(index(i)),
            problem: Problem::Unevaluable(format!("item {i}")),
        }
    }

    /// The check's stages take their items a round at a time: past the first mismatch at most
    /// the rest of its round is worked out, not every item of the stage, and the mismatch and
    /// the answers kept before it are those of the items in order, as one after another.
    #[test]
    fn a_mismatch_ends_its_stage_within_one_round() {
        let kernel = crate::Kernel::default();
        let n = 10_000;
        for beside in [false, true] {
            let worked = AtomicUsize::new(0);
            let mut kept = Vec::new();
            let first = in_rounds(
                &kernel,
                n,
                beside,
                |_, i| {
                    worked.fetch_add(1, Ordering::Relaxed);
                    if i == 3 || i == 7 {
                        Err(off(i))
                    } else {
                        Ok(i)
                    }
                },
                |i| kept.push(i),
            );
            assert_eq!(first, Err(off(3)), "beside: {beside}");
            assert_eq!(kept, [0, 1, 2], "beside: {beside}");
            let round = crate::beside::one_round() * 4;
            let worked = worked.load(Ordering::Relaxed);
            assert!(
                worked <= round.max(4),
                "beside: {beside}: {worked} items worked out for a mismatch at the 4th"
            );
        }
        // Without a mismatch every item is kept, in order.
        for beside in [false, true] {
            let mut kept = Vec::new();
            in_rounds(&kernel, 1000, beside, |_, i| Ok(i), |i| kept.push(i)).unwrap();
            assert!(kept.iter().copied().eq(0..1000), "beside: {beside}");
        }
    }
}
