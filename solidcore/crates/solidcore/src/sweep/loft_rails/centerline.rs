//! A loft that follows a centerline: stations between its sections, each the plain loft there
//! carried along the centerline by its rotation-minimizing frame, skinned.
//!
//! Upstream: none (not in SMLib). A sweep as a skin through placed sections is Piegl and
//! Tiller, *The NURBS Book*, 2nd ed., section 10.4; the frame is the path's rotation-minimizing
//! frame of [`crate::sweep::stations`] (Wang, Juettler, Zheng and Liu, *Computation of rotation
//! minimizing frames*, ACM TOG 27, 2008, 2), in closed form on lines and arcs.
//!
//! **The construction.** The centerline is a path of lines and arcs meeting tangent
//! ([`Path`]). Each section's plane meets it ([`Path::plane_crossings`]) at a fraction `u_i`
//! of its arc length: where the plane meets it more than once (the two ends of a U bend lie in
//! one plane), at the crossing nearest the section's middle, the centroid of its curves by
//! length. The fractions run on one way from the first section to the last. At a fraction `u` the path has its point `C(u)` and the rotation `R(u)` its
//! rotation-minimizing frame has turned through since the path's start (exact: [`stations`]
//! with the default laws). A section is read in its own frame: each control point `X` of its
//! curves becomes `L = R(u_i)^T (X - C(u_i))`. In those frames the sections are lofted plainly
//! (a line between two sections' control points; across more, the kernel's interpolation of
//! degree `min(3, sections - 1)` at the parameters `(u_i - u_0) / (u_n - u_0)`), and the
//! station at `u` is that plain loft's curves at `(u - u_0) / (u_n - u_0)` put back by
//! `C(u) + R(u) L`. So:
//! - at a section the station is the section itself: the sections and the caps stay as given;
//! - where the sections are square to the centerline, every station is square to it too (the
//!   frame carries the plane square to the tangent onto the plane square to the tangent); a
//!   section that leans keeps its lean in its own frame, and the lean goes over into the next
//!   section's along the span;
//! - along a straight centerline `R` is the identity and `C` is linear, so the stations are
//!   the plain loft's.
//!
//! A rigid move of a rational curve moves its control points and keeps its weights, so every
//! station is an exact curve.
//!
//! **Where the stations go.** Each span between two sections gets as many stations as the
//! sweep's convention puts on that stretch of the path ([`fractions`]: one per degree of the
//! tangent's turn, at least 16 on the whole path), at least one, evenly between the sections.
//! The skin is the cubic interpolation through sections and stations
//! ([`crate::sweep::api_surfaces::create_skin_primitive`]); as for a sweep, its distance from
//! the stations' law between them is not certified.
//!
//! **Straightened sections ([`straightened`]).** The sections as they would lie were the
//! centerline pulled straight: section `i` moved by `X -> P + T s_i + R(u_i)^T (X - C(u_i))`,
//! `P` and `T` the path's start and unit tangent there and `s_i` the arc length to its
//! crossing. Each move is rigid, and the straightened sections lie one after the other along
//! `T` as plain loft sections do, so what pairs plain loft sections (which way each is wound,
//! where each starts) pairs these in the frame the stations are built in.
//!
//! **Refused**, naming why: fewer than two sections; a centerline with a corner or a helix
//! piece; a section's plane the centerline does not meet, or meets at two crossings as near
//! the section's middle as each other (within the point rule `1e-9 (1 + |P|)` of
//! docs/procedural-sweep.md section 3.1); crossings that do not run on one way from the first
//! section to the last; sections whose curves do not pair (as the rails' loft).
//!
//! Deviations: no upstream counterpart. No recursion.

use super::{
    across_curves, blend, centroid, invalid, paired_sections, size_of, skin_through, unsupported,
    Plain, RailSection, MAX_SECTIONS,
};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::sweep::api_surfaces::SkinPrimitive;
use crate::sweep::stations::{
    apply, fractions, stations, transpose_rotation, Laws, Path, Station, Stop,
};

/// A loft along a centerline: its skin, the wires it was skinned through, and the fraction of
/// the centerline's arc length at which each section's plane meets it.
#[derive(Debug)]
pub struct CenterlineLoft {
    /// The skin.
    pub skin: SkinPrimitive,
    /// The wires skinned, sections and stations together.
    pub wires: usize,
    /// Per section, the fraction of the centerline's arc length at its plane.
    pub crossings: Vec<f64>,
}

