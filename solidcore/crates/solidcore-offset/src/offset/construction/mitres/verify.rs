//! Certified closedness and geometric verification of the Stage S2 raw offset surface (`Σ`).
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`ClosednessDefect`]     | none     |
//! | [`ClosednessReport`]     | none     |
//! | [`verify_closed`]        | none     |
//!
//! Deviations: not upstream. Checks both combinatorial closure (`∂Σ = 0`: no dangling
//! references, every mitre edge used exactly once forward and once reversed, and every sheet
//! loop chained end-to-end) and geometric closure:
//! - edge endpoints lie within their stored tolerance budget `max(τ_e + τ_v, raw.tolerance)`;
//! - every mitre edge curve is **proved** to lie on both incident sheets' surfaces over its
//!   entire trimmed interval within `max(τ_e + τ_f, raw.tolerance)` via a single
//!   [`crate::offset::curve_on_surfaces::curve_on_surfaces`] call per edge.
//!
//! For sheets carrying an [`OffsetDefinition`](solidcore_kernel::surface::offset_definition::OffsetDefinition),
//! incidence is proved against the underlying exact offset definition (`S + d n`). For
//! spheres and tori (which `solidcore` evaluates through their exact rational NURB),
//! incidence is proved against their rational NURB via `curve_on_surfaces`. No input-driven
//! recursion; cancellation is polled per sheet and per edge.

use std::collections::BTreeMap;

use solidcore_kernel::error::Result;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::topology::brep::p3::with_nurb;

use crate::offset::curve_on_surfaces::curve_on_surfaces;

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
    /// A sheet loop references a [`MitreEdgeId`] that does not exist in `RawOffsetSurface::edges`.
    DanglingEdgeRef {
        /// The sheet containing the loop.
        sheet: SheetId,
        /// Index of the loop on the sheet.
        loop_index: usize,
        /// Position of the oriented edge inside the loop.
        edge_position: usize,
        /// The missing or mismatched edge id.
        edge: MitreEdgeId,
    },
    /// An edge references a [`MitreVertexId`] that does not exist in `RawOffsetSurface::vertices`.
    DanglingVertexRef {
        /// The edge referencing the missing vertex.
        edge: MitreEdgeId,
        /// `true` for the start endpoint, `false` for the end endpoint.
        at_start: bool,
        /// The missing or mismatched vertex id.
        vertex: MitreVertexId,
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
    /// An edge's 3D curve endpoint lies farther from its assigned vertex than
    /// `max(τ_e + τ_v, raw.tolerance)`.
    EndpointMismatch {
        /// The edge whose endpoint diverges.
        edge: MitreEdgeId,
        /// `true` for the start endpoint, `false` for the end endpoint.
        at_start: bool,
        /// Measured Euclidean gap between the curve endpoint and the vertex point.
        gap: f64,
        /// Tolerance budget `max(τ_e + τ_v, raw.tolerance)`.
        limit: f64,
    },
    /// An edge curve could not be proved within `max(τ_e + τ_f, raw.tolerance)` of its incident
    /// sheet surface(s) over its trimmed interval via [`curve_on_surfaces`].
    CurveOffSheet {
        /// The edge that failed certified incidence.
        edge: MitreEdgeId,
        /// The incident sheet(s) against which certified incidence failed.
        sheets: Vec<SheetId>,
        /// Tolerance budget `max(τ_e + τ_f, raw.tolerance)`.
        limit: f64,
    },
}

/// Summary of verifying that a [`RawOffsetSurface`] is closed and geometrically certified.
#[derive(Debug, Clone)]
pub struct ClosednessReport {
    /// Number of trimmed sheets checked.
    pub sheet_count: usize,
    /// Number of mitre edges checked.
    pub edge_count: usize,
    /// Number of mitre vertices checked.
    pub vertex_count: usize,
    /// Worst measured endpoint gap across all mitre edges with valid vertex references.
    pub max_endpoint_gap: f64,
    /// All combinatorial or geometric defects found (empty when `Σ` is closed and certified).
    pub defects: Vec<ClosednessDefect>,
}

impl ClosednessReport {
    /// Whether `Σ` passed every combinatorial and certified geometric closedness check.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.defects.is_empty()
    }
}

