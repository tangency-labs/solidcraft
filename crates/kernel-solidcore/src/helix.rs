//! Helical sweeps (coils, springs) and lofts to a point (pyramids, cones).

use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::{KernelError, Result};

/// The most turns a helical sweep takes: the kernel's, as many as its spans hold. kernel-api's,
/// so every build names it.
pub use solidcraft_kernel_api::op_values::MAX_HELIX_TURNS;
// kernel-api repeats solidcore's number; the two must agree.
const _: () = assert!(MAX_HELIX_TURNS.to_bits() == solidcore_ops::sweep::SCREW_MAX_TURNS.to_bits());
/// The fewest turns a helical sweep takes: the screw sweep's lower bound.
pub const MIN_HELIX_TURNS: f64 = 1e-3;
/// The size a helical sweep's pitch must exceed: the screw sweep's lower bound.
pub const MIN_HELIX_PITCH: f64 = 1e-6;

/// Whether a screw motion sweeps `region` on `plane` without folding over itself: about `axis`
/// through `axis_origin`, rising `pitch` per turn. Per radian of turn a point `r` from the axis
/// origin moves `k × r + (pitch / 2π) k`, so its speed across the plane, along the plane's unit
/// normal `n`, is `n · (k × r) + (pitch / 2π) (n · k)`: affine over the plane. While it keeps one
/// sign over the whole profile, every point of the profile leaves the plane on the same side and
/// the sweep is a solid (a plane across the axis: a twisted extrusion, each slice square to the axis
/// the profile turned, volume area × height; a plane parallel to the axis off it: volume
/// 2π · turns · area · the centroid's distance from the line in the plane nearest the axis).
/// Where it changes sign or reaches zero inside the profile, the profile sweeps back over
/// itself. A section in one half-plane through the axis is not tested here: there the speed is
/// the distance from the axis. Solidcore's test of that half-plane refuses a section that crosses
/// the axis on a plane through it, whose two sides' coils meet along the axis alone (#23808).
///
/// # Errors
/// [`KernelError::Invalid`] for a profile that would sweep over itself, or a plane or axis that
/// is not finite; solidcore's refusal for a profile across the axis on a plane through it. The
/// speeds are solidcore's `screw_speed_range`.
pub fn require_unfolded_screw_section(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64) -> Result<()> {
    let arr = |v: Vec3| [v.x, v.y, v.z];
    if region_holds_axis(plane, region, axis_origin, axis)? {
        return Ok(());
    }
    let points: Vec<[f64; 3]> =
        region.outer.segs.iter().flat_map(|s| (0..32).map(move |i| s.point_at(i as f64 / 32.0))).map(|q| arr(plane.to_world(q))).collect();
    let (lo, hi) = solidcore_ops::axial_section::screw_speed_range(arr(plane.x), arr(plane.y), arr(axis_origin), arr(axis), pitch, &points)
        .ok_or_else(|| KernelError::Invalid("the coil's profile plane or axis".into()))?;
    let scale = hi.abs().max(lo.abs()).max(f64::MIN_POSITIVE);
    if !(lo.is_finite() && hi.is_finite()) || !(lo > 1e-9 * scale || hi < -1e-9 * scale) {
        return Err(KernelError::Invalid(
            "the coil's profile would sweep over itself: as the coil turns, part of it moves off its plane on one side and part on the other (it reaches the line in its plane where the motion runs along the plane); keep the profile to one side of that line, or sketch it on a plane through the axis"
                .into(),
        ));
    }
    Ok(())
}

/// Whether the region's outer loop lies in one half-plane through the axis: solidcore's test on the
/// curves the sweep is handed, so the kernel's turn check and the sweep's union judge alike.
///
/// # Errors
/// [`KernelError::Invalid`] for a profile with no loop, or an axis or plane solidcore refuses.
fn region_holds_axis(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3) -> Result<bool> {
    let numbered = crate::numbered::number_regions(std::slice::from_ref(region)).pop().ok_or_else(|| KernelError::Invalid("profile".into()))?;
    let profile = numbered.outer.oriented(false);
    crate::smlib_sweeps::screw_holds_axis(plane, &crate::smlib_sweeps::pieces([&profile]), axis_origin, axis)
}

