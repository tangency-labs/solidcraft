//! The largest size of a fillet a joint takes where the size asked does not fit: the bead is built at
//! that size and the user told (AlexanderMech, 22 Dec: refused only where none fits), W352.

use std::f64::consts::FRAC_1_SQRT_2;

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{
    END_FIT, FilletFace, FilletPick, FilletSize, MARK_HEIGHT, TOUCH, all_touch, dot, joint_faces, leg_room, quick_fillet, ring_at, ring_foot,
    thinner_sheet, vadd, vscale, vsub,
};

/// The share of its leg at which [`quick_fillet`] asks whether a toe lies on its part.
const ASKED_AT: f64 = 0.98;

/// The places round a ring its toe on the flat face is asked at: [`quick_fillet`]'s eight miss a square
/// plate's edge by up to 8 % of the toe's radius, these by a tenth of a percent.
const ROUND_PLACES: u32 = 64;

/// The largest size of [`quick_fillet`] of `pick` that fits its joint, and the share of `size` it is; for
/// a joint that does not take `size` itself. Between two flat faces the leg ends where the lower face does
/// ([`leg_room`]); else, and on a round part, it is searched for, up from the thinner sheet's thickness.
/// `None` where the size is not what stops the bead, or none fits.
/// `None` too where the leg reaches the rim of a hole in a flat face: a hole beside the joint does not end the
/// face, and the general builder lays the bead over it at its size and tells the user.
/// shortcut: a notch beyond the joint counts as its flat face's end; upgrade when a bead asked too large
/// beside one is to pass it.
pub(super) fn largest(
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    run_out: Option<f64>,
) -> Option<(FilletSize, f64)> {
    let (pair, on) = joint_faces(pick, parts)?;
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (first, second) = (surface(0)?, surface(1)?);
    // half the corner's angle as its cosine (a throat over its legs), and on a round part the ring
    // round it, with which of the two faces is the flat one
    let (half, straight, ring) = match (first, second) {
        (FaceSurface::Plane { .. }, FaceSurface::Plane { .. }) => (((1.0 - dot(on[0].2, on[1].2)) / 2.0).max(0.0).sqrt(), true, None),
        (FaceSurface::Plane { .. }, FaceSurface::Cylinder { origin, axis, radius })
        | (FaceSurface::Cylinder { origin, axis, radius }, FaceSurface::Plane { .. }) => {
            let flat = usize::from(!matches!(first, FaceSurface::Plane { .. }));
            let (o, a, n) = ([origin.x, origin.y, origin.z], [axis.vec().x, axis.vec().y, axis.vec().z], on[flat].2);
            if dot(a, n).abs() < 1e-6 {
                // lying along the face, as `lying_run` reads the corner: a bar that only touches it by
                // the right angle under its side
                let off = vsub(pair[1 - flat], o);
                let out = if dot(on[1 - flat].2, vsub(off, vscale(a, dot(off, a)))) >= 0.0 { 1.0 } else { -1.0 };
                let lean = out * dot(vsub(o, pair[flat]), n) / radius;
                (if lean > 0.95 { FRAC_1_SQRT_2 } else { ((1.0 + lean) / 2.0).max(0.0).sqrt() }, false, None)
            } else {
                (FRAC_1_SQRT_2, false, Some((ring_at(pair, on, parts)?, flat)))
            }
        }
        _ => return None,
    };
    if half < 1e-6 {
        return None;
    }
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    // the longer leg at a share of the size, and the share that has a leg
    let leg = |k: f64| match size {
        FilletSize::Legs([z1, z2]) => z1.max(z2) * k,
        FilletSize::Throat(a) => (a * k + dip) / half,
    };
    let share = |leg: f64| match size {
        FilletSize::Legs([z1, z2]) => leg / z1.max(z2),
        FilletSize::Throat(a) => (leg * half - dip) / a,
    };
    let scaled = |k: f64| match size {
        FilletSize::Legs([z1, z2]) => FilletSize::Legs([z1 * k, z2 * k]),
        FilletSize::Throat(a) => FilletSize::Throat(a * k),
    };
    // a whole ring's toe on the flat face all the way round
    let on_plate = |k: f64| {
        let Some((ring, flat)) = &ring else { return true };
        let across = match scaled(k) {
            FilletSize::Legs(legs) => legs[*flat],
            FilletSize::Throat(_) => leg(k),
        };
        let round = |far: f64| -> Vec<[f64; 3]> {
            (0..ROUND_PLACES)
                .map(|i| ring_foot(ring.centre, ring.radius, ring.y, ring.z, std::f64::consts::TAU * f64::from(i) / f64::from(ROUND_PLACES)))
                .map(|(foot, radial)| vadd(foot, vscale(radial, ring.out * far)))
                .collect()
        };
        let plate = parts[on[*flat].0].1;
        // (an opening under the ring: its arcs are held to the plate one by one)
        !all_touch(plate, &round(2.0 * TOUCH)) || all_touch(plate, &round(across * ASKED_AT))
    };
    let fits = |k: f64| k > 0.0 && k < 1.0 && on_plate(k) && quick_fillet(pick, parts, scaled(k), face, run_out).is_some();

    let sheet = thinner_sheet(std::slice::from_ref(pick), parts, false).filter(|t| *t < leg(1.0));
    // (a face too low near an end only has a builder of its own: `legs_at_low_end`)
    let room = leg_room(pick, parts, size, face);
    if room.as_ref().is_some_and(|room| room.hole) {
        return None;
    }
    let room = room.filter(|room| sheet.is_some() || !room.middle);
    let end = room.as_ref().map(|room| room.share);
    let mut starts: Vec<f64> = room.map(|room| room.share).into_iter().chain(sheet.map(share)).collect();
    // (a ring on a ledge narrower than the sheet is thick)
    if let (Some(sheet), Some(_)) = (sheet, &ring) {
        let halves = std::iter::successors(Some(0.5 * sheet), |z| Some(0.5 * z)).take_while(|z| *z > MARK_HEIGHT);
        starts.extend(halves.map(share));
    }
    let low = starts.into_iter().find(|&k| fits(k))?;
    // (a sheet's thickness is no end of a face: an opening across the joint, a face cut at a slant)
    if straight && end == Some(low) {
        return Some((scaled(low), low));
    }
    // else up from there, unless a leg just past the slack its toes are asked with is off it
    let mut good = share((leg(low) + 2.0 * TOUCH) / ASKED_AT);
    if !fits(good) {
        return Some((scaled(low), low));
    }
    let mut bad = 1.0;
    while 2.0 * good < bad {
        if fits(2.0 * good) {
            good *= 2.0;
        } else {
            bad = 2.0 * good;
        }
    }
    // (64 halvings pass a number's last digit)
    for _ in 0..64 {
        if leg(bad) - leg(good) <= END_FIT {
            break;
        }
        let k = 0.5 * (good + bad);
        if fits(k) {
            good = k;
        } else {
            bad = k;
        }
    }
    // less that slack: the toe on its part, not just past it
    let k = share(ASKED_AT * leg(good) - TOUCH);
    let k = if k > low && fits(k) { k } else { low };
    Some((scaled(k), k))
}
