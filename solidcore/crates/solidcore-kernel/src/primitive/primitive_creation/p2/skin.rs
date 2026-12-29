//! Skins (lofts) through profiles, with optional planar end caps.
//!
//! Upstream: `source/SMLib/src/SmPrimitiveCreation.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`PrimitiveCreation::create_skin_primitive`], [`PrimitiveCreation::create_skin_primitive_traced`] | nine-argument `CreateSkinPrimitive` |
//! | `skin_primitive_internal` (private) | `sm_CreateSkinPrimitiveInternal` |
//! | [`PrimitiveCreation::create_skin_primitive_with_ends`] | (none: the skin with [`SkinEnd`]s) |
//!
//! Deviations: only the ownership-reporting overload is in scope, so the internal
//! function always reports. A curve is transferred when its slot is consumed:
//! planar face construction takes the curves it uses, and composite construction
//! takes every curve of an open profile (upstream reports a lone curve that the
//! composite builder leaves out as not transferred).
//! Profile counts past the curve list and missing curves (upstream out-of-range
//! and null reads) are errors. No recursion. Not upstream (tangency-labs/solidcore#3139):
//! [`PrimitiveCreation::create_skin_primitive_traced`] also traces each side face's
//! profile curves (`p3::skin_sources`), building the same skin.
//! Closed nonplanar wires are skinned as composite curves. Only the end caps
//! require planar wires; an interpolated interior wire need not lie in a plane.
//! Not upstream (tangency-labs/solidcraft#41951): a section between the ends that is flat by
//! the wire test but off the plane the face builder gives it is skinned as a wire too
//! (`has_section_off_its_face_plane`); upstream refuses the skin there.
//! Not upstream (tangency-labs/solidcore#3676): a capped skin's walls that lie on one line
//! (between two sections' segments on that line) are deleted before the stitch, which glues the
//! caps' edges there (`drop_walls_on_a_line`); [`points_on_a_line`], its test, is public for
//! the sheet loft's check of a strip with no area. A skin without caps never makes such a wall
//! (tangency-labs/solidcraft#32998).

use super::PrimitiveCreationAccess;
use crate::curve::composite_curve::CompositeCurve;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::primitive::PrimitiveFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::math::{max2, min2, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_DEG, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::math::{NOW, NOZ};
use crate::primitive::primitive_creation::p1::PrimitiveCreation;
use crate::primitive::primitive_creation::p3::skin_sources::{
    LoopSpans, Segment, SkinSources, SkinTrace,
};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::sweep::skin_ends::{SkinEnd, SkinStarts};
use crate::sweep::topology_sweep::access::FaceRef;
use crate::topology::trimming_tools::order_curves_into_loops;
use crate::topology::{BrepId, FaceId};

const OP: &str = "primitive::primitive_creation::p2::skin";

/// A defect ([`PrimitiveFailure::Defect`]) with the status `SM_ERR` of the phrase it
/// replaces.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    SolidError::primitive(OP, PrimitiveFailure::Defect { why })
}

