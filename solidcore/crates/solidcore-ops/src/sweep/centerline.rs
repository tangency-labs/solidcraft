//! A loft that follows a centerline: the kernel's
//! [`solidcore::sweep::loft_rails::centerline`] behind ops. Ops converts and checks shapes and
//! maps the kernel's refusals; it computes no geometry.

use solidcore::sweep::loft_rails::centerline::{
    loft_centerline as kernel_loft_centerline, rail_through_middles as kernel_rail_through_middles,
    straightened, OutlinedPlane, SectionPlane as KernelPlane,
};
use solidcore::sweep::loft_rails::{RailSection as KernelSection, MAX_SECTIONS};
use solidcore::sweep::stations::Path;
use solidcore_convert as convert;
use solidcore_record::{Loop2, Plane, Vec3 as RecordVec3};

use super::controlled::{kernel_piece, p3, v3, Piece};
use super::railed::RailSection;
use super::{making, parse, Curve};
use crate::body::{finish_swept, Body, Expect};
use crate::error::status;
use crate::session::run;
use crate::{Error, Result};

fn finite(v: &[f64; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// The centerline's pieces as the kernel's path, refused unless there is one and every number
/// is finite.
fn path_of(centerline: &[Piece]) -> Result<Path> {
    let ok = |p: &Piece| match p {
        Piece::Spline { points, knots, .. } => {
            points.iter().all(|p| p.iter().all(|x| x.is_finite()))
                && knots.iter().all(|x| x.is_finite())
        }
        Piece::Line { a, b } => finite(a) && finite(b),
        Piece::Arc {
            centre,
            axis,
            start,
            angle,
        } => finite(centre) && finite(axis) && finite(start) && angle.is_finite(),
        Piece::Helix {
            centre,
            axis,
            start,
            angle,
            rise,
        } => {
            finite(centre) && finite(axis) && finite(start) && angle.is_finite() && rise.is_finite()
        }
    };
    if centerline.is_empty() || !centerline.iter().all(ok) {
        return Err(Error::Argument);
    }
    Ok(Path {
        pieces: centerline
            .iter()
            .map(kernel_piece)
            .collect::<solidcore::Result<_>>()
            .map_err(status)?,
    })
}

/// The loft through `sections` that follows `centerline` (lines and arcs meeting tangent),
/// each station between two sections carried by the centerline's rotation-minimizing frame
/// and skinned cubic ([`solidcore::sweep::loft_rails::centerline`]); a solid when `cap`.
/// `homogeneous_spacing` as [`super::LoftOptions::homogeneous_spacing`].
///
/// # Errors
/// [`Error::Argument`] for a curve list refused, a count out of range or a number not finite;
/// the kernel's refusals in its words ([`Error::Refused`] for input it refuses,
/// [`Error::Unsupported`] for a centerline with a corner or a helix piece and for sections
/// whose curves do not pair), else by their status; [`Error::Empty`], [`Error::NotSolid`].
pub fn loft_centerline(
    sections: &[RailSection],
    centerline: &[Piece],
    cap: bool,
    homogeneous_spacing: bool,
) -> Result<Body> {
    if !(2..=MAX_SECTIONS).contains(&sections.len()) {
        return Err(Error::Argument);
    }
    let path = path_of(centerline)?;
    let all: Vec<Curve> = sections
        .iter()
        .flat_map(|s| s.curves.iter().cloned())
        .collect();
    making("loft_centerline", |k| {
        let made = match parse(k, &all) {
            Ok(m) => m,
            Err(e) => return Ok(Err(e)),
        };
        let mut at = 0usize;
        let mut kernel_sections = Vec::new();
        for s in sections {
            let n = s.curves.len();
            let Some(curves) = made.curves.get(at..at + n) else {
                return Ok(Err(Error::Argument));
            };
            at += n;
            kernel_sections.push(KernelSection {
                origin: v3(s.origin),
                normal: v3(s.normal),
                curves: curves.iter().collect(),
            });
        }
        match kernel_loft_centerline(k, &kernel_sections, &path, cap, homogeneous_spacing) {
            Ok(lofted) => finish_swept(
                k,
                lofted.skin.brep,
                if cap { Expect::SOLID } else { Expect::FACES },
                &made.curves,
            ),
            Err(e) => Ok(Err(status(e))),
        }
    })
}

/// `planes` (the sections', in order) as they would lie were `centerline` pulled straight:
/// each moved rigidly, so that sections along a bent centerline pair as a plain loft's do
/// ([`solidcore::sweep::loft_rails::centerline::straightened`]). `middles` are the sections'
/// middles, one per plane and on it: a plane the centerline meets more than once is met at
/// the crossing nearest its section's middle.
///
/// # Errors
/// [`Error::Argument`] for no centerline, a number not finite or a middle missing; the
/// kernel's refusals as [`loft_centerline`]'s.
pub fn straightened_planes(
    centerline: &[Piece],
    planes: &[Plane],
    middles: &[[f64; 3]],
) -> Result<Vec<Plane>> {
    let path = path_of(centerline)?;
    if planes.len() != middles.len() {
        return Err(Error::Argument);
    }
    let given: Vec<KernelPlane> = planes
        .iter()
        .zip(middles)
        .map(|(p, middle)| KernelPlane {
            origin: v3(p.origin.into()),
            x: v3(p.x.into()),
            y: v3(p.y.into()),
            middle: v3(*middle),
        })
        .collect();
    let all_finite = |p: &KernelPlane| {
        finite(&p3(p.origin)) && finite(&p3(p.x)) && finite(&p3(p.y)) && finite(&p3(p.middle))
    };
    if !given.iter().all(all_finite) {
        return Err(Error::Argument);
    }
    let record = |v: solidcore::Vec3| RecordVec3::new(v.x, v.y, v.z);
    run(
        "straightened_planes",
        |k| -> solidcore::Result<Result<Vec<Plane>>> {
            Ok(match straightened(k, &path, &given) {
                Ok(moved) => Ok(moved
                    .iter()
                    .map(|p| Plane {
                        origin: record(p.origin),
                        x: record(p.x),
                        y: record(p.y),
                    })
                    .collect()),
                Err(e) => Err(status(e)),
            })
        },
    )?
}

/// Whether the polyline `rail` runs through the middle of every one of `sections` (each a plane
/// and its outline on it, in the loft's order) rather than along their outlines
/// ([`solidcore::sweep::loft_rails::centerline::rail_through_middles`]): it crosses each plane in
/// turn inside the outline and away from it. Such a rail cannot guide a loft, as it
/// touches no section; it is the loft's centerline.
#[must_use]
pub fn rail_through_middles(sections: &[(Plane, Loop2)], rail: &[[f64; 3]]) -> bool {
    let outlines: Vec<_> = sections.iter().map(|(_, l)| convert::loop2(l)).collect();
    let planes: Vec<OutlinedPlane> = sections
        .iter()
        .zip(&outlines)
        .map(|((p, _), outline)| OutlinedPlane {
            origin: convert::vec3(p.origin),
            x: convert::vec3(p.x),
            y: convert::vec3(p.y),
            outline,
        })
        .collect();
    let rail: Vec<_> = rail.iter().map(|q| v3(*q)).collect();
    kernel_rail_through_middles(&planes, &rail)
}