/// A section's plane: a point of it and two unit axes in it, square to each other, and the
/// section's middle on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionPlane {
    /// A point of the plane.
    pub origin: Point3,
    /// The first axis.
    pub x: Vec3,
    /// The second axis.
    pub y: Vec3,
    /// The section's middle, a point of the plane: where the plane meets the centerline more
    /// than once, the section is at the crossing nearest it.
    pub middle: Point3,
}

/// The fraction of the centerline's arc length at which each of `planes` (in the sections'
/// order: a section's middle, a point of its plane, and the plane's normal) meets it. A plane
/// the centerline meets more than once is met at the crossing nearest the middle.
///
/// # Errors
///
/// `Unsupported` for a centerline with a corner or a helix piece; `InvalidInput` for a plane
/// the centerline does not meet, or meets at two crossings as near the middle as each other,
/// and for crossings that do not run on one way; those of [`Path::plane_crossings`].
pub fn centerline_crossings(
    k: &Kernel,
    centerline: &Path,
    planes: &[(Point3, Vec3)],
) -> Result<Vec<f64>> {
    if !centerline.corner_fractions()?.is_empty() {
        return Err(unsupported(
            "a centerline with a corner: its lines and arcs have to meet tangent",
        ));
    }
    let mut out = Vec::new();
    for (middle, normal) in planes {
        let met = centerline.plane_crossings(*middle, *normal)?;
        if let [u] = *met.as_slice() {
            out.push(u);
            continue;
        }
        if met.is_empty() {
            return Err(invalid(
                "the centerline does not reach a section's plane: it has to cross or touch the plane of every section",
            ));
        }
        // the crossing nearest the section's middle, and the next nearest
        let mut by_distance: Vec<(f64, f64)> = frames(k, centerline, &met)?
            .iter()
            .zip(&met)
            .map(|(frame, u)| (frame.at.distance(*middle), *u))
            .collect();
        by_distance.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (Some(&(nearest, u)), Some(&(next, _))) = (by_distance.first(), by_distance.get(1))
        else {
            return Err(invalid("a section's crossings"));
        };
        if next - nearest <= 1e-9 * (1.0 + middle.length()) {
            return Err(invalid(
                "the centerline crosses a section's plane at two places as near the section as each other: the section has to be nearer one of them",
            ));
        }
        out.push(u);
    }
    let rising = out.windows(2).all(|w| matches!(*w, [a, b] if a < b));
    let falling = out.windows(2).all(|w| matches!(*w, [a, b] if a > b));
    if !rising && !falling {
        return Err(invalid(
            "the centerline does not run on from one section to the next: it has to meet the sections' planes in their order",
        ));
    }
    Ok(out)
}

/// The centerline's frames at the fractions `at` ([`stations`] with the default laws: the
/// point and the rotation-minimizing transport from the path's start).
fn frames(k: &Kernel, centerline: &Path, at: &[f64]) -> Result<Vec<Station>> {
    let (_, tangent) = centerline.start()?;
    let stops: Vec<Stop> = at.iter().map(|u| Stop::At(*u)).collect();
    stations(k, centerline, tangent, &Laws::default(), &stops)
}

/// `planes` as they would lie were the centerline pulled straight (module docs), each with
/// its middle moved with it.
///
/// # Errors
///
/// As [`centerline_crossings`], and `InvalidInput` for a plane whose axes span no plane.
pub fn straightened(
    k: &Kernel,
    centerline: &Path,
    planes: &[SectionPlane],
) -> Result<Vec<SectionPlane>> {
    let mut given = Vec::new();
    for p in planes {
        let normal =
            p.x.cross(p.y)
                .unitize()
                .map_err(|_| invalid("a section plane's axes that span no plane"))?;
        given.push((p.middle, normal));
    }
    let crossings = centerline_crossings(k, centerline, &given)?;
    let (start, tangent) = centerline.start()?;
    let length = centerline.length()?;
    let mut out = Vec::new();
    for ((p, u), frame) in planes
        .iter()
        .zip(&crossings)
        .zip(frames(k, centerline, &crossings)?)
    {
        let back = transpose_rotation(&frame.m);
        let moved = |x: Point3| start + tangent * (u * length) + apply(&back, x - frame.at);
        out.push(SectionPlane {
            origin: moved(p.origin),
            x: apply(&back, p.x),
            y: apply(&back, p.y),
            middle: moved(p.middle),
        });
    }
    Ok(out)
}

