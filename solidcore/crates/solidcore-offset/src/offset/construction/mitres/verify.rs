//! Closedness and geometric verification of the Stage S2 raw offset surface (`Σ`).
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`ClosednessDefect`]     | none     |
//! | [`ClosednessReport`]     | none     |
//! | [`verify_closed`]        | none     |
//!
//! Deviations: not upstream. Checks both combinatorial closure (`∂Σ = 0`: every mitre edge
//! used exactly twice with opposite orientations and every sheet loop chained end-to-end)
//! and geometric closure (edge endpoints within vertex tolerance, edge midpoints on both
//! incident sheets' surfaces within tolerance). No input-driven recursion; cancellation is
//! polled per edge.

use std::collections::BTreeMap;

use solidcore_kernel::error::Result;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector3d::Point3;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;

use super::{EdgeDirection, MitreEdgeId, MitreVertexId, RawOffsetSurface, SheetId};

const OP: &str = "offset::construction::mitres::verify_closed";

/// A combinatorial or geometric defect found while verifying that `Σ` is closed and
/// consistently oriented.
#[derive(Debug, Clone, PartialEq)]
pub enum ClosednessDefect {
    /// A sheet carries no boundary loops.
    EmptySheet {
        /// The sheet with no loops.
        sheet: SheetId,
    },
    /// A loop on `sheet` has no edges.
    EmptyLoop {
        /// The sheet containing the empty loop.
        sheet: SheetId,
        /// Index of the loop on the sheet.
        loop_index: usize,
    },
    /// Consecutive oriented edges in a loop do not share the connecting vertex.
    BrokenLoopChain {
        /// The sheet containing the loop.
        sheet: SheetId,
        /// Index of the loop on the sheet.
        loop_index: usize,
        /// Index of the edge whose end vertex does not match the next edge's start vertex.
        edge_position: usize,
        /// End vertex of the current oriented edge.
        expected_vertex: MitreVertexId,
        /// Start vertex of the following oriented edge.
        actual_vertex: MitreVertexId,
    },
    /// A mitre edge is not used exactly once forward and once reversed across `Σ`.
    UnbalancedEdgeUse {
        /// The unbalanced edge.
        edge: MitreEdgeId,
        /// Number of `Forward` uses across all sheet loops.
        forward_uses: usize,
        /// Number of `Reversed` uses across all sheet loops.
        reversed_uses: usize,
    },
    /// An edge's 3D curve endpoint lies farther from its assigned vertex than allowed.
    EndpointMismatch {
        /// The edge whose endpoint diverges.
        edge: MitreEdgeId,
        /// `true` for the start endpoint, `false` for the end endpoint.
        at_start: bool,
        /// Measured Euclidean gap between the curve endpoint and the vertex point.
        gap: f64,
        /// Maximum allowed gap.
        limit: f64,
    },
    /// An edge's midpoint lies farther from an incident sheet's surface than allowed.
    MidpointOffSheet {
        /// The edge whose midpoint was checked.
        edge: MitreEdgeId,
        /// The incident sheet.
        sheet: SheetId,
        /// Measured distance from the edge midpoint to the sheet's surface.
        gap: f64,
        /// Maximum allowed gap.
        limit: f64,
    },
}

/// Summary of verifying that a [`RawOffsetSurface`] is closed and consistently oriented.
#[derive(Debug, Clone)]
pub struct ClosednessReport {
    /// Number of trimmed sheets checked.
    pub sheet_count: usize,
    /// Number of mitre edges checked.
    pub edge_count: usize,
    /// Number of mitre vertices checked.
    pub vertex_count: usize,
    /// Worst measured endpoint gap across all mitre edges.
    pub max_endpoint_gap: f64,
    /// Worst measured midpoint-to-sheet distance across all incident edge/sheet pairs.
    pub max_sheet_gap: f64,
    /// All combinatorial or geometric defects found (empty when `Σ` is closed).
    pub defects: Vec<ClosednessDefect>,
}

impl ClosednessReport {
    /// Whether `Σ` passed every combinatorial and geometric closedness check.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.defects.is_empty()
    }
}

