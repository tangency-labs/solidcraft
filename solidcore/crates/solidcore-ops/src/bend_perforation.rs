//! Perforating a sheet's bends: the kernel's layout ([`solidcore::bend_perforation`]) of the cuts
//! along each bend, on record geometry, and the exact planar differences that show every band and
//! relief lies in the material. Computes nothing itself.

use solidcore::bend_perforation as k;
use solidcore_convert::{record_region2, region2, vec2};
use solidcore_record::develop::Zone;
use solidcore_record::Region2;

pub use k::{Refusal, SlotRow, SlotStyle, MAX_BENDS, MAX_CUTS, MIN_SIZE};

use crate::BooleanOp;

/// How far apart (mm) a loop's segments may end and still close it.
const CLOSE: f64 = 1e-7;

/// Why bends are not perforated.
#[derive(Debug)]
pub enum Failure {
    /// The layout's refusal.
    Refused(Refusal),
    /// A bend's row, or one of its end reliefs, reaches past the material: the bend's place in
    /// the call, and whether it is a relief that does.
    PastMaterial {
        /// The bend.
        bend: usize,
        /// Whether a relief reaches past it; the row does otherwise.
        relief: bool,
    },
    /// The planar difference that decides it failed.
    Kernel(crate::Error),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Refused(r) => write!(f, "{r:?}"),
            Failure::PastMaterial { bend, relief } => {
                let what = if *relief { "end relief" } else { "row" };
                write!(f, "bend {bend}: its {what} reaches past the material")
            }
            Failure::Kernel(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<Refusal> for Failure {
    fn from(r: Refusal) -> Failure {
        Failure::Refused(r)
    }
}

/// What is cut along one bend, in the flat.
#[derive(Clone, Debug, PartialEq)]
pub struct SlottedBend {
    /// The slots, from the bend's start, then its end reliefs.
    pub cuts: Vec<Region2>,
    /// The row.
    pub row: SlotRow,
}

/// A bend to perforate: its zone in the flat, and whether its start and its end are open (an end at
/// a corner with another bend is not, and is not relieved).
#[derive(Clone, Copy, Debug)]
pub struct Bend<'a> {
    /// The zone.
    pub zone: &'a Zone,
    /// Whether its start and its end are open.
    pub open: [bool; 2],
}

fn lay_out(bends: &[Bend<'_>], style: &SlotStyle) -> Result<Vec<k::SlottedBend>, Refusal> {
    let bands: Vec<k::BendBand> = bends
        .iter()
        .map(|b| k::BendBand {
            near: b.zone.near.map(vec2),
            far: b.zone.far.map(vec2),
            open: b.open,
        })
        .collect();
    k::slots(&bands, style)
}

fn record(plan: &[k::SlottedBend]) -> Vec<SlottedBend> {
    plan.iter()
        .map(|b| SlottedBend {
            cuts: b.cuts().map(record_region2).collect(),
            row: b.row,
        })
        .collect()
}

/// The slots style along `bends`, of a sheet laid out flat: read from the bends alone
/// ([`solidcore::bend_perforation::slots`]).
///
/// # Errors
/// The kernel's [`Refusal`].
pub fn slots(bends: &[Bend<'_>], style: &SlotStyle) -> Result<Vec<SlottedBend>, Refusal> {
    lay_out(bends, style).map(|plan| record(&plan))
}

/// [`slots`], certified to fit a flat whose material is `material`, clear of `taken` (what earlier
/// perforations cut, and whatever else of the flat is to stay whole): clear of its outline, its
/// openings and those, with every row and relief in the material throughout.
///
/// # Errors
/// [`Failure`]: the kernel's refusal, a row or relief that reaches past the material, or the
/// planar difference's error.
pub fn slots_in(
    material: &[Region2],
    taken: &[Region2],
    bends: &[Bend<'_>],
    style: &SlotStyle,
) -> Result<Vec<SlottedBend>, Failure> {
    let plan = lay_out(bends, style)?;
    let flat: Vec<_> = material.iter().map(region2).collect();
    let before: Vec<_> = taken.iter().map(region2).collect();
    k::certify(&plan, &flat, &before)?;
    for (bend, b) in plan.iter().enumerate() {
        let parts = [(std::slice::from_ref(&b.band), false), (&b.reliefs, true)];
        for (part, relief) in parts {
            if part.is_empty() {
                continue;
            }
            let part: Vec<Region2> = part.iter().map(record_region2).collect();
            let out =
                crate::prism::planar_regions_boolean(&part, material, BooleanOp::Subtract, CLOSE)
                    .map_err(Failure::Kernel)?;
            if !out.is_empty() {
                return Err(Failure::PastMaterial { bend, relief });
            }
        }
    }
    Ok(record(&plan))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::{Loop2, Vec2};

    fn style() -> SlotStyle {
        SlotStyle {
            slot_length: 8.0,
            slot_width: 1.2,
            bridge: 4.0,
            end_margin: 3.0,
            relief_depth: 4.0,
            entry_radius: 2.0,
            rounded: true,
            reliefs: true,
        }
    }

    /// An 88 x 50 flat, notched from its far edge down to `floor` between x = 1 and x = 1.3.
    fn material(floor: Option<f64>) -> Vec<Region2> {
        let mut points = vec![
            Vec2::new(0.0, -25.0),
            Vec2::new(88.0, -25.0),
            Vec2::new(88.0, 25.0),
        ];
        if let Some(y) = floor {
            points.extend([
                Vec2::new(1.3, 25.0),
                Vec2::new(1.3, y),
                Vec2::new(1.0, y),
                Vec2::new(1.0, 25.0),
            ]);
        }
        points.push(Vec2::new(0.0, 25.0));
        vec![Region2 {
            outer: Loop2::polygon(&points),
            holes: Vec::new(),
        }]
    }

    fn zone() -> Zone {
        Zone {
            joint: 0,
            region: Region2::default(),
            near: [Vec2::new(0.0, -1.5), Vec2::new(88.0, -1.5)],
            far: [Vec2::new(0.0, 1.5), Vec2::new(88.0, 1.5)],
            panels: [0, 1],
        }
    }

    fn open(zone: &Zone) -> Bend<'_> {
        Bend {
            zone,
            open: [true, true],
        }
    }

    #[test]
    fn the_whole_row_and_both_reliefs_lie_in_the_material() {
        let plan = slots_in(&material(None), &[], &[open(&zone())], &style()).unwrap();
        assert_eq!((plan[0].row.count, plan[0].cuts.len()), (6, 8));
        assert_eq!(slots(&[open(&zone())], &style()).unwrap(), plan);
    }

    /// The notch stops short of the row and of the mouth's edge, inside the relief's flare: the
    /// mouth is whole and the throat is in the material, and the relief still meets the notch.
    #[test]
    fn a_relief_that_meets_a_notch_past_its_mouth_is_refused() {
        let got = slots_in(&material(Some(0.7)), &[], &[open(&zone())], &style());
        assert!(matches!(
            got,
            Err(Failure::PastMaterial {
                bend: 0,
                relief: true
            })
        ));
    }

    /// 88 less two margins of 20 fits four slots of 8 with bridges of 4, from x = 22: a notch at
    /// 31.5 comes down a bridge, one at 37.5 a slot.
    #[test]
    fn a_notch_across_the_row_is_refused() {
        let s = SlotStyle {
            reliefs: false,
            end_margin: 20.0,
            ..style()
        };
        let notched = |x: f64| {
            let cut = vec![Region2 {
                outer: Loop2::polygon(&[
                    Vec2::new(0.0, -25.0),
                    Vec2::new(88.0, -25.0),
                    Vec2::new(88.0, 25.0),
                    Vec2::new(x + 0.5, 25.0),
                    Vec2::new(x + 0.5, -0.2),
                    Vec2::new(x, -0.2),
                    Vec2::new(x, 25.0),
                    Vec2::new(0.0, 25.0),
                ]),
                holes: Vec::new(),
            }];
            slots_in(&cut, &[], &[open(&zone())], &s)
        };
        assert!(slots_in(&material(None), &[], &[open(&zone())], &s).is_ok());
        assert!(matches!(
            notched(31.5),
            Err(Failure::PastMaterial {
                bend: 0,
                relief: false
            })
        ));
        assert!(matches!(
            notched(37.5),
            Err(Failure::Refused(Refusal::Outline { bend: 0 }))
        ));
    }
}
