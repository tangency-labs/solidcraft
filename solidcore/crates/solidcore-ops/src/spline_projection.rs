//! Exact native-curve projection and spline control-budget workflows.
//!
//! Geometry is computed only in the kernel; records cross through solidcore-convert.

use solidcore::curve::spline_projection as kernel;
use solidcore_convert as convert;
use solidcore_record::brep::{Curve, Surface};
use solidcore_record::{Plane, Vec3};

use crate::{Error, Result};

pub use crate::prism::{PlanarPiece, PlanarSpline};

/// The certificate work an edge's exact projection may take before it is not read.
const EDGE_WORK: usize = 262_144;
/// The budget of a body's big nets ([`solidcore::prism::read::NET_WORK`]).
pub const NET_WORK: usize = solidcore::prism::read::NET_WORK;
/// Nets with more controls than this were refused before the control cap rose; the whole-edge
/// reading below charges and bounds the ones above it.
const BIG_NET: usize = 4_096;
/// Most controls a whole edge's net may carry for [`projected_edge_within`] to read it.
///
/// Reading one whole edge costs about `k n` steps after the net is read, for `n` controls and `k`
/// distinct knots (see [`merge_cost`], charged to the body's budget, which is what bounds the
/// time: this only bounds the memory and the count of knots scanned before the charge). Every
/// net of 4096 or fewer controls, which was all the reader took before, is far inside it.
const MAX_EDGE_CONTROLS: usize = solidcore::prism::read::WHOLE_EDGE_CONTROLS;
/// Highest degree the whole-edge classification reads (as `classify_pieces`).
const MAX_EDGE_DEGREE: usize = 9;

/// Units of the body's net budget that classifying a whole edge of a big net costs after it is
/// read, by count and before any work: [`solidcore::prism::read::JOINT_MERGE_UNITS`] for each
/// distinct interior knot of the part of the net the edge covers, for each control it keeps.
///
/// The edge's part (a clamped spline over `interval`) has `p + 1 + m` controls, `m` the knots
/// (with repeats) strictly inside the interval, and the merge offers it each distinct one of
/// them. Nothing is merged for a degree below 2 or a rational spline, which cost nothing here.
fn merge_cost(edge: &solidcore_record::brep::Edge) -> usize {
    let (knots, controls, rational) = match edge.parameters() {
        Curve::Spline { knots, points } => (knots, points.len(), false),
        Curve::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous.len(),
            homogeneous.iter().any(|h| h[3] != 1.0),
        ),
        _ => return 0,
    };
    let degree = knots.len().saturating_sub(controls + 1);
    if degree < 2 || rational {
        return 0;
    }
    let inside = knots.get(degree + 1..controls).unwrap_or_default();
    let (lo, hi) = match (knots.get(degree), knots.get(controls)) {
        (Some(a), Some(b)) => (*a, *b),
        _ => return usize::MAX,
    };
    let [a, b] = edge.interval;
    let (a, b) = if a.is_finite() && b.is_finite() {
        (a.min(b).max(lo), a.max(b).min(hi))
    } else {
        (lo, hi)
    };
    let mut inner = 0usize;
    let mut distinct = 0usize;
    let mut last = None;
    for t in inside.iter().copied().filter(|t| a < *t && *t < b) {
        inner += 1;
        if last != Some(t) {
            distinct += 1;
            last = Some(t);
        }
    }
    distinct
        .saturating_mul(inner.saturating_add(degree + 1))
        .saturating_mul(solidcore::prism::read::JOINT_MERGE_UNITS)
}

/// Whether the curve is a spline net of more than [`BIG_NET`] controls.
fn big_net(curve: &Curve) -> bool {
    match curve {
        Curve::Spline { points, .. } => points.len() > BIG_NET,
        Curve::RationalSpline { homogeneous, .. } => homogeneous.len() > BIG_NET,
        _ => false,
    }
}

