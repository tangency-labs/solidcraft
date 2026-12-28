//! A fusion seam that climbs a cone askew (H120): the flat weld's cross-section, square to the run and to the wall at places along it, lofted
//! through them ([`lofted`]), half of its spot at each end, all of it run on past the cones' walls, which then end it.
//! The kernel's screw sweep with a law off the axis takes a section in a plane through the axis only; one square to such a run is in none.

use std::f64::consts::TAU;

use cad_geom::over_face::Place;
use cad_geom::round_dome::{level_rim, sag};
use cad_geom::slant::{self, dome_section, zone_section};
use cad_geom::taper::{Course, Taper};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp, boolean, profiles};

use super::on_faces::lofted;
use super::{Fusion, FusionRefusal, Kind, Plane, Result, Sizes, bad, run_on};
use crate::weld_rolled::outline;
use crate::weld_seam::{add, scale};
use crate::weld_spot::{SpotPiece, SpotSide, SpotZone};

const NO_RUN: FusionRefusal = FusionRefusal::Invalid("a fusion seam that starts on the axis of its cone");

/// A run's places on the wall `on`, its cap there `h` high and how far under the wall its sections go; at each place the half width of the
/// section and how much an end there is drawn out along the run.
struct Caps<'a> {
    on: &'a Taper,
    places: Vec<(Place, Vec3)>,
    h: f64,
    under: f64,
    each: Vec<(f64, f64)>,
}

impl<'a> Caps<'a> {
    /// The cap `a` out to each side and `h` high along `course` from `from` on `on`, standing out of the wall (`falls`) or into its hollow.
    fn new(on: &'a Taper, (from, course): (Vec3, Course), falls: bool, (a, h): (f64, f64)) -> Result<Self> {
        let places = on.stations(from, course, if falls { 1.0 } else { -1.0 }).ok_or(NO_RUN)?;
        let tight = places.iter().map(|(place, _)| on.round(place.at)).fold(f64::INFINITY, f64::min);
        let under = sag(tight, a) + h;
        let mut each = Vec::with_capacity(places.len());
        for (place, _) in &places {
            let (ball, drawn) = slant::cap(on.round(place.at), on.steep(place.at, course), falls, a, h);
            if h + under >= ball {
                return bad("a fusion seam too wide for how its cone curves");
            }
            each.push((level_rim(ball, h + under), drawn));
        }
        Ok(Caps { on, places, h, under, each })
    }

    fn body(&self, sizes: &Sizes, tol: f64) -> Result<Body> {
        lofted(
            &self.places,
            |k| dome_section(self.each[k].0, -self.under, self.h),
            |k, plane| sizes.dome(plane, (self.each[k].0, self.h + self.under), -self.under, 1.0, false, tol),
            |k| self.each[k].1,
        )
    }

    /// All within the wall, `reach` on past both ends of the run, its own seam on the far side of the axis.
    fn within(&self, reach: f64) -> Result<Body> {
        let along = || self.places.iter().map(|(place, _)| self.on.along(place.at));
        let (low, high) = (along().fold(f64::INFINITY, f64::min), along().fold(0.0, f64::max));
        let middle = self.places.get(self.places.len() / 2).and_then(|(place, _)| self.on.way(place.at)).ok_or(NO_RUN)?;
        let corners = self.on.within(middle * -1.0, [low - reach, high + reach]);
        Ok(profiles::revolve_curves(&outline(&corners), self.on.apex.into(), self.on.axis.into(), TAU, true, None)?)
    }
}

/// The seam of the sizes `flat` along `course` from `from` on the wall `near`, made from outside the cones (`falls`) or in their hollow;
/// `last`: the wall it comes out of where it melts through, as steep, and `past`: how far its zone runs on over that.
///
/// # Errors
/// A weld too wide for how the cones curve; a kernel call that failed.
pub(super) fn seam(flat: &Sizes, (from, course): (Vec3, Course), [near, last]: [&Taper; 2], (falls, past): (bool, f64), tol: f64) -> Result<Fusion> {
    let Sizes { t1, t2, cap, zone: (top, bottom, deep), root, .. } = *flat;
    let over = Caps::new(near, (from, course), falls, cap)?;
    let whole = t1 + deep;
    let slope = (top - bottom) / whole;
    let zone = (top + slope * over.under, run_on(bottom, slope, past), whole + past);
    let below = match root {
        None => None,
        Some(root) => {
            let (place, _) = over.places.first().ok_or(NO_RUN)?;
            let far = add(place.at.into(), scale(place.out.into(), -t1 - t2));
            Some(Caps::new(last, (far.into(), course), !falls, root)?)
        }
    };

    // (along the wall further on at an end, by as much as the wall leans away under it)
    let reach = 4.0 * (cap.0.max(zone.0) + whole + past) * (1.0 + near.round(from) / near.along(from));
    let wall = over.within(reach)?;
    let floor = below.as_ref().map(|below| below.within(reach)).transpose()?;
    let cut = |body: &Body, within: &Body, inside: bool| -> Result<Body> {
        let op = if inside { BoolOp::Intersect } else { BoolOp::Cut };
        boolean(body, within, op)?.ok_or(FusionRefusal::Invalid("a fusion seam's piece that came out empty"))
    };
    let piece = |body, zone, side| SpotPiece { body, zone, side };
    let mut pieces = vec![piece(cut(&over.body(flat, tol)?, &wall, !falls)?, SpotZone::Core, SpotSide::Lower)];
    let own = Sizes { top: -over.under, zone, ..*flat };
    let through = lofted(
        &over.places,
        |_| zone_section([zone.1, zone.0], [-zone.2, over.under]),
        // (its profile is read into the sheets)
        |_, plane| own.profile(Kind::Zone, Plane { up: scale(plane.up, -1.0), ..plane }, false, tol),
        |_| 1.0,
    )?;
    let mut through = cut(&through, &wall, falls)?;
    if let Some(floor) = &floor {
        through = cut(&through, floor, !falls)?;
    }
    pieces.push(piece(through, SpotZone::Inside, SpotSide::Through));
    if let (Some(below), Some(floor)) = (&below, &floor) {
        pieces.push(piece(cut(&below.body(flat, tol)?, floor, falls)?, SpotZone::Core, SpotSide::Upper));
    }
    Ok(Fusion { pieces, notices: Vec::new() })
}
