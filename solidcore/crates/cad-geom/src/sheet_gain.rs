//! What a plate joined in the plane of a flat sheet adds to the sheet's outline.

use crate::profile::Region2Geom;
use cad_values::Region2;

/// The share of a plate's area under which it adds nothing, and by which two areas may differ.
const AREA_SHARE: f64 = 1e-6;

/// The share of a body's volume by which two bodies of one weight may differ.
const WEIGHT_SHARE: f64 = 1e-8;

/// How a plate that is drawn on a sheet's outline adds to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gain {
    /// It adds nothing, or the outline didn't grow by what it adds.
    Nothing,
    /// All of it is new.
    Whole,
    /// Some of it lies on the sheet.
    Part,
}

/// The area that `joined`, an outline with a plate added, has over `own`, the outline before.
#[must_use]
pub fn area_gained(own: &Region2, joined: &Region2) -> f64 {
    joined.area() - own.area()
}

/// How the plates `drawn`, which add the area `gained` ([`area_gained`]), add to a sheet whose
/// outline goes from `before` to `after`.
#[must_use]
pub fn gain(before: &[Region2], after: &[Region2], drawn: &[Region2], gained: f64) -> Gain {
    let area = |regions: &[Region2]| regions.iter().map(Region2::area).sum::<f64>();
    let drawn = area(drawn);
    let grown = area(after) - area(before);
    if gained <= AREA_SHARE * drawn || (grown - gained).abs() > AREA_SHARE * gained.max(1.0) {
        Gain::Nothing
    } else if drawn - gained > AREA_SHARE * drawn {
        Gain::Part
    } else {
        Gain::Whole
    }
}

/// Whether a body of the volume `have` weighs what one of the volume `want` does.
#[must_use]
pub fn weighs_the_same(have: f64, want: f64) -> bool {
    (have - want).abs() <= WEIGHT_SHARE * want.abs().max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::{Loop2, Vec2};

    fn plate(x: [f64; 2], y: [f64; 2]) -> Region2 {
        let corners = [(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])];
        Region2 {
            outer: Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y))),
            holes: vec![],
        }
    }

    /// A sheet 80 x 50 and plates 20 high: beside its right side, 10 over it, and within it.
    #[test]
    fn a_plate_beside_over_or_on_a_sheet_adds_all_some_or_none() {
        let sheet = plate([0.0, 80.0], [0.0, 50.0]);
        let to = |x: f64| [sheet.clone(), plate([80.0, x], [15.0, 35.0])];
        for (from, end, gained, want) in [
            (80.0_f64, 100.0_f64, 400.0, Gain::Whole),
            (70.0, 90.0, 200.0, Gain::Part),
            (40.0, 60.0, 0.0, Gain::Nothing),
        ] {
            let after = to(end.max(80.0));
            let after = if gained > 0.0 {
                &after[..]
            } else {
                &after[..1]
            };
            let drawn = [plate([from, end], [15.0, 35.0])];
            let own = std::slice::from_ref(&sheet);
            assert_eq!(gain(own, after, &drawn, gained), want, "{from} to {end}");
            // the outline grew by something else
            assert_eq!(gain(own, after, &drawn, gained + 1.0), Gain::Nothing);
        }
        let wider = plate([0.0, 90.0], [0.0, 50.0]);
        assert!((area_gained(&sheet, &wider) - 500.0).abs() < 1e-9);
    }

    #[test]
    fn two_bodies_weigh_the_same_within_a_hundred_millionth() {
        assert!(weighs_the_same(8000.0, 8000.00001) && !weighs_the_same(8000.0, 8001.0));
        assert!(weighs_the_same(0.0, 0.0) && !weighs_the_same(f64::NAN, 1.0));
    }
}
