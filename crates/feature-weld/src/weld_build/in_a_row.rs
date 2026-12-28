//! Studs and round plugs of one weld that lie evenly in a row, which its one symbol can say, n (e) (ISO 2553:2019
//! 5.6, 5.11): told for the symbol ([`crate::weld::WeldSettings::spots_grouped`]) and for the Weld panel, read where the
//! beads are built, so that nothing is read again to draw a symbol.

use solidcraft_kernel::{Body, affine};

use super::lengths::RUNS_ON;
use super::stack::PlugSite;
use super::{TOUCH, WeldNotice, dot};
use crate::weld_plug::round_mouth;

/// One of a row: its middle on the face, the way out of the face, and its diameter.
type Place = ([f64; 3], [f64; 3], f64);

/// The row `places` make, where they are alike and stand on one level, the same way up.
fn row(places: &[Place]) -> Option<WeldNotice> {
    let (at, up, wide) = places.first()?;
    let like =
        |(q, way, across): &Place| (across - wide).abs() <= TOUCH && dot(*way, *up) > RUNS_ON && affine::distance_along(*at, *up, *q).abs() <= TOUCH;
    let (count, pitch) = crate::weld::even_row(places.iter().map(|place| place.0).collect()).filter(|_| places.iter().all(like))?;
    Some(WeldNotice::EvenRow { count, pitch })
}

/// The row of studs whose `collars` these are. Read from the collars, so one left out is in no row.
pub(super) fn studs(collars: &[Body]) -> Option<WeldNotice> {
    if collars.len() < 2 {
        return None;
    }
    let foot = |collar: &Body| super::studs_apart::foot(collar).map(|foot| foot.place());
    row(&collars.iter().map(foot).collect::<Option<Vec<_>>>()?)
}

/// The row of the plugs in the holes of `sites`. None for a slot among them, whose length its symbol would need too (5.7).
pub(super) fn plugs(parts: &[(&str, &Body)], sites: &[PlugSite]) -> Option<WeldNotice> {
    if sites.len() < 2 {
        return None;
    }
    let mouth = |&(top, below, wall): &PlugSite| round_mouth(parts.get(top)?.1, parts.get(below)?.1, wall);
    row(&sites.iter().map(mouth).collect::<Option<Vec<_>>>()?)
}
