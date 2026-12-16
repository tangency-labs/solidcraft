//! S5 extraction from one self-intersecting offset face's scratch arrangement.
//!
//! Upstream: none (solidcore-native). No source topology is edited. All cells are
//! classified before deletion; a caller must discard the scratch body on refusal.

use super::cells::{classify_cell, CellDecision};
use crate::boolean::merge::p4::KernelManifoldIntersector;
use crate::error::{Result, SolidError};
use crate::geom::context::Context;
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::face::p2::{point_classify, PointClassifyOptions};
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p1::certified_uv_trim_domain;
use crate::topology::{Brep, EdgeId, FaceId};

const OP: &str = "offset::construction::folds::extract";

/// The cells and seams of one original face, together with the requested wall.
pub struct FoldCells<'a> {
    /// Original face whose offset was split.
    pub original: FaceId,
    /// Every face produced by imprinting that offset.
    pub cells: &'a [FaceId],
    /// Shared edges produced by the self-intersection imprints.
    pub seams: &'a [EdgeId],
    /// Positive requested distance.
    pub thickness: f64,
    /// Original modelling tolerance, never widened.
    pub tolerance: f64,
}

/// Remove the cells that fail the wall distance and return retained trimmed faces.
/// Returns `None` if any cell is uncertified, all cells vanish, or a surviving fold
/// seam fails to have two retained faces and manifold, oppositely directed uses.
/// No refused scratch arrangement may be used by the offset executive.
///
/// # Errors
/// Cancellation, invalid topology, projection/enclosure and face-deletion errors.
pub fn extract_cells(
    kernel: &mut Kernel,
    original: &mut Brep,
    scratch: &mut Brep,
    request: &FoldCells<'_>,
    env: &mut NotifyEnv<'_>,
) -> Result<Option<Vec<FaceId>>> {
    if !scratch.editing_enabled() {
        return Err(SolidError::invalid_input(
            OP,
            "fold extraction needs a scratch body in editing state",
        ));
    }
    if request.seams.is_empty() || request.cells.is_empty() {
        return Ok(None);
    }
    let source_face = original.face(request.original)?;
    let source = source_face
        .surface
        .clone()
        .ok_or_else(|| SolidError::invalid_input(OP, "original face has no surface"))?;
    let source_domain =
        if let Some(domain) = certified_uv_trim_domain(kernel, original, request.original)? {
            domain
        } else {
            // The entire natural surface is a superset of an unextended trimmed
            // face. Bounding against it is conservative when pcurves are absent.
            let natural = source.natural_uv_domain_with_nurb(kernel)?;
            let face_domain = original.face(request.original)?.uv_domain;
            if face_domain.min.x < natural.min.x
                || face_domain.max.x > natural.max.x
                || face_domain.min.y < natural.min.y
                || face_domain.max.y > natural.max.y
            {
                return Ok(None);
            }
            natural
        };
    let mut retained = Vec::new();
    let mut discarded = Vec::new();
    for &cell in request.cells {
        kernel.check_cancelled(OP)?;
        let Some(domain) = certified_uv_trim_domain(kernel, scratch, cell)? else {
            return Ok(None);
        };
        let surface = scratch
            .face(cell)?
            .surface
            .clone()
            .ok_or_else(|| SolidError::invalid_input(OP, "offset cell has no surface"))?;
        // Reserve the remaining tolerance for the seam and subsequent certified
        // surface representation; the clearance proof never spends the full budget.
        match classify_cell(
            kernel,
            &source,
            &source_domain,
            &surface,
            &domain,
            request.thickness,
            request.tolerance * 0.25,
        )? {
            CellDecision::Keep => retained.push(cell),
            CellDecision::DiscardWitness {
                offset_uv,
                original_uv,
            } => {
                if !interior(
                    kernel,
                    original,
                    request.original,
                    original_uv,
                    request.tolerance,
                )? || !interior(kernel, scratch, cell, offset_uv, request.tolerance)?
                {
                    return Ok(None);
                }
                discarded.push(cell);
            }
            CellDecision::Uncertified => return Ok(None),
        }
    }
    if retained.is_empty() || discarded.is_empty() {
        return Ok(None);
    }
    // Return a lent context before the topology deleter takes it, as for the
    // executive's existing face deletion. The deleter preserves the shared seam
    // curve and its UV uses; it does not fit or recreate geometry.
    let key_of = env.key_of;
    Context::with_lease_returned(kernel, env.context.as_deref_mut(), |kernel| {
        KernelManifoldIntersector::delete_faces_with_keys(
            kernel,
            scratch,
            &discarded,
            &mut *env.records,
            &mut *env.attributes,
            key_of,
        )
    })?;
    // Deletion changes the radial uses and face adjacency queried below.
    scratch.refresh_cached_topology();
    if retained.iter().any(|&face| scratch.face(face).is_err()) {
        return Ok(None);
    }
    for &seam in request.seams {
        if scratch.edge(seam).is_err() {
            continue;
        }
        let faces = edge::faces(scratch, seam, None)?;
        if faces.len() != 2
            || faces.iter().any(|f| !retained.contains(f))
            || !edge::is_manifold(scratch, seam)?
        {
            return Ok(None);
        }
        let mut orientations = Vec::new();
        for &edgeuse in &scratch.edge(seam)?.edgeuses {
            let Some(faceuse) = eu::faceuse(scratch, edgeuse)? else {
                return Ok(None);
            };
            if eu::faceuse_orientation(scratch, faceuse)? == OrientType::Same {
                orientations.push(eu::orientation(scratch, edgeuse)?);
            }
        }
        let [first, second] = orientations.as_slice() else {
            return Ok(None);
        };
        if first == second {
            return Ok(None);
        }
    }
    scratch.refresh_cached_topology();
    Ok(Some(retained))
}