/// Sweep a planar region's outer loop along a helix about `axis` through `axis_origin`:
/// `turns` revolutions (right-handed about `axis`), rising `pitch` per turn. The profile keeps
/// its attitude relative to the axis, as a screw motion does: SMLib's screw sweep, one wall per
/// profile segment.
pub fn sweep_helix(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<Body> {
    sweep_helix_with(plane, region, axis_origin, axis, pitch, turns, false)
}

/// [`sweep_helix`], with `continuous_flanks` its spline walls one face each over all the turns;
/// without, a face each half turn. A wall parallel to the axis is an exact cylinder, a face each
/// half turn either way.
pub(crate) fn sweep_helix_with(
    plane: &Plane,
    region: &Region2,
    axis_origin: Vec3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    continuous_flanks: bool,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_helix");
    let (k, profile) = helix_profile(region, axis_origin, axis, pitch, turns)?;
    check_turns(plane, &profile, axis_origin, k, pitch, turns, true)?;
    crate::smlib_sweeps::screw(plane, &crate::smlib_sweeps::pieces([&profile]), axis_origin, k, pitch, turns, continuous_flanks)
}

/// The turns to sweep a profile over ([`sweep_helix`]) along a helix that a path traces: about
/// `axis` through `axis_origin`, rising `pitch` per turn, over `turns` read back from the path's
/// own points. A whole number where they are one but for the reading ([`whole_turns`]).
///
/// # Errors
/// A profile that would sweep over itself ([`require_unfolded_screw_section`]): the kernel's check
/// refuses its body only later.
pub fn path_helix_turns(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<f64> {
    require_unfolded_screw_section(plane, region, axis_origin, axis, pitch)?;
    whole_turns(plane, region, axis_origin, axis, pitch, turns)
}

/// [`sweep_helix`] along a helix that a path traces, over its [`path_helix_turns`]. A spline wall is
/// one face, as the sweep along any other path makes it: Offset Face and Fillet take a thread's
/// flank as a whole, and refuse one of its half turns (#36997).
fn sweep_along_helix(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<Body> {
    let turns = path_helix_turns(plane, region, axis_origin, axis, pitch, turns)?;
    sweep_helix_with(plane, region, axis_origin, axis, pitch, turns, true)
}

/// How far from a whole turn's end a sweep's last section still counts as there, in the model's
/// zone tolerances. Two overlapping end faces up to two and a half of them apart failed to join
/// (#36997), 14 parts out of 14 joined from three on; a screw sweep takes turns within four of
/// touching as near ones.
const WHOLE_TURN_ZONES: f64 = 4.0;

/// `turns`, or the whole number of turns that ends every point of the profile within
/// [`WHOLE_TURN_ZONES`] of where `turns` ends it: the sweep's last section then lies in its first
/// one's plane, exactly. Read from a path's points, a whole turn comes back some 1e-12 short, and
/// where the profile is taller than the pitch the two end faces overlap in planes that are one to
/// a boolean but not the same numbers: the joined body came back open or was refused (#36997).
fn whole_turns(plane: &Plane, region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<f64> {
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let zone = solidcore_ops::sweep::zone_tolerance().map_err(|e| KernelError::Failed(format!("a sweep along a helix: zone tolerance: {e}")))?;
    let points: Vec<[f64; 3]> =
        region.outer.segs.iter().flat_map(|s| (0..8).map(move |i| s.point_at(i as f64 / 8.0))).map(|q| arr(plane.to_world(q))).collect();
    Ok(cad_geom::helix::whole_turns(turns, &points, arr(axis_origin), arr(axis), pitch, WHOLE_TURN_ZONES * zone))
}

/// Points of each span of a path [`helical_path`] checks: its ends and the points between at even
/// steps of the span's parameter.
const HELIX_PATH_SAMPLES: usize = 16;

/// The screw motion that carries a point along `path` when the path is a helix: a point on its
/// axis, the axis (the path turning right-handed about it), the rise along the axis per turn
/// (negative where the path falls as it turns) and the turns. Only a path of free-form spans
/// qualifies (a drawn 3D spline, the kernel's helix, an equation curve that is a helix), and only
/// when its points ([`HELIX_PATH_SAMPLES`] steps of each span) lie within two millionths of their
/// size, at least 2e-6, of one helix ([`cad_geom::helix::helix_through`]): [`crate::helix_curve`]'s
/// spline lies within a millionth. A path of lines and arcs is what it is drawn as.
pub(crate) fn helical_path(path: &[crate::PathSeg]) -> Option<(Vec3, Vec3, f64, f64)> {
    let mut points: Vec<[f64; 3]> = Vec::new();
    for seg in path {
        let crate::PathSeg::Bezier(b) = seg else { return None };
        // Each span after the first starts where the one before ends.
        let from = usize::from(!points.is_empty());
        for i in from..=HELIX_PATH_SAMPLES {
            let q = b.point(i as f64 / HELIX_PATH_SAMPLES as f64)?;
            points.push([q.x, q.y, q.z]);
        }
    }
    let h = cad_geom::helix::helix_through_sized(&points, 2e-6, 2e-6)?;
    let (origin, axis, pitch, turns) = cad_geom::helix::screw_motion(&h);
    Some((Vec3::new(origin[0], origin[1], origin[2]), Vec3::new(axis[0], axis[1], axis[2]), pitch, turns))
}

/// A sweep along `path` with the profile's turn fixed by `direction` ([`crate::SweepOrientation::Direction`]),
/// where the path is a helix about that direction ([`helical_path`]), either way along it: the
/// profile keeps its attitude to the path's tangent and to the axis, so it is carried by the
/// helix's screw motion, and the sweep is [`sweep_along_helix`] of the profile as drawn. Its walls lie
/// on their screw surfaces, where a sweep at stations skins them through sections, and a
/// fitted path's walls wander about the surfaces they should lie on (#29376). Only for a profile
/// without holes on a plane the path starts on (a profile drawn away from the path's start is
/// carried there by the sweep at stations). `None` where it does not apply, the profile would
/// sweep over itself, or the screw sweep refuses it: the caller sweeps at stations.
pub(crate) fn screw_along_path(plane: &Plane, region: &Region2, path: &[crate::PathSeg], direction: Vec3) -> Option<Body> {
    if !region.holes.is_empty() {
        return None;
    }
    let start = path.first()?.start();
    let length: f64 = path.iter().map(|s| s.length()).sum::<Option<f64>>()?;
    if !(length.is_finite() && plane.height(start).abs() <= (length * 1e-9).max(1e-9)) {
        return None;
    }
    let (origin, axis, pitch, turns) = helical_path(path)?;
    // The axis read back from the path's points is off the direction by what the fit leaves (1e-11
    // on three turns, 4e-7 on a twentieth of one): the sweep turns about the direction itself. At
    // 1e-11, a round between the start's face and a cylinder wall is refused.
    let axis = cad_geom::helix::direction_as_axis([direction.x, direction.y, direction.z], [axis.x, axis.y, axis.z], 1e-6)?;
    let axis = Vec3::new(axis[0], axis[1], axis[2]);
    match sweep_along_helix(plane, region, origin, axis, pitch, turns) {
        Ok(body) => Some(body),
        Err(e) => {
            log::debug!(target: "smlib", "a sweep along a helix as its screw sweep: {e}; swept at stations instead");
            None
        }
    }
}

/// [`sweep_helix`] with the profile moved off the axis as it turns: at turn t it first moves
/// `offset(t)` mm away from the axis (negative: towards it) in its half-plane, `offset` piecewise
/// linear through `law`'s (turn, offset) pairs, turns ascending within [0, `turns`]. A thread's
/// groove fading in or out over a runout: SMLib's radial screw sweep. `continuous_flanks`
/// joins the spline walls across cylinder seams; false retains the historical faces.
pub fn sweep_helix_radial(
    plane: &Plane,
    region: &Region2,
    axis_origin: Vec3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: &[(f64, f64)],
    continuous_flanks: bool,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sweep_helix_radial");
    let (k, profile) = helix_profile(region, axis_origin, axis, pitch, turns)?;
    if !law.windows(2).all(|w| matches!(w, [a, b] if b.0 > a.0))
        || law.iter().any(|(t, o)| !(t.is_finite() && o.is_finite() && *t >= 0.0 && *t <= turns))
    {
        return Err(KernelError::Invalid("helix: the radial law's turns must ascend within the sweep's turns".into()));
    }
    check_turns(plane, &profile, axis_origin, k, pitch, turns, law.is_empty())?;
    crate::smlib_sweeps::screw_radial(plane, &crate::smlib_sweeps::pieces([&profile]), axis_origin, k, pitch, turns, law, continuous_flanks)
}

/// A helical sweep's axis and profile (the region's outer loop), checked: finite turns and
/// pitch, and an area.
fn helix_profile(region: &Region2, axis_origin: Vec3, axis: Vec3, pitch: f64, turns: f64) -> Result<(Vec3, crate::numbered::NumberedLoop)> {
    let k = axis.normalized().ok_or_else(|| KernelError::Invalid("helix axis".into()))?;
    if !(pitch.is_finite() && turns.is_finite() && turns > 0.0 && turns <= MAX_HELIX_TURNS && pitch.abs() < 1e7 && axis_origin.is_finite()) {
        return Err(KernelError::Invalid(format!("helix: turns must be in (0, {MAX_HELIX_TURNS}] and the pitch finite")));
    }
    // The screw sweep's own bounds: past them it refuses only as an invalid argument.
    if turns < MIN_HELIX_TURNS {
        return Err(KernelError::Invalid(format!("a coil makes at least {MIN_HELIX_TURNS} turns (it was given {turns})")));
    }
    if pitch.abs() <= MIN_HELIX_PITCH {
        return Err(KernelError::Invalid(format!(
            "a coil's pitch must be more than {MIN_HELIX_PITCH} mm (it was given {pitch} mm): at a pitch of zero every turn lies on the first"
        )));
    }
    if region.area().abs() < 1e-9 {
        return Err(KernelError::Invalid("profile has no area".into()));
    }
    let numbered = crate::numbered::number_regions(std::slice::from_ref(region)).pop().ok_or_else(|| KernelError::Invalid("profile".into()))?;
    let profile = numbered.outer.oriented(false);
    Ok((k, profile))
}

/// Refuses a profile whose turns overlap. A section in one half-plane of the axis meets its own
/// turns, and the kernel builds their union, so it is not refused when `may_meet`.
fn check_turns(
    plane: &Plane,
    profile: &crate::numbered::NumberedLoop,
    axis_origin: Vec3,
    k: Vec3,
    pitch: f64,
    turns: f64,
    may_meet: bool,
) -> Result<()> {
    if may_meet && crate::smlib_sweeps::screw_holds_axis(plane, &crate::smlib_sweeps::pieces([profile]), axis_origin, k)? {
        return Ok(());
    }
    check_turns_clear(plane, &profile.lp, axis_origin, k, pitch, turns)
}

/// The profile must clear itself after one turn. (Only the outer loop is swept.)
fn check_turns_clear(plane: &Plane, lp: &Loop2, axis_origin: Vec3, k: Vec3, pitch: f64, turns: f64) -> Result<()> {
    let radial = |q: Vec2| {
        let w = plane.to_world(q) - axis_origin;
        (w - k * w.dot(k), w.dot(k))
    };
    let e = lp.segs.first().and_then(|s| radial(s.point_at(0.0)).0.normalized()).unwrap_or_else(|| k.any_perp());
    // Each point's height where the screw motion carries it into the half-plane through the first:
    // a profile across the helix (not in a plane of the axis) reaches further along it there.
    let along: Vec<f64> = lp
        .segs
        .iter()
        .flat_map(|s| (0..8).map(move |i| s.point_at(i as f64 / 8.0)))
        .map(|q| {
            let (v, h) = radial(q);
            h - pitch * v.dot(k.cross(e)).det_atan2(v.dot(e)) / std::f64::consts::TAU
        })
        .collect();
    let extent = along.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - along.iter().cloned().fold(f64::INFINITY, f64::min);
    if turns > 1.0 && pitch.abs() <= extent {
        // A section exactly one pitch wide makes neighbouring turns share a face, which a single solid cannot hold yet.
        if pitch.abs() > 0.0 && (pitch.abs() - extent).abs() <= 1e-6 * extent {
            // Enough decimals that the example stays below the pitch when rounded (0.04 mm gives 0.03960, not 0.040).
            let places = (3.0 - extent.det_log10().floor()).clamp(3.0, 12.0) as usize;
            return Err(KernelError::Invalid(format!(
                "the coil runs into itself: neighbouring turns touch because the pitch equals the section ({extent:.places$} mm); make the section slightly smaller than the pitch, for example {:.places$} mm",
                extent * 0.99
            )));
        }
        return Err(KernelError::Invalid(format!(
            "the coil runs into itself: the pitch must exceed the section's extent along the axis ({extent:.3} mm)"
        )));
    }
    Ok(())
}

/// Which side of the section's `plane` a loft to a point's `apex` lies on, `true` along its
/// normal: solidcore's proof, refused within its distance of the plane.
fn apex_above(plane: &Plane, apex: Vec3) -> Result<bool> {
    solidcore_ops::sweep::apex_above(plane, apex).map_err(|_| KernelError::Invalid("the apex lies in the section's plane".into()))
}

/// A solid from a planar loop of straight segments to an apex point off its plane (a pyramid):
/// SMLib's loft to a point.
pub fn loft_to_point(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_to_point");
    crate::smlib_sweeps::loft_to_point(plane, &loft_to_point_plan(plane, lp, apex)?, apex)
}

/// [`loft_to_point`] with a tangent tip (#12195): the loft closes in a dome instead of a point.
/// Each wall runs from its piece of the loop to the apex as a quarter ellipse, leaving the loop
/// square to `plane` and reaching the apex tangent to the plane through it parallel to `plane`.
/// Its volume is 2/3 of the loop's area times the apex's height over `plane`.
pub fn loft_to_point_tangent(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_to_point_tangent");
    crate::smlib_sweeps::loft_to_point_tangent(plane, &loft_to_point_plan(plane, lp, apex)?, apex)
}

/// [`loft_to_point`]'s section, checked and wound so its normal points away from the apex, as
/// the pieces it lofts: what another kernel lofts, and what names its faces after.
pub(crate) fn loft_to_point_plan(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<Vec<crate::smlib_sweeps::Piece>> {
    if !apex.is_finite() || lp.segs.is_empty() || lp.segs.len() > 10_000 {
        return Err(KernelError::Invalid("loft to a point: bad section or apex".into()));
    }
    // Wind the base so its normal points away from the apex.
    let above = apex_above(plane, apex)?;
    let base = crate::numbered::number_loops([lp]).pop().ok_or_else(|| KernelError::Invalid("loft to a point: bad section".into()))?.oriented(above);
    Ok(crate::smlib_sweeps::pieces([&base]))
}

/// (#15860) A loft through the closed planar `sections`, in order, closing at `apex` past the
/// last (a point section after them): the sections are matched as a plain loft matches them,
/// `joins` (as a joined loft's, empty for none) saying which segments go on with the drawn curve
/// of the one before, so each drawn curve is one wall, as in a plain loft (#17014); each wall
/// runs through its piece of every section to the apex. The first section is the base, kept as
/// it is wound: the solid is oriented whichever side of it the apex lies on, and its walls are
/// named after the base's segments. With guide `rails` (polylines through every section on to
/// the apex), the walls follow them, `fit` as [`loft_to_point_with_rails`] takes it.
/// `point_first`: the point was picked first and the sections run last picked first, which only
/// a refusal of a rail reads, to name a section by its number as picked (#36713).
pub fn loft_sections_to_point(
    sections: &[(Plane, Loop2)],
    joins: &[bool],
    apex: Vec3,
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    point_first: bool,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "loft_sections_to_point");
    let Some((plane, _)) = sections.first() else {
        return Err(KernelError::Invalid("loft to a point: no section".into()));
    };
    if !apex.is_finite() || sections.iter().any(|(_, lp)| lp.segs.is_empty() || lp.segs.len() > 10_000) {
        return Err(KernelError::Invalid("loft to a point: bad section or apex".into()));
    }
    // an apex in the base's plane is refused here, with its reason; the side it lies on is
    // no matter, as solidcore orients the stitched solid
    apex_above(plane, apex)?;
    apex_past_last(sections, apex)?;
    let joins = joins.contains(&true).then_some(joins);
    let runs = joins.is_some();
    let (mut pieces, first) = crate::build::loft_plan_joined(sections, joins)?;
    if first != 0 {
        // the plan runs from the section given last: back to the order given
        pieces.reverse();
    }
    if rails.is_empty() {
        crate::smlib_sweeps::loft_sections_to_point(&pieces, apex)
    } else {
        crate::smlib_sweeps::loft_sections_to_point_with_rails(&pieces, apex, rails, fit, runs, point_first)
    }
}

/// (#34991 review) Refuses a loft's `apex` that is not past its last section: it must lie on
/// the far side of the last section's plane from the section before it, or the walls run from
/// the last section back through the others to reach it and fold through themselves. The side
/// of the apex is solidcore's proof ([`apex_above`]); the section before stands on the side its
/// points lie on, on average (sampled along each segment), so a tilted section that crosses
/// the last plane counts by where most of it is. One section (the plain loft to a point) has
/// nothing before its last.
fn apex_past_last(sections: &[(Plane, Loop2)], apex: Vec3) -> Result<()> {
    let [.., (before_plane, before), (last_plane, _)] = sections else {
        return Ok(());
    };
    let refused =
        || KernelError::Invalid("loft to a point: the point must lie past the last section, on the side away from the section before it".into());
    let above = apex_above(last_plane, apex).map_err(|_| refused())?;
    let heights: Vec<f64> = before
        .segs
        .iter()
        .flat_map(|s| (0..8).map(move |i| s.point_at(i as f64 / 8.0)))
        .map(|q| last_plane.height(before_plane.to_world(q)))
        .collect();
    let mean = heights.iter().sum::<f64>() / heights.len().max(1) as f64;
    if !mean.is_finite() || mean == 0.0 || (mean > 0.0) == above {
        return Err(refused());
    }
    Ok(())
}

/// [`loft_to_point`] following 1…[`crate::MAX_LOFT_RAILS`] guide `rails` (polylines from the loop
/// to the apex), `fit` saying how one or two reshape the section on the way (#20985); three or more
/// warp it onto them. Without rails, the plain loft to a point.
pub fn loft_to_point_with_rails(plane: &Plane, lp: &Loop2, apex: Vec3, rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    if rails.is_empty() {
        return loft_to_point(plane, lp, apex);
    }
    let _span = solidcraft_profile::span("kernel", "loft_to_point_with_rails");
    if !apex.is_finite() || lp.segs.is_empty() || lp.segs.len() > 10_000 {
        return Err(KernelError::Invalid("loft to a point: bad section or apex".into()));
    }
    let above = apex_above(plane, apex)?;
    let base = crate::numbered::number_loops([lp]).pop().ok_or_else(|| KernelError::Invalid("loft to a point: bad section".into()))?.oriented(above);
    crate::smlib_sweeps::loft_to_point_with_rails(plane, &crate::smlib_sweeps::pieces([&base]), apex, rails, fit)
}

/// The most turns [`helix_curve`] makes: the kernel's helix constructor's bound.
pub const HELIX_CURVE_MAX_TURNS: f64 = solidcore_ops::curve::HELIX_MAX_TURNS;

/// The helix `placement` describes ([`cad_geom::helix::place_helix`] places one on a cylinder or
/// cone face), as its exact record curve (a cubic B-spline within a millionth of its size of the
/// true helix: [`solidcore_ops::curve::helix`]) on its knot interval.
///
/// # Errors
/// [`KernelError::Invalid`] for turns past the kernel's bound ([`solidcore_ops::curve::HELIX_MAX_TURNS`])
/// or a height, radius or frame the kernel refuses; [`KernelError::Failed`] otherwise.
pub fn helix_curve(placement: &cad_geom::helix::HelixPlacement) -> Result<(solidcore_record::brep::Curve, [f64; 2])> {
    let p = placement;
    let curve = solidcore_ops::curve::helix(&p.matrix, p.height, p.radius_start, p.radius_end, p.turns, p.right_handed).map_err(|e| match e {
        solidcore_ops::Error::Argument if p.turns > solidcore_ops::curve::HELIX_MAX_TURNS => {
            KernelError::Invalid(format!("a helix takes at most {} turns", solidcore_ops::curve::HELIX_MAX_TURNS))
        }
        solidcore_ops::Error::Argument => KernelError::Invalid("the helix: a height, radius or turn count the kernel refuses".into()),
        other => KernelError::Failed(format!("the helix: {other}")),
    })?;
    let interval = match &curve {
        solidcore_record::brep::Curve::Spline { knots, .. } | solidcore_record::brep::Curve::RationalSpline { knots, .. } => {
            match (knots.first(), knots.last()) {
                (Some(a), Some(b)) => [*a, *b],
                _ => return Err(KernelError::Failed("the helix has no knots".into())),
            }
        }
        _ => return Err(KernelError::Failed("the helix is not a spline".into())),
    };
    Ok((curve, interval))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcore_record::Seg2;

    /// A plane across the axis (a circle on XY, axis Z): the speed across the plane is the rise
    /// alone, pitch / 2π, one sign everywhere, so it sweeps (a twisted extrusion). The axial plane
    /// moved 5 mm off the axis, with the circle 20 mm along it: the speed is the distance along the
    /// plane from the line nearest the axis, 18..22, one sign. The same plane with the circle
    /// centred on that line spans −2..2 and folds; so does a plane tilted 45° whose speed
    /// passes zero inside the profile.
    #[test]
    fn a_screw_section_is_refused_only_where_it_folds() {
        let circle = |x: f64| Region2 { outer: Loop2::circle(Vec2::new(x, 0.0), 2.0), holes: vec![] };
        assert!(require_unfolded_screw_section(&Plane::XY, &circle(20.0), Vec3::ZERO, Vec3::Z, 8.0).is_ok());
        let off = Plane { origin: Vec3::new(0.0, 5.0, 0.0), x: Vec3::X, y: Vec3::Z };
        assert!(require_unfolded_screw_section(&off, &circle(20.0), Vec3::ZERO, Vec3::Z, 8.0).is_ok());
        assert!(require_unfolded_screw_section(&off, &circle(-20.0), Vec3::ZERO, Vec3::Z, 8.0).is_ok());
        let err = require_unfolded_screw_section(&off, &circle(0.0), Vec3::ZERO, Vec3::Z, 8.0).unwrap_err().to_string();
        assert!(err.contains("would sweep over itself"), "{err}");
        let axial = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        assert!(require_unfolded_screw_section(&axial, &circle(20.0), Vec3::ZERO, Vec3::Z, 8.0).is_ok());
        // Tilted 45° about X through the origin: n = (0, −s, s), s = 1/√2; a point (x, y') on the
        // plane is (x, s y', s y'); n·(k×r) = −s·x, the rise s·8/2π ≈ 0.90. Zero at x ≈ 1.27, inside
        // a circle of radius 2 at x = 0.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let tilted = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::new(0.0, s, s) };
        let err = require_unfolded_screw_section(&tilted, &circle(0.0), Vec3::ZERO, Vec3::Z, 8.0).unwrap_err().to_string();
        assert!(err.contains("would sweep over itself"), "{err}");
    }

    #[test]
    fn exact_coil_topology_does_not_follow_reference_mesh_stations() {
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let section = [Vec2::new(18.0, -2.0), Vec2::new(22.0, -2.0), Vec2::new(22.0, 2.0), Vec2::new(18.0, 2.0)];
        // A closed four-corner reference has 2 * 4 * (3 * stations) side triangles
        // and 2 * (4 - 2) cap triangles: changing stations changes 196 to 388.
        // The exact circular section instead sweeps to one smooth wall and two
        // caps, exactly three faces, irrespective of that reference tessellation.
        for (stations, triangles) in [(8, 196), (16, 388)] {
            let reference = cad_geom::helix_mesh::sweep_helix_mesh(&plane, &section, Vec3::ZERO, Vec3::Z, 8.0, 3.0, stations).unwrap();
            assert_eq!(reference.triangles.len(), triangles);
            let region = Region2 { outer: Loop2::circle(Vec2::new(20.0, 0.0), 2.0), holes: vec![] };
            let exact = sweep_helix(&plane, &region, Vec3::ZERO, Vec3::Z, 8.0, 3.0).unwrap();
            assert_eq!(exact.face_count(), 3);
        }
    }

    #[test]
    fn coil_volume_is_section_times_helix_length() {
        // A 2 mm circle in a plane through the Z axis, 20 mm out, 3 turns, pitch 8: a screw
        // motion of an axial section sweeps π r² · 2πR · turns (spline helix: 4738.1).
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2::circle(Vec2::new(20.0, 0.0), 2.0), holes: vec![] };
        let b = sweep_helix(&pl, &region, Vec3::ZERO, Vec3::Z, 8.0, 3.0).unwrap();
        let v = crate::measure(&b).unwrap().volume;
        // SMLib sweeps the circle (one segment) as one smooth wall.
        assert_eq!(b.face_count(), 3, "one smooth wall and two caps");
        let want = std::f64::consts::PI * 4.0 * std::f64::consts::TAU * 20.0 * 3.0;
        assert!((v - want).abs() / want < 1e-3, "{v} vs {want}");
        // The pitch (3) is below the section (4 wide): the turns overlap and the solid is the union of the
        // three discs 3 apart in every half-plane: one disc, and two crescents (each disc less the lens of
        // the pair, L = 2R² acos(d/2R) − (d/2)√(4R² − d²) = 8 acos(3/4) − 1.5 √7). Pappus over the turns:
        // volume = 2π · 20 · union area.
        let overlapping = sweep_helix(&pl, &region, Vec3::ZERO, Vec3::Z, 3.0, 3.0).unwrap();
        let disc = 4.0 * std::f64::consts::PI;
        let union_area = disc + 2.0 * (disc - (8.0 * 0.75f64.det_acos() - 1.5 * 7f64.sqrt()));
        let want = std::f64::consts::TAU * 20.0 * union_area;
        let v = crate::measure(&overlapping).unwrap().volume;
        assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
        assert!(sweep_helix(&pl, &region, Vec3::ZERO, Vec3::ZERO, 8.0, 3.0).is_err());
    }

    /// A section whose plane sits 5e-7 off the axis, with turns that overlap, is refused: the app
    /// and solidcore judge the plane's offset by the same bound, so the overlap is not built unrefused.
    #[test]
    fn a_section_plane_5e7_off_the_axis_judged_like_solidcore_refuses_overlapping_turns() {
        let off = Plane { origin: Vec3::new(0.0, 5e-7, 0.0), x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2::circle(Vec2::new(20.0, 0.0), 2.0), holes: vec![] };
        let err = sweep_helix(&off, &region, Vec3::ZERO, Vec3::Z, 3.0, 3.0).err();
        let text = err.map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("runs into itself") || text.contains("overlap"), "built overlapping turns: {text:?}");
    }

    /// A trapezoid taller than the pitch (on an axial plane, radius 4.147 to 6.073, 1.916 to 0.1916
    /// tall, pitch 1.135158), swept whole turns read back a hair short or long: the same solid as
    /// at the whole number, and joined to a cylinder it is one valid solid. At radius r the turns
    /// stack to (n − 1) · min(pitch, h) + h, so the bead's volume is 2π ∫ r · that dr.
    #[test]
    fn whole_turns_read_a_hair_off_are_swept_as_whole_turns() {
        use std::f64::consts::{PI, TAU};
        let axial = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let (a, b, pitch, core, height) = (4.147, 6.073, 1.135_158, 5.341, 9.0);
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::new(a, 1.324), Vec2::new(b, 2.1862), Vec2::new(b, 2.3778), Vec2::new(a, 3.24)]), holes: vec![] };
        let tall = |r: f64| 1.916 + (0.1916 - 1.916) * (r - a) / (b - a);
        let steps = 200_000;
        let outside = |turns: f64, from: f64| {
            let dr = (b - from) / f64::from(steps);
            let ring = |i: i32| {
                let r = from + (f64::from(i) + 0.5) * dr;
                r * ((turns - 1.0) * tall(r).min(pitch) + tall(r)) * dr
            };
            TAU * (0..steps).map(ring).sum::<f64>()
        };
        for whole in [1.0, 2.0, 3.0] {
            // The profile travels 38 mm a turn: the last two are 1.5e-5 and 3.4e-5 mm off.
            for off in [0.0, -1.2e-12, 1.2e-12, -1e-9, 1e-9, -4e-7, 4e-7, -9e-7, 9e-7] {
                let bead =
                    sweep_along_helix(&axial, &region, Vec3::ZERO, Vec3::Z, pitch, whole + off).unwrap_or_else(|e| panic!("{whole} {off}: {e}"));
                let (got, want) = (crate::measure(&bead).unwrap().volume, outside(whole, a));
                assert!((got - want).abs() <= 1e-8 * want, "{whole} {off}: the bead {got} vs {want}");
                let cylinder = crate::cylinder(Vec3::ZERO, Vec3::Z, core, height).unwrap();
                let joined = crate::boolean(&cylinder, &bead, crate::BoolOp::Union).unwrap_or_else(|e| panic!("{whole} {off}: {e}")).unwrap();
                assert!(joined.validity().is_empty(), "{whole} {off}: {:?}", joined.validity());
                let (got, want) = (crate::measure(&joined).unwrap().volume, PI * core * core * height + outside(whole, core));
                assert!((got - want).abs() <= 1e-8 * want, "{whole} {off}: joined {got} vs {want}");
            }
        }
        // Clearly another number of turns stays as given.
        let turns = |t: f64| whole_turns(&axial, &region, Vec3::ZERO, Vec3::Z, pitch, t).unwrap();
        for t in [0.999, 1.001, 1.5, 0.25, 1e-3, 2.0 - 1e-5, 1.0 + 1.2e-6] {
            assert_eq!(turns(t).to_bits(), t.to_bits(), "{t}");
        }
        assert_eq!((turns(1.0 - 1e-12), turns(2.0 + 1e-9)), (1.0, 2.0));
    }

    #[test]
    fn a_coil_of_half_turns_plus_a_sliver_builds_the_same_volume_as_the_half_turns() {
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(10.0, -0.5), Vec2::new(11.0, -0.5), Vec2::new(11.0, 0.5), Vec2::new(10.0, 0.5)]),
            holes: vec![],
        };
        let exact = sweep_helix(&pl, &region, Vec3::ZERO, Vec3::Z, 0.5, 3.5).unwrap();
        let sliver = sweep_helix(&pl, &region, Vec3::ZERO, Vec3::Z, 0.5, 3.5 + 1e-8).unwrap();
        let want = crate::measure(&exact).unwrap().volume;
        let got = crate::measure(&sliver).unwrap().volume;
        assert!((got - want).abs() <= 1e-6 * want, "{got} vs {want}");
    }

    #[test]
    fn a_radial_law_whose_turns_overlap_is_refused_as_running_into_itself() {
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let region = Region2 { outer: Loop2::circle(Vec2::new(20.0, 0.0), 2.0), holes: vec![] };
        let err = sweep_helix_radial(&pl, &region, Vec3::ZERO, Vec3::Z, 3.0, 3.0, &[(0.0, 0.0), (3.0, 0.0)], true).err();
        let text = err.map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("the coil runs into itself"), "{text}");
    }

    /// A tube (radius 7 to 12, 10 long along X) cut by a coil whose V-section is 1.7 wide at
    /// radius 6 and 0.6 wide at radius 8, at pitch 1.6, 8 turns: the section is wider than the
    /// pitch, so its turns overlap and the cut removes their union. In the wall (r in [7, 8]) the
    /// groove's width is 5 − 0.55 r, so the groove's volume is (2π/1.6) · 10 · ∫₇⁸ (5 − 0.55 r) r dr.
    #[test]
    fn a_coil_cut_wider_than_its_pitch_removes_the_union_of_its_turns() {
        use std::f64::consts::{PI, TAU};
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let tube_section = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 7.0), Vec2::new(10.0, 7.0), Vec2::new(10.0, 12.0), Vec2::new(0.0, 12.0)]),
            holes: vec![],
        };
        let tube = crate::revolve_whole(&pl, &[tube_section], Vec2::ZERO, Vec2::X, TAU).unwrap().pop().unwrap();
        let coil_section = Region2 {
            outer: Loop2::polygon(&[Vec2::new(-1.3, 8.0), Vec2::new(-0.7, 8.0), Vec2::new(-0.15, 6.0), Vec2::new(-1.85, 6.0)]),
            holes: vec![],
        };
        let coil = sweep_helix(&pl, &coil_section, Vec3::new(-1.0, 0.0, 0.0), Vec3::X, 1.6, 8.0).unwrap();
        let cut = crate::ops::boolean(&tube, &coil, crate::BoolOp::Cut).unwrap().unwrap();
        let want = PI * (144.0 - 49.0) * 10.0 - (TAU / 1.6) * 10.0 * (2.5 * (64.0 - 49.0) - (0.55 / 3.0) * (512.0 - 343.0));
        let got = crate::measure(&cut).unwrap().volume;
        assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
    }

    /// #22577: the issue's thread along a whole rod, a V 1 wide at radius 8.5 with its point at
    /// 7.2, on the XZ plane about the X axis from x = -1, 202 turns of pitch 1.25 (the bound was
    /// 200). Its top line runs along the axis, so its three walls come in 404 half turns, between
    /// two caps. Pappus gives the volume, off by at most the tolerance (a ten-thousandth of the
    /// pitch) times the walls' area, each wall at most its line's length times the helix at its
    /// outer end.
    #[test]
    fn a_coil_of_more_than_200_turns_builds() {
        use std::f64::consts::TAU;
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let v = Loop2::polygon(&[Vec2::new(-1.5, 8.5), Vec2::new(-0.5, 8.5), Vec2::new(-1.0, 7.2)]);
        let region = Region2 { outer: v, holes: vec![] };
        let (pitch, turns) = (1.25, 202.0);
        let b = sweep_helix(&pl, &region, Vec3::new(-1.0, 0.0, 0.0), Vec3::X, pitch, turns).unwrap();
        assert_eq!(b.face_count(), 3 * 404 + 2, "three walls in 404 half turns, two caps");
        let want = 0.5 * 1.3 * TAU * (7.2 + 8.5 + 8.5) / 3.0 * turns;
        let bound = pitch * 1e-4 * (1.0 + 2.0 * 0.5f64.det_hypot(1.3)) * (TAU * 8.5).det_hypot(pitch) * turns;
        let got = crate::measure(&b).unwrap().volume;
        assert!((got - want).abs() <= bound, "{got} vs {want} within {bound}");
    }

    /// #22577: a 446 mm lead screw coil of 281 turns at pitch 1.5875 along the X axis builds
    /// through `sweep_helix` (passing the solid result check's certified `volume_sign`) with
    /// Pappus's volume within the wall tolerance bound.
    #[test]
    fn a_lead_screw_coil_of_281_turns_builds() {
        use std::f64::consts::TAU;
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let v = Loop2::polygon(&[Vec2::new(-1.6, 8.5), Vec2::new(-0.4, 8.5), Vec2::new(-1.0, 7.2)]);
        let region = Region2 { outer: v, holes: vec![] };
        let (pitch, turns) = (1.5875, 281.0);
        let b = sweep_helix(&pl, &region, Vec3::new(-1.0, 0.0, 0.0), Vec3::X, pitch, turns).unwrap();
        assert_eq!(b.face_count(), 3 * 562 + 2, "three walls in 562 half turns, two caps");
        let want = 0.5 * 1.2 * 1.3 * TAU * (7.2 + 8.5 + 8.5) / 3.0 * turns;
        let bound = pitch * 1e-4 * (1.2 + 2.0 * 0.6f64.det_hypot(1.3)) * (TAU * 8.5).det_hypot(pitch) * turns;
        let got = crate::measure(&b).unwrap().volume;
        assert!((got - want).abs() <= bound, "{got} vs {want} within {bound}");
    }

    #[test]
    fn pyramid() {
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let lp = Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]);
        let b = loft_to_point(&pl, &lp, Vec3::new(0.0, 0.0, 30.0)).unwrap();
        let v = crate::measure(&b).unwrap().volume;
        assert!((v - 1600.0 * 30.0 / 3.0).abs() < 1e-6, "{v}");
        assert_eq!(b.face_count(), 5);
        assert!(loft_to_point(&pl, &lp, Vec3::new(1.0, 1.0, 0.0)).is_err());
    }

    /// solidcraft#11216: a curved section lofts to a point. The circle gives the cone,
    /// pi r^2 h / 3, as one wall (a seam) over the disk.
    #[test]
    fn cone_from_a_circle_to_a_point() {
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let lp = Loop2::circle(Vec2::ZERO, 20.0);
        let b = loft_to_point(&pl, &lp, Vec3::new(0.0, 0.0, 30.0)).unwrap();
        let v = crate::measure(&b).unwrap().volume;
        let want = std::f64::consts::PI * 400.0 * 10.0;
        assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
        assert!(b.face_count() <= 3, "faces {}", b.face_count());
    }

    /// A rounded square (half side 10, corners r 5) lofts to a point: four triangles and
    /// four cone pieces over the base, the pyramid's volume area x h / 3.
    #[test]
    fn a_rounded_square_lofts_to_a_point() {
        let pl = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let (a, r) = (10.0, 5.0);
        use std::f64::consts::FRAC_PI_2;
        let c = a - r;
        let lp = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(-c, -a), b: Vec2::new(c, -a) },
                Seg2::Arc { center: Vec2::new(c, -c), radius: r, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(a, -c), b: Vec2::new(a, c) },
                Seg2::Arc { center: Vec2::new(c, c), radius: r, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(c, a), b: Vec2::new(-c, a) },
                Seg2::Arc { center: Vec2::new(-c, c), radius: r, start: FRAC_PI_2, sweep: FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(-a, c), b: Vec2::new(-a, -c) },
                Seg2::Arc { center: Vec2::new(-c, -c), radius: r, start: 2.0 * FRAC_PI_2, sweep: FRAC_PI_2 },
            ],
        };
        let b = loft_to_point(&pl, &lp, Vec3::new(0.0, 0.0, 30.0)).unwrap();
        let v = crate::measure(&b).unwrap().volume;
        let area = 400.0 - (4.0 - std::f64::consts::PI) * r * r;
        let want = area * 30.0 / 3.0;
        assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
        assert_eq!(b.face_count(), 9, "base, four triangles, four cone pieces");
    }
}