/// A defect ([`PrimitiveFailure::Defect`]) of an object the kernel built that is not
/// there, with the status `SM_ERR_NULL_POINTER` of the null pointer it replaces.
#[track_caller]
fn broken_link(why: &'static str) -> SolidError {
    Failure::new(OP, PrimitiveFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

// Why each step that fails here is the kernel's fault (`PrimitiveFailure::Defect`).

/// Why the skin's first section face is not there.
const NO_FIRST_FACE: &str = "the skin's first section face is not there, though the planar \
     path made a face of every profile, and a loft of no sections fails before the caps";
/// Why the loft made no side face.
const NO_SIDE_FACES: &str = "the loft succeeded but made no side face, though it makes the \
     faces of each layer's skinned surface";
/// Why a side face has no surface.
const SIDE_FACE_NO_SURFACE: &str = "a side face of the loft has no surface, though the loft \
     made each side face on its skinned surface";
/// Why no side face reaches the skin's u bounds.
const NO_END_CURVES: &str = "no side face's u domain reaches the skin's u bounds, though the \
     bounds are the least and greatest of those same domains (only a non-finite domain \
     misses them)";

/// The curves of the profile of `count` curves from `start` on, and the index past them.
fn profile_curves(
    curves: &[Option<Curve>],
    start: usize,
    count: usize,
) -> Result<(Vec<Curve>, usize)> {
    let end = start
        .checked_add(count)
        .ok_or_else(|| SolidError::invalid_input(OP, "too many profile curves"))?;
    let profile = curves
        .get(start..end)
        .ok_or_else(|| SolidError::invalid_input(OP, "more profile curves than curves"))?
        .iter()
        .map(|c| {
            c.clone()
                .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::NoCurveGiven))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((profile, end))
}

/// Whether the skin needs wire profiles rather than planar faces. Planarity is
/// checked on the joined B-spline's control hull, not a display polyline.
fn has_nonplanar_wire(
    k: &crate::kernel::Kernel,
    counts: &[usize],
    curves: &[Option<Curve>],
    tol: f64,
) -> Result<bool> {
    let mut start = 0usize;
    for &count in counts {
        let (profile, end) = profile_curves(curves, start, count)?;
        let built = CompositeCurve::build_composites_from_curves(k, profile, tol, 0.0)?;
        for mut composite in built.composites {
            // The same plane tolerance as order_curves_into_loops uses, but not the same
            // measure: half the hull's thickness about a plane through three of its points
            // (see has_section_off_its_face_plane).
            if composite.is_closed()
                && !composite
                    .make_composite_nurb()?
                    .is_planar(tol * 1000.0)?
                    .is_planar
            {
                return Ok(true);
            }
        }
        start = end;
    }
    Ok(false)
}

/// Whether the face builder would refuse a section only because it is off its plane, so the
/// skin needs wire profiles though [`has_nonplanar_wire`] calls every section flat.
///
/// That test bounds half the thickness of a section's control hull; the face builder
/// ([`order_curves_into_loops`]) bounds the farthest control point from the loop's mean plane
/// by the same length. A section with one corner out of the plane of the others can pass the
/// first and fail the second. This asks the face builder's own test, with its tolerance `tol`
/// (the scratch B-rep's), before any face is made.
///
/// `false` keeps the planar way wherever the wire way would not serve: a section that is open,
/// has several loops or has no plane at all, and a section that must be flat (the first, whose
/// refusal makes the skin an open one, and the last when it gets a cap).
///
/// # Errors
///
/// A cancelled or unported loop ordering; [`profile_curves`]'.
fn has_section_off_its_face_plane(
    k: &crate::kernel::Kernel,
    counts: &[usize],
    curves: &[Option<Curve>],
    tol: f64,
    cap_ends: bool,
) -> Result<bool> {
    let mut start = 0usize;
    let mut off_plane = false;
    for (ii, &count) in counts.iter().enumerate() {
        let (profile, end) = profile_curves(curves, start, count)?;
        start = end;
        let loops = match order_curves_into_loops(k, &profile, tol) {
            Ok(loops) => loops,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        let must_be_flat = ii == 0 || (cap_ends && ii + 1 == counts.len());
        if !loops.closed || loops.loop_counts.len() != 1 || (must_be_flat && !loops.on_plane) {
            return Ok(false);
        }
        off_plane |= !loops.on_plane;
    }
    Ok(off_plane)
}

impl PrimitiveCreation {
    /// Loft the profiles of `curves`, `curves_in_each_profile` curves each, into the
    /// target B-rep (`CreateSkinPrimitive` with ownership reporting). Closed planar
    /// profiles become faces whose loops are lofted. Nonplanar closed wires are
    /// joined and skinned directly, with planar end caps when requested; open
    /// profiles have no caps. `approx_tol` 0 interpolates
    /// the profiles; `degree` is the loft degree (1 linear, 2 parabolic, 3 cubic).
    /// `transferred` gets one flag per curve: `true` when the call consumed it.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for fewer than two profiles, mismatched profiles or a failed cap;
    /// `SM_ERR_INVALID_INPUT` when capping a planar loft; those of the planar face,
    /// composite, skin and stitch steps.
    pub fn create_skin_primitive(
        &mut self,
        a: &mut impl PrimitiveCreationAccess,
        brep: BrepId,
        curves_in_each_profile: &[usize],
        curves: &mut [Option<Curve>],
        approx_tol: f64,
        degree: usize,
        cap_ends: bool,
        start_faces: &mut Vec<FaceId>,
        side_faces: &mut Vec<FaceId>,
        end_faces: &mut Vec<FaceId>,
        transferred: &mut Vec<bool>,
    ) -> Result<()> {
        skin_primitive_internal(
            self,
            a,
            brep,
            curves_in_each_profile,
            curves,
            approx_tol,
            degree,
            cap_ends,
            [start_faces, side_faces, end_faces],
            transferred,
            [SkinEnd::Free; 2],
            SkinStarts::default(),
            None,
        )
    }

    /// [`PrimitiveCreation::create_skin_primitive`], also tracing which profile curves
    /// each side face was swept from into `trace` (not upstream:
    /// [`crate::primitive::primitive_creation::p3::skin_sources`],
    /// tangency-labs/solidcore#3139). The B-rep and faces are those
    /// `create_skin_primitive` makes; the trace adds no failure.
    ///
    /// # Errors
    ///
    /// Those of [`PrimitiveCreation::create_skin_primitive`].
    #[allow(clippy::too_many_arguments)] // upstream's arguments and the trace
    pub fn create_skin_primitive_traced(
        &mut self,
        a: &mut impl PrimitiveCreationAccess,
        brep: BrepId,
        curves_in_each_profile: &[usize],
        curves: &mut [Option<Curve>],
        approx_tol: f64,
        degree: usize,
        cap_ends: bool,
        [start_faces, side_faces, end_faces]: [&mut Vec<FaceId>; 3],
        transferred: &mut Vec<bool>,
        trace: &mut SkinTrace,
    ) -> Result<()> {
        skin_primitive_internal(
            self,
            a,
            brep,
            curves_in_each_profile,
            curves,
            approx_tol,
            degree,
            cap_ends,
            [start_faces, side_faces, end_faces],
            transferred,
            [SkinEnd::Free; 2],
            SkinStarts::default(),
            Some(trace),
        )
    }

    /// [`PrimitiveCreation::create_skin_primitive`] with how the skin leaves its first
    /// profile and arrives at its last (`ends`, not upstream: [`crate::sweep::skin_ends`]),
    /// tracing into `trace` when given as
    /// [`PrimitiveCreation::create_skin_primitive_traced`] does. With both ends
    /// [`SkinEnd::Free`] the B-rep and faces are those `create_skin_primitive` makes.
    ///
    /// # Errors
    ///
    /// Those of [`PrimitiveCreation::create_skin_primitive`]; for a [`SkinEnd::Square`] end,
    /// `InvalidInput` for an end section or its neighbour that does not span a unique plane
    /// (non-planar curves or straight lines) and for an end with no side to leave to
    /// ([`crate::sweep::skin_ends::end_tangents_of`]). `starts` says where each
    /// closed profile starts ([`SkinStarts`]; with `starts.matched` each is kept as given,
    /// [`PrimitiveCreation::create_skin_from_faces_traced`]).
    #[allow(clippy::too_many_arguments)] // upstream's arguments, the ends and the trace
    pub fn create_skin_primitive_with_ends(
        &mut self,
        a: &mut impl PrimitiveCreationAccess,
        brep: BrepId,
        curves_in_each_profile: &[usize],
        curves: &mut [Option<Curve>],
        approx_tol: f64,
        degree: usize,
        cap_ends: bool,
        [start_faces, side_faces, end_faces]: [&mut Vec<FaceId>; 3],
        transferred: &mut Vec<bool>,
        ends: [SkinEnd; 2],
        starts: SkinStarts,
        trace: Option<&mut SkinTrace>,
    ) -> Result<()> {
        skin_primitive_internal(
            self,
            a,
            brep,
            curves_in_each_profile,
            curves,
            approx_tol,
            degree,
            cap_ends,
            [start_faces, side_faces, end_faces],
            transferred,
            ends,
            starts,
            trace,
        )
    }
}

/// `sm_CreateSkinPrimitiveInternal`: the shared skin implementation.
fn skin_primitive_internal(
    primitive: &mut PrimitiveCreation,
    a: &mut impl PrimitiveCreationAccess,
    brep: BrepId,
    curves_in_each_profile: &[usize],
    curves: &mut [Option<Curve>],
    approx_tol: f64,
    degree: usize,
    cap_ends: bool,
    [start_faces, side_faces, end_faces]: [&mut Vec<FaceId>; 3],
    transferred: &mut Vec<bool>,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
    trace: Option<&mut SkinTrace>,
) -> Result<()> {
    // empty entity maps
    primitive.init_entity_maps();

    // init outputs
    start_faces.clear();
    end_faces.clear();
    side_faces.clear();
    transferred.clear();
    transferred.resize(curves.len(), false);

    // check input, at least two profiles
    if curves_in_each_profile.len() < 2 {
        return Err(SolidError::primitive(
            OP,
            PrimitiveFailure::TooFewProfiles {
                profiles: curves_in_each_profile.len(),
            },
        ));
    }

    // local region, brep and tolerance
    let region = primitive
        .region()
        .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::NoRegion))?;
    let tol = a.brep(brep)?.tolerance();

    // tell brep it's going to be modified, and that we'll be doing a Boolean
    a.set_editing(brep, true)?;
    let doing_boolean = a.kernel(brep)?.context.doing_boolean();
    a.kernel_mut(brep)?.context.set_doing_boolean(true);
    let result = (|| -> Result<()> {
        // make scratch brep
        let scratch = a.new_brep(brep)?;
        let result = skin_with_scratch(
            primitive,
            a,
            (brep, region),
            scratch,
            tol,
            curves_in_each_profile,
            curves,
            approx_tol,
            degree,
            cap_ends,
            [start_faces, side_faces, end_faces],
            transferred,
            ends,
            starts,
            trace,
        );
        a.delete_brep(scratch);
        result
    })();
    a.kernel_mut(brep)?.context.set_doing_boolean(doing_boolean);
    result
}

/// The skin's construction once its scratch B-rep exists.
fn skin_with_scratch(
    primitive: &mut PrimitiveCreation,
    a: &mut impl PrimitiveCreationAccess,
    (brep, region): (BrepId, crate::topology::RegionId),
    scratch: BrepId,
    tol: f64,
    curves_in_each_profile: &[usize],
    curves: &mut [Option<Curve>],
    approx_tol: f64,
    degree: usize,
    mut cap_ends: bool,
    [start_faces, side_faces, end_faces]: [&mut Vec<FaceId>; 3],
    transferred: &mut [bool],
    ends: [SkinEnd; 2],
    starts: SkinStarts,
    trace: Option<&mut SkinTrace>,
) -> Result<()> {
    // Loop provenance is needed for wall construction even without a sources request.
    let mut local_trace = SkinTrace::default();
    let mut trace = Some(trace.unwrap_or(&mut local_trace));
    a.set_editing(scratch, true)?;

    let mut count = 0usize;
    let mut faces: Vec<FaceRef> = Vec::new();
    let mut profile_faces: Vec<FaceId> = Vec::new();
    let mut nurbs = Vec::new();

    // The composite join retains each segment's parameter width. Give every input
    // spline the same width as the analytic segments before joining, so a knot
    // span chosen by the caller cannot move the corresponding section corners.
    for curve in curves.iter_mut().flatten() {
        if let CurveKind::BSpline(spline) = curve.kind_mut() {
            spline.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))?;
        }
    }

    let face_tol = a.brep(scratch)?.tolerance();
    let k = a.kernel(brep)?;
    let wire_profiles = has_nonplanar_wire(k, curves_in_each_profile, curves, tol)?
        || has_section_off_its_face_plane(k, curves_in_each_profile, curves, face_tol, cap_ends)?;

    // profiles are boundaries of planar faces - they must be closed
    let mut open_profiles = false;

    // for every input profile: build a planar face bounded by it (closed planar
    // profiles), or a single composite curve to be lofted
    for (ii, &profile_count) in curves_in_each_profile.iter().enumerate() {
        let profile_start = count;
        count = count
            .checked_add(profile_count)
            .ok_or_else(|| SolidError::invalid_input(OP, "more profile curves than curves"))?;
        let range = profile_start..count;
        // the profile's slots (past the curves: the caller's counts)
        let slots = curves
            .get_mut(range.clone())
            .ok_or_else(|| SolidError::invalid_input(OP, "more profile curves than curves"))?;

        if !wire_profiles && (ii == 0 || !open_profiles) {
            // see if this profile is a set of co-planar loops
            let mut profile: Vec<Option<Curve>> = slots.iter_mut().map(Option::take).collect();
            let held: Vec<bool> = profile.iter().map(Option::is_some).collect();
            let infinite = a.infinite_region(scratch)?;
            let status = a
                .planar_faces_with_edges((scratch, infinite), &mut profile, tol, &mut profile_faces)
                .map(|edges| {
                    // (the trace: each edge with its curve's index among all the curves)
                    if let Some(t) = trace.as_deref_mut() {
                        t.edge_curves
                            .extend(edges.into_iter().map(|(e, i)| (e, profile_start + i)));
                    }
                });

            // A lower-level error can occur after one or more curves have already
            // transferred to lower-level topology: record those transfers.
            let mut partial_transfer = false;
            for (offset, (slot, &before)) in profile.iter().zip(&held).enumerate() {
                if before && slot.is_none() {
                    if let Some(flag) = transferred.get_mut(profile_start + offset) {
                        *flag = true;
                    }
                    partial_transfer = true;
                }
            }
            // Unconsumed curves stay with the caller.
            for (target, slot) in slots.iter_mut().zip(profile) {
                if slot.is_some() {
                    *target = slot;
                }
            }

            match status {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    // A partially transferred closed profile is not reinterpreted as open.
                    if partial_transfer {
                        return Err(e);
                    }
                    if ii == 0 {
                        // treat input data like a composite curve
                        open_profiles = true;
                    } else {
                        // input profiles don't all match: the face's error is the cause
                        return Err(Failure::new(
                            OP,
                            PrimitiveFailure::ProfilesDoNotMatch { profile: ii },
                        )
                        .caused_by(e)
                        .into_error());
                    }
                }
                Ok(()) => {
                    // planar face construction consumes every curve on success
                    for flag in transferred.get_mut(range.clone()).unwrap_or_default() {
                        *flag = true;
                    }
                }
            }

            // error - more than one face per profile
            if profile_faces.len() > 1 {
                return Err(SolidError::primitive(
                    OP,
                    PrimitiveFailure::ProfileMakesSeveralFaces {
                        faces: profile_faces.len(),
                    },
                ));
            }
            faces.extend(profile_faces.iter().map(|&face| (scratch, face)));
        }

        // when input data has been found to be a sequence of loft curves
        if open_profiles || wire_profiles {
            // build a composite curve from these profile curves
            let brep_tol = a.brep(brep)?.tolerance();
            let mut profile = Vec::new();
            for slot in slots.iter_mut() {
                profile
                    .push(slot.take().ok_or_else(|| {
                        SolidError::primitive(OP, PrimitiveFailure::NoCurveGiven)
                    })?);
            }
            for flag in transferred.get_mut(range.clone()).unwrap_or_default() {
                *flag = true;
            }
            let built = CompositeCurve::build_composites_from_curves(
                a.kernel(brep)?,
                profile,
                brep_tol,
                0.0,
            )?;
            let composites = built.composites.len();
            let Ok([mut composite]) = <[CompositeCurve; 1]>::try_from(built.composites) else {
                return Err(SolidError::primitive(
                    OP,
                    PrimitiveFailure::ProfileNotOneComposite { composites },
                ));
            };
            // build a B-spline curve for the composite curve
            let from = built.sources.into_iter().next().unwrap_or_default();
            if wire_profiles && !composite.is_closed() {
                return Err(SolidError::primitive(
                    OP,
                    PrimitiveFailure::ProfilesDoNotMatch { profile: ii },
                ));
            }
            if let Some(t) = trace.as_deref_mut() {
                // (the trace: the composite's breaks, and each segment's curve among all the
                // curves, or none for a gap line; the curve is the one made untraced)
                let (joined, breaks) = composite.make_composite_nurb_with_breaks()?;
                let segments = from
                    .into_iter()
                    .map(|i| i.map_or(Segment::GapLine, |i| Segment::Curve(profile_start + i)))
                    .collect();
                t.open_loops
                    .push(LoopSpans::new(&composite, breaks, segments)?);
                nurbs.push(joined);
            } else {
                nurbs.push(composite.make_composite_nurb()?);
            }
        }
    }

    // when data was found to be a sequence of loft curves
    if open_profiles {
        // don't make cap faces
        cap_ends = false;
        // clear out the stale input pointers
        for slot in curves.iter_mut() {
            *slot = None;
        }
    }

    // loft the loops on a sequence of faces or a sequence of loft curves
    primitive.create_skin_from_faces_traced(
        a,
        brep,
        &faces,
        &nurbs,
        approx_tol,
        degree,
        ends,
        starts,
        // (the caps are built on the end curves of every wall, one on a line included)
        !cap_ends,
        side_faces,
        trace.as_deref_mut(),
    )?;

    // A planar loft (all profiles coplanar) has no depth to cap. A nonplanar
    // wire already proves that the profiles do not share one plane.
    if cap_ends && !wire_profiles {
        let k = a.kernel(brep)?;
        let &(first_brep, first) = faces.first().ok_or_else(|| broken_link(NO_FIRST_FACE))?;
        let (mut coplanar, point0, normal0) =
            match crate::topology::face::p2::surface(a.brep(first_brep)?, first)? {
                Some(surface) => {
                    let planar = surface.is_planar(k, tol)?;
                    (planar.is_planar, planar.point, planar.normal)
                }
                None => (false, Vec3::UNDEF, Vec3::UNDEF),
            };
        let coplanar_tol = max2(tol, approx_tol);
        for &(face_brep, face) in faces.iter().skip(1) {
            if !coplanar {
                break;
            }
            coplanar = match crate::topology::face::p2::surface(a.brep(face_brep)?, face)? {
                Some(surface) => {
                    let planar = surface.is_planar(k, tol)?;
                    planar.is_planar
                        && normal0.is_parallel_to(planar.normal, EFF_ZERO_DEG)
                        && normal0.dot(planar.point - point0).abs() <= coplanar_tol
                }
                None => false,
            };
        }
        if coplanar {
            return Err(SolidError::invalid_input(
                OP,
                "cannot cap a planar loft (coplanar profiles)",
            ));
        }
    }

    // When asked - create start and stop cap faces.
    if cap_ends {
        // Only side faces touching the full skin's U endpoints bound the caps.
        let k = a.kernel(brep)?;
        if side_faces.is_empty() {
            return Err(defect(NO_SIDE_FACES));
        }
        let mut skin_u_min = BIG_DOUBLE;
        let mut skin_u_max = -BIG_DOUBLE;
        let mut sides = Vec::new();
        for &face in side_faces.iter() {
            let surface = crate::topology::face::p2::surface(a.brep(brep)?, face)?
                .ok_or_else(|| broken_link(SIDE_FACE_NO_SURFACE))?;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            skin_u_min = min2(skin_u_min, domain.min().x);
            skin_u_max = max2(skin_u_max, domain.max().x);
            sides.push((surface, domain));
        }

        let mut start_curves = Vec::new();
        let mut end_curves = Vec::new();
        for (surface, domain) in sides {
            if (domain.min().x - skin_u_min).abs() <= EFF_ZERO_SQRT {
                let curve = surface
                    .create_iso_parametric_curve(
                        k,
                        SurfParamType::U,
                        domain.min().x,
                        approx_tol / 10.0,
                        None,
                        false,
                    )?
                    .curve;
                start_curves.push(Some(curve));
            }
            if (domain.max().x - skin_u_max).abs() <= EFF_ZERO_SQRT {
                let curve = surface
                    .create_iso_parametric_curve(
                        k,
                        SurfParamType::U,
                        domain.max().x,
                        approx_tol / 10.0,
                        None,
                        false,
                    )?
                    .curve;
                end_curves.push(Some(curve));
            }
        }
        if start_curves.is_empty() || end_curves.is_empty() {
            return Err(defect(NO_END_CURVES));
        }

        // from list of all top and bottom curves - create needed planar cap faces
        a.planar_faces((brep, region), &mut start_curves, approx_tol, start_faces)?;
        a.planar_faces((brep, region), &mut end_curves, approx_tol, end_faces)?;
    }

    // Not upstream (tangency-labs/solidcore#3676): a wall between two sections' segments on one
    // line encloses nothing, so the faces' edges on that line meet without it
    if cap_ends {
        drop_walls_on_a_line(a, brep, side_faces, trace)?;
    }

    // stitch all the faces into a solid (not upstream: the walls and caps share their
    // curves, so two edges on one curve keep either without measuring)
    a.stitch_faces_on_shared_curves(brep, approx_tol)
}