/// Resolves a sheet's surface into the form [`curve_on_surfaces`] certifies:
/// - `Plane`, `Cone`, bare `BSpline`, and `OffsetSurface(BSpline)` pass through directly.
/// - A `BSpline` carrying a kept [`OffsetDefinition`] checks against the exact
///   `OffsetSurface(def.base(), def.distance())` when its base is a bare `BSpline`, or the
///   certified bare net with `def.bound()` accounted for in the sheet tolerance.
/// - `Sphere` and `Torus` (which `solidcore` evaluates through their exact rational NURB)
///   resolve to that exact rational `BSplineSurface`.
pub(crate) fn surface_for_incidence_proof(
    k: &Kernel,
    surface: &Surface,
) -> Result<Option<Surface>> {
    if let Some(def) = surface.offset_definition() {
        if matches!(def.base().kind(), SurfaceKind::BSpline(_))
            && def.base().procedural_definition().is_none()
        {
            let exact =
                OffsetSurface::new(k, def.distance(), def.base().clone(), true, SS_UNKNOWN)?;
            return Ok(Some(Surface::from(exact)));
        }
        return Ok(None);
    }
    if surface.procedural_definition().is_some() {
        return Ok(None);
    }
    match surface.kind() {
        SurfaceKind::Plane(_) | SurfaceKind::BSpline(_) | SurfaceKind::OffsetSurface(_) => {
            Ok(Some(surface.clone()))
        }
        SurfaceKind::Cone(c) => {
            // `curve_on_surfaces` handles full-turn cones analytically; partial-turn cones
            // (e.g. 90° fillet cylinders or partial circular step walls) evaluate through
            // their exact rational NURB, just like spheres and tori.
            let turn = c.rev().anal_uv_domain.u_interval().length();
            if turn >= 360.0 {
                Ok(Some(surface.clone()))
            } else {
                Ok(with_nurb(k, surface)?.map(|cow| Surface::from(cow.into_owned())))
            }
        }
        // An extrusion (a thicken's unmoved copy of an extruded face, #32027) is proved on its
        // exact NURB, as spheres and tori are: `curve_on_surfaces` does not take the kind.
        SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) | SurfaceKind::SurfOfExtrusion(_) => {
            Ok(with_nurb(k, surface)?.map(|cow| Surface::from(cow.into_owned())))
        }
        _ => Ok(None),
    }
}

