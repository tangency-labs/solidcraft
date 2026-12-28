//! The shape a projection weld's projections are pressed in, as the weld saves it (W15): round, long or a ring
//! ([`crate::weld_projection`] builds them), with the sizes ISO 8167:2021 gives each. A round one saves nothing here:
//! size `d` is its diameter.

use serde::{Deserialize, Serialize};

use crate::symbol_drawing::MIN_DIMENSION_MM;
use crate::weld::{WeldSettings, dimension};
use crate::weld_projection::{ELONGATED, ProjectionKind, proposed_projection};

/// A projection that is not round; the weld's size `d` is a long one's width `b1` or a ring's outer diameter `d1`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectionForm {
    /// Elongated (EP).
    Long {
        /// Its length over all `l1`, mm.
        length: f64,
        /// Its direction, degrees from 0 to 180: turned from along the edge of the clicked face nearest the first
        /// projection, so it goes with the part.
        #[serde(default)]
        angle: f64,
    },
    /// Ring-shaped (RP).
    Ring {
        /// Its inner diameter `di`, mm.
        inner: f64,
    },
}

/// ISO 8167:2021 Table 2: a ring's outer and inner diameter.
const RINGS: [(f64, f64); 3] = [(3.0, 1.6), (4.0, 2.0), (4.5, 2.0)];
/// The thickest sheet of ISO 8167:2021 Table A.1.
const THICKEST: f64 = 3.0;
/// A size this near a listed one is it: a box in inches holds one to 0.0001 in, 0.0025 mm.
const NEAR: f64 = 0.01;

/// The least and the most length ISO 8167:2021 Table 3 gives a long projection `width` wide, where it lists that width.
pub fn listed_length(width: f64) -> Option<[f64; 2]> {
    ELONGATED.iter().find(|(listed, _)| (listed - width).abs() <= NEAR).map(|&(_, length)| length)
}

/// The inner diameter ISO 8167:2021 Table 2 gives a ring `outer` across, where it lists that one.
pub fn listed_inner(outer: f64) -> Option<f64> {
    RINGS.iter().find(|(listed, _)| (listed - outer).abs() <= NEAR).map(|&(_, inner)| inner)
}

/// The size `d` ISO 8167:2021 Annex A gives the projections of `s` on sheets of these `thicknesses`
/// ([`proposed_projection`]): none for sheets its tables do not have.
pub fn proposed_size(s: &WeldSettings, thicknesses: &[f64]) -> Option<f64> {
    let kind = match s.projection {
        None => ProjectionKind::Spherical,
        Some(ProjectionForm::Long { .. }) => ProjectionKind::Elongated,
        Some(ProjectionForm::Ring { .. }) => ProjectionKind::Ring,
    };
    let thinnest = thicknesses.iter().copied().fold(f64::INFINITY, f64::min);
    let listed = proposed_projection(thicknesses, kind).ok().flatten()?;
    (thinnest <= THICKEST + MIN_DIMENSION_MM).then_some(listed.size)
}

/// Whether `s` is a projection weld with long projections.
pub(crate) fn long(s: &WeldSettings) -> bool {
    projects(s) && matches!(s.projection, Some(ProjectionForm::Long { .. }))
}

fn projects(s: &WeldSettings) -> bool {
    s.weld_type == "spot" && s.process.as_deref().is_some_and(|p| p.starts_with("23"))
}

/// The projections of `s` for its symbol's tail, in the design's unit, where they are not round: no standard has a sign
/// for their shape, so by the type code of ISO 8167:2021 clause 6 with their sizes.
pub(crate) fn note(s: &WeldSettings, mm_per_unit: f64) -> Option<String> {
    let form = s.projection.filter(|_| projects(s))?;
    let d = *s.size.get("d")?;
    let written = |mm: f64| format!("{}", (mm / mm_per_unit * 1000.0).round() / 1000.0);
    Some(match form {
        ProjectionForm::Long { length, .. } => format!("projection EP {}\u{d7}{}", written(d), written(length)),
        ProjectionForm::Ring { inner } => format!("projection RP {}, inner {}", written(d), written(inner)),
    })
}

/// Refuses a shape on another weld than a spot, and sizes out of range. (How they go with `d` the builder says.)
pub(crate) fn check(s: &WeldSettings) -> Result<(), String> {
    let good = match s.projection {
        None => return Ok(()),
        Some(ProjectionForm::Long { length, angle }) => dimension(length) && (0.0..=180.0).contains(&angle),
        Some(ProjectionForm::Ring { inner }) => dimension(inner),
    };
    if s.weld_type != "spot" {
        return Err("long and ring projections belong to a spot weld made by projection welding".into());
    }
    if !good {
        return Err("a projection's length or inner diameter is between 1e-6 and 100000 mm, its angle 0 to 180 degrees".into());
    }
    Ok(())
}
