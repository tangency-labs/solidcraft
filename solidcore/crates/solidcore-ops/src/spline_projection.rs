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
/// distinct knots; the merge that is that cost is charged to the body's budget
/// ([`crate::conic_projection::classify_pieces_within`]), which is what bounds the time: this
/// only bounds the memory and the count of knots scanned. Every net of 4096 or fewer controls,
/// which was all the reader took before, is far inside it.
const MAX_EDGE_CONTROLS: usize = solidcore::prism::read::WHOLE_EDGE_CONTROLS;
/// Highest degree the whole-edge classification reads (as `classify_pieces`).
const MAX_EDGE_DEGREE: usize = 9;

/// Whether the curve is a spline net of more than 4096 controls: its reads and the merges of
/// what is read from it are charged to the body's budget ([`NET_WORK`]).
#[must_use]
pub fn is_big_net(curve: &Curve) -> bool {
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

/// The points edge `edge` of `body` is read between: its vertices, or its curve's own ends
/// where the record's tolerance covers a vertex the reading's `tol` does not
/// ([`kernel::edge_ends`]).
fn edge_ends(
    body: &solidcore_record::brep::Brep,
    edge: &solidcore_record::brep::Edge,
    curve: &solidcore::eval::Curve,
    tol: f64,
) -> Option<[solidcore::Vec3; 2]> {
    let vertex = |i: u32| body.vertices.get(i as usize);
    let (a, b) = (vertex(edge.vertices[0])?, vertex(edge.vertices[1])?);
    let source_tol = edge.tolerance.max(a.tolerance).max(b.tolerance);
    kernel::edge_ends(
        curve,
        edge.interval,
        [a.point, b.point].map(|p| convert::vec3(Vec3::from(p))),
        tol,
        source_tol,
    )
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
    let curve = convert::curve(edge.parameters()).ok()?;
    let ends = edge_ends(body, edge, &curve, tol)?;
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

/// A planar edge held as a spline, read in `plane` as the arc of the circle its ends and the
/// directions it leaves them in give, every span certified within `tol` of it
/// ([`kernel::end_tangent_circle_projection`]): the end of a variable round, whose radius there is
/// that circle's. An analytic curve keeps the general path's own reading. The caller checks that
/// the edge lies in a plane parallel to `plane` ([`has_parallel_projection`]).
pub fn end_tangent_circle_projection(
    body: &solidcore_record::brep::Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
) -> Option<Vec<PlanarPiece>> {
    let edge = body.edges.get(index)?;
    if matches!(
        &edge.curve,
        Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. } | Curve::Polyline { .. }
    ) {
        return None;
    }
    let curve = convert::curve(edge.parameters()).ok()?;
    let ends = edge_ends(body, edge, &curve, tol)?;
    kernel::end_tangent_circle_projection(&curve, edge.interval, ends, &convert::plane(plane), tol)
        .map(record_pieces)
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
            let curve = convert::curve(edge.parameters()).ok()?;
            let ends = edge_ends(body, edge, &curve, tol)?;
            let mut work = EDGE_WORK;
            kernel::project_curve_within(
                &curve,
                edge.interval,
                true,
                ends,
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
    let Ok(curve) = convert::curve(edge.parameters()) else {
        return false;
    };
    let Some(ends) = edge_ends(body, edge, &curve, tol) else {
        return false;
    };
    let mut work = EDGE_WORK;
    kernel::has_parallel_projection_within(
        &curve,
        edge.interval,
        ends,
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
    let curve = convert::curve(edge.parameters()).map_err(|e| Error::Record(e.to_string()))?;
    let Some(ends) = edge_ends(body, edge, &curve, tol) else {
        return Ok(None);
    };
    kernel::circle_projection(
        &curve,
        edge.interval,
        ends,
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
            .as_deref()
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
    // The merge of a big net's part is paid from the body's budget; a small net's is not charged.
    if body
        .edges
        .get(index)
        .is_some_and(|e| is_big_net(e.parameters()))
    {
        crate::conic_projection::classify_pieces_within(plane, &pieces, limit, max_coord, nets)
            .map(Some)
    } else {
        crate::conic_projection::classify_pieces(plane, &pieces, limit, max_coord).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::brep::{Brep, Edge, Vertex};

    /// One short cubic edge whose curve starts 4e-3 mm from its start vertex, as a STEP part
    /// had one, with the edge tolerance `edge_tol`.
    fn sliver(edge_tol: f64) -> Brep {
        let vertex = |point| Vertex {
            point,
            tolerance: 1e-7,
        };
        Brep {
            version: 1,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: vec![Edge {
                curve: Curve::Spline {
                    knots: vec![0., 0., 0., 0., 1e-3, 1e-3, 1e-3, 1e-3],
                    points: vec![
                        [0., 0., 0.],
                        [3e-4, 2e-4, 0.],
                        [6e-4, 2e-4, 0.],
                        [1e-3, 0., 0.],
                    ],
                },
                nurbs: None,
                interval: [0., 1e-3],
                vertices: [0, 1],
                tolerance: edge_tol,
                uses: Vec::new(),
            }],
            vertices: vec![vertex([0., 4e-3, 0.]), vertex([1e-3, 0., 0.])],
        }
    }

    #[test]
    fn an_edge_curve_off_its_vertex_within_its_tolerance_projects() {
        let body = sliver(1e-2);
        let read = project_edges(&body, &Plane::XY, &[0], 1e-6);
        let [Some(pieces)] = read.as_slice() else {
            panic!("the edge's curve is read between its own ends: {read:?}")
        };
        let [PlanarPiece::Spline(s)] = pieces.as_slice() else {
            panic!("{pieces:?}")
        };
        assert_eq!(s.points.first().map(|p| [p.x, p.y]), Some([0., 0.]));
        assert!(has_parallel_projection(&body, &Plane::XY, 0, 1e-6));
        let projected = projected_edge(&body, &Plane::XY, 0, 1e-6, 64, 1e6).unwrap();
        assert!(projected.is_some_and(|p| !p.is_empty()));

        // Past the edge's own tolerance the curve is not that edge's: it is not read.
        let body = sliver(1e-3);
        assert_eq!(project_edges(&body, &Plane::XY, &[0], 1e-6), vec![None]);
        assert!(!has_parallel_projection(&body, &Plane::XY, 0, 1e-6));
    }

    fn rational_edge_body(pts: [[f64; 3]; 3], w: [f64; 3], knots: Vec<f64>) -> Brep {
        let homogeneous = pts
            .iter()
            .zip(w)
            .map(|([x, y, z], wi)| [x * wi, y * wi, z * wi, wi])
            .collect();
        let interval = [knots[2], knots[3]];
        Brep {
            version: 1,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: vec![Edge {
                curve: Curve::RationalSpline { knots, homogeneous },
                nurbs: None,
                interval,
                vertices: [0, 1],
                tolerance: 1e-5,
                uses: Vec::new(),
            }],
            vertices: vec![
                Vertex {
                    point: pts[0],
                    tolerance: 1e-6,
                },
                Vertex {
                    point: pts[2],
                    tolerance: 1e-6,
                },
            ],
        }
    }

    #[test]
    fn degenerate_cusped_near_line_nurbs_projects_as_a_line() {
        use crate::conic_projection::Projection;

        // Exact rational quadratic from #35509: P1 is 4.6e-7 mm from P0 and 1.435e-7 mm off
        // the 1.262 mm chord P0->P2, creating a 5.3e-13 mm start cusp refused by Test #13/#14.
        let p0_2d = [-22.205_897_827, 15.205_902_678];
        let p1_2d = [-22.205_897_748, 15.205_902_226];
        let p2_2d = [-21.610_643_950, 14.092_901_961];
        let w = [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
        let knots = vec![4.0, 4.0, 4.0, 5.0, 5.0, 5.0];

        // 1. Non-parallel 3D edge whose XY projection is the #35509 degenerate quadratic.
        let tilted = rational_edge_body(
            [
                [p0_2d[0], p0_2d[1], 0.0],
                [p1_2d[0], p1_2d[1], 0.5],
                [p2_2d[0], p2_2d[1], 1.0],
            ],
            w,
            knots.clone(),
        );
        let projected = projected_edge(&tilted, &Plane::XY, 0, 1e-5, 64, 1e6)
            .unwrap()
            .unwrap();
        assert_eq!(
            projected,
            vec![Projection::Line(
                solidcore_record::Vec2::new(p0_2d[0], p0_2d[1]),
                solidcore_record::Vec2::new(p2_2d[0], p2_2d[1]),
            )],
            "tilted degenerate #35509 edge must project as its straight line"
        );

        // 2. Coplanar edge with exact coincident start control point (P1 == P0).
        let coincident = rational_edge_body(
            [
                [p0_2d[0], p0_2d[1], 0.0],
                [p0_2d[0], p0_2d[1], 0.0],
                [p2_2d[0], p2_2d[1], 0.0],
            ],
            w,
            knots.clone(),
        );
        let projected = projected_edge(&coincident, &Plane::XY, 0, 1e-5, 64, 1e6)
            .unwrap()
            .unwrap();
        assert_eq!(
            projected,
            vec![Projection::Line(
                solidcore_record::Vec2::new(p0_2d[0], p0_2d[1]),
                solidcore_record::Vec2::new(p2_2d[0], p2_2d[1]),
            )],
            "coplanar edge with coincident P1 == P0 must project as a line"
        );

        // 3. Coplanar edge with a tiny 4.6e-7 mm backward hook at P0.
        let hook_p1 = [2.0 * p0_2d[0] - p1_2d[0], 2.0 * p0_2d[1] - p1_2d[1], 0.0];
        let hooked = rational_edge_body(
            [
                [p0_2d[0], p0_2d[1], 0.0],
                hook_p1,
                [p2_2d[0], p2_2d[1], 0.0],
            ],
            w,
            knots,
        );
        let projected = projected_edge(&hooked, &Plane::XY, 0, 1e-5, 64, 1e6)
            .unwrap()
            .unwrap();
        assert_eq!(
            projected,
            vec![Projection::Line(
                solidcore_record::Vec2::new(p0_2d[0], p0_2d[1]),
                solidcore_record::Vec2::new(p2_2d[0], p2_2d[1]),
            )],
            "coplanar edge with micro-hook at P0 must project as a line"
        );

        // 4. Control: smooth near-straight non-parallel cubic (no cusp, ~7e-7 mm off chord)
        // must stay a spline rather than flattening to a line.
        let smooth_cubic = Brep {
            version: 1,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: vec![Edge {
                curve: Curve::Spline {
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    points: vec![
                        [0.0, 0.0, 0.0],
                        [0.3, 7e-7, 0.3],
                        [0.6, 7e-7, 0.6],
                        [0.9, 0.0, 0.9],
                    ],
                },
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: [0, 1],
                tolerance: 1e-5,
                uses: Vec::new(),
            }],
            vertices: vec![
                Vertex {
                    point: [0.0, 0.0, 0.0],
                    tolerance: 1e-6,
                },
                Vertex {
                    point: [0.9, 0.0, 0.9],
                    tolerance: 1e-6,
                },
            ],
        };
        let smooth_proj = projected_edge(&smooth_cubic, &Plane::XY, 0, 1e-5, 64, 1e6)
            .unwrap()
            .unwrap();
        assert!(
            matches!(smooth_proj.as_slice(), [Projection::Spline { .. }]),
            "smooth non-cusped cubic must stay a spline: {smooth_proj:?}"
        );

        // 5. Control: a retracing Z-foldback along the chord (t = 0 -> 0.8 -> 0.2 -> 1.0)
        // must not silently flatten to a line.
        let z_fold = Brep {
            version: 1,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: vec![Edge {
                curve: Curve::Spline {
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    points: vec![
                        [0.0, 0.0, 0.0],
                        [0.8, 1e-7, 0.3],
                        [0.2, -1e-7, 0.6],
                        [1.0, 0.0, 0.9],
                    ],
                },
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: [0, 1],
                tolerance: 1e-5,
                uses: Vec::new(),
            }],
            vertices: vec![
                Vertex {
                    point: [0.0, 0.0, 0.0],
                    tolerance: 1e-6,
                },
                Vertex {
                    point: [1.0, 0.0, 0.9],
                    tolerance: 1e-6,
                },
            ],
        };
        let z_proj = projected_edge(&z_fold, &Plane::XY, 0, 1e-5, 64, 1e6)
            .unwrap()
            .unwrap();
        assert!(
            matches!(z_proj.as_slice(), [Projection::Spline { .. }]),
            "retracing Z-foldback must not collapse to a line: {z_proj:?}"
        );

        // 6. End-to-end extrude: extruding the raw cusped #35509 spline fails Bad CurveCusp,
        // whereas extruding a closed triangular profile using the projected edge builds a valid
        // 90 mm solid passing full body validation.
        let apex = [p0_2d[0] - 5.0, p2_2d[1], 0.0];
        let raw_profile = vec![
            crate::sweep::Curve::Nurbs {
                degree: 2,
                points: vec![
                    [p0_2d[0], p0_2d[1], 0.0, w[0]],
                    [p1_2d[0], p1_2d[1], 0.0, w[1]],
                    [p2_2d[0], p2_2d[1], 0.0, w[2]],
                ],
                knots: vec![4.0, 4.0, 4.0, 5.0, 5.0, 5.0],
            },
            crate::sweep::Curve::Line {
                start: [p2_2d[0], p2_2d[1], 0.0],
                end: apex,
            },
            crate::sweep::Curve::Line {
                start: apex,
                end: [p0_2d[0], p0_2d[1], 0.0],
            },
        ];
        let raw_solid = crate::sweep::extrude(
            &raw_profile,
            [0.0, 0.0, 1.0],
            90.0,
            0.0,
            crate::sweep::DraftCorner::Round,
            true,
        )
        .expect("raw profile builds before check");
        let raw_check = raw_solid
            .check(crate::check::CheckLevel::All)
            .expect("check raw solid");
        assert!(
            !raw_check.is_valid() && raw_check.text.contains("Bad CurveCusp"),
            "raw cusped #35509 spline must fail Bad CurveCusp: {}",
            raw_check.text
        );

        let projected = projected_edge(&tilted, &Plane::XY, 0, 1e-5, 64, 1e6)
            .unwrap()
            .unwrap();
        let [Projection::Line(a, b)] = projected.as_slice() else {
            panic!("expected Line projection, got {projected:?}");
        };
        let fixed_profile = vec![
            crate::sweep::Curve::Line {
                start: [a.x, a.y, 0.0],
                end: [b.x, b.y, 0.0],
            },
            crate::sweep::Curve::Line {
                start: [b.x, b.y, 0.0],
                end: apex,
            },
            crate::sweep::Curve::Line {
                start: apex,
                end: [a.x, a.y, 0.0],
            },
        ];
        let fixed_solid = crate::sweep::extrude(
            &fixed_profile,
            [0.0, 0.0, 1.0],
            90.0,
            0.0,
            crate::sweep::DraftCorner::Round,
            true,
        )
        .expect("extrude with projected line");
        let fixed_check = fixed_solid
            .check(crate::check::CheckLevel::All)
            .expect("check fixed solid");
        assert!(
            fixed_check.is_valid(),
            "extruded solid must pass full check without Bad CurveCusp: {}",
            fixed_check.text
        );

        // 7. Control: at large coordinates where rounding exceeds zone_tol_3d, straightness
        // tolerance stays capped at min(tol, zone) and never widens to flatten a bent spline.
        let far = 1.0e8_f64;
        let far_plane = Plane {
            origin: Vec3::new(far, 0.0, 0.0),
            x: Vec3::X,
            y: Vec3::Y,
        };
        let far_cubic = Brep {
            version: 1,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: vec![Edge {
                curve: Curve::Spline {
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    points: vec![
                        [far, 0.0, 0.0],
                        [far, 0.0, 0.5],
                        [far + 0.5, 5e-5, 0.5],
                        [far + 1.0, 0.0, 1.0],
                    ],
                },
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: [0, 1],
                tolerance: 1e-3,
                uses: Vec::new(),
            }],
            vertices: vec![
                Vertex {
                    point: [far, 0.0, 0.0],
                    tolerance: 1e-6,
                },
                Vertex {
                    point: [far + 1.0, 0.0, 1.0],
                    tolerance: 1e-6,
                },
            ],
        };
        let far_proj = projected_edge(&far_cubic, &far_plane, 0, 1e-3, 64, 1e9)
            .unwrap()
            .unwrap();
        assert!(
            matches!(far_proj.as_slice(), [Projection::Spline { .. }]),
            "large-coordinate bent spline must not widen past zone_tol_3d: {far_proj:?}"
        );
    }
}