/// Verifies that `raw` (`Σ`) is topologically closed (`∂Σ = 0`: no dangling references,
/// every mitre edge used once forward and once reversed, every loop chained end-to-end) and
/// geometrically certified (endpoints within `max(τ_e + τ_v, raw.tolerance)` and every edge
/// proved on both incident sheets within `max(τ_e + τ_f, raw.tolerance)` via
/// [`curve_on_surfaces`]).
///
/// # Errors
///
/// Propagates kernel cancellation or curve/surface evaluation errors.
pub fn verify_closed(k: &Kernel, raw: &RawOffsetSurface) -> Result<ClosednessReport> {
    let mut defects = Vec::new();
    let mut edge_counts: BTreeMap<MitreEdgeId, (usize, usize)> = BTreeMap::new();
    let mut edge_sheets: BTreeMap<MitreEdgeId, Vec<SheetId>> = BTreeMap::new();

    for edge in &raw.edges {
        edge_counts.insert(edge.id, (0, 0));
        edge_sheets.insert(edge.id, Vec::new());
    }

    let lookup_edge = |id: MitreEdgeId| raw.edges.get(id.0).filter(|e| e.id == id);
    let lookup_vertex = |id: MitreVertexId| raw.vertices.get(id.0).filter(|v| v.id == id);

    // 1. Sheet loop dangling-reference, chaining, and edge-use incidence checks.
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
                let Some(curr_edge) = lookup_edge(curr.edge) else {
                    defects.push(ClosednessDefect::DanglingEdgeRef {
                        sheet: sheet.id,
                        loop_index,
                        edge_position: pos,
                        edge: curr.edge,
                    });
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

                let next_pos = if pos + 1 == len { 0 } else { pos + 1 };
                let Some(next) = mloop.edges.get(next_pos) else {
                    continue;
                };
                if let Some(next_edge) = lookup_edge(next.edge) {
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

    // Pre-resolve sheet surfaces for certified curve-on-surface checks.
    let mut sheet_proof_surfs: Vec<Option<Surface>> = Vec::new();
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        sheet_proof_surfs.push(surface_for_incidence_proof(k, &sheet.surface)?);
    }

    // 2. Geometric endpoint checks (`max(τ_e + τ_v, raw.tolerance)`) and certified
    //    surface-incidence proofs (`max(τ_e + τ_f, raw.tolerance)` via a single
    //    `curve_on_surfaces` call per edge across its two incident sheets).
    let mut max_endpoint_gap: f64 = 0.0;
    for edge in &raw.edges {
        k.check_cancelled(OP)?;
        let p_start = edge.curve_3d.evaluate_point(k, edge.interval.min())?;
        let p_end = edge.curve_3d.evaluate_point(k, edge.interval.max())?;

        match lookup_vertex(edge.start) {
            Some(vs) => {
                let gap = p_start.distance(vs.point);
                max_endpoint_gap = max_endpoint_gap.max(gap);
                let limit = (edge.tolerance + vs.tolerance).max(raw.tolerance);
                if gap > limit {
                    defects.push(ClosednessDefect::EndpointMismatch {
                        edge: edge.id,
                        at_start: true,
                        gap,
                        limit,
                    });
                }
            }
            None => {
                defects.push(ClosednessDefect::DanglingVertexRef {
                    edge: edge.id,
                    at_start: true,
                    vertex: edge.start,
                });
            }
        }

        match lookup_vertex(edge.end) {
            Some(ve) => {
                let gap = p_end.distance(ve.point);
                max_endpoint_gap = max_endpoint_gap.max(gap);
                let limit = (edge.tolerance + ve.tolerance).max(raw.tolerance);
                if gap > limit {
                    defects.push(ClosednessDefect::EndpointMismatch {
                        edge: edge.id,
                        at_start: false,
                        gap,
                        limit,
                    });
                }
            }
            None => {
                defects.push(ClosednessDefect::DanglingVertexRef {
                    edge: edge.id,
                    at_start: false,
                    vertex: edge.end,
                });
            }
        }

        if let Some(sheets) = edge_sheets.get(&edge.id) {
            let mut unique_sids: Vec<SheetId> = Vec::new();
            for &sid in sheets {
                if !unique_sids.contains(&sid) {
                    unique_sids.push(sid);
                }
            }

            let mut provable: Vec<(SheetId, f64, &Surface)> = Vec::new();
            for sid in unique_sids {
                let Some(sheet) = raw.sheets.get(sid.0).filter(|s| s.id == sid) else {
                    continue;
                };
                // Floor at `raw.tolerance` so exact edges (`τ_e = 0`) on exact analytic sheets
                // (`τ_f = 0`) pass `curve_on_surfaces`, which rejects `tol <= 0`.
                let limit = (edge.tolerance + sheet.tolerance).max(raw.tolerance);
                match sheet_proof_surfs.get(sid.0).and_then(Option::as_ref) {
                    Some(surf) => provable.push((sid, limit, surf)),
                    None => defects.push(ClosednessDefect::CurveOffSheet {
                        edge: edge.id,
                        sheets: vec![sid],
                        limit,
                    }),
                }
            }

            for pair in provable.chunks(2) {
                match pair {
                    [(sid_a, limit_a, surf_a), (sid_b, limit_b, surf_b)] => {
                        let shared_limit = limit_a.min(*limit_b);
                        let proved = curve_on_surfaces(
                            k,
                            &edge.curve_3d,
                            edge.interval,
                            [*surf_a, *surf_b],
                            shared_limit,
                        )?;
                        if !proved {
                            if limit_a.to_bits() == limit_b.to_bits() {
                                defects.push(ClosednessDefect::CurveOffSheet {
                                    edge: edge.id,
                                    sheets: vec![*sid_a, *sid_b],
                                    limit: shared_limit,
                                });
                            } else {
                                // Asymmetric budgets above `raw.tolerance`: check each side at its
                                // own `max(τ_e + τ_f, raw.tolerance)` before failing.
                                if !curve_on_surfaces(
                                    k,
                                    &edge.curve_3d,
                                    edge.interval,
                                    [*surf_a, *surf_a],
                                    *limit_a,
                                )? {
                                    defects.push(ClosednessDefect::CurveOffSheet {
                                        edge: edge.id,
                                        sheets: vec![*sid_a],
                                        limit: *limit_a,
                                    });
                                }
                                if !curve_on_surfaces(
                                    k,
                                    &edge.curve_3d,
                                    edge.interval,
                                    [*surf_b, *surf_b],
                                    *limit_b,
                                )? {
                                    defects.push(ClosednessDefect::CurveOffSheet {
                                        edge: edge.id,
                                        sheets: vec![*sid_b],
                                        limit: *limit_b,
                                    });
                                }
                            }
                        }
                    }
                    [(sid, limit, surf)]
                        // Seam edge (one sheet referenced twice) or unbalanced single-sheet edge.
                        if !curve_on_surfaces(
                            k,
                            &edge.curve_3d,
                            edge.interval,
                            [*surf, *surf],
                            *limit,
                        )? =>
                    {
                        defects.push(ClosednessDefect::CurveOffSheet {
                            edge: edge.id,
                            sheets: vec![*sid],
                            limit: *limit,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(ClosednessReport {
        sheet_count: raw.sheets.len(),
        edge_count: raw.edges.len(),
        vertex_count: raw.vertices.len(),
        max_endpoint_gap,
        defects,
    })
}