/// The loft through `sections` (two or more, in order, each on its plane) that follows
/// `centerline`, skinned cubic, capped into a solid when `cap` (module docs). A section's
/// `origin` is any point of its plane; its middle is its curves'.
///
/// # Errors
///
/// `InvalidInput` and `Unsupported` for the refusals the module names; those of the frames
/// and the skin.
pub fn loft_centerline(
    k: &mut Kernel,
    sections: &[RailSection<'_>],
    centerline: &Path,
    cap: bool,
) -> Result<CenterlineLoft> {
    if !(2..=MAX_SECTIONS).contains(&sections.len()) {
        return Err(invalid(
            "a loft along a centerline runs through 2 to 100 sections",
        ));
    }
    let given: Vec<&[&crate::curve::curve::Curve]> =
        sections.iter().map(|s| s.curves.as_slice()).collect();
    let world = paired_sections(
        &given,
        "a loft along a centerline between sections whose curves do not pair (their kinds, degrees or knots differ)",
    )?;
    size_of(&world)?;
    let mut planes: Vec<(Point3, Vec3)> = Vec::new();
    for (s, curves) in sections.iter().zip(&world) {
        planes.push((centroid(curves)?, s.normal));
    }
    let crossings = centerline_crossings(k, centerline, &planes)?;
    let (Some(&first), Some(&last)) = (crossings.first(), crossings.last()) else {
        return Err(invalid("sections"));
    };
    // each section in its own frame of the centerline
    let at_sections = frames(k, centerline, &crossings)?;
    let mut local: Vec<Vec<(Plain, NurbCurve)>> = Vec::new();
    for (curves, frame) in world.iter().zip(&at_sections) {
        let back = transpose_rotation(&frame.m);
        let mut section = Vec::new();
        for (plain, _) in curves {
            let moved = plain.with(
                plain
                    .points
                    .iter()
                    .map(|x| Point3::ZERO + apply(&back, *x - frame.at))
                    .collect(),
            );
            let nurb = moved.nurb()?;
            section.push((moved, nurb));
        }
        local.push(section);
    }
    let along: Vec<f64> = crossings
        .iter()
        .map(|u| (u - first) / (last - first))
        .collect();
    let across = across_curves(&local, &along)?;
    // the stations' fractions, span by span: as many as the sweep's convention puts there
    let dense = fractions(centerline, &Laws::default())?;
    let mut spans: Vec<Vec<f64>> = Vec::new();
    for w in crossings.windows(2) {
        let [a, b] = *w else {
            continue;
        };
        let (lo, hi) = (a.min(b), a.max(b));
        let n = dense.iter().filter(|g| lo < **g && **g < hi).count().max(1);
        #[allow(clippy::cast_precision_loss)] // at most the sweep's most stations
        spans.push(
            (1..=n)
                .map(|j| a + (b - a) * (j as f64 / (n + 1) as f64))
                .collect(),
        );
    }
    let asked: Vec<f64> = spans.iter().flatten().copied().collect();
    let mut placed = frames(k, centerline, &asked)?.into_iter();
    // the wires in order: each section as given, then its span's stations
    let mut wires: Vec<Vec<Plain>> = Vec::new();
    for (i, section) in world.iter().enumerate() {
        wires.push(section.iter().map(|(c, _)| c.clone()).collect());
        let Some(span) = spans.get(i) else {
            continue;
        };
        for u in span {
            let frame = placed.next().ok_or_else(|| invalid("a station's frame"))?;
            let station = blend(&local, &across, (u - first) / (last - first))?;
            wires.push(
                station
                    .iter()
                    .map(|(c, _)| {
                        c.with(
                            c.points
                                .iter()
                                .map(|l| frame.at + apply(&frame.m, *l - Point3::ZERO))
                                .collect(),
                        )
                    })
                    .collect(),
            );
        }
    }
    let refs: Vec<&[Plain]> = wires.iter().map(Vec::as_slice).collect();
    let skin = skin_through(k, &refs, 3, cap)?;
    Ok(CenterlineLoft {
        skin,
        wires: wires.len(),
        crossings,
    })
}