/// Distance from `point` to `surface` (exact plane distance for planes, global solve
/// over the surface's natural UV domain for curved surfaces).
fn distance_to_surface(k: &Kernel, surface: &Surface, point: Point3, tol: f64) -> Result<f64> {
    if let SurfaceKind::Plane(plane) = surface.kind() {
        let (origin, normal, _) = plane.is_planar();
        if let Ok(unit) = normal.unitize() {
            return Ok((point - origin).dot(unit).abs());
        }
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let sols = surface.global_point_solve::<NoObject>(
        k,
        None,
        &domain,
        SolverOperation::Minimize,
        point,
        tol.max(1e-7),
        None,
        SolutionRequested::Single,
    )?;
    if let Some(first) = sols.as_slice().first() {
        return Ok(first.start.solution_value.abs());
    }
    Ok(f64::INFINITY)
}

/// Verifies that `raw` (`Σ`) is topologically closed (`∂Σ = 0`: every mitre edge used
/// once forward and once reversed, every loop chained end-to-end) and geometrically
/// consistent (endpoints match vertices and midpoints lie on both incident sheets).
pub fn verify_closed(k: &Kernel, raw: &RawOffsetSurface) -> Result<ClosednessReport> {
    let mut defects = Vec::new();
    let mut edge_counts: BTreeMap<MitreEdgeId, (usize, usize)> = BTreeMap::new();
    let mut edge_sheets: BTreeMap<MitreEdgeId, Vec<SheetId>> = BTreeMap::new();

    for edge in &raw.edges {
        edge_counts.insert(edge.id, (0, 0));
        edge_sheets.insert(edge.id, Vec::new());
    }

    // 1. Sheet loop chaining and edge-use incidence counts.
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        if sheet.loops.is_empty() {
            defects.push(ClosednessDefect::EmptySheet { sheet: sheet.id });
            continue;
        }
        for (loop_index, mloop) in sheet.loops.iter().enumerate() {
            if mloop.edges.is_empty() {
                defects.push(ClosednessDefect::EmptyLoop {
                    sheet: sheet.id,
                    loop_index,
                });
                continue;
            }
            let len = mloop.edges.len();
            for pos in 0..len {
                let Some(curr) = mloop.edges.get(pos) else {
                    continue;
                };
                let next_pos = if pos + 1 == len { 0 } else { pos + 1 };
                let Some(next) = mloop.edges.get(next_pos) else {
                    continue;
                };

                if let Some((fwd, rev)) = edge_counts.get_mut(&curr.edge) {
                    match curr.direction {
                        EdgeDirection::Forward => *fwd += 1,
                        EdgeDirection::Reversed => *rev += 1,
                    }
                }
                if let Some(list) = edge_sheets.get_mut(&curr.edge) {
                    list.push(sheet.id);
                }

                if let (Some(curr_edge), Some(next_edge)) =
                    (raw.edges.get(curr.edge.0), raw.edges.get(next.edge.0))
                {
                    let curr_end = match curr.direction {
                        EdgeDirection::Forward => curr_edge.end,
                        EdgeDirection::Reversed => curr_edge.start,
                    };
                    let next_start = match next.direction {
                        EdgeDirection::Forward => next_edge.start,
                        EdgeDirection::Reversed => next_edge.end,
                    };
                    if curr_end != next_start {
                        defects.push(ClosednessDefect::BrokenLoopChain {
                            sheet: sheet.id,
                            loop_index,
                            edge_position: pos,
                            expected_vertex: curr_end,
                            actual_vertex: next_start,
                        });
                    }
                }
            }
        }
    }

    for (edge, (forward_uses, reversed_uses)) in edge_counts {
        if forward_uses != 1 || reversed_uses != 1 {
            defects.push(ClosednessDefect::UnbalancedEdgeUse {
                edge,
                forward_uses,
                reversed_uses,
            });
        }
    }

    // 2. Geometric endpoint and surface-incidence checks.
    let mut max_endpoint_gap: f64 = 0.0;
    let mut max_sheet_gap: f64 = 0.0;
    for edge in &raw.edges {
        k.check_cancelled(OP)?;
        let p_start = edge.curve_3d.evaluate_point(k, edge.interval.min())?;
        let p_end = edge.curve_3d.evaluate_point(k, edge.interval.max())?;
        let p_mid = edge
            .curve_3d
            .evaluate_point(k, edge.interval.evaluate(0.5))?;

        if let Some(vs) = raw.vertices.get(edge.start.0) {
            let gap = p_start.distance(vs.point);
            max_endpoint_gap = max_endpoint_gap.max(gap);
            let limit = (edge.tolerance + vs.tolerance).max(raw.tolerance * 10.0);
            if gap > limit {
                defects.push(ClosednessDefect::EndpointMismatch {
                    edge: edge.id,
                    at_start: true,
                    gap,
                    limit,
                });
            }
        }
        if let Some(ve) = raw.vertices.get(edge.end.0) {
            let gap = p_end.distance(ve.point);
            max_endpoint_gap = max_endpoint_gap.max(gap);
            let limit = (edge.tolerance + ve.tolerance).max(raw.tolerance * 10.0);
            if gap > limit {
                defects.push(ClosednessDefect::EndpointMismatch {
                    edge: edge.id,
                    at_start: false,
                    gap,
                    limit,
                });
            }
        }

        if let Some(sheets) = edge_sheets.get(&edge.id) {
            for &sid in sheets {
                let Some(sheet) = raw.sheets.get(sid.0) else {
                    continue;
                };
                let gap = distance_to_surface(k, &sheet.surface, p_mid, raw.tolerance)?;
                max_sheet_gap = max_sheet_gap.max(gap);
                let limit = (edge.tolerance * 10.0).max(raw.tolerance * 100.0);
                if gap > limit {
                    defects.push(ClosednessDefect::MidpointOffSheet {
                        edge: edge.id,
                        sheet: sid,
                        gap,
                        limit,
                    });
                }
            }
        }
    }

    Ok(ClosednessReport {
        sheet_count: raw.sheets.len(),
        edge_count: raw.edges.len(),
        vertex_count: raw.vertices.len(),
        max_endpoint_gap,
        max_sheet_gap,
        defects,
    })
}