/// Refuse a whole edge whose big net would cost more than the bound, before any work on it.
fn edge_cost_bound(edge: &solidcore_record::brep::Edge) -> Result<()> {
    let (knots, controls) = match edge.parameters() {
        Curve::Spline { knots, points } => (knots.len(), points.len()),
        Curve::RationalSpline { knots, homogeneous } => (knots.len(), homogeneous.len()),
        _ => return Ok(()),
    };
    if controls <= BIG_NET {
        return Ok(());
    }
    if knots.saturating_sub(controls + 1) > MAX_EDGE_DEGREE {
        return Err(Error::Refused {
            operation: "spline_projection::projected_edge",
            reason: "a spline edge of more than 4096 controls has a degree above 9",
        });
    }
    if controls > MAX_EDGE_CONTROLS {
        return Err(Error::Refused {
            operation: "spline_projection::projected_edge",
            reason:
                "a spline edge of more than 9500 controls costs more to project than one edge may",
        });
    }
    Ok(())
}

fn kernel_spline(s: &PlanarSpline) -> solidcore::prism::read::PlanarSpline {
    solidcore::prism::read::PlanarSpline {
        degree: s.degree,
        knots: s.knots.clone(),
        points: s.points.iter().copied().map(convert::vec2).collect(),
        weights: s.weights.clone(),
    }
}

fn record_spline(s: solidcore::prism::read::PlanarSpline) -> PlanarSpline {
    PlanarSpline {
        degree: s.degree,
        knots: s.knots,
        points: s.points.into_iter().map(convert::record_vec2).collect(),
        weights: s.weights,
    }
}

fn record_pieces(pieces: Vec<solidcore::prism::read::PlanarPiece>) -> Vec<PlanarPiece> {
    pieces
        .into_iter()
        .map(|p| match p {
            solidcore::prism::read::PlanarPiece::Seg(s) => {
                PlanarPiece::Seg(convert::record_seg2(&s))
            }
            solidcore::prism::read::PlanarPiece::Spline(s) => PlanarPiece::Spline(record_spline(s)),
        })
        .collect()
}

/// Split one clamped spline at existing knots to meet the client's control budget.
///
/// # Errors
/// Refuses malformed data, nonpositive weights and a budget smaller than one span.
pub fn split_spline(s: &PlanarSpline, limit: usize) -> Result<Vec<PlanarSpline>> {
    kernel::split_planar(&kernel_spline(s), limit)
        .map(|pieces| pieces.into_iter().map(record_spline).collect())
        .map_err(crate::error::status)
}

/// Project a native interval in its selected direction, preserving its exact form.
/// `None` means the geometry could not be certified inside the work budget. A net of more than
/// 4096 controls is not read (see [`project_curve_within`]).
pub fn project_curve(
    curve: &Curve,
    interval: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    work: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    project_curve_within(curve, interval, forward, ends, plane, tol, work, &mut 0)
}

/// [`project_curve`] where a big net (more than 4096 controls) draws on `nets`, a budget the
/// caller starts at [`NET_WORK`] and shares among every read of one body.
#[allow(clippy::too_many_arguments)]
pub fn project_curve_within(
    curve: &Curve,
    interval: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    let curve = convert::curve(curve).ok()?;
    kernel::project_curve_within(
        &curve,
        interval,
        forward,
        ends.map(convert::vec3),
        &convert::plane(plane),
        tol,
        work,
        nets,
    )
    .map(record_pieces)
}

/// A boundary of an analytic cylinder, projected along its axis. The kernel
/// certifies the complete native interval against that support's exact circle.
/// Conflicting supporting circles are ambiguous and do not select an image.
pub fn cylinder_edge_projection(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
) -> Option<Vec<PlanarPiece>> {
    let edge = body.edges.get(index)?;
    // An analytic curve keeps the general path's own reading.
    if matches!(
        &edge.curve,
        Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. } | Curve::Polyline { .. }
    ) {
        return None;
    }
    if !edge.uses.iter().any(|usage| {
        body.faces
            .get(usage.face as usize)
            .is_some_and(|face| matches!(face.surface, Surface::Cylinder { .. }))
    }) {
        return None;
    }
    let at = |i: u32| {
        body.vertices
            .get(i as usize)
            .map(|v| convert::vec3(Vec3::from(v.point)))
    };
    let ends = [at(edge.vertices[0])?, at(edge.vertices[1])?];
    let curve = convert::curve(edge.parameters()).ok()?;
    let target = convert::plane(plane);
    let mut found = None;
    for usage in &edge.uses {
        let Some(Surface::Cylinder { frame, radius }) =
            body.faces.get(usage.face as usize).map(|f| &f.surface)
        else {
            continue;
        };
        let Some(pieces) = kernel::cylinder_projection(
            &curve,
            edge.interval,
            ends,
            (&convert::frame(frame), *radius),
            &target,
            tol,
        ) else {
            continue;
        };
        if found.as_ref().is_some_and(|previous| previous != &pieces) {
            return None;
        }
        found = Some(pieces);
    }
    found.map(record_pieces)
}

