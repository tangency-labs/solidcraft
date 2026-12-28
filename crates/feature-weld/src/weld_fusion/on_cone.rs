//! A fusion seam on two or more cones lapped one in the other, level round their axis or straight along their wall: square to such a
//! run the flat weld's cross-section, as [`super::on_a_slant`] carries it over a tube. One that climbs askew: [`super::askew`].

use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

use cad_geom::round_dome;
use cad_geom::slant;
use cad_geom::taper::{Course, Taper};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles;
use solidcraft_kernel::{Body, BoolOp, affine, boolean, transform_matrix};

use super::{Fusion, FusionRefusal, FusionWeld, Kind, Plane, Result, Sizes, UNDER, bad, checked, in_hollow, run_on};
use crate::weld_repeat;
use crate::weld_rolled::{cross, outline};
use crate::weld_seam::{add, scale};
use crate::weld_spot::{SpotPiece, SpotSide, SpotZone};

/// The fusion seam `weld` (its start on the faying face, its path not read) along `course` on cones: `near` the wall it is made on,
/// `last` the one it comes out of where it melts through: as steep as `near`, or on a level run a little less or more.
///
/// # Errors
/// A weld too wide or too deep for how the cones curve at the narrow end of the run; a kernel call that failed.
pub(crate) fn fusion_seam_on_cone(weld: &FusionWeld, [near, last]: [&Taper; 2], course: Course) -> Result<Fusion> {
    const NO_RUN: FusionRefusal = FusionRefusal::Invalid("a fusion seam that starts on the axis of its cone");
    let (tol, n) = (profiles::zone_tolerance()?, weld.normal);
    let mut flat = checked(weld, tol)?;
    let Sizes { t1, t2, cap: (a, h), zone: (top, bottom, deep), .. } = flat;
    let on: Vec3 = add(weld.start, scale(n, -t1)).into();
    let (Some(out), Some(end), Some(along)) = (near.out(on), near.ends(on, course), near.sets_off(on, course)) else { return Err(NO_RUN) };
    // welded from outside the wall falls away at the seam's sides, in the hollow it rises
    let falls = affine::distance_along([0.0; 3], out.into(), n) < 0.0;
    // `p` on the near wall, `by` on into the sheets
    let into = |p: Vec3, by: f64| near.out(p).map_or(p, |out| p + out * if falls { -by } else { by });
    // (along the wall it curves less the further from the apex: the bodies clear the wall where it curves most)
    let radii = |wall: &Taper, by: f64| {
        let ends = [on, end].map(|p| wall.round(into(p, by)));
        (ends[0].min(ends[1]), (ends[0] + ends[1]) / 2.0)
    };
    let (tight, r) = radii(near, 0.0);
    if !falls {
        in_hollow(weld, tight)?;
    }
    if a > FRAC_1_SQRT_2 * tight {
        return bad("a fusion seam too wide for how its cone curves");
    }
    let (far_tight, far_r) = radii(last, t1 + t2);
    if let Some((wide, high)) = flat.root {
        let most = if falls { UNDER * round_dome::level_rim(far_tight, high) } else { FRAC_1_SQRT_2 * far_tight };
        if wide.min(most) < tol || far_tight <= 2.0 * high {
            return bad("a fusion weld too wide for the hollow it melts through to");
        }
        flat.root = Some((wide.min(most), high));
    }
    // (a wall less or more steep than the one welded on rises or falls under the root by this much a mm)
    let tilt = near.opens(last);
    let past = flat.root.map_or(0.0, |(wide, high)| round_dome::sag(far_tight, wide) + high + wide * tilt);
    if falls && t1 + deep + past >= tight - tol {
        return bad("a fusion seam that reaches the axis of the cone it runs on");
    }
    if matches!(course, Course::Askew { .. }) {
        return super::askew::seam(&flat, (on, course), [near, last], (falls, past), tol);
    }

    let closes = matches!(course, Course::Round(angle) if angle.abs() >= TAU - 1e-6);
    // (all round walls as steep the flat section closes on them as it is)
    let plain = closes && tilt < 1e-9;
    let steep = if matches!(course, Course::Round(_)) { 0.0 } else { 1.0 };
    // (each cap as on a slant: from its top to `under` the face, clear of it, and how much its ends are drawn along the run)
    let dome = |[tight, r]: [f64; 2], falls: bool, (a, h): (f64, f64), tilt: f64| {
        let under = round_dome::sag(tight, a) + h + a * tilt;
        let (ball, drawn) = slant::cap(r, steep, falls, a, h);
        (under, (round_dome::level_rim(ball, h + under), h + under), drawn)
    };
    let (over, cap, cap_drawn) = dome([tight, r], falls, (a, h), 0.0);
    let slope = (top - bottom) / (t1 + deep);
    let wide = top + slope * over;
    let mut long = Sizes { top: -t1 - over, rim: over - t1, t1, t2, cap, zone: (wide, run_on(bottom, slope, past), deep + past), root: None };
    let mut root_drawn = 1.0;
    if let Some(root) = flat.root {
        let (under, root, drawn) = dome([far_tight, far_r], !falls, root, tilt);
        (long.t2, long.root, root_drawn) = (t2 - under, Some(root), drawn);
    }

    let along: [f64; 3] = along.into();
    let left = cross(n, along);
    let (axis, foot): ([f64; 3], [f64; 3]) = (near.axis.into(), near.foot(on).into());
    let to_end = match course {
        Course::Round(angle) => affine::rotation(foot, scale(axis, angle.signum()), angle.abs())?,
        _ => affine::translation(scale(along, course.goes().1.abs()))?,
    };
    // all within the wall `wall`, `by` down from the one welded on, as far as the seam's bodies reach; its own seam on the far side
    let reach = 4.0 * (a.max(wide) + t1 + deep + past) * (1.0 + near.round(on) / near.along(on));
    let middle = near.ends(on, course.part(0.5)).and_then(|p| near.way(p)).ok_or(NO_RUN)?;
    let solid = |wall: &Taper, by: f64| -> Result<Body> {
        let ends = [on, end].map(|p| wall.along(into(p, by)));
        let corners = wall.within(middle * -1.0, [ends[0].min(ends[1]) - reach, ends[0].max(ends[1]) + reach]);
        Ok(profiles::revolve_curves(&outline(&corners), wall.apex.into(), axis, TAU, true, None)?)
    };
    let cut = |body: Body, within: &Body, inside: bool| -> Result<Body> {
        let op = if inside { BoolOp::Intersect } else { BoolOp::Cut };
        boolean(&body, within, op)?.ok_or(FusionRefusal::Invalid("a fusion seam's piece that came out empty"))
    };
    let walls = if plain { None } else { Some((solid(near, 0.0)?, flat.root.map(|_| solid(last, t1 + t2)).transpose()?)) };
    let mut pieces = Vec::new();
    for (kind, drawn, zone, side) in [
        (Kind::Cap, cap_drawn, SpotZone::Core, SpotSide::Lower),
        (Kind::Zone, 1.0, SpotZone::Inside, SpotSide::Through),
        (Kind::Root, root_drawn, SpotZone::Core, SpotSide::Upper),
    ] {
        if kind == Kind::Root && flat.root.is_none() {
            continue;
        }
        // (square to a level run the walls are straight)
        let sizes = if plain { &flat } else { &long };
        let across = sizes.profile(kind, Plane { origin: weld.start, side: left, up: n }, true, tol)?;
        let run = match course {
            Course::Round(_) if closes => profiles::revolve_curves(&across, foot, axis, TAU, true, None)?,
            Course::Round(angle) => profiles::revolve_curves(&across, foot, scale(axis, angle.signum()), angle.abs(), true, None)?,
            _ => profiles::extrude_curves(&across, along, course.goes().1.abs(), true)?,
        };
        let Some((near, last)) = &walls else {
            pieces.push(SpotPiece { body: run, zone, side });
            continue;
        };
        // the half of the spot from `side` round over the end, meeting the run face to face
        let half = |side: [f64; 3]| -> Result<Body> {
            let profile = long.profile(kind, Plane { origin: weld.start, side, up: n }, false, tol)?;
            let half = profiles::revolve_curves(&profile, weld.start, n, PI, true, None)?;
            if (drawn - 1.0).abs() < 1e-9 {
                return Ok(half);
            }
            let draw = affine::then(
                &affine::inverse(&weld_repeat::frame([along, left, n], weld.start))?,
                &weld_repeat::frame([scale(along, drawn), left, n], weld.start),
            )?;
            Ok(transform_matrix(&half, draw)?)
        };
        let whole = if closes {
            run
        } else {
            let end = transform_matrix(&half(scale(left, -1.0))?, to_end)?;
            solidcraft_kernel::union_all(&[&run, &half(left)?, &end])?
        };
        // the cap and the root lie outside the sheets, the zone within them
        let body = match (kind, last) {
            (Kind::Cap, _) => cut(whole, near, !falls)?,
            (Kind::Zone, None) => cut(whole, near, falls)?,
            (Kind::Zone, Some(last)) => cut(cut(whole, near, falls)?, last, !falls)?,
            (Kind::Root, Some(last)) => cut(whole, last, falls)?,
            (Kind::Root, None) => continue,
        };
        pieces.push(SpotPiece { body, zone, side });
    }
    Ok(Fusion { pieces, notices: Vec::new() })
}
