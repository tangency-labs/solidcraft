//! The cavity of an inward shell whose wall is exactly half the width between two opposite
//! planar faces.
//!
//! Upstream: none (solidcraft#36836). Where a wall is half the width of a narrow part of a
//! body, the insets of the two faces across it lie on one plane. The cavity does not reach
//! between them, but the offset has nothing to tell it so: a little thinner and a sheet of
//! cavity lies there, a little thicker and the insets have crossed and are trimmed away.
//! [`super::p2`]'s plain offset refuses the case, or fails to close.
//!
//! The cavity is made here from a copy of the body in which one face of each such pair is
//! moved into the material by a hair ([`HAIR`] tolerances), so that the pair's insets have
//! crossed. The shell subtracts it from the body itself, so no outer face moves.
//!
//! **What makes the result exact.** Moving a face into the material can only take away from
//! the cavity, and what it takes is bounded by that face's own inset. A cavity with no face
//! there ([`touches`]) is bounded by the insets of the unmoved faces alone, each at the wall
//! asked for. A cavity that does have one is not used. What can be left out is a pocket
//! thinner than the hair that is no part of the rest, as the sheet between the two insets is.
//!
//! **What makes it whole.** The merge can fail to close a pocket of the cavity, whose faces are
//! then dropped and the pocket left solid. A cavity made here is refused where a face left out
//! could be one of its walls ([`super::cavity::leaves_out_a_wall`]).
//!
//! Only a shell every other way refused comes here ([`crate::offset::thin_features`]).

use std::collections::BTreeSet;

use super::cavity::{points_along_rounds, solid_where_hollow};
use super::consumed::{faces_on_planes, match_plane, plane, Plane};
use super::p2::{faces_meeting_across, local_operation_simple, ShellOptions};
use super::step_gaps::LoopGaps;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::offset::offset_geometry_creation::OffsetGeometryCreation;
use crate::query::api_queries::face_internal_point;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::{Brep, FaceId};

/// How far a face moves, in the body's tolerances: clear of the zone in which two planes read
/// as one, and small beside any wall ([`WALL_SHARE`]).
const HAIR: f64 = 1000.0;

/// The largest share of the wall a face may move by.
const WALL_SHARE: f64 = 0.01;

/// How closely the areas of a pair's two faces are compared.
const AREA_ACCURACY: f64 = 1.0e-3;

/// `r`'s value; `None` where the step failed. A cancellation or an unported step is passed on.
fn tried<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The cavity of the inward shell of `source` (its attributes on it) by `options`, the faces
/// `open` left open, for a wall of exactly half the width between opposite planar faces (see
/// the module). It carries `source`'s attributes under identities of its own, for
/// [`super::isolated::adopt`]. `None` where no two faces are so far apart, or no cavity made
/// this way is proved.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; those of the pair search.
pub(super) fn cavity(
    kernel: &mut Kernel,
    source: &mut Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    let hair = HAIR * source.tolerance();
    let small = hair > 0.0 && hair <= WALL_SHARE * wall;
    if !small {
        return Ok(None);
    }
    let pairs = faces_meeting_across(kernel, source, open, wall)?;
    if pairs.is_empty() {
        return Ok(None);
    }
    // the openings are found again on their planes in the moved copy
    let mut openings = Vec::new();
    for &f in open {
        match plane(source, f)? {
            Some(p) if match_plane(source, p)? == Some(f) => openings.push(p),
            _ => return Ok(None),
        }
    }
    // the smaller face of a pair is the one whose inset is trimmed away whole where the
    // narrow part ends in a larger face (a foot, a flange); the larger ones are tried after
    let mut smaller = BTreeSet::new();
    let mut larger = BTreeSet::new();
    for (a, b) in pairs {
        let mut area =
            |f| crate::mass::integrator::properties::face_area(kernel, source, f, AREA_ACCURACY);
        let (small, large) = if area(b)? < area(a)? { (b, a) } else { (a, b) };
        smaller.insert(small);
        larger.insert(large);
    }
    for moved in [smaller, larger] {
        kernel.check_cancelled("offset::offset_executive::half_walls")?;
        let made = tried(cavity_moving(
            kernel,
            source,
            options,
            (open, &openings),
            &moved,
            hair,
        ))?;
        if let Some(cavity) = made.flatten() {
            return Ok(Some(cavity));
        }
    }
    Ok(None)
}

/// [`cavity`] with the planar faces `moved` moved `hair` into the material; `None` where a face
/// of it lies on the inset of one of them, or the hollow beside a round is missing. The faces
/// `opened` of `source` are left open, on the planes `openings`.
fn cavity_moving(
    kernel: &mut Kernel,
    source: &Brep,
    options: ShellOptions,
    (opened, openings): (&[FaceId], &[Plane]),
    moved: &BTreeSet<FaceId>,
    hair: f64,
) -> Result<Option<Brep>> {
    let mut copy = source.clone_standing_for_self_keeping_definitions()?;
    let make = OffsetGeometryCreation::new(hair, source.tolerance());
    let mut faces = Vec::new();
    let mut surfaces = Vec::new();
    let mut insets = Vec::new();
    for &f in moved {
        let Some(p) = plane(source, f)? else {
            return Ok(None);
        };
        insets.push(Plane {
            origin: p.origin - p.normal * (hair - options.offset.distance),
            normal: p.normal,
        });
        faces.push(f);
        surfaces.push(crate::offset::offset_faces::ordinary_face_offset(
            kernel, source, &make, f, -hair,
        )?);
    }
    local_operation_simple(kernel, &mut copy, &faces, surfaces)?;
    copy.refresh_cached_topology();
    let Some(open) = faces_on_planes(&copy, openings)? else {
        return Ok(None);
    };
    // (the caller measures every wall of the shell)
    kernel.open_ahead.keep(true);
    let made = super::isolated::whole_private_cavity(
        kernel,
        &mut copy,
        options,
        &open,
        false,
        LoopGaps::default(),
        true,
    );
    kernel.open_ahead.keep(false);
    let mut made = made?;
    let solid =
        bp1::num_faces(&made) > 0 && crate::query::api_queries::brep_is_manifold_solid(&made)?;
    if !solid || touches(kernel, &mut made, &insets, hair)? {
        return Ok(None);
    }
    // a thin wedge beside a round can be lost with every face of it, and nothing is left over
    // then for the merge to tell by
    let wall = -options.offset.distance;
    let rounds = points_along_rounds(kernel, source, opened, wall, &made)?;
    let fit = source.tolerance();
    if !rounds.is_empty()
        && solid_where_hollow(kernel, source, opened, wall, fit, &made, Some(rounds))?.is_some()
    {
        return Ok(None);
    }
    Ok(Some(made))
}

/// Whether a face of `cavity` lies on one of the planes `insets`: closer to it than to the
/// inset it had before its face moved by `hair`.
fn touches(kernel: &Kernel, cavity: &mut Brep, insets: &[Plane], hair: f64) -> Result<bool> {
    for f in bp1::faces(cavity, None)? {
        let planar = matches!(
            cavity.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        );
        let normal = plane(cavity, f)?.map(|p| p.normal);
        let at = face_internal_point(kernel, cavity, f)?;
        for p in insets {
            let near = (at - p.origin).dot(p.normal).abs() < hair / 2.0;
            // (a face crossing the inset plane at that point is not on it)
            let across = planar && normal.is_some_and(|n| n.dot(p.normal).abs() < 0.5);
            if near && !across {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