/// Project the requested native record edges without building or changing their body.
/// Indices or curves that cannot be read exactly have `None` as their result.
pub fn project_edges(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    edges: &[usize],
    tol: f64,
) -> Vec<Option<Vec<PlanarPiece>>> {
    project_edges_within(body, plane, edges, tol, &mut 0)
}

/// [`project_edges`] where the big nets of the edges draw on `nets`, a budget the caller starts
/// at [`NET_WORK`] and shares among every read of one body.
pub fn project_edges_within(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    edges: &[usize],
    tol: f64,
    nets: &mut usize,
) -> Vec<Option<Vec<PlanarPiece>>> {
    edges
        .iter()
        .map(|i| {
            let edge = body.edges.get(*i)?;
            let at = |i: u32| {
                body.vertices
                    .get(i as usize)
                    .map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]))
            };
            let ends = [at(edge.vertices[0])?, at(edge.vertices[1])?];
            let mut work = EDGE_WORK;
            let curve = convert::curve(edge.parameters()).ok()?;
            kernel::project_curve_within(
                &curve,
                edge.interval,
                true,
                ends.map(convert::vec3),
                &convert::plane(plane),
                tol,
                &mut work,
                nets,
            )
            .map(record_pieces)
        })
        .collect()
}

/// The part of `curve` over the record's parameter `interval`, whose end points are `ends`,
/// projected on `plane` exactly ([`project_curve`] within an edge's work budget) as sketch
/// geometry ([`crate::conic_projection::classify_pieces`] within `limit` and `max_coord`).
/// `None` when the projection is not certified within the budget.
///
/// # Errors
/// Those of [`crate::conic_projection::classify_pieces`].
pub fn projected_part(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    limit: usize,
    max_coord: f64,
) -> Result<Option<Vec<crate::conic_projection::Projection>>> {
    let mut work = EDGE_WORK;
    let Some(pieces) = project_curve(curve, interval, true, ends, plane, tol, &mut work) else {
        return Ok(None);
    };
    crate::conic_projection::classify_pieces(plane, &pieces, limit, max_coord).map(Some)
}

/// `s` cut exactly, in order along it, at its interior knot nearest each of `at` within `tol`
/// times (1 + its size) ([`kernel::split_planar_at`]); `None` when none of them cuts it. A sketch
/// saved with a projected edge in pieces keeps the pieces where they were.
///
/// # Errors
/// Refuses malformed data and a tolerance not finite and positive.
pub fn split_spline_at(
    s: &PlanarSpline,
    at: &[solidcore_record::Vec2],
    tol: f64,
) -> Result<Option<Vec<PlanarSpline>>> {
    let at: Vec<_> = at.iter().copied().map(convert::vec2).collect();
    kernel::split_planar_at(&kernel_spline(s), &at, tol)
        .map(|pieces| pieces.map(|p| p.into_iter().map(record_spline).collect()))
        .map_err(crate::error::status)
}

/// Whether an edge can be read in a plane parallel to the target, before cylinder recognition.
/// Invalid indices or an exhausted certificate budget are not readable.
pub fn has_parallel_projection(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
) -> bool {
    has_parallel_projection_within(body, plane, index, tol, &mut 0)
}

/// [`has_parallel_projection`] where the edge's big net draws on `nets` (see
/// [`project_edges_within`]).
pub fn has_parallel_projection_within(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
    nets: &mut usize,
) -> bool {
    let Some(edge) = body.edges.get(index) else {
        return false;
    };
    let at = |i: u32| {
        body.vertices
            .get(i as usize)
            .map(|v| solidcore::Vec3::new(v.point[0], v.point[1], v.point[2]))
    };
    let (Some(a), Some(b)) = (at(edge.vertices[0]), at(edge.vertices[1])) else {
        return false;
    };
    let Ok(curve) = convert::curve(edge.parameters()) else {
        return false;
    };
    let mut work = EDGE_WORK;
    kernel::has_parallel_projection_within(
        &curve,
        edge.interval,
        [a, b],
        &convert::plane(plane),
        tol,
        &mut work,
        nets,
    )
}