/// The share of the B-rep's tolerance a wall's control net may stand off one line for the wall
/// to be that line (as a flat wall's net may stand off its plane, `skin_flat_walls`).
const ON_A_LINE_SHARE: f64 = 0.01;

/// A bound on the rounding of a control point's distance from a line, as computed in
/// [`net_on_a_line`], relative to the size of the two points it is made from: the division by
/// the weight (one unit in the last place of each coordinate), the difference of two points
/// (one more), the unit vector along the line (a length and a division, about three), the cross
/// product with it (two) and its length (two) stay under ten units in the last place of
/// `|p| + |first|`; sixteen leaves room. It grows with the distance from the origin, so far out
/// a wall on a line is no longer proved on it and stays (the skin as before).
const ROUNDING: f64 = 16.0 * f64::EPSILON;

/// Not upstream (tangency-labs/solidcore#3676): deletes each of a capped skin's walls that lies on
/// one line, from `side_faces` and the trace too, before the stitch.
///
/// Two sections whose segments lie on one line (a loft from a face to a section that shares one
/// of its edges) are joined there by a wall with no width: on the line its normal is nowhere
/// defined, so the solid fails its check and every boolean on it. The wall's ends lie on the
/// line, and so do the edges of the faces it met there (the caps', or a neighbouring wall's
/// rulings), so without the wall those edges lie on each other, and the stitch glues them,
/// splitting each edge where another one ends on it. A B-spline with positive weights lies in the
/// hull of its control net, and the hull lies within `d` of a line when every control point
/// does, so a net within a hundredth of the tolerance of one line proves the wall within that of
/// it: thinner than the tolerance, a sliver the stitch's own sliver test misses (its quick check
/// steps into the wall's UV rectangle). A skin whose walls all lie on lines is left as it was.
fn drop_walls_on_a_line(
    a: &mut impl PrimitiveCreationAccess,
    brep: BrepId,
    side_faces: &mut Vec<FaceId>,
    trace: Option<&mut SkinTrace>,
) -> Result<()> {
    let share = a.brep(brep)?.tolerance() * ON_A_LINE_SHARE;
    let d = if share.is_finite() && share > 0.0 {
        share
    } else {
        EFF_ZERO
    };
    let mut on_a_line = Vec::new();
    for &face in side_faces.iter() {
        if crate::topology::face::p2::surface(a.brep(brep)?, face)?
            .is_some_and(|s| net_on_a_line(s, d))
        {
            on_a_line.push(face);
        }
    }
    if on_a_line.is_empty() || on_a_line.len() == side_faces.len() {
        return Ok(());
    }
    for &face in &on_a_line {
        a.delete_face_and_free_topology((brep, face))?;
    }
    side_faces.retain(|face| !on_a_line.contains(face));
    if let Some(SkinSources::Traced(walls)) = trace.and_then(|t| t.sources.as_mut()) {
        walls.retain(|(face, _)| !on_a_line.contains(face));
    }
    Ok(())
}