fn interior(
    kernel: &Kernel,
    body: &mut Brep,
    face: FaceId,
    uv: Point2,
    tolerance: f64,
) -> Result<bool> {
    let mut point = PointClassification::new(tolerance);
    point_classify(
        kernel,
        body,
        face,
        uv,
        &mut point,
        PointClassifyOptions {
            src_zone_tol_3d: tolerance,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..PointClassifyOptions::default()
        },
    )?;
    Ok(point.point_class() == PointClassType::Face)
}

/// Give retained cells separate regular supports and certified nets, without
/// changing their parameter coordinates. Certify the shared seam against both
/// cropped definitions before installing any surface. No sampled fit is used.
///
/// # Errors
/// Unsupported bases, failed trimming/fitting, an unproved seam or topology edits.
pub fn certify_patches(
    kernel: &Kernel,
    scratch: &mut Brep,
    faces: &[FaceId],
    seams: &[EdgeId],
    tolerance: f64,
    env: &mut NotifyEnv<'_>,
) -> Result<()> {
    use crate::blend::fillet_section::station::as_b_spline;
    use crate::curve::curve::{Curve, CurveKind};
    use crate::offset::curve_on_surfaces::curve_on_surfaces;
    use crate::offset::offset_executive::p1::certified_offset_surface;
    use crate::surface::surface::{Surface, SurfaceKind};
    use crate::topology::face::{p1 as face1, p2 as face2, p4 as face4};
    use solidcore_kernel::EntityRef;
    let unsupported = || SolidError::Unsupported {
        operation: OP,
        reason: "the retained offset patches or their shared seam could not be certified",
    };
    let budget = tolerance * 0.25;
    let mut prepared = Vec::new();
    for &face in faces {
        let mut domain =
            certified_uv_trim_domain(kernel, scratch, face)?.ok_or_else(unsupported)?;
        let requested = domain;
        let patch = scratch
            .face(face)?
            .surface
            .as_ref()
            .ok_or_else(unsupported)?;
        let SurfaceKind::OffsetSurface(offset) = patch.kind() else {
            return Err(unsupported());
        };
        // S4 proved this cell entirely inside the stored base's natural domain.
        // Trim an owned copy of that base, rather than editing an offset which
        // may borrow its base or choose a lazy extension outside that domain.
        let base = offset.base_surface();
        if base.procedural_definition().is_some() {
            return Err(unsupported());
        }
        let spline = as_b_spline(kernel, base)?.ok_or_else(unsupported)?;
        let mut basis = Surface::from(spline.into_owned());
        // Knot insertion preserves the parameter map. Trimming an analytic
        // extrusion directly may reparameterise it and invalidate both preimages.
        basis.trim_with_domain_with(
            kernel,
            &mut domain,
            crate::nurbs::b_spline_surface_n_lib::p2::TrimOptions {
                snap_roundoff_to_knots: true,
            },
        )?;
        let support = basis
            .create_offset_surface(kernel, offset.offset_distance(), budget)?
            .ok_or_else(unsupported)?;
        let SurfaceKind::OffsetSurface(definition) = support.kind() else {
            return Err(unsupported());
        };
        let (certified, bound) = certified_offset_surface(kernel, definition, budget)?;
        if !bound.is_finite() || bound > budget {
            return Err(unsupported());
        }
        let domain = certified.natural_uv_domain_with_nurb(kernel)?;
        if !requested.is_contained_by(&domain, 0.0) {
            return Err(unsupported());
        }
        let mut uses = Vec::new();
        for lu in face4::upward_loopuses(scratch, face, false, None)? {
            for edgeuse in eu::loopuse_edgeuses(scratch, lu)? {
                for use_id in [Some(edgeuse), eu::mate(scratch, edgeuse)?]
                    .into_iter()
                    .flatten()
                {
                    if !uses.contains(&use_id) {
                        uses.push(use_id);
                    }
                }
            }
        }
        let mut trims = Vec::new();
        for use_id in uses {
            if let Some(curve) = scratch.edgeuse(use_id)?.uv_trim_curve.clone() {
                trims.push((use_id, curve));
            }
        }
        prepared.push((face, support, certified, domain, trims));
    }
    for &seam in seams {
        if scratch.edge(seam).is_err() {
            continue;
        }
        let adjacent = edge::faces(scratch, seam, None)?;
        let [first, second] = adjacent.as_slice() else {
            return Err(unsupported());
        };
        let a = &prepared
            .iter()
            .find(|p| p.0 == *first)
            .ok_or_else(unsupported)?
            .1;
        let b = &prepared
            .iter()
            .find(|p| p.0 == *second)
            .ok_or_else(unsupported)?
            .1;
        let curve = scratch.edge(seam)?.curve.as_ref().ok_or_else(unsupported)?;
        // A line's rational linear form is the same definition, not a fit.
        let curve = match curve.kind() {
            CurveKind::Line(line) => Curve::from(line.base_with_nurb()?.into_owned()),
            _ => curve.clone(),
        };
        if !curve_on_surfaces(kernel, &curve, scratch.edge(seam)?.interval, [a, b], budget)? {
            return Err(unsupported());
        }
    }
    for (face, _support, certified, domain, trims) in prepared {
        let this = (env.key_of)(EntityRef::Face(face));
        let _ = face1::set_surface_notified(
            kernel,
            scratch,
            env,
            face,
            this,
            certified,
            true,
            [None, None],
        )?;
        face2::set_uv_domain(scratch, face, &domain)?;
        // As in ReplaceImplicitOffsets: the certified net retains the exact
        // definition and the parameter coordinates, so these trims are unchanged.
        // Restoring owned curves also preserves their original gap/tolerance data.
        for (use_id, trim) in trims {
            scratch.edgeuse_mut(use_id)?.uv_trim_curve = Some(trim);
        }
    }
    Ok(())
}