/// Project a circular native edge after its source plane and arc have been certified.
///
/// # Errors
/// The kernel's exact projection refusals.
pub fn circle_edge(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
    max_coord: f64,
) -> Result<Option<Vec<crate::conic_projection::Projection>>> {
    let Some(edge) = body.edges.get(index) else {
        return Ok(None);
    };
    let at = |i: u32| {
        body.vertices
            .get(i as usize)
            .map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]))
    };
    let (Some(a), Some(b)) = (at(edge.vertices[0]), at(edge.vertices[1])) else {
        return Ok(None);
    };
    let curve = convert::curve(edge.parameters()).map_err(|e| Error::Record(e.to_string()))?;
    kernel::circle_projection(
        &curve,
        edge.interval,
        [convert::vec3(a), convert::vec3(b)],
        &convert::plane(plane),
        tol,
        max_coord,
    )
    .map(|projections| {
        projections.map(|ps| {
            ps.into_iter()
                .map(crate::conic_projection::record_projection)
                .collect()
        })
    })
    .map_err(crate::error::status)
}

/// Read and classify one native edge's exact projection for a sketch workflow.
/// Free-form pieces are offered the source-circle certificate before classification.
///
/// # Errors
/// Refuses an unrepresentable projection or a spline beyond the client's degree or control budget.
pub fn projected_edge(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
    limit: usize,
    max_coord: f64,
) -> Result<Option<Vec<crate::conic_projection::Projection>>> {
    projected_edge_within(body, plane, index, tol, limit, max_coord, &mut 0)
}

/// [`projected_edge`] where the edge's big net (more than 4096 controls) draws on `nets`, a
/// budget the caller starts at [`NET_WORK`] and shares among every read of one body.
///
/// # Errors
/// Those of [`projected_edge`].
pub fn projected_edge_within(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
    limit: usize,
    max_coord: f64,
    nets: &mut usize,
) -> Result<Option<Vec<crate::conic_projection::Projection>>> {
    if let Some(edge) = body.edges.get(index) {
        edge_cost_bound(edge)?;
    }
    if let Some(edge) = body
        .edges
        .get(index)
        .filter(|e| matches!(e.curve, Curve::Ellipse { .. }))
    {
        let definition = convert::curve(&edge.curve).map_err(|e| Error::Record(e.to_string()))?;
        let form = edge
            .nurbs
            .as_ref()
            .map(convert::curve)
            .transpose()
            .map_err(|e| Error::Record(e.to_string()))?;
        if let Some(projections) = kernel::full_ellipse_projection(
            &definition,
            form.as_ref(),
            edge.interval,
            &convert::plane(plane),
            max_coord,
        )
        .map_err(crate::error::status)?
        {
            return Ok(Some(
                projections
                    .into_iter()
                    .map(crate::conic_projection::record_projection)
                    .collect(),
            ));
        }
    }
    // The merge after the read is quadratic: charge it before the read, and read nothing when the
    // body's budget cannot pay.
    if let Some(edge) = body.edges.get(index).filter(|e| big_net(e.parameters())) {
        match nets.checked_sub(merge_cost(edge)) {
            Some(left) => *nets = left,
            None => return Ok(None),
        }
    }
    let Some(pieces) = project_edges_within(body, plane, &[index], tol, nets)
        .into_iter()
        .next()
        .flatten()
    else {
        return Ok(None);
    };
    let free_form = pieces.iter().any(|p| {
        matches!(
            p,
            PlanarPiece::Spline(_)
                | PlanarPiece::Seg(
                    solidcore_record::Seg2::Cubic { .. } | solidcore_record::Seg2::Bezier { .. }
                )
        )
    });
    if free_form {
        if let Some(projections) = circle_edge(body, plane, index, tol, max_coord)? {
            return Ok(Some(projections));
        }
    }
    crate::conic_projection::classify_pieces(plane, &pieces, limit, max_coord).map(Some)
}