/// Whether every control point of a B-spline surface with positive weights lies within `d` of the
/// line through its first point and the point farthest from it (of a net within `d` of one point,
/// that point), each distance with its rounding ([`ROUNDING`]) added. Any other surface: no.
pub(crate) fn net_on_a_line(surface: &Surface, d: f64) -> bool {
    let SurfaceKind::BSpline(spline) = surface.kind() else {
        return false;
    };
    let Ok((_, _, net)) = spline.control_points() else {
        return false;
    };
    let mut points = Vec::new();
    for p in net {
        let w = if p.w == NOW { 1.0 } else { p.w };
        if p.z == NOZ || w.is_nan() || w <= 0.0 {
            return false;
        }
        let point = Vec3::new(p.x / w, p.y / w, p.z / w);
        if ![point.x, point.y, point.z].iter().all(|c| c.is_finite()) {
            return false;
        }
        points.push(point);
    }
    points_on_a_line(&points, d)
}

/// Whether every one of `points` lies within `d` of the line through the first and the one
/// farthest from it (of points within `d` of the first, that point), each distance with its
/// rounding ([`ROUNDING`]) added: a curve or surface lies on a line exactly when its control
/// points do (in the hull of its control points, with positive weights). No points, or a point
/// that is not finite: no.
#[must_use]
pub fn points_on_a_line(points: &[Vec3], d: f64) -> bool {
    let Some(&first) = points.first() else {
        return false;
    };
    // A coordinate that is not finite is no point on a line: the farthest point and the
    // distances below would pass over it (a NaN compares false).
    if !points
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
    {
        return false;
    }
    let far = points.iter().copied().fold(first, |far, p| {
        if (p - first).length() > (far - first).length() {
            p
        } else {
            far
        }
    });
    // (each distance's rounding: a few units in the last place of the coordinates it is made
    // from, bounded with room to spare by ROUNDING times their size)
    let slack = |p: Vec3| ROUNDING * (p.length() + first.length());
    let length = (far - first).length();
    if length + slack(far) <= d {
        return true;
    }
    let along = (far - first) / length;
    points
        .iter()
        .all(|&p| (p - first).cross(along).length() + slack(p) <= d)
}
